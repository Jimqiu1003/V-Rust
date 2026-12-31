param([switch]$Window,[switch]$Hardware)
$ErrorActionPreference='Stop'
Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
$targetBase = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$fixtures=(New-Item -ItemType Directory -Path "$targetBase\media-check-$([guid]::NewGuid())").FullName
Write-Host "Test media: $fixtures"
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=30 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest -y "$fixtures\FHD.mp4"
if ($LASTEXITCODE) { throw 'FFmpeg fixture failed' }
$env:VRUST_FIXTURE=(Resolve-Path "$fixtures\FHD.mp4").Path
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=25 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest -y "$fixtures\FHD25.mp4"
if ($LASTEXITCODE) { throw 'FFmpeg 25 fps fixture failed' }
$env:VRUST_FIXTURE_25=(Resolve-Path "$fixtures\FHD25.mp4").Path
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=30000/1001 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest -y "$fixtures\FHD2997.mp4"
if ($LASTEXITCODE) { throw 'FFmpeg 29.97 fps fixture failed' }
$env:VRUST_FIXTURE_2997=(Resolve-Path "$fixtures\FHD2997.mp4").Path
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=60000/1001 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -shortest -y "$fixtures\FHD5994.mp4"
if ($LASTEXITCODE) { throw 'FFmpeg 59.94 fps fixture failed' }
$env:VRUST_FIXTURE_5994=(Resolve-Path "$fixtures\FHD5994.mp4").Path
cargo test --locked --release -p stage-window -p stage-gpu --all-targets
if ($LASTEXITCODE) { throw 'stage tests failed' }
if ($Hardware) {
    ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=30 -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv "$fixtures\FHD709.mp4"
    if ($LASTEXITCODE) { throw 'FFmpeg BT.709 fixture failed' }
    $env:VRUST_FIXTURE_709=(Resolve-Path "$fixtures\FHD709.mp4").Path
    cargo test --locked --release -p stage-gpu -- hardware_video --ignored --test-threads=1 --nocapture
    if ($LASTEXITCODE) { throw 'hardware video failed' }
    & "$PSScriptRoot\check-offscreen.ps1" -Fixture $env:VRUST_FIXTURE
}
cargo fmt --all --check
if ($LASTEXITCODE) { throw 'fmt failed' }
$fixtureArgs = @()
# This optional regression uses a specific 12-slide deck supplied by the operator.
if (!$env:VRUST_PPT) { $fixtureArgs += @('--skip','opening_replay_and_offscreen_group') }
if (!$env:VRUST_FORMAT_DIR) { $fixtureArgs += @('--skip','extended_formats') }
if (!$env:VRUST_RENDER_DIR) { $fixtureArgs += @('--skip','benchmark_rendered_deck','--skip','repeated_animation_prepare') }
# Keep the clocked playback and import benchmarks out of the parallel suite.
# The gallery switches the UI language, which other tests can also observe.
cargo test --locked --release --all-targets -- --include-ignored --skip desktop::offscreen:: --skip resident_vs_paged_d3d11 --skip software_nv12_matches --skip office_smoke --skip batch_import_timing --skip render_studio_gallery --skip embedded_video_to_end --skip project::tests::documents::real_project_ @fixtureArgs --nocapture
if ($LASTEXITCODE) { throw 'tests failed' }
cargo test --locked --workspace --release --doc
if ($LASTEXITCODE) { throw 'doc test failed' }
cargo clippy --workspace --release --locked --all-targets -- -D warnings
if ($LASTEXITCODE) { throw 'Clippy failed' }
function Invoke-IsolatedTest([string]$Name) {
    cargo test --locked --release --bin v-rust -- $Name --ignored --exact --test-threads=1 --nocapture
    if ($LASTEXITCODE) { throw "Isolated test failed: $Name" }
}
if ($Hardware) {
    Invoke-IsolatedTest 'catalog::pictures::tests::resident_vs_paged_d3d11'
    Invoke-IsolatedTest 'engine::verify::software_nv12_matches_mf_seek_loop_and_rgb_retry'
}
if ($env:VRUST_UI_GALLERY) { Invoke-IsolatedTest 'studio_gallery::render_studio_gallery' }
if ($env:VRUST_TEST_PROJECT) {
    Invoke-IsolatedTest 'project::tests::documents::real_project_file_roundtrip_without_output'
    Invoke-IsolatedTest 'project::tests::documents::real_project_media_without_output'
}
if ($env:VRUST_BATCH_DIR) { Invoke-IsolatedTest 'project::tests::batch_import_timing' }
if ($env:VRUST_EMBEDDED_VIDEO) { Invoke-IsolatedTest 'deck::tests::embedded_video_to_end' }
cargo build --release --locked
if ($LASTEXITCODE) { throw 'build failed' }
if ($Window) {
    # Re-encode the looped fixture so it keeps a clean CFR 30 fps index. A raw
    # `-c copy` stream loop leaves inconsistent avg_frame_rate/r_frame_rate
    # metadata, which would make the smoke run measure the fixture, not V-Rust.
    ffmpeg -hide_banner -loglevel error -stream_loop 10 -i "$fixtures\FHD.mp4" -t 33 -r 30 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -b:a 128k -y "$fixtures\long.mp4"
    if ($LASTEXITCODE) { throw 'long fixture failed' }
    $env:VRUST_SAMPLE_SECONDS = '30'
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    if ($env:CARGO_BUILD_TARGET) { $target = Join-Path $target $env:CARGO_BUILD_TARGET }
    $p=Start-Process -FilePath (Resolve-Path "$target\release\v-rust.exe") -ArgumentList '--smoke',('"{0}\long.mp4"' -f $fixtures) -WindowStyle Hidden -Wait -PassThru
    if ($p.ExitCode) { throw 'UI smoke failed' }
    Get-Content smoke.json
}
