//! Timed program encoder. Only the clean viewport supplies frames.
/// Encoder errors are raised on the worker thread, so they stay in one
/// language, like the media and document diagnostics.
const L: crate::text::Lang = crate::text::Lang::Zh;

use crate::{Console, Dialog, media};
use crossbeam_channel::{Receiver, Sender, bounded};
use eframe::egui::*;
use std::{
    io::Write,
    net::TcpListener,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};
pub struct Session {
    frames: Sender<Arc<ColorImage>>,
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
        if let Ok(result) = s.result.try_recv() {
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
            // The record surface resends its cached frame and the encoder
            // repeats it on its own clock. Only poll for completion; playback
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
                    let _ = tx.try_send(Arc::new(painter.read_screen_rgba(info.screen_size_px)));
                }
            })),
        });
    }
    pub fn capture_sender(&mut self, size: [usize; 2]) -> Option<Sender<Arc<ColorImage>>> {
        let Some(s) = &mut self.studio.session else {
            return None;
        };
        if s.stopping || s.frames.is_full() {
            return None;
        }
        if s.size.is_some_and(|old| old != size) {
            s.finish();
            self.note = crate::text::en_size_changed(self.prefs.lang).into();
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
fn encode(
    request: EncodeRequest,
    frames: Receiver<Arc<ColorImage>>,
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
    let first = frames
        .recv_timeout(Duration::from_secs(8))
        .map_err(|_| crate::text::en_no_frame(L))?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|_| crate::text::en_audio_init(L))?;
    listener
        .set_nonblocking(true)
        .map_err(|_| crate::text::en_audio_unavailable(L))?;
    let port = listener
        .local_addr()
        .map_err(|_| crate::text::en_audio_port(L))?
        .port();
    let mut cmd = media::command("ffmpeg");
    // Override the input protocol list for the second, local-only audio input.
    let fps_text = fps.ffmpeg();
    let gop = ((fps.as_f64() * 2.).round() as u32).max(1).to_string();
    let target = scaled_output_size([first.width(), first.height()], out_height);
    let filter = if out_height == 0 {
        "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_owned()
    } else {
        format!("scale={}:{}:flags=bilinear", target[0], target[1])
    };
    cmd.args([
        "-n",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &format!("{}x{}", first.width(), first.height()),
        "-framerate",
        &fps_text,
        "-i",
        "pipe:0",
        "-protocol_whitelist",
        "tcp",
        "-probesize",
        "32",
        "-analyzeduration",
        "1",
        "-f",
        "f32le",
        "-ar",
        &rate.to_string(),
        "-ac",
        "2",
        "-i",
        &format!("tcp://127.0.0.1:{port}"),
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
    if std::env::args_os().any(|a| a == "--smoke") && !live_url {
        cmd.stderr(Stdio::inherit());
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|_| crate::text::en_ffmpeg_failed(L))?;
    let mut input = child
        .stdin
        .take()
        .ok_or(crate::text::en_pipe_unavailable(L))?;
    let (vtx, vrx) = bounded::<Arc<ColorImage>>(2);
    thread::spawn(move || {
        for frame in vrx {
            if input.write_all(rgba_bytes(&frame)).is_err() {
                break;
            }
        }
    });
    let _ = vtx.send(first.clone());
    let begin = Instant::now();
    let mut socket = loop {
        if let Ok((socket, _)) = listener.accept() {
            break socket;
        }
        if child.try_wait().ok().flatten().is_some() || begin.elapsed().as_secs() > 6 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(crate::text::en_init_failed(L).into());
        }
        thread::sleep(Duration::from_millis(10));
    };
    drop(listener);
    let _ = socket.set_nodelay(true);
    let _ = socket.set_write_timeout(Some(Duration::from_secs(8)));
    let (audio_stop, stop_audio) = bounded::<()>(1);
    let audio_writer = thread::spawn(move || {
        while audio.try_recv().is_ok() {}
        let mut buf = Vec::new();
        let mut pending = Vec::new().into_iter();
        let mut tick = 0u64;
        let num = fps.num.max(1) as u64;
        let den = fps.den.max(1) as u64;
        let samples_at = |t: u64| t * rate as u64 * den / num;
        let origin = Instant::now();
        while stop_audio.try_recv() == Err(crossbeam_channel::TryRecvError::Empty) {
            buf.clear();
            for _ in 0..(samples_at(tick + 1) - samples_at(tick)) * 2 {
                if pending.len() == 0
                    && let Ok(chunk) = audio.try_recv()
                {
                    pending = chunk.into_iter();
                }
                buf.extend_from_slice(&pending.next().unwrap_or(0.).to_le_bytes());
            }
            if socket.write_all(&buf).is_err() {
                return false;
            }

            tick += 1;
            thread::sleep(
                Duration::from_secs_f64(tick as f64 * den as f64 / num as f64)
                    .saturating_sub(origin.elapsed()),
            );
        }
        true
    });
    let [first_width, first_height] = first.size;
    let mut current = first;
    let mut failure = None;
    let clock = Instant::now();
    let fps_f = fps.as_f64().max(1.);
    let mut n = 0;
    while matches!(stop.try_recv(), Err(crossbeam_channel::TryRecvError::Empty)) {
        if audio_writer.is_finished() {
            failure = Some(crate::text::en_audio_broken(L));
            break;
        }
        let mut fresh = false;
        for img in frames.try_iter() {
            fresh = true;
            if img.size != [first_width, first_height] {
                failure = Some(crate::text::en_frame_size(L));
                break;
            }
            current = img;
        }
        if failure.is_some() {
            break;
        }
        if n > 0
            && vtx
                .send_timeout(current.clone(), Duration::from_secs(8))
                .is_err()
        {
            failure = Some(crate::text::en_video_blocked(L));
            break;
        }
        if n > 0 && !fresh {
            repeated.fetch_add(1, Ordering::Relaxed);
        }
        n += 1;
        thread::sleep(Duration::from_secs_f64(n as f64 / fps_f).saturating_sub(clock.elapsed()));
    }
    drop(vtx);
    drop(audio_stop);
    if !audio_writer.join().unwrap_or(false) {
        failure.get_or_insert(crate::text::en_audio_timeout(L));
    }
    let now = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            if let Some(reason) = failure {
                return Err(reason.into());
            }
            return if status.success() && n > 0 {
                Ok(())
            } else {
                Err(crate::text::en_interrupted(L).into())
            };
        }
        if now.elapsed().as_secs() > 10 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(crate::text::en_end_timeout(L).into());
        }
        thread::sleep(Duration::from_millis(50));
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
