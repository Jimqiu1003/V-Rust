#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]
//! Windows-native V-Rust console.
mod art;
mod audio;
mod auxiliary;
mod benchmark;
mod cache;
mod catalog;
mod console;
mod controls;
mod cue;
mod deck;
mod desk_key;
mod desktop;
mod display;
mod embedded;
mod encoder;
mod engine;
mod glyph;
mod hardware;
mod html;
mod keys;
mod layout;
mod library;
mod media;
mod menus;
mod mixer;
mod motion;
mod pages;
mod planes;
mod playout;
mod project;
mod resume;
mod slides;
mod stage;
#[cfg(test)]
mod studio_gallery;
mod switcher;
mod text;
mod theme;
mod toolbar;
#[cfg(feature = "smoke")]
mod validation;
mod widgets;
use audio::Audio;
use deck::{Deck, Source, Tick};
use eframe::egui::*;
use media::Kind;
use playout::{TAKE_GUARD, TakeResult};
use project::Jobs;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use v_rust::Fx;

#[derive(Copy, Clone, PartialEq)]
enum Dialog {
    New,
    None,
    Settings,
    Input,
    Cue,
    Preflight,
    Office,
    OfficeCapture,
    Html(usize),
    Restore,
    Exit,
    Open,
    Title,
    Help,
    SlideHelp,
    Errors,
    Black,
    Mute,
}
struct Console {
    audience: desktop::Audience,
    office: slides::Office,
    library: library::View,
    playout: playout::Playout,
    mark: TextureHandle,
    workspace: layout::Workspace,
    zoomed: Option<usize>,
    project: project::ProjectState,
    studio: display::Studio,
    hall: stage::Layout,
    hall_draft: Option<stage::Layout>,
    controls: controls::Controls,
    sheet: cue::Sheet,
    catalog: catalog::Catalog,
    audio: Audio,
    endpoints: audio::Endpoints,
    jobs: Jobs,
    note: String,
    errors: Vec<String>,
    dialog: Dialog,
    title: String,
    exit: bool,
    started: Instant,
    smoke: bool,
    #[cfg_attr(not(feature = "smoke"), allow(dead_code))]
    shot: bool,
    /// Running countdown: start instant and total seconds.
    countdown: Option<(Instant, f64)>,
    /// User key bindings.
    keys: keys::Keys,
    /// Action waiting for its new chord.
    capturing: Option<keys::Action>,
    /// Saved interface preferences.
    prefs: text::Prefs,
    bench_run: Option<benchmark::BenchRun>,
}
impl Console {
    fn new(ctx: &Context) -> Self {
        Self::new_with_audio(ctx, None)
    }

    fn new_with_audio(ctx: &Context, audio: Option<Audio>) -> Self {
        widgets::style(ctx);
        let prefs = text::Prefs::load();
        let catalog = catalog::Catalog::new(ctx, prefs.lang);
        let playout = playout::Playout::new(catalog.black());
        let keys = keys::Keys::load();
        prefs.decode.apply();
        media::set_low_end(prefs.low_end);
        let prefs_lang = prefs.lang;
        text::set_current(prefs_lang);
        let mark = widgets::icon();
        let mut app = Self {
            audience: Default::default(),
            office: Default::default(),
            library: Default::default(),
            playout,
            mark: ctx.load_texture(
                "V-Rust",
                ColorImage::from_rgba_unmultiplied(
                    [mark.width as usize, mark.height as usize],
                    &mark.rgba,
                ),
                TextureOptions::LINEAR,
            ),
            workspace: Default::default(),
            zoomed: None,
            project: project::ProjectState::new(prefs_lang),
            studio: Default::default(),
            hall: Default::default(),
            hall_draft: None,
            controls: Default::default(),
            sheet: cue::Sheet::default(),
            catalog,
            audio: audio.unwrap_or_else(|| Audio::new(prefs.master_device.as_deref())),
            endpoints: Default::default(),
            jobs: Jobs::new(ctx),
            note: text::status_ready(prefs_lang).to_owned(),
            errors: Vec::new(),
            dialog: Dialog::None,
            title: String::new(),
            exit: false,
            started: Instant::now(),
            smoke: false,
            shot: false,
            countdown: None,
            keys,
            capturing: None,
            prefs,
            bench_run: None,
        };
        app.set_project_baseline();
        app.check_recovery(ctx);
        // Displays are enumerated once at startup so a freshly attached screen
        // shows up without hunting for the refresh button.
        app.jobs.run(ctx, || {
            Some(crate::project::Event::InitialScreens(
                crate::display::scan_screens(),
            ))
        });
        if !app.keys.conflicts().is_empty() {
            app.note = crate::text::mn_key_clash(prefs_lang).into();
        }
        app
    }
    fn set_language(&mut self, lang: text::Lang) {
        let old = self.prefs.lang;
        self.prefs.lang = lang;
        text::set_current(lang);
        self.catalog.localize(old, lang);
    }

