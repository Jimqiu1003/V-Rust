//! Live PowerPoint slideshow host.
//!
//! `forbid(unsafe_code)` rules out calling COM or WGC from here, so the same
//! bridge the static exporter uses drives a *resident* PowerShell process that
//! owns the slideshow. Resident because starting PowerShell per keystroke costs
//! about half a second, which is unusable for page turns.
//!
//! This host gives what a static PNG export cannot: real animations, real
//! transitions, embedded video and audio, and Office's own fonts. The engine
//! can also receive the show client area over a separate binary pipe.
mod session;
use crossbeam_channel::{Receiver, bounded};
pub use session::Office;
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    thread,
};

/// Whether a path is a presentation Office can run natively.
///
/// `.pdf` is deliberately excluded: it renders through a different path and has
/// no animation steps to drive.
pub fn is_presentation(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ppt" | "pptx" | "pps" | "ppsx" | "pptm" | "ppsm" | "odp" | "dps"
    )
}

/// Latest frame with its arrival time, independent of the UI refresh rate.
pub struct Capture {
    frames: Receiver<(std::time::Instant, eframe::egui::ColorImage)>,
    last: Option<std::time::Instant>,
    waiting_since: Option<std::time::Instant>,
}

fn read_frame(
    reader: &mut impl std::io::Read,
    size: [usize; 2],
    bytes: &mut [u8],
) -> Option<eframe::egui::ColorImage> {
    let mut tag = [0; 4];
    reader.read_exact(&mut tag).ok()?;
    if &tag != b"VRF1" {
        return None;
    }
    reader.read_exact(bytes).ok()?;
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    Some(eframe::egui::ColorImage::from_rgba_premultiplied(
        size, bytes,
    ))
}

impl Capture {
    fn start(mut pipe: std::process::ChildStderr, size: [usize; 2]) -> Self {
        let (tx, frames) = bounded(1);
        let discard = frames.clone();
        thread::spawn(move || {
            let mut bytes = vec![0; size[0] * size[1] * 4];
            while let Some(frame) = read_frame(&mut pipe, size, &mut bytes) {
                // Never queue a backlog behind a slow UI.
                let _ = discard.try_recv();
                if tx.send((std::time::Instant::now(), frame)).is_err() {
                    break;
                }
            }
        });
        Self {
            frames,
            last: None,
            waiting_since: None,
        }
    }
    pub fn next_frame(&mut self) -> Option<eframe::egui::ColorImage> {
        let (at, image) = self.frames.try_recv().ok()?;
        self.last = Some(at);
        self.ready().then_some(image)
    }
    pub fn ready(&self) -> bool {
        self.last.is_some_and(|t| t.elapsed().as_secs() < 2)
    }
}

pub struct Slides {
    pub capture: Option<Capture>,
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    /// Current slide, one based.
    pub page: usize,
    pub clicks: Option<(usize, usize)>,
    /// Slide count reported at start.
    pub total: usize,
    /// Last error or progress note from the host.
    pub status: String,
    /// Host exited or failed to start.
    pub ended: bool,
    pub confirmed: bool,
    pub stopping: Option<std::time::Instant>,
    started: std::time::Instant,
    /// When the last page command went out, for throttling.
    last_cmd: std::time::Instant,
    probe: Option<std::time::Instant>,
    last_query: std::time::Instant,
    pipe_closed: bool,
    queue: std::collections::VecDeque<String>,
    goto_target: Option<usize>,
    pub warning: Option<String>,
}

fn click_progress(mut fields: std::str::SplitWhitespace<'_>) -> Option<(usize, usize)> {
    let step: usize = fields.next()?.parse().ok()?;
    let count: usize = fields.next()?.parse().ok()?;
    (count > 0 && step <= count).then_some((step, count))
}

fn powershell() -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe")
}

