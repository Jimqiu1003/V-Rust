param([switch]$Window)
$ErrorActionPreference='Stop'
Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
New-Item -ItemType Directory -Force target | Out-Null
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=30 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest -y target\FHD.mp4
if ($LASTEXITCODE) { throw 'FFmpeg fixture failed' }
$env:VRUST_FIXTURE=(Resolve-Path 'target\FHD.mp4').Path
cargo fmt --check
if ($LASTEXITCODE) { throw 'fmt failed' }
cargo test --locked --release --all-targets -- --include-ignored --skip office_smoke --nocapture
if ($LASTEXITCODE) { throw 'tests failed' }
cargo test --locked --release --doc
if ($LASTEXITCODE) { throw 'doc test failed' }
cargo clippy --release --locked --all-targets -- -D warnings
if ($LASTEXITCODE) { throw 'Clippy failed' }
cargo build --release --locked
if ($LASTEXITCODE) { throw 'build failed' }
if ($Window) {
    ffmpeg -hide_banner -loglevel error -stream_loop 10 -i target\FHD.mp4 -c copy -y target\long.mp4
    if ($LASTEXITCODE) { throw 'long fixture failed' }
    $env:VRUST_SAMPLE_SECONDS = '30'
    $p=Start-Process -FilePath (Resolve-Path 'target\release\v-rust.exe') -ArgumentList '--smoke','target\long.mp4' -WindowStyle Hidden -Wait -PassThru
    if ($p.ExitCode) { throw 'UI smoke failed' }
    Get-Content smoke.json
}
