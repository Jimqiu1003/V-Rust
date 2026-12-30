//! Timed program encoder. Only the clean viewport supplies frames.
/// Encoder errors are raised on the worker thread, so they stay in one
/// language, like the media and document diagnostics.
const L: crate::text::Lang = crate::text::Lang::Zh;

mod mux;

use crate::{Console, Dialog, media};
use crossbeam_channel::{Receiver, Sender, bounded};
use eframe::egui::*;
use std::{
    path::PathBuf,
    process::Stdio,
    sync::{Arc, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};
#[derive(Clone)]
pub(crate) enum Capture {
    Pixels(Arc<ColorImage>),
    Gpu(Arc<stage_gpu::Readback>),
}
impl Capture {
    fn size(&self) -> [usize; 2] {
        match self {
            Self::Pixels(img) => img.size,
            Self::Gpu(img) => img.size(),
        }
    }
    fn write(
        &self,
        mux: &mut mux::Mux<impl std::io::Write>,
        scratch: &mut Vec<u8>,
        pcm: &[f32],
    ) -> std::io::Result<()> {
        match self {
            Self::Pixels(img) => mux.push(rgba_bytes(img), pcm),
            Self::Gpu(img) => img
                .with_rgba(scratch, |rgba| mux.push(rgba, pcm))
                .map_err(std::io::Error::other)?,
        }
    }
}

pub(crate) type TimedCapture = (Instant, Capture);

pub struct Session {
    frames: Sender<TimedCapture>,
    result: Receiver<Result<(), String>>,
    stop: Sender<()>,
    started: Instant,
    size: Option<[usize; 2]>,
    stopping: bool,
    live: bool,
    exit_after: bool,
    fps: media::Fps,
}
struct EncodeRequest {
    path: Option<PathBuf>,
    url: String,
    rate: u32,
    fps: media::Fps,
    out_height: u16,
}
impl Session {
    fn completed(rx: &Receiver<Result<(), String>>) -> Option<Result<(), String>> {
        match rx.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(crossbeam_channel::TryRecvError::Empty) => None,
            // A worker that vanished without its final status cannot leave
            // the console waiting forever or the PCM tap running.
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                Some(Err(crate::text::en_interrupted(L).into()))
            }
        }
    }
    pub fn label(&self, lang: crate::text::Lang) -> String {
        let kind = if self.stopping {
            crate::text::en_muxing(lang)
        } else if self.live {
            crate::text::en_stream_task(lang)
        } else {
            crate::text::en_record_task(lang)
        };
        let t = self.started.elapsed().as_secs();
        format!("{kind}  {:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    }
    pub fn awaits_first_picture(&self) -> bool {
        !self.stopping && self.size.is_none()
    }
    pub fn accepts_capture(&self, size: [usize; 2]) -> bool {
        !self.stopping && self.size.is_none_or(|old| old == size)
    }

    pub fn finish(&mut self) {
        self.stopping = true;
        let _ = self.stop.try_send(());
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.finish();
    }
}
impl Console {
    pub fn start_encoder(&mut self, path: Option<PathBuf>) {
        if self.studio.session.is_some() {
            return;
        }
        let live = path.is_none();
        let endpoint = self.studio.url.clone();
        if live
            && (!endpoint.starts_with("rtmp://") && !endpoint.starts_with("rtmps://")
                || endpoint.contains(char::is_whitespace))
        {
            self.studio.result = crate::text::en_need_url(self.prefs.lang).into();
            return;
        }
        let (frames, rx) = bounded(2);
        let (tx, result) = bounded(1);
        let (stop, done) = bounded(1);
        let audio = self.audio.tap.clone();
        while audio.try_recv().is_ok() {}
        self.audio.enabled.store(true, Ordering::Relaxed);
        let rate = self.audio.rate;
        let fps = self.output_fps();
        let out_height = self.studio.out_height;
        self.controls.preview_out = false;
        self.studio.result = crate::text::en_starting(self.prefs.lang).into();
        self.studio.repeated = Default::default();
        let repeated = self.studio.repeated.clone();
        self.studio.session = Some(Session {
            frames,
            result,
            stop,
            started: Instant::now(),
            size: None,
            stopping: false,
            live,
            exit_after: false,
            fps,
        });
        let request = EncodeRequest {
            path,
            url: endpoint,
            rate,
            fps,
            out_height,
        };
        thread::spawn(move || {
            let _ = tx.send(encode(request, rx, done, audio, repeated));
        });
    }
    pub fn encode_tick(&mut self, ctx: &Context) {
        let Some(s) = &mut self.studio.session else {
            return;
        };
        if self.exit {
            s.finish();
        }
        if let Some(result) = Session::completed(&s.result) {
            let result_ok = result.is_ok();
            self.audio.enabled.store(false, Ordering::Relaxed);
            self.studio.result = result
                .err()
                .unwrap_or_else(|| crate::text::en_finished(self.prefs.lang).to_owned());
            self.note = self.studio.result.clone();
            let exit_after = s.exit_after;
            self.studio.session = None;
            if exit_after && result_ok {
                self.request_exit(ctx);
            }
        } else {
            // The encoder repeats the last picture on its own clock.
            // Only poll for completion here. Normal playback
            // and input events drive repaints while the picture is changing.
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
    pub fn capture_stage(&mut self, ui: &Ui) {
        if crate::engine::active() {
            return;
        }
        let size = (ui.max_rect().size() * ui.ctx().pixels_per_point()).round();
        let Some(tx) = self.capture_sender([size.x as usize, size.y as usize]) else {
            return;
        };
        ui.painter().add(PaintCallback {
            rect: ui.max_rect(),
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                if !tx.is_full() {
                    let _ = tx.try_send((
                        Instant::now(),
                        Capture::Pixels(Arc::new(painter.read_screen_rgba(info.screen_size_px))),
                    ));
                }
            })),
        });
    }
    pub(crate) fn capture_sender(&mut self, size: [usize; 2]) -> Option<Sender<TimedCapture>> {
        let Some(s) = &mut self.studio.session else {
            return None;
        };
        if s.stopping {
            return None;
        }
        if s.size.is_some_and(|old| old != size) {
            s.finish();
            self.note = crate::text::en_size_changed(self.prefs.lang).into();
            return None;
        }
        if s.frames.is_full() {
            return None;
        }
        s.size = Some(size);
        Some(s.frames.clone())
    }
    pub fn broadcast_controls(&mut self, ui: &mut Ui) {
        if let Some(s) = &mut self.studio.session {
            ui.heading(if s.live {
                crate::text::en_live_task(self.prefs.lang)
            } else {
                crate::text::en_record_task(self.prefs.lang)
            });
            ui.label(s.label(self.prefs.lang));
            ui.small(format!("{} fps", s.fps.label()));
            ui.small(format!(
                "{} {}",
                crate::text::tr("编码复用帧", "Encoder repeats"),
                self.studio.repeated.load(Ordering::Relaxed)
            ));
            ui.label(crate::text::en_keep_window(self.prefs.lang));
            if ui
                .button(crate::text::en_stop_mux(self.prefs.lang))
                .clicked()
            {
                s.finish();
            }
            return;
        }
        crate::widgets::panel_title(
            ui,
            crate::glyph::Icon::Record,
            crate::text::en_local_record(self.prefs.lang),
            crate::widgets::RED,
        );
        ui.small(crate::text::en_record_hint(self.prefs.lang));
        if ui
            .button(crate::text::en_pick_and_record(self.prefs.lang))
            .clicked()
        {
            self.jobs.run(ui.ctx(), || {
                rfd::FileDialog::new()
                    .add_filter("MP4", &["mp4"])
                    .set_file_name("Program.mp4")
                    .save_file()
                    .map(crate::project::Event::Record)
            });
        }
        ui.separator();
        ui.add_space(6.);
        crate::widgets::panel_title(
            ui,
            crate::glyph::Icon::Output,
            crate::text::en_rtmp_live(self.prefs.lang),
            crate::widgets::BLUE,
        );
        ui.add(
            TextEdit::singleline(&mut self.studio.url)
                .password(true)
                .hint_text(crate::text::en_url_hint(self.prefs.lang))
                .desired_width(ui.available_width()),
        );
        ui.small(crate::text::en_url_note(self.prefs.lang));
        if self.studio.confirm {
            ui.horizontal(|ui| {
                if ui
                    .button(crate::text::en_confirm_send(self.prefs.lang))
                    .clicked()
                {
                    self.studio.confirm = false;
                    self.start_encoder(None);
                }
                if ui.button(crate::text::en_cancel(self.prefs.lang)).clicked() {
                    self.studio.confirm = false;
                }
            });
        } else if ui
            .button(crate::text::en_start_live(self.prefs.lang))
            .clicked()
        {
            self.studio.confirm = true;
        }
        ui.small(&self.studio.result);
    }
    pub fn request_exit(&mut self, ctx: &Context) {
        if let Some(s) = &mut self.studio.session {
            s.finish();
            self.dialog = Dialog::Settings;
            self.studio.tab = 2;
            s.exit_after = true;
        } else {
            self.exit = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}
// The encoder emits tick n after collecting its full block of audio. A
// picture for n+1 can have arrived by then. Keep that picture for its slot
// instead of draining it early and repeating on the next tick. If multiple
// captures share one slot (e.g. 60 -> 30), take only the most recent one.
fn take_due<T>(
    rx: &Receiver<(Instant, T)>,
    held: &mut Option<(Instant, T)>,
    clock: Instant,
    fps: media::Fps,
    n: u64,
) -> Option<T> {
    let boundary = Duration::from_secs_f64((n as f64 + 0.5) / fps.as_f64().max(1.));
    let mut due = None;
    while let Some((at, image)) = held.take().or_else(|| rx.try_recv().ok()) {
        if at.saturating_duration_since(clock) >= boundary {
            *held = Some((at, image));
            break;
        }
        due = Some(image);
    }
    due
}

fn encode(
    request: EncodeRequest,
    frames: Receiver<TimedCapture>,
    stop: Receiver<()>,
    audio: Receiver<Vec<f32>>,
    repeated: Arc<std::sync::atomic::AtomicU64>,
) -> Result<(), String> {
    let EncodeRequest {
        path,
        url,
        rate,
        fps,
        out_height,
    } = request;
    // Both tracks share the capture clock, including delayed writer startup.
    let (clock, first) = frames
        .recv_timeout(Duration::from_secs(8))
        .map_err(|_| crate::text::en_no_frame(L))?;

    let mut cmd = media::command("ffmpeg");
    let fps_text = fps.ffmpeg();
    let gop = ((fps.as_f64() * 2.).round() as u32).max(1).to_string();
    let target = scaled_output_size(first.size(), out_height);
    let filter = if out_height == 0 {
        "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_owned()
    } else {
        format!("scale={}:{}:flags=bilinear", target[0], target[1])
    };
    cmd.args([
        "-n",
        "-filter_threads",
        "1",
        "-f",
        "matroska",
        "-probesize",
        "32",
        "-analyzeduration",
        "1",
        "-threads:v",
        "1",
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-map",
        "0:a:0",
        "-r",
        &fps_text,
        "-vf",
        &filter,
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-tune",
        "zerolatency",
        "-pix_fmt",
        "yuv420p",
        "-g",
        &gop,
        "-c:a",
        "aac",
        "-b:a",
        "160k",
    ]);
    // x264 sizes its thread pool from the core count alone, so it claims cores
    // the decoders and the paint loop are using. Cap it instead.
    cmd.arg("-threads:v")
        .arg(crate::hardware::encoder_threads().to_string());
    let live_url = path.is_none();
    if let Some(path) = path {
        cmd.args(["-f", "mp4", "-movflags", "+frag_keyframe+empty_moov"])
            .arg(path);
    } else {
        cmd.args(["-rw_timeout", "5000000", "-f", "flv", &url]);
    }
    if !live_url && std::env::args_os().any(|a| a == "--smoke" || a == "--benchmark") {
        cmd.stderr(Stdio::inherit());
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|_| crate::text::en_ffmpeg_failed(L))?;
    let input = child
        .stdin
        .take()
        .ok_or(crate::text::en_pipe_unavailable(L))?;
    // Queue complete ticks. The writer takes the PCM and picture together, so a
    // blocked pipe cannot advance one track, exhaust a socket, or hang a join.
    let (vtx, vrx) = bounded::<Capture>(2);
    let size = first.size();
    let writer = thread::spawn(move || -> std::io::Result<()> {
        let mut pipe = mux::Mux::new(input, size, rate, fps)?;
        let mut pending = Vec::<f32>::new().into_iter();
        let mut pcm = Vec::new();
        let mut scratch = Vec::new();
        for frame in vrx {
            let count = pipe.audio_len();
            pcm.clear();
            while pcm.len() < count {
                if pending.len() == 0 {
                    let Ok(chunk) = audio.try_recv() else { break };
                    pending = chunk.into_iter();
                }
                pcm.extend(pending.by_ref().take(count - pcm.len()));
            }
            // Preserve the timeline during a muted or unavailable audio device.
            pcm.resize(count, 0.);
            frame.write(&mut pipe, &mut scratch, &pcm)?;
        }
        Ok(())
    });
    let _task = stage_gpu::PlaybackTask::enter();
    let mut current = first;
    let mut held = None;
    let mut failure = None;
    let mut n = 0u64;
    loop {
        // Allow one sample block to arrive before the first video frame.
        let until = Duration::from_secs_f64((n + 1) as f64 / fps.as_f64().max(1.));
        let stopping = !matches!(
            stop.recv_timeout(until.saturating_sub(clock.elapsed())),
            Err(crossbeam_channel::RecvTimeoutError::Timeout)
        );
        if stopping && n > 0 && clock.elapsed().as_secs_f64() * fps.as_f64() < n as f64 + 0.5 {
            break;
        }
        if writer.is_finished() {
            failure = Some(crate::text::en_interrupted(L));
            break;
        }
        let mut fresh = n == 0;
        if n > 0
            && let Some(img) = take_due(&frames, &mut held, clock, fps, n)
        {
            if img.size() != size {
                failure = Some(crate::text::en_frame_size(L));
                break;
            }
            current = img;
            fresh = true;
        }
        if let Err(e) = vtx.send_timeout(current.clone(), Duration::from_secs(8)) {
            failure = Some(if e.is_timeout() {
                crate::text::en_video_blocked(L)
            } else {
                crate::text::en_interrupted(L)
            });
            break;
        }
        if !fresh {
            repeated.fetch_add(1, Ordering::Relaxed);
        }
        n += 1;
        if stopping {
            break;
        }
    }
    drop(vtx);
    // EOF follows the final paired packet. Reap ffmpeg before waiting on
    // the writer. Killing a wedged child also releases its blocked stdin.
    let now = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if now.elapsed() < Duration::from_secs(10) && failure.is_none() => {
                thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                failure.get_or_insert(crate::text::en_end_timeout(L));
                break None;
            }
        }
    };
    let delivered = matches!(writer.join(), Ok(Ok(())));
    if let Some(reason) = failure {
        return Err(reason.into());
    }
    if !delivered || n == 0 || !status.is_some_and(|s| s.success()) {
        return Err(crate::text::en_interrupted(L).into());
    }
    Ok(())
}

