//! Drive the same update as the shipped console. These tests use an in-memory
//! timed deck so they cover Tick::End without external media or live audio.
use super::*;
use crate::{
    Dialog, Fx, TakeResult,
    cue::{Cue, End, Trigger},
};

fn cue_sheet(app: &mut Console, end: End) {
    app.library.sheet_view = true;
    app.sheet.push(Cue {
        source: Some(5),
        end,
        ..Default::default()
    });
    for source in [6, 7] {
        app.sheet.push(Cue {
            source: Some(source),
            trigger: Trigger::FollowPrevious,
            ..Default::default()
        });
    }
    app.prepare_row();
}

fn playing(ctx: &Context, end: End) -> Console {
    let mut app = Console::new(ctx);
    for title in ["Playing", "Follow", "Previous"] {
        app.add_title(title.into());
    }
    app.catalog.loaded_mut()[0].kind = Kind::Clip;
    app.catalog.loaded_mut()[0].length = 1.;
    app.cue(7);
    assert_eq!(app.take(Fx::Cut), TakeResult::Executed);
    app.playout.last_take = None;
    cue_sheet(&mut app, end);
    app.cue_go();
    app.playout.last_take = None;
    assert_eq!(app.playout.bus.program, 5);
    assert!(app.playout.decks[1].playing);
    app.playout.decks[1].pos = 1.;
    app
}

fn end_blocked(ctx: &Context, end: End) -> Console {
    let mut app = playing(ctx, end);
    app.dialog = Dialog::Help;
    frame(ctx, &mut app, vec![]);
    assert_eq!(app.playout.bus.program, 5);
    assert!(!app.playout.decks[1].playing && app.sheet.running());
    app
}

#[test]
fn finish_row_retries_after_a_dialog_closes() {
    let ctx = Context::default();
    for end in [End::Stop, End::Return, End::HoldLast] {
        let mut app = end_blocked(&ctx, end);
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![]);
        }
        assert_eq!(app.playout.bus.program, 5);
        assert_eq!(app.playout.decks[1].pos, 1.);
        app.dialog = Dialog::None;
        for _ in 0..4 {
            frame(&ctx, &mut app, vec![]);
            app.playout.last_take = None;
        }
        match end {
            End::HoldLast => {
                assert_eq!((app.playout.bus.program, app.playout.bus.preview), (6, 7));
                assert_eq!(app.sheet.live, Some(1));
                assert_eq!(app.sheet.armed, 2);
            }
            End::Return => {
                assert_eq!(app.playout.bus.program, 7);
                assert!(!app.sheet.running());
            }
            End::Stop => {
                assert_eq!(app.playout.bus.program, 5);
                assert_eq!(app.playout.decks[1].pos, 0.);
                assert!(!app.sheet.running());
            }
            End::Loop => unreachable!(),
        }
    }
}

#[test]
fn follow_runs_once_after_the_last_transient_hold() {
    let ctx = Context::default();
    let mut app = playing(&ctx, End::HoldLast);
    app.playout.bus.freeze();
    frame(&ctx, &mut app, vec![]);
    assert!(!app.playout.decks[1].playing && app.sheet.running());
    assert_eq!(app.playout.bus.program, 5);
    app.dialog = Dialog::Help;
    app.playout.bus.freeze();
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.playout.bus.program, 5);
    app.dialog = Dialog::None;
    for _ in 0..4 {
        frame(&ctx, &mut app, vec![]);
        app.playout.last_take = None;
    }
    assert_eq!((app.playout.bus.program, app.playout.bus.preview), (6, 7));
    assert_eq!(app.sheet.live, Some(1));
}

#[test]
fn manual_cut_back_to_the_same_source_cannot_resurrect_a_follow() {
    let ctx = Context::default();
    let mut app = end_blocked(&ctx, End::HoldLast);
    app.dialog = Dialog::None;
    app.cue(7);
    assert_eq!(app.take(Fx::Cut), TakeResult::Executed);
    assert!(!app.sheet.running());
    app.playout.last_take = None;
    app.cue(5);
    assert_eq!(app.take(Fx::Cut), TakeResult::Executed);
    app.playout.last_take = None;
    app.cue(6);
    app.playout.decks[1].pos = 1.;
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    assert_eq!((app.playout.bus.program, app.playout.bus.preview), (5, 6));
    assert!(app.sheet.live.is_none() && !app.sheet.running());
}

#[test]
fn retrying_a_failed_deck_does_not_finish_the_old_run() {
    let ctx = Context::default();
    let mut app = playing(&ctx, End::HoldLast);
    app.playout.decks[1].playing = false;
    app.playout.decks[1].error = true;
    frame(&ctx, &mut app, vec![]);
    assert!(!app.sheet.running());
    app.seek(1, 0., true);
    app.playout.decks[1].pos = 1.;
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.playout.bus.program, 5);
}

#[test]
fn panic_wins_on_the_end_frame_and_on_modal_release() {
    for after_end in [true, false] {
        let ctx = Context::default();
        let mut app = if after_end {
            end_blocked(&ctx, End::HoldLast)
        } else {
            playing(&ctx, End::HoldLast)
        };
        app.dialog = Dialog::None;
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::F12,
                physical_key: Some(egui::Key::F12),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(app.playout.bus.locked() && !app.sheet.running());
        assert_eq!(app.playout.bus.program, 5);
        app.playout.bus.restore();
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![]);
        }
        assert_eq!(app.playout.bus.program, 5);
    }
}