impl Slides {
    /// Start a slideshow for `path`, optionally on a 1-based display index.
    ///
    /// Returns `Err` when Office is missing or the file cannot be opened, which
    /// the caller turns into the static-export fallback.
    pub fn open(
        path: &Path,
        screen: Option<crate::display::Screen>,
        first_page: usize,
        repeat: bool,
        capture_size: Option<[usize; 2]>,
        lang: crate::text::Lang,
    ) -> Result<Self, String> {
        let full = path.to_string_lossy();
        let mut cmd = Command::new(powershell());
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            include_str!("../scripts/slides.ps1"),
        ])
        .env_remove("VR_CAPTURE")
        .env_remove("VR_SCREEN")
        .env_remove("VR_LOOP")
        .env("VR_FIRST", first_page.max(1).to_string())
        .env("VR_FILE", full.strip_prefix(r"\\?\").unwrap_or(&full))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x08000000);
        if let Some([w, h]) = capture_size {
            cmd.env("VR_CAPTURE", format!("{w}x{h}"))
                .env("VR_SCREEN", "1")
                .stderr(Stdio::piped());
        } else if let Some(n) = screen {
            let end = n
                .device
                .iter()
                .position(|v| *v == 0)
                .unwrap_or(n.device.len());
            cmd.env("VR_SCREEN", String::from_utf16_lossy(&n.device[..end]));
        }
        if repeat {
            cmd.env("VR_LOOP", "1");
        }
        #[cfg(test)]
        cmd.env("VR_POWERPOINT_ONLY", "1");
        let mut child = cmd.spawn().map_err(|_| crate::text::sl_host_failed(lang))?;
        let stdin = child.stdin.take().ok_or(crate::text::sl_channel(lang))?;
        let stdout = child.stdout.take().ok_or(crate::text::sl_state(lang))?;
        let (tx, lines) = bounded::<String>(64);
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            capture: capture_size.map(|size| Capture::start(child.stderr.take().unwrap(), size)),
            child,
            stdin,
            lines,
            page: 1,
            clicks: None,
            total: 0,
            status: String::new(),
            ended: false,
            confirmed: false,
            stopping: None,
            started: std::time::Instant::now(),
            last_cmd: std::time::Instant::now(),
            probe: None,
            last_query: std::time::Instant::now(),
            pipe_closed: false,
            queue: Default::default(),
            goto_target: None,
            warning: None,
        })
    }

    /// A failed pipe is not evidence that Office has released the screen.
    ///
    /// Office needs about a quarter second to paint a new slide; commands sent
    /// faster than that are dropped by PowerPoint rather than queued, which
    /// silently loses page turns. Measured: two `next` 13 ms apart advanced one
    /// slide.
    fn send(&mut self, line: &str) {
        #[cfg(test)]
        eprintln!("sending {line}");
        if self.ended {
            return;
        }
        if writeln!(self.stdin, "{line}").is_err() || self.stdin.flush().is_err() {
            self.stopping.get_or_insert_with(std::time::Instant::now);
        }
    }

    pub fn pending(&self) -> usize {
        self.queue.len()
    }
    fn queue(&mut self, command: String) {
        if self.stopping.is_some() || self.ended || self.pipe_closed {
            return;
        }
        if self.queue.len() >= 6 {
            self.warning = Some(crate::text::tr("点击过快，队列已满", "Click queue full").into());
            return;
        }
        self.queue.push_back(command);
    }
    pub fn next(&mut self) {
        self.queue("next".into());
    }
    pub fn prev(&mut self) {
        self.queue("prev".into());
    }
    pub fn goto(&mut self, slide: usize) {
        self.queue.clear();
        let target = slide.max(1);
        self.queue(format!("goto {target}"));
        self.goto_target = (!self.queue.is_empty()).then_some(target);
    }
    pub fn cursor_page(&self) -> usize {
        self.goto_target.unwrap_or(self.page)
    }
    pub fn stop(&mut self) {
        self.goto_target = None;
        self.queue.clear();
        if self.stopping.is_none() {
            self.stopping = Some(std::time::Instant::now());
            self.send("stop");
        }
    }

    pub fn stale(&self) -> bool {
        self.pipe_closed || self.probe.is_some_and(|t| t.elapsed().as_secs() >= 4)
    }

    /// Drain host messages. Cheap; call once per frame.
    pub fn poll(&mut self) -> bool {
        let mut moved = false;
        loop {
            let line = match self.lines.try_recv() {
                Ok(line) => line,
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.pipe_closed = true;
                    break;
                }
            };
            #[cfg(test)]
            eprintln!("received {line}");
            if line == "stopped" {
                self.confirmed = true;
            } else if let Some(rest) = line.strip_prefix("ready ") {
                let mut it = rest.split_whitespace();
                self.total = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                self.page = it.next().and_then(|v| v.parse().ok()).unwrap_or(1);
                self.clicks = click_progress(it);
                if let Some(capture) = &mut self.capture {
                    capture.waiting_since = Some(std::time::Instant::now());
                }
                self.status = crate::text::sl_running(crate::text::Lang::Zh).into();
                moved = true;
            } else if let Some(rest) = line.strip_prefix("page ") {
                self.probe = None;
                let mut it = rest.split_whitespace();
                if let Some(p) = it.next().and_then(|v| v.parse().ok()) {
                    self.page = p;
                }
                if let Some(t) = it.next().and_then(|v| v.parse().ok()) {
                    self.total = t;
                }
                self.clicks = click_progress(it);
                moved = true;
            } else if let Some(rest) = line.strip_prefix("error ") {
                self.status = rest.to_owned();
                self.warning = Some(rest.to_owned());
                self.goto_target = None;
                self.probe = None;
                self.queue.clear();
            }
        }
        if let Some(c) = &self.capture
            && self.total > 0
            && self.stopping.is_none()
            && c.last.map_or_else(
                || c.waiting_since.is_some_and(|t| t.elapsed().as_secs() >= 5),
                |t| t.elapsed().as_secs() >= 2,
            )
        {
            self.warning = Some(
                crate::text::tr("捕获中断，请检查节目画面", "Capture lost, check program").into(),
            );
            self.stop();
        }
        if self.total == 0 && self.started.elapsed().as_secs() > 20 {
            self.stop();
        }
        if self.stale() {
            self.goto_target = None;
            self.queue.clear();
        }
        // A delayed response to a prior command must not undo a newer seek.
        if let Some(target) = self.goto_target
            && !self.queue.front().is_some_and(|c| c.starts_with("goto "))
            && (self.page == target || self.last_cmd.elapsed().as_secs() >= 2)
        {
            self.goto_target = None;
        }
        if self.total > 0
            && !self.pipe_closed
            && self.stopping.is_none()
            && self.probe.is_none()
            && self.last_cmd.elapsed().as_millis() >= 250
            && let Some(line) = self.queue.pop_front()
        {
            self.last_cmd = std::time::Instant::now();
            self.probe = Some(self.last_cmd);
            if !line.starts_with("goto ") {
                self.goto_target = None;
            }
            self.send(&line);
            moved = true;
        }
        // COM may report the previous slide until the transition finishes.
        // Keep at most one idle query in flight even if Office stops responding.
        if self.total > 0
            && self.stopping.is_none()
            && !self.pipe_closed
            && self.probe.is_none()
            && self.last_query.elapsed().as_millis() >= 750
            && self.last_cmd.elapsed().as_millis() >= 350
        {
            self.send("size");
            self.probe = Some(std::time::Instant::now());
            self.last_query = std::time::Instant::now();
        }

        if self.pipe_closed && self.child.try_wait().ok().flatten().is_some() {
            self.ended = true;
        }
        moved
    }
}

