//! Live PowerPoint slideshow host.
//!
//! `forbid(unsafe_code)` rules out calling COM or WGC from here, so the same
//! bridge the static exporter uses drives a *resident* PowerShell process that
//! owns the slideshow. Resident because starting PowerShell per keystroke costs
//! about half a second, which is unusable for page turns.
//!
//! This host gives what a static PNG export cannot: real animations, real
//! transitions, embedded video and audio, and Office's own fonts. The engine
//! keeps the静态 thumbnail for preview while Office paints the stage.
use crossbeam_channel::{Receiver, bounded};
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
        "ppt" | "pptx" | "pps" | "ppsx"
    )
}

/// One live slideshow, owned by the console.
pub struct Slides {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    /// Current slide, one based.
    pub page: usize,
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
    pub warning: Option<String>,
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
        screen: Option<usize>,
        first_page: usize,
        repeat: bool,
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
        .env_remove("VR_SCREEN")
        .env_remove("VR_LOOP")
        .env("VR_FIRST", first_page.max(1).to_string())
        .env("VR_FILE", full.strip_prefix(r"\\?\").unwrap_or(&full))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x08000000);
        if let Some(n) = screen {
            cmd.env("VR_SCREEN", n.to_string());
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
            child,
            stdin,
            lines,
            page: 1,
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
        self.queue(format!("goto {}", slide.max(1)));
    }
    pub fn stop(&mut self) {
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
                moved = true;
            } else if let Some(rest) = line.strip_prefix("error ") {
                self.status = rest.to_owned();
                self.warning = Some(rest.to_owned());
                self.probe = None;
                self.queue.clear();
            }
        }
        if self.total == 0 && self.started.elapsed().as_secs() > 20 {
            self.stop();
        }
        if self.stale() {
            self.queue.clear();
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
            crate::text::Lang::Zh,
        )
        .unwrap();
        fn wait(h: &mut super::Slides, check: impl Fn(&super::Slides) -> bool) {
            let start = std::time::Instant::now();
            while start.elapsed().as_secs() < 15 {
                h.poll();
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
        wait(&mut host, |h| h.total == 3);
        std::thread::sleep(std::time::Duration::from_millis(750));
        host.next();
        wait(&mut host, |h| h.page == 2);
        std::thread::sleep(std::time::Duration::from_millis(1200));
        host.prev();
        wait(&mut host, |h| h.page == 1);
        std::thread::sleep(std::time::Duration::from_millis(1200));
        host.goto(3);
        wait(&mut host, |h| h.page == 3);
        host.stop();
        wait(&mut host, |h| h.ended && h.confirmed);
    }
    use std::path::Path;

    #[test]
    fn recognises_every_presentation_extension() {
        for name in ["a.ppt", "a.PPTX", "a.pps", "a.Ppsx"] {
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
