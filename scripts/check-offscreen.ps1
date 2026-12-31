# Isolated D3D11 recording tests. No audience HWND, microphone or device output.
param([string]$Fixture,[string]$Destination,[switch]$LoopCheck)
$ErrorActionPreference='Stop'
$previous=@{}
foreach($name in 'APPDATA','LOCALAPPDATA','VRUST_NO_IMPORT_CACHE','VRUST_AUDIT_DIR','VRUST_4K_CHECK'){
    $previous[$name]=[Environment]::GetEnvironmentVariable($name,'Process')
}
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    if(!$Destination){ $Destination=Join-Path ([IO.Path]::GetTempPath()) ("vrust-offscreen-"+[guid]::NewGuid()) }
    $work=(New-Item -ItemType Directory -Path $Destination).FullName
    $profilePath=(New-Item -ItemType Directory -Path "$work\profile").FullName
    if($Fixture){
        Copy-Item -LiteralPath $Fixture -Destination "$work\FHD.mp4"
    } else {
        ffmpeg -v error -f lavfi -i testsrc2=size=1920x1080:rate=30 -f lavfi -i sine=frequency=440 -t 3 -c:v libx264 -threads:v 2 -preset veryfast -pix_fmt yuv420p -c:a aac "$work\FHD.mp4"
        if($LASTEXITCODE){ throw 'Cannot generate the offscreen recording fixture' }
    }
    $env:APPDATA=$env:LOCALAPPDATA=$profilePath
    $env:VRUST_AUDIT_DIR=$work
    $env:VRUST_NO_IMPORT_CACHE='1'
    $env:VRUST_4K_CHECK=$null
    Write-Host "Isolated evidence at $work"
    if($LoopCheck){
        python -B "$PSScriptRoot\check-sync.py" "$work\loop-source.mp4" --generate --fps 30 --seconds 3 --report "$work\loop-source.json"
        if($LASTEXITCODE){ throw 'Cannot generate or verify the clocked loop source' }
        cargo test --locked --offline --release --no-default-features --bin v-rust desktop::offscreen::audit_continuous_loop -- --exact --ignored --test-threads=1 --nocapture
        if($LASTEXITCODE){ throw 'Continuous loop recording failed' }
        python -B "$PSScriptRoot\check-sync.py" "$work\loop.mp4" --fps 30 --seconds 120 --report "$work\loop-sync.json"
        if($LASTEXITCODE){ throw 'Looped program verification failed' }
        return
    }
    cargo test --locked --offline --release --no-default-features --bin v-rust desktop::offscreen:: -- --ignored --test-threads=1 --nocapture --skip audit_continuous_loop
    if($LASTEXITCODE){ throw 'Offscreen recording scenario failed' }
    python -B "$PSScriptRoot\verify-offscreen.py" $work
    if($LASTEXITCODE){ throw 'Encoded program verification failed' }
} finally {
    foreach($name in $previous.Keys){ [Environment]::SetEnvironmentVariable($name,$previous[$name],'Process') }
    Pop-Location
}
