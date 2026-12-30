$ErrorActionPreference='Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
trap { [Console]::Error.WriteLine($_.Exception.GetBaseException().ToString()); exit 1 }
$file=$env:VR_FILE
$dir=$env:VR_DIR
# Edge can hold a headless process open long after publishing its PDF.
# Deny writers and replacement until WinRT is done. Other readers (e.g. an
# indexer) must not delay conversion. Keep the handle to avoid a reopen race.
function Open-PrintedSlidePdf([string]$Path) {
    if (![IO.File]::Exists($Path)) { return $null }
    try {
        $stream = [IO.File]::Open($Path,'Open','Read','Read')
    } catch [IO.IOException] { return $null }
    $ready = $false
    try {
        if ($stream.Length -lt 12) { return $null }
        $head = New-Object byte[] 5
        if ($stream.Read($head,0,5) -ne 5 -or [Text.Encoding]::ASCII.GetString($head) -cne '%PDF-') { return $null }
        $size = [int][Math]::Min(1024L,$stream.Length)
        $tail = New-Object byte[] $size
        $stream.Position = $stream.Length - $size
        if ($stream.Read($tail,0,$size) -ne $size -or [Text.Encoding]::ASCII.GetString($tail) -cnotmatch '(?:\r|\n)%%EOF\s*\z') { return $null }
        $stream.Position = 0
        $ready = $true
        return $stream
    } finally {
        if (!$ready) { $stream.Dispose() }
    }
}
$inputFile = $null
if([IO.Path]::GetExtension($file) -eq '.key'){
    # Only accept an embedded PDF. A cover JPEG is not a presentation.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    try {
        $archive=[IO.Compression.ZipFile]::OpenRead($file)
        try {
            $entry=$archive.GetEntry('QuickLook/Preview.pdf')
            if(!$entry -or $entry.Length -lt 5 -or $entry.Length -gt 128MB){throw 'No preview'}
            $file=Join-Path $dir 'preview.pdf'
            $src=$entry.Open()
            try {
                $dst=[IO.File]::Create($file)
                try {
                    $block=New-Object byte[] 65536
                    while(($n=$src.Read($block,0,$block.Length)) -gt 0){
                        if($dst.Position+$n -gt $entry.Length){throw 'Preview exceeds limit'}
                        $dst.Write($block,0,$n)
                    }
                    if($dst.Position -ne $entry.Length){throw 'Truncated preview'}
                } finally {$dst.Dispose()}
            } finally {$src.Dispose()}
        } finally {$archive.Dispose()}
    } catch {
        [Console]::Error.WriteLine('Keynote: no usable QuickLook PDF. Export as PPTX or PDF.')
        exit 1
    }
}
if([IO.Path]::GetExtension($file) -in '.html','.htm'){
    $edge=@("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe","$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe") | Where-Object {Test-Path -LiteralPath $_} | Select-Object -First 1
    if(!$edge){throw 'HTML slides require Microsoft Edge'}
    if((Get-Item -LiteralPath $file).Length -gt 32MB){throw 'HTML exceeds 32 MiB'}
    $template=[IO.File]::ReadAllText("$dir\slides.html")
    $encoded=[Convert]::ToBase64String([IO.File]::ReadAllBytes($file))
    $html=$template.Replace('__NONCE__',[Guid]::NewGuid().ToString('N')).Replace('__DATA__',$encoded)
    [IO.File]::WriteAllText("$dir\index.html",$html)
    $file="$dir\slides.pdf"
    $uri=([uri]"$dir\index.html").AbsoluteUri
    $start=New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName=$edge
    $start.UseShellExecute=$false
    $start.CreateNoWindow=$true
    $start.Arguments='--headless=new --no-first-run --no-default-browser-check --disable-extensions --disable-background-networking --disable-sync --no-pdf-header-footer "--user-data-dir={0}\profile" "--print-to-pdf={1}" "{2}"' -f $dir,$file,$uri
    $process=[Diagnostics.Process]::Start($start)
    try {
        do {
            $exited = $process.WaitForExit(100)
            $inputFile = Open-PrintedSlidePdf $file
        } while (!$inputFile -and !$exited)
        if (!$inputFile) { throw 'Edge could not render a complete PDF' }
        # Only this print job, started above with a unique temporary profile.
        if (!$exited -and !$process.WaitForExit(500)) {
            try { $process.Kill() } catch [InvalidOperationException] {}
            [void]$process.WaitForExit(1000)
        }
    } finally { $process.Dispose() }
}
if($file.EndsWith('.pdf',[StringComparison]::OrdinalIgnoreCase)){
    Add-Type -AssemblyName System.Runtime.WindowsRuntime
    $null=[Windows.Storage.StorageFile,Windows.Storage,ContentType=WindowsRuntime]
    $null=[Windows.Data.Pdf.PdfDocument,Windows.Data.Pdf,ContentType=WindowsRuntime]
    $null=[Windows.Storage.Streams.InMemoryRandomAccessStream,Windows.Storage.Streams,ContentType=WindowsRuntime]
    function Wait-ObjectTask($op,$type){
        $m=[System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {$_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation' + [char]96 + '1'} | Select-Object -First 1
        $m.MakeGenericMethod($type).Invoke($null,@($op)).GetAwaiter().GetResult()
    }
    # Open using the desktop file handle so WinRT does not need a StorageFile broker.
    if (!$inputFile) { $inputFile=[IO.File]::OpenRead($file) }
    $inputStream=[IO.WindowsRuntimeStreamExtensions]::AsRandomAccessStream($inputFile)
    $pdf=Wait-ObjectTask ([Windows.Data.Pdf.PdfDocument]::LoadFromStreamAsync($inputStream)) ([Windows.Data.Pdf.PdfDocument])
    for($i=0;$i -lt $pdf.PageCount;$i++){
        $page=$pdf.GetPage([uint32]$i)
        $stream=New-Object Windows.Storage.Streams.InMemoryRandomAccessStream
        $opt=New-Object Windows.Data.Pdf.PdfPageRenderOptions
        $opt.DestinationWidth=[uint32][Math]::Min(1920,1920*$page.Size.Width/$page.Size.Height)
        $m=[System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {$_.Name -eq 'AsTask' -and !$_.IsGenericMethod -and $_.GetParameters().Count -eq 1} | Select-Object -First 1
        $m.Invoke($null,@($page.RenderToStreamAsync($stream,$opt))).Wait()
        $stream.Seek(0)
        $dest=[IO.File]::Create("$dir\page-$i.png")
        try{[IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($stream).CopyTo($dest)}
        finally{$dest.Dispose();$stream.Dispose();$page.Dispose()}
        [IO.File]::Move("$dir\page-$i.png","$dir\$i.png")
        if ($i -eq 0) {
            [IO.File]::WriteAllText("$dir\count.tmp",[string]$pdf.PageCount)
            [IO.File]::Move("$dir\count.tmp","$dir\count")
        }
    }
    exit 0
}
$app=$null
foreach($id in 'PowerPoint.Application','KWPP.Application','WPP.Application'){
    try{$app=New-Object -ComObject $id;break}catch{}
}
if(!$app){throw 'Missing PowerPoint or WPS'}
$doc=$null
try{
    $prev=$app.AutomationSecurity
    try{
        $app.AutomationSecurity=3
        $doc=$app.Presentations.Open($file,-1,-1,0)
    }finally{if($null -ne $prev){$app.AutomationSecurity=$prev}}
    $ratio=$doc.PageSetup.SlideWidth/$doc.PageSetup.SlideHeight
    $w=[int][Math]::Min(1920,1920*$ratio)
    for($i=0;$i -lt $doc.Slides.Count;$i++){
        $doc.Slides.Item($i+1).Export("$dir\page-$i.png",'PNG',$w,[int]($w/$ratio))
        [IO.File]::Move("$dir\page-$i.png","$dir\$i.png")
        if($i -eq 0){[IO.File]::WriteAllText("$dir\count.tmp",[string]$doc.Slides.Count); [IO.File]::Move("$dir\count.tmp","$dir\count")}
    }
}finally{if($doc){$doc.Close()}}

