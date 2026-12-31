//! One order for input tiles, cue references and serialized projects. A
//! reserved ID exists before its decoder finishes. Resolution never moves
//! other entries, and IDs are not reused across project replacements.
use crate::{Kind, Source, art::Plates, text};
use eframe::egui::Context;
use std::collections::HashMap;

pub(crate) mod pictures;
pub const LIMIT: usize = 256;
pub struct Catalog {
    order: Vec<usize>,
    sources: Vec<Source>,
    positions: HashMap<usize, usize>,
    plates: Plates,
    next: usize,
    pub(crate) pictures: pictures::Pictures,
    // Consent to use live HTML is scoped to an exact source in this catalog.
    pub(crate) html_choices: HashMap<usize, crate::html::Choice>,
    pub(crate) html_import: Option<(usize, usize)>,
}
impl Catalog {
    pub fn new(ctx: &Context, lang: text::Lang) -> Self {
        let plates = Plates::new(ctx, lang);
        Self {
            order: Vec::new(),
            sources: Vec::new(),
            positions: HashMap::new(),
            next: plates.len(),
            pictures: pictures::Pictures::default(),
            html_choices: HashMap::new(),
            html_import: None,
            plates,
        }
    }
    pub fn black(&self) -> &Source {
        self.plates.black()
    }
    pub fn next_id(&self) -> usize {
        self.next
    }
    pub fn issue(&mut self) -> usize {
        let id = self.next;
        self.next += 1;
        id
    }
    pub fn order(&self) -> &[usize] {
        &self.order
    }
    pub fn loaded(&self) -> &[Source] {
        &self.sources
    }
    pub fn loaded_mut(&mut self) -> &mut [Source] {
        &mut self.sources
    }
    pub fn get(&self, id: usize) -> Option<&Source> {
        self.positions.get(&id).map(|&i| &self.sources[i])
    }
    pub fn get_mut(&mut self, id: usize) -> Option<&mut Source> {
        self.positions.get(&id).map(|&i| &mut self.sources[i])
    }
    pub fn active(&self, id: usize) -> Option<&Source> {
        self.get(id)
            .or_else(|| self.plates.iter().find(|s| s.id == id))
    }
    /// A loaded slot or a built-in plate retained by a deck. Only use
    /// this for IDs guaranteed by the routing invariants, never external IDs.
    pub fn source(&self, id: usize) -> &Source {
        self.active(id).expect("active source must exist")
    }
    /// Pending slots, unlisted plates and offline inputs cannot be armed.
    pub fn online(&self, id: usize) -> Option<&Source> {
        self.get(id).filter(|s| !s.offline)
    }
    pub fn is_online(&self, id: usize) -> bool {
        self.online(id).is_some()
    }
    pub fn is_deck(&self, id: usize) -> bool {
        self.active(id).is_some_and(|s| {
            s.pages.is_some()
                && s.path
                    .as_ref()
                    .is_some_and(|p| crate::slides::is_presentation(p))
        })
    }
    pub fn available(&self) -> bool {
        self.order.len() < LIMIT
    }
    pub fn localize(&mut self, old: text::Lang, lang: text::Lang) {
        for plate in self.plates.iter_mut().chain(&mut self.sources) {
            if plate.id < 5 && plate.name == text::plate_name(old, plate.id) {
                plate.name = text::plate_name(lang, plate.id).to_owned();
            }
        }
    }
    /// Merge in one pass. No sorting, temporary map or allocation per paint.
    pub fn slots(&self) -> impl Iterator<Item = (usize, Option<&Source>)> {
        let mut ready = self.sources.iter().peekable();
        self.order.iter().copied().map(move |id| {
            let source = ready.next_if(|s| s.id == id);
            (id, source)
        })
    }
    fn reindex(&mut self) {
        self.positions.clear();
        self.positions
            .extend(self.sources.iter().enumerate().map(|(i, s)| (s.id, i)));
        debug_assert_eq!(self.positions.len(), self.sources.len());
        debug_assert!(
            self.slots()
                .filter_map(|(_, s)| s)
                .map(|s| s.id)
                .eq(self.sources.iter().map(|s| s.id))
        );
    }

