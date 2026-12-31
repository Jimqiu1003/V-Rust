//! Timed program encoder. Only the clean viewport supplies frames.
mod backlog;
mod mux;
#[cfg(test)]
mod regression;
mod timeline;
mod worker;
use crate::audio::capture as audio;
use crate::{Console, Dialog, media};
use crossbeam_channel::{Receiver, Sender, bounded};
use eframe::egui::*;
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};
pub(crate) use timeline::frame_count;
use worker::encode;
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
    fn format(&self) -> stage_gpu::ReadbackFormat {
        match self {
            Self::Pixels(_) => stage_gpu::ReadbackFormat::Rgba,
            Self::Gpu(img) => img.format(),
        }
    }
    fn with_bytes<T>(
        &self,
        scratch: &mut Vec<u8>,
        consume: impl FnOnce(&[u8]) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        match self {
            Self::Pixels(img) => consume(rgba_bytes(img)),
            Self::Gpu(img) => img
                .with_bytes(scratch, consume)
                .map_err(std::io::Error::other)?,
        }
    }
}

pub(crate) type TimedCapture = (Instant, Capture);

/// The serial Glow paint callback is the only writer. A full black canvas
/// does not change until blackout is released. After one successful send the
/// encoder can hold that image, just as it does on the native render path.
#[derive(Default)]
struct GlowCapture {
    black_sent: std::sync::atomic::AtomicBool,
}

impl GlowCapture {
    fn submit(&self, tx: &Sender<TimedCapture>, black: bool, read: impl FnOnce() -> ColorImage) {
        if (black && self.black_sent.load(Ordering::Relaxed)) || tx.is_full() {
            return;
        }
        let frame = (Instant::now(), Capture::Pixels(Arc::new(read())));
        if tx.try_send(frame).is_ok() {
            self.black_sent.store(black, Ordering::Relaxed);
        }
    }
}

pub struct Session {
    notice: backlog::Notice,
    glow: Option<Arc<GlowCapture>>,
    frames: Sender<TimedCapture>,
    result: Receiver<Result<Delivery, Failure>>,
    stop: Sender<Instant>,
    tap: audio::Tap,
    rate: u32,
    started: Instant,
    size: Option<[usize; 2]>,
    stopping: bool,
    interrupted: bool,
    live: bool,
    exit_after: bool,
    fps: media::Fps,
    capture_height: Option<u16>,
    replaced_updates: u64,
}

struct EncodeRequest {
    notice: backlog::Notice,
    duration: Option<Duration>,
    path: Option<PathBuf>,
    url: String,
    rate: u32,
    fps: media::Fps,
    out_height: u16,
}

/// A successful FFmpeg exit and intact content are separate conditions.
/// The UI and the benchmark consume these typed facts, never translated text.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Delivery {
    pub requested_frames: u64,
    pub written_frames: u64,
    pub audio: timeline::AudioReport,
    #[serde(default)]
    pub backlog: backlog::Report,
    pub interrupted: bool,
}

impl Delivery {
    pub fn complete(&self) -> bool {
        !self.interrupted
            && self.backlog.interruption.is_none()
            && self.requested_frames != 0
            && self.requested_frames == self.written_frames
            && self.audio.complete()
    }

    pub(crate) fn summary(&self, lang: crate::text::Lang) -> String {
        let sound = &self.audio;
        let (mode_zh, mode_en) = if sound.monitor_lost {
            (
                "监听中断，本次会话已转软件时钟",
                "Monitor lost, software clock for the rest of this session",
            )
        } else if sound.software {
            (
                "本次会话用软件时钟，扬声器无声",
                "Software clock for this session, no speaker output",
            )
        } else {
            ("设备时钟", "Device clock")
        };
        let (mix_zh, mix_en) = if !sound.required {
            (
                "静音或无有声输入".to_owned(),
                "Muted or no active audio source".to_owned(),
            )
        } else {
            let ms = sound.missing_ms();
            (
                format!("音频缺口补静音约 {ms} ms"),
                format!("Audio gaps filled with silence: ~{ms} ms"),
            )
        };
        match lang {
            crate::text::Lang::Zh => format!(
                "交付 {}/{} 帧 · {mode_zh} · {mix_zh}",
                self.written_frames, self.requested_frames
            ),
            crate::text::Lang::En => format!(
                "Delivered {}/{} frames · {mode_en} · {mix_en}",
                self.written_frames, self.requested_frames
            ),
        }
    }

