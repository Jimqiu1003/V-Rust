//! Exercise the real path routing, async events and serialization without
//! ever launching a native file dialog or enabling audience output.
use super::*;
use crate::{Dialog, encoder::Session};

const LEGACY: &[u8] = br#"{"version":1,"duration":600,"levels":[0.82,0.65,0.85],"entries":[{"Title":"Intro"},{"Builtin":4}],"cues":[{"source":1,"note":"A"}]}"#;

fn pump(ctx: &Context, app: &mut Console, until: impl Fn(&Console) -> bool) {
    let t = Instant::now();
    loop {
        app.events(ctx);
        if until(app) {
            return;
        }
        assert!(
            t.elapsed() < Duration::from_secs(8),
            "Timed out: {}",
            app.note
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn save_key(ctx: &Context, app: &mut Console) {
    let modifiers = Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280., 720.))),
        modifiers,
        events: vec![egui::Event::Key {
            key: egui::Key::S,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }],
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| app.update_console(ctx));
}

#[test]
fn command_picker_and_drop_open_the_document_without_media_placeholders() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("社团 彩排.vRuSt");
    fs::write(&path, LEGACY).unwrap();
    for origin in 0..3 {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        match origin {
            0 => app.receive_files(&ctx, vec![path.clone()]),
            1 => app
                .jobs
                .send
                .send(Event::Import(vec![path.clone()]))
                .unwrap(),
            _ => {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1340., 810.))),
                    dropped_files: vec![egui::DroppedFile {
                        path: Some(path.clone()),
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| app.update_console(ctx));
            }
        }
        pump(&ctx, &mut app, |c| c.project.name == "社团 彩排");
        assert!(
            app.catalog.order().len() == 2 && app.jobs.pending.is_empty() && app.errors.is_empty()
        );
        assert_eq!(app.sheet.cues[0].source, Some(4));
        assert_eq!(app.project.binding.as_ref().unwrap().path, path);
        assert!(!app.has_unsaved_edits() && !app.audience.active());
        assert_eq!(fs::read(&path).unwrap(), LEGACY);
    }
}

#[test]
fn mixed_batches_and_relink_can_never_queue_project_files() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let initial = app.snapshot();
    for group in [
        vec!["a.vrust".into(), "movie.mp4".into()],
        vec!["a.vrust".into(), "b.VRUST".into()],
    ] {
        app.receive_files(&ctx, group);
        assert!(app.note.contains(".vrust"));
        assert!(app.snapshot() == initial && app.project.binding.is_none() && app.jobs.busy == 0);
    }
    app.add_title("Keep".into());
    app.catalog.get_mut(5).unwrap().offline = true;
    app.project_event(&ctx, Event::Relink(5, "a.VRUST".into()), false);
    assert!(app.jobs.pending.is_empty() && app.catalog.get(5).unwrap().offline);
}

#[test]
fn direct_open_reuses_confirmation_cancel_and_busy_guards() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("New.vrust");
    fs::write(&path, LEGACY).unwrap();
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("Keep".into());
    let original = app.snapshot();
    app.receive_files(&ctx, vec![path.clone()]);
    assert!(app.dialog == Dialog::Open && original.matches(&app));
    app.project.cancel_open();
    app.dialog = Dialog::None;
    app.accept_project_open(&ctx);
    assert!(original.matches(&app) && app.jobs.busy == 0);
    app.studio.session = Some(Session::fixture(false));
    app.receive_files(&ctx, vec![path.clone()]);
    assert!(app.dialog == Dialog::None && app.project.binding.is_none());
    app.studio.session = None;
    app.receive_files(&ctx, vec![path]);
    assert!(app.dialog == Dialog::Open);
    app.dialog = Dialog::None;
    app.accept_project_open(&ctx);
    pump(&ctx, &mut app, |c| c.project.name == "New");
    assert_eq!(app.sheet.cues.len(), 1);
}