impl Drop for Slides {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "stop");
        let _ = self.stdin.flush();
        // Closing stdin also signals EOF. Never kill the host during COM cleanup.
    }
}

#[cfg(test)]
mod tests {
    use super::is_presentation;
    #[test]
    fn stale_frame_cannot_rearm_capture() {
        let (tx, frames) = crossbeam_channel::bounded(1);
        let mut capture = super::Capture {
            frames,
            last: None,
            waiting_since: None,
        };
        let stale = std::time::Instant::now() - std::time::Duration::from_secs(3);
        tx.send((
            stale,
            eframe::egui::ColorImage::new([1, 1], eframe::egui::Color32::BLACK),
        ))
        .unwrap();
        assert!(capture.next_frame().is_none() && !capture.ready());
    }

    #[test]
    fn frame_pipe_checks_header_length_and_bgra() {
        let mut buf = [0; 4];
        let read = |mut input: &[u8], buf: &mut [u8]| super::read_frame(&mut input, [1, 1], buf);
        assert!(read(b"bad!abcd", &mut buf).is_none());
        assert!(read(b"VRF1abc", &mut buf).is_none());
        assert_eq!(
            read(b"VRF1abcd", &mut buf).unwrap().pixels[0].to_array(),
            [99, 98, 97, 255]
        );
    }

