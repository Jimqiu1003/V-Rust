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
#   VR_SCREEN       optional Windows display device name to run the show on
$ErrorActionPreference = 'Stop'
$file = $env:VR_FILE
if (-not $file -or -not (Test-Path -LiteralPath $file)) { Write-Output 'error missing-file'; exit 1 }

[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
function Get-ClickProgress($view) {
    # Older Office-compatible hosts may not expose the animation timeline.
    try {
        $index = $view.GetClickIndex()
        $count = $view.GetClickCount()
        if ($count -gt 0 -and $index -ge 0 -and $index -le $count) { return "$index $count" }
    } catch {}
    return ''
}

$app = $null
$hosts = @('PowerPoint.Application', 'KWPP.Application', 'WPP.Application')
if ($env:VR_POWERPOINT_ONLY -eq '1') { $hosts = @('PowerPoint.Application') }
foreach ($id in $hosts) {
    try { $app = New-Object -ComObject $id; break } catch { }
}
if (-not $app) { Write-Output 'error no-office'; exit 1 }

$pres = $null
$view = $null
$showProcess = $null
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
        # PrintWindow copies physical pixels. Measure the client area in the
        # same coordinate system even when the PowerShell host is DPI virtualized.
        if ($env:VR_CAPTURE) {
            Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class CaptureDpi {
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
}
'@
            try { [void][CaptureDpi]::SetThreadDpiAwarenessContext([IntPtr](-4)) } catch {}
        }
        Add-Type -AssemblyName System.Windows.Forms
        $screens = [System.Windows.Forms.Screen]::AllScreens
        if ($env:VR_CAPTURE) { $target = [System.Windows.Forms.Screen]::PrimaryScreen }
        else {
            $target = $screens | Where-Object { !$_.Primary -and $_.DeviceName -eq $env:VR_SCREEN }
            if (!$target) { throw 'External display unavailable' }
        }
        Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Drawing;
using System.Drawing.Imaging;
using System.Threading;
public static class StagePlacement {
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr window, out Rect bounds);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr window);
    static volatile bool stopping;
    static Thread captureThread;
    public static void StopCapture() {
        stopping = true;
        // Do not call Exit while the capture worker is inside PrintWindow.
        // Bound the wait because a stalled host must not block emergency stop.
        if (captureThread != null) captureThread.Join(180);
    }
    public static int WindowProcess(IntPtr window) {
        uint pid;
        GetWindowThreadProcessId(window, out pid);
        return (int)pid;
    }
    public static void Capture(IntPtr window, int width, int height) {
        uint pid;
        GetWindowThreadProcessId(window, out pid);
        Rect r;
        if (pid == 0 || !GetClientRect(window, out r) || r.right < 64 || r.bottom < 64)
            throw new Exception("Invalid presentation surface");
        // Remove topmost priority and place the show behind the operator.
        if (!SetWindowPos(window, new IntPtr(-2), 0,0,0,0, 19) ||
            !SetWindowPos(window, new IntPtr(1), 0,0,0,0, 19))
            throw new Exception("Cannot lower presentation window");
        var worker = new Thread(delegate() {
            try { SetThreadDpiAwarenessContext(new IntPtr(-4)); } catch (EntryPointNotFoundException) {}
            try {
                using (var pipe = Console.OpenStandardError())
                using (var full = new Bitmap(r.right, r.bottom, PixelFormat.Format32bppRgb))
                using (var frame = new Bitmap(width, height, PixelFormat.Format32bppRgb))
                using (var src = Graphics.FromImage(full))
                using (var dst = Graphics.FromImage(frame)) {
                    double scale = Math.Min((double)r.right/width, (double)r.bottom/height);
                    int w = (int)Math.Round(width*scale), h = (int)Math.Round(height*scale);
                    var area = new Rectangle(0,0,width,height);
                    var crop = new Rectangle((r.right-w)/2,(r.bottom-h)/2,w,h);
                    var bytes = new byte[4+width*height*4];
                    bytes[0]=86; bytes[1]=82; bytes[2]=70; bytes[3]=49;
                    var timer = new System.Diagnostics.Stopwatch();
                    while (!stopping) {
                        timer.Restart();
                        uint current;
                        Rect now;
                        GetWindowThreadProcessId(window, out current);
                        if (current != pid || IsIconic(window) || !IsWindowVisible(window) ||
                            !GetClientRect(window, out now) || now.right != r.right || now.bottom != r.bottom) return;
                        IntPtr dc = src.GetHdc();
                        try { if (!PrintWindow(window, dc, 3)) return; }
                        finally { src.ReleaseHdc(dc); }
                        dst.DrawImage(full, area, crop, GraphicsUnit.Pixel);
                        var data = frame.LockBits(area, ImageLockMode.ReadOnly, PixelFormat.Format32bppRgb);
                        try { Marshal.Copy(data.Scan0, bytes, 4, bytes.Length-4); }
                        finally { frame.UnlockBits(data); }
                        pipe.Write(bytes,0,bytes.Length);
                        Thread.Sleep(Math.Max(1, 33-(int)timer.ElapsedMilliseconds));
                    }
                }
            } catch (Exception) { /* Rust detects loss of the frame heartbeat. */ }
        });
        worker.IsBackground = true;
        captureThread = worker;
        worker.Start();
    }
    delegate bool Visitor(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Visitor visitor, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int size);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int left, top, right, bottom; }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out Rect rect);
    public static bool FullScreen(IntPtr window, int x, int y, int width, int height) {
        Rect r;
        return GetWindowRect(window, out r) && Math.Abs(r.left-x)<=2 && Math.Abs(r.top-y)<=2
            && Math.Abs(r.right-x-width)<=2 && Math.Abs(r.bottom-y-height)<=2;
    }
    public static IntPtr[] Shows(IntPtr owner, int wpp) {
        uint pid;
        GetWindowThreadProcessId(owner, out pid);
        var result = new System.Collections.Generic.List<IntPtr>();
        EnumWindows(delegate(IntPtr window, IntPtr data) {
            uint current;
            GetWindowThreadProcessId(window, out current);
            if (wpp > 0 && current == wpp && IsWindowVisible(window)) {
                Rect rect;
                if (GetWindowRect(window, out rect) && rect.right > rect.left && rect.bottom > rect.top)
                    result.Add(window);
            } else if (pid != 0 && current == pid) {
                var name = new System.Text.StringBuilder(256);
                GetClassName(window, name, name.Capacity);
                if (name.ToString() == "screenClass") result.Add(window);
            }
            return true;
        }, IntPtr.Zero);
        return result.ToArray();
    }
    [DllImport("user32.dll", SetLastError=true)]
    public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
}
'@
        $owner = [IntPtr]([long]$app.HWND)
        $wpp = 0
        if ($app.Path) {
            $exe = Join-Path $app.Path 'wpp.exe'
            $instances = @(Get-Process -Name wpp -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe })
            if ($instances.Count -eq 1) { $wpp = $instances[0].Id }
        }
        $existing = [StagePlacement]::Shows($owner, $wpp)
    }
    $settings.Run() | Out-Null
    $window = $pres.SlideShowWindow
    $view = $window.View
    if ($env:VR_SCREEN) {
        $handle = [IntPtr]([long]$window.HWND)
        # WPS can register as PowerPoint without exposing either HWND.
        # Only consider a new, monitor-sized window of the unique matching host.
        if ($handle -eq [IntPtr]::Zero) {
            Start-Sleep -Milliseconds 300
            for ($attempt = 0; $attempt -lt 20; $attempt++) {
                $newShows = @([StagePlacement]::Shows($owner, $wpp) | Where-Object {
                    if ($_ -in $existing) { return $false }
                    if (!$wpp) { return $true }
                    $bounds = [System.Windows.Forms.Screen]::FromHandle($_).Bounds
                    return [StagePlacement]::FullScreen($_, $bounds.X, $bounds.Y, $bounds.Width, $bounds.Height)
                })
                if ($newShows.Count -gt 1) { throw 'Ambiguous slide show window' }
                if ($newShows.Count -eq 1) { $handle = $newShows[0]; break }
                Start-Sleep -Milliseconds 50
            }
            if ($handle -eq [IntPtr]::Zero) { throw 'Office did not report a slide show window' }
        }
        # Keep a handle to the actual slideshow host, never a process chosen
        # by name. Some hosts terminate on Exit before Close can acknowledge it.
        try {
            $showProcess = [Diagnostics.Process]::GetProcessById([StagePlacement]::WindowProcess($handle))
            [void]$showProcess.Handle
        } catch { $showProcess = $null }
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
    if ($view.Slide.SlideIndex -ne $first) { throw 'Office did not reach the requested slide' }
    if ($env:VR_CAPTURE) {
        $dims = $env:VR_CAPTURE.Split('x')
        [StagePlacement]::Capture($handle,[int]$dims[0],[int]$dims[1])
    }
    Write-Output "ready $total $($view.Slide.SlideIndex) $(Get-ClickProgress $view)"

    while ($true) {
        $line = [Console]::In.ReadLine()
        if ($null -eq $line) { break }
        $line = $line.Trim()
        if ($line -eq '') { continue }
        if ($line -eq 'stop') { break }
        # The idle size query also runs during a stationary slide. Abort
        # outside the recoverable navigation catch so finally closes the show.
        if ($env:VR_SCREEN -and !$env:VR_CAPTURE) {
            $current = [System.Windows.Forms.Screen]::FromHandle($handle)
            if ($current.Primary -or $current.DeviceName -ne $env:VR_SCREEN -or !$current.Bounds.Equals($b)) {
                throw 'External presentation display changed'
            }
        }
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
            if (!$idx) { throw 'No active slide' }
            Write-Output "page $idx $total $(Get-ClickProgress $view)"
        }
        catch {
            if ($null -eq $pres.SlideShowWindow) { $view = $null; break }
            Write-Output "error $($_.Exception.Message)"
        }
    }
}
catch { Write-Output "error $($_.Exception.Message)" }
finally {
    if ($env:VR_CAPTURE -and ("StagePlacement" -as [type])) { [StagePlacement]::StopCapture() }
    $closed = $true
    try { if ($view -and $pres.SlideShowWindow) { $view.Exit() } } catch { $closed = $false }
    if ($pres) {
        for ($attempt=0; $attempt -lt 5; $attempt++) {
            try { $pres.Close(); break } catch {
                if ($attempt -eq 4) { $closed = $false }
                Start-Sleep -Milliseconds 150
            }
        }
    }
    if ($showProcess) {
        if (!$closed) {
            try {
                # A disconnected COM object alone is not proof of shutdown.
                $closed = $showProcess.WaitForExit(200) -and [StagePlacement]::WindowProcess($handle) -eq 0
            } catch { $closed = $false }
        }
        $showProcess.Dispose()
    }
    if ($closed) { Write-Output "stopped" } else { Write-Output "error exit-unconfirmed" }
    # Do not quit an Office instance shared with other presentations.
}
