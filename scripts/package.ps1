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
$dist = if ($env:VRUST_DIST_DIR) { [IO.Path]::GetFullPath($env:VRUST_DIST_DIR) } else { Join-Path $root 'dist' }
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
if ((Get-Item -LiteralPath $exe).VersionInfo.FileVersion -ne $version) { throw "Stale release binary: $exe" }
& "$PSScriptRoot\check-runtime.ps1" -Binary $exe

function Copy-Docs([string]$dest) {
    $files = @(
        'README.md', 'README.en.md', 'CHANGELOG.md', 'LICENSE-MIT', 'LICENSE-APACHE',
        'THIRD_PARTY_NOTICES.md', 'CONTRIBUTING.md', 'SECURITY.md',
        'docs/OPERATOR.md', 'docs/PRESENTATIONS.md', 'docs/COMPARISON.md',
        'docs/HALL.md', 'docs/ARCHITECTURE.md', 'docs/TESTING.md',
        'docs/LITE.md', 'docs/ROADMAP.md', 'docs/Live-Show.html', 'docs/releases/0.18.9.md', 'docs/releases/0.19.0.md',
        'docs/releases/0.19.1.md', "docs/releases/$version.md", 'docs/PROJECTS.md', 'docs/project-v1.schema.json',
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

# Validate the media runtime before committing to the versioned directory.
$media = if ($env:VRUST_MEDIA_DIR) { $env:VRUST_MEDIA_DIR } else {
    Get-ChildItem -LiteralPath $dist -Directory -Filter 'V-Rust-*-win64' | Where-Object {
        $_.FullName -ne $out -and (Test-Path (Join-Path $_.FullName 'FFmpeg-LICENSE.txt'))
    } | Sort-Object -Property @{Expression={ Test-Path -LiteralPath (Join-Path $_.FullName 'avcodec-63.dll') };Descending=$true},
        @{Expression='LastWriteTime';Descending=$true} | Select-Object -First 1 -ExpandProperty FullName
}
if (!$media) { throw 'Set VRUST_MEDIA_DIR to the FFmpeg runtime directory' }
$runtime = & "$PSScriptRoot\media-runtime.ps1" -Directory $media
if (!$runtime.Contains('avcodec-63.dll')) {
    Write-Warning 'Using the legacy standalone FFmpeg pair. Set VRUST_MEDIA_DIR to the full shared 9.1 bin folder to reduce offline size.'
}
New-Item -ItemType Directory -Path $out | Out-Null
Copy-Item -LiteralPath $exe -Destination (Join-Path $out "V-Rust-$version.exe")
foreach ($file in $runtime.Keys) {
    Copy-Item -LiteralPath $runtime[$file] -Destination (Join-Path $out $file)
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

function Write-PackageFootprint([string]$directory, [string]$archive, [string]$kind) {
    $items = @(Get-ChildItem -LiteralPath $directory -File -Recurse)
    $app = (Get-Item -LiteralPath (Join-Path $directory "V-Rust-$version.exe")).Length
    $total = ($items | Measure-Object -Property Length -Sum).Sum
    $mediaBytes = 0L
    foreach ($item in $items) {
        if ($item.Name -in @('ffmpeg.exe','ffprobe.exe') -or $item.Extension -eq '.dll') {
            $mediaBytes += $item.Length
        }
    }
    $contents = [IO.Compression.ZipFile]::OpenRead($archive)
    try {
        if ($items.Count -ne $contents.Entries.Count -or
            $total -ne ($contents.Entries | Measure-Object -Property Length -Sum).Sum) {
            throw "Inconsistent unpacked size for $archive"
        }
    } finally {
        $contents.Dispose()
    }
    $other = $total - $mediaBytes - $app
    Write-Output "$kind unpacked bytes $total (app $app, media $mediaBytes, other $other)"
}
Write-PackageFootprint $out $zip 'full'
Write-PackageFootprint $liteOut $liteZip 'lite'
Write-Output "full folder $out"
Write-Output "full zip    $zip ($([math]::Round((Get-Item $zip).Length / 1MB, 1)) MiB)"
Write-Output "lite folder $liteOut"
Write-Output "lite zip    $liteZip ($([math]::Round((Get-Item $liteZip).Length / 1MB, 1)) MiB)"