    fn label(&self, lang: crate::text::Lang) -> String {
        if let Some(why) = self.backlog.interruption {
            use crate::text::Lang::*;
            use backlog::Interruption::*;
            let frames = self.written_frames;
            return match (lang, why) {
                (Zh, QueueFull) => {
                    format!("编码积压已满，录制中断。仅保存了前 {frames} 帧，请检查录像。")
                }
                (Zh, Storage) => {
                    format!(
                        "画面回读或暂存失败，录制中断。仅保存了前 {frames} 帧，请检查临时盘和录像。"
                    )
                }
                (En, QueueFull) => format!(
                    "Encoder queue full. Recording interrupted. Only the first {frames} frames were saved. Check the file."
                ),
                (En, Storage) => format!(
                    "Frame readback or temporary storage failed. Only the first {frames} frames were saved. Check temporary storage and the recording."
                ),
            };
        }
        if self.interrupted || self.written_frames != self.requested_frames {
            return match lang {
                crate::text::Lang::Zh => format!(
                    "录制或推流中断，内容不完整（{}/{} 帧）。请检查留存文件。",
                    self.written_frames, self.requested_frames
                ),
                crate::text::Lang::En => format!(
                    "Recording or stream interrupted ({}/{} frames). Check the partial output.",
                    self.written_frames, self.requested_frames
                ),
            };
        }
        if !self.audio.complete() {
            return match lang {
                crate::text::Lang::Zh => format!(
                    "编码已结束，但音频不完整（缺少约 {} ms）。请检查音轨。",
                    self.audio.missing_ms()
                ),
                crate::text::Lang::En => format!(
                    "Encoding ended with incomplete audio (about {} ms missing). Check the audio track.",
                    self.audio.missing_ms()
                ),
            };
        }
        if self.backlog.rescued_frames > 0 {
            let saved = self.backlog.rescued_frames;
            let updates = self.backlog.replaced_updates;
            return match lang {
                crate::text::Lang::Zh => format!(
                    "暂存盘写入受阻，内存保住了 {saved} 帧。忙时覆盖 {updates} 次更新，请检查成片和临时盘。"
                ),
                crate::text::Lang::En => format!(
                    "Temporary storage failed. Memory saved {saved} frames. {updates} updates were replaced. Check the recording and temporary storage."
                ),
            };
        }
        if self.backlog.replaced_updates > 0 {
            // A canvas update need not correspond to an output frame. Surface
            // pressure without claiming a specific number of lost frames.
            let count = self.backlog.replaced_updates;
            return match lang {
                crate::text::Lang::Zh => {
                    format!("编码结束。忙时有 {count} 次画面更新被覆盖，请核对成片。")
                }
                crate::text::Lang::En => format!(
                    "Encoding finished. {count} pending picture updates were replaced. Check the recording."
                ),
            };
        }
        crate::text::en_finished(lang).into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    NoFrame,
    Start,
    NoPipe,
    Interrupted,
    Size,
    Blocked,
    Buffer,
    Timeout,
}
impl Failure {
    fn label(self, lang: crate::text::Lang) -> &'static str {
        use crate::text::*;
        match self {
            Self::NoFrame => en_no_frame(lang),
            Self::Start => en_ffmpeg_failed(lang),
            Self::NoPipe => en_pipe_unavailable(lang),
            Self::Interrupted => en_interrupted(lang),
            Self::Size => en_frame_size(lang),
            Self::Blocked => en_video_blocked(lang),
            Self::Buffer => match lang {
                Lang::Zh => {
                    "本地录制积压超限或临时存储不可用。录制已中断，请检查文件、临时盘余量和写入速度。"
                }
                Lang::En => {
                    "Recording interrupted. Check the partial file, free temporary space and write speed."
                }
            },
            Self::Timeout => en_end_timeout(lang),
        }
    }
}

// Up to four short-latency input slots for a fast local recording. Bounded
// by the uncompressed size, even when NV12 fails over to RGBA. Preserve the
// original two-slot minimum for UHD and live streams.
fn capture_depth(size: [usize; 2], fps: media::Fps, live: bool) -> usize {
    if live {
        return 2;
    }
    let bytes = size[0].saturating_mul(size[1]).saturating_mul(4).max(1);
    let max_slots = (32 * 1024 * 1024 / bytes).clamp(2, 4);
    ((fps.as_f64() / 15.).ceil() as usize).clamp(2, max_slots)
}

impl Session {
    pub(crate) fn note_replacement(&mut self) {
        self.replaced_updates += 1;
    }

    #[cfg(test)]
    pub(crate) fn fixture(live: bool) -> Self {
        Self {
            notice: Default::default(),
            frames: bounded(1).0,
            result: bounded(1).1,
            stop: bounded(1).0,
            tap: audio::Tap::new().0,
            rate: 48_000,
            started: Instant::now(),
            size: None,
            stopping: false,
            interrupted: false,
            live,
            exit_after: false,
            capture_height: Some(0),
            glow: None,
            replaced_updates: 0,
            fps: media::Fps::default(),
        }
    }