    /// Remaining countdown text, or `None` when no countdown is running.
    pub(crate) fn countdown_text(&self) -> Option<String> {
        let (start, total) = self.countdown?;
        let left = (total - start.elapsed().as_secs_f64()).max(0.);
        let (m, s) = ((left / 60.) as u32, (left % 60.) as u32);
        Some(if left <= 0. {
            crate::text::mn_countdown_done(self.prefs.lang).to_owned()
        } else {
            crate::text::mn_countdown(self.prefs.lang, m, s)
        })
    }
    fn emergency(&mut self) {
        self.project.cancel_open();
        self.sheet.cancel_run();
        self.controls.queued = None;
        self.controls.loading_layer.fill(None);
        self.controls.inspector = None;
        self.playout.emergency();
        self.capturing = None;
        self.office.stop();
        self.dialog = Dialog::None;
        self.audio.update([true, true], true);
    }
    fn tick(&mut self, ctx: &Context) {
        // Loop can be switched on after a deck has already started. Restart
        // that deck once so FFmpeg repeats internally, instead of paying a
        // decoder start at every pass.
        for i in 0..3 {
            let id = self.playout.decks[i].id;
            let (repeat, looped, streaming) = (
                self.playout.decks[i].repeat,
                self.playout.decks[i].looped,
                self.playout.decks[i].streaming(),
            );
            if repeat != looped && streaming && self.catalog.source(id).length > 0. {
                let (pos, play) = (self.playout.decks[i].pos, self.playout.decks[i].playing);
                self.seek(i, pos, play);
            }
        }
        self.apply_page_request(ctx);

        if let Some(head) = &mut self.playout.standby_zero
            && !head.ready()
            && !head.error
        {
            head.tick(ctx, 0.);
        }
        if let Some(at) = self.playout.last_take {
            if at.elapsed() >= crate::TAKE_GUARD {
                self.playout.last_take = None;
            } else {
                ctx.request_repaint_after(TAKE_GUARD.saturating_sub(at.elapsed()));
            }
        }
        if let Some(t) = &self.playout.transition {
            if t.start.elapsed().as_millis() >= t.ms as u128 {
                self.playout.transition = None;
            }
            ctx.request_repaint();
        }
        for i in 0..3 {
            let len = self.catalog.source(self.playout.decks[i].id).length;
            match self.playout.decks[i].tick(ctx, len) {
                Tick::Loop => {
                    // An internally looping deck already rewound itself; only
                    // a deck without -stream_loop needs a fresh decoder.
                    if !self.playout.decks[i].looped {
                        self.seek(i, 0., true);
                    }
                }
                Tick::End | Tick::Failed => {
                    if i > 0 {
                        self.audio.route(i - 1, None);
                    }
                    if i == 1 && !self.playout.decks[i].error {
                        self.sheet.queue_row_end();
                    }
                    if self.playout.decks[i].error {
                        self.note = crate::text::mn_decode_lost(self.prefs.lang).into();
                    }
                }
                _ => {}
            }
        }
        // A deck emits End once. The queued end action can outlive a modal or hold.
        self.finish_row();
        // A playhead-relative deadline avoids adding render time to each period.
        // egui subtracts the predicted presentation interval. Our D3D loop
        // uses absolute deadlines and a 1 ms prediction, so compensate here
        // rather than waking just before the next source frame is eligible.
        let mut ms = self.playout.decks[..2]
            .iter()
            .filter_map(Deck::deadline_ms)
            .min()
            .map(|ms| ms + u64::from(engine::active()))
            .unwrap_or(if self.playout.decks[2].playing {
                40
            } else {
                1000
            });
        if self.countdown.is_some() {
            ms = ms.min(100);
        }
        // Hold the first frame seen after FREEZE so the output stops moving
        // while playback and audio keep running underneath.
        if self.playout.bus.still() {
            if self.playout.still.is_none() {
                self.pin_program();
            }
        } else {
            self.playout.still = None;
        }
        // A live deck holds the screen, so leaving it must release the screen.
        if let Some(id) = self.office.source
            && id != self.playout.bus.preview
            && id != self.playout.bus.program
        {
            self.office.stop();
            self.note = crate::text::mn_deck_left(self.prefs.lang).into();
        }
        if let Some(host) = &mut self.office.session {
            if let Some(capture) = &mut host.capture {
                ms = ms.min(16);
                if let Some(image) = capture.next_frame()
                    && host.stopping.is_none()
                    && host.total > 0
                    && !self.playout.bus.locked()
                    && let Some(id) = self.office.source
                {
                    // Keep the texture pinned by a freeze or transition immutable.
                    let [pvw, pgm, _] = &mut self.playout.decks;
                    let mut matching = [pgm, pvw].into_iter().filter(|d| d.id == id);
                    if let Some(deck) = matching.next() {
                        if !deck.pinned
                            && let Some(t) = &mut deck.office_frame
                        {
                            t.set(image, eframe::egui::TextureOptions::LINEAR);
                        } else {
                            deck.office_frame = Some(media::texture(ctx, image));
                        }
                        deck.pinned = false;
                        if let Some(other) = matching.next() {
                            other.office_frame = deck.office_frame.clone();
                        }
                    }
                    ctx.request_repaint();
                }
            }
            if host.poll() {
                ctx.request_repaint();
            }
            ms = ms.min(100);
            if host.stopping.is_some_and(|t| t.elapsed().as_secs() >= 4) {
                self.office.alarm = true;
            }
            if host.ended {
                self.office.alarm = !host.confirmed;
                self.note = if let Some(w) = &host.warning {
                    format!("Office · {w}")
                } else if host.confirmed {
                    crate::text::mn_slides_stopped(self.prefs.lang).into()
                } else {
                    crate::text::mn_slides_ended(self.prefs.lang, &host.status)
                };
                if host.capture.is_some() {
                    self.playout.decks[0].office_frame = None;
                    if self.playout.decks[1].office_frame.is_some() {
                        self.note.push_str(text::tr(
                            " · 节目保持末帧，切换后释放",
                            " · Program holds last frame until TAKE",
                        ));
                    }
                }
                if let Some(id) = self.office.source
                    && host.total > 0
                    && host.page > 0
                {
                    let page = host.page - 1;
                    if self.playout.decks[1].id == id {
                        self.playout.decks[1].office_page = Some(page);
                    }
                    if self.playout.decks[0].id == id && self.resumes(id) {
                        self.playout.request_page(id, page);
                    }
                }
                self.office.session = None;
                self.office.source = None;
            }
        }
        self.autosave();
        ctx.request_repaint_after(Duration::from_millis(ms));
    }
}
impl eframe::App for Console {
    fn raw_input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        #[cfg(feature = "smoke")]
        if self.smoke && std::env::var_os("VRUST_LIGHT_CHECK").is_some() {
            input.system_theme = Some(Theme::Light);
        }
        if self.smoke
            && input.viewport_id == ViewportId::ROOT
            && let Some(rect) = input.screen_rect
            && let Ok(axis) = std::env::var("VRUST_CURSOR_CHECK")
        {
            let d = layout::Layout::new(rect.width(), rect.height(), self.workspace);
            let pos = if axis == "x" {
                pos2(d.preview.right(), d.preview.center().y)
            } else {
                pos2(d.pool.center().x, d.pool.top())
            };
            input.events.push(Event::PointerMoved(pos));
        }
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        self.audience.controller = match frame.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(win)) => win.hwnd.get(),
            _ => 0,
        };
        self.update_console(ctx);
    }
}
impl Console {
    fn update_console(&mut self, ctx: &Context) {
        self.update_with_emergency(ctx, false);
    }

