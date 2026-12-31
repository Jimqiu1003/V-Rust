# Use an explicit target so static CRT flags do not affect host proc macros.
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
$oldFlags = $env:RUSTFLAGS
$oldLto = $env:CARGO_PROFILE_RELEASE_LTO
$oldUnits = $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS
try {
    if ($env:CARGO_ENCODED_RUSTFLAGS) { throw 'Encoded Rust flags override the portable build' }
    $env:RUSTFLAGS = "$oldFlags -C target-feature=+crt-static".Trim()
    # Only distribution builds spend the extra link time on whole-program LTO.
    $env:CARGO_PROFILE_RELEASE_LTO='fat'
    $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS='1'
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    cargo build --locked --release --no-default-features --target x86_64-pc-windows-msvc --target-dir $target
    if ($LASTEXITCODE) { throw 'Portable build failed' }
    & "$PSScriptRoot\check-runtime.ps1" -Binary "$target\x86_64-pc-windows-msvc\release\v-rust.exe"
} finally {
    $env:RUSTFLAGS = $oldFlags
    $env:CARGO_PROFILE_RELEASE_LTO=$oldLto
    $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS=$oldUnits
    Pop-Location
}
