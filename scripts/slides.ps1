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
    $settings.ShowWithAnimation = -1
    if ($env:VR_LOOP -eq '1') { $settings.LoopUntilStopped = $true }
    if ($env:VR_SCREEN) {
        Add-Type -AssemblyName System.Windows.Forms
        $screens = [System.Windows.Forms.Screen]::AllScreens
        $n = [int]$env:VR_SCREEN
        if ($n -lt 1 -or $n -gt $screens.Length) { throw 'Invalid target display' }
        $target = $screens[$n - 1]
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class StagePlacement {
    [DllImport("user32.dll", SetLastError=true)]
    public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
}
'@
    }
    $settings.Run() | Out-Null
    $window = $pres.SlideShowWindow
    $view = $window.View
    if ($env:VR_SCREEN) {
        $handle = [IntPtr]([long]$window.HWND)
        if ($handle -eq [IntPtr]::Zero) { throw 'Office did not report a slide show window' }
        $b = $target.Bounds
        if ([System.Windows.Forms.Screen]::FromHandle($handle).DeviceName -ne $target.DeviceName) {
            if (![StagePlacement]::SetWindowPos($handle,[IntPtr]::Zero,$b.X,$b.Y,$b.Width,$b.Height,4)) {
                throw 'Cannot move slide show to stage'
            }
        }
        Start-Sleep -Milliseconds 200
        if ([System.Windows.Forms.Screen]::FromHandle($handle).DeviceName -ne $target.DeviceName) {
            throw 'Slide show is on the wrong monitor'
        }
    }
    $total = $pres.Slides.Count
    $first = [Math]::Max(1,[Math]::Min([int]$total,[int]$env:VR_FIRST))
    if ($first -gt 1) { $view.GotoSlide($first); Start-Sleep -Milliseconds 180 }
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
catch { Write-Output "error $($_.Exception.Message)" }
finally {
    try {
        if ($view) { $view.Exit() }
        if ($pres) { $pres.Close() }
        Write-Output "stopped"
    } catch { Write-Output "error exit-unconfirmed" }
    # Do not quit an Office instance shared with other presentations.
}
