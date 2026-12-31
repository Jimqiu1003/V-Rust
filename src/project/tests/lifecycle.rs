//! Cross-session and in-flight edit regressions exercise the normal receiver.
//! All native file pickers, encoder devices and document programs stay closed.
use super::*;
use crate::{Dialog, Fx, TakeResult, cue::Cue, encoder::Session};

fn drain(ctx: &Context, app: &mut Console) {
    for _ in 0..50 {
        app.events(ctx);
        if app.jobs.recv.is_empty() {
            return;
        }
    }
    panic!("events failed to drain");
}

fn click_dialog(ctx: &Context, app: &mut Console, label: &str) {
    frame(ctx, app, vec![]);
    let output = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1340., 810.))),
            ..Default::default()
        },
        |ctx| app.update_console(ctx),
    );
    let pos = output
        .shapes
        .iter()
        .rev()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing dialog button {label}"));
    click(ctx, app, pos.x, pos.y);
    assert!(app.dialog == Dialog::None);
}

#[test]
fn active_stream_record_and_finalization_protect_bus_and_project() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let clean = app.snapshot();
    app.add_title("Program".into());
    app.cue(5);
    assert_eq!(app.take(Fx::Cut), TakeResult::Executed);
    app.playout.bus.mute();
    let original = app.snapshot();
    let name = app.project.name.clone();
    for live in [false, true] {
        for finishing in [false, true] {
            let ticket = app.authorize_open();
            let mut session = Session::fixture(live);
            if finishing {
                session.finish();
            }
            assert_eq!(session.is_stopping(), finishing);
            app.studio.session = Some(session);
            app.jobs
                .send
                .send(Event::Open(
                    ticket,
                    Ok((clean.clone(), "Replacement".into())),
                ))
                .unwrap();
            drain(&ctx, &mut app);
            app.request_open(&ctx);
            app.recover(&ctx);
            app.new_show(&ctx);
            assert!(app.dialog == Dialog::None && app.snapshot() == original);
            assert_eq!(app.project.name, name);
            assert_eq!(app.playout.bus.program, 5);
            assert!(app.playout.bus.silent() && app.studio.session.is_some());
            app.studio.session = None;
        }
    }
}

#[test]
fn record_picker_reply_after_panic_or_exit_cannot_start_a_session() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("never-record.mp4");
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    // The test never opens a viewport. A simulated identify feed also makes
    // the unblocked control case report an error before any encoder can start.
    app.audience.simulated = true;
    app.audience.test_gate(false, true);
    assert!(!app.stage_can_capture());
    for (panic, exit) in [(true, false), (false, true), (false, false)] {
        app.studio.result = "unchanged".into();
        app.jobs.send.send(Event::Record(path.clone())).unwrap();
        if panic {
            app.emergency();
        } else {
            app.playout.bus.restore();
        }
        app.exit = exit;
        drain(&ctx, &mut app);
        assert_eq!(app.studio.result == "unchanged", panic || exit);
        assert!(app.studio.session.is_none() && !path.exists());
    }
}

#[test]
fn startup_scan_preserves_recovery_hint_and_newer_operator_messages() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let initial = crate::text::status_ready(app.prefs.lang).to_owned();
    let hint = format!(
        "{} · {}",
        crate::text::status_recover(app.prefs.lang),
        app.keys.hint(crate::keys::Action::Recover)
    );
    app.note.clone_from(&initial);
    if Console::recovery_path().is_some() {
        // Exercise the real disk queue when the profile contains a backup.
        // Profiles without backups use the same event without writing one.
        app.check_recovery(&ctx);
        let started = Instant::now();
        while app.note != hint {
            drain(&ctx, &mut app);
            assert!(started.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(2));
        }
    } else {
        app.jobs
            .send
            .send(Event::RecoveryAvailable(initial.clone()))
            .unwrap();
    }
    app.jobs.send.send(Event::InitialScreens(vec![])).unwrap();
    drain(&ctx, &mut app);
    assert_eq!(app.note, hint);
    app.note = "Important message".into();
    app.jobs.send.send(Event::InitialScreens(vec![])).unwrap();
    app.jobs
        .send
        .send(Event::RecoveryAvailable(initial))
        .unwrap();
    drain(&ctx, &mut app);
    assert_eq!(app.note, "Important message");
    app.jobs.send.send(Event::Screens(vec![])).unwrap();
    drain(&ctx, &mut app);
    assert_eq!(app.note, crate::text::pj_no_screens(app.prefs.lang));
}

