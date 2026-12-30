//! Native egui host. A shared device owns all image resources. Only operator
//! windows go through normal window activation. The stage starts hidden and
//! never becomes visible outside stage_window::present. Recording is headless.
use crate::{Console, engine::Connection};
use eframe::{App, egui::*};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use stage_gpu::{Device, Renderer, Surface};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

type Failure = Box<dyn std::error::Error + Send + Sync>;
#[derive(Default, Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct RenderStats {
    pub adapter: String,
    pub stage_draws: u64,
    pub stage_geometry_reuses: u64,
    /// Only measured in --benchmark. Successful D3D submissions relative to
    /// TAKE, not refresh timestamps from the physical audience display.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stage_elapsed_us: Vec<u64>,
    pub reused: u64,
    pub readbacks: u64,
    pub console_draws: u64,
    pub console_geometry_reuses: u64,
    pub console_meshes: u64,
    pub console_batches: u64,
    pub minimized_passes: u64,
    pub multimedia_scheduling: bool,
    pub gpu_frames: u64,
    pub canvas: [u32; 2],
    pub draw_ms: f32,
    pub console_ms: f32,
    pub readback_ms: f32,
    pub fps: f32,
    #[serde(skip)]
    fps_frames: u32,
    #[serde(skip)]
    fps_since: Option<Instant>,
}
fn ema(old: f32, sample: f32) -> f32 {
    if old > 0. {
        old * 0.85 + sample * 0.15
    } else {
        sample
    }
}
impl RenderStats {
    pub fn reset(&mut self) {
        *self = Self {
            adapter: std::mem::take(&mut self.adapter),
            ..Default::default()
        };
    }
}
type Result<T> = std::result::Result<T, Failure>;
const ROOT: ViewportId = ViewportId::ROOT;
fn stage() -> ViewportId {
    ViewportId::from_hash_of("program")
}
fn record() -> ViewportId {
    ViewportId::from_hash_of("record-only")
}

struct Native {
    window: Arc<Window>,
    input: egui_winit::State,
    close: bool,
    refresh: bool,
}
impl Native {
    fn new(
        ctx: &Context,
        event_loop: &ActiveEventLoop,
        id: ViewportId,
        builder: ViewportBuilder,
    ) -> Result<Self> {
        let window = Arc::new(egui_winit::create_window(
            ctx,
            event_loop,
            &builder.with_visible(false),
        )?);
        let input = egui_winit::State::new(
            ctx.clone(),
            id,
            event_loop,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(16384),
        );
        Ok(Self {
            window,
            input,
            close: false,
            refresh: true,
        })
    }
    fn size(&self) -> [u32; 2] {
        let s = self.window.inner_size();
        [s.width.max(1), s.height.max(1)]
    }
    fn take(&mut self, ctx: &Context) -> RawInput {
        let mut input = self.input.take_egui_input(&self.window);
        let info = input.viewports.entry(input.viewport_id).or_default();
        egui_winit::update_viewport_info(info, ctx, &self.window, false);
        if std::mem::take(&mut self.close) {
            info.events.push(ViewportEvent::Close)
        }
        // egui normally subtracts one vsync from timers. This renderer uses
        // event deadlines and flip-discard without waiting for another vsync.
        input.predicted_dt = 0.001;
        input.max_texture_side = Some(16384);
        input
    }
}

struct Target {
    surface: Surface,
    native: Option<Native>,
    pending: Option<(Instant, Arc<stage_gpu::Readback>)>,
    pool: Vec<Arc<stage_gpu::Readback>>,
    shown: bool,
}
impl Target {
    fn new(
        ctx: &Context,
        event_loop: &ActiveEventLoop,
        gpu: &Device,
        id: ViewportId,
        builder: ViewportBuilder,
    ) -> Result<Self> {
        let (surface, native) = if id == record() {
            (Surface::offscreen(gpu, record_size())?, None)
        } else {
            let native = Native::new(ctx, event_loop, id, builder)?;
            (
                Surface::window(gpu, native.window.clone(), native.size())?,
                Some(native),
            )
        };
        Ok(Self {
            surface,
            native,
            pending: None,
            pool: Vec::new(),
            shown: false,
        })
    }
}
fn record_size() -> [u32; 2] {
    #[cfg(feature = "smoke")]
    if std::env::var_os("VRUST_4K_CHECK").is_some() {
        return [3840, 2160];
    }
    [1920, 1080]
}

