//! Built-in benchmark: runs a short representative scene with the current
//! decode/output/recording settings and reports back to the settings panel.
//!
//! The benchmark is executed in a separate V-Rust process (`--benchmark`) so
//! the operator's project and output state are never modified. The parent
//! passes the current output frame rate, recording height and preferences via
//! environment variables; the child renders a generated 1080p H.264/AAC clip,
//! records it to a temporary MP4 and writes a JSON report.

use crate::media::{self, Fps};
use crate::{Console, Fx, TakeResult};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const BENCH_SECONDS: f64 = 10.0;

#[derive(Clone, Debug)]
pub struct BenchConfig {
    pub fps: Fps,
    pub height: u16,
    pub seconds: f64,
    pub clip: PathBuf,
    pub record: PathBuf,
    pub result: PathBuf,
    pub input: Option<PathBuf>,
    pub playback_only: bool,
    pub keep_recording: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkReport {
    #[serde(default)]
    pub render: crate::desktop::RenderStats,
    pub version: String,
    pub timestamp: u64,
    pub seconds: f64,
    pub source_fps: String,
    pub output_fps: String,
    pub output_height: u16,
    pub low_end: bool,
    pub decode_policy: String,
    pub hardware: String,
    pub frames_read: u64,
    pub submitted: u64,
    pub dropped: u64,
    pub drop_percent: f64,
    pub first_ms: Option<u64>,
    pub software_fallback: bool,
    pub encoder_repeats: u64,
    pub encoder_ok: bool,
    #[serde(default)]
    pub(crate) recording: Option<crate::encoder::Delivery>,
    #[serde(default)]
    pub playback_grade: String,
    #[serde(default)]
    pub unconsumed_frames: u64,
    pub encoder_result: String,
    pub recorded_bytes: u64,
    pub grade: String,
    #[serde(default)]
    pub playback_only: bool,
    #[serde(default)]
    pub media_ms: u64,
    #[serde(default)]
    pub measured_ms: u64,
    #[serde(default)]
    pub frame_size: [usize; 2],
    #[serde(default)]
    pub gpu_video: bool,
    #[serde(default)]
    pub nv12_upload: bool,
    #[serde(default)]
    pub samples: Vec<Sample>,
}

/// [elapsed milliseconds, media position in milliseconds, submissions, dropped].
pub type Sample = [u64; 4];

#[derive(Clone, Copy)]
pub enum BenchPhase {
    Waiting,
    Arming,
    Running { started: Instant },
    Finishing { started: Instant, early_error: bool },
    Done,
}

pub struct BenchRun {
    pub cfg: BenchConfig,
    pub id: usize,
    pub phase: BenchPhase,
    preparing_since: Instant,
    pub samples: Vec<Sample>,
}

impl BenchConfig {
    /// Only present when this process was started with `--benchmark`.
    pub fn from_env() -> Option<Self> {
        if !std::env::args_os().any(|a| a == "--benchmark") {
            return None;
        }
        let fps_text = std::env::var("VRUST_BENCH_FPS").unwrap_or_else(|_| "30/1".into());
        let fps = parse_fps(&fps_text).unwrap_or_default();
        let height = std::env::var("VRUST_BENCH_HEIGHT")
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|h| [0, 720, 1080, 1440, 2160].contains(h))
            .unwrap_or(0);
        let seconds = std::env::var("VRUST_BENCH_SECONDS")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|s| s.is_finite() && (2.0..=60.0).contains(s))
            .unwrap_or(BENCH_SECONDS);
        let result = std::env::var_os("VRUST_BENCH_RESULT")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("vrust-benchmark.json"));
        let pid = std::process::id();
        let salt = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("vrust-benchmark-{pid}-{salt}"));
        Some(Self {
            fps,
            height,
            seconds,
            clip: base.with_extension("mp4"),
            record: base.with_extension("record.mp4"),
            result,
            input: std::env::var_os("VRUST_BENCH_MEDIA").map(PathBuf::from),
            playback_only: std::env::var("VRUST_BENCH_PLAYBACK_ONLY").is_ok_and(|s| s == "1"),
            keep_recording: std::env::var("VRUST_BENCH_KEEP_RECORDING").is_ok_and(|s| s == "1"),
        })
    }
}

fn parse_fps(text: &str) -> Option<Fps> {
    let (n, d) = text.split_once('/').unwrap_or((text, "1"));
    let n: u32 = n.trim().parse().ok()?;
    let d: u32 = d.trim().parse().ok()?;
    if n == 0 || d == 0 {
        return None;
    }
    Some(Fps::new(n, d))
}