#[test]
fn protected_modes_reject_a_pending_swap_permanently() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let clean = app.snapshot();
    app.add_title("Keep".into());
    app.cue(5);
    for mode in 0..6 {
        let ticket = app.authorize_open();
        // Simulate each gate only while draining the receiver. No stage is opened.
        match mode {
            0 => app.audience.simulated = true,
            1 => app.office.alarm = true,
            2 => app.jobs.busy = 1,
            3 => app.playout.bus.emergency(),
            4 => app.dialog = Dialog::Help,
            5 => app.exit = true,
            _ => unreachable!(),
        }
        app.jobs
            .send
            .send(Event::Open(ticket, Ok((clean.clone(), "Rejected".into()))))
            .unwrap();
        drain(&ctx, &mut app);
        assert!(
            app.catalog.is_online(5) && app.playout.bus.preview == 5,
            "unsafe replacement in mode {mode}"
        );
        app.audience.simulated = false;
        app.office.alarm = false;
        app.jobs.busy = 0;
        app.playout.bus.restore();
        app.dialog = Dialog::None;
        app.exit = false;
        drain(&ctx, &mut app);
        assert!(app.catalog.is_online(5) && app.project.name != "Rejected");
    }
}

#[test]
fn recovery_hotkey_prompts_before_io_even_during_the_first_edit_frame() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("Unsaved".into());
    let mods = Modifiers {
        ctrl: true,
        command: true,
        shift: true,
        ..Default::default()
    };
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1340., 810.))),
            modifiers: mods,
            events: vec![egui::Event::Key {
                key: egui::Key::R,
                physical_key: Some(egui::Key::R),
                pressed: true,
                repeat: false,
                modifiers: mods,
            }],
            ..Default::default()
        },
        |ctx| app.update_console(ctx),
    );
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    assert!(app.dialog == Dialog::Open && app.catalog.is_online(5) && app.project.dirty);
    assert_eq!(
        app.project.open_label(),
        crate::text::tr("恢复工程", "Recover project")
    );
    click_dialog(&ctx, &mut app, crate::text::tr("取消", "Cancel"));
    app.accept_project_open(&ctx);
    assert!(app.catalog.is_online(5) && app.project.dirty);
}

#[test]
fn late_open_requires_new_consent_and_rechecks_at_confirmation() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let clean = app.snapshot();
    for blocked in [true, false] {
        let ticket = app.authorize_open();
        app.add_title("Edited during selection".into());
        app.jobs
            .send
            .send(Event::Open(
                ticket,
                Ok((clean.clone(), "Replacement".into())),
            ))
            .unwrap();
        drain(&ctx, &mut app);
        assert!(app.dialog == Dialog::Open && app.catalog.is_online(5));
        if blocked {
            app.dialog = Dialog::None;
            app.studio.session = Some(Session::fixture(false));
            app.accept_project_open(&ctx);
            assert!(app.catalog.is_online(5));
            app.studio.session = None;
        } else {
            let label = app.project.open_label();
            click_dialog(&ctx, &mut app, label);
            assert_eq!(app.project.name, "Replacement");
            assert!(app.catalog.loaded().is_empty() && !app.project.dirty);
        }
    }
}