    #[test]
    #[ignore = "interactive WPS or PowerPoint with animation fixture"]
    fn office_smoke_capture() {
        let path = std::env::var("VRUST_ANIMATION_FIXTURE").unwrap();
        let mut host = super::Slides::open(
            Path::new(&path),
            None,
            2,
            false,
            Some([960, 540]),
            crate::text::Lang::Zh,
        )
        .unwrap();
        wait(&mut host, |h| h.clicks == Some((0, 2)));
        fn frame(host: &mut super::Slides) -> eframe::egui::ColorImage {
            let start = std::time::Instant::now();
            loop {
                host.poll();
                assert!(
                    start.elapsed().as_secs() < 5 && !host.ended,
                    "{} {:?}",
                    host.status,
                    host.warning
                );
                if let Some(f) = host.capture.as_mut().unwrap().next_frame()
                    && start.elapsed().as_millis() > 500
                {
                    return f;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        let before = frame(&mut host);
        host.next();
        wait(&mut host, |h| h.clicks == Some((1, 2)));
        let after = frame(&mut host);
        host.next();
        wait(&mut host, |h| h.clicks == Some((2, 2)));
        let last = frame(&mut host);
        host.stop();
        wait(&mut host, |h| h.ended && h.confirmed);
        let dark =
            |img: &eframe::egui::ColorImage| img.pixels.iter().filter(|p| p.r() < 100).count();
        eprintln!(
            "dark pixels {} {} {}",
            dark(&before),
            dark(&after),
            dark(&last)
        );
        assert!(
            dark(&before) > 50
                && dark(&after) > dark(&before) + 50
                && dark(&last) > dark(&after) + 50
        );
    }

    #[test]
    fn animation_progress_is_optional_and_bounded() {
        let parse = |s: &str| super::click_progress(s.split_whitespace());
        assert_eq!(parse("0 2"), Some((0, 2)));
        assert_eq!(parse("2 2"), Some((2, 2)));
        for bad in ["", "0 0", "-1 2", "3 2", "1", "x 5"] {
            assert_eq!(parse(bad), None);
        }
    }

    fn wait(h: &mut super::Slides, check: impl Fn(&super::Slides) -> bool) {
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < 15 {
            h.poll();
            if h.ended && !check(h) {
                break;
            }
            if check(h) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!(
            "office page {} total {} confirmed {} status {}",
            h.page, h.total, h.confirmed, h.status
        )
    }

    #[test]
    #[ignore = "interactive PowerPoint, slide 2 must have two on-click effects"]
    fn office_smoke_animation() {
        let path = std::env::var("VRUST_ANIMATION_FIXTURE").unwrap();
        let mut host = super::Slides::open(
            Path::new(&path),
            Some(
                crate::display::scan_screens()
                    .into_iter()
                    .find(|s| !s.primary)
                    .expect("external test screen"),
            ),
            2,
            false,
            None,
            crate::text::Lang::Zh,
        )
        .unwrap();
        wait(&mut host, |h| h.page == 2 && h.clicks == Some((0, 2)));
        host.next();
        host.next();
        wait(&mut host, |h| h.page == 2 && h.clicks == Some((1, 2)));
        wait(&mut host, |h| h.page == 2 && h.clicks == Some((2, 2)));
        host.next();
        wait(&mut host, |h| h.page == 3 && h.clicks.is_none());
        host.stop();
        wait(&mut host, |h| h.ended && h.confirmed);
    }

    // Requires an isolated Office session and a static 3-slide fixture.
    #[test]
    #[ignore = "interactive desktop, set VRUST_OFFICE_FIXTURE explicitly"]
    fn office_smoke() {
        let path = std::env::var("VRUST_OFFICE_FIXTURE")
            .expect("set VRUST_OFFICE_FIXTURE to a static 3-slide presentation");
        let mut host = super::Slides::open(
            std::path::Path::new(&path),
            None,
            1,
            false,
            None,
            crate::text::Lang::Zh,
        )
        .unwrap();
        wait(&mut host, |h| h.total == 3);
        std::thread::sleep(std::time::Duration::from_millis(750));
        host.next();
        wait(&mut host, |h| h.page == 2);
        std::thread::sleep(std::time::Duration::from_millis(1200));
        host.prev();
        wait(&mut host, |h| h.page == 1);
        std::thread::sleep(std::time::Duration::from_millis(1200));
        host.goto(2);
        host.goto(3);
        assert_eq!(host.cursor_page(), 3);
        wait(&mut host, |h| h.page == 3);
        assert_eq!(host.goto_target, None);
        host.stop();
        wait(&mut host, |h| h.ended && h.confirmed);
    }
    use std::path::Path;

    #[test]
    fn recognises_every_presentation_extension() {
        for name in [
            "a.ppt", "a.PPTX", "a.pps", "a.Ppsx", "a.PPTM", "a.ppsm", "a.ODP", "a.dps",
        ] {
            assert!(is_presentation(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn rejects_non_presentations() {
        for name in ["a.pdf", "a.mp4", "a.pptx.txt", "deck"] {
            assert!(!is_presentation(Path::new(name)), "{name}");
        }
    }
}