/// Generate a representative 1080p H.264/AAC scene at the requested frame rate.
pub fn prepare(cfg: &BenchConfig) -> Result<(), String> {
    if let Some(path) = &cfg.input {
        if !path.is_file() || cfg.result.exists() {
            return Err("Use a local video and a new report path".into());
        }
        let probe = media::probe_with_legacy(path.clone(), false)?;
        if !matches!(probe.kind, crate::media::Kind::Clip) || probe.length < cfg.seconds {
            return Err("Input must cover the requested video duration".into());
        }
        return Ok(());
    }
    let rate = cfg.fps.ffmpeg();
    let duration = format!("{:.3}", cfg.seconds + 1.5);
    let mut cmd = media::command("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        &format!("testsrc2=size=1920x1080:rate={rate}"),
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440",
        "-t",
        &duration,
        "-r",
        &rate,
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        "-shortest",
        "-n",
    ])
    .arg(&cfg.clip);
    let status = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("cannot start FFmpeg for benchmark: {e}"))?;
    if !status.success() || !cfg.clip.is_file() {
        return Err(format!("benchmark fixture generation failed: {status}"));
    }
    Ok(())
}

fn write_report(cfg: &BenchConfig, report: &BenchmarkReport) {
    if let Some(dir) = cfg.result.parent()
        && let Err(e) = fs::create_dir_all(dir)
    {
        eprintln!("benchmark result dir: {e}");
        return;
    }
    match serde_json::to_vec_pretty(report) {
        Ok(bytes) => {
            let saved = if cfg.input.is_some() {
                use std::io::Write;
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&cfg.result)
                    .and_then(|mut f| f.write_all(&bytes))
            } else {
                fs::write(&cfg.result, bytes)
            };
            if let Err(e) = saved {
                eprintln!("benchmark result write: {e}");
            }
        }
        Err(e) => eprintln!("benchmark result encode: {e}"),
    }
}

pub fn write_error(cfg: &BenchConfig, message: &str) {
    let report = BenchmarkReport {
        render: Default::default(),
        version: env!("CARGO_PKG_VERSION").into(),
        timestamp: now_secs(),
        seconds: cfg.seconds,
        source_fps: cfg.fps.label(),
        output_fps: cfg.fps.label(),
        output_height: cfg.height,
        low_end: false,
        decode_policy: String::new(),
        hardware: crate::hardware::summary(),
        frames_read: 0,
        submitted: 0,
        dropped: 0,
        drop_percent: 0.,
        first_ms: None,
        software_fallback: false,
        encoder_repeats: 0,
        encoder_ok: false,
        recording: None,
        playback_grade: smoothness(true, 0.).into(),
        unconsumed_frames: 0,
        encoder_result: message.to_owned(),
        playback_only: cfg.playback_only,
        media_ms: 0,
        measured_ms: 0,
        frame_size: [0, 0],
        gpu_video: false,
        nv12_upload: false,
        samples: Vec::new(),
        recorded_bytes: 0,
        grade: smoothness(true, 0.).into(),
    };
    write_report(cfg, &report);
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Keep decode smoothness separate from the delivered recording. A clean
/// process exit, the existence of an MP4, or its translated status alone
/// cannot establish that the requested program was delivered.
fn smoothness(failed: bool, losses: f64) -> &'static str {
    use crate::text::tr;
    if failed {
        tr("D · 未通过", "D · Failed")
    } else if losses == 0. {
        tr("A · 流畅", "A · Smooth")
    } else if losses <= 2. {
        tr("B · 可用", "B · Usable")
    } else {
        tr("C · 有压力", "C · Overloaded")
    }
}

/// Frames which never left the decoder are absent from Deck::dropped.
/// Tolerate one rounding boundary at the end of the observation interval.
fn playback_loss(frames_read: u64, dropped: u64, seconds: f64, fps: Fps) -> (u64, f64) {
    let expected = (seconds * fps.as_f64()).round() as u64;
    let missing = expected.saturating_sub(frames_read.saturating_add(1));
    let total = frames_read.saturating_add(missing).max(1);
    (
        missing,
        dropped.saturating_add(missing) as f64 * 100. / total as f64,
    )
}