// Child viewports run synchronously inside ctx.run. Defer the actual paint
// until the texture delta for the whole pass is available.
#[derive(Default)]
struct Children {
    inputs: HashMap<ViewportId, RawInput>,
    outputs: Vec<(ViewportId, ViewportBuilder, FullOutput)>,
}
impl Children {
    fn render(&mut self, ctx: &Context, mut view: ImmediateViewport<'_>) {
        let id = view.ids.this;
        let mut input = self.inputs.remove(&id).unwrap_or_else(|| {
            let size = if id == record() {
                let [w, h] = record_size();
                vec2(w as f32, h as f32) / ctx.pixels_per_point()
            } else {
                view.builder.inner_size.unwrap_or(vec2(640., 360.))
            };
            let mut input = RawInput {
                viewport_id: id,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                predicted_dt: 0.001,
                focused: false,
                ..Default::default()
            };
            input
                .viewports
                .entry(id)
                .or_default()
                .native_pixels_per_point = Some(ctx.pixels_per_point() / ctx.zoom_factor());
            input
        });
        // The whole console shares one font atlas. egui 0.31 otherwise
        // re-uploads it on *every* pass with mixed-DPI windows. Express the
        // physical child surface in root points without resizing any pixels.
        common_scale(&mut input, ctx.pixels_per_point() / ctx.zoom_factor());
        let output = ctx.run(input, |ctx| (view.viewport_ui_cb)(ctx));
        self.outputs.push((id, view.builder, output));
    }
}

fn common_scale(input: &mut RawInput, scale: f32) {
    input.max_texture_side = Some(16384);
    let info = input.viewports.entry(input.viewport_id).or_default();
    let ratio = info.native_pixels_per_point.replace(scale).unwrap_or(scale) / scale;
    if ratio == 1. {
        return;
    }
    if let Some(rect) = &mut input.screen_rect {
        *rect = Rect::from_min_size(Pos2::ZERO, rect.size() * ratio);
    }
    for event in &mut input.events {
        match event {
            Event::PointerMoved(pos) | Event::PointerButton { pos, .. } => {
                *pos = Pos2::ZERO + (*pos - Pos2::ZERO) * ratio
            }
            _ => {}
        }
    }
}