#[test]
fn save_updates_current_path_save_as_rebinds_and_external_edits_win() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("Original.vrust");
    let b = tmp.path().join("Second.vrust");
    fs::write(&a, LEGACY).unwrap();
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.receive_files(&ctx, vec![a.clone()]);
    pump(&ctx, &mut app, |c| c.project.name == "Original");
    app.add_title("Updated".into());
    save_key(&ctx, &mut app);
    pump(&ctx, &mut app, |c| !c.project.saving());
    let first = fs::read(&a).unwrap();
    assert!(first != LEGACY && !app.has_unsaved_edits());
    assert_eq!(
        serde_json::from_slice::<Show>(&first)
            .unwrap()
            .entries
            .len(),
        3
    );
    let before = app.snapshot();
    let destination = document::save(b.clone(), &before, app.project.binding.as_ref()).unwrap();
    let seq = app.project.next_save();
    app.project_event(
        &ctx,
        Event::Saved(seq, destination, Box::new(before)),
        false,
    );
    assert_eq!(app.project.name, "Second");
    app.add_title("Only B".into());
    app.save(&ctx);
    pump(&ctx, &mut app, |c| !c.project.saving());
    assert_eq!(fs::read(&a).unwrap(), first);
    assert_eq!(document::open(b.clone()).unwrap().0.entries.len(), 4);
    fs::write(&b, LEGACY).unwrap();
    app.add_title("Do not overwrite".into());
    app.save(&ctx);
    pump(&ctx, &mut app, |c| !c.project.saving());
    assert!(app.has_unsaved_edits());
    assert_eq!(fs::read(&b).unwrap(), LEGACY);
    assert!(app.note.contains("另存") || app.note.contains("Save As"));
    app.new_show(&ctx);
    assert!(app.project.binding.is_none());
}

#[test]
fn project_tree_moves_without_renaming_media_or_reordering_references() {
    let temp = tempfile::tempdir().unwrap();
    let old = temp.path().join("one");
    let new = temp.path().join("two");
    fs::create_dir_all(old.join("media")).unwrap();
    fs::create_dir_all(new.join("media")).unwrap();
    let pic = old.join("media").join("片头.png");
    let newpic = new.join("media").join("片头.png");
    fs::write(&pic, b"one").unwrap();
    fs::write(&newpic, b"two").unwrap();
    let mut show = Show::decode(LEGACY).unwrap();
    show.entries[0] = Entry::File(pic.canonicalize().unwrap());
    show.hall.posters = [Some(0), None];
    let path = old.join("show.vrust");
    document::save(path.clone(), &show, None).unwrap();
    let raw = fs::read(&path).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(value["format"], "V-Rust");
    assert!(value["relative_media"][0].is_string());
    assert!(serde_json::from_slice::<Show>(&raw).unwrap() == show);
    let target = new.join("show.vrust");
    fs::copy(&path, &target).unwrap();
    let (loaded, _) = document::open(target).unwrap();
    assert!(matches!(&loaded.entries[0], Entry::File(actual) if actual==&newpic));
    assert!(loaded.hall == show.hall && loaded.cues == show.cues);
    assert_eq!(fs::read(pic).unwrap(), b"one");
    assert_eq!(fs::read(newpic).unwrap(), b"two");
}

#[test]
fn invalid_project_is_distinct_from_missing_assets_and_keeps_current_binding() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("Valid.vrust");
    fs::write(&path, [b"\xef\xbb\xbf".as_slice(), LEGACY].concat()).unwrap();
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.receive_files(&ctx, vec![path.clone()]);
    pump(&ctx, &mut app, |c| c.project.name == "Valid");
    let before = app.snapshot();
    let broken = tmp.path().join("Other.vrust");
    fs::write(&broken, b"{").unwrap();
    app.note.clear();
    app.receive_files(&ctx, vec![broken.clone()]);
    pump(&ctx, &mut app, |c| {
        c.note.contains("无效") || c.note.contains("invalid")
    });
    assert!(app.snapshot() == before && app.errors.is_empty());
    assert_eq!(app.project.binding.as_ref().unwrap().path, path);
    let mut json: serde_json::Value = serde_json::from_slice(LEGACY).unwrap();
    for (field, val) in [
        ("version", serde_json::json!(900)),
        ("cues", serde_json::json!([{"source": 2}])),
        ("relative_media", serde_json::json!(["../outside"])),
        ("format", serde_json::json!("Unexpected")),
        ("entries", serde_json::json!([{"File":"nested.vrust"}])),
        ("relative_media", serde_json::json!(["../escape", null])),
    ] {
        let mut bad = json.clone();
        bad[field] = val;
        assert!(Show::decode(&serde_json::to_vec(&bad).unwrap()).is_none());
    }
    fs::File::create(&broken)
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    assert!(matches!(
        document::open(broken.clone()),
        Err(document::Problem::Size)
    ));
    json["entries"] = serde_json::json!([{"File":"media/missing.png"},{"Builtin":4}]);
    fs::write(&broken, serde_json::to_vec(&json).unwrap()).unwrap();
    let (s, _) = document::open(broken).unwrap();
    assert!(matches!(&s.entries[0], Entry::File(p) if p==&tmp.path().join("media/missing.png")));
}

