//! Local-file decoders. A bounded pipe stops decoding when playback pauses.
use crossbeam_channel::{Receiver, bounded};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::os::windows::process::CommandExt;
use std::{
    io::{Error, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

pub const W: usize = 1280;
pub const H: usize = 720;
pub const BLOCK: usize = 480;
pub type Samples = Box<[[f32; 2]; BLOCK]>;
static LOW_END: AtomicBool = AtomicBool::new(false);

pub fn set_low_end(enabled: bool) {
    LOW_END.store(enabled, Ordering::Relaxed);
}

pub fn decode_bounds(low_end: bool) -> [usize; 2] {
    if low_end { [960, 540] } else { [W, H] }
}

pub fn decode_max() -> [usize; 2] {
    decode_bounds(LOW_END.load(Ordering::Relaxed))
}
/// Video playback keeps the source raster. Retain the explicit legacy mode
/// and bound allocations for oversized/untrusted media.
pub fn video_size(size: [usize; 2]) -> [usize; 2] {
    if LOW_END.load(Ordering::Relaxed) {
        return fit_within(size, decode_bounds(true));
    }
    if size.contains(&0) {
        return [W, H];
    }
    if size[0].max(size[1]) > 8192 || size[0].saturating_mul(size[1]) > 8192 * 4320 {
        let limit = if size[0] >= size[1] {
            [8192, 4320]
        } else {
            [4320, 8192]
        };
        return fit_within(size, limit);
    }
    size
}

/// Exact frame rate as a rational number (for example 30000/1001 = 29.97).
#[derive(serde::Serialize, serde::Deserialize, Copy, Clone, Debug, PartialEq, Eq)]
pub struct Fps {
    pub num: u32,
    pub den: u32,
}

impl Default for Fps {
    fn default() -> Self {
        Self { num: 30, den: 1 }
    }
}

impl Fps {
    pub fn new(num: u32, den: u32) -> Self {
        if num == 0 || den == 0 {
            return Self::default();
        }
        let mut a = num;
        let mut b = den;
        while b != 0 {
            let r = a % b;
            a = b;
            b = r;
        }
        Self {
            num: num / a.max(1),
            den: den / a.max(1),
        }
    }
    pub fn as_f64(self) -> f64 {
        self.num as f64 / self.den.max(1) as f64
    }
    pub fn ffmpeg(self) -> String {
        format!("{}/{}", self.num, self.den.max(1))
    }
    pub fn label(self) -> String {
        if self.den == 1 {
            self.num.to_string()
        } else {
            let text = format!("{:.3}", self.as_f64());
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
    }
}
#[derive(serde::Serialize, serde::Deserialize, Copy, Clone, PartialEq, Default, Debug)]
pub enum Policy {
    #[default]
    Auto,
    Hardware,
    Software,
}
static POLICY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
impl Policy {
    pub fn apply(self) {
        POLICY.store(self as u8, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn current() -> Self {
        match POLICY.load(std::sync::atomic::Ordering::Relaxed) {
            1 => Self::Hardware,
            2 => Self::Software,
            _ => Self::Auto,
        }
    }
}
pub struct Rgb {
    bytes: Vec<u8>,
    pool: crossbeam_channel::Sender<Vec<u8>>,
    pub fallback: bool,
}
#[cfg(test)]
impl Rgb {
    pub(crate) fn test_pixel() -> Self {
        Self {
            bytes: vec![1, 2, 3],
            pool: bounded(1).0,
            fallback: false,
        }
    }
}
impl std::ops::Deref for Rgb {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}
impl Drop for Rgb {
    fn drop(&mut self) {
        let _ = self.pool.try_send(std::mem::take(&mut self.bytes));
    }
}
pub type Frames = Receiver<Rgb>;

/// Media diagnostics stay in one language on purpose: they name tools and
/// files, are read next to ffmpeg's own English output, and are produced on
/// worker threads that never see the interface preference.
const L: crate::text::Lang = crate::text::Lang::Zh;

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Still,
    Clip,
    Music,
}
#[derive(Clone)]
pub struct Probe {
    pub matrix: Option<Matrix>,
    pub path: PathBuf,
    pub size: [usize; 2],
    pub fps: Fps,
    pub pages: Option<std::sync::Arc<crate::pages::Pages>>,
    pub kind: Kind,
    pub length: f64,
    pub audio: bool,
    /// Cache, import queue and texture upload share a single immutable raster.
    pub poster: Option<std::sync::Arc<ColorImage>>,
}

pub fn command(name: &str) -> Command {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.join(format!("{name}.exe"))))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(format!("{name}.exe")));
    let mut cmd = Command::new(exe);
    cmd.creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .args(["-v", "error", "-protocol_whitelist", "file,pipe"]);
    cmd
}
// Request D3D11VA only on video attempts. Retry is controlled by video_reader.
fn input(path: &Path, start: f64, gpu: bool, looped: bool) -> Command {
    input_with_budget(path, start, gpu, looped, crate::hardware::decoder_threads())
}
fn input_with_budget(path: &Path, start: f64, gpu: bool, looped: bool, threads: usize) -> Command {
    let mut cmd = command("ffmpeg");
    let threads = threads.to_string();
    cmd.args([
        "-nostdin",
        "-threads",
        threads.as_str(),
        "-filter_threads",
        "1",
    ]);
    if gpu {
        cmd.args(["-hwaccel", "d3d11va"]);
    }
    // Let FFmpeg repeat inside its own process. Restarting a decoder at every
    // loop point costs a few hundred milliseconds of black, which showed up as
    // an effective 24.2 fps on a 65 s recording of a 10 s clip.
    if looped {
        cmd.args(["-stream_loop", "-1"]);
    }
    if start > 0. {
        cmd.arg("-ss").arg(start.to_string());
        if looped {
            // Keep the indexed seek but trim preroll once in the filters below.
            // With -stream_loop, a seek past the first GOP can reset the input
            // clock below zero on subsequent laps. Automatic trim loses media.
            cmd.arg("-noaccurate_seek");
        }
    }
    cmd.arg("-i").arg(path);
    cmd
}
/// Largest frame inside `max` that preserves the source aspect ratio.
pub fn fit_within(source: [usize; 2], max: [usize; 2]) -> [usize; 2] {
    if source[0] == 0 || source[1] == 0 {
        return max;
    }
    let sw = source[0].max(1) as f64;
    let sh = source[1].max(1) as f64;
    let scale = (max[0] as f64 / sw).min(max[1] as f64 / sh);
    [
        ((sw * scale).round() as usize).clamp(1, max[0]),
        ((sh * scale).round() as usize).clamp(1, max[1]),
    ]
}

enum VideoPipe {
    Rgb,
    Nv12,
}

fn picture(cmd: &mut Command, size: [usize; 2], fps: Fps, pipe: VideoPipe, loop_seek: bool) {
    let rate = fps.ffmpeg();
    // Preserve positive timestamp deltas (including variable frame rates).
    // Only a backward jump at a wrap needs a synthetic one-frame interval.
    let mut filter = if loop_seek {
        format!(
            "setpts='if(isnan(PREV_INPTS),PTS,PREV_OUTPTS+if(gt(PTS,PREV_INPTS),\
             PTS-PREV_INPTS,round(1/(TB*({rate})))))',trim=start=0,setpts=PTS-STARTPTS,"
        )
    } else {
        String::new()
    };
    let format = match pipe {
        VideoPipe::Rgb => {
            filter.push_str(&format!("fps={rate},"));
            "rgb24"
        }
        VideoPipe::Nv12 => "nv12",
    };
    filter.push_str(&format!(
        "scale={}:{}:flags=bilinear,setsar=1",
        size[0], size[1]
    ));
    cmd.args([
        "-an", "-sn", "-vf", &filter, "-pix_fmt", format, "-f", "rawvideo",
    ]);
}

fn parse_rate(value: &serde_json::Value) -> Option<Fps> {
    let text = value.as_str()?;
    let (n, d) = if let Some((num, den)) = text.split_once('/') {
        (num.parse::<u32>().ok()?, den.parse::<u32>().ok()?)
    } else {
        let rate = text.parse::<f64>().ok()?;
        if !rate.is_finite() || rate <= 0. {
            return None;
        }
        ((rate * 100000.).round() as u32, 100000u32)
    };
    if n == 0 || d == 0 {
        return None;
    }
    let fps = Fps::new(n, d);
    let rate = fps.as_f64();
    (rate.is_finite() && (1.0..=240.0).contains(&rate)).then_some(fps)
}

pub fn rgb_image(size: [usize; 2], rgb: &[u8]) -> ColorImage {
    let mut out = ColorImage::new(size, eframe::egui::Color32::BLACK);
    stage_gpu::expand_rgb(&mut out.pixels, rgb);
    out
}

/// Consume the decoder buffer. Ordinary JPEG/BMP frames never pass through
/// an intermediate RGBA image. PNG page buffers can be premultiplied in place.
pub fn owned_image(image: image::DynamicImage) -> ColorImage {
    if let image::DynamicImage::ImageRgb8(rgb) = image {
        let size = [rgb.width() as usize, rgb.height() as usize];
        return rgb_image(size, &rgb.as_raw()[..size[0] * size[1] * 3]);
    }
    owned_rgba(image.into_rgba8())
}

pub fn owned_rgba(image: image::RgbaImage) -> ColorImage {
    use eframe::egui::Color32;
    let size = [image.width() as usize, image.height() as usize];
    let len = size[0] * size[1];
    let mut bytes = image.into_raw();
    // ImageBuffer permits trailing unused storage. Do not expose those bytes
    // as pixels, or assume capacity satisfies Color32 layout requirements.
    bytes.truncate(len * 4);
    match bytemuck::try_cast_vec::<u8, Color32>(bytes) {
        Ok(mut pixels) => {
            for p in &mut pixels {
                let [r, g, b, a] = p.to_array();
                if a != 255 {
                    *p = Color32::from_rgba_unmultiplied(r, g, b, a);
                }
            }
            ColorImage { size, pixels }
        }
        Err((_, bytes)) => ColorImage::from_rgba_unmultiplied(size, &bytes),
    }
}

// Avoid two process launches for common posters. Decode headers only once.
fn local_poster(path: &std::path::Path) -> Option<Probe> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::open(path).ok()?.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 2_100_000 {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    let size = [img.width() as usize, img.height() as usize];
    Some(Probe {
        matrix: None,
        path: path.to_owned(),
        size,
        fps: Fps::default(),
        pages: None,
        kind: Kind::Still,
        length: 0.,
        audio: false,
        poster: Some(owned_image(img).into()),
    })
}
// A damaged input must not occupy an import lane indefinitely. Drain the
// pipe concurrently so a poster larger than the Windows pipe buffer can finish.
fn import_output(
    cmd: &mut Command,
    missing: &str,
    timeout: std::time::Duration,
) -> Result<Vec<u8>, String> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| missing.to_owned())?;
    let pipe = child.stdout.take().expect("piped stdout");
    let (tx, rx) = bounded(1);
    let start = std::time::Instant::now();
    thread::spawn(move || {
        let mut data = Vec::new();
        let result = pipe
            .take(16 * 1024 * 1024)
            .read_to_end(&mut data)
            .map(|_| data);
        let _ = tx.send(result);
    });
    if let Ok(Ok(bytes)) = rx.recv_timeout(timeout) {
        while start.elapsed() < timeout {
            match child.try_wait() {
                Ok(Some(_)) => return Ok(bytes),
                Ok(None) => thread::sleep(std::time::Duration::from_millis(1)),
                Err(_) => break,
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Err("媒体探测超时或中断".into())
}

const IMPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(test)]
pub fn probe(path: PathBuf) -> Result<Probe, String> {
    probe_with_legacy(path, false)
}
pub fn probe_with_legacy(path: PathBuf, legacy_office: bool) -> Result<Probe, String> {
    let path = path
        .canonicalize()
        .map_err(|_| crate::text::md_missing(L))?;
    if !path.is_file() {
        return Err(crate::text::md_not_local(L).into());
    }
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp")
        && let Some(p) = local_poster(&path)
    {
        return Ok(p);
    }
    let kind = match ext.as_str() {
        "ppt" | "pptx" | "pps" | "ppsx" | "pptm" | "ppsm" | "dps" | "dpt" | "key" | "potx"
        | "potm" | "odp" | "html" | "htm" | "pdf" => {
            return crate::pages::render(path, legacy_office);
        }
        "jpg" | "jpeg" | "png" | "bmp" | "webp" | "tif" | "tiff" | "avif" | "jfif" => Kind::Still,
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "m4v" | "wmv" | "ts" | "mts" | "m2ts" | "mpg"
        | "mpeg" | "flv" | "3gp" | "ogv" => Kind::Clip,
        "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "opus" | "aiff" | "aif" | "wma"
        | "mka" | "ac3" => Kind::Music,
        _ => return Err(crate::text::md_unsupported(L, &ext)),
    };
    let info = import_output(command("ffprobe")
        .args([
            "-show_entries",
            "stream=codec_type,codec_name,width,height,avg_frame_rate,r_frame_rate,time_base,duration_ts,nb_frames,pix_fmt,color_space,color_range,color_transfer,field_order,start_time:stream_side_data=rotation:format=duration",
            "-of",
            "json",
        ])
        .arg(&path),crate::text::md_no_ffprobe(L),IMPORT_TIMEOUT)?;
    let data: serde_json::Value =
        serde_json::from_slice(&info).map_err(|_| crate::text::md_bad_info(L))?;
    let has = |t: &str| {
        data["streams"]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s["codec_type"] == t))
    };
    let length = data["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.);
    if kind != Kind::Still && (!length.is_finite() || length <= 0.) {
        return Err(crate::text::md_no_duration(L).into());
    }
    let audio = has("audio") && kind != Kind::Still;
    let mut size = [W, H];
    let mut fps = Fps::default();
    let mut matrix = None;
    if let Some(v) = data["streams"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["codec_type"] == "video"))
    {
        size = [
            v["width"].as_u64().unwrap_or(W as u64) as usize,
            v["height"].as_u64().unwrap_or(H as u64) as usize,
        ];
        let rotation = v["side_data_list"]
            .as_array()
            .and_then(|a| a.iter().find_map(|s| s["rotation"].as_i64()))
            .unwrap_or(0);
        if rotation % 180 != 0 {
            size.swap(0, 1);
        }
        if kind == Kind::Clip && rotation == 0 {
            matrix = video_matrix(v);
        }
        fps = constant_rate(v)
            .or_else(|| parse_rate(&v["avg_frame_rate"]))
            .or_else(|| parse_rate(&v["r_frame_rate"]))
            .unwrap_or_default();
    }
    let poster = if kind != Kind::Music {
        if !has("video") {
            return Err(crate::text::md_no_video(L).into());
        }
        // Thumbnails and stills keep the source aspect ratio too.
        let max = if kind == Kind::Clip {
            [W / 4, H / 4]
        } else {
            [W, H]
        };
        let [pw, ph] = fit_within(size, max);
        let mut cmd = input(&path, 0., false, false);
        cmd.args([
            "-an",
            "-sn",
            "-vf",
            &format!("scale={pw}:{ph}:flags=bilinear,setsar=1"),
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-frames:v",
            "1",
            "pipe:1",
        ]);
        let bytes = import_output(&mut cmd, crate::text::md_no_ffmpeg(L), IMPORT_TIMEOUT)?;
        if bytes.len() != pw * ph * 3 {
            return Err(crate::text::md_first_frame(L).into());
        }
        Some(rgb_image([pw, ph], &bytes))
    } else {
        if !audio {
            return Err(crate::text::md_no_audio(L).into());
        }
        let mut cmd = input(&path, 0., false, false);
        // WMA/ASF may prime the decoder beyond the first 50 ms.
        // Require one real PCM frame under the existing import timeout.
        cmd.args(["-vn", "-frames:a", "1", "-f", "f32le", "pipe:1"]);
        let sample = import_output(&mut cmd, crate::text::md_no_ffmpeg(L), IMPORT_TIMEOUT)?;
        if sample.is_empty() {
            return Err(crate::text::md_audio_failed(L).into());
        }
        None
    };
    Ok(Probe {
        matrix,
        pages: None,
        size,
        fps,
        path,
        kind,
        length,
        audio,
        poster: poster.map(Into::into),
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Matrix {
    Bt601,
    Bt709,
}

// Some MP4 muxers round the end of a CFR stream to the next timestamp tick.
// Accept that rounding only with a matching frame count and a fine timebase.
// The native reader still validates every presentation timestamp.
fn constant_rate(v: &serde_json::Value) -> Option<Fps> {
    let avg = parse_rate(&v["avg_frame_rate"])?;
    let rate = parse_rate(&v["r_frame_rate"])?;
    if avg == rate {
        return Some(rate);
    }
    let frames = v["nb_frames"].as_str()?.parse::<u64>().ok()? as f64;
    let ticks = v["duration_ts"].as_u64()? as f64;
    let (n, d) = v["time_base"].as_str()?.split_once('/')?;
    let tick = n.parse::<u32>().ok()? as f64 / d.parse::<u32>().ok()? as f64;
    if frames < 1. || ticks < 1. || !(tick > 0. && tick <= 0.001) {
        return None;
    }
    let duration = ticks * tick;
    let ideal = frames / rate.as_f64();
    ((duration - ideal).abs() <= tick + f64::EPSILON * duration
        && (avg.as_f64() - rate.as_f64()).abs() * duration <= 0.001
        && (avg.as_f64() * duration - frames).abs() <= 0.001)
        .then_some(rate)
}

// Match libswscale's BT.601 default for untagged SDR. Other transfer
// functions, variable rates, edit offsets and rotations stay with FFmpeg.
fn video_matrix(v: &serde_json::Value) -> Option<Matrix> {
    let attr = |name: &str| v[name].as_str().unwrap_or("unknown");
    if !matches!(attr("codec_name"), "h264" | "hevc")
        || attr("pix_fmt") != "yuv420p"
        || !matches!(attr("color_range"), "unknown" | "tv")
        || !matches!(
            attr("color_transfer"),
            "unknown" | "bt709" | "smpte170m" | "bt470bg"
        )
        || !matches!(attr("field_order"), "unknown" | "progressive")
        || attr("start_time")
            .parse::<f64>()
            .is_ok_and(|s| s.abs() > 0.001)
        || constant_rate(v).is_none()
    {
        return None;
    }
    match attr("color_space") {
        "bt709" => Some(Matrix::Bt709),
        "unknown" | "smpte170m" | "bt470bg" => Some(Matrix::Bt601),
        _ => None,
    }
}
/// The reader owns the child and reaps it on EOF or consumer cancellation.
fn decode<T: Send + 'static>(
    mut cmd: Command,
    depth: usize,
    mut read: impl FnMut(&mut dyn Read) -> Result<T, Error> + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = bounded(depth);
    thread::spawn(move || {
        let Ok(mut child) = cmd.arg("pipe:1").stdout(Stdio::piped()).spawn() else {
            return;
        };
        if let Some(mut pipe) = child.stdout.take() {
            while let Ok(frame) = read(&mut pipe) {
                if tx.send(frame).is_err() {
                    break;
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    });
    rx
}
pub fn camera(name: &str) -> Frames {
    let mut cmd = command("ffmpeg");
    cmd.args(["-f", "dshow", "-i", &format!("video={name}")]);
    cmd.args(["-an","-vf","fps=30,scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,setsar=1","-pix_fmt","rgb24","-f","rawvideo"]);
    video_reader(cmd, None, 2, [W, H])
}

// This is only the FFmpeg RGB bridge. Native MF/DXGI gets first refusal
// in Stream::open, without a GPU -> CPU readback. At high frame rates that
// extra readback can dominate when the compositor is also busy. Keep small
// CPUs on the original hardware-first budget and respect manual overrides.
fn rgb_strategy(
    policy: Policy,
    hardware: bool,
    cores: usize,
    size: [usize; 2],
    fps: Fps,
) -> (bool, Option<bool>, usize) {
    let pixels = size[0].saturating_mul(size[1]);
    let high_rate =
        cores >= 16 && pixels <= 2560 * 1440 && pixels as f64 * fps.as_f64() >= 1920. * 1080. * 50.;
    let threads = if high_rate {
        4
    } else {
        crate::hardware::decode_budget(cores)
    };
    let (first_gpu, retry_gpu) = match policy {
        Policy::Hardware => (true, None),
        Policy::Software => (false, None),
        Policy::Auto if !hardware => (false, None),
        Policy::Auto => (!high_rate, Some(high_rate)),
    };
    (first_gpu, retry_gpu, threads)
}

/// CPU retry lookahead per deck. Two frames cover a 60 ms scheduler hiccup
/// at 30 Hz, three at high rates, subject to the RGB byte limit. D3D11 can
/// reserve additional NV12 slots independently of this bound.
pub fn lookahead(size: [usize; 2], fps: Fps) -> usize {
    let temporal = if fps.as_f64() <= 30. { 2 } else { 3 };
    rgb_capacity(size).min(temporal)
}

// A standalone RGB pipe still needs three ready frames to catch up on one
// 100 ms tick at 30 fps without waiting. UHD retains one frame at full size.
pub(crate) fn rgb_capacity([w, h]: [usize; 2]) -> usize {
    let bytes = w.saturating_mul(h).saturating_mul(3).max(1);
    (20 * 1024 * 1024 / bytes).clamp(1, 3)
}

pub fn video(path: &Path, start: f64, looped: bool, frame_size: [usize; 2], fps: Fps) -> Frames {
    let (first, retry) = video_commands(path, start, looped, frame_size, fps, Policy::current());
    video_reader(first, retry, rgb_capacity(frame_size), frame_size)
}

fn video_commands(
    path: &Path,
    start: f64,
    looped: bool,
    frame_size: [usize; 2],
    fps: Fps,
    policy: Policy,
) -> (Command, Option<(Command, bool)>) {
    let (first, retry, threads) = rgb_strategy(
        policy,
        crate::hardware::hardware_decode(),
        crate::hardware::cores(),
        frame_size,
        fps,
    );
    let attempt = |gpu| {
        let mut cmd = if gpu {
            input(path, start, true, looped)
        } else {
            input_with_budget(path, start, false, looped, threads)
        };
        picture(
            &mut cmd,
            frame_size,
            fps,
            VideoPipe::Rgb,
            looped && start > 0.,
        );
        // Raw output does not require another frame-parallel encoder pool.
        cmd.args(["-threads:v", "1"]);
        cmd
    };
    (attempt(first), retry.map(|gpu| (attempt(gpu), !gpu)))
}

/// The MF reader relinquishes its device and switches to FFmpeg on its own
/// thread. The consumer drains earlier native frames before this RGB tail.
pub fn resume_video(
    path: &Path,
    start: f64,
    looped: bool,
    size: [usize; 2],
    fps: Fps,
    policy: Policy,
    publish: impl FnMut(Rgb) -> bool,
) {
    let (first, retry) = video_commands(path, start, looped, size, fps, policy);
    pump_video(first, retry, lookahead(size, fps), size, publish);
}

fn video_reader(
    first: Command,
    retry: Option<(Command, bool)>,
    depth: usize,
    frame_size: [usize; 2],
) -> Frames {
    let (tx, rx) = bounded(depth);
    thread::spawn(move || {
        pump_video(first, retry, depth, frame_size, |frame| {
            tx.send(frame).is_ok()
        });
    });
    rx
}

/// Lifetime of a single raw-video decoder attempt. Dropping a cancelled
/// or incompatible NV12 attempt reaps it before the RGB retry starts.
pub(crate) struct RawPipe {
    child: std::process::Child,
    pipe: Box<dyn Read>,
}
impl RawPipe {
    fn open(mut cmd: Command) -> Option<Self> {
        let (reader, output) = match stage_gpu::decoder_pipe() {
            Ok((read, write)) => (Some(read), Stdio::from(write)),
            Err(_) => (None, Stdio::piped()),
        };
        let mut child = cmd.arg("pipe:1").stdout(output).spawn().ok()?;
        // The parent must not keep a writer alive if the decoder exits.
        drop(cmd);
        let pipe = reader
            .map(|p| Box::new(p) as Box<dyn Read>)
            .or_else(|| child.stdout.take().map(|p| Box::new(p) as Box<dyn Read>));
        if let Some(pipe) = pipe {
            Some(Self { child, pipe })
        } else {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
    pub(crate) fn read_exact(&mut self, bytes: &mut [u8]) -> std::io::Result<()> {
        self.pipe.read_exact(bytes)
    }
}
impl Drop for RawPipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn nv12_pipe(
    path: &Path,
    start: f64,
    looped: bool,
    size: [usize; 2],
    fps: Fps,
) -> Option<RawPipe> {
    let (_, _, threads) =
        rgb_strategy(Policy::Software, false, crate::hardware::cores(), size, fps);
    let mut cmd = input_with_budget(path, start, false, looped, threads);
    // Only a validated, unrotated CFR source can take this route. Cadence
    // belongs to the deck. Re-timing a loop using the container PTS may
    // repeat the last picture when an AAC packet spans the loop boundary.
    picture(&mut cmd, size, fps, VideoPipe::Nv12, looped && start > 0.);
    cmd.args(["-fps_mode", "passthrough", "-threads:v", "1"]);
    RawPipe::open(cmd)
}

fn pump_video(
    first: Command,
    retry: Option<(Command, bool)>,
    depth: usize,
    frame_size: [usize; 2],
    mut publish: impl FnMut(Rgb) -> bool,
) {
    let (pool, free) = bounded::<Vec<u8>>(depth + 1);
    let bytes_len = frame_size[0] * frame_size[1] * 3;
    for (cmd, fallback) in std::iter::once((first, false)).chain(retry) {
        let Some(mut pipe) = RawPipe::open(cmd) else {
            continue;
        };
        let mut received = false;
        loop {
            let mut bytes = free.try_recv().unwrap_or_else(|_| vec![0; bytes_len]);
            if pipe.read_exact(&mut bytes).is_err() {
                break;
            }
            // Probe a failed hardware attempt only when the software
            // retry actually produced a frame. A single bad codec
            // must never disable hardware for every other file.
            if !received && fallback {
                crate::hardware::probe();
            }
            received = true;
            if !publish(Rgb {
                bytes,
                pool: pool.clone(),
                fallback,
            }) {
                break;
            }
        }
        if received {
            break;
        }
    }
}
pub fn sound(path: &Path, start: f64, rate: u32, looped: bool) -> Receiver<Samples> {
    let mut cmd = input(path, start, false, looped);
    if looped && start > 0. {
        // Preserve the first packet's offset; count decoded samples across
        // wraps in the input rate before resampling to the mixer rate.
        cmd.args([
            "-af",
            "asettb=1/sr,asetpts=STARTPTS+N,atrim=start=0,asetpts=N",
        ]);
    }
    cmd.args(["-vn", "-ac", "2", "-ar", &rate.to_string(), "-f", "f32le"]);
    decode(cmd, 24, |pipe| {
        let mut buf = [0u8; BLOCK * 8];
        pipe.read_exact(&mut buf)?;
        let mut frames = Box::new([[0.; 2]; BLOCK]);
        for (f, b) in frames.iter_mut().zip(buf.as_chunks::<8>().0.iter()) {
            f[0] = f32::from_le_bytes(b[..4].try_into().unwrap());
            f[1] = f32::from_le_bytes(b[4..].try_into().unwrap());
        }
        Ok(frames)
    })
}
pub fn texture(ctx: &Context, image: impl Into<eframe::egui::ImageData>) -> TextureHandle {
    ctx.load_texture("source", image, TextureOptions::LINEAR)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_missing_file() {
        assert!(probe("not-here.mp4".into()).is_err())
    }
    #[test]
    #[ignore = "requires VRUST_FORMAT_DIR with 16 media samples"]
    fn extended_formats() {
        let dir = PathBuf::from(std::env::var_os("VRUST_FORMAT_DIR").unwrap());
        for (kind, items) in [
            (Kind::Still, "tif tiff avif jfif"),
            (Kind::Clip, "mts m2ts mpg mpeg flv 3gp ogv"),
            (Kind::Music, "aiff aif wma mka ac3"),
        ] {
            for ext in items.split_whitespace() {
                let p = probe(dir.join(format!("fixture.{ext}")))
                    .unwrap_or_else(|e| panic!("{ext}: {e}"));
                assert_eq!(p.kind, kind);
                if kind == Kind::Clip {
                    let mut frames = video(&p.path, 0., false, [160, 90], p.fps).into_iter();
                    let first = frames.next().unwrap();
                    assert!(frames.take(25).any(|frame| frame[..] != first[..]), "{ext}");
                } else if kind == Kind::Music {
                    assert!(
                        sound(&p.path, 0., 48000, false)
                            .into_iter()
                            .any(|block| block.iter().any(|sample| sample[0].abs() > 0.01))
                    );
                } else {
                    assert!(p.poster.is_some());
                }
                println!("{ext} ok");
            }
        }
    }
    #[test]
    fn fit_within_preserves_aspect_ratio() {
        assert_eq!(fit_within([1920, 1080], [W, H]), [1280, 720]);
        assert_eq!(fit_within([1440, 1080], [W, H]), [960, 720]);
        assert_eq!(fit_within([1080, 1920], [W, H]), [405, 720]);
        assert_eq!(fit_within([0, 0], [W, H]), [W, H]);
    }
    #[test]
    fn import_timeout_reaps_slow_child() {
        let mut cmd = Command::new("powershell.exe");
        cmd.creation_flags(0x08000000).args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 10",
        ]);
        let start = std::time::Instant::now();
        let err =
            import_output(&mut cmd, "missing", std::time::Duration::from_millis(100)).unwrap_err();
        assert!(err.contains("超时") && start.elapsed().as_secs() < 5);
    }

    #[test]
    fn low_end_mode_lowers_internal_decode_target() {
        assert_eq!(decode_bounds(false), [W, H]);
        assert_eq!(decode_bounds(true), [960, 540]);
    }
    #[test]
    fn rgb_readback_preserves_small_cpu_and_explicit_decoder_choices() {
        let plan = |policy, hardware, cores, size, hz| {
            rgb_strategy(policy, hardware, cores, size, Fps::new(hz, 1))
        };
        let hd = [1920, 1080];
        assert_eq!(plan(Policy::Auto, true, 4, hd, 60), (true, Some(false), 1));
        assert_eq!(plan(Policy::Auto, true, 8, hd, 60), (true, Some(false), 2));
        assert_eq!(plan(Policy::Auto, true, 24, hd, 60), (false, Some(true), 4));
        assert_eq!(plan(Policy::Auto, true, 24, hd, 30), (true, Some(false), 3));
        assert_eq!(
            plan(Policy::Auto, true, 24, [3840, 2160], 60),
            (true, Some(false), 3)
        );
        assert_eq!(plan(Policy::Hardware, true, 24, hd, 60).1, None);
        assert!(plan(Policy::Hardware, true, 24, hd, 60).0);
        assert_eq!(plan(Policy::Software, true, 24, hd, 60), (false, None, 4));
        assert_eq!(plan(Policy::Auto, false, 4, hd, 60), (false, None, 1));
    }
    #[test]
    fn owned_posters_reuse_the_rgba_allocation_and_match_premultiplied_pixels() {
        let rgba =
            image::RgbaImage::from_fn(256, 2, |x, y| image::Rgba([x as u8, 115, y as u8, x as u8]));
        let expected = ColorImage::from_rgba_unmultiplied([256, 2], &rgba);
        let raw = rgba.as_ptr();
        let converted = owned_rgba(rgba);
        assert_eq!(converted.pixels.as_ptr().cast::<u8>(), raw);
        assert_eq!(converted.pixels, expected.pixels);
        let rgb = image::RgbImage::from_fn(29, 19, |x, y| image::Rgb([x as u8, 115, y as u8]));
        let expected = ColorImage::from_rgb([29, 19], &rgb);
        assert_eq!(owned_image(rgb.into()).pixels, expected.pixels);
        let with_tail = image::RgbaImage::from_raw(1, 1, vec![7, 8, 9, 255, 42]).unwrap();
        assert_eq!(owned_rgba(with_tail).pixels[0].to_array(), [7, 8, 9, 255]);
    }

    #[test]
    fn queue_budget_preserves_cadence_and_bounds_large_frames() {
        for (rate, slots) in [(25, 2), (30, 2), (50, 3), (60, 3)] {
            let fps = Fps::new(rate, 1);
            assert_eq!(lookahead([1920, 1080], fps), slots);
            assert_eq!(lookahead([3840, 2160], fps), 1);
            assert_eq!(lookahead([8192, 4320], fps), 1);
            assert_eq!(lookahead([usize::MAX; 2], fps), 1);
        }
        assert_eq!(lookahead([1280, 720], Fps::new(30000, 1001)), 2);
        assert_eq!(rgb_capacity([1920, 1080]), 3);
        assert_eq!(rgb_capacity([3840, 2160]), 1);
    }

    #[test]
    fn timestamp_rounding_does_not_disable_native_cfr() {
        let v = serde_json::json!({
            "codec_name":"hevc","pix_fmt":"yuv420p","color_range":"tv",
            "color_space":"bt709","avg_frame_rate":"999149997/16652500",
            "r_frame_rate":"60/1","time_base":"1/1000000",
            "duration_ts":222033334,"nb_frames":"13322"
        });
        assert_eq!(constant_rate(&v), Some(Fps::new(60, 1)));
        assert_eq!(video_matrix(&v), Some(Matrix::Bt709));
        for (key, value) in [
            ("nb_frames", serde_json::json!("13321")),
            ("nb_frames", serde_json::Value::Null),
            ("duration_ts", serde_json::json!(222033336)),
            ("time_base", serde_json::json!("0/0")),
            ("time_base", serde_json::json!("1/0")),
            ("avg_frame_rate", serde_json::json!("60000/1001")),
        ] {
            let mut changed = v.clone();
            changed[key] = value;
            assert_eq!(video_matrix(&changed), None, "{key}");
        }
    }
    #[test]
    fn parses_frame_rates() {
        assert_eq!(
            parse_rate(&serde_json::json!("25/1")),
            Some(Fps::new(25, 1))
        );
        assert_eq!(
            parse_rate(&serde_json::json!("30000/1001")),
            Some(Fps::new(30000, 1001))
        );
        assert_eq!(
            parse_rate(&serde_json::json!("60000/1001")),
            Some(Fps::new(60000, 1001))
        );
        assert_eq!(parse_rate(&serde_json::json!("0/0")), None);
        assert_eq!(parse_rate(&serde_json::json!("n/a")), None);
    }
    #[test]
    #[ignore = "requires FFmpeg with libx264 and AAC"]
    fn late_loop_seek_keeps_audio_and_both_video_pipes_in_phase() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("seek pulse.mp4");
        let created = command("ffmpeg")
            .args([
                "-nostdin", "-f", "lavfi", "-i",
                "color=black:s=320x180:r=30,drawbox=t=fill:color=white:enable='between(mod(n,30),6,11)'",
                "-f", "lavfi", "-i",
                "aevalsrc='0.28*sin(2*PI*440*t)*between(mod(n,48000),9600,19199)':s=48000",
                "-t", "3", "-c:v", "libx264", "-threads:v", "1", "-g", "60",
                "-keyint_min", "60", "-sc_threshold", "0", "-c:a", "aac",
            ])
            .arg(&path)
            .stderr(Stdio::inherit())
            .status().unwrap();
        assert!(created.success());
        // GOP starts at 2 s. The next flash and sound are at 3.2 s.
        let start = 2.65;
        let size = [320, 180];
        let fps = Fps::new(30, 1);
        let (rgb, _) = video_commands(&path, start, true, size, fps, Policy::Software);
        for (mut pipe, bytes) in [
            (RawPipe::open(rgb).unwrap(), 320 * 180 * 3),
            (
                nv12_pipe(&path, start, true, size, fps).unwrap(),
                320 * 180 * 3 / 2,
            ),
        ] {
            let mut frame = vec![0; bytes];
            for n in 0..190 {
                pipe.read_exact(&mut frame).unwrap();
                assert_eq!(
                    frame[0] > 128,
                    (6..12).contains(&((80 + n) % 30)),
                    "frame {n}, {bytes} B"
                );
            }
        }
        for rate in [48000, 44100] {
            let audio = sound(&path, start, rate, true);
            let mut pulses = Vec::new();
            let mut loud = false;
            for n in 0..(rate as usize * 6 / BLOCK) {
                let block = audio
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
                let high = block.iter().any(|sample| sample[0].abs() > 0.05);
                if high && !loud {
                    pulses.push(n * BLOCK);
                }
                loud = high;
            }
            assert_eq!(pulses.len(), 6, "{rate} Hz at {pulses:?}");
            for (second, pulse) in pulses.into_iter().enumerate() {
                let expected = (second * 100 + 55) * rate as usize / 100;
                assert!(
                    pulse.abs_diff(expected) <= BLOCK,
                    "{rate} Hz at {pulse}, expected {expected}"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires local FFmpeg and a generated fixture"]
    fn fixture() {
        let fixture = std::env::var("VRUST_FIXTURE")
            .expect("set VRUST_FIXTURE to a generated 3 s H.264/AAC clip");
        let p = probe(fixture.into()).unwrap();
        assert_eq!(p.kind, Kind::Clip);
        assert!(p.audio && p.length > 2.9);
        assert!((p.fps.as_f64() - 30.).abs() < 0.01);
        assert_eq!(
            p.poster.as_ref().unwrap().size,
            fit_within(p.size, [W / 4, H / 4])
        );
        let mut sw = input(&p.path, 0., false, false);
        picture(&mut sw, [W, H], Fps::default(), VideoPipe::Rgb, false);
        let retry = video_reader(
            Command::new("invalid-vrust-test-command.exe"),
            Some((sw, true)),
            1,
            [W, H],
        );
        assert!(
            retry
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
                .fallback
        );
        drop(retry);
        let target = fit_within(p.size, [W, H]);
        let rx = video(&p.path, 0., false, target, p.fps);
        let timer = std::time::Instant::now();
        let mut count = 0;
        let mut first = None;
        for frame in rx {
            assert_eq!(frame.len(), target[0] * target[1] * 3);
            if first.is_none() {
                first = Some(timer.elapsed());
            }
            count += 1;
        }
        println!(
            "frames={count} first={:?} total={:?}",
            first.unwrap(),
            timer.elapsed()
        );
        assert_eq!(count, 90);
        let mut audio = sound(&p.path, 1., 48000, false).into_iter();
        assert!(audio.any(|block| block.iter().any(|x| x[0].abs() > 0.01)));
    }
    #[test]
    #[ignore = "requires 25fps FFmpeg fixture (VRUST_FIXTURE_25)"]
    fn native_25fps_fixture() {
        let fixture = std::env::var("VRUST_FIXTURE_25")
            .expect("set VRUST_FIXTURE_25 to a generated 3 s 25 fps clip");
        let p = probe(fixture.into()).unwrap();
        assert_eq!(p.kind, Kind::Clip);
        assert_eq!(p.fps, Fps::new(25, 1));
        let target = fit_within(p.size, [W, H]);
        let rx = video(&p.path, 0., false, target, p.fps);
        let mut count = 0;
        for _ in rx {
            count += 1;
        }
        assert_eq!(count, 75);
    }
    #[test]
    #[ignore = "requires NTSC FFmpeg fixtures (VRUST_FIXTURE_2997 / VRUST_FIXTURE_5994)"]
    fn native_ntsc_fixtures() {
        for (env, rate, frames) in [
            (
                "VRUST_FIXTURE_2997",
                Fps::new(30000, 1001),
                (89usize..=90).collect::<Vec<_>>(),
            ),
            (
                "VRUST_FIXTURE_5994",
                Fps::new(60000, 1001),
                (179usize..=180).collect::<Vec<_>>(),
            ),
        ] {
            let fixture = std::env::var(env)
                .unwrap_or_else(|_| panic!("set {env} to a generated 3 s NTSC clip"));
            let p = probe(fixture.into()).unwrap();
            assert_eq!(p.fps, rate, "{env}");
            let target = fit_within(p.size, [W, H]);
            let mut count = 0;
            for _ in video(&p.path, 0., false, target, p.fps) {
                count += 1;
            }
            assert!(frames.contains(&count), "{env}: frames={count}");
        }
    }
    #[test]
    fn native_video_matrix_requires_simple_sdr_cfr() {
        let base = serde_json::json!({
            "codec_name":"h264","pix_fmt":"yuv420p","color_range":"tv",
            "color_transfer":"unknown","field_order":"progressive",
            "start_time":"0.000000","avg_frame_rate":"30/1","r_frame_rate":"30/1",
            "color_space":"unknown"
        });
        assert_eq!(video_matrix(&base), Some(Matrix::Bt601));
        let mut tagged = base.clone();
        tagged["color_space"] = "bt709".into();
        assert_eq!(video_matrix(&tagged), Some(Matrix::Bt709));
        let mut ten_bit = base.clone();
        ten_bit["pix_fmt"] = "yuv420p10le".into();
        assert_eq!(video_matrix(&ten_bit), None);
        let mut vfr = base.clone();
        vfr["avg_frame_rate"] = "2997/100".into();
        assert_eq!(video_matrix(&vfr), None);
        let mut bt2020 = base;
        bt2020["color_space"] = "bt2020nc".into();
        assert_eq!(video_matrix(&bt2020), None);
    }
}
#[cfg(test)]
#[test]
#[ignore = "needs local FFmpeg fixture"]
fn import_bench() {
    let fixture =
        std::env::var("VRUST_FIXTURE").expect("set VRUST_FIXTURE to a local video fixture");
    let p = std::path::PathBuf::from(fixture);
    for _ in 0..5 {
        let start = std::time::Instant::now();
        let probe = probe(p.clone()).unwrap();
        assert_eq!(probe.poster.unwrap().size, [W / 4, H / 4]);
        println!("probe {:?}", start.elapsed());
    }
}

#[test]
fn poster_import_keeps_portrait_pixels() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("side.png");
    image::RgbaImage::new(360, 1080).save(&file).unwrap();
    assert_eq!(probe(file).unwrap().poster.unwrap().size, [360, 1080]);
}
