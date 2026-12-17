//! Local-file decoders. A bounded pipe stops decoding when playback pauses.
use crossbeam_channel::{Receiver, bounded};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::os::windows::process::CommandExt;
use std::{
    io::{Error, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

pub const W: usize = 1280;
pub const H: usize = 720;
pub const FPS: f64 = 30.;
pub const BLOCK: usize = 480;
pub type Samples = Box<[[f32; 2]; BLOCK]>;
#[derive(serde::Serialize, serde::Deserialize, Copy, Clone, PartialEq, Default)]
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

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Still,
    Clip,
    Music,
}
#[derive(Clone)]
pub struct Probe {
    pub path: PathBuf,
    pub size: [usize; 2],
    pub pages: Option<std::sync::Arc<crate::pages::Pages>>,
    pub kind: Kind,
    pub length: f64,
    pub audio: bool,
    pub poster: Option<ColorImage>,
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
    let mut cmd = command("ffmpeg");
    let threads = crate::hardware::decoder_threads().to_string();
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

fn picture(cmd: &mut Command, still: bool, size: [usize; 2]) {
    let filter = format!(
        "{}scale={}:{}:flags=bilinear,setsar=1",
        if still { "" } else { "fps=30," },
        size[0],
        size[1]
    );
    cmd.args([
        "-an", "-sn", "-vf", &filter, "-pix_fmt", "rgb24", "-f", "rawvideo",
    ]);
}
pub fn probe(path: PathBuf) -> Result<Probe, String> {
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
    let kind = match ext.as_str() {
        "ppt" | "pptx" | "ppsx" | "pdf" => return crate::pages::render(path),
        "jpg" | "jpeg" | "png" | "bmp" | "webp" => Kind::Still,
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "m4v" | "wmv" | "ts" => Kind::Clip,
        "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "opus" => Kind::Music,
        _ => return Err(crate::text::md_unsupported(L, &ext)),
    };
    let info = command("ffprobe")
        .args([
            "-show_entries",
            "stream=codec_type,width,height:stream_side_data=rotation:format=duration",
            "-of",
            "json",
        ])
        .arg(&path)
        .output()
        .map_err(|_| crate::text::md_no_ffprobe(L))?;
    let data: serde_json::Value =
        serde_json::from_slice(&info.stdout).map_err(|_| crate::text::md_bad_info(L))?;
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
        let sample = cmd.output().map_err(|_| crate::text::md_no_ffmpeg(L))?;
        let bytes = sample.stdout;
        if bytes.len() != pw * ph * 3 {
            return Err(crate::text::md_first_frame(L).into());
        }
        Some(ColorImage::from_rgb([pw, ph], &bytes))
    } else {
        if !audio {
            return Err(crate::text::md_no_audio(L).into());
        }
        let mut cmd = input(&path, 0., false, false);
        cmd.args(["-vn", "-t", "0.05", "-f", "f32le", "pipe:1"]);
        let sample = cmd.output().map_err(|_| crate::text::md_no_ffmpeg(L))?;
        if sample.stdout.is_empty() {
            return Err(crate::text::md_audio_failed(L).into());
        }
        None
    };
    Ok(Probe {
        pages: None,
        size,
        path,
        kind,
        length,
        audio,
        poster,
    })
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
pub fn video(path: &Path, start: f64, looped: bool, frame_size: [usize; 2]) -> Frames {
    let policy = Policy::current();
    let attempt = |gpu| {
        let mut cmd = input(path, start, gpu, looped);
        picture(&mut cmd, false, frame_size);
        cmd
    };
    // Auto follows what the machine reported. Without a listed accelerator the
    // GPU attempt can only fail, and a failed attempt costs a decoder start
    // before the retry runs.
    let gpu = match policy {
        Policy::Hardware => true,
        Policy::Software => false,
        Policy::Auto => crate::hardware::hardware_decode(),
    };
    video_reader(
        attempt(gpu),
        (policy == Policy::Auto && gpu).then(|| attempt(false)),
        3,
        frame_size,
    )
}
fn video_reader(
    first: Command,
    retry: Option<Command>,
    depth: usize,
    frame_size: [usize; 2],
) -> Frames {
    let (tx, rx) = bounded(depth);
    thread::spawn(move || {
        let (pool, free) = bounded::<Vec<u8>>(depth + 1);
        let bytes_len = frame_size[0] * frame_size[1] * 3;
        for (index, mut cmd) in std::iter::once(first).chain(retry).enumerate() {
            let Ok(mut child) = cmd.arg("pipe:1").stdout(Stdio::piped()).spawn() else {
                continue;
            };
            let mut received = false;
            if let Some(mut pipe) = child.stdout.take() {
                loop {
                    let mut bytes = free.try_recv().unwrap_or_else(|_| vec![0; bytes_len]);
                    if pipe.read_exact(&mut bytes).is_err() {
                        break;
                    }
                    received = true;
                    if tx
                        .send(Rgb {
                            bytes,
                            pool: pool.clone(),
                            fallback: index > 0,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            if received {
                break;
            }
        }
    });
    rx
}
pub fn sound(path: &Path, start: f64, rate: u32, looped: bool) -> Receiver<Samples> {
    let mut cmd = input(path, start, false, looped);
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
pub fn texture(ctx: &Context, image: ColorImage) -> TextureHandle {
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
    fn fit_within_preserves_aspect_ratio() {
        assert_eq!(fit_within([1920, 1080], [W, H]), [1280, 720]);
        assert_eq!(fit_within([1440, 1080], [W, H]), [960, 720]);
        assert_eq!(fit_within([1080, 1920], [W, H]), [405, 720]);
        assert_eq!(fit_within([0, 0], [W, H]), [W, H]);
    }
    #[test]
    #[ignore = "requires local FFmpeg and a generated fixture"]
    fn fixture() {
        let fixture = std::env::var("VRUST_FIXTURE")
            .expect("set VRUST_FIXTURE to a generated 3 s H.264/AAC clip");
        let p = probe(fixture.into()).unwrap();
        assert_eq!(p.kind, Kind::Clip);
        assert!(p.audio && p.length > 2.9);
        assert_eq!(
            p.poster.as_ref().unwrap().size,
            fit_within(p.size, [W / 4, H / 4])
        );
        let mut sw = input(&p.path, 0., false, false);
        picture(&mut sw, false, [W, H]);
        let retry = video_reader(
            Command::new("invalid-vrust-test-command.exe"),
            Some(sw),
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
        let rx = video(&p.path, 0., false, target);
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
