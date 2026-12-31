//! These tests never open a display or an audio device. FFmpeg subprocesses
//! read and write only temporary test files and pipes.
use super::*;
use crate::{
    audio::Audio,
    deck::{Deck, Source},
    media::{BLOCK, Fps, Kind},
};
use std::path::Path;
use std::process::Stdio;

#[test]
fn input_window_tracks_frame_rate_and_full_rgba_size() {
    for (fps, expected) in [(25, 2), (30, 2), (50, 4), (60, 4)] {
        assert_eq!(
            capture_depth([1920, 1080], Fps::new(fps, 1), false),
            expected
        );
        assert_eq!(capture_depth([3840, 2160], Fps::new(fps, 1), false), 2);
        assert_eq!(capture_depth([1920, 1080], Fps::new(fps, 1), true), 2);
    }
    assert_eq!(capture_depth([usize::MAX, 2], Fps::default(), false), 2);
}

#[test]
fn replaced_canvas_updates_are_reported_even_with_an_intact_file() {
    let mut outcome = Delivery {
        requested_frames: 30,
        written_frames: 30,
        ..Default::default()
    };
    outcome.backlog.replaced_updates = 2;
    assert!(outcome.complete());
    for lang in [crate::text::Lang::Zh, crate::text::Lang::En] {
        assert!(outcome.label(lang).contains('2'));
        assert_ne!(outcome.label(lang), crate::text::en_finished(lang));
    }
}

#[test]
fn recovered_spill_warns_without_claiming_a_missing_frame_or_hiding_a_later_cut() {
    let mut outcome = Delivery {
        requested_frames: 30,
        written_frames: 30,
        ..Default::default()
    };
    outcome.backlog.rescued_frames = 2;
    assert!(outcome.complete());
    for lang in [crate::text::Lang::Zh, crate::text::Lang::En] {
        assert!(outcome.label(lang).contains('2'));
        assert_ne!(outcome.label(lang), crate::text::en_finished(lang));
    }
    outcome.backlog.interruption = Some(backlog::Interruption::Storage);
    assert!(!outcome.complete());
    assert!(outcome.label(crate::text::Lang::Zh).contains("录制中断"));
    assert!(
        outcome
            .label(crate::text::Lang::En)
            .contains("Only the first")
    );
}

fn picture(color: Color32) -> Capture {
    Capture::Pixels(Arc::new(ColorImage::new([96, 54], color)))
}

fn decode(path: &Path, args: &[&str]) -> Vec<u8> {
    let output = media::command("ffmpeg")
        .arg("-xerror")
        .arg("-i")
        .arg(path)
        .args(args)
        .arg("pipe:1")
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn decode_audio(path: &Path) -> Vec<f32> {
    decode(
        path,
        &["-map", "0:a:0", "-ar", "48000", "-ac", "1", "-f", "f32le"],
    )
    .as_chunks::<4>()
    .0
    .iter()
    .map(|p| f32::from_le_bytes(*p))
    .collect()
}

fn first_sound(audio: &[f32]) -> usize {
    audio
        .chunks(BLOCK)
        .position(|chunk| chunk.iter().any(|a| a.abs() > 0.05))
        .unwrap()
}

fn delayed_capture(fps: Fps, lead: u64) -> (usize, usize, usize) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("delayed.mp4");
    let (tx, frames) = bounded(2);
    let (request, stop) = bounded(1);
    let (tap, input) = audio::Tap::new();
    tap.expect(true);
    let mut producer = tap.producer();
    let zero = Instant::now() - Duration::from_secs(2);
    producer.begin(zero - Duration::from_millis(10 * lead), 48_000);
    for i in 0..lead + 100 {
        let mut data = [[0.; 2]; BLOCK];
        if (lead + 68..lead + 72).contains(&i) || (lead + 95..lead + 99).contains(&i) {
            for (n, pair) in data.iter_mut().enumerate() {
                pair.fill(0.35 * ((n as f32) * std::f32::consts::TAU / 48.).sin());
            }
        }
        producer.send(&data, true, 0);
    }
    tx.send((zero, picture(Color32::BLACK))).unwrap();
    tx.send((zero + Duration::from_millis(680), picture(Color32::WHITE)))
        .unwrap();
    // Both frames and the stop precede worker startup, as in the original bug.
    request.send(zero + Duration::from_secs(1)).unwrap();
    let outcome = encode(
        EncodeRequest {
            notice: Default::default(),
            duration: None,
            path: Some(path.clone()),
            url: String::new(),
            rate: 48000,
            fps,
            out_height: 0,
        },
        frames,
        stop,
        input,
        Default::default(),
    )
    .unwrap();
    assert!(outcome.complete(), "{outcome:?}");
    assert_eq!(outcome.audio.preroll_samples, lead * 480);
    let video = decode(
        &path,
        &[
            "-map",
            "0:v:0",
            "-vf",
            "scale=8:8",
            "-pix_fmt",
            "gray",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
        ],
    );
    let first_white = video
        .as_chunks::<64>()
        .0
        .iter()
        .position(|row| row[0] > 150)
        .unwrap();
    let count = video.len() / 64;
    assert_eq!(count as u64, outcome.requested_frames);
    assert_eq!(count as f64, fps.as_f64().round());
    assert!(video.last().unwrap() > &150);
    let sound = decode_audio(&path);
    let pulse = first_sound(&sound);
    // AAC priming can add about one 1024-sample packet.
    assert!((67..=72).contains(&pulse), "pulse in block {pulse}");
    assert!(sound[45_600..].iter().any(|a| a.abs() > 0.05));
    println!(
        "{} fps, preroll {} ms, {} delivered, first white {}, first pulse {} ms",
        fps.ffmpeg(),
        lead * 10,
        count,
        first_white,
        pulse * 10
    );
    (count, first_white, pulse)
}

