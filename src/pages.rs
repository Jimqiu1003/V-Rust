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
}

/// Animation steps per page and the rules for walking them.
///
/// A static export reports exactly one step per page, so stepping behaves like
/// a page turn. A native slideshow capture can report more without callers
/// changing.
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
    pub fn wait_render(&self) -> Result<(), String> {
        self.completion.wait().clone()
    }
    pub fn read(&self, n: usize) -> Result<ColorImage, String> {
        if n >= self.count {
            return Err(crate::text::pg_read(L).into());
        }
        let path = self.dir.path().join(format!("{n}.png"));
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
        let img = image::open(path)
            .map_err(|_| crate::text::pg_read(L))?
            .into_rgba8();
        Ok(ColorImage::from_rgba_unmultiplied(
            [img.width() as usize, img.height() as usize],
            &img,
        ))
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
pub fn render(path: PathBuf) -> Result<Probe, String> {
    let dir = tempfile::tempdir().map_err(|_| crate::text::pg_cache(L))?;
    let shell = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let mut cmd = Command::new(format!(
        r"{shell}\System32\WindowsPowerShell\v1.0\powershell.exe"
    ));
    let normal = path.to_string_lossy();
    let trace = dir.path().join("renderer.txt");
    let log = std::fs::File::create(&trace).map_err(|_| crate::text::pg_cache(L))?;
    let mut child = cmd
        .creation_flags(0x08000000)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            include_str!("../scripts/render.ps1"),
        ])
        .env("VR_FILE", normal.strip_prefix(r"\\?\").unwrap_or(&normal))
        .env("VR_DIR", dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .map_err(|_| crate::text::pg_engine(L))?;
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
        if start.elapsed().as_secs() > 240 {
            kill_tree(&mut child);
            return Err(crate::text::pg_timeout(L).into());
        }
        thread::sleep(Duration::from_millis(50));
    };
    let pages = Arc::new(Pages {
        dir,
        count,
        steps: Steps(vec![1; count]),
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
        path,
        kind: Kind::Still,
        fps: crate::media::Fps::default(),
        audio: false,
        length: 0.,
        poster: Some(poster),
        pages: Some(pages),
        size,
    })
}
/// Document diagnostics stay in one language for the same reason media ones
/// do: they are produced on worker threads, not in the interface.
const L: crate::text::Lang = crate::text::Lang::Zh;

/// Page, animation step and the decoded picture for that page.
pub type Pending = crossbeam_channel::Receiver<(usize, usize, Result<ColorImage, String>)>;

impl Console {
    /// Advance one animation step, crossing to the next page when exhausted.
    ///
    /// A static export reports a single step per page, so this behaves like a
    /// page turn there. Keeping it separate from [`Self::jump`] means a native
    /// slideshow capture can report real step counts without changing callers.
    pub fn step_forward(&mut self, i: usize, ctx: &Context) {
        // A live Office show owns its own animations; let it advance them.
        if self.slides_move(self.decks[i].id, true, None) {
            return;
        }
        let Some(pages) = self.src(self.decks[i].id).pages.clone() else {
            return;
        };
        let d = &self.decks[i];
        let (at, step) = d.target_page.unwrap_or((d.page, d.step));
        match pages.steps.next(at, step, pages.count) {
            Some((page, step)) if page == d.page && d.pending.is_none() => {
                self.decks[i].step = step
            }
            Some((page, step)) => self.jump_to(i, page, step, ctx),
            None => {}
        }
    }
    /// Step back one animation step, crossing to the previous page's last step.
    pub fn step_back(&mut self, i: usize, ctx: &Context) {
        if self.slides_move(self.decks[i].id, false, None) {
            return;
        }
        let Some(pages) = self.src(self.decks[i].id).pages.clone() else {
            return;
        };
        let d = &self.decks[i];
        let (at, step) = d.target_page.unwrap_or((d.page, d.step));
        match pages.steps.back(at, step) {
            Some((page, step)) if page == d.page && d.pending.is_none() => {
                self.decks[i].step = step
            }
            Some((page, step)) => self.jump_to(i, page, step, ctx),
            None => {}
        }
    }
    /// Go to a page and reset it to its first animation step.
    pub fn jump(&mut self, i: usize, n: usize, ctx: &Context) {
        self.jump_to(i, n, 0, ctx);
    }
    /// Go to a page and land on a specific animation step.
    pub fn jump_to(&mut self, i: usize, n: usize, step: usize, ctx: &Context) {
        if i == 1 && self.bus.locked() {
            return;
        }
        let Some(pages) = self.src(self.decks[i].id).pages.clone() else {
            return;
        };
        let n = n.min(pages.count - 1);
        if self.slides_move(self.decks[i].id, true, Some(n + 1)) {
            return;
        }
        let step = step.min(pages.steps.of(n) - 1);
        let deck = &mut self.decks[i];
        if deck.pending.is_some() {
            deck.target_page = Some((n, step));
            return;
        }
        if n == deck.page {
            deck.step = step;
            return;
        }
        if deck
            .previous_page
            .as_ref()
            .is_some_and(|(page, _)| *page == n)
        {
            let (_, tex) = deck.previous_page.take().unwrap();
            deck.size = tex.size();
            deck.previous_page = deck.frame.replace(tex).map(|t| (deck.page, t));
            deck.page = n;
            deck.step = step;
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        deck.target_page = Some((n, step));
        deck.pending = Some(rx);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send((n, step, pages.read(n)));
            ctx.request_repaint_of(ViewportId::ROOT);
        });
    }
    pub fn poll_pages(&mut self, ctx: &Context) {
        for i in 0..2 {
            let d = &mut self.decks[i];
            if let Some((n, step, result)) = d.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
                d.pending = None;
                let (to, wanted) = d.target_page.take().unwrap_or((n, step));
                // Coalesce repeats without exposing stale intermediate pages.
                if to != n {
                    self.jump_to(i, to, wanted, ctx);
                    continue;
                }
                if i == 1 && self.bus.locked() {
                    continue;
                }
                match result {
                    Ok(img) => {
                        d.size = img.size;
                        d.previous_page = d
                            .frame
                            .replace(media::texture(ctx, img))
                            .map(|t| (d.page, t));
                        d.page = n;
                        d.step = wanted;
                    }
                    Err(e) => self.note = e,
                }
            }
        }
    }
    pub fn page_controls(&mut self, ui: &mut Ui, i: usize, r: Rect, count: usize) {
        let d = &self.decks[i];
        let steps = self
            .src(d.id)
            .pages
            .as_ref()
            .map_or(1, |p| p.steps.of(d.page));
        let step = d.step + 1;
        let mut page = d.target_page.map_or(d.page, |t| t.0) + 1;
        let lang = self.prefs.lang;
        let width = r.width().min(376.) - 12.;
        let x = r.center().x - width / 2.;
        let y = r.center().y - 14.;
        let bw = (width - 116.) / 3.;
        if button(
            ui,
            rect(x, y, bw, 28.),
            crate::text::pg_home(lang),
            SOFT,
            WHITE,
            BODY,
        ) {
            self.jump(i, 0, ui.ctx());
        }
        if button(
            ui,
            rect(x + bw + 4., y, bw, 28.),
            crate::text::pg_prev(lang),
            WELL,
            WHITE,
            BODY,
        ) {
            self.jump(i, page.saturating_sub(2), ui.ctx());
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
        if steps > 1 {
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
            crate::text::pg_next(lang),
            WELL,
            WHITE,
            BODY,
        ) {
            self.jump(i, page, ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Steps;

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