#[test]
#[ignore = "read-only local .vrust fixture via VRUST_TEST_PROJECT"]
fn real_project_file_roundtrip_without_output() {
    let source = PathBuf::from(std::env::var_os("VRUST_TEST_PROJECT").unwrap());
    let original = fs::read(&source).unwrap();
    let (show, _) = document::open(source.clone()).unwrap();
    let media = show
        .entries
        .iter()
        .filter(|e| matches!(e, Entry::File(_)))
        .count();
    let present = show
        .entries
        .iter()
        .filter(|e| matches!(e,Entry::File(p)if p.is_file()))
        .count();
    let builtins = show
        .entries
        .iter()
        .filter(|e| matches!(e, Entry::Builtin(_)))
        .count();
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.receive_files(&ctx, vec![source.clone()]);
    let start = Instant::now();
    // Deliver via the app's normal outbox without dispatching the probes. The
    // separate media integration test below verifies actual availability.
    while app.project.binding.is_none() {
        let r = app.jobs.recv.recv_timeout(Duration::from_secs(10)).unwrap();
        if let Some(event) = app.jobs.current(r) {
            app.project_event(&ctx, event, false);
        }
        assert!(start.elapsed() < Duration::from_secs(30));
    }
    assert_eq!(app.catalog.order().len(), show.entries.len());
    assert_eq!(app.jobs.pending.len(), media);
    assert!(app.errors.is_empty() && !app.audience.active() && !app.has_unsaved_edits());
    let copy = tempfile::tempdir().unwrap();
    let second = copy.path().join("roundtrip.vrust");
    let saved = app.snapshot();
    document::save(second.clone(), &saved, None).unwrap();
    let (roundtrip, _) = document::open(second).unwrap();
    assert!(
        saved == roundtrip && show.entries == roundtrip.entries && show.inputs == roundtrip.inputs
    );
    assert_eq!(fs::read(source).unwrap(), original);
    println!(
        "real project entries={} media={media} present={present} builtins={builtins} roundtrip=ok no_output=true",
        show.entries.len()
    );
}

#[test]
#[ignore = "read-only local media fixture via VRUST_TEST_PROJECT, embedded PPTX only"]
fn real_project_media_without_output() {
    let source = PathBuf::from(std::env::var_os("VRUST_TEST_PROJECT").unwrap());
    let original = fs::read(&source).unwrap();
    let (show, _) = document::open(source.clone()).unwrap();
    let media = show
        .entries
        .iter()
        .filter(|e| matches!(e, Entry::File(_)))
        .count();
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    assert!(!app.jobs.legacy_office);
    let start = Instant::now();
    app.receive_files(&ctx, vec![source.clone()]);
    while app.project.binding.is_none() || app.jobs.busy > 0 || app.jobs.active != [0; 2] {
        app.events(&ctx);
        assert!(start.elapsed() < Duration::from_secs(600));
        assert!(!app.audience.active() && app.studio.session.is_none());
        thread::sleep(Duration::from_millis(5));
    }
    let inputs = app.catalog.loaded();
    assert_eq!(inputs.len(), show.entries.len());
    let online = inputs
        .iter()
        .filter(|s| s.path.is_some() && !s.offline)
        .count();
    let mut pages = Vec::new();
    for input in inputs {
        if let Some(deck) = &input.pages {
            assert!(deck.wait_render().is_ok());
            assert!(deck.read(0).is_ok() && deck.read(deck.count - 1).is_ok());
            pages.push(deck.count);
        }
    }
    println!(
        "files={media} online={online} pages={pages:?} errors={} elapsed={:?}",
        app.errors.len(),
        start.elapsed()
    );
    assert!(app.errors.is_empty() && !app.has_unsaved_edits());
    assert_eq!(online, media);
    let saved = app.snapshot();
    let temp = tempfile::tempdir().unwrap();
    let second = temp.path().join("second.vrust");
    document::save(second.clone(), &saved, None).unwrap();
    let (again, _) = document::open(second).unwrap();
    assert!(saved == again && saved.cues == show.cues && saved.inputs == show.inputs);
    assert!(fs::read(source).unwrap() == original);
}