#[test]
#[ignore = "requires local ffmpeg with libx264 and AAC"]
fn delayed_start_preserves_preroll_alignment_and_the_tail_at_all_rates() {
    for fps in [
        Fps::new(25, 1),
        Fps::new(30000, 1001),
        Fps::default(),
        Fps::new(60000, 1001),
    ] {
        let control = delayed_capture(fps, 0);
        let delayed = delayed_capture(fps, 20);
        assert_eq!(control, delayed);
        assert!(((control.1 as f64 / fps.as_f64()) - 0.68).abs() <= 0.5 / fps.as_f64());
    }
}

#[test]
fn repeat_stop_preserves_the_original_cut_and_failure_is_sticky() {
    let mut session = Session::fixture(false);
    let (tx, rx) = bounded(2);
    session.stop = tx;
    let before = Instant::now();
    session.finish();
    let after = Instant::now();
    session.finish_interrupted();
    session.finish();
    assert!(session.is_stopping() && session.interrupted);
    assert!((before..=after).contains(&rx.try_recv().unwrap()));
    assert!(rx.try_recv().is_err());
    let partial = Delivery {
        requested_frames: 300,
        written_frames: 241,
        ..Default::default()
    };
    assert!(!partial.complete());
    for lang in [crate::text::Lang::Zh, crate::text::Lang::En] {
        assert_ne!(partial.label(lang), crate::text::en_finished(lang));
        assert!(partial.summary(lang).contains("241/300"));
    }
}

#[test]
fn cancelling_before_a_picture_does_not_wait_for_the_decoder() {
    let (_tx, frames) = bounded(2);
    let (request, stop) = bounded(1);
    let (_tap, input) = audio::Tap::new();
    request.send(Instant::now()).unwrap();
    let result = encode(
        EncodeRequest {
            notice: Default::default(),
            duration: None,
            path: Some(PathBuf::new()),
            url: String::new(),
            rate: 48000,
            fps: Fps::default(),
            out_height: 0,
        },
        frames,
        stop,
        input,
        Default::default(),
    );
    assert_eq!(result, Err(Failure::NoFrame));
}

#[test]
fn unconfirmed_or_preview_output_cannot_arm_a_recording_or_live_stream() {
    let ctx = Context::default();
    let mut app = Console::new_with_audio(&ctx, Some(Audio::disconnected()));
    app.audience.simulated = true;
    for (identify, armed, preview) in [
        (true, true, false),
        (false, false, false),
        (false, true, true),
    ] {
        app.audience.test_gate(armed, identify);
        app.controls.preview_out = preview;
        app.start_encoder(Some(PathBuf::new()));
        assert!(app.studio.session.is_none());
        assert_eq!(app.controls.preview_out, preview);
        assert!(!app.studio.result.is_empty());
        let refusal = std::mem::take(&mut app.studio.result);
        app.studio.url.clear();
        app.start_encoder(None);
        assert_eq!(
            app.studio.result, refusal,
            "stage check must precede URL handling"
        );
        assert!(app.studio.session.is_none());
    }
}