struct Desktop {
    ctx: Context,
    link: Connection,
    gpu: Device,
    renderer: Renderer,
    app: Console,
    playback: Option<stage_gpu::PlaybackTask>,
    builder: ViewportBuilder,
    targets: HashMap<ViewportId, Target>,
    children: Rc<RefCell<Children>>,
    next: Instant,
    failure: Option<Failure>,
}
impl Desktop {
    fn paint(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let now = Instant::now();
        let mut input = {
            let mut children = self.children.borrow_mut();
            children.inputs.clear();
            for (&id, target) in &mut self.targets {
                if let Some(n) = &mut target.native {
                    children.inputs.insert(id, n.take(&self.ctx));
                }
            }
            children.inputs.remove(&ROOT).unwrap()
        };
        self.app.raw_input_hook(&self.ctx, &mut input);
        let mut root = self.ctx.run(input, |ctx| self.app.update_console(ctx));
        // Only schedule time-sensitive work. Give up the association
        // immediately on returning to an idle operator console.
        if self.app.decks.iter().any(|d| d.playing || d.live)
            || self.app.studio.session.is_some()
            || self.app.transition.is_some()
        {
            let task = self
                .playback
                .get_or_insert_with(stage_gpu::PlaybackTask::enter);
            self.app.studio.render.multimedia_scheduling = task.active();
        } else {
            self.playback = None;
            self.app.studio.render.multimedia_scheduling = false;
        }
        let commands = &root.viewport_output[&ROOT].commands;
        if commands
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::Close))
        {
            stage_window::hide();
            event_loop.exit();
            return Ok(());
        }
        let shot = commands.iter().find_map(|cmd| match cmd {
            ViewportCommand::Screenshot(data) => Some(data.clone()),
            _ => None,
        });
        let delay = root
            .viewport_output
            .values()
            .map(|v| v.repaint_delay)
            .min()
            .unwrap_or(Duration::MAX);
        self.next = now + delay.clamp(Duration::from_millis(4), Duration::from_secs(1));
        let mut views = std::mem::take(&mut self.children.borrow_mut().outputs);
        views.push((ROOT, self.builder.clone(), std::mem::take(&mut root)));
        let videos = self.link.drain();
        self.app.studio.render.gpu_frames += videos.len() as u64;
        let mut release = Vec::new();
        for (_, _, out) in &mut views {
            for (id, delta) in out.textures_delta.set.drain(..) {
                if !videos.contains_key(&id) {
                    self.renderer.upload(id, &delta)?
                }
            }
            release.append(&mut out.textures_delta.free);
        }
        for (id, frame) in videos {
            self.renderer.bind_video(id, frame)?
        }
        self.targets
            .retain(|id, _| views.iter().any(|(v, _, _)| v == id));
        // Multipass layouts may emit an earlier child pass. Upload its deltas
        // above, but present only the final state for each child.
        let mut final_pass = HashMap::new();
        for (i, (id, _, _)) in views.iter().enumerate() {
            final_pass.insert(*id, i);
        }

        for (i, (id, builder, out)) in views.into_iter().enumerate() {
            if final_pass[&id] != i || (id == stage() && !self.app.output) {
                continue;
            }
            let shot = if id == ROOT { shot.clone() } else { None };
            if let Err(err) = self.paint_view(event_loop, id, builder, out, shot) {
                if id == ROOT {
                    return Err(err);
                }
                if id == stage() || id == record() {
                    self.app.close_output()
                } else {
                    self.app.controls.solo = None
                }
                self.targets.remove(&id);
                self.app.note = format!(
                    "{} · {err}",
                    crate::text::tr("画面绘制失败", "Render failed")
                );
                self.app.errors.push(self.app.note.clone());
                self.next = Instant::now();
            }
        }
        for id in release {
            self.renderer.free(id)
        }
        Ok(())
    }

    fn paint_view(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: ViewportId,
        builder: ViewportBuilder,
        out: FullOutput,
        shot: Option<UserData>,
    ) -> Result<()> {
        let is_program = id == stage() || id == record();
        if let std::collections::hash_map::Entry::Vacant(e) = self.targets.entry(id) {
            e.insert(Target::new(
                &self.ctx,
                event_loop,
                &self.gpu,
                id,
                builder.clone(),
            )?);
            self.next = Instant::now();
        }
        let t = self.targets.get_mut(&id).unwrap();
        let mut force = shot.is_some();
        let size = if let Some(n) = &mut t.native {
            n.input
                .handle_platform_output(&n.window, out.platform_output);
            force |= std::mem::take(&mut n.refresh);
            if id == ROOT && n.window.is_minimized() == Some(true) && shot.is_none() {
                self.app.studio.render.minimized_passes += 1;
                return Ok(());
            }
            n.size()
        } else {
            record_size()
        };
        t.surface.resize(size)?;
        let capture_active = is_program
            && self
                .app
                .studio
                .session
                .as_ref()
                .is_some_and(|s| s.accepts_capture(size.map(|n| n as usize)));
        force |= capture_active
            && self
                .app
                .studio
                .session
                .as_ref()
                .is_some_and(|s| s.awaits_first_picture());
        let tx = if is_program {
            self.app.capture_sender(size.map(|n| n as usize))
        } else {
            None
        };
        if !capture_active {
            t.pending = None;
            t.pool.clear();
        }
        let started = Instant::now();
        let jobs = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let meshes = jobs.len();
        let changed = self
            .renderer
            .draw(&mut t.surface, out.pixels_per_point, jobs, force)?;
        let draw_ms = started.elapsed().as_secs_f32() * 1000.;
        let stats = &mut self.app.studio.render;
        if is_program {
            stats.canvas = size;
            stats.stage_draws += u64::from(changed);
            stats.stage_geometry_reuses += u64::from(changed && t.surface.reused_geometry());
            stats.reused += u64::from(!changed);
            stats.draw_ms = ema(stats.draw_ms, draw_ms);
            if changed {
                stats.fps_frames += 1;
                let now = Instant::now();
                if let Some(run) = &self.app.bench_run
                    && let crate::benchmark::BenchPhase::Running { started } = run.phase
                    && stats.stage_elapsed_us.len() < 16_384
                {
                    stats
                        .stage_elapsed_us
                        .push(now.duration_since(started).as_micros() as u64);
                }
                match stats.fps_since {
                    Some(t0) if now.duration_since(t0).as_secs_f32() >= 1. => {
                        stats.fps = stats.fps_frames as f32 / now.duration_since(t0).as_secs_f32();
                        stats.fps_frames = 0;
                        stats.fps_since = Some(now);
                    }
                    None => stats.fps_since = Some(now),
                    _ => {}
                }
            }
        } else if id == ROOT && changed {
            stats.console_draws += 1;
            stats.console_geometry_reuses += u64::from(t.surface.reused_geometry());
            stats.console_meshes += meshes as u64;
            stats.console_batches += self.renderer.batch_count() as u64;
            stats.console_ms = ema(stats.console_ms, draw_ms);
        }
        // Issue a GPU copy before Present. Reuse only a slot exclusively
        // owned by this viewport. The encoder keeps the last picture for
        // static scenes. If it stalls, replace only the undelivered frame.
        if capture_active && changed {
            let started = Instant::now();
            t.pending = None;
            let spare = t
                .pool
                .iter()
                .position(|v| Arc::strong_count(v) == 1)
                .and_then(|i| Arc::try_unwrap(t.pool.swap_remove(i)).ok());
            let frame = Arc::new(t.surface.enqueue_readback(spare)?);
            if t.pool.len() < 3 {
                t.pool.push(frame.clone());
            }
            t.pending = Some((started, frame));
            let stats = &mut self.app.studio.render;
            stats.readback_ms = ema(stats.readback_ms, started.elapsed().as_secs_f32() * 1000.);
            stats.readbacks += 1;
        }
        if let Some(tx) = tx
            && let Some((at, frame)) = &t.pending
            && tx
                .try_send((*at, crate::encoder::Capture::Gpu(frame.clone())))
                .is_ok()
        {
            t.pending = None;
        }
        if let Some(user_data) = shot {
            let image = Arc::new(t.surface.read()?);
            t.native
                .as_mut()
                .unwrap()
                .input
                .egui_input_mut()
                .events
                .push(Event::Screenshot {
                    viewport_id: id,
                    user_data,
                    image,
                });
            self.next = Instant::now();
        }
        if changed {
            t.surface.present()?
        }
        if id == stage() {
            let screen = self.app.output_target.ok_or("no external screen")?;
            let title = builder.title.as_deref().ok_or("missing output title")?;
            if !stage_window::present(title, self.app.control_hwnd, screen, self.app.full) {
                return Err(crate::text::out_missing(self.app.prefs.lang).into());
            }
        } else if !t.shown
            && let Some(n) = &t.native
        {
            n.window.set_visible(true);
            t.shown = true;
        }
        Ok(())
    }
    fn fail(&mut self, event_loop: &ActiveEventLoop, e: Failure) {
        self.app.close_output();
        self.app.emergency();
        self.failure = Some(e);
        event_loop.exit();
    }
}

