# Run in a dedicated Windows PowerShell process inside an interactive desktop.
param([ValidateRange(1,2147483647)][int]$Mask = 15,
      [string]$Results = $PSScriptRoot,
      [string]$Candidate = '0.18.1')
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$root = (New-Item -ItemType Directory (Join-Path $Results ("results-" + (Get-Date -Format yyyyMMdd-HHmmss)))).FullName
function Write-ProgressLine([string]$Message) {
    $line = "$(Get-Date -Format o) $Message" + [Environment]::NewLine
    for ($retry = 0; ; $retry++) {
        try {
            [IO.File]::AppendAllText("$root\progress.txt", $line)
            break
        } catch [IO.IOException] {
            if ($retry -ge 10) { throw }
            Start-Sleep -Milliseconds 200
        }
    }
}
try {
Write-ProgressLine 'Checking inputs'
foreach ($line in Get-Content -LiteralPath .\SHA256SUMS.txt) {
    $hash, $name = $line -split '  ', 2
    if ((Get-FileHash -LiteralPath $name).Hash -ne $hash) { throw "Invalid file: $name" }
}
$hostInfo = Get-CimInstance Win32_ComputerSystem
$os = Get-CimInstance Win32_OperatingSystem
$cpu = Get-CimInstance Win32_Processor
$info = [ordered]@{
    OS = $os.Caption
    Build = $os.BuildNumber
    Model = $hostInfo.Model
    MemoryMiB = [math]::Round($hostInfo.TotalPhysicalMemory / 1MB)
    CPU = $cpu.Name
    LogicalProcessors = $hostInfo.NumberOfLogicalProcessors
    Mask = $Mask
    SystemVC = Test-Path "$env:SystemRoot\System32\vcruntime140.dll"
    Video = @(Get-CimInstance Win32_VideoController | Select-Object Name, DriverVersion)
}
$info | ConvertTo-Json -Depth 4 | Set-Content "$root\machine.json" -Encoding UTF8
if (($Mask.ToString() -eq '0') -or ([Convert]::ToString($Mask,2).Replace('0','').Length -ne 4)) {
    throw 'Choose exactly four logical processors.'
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$work = (New-Item -ItemType Directory (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))).FullName
foreach ($v in $Candidate, '0.18.0') {
    $folder = Join-Path $work $v
    Write-ProgressLine "Extracting $v"
    [IO.Compression.ZipFile]::ExtractToDirectory("$PSScriptRoot\V-Rust-$v-win64.zip", $folder)
    foreach ($line in Get-Content "$folder\SHA256SUMS.txt") {
        $hash, $file = $line -split '  ', 2
        if ((Get-FileHash -LiteralPath "$folder\$file").Hash -ne $hash) { throw "Invalid $v file: $file" }
    }
    if ($v -eq '0.18.0') {
        Copy-Item "$PSScriptRoot\baseline\vcruntime140.dll" $folder
    } elseif (Test-Path "$folder\vcruntime*.dll") { throw 'Unexpected app-local CRT' }
    Write-ProgressLine "$v exe $((Get-FileHash "$folder\V-Rust-$v.exe").Hash)"
}
# The historical baseline shipped standalone tools. When comparing to
# shared 9.1, put its verified app and CRT beside a second copy of the
# exact same pinned media files. Never change the extracted baseline.
$baseline = "$work\0.18.0"
if (Test-Path -LiteralPath "$work\$Candidate\avcodec-63.dll") {
    $paired = (New-Item -ItemType Directory -Path "$work\paired").FullName
    foreach ($file in 'V-Rust-0.18.0.exe','vcruntime140.dll') {
        Copy-Item -LiteralPath "$baseline\$file" -Destination $paired
    }
    $pinned = @(Get-Content -LiteralPath "$PSScriptRoot\ffmpeg-9.1-shared.sha256" -Encoding ASCII)
    if ($pinned.Count -ne 10) { throw 'Incomplete media manifest' }
    foreach ($line in $pinned) {
        $hash,$file = $line -split '  ',2
        if ($file -notmatch '^[a-zA-Z0-9.-]+$' -or (Get-FileHash -LiteralPath "$work\$Candidate\$file").Hash -ne $hash) {
            throw "Unverified media runtime: $file"
        }
        Copy-Item -LiteralPath "$work\$Candidate\$file" -Destination $paired
        if ((Get-FileHash -LiteralPath "$paired\$file").Hash -ne $hash) { throw "Mismatched $file" }
    }
    $baseline = $paired
    Write-ProgressLine 'Both arms use the verified FFmpeg 9.1 shared runtime'
}
foreach ($tool in 'ffmpeg.exe','ffprobe.exe') {
    if ((Get-FileHash "$baseline\$tool").Hash -ne (Get-FileHash "$work\$Candidate\$tool").Hash) { throw "Mismatched $tool" }
}
$self = Get-Process -Id $PID
$original = $self.ProcessorAffinity
try {
    $self.ProcessorAffinity = [IntPtr]$Mask
    foreach ($id in 'A1','B1','B2','A2','A3','B3') {
        $v = if ($id.StartsWith('A')) { '0.18.0' } else { $Candidate }
        $started = [DateTimeOffset]::UtcNow
        Write-ProgressLine "Starting $id $v"
        $d = (New-Item -ItemType Directory "$work\$id").FullName
        $env:TEMP = $env:TMP = $env:LOCALAPPDATA = $env:APPDATA = $d
        $env:VRUST_CORES = '4'
        $env:VRUST_BENCH_RESULT = "$d\report.json"
        $env:VRUST_BENCH_HEIGHT = '1080'
        $env:VRUST_BENCH_FPS = '30/1'
        $env:VRUST_BENCH_SECONDS = '10'
        $bin = if ($v -eq '0.18.0') { $baseline } else { "$work\$v" }
        $p = Start-Process -FilePath "$bin\V-Rust-$v.exe" -ArgumentList '--benchmark' -WorkingDirectory $d -WindowStyle Hidden -PassThru -RedirectStandardError "$root\$id.stderr.txt"
        if ($p.ProcessorAffinity.ToInt64() -ne $Mask) { $p.ProcessorAffinity = [IntPtr]$Mask }
        if ($p.ProcessorAffinity.ToInt64() -ne $Mask) { throw 'CPU mask mismatch' }
        Write-ProgressLine "$id PID $($p.Id) affinity $($p.ProcessorAffinity.ToInt64())"
        if (!$p.WaitForExit(180000)) { throw "Benchmark timeout: $id" }
        $p.Refresh()
        $wall = ([DateTimeOffset]::UtcNow - $started).TotalSeconds
        Write-ProgressLine "$id exited after $wall seconds"
        # WaitForExit may exclude time spent in standby on the host.
        if ($wall -gt 180 -or $wall -lt 0) { throw "Clock interruption or timeout: $id" }
        if (!(Test-Path $env:VRUST_BENCH_RESULT)) { throw "Missing benchmark report: $id" }
        Copy-Item $env:VRUST_BENCH_RESULT "$root\$id.json"
        $r = Get-Content -Encoding UTF8 -Raw $env:VRUST_BENCH_RESULT | ConvertFrom-Json
        if ($p.ExitCode -or $r.version -ne $v -or !$r.encoder_ok -or $r.output_height -ne 1080 -or $r.output_fps -ne '30' -or $r.seconds -ne 10) { throw "Invalid run: $id" }
        $row = [pscustomobject]@{ Run=$id; Version=$v; Adapter=$r.render.adapter; FirstMs=$r.first_ms; ReadbackMs=$r.render.readback_ms; Submitted=$r.submitted; Dropped=$r.dropped; Repeats=$r.encoder_repeats; Fallback=$r.software_fallback; Bytes=$r.recorded_bytes }
        $row | Export-Csv "$root\results.csv" -NoTypeInformation -Encoding UTF8 -Append
        $row | Format-Table -AutoSize
    }
} finally {
    $self.ProcessorAffinity = $original
}
Write-ProgressLine 'Complete'
} catch {
    $_ | Out-String | Set-Content "$root\error.txt" -Encoding UTF8
    throw
}
