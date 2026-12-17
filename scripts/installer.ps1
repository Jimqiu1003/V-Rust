param([string]$Compiler = "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe")
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$bundle = "dist\V-Rust-$version-win64"
$setup = "dist\V-Rust-$version-Setup-x64.exe"
if (Test-Path $setup) { throw "Already exists: $setup" }
if (!(Test-Path $Compiler)) { $Compiler = (Get-Command makensis.exe -ErrorAction Stop).Source }
foreach ($line in (Get-Content "$bundle\SHA256SUMS.txt")) {
    $digest,$filename=$line -split '  ',2
    if ((Get-FileHash -LiteralPath "$bundle\$filename").Hash -ne $digest) { throw "Checksum mismatch: $filename" }
}
& $Compiler /V2 /INPUTCHARSET UTF8 "/DVERSION=$version" scripts\setup.nsi
if ($LASTEXITCODE -or !(Test-Path $setup)) { throw 'NSIS build failed' }
Get-FileHash -LiteralPath $setup,"$bundle.zip" | ForEach-Object {
    "$($_.Hash.ToLower())  $(Split-Path -Leaf $_.Path)"
} | Set-Content "dist\V-Rust-$version-SHA256SUMS.txt" -Encoding ascii
Get-Content "dist\V-Rust-$version-SHA256SUMS.txt"