    fn update_with_emergency(&mut self, ctx: &Context, from_child: bool) {
        // Latch before committing background jobs, acting on TAKE or drawing
        // the program. Immediate child viewports have independent input queues.
        let root_panic = from_child || self.emergency_requested(ctx);
        if root_panic {
            self.emergency();
        }
        let panic = self.solo_window(ctx) || root_panic;
        if ctx.input(|i| i.viewport().close_requested()) && !self.exit {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Dialog::Exit;
        }
        let available = ctx.screen_rect().size() * ctx.zoom_factor();
        let zoom = layout::workspace_zoom(available);
        if (ctx.zoom_factor() - zoom).abs() > 0.005 {
            ctx.set_zoom_factor(zoom);
        }
        let dropped = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        self.receive_files(ctx, dropped);
        let refresh = !self.jobs.recv.is_empty()
            || ctx.input(|i| {
                i.pointer.any_down()
                    || i.events.iter().any(|e| {
                        !matches!(
                            e,
                            eframe::egui::Event::PointerMoved(_)
                                | eframe::egui::Event::MouseMoved(_)
                        )
                    })
            });
        self.events(ctx);
        self.poll_endpoint(ctx);
        if !panic {
            self.ordinary_hotkeys(ctx);
        }
        self.poll_pages(ctx);
        self.tick(ctx);
        self.poll_controls(ctx);
        self.encode_tick(ctx);
        self.benchmark_tick(ctx);
        #[cfg(feature = "smoke")]
        self.validate(ctx);
        self.draw(ctx);
        self.refresh_project_state(refresh);
        self.sync_audio_mix();
        self.stage(ctx);
    }
}
fn initial_size() -> [f32; 2] {
    if let Ok(s) = std::env::var("VRUST_SIZE")
        && let Some((w, h)) = s.split_once('x')
        && let (Ok(w), Ok(h)) = (w.parse::<u16>(), h.parse::<u16>())
    {
        return [w.clamp(640, 3840) as f32, h.clamp(340, 2160) as f32];
    }
    if std::env::var_os("VRUST_SMALL").is_some() {
        [1024., 640.]
    } else {
        [1340., 810.]
    }
}

