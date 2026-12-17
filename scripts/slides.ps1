# Resident PowerPoint slideshow host.
#
# Reads one command per line on stdin and drives a live slideshow through COM.
# Kept resident because starting PowerShell per keystroke costs ~500 ms, which
# is unusable for page turns during a show.
#
# Commands, one per line:
#   next            advance one animation step, then one slide
#   prev            step back
#   goto <n>        jump to slide n (1 based)
#   size            print "slides <total> <current>"
#   stop            end the show and quit
#
# Environment:
#   VR_FILE         absolute path of the .ppt/.pptx/.ppsx
#   VR_SCREEN       optional 1-based display index to run the show on
$ErrorActionPreference = 'Stop'
$file = $env:VR_FILE
if (-not $file -or -not (Test-Path -LiteralPath $file)) { Write-Output 'error missing-file'; exit 1 }

$app = $null
$hosts = @('PowerPoint.Application', 'KWPP.Application', 'WPP.Application')
if ($env:VR_POWERPOINT_ONLY -eq '1') { $hosts = @('PowerPoint.Application') }
foreach ($id in $hosts) {
    try { $app = New-Object -ComObject $id; break } catch { }
}
if (-not $app) { Write-Output 'error no-office'; exit 1 }

$pres = $null
$view = $null
try {
    $auto = $app.AutomationSecurity
    try {
        $app.AutomationSecurity = 3          # disable macros before touching the file
        $pres = $app.Presentations.Open($file, -1, 0, 0)   # read only, no title, no window
    }
    finally { if ($null -ne $auto) { $app.AutomationSecurity = $auto } }

    $settings = $pres.SlideShowSettings
    $settings.ShowScrollbar = $false
    if ($env:VR_LOOP -eq '1') { $settings.LoopUntilStopped = $true }
    if ($env:VR_SCREEN) {
        try { $settings.DisplaySetting = [int]$env:VR_SCREEN } catch { }
    }
    $settings.Run() | Out-Null
    $view = $pres.SlideShowWindow.View
    $total = $pres.Slides.Count
    Write-Output "ready $total $($view.Slide.SlideIndex)"

    while ($true) {
        $line = [Console]::In.ReadLine()
        if ($null -eq $line) { break }
        $line = $line.Trim()
        if ($line -eq '') { continue }
        if ($line -eq 'stop') { break }
        try {
            switch -regex ($line) {
                '^next$' { $view.Next() }
                '^prev$' { $view.Previous() }
                '^goto\s+(\d+)$' { $view.GotoSlide([int]$Matches[1]); Start-Sleep -Milliseconds 180 }
                '^size$' { }
                default { }
            }
            $idx = 0
            try { $idx = $view.Slide.SlideIndex } catch { $idx = $view.CurrentShowPosition }
            Write-Output "page $idx $total"
        }
        catch {
            Write-Output "error $($_.Exception.Message)"
        }
    }
}
finally {
    try {
        if ($view) { $view.Exit() }
        if ($pres) { $pres.Close() }
        Write-Output "stopped"
    } catch { Write-Output "error exit-unconfirmed" }
    # Do not quit an Office instance shared with other presentations.
}
