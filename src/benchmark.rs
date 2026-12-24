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
    pub encoder_result: String,
    pub recorded_bytes: u64,
    pub grade: String,
}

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
        let base = std::env::temp_dir().join(format!("vrust-benchmark-{pid}"));
        Some(Self {
            fps,
            height,
            seconds,
            clip: base.with_extension("mp4"),
            record: base.with_extension("record.mp4"),
            result,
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
        "-y",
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
            if let Err(e) = fs::write(&cfg.result, bytes) {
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
        encoder_result: message.to_owned(),
        recorded_bytes: 0,
        grade: "D · 未通过".into(),
    };
    write_report(cfg, &report);
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Console {
    /// Child-process entry: load the generated benchmark clip and run it.
    pub fn init_benchmark(&mut self, ctx: &Context, cfg: BenchConfig) {
        self.studio.fps = Some(cfg.fps);
        self.studio.out_height = cfg.height;
        let id = self.next;
        self.enqueue(vec![cfg.clip.clone()]);
        self.bench_run = Some(BenchRun {
            cfg,
            id,
            phase: BenchPhase::Waiting,
        });
        self.note = crate::text::tr(
            "性能测试运行中：正在导入测试场景…",
            "Benchmark running: loading test scene…",
        )
        .into();
        ctx.request_repaint();
    }

    pub fn benchmark_tick(&mut self, ctx: &Context) {
        let Some(run) = self.bench_run.as_ref() else {
            return;
        };
        let phase = run.phase;
        let id = run.id;
        let seconds = run.cfg.seconds;
        match phase {
            BenchPhase::Waiting => {
                if self.jobs.busy == 0 && self.sources.iter().any(|s| s.id == id) {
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
                if self.decks[0].id == id && self.decks[0].ready() && self.ready() {
                    let result = self.take(Fx::Cut);
                    if result == TakeResult::Executed {
                        let record = self
                            .bench_run
                            .as_ref()
                            .map(|r| r.cfg.record.clone())
                            .unwrap_or_default();
                        self.start_encoder(Some(record));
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
                if self.studio.session.is_none() {
                    if let Some(run) = self.bench_run.as_mut() {
                        run.phase = BenchPhase::Finishing {
                            started: Instant::now(),
                            early_error: true,
                        };
                    }
                } else if started.elapsed().as_secs_f64() >= seconds {
                    if let Some(session) = &mut self.studio.session {
                        session.finish();
                    }
                    if let Some(run) = self.bench_run.as_mut() {
                        run.phase = BenchPhase::Finishing {
                            started: Instant::now(),
                            early_error: false,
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
                        let _ = fs::remove_file(&run.cfg.record);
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
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }

    fn build_benchmark_report(&self, early_error: bool) -> BenchmarkReport {
        let d = &self.decks[1];
        let frames_read = d.decoded().max(0) as u64;
        let dropped = d.dropped;
        let drop_percent = if frames_read > 0 {
            dropped as f64 / frames_read as f64 * 100.
        } else {
            0.
        };
        let finished = self.studio.result == crate::text::en_finished(crate::text::Lang::Zh)
            || self.studio.result == crate::text::en_finished(crate::text::Lang::En);
        let encoder_ok = finished && !early_error;
        let recorded_bytes = self
            .bench_run
            .as_ref()
            .and_then(|run| fs::metadata(&run.cfg.record).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        let grade = if !encoder_ok || recorded_bytes == 0 {
            "D · 未通过"
        } else if dropped == 0 {
            "A · 流畅"
        } else if drop_percent <= 2.0 {
            "B · 可用"
        } else {
            "C · 有压力"
        };
        let cfg = self.bench_run.as_ref().map(|r| &r.cfg);
        BenchmarkReport {
            render: self.studio.render.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            timestamp: now_secs(),
            seconds: cfg.map(|c| c.seconds).unwrap_or(BENCH_SECONDS),
            source_fps: cfg.map(|c| c.fps.label()).unwrap_or_default(),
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
            encoder_repeats: self
                .studio
                .repeated
                .load(std::sync::atomic::Ordering::Relaxed),
            encoder_ok,
            encoder_result: self.studio.result.clone(),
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
        if self.jobs.busy != 0 || self.output || self.studio.session.is_some() || self.bus.locked()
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
        let _ = fs::create_dir_all(&result_dir);
        let result_path = result_dir.join("benchmark.json");
        let _ = fs::remove_file(&result_path);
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
            let mut cmd = Command::new(exe);
            cmd.arg("--benchmark")
                .env("VRUST_BENCH_FPS", &fps)
                .env("VRUST_BENCH_HEIGHT", height.to_string())
                .env("VRUST_BENCH_SECONDS", format!("{seconds:.1}"))
                .env("VRUST_BENCH_RESULT", &result_path)
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let result = match cmd.status() {
                Ok(status) if status.success() => fs::read(&result_path)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<BenchmarkReport>(&b).ok())
                    .ok_or_else(|| {
                        tr("性能测试未生成结果", "Benchmark produced no result").to_owned()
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
mod tests {
    use super::*;

    #[test]
    fn benchmark_accepts_integer_and_rational_rates() {
        assert_eq!(parse_fps("25"), Some(Fps::new(25, 1)));
        assert_eq!(parse_fps("30000/1001"), Some(Fps::new(30000, 1001)));
        assert_eq!(parse_fps("60000/1001"), Some(Fps::new(60000, 1001)));
        assert_eq!(parse_fps("0/1"), None);
        assert_eq!(parse_fps("bad"), None);
    }
}