impl ApplicationHandler<Instant> for Desktop {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.targets.contains_key(&ROOT) {
            return;
        }
        match Target::new(&self.ctx, el, &self.gpu, ROOT, self.builder.clone()) {
            Ok(root) => {
                let n = root.native.as_ref().unwrap();
                if let Ok(RawWindowHandle::Win32(h)) = n.window.window_handle().map(|h| h.as_raw())
                {
                    self.app.control_hwnd = h.hwnd.get();
                }
                self.targets.insert(ROOT, root);
                self.next = Instant::now();
            }
            Err(err) => self.fail(el, err),
        }
    }
    fn user_event(&mut self, _: &ActiveEventLoop, when: Instant) {
        self.next = self.next.min(when);
    }
    fn window_event(&mut self, _: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(n) = self
            .targets
            .values_mut()
            .filter_map(|t| t.native.as_mut())
            .find(|n| n.window.id() == id)
        else {
            return;
        };
        if matches!(event, WindowEvent::CloseRequested) {
            n.close = true
        }
        let refresh = matches!(
            event,
            WindowEvent::RedrawRequested
                | WindowEvent::Resized(_)
                | WindowEvent::Occluded(false)
                | WindowEvent::ScaleFactorChanged { .. }
        );
        n.refresh |= refresh;
        let response = n.input.on_window_event(&n.window, &event);
        if response.repaint || refresh || n.close {
            self.next = Instant::now();
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if el.exiting() || !self.targets.contains_key(&ROOT) {
            return;
        }
        if self.next <= Instant::now()
            && let Err(e) = self.paint(el)
        {
            self.fail(el, e);
            return;
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next));
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        stage_window::hide();
    }
}

pub fn run(
    renderer: Renderer,
    builder: ViewportBuilder,
    create: impl FnOnce(&Context) -> Console,
) -> eframe::Result {
    let event_loop = EventLoop::<Instant>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let ctx = Context::default();
    let tid = std::thread::current().id();
    ctx.set_request_repaint_callback(move |r| {
        if std::thread::current().id() != tid
            && let Some(when) = Instant::now().checked_add(r.delay)
        {
            let _ = proxy.send_event(when);
        }
    });
    ctx.set_embed_viewports(false);
    let children = Rc::new(RefCell::new(Children::default()));
    let weak = Rc::downgrade(&children);
    Context::set_immediate_viewport_renderer(move |ctx, view| {
        weak.upgrade().unwrap().borrow_mut().render(ctx, view)
    });
    let gpu = renderer.device();
    let link = Connection::install(gpu.clone());
    let mut app = create(&ctx);
    app.studio.render.adapter = gpu.name().unwrap_or_else(|_| "DXGI".into());
    let mut host = Desktop {
        ctx,
        link,
        gpu,
        renderer,
        app,
        playback: None,
        builder,
        targets: HashMap::new(),
        children,
        next: Instant::now(),
        failure: None,
    };
    event_loop.run_app(&mut host)?;
    if let Some(err) = host.failure {
        return Err(eframe::Error::AppCreation(err));
    }
    Ok(())
}
