//! Opt-in live rendering. Static import never grants script execution.
use crate::{Console, media, text::tr};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, TrySendError, bounded};
use eframe::egui::{ColorImage, Context, TextureHandle, ViewportId};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    fs,
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

const SIZE: [usize; 2] = [1920, 1080];

pub fn supported(path: &Path) -> bool {
    path.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("html") || x.eq_ignore_ascii_case("htm"))
}
struct Frame {
    page: usize,
    count: usize,
    image: ColorImage,
}
pub struct Live {
    process: Option<(Child, tempfile::TempDir)>,
    commands: Sender<i32>,
    frames: Receiver<Frame>,
    last: Instant,
    pub texture: Option<TextureHandle>,
    pub count: usize,
    pub failed: bool,
    pub original: usize,
    slow_preview: Arc<AtomicBool>,
}
// Zero payload means the compositor has no new paint. Validate the JPEG
// dimensions before allocating pixels, then decode directly to egui RGBA.
struct Packet {
    page: usize,
    count: usize,
    data: Vec<u8>,
}
fn read_frame(pipe: &mut impl Read) -> Option<Option<Packet>> {
    let mut word = || {
        let mut bytes = [0; 4];
        pipe.read_exact(&mut bytes).ok()?;
        Some(u32::from_le_bytes(bytes) as usize)
    };
    let (page, count, len) = (word()?, word()?, word()?);
    if page >= count || count > 10000 || len > 8388608 {
        return None;
    }
    if len == 0 {
        return Some(None);
    }
    let mut data = vec![0; len];
    pipe.read_exact(&mut data).ok()?;
    Some(Some(Packet { page, count, data }))
}
fn decode(Packet { page, count, data }: Packet) -> Option<Frame> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data.as_slice()), options);
    decoder.decode_headers().ok()?;
    let info = decoder.info()?;
    if [info.width as usize, info.height as usize] != SIZE
        || decoder.output_buffer_size()? != SIZE[0] * SIZE[1] * 4
    {
        return None;
    }
    let mut image = ColorImage::new(SIZE, eframe::egui::Color32::BLACK);
    decoder
        .decode_into(bytemuck::cast_slice_mut(&mut image.pixels))
        .ok()?;
    Some(Frame { page, count, image })
}
fn offer_latest<T>(tx: &Sender<T>, rx: &Receiver<T>, value: T) {
    if let Err(TrySendError::Full(value)) = tx.try_send(value) {
        let _ = rx.try_recv();
        let _ = tx.try_send(value);
    }
}
impl Live {
    fn launch(ctx: &Context, path: &Path, page: usize, count: usize) -> io::Result<Self> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let exe = root.join("LiveHtml.exe");
        fs::write(
            &exe,
            include_bytes!(concat!(env!("OUT_DIR"), "/LiveHtml.exe")),
        )?;
        fs::write(root.join("live.js"), include_bytes!("../scripts/live.js"))?;
        fs::write(
            root.join("WebView2Loader.dll"),
            include_bytes!("../vendor/webview2/WebView2Loader.dll"),
        )?;
        fs::write(
            root.join("Microsoft.Web.WebView2.Core.dll"),
            include_bytes!("../vendor/webview2/Microsoft.Web.WebView2.Core.dll"),
        )?;
        let path = std::path::absolute(path)?;
        let normal = path.to_string_lossy();
        let mut child = Command::new(exe)
            .creation_flags(0x08000000)
            .current_dir(root)
            .env("VR_FILE", normal.strip_prefix(r"\\?\").unwrap_or(&normal))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        let (commands, rx) = bounded(16);
        let (tx, frames) = bounded(1);
        let ctx = ctx.clone();
        let slow_preview = Arc::new(AtomicBool::new(false));
        let slow = slow_preview.clone();
        // Decode concurrently with the next compositor request. Each stage keeps
        // only its latest frame, so a slow UI cannot add a growing video delay.
        let (packets, rx_packets) = bounded(1);
        let old_packet = rx_packets.clone();
        let stale = frames.clone();
        thread::spawn(move || {
            while let Ok(packet) = rx_packets.recv() {
                let Some(frame) = decode(packet) else {
                    continue;
                };
                offer_latest(&tx, &stale, frame);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            drop(tx);
            ctx.request_repaint_of(ViewportId::ROOT);
        });
        thread::spawn(move || {
            let mut command = if page > 0 { page as i32 } else { -3 };
            loop {
                let start = Instant::now();
                if writeln!(input, "{command}").is_err() {
                    break;
                }
                let Some(frame) = read_frame(&mut output) else {
                    break;
                };
                if let Some(frame) = frame {
                    offer_latest(&packets, &old_packet, frame);
                }
                let gap = Duration::from_micros(if slow.load(Ordering::Relaxed) {
                    66667
                } else {
                    33333
                });
                command = match rx.recv_timeout(gap.saturating_sub(start.elapsed())) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => -3,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
            }
        });
        Ok(Self {
            process: Some((child, dir)),
            commands,
            slow_preview,
            frames,
            last: Instant::now(),
            texture: None,
            count,
            failed: false,
            original: page,
        })
    }
    fn stop(&mut self) {
        if let Some((mut child, dir)) = self.process.take() {
            thread::spawn(move || {
                for _ in 0..20 {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                let _ = child.kill();
                let _ = child.wait();
                thread::sleep(Duration::from_millis(500));
                drop(dir);
            });
        }
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        self.stop();
    }
}
// Runtime-only choice, never restored from an untrusted project file.
pub struct Choice {
    path: std::path::PathBuf,
    modified: std::time::SystemTime,
    len: u64,
    live: Option<Context>,
}
impl Console {
    pub fn remember_html(&mut self, id: usize, live: Option<Context>) {
        if self.decks[0].id != id {
            return;
        }
        if let Some(path) = self.src(id).path.clone()
            && let Ok(meta) = path.metadata()
            && let Ok(modified) = meta.modified()
        {
            self.html_choices.insert(
                id,
                Choice {
                    path,
                    modified,
                    len: meta.len(),
                    live,
                },
            );
        }
    }
    pub fn cue_html(&mut self, id: usize) {
        let source = self.src(id);
        let Some(path) = source.path.as_ref().filter(|p| supported(p)) else {
            return;
        };
        if source.pages.is_none() || self.bus.locked() {
            return;
        }
        if let Some(choice) = self.html_choices.get(&id)
            && choice.path == *path
            && path
                .metadata()
                .is_ok_and(|m| m.len() == choice.len && m.modified().ok() == Some(choice.modified))
        {
            if let Some(ctx) = choice.live.clone() {
                self.start_html(id, &ctx);
            }
            return;
        }
        self.html_choices.remove(&id);
        if self.dialog == crate::Dialog::None {
            self.dialog = crate::Dialog::Html(id);
        }
    }

    pub fn start_html(&mut self, id: usize, ctx: &Context) {
        let d = &self.decks[0];
        if self.manual > 0.
            || id != d.id
            || d.pending.is_some()
            || d.html.is_some()
            || self.bus.locked()
        {
            return;
        }
        let s = self.src(id);
        let (Some(path), Some(pages)) =
            (s.path.as_deref().filter(|p| supported(p)), s.pages.as_ref())
        else {
            return;
        };
        match Live::launch(ctx, path, d.page, pages.count) {
            Ok(live) => {
                self.remember_html(id, Some(ctx.clone()));
                self.decks[0].html = Some(live);
            }
            Err(e) => self.note = format!("HTML · {e}"),
        }
    }
    pub fn html_command(&mut self, i: usize, command: i32) -> bool {
        let Some(h) = &self.decks[i].html else {
            return false;
        };
        if !(i == 1 && self.bus.locked()) && h.commands.try_send(command).is_err() {
            self.note = tr("HTML 放映未响应", "HTML renderer not responding").into();
        }
        true
    }
    pub fn poll_html(&mut self, i: usize, ctx: &Context) -> bool {
        let d = &mut self.decks[i];
        let Some(h) = &mut d.html else { return false };
        h.slow_preview.store(
            i == 0 && self.prefs.low_end && self.manual == 0.,
            Ordering::Relaxed,
        );
        if h.failed {
            return true;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        match h.frames.try_recv() {
            Ok(frame) => {
                h.last = Instant::now();
                if i != 1 || !self.bus.locked() {
                    d.page = frame.page;
                    h.count = frame.count;
                    if !std::mem::take(&mut d.pinned)
                        && let Some(tex) = &mut h.texture
                    {
                        tex.set_partial([0, 0], frame.image, eframe::egui::TextureOptions::LINEAR);
                    } else {
                        h.texture = Some(media::texture(ctx, frame.image));
                    }
                }
            }
            Err(TryRecvError::Empty)
                if h.last.elapsed()
                    < Duration::from_secs(if h.texture.is_none() { 15 } else { 5 }) => {}
            Err(_) => {
                h.failed = true;
                h.stop();
                self.note = tr(
                    "HTML 已停止，检查 WebView2 或切回静态预览",
                    "HTML stopped. Check WebView2 or return to static preview.",
                )
                .into();
            }
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fx, TakeResult};

    #[test]
    fn validate_live_headers_before_decode() {
        let packet =
            |a: u32, b: u32, c: u32| [a.to_le_bytes(), b.to_le_bytes(), c.to_le_bytes()].concat();
        assert!(matches!(
            read_frame(&mut packet(0, 1, 0).as_slice()),
            Some(None)
        ));
        assert!(read_frame(&mut packet(1, 1, 0).as_slice()).is_none());
        assert!(read_frame(&mut packet(0, 1, u32::MAX).as_slice()).is_none());
        let (tx, rx) = bounded(1);
        offer_latest(&tx, &rx, 1);
        offer_latest(&tx, &rx, 2);
        assert_eq!(rx.try_recv(), Ok(2));
    }
    #[test]
    #[ignore = "requires WebView2"]
    fn bundled_show_renders_three_animated_pages() {
        let h = Live::launch(&Context::default(), Path::new("docs/Live-Show.html"), 0, 3).unwrap();
        let read = || h.frames.recv_timeout(Duration::from_secs(12)).unwrap();
        for i in 0..3 {
            if i > 0 {
                h.commands.send(-1).unwrap();
            }
            let image = (0..12)
                .map(|_| read())
                .find(|f| f.page == i && f.count == 3)
                .unwrap()
                .image;
            assert_eq!(image.size, [1920, 1080]);
            let start = Instant::now();
            let mut count = 0;
            let mut changed = false;
            let mut samples = Vec::new();
            while start.elapsed() < Duration::from_millis(1600) {
                let at = Instant::now();
                let next = read();
                samples.push(at.elapsed().as_millis());
                assert_eq!(next.page, i);
                count += 1;
                changed |= image.pixels != next.image.pixels;
            }
            println!(
                "Live HTML page {}: {:.1} decoded fps",
                i + 1,
                count as f64 / start.elapsed().as_secs_f64()
            );
            samples.sort_unstable();
            println!("frame gap p95 {} ms", samples[samples.len() * 95 / 100]);
            assert!(changed);
        }
    }

    #[test]
    #[ignore = "requires WebView2"]
    fn hidden_sections_work_without_keyboard_script() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pages.htm");
        fs::write(&path,r#"<style>section{display:none;position:fixed;inset:0;background:red}section+section{background:blue}</style><section></section><section></section>"#).unwrap();
        let h = Live::launch(&Context::default(), &path, 0, 1).unwrap();
        let read = || h.frames.recv_timeout(Duration::from_secs(12)).unwrap();
        let first = read();
        assert_eq!(first.count, 2);
        assert!(first.image[(100, 100)].r() > 240);
        let mut times = Vec::new();
        for n in 1..=24 {
            let target = n % 2;
            let start = Instant::now();
            h.commands.send(target).unwrap();
            let rendered = (0..10).map(|_| read()).any(|f| {
                let pixel = f.image[(100, 100)];
                f.page == target as usize
                    && if target == 0 {
                        pixel.r() > 240
                    } else {
                        pixel.b() > 240
                    }
            });
            assert!(rendered);
            times.push(start.elapsed().as_millis());
        }
        times.sort_unstable();
        println!("24 page flips median {} ms p95 {} ms", times[12], times[22]);
        h.commands.send(-1).unwrap();
        let second = (0..10)
            .map(|_| read())
            .find(|f| f.page == 1 && f.image[(100, 100)].b() > 240);
        assert!(second.is_some());
        h.commands.send(0).unwrap();
        assert!(
            (0..10)
                .map(|_| read())
                .any(|f| f.page == 0 && f.image[(100, 100)].r() > 240)
        );
    }
    #[test]
    #[ignore = "requires installed Edge and WebView2"]
    fn live_html_take_navigation_and_failure_hold() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.html");
        fs::create_dir(dir.path().join("assets")).unwrap();
        fs::write(dir.path().join("assets/style.css"),"body{background:red;animation:pulse .5s infinite alternate}@keyframes pulse{to{background:blue}}").unwrap();
        fs::write(
            &path,
            r#"<link rel="stylesheet" href="assets/style.css">
            <section class="slide active"></section><section class="slide"></section>
            <script>document.onkeydown=e=>{
             document.body.style='animation:none;background:lime';
             document.querySelectorAll('section').forEach(n=>n.classList.toggle('active'));
            }</script>"#,
        )
        .unwrap();
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.enqueue(vec![path]);
        let start = Instant::now();
        while app.jobs.busy > 0 {
            app.events(&ctx);
            assert!(start.elapsed() < Duration::from_secs(45), "{}", app.note);
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(app.bus.preview, 5);
        assert!(matches!(app.dialog, crate::Dialog::Html(5)));
        assert!(!app.ready());
        assert!(app.decks[0].html.is_none());
        app.dialog = crate::Dialog::None;
        app.start_html(5, &ctx);
        assert!(!app.ready());
        let h = app.decks[0].html.as_ref().unwrap();
        let pixel = || {
            h.frames
                .recv_timeout(Duration::from_secs(12))
                .unwrap()
                .image[(200, 200)]
        };
        let first = pixel();
        assert!(first.g() < 12);
        assert!((0..15).any(|_| pixel().r().abs_diff(first.r()) > 25));
        let wait = |app: &mut Console, i: usize, done: fn(&crate::Deck) -> bool| {
            let start = Instant::now();
            loop {
                app.poll_pages(&ctx);
                if done(&app.decks[i]) {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(6), "{}", app.note);
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut app, 0, |d| d.ready());
        assert_eq!(app.decks[0].picture().unwrap().size(), SIZE);
        let frame = app.decks[0].picture().unwrap().id();
        assert_eq!(app.take(Fx::Cut), TakeResult::Executed);
        assert_eq!(app.decks[1].picture().unwrap().id(), frame);
        app.pin_program();
        app.step_forward(1, &ctx);
        wait(&mut app, 1, |d| d.page == 1);
        assert_ne!(app.decks[1].picture().unwrap().id(), frame);
        let reused = app.decks[1].picture().unwrap().id();
        app.step_back(1, &ctx);
        wait(&mut app, 1, |d| d.page == 0);
        assert_eq!(app.decks[1].picture().unwrap().id(), reused);
        app.html_command(1, -4);
        let h = app.decks[1].html.as_ref().unwrap();
        assert!((0..10).any(|_| {
            h.frames.recv_timeout(Duration::from_secs(4)).unwrap().image[(200, 200)].g() < 12
        }));
        app.decks[1]
            .html
            .as_mut()
            .unwrap()
            .process
            .as_mut()
            .unwrap()
            .0
            .kill()
            .unwrap();
        wait(&mut app, 1, |d| d.html.as_ref().unwrap().failed);
        assert!(app.decks[1].html.as_ref().unwrap().texture.is_some());
        assert!(!app.decks[1].ready());
        app.cue(5);
        assert!(app.decks[0].html.is_some());
        assert!(app.dialog == crate::Dialog::None);
        app.cue(4);
        fs::write(dir.path().join("test.html"), "changed").unwrap();
        app.cue(5);
        assert!(matches!(app.dialog, crate::Dialog::Html(5)));
        assert!(app.decks[0].html.is_none());
    }
}
