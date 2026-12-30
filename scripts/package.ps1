# Build full and Lite portable Windows release folders and zips.
#
#   pwsh -NoProfile -File scripts\package.ps1
#
# Run scripts/build-portable.ps1 first.
# Produces:
#   dist\V-Rust-<version>-win64\             full offline package (FFmpeg + FFprobe)
#   dist\V-Rust-<version>-win64.zip
#   dist\V-Rust-<version>-win64-lite\        app only, uses existing FFmpeg/FFprobe
#   dist\V-Rust-<version>-win64-lite.zip
#
# Zips use .NET SmallestSize when available (PowerShell 7); Windows PowerShell
# falls back to Optimal. Both are far better than Compress-Archive -Fastest.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$name = "V-Rust-$version-win64"
$liteName = "V-Rust-$version-win64-lite"
$dist = Join-Path $root 'dist'
$out = Join-Path $dist $name
$liteOut = Join-Path $dist $liteName
$zip = Join-Path $dist "$name.zip"
$liteZip = Join-Path $dist "$liteName.zip"
foreach ($p in @($out, $liteOut, $zip, $liteZip)) {
    if (Test-Path $p) { throw "Package exists: $p" }
}

& "$PSScriptRoot\check-docs.ps1"
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$exe = Join-Path $target 'x86_64-pc-windows-msvc\release\v-rust.exe'
if (-not (Test-Path $exe)) { throw "release binary missing: $exe" }
& "$PSScriptRoot\check-runtime.ps1" -Binary $exe

function Copy-Docs([string]$dest) {
    $files = @(
        'README.md', 'README.en.md', 'CHANGELOG.md', 'LICENSE-MIT', 'LICENSE-APACHE',
        'THIRD_PARTY_NOTICES.md', 'CONTRIBUTING.md', 'SECURITY.md',
        'docs/OPERATOR.md', 'docs/PRESENTATIONS.md', 'docs/COMPARISON.md',
        'docs/HALL.md', 'docs/ARCHITECTURE.md', 'docs/TESTING.md',
        'docs/LITE.md', 'docs/ROADMAP.md', 'docs/Live-Show.html', "docs/releases/$version.md",
        'docs/assets/banner.svg', 'docs/assets/screenshot.png', 'docs/assets/console-en.png',
        'docs/assets/controls-zh.png', 'docs/assets/controls-en.png'
    )
    foreach ($doc in $files) {
        $path = Join-Path $dest $doc
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
        Copy-Item -LiteralPath $doc -Destination $path
    }
    & "$PSScriptRoot\check-docs.ps1" -Root $dest
}

function Write-Sums([string]$dest) {
    $destFull = (Resolve-Path -LiteralPath $dest).Path
    $sums = Get-ChildItem -LiteralPath $destFull -Recurse -File |
        Where-Object { $_.Name -ne 'SHA256SUMS.txt' } |
        Sort-Object FullName |
        ForEach-Object {
            $h = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLower()
            $rel = $_.FullName.Substring($destFull.Length + 1).Replace('\', '/')
            "$h  $rel"
        }
    $sums | Set-Content (Join-Path $destFull 'SHA256SUMS.txt') -Encoding ASCII
}

function Compress-Smallest([string]$srcDir, [string]$zipPath) {
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $srcFull = (Resolve-Path -LiteralPath $srcDir).Path
    $level = [System.IO.Compression.CompressionLevel]::Optimal
    if ([Enum]::GetNames([System.IO.Compression.CompressionLevel]) -contains 'SmallestSize') {
        $level = [System.IO.Compression.CompressionLevel]::SmallestSize
    }
    $archive = [System.IO.Compression.ZipFile]::Open($zipPath, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        Get-ChildItem -LiteralPath $srcFull -Recurse -File | Sort-Object FullName | ForEach-Object {
            $rel = $_.FullName.Substring($srcFull.Length + 1).Replace('\', '/')
            [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $_.FullName, $rel, $level)
        }
    } finally {
        $archive.Dispose()
    }
}

# Full package: self-contained offline runtime.
New-Item -ItemType Directory -Force -Path $out | Out-Null
Copy-Item $exe (Join-Path $out "V-Rust-$version.exe")
$media = if ($env:VRUST_MEDIA_DIR) { $env:VRUST_MEDIA_DIR } else {
    Get-ChildItem -LiteralPath $dist -Directory -Filter 'V-Rust-*-win64' | Where-Object {
        $_.FullName -ne $out -and (Test-Path (Join-Path $_.FullName 'FFmpeg-LICENSE.txt'))
    } | Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty FullName
}
if (!$media) { throw 'Set VRUST_MEDIA_DIR to the FFmpeg runtime directory' }
& "$PSScriptRoot\check-runtime.ps1" -Binary @("$media\ffmpeg.exe", "$media\ffprobe.exe")
foreach ($file in 'ffmpeg.exe', 'ffprobe.exe', 'FFmpeg-LICENSE.txt') {
    $src = Join-Path $media $file
    if (!(Test-Path $src)) { throw "missing runtime file: $src" }
    Copy-Item $src $out
}
Copy-Docs $out
Write-Sums $out
Compress-Smallest $out $zip

# Lite package: app + docs only. Expects FFmpeg/FFprobe beside the exe or on PATH.
New-Item -ItemType Directory -Force -Path $liteOut | Out-Null
Copy-Item $exe (Join-Path $liteOut "V-Rust-$version.exe")
Copy-Docs $liteOut
Write-Sums $liteOut
Compress-Smallest $liteOut $liteZip

Write-Output "full folder $out"
Write-Output "full zip    $zip ($([math]::Round((Get-Item $zip).Length / 1MB, 1)) MiB)"
Write-Output "lite folder $liteOut"
Write-Output "lite zip    $liteZip ($([math]::Round((Get-Item $liteZip).Length / 1MB, 1)) MiB)"