#[test]
fn superseded_results_cannot_change_the_new_project() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let old_outbox = app.jobs.send.clone();
    let stale = app.authorize_open();
    let clean = app.snapshot();
    let valid = app.authorize_open();
    old_outbox
        .send(Event::Open(stale, Ok((clean.clone(), "Ignored".into()))))
        .unwrap();
    drain(&ctx, &mut app);
    assert_ne!(app.project.name, "Ignored");
    app.jobs.active[1] = 1;
    old_outbox
        .send(Event::Open(valid, Ok((clean.clone(), "Current".into()))))
        .unwrap();
    drain(&ctx, &mut app);
    app.add_title("New title".into());
    app.refresh_project_state(true);
    old_outbox
        .send(Event::Saved(1, "Previous".into(), Box::new(clean.clone())))
        .unwrap();
    old_outbox
        .send(Event::Import(vec!["unexpected.mp4".into()]))
        .unwrap();
    old_outbox
        .send(Event::Recovery(Err("late backup".into())))
        .unwrap();
    old_outbox.send(Event::ImportFinished(true)).unwrap();
    drain(&ctx, &mut app);
    assert_eq!(app.project.name, "Current");
    assert_eq!(app.jobs.active[1], 0);
    assert!(app.catalog.is_online(5) && app.project.dirty);
    assert!(app.jobs.busy == 0 && app.errors.is_empty());
    let pending = app.authorize_open();
    app.emergency();
    app.playout.bus.restore();
    app.jobs
        .send
        .send(Event::Open(pending, Ok((clean, "After emergency".into()))))
        .unwrap();
    drain(&ctx, &mut app);
    assert_eq!(app.project.name, "Current");
    assert!(app.catalog.is_online(5));
}

#[test]
fn old_save_results_never_erase_new_edits_or_replace_a_later_save() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let clean = app.snapshot();
    app.add_title("After save".into());
    app.jobs
        .send
        .send(Event::Saved(1, "First".into(), Box::new(clean.clone())))
        .unwrap();
    drain(&ctx, &mut app);
    assert_eq!(app.project.name, "First");
    assert!(app.project.dirty);
    let current = app.snapshot();
    app.jobs
        .send
        .send(Event::Saved(3, "Latest".into(), Box::new(current)))
        .unwrap();
    app.jobs
        .send
        .send(Event::Saved(2, "Older".into(), Box::new(clean)))
        .unwrap();
    drain(&ctx, &mut app);
    assert_eq!(app.project.name, "Latest");
    assert!(!app.project.dirty);
}

#[test]
fn semantic_recovery_skips_invalid_generations_and_rotation_cannot_promote_them() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let mut show = Console::new(&Context::default()).snapshot();
    show.duration = 800;
    write_atomic(&dir.join("autosave.2.vrust"), &show).unwrap();
    let mut broken = show.clone();
    broken.levels = [1.01, 0., 0.];
    write_atomic(&dir.join("autosave.1.vrust"), &broken).unwrap();
    broken.levels = show.levels;
    broken.version = 99;
    write_atomic(&dir.join("autosave.vrust"), &broken).unwrap();
    let (path, recovered) = storage::read_recovery(dir, L).unwrap();
    assert_eq!(path, dir.join("autosave.2.vrust"));
    assert!(recovered == show);
    show.duration = 900;
    rotate(dir, &show).unwrap();
    let prior = Show::decode(&fs::read(dir.join("autosave.1.vrust")).unwrap()).unwrap();
    assert_eq!(prior.duration, 800);

    broken.version = 1;
    broken.entries = vec![Entry::Builtin(4); 2];
    assert!(!broken.valid());
    broken.entries = vec![Entry::Builtin(5)];
    assert!(!broken.valid());
    broken.entries = vec![Entry::Title(String::new()); MAX_INPUTS + 1];
    assert!(!broken.valid());
    assert!(Show::decode(&serde_json::to_vec(&broken).unwrap()).is_none());
}