fn recording_grade(
    delivery: Option<&crate::encoder::Delivery>,
    valid_run: bool,
    dropped_pct: f64,
    repeats: u64,
    source_fps: Fps,
    output_fps: Fps,
) -> (bool, &'static str) {
    let Some(record) = delivery.filter(|d| d.complete() && valid_run) else {
        return (false, smoothness(true, 0.));
    };
    // A lower-rate source legitimately repeats some frames on a faster output.
    let frames = record.written_frames as f64;
    let planned = (frames * (1. - source_fps.as_f64() / output_fps.as_f64()))
        .max(0.)
        .round() as u64;
    let excess = repeats.saturating_sub(planned);
    let loss = dropped_pct.max(excess as f64 * 100. / frames);
    let grade = if loss <= 2. && record.backlog.rescued_frames > 0 {
        crate::text::tr(
            "B · 暂存盘受阻，已由内存接替",
            "B · Temporary storage recovered in memory",
        )
    } else if loss <= 2. && record.audio.software && record.audio.required {
        crate::text::tr(
            "B · 软件混音，监听离线",
            "B · Software mix, monitor offline",
        )
    } else if loss <= 2. && record.backlog.replaced_updates > 0 {
        crate::text::tr("B · 录制队列繁忙", "B · Capture queue busy")
    } else if loss <= 2. && record.audio.missing_ms() > 0 {
        crate::text::tr("B · 音频有短暂缺口", "B · Brief audio gap")
    } else {
        smoothness(false, loss)
    };
    (true, grade)
}

impl Console {
    /// Child-process entry: load the generated benchmark clip and run it.
    pub fn init_benchmark(&mut self, ctx: &Context, cfg: BenchConfig) {
        self.studio.fps = Some(cfg.fps);
        self.studio.result.clear();
        self.studio.last_delivery = None;
        self.studio.repeated = Default::default();
        self.studio.out_height = cfg.height;
        let id = self.catalog.next_id();
        self.enqueue(vec![cfg.input.as_ref().unwrap_or(&cfg.clip).clone()]);
        self.bench_run = Some(BenchRun {
            cfg,
            id,
            phase: BenchPhase::Waiting,
            preparing_since: Instant::now(),
            samples: Vec::new(),
        });
        self.note = crate::text::tr(
            "性能测试运行中：正在导入测试场景…",
            "Benchmark running: loading test scene…",
        )
        .into();
        ctx.request_repaint();
    }

    fn benchmark_deadline(&self, started: Instant, cfg: &BenchConfig) -> Option<Instant> {
        let origin = if cfg.playback_only {
            started
        } else {
            self.studio.session.as_ref()?.first_picture_at()?
        };
        Some(origin + Duration::from_secs_f64(cfg.seconds))
    }

