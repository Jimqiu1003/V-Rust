# Run in a dedicated Windows PowerShell process inside an interactive desktop.
param([ValidateRange(1,2147483647)][int]$Mask = 15)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$root = (New-Item -ItemType Directory ("results-" + (Get-Date -Format yyyyMMdd-HHmmss))).FullName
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
    Video = @(Get-CimInstance Win32_VideoController | Select-Object Name, DriverVersion)
}
$info | ConvertTo-Json -Depth 4 | Set-Content "$root\machine.json" -Encoding UTF8
if (($Mask.ToString() -eq '0') -or ([Convert]::ToString($Mask,2).Replace('0','').Length -ne 4)) {
    throw 'Choose exactly four logical processors.'
}
$self = Get-Process -Id $PID
$original = $self.ProcessorAffinity
try {
    $self.ProcessorAffinity = [IntPtr]$Mask
    foreach ($id in 'A1','B1','B2','A2','A3','B3') {
        $v = if ($id.StartsWith('A')) { '0.18.0' } else { '0.18.1-dev.2' }
        $d = (New-Item -ItemType Directory "$root\$id").FullName
        $env:TEMP = $env:TMP = $env:LOCALAPPDATA = $env:APPDATA = $d
        $env:VRUST_CORES = '4'
        $env:VRUST_BENCH_RESULT = "$d\report.json"
        $env:VRUST_BENCH_HEIGHT = '1080'
        $env:VRUST_BENCH_FPS = '30/1'
        $env:VRUST_BENCH_SECONDS = '10'
        $p = Start-Process -FilePath "$PSScriptRoot\V-Rust-$v.exe" -ArgumentList '--benchmark' -WorkingDirectory $d -WindowStyle Hidden -PassThru
        if ($p.ProcessorAffinity.ToInt64() -ne $Mask) { $p.ProcessorAffinity = [IntPtr]$Mask }
        if ($p.ProcessorAffinity.ToInt64() -ne $Mask) { throw 'CPU mask mismatch' }
        if (!$p.WaitForExit(180000)) { throw "Benchmark timeout: $id" }
        $r = Get-Content -Encoding UTF8 -Raw $env:VRUST_BENCH_RESULT | ConvertFrom-Json
        if ($p.ExitCode -or $r.version -ne $v -or !$r.encoder_ok -or $r.output_height -ne 1080 -or $r.output_fps -ne '30' -or $r.seconds -ne 10) { throw "Invalid run: $id" }
        $row = [pscustomobject]@{ Run=$id; Version=$v; Adapter=$r.render.adapter; FirstMs=$r.first_ms; ReadbackMs=$r.render.readback_ms; Submitted=$r.submitted; Dropped=$r.dropped; Repeats=$r.encoder_repeats; Fallback=$r.software_fallback; Bytes=$r.recorded_bytes }
        $row | Export-Csv "$root\results.csv" -NoTypeInformation -Encoding UTF8 -Append
        $row | Format-Table -AutoSize
    }
} finally {
    $self.ProcessorAffinity = $original
}
Write-Output $root
