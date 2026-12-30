# PowerShell 7. Both = Full + Sample CPU passes. Draw adds texture upload,
# egui and actual offscreen D3D11 draws on both committed versions.
# The rendered deck stays local. No slide or screenshot is published by this script.
param(
    [Parameter(Mandatory)][string]$RenderDir,
    [ValidateRange(1, 24)][int]$Rounds = 6,
    [ValidateSet('Full','Sample','Both','Draw')][string]$Mode = 'Both',
    [switch]$BuildOnly
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$baseline = 'c20d52dfc4cf1f9b2179018edaed700577e74840'
$render = (Resolve-Path -LiteralPath $RenderDir).Path
if (!(Test-Path -LiteralPath "$render\effects" -PathType Leaf)) { throw 'Missing rendered deck effects' }
$folder = (New-Item -ItemType Directory -Path "$repo\target\motion-ab-$([guid]::NewGuid())").FullName
$prev = "$folder\baseline"
$old = @{}
$effects = @{}
$signatures = @{}
$devices = @{}
foreach ($key in 'CARGO_TARGET_DIR','RUSTFLAGS','VRUST_RENDER_DIR','VRUST_MOTION_CAPTURE','VRUST_FULL_ANIMATION','VRUST_GPU') {
    $old[$key] = [Environment]::GetEnvironmentVariable($key)
}
function Build-Runner([string]$source, [string]$name) {
    Push-Location -LiteralPath $source
    try {
        # The two revisions use the same stage-gpu crate version. Never
        # share their Cargo output directories or reuse the other renderer.
        $cache = if ($name -eq 'baseline') { "$repo\target\ab-cache-0186" } else { $env:CARGO_TARGET_DIR }
        $artifacts = & cargo test --offline --locked --release --target x86_64-pc-windows-msvc --target-dir $cache --bin v-rust --no-run --message-format=json-render-diagnostics
        if ($LASTEXITCODE) { throw "Cannot build $name" }
        $exe = $artifacts | ForEach-Object { $_ | ConvertFrom-Json } |
            Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'v-rust' -and $_.executable } |
            Select-Object -Last 1 -ExpandProperty executable
        if (!$exe) { throw 'Missing benchmark executable' }
        Copy-Item -LiteralPath $exe -Destination "$folder\$name.exe"
    } finally { Pop-Location }
}
function Add-DrawPass([string]$Path, [bool]$Baseline) {
    # Only change the test function inside the two temporary git archives.
    $file = "$Path\src\motion.rs"
    $src = [IO.File]::ReadAllText($file)
    $test = $src.IndexOf('fn benchmark_rendered_deck()')
    if ($test -lt 0) { throw 'Deck test not found' }
    $setup = $src.IndexOf('let mut old = read("0");', $test)
    $timer = $src.IndexOf('let init = start.elapsed().as_micros();', $test)
    if ($setup -lt 0 -or $timer -le $setup) { throw 'Deck test changed' }
    $publish = if ($Baseline) {
        '*tex = Some(crate::media::texture(ctx, m.sample(t)));'
    } else {
        'let image = m.shared_frame(t); m.publish(ctx, tex, image); m.last = Some(Instant::now());'
    }
    $loop = @"
    if std::env::var_os("VRUST_FULL_ANIMATION").is_some() {
        let duration = m.scene.as_ref().map_or(cue.ms as u32, |s| s.duration);
        let (frames, elapsed, hash) = stage.measure(duration, |t, ctx, tex| { $publish });
        println!("DRAW {name} {:?} {init} {frames} {elapsed} {hash:016x}", cue.effect);
        old = next;
        continue;
    }
"@
    $setupCode = 'mod draw_pass { include!("motion-draw.rs"); } let mut stage = draw_pass::Stage::new(old.size);'
    $src = $src.Insert($timer + 'let init = start.elapsed().as_micros();'.Length, $loop)
    $src = $src.Insert($setup + 'let mut old = read("0");'.Length, $setupCode)
    [IO.File]::WriteAllText($file, $src)
    Copy-Item -LiteralPath "$PSScriptRoot\motion-draw.rs" -Destination "$Path\src\motion-draw.rs"
}
function Invoke-MotionPass([string]$scenario, [string]$name, [int]$round) {
    $prefix = "$folder\$scenario-$name-$round"
    $env:VRUST_FULL_ANIMATION = if ($scenario -ne 'Sample') { '1' } else { $null }
    if ($scenario -eq 'Draw') {
        $power = [System.Windows.Forms.SystemInformation]::PowerStatus
        [pscustomobject]@{
            At=(Get-Date -Format o); AC=$power.PowerLineStatus.ToString()
            Level=$power.BatteryLifePercent; Round=$round; Version=$name
        } | Export-Csv -LiteralPath "$folder\power.csv" -NoTypeInformation -Encoding utf8 -Append
    }
    $started = [DateTimeOffset]::UtcNow
    $proc = Start-Process -FilePath "$folder\$name.exe" -WindowStyle Hidden -PassThru -Wait -WorkingDirectory $folder -ArgumentList 'motion::tests::benchmark_rendered_deck','--exact','--ignored','--nocapture','--test-threads=1' -RedirectStandardOutput "$prefix.txt" -RedirectStandardError "$prefix.err"
    if ($proc.ExitCode -or ([DateTimeOffset]::UtcNow - $started).TotalSeconds -gt 180) { throw "Interrupted pass: $prefix" }
    $kind = if ($scenario -eq 'Draw') { 'DRAW' } elseif ($scenario -eq 'Full') { 'TRACK' } else { 'BENCH' }
    $rows = @(Get-Content -LiteralPath "$prefix.txt" | ForEach-Object {
        $line = $_ -replace '^test \S+ \.\.\. ', ''
        if ($line -match '^ADAPTER (.+)$') {
            $devices[$Matches[1]] = $true
        }
        if ($line -match "^$kind ") { $line }
    })
    if ($scenario -eq 'Draw' -and ($devices.Count -ne 1 -or !(Select-String -LiteralPath "$prefix.txt" -Pattern 'ADAPTER ' -Quiet))) {
        throw "Missing or mismatched adapter in $prefix"
    }
    if ($rows.Count -ne $expected) { throw "Expected $expected effects in $prefix, found $($rows.Count)" }
    $total = 0L
    $init = 0L
    $frames = 0
    foreach ($row in $rows) {
        $f = $row.Split(' ')
        $id = "$scenario-$($f[1])"
        $signature = if ($scenario -ne 'Sample') { "$($f[2]) $($f[4])" } else { $f[2] }
        if ($effects.ContainsKey($id) -and $effects[$id] -ne $signature) {
            throw "Effect or timeline changed in $prefix for $id"
        }
        $effects[$id] = $signature
        if ($scenario -eq 'Draw') {
            $key = "$name-$id"
            if ($f[6] -notmatch '^[a-f0-9]{16}$' -or ($signatures.ContainsKey($key) -and $signatures[$key] -ne $f[6])) {
                throw "Unstable offscreen readback in $prefix for $id"
            }
            $signatures[$key] = $f[6]
        }
        $init += [long]$f[3]
        if ($scenario -ne 'Sample') {
            $frames += [int]$f[4]
            $total += [long]$f[5] + 1000L * [long]$f[3]
        } else {
            $key = "$name-$($f[1])"
            if ($f[6] -notmatch '^[a-f0-9]+$' -or ($signatures.ContainsKey($key) -and $signatures[$key] -ne $f[6])) {
                throw "Invalid or non-repeatable pixel checksum in $prefix for $key"
            }
            $signatures[$key] = $f[6]
            $frames += 16
            $total += 1000L * [long]$f[4]
        }
    }
    $data = [pscustomobject]@{ Mode=$scenario; Round=$round; Version=$name; Effects=$rows.Count; Frames=$frames; InitUs=$init; MeasuredNs=$total }
    $data | Export-Csv -LiteralPath "$folder\passes.csv" -NoTypeInformation -Append -Encoding utf8
    Write-Host "$scenario $round $name $frames frames $([math]::Round($total / 1e6, 3)) ms"
}
try {
    Write-Host "Results $folder"
    $expected = @((Get-Content -LiteralPath "$render\effects") -split ',').Count - 1
    if ($expected -lt 1) {throw 'No effects in this deck'}
    $env:CARGO_TARGET_DIR = if ($old.CARGO_TARGET_DIR) { [IO.Path]::GetFullPath($old.CARGO_TARGET_DIR) } else { "$repo\target" }
    $env:RUSTFLAGS = "$($old.RUSTFLAGS) -C target-feature=+crt-static".Trim()
    if ($env:CARGO_ENCODED_RUSTFLAGS) { throw 'Encoded compiler flags override the build' }
    $env:VRUST_RENDER_DIR = $render
    $env:VRUST_MOTION_CAPTURE = $null
    & git -C $repo archive --format=zip --output="$folder\baseline.zip" $baseline
    if ($LASTEXITCODE) { throw 'Full repository history including 0.18.6 is required' }
    [IO.Compression.ZipFile]::ExtractToDirectory("$folder\baseline.zip",$prev)
    $candidate = $repo
    if ($Mode -eq 'Draw') {
        # Both releases must use the same adapter. 0.18.6 uses the system default.
        $env:VRUST_GPU = 'system'
        Add-Type -AssemblyName System.Windows.Forms
        $candidate = "$folder\candidate"
        & git -C $repo archive --format=zip --output="$folder\candidate.zip" HEAD
        if ($LASTEXITCODE) { throw 'Could not export HEAD' }
        [IO.Compression.ZipFile]::ExtractToDirectory("$folder\candidate.zip",$candidate)
        Add-DrawPass $prev $true
        Add-DrawPass $candidate $false
    } else {
        # Copy only the timed loop from the current test. Version 0.18.6
        # returned an owned image via sample(), before shared_frame existed.
        $current = [IO.File]::ReadAllText("$repo\src\motion.rs")
        $start = $current.IndexOf('if std::env::var_os("VRUST_FULL_ANIMATION")')
        $end = $current.IndexOf('if let Some(dir) = std::env::var_os("VRUST_MOTION_CAPTURE")', $start)
        if ($start -lt 0 -or $end -le $start) { throw 'Timing loop not found' }
        $block = $current.Substring($start,$end-$start).Replace('m.shared_frame(t)','m.sample(t)')
        $source = [IO.File]::ReadAllText("$prev\src\motion.rs")
        $anchor = $source.IndexOf('let mut hash = DefaultHasher::new();', $source.IndexOf('fn benchmark_rendered_deck()'))
        if ($anchor -lt 0) { throw 'Baseline harness missing' }
        [IO.File]::WriteAllText("$prev\src\motion.rs",$source.Insert($anchor,$block))
    }
    Build-Runner $prev 'baseline'
    Build-Runner $candidate 'candidate'
    $inputs = Get-ChildItem -LiteralPath $render -File | Where-Object { $_.Extension -in '.fx','.png' -or $_.Name -eq 'effects' }
    $inputs | Get-FileHash | Select-Object Hash, @{Name='File'; Expression={Split-Path -Leaf $_.Path}} | Export-Csv "$folder\inputs.csv" -NoTypeInformation
    if (!$BuildOnly) {
        $modes = if ($Mode -eq 'Both') { 'Full','Sample' } else { $Mode }
        foreach ($scenario in $modes) {
            for ($r=1; $r -le $Rounds; $r++) {
                $order = if ($r % 2) { 'baseline','candidate' } else { 'candidate','baseline' }
                foreach ($version in $order) { Invoke-MotionPass $scenario $version $r }
            }
        }
        $passes = Import-Csv -LiteralPath "$folder\passes.csv"
        foreach ($scenario in $modes) {
            $records = $passes | Where-Object Mode -eq $scenario
            if (@($effects.Keys | Where-Object { $_.StartsWith("$scenario-") }).Count -ne $expected) { throw 'Effect IDs differ' }
            if (@($records.Frames | Sort-Object -Unique).Count -ne 1) {throw 'Frame counts differ'}
            $a = ($records | Where-Object Version -eq baseline | Measure-Object MeasuredNs -Sum).Sum
            $b = ($records | Where-Object Version -eq candidate | Measure-Object MeasuredNs -Sum).Sum
            Write-Host "$scenario $Rounds pairs $([math]::Round($a/$b,3))x"
        }
        if ($modes -contains 'Sample') {
            if ($signatures.Count -ne 2 * $expected) { throw 'Missing pixel checksum' }
            $diff = @($signatures.Keys | Where-Object { $_.StartsWith('baseline-') } | Sort-Object | ForEach-Object {
                $id = $_.Substring('baseline-'.Length)
                [pscustomobject]@{ Id=$id; Effect=$effects["Sample-$id"]; Baseline=$signatures[$_]; Candidate=$signatures["candidate-$id"] }
            })
            $diff | Export-Csv -LiteralPath "$folder\pixels.csv" -NoTypeInformation -Encoding utf8
            Write-Host "Inspect changed pixels in pixels.csv: $(@($diff | Where-Object { $_.Baseline -ne $_.Candidate }).Id -join ', ')"
        }
    }
} finally {
    foreach ($entry in $old.GetEnumerator()) { [Environment]::SetEnvironmentVariable($entry.Key,$entry.Value) }
}