#[test]
fn recovered_legacy_show_can_be_saved_as_a_new_file_without_overwriting_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let raw = br#"{"version":1,"duration":600,"levels":[1,1,1],"entries":[{"Title":"A"},{"Builtin":4}],"cues":[{"source":1}]}"#;
    let backup = dir.join("autosave.vrust");
    fs::write(&backup, raw).unwrap();
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let (_, show) = storage::read_recovery(dir, L).unwrap();
    open(&mut app, &ctx, show, "Recovered");
    drain(&ctx, &mut app);
    app.add_title("After recovery".into());
    app.refresh_project_state(false);
    assert!(app.project.dirty);
    let saved = app.snapshot();
    let copy = dir.join("Copy.vrust");
    write_atomic(&copy, &saved).unwrap();
    app.jobs
        .send
        .send(Event::Saved(
            1,
            Identity::from(stem(&copy).as_str()),
            Box::new(saved.clone()),
        ))
        .unwrap();
    drain(&ctx, &mut app);
    assert!(!app.project.dirty && app.project.name == "Copy");
    assert_eq!(fs::read(&backup).unwrap(), raw);
    let decoded = Show::decode(&fs::read(copy).unwrap()).unwrap();
    assert!(decoded == saved);
    open(&mut app, &ctx, decoded, "Reopened");
    drain(&ctx, &mut app);
    assert!(app.snapshot() == saved && !app.project.dirty);
    assert_eq!(app.sheet.cues[0].source, Some(4));
}

#[test]
fn invalid_callback_cannot_replace_the_project_and_legacy_optional_fields_still_load() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let mut broken = app.snapshot();
    broken.levels[1] = -1.;
    app.add_title("Keep".into());
    open(&mut app, &ctx, broken, "Invalid");
    drain(&ctx, &mut app);
    assert!(app.catalog.is_online(5) && app.catalog.source(5).caption == "Keep");
    let bytes = br#"{"version":1,"duration":600,"levels":[1,1,1],"entries":[{"Title":"A"},{"Builtin":4}],"inputs":[{}],"cues":[{"source":1}]}"#;
    let legacy = Show::decode(bytes).unwrap();
    open(&mut app, &ctx, legacy, "Legacy");
    drain(&ctx, &mut app);
    assert_eq!(app.project.name, "Legacy");
    assert_eq!(app.sheet.cues[0].source, Some(4));
    assert!(app.catalog.source(4).poster.is_some());
    assert!(!app.has_unsaved_edits());
}

fn poster(dir: &Path) -> PathBuf {
    let path = dir.join("poster.png");
    image::RgbImage::from_pixel(160, 90, image::Rgb([255, 10, 40]))
        .save(&path)
        .unwrap();
    path
}

