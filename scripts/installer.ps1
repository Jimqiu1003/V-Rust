param([string]$Compiler = "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe")
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$bundle = "dist\V-Rust-$version-win64"
$liteBundle = "dist\V-Rust-$version-win64-lite"
$setup = "dist\V-Rust-$version-Setup-x64.exe"
$liteZip = "dist\V-Rust-$version-win64-lite.zip"
if (Test-Path $setup) { throw "Already exists: $setup" }
if (!(Test-Path $Compiler)) { $Compiler = (Get-Command makensis.exe -ErrorAction Stop).Source }

foreach ($dir in @($bundle, $liteBundle)) {
    $sums = Join-Path $dir 'SHA256SUMS.txt'
    if (!(Test-Path $sums)) { throw "Missing checksum manifest: $sums" }
    foreach ($line in (Get-Content $sums)) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $digest, $filename = $line -split '  ', 2
        $actual = (Get-FileHash -LiteralPath (Join-Path $dir $filename) -Algorithm SHA256).Hash.ToLower()
        if ($actual -ne $digest) { throw "Checksum mismatch: $dir\$filename" }
    }
}

& $Compiler /V2 /INPUTCHARSET UTF8 "/DVERSION=$version" scripts\setup.nsi
if ($LASTEXITCODE -or !(Test-Path $setup)) { throw 'NSIS build failed' }
$artifacts = @($setup, "$bundle.zip", $liteZip) | Where-Object { Test-Path $_ }
Get-FileHash -LiteralPath $artifacts -Algorithm SHA256 | ForEach-Object {
    "$($_.Hash.ToLower())  $(Split-Path -Leaf $_.Path)"
} | Set-Content "dist\V-Rust-$version-SHA256SUMS.txt" -Encoding ascii
Get-Content "dist\V-Rust-$version-SHA256SUMS.txt"