/// Target capture size for a fixed output height; width follows the captured
/// aspect ratio and is rounded to an even number for H.264 yuv420p.
pub fn scaled_output_size(first: [usize; 2], height: u16) -> [usize; 2] {
    if height == 0 || first[0] == 0 || first[1] == 0 {
        return first;
    }
    let width = ((first[0] as f64 * height as f64 / first[1] as f64) / 2.).round() as usize * 2;
    [width.max(2), height as usize]
}

// Color32 is Pod with RGBA byte order. The Arc stays alive through write_all.
fn rgba_bytes(frame: &ColorImage) -> &[u8] {
    bytemuck::cast_slice(&frame.pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnected_worker_cannot_report_success_or_wait_forever() {
        let (tx, rx) = bounded(1);
        assert!(Session::completed(&rx).is_none());
        drop(tx);
        assert!(Session::completed(&rx).unwrap().is_err());
        let (tx, rx) = bounded(1);
        tx.send(Ok(())).unwrap();
        drop(tx);
        assert_eq!(Session::completed(&rx), Some(Ok(())));
    }

    #[test]
    fn late_encoder_tick_does_not_consume_two_frame_slots() {
        let (tx, rx) = bounded(4);
        let t = Instant::now();
        let fps = media::Fps::new(30000, 1001);
        let mut held = None;
        for ms in [32, 68, 97, 105] {
            tx.try_send((t + Duration::from_millis(ms), ms)).unwrap();
        }
        assert_eq!(take_due(&rx, &mut held, t, fps, 1), Some(32));
        assert_eq!(take_due(&rx, &mut held, t, fps, 2), Some(68));
        assert_eq!(take_due(&rx, &mut held, t, fps, 3), Some(105));
        assert_eq!(take_due(&rx, &mut held, t, fps, 4), None);
        tx.try_send((t + Duration::from_millis(201), 201)).unwrap();
        assert_eq!(take_due(&rx, &mut held, t, fps, 5), None);
        assert_eq!(take_due(&rx, &mut held, t, fps, 6), Some(201));
    }
    #[test]
    fn encoder_borrows_exact_rgba_including_alpha() {
        let mut img = ColorImage::new([257, 3], Color32::BLACK);
        for (i, p) in img.pixels.iter_mut().enumerate() {
            *p = Color32::from_rgba_premultiplied(i as u8, (i >> 1) as u8, 21, (i >> 2) as u8);
        }
        let old: Vec<u8> = img.pixels.iter().flat_map(|v| v.to_array()).collect();
        assert_eq!(rgba_bytes(&img), old);
        assert_eq!(rgba_bytes(&img).as_ptr(), img.pixels.as_ptr().cast());
    }

    #[test]
    fn fixed_output_height_keeps_capture_aspect() {
        assert_eq!(scaled_output_size([960, 540], 720), [1280, 720]);
        assert_eq!(scaled_output_size([1920, 1080], 720), [1280, 720]);
        assert_eq!(scaled_output_size([1080, 1920], 1280), [720, 1280]);
        assert_eq!(scaled_output_size([960, 540], 0), [960, 540]);
    }
}