#[test]
fn blocked_removal_preserves_stage_draft_and_file_via_list_grid_batch_and_direct() {
    let tmp = tempfile::tempdir().unwrap();
    let path = poster(tmp.path());
    let bytes = fs::read(&path).unwrap();
    for rows in [true, false] {
        for locked in [false, true] {
            let ctx = Context::default();
            let mut app = Console::new(&ctx);
            app.library.rows = rows;
            app.add_title("Poster".into());
            app.add_title("Preview".into());
            app.catalog.loaded_mut()[0].path = Some(path.clone());
            app.hall.split = true;
            app.hall.posters = [Some(5); 2];
            app.hall_draft = Some(crate::stage::Layout {
                crop: !app.hall.crop,
                ..app.hall
            });
            app.cue(6);
            if locked {
                app.emergency();
            }
            let saved = (app.hall, app.hall_draft);
            assert!(!app.removable(5));
            frame(&ctx, &mut app, vec![]);
            let pool = crate::layout::Layout::new(1340., 810., app.workspace).pool;
            if rows {
                click(&ctx, &mut app, pool.right() - 48., pool.top() + 63.);
            } else {
                let cw = (pool.width() - 26.) / 5.;
                let y = pool.top() + 44. + (cw - 26.) * 9. / 16. + 79. - 51.;
                click(&ctx, &mut app, 26., y + 12.);
            }
            assert!(app.catalog.is_online(5) && saved == (app.hall, app.hall_draft));
            assert_eq!(app.playout.bus.preview, 6);
            app.controls.selected.clear();
            app.controls.selected.insert(5);
            app.remove_selection();
            app.input_action(5, crate::controls::Action::Remove);
            assert!(app.catalog.is_online(5) && saved == (app.hall, app.hall_draft));
            assert_eq!((app.playout.bus.program, app.playout.bus.preview), (0, 6));
            assert_eq!(app.playout.bus.locked(), locked);
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }
}

#[test]
fn restored_entries_keep_original_order_and_protect_edits_during_parallel_imports() {
    let tmp = tempfile::tempdir().unwrap();
    let path = poster(tmp.path());
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let mut show = app.snapshot();
    show.entries = vec![
        Entry::File(path.clone()),
        Entry::Title("Title".into()),
        Entry::File(tmp.path().join("gone.png")),
    ];
    show.cues = vec![CueEntry {
        source: Some(0),
        note: "Cue".into(),
        ..Default::default()
    }];
    show.hall.posters = [Some(0), Some(2)];
    let (tx, rx) = unbounded();
    app.jobs.worker = tx;
    open(&mut app, &ctx, show.clone(), "Loading");
    drain(&ctx, &mut app);
    let first = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let last = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!((first.id, last.id), (5, 7));
    assert_eq!(app.catalog.order(), [5, 6, 7]);
    assert!(!app.has_unsaved_edits());
    assert_eq!(app.snapshot().cues[0].source, Some(0));
    assert_eq!(app.snapshot().hall.posters, [Some(0), Some(2)]);

    app.jobs.send.send(Event::ImportFinished(false)).unwrap();
    app.jobs
        .send
        .send(Event::Ready(last.id, Err("offline".into()), None))
        .unwrap();
    drain(&ctx, &mut app);
    assert_eq!(app.jobs.busy, 1);
    assert!(!app.has_unsaved_edits());
    app.add_title("Added during import".into());
    app.playout.duration = 1000;
    app.sheet.cues[0].note.push('!');
    app.jobs.send.send(Event::ImportFinished(false)).unwrap();
    app.jobs
        .send
        .send(Event::Ready(first.id, media::probe(first.path), None))
        .unwrap();
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    assert!(app.jobs.busy == 0 && app.catalog.is_online(5));
    assert!(app.catalog.get(7).is_some_and(|s| s.offline));
    assert!(app.project.dirty && app.confirm_open());
    app.dialog = Dialog::None;
    app.input_action(8, crate::controls::Action::Remove);
    app.playout.duration = show.duration;
    app.sheet.cues[0].note.pop();
    app.refresh_project_state(true);
    assert!(
        !app.project.dirty,
        "reverting operator edits should recover the original baseline"
    );
    assert_eq!(
        app.catalog.source(5).path,
        Some(path.canonicalize().unwrap())
    );
    assert_eq!(app.sheet.cues[0].source, Some(5));
    assert!(app.hall.posters == [Some(5), Some(7)]);

    // Re-linking is a real edit, unlike completion of the original probe.
    app.jobs.send.send(Event::Relink(7, path.clone())).unwrap();
    drain(&ctx, &mut app);
    let relink = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    app.jobs.send.send(Event::ImportFinished(false)).unwrap();
    app.jobs
        .send
        .send(Event::Ready(relink.id, media::probe(relink.path), None))
        .unwrap();
    drain(&ctx, &mut app);
    assert!(app.catalog.is_online(7) && app.has_unsaved_edits());
}

#[test]
fn reordering_loaded_and_pending_slots_preserves_ids_and_ignores_duplicate_results() {
    let tmp = tempfile::tempdir().unwrap();
    let path = poster(tmp.path());
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let mut show = app.snapshot();
    show.entries = vec![
        Entry::File(path.clone()),
        Entry::Title("B".into()),
        Entry::Builtin(4),
        Entry::Title("C".into()),
        Entry::File(path),
    ];
    show.cues = vec![CueEntry {
        source: Some(0),
        ..Default::default()
    }];
    show.hall.posters = [Some(0), Some(4)];
    let (tx, rx) = unbounded();
    app.jobs.worker = tx;
    open(&mut app, &ctx, show, "Reorder");
    drain(&ctx, &mut app);
    let early = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let late = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!((early.id, late.id), (5, 8));
    app.reorder(8, 5);
    app.reorder(7, 6);
    app.reorder(4, 8);
    assert_eq!(app.catalog.order(), [4, 8, 5, 7, 6]);
    assert_eq!(app.snapshot().cues[0].source, Some(2));
    for job in [late, early] {
        app.jobs.send.send(Event::ImportFinished(false)).unwrap();
        app.jobs
            .send
            .send(Event::Ready(job.id, media::probe(job.path), None))
            .unwrap();
    }
    app.jobs
        .send
        .send(Event::Ready(5, Err("duplicate".into()), None))
        .unwrap();
    drain(&ctx, &mut app);
    assert_eq!(
        app.catalog.order(),
        app.catalog
            .loaded()
            .iter()
            .map(|s| s.id)
            .collect::<Vec<_>>()
    );
    assert_eq!(app.snapshot().cues[0].source, Some(2));
    assert_eq!(app.snapshot().hall.posters, [Some(2), Some(1)]);
    assert!(app.has_unsaved_edits() && app.catalog.is_online(5) && app.errors.is_empty());
    assert_eq!(app.jobs.busy, 0);
}

#[test]
fn large_sheet_comparison_tracks_serialized_fields_without_runtime_only_changes() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    for id in 5..=36 {
        app.add_title(format!("Source {id}"));
    }
    for i in 0..1001 {
        app.sheet.push(Cue {
            source: Some(5 + i % 32),
            note: format!("Item {i}"),
            ..Default::default()
        });
    }
    app.set_project_baseline();
    app.sheet.arm(901);
    app.cue(8);
    app.controls.focus = Some(9);
    assert!(!app.has_unsaved_edits());
    app.sheet.cues[999].page = 2;
    assert!(app.has_unsaved_edits());
    app.sheet.cues[999].page = 0;
    app.controls.gain.insert(5, 0.1);
    assert!(app.has_unsaved_edits());
    app.controls.gain.remove(&5);
    app.reorder(5, 10);
    assert!(app.has_unsaved_edits());
    app.reorder(5, 6);
    assert!(!app.has_unsaved_edits());
    app.hall.posters = [Some(33), None];
    assert!(app.has_unsaved_edits());
    app.hall.posters = [None; 2];
    app.workspace = Default::default();
    assert!(!app.has_unsaved_edits());
}

