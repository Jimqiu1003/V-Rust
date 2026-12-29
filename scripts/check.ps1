param([switch]$Window)
$ErrorActionPreference='Stop'
Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
New-Item -ItemType Directory -Force target | Out-Null
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=30 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest -y target\FHD.mp4
if ($LASTEXITCODE) { throw 'FFmpeg fixture failed' }
$env:VRUST_FIXTURE=(Resolve-Path 'target\FHD.mp4').Path
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=25 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest -y target\FHD25.mp4
if ($LASTEXITCODE) { throw 'FFmpeg 25 fps fixture failed' }
$env:VRUST_FIXTURE_25=(Resolve-Path 'target\FHD25.mp4').Path
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=30000/1001 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest -y target\FHD2997.mp4
if ($LASTEXITCODE) { throw 'FFmpeg 29.97 fps fixture failed' }
$env:VRUST_FIXTURE_2997=(Resolve-Path 'target\FHD2997.mp4').Path
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=60000/1001 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest -y target\FHD5994.mp4
if ($LASTEXITCODE) { throw 'FFmpeg 59.94 fps fixture failed' }
$env:VRUST_FIXTURE_5994=(Resolve-Path 'target\FHD5994.mp4').Path
cargo test --locked --release -p stage-window
if ($LASTEXITCODE) { throw 'stage window tests failed' }
cargo fmt --all --check
if ($LASTEXITCODE) { throw 'fmt failed' }
$fixtureArgs = @()
# This optional regression uses a specific 12-slide deck supplied by the operator.
if (!$env:VRUST_PPT) { $fixtureArgs = @('--skip','opening_replay_and_offscreen_group') }
if (!$env:VRUST_FORMAT_DIR) { $fixtureArgs += @('--skip','extended_formats') }
if (!$env:VRUST_EMBEDDED_VIDEO) { $fixtureArgs += @('--skip','embedded_video_to_end') }
if (!$env:VRUST_RENDER_DIR) { $fixtureArgs += @('--skip','benchmark_rendered_deck','--skip','repeated_animation_prepare') }
cargo test --locked --release --all-targets -- --include-ignored --skip office_smoke --skip batch_import_timing @fixtureArgs --nocapture
if ($LASTEXITCODE) { throw 'tests failed' }
cargo test --locked --release --doc
if ($LASTEXITCODE) { throw 'doc test failed' }
cargo clippy --release --locked --all-targets -- -D warnings
if ($LASTEXITCODE) { throw 'Clippy failed' }
cargo build --release --locked
if ($LASTEXITCODE) { throw 'build failed' }
if ($Window) {
    # Re-encode the looped fixture so it keeps a clean CFR 30 fps index. A raw
    # `-c copy` stream loop leaves inconsistent avg_frame_rate/r_frame_rate
    # metadata, which would make the smoke run measure the fixture, not V-Rust.
    ffmpeg -hide_banner -loglevel error -stream_loop 10 -i target\FHD.mp4 -t 33 -r 30 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -b:a 128k -y target\long.mp4
    if ($LASTEXITCODE) { throw 'long fixture failed' }
    $env:VRUST_SAMPLE_SECONDS = '30'
    $p=Start-Process -FilePath (Resolve-Path 'target\release\v-rust.exe') -ArgumentList '--smoke','target\long.mp4' -WindowStyle Hidden -Wait -PassThru
    if ($p.ExitCode) { throw 'UI smoke failed' }
    Get-Content smoke.json
}
