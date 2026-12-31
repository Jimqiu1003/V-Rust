# Prepare a fresh offline test kit. Does not launch, stop, or modify any VM.
param([string]$BaselineKit)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$version = (Select-String -Path "$repo\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$dist = if ($env:VRUST_DIST_DIR) { [IO.Path]::GetFullPath($env:VRUST_DIST_DIR) } else { Join-Path $repo 'dist' }
$prefix = "V-Rust-$version"
$root = (New-Item -ItemType Directory -Path "$dist\Sandbox-$version-$([guid]::NewGuid())").FullName
$kit = (New-Item -ItemType Directory -Path "$root\Kit").FullName
$results = (New-Item -ItemType Directory -Path "$root\Results").FullName
$assets = @('win64.zip', 'win64-lite.zip', 'Setup-x64.exe') | ForEach-Object { "$prefix-$_" }
$manifest = "$prefix-SHA256SUMS.txt"
Copy-Item -LiteralPath "$dist\$manifest" -Destination $kit
$lines = @(Get-Content -LiteralPath "$kit\$manifest")
if ($lines.Count -ne $assets.Count) { throw 'Invalid release manifest' }
foreach ($file in $assets) {
    $hash = (Get-FileHash -LiteralPath "$dist\$file").Hash
    if ("$hash  $file" -notin $lines) { throw "Checksum failed: $file" }
    Copy-Item -LiteralPath "$dist\$file" -Destination $kit
}
Copy-Item -LiteralPath "$PSScriptRoot\sandbox-guest.ps1" -Destination $kit
# Optional 0.18.0 comparison. Supply a private, previously verified baseline
# kit with its own matching app-local runtime. Never install it in System32.
if ($BaselineKit) {
    $previous = (Resolve-Path -LiteralPath $BaselineKit).Path
    $baseline = (New-Item -ItemType Directory -Path "$kit\baseline").FullName
    foreach ($file in 'V-Rust-0.18.0-win64.zip','baseline\vcruntime140.dll') {
        $hash = (Get-FileHash -LiteralPath "$previous\$file").Hash
        $lines = @(Get-Content -LiteralPath "$previous\SHA256SUMS.txt") -replace '/', '\'
        if ("$hash  $file" -notin $lines) { throw "Historical checksum failed: $file" }
        Copy-Item -LiteralPath "$previous\$file" -Destination "$kit\$file"
    }
    Copy-Item -LiteralPath "$PSScriptRoot\hall-ab.ps1" -Destination $kit
    Copy-Item -LiteralPath "$PSScriptRoot\ffmpeg-9.1-shared.sha256" -Destination $kit
    $inputs = @(Get-ChildItem -LiteralPath $kit -File -Recurse)
    $inputs | ForEach-Object {
        $name = $_.FullName.Substring($kit.Length+1)
        "$((Get-FileHash -LiteralPath $_.FullName).Hash)  $name"
    } | Set-Content -LiteralPath "$kit\SHA256SUMS.txt" -Encoding ASCII
}
$config = @"
<Configuration>
  <VGpu>Enable</VGpu>
  <MemoryInMB>8192</MemoryInMB>
  <Networking>Disable</Networking>
  <ClipboardRedirection>Disable</ClipboardRedirection>
  <AudioInput>Disable</AudioInput>
  <VideoInput>Disable</VideoInput>
  <MappedFolders>
    <MappedFolder>
      <HostFolder>$([Security.SecurityElement]::Escape($kit))</HostFolder>
      <SandboxFolder>C:\HallKit</SandboxFolder>
      <ReadOnly>true</ReadOnly>
    </MappedFolder>
    <MappedFolder>
      <HostFolder>$([Security.SecurityElement]::Escape($results))</HostFolder>
      <SandboxFolder>C:\HallReports</SandboxFolder>
      <ReadOnly>false</ReadOnly>
    </MappedFolder>
  </MappedFolders>
  <LogonCommand>
    <Command>powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File C:\HallKit\sandbox-guest.ps1 -Version $version</Command>
  </LogonCommand>
</Configuration>
"@
[IO.File]::WriteAllText("$root\Verify.wsb", $config, [Text.UTF8Encoding]::new($false))
Write-Output "$root\Verify.wsb"
