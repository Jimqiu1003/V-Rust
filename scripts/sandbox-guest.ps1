# Launched only from the isolated guest's read-only kit by Verify.wsb.
param([Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version)
$ErrorActionPreference = 'Stop'
if ($env:USERNAME -ne 'WDAGUtilityAccount' -or $PSScriptRoot -ne 'C:\HallKit') {
    throw 'This test must run inside the disposable Windows Sandbox guest.'
}
$log = 'C:\HallReports'
$fullName = "V-Rust-$Version"
$exeName = "$fullName.exe"
$work = (New-Item -ItemType Directory "$env:TEMP\V-Rust $([char]0x5F69)$([char]0x6392) $([guid]::NewGuid())").FullName
function Write-Check([string]$Text) {
    $line = "$(Get-Date -Format o) $Text"
    Add-Content -LiteralPath "$log\checks.txt" -Encoding UTF8 -Value $line
}
function Confirm-Files([string]$Base, [string]$List) {
    $names = @{}
    foreach ($line in (Get-Content -LiteralPath $List -Encoding UTF8)) {
        if ($line -notmatch '^([a-fA-F0-9]{64})  (.+)$') { throw 'Invalid checksum line' }
        $name = $Matches[2]
        $expected = $Matches[1]
        $file = [IO.Path]::GetFullPath((Join-Path $Base $name))
        if (!$file.StartsWith("$Base\",[StringComparison]::OrdinalIgnoreCase) -or $names.ContainsKey($name)) { throw "Invalid file entry $name" }
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $expected) { throw "Checksum failed $name" }
        $names[$name] = $true
    }
    if ($names.Count -eq 0) { throw "Empty manifest $List" }
    Write-Check "Verified $($names.Count) files in $Base"
}
function Assert-IdleStudio([string]$Label) {
    # A second console keeps rendering even when its window is behind the test.
    $running = @(Get-Process -Name 'V-Rust-*' -ErrorAction SilentlyContinue)
    if ($running.Count) { throw "Concurrent V-Rust process before $Label" }
    Write-Check "$Label no other V-Rust process"
}
function Invoke-OfflinePlayback([string]$Folder, [string]$Label) {
    Assert-IdleStudio $Label
    $env:VRUST_BENCH_RESULT = Join-Path $work "$Label.json"
    $p = Start-Process -FilePath "$Folder\$exeName" -ArgumentList '--benchmark' -PassThru -WindowStyle Hidden -WorkingDirectory $Folder
    if ($p.ProcessorAffinity.ToInt64() -ne 15) { throw 'Expected four logical processors' }
    if (!$p.WaitForExit(180000)) { throw "Timeout $Label" }
    if ($p.ExitCode -ne 0) { throw "$Label exit $($p.ExitCode)" }
    Copy-Item -LiteralPath $env:VRUST_BENCH_RESULT -Destination "$log\$Label.json"
    $r = Get-Content -LiteralPath "$log\$Label.json" -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($r.version -ne $Version -or !$r.encoder_ok -or !$r.recorded_bytes -or !$r.submitted -or
        $r.output_height -ne 1080 -or $r.output_fps -ne '30' -or $r.low_end -or $r.seconds -ne 10) {
        throw "Invalid media result $Label"
    }
    Write-Check "$Label 1080p30 $($r.render.adapter) submitted $($r.submitted) missed $($r.dropped) repeats $($r.encoder_repeats)"
    Remove-Item Env:VRUST_BENCH_RESULT
}
function Test-PlainLaunch([string]$Folder, [string]$Label) {
    $p = Start-Process -FilePath "$Folder\$exeName" -PassThru -WindowStyle Hidden -WorkingDirectory $Folder
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 400
        $p.Refresh()
        if ($p.HasExited) { throw "Unable to open $Label, exit $($p.ExitCode)" }
    } until (($p.MainWindowHandle -ne 0 -and $p.Responding) -or $clock.Elapsed.TotalSeconds -gt 75)
    if ($p.MainWindowHandle -eq 0 -or !$p.Responding) { throw "Window not responding $Label" }
    Start-Sleep -Seconds 3
    $p.Refresh()
    if ($p.HasExited -or !$p.Responding) { throw "Unstable startup $Label" }
    $modules = @($p.Modules | ForEach-Object { $_.ModuleName })
    Write-Check "$Label ordinary launch PID $($p.Id), responding, D3D11=$($modules -contains 'd3d11.dll') VC=$($modules -match '^vcruntime|^msvcp\d+')"
    if ($p.ProcessorAffinity.ToInt64() -ne 15) { throw "Unexpected CPU affinity $Label" }
}
try {
    Write-Check "Starting $Version"
    $os = Get-CimInstance Win32_OperatingSystem
    $cs = Get-CimInstance Win32_ComputerSystem
    $hw = [ordered]@{
        OS=$os.Caption; Build=$os.BuildNumber; MemoryMiB=[math]::Round($cs.TotalPhysicalMemory / 1MB);
        CPU=(Get-CimInstance Win32_Processor).Name; Logical=$cs.NumberOfLogicalProcessors; Mask=15;
        Video=@(Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion)
        SystemVC=(Test-Path "$env:SystemRoot\System32\vcruntime140.dll")
        FFmpegOnPath=[bool](Get-Command ffmpeg.exe -ErrorAction SilentlyContinue)
    }
    $hw | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$log\machine.json" -Encoding UTF8
    $self = Get-Process -Id $PID
    $self.ProcessorAffinity = [IntPtr]15
    $env:VRUST_CORES = '4'
    $env:VRUST_BENCH_HEIGHT = '1080'
    $env:VRUST_BENCH_FPS = '30/1'
    $env:VRUST_BENCH_SECONDS = '10'
    Confirm-Files $PSScriptRoot "$PSScriptRoot\$fullName-SHA256SUMS.txt"
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    foreach ($suffix in 'win64','win64-lite') {
        $folder = "$work\$suffix"
        [IO.Compression.ZipFile]::ExtractToDirectory("$PSScriptRoot\$fullName-$suffix.zip", $folder)
        Confirm-Files $folder "$folder\SHA256SUMS.txt"
        if ((Test-Path "$folder\vcruntime*.dll") -or !(Test-Path -LiteralPath "$folder\$exeName")) { throw 'Unexpected runtime layout' }
    }
    $full = "$work\win64"
    $lite = "$work\win64-lite"
    if ((Get-FileHash -LiteralPath "$full\$exeName").Hash -ne (Get-FileHash -LiteralPath "$lite\$exeName").Hash) { throw 'Different application binaries' }
    if ((Test-Path "$lite\ffmpeg.exe") -or (Test-Path "$lite\ffprobe.exe")) { throw 'Unexpected tools in Lite' }
    Invoke-OfflinePlayback $full 'Full'
    $liteMedia = "$work\Lite with tools"
    Copy-Item -LiteralPath $lite -Destination $liteMedia -Recurse
    foreach ($tool in 'ffmpeg.exe','ffprobe.exe','FFmpeg-LICENSE.txt') { Copy-Item -LiteralPath "$full\$tool" -Destination $liteMedia }
    foreach ($dll in (Get-ChildItem -LiteralPath $full -File -Filter '*.dll')) {
        Copy-Item -LiteralPath $dll.FullName -Destination $liteMedia
    }
    Invoke-OfflinePlayback $liteMedia 'LiteWithMedia'
    $location = "$env:LOCALAPPDATA\Programs\V-Rust\$Version"
    if (Test-Path $location) { throw 'Not a clean install' }
    $p = Start-Process -FilePath "$PSScriptRoot\$fullName-Setup-x64.exe" -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "Installer $($p.ExitCode)" }
    Confirm-Files $location "$full\SHA256SUMS.txt"
    $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "V-Rust $Version.lnk"
    if (!(Test-Path -LiteralPath $shortcut)) { throw 'No Start Menu link' }
    $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    if ($lnk.TargetPath -ne "$location\$exeName") { throw 'Wrong Start Menu link' }
    Write-Check 'Start Menu shortcut verified'
    Invoke-OfflinePlayback $location 'Installed'
    Set-Content -LiteralPath "$location\my-show.vrust" -Value 'keep'
    $p = Start-Process -FilePath "$location\Uninstall.exe" -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "Uninstaller $($p.ExitCode)" }
    for ($i=0; $i -lt 60 -and (Test-Path -LiteralPath "$location\$exeName"); $i++) { Start-Sleep -Milliseconds 500 }
    if ((Test-Path -LiteralPath "$location\$exeName") -or (Test-Path -LiteralPath $shortcut) -or
        (Test-Path -LiteralPath "$location\docs") -or (Get-Content -LiteralPath "$location\my-show.vrust") -ne 'keep') {
        throw 'Uninstall did not preserve exactly the user data'
    }
    Write-Check 'Uninstall removed the app and preserved the user project'
    if (Test-Path -LiteralPath "$PSScriptRoot\hall-ab.ps1") {
        Assert-IdleStudio 'Historical comparison'
        Write-Check 'Starting optional historical comparison'
        & "$PSScriptRoot\hall-ab.ps1" -Results $log -Candidate $Version
        Write-Check 'Historical comparison complete'
    }
    # Interactive launch checks run last. Leave the two test windows for
    # inspection in this disposable guest without affecting timed workloads.
    if ((Test-Path "$lite\ffmpeg.exe") -or (Test-Path "$lite\ffprobe.exe")) { throw 'Lite was modified' }
    Test-PlainLaunch $full 'Full'
    Test-PlainLaunch $lite 'Lite without tools'
    Write-Check 'PASS'
} catch {
    $_ | Out-String | Set-Content -LiteralPath "$log\failure.txt" -Encoding UTF8
    throw
}