#[test]
fn new_and_open_cancel_pending_actions() {
    let ctx = Context::default();
    for replace in [true, false] {
        let mut app = end_blocked(&ctx, End::HoldLast);
        app.dialog = Dialog::None;
        if replace {
            let show = app.snapshot();
            // The timed deck was a synthetic title, so restore as a title.
            open(&mut app, &ctx, show, "Reopened");
        } else {
            app.new_show(&ctx);
        }
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![]);
        }
        assert!(!app.sheet.running() && app.sheet.live.is_none());
        assert_eq!(app.playout.bus.program, 0);
    }
}

#[test]
fn stale_targets_and_changed_preview_never_get_an_automatic_take() {
    let ctx = Context::default();
    for change in 0..14 {
        let mut app = end_blocked(&ctx, End::HoldLast);
        app.dialog = Dialog::None;
        match change {
            0 => app.sheet.arm(2),
            1 => app.sheet.cues[1].trigger = Trigger::Manual,
            2 => app.sheet.cues[1].page = 2,
            3 => app.cue(7),
            4 => {
                app.catalog.get_mut(6).unwrap().offline = true;
            }
            5 => app.playout.decks[0].auto_failed = true,
            6 => app.library.sheet_view = false,
            7 => app.seek(1, 0., false),
            8 => app.dialog = Dialog::Html(6),
            9 => {
                let copy = app.sheet.cues[1].clone();
                app.sheet.remove(1);
                app.sheet.insert(1, copy);
                app.sheet.arm(1);
            }
            10 => app.playout.decks[0].page = 1,
            11 => app.playout.decks[0].step = 1,
            12 => app.playout.decks[0].target_page = Some((2, 0)),
            13 => {
                app.dialog = Dialog::Help;
                app.controls.queued = Some((6, Fx::Cut, Instant::now()));
            }
            _ => unreachable!(),
        }
        if matches!(change, 8 | 13) {
            frame(&ctx, &mut app, vec![]);
            app.dialog = Dialog::None;
        }
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![]);
        }
        assert_eq!(
            app.playout.bus.program, 5,
            "unexpected take after change {change}"
        );
        assert!(
            !app.sheet.running(),
            "run not cleared after change {change}"
        );
    }
}

#[test]
fn replacing_the_sheet_drops_its_pending_follow_even_with_identical_rows() {
    let ctx = Context::default();
    let mut app = end_blocked(&ctx, End::HoldLast);
    let cues = app.sheet.cues.clone();
    let armed = app.sheet.armed;
    let live = app.sheet.live;
    app.sheet = crate::cue::Sheet::default();
    for row in cues {
        app.sheet.push(row);
    }
    app.sheet.arm(armed);
    app.sheet.live = live;
    assert!(!app.sheet.running());
    app.dialog = Dialog::None;
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    assert_eq!(app.playout.bus.program, 5);
}

#[test]
fn return_never_overrides_an_edited_preview() {
    let ctx = Context::default();
    let mut app = end_blocked(&ctx, End::Return);
    app.playout.decks[0].page += 1;
    app.dialog = Dialog::None;
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    assert_eq!((app.playout.bus.program, app.playout.bus.preview), (5, 7));
    assert!(!app.sheet.running());
}

#[test]
#[ignore = "requires a short local VRUST_FIXTURE clip with FFmpeg"]
fn actual_clip_end_with_and_without_dialog() {
    fn wait(ctx: &Context, app: &mut Console, until: impl Fn(&Console) -> bool) {
        let start = Instant::now();
        while !until(app) {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "timeout: {:?}",
                app.errors
            );
            frame(ctx, app, vec![]);
            thread::sleep(Duration::from_millis(4));
        }
    }

    let path = PathBuf::from(std::env::var_os("VRUST_FIXTURE").expect("set VRUST_FIXTURE"));
    for held in [false, true] {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        assert!(!app.audience.active() && app.studio.session.is_none());
        app.enqueue(vec![path.clone()]);
        wait(&ctx, &mut app, |a| a.jobs.busy == 0);
        assert!(app.catalog.is_online(5) && app.catalog.source(5).kind == Kind::Clip);
        app.catalog.loaded_mut()[0].audio = false;
        app.playout.bus.mute();
        app.add_title("Follow".into());
        app.add_title("Next".into());
        cue_sheet(&mut app, End::HoldLast);
        wait(&ctx, &mut app, |a| a.ready());
        app.cue_go();
        assert_eq!((app.playout.bus.program, app.playout.bus.preview), (5, 6));
        assert!(app.playout.decks[1].playing);
        if held {
            app.dialog = Dialog::Help;
        }
        wait(&ctx, &mut app, |a| !a.playout.decks[1].playing);
        assert!(!app.playout.decks[1].error);
        if held {
            assert!(app.dialog == Dialog::Help);
            assert_eq!(app.playout.bus.program, 5);
            app.dialog = Dialog::None;
        }
        wait(&ctx, &mut app, |a| a.playout.bus.program == 6);
        for _ in 0..10 {
            frame(&ctx, &mut app, vec![]);
        }
        assert_eq!((app.playout.bus.program, app.playout.bus.preview), (6, 7));
        assert_eq!(app.sheet.live, Some(1));
        assert!(!app.audience.active() && app.studio.session.is_none());
    }
}
