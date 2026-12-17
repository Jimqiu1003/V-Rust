# Build the portable Windows release folder and zip.
#
#   powershell -NoProfile -Command "& { . .\scripts\package.ps1 }"
#
# Expects a release build already present in target\x86_64-pc-windows-msvc\release. Produces
# dist\V-Rust-<version>-win64\ and the matching .zip.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$name = "V-Rust-$version-win64"
$dist = Join-Path $root 'dist'
$out = Join-Path $dist $name
if ((Test-Path $out) -or (Test-Path "$out.zip")) { throw "Package exists: $out" }
New-Item -ItemType Directory -Force -Path $out | Out-Null

$exe = Join-Path $root 'target\x86_64-pc-windows-msvc\release\v-rust.exe'
if (-not (Test-Path $exe)) { throw "release binary missing: $exe" }
Copy-Item $exe (Join-Path $out "V-Rust-$version.exe")

# Runtime pieces the app looks for beside itself.
$media = if ($env:VRUST_MEDIA_DIR) { $env:VRUST_MEDIA_DIR } else {
    Get-ChildItem -LiteralPath $dist -Directory -Filter 'V-Rust-*-win64' | Where-Object {
        $_.FullName -ne $out -and (Test-Path (Join-Path $_.FullName 'FFmpeg-LICENSE.txt'))
    } | Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty FullName
}
if (!$media) { throw 'Set VRUST_MEDIA_DIR to the FFmpeg runtime directory' }
if (Test-Path (Join-Path $media 'ffmpeg.exe')) {
    Copy-Item (Join-Path $media 'ffmpeg.exe') $out
    Copy-Item (Join-Path $media 'ffprobe.exe') $out
    Copy-Item (Join-Path $media 'FFmpeg-LICENSE.txt') $out
}
else {
    throw 'ffmpeg.exe not found in the previous dist; the package will need FFmpeg on PATH'
}

foreach ($doc in 'README.md', 'CHANGELOG.md', 'LICENSE-MIT', 'LICENSE-APACHE', 'THIRD_PARTY_NOTICES.md') {
    if (Test-Path $doc) { Copy-Item $doc $out }
}

# Checksums over everything shipped.
$sums = Get-ChildItem $out -File | Where-Object { $_.Name -ne 'SHA256SUMS.txt' } | ForEach-Object {
    $h = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower()
    "$h  $($_.Name)"
}
$sums | Set-Content (Join-Path $out 'SHA256SUMS.txt') -Encoding ASCII

$zip = Join-Path $dist "$name.zip"

Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zip -CompressionLevel Fastest

$sizeMb = [math]::Round((Get-Item $zip).Length / 1MB, 1)
Write-Output "folder $out"
Write-Output "zip    $zip ($sizeMb MB)"
Get-ChildItem $out -File | Sort-Object Length -Descending |
    ForEach-Object { Write-Output ("  {0,8:N1} MB  {1}" -f ($_.Length / 1MB), $_.Name) }