#[test]
fn rejected_remove_keeps_cold_resources_then_allowed_remove_releases_them() {
    let ctx = Context::default();
    let mut app = Console::new_with_audio(&ctx, Some(crate::audio::Audio::disconnected()));
    app.add_title("A".into());
    app.add_title("B".into());
    app.cue(5);
    // Synthetic held first frame and HTML decision. No external browser,
    // audio device or presentation host is invoked.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("local.html");
    std::fs::write(&file, "<p>local</p>").unwrap();
    app.catalog.get_mut(5).unwrap().path = Some(file);
    app.remember_html(5, Some(ctx.clone()));
    app.playout.standby_zero = Some(crate::Deck::cue(app.catalog.source(5), 0., false, false));
    app.controls.loading_layer[0] = Some((5, std::time::Instant::now()));
    app.controls.loading_layer[1] = Some((6, std::time::Instant::now()));
    app.controls.solo = Some(5);
    app.input_action(5, crate::controls::Action::Remove);
    assert!(app.catalog.html_choices.contains_key(&5));
    assert_eq!(app.playout.standby_zero.as_ref().unwrap().id, 5);
    assert!(app.controls.loading_layer[0].is_some());
    app.controls.solo = None;
    app.input_action(5, crate::controls::Action::Remove);
    assert!(app.catalog.get(5).is_none());
    assert!(!app.catalog.html_choices.contains_key(&5));
    assert!(app.playout.standby_zero.is_none());
    assert_eq!(app.playout.bus.preview, 0);
    assert_eq!(app.playout.decks[0].id, 0);
    assert!(app.controls.loading_layer[0].is_none());
    assert_eq!(app.controls.loading_layer[1].unwrap().0, 6);
    assert!(app.catalog.is_online(6));
}