#[test]
fn suffix_inference_never_overwrites_and_deleted_source_is_not_recreated() {
    let dir = tempfile::tempdir().unwrap();
    let bare = dir.path().join("Cue");
    let path = bare.with_extension("vrust");
    let mut show = Show::decode(LEGACY).unwrap();
    let binding = document::save(bare.clone(), &show, None)
        .unwrap()
        .bound
        .unwrap();
    let original = fs::read(&path).unwrap();
    assert_eq!(binding.path, path);
    show.duration = 900;
    assert!(matches!(
        document::save(bare, &show, None),
        Err(document::Problem::Conflict)
    ));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(matches!(
        document::save(path.with_extension("txt"), &show, None),
        Err(document::Problem::WrongType)
    ));
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        document::save(path.clone(), &show, Some(&binding)),
        Err(document::Problem::Conflict)
    ));
    assert!(!path.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn managed_recovery_slots_are_never_save_targets_and_corrupt_copies_can_be_skipped() {
    if let Some(dir) = storage::data_dir() {
        for name in ["AUTOSAVE.VRUST", "autosave.1.vrust", "autosave.2.vrust"] {
            assert!(storage::is_recovery(&dir.join(name)));
        }
        assert!(!storage::is_recovery(&dir.join("my-show.vrust")));
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("autosave.vrust");
    assert!(!storage::is_recovery(&path));
    let old = dir.path().join("autosave.1.vrust");
    fs::write(&old, LEGACY).unwrap();
    fs::File::create(&path)
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    let (backup, mut show) = storage::read_recovery(dir.path(), L).unwrap();
    assert_eq!(old, backup);
    show.duration = 850;
    rotate(dir.path(), &show).unwrap();
    assert_eq!(document::open(path).unwrap().0.duration, 850);
    assert_eq!(document::open(old).unwrap().0.duration, 600);
}

#[test]
fn pending_save_is_exclusive_and_cancel_preserves_dirty_project() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("Local".into());
    app.refresh_project_state(false);
    let prior = app.snapshot();
    let sequence = app.project.next_save();
    app.project.saving = Some(sequence);
    app.request_exit(&ctx);
    assert!(!app.exit);
    app.save(&ctx);
    app.new_show(&ctx);
    app.receive_files(&ctx, vec!["Other.vrust".into()]);
    assert!(app.project.saving() && app.dialog == Dialog::None && app.snapshot() == prior);
    app.project_event(&ctx, Event::SaveAborted(sequence + 1, None), false);
    assert!(app.project.saving());
    app.project_event(&ctx, Event::SaveAborted(sequence, None), false);
    assert!(!app.project.saving() && app.project.dirty && app.snapshot() == prior);
}

#[test]
fn published_v1_examples_open_and_rewrite_for_the_legacy_reader() {
    let contract: serde_json::Value =
        serde_json::from_str(include_str!("../../../docs/project-v1.schema.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for (index, example) in contract["examples"].as_array().unwrap().iter().enumerate() {
        let path = dir.path().join(format!("{index}.vrust"));
        fs::write(&path, serde_json::to_vec(example).unwrap()).unwrap();
        let (show, origin) = document::open(path.clone()).unwrap();
        document::save(path.clone(), &show, origin.bound.as_ref()).unwrap();
        assert!(serde_json::from_slice::<Show>(&fs::read(&path).unwrap()).unwrap() == show);
        assert!(document::open(path).unwrap().0 == show);
    }
}
