param([string]$Compiler = "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe")
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$dist = if ($env:VRUST_DIST_DIR) { [IO.Path]::GetFullPath($env:VRUST_DIST_DIR) } else { Join-Path (Get-Location).Path 'dist' }
$bundle = "$dist\V-Rust-$version-win64"
$liteBundle = "$dist\V-Rust-$version-win64-lite"
$setup = "$dist\V-Rust-$version-Setup-x64.exe"
$liteZip = "$dist\V-Rust-$version-win64-lite.zip"
foreach ($file in @($setup,"$dist\V-Rust-$version-SHA256SUMS.txt")) {
    if (Test-Path -LiteralPath $file) { throw "Already exists: $file" }
}
if (!(Test-Path $Compiler)) { $Compiler = (Get-Command makensis.exe -ErrorAction Stop).Source }

Add-Type -AssemblyName System.IO.Compression.FileSystem
foreach ($dir in @($bundle, $liteBundle)) {
    & "$PSScriptRoot\check-docs.ps1" -Root $dir
    $zip = "$dir.zip"
    if (!(Test-Path -LiteralPath $zip -PathType Leaf)) { throw "Missing ZIP: $zip" }
    $prefix = (Resolve-Path -LiteralPath $dir).Path
    $expected = @{}
    Get-ChildItem -LiteralPath $prefix -Force -File -Recurse | ForEach-Object {
        $name = $_.FullName.Substring($prefix.Length + 1).Replace('\', '/')
        $expected[$name] = (Get-FileHash -LiteralPath $_.FullName).Hash
    }
    $sums = Join-Path $dir 'SHA256SUMS.txt'
    if (!(Test-Path $sums)) { throw "Missing checksum manifest: $sums" }
    $listed = @{}
    foreach ($line in (Get-Content $sums)) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $digest, $filename = $line -split '  ', 2
        if (!$filename -or !$expected.ContainsKey($filename) -or $filename -eq 'SHA256SUMS.txt' -or $listed.ContainsKey($filename)) {
            throw "Invalid or duplicate manifest entry: $filename"
        }
        $listed[$filename] = $true
        $actual = $expected[$filename]
        if ($actual -ne $digest) { throw "Checksum mismatch: $dir\$filename" }
    }
    if ($listed.Count -ne $expected.Count - 1) { throw "Files missing from manifest: $dir" }
    $archive = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $zip).Path)
    try {
        foreach ($entry in $archive.Entries) {
            $name = $entry.FullName
            if (!$expected.ContainsKey($name)) { throw "Unexpected ZIP entry: $name" }
            $stream = $entry.Open()
            try { $actual = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
            finally { $stream.Dispose() }
            if ($actual -ne $expected[$name]) { throw "ZIP mismatch: $name" }
            $expected.Remove($name)
        }
        if ($expected.Count) { throw "Files missing from ZIP: $zip" }
    } finally { $archive.Dispose() }
}

$runtime = & "$PSScriptRoot\media-runtime.ps1" -Directory $bundle
$options = @('/V2','/INPUTCHARSET','UTF8',"/DVERSION=$version","/DDIST_DIR=$dist")
if ($runtime.Contains('avcodec-63.dll')) { $options += '/DSHARED_MEDIA' }
& $Compiler @options scripts\setup.nsi
if ($LASTEXITCODE -or !(Test-Path $setup)) { throw 'NSIS build failed' }
$artifacts = @($setup, "$bundle.zip", $liteZip)
Get-FileHash -LiteralPath $artifacts -Algorithm SHA256 | ForEach-Object {
    "$($_.Hash.ToLower())  $(Split-Path -Leaf $_.Path)"
} | Set-Content "$dist\V-Rust-$version-SHA256SUMS.txt" -Encoding ascii
Get-Content "$dist\V-Rust-$version-SHA256SUMS.txt"
