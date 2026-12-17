$ErrorActionPreference='Stop'
$file=$env:VR_FILE
$dir=$env:VR_DIR
if($file.EndsWith('.pdf',[StringComparison]::OrdinalIgnoreCase)){
    Add-Type -AssemblyName System.Runtime.WindowsRuntime
    $null=[Windows.Storage.StorageFile,Windows.Storage,ContentType=WindowsRuntime]
    $null=[Windows.Data.Pdf.PdfDocument,Windows.Data.Pdf,ContentType=WindowsRuntime]
    $null=[Windows.Storage.Streams.InMemoryRandomAccessStream,Windows.Storage.Streams,ContentType=WindowsRuntime]
    function Wait-ObjectTask($op,$type){
        $m=[System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {$_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation' + [char]96 + '1'} | Select-Object -First 1
        $m.MakeGenericMethod($type).Invoke($null,@($op)).GetAwaiter().GetResult()
    }
    $item=Wait-ObjectTask ([Windows.Storage.StorageFile]::GetFileFromPathAsync($file)) ([Windows.Storage.StorageFile])
    $pdf=Wait-ObjectTask ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($item)) ([Windows.Data.Pdf.PdfDocument])
    for($i=0;$i -lt $pdf.PageCount;$i++){
        $page=$pdf.GetPage([uint32]$i)
        $stream=New-Object Windows.Storage.Streams.InMemoryRandomAccessStream
        $opt=New-Object Windows.Data.Pdf.PdfPageRenderOptions
        $opt.DestinationWidth=[uint32][Math]::Min(1920,1920*$page.Size.Width/$page.Size.Height)
        $m=[System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {$_.Name -eq 'AsTask' -and !$_.IsGenericMethod -and $_.GetParameters().Count -eq 1} | Select-Object -First 1
        $m.Invoke($null,@($page.RenderToStreamAsync($stream,$opt))).Wait()
        $stream.Seek(0)
        $dest=[IO.File]::Create("$dir\$i.png")
        try{[IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($stream).CopyTo($dest)}
        finally{$dest.Dispose();$stream.Dispose();$page.Dispose()}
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
        $doc=$app.Presentations.Open($file,-1,0,0)
    }finally{if($null -ne $prev){$app.AutomationSecurity=$prev}}
    $ratio=$doc.PageSetup.SlideWidth/$doc.PageSetup.SlideHeight
    $w=[int][Math]::Min(1920,1920*$ratio)
    for($i=0;$i -lt $doc.Slides.Count;$i++){
        $doc.Slides.Item($i+1).Export("$dir\$i.png",'PNG',$w,[int]($w/$ratio))
    }
}finally{if($doc){$doc.Close()}}

