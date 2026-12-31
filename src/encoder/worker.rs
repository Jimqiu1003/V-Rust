//! The UI publishes timestamped captures and a single stop instant. This
//! worker schedules frame slots. Only the pipe writer can confirm delivery.
use super::backlog::{Queue, Report};
use super::{
    Delivery, EncodeRequest, Failure, TimedCapture, audio, media, mux, scaled_output_size, timeline,
};
use crossbeam_channel::{Receiver, bounded};
use std::{
    process::{Child, ChildStdin, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

const STALL: Duration = Duration::from_secs(8);

// Keep child cleanup on every error path, even if the worker unwinds before
// it has handed stdin to the writer. Waiting on the writer first can deadlock
// on a stalled disk or a disconnected server.
struct EncoderProcess(Child);
impl Drop for EncoderProcess {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl EncoderProcess {
    fn launch(
        request: EncodeRequest,
        size: [usize; 2],
        format: stage_gpu::ReadbackFormat,
    ) -> Result<(Self, ChildStdin), Failure> {
        let EncodeRequest {
            path,
            url,
            fps,
            out_height,
            ..
        } = request;
        let mut cmd = media::command("ffmpeg");
        let fps_text = fps.ffmpeg();
        let gop = ((fps.as_f64() * 2.).round() as u32).max(1).to_string();
        let target = scaled_output_size(size, out_height);
        let packed = format == stage_gpu::ReadbackFormat::Nv12;
        let filter = if packed {
            // The complete canvas has already been converted at native size.
            // Keep this pass-through to avoid RGB scaling or another resample.
            if size != target {
                return Err(Failure::Size);
            }
            "null".to_owned()
        } else if out_height == 0 {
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
            // Ultrafast disables scene cuts. P-frames after a hard cut to
            // black can then keep tiny residuals until the next fixed GOP.
            // A low threshold catches abrupt cuts without forcing periodic
            // extra keys or delaying the live video for a lookahead window.
            "-sc_threshold",
            "5",
            "-pix_fmt",
            if packed { "nv12" } else { "yuv420p" },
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

        let child = cmd
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| Failure::Start)?;
        let mut process = Self(child);
        let input = process.0.stdin.take().ok_or(Failure::NoPipe)?;
        Ok((process, input))
    }

    fn close(mut self, grace: Duration) -> Result<(), Failure> {
        let now = Instant::now();
        loop {
            match self.0.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(_)) | Err(_) => return Err(Failure::Interrupted),
                Ok(None) if now.elapsed() < grace => thread::sleep(Duration::from_millis(20)),
                Ok(None) => return Err(Failure::Timeout),
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Cut {
    at: Instant,
    samples: u64,
    frames: u64,
}

// During catch-up a picture for the next slot may already be queued.
// Retain it until due. The final pending slot extends to the user's cut.
fn take_due<T>(
    rx: &Receiver<(Instant, T)>,
    held: &mut Option<(Instant, T)>,
    before: Instant,
) -> Option<T> {
    let mut due = None;
    while let Some((at, image)) = held.take().or_else(|| rx.try_recv().ok()) {
        if at >= before {
            *held = Some((at, image));
            break;
        }
        due = Some(image);
    }
    due
}

/// Only a fixed-duration benchmark has a planned end. Anchor it to the
/// first accepted picture, not TAKE or an asynchronous UI timer. An earlier
/// explicit stop wins, including when the writer is catching up.
struct Stop {
    rx: Receiver<Instant>,
    duration: Option<Duration>,
}

impl Stop {
    fn before_slot(&self, clock: Instant, slot_end: Duration) -> Result<Option<Instant>, Failure> {
        let wake = self.duration.map_or(slot_end, |limit| slot_end.min(limit));
        match self.rx.recv_timeout(wake.saturating_sub(clock.elapsed())) {
            Ok(at) if at >= clock => Ok(Some(
                self.duration.map_or(at, |limit| at.min(clock + limit)),
            )),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => Ok(self
                .duration
                .filter(|limit| *limit <= slot_end)
                .map(|limit| clock + limit)),
            Ok(_) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                Err(Failure::Interrupted)
            }
        }
    }
}

fn schedule(
    fps: media::Fps,
    rate: u32,
    first: TimedCapture,
    frames: Receiver<TimedCapture>,
    stop: Stop,
    mut queue: Queue,
    repeated: &AtomicU64,
) -> Result<(u64, Report), Failure> {
    let _task = stage_gpu::PlaybackTask::enter();
    let (clock, mut current) = first;
    let size = current.size();
    let format = current.format();
    let mut held = None;
    let mut cutoff: Option<Cut> = None;
    let mut n = 0u64;
    loop {
        if cutoff.is_none() {
            let until = Duration::from_secs_f64((n + 1) as f64 / fps.as_f64());
            if let Some(at) = stop.before_slot(clock, until)? {
                let elapsed = at - clock;
                cutoff = Some(Cut {
                    at,
                    frames: timeline::frame_count(elapsed, fps),
                    samples: audio::elapsed_samples(elapsed, rate),
                });
            }
        }
        if let Some(cut) = cutoff
            && n >= cut.frames
        {
            return Ok((cut.frames, queue.report));
        }
        let timeout = cutoff.map_or(STALL, |cut| STALL.saturating_sub(cut.at.elapsed()));
        if timeout.is_zero() {
            return Err(Failure::Timeout);
        }
        let last = cutoff.filter(|cut| n + 1 == cut.frames);
        let before = last.map_or_else(
            || clock + Duration::from_secs_f64((n as f64 + 0.5) / fps.as_f64()),
            |cut| cut.at,
        );
        let mut fresh = n == 0;
        if (n > 0 || last.is_some())
            && let Some(img) = take_due(&frames, &mut held, before)
        {
            if img.size() != size || img.format() != format {
                return Err(Failure::Size);
            }
            current = img;
            fresh = true;
        }
        if let Err(failure) = queue.push(&current, fresh, cutoff.map(|cut| cut.samples), timeout) {
            // A full local buffer is a terminal cut. Keep the accepted prefix
            // queued for normal EOF, with the first unsaved slot accounted for.
            if failure == Failure::Buffer && queue.report.interruption.is_some() {
                let requested = cutoff
                    .map(|c| c.frames)
                    .or_else(|| stop.duration.map(|d| timeline::frame_count(d, fps)))
                    .unwrap_or(n + 1);
                return Ok((requested.max(n + 1), queue.report));
            }
            return Err(failure);
        }
        if !fresh {
            repeated.fetch_add(1, Relaxed);
        }
        n += 1;
    }
}

pub(super) fn encode(
    request: EncodeRequest,
    frames: Receiver<TimedCapture>,
    stop: Receiver<Instant>,
    audio: audio::Input,
    repeated: Arc<AtomicU64>,
) -> Result<Delivery, Failure> {
    let (fps, rate) = (request.fps, request.rate);
    // Both tracks share the capture clock, including delayed writer startup.
    let (clock, first) = crossbeam_channel::select_biased! {
        recv(frames) -> result => result.map_err(|_| Failure::NoFrame)?,
        recv(stop) -> _ => return Err(Failure::NoFrame),
        default(Duration::from_secs(8)) => return Err(Failure::NoFrame),
    };

    let stop = Stop {
        rx: stop,
        duration: request.duration,
    };
    let notice = request.notice.clone();
    let size = first.size();
    let format = first.format();
    let mut track = timeline::Timeline::new(audio, clock, rate);
    // Start FFmpeg on the writer. Delays in CreateProcess and in the first
    // pipe write must not suspend capture scheduling. Only the supervisor
    // may reap the process, including while the writer is blocked on stdin.
    let (queue, rx) = Queue::new(request.path.is_some(), fps);
    let (launched, child) = bounded(1);
    let writer = thread::Builder::new()
        .name("recording-pipe".into())
        .spawn(move || -> std::io::Result<_> {
            let start = Instant::now();
            let input = match EncoderProcess::launch(request, size, format) {
                Ok((process, input)) => {
                    launched
                        .send(Ok(process))
                        .map_err(|_| std::io::ErrorKind::BrokenPipe)?;
                    input
                }
                Err(err) => {
                    let _ = launched.send(Err(err));
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
            };
            let mut pipe = mux::Mux::with_format(input, size, rate, fps, format)?;
            let launch_ms = start.elapsed().as_millis() as u64;
            let mut pcm = Vec::new();
            let mut scratch = Vec::new();
            let mut written = 0;
            let mut longest = 0;
            for frame in rx {
                pcm.resize(pipe.audio_len(), 0.);
                track.fill(&mut pcm, frame.cutoff);
                let at = Instant::now();
                frame.write(&mut pipe, &mut scratch, &pcm)?;
                longest = longest.max(at.elapsed().as_millis() as u64);
                written += 1;
            }
            Ok((written, track.finish(), launch_ms, longest))
        })
        .map_err(|_| Failure::Start)?;

    let scheduled = schedule(fps, rate, (clock, first), frames, stop, queue, &repeated);
    if let Ok((_, report)) = &scheduled
        && let Some(reason) = report.interruption
    {
        // The UI can immediately stop capturing while this worker flushes.
        let _ = notice.set(reason);
    }
    let process = child.recv_timeout(STALL).map_err(|_| Failure::Start)??;
    // Always reap the child before joining the potentially blocked pipe writer.
    // Give a playable prefix the same bounded drain as an ordinary recording.
    // Other failures (including live disconnects) keep the short cleanup path.
    let grace = Duration::from_secs(if scheduled.is_ok() { 10 } else { 2 });
    let closed = process.close(grace);
    let (requested_frames, mut backlog) = scheduled?;
    let interrupted = backlog.interruption.is_some();
    if interrupted && closed.is_err() {
        return Err(Failure::Buffer);
    }
    closed?;
    // A successful FFmpeg exit follows EOF. A working pipe writer has now
    // closed stdin. Allow a short grace for thread teardown on a busy machine.
    let finish = Instant::now() + Duration::from_secs(1);
    while !writer.is_finished() {
        if Instant::now() >= finish {
            return Err(Failure::Timeout);
        }
        thread::sleep(Duration::from_millis(5));
    }
    let Ok(Ok((written_frames, audio, launch_ms, write_max_ms))) = writer.join() else {
        return Err(Failure::Interrupted);
    };
    if written_frames == 0 {
        return Err(Failure::Interrupted);
    }
    backlog.launch_ms = launch_ms;
    backlog.write_max_ms = write_max_ms;
    Ok(Delivery {
        backlog,
        requested_frames,
        written_frames,
        audio,
        interrupted,
    })
}

#[cfg(test)]
mod tests {
    use super::super::Capture;
    use super::*;
    use eframe::egui::{Color32, ColorImage};

    #[test]
    fn late_encoder_tick_does_not_consume_two_frame_slots() {
        let (tx, rx) = bounded(4);
        let t = Instant::now();
        let fps = media::Fps::new(30000, 1001);
        let mut held = None;
        let before = |n: u32| t + Duration::from_secs_f64((n as f64 + 0.5) / fps.as_f64());
        for ms in [32, 68, 97, 105] {
            tx.try_send((t + Duration::from_millis(ms), ms)).unwrap();
        }
        assert_eq!(take_due(&rx, &mut held, before(1)), Some(32));
        assert_eq!(take_due(&rx, &mut held, before(2)), Some(68));
        assert_eq!(take_due(&rx, &mut held, before(3)), Some(105));
        assert_eq!(take_due(&rx, &mut held, before(4)), None);
        tx.try_send((t + Duration::from_millis(201), 201)).unwrap();
        assert_eq!(take_due(&rx, &mut held, before(5)), None);
        assert_eq!(take_due(&rx, &mut held, before(6)), Some(201));
    }

    fn picture(color: Color32) -> Capture {
        Capture::Pixels(Arc::new(ColorImage::new([2, 2], color)))
    }

    #[test]
    fn delayed_stop_keeps_last_pending_image_but_excludes_later_cues() {
        let now = Instant::now();
        let zero = now - Duration::from_secs(1);
        let (send, frames) = bounded(2);
        let (stop, done) = bounded(1);
        let (queue, packets) = Queue::new(true, media::Fps::default());
        send.send((now - Duration::from_millis(3), picture(Color32::WHITE)))
            .unwrap();
        send.send((now, picture(Color32::RED))).unwrap();
        stop.send(now).unwrap();
        let repeated = AtomicU64::default();
        let result = schedule(
            media::Fps::default(),
            48_000,
            (zero, picture(Color32::BLACK)),
            frames,
            Stop {
                rx: done,
                duration: None,
            },
            queue,
            &repeated,
        );
        assert_eq!(result.unwrap().0, 30);
        assert_eq!(repeated.load(Relaxed), 28);
        let delivered: Vec<_> = packets.into_iter().collect();
        assert_eq!(delivered.len(), 30);
        assert_eq!(delivered[29].cutoff, Some(48_000));
        assert_eq!(delivered[29].bytes(), vec![255; 16]);
    }

    #[test]
    fn timed_test_starts_at_first_capture_and_stops_without_a_ui_tick() {
        let start = Instant::now() - Duration::from_secs(2);
        let first = start + Duration::from_millis(45);
        let (tx, rx) = bounded(1);
        let stop = Stop {
            rx,
            duration: Some(Duration::from_secs(1)),
        };
        // A timer running from TAKE would already have fired here.
        assert_eq!(
            stop.before_slot(first, Duration::from_millis(965)),
            Ok(None)
        );
        let limit = first + Duration::from_secs(1);
        assert_eq!(
            stop.before_slot(first, Duration::from_secs(1)),
            Ok(Some(limit))
        );
        tx.send(limit + Duration::from_millis(200)).unwrap();
        assert_eq!(
            stop.before_slot(first, Duration::from_secs(1)),
            Ok(Some(limit))
        );
        let earlier = first + Duration::from_millis(280);
        tx.send(earlier).unwrap();
        assert_eq!(
            stop.before_slot(first, Duration::from_secs(1)),
            Ok(Some(earlier))
        );
        tx.send(start).unwrap();
        assert_eq!(
            stop.before_slot(first, Duration::ZERO),
            Err(Failure::Interrupted)
        );
    }

    #[test]
    fn fixed_capture_cuts_both_tracks_on_the_same_fractional_boundary() {
        let fps = media::Fps::new(30_000, 1001);
        let (_send, frames) = bounded(1);
        let (_stop, rx) = bounded(1);
        let (queue, packets) = Queue::new(true, fps);
        let elapsed = Duration::from_secs(1);
        let clock = Instant::now() - elapsed - Duration::from_millis(220);
        let result = schedule(
            fps,
            48_000,
            (clock, picture(Color32::BLACK)),
            frames,
            Stop {
                rx,
                duration: Some(elapsed),
            },
            queue,
            &AtomicU64::default(),
        );
        assert_eq!(result.unwrap().0, 30);
        let delivered: Vec<_> = packets.into_iter().collect();
        assert_eq!(delivered.len(), 30);
        assert_eq!(delivered.last().unwrap().cutoff, Some(48_000));
    }

    #[test]
    fn overrun_drains_a_bounded_prefix_without_counting_it_as_complete() {
        let fps = media::Fps::new(30, 1);
        let (_send, frames) = bounded(1);
        let (_stop, rx) = bounded(1);
        let (queue, packets) = Queue::new(true, fps);
        let (requested, backlog) = schedule(
            fps,
            48_000,
            (
                Instant::now() - Duration::from_secs(6),
                picture(Color32::WHITE),
            ),
            frames,
            Stop {
                rx,
                duration: Some(Duration::from_secs(10)),
            },
            queue,
            &AtomicU64::default(),
        )
        .unwrap();
        assert_eq!(requested, 300);
        assert_eq!(
            backlog.interruption,
            Some(super::super::backlog::Interruption::QueueFull)
        );
        assert_eq!(backlog.queued_peak, 120);
        let accepted: Vec<_> = packets.into_iter().collect();
        assert_eq!(accepted.len(), 120);
        assert!(accepted.iter().all(|p| p.bytes().iter().all(|&v| v == 255)));
        let prefix = Delivery {
            backlog,
            requested_frames: requested,
            written_frames: 120,
            ..Default::default()
        };
        assert!(!prefix.complete());
    }

    #[test]
    fn expired_drain_budget_cannot_be_a_success() {
        let expired = Instant::now() - STALL;
        let (_send, frames) = bounded(1);
        let (stop, done) = bounded(1);
        let (queue, packets) = Queue::new(false, media::Fps::default());
        stop.send(expired).unwrap();
        let result = schedule(
            media::Fps::default(),
            48_000,
            (expired - Duration::from_secs(1), picture(Color32::BLACK)),
            frames,
            Stop {
                rx: done,
                duration: None,
            },
            queue,
            &AtomicU64::default(),
        );
        assert_eq!(result, Err(Failure::Timeout));
        assert!(packets.is_empty());
    }
}