    pub fn finish_interrupted(&mut self) {
        self.interrupted = true;
        self.finish();
    }

    fn completed<T>(rx: &Receiver<Result<T, Failure>>) -> Option<Result<T, Failure>> {
        match rx.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(crossbeam_channel::TryRecvError::Empty) => None,
            Err(crossbeam_channel::TryRecvError::Disconnected) => Some(Err(Failure::Interrupted)),
        }
    }

    fn audio_warning(&self) -> Option<&'static str> {
        use crate::text::tr;
        let health = &self.tap.health;
        if health.dropped.load(Ordering::Relaxed) != 0
            || health.starved.load(Ordering::Relaxed) > u64::from(self.rate) / 10
            || health.missing.load(Ordering::Relaxed) > u64::from(self.rate) / 20
        {
            Some(tr(
                "录制音频存在缺口，结束后请检查文件。",
                "Audio gaps detected. Check the recording when finished.",
            ))
        } else if health.software.load(Ordering::Relaxed) {
            Some(tr(
                "扬声器不可用。录制或推流使用软件混音。",
                "Monitor offline. Recording or streaming uses the software mix.",
            ))
        } else {
            None
        }
    }

    pub(crate) fn capture_failed(&self) -> bool {
        self.notice.get().is_some()
    }

    pub fn label(&self, lang: crate::text::Lang) -> String {
        if self.capture_failed() {
            return match lang {
                crate::text::Lang::Zh => "录制中断 · 正在保存片段",
                crate::text::Lang::En => "Interrupted · Saving partial file",
            }
            .to_owned();
        }
        let kind = if self.stopping {
            crate::text::en_muxing(lang)
        } else if self.live {
            crate::text::en_stream_task(lang)
        } else {
            crate::text::en_record_task(lang)
        };
        let t = self.started.elapsed().as_secs();
        let mark = if self.audio_warning().is_some() {
            "!"
        } else {
            ""
        };
        format!(
            "{kind}{mark}  {:02}:{:02}:{:02}",
            t / 3600,
            t / 60 % 60,
            t % 60
        )
    }
    pub fn awaits_first_picture(&self) -> bool {
        !self.stopping && self.size.is_none()
    }
    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping
    }
    pub fn capture_mode(&self, size: [usize; 2]) -> Option<stage_gpu::Chroma> {
        if self.stopping || self.size.is_some_and(|old| old != size) {
            return None;
        }
        // The two original FFmpeg scale modes downsample chroma differently.
        // Retain RGB through resizing and on explicit compatibility requests.
        Some(match self.capture_height {
            Some(0) => stage_gpu::Chroma::Bicubic,
            Some(h) if h as usize == size[1] => stage_gpu::Chroma::Bilinear,
            _ => stage_gpu::Chroma::Rgba,
        })
    }

    pub(crate) fn first_picture_at(&self) -> Option<Instant> {
        self.tap.first_picture_at()
    }

    pub fn finish(&mut self) {
        self.finish_at(Instant::now());
    }

    pub(crate) fn finish_at(&mut self, at: Instant) {
        if !self.stopping {
            self.stopping = true;
            self.tap.stop_at(at);
            let _ = self.stop.try_send(at);
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.finish();
    }
}
impl Console {
    pub fn start_encoder(&mut self, path: Option<PathBuf>) {
        self.begin_encoder(path, None);
    }
    pub(crate) fn start_benchmark_encoder(&mut self, path: PathBuf, duration: Duration) {
        self.begin_encoder(Some(path), Some(duration));
    }
    fn begin_encoder(&mut self, path: Option<PathBuf>, duration: Option<Duration>) {
        if self.studio.session.is_some() {
            return;
        }
        if !self.stage_can_capture() {
            self.studio.result = crate::text::tr(
                "请先确认外屏并切换为节目输出，再开始录制或推流。",
                "Confirm the display and switch to program output before recording or streaming.",
            )
            .into();
            self.note = self.studio.result.clone();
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
        self.studio.last_delivery = None;
        let (frames, rx) = bounded(if live { 2 } else { 4 });
        let (tx, result) = bounded(1);
        let (stop, done) = bounded(1);
        let rate = self.audio.rate;
        let (tap, audio) = audio::Tap::with_rate(rate);
        let fps = self.output_fps();
        let out_height = self.studio.out_height;
        self.studio.result = crate::text::en_starting(self.prefs.lang).into();
        self.studio.repeated = Default::default();
        let repeated = self.studio.repeated.clone();
        let notice = backlog::Notice::default();
        self.studio.session = Some(Session {
            notice: notice.clone(),
            frames,
            result,
            stop,
            tap: tap.clone(),
            rate,
            interrupted: false,
            started: Instant::now(),
            size: None,
            stopping: false,
            live,
            exit_after: false,
            fps,
            glow: None,
            replaced_updates: 0,
            capture_height: (std::env::var_os("VRUST_RECORD_RGBA").as_deref()
                != Some(std::ffi::OsStr::new("1")))
            .then_some(out_height),
        });
        self.begin_recording_mix(tap);
        let request = EncodeRequest {
            notice,
            duration,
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
        let Some(session) = self.studio.session.as_mut() else {
            return;
        };
        // Keep the session (and project guards) alive while the writer drains.
        // A full queue must stop accepting captures before the child exits.
        if session.capture_failed() && !session.interrupted {
            session.finish_interrupted();
            self.note = session.label(self.prefs.lang);
        }
        if !session.stopping {
            self.check_recording_mix();
        }
        let s = self.studio.session.as_mut().unwrap();
        if self.exit {
            s.finish();
        }
        if let Some(result) = Session::completed(&s.result) {
            let exit_after = s.exit_after;
            let lang = self.prefs.lang;
            let delivery = match result {
                Ok(mut outcome) => {
                    outcome.interrupted |= s.interrupted;
                    outcome.backlog.replaced_updates = s.replaced_updates;
                    self.studio.result = outcome.label(lang);
                    Some(outcome)
                }
                Err(failure) => {
                    self.studio.result = failure.label(lang).to_owned();
                    None
                }
            };
            let complete = delivery.as_ref().is_some_and(Delivery::complete);
            self.note = match &delivery {
                Some(d) if complete && (d.audio.software || d.audio.missing_ms() != 0) => {
                    format!("{} · {}", self.studio.result, d.summary(lang))
                }
                _ => self.studio.result.clone(),
            };
            self.studio.last_delivery = delivery;
            self.end_recording_mix();
            self.studio.session = None;
            if exit_after && complete {
                self.request_exit(ctx);
            }
        } else {
            // The encoder repeats the last picture on its own clock.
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
        let black = self.playout.bus.dark();
        let Some(session) = &mut self.studio.session else {
            return;
        };
        let capture = session.glow.get_or_insert_default().clone();
        ui.painter().add(PaintCallback {
            rect: ui.max_rect(),
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                capture.submit(&tx, black, || painter.read_screen_rgba(info.screen_size_px));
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
            s.finish_interrupted();
            self.note = crate::text::en_size_changed(self.prefs.lang).into();
            return None;
        }
        if s.frames.is_full() || s.frames.len() >= capture_depth(size, s.fps, s.live) {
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
            if let Some(warning) = s.audio_warning() {
                ui.colored_label(crate::widgets::WARN, warning);
            }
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
        if !self.audio.available() {
            ui.colored_label(
                crate::widgets::WARN,
                crate::text::tr(
                    "音频设备不可用。将使用软件混音，不会自动切换扬声器。",
                    "Audio output offline. The software mix will not switch to another speaker.",
                ),
            );
        }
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
        if let Some(record) = &self.studio.last_delivery {
            ui.small(record.summary(self.prefs.lang));
        }
    }
    pub fn request_exit(&mut self, ctx: &Context) {
        if self.project.saving() {
            self.note = crate::text::tr(
                "请先完成或取消工程保存，再退出",
                "Finish or cancel the project save before quitting",
            )
            .into();
            return;
        }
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
        let (tx, rx) = bounded::<Result<(), Failure>>(1);
        assert!(Session::completed(&rx).is_none());
        drop(tx);
        assert!(Session::completed(&rx).unwrap().is_err());
        let (tx, rx) = bounded(1);
        tx.send(Ok(())).unwrap();
        drop(tx);
        assert_eq!(Session::completed(&rx), Some(Ok(())));
    }

    #[test]
    fn recording_mode_retains_resizing_and_locks_canvas_until_stop() {
        use stage_gpu::Chroma;
        let mut session = Session::fixture(false);
        let size = [1920, 1080];
        assert_eq!(session.capture_mode(size), Some(Chroma::Bicubic));
        session.capture_height = Some(1080);
        assert_eq!(session.capture_mode(size), Some(Chroma::Bilinear));
        session.capture_height = Some(720);
        assert_eq!(session.capture_mode(size), Some(Chroma::Rgba));
        session.capture_height = None;
        assert_eq!(session.capture_mode(size), Some(Chroma::Rgba));
        session.size = Some(size);
        assert!(session.capture_mode([1280, 720]).is_none());
        session.finish();
        assert!(session.capture_mode(size).is_none());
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