// Exercise the Console → Mixer → tap → mux path with the physical device
// deliberately absent. No process in this test ever sends audio to speakers.
#[test]
#[ignore = "requires local ffmpeg with lavfi, libx264 and AAC"]
fn missing_endpoint_records_actual_audio_and_respects_user_mute() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = Context::default();
    let mut app = Console::new_with_audio(&ctx, Some(Audio::disconnected()));
    assert!(!app.audio.available() && !app.audience.active());
    app.studio.fps = Some(Fps::default());
    app.studio.out_height = 0;
    // Reuse a single slot as an operator would when relinking audio.
    // Repeated append calls would create four entries with the same live ID.
    app.catalog.reserve(5);
    for (name, muted, silent_file) in [
        ("tone", false, false),
        ("mute", true, false),
        ("silence", false, true),
        ("missing", false, false),
    ] {
        let path = dir.path().join(format!("{name}.mp4"));
        let source = dir.path().join(format!("{name}.wav"));
        let missing = name == "missing";
        if !missing {
            let status = media::command("ffmpeg")
                .args([
                    "-f",
                    "lavfi",
                    "-i",
                    if silent_file {
                        "anullsrc=sample_rate=48000:channel_layout=stereo"
                    } else {
                        "sine=frequency=1000:sample_rate=48000"
                    },
                    "-t",
                    "3",
                    "-ac",
                    "2",
                    "-n",
                ])
                .arg(&source)
                .status()
                .unwrap();
            assert!(status.success());
        }
        let src = Source {
            offline: false,
            matrix: None,
            id: 5,
            size: [96, 54],
            name: name.into(),
            pages: None,
            camera: false,
            kind: Kind::Music,
            fps: Fps::default(),
            path: Some(source),
            poster: app.catalog.source(0).poster.clone(),
            length: 3.,
            audio: true,
            caption: String::new(),
        };
        app.playout.decks[1] = Deck::cue(&src, 0., true, false);
        app.catalog.place(src);
        assert_eq!(app.catalog.order(), &[5]);
        app.playout.bus.program = 5;
        if app.playout.bus.silent() != muted {
            app.playout.bus.mute();
        }
        app.start_encoder(Some(path.clone()));
        let start = Instant::now();
        app.capture_sender([96, 54])
            .unwrap()
            .try_send((start, picture(Color32::WHITE)))
            .unwrap();
        while start.elapsed() < Duration::from_millis(650) {
            app.sync_audio_mix();
            app.encode_tick(&ctx);
            thread::sleep(Duration::from_millis(5));
        }
        app.studio.session.as_mut().unwrap().finish();
        while app.studio.session.is_some() {
            assert!(start.elapsed() < Duration::from_secs(22));
            app.encode_tick(&ctx);
            thread::sleep(Duration::from_millis(5));
        }
        let outcome = app.studio.last_delivery.as_ref().unwrap_or_else(|| {
            panic!(
                "{name}: no recording report, status = {}",
                app.studio.result
            )
        });
        assert_eq!(outcome.complete(), !missing, "{name}: {outcome:?}");
        assert!(outcome.audio.software && !app.audio.available());
        assert_eq!(outcome.audio.required, !muted);
        if missing {
            assert_eq!(outcome.audio.decoded_samples, 0);
            assert!(outcome.audio.decoder_gap_samples > 0);
            assert_ne!(app.studio.result, crate::text::en_finished(app.prefs.lang));
        }
        assert!(outcome.written_frames >= 19);
        let samples = decode_audio(&path);
        let rms = (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
        println!("{name}: {outcome:?}, decoded mono RMS {rms:.5}");
        if muted || silent_file || missing {
            assert_eq!(rms, 0.);
        } else {
            assert!(rms > 0.02);
        }
    }
}

