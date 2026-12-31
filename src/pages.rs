//! Isolated document rendering, session-scoped cache and asynchronous navigation.
use crate::{
    Console,
    media::{self, Kind, Probe},
    widgets::*,
};
use eframe::egui::*;

use std::{
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
pub struct Pages {
    dir: tempfile::TempDir,
    pub count: usize,
    completion: std::sync::OnceLock<Result<(), String>>,
    pub steps: Steps,
    pub effects: Vec<Vec<crate::motion::Cue>>,
}

/// Animation steps per page and the rules for walking them.
///
/// Static exports have one step. Embedded decks include each click state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Steps(pub Vec<usize>);

impl Steps {
    /// Steps declared for `page`, never zero.
    pub fn of(&self, page: usize) -> usize {
        self.0.get(page).copied().unwrap_or(1).max(1)
    }
    /// Next step, crossing into the next page when this one is exhausted.
    pub fn next(&self, page: usize, step: usize, count: usize) -> Option<(usize, usize)> {
        if step + 1 < self.of(page) {
            return Some((page, step + 1));
        }
        (page + 1 < count).then_some((page + 1, 0))
    }
    /// Previous step, landing on the last step of the previous page.
    pub fn back(&self, page: usize, step: usize) -> Option<(usize, usize)> {
        if step > 0 {
            return Some((page, step - 1));
        }
        (page > 0).then(|| (page - 1, self.of(page - 1) - 1))
    }
}
impl Pages {
    pub fn opening(&self, page: usize, step: usize) -> bool {
        step > 0 && (1..=step).all(|s| self.automatic(page, s))
    }
    pub fn automatic(&self, n: usize, step: usize) -> bool {
        self.effects
            .get(n)
            .and_then(|row| row.get(step))
            .is_some_and(|c| c.auto)
    }
    pub fn clicks(&self, n: usize, step: usize) -> (usize, usize) {
        let count = |limit: usize| {
            self.effects.get(n).map_or(0, |row| {
                row.iter().skip(1).take(limit).filter(|c| !c.auto).count()
            })
        };
        (count(step), count(usize::MAX))
    }
    pub(crate) fn cached(dir: tempfile::TempDir, count: usize) -> Self {
        Self {
            dir,
            count,
            steps: Steps(vec![1; count]),
            effects: vec![],
            completion: Ok(()).into(),
        }
    }
    pub(crate) fn page_file(&self, n: usize, step: usize) -> PathBuf {
        if step > 0 {
            return self.dir.path().join(format!("{n}-{step}.png"));
        }
        self.dir.path().join(format!("{n}.png"))
    }
    pub fn partial(&self, n: usize) -> bool {
        self.dir.path().join(format!("partial-{n}")).is_file()
    }
    pub fn wait_render(&self) -> Result<(), String> {
        self.completion.wait().clone()
    }
    pub fn read(&self, n: usize) -> Result<ColorImage, String> {
        self.read_step(n, 0)
    }
    pub(crate) fn read_step(&self, n: usize, step: usize) -> Result<ColorImage, String> {
        if n >= self.count || step >= self.steps.of(n) {
            return Err(crate::text::pg_read(L).into());
        }
        let path = self.page_file(n, step);
        while !path.is_file() {
            if let Some(done) = self.completion.get() {
                done.clone()?;
                if !path.is_file() {
                    return Err(crate::text::pg_read(L).into());
                }
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
        let img = image::open(path).map_err(|_| crate::text::pg_read(L))?;
        Ok(crate::media::owned_image(img))
    }
}

/// A renderer can start Office through COM. Kill the whole host tree on timeout
/// so a stuck PowerPoint/WPS child cannot keep files open after PowerShell exits.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn renderer_error(trace: &std::path::Path) -> String {
    let detail = std::fs::read_to_string(trace).unwrap_or_default();
    let message: String = detail
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(240)
        .collect();
    if message.is_empty() {
        crate::text::pg_render(L).into()
    } else {
        message
    }
}
struct Standby {
    child: Option<std::process::Child>,
    dir: Option<tempfile::TempDir>,
}
impl Drop for Standby {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
thread_local! {
    static STANDBY: std::cell::RefCell<Option<Standby>> = const {std::cell::RefCell::new(None)};
}
fn launch(
    path: Option<&std::path::Path>,
    embedded: bool,
) -> Result<(tempfile::TempDir, std::process::Child), String> {
    let dir = tempfile::tempdir().map_err(|_| crate::text::pg_cache(L))?;
    let shell = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut cmd = if embedded {
        let exe = dir.path().join("Presentation.exe");
        crate::embedded::presentation(&exe).map_err(|e| e.to_string())?;
        Command::new(exe)
    } else {
        if path
            .and_then(|p| p.extension())
            .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
        {
            std::fs::write(
                dir.path().join("slides.html"),
                include_str!("../scripts/slides.html"),
            )
            .map_err(|e| e.to_string())?;
        }
        let mut cmd = Command::new(format!(
            r"{shell}\System32\WindowsPowerShell\v1.0\powershell.exe"
        ));
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            include_str!("../scripts/render.ps1"),
        ]);
        cmd
    };
    if let Some(path) = path {
        let normal = path.to_string_lossy();
        cmd.env_remove("VR_STANDBY")
            .env("VR_FILE", normal.strip_prefix(r"\\?\").unwrap_or(&normal))
            .stdin(Stdio::null());
    } else {
        cmd.env("VR_STANDBY", "1").stdin(Stdio::piped());
    }
    let log = std::fs::File::create(dir.path().join("renderer.txt"))
        .map_err(|_| crate::text::pg_cache(L))?;
    let child = cmd
        .creation_flags(0x08000000)
        .env("VR_DIR", dir.path())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .map_err(|_| crate::text::pg_engine(L))?;
    Ok((dir, child))
}
/// The serial document worker owns one single-use renderer. Dropping its pipe
/// also releases the helper if the console exits before the first import.
pub fn prewarm() {
    if cfg!(test) && std::env::var_os("VRUST_BATCH_DIR").is_none() {
        return;
    }
    STANDBY.with_borrow_mut(|slot| {
        if slot.is_none()
            && let Ok((dir, child)) = launch(None, true)
        {
            *slot = Some(Standby {
                dir: Some(dir),
                child: Some(child),
            });
        }
    });
}
pub fn release_standby() {
    drop(STANDBY.take());
}
fn prepared(path: &std::path::Path) -> Option<(tempfile::TempDir, std::process::Child)> {
    use std::io::Write;
    let mut standby = STANDBY.take()?;
    let normal = path.to_string_lossy();
    let mut pipe = standby.child.as_mut()?.stdin.take()?;
    writeln!(pipe, "{}", normal.strip_prefix(r"\\?\").unwrap_or(&normal)).ok()?;
    drop(pipe);
    let dir = standby.dir.take()?;
    Some((dir, standby.child.take()?))
}
pub fn render(path: PathBuf, legacy_office: bool) -> Result<Probe, String> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let embedded = match ext.as_str() {
        "pptx" | "ppsx" | "pptm" | "ppsm" | "potx" | "potm" => true,
        "html" | "htm" | "pdf" | "key" => false,
        "odp" if legacy_office=>false,
        "odp"=>return Err("请在设置允许本次 Office / WPS 导入 ODP，或导出 PDF / Enable Office import for ODP or export a PDF".into()),
        "ppt" | "pps" | "dps" | "dpt" => {
            use std::io::Read;
            let mut signature = [0; 4];
            std::fs::File::open(&path)
                .and_then(|mut f| f.read_exact(&mut signature))
                .map_err(|e| e.to_string())?;
            if signature == [80, 75, 3, 4] {
                true
            } else if legacy_office && signature == [208,207,17,224] {
                false
            } else if matches!(ext.as_str(), "dps" | "dpt") {
                return Err(
                    "WPS 专有格式请导出 PPTX 或 PDF / Export this WPS file to PPTX or PDF".into(),
                );
            } else {
                return Err(
                    "旧格式不支持内置放映，请另存为 PPTX / Save legacy slides as PPTX".into(),
                );
            }
        }
        _ => return Err(crate::text::pg_render(L).into()),
    };
    let (dir, mut child) = match embedded.then(|| prepared(&path)).flatten() {
        Some(pair) => pair,
        None => launch(Some(&path), embedded)?,
    };
    let trace = dir.path().join("renderer.txt");
    let start = Instant::now();
    let manifest = dir.path().join("count");
    let (count, finished) = loop {
        if let Some(count) = std::fs::read_to_string(&manifest)
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|n| (1..=100000).contains(n))
        {
            break (count, false);
        }
        if let Some(status) = child.try_wait().map_err(|_| crate::text::pg_status(L))? {
            if !status.success() {
                return Err(renderer_error(&trace));
            }
            let count = (0..)
                .take_while(|i| dir.path().join(format!("{i}.png")).is_file())
                .count();
            if count == 0 {
                return Err(crate::text::pg_empty(L).into());
            }
            break (count, true);
        }
        if start.elapsed().as_secs()
            > if crate::html::supported(&path) {
                35
            } else {
                240
            }
        {
            kill_tree(&mut child);
            return Err(crate::text::pg_timeout(L).into());
        }
        thread::sleep(Duration::from_millis(if embedded { 8 } else { 50 }));
    };
    let effects = if embedded {
        let raw = std::fs::read_to_string(dir.path().join("effects")).unwrap_or_default();
        let parsed = raw
            .lines()
            .map(|line| {
                line.split(',')
                    .map(crate::motion::Cue::parse)
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>();
        match parsed {
            Some(list) if list.len() == count => list,
            _ => {
                if !finished {
                    kill_tree(&mut child);
                }
                return Err("Invalid slide timeline".into());
            }
        }
    } else {
        vec![]
    };
    let pages = Arc::new(Pages {
        dir,
        count,
        steps: Steps(effects.iter().map(Vec::len).collect()),
        effects,
        completion: Default::default(),
    });
    if finished {
        let _ = pages.completion.set(Ok(()));
    } else {
        let owner = pages.clone();
        thread::spawn(move || {
            let outcome = loop {
                match child.try_wait() {
                    Ok(Some(s)) if s.success() => break Ok(()),
                    Ok(Some(_)) => break Err(renderer_error(&trace)),
                    Ok(None) if start.elapsed().as_secs() < 240 => {
                        thread::sleep(Duration::from_millis(60))
                    }
                    _ => {
                        kill_tree(&mut child);
                        break Err(crate::text::pg_timeout(L).into());
                    }
                }
            };
            let _ = owner.completion.set(outcome);
        });
    }
    let poster = pages.read(0)?;
    let size = poster.size;
    Ok(Probe {
        matrix: None,
        path,
        kind: Kind::Still,
        fps: crate::media::Fps::default(),
        audio: false,
        length: 0.,
        poster: Some(poster.into()),
        pages: Some(pages),
        size,
    })
}
/// Document diagnostics stay in one language for the same reason media ones
/// do: they are produced on worker threads, not in the interface.
const L: crate::text::Lang = crate::text::Lang::Zh;

// Bound the cache across the whole process, including projects with many
// open decks. A weak identity never reuses an old project's page numbers.
struct Decoded<T> {
    owner: std::sync::Weak<Pages>,
    key: (usize, usize),
    data: Arc<T>,
}
impl<T> Decoded<T> {
    fn lookup(
        cache: &std::sync::Mutex<Vec<Self>>,
        owner: &Arc<Pages>,
        key: (usize, usize),
        capacity: usize,
        load: impl FnOnce() -> Option<T>,
    ) -> Option<Arc<T>> {
        let weak = Arc::downgrade(owner);
        if let Ok(mut list) = cache.lock() {
            list.retain(|e| e.owner.strong_count() != 0);
            if let Some(index) = list
                .iter()
                .position(|e| e.key == key && e.owner.ptr_eq(&weak))
            {
                let entry = list.remove(index);
                let result = entry.data.clone();
                list.push(entry);
                return Some(result);
            }
        }
        // Decoding must never hold the mutex or block unrelated page jobs.
        let data = Arc::new(load()?);
        if let Ok(mut list) = cache.lock() {
            if list.len() >= capacity {
                list.remove(0);
            }
            list.push(Self {
                owner: weak,
                key,
                data: data.clone(),
            });
        }
        Some(data)
    }
}
impl Pages {
    fn decoded(self: &Arc<Self>, page: usize, step: usize) -> Result<ColorImage, String> {
        static IMAGES: std::sync::Mutex<Vec<Decoded<ColorImage>>> =
            std::sync::Mutex::new(Vec::new());
        if self.effects.is_empty() {
            return self.read_step(page, step);
        }
        let mut error = None;
        let image = Decoded::lookup(&IMAGES, self, (page, step), 4, || {
            match self.read_step(page, step) {
                Ok(v) => Some(v),
                Err(e) => {
                    error = Some(e);
                    None
                }
            }
        });
        image
            .map(|v| (*v).clone())
            .ok_or_else(|| error.unwrap_or_else(|| crate::text::pg_read(L).into()))
    }
    fn scene(
        self: &Arc<Self>,
        page: usize,
        step: usize,
        size: [usize; 2],
    ) -> Option<Arc<crate::planes::Scene>> {
        static LAYERS: std::sync::Mutex<Vec<Decoded<crate::planes::Scene>>> =
            std::sync::Mutex::new(Vec::new());
        Decoded::lookup(&LAYERS, self, (page, step), 2, || {
            crate::planes::Scene::load(&self.page_file(page, step).with_extension("fx"), size)
        })
    }
}

/// Page, animation step and the decoded picture for that page.
pub type Pending = crossbeam_channel::Receiver<(
    usize,
    usize,
    Result<ColorImage, String>,
    Option<(
        ColorImage,
        crate::motion::Cue,
        Option<Arc<crate::planes::Scene>>,
    )>,
)>;

impl Console {
    /// Resolve a deferred page before applying relative navigation.
    pub(crate) fn apply_page_request(&mut self, ctx: &Context) {
        if !self.playout.bus.locked()
            && let Some(request) = self.playout.page_request.take()
            && self.playout.bus.preview == request.id
        {
            self.load_step(0, request.page, request.step, ctx, true);
        }
    }
    pub fn step_forward(&mut self, i: usize, ctx: &Context) {
        if i == 0 {
            self.apply_page_request(ctx);
        }
        if self.html_command(i, -1) {
            return;
        }
        // A live Office show owns its own animations; let it advance them.
        if self.slides_move(self.playout.decks[i].id, true, None) {
            return;
        }
        let Some(pages) = self.catalog.source(self.playout.decks[i].id).pages.clone() else {
            return;
        };
        let d = &self.playout.decks[i];
        let (at, step) = d.target_page.unwrap_or((d.page, d.step));
        let mut settled = step;
        while pages.automatic(at, settled + 1) {
            settled += 1;
        }
        if let Some((page, step)) = pages.steps.next(at, settled, pages.count) {
            self.jump_to(i, page, step, ctx);
        }
    }
    /// Step back one animation step, crossing to the previous page's last step.
    pub fn step_back(&mut self, i: usize, ctx: &Context) {
        if i == 0 {
            self.apply_page_request(ctx);
        }
        if self.html_command(i, -2) {
            return;
        }
        if self.slides_move(self.playout.decks[i].id, false, None) {
            return;
        }
        let Some(pages) = self.catalog.source(self.playout.decks[i].id).pages.clone() else {
            return;
        };
        let d = &self.playout.decks[i];
        let (at, step) = d.target_page.unwrap_or((d.page, d.step));
        let mut first = step;
        while first > 0 && pages.automatic(at, first) {
            first -= 1;
        }
        if let Some((page, step)) = pages.steps.back(at, first) {
            self.jump_to(i, page, step, ctx);
        }
    }
    /// Go to a page and reset it to its first animation step.
    pub fn jump(&mut self, i: usize, n: usize, ctx: &Context) {
        self.jump_to(i, n, 0, ctx);
    }
    /// Go to a page and land on a specific animation step.
    pub fn jump_to(&mut self, i: usize, n: usize, step: usize, ctx: &Context) {
        self.load_step(i, n, step, ctx, false);
    }
    fn load_step(&mut self, i: usize, n: usize, step: usize, ctx: &Context, static_preview: bool) {
        if self.html_command(i, n.min(9999) as i32) {
            return;
        }
        if i == 1 && self.playout.bus.locked() {
            return;
        }
        let Some(pages) = self.catalog.source(self.playout.decks[i].id).pages.clone() else {
            return;
        };
        let n = n.min(pages.count - 1);
        if self.slides_move(self.playout.decks[i].id, true, Some(n + 1)) {
            return;
        }
        let step = step.min(pages.steps.of(n) - 1);
        let deck = &mut self.playout.decks[i];
        deck.office_page = None;
        if deck.pending.is_some() {
            deck.target_page = Some((n, step));
            return;
        }
        if n == deck.page && step == deck.step {
            deck.office_frame = None;
            deck.step = step;
            return;
        }
        if pages.effects.is_empty()
            && deck
                .previous_page
                .as_ref()
                .is_some_and(|(page, ..)| *page == n)
        {
            let (_, tex, thumb) = deck.previous_page.take().unwrap();
            let old_thumb = std::mem::replace(&mut deck.page_thumb, thumb);
            deck.office_frame = None;
            deck.size = tex.size();
            deck.previous_page = deck.frame.replace(tex).map(|t| (deck.page, t, old_thumb));
            deck.page = n;
            deck.step = step;
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        deck.auto_failed = false;
        deck.target_page = Some((n, step));
        deck.pending = Some(rx);
        let (old_page, old_step) = (deck.page, deck.step);
        // PVW shows a static composition. Only PGM spends the opening timeline.
        let returning =
            i == 1 && n < old_page && pages.opening(n, step) && step + 1 == pages.steps.of(n);
        let fx = if i == 0 && (static_preview || step == 0 || pages.opening(n, step)) {
            crate::motion::Cue::default()
        } else if returning {
            // Going back lands on the completed opening. Transition to that
            // image without replaying the entrance over the preceding page.
            pages.effects[n][0]
        } else if (n == old_page && step == old_step + 1) || (n == old_page + 1 && step == 0) {
            pages
                .effects
                .get(n)
                .and_then(|v| v.get(step))
                .copied()
                .unwrap_or_default()
        } else {
            crate::motion::Cue::default()
        };
        let ctx = ctx.clone();
        thread::spawn(move || {
            let img = pages.decoded(n, step);
            let scene = if fx.ms > 0 && step > 0 && !returning {
                img.as_ref()
                    .ok()
                    .and_then(|target| pages.scene(n, step, target.size))
            } else {
                None
            };
            let prior = if scene.is_some() || fx.effect != crate::motion::Effect::Cut {
                pages
                    .decoded(old_page, old_step)
                    .ok()
                    .map(|im| (im, fx, scene))
            } else {
                None
            };
            let _ = tx.send((n, step, img, prior));
            ctx.request_repaint_of(ViewportId::ROOT);
        });
    }
    pub fn poll_pages(&mut self, ctx: &Context) {
        for i in 0..2 {
            if self.poll_html(i, ctx) {
                continue;
            }
            let d = &mut self.playout.decks[i];
            if let Some(m) = &mut d.motion
                && m.tick(ctx, &mut d.frame)
            {
                d.motion = None;
            }
            if let Some((n, step, result, prior)) =
                d.pending.as_ref().and_then(|rx| rx.try_recv().ok())
            {
                d.pending = None;
                let (to, wanted) = d.target_page.take().unwrap_or((n, step));
                // Coalesce repeats without exposing stale intermediate pages.
                if (to, wanted) != (n, step) {
                    self.jump_to(i, to, wanted, ctx);
                    continue;
                }
                if i == 1 && self.playout.bus.locked() {
                    continue;
                }
                match result {
                    Ok(img) => {
                        if n != d.page || wanted == 0 {
                            d.entry_frame = None;
                        } else if d.step == 0 {
                            d.entry_frame = d.frame.clone();
                        }
                        let old_thumb = d.page_thumb.take();
                        d.page_thumb = Some(crate::resume::thumbnail(ctx, &img));
                        d.office_frame = None;
                        d.size = img.size;
                        d.motion = None;
                        if let Some((from, fx, scene)) =
                            prior.filter(|(from, _, _)| from.size == img.size)
                        {
                            let mut m = crate::motion::Motion::new(from, img, fx, scene);
                            m.tick(ctx, &mut d.frame);
                            d.motion = Some(m);
                            d.previous_page = None;
                        } else {
                            d.previous_page = d
                                .frame
                                .replace(media::texture(ctx, img))
                                .map(|t| (d.page, t, old_thumb));
                        }
                        d.page = n;
                        d.step = wanted;
                    }
                    Err(e) => {
                        d.auto_failed = true;
                        if i == 0 {
                            self.controls.queued = None;
                        }
                        self.note = e;
                    }
                }
            }
            let (id, page, step) = (d.id, d.page, d.step);
            if d.pending.is_none()
                && (i == 0 || self.playout.transition.is_none())
                && d.motion.is_none()
                && !d.auto_failed
                && d.office_frame.is_none()
                && self.office.source != Some(id)
                && !self.playout.bus.locked()
                && self
                    .catalog
                    .source(id)
                    .pages
                    .as_ref()
                    .is_some_and(|pages| pages.automatic(page, step + 1))
            {
                self.jump_to(i, page, step + 1, ctx);
            }
        }
    }
    /// The input controls track the requested page. The monitor title and
    /// program texture keep reporting what is actually on screen.
    pub(crate) fn document_cursor(&self, i: usize) -> usize {
        let d = &self.playout.decks[i];
        if self.office.source == Some(d.id)
            && let Some(host) = &self.office.session
        {
            return host.cursor_page().saturating_sub(1);
        }
        d.target_page.map_or(d.page, |t| t.0)
    }

    pub fn page_controls(&mut self, ui: &mut Ui, i: usize, r: Rect, count: usize) {
        let d = &self.playout.decks[i];
        let (step, steps) = self
            .catalog
            .source(d.id)
            .pages
            .as_ref()
            .map_or((0, 0), |p| p.clicks(d.page, d.step));

        let mut page = self.document_cursor(i) + 1;
        let lang = self.prefs.lang;
        let html = i == 0
            && self
                .catalog
                .source(d.id)
                .path
                .as_deref()
                .is_some_and(crate::html::supported);
        let width = r.width().min(if html { 454. } else { 376. }) - 12.;
        let x = r.center().x - width / 2.;
        let y = r.center().y - 14.;
        let (width, x) = if html {
            let label = if d.html.is_some() {
                crate::text::tr("转静态", "Static")
            } else {
                crate::text::tr("动态放映", "Live HTML")
            };
            if button(ui, rect(x, y, 76., 28.), label, SOFT, WHITE, BODY) {
                if self.playout.manual > 0. {
                    return;
                }
                let d = &mut self.playout.decks[0];
                if let Some(h) = d.html.take() {
                    d.page = h.original;
                    let id = d.id;
                    self.remember_html(id, None);
                } else {
                    self.dialog = crate::Dialog::Html(d.id);
                }
                return;
            }
            (width - 80., x + 80.)
        } else {
            (width, x)
        };
        let replay = self.playout.decks[i].html.is_some() && page == 1;
        let bw = (width - 116.) / 3.;
        let compact = bw < 64.;
        if button(
            ui,
            rect(x, y, bw, 28.),
            if replay {
                if compact {
                    "↻"
                } else {
                    crate::text::tr("重播", "Replay")
                }
            } else if compact {
                "1"
            } else {
                crate::text::pg_home(lang)
            },
            SOFT,
            WHITE,
            BODY,
        ) {
            if replay {
                self.html_command(i, -4);
            } else {
                self.jump(i, 0, ui.ctx());
            }
        }
        if button(
            ui,
            rect(x + bw + 4., y, bw, 28.),
            if compact {
                "‹"
            } else {
                crate::text::pg_prev(lang)
            },
            WELL,
            WHITE,
            BODY,
        ) {
            self.step_back(i, ui.ctx())
        }
        let field = x + 2. * bw + 8.;
        let change = ui.put(
            rect(field, y, 50., 28.),
            DragValue::new(&mut page)
                .range(1..=count)
                .update_while_editing(false),
        );
        center(
            ui,
            rect(field + 50., y, 54., 28.),
            format!("/ {count}"),
            BODY,
            DIM,
        );
        if steps > 0 {
            change
                .clone()
                .on_hover_text(crate::text::pg_counter(lang, count, step, steps));
        }
        if change.changed() && !change.dragged() || change.drag_stopped() || change.lost_focus() {
            self.jump(i, page - 1, ui.ctx());
        }
        if button(
            ui,
            rect(x + width - bw, y, bw, 28.),
            if compact {
                "›"
            } else {
                crate::text::pg_next(lang)
            },
            WELL,
            WHITE,
            BODY,
        ) {
            self.step_forward(i, ui.ctx())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_rail_holds_click_through_pending_frames() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.toggle_plates();
        app.catalog
            .loaded_mut()
            .iter_mut()
            .find(|s| s.id == 1)
            .unwrap()
            .pages = Some(Arc::new(Pages {
            dir: tempfile::tempdir().unwrap(),
            count: 25,
            completion: Ok(()).into(),
            steps: Steps(vec![1; 25]),
            effects: vec![],
        }));
        app.cue(1);
        app.take(crate::Fx::Cut);
        app.zoomed = Some(1);
        app.playout.decks[1].page = 9;
        let old = app.playout.decks[1].frame.as_ref().unwrap().id();
        let x = |page: usize| 14. + (page - 1) as f32 * (1340. - 28.) / 24.;
        let draw = |app: &mut Console, page, button: Option<bool>| {
            let pos = pos2(x(page), 739.5);
            let mut events = vec![Event::PointerMoved(pos)];
            if let Some(pressed) = button {
                events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(rect(0., 0., 1340., 810.)),
                    events,
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            );
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    Shape::Rect(r) if r.rect.size() == vec2(7., 14.) && r.fill == WHITE => {
                        Some(r.rect.center().x)
                    }
                    _ => None,
                })
                .expect("document scrubber head")
        };
        assert!((draw(&mut app, 12, None) - x(10)).abs() < 1.);
        for pressed in [true, false] {
            assert!((draw(&mut app, 12, Some(pressed)) - x(12)).abs() < 1.);
        }
        // Delay delivery deterministically, as when a rendered page is still loading.
        let (tx, rx) = crossbeam_channel::bounded(1);
        app.playout.decks[1].pending = Some(rx);
        assert_eq!(app.playout.decks[1].target_page, Some((11, 0)));
        for _ in 0..3 {
            app.poll_pages(&ctx);
            let head = draw(&mut app, 12, None);
            assert!(
                (head - x(12)).abs() < 1.,
                "pending head at {head}, expected {}",
                x(12)
            );
            assert_eq!(app.playout.decks[1].page, 9);
            assert_eq!(app.playout.decks[1].frame.as_ref().unwrap().id(), old);
        }
        tx.send((11, 0, Ok(ColorImage::new([4, 3], WHITE)), None))
            .unwrap();
        app.poll_pages(&ctx);
        assert_eq!(app.playout.decks[1].page, 11);
        assert!((draw(&mut app, 12, None) - x(12)).abs() < 1.);

        // A newer click supersedes an outstanding read. A failed read must
        // release the cursor back to the last successfully displayed page.
        app.jump(1, 19, &ctx);
        app.jump(1, 4, &ctx);
        assert!((draw(&mut app, 5, None) - x(5)).abs() < 1.);
        let start = Instant::now();
        while app.playout.decks[1].pending.is_some() {
            app.poll_pages(&ctx);
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::yield_now();
        }
        assert!((draw(&mut app, 5, None) - x(12)).abs() < 1.);
    }

    #[test]
    fn embedded_deck_step_take_back_and_rapid_clicks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deck.ppsx");
        std::fs::write(&path, include_bytes!("../tests/fixtures/clicks.zip")).unwrap();
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.enqueue(vec![path]);
        let wait = |app: &mut Console| {
            let start = Instant::now();
            while app.jobs.busy > 0 || app.playout.decks[..2].iter().any(|d| d.pending.is_some()) {
                app.events(&ctx);
                app.poll_pages(&ctx);
                assert!(start.elapsed() < Duration::from_secs(20), "{}", app.note);
                thread::sleep(Duration::from_millis(3));
            }
        };
        wait(&mut app);
        app.cue(5);
        app.step_forward(0, &ctx);
        wait(&mut app);
        assert_eq!(app.playout.decks[0].step, 1);
        assert!(app.playout.decks[0].motion.is_some());
        app.take(crate::Fx::Cut);
        assert_eq!(app.playout.bus.program, 5);
        app.step_forward(1, &ctx);
        app.step_forward(1, &ctx);
        wait(&mut app);
        assert_eq!(
            (app.playout.decks[1].page, app.playout.decks[1].step),
            (0, 3)
        );
        app.step_forward(1, &ctx);
        wait(&mut app);
        assert_eq!(app.playout.decks[1].page, 1);
        app.step_back(1, &ctx);
        wait(&mut app);
        assert_eq!(
            (app.playout.decks[1].page, app.playout.decks[1].step),
            (0, 3)
        );
        app.jump(1, 0, &ctx);
        wait(&mut app);
        assert_eq!(app.playout.decks[1].step, 0);
    }

    #[cfg(windows)]
    #[test]
    fn printed_pdf_requires_complete_closed_output() {
        const SCRIPT: &str = include_str!("../scripts/render.ps1");
        let start = SCRIPT.find("function Open-PrintedSlidePdf").unwrap();
        let end = SCRIPT.find("$inputFile = $null").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            "$ErrorActionPreference='Stop'\n{}\n{}",
            &SCRIPT[start..end],
            r#"
$path = $env:VR_PDF_TEST
if (Open-PrintedSlidePdf $path) { throw 'missing file' }
[IO.File]::WriteAllText($path, "%PDF-1.7" + [char]10 + "incomplete")
if (Open-PrintedSlidePdf $path) { throw 'truncated file' }
[IO.File]::WriteAllText($path, "invalid" + [char]10 + "%%EOF")
if (Open-PrintedSlidePdf $path) { throw 'invalid header' }
[IO.File]::WriteAllText($path, "%PDF-1.7" + [char]10 + ("x"*2000) + [char]10 + "%%EOF" + [char]10)
$writing = [IO.File]::OpenWrite($path)
try { if (Open-PrintedSlidePdf $path) { throw 'file still open' } }
finally { $writing.Dispose() }
$otherReader = [IO.File]::OpenRead($path)
try { $read = Open-PrintedSlidePdf $path }
finally { $otherReader.Dispose() }
if (!$read -or $read.Position -ne 0 -or $read.ReadByte() -ne 37) { throw 'missing complete file' }
try {
    $unexpected = [IO.File]::OpenWrite($path)
    $unexpected.Dispose()
    throw 'allowed writes during conversion'
} catch [IO.IOException] {}
$read.Dispose()
[IO.File]::AppendAllText($path, 'still writing')
if (Open-PrintedSlidePdf $path) { throw 'invalid trailer' }
"#
        );
        let shell = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let status = Command::new(format!(
            r"{shell}\System32\WindowsPowerShell\v1.0\powershell.exe"
        ))
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .env("VR_PDF_TEST", dir.path().join("check.pdf"))
        .status()
        .unwrap();
        assert!(status.success());
    }

    #[test]
    #[ignore = "requires installed Microsoft Edge"]
    fn html_static_pages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.html");
        std::fs::write(&path,r#"<style>.slide{display:none}</style><section class="slide" style="background:red">1</section><section class="slide" style="background:blue">2</section><script>document.body.innerHTML="bad"</script>"#).unwrap();
        let doc = crate::media::probe(path).unwrap().pages.unwrap();
        assert_eq!(doc.count, 2);
        assert_eq!(doc.read(0).unwrap()[(300, 300)], Color32::RED);
        assert_eq!(doc.read(1).unwrap()[(300, 300)], Color32::BLUE);
        doc.wait_render().unwrap();
    }

    #[test]
    fn degraded_objects_preserve_text_and_following_slide() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("partial.pptx");
        std::fs::write(&path, include_bytes!("../tests/fixtures/partial.zip")).unwrap();
        let pages = media::probe(path).unwrap().pages.unwrap();
        pages.wait_render().unwrap();
        assert_eq!(pages.count, 2);
        assert!(pages.partial(0));
        assert_eq!(pages.steps.of(0), 1);
        assert!(
            pages
                .read(0)
                .unwrap()
                .pixels
                .contains(&Color32::from_rgb(224, 16, 96))
        );
        assert_eq!(pages.read(1).unwrap()[(1100, 150)], Color32::RED);
    }

    #[test]
    #[ignore = "requires VRUST_RENDER_DIR"]
    fn repeated_animation_prepare() {
        let root = PathBuf::from(std::env::var_os("VRUST_RENDER_DIR").unwrap());
        let mut deck = Pages::cached(tempfile::tempdir().unwrap(), 2);
        deck.steps = Steps(vec![2, 2]);
        deck.effects = vec![vec![Default::default(); 2]; 2];
        let deck = Arc::new(deck);
        for n in 0..2 {
            for suffix in [".png", "-1.png", "-1.fx"] {
                let name = format!("{n}{suffix}");
                std::fs::copy(root.join(&name), deck.dir.path().join(&name)).unwrap();
            }
        }
        for n in 0..2 {
            for round in 0..6 {
                for cached in [false, true] {
                    let now = Instant::now();
                    let img = if cached {
                        deck.decoded(n, 1)
                    } else {
                        deck.read_step(n, 1)
                    }
                    .unwrap();
                    let scene = if cached {
                        deck.scene(n, 1, img.size)
                    } else {
                        crate::planes::Scene::load(
                            &deck.page_file(n, 1).with_extension("fx"),
                            img.size,
                        )
                        .map(Arc::new)
                    }
                    .unwrap();
                    let prior = if cached {
                        deck.decoded(n, 0)
                    } else {
                        deck.read_step(n, 0)
                    }
                    .unwrap();
                    println!("PREP {n} {round} {cached} {}", now.elapsed().as_micros());
                    assert_eq!(prior.size, img.size);
                    assert!(scene.duration > 0);
                }
            }
        }
    }
    #[test]
    fn shadow_reflection_and_custom_cutout_keep_pixel_geometry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("effects.pptx");
        std::fs::write(&path, include_bytes!("../tests/fixtures/effects.zip")).unwrap();
        let pages = media::probe(path).unwrap().pages.unwrap();
        pages.wait_render().unwrap();
        // The fixture's relationship order is slide2.xml then slide1.xml.
        let image = pages.read(1).unwrap();
        let red = image[(590, 200)];
        assert!((126..=129).contains(&red.r()) && red.g() == 0 && red.b() == 0);
        assert_eq!(image[(615, 200)], Color32::BLACK);
        assert_eq!(image[(640, 200)], Color32::WHITE);
        let near = image[(400, 310)];
        let far = image[(400, 450)];
        assert!(near.r() > near.g() && near.g() < far.g() && far.g() < 255);
        assert_eq!(pages.read(0).unwrap()[(400, 200)], Color32::WHITE);
    }

    #[test]
    fn drawingml_stops_corners_soft_edges_and_ordered_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drawing.pptx");
        std::fs::write(
            &path,
            include_bytes!("../tests/fixtures/drawing-motion.zip"),
        )
        .unwrap();
        let pages = media::probe(path).unwrap().pages.unwrap();
        pages.wait_render().unwrap();
        let img = pages.read(0).unwrap();
        assert_eq!(img.size, [1600, 900]);
        assert_eq!(img[(102, 102)], Color32::RED); // explicit adj=0
        assert_eq!(img[(170, 200)], Color32::RED); // 25% stop
        assert!(img[(300, 200)].r().abs_diff(127) <= 2);
        assert_eq!(img[(430, 200)], Color32::BLUE); // 75% stop
        assert_eq!(img[(603, 103)], Color32::WHITE);
        assert_eq!(img[(650, 103)], Color32::BLUE);
        let gray = img[(1000, 200)];
        assert!((126..=129).contains(&gray.r()) && gray.r() == gray.b());
        assert_eq!(img[(1195, 200)], Color32::WHITE);
        assert!(img[(1202, 200)].r() > img[(1220, 200)].r());
        assert!(img[(1220, 200)].r() > img[(1260, 200)].r());
        assert_eq!(img[(1260, 200)], Color32::BLACK);
        assert_eq!(img[(320, 500)], Color32::BLACK);
        assert!(img[(200, 610)].g() < img[(200, 725)].g());
        assert!(img[(200, 725)].g() < 255);
    }

    #[test]
    fn behavior_timing_relative_path_and_exit_survive_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("motion.pptx");
        std::fs::write(
            &path,
            include_bytes!("../tests/fixtures/drawing-motion.zip"),
        )
        .unwrap();
        let pages = media::probe(path).unwrap().pages.unwrap();
        pages.wait_render().unwrap();
        let scene = |i| pages.scene(1, i, [1600, 900]).unwrap();
        assert_eq!(pages.steps.of(1), 4);
        assert_eq!(pages.effects[1][1].spokes, 4);
        let wheel = scene(1);
        assert_eq!(wheel.duration, 500);
        let mid = wheel.sample(250.);
        assert!((6900..7500).contains(&mid.pixels.iter().filter(|&&c| c == Color32::RED).count()));
        let movement = scene(2);
        assert_eq!(movement.duration, 1100);
        for (ms, x) in [
            (0., 100),
            (100., 100),
            (350., 150),
            (600., 300),
            (850., 450),
            (1100., 500),
        ] {
            let img = movement.sample(ms);
            assert_eq!(img[(x - 3, 150)], Color32::WHITE, "time {ms}");
            assert_eq!(img[(x + 3, 150)], Color32::RED, "time {ms}");
        }
        assert_eq!(pages.read_step(1, 2).unwrap()[(555, 150)], Color32::RED);
        let exit = scene(3);
        assert_eq!(exit.duration, 850);
        assert_eq!(exit.sample(49.)[(555, 150)], Color32::RED);
        let mid = exit.sample(450.)[(555, 150)];
        assert_eq!(mid.r(), 255);
        assert!(mid.g().abs_diff(170) <= 1);
        assert_eq!(exit.sample(850.)[(555, 150)], Color32::WHITE);
        assert_eq!(pages.read_step(1, 3).unwrap()[(555, 150)], Color32::WHITE);
    }

    #[test]
    fn strict_percent_and_integer_scale_render_identically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("percent.pptx");
        std::fs::write(
            &path,
            include_bytes!("../tests/fixtures/strict-percent.zip"),
        )
        .unwrap();
        let pages = media::probe(path).unwrap().pages.unwrap();
        pages.wait_render().unwrap();
        let a = pages.read(0).unwrap();
        assert!(a.pixels.contains(&Color32::RED));
        assert_eq!(a.pixels, pages.read(1).unwrap().pixels);
    }

    #[test]
    fn strict_autofit_and_manual_breaks() {
        let dir = tempfile::tempdir().unwrap();
        for ext in ["pptx", "dps", "potx"] {
            let path = dir.path().join(format!("fit.{ext}"));
            std::fs::write(&path, include_bytes!("../tests/fixtures/strict-fit.zip")).unwrap();
            let pages = media::probe(path).unwrap().pages.unwrap();
            pages.wait_render().unwrap();
            assert_eq!(pages.count, 2);
            let extent = |i| {
                let page = pages.read(i).unwrap();
                let mut rows = page
                    .pixels
                    .chunks_exact(page.width())
                    .enumerate()
                    .filter_map(|(y, p)| p.contains(&Color32::RED).then_some(y));
                let top = rows.next().unwrap();
                rows.next_back().unwrap() - top
            };
            assert!(extent(0) < 150);
            assert!(extent(1) > 200);
        }
    }

    #[test]
    fn keynote_pdf_preview_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("show.key");
        std::fs::write(&path, include_bytes!("../tests/fixtures/key-preview.zip")).unwrap();
        let pages = media::probe(path.clone()).unwrap().pages.unwrap();
        pages.wait_render().unwrap();
        assert_eq!(pages.count, 3);
        pages.read(2).unwrap();
        std::fs::write(&path, include_bytes!("../tests/fixtures/layout.zip")).unwrap();
        assert!(matches!(media::probe(path),Err(e) if e.contains("Keynote")));
    }

    #[test]
    #[ignore = "requires VRUST_PPT with automatic blinds and a vertical group path"]
    fn opening_replay_and_offscreen_group() {
        let capture = |app: &Console, page: usize, click: usize| {
            if let Some(dir) = std::env::var_os("VRUST_COMPARE_DIR") {
                let frame = app.playout.decks[1].motion.as_ref().unwrap().midpoint();
                let [w, h] = frame.size;
                let img = image::RgbImage::from_fn(160, 90, |x, y| {
                    let c = frame[(x as usize * w / 160, y as usize * h / 90)];
                    image::Rgb([c.r(), c.g(), c.b()])
                });
                img.save(PathBuf::from(dir).join(format!("mid-{:02}-{click}.png", page + 1)))
                    .unwrap();
            }
        };
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.prefs.resume = None;
        app.enqueue(vec![std::env::var_os("VRUST_PPT").unwrap().into()]);
        let wait = |app: &mut Console| {
            let start = Instant::now();
            loop {
                app.events(&ctx);
                app.tick(&ctx);
                app.poll_pages(&ctx);
                if app.jobs.busy == 0
                    && app.playout.page_request.is_none()
                    && app.playout.decks[..2]
                        .iter()
                        .all(|d| d.pending.is_none() && d.motion.is_none())
                {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(90), "{}", app.note);
                thread::sleep(Duration::from_millis(8));
            }
        };
        wait(&mut app);
        let doc = app.catalog.source(5).pages.clone().unwrap();
        doc.wait_render().unwrap();
        app.add_title("other".into());
        app.cue(5);
        wait(&mut app);
        for page in [0, 0, 1] {
            if app.playout.decks[0].page != page {
                app.jump(0, page, &ctx);
            }
            wait(&mut app);
            assert_eq!(app.playout.decks[0].step, 1);
            app.playout.last_take = None;
            app.take(crate::Fx::Cut);
            assert_eq!(
                (
                    app.playout.bus.program,
                    app.playout.decks[1].page,
                    app.playout.decks[1].step
                ),
                (5, page, 0)
            );
            let start = Instant::now();
            while app.playout.decks[1].motion.is_none() {
                app.poll_pages(&ctx);
                assert!(start.elapsed() < Duration::from_secs(12));
                thread::sleep(Duration::from_millis(5));
            }
            capture(&app, page, 0);
            wait(&mut app);
            println!(
                "page {} opening completed in {:?}",
                page + 1,
                start.elapsed()
            );
            assert_eq!(app.playout.decks[1].step, 1);
            app.cue(6);
            app.take(crate::Fx::Cut);
            assert_eq!(app.playout.bus.program, 6);
            app.cue(6);
            app.cue(5);
            wait(&mut app);
            assert_eq!(app.playout.decks[0].page, page);
        }
        let target = doc.read_step(1, 1).unwrap();
        app.jump(0, 0, &ctx);
        wait(&mut app);
        app.playout.last_take = None;
        app.take(crate::Fx::Cut);
        wait(&mut app);
        app.step_forward(1, &ctx);
        let started = Instant::now();
        let mut seen = Vec::new();
        loop {
            app.poll_pages(&ctx);
            let d = &app.playout.decks[1];
            if d.motion.is_some() && seen.last() != Some(&(d.page, d.step)) {
                seen.push((d.page, d.step));
            }
            if d.page == 1 && d.step == 1 && d.motion.is_none() {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(20));
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(seen, [(1, 0), (1, 1)]);
        println!("fade then scroll {:?}", started.elapsed());
        app.step_back(1, &ctx);
        let back_start = Instant::now();
        while app.playout.decks[1].motion.is_none() {
            app.poll_pages(&ctx);
            assert!(back_start.elapsed() < Duration::from_secs(8));
            thread::sleep(Duration::from_millis(4));
        }
        assert_eq!(
            (app.playout.decks[1].page, app.playout.decks[1].step),
            (0, 1)
        );
        wait(&mut app);
        println!("return to completed opening {:?}", back_start.elapsed());
        app.step_forward(1, &ctx);
        wait(&mut app);
        use crate::motion::Effect::*;
        let transitions = [
            Fade, Fade, Dissolve, Fade, Spin, Fade, Comb, Fade, Fade, Closex, Fade, Wheel,
        ];
        let timings = [
            699, 699, 1200, 699, 750, 699, 1000, 699, 699, 1500, 699, 1000,
        ];
        for page in 0..12 {
            let cue = doc.effects[page][0];
            assert_eq!((cue.effect, cue.ms), (transitions[page], timings[page]));
            let clicks = match page {
                4 | 5 | 8 => 1,
                6 => 2,
                _ => 0,
            };
            for click in 0..=clicks {
                let step = if page < 2 { 1 } else { click };
                if page >= 2 {
                    app.step_forward(1, &ctx);
                    let start = Instant::now();
                    while app.playout.decks[1].motion.is_none() {
                        app.poll_pages(&ctx);
                        assert!(start.elapsed() < Duration::from_secs(5));
                        thread::sleep(Duration::from_millis(4));
                    }
                    capture(&app, page, click);
                    wait(&mut app);
                    assert_eq!(
                        (app.playout.decks[1].page, app.playout.decks[1].step),
                        (page, step)
                    );
                    println!(
                        "slide {} click {} {:?} {:?}",
                        page + 1,
                        click,
                        doc.effects[page][step].effect,
                        start.elapsed()
                    );
                }
                if let Some(dir) = std::env::var_os("VRUST_COMPARE_DIR") {
                    std::fs::copy(
                        doc.page_file(page, step),
                        PathBuf::from(dir).join(format!("{:02}-{click}.png", page + 1)),
                    )
                    .unwrap();
                }
            }
        }
        let scene =
            crate::planes::Scene::load(&doc.page_file(1, 1).with_extension("fx"), target.size)
                .unwrap();
        assert_eq!(scene.duration, 5000);
        let start = scene.sample(0.);
        let mid = scene.sample(2500.);
        let end = scene.sample(4999.);
        println!("target dimensions {:?}", target.size);
        for (page, expected) in [
            (5, crate::motion::Effect::Stripsdownleft),
            (8, crate::motion::Effect::Stripsdownleft),
        ] {
            assert_eq!(doc.effects[page][1].effect, expected);
        }
        let diff = |a: &ColorImage, b: &ColorImage| {
            a.pixels
                .iter()
                .zip(&b.pixels)
                .filter(|(x, y)| {
                    x.r().abs_diff(y.r()) > 20
                        || x.g().abs_diff(y.g()) > 20
                        || x.b().abs_diff(y.b()) > 20
                })
                .count()
        };
        println!(
            "changed pixels first half {}, second half {}, end mismatch {}",
            diff(&start, &mid),
            diff(&mid, &end),
            diff(&end, &target)
        );
        assert!(diff(&start, &mid) > 10000 && diff(&mid, &end) > 10000);
        println!(
            "start mismatch {}, final mismatch {}",
            diff(&start, &doc.read(1).unwrap()),
            diff(&scene.sample(5000.), &target)
        );
        assert!(diff(&end, &target) < target.pixels.len() / 50);
        assert!(diff(&start, &doc.read(1).unwrap()) < target.pixels.len() / 50);
    }

    #[test]
    fn mixed_runs_crop_flip_and_automatic_timeline() {
        use crate::motion::Effect;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("independent.pptx");
        std::fs::write(&path, include_bytes!("../tests/fixtures/layout.zip")).unwrap();
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.enqueue(vec![path]);
        let wait = |app: &mut Console| {
            let start = Instant::now();
            loop {
                app.events(&ctx);
                app.poll_pages(&ctx);
                let d = &app.playout.decks[0];
                if app.jobs.busy == 0 && d.pending.is_none() && d.motion.is_none() {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(15), "{}", app.note);
                thread::sleep(Duration::from_millis(8));
            }
        };
        wait(&mut app);
        app.cue(5);
        wait(&mut app);
        assert_eq!(app.playout.decks[0].step, 1);
        let doc = app.catalog.source(5).pages.clone().unwrap();
        assert!(app.playout.decks[0].entry_frame.is_some());
        assert!(app.playout.decks[0].motion.is_none());
        assert_eq!(doc.clicks(0, 1), (0, 1));
        assert_eq!(doc.effects[0][0].spokes, 6);
        assert_eq!(doc.effects[0][1].effect, Effect::Wipeleft);
        assert_eq!(doc.effects[0][1].ms, 180);
        let img = doc.read(0).unwrap();
        let extent = |rgb: Color32| {
            let mut ys = img
                .pixels
                .iter()
                .enumerate()
                .filter(|(_, c)| **c == rgb)
                .map(|(i, _)| i / img.size[0]);
            let lo = ys.next().expect("inherited and explicit ink");
            ys.next_back().unwrap() - lo
        };
        let large = extent(Color32::from_rgb(224, 16, 96));
        let small = extent(Color32::from_rgb(0, 51, 255));
        assert!(large > small * 3 / 2 && large < small * 5 / 2);
        assert_eq!(img[(310, 500)], Color32::WHITE);
        let ready = doc.read_step(0, 1).unwrap();
        assert_eq!(ready[(310, 500)], Color32::BLUE);
        assert_eq!(ready[(710, 500)], Color32::GREEN);
        assert_eq!(ready[(1100, 500)], Color32::BLACK);
        app.step_forward(0, &ctx);
        wait(&mut app);
        assert_eq!(app.playout.decks[0].step, 2);
        assert_eq!(doc.read_step(0, 2).unwrap()[(310, 500)], Color32::WHITE);
        app.step_back(0, &ctx);
        wait(&mut app);
        assert_eq!(app.playout.decks[0].step, 1);
    }

    #[test]
    fn presentations_never_invoke_legacy_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("old.PPS");
        std::fs::write(&legacy, [208, 207, 17, 224, 161, 177, 26, 225]).unwrap();
        assert!(matches!(media::probe(legacy),Err(msg) if msg.contains("PPTX")));
        let zipped = dir.path().join("renamed.ppt");
        std::fs::write(&zipped, include_bytes!("../tests/fixtures/layout.zip")).unwrap();
        let pages = media::probe(zipped).unwrap().pages.unwrap();
        pages.wait_render().unwrap();
        assert_eq!(pages.effects[0][0].spokes, 6);
    }

    #[test]
    fn static_export_turns_one_page_per_step() {
        let s = Steps(vec![1, 1, 1]);
        assert_eq!(s.next(0, 0, 3), Some((1, 0)));
        assert_eq!(s.next(1, 0, 3), Some((2, 0)));
        assert_eq!(s.next(2, 0, 3), None);
    }

    #[test]
    fn animated_page_walks_every_step_before_turning() {
        let s = Steps(vec![1, 3]);
        assert_eq!(s.next(1, 0, 2), Some((1, 1)));
        assert_eq!(s.next(1, 1, 2), Some((1, 2)));
        assert_eq!(s.next(1, 2, 2), None);
    }

    #[test]
    fn stepping_back_lands_on_the_previous_last_step() {
        let s = Steps(vec![2, 1]);
        assert_eq!(s.back(1, 0), Some((0, 1)));
        assert_eq!(s.back(0, 1), Some((0, 0)));
        assert_eq!(s.back(0, 0), None);
    }

    #[test]
    fn an_undeclared_page_still_has_one_step() {
        let s = Steps(Vec::new());
        assert_eq!(s.of(7), 1);
        assert_eq!(s.next(0, 0, 1), None);
    }
}
