use super::*;

#[test]
fn a_stalled_decoder_is_not_smooth_just_because_it_skipped_nothing() {
    let (unread, loss) = playback_loss(1, 0, 10., Fps::default());
    assert_eq!(unread, 298);
    assert!(smoothness(false, loss).starts_with('C'));
    assert_eq!(playback_loss(299, 0, 10., Fps::default()), (0, 0.));
    assert_eq!(playback_loss(300, 3, 10., Fps::default()), (0, 1.));
}

#[test]
fn rating_checks_content_instead_of_localized_status_or_file_existence() {
    use crate::encoder::Delivery;
    let fps = Fps::default();
    let score = |record: Option<&Delivery>, run, repeats| {
        recording_grade(record, run, 0., repeats, fps, fps)
    };
    assert!(!score(None, true, 0).0);
    let mut delivery = Delivery {
        requested_frames: 300,
        written_frames: 240,
        ..Default::default()
    };
    assert!(!score(Some(&delivery), true, 0).0);
    delivery.written_frames = 300;
    assert!(!score(Some(&delivery), false, 0).0);
    assert!(score(Some(&delivery), true, 0).1.starts_with('A'));
    delivery.backlog.rescued_frames = 2;
    assert!(score(Some(&delivery), true, 0).1.starts_with('B'));
    assert!(score(Some(&delivery), true, 30).1.starts_with('C'));
    delivery.backlog.rescued_frames = 0;
    delivery.backlog.replaced_updates = 1;
    assert!(score(Some(&delivery), true, 0).1.starts_with('B'));
    delivery.backlog.replaced_updates = 0;
    assert!(score(Some(&delivery), true, 30).1.starts_with('C'));
    let (_, planned) = recording_grade(Some(&delivery), true, 0., 150, fps, Fps::new(60, 1));
    assert!(planned.starts_with('A'));
    delivery.audio.software = true;
    delivery.audio.required = true;
    delivery.audio.rate = 48000;
    delivery.audio.expected_samples = 480_000;
    assert!(!score(Some(&delivery), true, 0).0);
    delivery.audio.decoded_samples = 480_000;
    let (ok, grade) = score(Some(&delivery), true, 0);
    assert!(ok && grade.starts_with('B'));
    delivery.audio.decoded_samples -= 4800;
    delivery.audio.capture_gap_samples = 4_800;
    assert!(!score(Some(&delivery), true, 0).0);
    delivery.audio.capture_gap_samples = 0;
    delivery.audio.decoded_samples += 4800;
    delivery.interrupted = true;
    assert!(!score(Some(&delivery), true, 0).0);
}

#[test]
fn report_uses_this_sessions_delivery_and_distinguishes_playback_only() {
    let ctx = Context::default();
    let mut app = Console::new_with_audio(&ctx, Some(crate::audio::Audio::disconnected()));
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join("capture.mp4");
    fs::write(&record, b"old media from a previous run").unwrap();
    app.bench_run = Some(BenchRun {
        cfg: BenchConfig {
            fps: Fps::default(),
            height: 1080,
            seconds: 10.,
            clip: dir.path().join("fixture.mp4"),
            record,
            result: dir.path().join("report.json"),
            input: None,
            playback_only: false,
            keep_recording: false,
        },
        id: 1,
        phase: BenchPhase::Done,
        preparing_since: Instant::now(),
        samples: vec![[10_000, 10_000, 1, 0]],
    });
    app.playout.decks[1].fps = Fps::default();
    // Simulate a decoder that stalled on its first picture. Its submission
    // counter alone would not reveal the rest of the missing frames.
    app.playout.decks[1].submitted = 1;
    app.studio.fps = Some(Fps::default());
    app.studio.result = crate::text::en_finished(app.prefs.lang).to_owned();
    let stale = app.build_benchmark_report(false);
    assert!(!stale.encoder_ok && stale.grade.starts_with('D'));
    assert!(stale.playback_grade.starts_with('C') && stale.recorded_bytes > 0);
    assert!(stale.unconsumed_frames >= 298);

    app.studio.result.clear();
    app.studio.last_delivery = Some(crate::encoder::Delivery {
        requested_frames: 30,
        written_frames: 30,
        ..Default::default()
    });
    let short = app.build_benchmark_report(false);
    assert!(!short.encoder_ok && short.grade.starts_with('D'));
    for frames in [299, 301] {
        let delivered = app.studio.last_delivery.as_mut().unwrap();
        delivered.requested_frames = frames;
        delivered.written_frames = frames;
        assert!(delivered.complete());
        let wrong_length = app.build_benchmark_report(false);
        assert!(!wrong_length.encoder_ok && wrong_length.grade.starts_with('D'));
    }
    let delivered = app.studio.last_delivery.as_mut().unwrap();
    delivered.requested_frames = 300;
    delivered.written_frames = 300;
    delivered.audio.software = true;
    delivered.audio.required = true;
    delivered.audio.rate = 48_000;
    delivered.audio.expected_samples = 480_000;
    delivered.audio.decoded_samples = 480_000;
    let ok = app.build_benchmark_report(false);
    assert!(ok.encoder_ok && ok.grade.starts_with('C'));
    assert_eq!(ok.recording, app.studio.last_delivery);
    assert!(ok.playback_grade.starts_with('C') && ok.encoder_result.is_empty());
    assert!(!app.build_benchmark_report(true).encoder_ok);
    app.bench_run.as_mut().unwrap().cfg.playback_only = true;
    let playback = app.build_benchmark_report(false);
    assert_eq!(playback.grade, playback.playback_grade);
    assert!(playback.grade.starts_with('C'));
    assert!(playback.recording.is_none() && !playback.encoder_ok);
    assert_eq!(playback.recorded_bytes, 0);
}

#[test]
fn custom_benchmark_never_truncates_media_or_existing_reports() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.mp4");
    let contents = b"preserve even when probe fails";
    fs::write(&file, contents).unwrap();
    let mut cfg = BenchConfig {
        fps: Fps::new(30000, 1001),
        height: 1080,
        seconds: 10.,
        clip: dir.path().join("generated.mp4"),
        record: dir.path().join("capture.mp4"),
        result: file.clone(),
        input: Some(file.clone()),
        playback_only: true,
        keep_recording: false,
    };
    let failure = prepare(&cfg).unwrap_err();
    write_error(&cfg, &failure);
    assert_eq!(fs::read(&file).unwrap(), contents);
    cfg.result = dir.path().join("report.json");
    write_error(&cfg, "fixture failed");
    let old = fs::read(&cfg.result).unwrap();
    let report: BenchmarkReport = serde_json::from_slice(&old).unwrap();
    assert!(!report.encoder_ok);
    write_error(&cfg, "second run");
    assert_eq!(fs::read(cfg.result).unwrap(), old);
    assert_eq!(fs::read(&file).unwrap(), contents);
    assert!(!cfg.clip.exists() && !cfg.record.exists());
}

#[test]
fn benchmark_accepts_integer_and_rational_rates() {
    assert_eq!(parse_fps("25"), Some(Fps::new(25, 1)));
    assert_eq!(parse_fps("30000/1001"), Some(Fps::new(30000, 1001)));
    assert_eq!(parse_fps("60000/1001"), Some(Fps::new(60000, 1001)));
    assert_eq!(parse_fps("0/1"), None);
    assert_eq!(parse_fps("bad"), None);
}