/// Match the ordinary RGBA program path and inspect the actual encoded pixels.
/// Six cuts away from the fixed two-second GOP boundary followed by recovery.
#[test]
#[ignore = "requires local ffmpeg with libx264 and AAC"]
fn recording_keeps_mid_gop_blackouts_black_and_recovers() {
    const SIZE: [usize; 2] = [320, 180];
    const BLACK: [usize; 6] = [5, 19, 28, 43, 47, 57];
    const FRAMES: usize = 60;
    let dark = |n: usize| BLACK.iter().any(|&i| (i..i + 3).contains(&n));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cuts.mp4");
    let (tx, frames) = bounded(FRAMES);
    let (request, stop) = bounded(1);
    let (_tap, input) = audio::Tap::new();
    let zero = Instant::now() - Duration::from_secs(3);
    for n in 0..FRAMES {
        let mut picture = ColorImage::new(SIZE, Color32::BLACK);
        if !dark(n) {
            for (pos, pixel) in picture.pixels.iter_mut().enumerate() {
                let (x, y) = (pos % SIZE[0], pos / SIZE[0]);
                *pixel = Color32::from_rgb(
                    (x + n * 3) as u8,
                    (3 * y + n) as u8,
                    (((x / 10 + y / 10 + n / 4) % 2) * 192 + 32) as u8,
                );
            }
        }
        let at = zero + Duration::from_secs_f64(n as f64 / 30.);
        tx.send((at, Capture::Pixels(Arc::new(picture)))).unwrap();
    }
    request.send(zero + Duration::from_secs(2)).unwrap();
    let outcome = encode(
        EncodeRequest {
            notice: Default::default(),
            duration: None,
            path: Some(path.clone()),
            url: String::new(),
            rate: 48000,
            fps: Fps::default(),
            out_height: 180,
        },
        frames,
        stop,
        input,
        Default::default(),
    )
    .unwrap();
    assert!(outcome.complete(), "{outcome:?}");
    let rgb = decode(
        &path,
        &[
            "-map",
            "0:v:0",
            "-pix_fmt",
            "rgb24",
            "-fps_mode",
            "passthrough",
            "-threads:v",
            "1",
            "-f",
            "rawvideo",
        ],
    );
    let frame = SIZE[0] * SIZE[1] * 3;
    assert_eq!(rgb.len(), FRAMES * frame);
    for (n, pixels) in rgb.chunks_exact(frame).enumerate() {
        let peak = pixels.iter().copied().max().unwrap();
        if dark(n) {
            assert_eq!(peak, 0, "non-black H.264 frame {n}");
        } else {
            assert!(peak > 160, "missing program picture at {n}");
        }
    }
}

#[test]
fn glow_maintains_black_until_a_program_picture_is_accepted() {
    let state = GlowCapture::default();
    let (tx, rx) = bounded(1);
    let send = |color| {
        state.submit(&tx, color == Color32::BLACK, || {
            ColorImage::new([2, 2], color)
        })
    };
    let assert_next = |color| {
        let (_, Capture::Pixels(data)) = rx.try_recv().unwrap() else {
            panic!("expected a Glow readback");
        };
        assert_eq!(data.pixels, [color; 4]);
    };
    send(Color32::RED);
    // A rejected entry into blackout must be retried on the next paint.
    state.submit(&tx, true, || panic!("queue is full"));
    assert_next(Color32::RED);
    send(Color32::BLACK);
    assert_next(Color32::BLACK);
    state.submit(&tx, true, || panic!("unnecessary readback"));
    assert!(rx.is_empty());
    send(Color32::BLUE);
    assert_next(Color32::BLUE);
    send(Color32::BLACK);
    assert_next(Color32::BLACK);
    // State cannot carry over into another recording.
    GlowCapture::default().submit(&tx, true, || ColorImage::new([2, 2], Color32::BLACK));
    assert_next(Color32::BLACK);
}

#[test]
fn partial_flush_reports_failure_before_the_session_is_released() {
    let ctx = Context::default();
    let mut app = Console::new_with_audio(&ctx, Some(crate::audio::Audio::disconnected()));
    let mut session = Session::fixture(false);
    let (tx, result) = crossbeam_channel::bounded(1);
    session.result = result;
    let notice = session.notice.clone();
    app.studio.session = Some(session);
    assert!(notice.set(backlog::Interruption::QueueFull).is_ok());
    app.encode_tick(&ctx);
    let s = app.studio.session.as_ref().unwrap();
    assert!(s.is_stopping() && s.interrupted && s.capture_failed());
    assert!(s.label(crate::text::Lang::Zh).contains("录制中断"));
    assert!(s.label(crate::text::Lang::En).contains("Interrupted"));
    let mut delivery = Delivery {
        requested_frames: 120,
        written_frames: 120,
        ..Default::default()
    };
    assert!(delivery.complete());
    delivery.backlog.interruption = notice.get().copied();
    assert!(!delivery.complete());
    for lang in [crate::text::Lang::Zh, crate::text::Lang::En] {
        assert!(delivery.label(lang).contains("120"));
        assert_ne!(delivery.label(lang), crate::text::en_finished(lang));
    }
    tx.send(Ok(delivery)).unwrap();
    app.encode_tick(&ctx);
    assert!(app.studio.session.is_none());
    let partial = app.studio.last_delivery.as_ref().unwrap();
    assert!(partial.interrupted && !partial.complete());
}
