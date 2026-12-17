param([ValidateRange(12,86400)][int]$Seconds=600)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$version=(Select-String -Path "$root\Cargo.toml" -Pattern '^version = "([^"]+)"').Matches[0].Groups[1].Value
$bin="$root\dist\V-Rust-$version-win64"
$exe="$root\target\release\v-rust.exe"
$run=New-Item -ItemType Directory -Path "$root\target\soak-$(Get-Date -Format yyyyMMdd-HHmmss)"
if (!(Test-Path $exe)) { throw "Build with cargo build --release --locked (smoke enabled)" }
Copy-Item -Path @($exe,"$bin\ffmpeg.exe","$bin\ffprobe.exe") -Destination $run.FullName
$exe="$run\v-rust.exe"
if ($run.PSDrive.Free -lt (2GB + $Seconds * 2MB)) { throw 'Insufficient free space for recording test' }
& "$bin\ffmpeg.exe" -v error -f lavfi -i testsrc2=size=1920x1080:rate=30 -f lavfi -i sine=frequency=440 -t 10 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest "$run\source.mp4"
if ($LASTEXITCODE) { throw 'Fixture failed' }
$old=@($env:VRUST_RECORD_CHECK,$env:VRUST_SOAK,$env:VRUST_SAMPLE_SECONDS)
try{
    $env:VRUST_RECORD_CHECK='1'
    $env:VRUST_SOAK='1'
    $env:VRUST_SAMPLE_SECONDS="$Seconds"
    $p=Start-Process -FilePath $exe -ArgumentList '--smoke','source.mp4' -WorkingDirectory $run.FullName -PassThru -WindowStyle Hidden -RedirectStandardError "$run\log.txt"
    $samples="$run\process.csv"
    while (!$p.WaitForExit(5000)){
        $p.Refresh()
        if ($p.HasExited) {break}
        [pscustomobject]@{Time=Get-Date -Format o;WorkingSet=$p.WorkingSet64;Handles=$p.HandleCount;CPU=$p.CPU} | Export-Csv -Path $samples -Append -NoTypeInformation
        if ($run.PSDrive.Free -lt 1GB) { $null=$p.CloseMainWindow(); throw 'Low disk space. Confirm close in V-Rust.' }
    }
    if ($p.ExitCode) {throw "Application failed. See $run\log.txt"}
    Get-Content "$run\smoke.json" -Encoding utf8
    $streams=(& "$bin\ffprobe.exe" -v error -show_entries stream=codec_name,duration -of json "$run\check.mp4" | ConvertFrom-Json).streams
    $streams
    if ($LASTEXITCODE -or $streams.Count -ne 2 -or $streams[0].codec_name -ne 'h264' -or $streams[1].codec_name -ne 'aac' -or [Math]::Abs([double]$streams[0].duration-$Seconds) -gt 3 -or [Math]::Abs([double]$streams[0].duration-[double]$streams[1].duration) -gt 0.25) {throw 'Stream or duration check failed'}
    Write-Output "Results: $run"
} finally {
    $env:VRUST_RECORD_CHECK,$env:VRUST_SOAK,$env:VRUST_SAMPLE_SECONDS=$old
}