    pub fn benchmark_tick(&mut self, ctx: &Context) {
        let Some(run) = self.bench_run.as_ref() else {
            return;
        };
        let phase = run.phase;
        let id = run.id;
        let seconds = run.cfg.seconds;
        let playback_only = run.cfg.playback_only;
        if matches!(phase, BenchPhase::Waiting | BenchPhase::Arming)
            && run.preparing_since.elapsed() >= Duration::from_secs(30)
        {
            write_error(
                &run.cfg,
                "Benchmark timed out waiting for the first picture",
            );
            self.bench_run = None;
            self.exit = true;
            ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
            return;
        }
        match phase {
            BenchPhase::Waiting => {
                if self.jobs.busy == 0 && self.catalog.get(id).is_some() {
                    self.cue(id);
                    self.note = crate::text::tr(
                        "性能测试运行中：正在准备画面…",
                        "Benchmark running: preparing picture…",
                    )
                    .into();
                    if let Some(run) = self.bench_run.as_mut() {
                        run.phase = BenchPhase::Arming;
                    }
                }
            }
            BenchPhase::Arming => {
                if self.playout.decks[0].id == id && self.playout.decks[0].ready() && self.ready() {
                    let result = self.take(Fx::Cut);
                    if result == TakeResult::Executed {
                        // TAKE happens after this pass's Deck::tick. Let the
                        // new program clock set its deadline immediately.
                        ctx.request_repaint();
                        let record = self
                            .bench_run
                            .as_ref()
                            .map(|r| r.cfg.record.clone())
                            .unwrap_or_default();
                        if !playback_only {
                            self.start_benchmark_encoder(record, Duration::from_secs_f64(seconds));
                        }
                        self.note = crate::text::tr(
                            "性能测试运行中：正在测量当前设置…",
                            "Benchmark running: measuring current settings…",
                        )
                        .into();
                        if let Some(run) = self.bench_run.as_mut() {
                            run.phase = BenchPhase::Running {
                                started: Instant::now(),
                            };
                        }
                    }
                }
            }
            BenchPhase::Running { started } => {
                let now = started.elapsed();
                let elapsed = now.as_millis() as u64;
                let d = &self.playout.decks[1];
                let deadline = self.benchmark_deadline(started, &run.cfg);
                // The worker can reach the planned cut and flush before this UI tick.
                let record_ended = !playback_only && self.studio.session.is_none();
                let early_error = d.error
                    || self
                        .studio
                        .session
                        .as_ref()
                        .is_some_and(|s| s.capture_failed())
                    || (record_ended
                        && self
                            .studio
                            .last_delivery
                            .as_ref()
                            .is_none_or(|r| !r.complete()));
                let done = early_error
                    || record_ended
                    || deadline.is_some_and(|end| Instant::now() >= end);
                if let Some(run) = self.bench_run.as_mut()
                    && (run.samples.is_empty() || elapsed >= run.samples.len() as u64 * 250 || done)
                {
                    run.samples.push([
                        elapsed,
                        (d.pos * 1000.).round() as u64,
                        d.submitted,
                        d.dropped,
                    ]);
                }
                if done {
                    // Do not count frames decoded while FFmpeg is flushing a
                    // finished recording as part of the measured playback.
                    self.playout.decks[1].playing = false;
                    if let Some(session) = &mut self.studio.session {
                        if let Some(end) = deadline.filter(|t| *t <= Instant::now()) {
                            session.finish_at(end);
                        } else {
                            session.finish();
                        }
                    }
                    if let Some(run) = self.bench_run.as_mut() {
                        run.phase = BenchPhase::Finishing {
                            started: Instant::now(),
                            early_error,
                        };
                    }
                }
            }
            BenchPhase::Finishing {
                started,
                early_error,
            } => {
                let timed_out = started.elapsed() > Duration::from_secs(15);
                if timed_out && let Some(session) = &mut self.studio.session {
                    session.finish();
                }
                if self.studio.session.is_none() {
                    let report = self.build_benchmark_report(early_error);
                    if let Some(run) = &self.bench_run {
                        write_report(&run.cfg, &report);
                        if !run.cfg.keep_recording && !run.cfg.playback_only {
                            let _ = fs::remove_file(&run.cfg.record);
                        }
                    }
                    if let Some(run) = self.bench_run.as_mut() {
                        run.phase = BenchPhase::Done;
                    }
                    self.exit = true;
                    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
                }
            }
            BenchPhase::Done => {}
        }
        if let Some(run) = self.bench_run.as_ref()
            && !matches!(run.phase, BenchPhase::Done)
        {
            // The media clock already requests every due frame. Only schedule
            // an independent deadline for the end (and a stalled-source poll).
            let wake = match run.phase {
                BenchPhase::Running { started } => self
                    .benchmark_deadline(started, &run.cfg)
                    .map_or(Duration::from_millis(30), |end| {
                        end.saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(125))
                    }),
                _ => Duration::from_millis(30),
            };
            ctx.request_repaint_after(wake);
        }
    }

    fn build_benchmark_report(&self, early_error: bool) -> BenchmarkReport {
        let d = &self.playout.decks[1];
        let frames_read = d.decoded().max(0) as u64;
        let dropped = d.dropped;
        let drop_percent = if frames_read > 0 {
            dropped as f64 / frames_read as f64 * 100.
        } else {
            0.
        };
        let run = self.bench_run.as_ref();
        let playback_only = run.is_some_and(|r| r.cfg.playback_only);
        let recording = self.studio.last_delivery.clone().filter(|_| !playback_only);
        let recorded_bytes = run
            .filter(|_| !playback_only)
            .and_then(|run| fs::metadata(&run.cfg.record).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        let encoder_repeats = self
            .studio
            .repeated
            .load(std::sync::atomic::Ordering::Relaxed);
        let failed = d.error || d.submitted == 0;
        let (unconsumed_frames, loss) = playback_loss(
            frames_read,
            dropped,
            run.map_or(0., |r| r.cfg.seconds),
            d.fps,
        );
        let playback_grade = smoothness(failed, loss);
        let (encoder_ok, grade) = if playback_only {
            (false, playback_grade)
        } else {
            // A stalled first render can deliver a valid but unexpectedly short file.
            let fps = self.output_fps();
            let enough_frames = run.is_some_and(|run| {
                recording.as_ref().is_some_and(|r| {
                    r.written_frames
                        == crate::encoder::frame_count(
                            Duration::from_secs_f64(run.cfg.seconds),
                            fps,
                        )
                })
            });
            recording_grade(
                recording.as_ref(),
                !failed && !early_error && recorded_bytes > 0 && enough_frames,
                loss,
                encoder_repeats,
                d.fps,
                fps,
            )
        };
        let cfg = run.map(|r| &r.cfg);
        BenchmarkReport {
            render: self.studio.render.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            timestamp: now_secs(),
            seconds: cfg.map(|c| c.seconds).unwrap_or(BENCH_SECONDS),
            source_fps: d.fps.label(),
            output_fps: self.output_fps().label(),
            output_height: self.studio.out_height,
            low_end: self.prefs.low_end,
            decode_policy: format!("{:?}", self.prefs.decode),
            hardware: crate::hardware::summary(),
            frames_read,
            submitted: d.submitted,
            dropped,
            drop_percent,
            first_ms: d.first_ms.map(|v| v as u64),
            software_fallback: d.fallback,
            encoder_repeats,
            encoder_ok,
            playback_grade: playback_grade.into(),
            unconsumed_frames,
            recording,
            encoder_result: if playback_only {
                String::new()
            } else {
                self.studio.result.clone()
            },
            playback_only,
            media_ms: (d.pos * 1000.).round() as u64,
            measured_ms: self
                .bench_run
                .as_ref()
                .and_then(|r| r.samples.last())
                .map_or(0, |v| v[0]),
            frame_size: d.frame_size,
            gpu_video: d.gpu_video,
            nv12_upload: d.nv12_upload,
            samples: self
                .bench_run
                .as_ref()
                .map(|r| r.samples.clone())
                .unwrap_or_default(),
            recorded_bytes,
            grade: grade.into(),
        }
    }

    /// Parent entry: launch a separate benchmark process without touching the
    /// operator's current project/output state.
    pub fn start_benchmark(&mut self, ctx: &Context) {
        use crate::text::tr;
        if self.studio.bench_running {
            return;
        }
        if self.jobs.busy != 0
            || self.audience.active()
            || self.studio.session.is_some()
            || self.playout.bus.locked()
        {
            self.note = tr(
                "请先停止输出/录制并等待导入完成，再运行性能测试",
                "Stop output/recording and finish imports before running the benchmark",
            )
            .into();
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            self.note = tr(
                "无法定位 V-Rust 可执行文件",
                "Cannot locate V-Rust executable",
            )
            .into();
            return;
        };
        let result_dir = std::env::var_os("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("V-Rust"))
            .unwrap_or_else(std::env::temp_dir);
        let published = result_dir.join("benchmark.json");
        let fps = self.output_fps().ffmpeg();
        let height = self.studio.out_height;
        let seconds = BENCH_SECONDS;
        self.studio.bench_running = true;
        self.studio.bench_report = None;
        self.note = tr(
            "性能测试运行中：正在打开测试场景…",
            "Benchmark running: opening test scene…",
        )
        .into();
        self.jobs.run(ctx, move || {
            // Never read a previous run if the child exits before publishing.
            let Ok(run) =
                fs::create_dir_all(&result_dir).and_then(|_| tempfile::tempdir_in(&result_dir))
            else {
                return Some(crate::project::Event::Benchmark(Err(tr(
                    "无法创建测试目录",
                    "Cannot create benchmark directory",
                )
                .into())));
            };
            let result_path = run.path().join("benchmark.json");
            let mut cmd = Command::new(exe);
            cmd.arg("--benchmark")
                .env_remove("VRUST_BENCH_MEDIA")
                .env_remove("VRUST_BENCH_KEEP_RECORDING")
                .env_remove("VRUST_BENCH_PLAYBACK_ONLY")
                .env("VRUST_BENCH_FPS", &fps)
                .env("VRUST_BENCH_HEIGHT", height.to_string())
                .env("VRUST_BENCH_SECONDS", format!("{seconds:.1}"))
                .env("VRUST_BENCH_RESULT", &result_path)
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let result = match cmd.status() {
                Ok(status) if status.success() => fs::read(&result_path)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Box<BenchmarkReport>>(&b).ok())
                    .ok_or_else(|| {
                        tr("性能测试未生成结果", "Benchmark produced no result").to_owned()
                    })
                    .and_then(|report| {
                        fs::rename(&result_path, &published)
                            .map(|_| report)
                            .map_err(|e| {
                                format!(
                                    "{} · {e}",
                                    tr("无法保存测试结果", "Cannot save benchmark report")
                                )
                            })
                    }),
                Ok(status) => Err(format!(
                    "{}: {status}",
                    tr("性能测试进程失败", "Benchmark process failed")
                )),
                Err(e) => Err(format!(
                    "{}: {e}",
                    tr("无法启动性能测试", "Cannot start benchmark")
                )),
            };
            Some(crate::project::Event::Benchmark(result))
        });
    }
}

#[cfg(test)]
mod tests;