    pub fn reserve(&mut self, id: usize) {
        let at = self
            .order
            .iter()
            .rposition(|&n| n >= self.plates.len())
            .map_or(0, |n| n + 1);
        self.order.insert(at, id);
    }
    pub fn place(&mut self, source: Source) {
        if let Some(existing) = self.get_mut(source.id) {
            *existing = source;
            return;
        }
        let mut at = 0;
        for &id in &self.order {
            if id == source.id {
                self.sources.insert(at, source);
                self.reindex();
                return;
            }
            if self.sources.get(at).is_some_and(|s| s.id == id) {
                at += 1;
            }
        }
        debug_assert!(false, "source requires a reserved slot");
    }
    pub fn append(&mut self, source: Source) {
        self.order.push(source.id);
        self.positions.insert(source.id, self.sources.len());
        self.sources.push(source);
    }
    pub fn append_builtin(&mut self, id: usize) {
        self.plates.prepare(id);
        let plate = self
            .plates
            .iter()
            .find(|s| s.id == id)
            .expect("validated builtin")
            .clone();
        self.append(plate);
    }
    pub fn append_pending(&mut self, id: usize) {
        self.order.push(id);
    }
    pub fn show_plates(&mut self) -> bool {
        if self.order.len() + self.plates.len() > LIMIT
            || self.sources.iter().any(|s| s.id < self.plates.len())
        {
            return false;
        }
        self.plates.prepare_all();
        self.sources.extend(self.plates.iter().cloned());
        self.order.extend(self.plates.iter().map(|s| s.id));
        self.reindex();
        true
    }
    pub fn reorder(&mut self, from: usize, to: usize) -> bool {
        let (Some(a), Some(b)) = (
            self.order.iter().position(|&id| id == from),
            self.order.iter().position(|&id| id == to),
        ) else {
            return false;
        };
        if a == b {
            return false;
        }
        self.order.remove(a);
        self.order.insert(b, from);
        if let Some(i) = self.positions.remove(&from) {
            let moved = self.sources.remove(i);
            self.place(moved);
        }
        true
    }
    pub fn sort(&mut self, mode: usize, lang: text::Lang) -> bool {
        if self.sources.len() != self.order.len() {
            return false;
        }
        match mode {
            0 => self.sources.sort_by(|a, b| a.name.cmp(&b.name)),
            1 => self.sources.sort_by_key(|s| s.label(lang)),
            _ => self.sources.sort_by_key(|s| s.id),
        }
        self.order.clear();
        self.order.extend(self.sources.iter().map(|s| s.id));
        self.reindex();
        true
    }
    pub fn remove(&mut self, id: usize) {
        self.pictures.remove(id);
        self.html_choices.remove(&id);
        if self.html_import.is_some_and(|(n, _)| n == id) {
            self.html_import = None;
        }
        self.order.retain(|&n| n != id);
        if let Some(i) = self.positions.remove(&id) {
            self.sources.remove(i);
            self.reindex();
        }
        self.trim_plates();
    }
    pub fn clear(&mut self) {
        self.pictures = pictures::Pictures::default();
        self.html_choices.clear();
        self.html_import = None;
        self.order.clear();
        self.positions.clear();
        self.sources.clear();
        self.trim_plates();
    }
    fn trim_plates(&mut self) {
        // Removing a tile can release its GPU texture. Other deck, freeze,
        // title and transition handles keep their own references alive.
        let has_titles = self
            .sources
            .iter()
            .any(|s| s.id >= 5 && s.path.is_none() && !s.camera && s.kind == Kind::Still);
        for p in self.plates.iter_mut() {
            if p.id != 0 && !self.positions.contains_key(&p.id) && !(p.id == 4 && has_titles) {
                p.poster = None;
            }
        }
    }
    pub fn title(&mut self, text: String) -> Source {
        self.plates.prepare(4);
        let id = self.issue();
        Source {
            offline: false,
            matrix: None,
            id,
            name: text.clone(),
            camera: false,
            pages: None,
            size: [1280, 720],
            kind: Kind::Still,
            fps: crate::media::Fps::default(),
            path: None,
            poster: self.active(4).unwrap().poster.clone(),
            length: 0.,
            audio: false,
            caption: text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_reorder_relink_and_remove_share_one_index() {
        let mut c = Catalog::new(&Context::default(), text::Lang::Zh);
        let mut a = c.title("A".into());
        let mut b = c.title("B".into());
        let a_id = a.id;
        let b_id = b.id;
        c.reserve(a_id);
        c.reserve(b_id);
        c.place(b.clone());
        assert_eq!(
            c.slots().map(|(n, s)| (n, s.is_some())).collect::<Vec<_>>(),
            [(a_id, false), (b_id, true)]
        );
        assert!(!c.sort(0, text::Lang::Zh));
        assert!(c.reorder(b_id, a_id));
        c.place(a.clone());
        assert_eq!(c.get(a_id).unwrap().name, "A");
        assert_eq!(c.order(), [b_id, a_id]);
        a.name = "C".into();
        c.place(a);
        b.name = "D".into();
        c.place(b);
        assert!(c.sort(0, text::Lang::Zh));
        assert_eq!(c.order(), [a_id, b_id]);
        let background = c.get(b_id).unwrap().poster.as_ref().unwrap().id();
        c.remove(a_id);
        assert_eq!(
            c.active(4).unwrap().poster.as_ref().unwrap().id(),
            background
        );
        assert_eq!(c.get(b_id).unwrap().name, "D");
        c.remove(b_id);
        assert!(c.active(4).unwrap().poster.is_none());
        assert!(c.get(a_id).is_none());
        assert!(c.black().poster.is_some());
        assert!(c.issue() > b_id);
    }
    #[test]
    fn a_frozen_handle_survives_plate_eviction() {
        let mut c = Catalog::new(&Context::default(), text::Lang::En);
        c.append_builtin(2);
        let still = c.get(2).unwrap().poster.clone().unwrap();
        c.clear();
        assert_eq!(still.size(), [1280, 720]);
        assert!(c.active(2).unwrap().poster.is_none());
        assert_eq!(c.black().poster.as_ref().unwrap().size(), [1, 1]);
    }
}
