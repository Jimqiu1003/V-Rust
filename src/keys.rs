//! User-editable key bindings, persisted outside the project file.
mod dispatch;
use eframe::egui::{Context, Event, Key};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::PathBuf};

/// One bindable console action.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum Action {
    Take,
    Cut,
    Fade,
    Freeze,
    Emergency,
    Countdown,
    Recover,
    Archive,
    /// Start or stop Office-native playback of the armed deck.
    Present,
}

impl Action {
    pub const ALL: [Action; 9] = [
        Action::Take,
        Action::Cut,
        Action::Fade,
        Action::Freeze,
        Action::Emergency,
        Action::Countdown,
        Action::Recover,
        Action::Archive,
        Action::Present,
    ];
    /// Name shown in the help dialog.
    pub fn label(self, lang: crate::text::Lang) -> &'static str {
        match self {
            Action::Take => crate::text::ka_take(lang),
            Action::Cut => crate::text::ka_cut(lang),
            Action::Fade => crate::text::ka_fade(lang),
            Action::Freeze => crate::text::ka_freeze(lang),
            Action::Emergency => crate::text::ka_emergency(lang),
            Action::Countdown => crate::text::ka_countdown(lang),
            Action::Recover => crate::text::ka_recover(lang),
            Action::Archive => crate::text::ka_archive(lang),
            Action::Present => crate::text::ka_present(lang),
        }
    }
    fn default_binding(self) -> Binding {
        match self {
            Action::Take => Binding::plain("F8"),
            Action::Cut => Binding::plain("F9"),
            Action::Fade => Binding::plain("F10"),
            Action::Freeze => Binding::plain("F11"),
            Action::Emergency => Binding::plain("F12"),
            Action::Countdown => Binding::with("T", true, false),
            Action::Recover => Binding::with("R", true, true),
            Action::Archive => Binding::with("A", true, true),
            Action::Present => Binding::with("P", true, true),
        }
    }
}

/// A key plus the modifiers that must match exactly.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Binding {
    /// `egui::Key` name such as `F9` or `T`.
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
}

impl Binding {
    fn plain(key: &str) -> Self {
        Self {
            key: key.to_owned(),
            ctrl: false,
            shift: false,
        }
    }
    fn with(key: &str, ctrl: bool, shift: bool) -> Self {
        Self {
            key: key.to_owned(),
            ctrl,
            shift,
        }
    }
    /// Human readable chord such as `Ctrl + Shift + R`.
    pub fn text(&self) -> String {
        let mut out = String::new();
        if self.ctrl {
            out.push_str("Ctrl + ");
        }
        if self.shift {
            out.push_str("Shift + ");
        }
        out.push_str(&self.key);
        out
    }
}

/// Binding table with load, store, edit and conflict checks.
#[derive(Serialize, Deserialize)]
pub struct Keys {
    map: BTreeMap<Action, Binding>,
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            map: Action::ALL
                .into_iter()
                .map(|a| (a, a.default_binding()))
                .collect(),
        }
    }
}

fn path() -> Option<PathBuf> {
    let dir = std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("V-Rust"))?;
    Some(dir.join("keys.json"))
}

impl Keys {
    /// Read the user table, falling back to defaults on any problem.
    pub fn load() -> Self {
        let Some(path) = path() else {
            return Self::default();
        };
        fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Keys>(&b).ok())
            .map(|mut k| {
                k.fill_missing();
                k
            })
            .unwrap_or_default()
    }
    /// Re-add actions an older file predates.
    fn fill_missing(&mut self) {
        for a in Action::ALL {
            self.map.entry(a).or_insert_with(|| a.default_binding());
        }
    }
    pub fn save(&self) {
        let Some(path) = path() else { return };
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let _ = fs::write(path, bytes);
        }
    }
    pub fn get(&self, a: Action) -> Option<&Binding> {
        self.map.get(&a)
    }
    pub fn conflicts_with(&self, a: Action, b: &Binding) -> bool {
        b.key == "F12"
            || self
                .map
                .iter()
                .any(|(other, current)| *other != a && current == b)
            || matches!(
                b.key.as_str(),
                "Delete"
                    | "Enter"
                    | "Escape"
                    | "ArrowUp"
                    | "ArrowDown"
                    | "ArrowLeft"
                    | "ArrowRight"
                    | "PageDown"
                    | "PageUp"
                    | "Space"
            )
            || (b.ctrl && (matches!(b.key.as_str(), "O" | "S") || b.key.parse::<u8>().is_ok()))
    }
    pub fn hint(&self, a: Action) -> String {
        self.get(a).map(|k| k.text()).unwrap_or_default()
    }
    pub fn set(&mut self, a: Action, b: Binding) {
        self.map.insert(a, b);
    }
    /// Whether the chord bound to `a` fired this frame.
    pub fn matches(&self, a: Action, ctx: &Context) -> bool {
        let Some(b) = self.get(a) else { return false };
        let Some(k) = Key::from_name(&b.key) else {
            return false;
        };
        ctx.input(|i| {
            i.modifiers.ctrl == b.ctrl
                && i.modifiers.shift == b.shift
                && i.events.iter().any(|e| {
                    matches!(e, Event::Key { key, pressed: true, repeat: false, .. } if *key == k)
                })
        })
    }
    /// Pairs of actions sharing one chord.
    pub fn conflicts(&self) -> Vec<(Action, Action)> {
        let mut out = Vec::new();
        for (i, a) in Action::ALL.iter().enumerate() {
            for b in Action::ALL.iter().skip(i + 1) {
                if let (Some(x), Some(y)) = (self.get(*a), self.get(*b))
                    && x == y
                {
                    out.push((*a, *b));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_do_not_collide() {
        assert!(Keys::default().conflicts().is_empty());
    }

    #[test]
    fn duplicates_are_reported() {
        let mut k = Keys::default();
        let clash = k.get(Action::Cut).cloned().unwrap();
        k.set(Action::Fade, clash);
        let c = k.conflicts();
        assert_eq!(c.len(), 1);
        assert!(
            c.contains(&(Action::Cut, Action::Fade)) || c.contains(&(Action::Fade, Action::Cut))
        );
    }

    #[test]
    fn missing_actions_are_restored() {
        let mut k = Keys {
            map: BTreeMap::new(),
        };
        k.fill_missing();
        assert_eq!(k.map.len(), Action::ALL.len());
        assert!(k.conflicts().is_empty());
    }

    #[test]
    fn chords_render_readably() {
        assert_eq!(Binding::with("R", true, true).text(), "Ctrl + Shift + R");
        assert_eq!(Binding::plain("F9").text(), "F9");
    }
}