fn main() -> eframe::Result {
    let bench_cfg = match benchmark::BenchConfig::from_env() {
        Some(cfg) => match benchmark::prepare(&cfg) {
            Ok(()) => Some(cfg),
            Err(e) => {
                benchmark::write_error(&cfg, &e);
                return Ok(());
            }
        },
        None => None,
    };
    let bench_clip = bench_cfg
        .as_ref()
        .filter(|c| c.input.is_none())
        .map(|c| c.clip.clone());
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_maximized(
                std::env::var_os("VRUST_MAX_CHECK").is_some()
                    && std::env::args_os().any(|a| a == "--smoke"),
            )
            .with_inner_size(initial_size())
            .with_min_inner_size([640., 340.])
            .with_icon(widgets::icon()),
        ..Default::default()
    };
    let create = move |ctx: &Context| {
        let mut app = Console::new(ctx);
        let mut paths = Vec::new();
        for arg in std::env::args_os().skip(1) {
            if arg == "--benchmark" {
                continue;
            }
            if cfg!(feature = "smoke") && arg == "--smoke" {
                app.smoke = true;
                match std::env::var("VRUST_DIALOG_CHECK").as_deref() {
                    Ok("settings") => app.dialog = Dialog::Settings,
                    Ok("slides") => app.dialog = Dialog::SlideHelp,
                    Ok("keys") => app.dialog = Dialog::Help,
                    _ => {}
                }
                if std::env::var_os("VRUST_PLATES_CHECK").is_some() {
                    app.toggle_plates();
                }
            } else {
                paths.push(PathBuf::from(arg));
            }
        }
        app.receive_files(ctx, paths);
        if let Some(cfg) = bench_cfg {
            app.init_benchmark(ctx, cfg);
        }
        app
    };
    let title = concat!("V-Rust    ", env!("CARGO_PKG_VERSION"));
    let gpu = if std::env::var_os("VRUST_USE_GLOW").is_some() {
        None
    } else {
        stage_gpu::Renderer::new().ok()
    };
    let result = if let Some(renderer) = gpu {
        desktop::run(renderer, options.viewport.with_title(title), create)
    } else {
        // The native renderer already owns a D3D11 device. On the fallback
        // renderer only, warm the FFmpeg device probe during window startup.
        hardware::probe();
        eframe::run_native(
            title,
            options,
            Box::new(move |cc| Ok(Box::new(create(&cc.egui_ctx)))),
        )
    };
    if let Some(clip) = bench_clip {
        let _ = std::fs::remove_file(clip);
    }
    result
}
