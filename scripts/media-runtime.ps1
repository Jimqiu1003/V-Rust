# Resolve an offline toolchain before creating the versioned release directory.
# Keep the legacy standalone pair available for older offline build hosts.
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $Directory).ProviderPath
$tools = @('ffmpeg.exe', 'ffprobe.exe')
$license = Join-Path $root 'FFmpeg-LICENSE.txt'
if (!(Test-Path -LiteralPath $license -PathType Leaf)) {
    $license = Join-Path (Split-Path -Parent $root) 'LICENSE'
}
$dlls = @(Get-ChildItem -LiteralPath $root -File -Filter '*.dll' |
    Where-Object { $_.Name -match '^(?:av(?:codec|device|filter|format|util)|sw(?:resample|scale)|postproc)-\d+\.dll$' })
$manifest = @{}
foreach ($line in (Get-Content -LiteralPath "$PSScriptRoot\ffmpeg-9.1-shared.sha256" -Encoding ascii)) {
    $digest, $file = $line -split '  ', 2
    if ($digest -notmatch '^[a-f0-9]{64}$' -or $file -notmatch '^[a-zA-Z0-9.-]+$' -or $manifest.ContainsKey($file)) {
        throw 'Malformed shared runtime manifest'
    }
    $manifest[$file] = $digest
}
$inputs = [ordered]@{'FFmpeg-LICENSE.txt' = $license}
$shared = $dlls.Count -gt 0
foreach ($tool in $tools) {
    $src = Join-Path $root $tool
    $inputs[$tool] = $src
    if ((Get-FileHash -LiteralPath $src -Algorithm SHA256).Hash -eq $manifest[$tool]) { $shared = $true }
}
if ($shared) {
    foreach ($dll in $dlls) {
        if (!$manifest.ContainsKey($dll.Name)) { throw "Unexpected media library $($dll.Name)" }
    }
    foreach ($name in $manifest.Keys) {
        if (!$inputs.Contains($name)) { $inputs[$name] = Join-Path $root $name }
    }
    foreach ($name in $inputs.Keys) {
        if ((Get-FileHash -LiteralPath $inputs[$name] -Algorithm SHA256).Hash -ne $manifest[$name]) {
            throw "Expected unmodified FFmpeg 9.1 full shared files. Mismatch in $name"
        }
    }
} elseif (!(Test-Path -LiteralPath $license -PathType Leaf)) {
    throw 'FFmpeg-LICENSE.txt is required'
}
$binaries = @($inputs.Values | Where-Object { $_ -match '\.(exe|dll)$' })
& "$PSScriptRoot\check-runtime.ps1" -Binary $binaries -CheckMediaImports
$inputs
