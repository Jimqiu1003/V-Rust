//! A single ordered view serves both serialization and the edit check. Use
//! borrowed paths/text for comparisons, including files still being probed.
use super::{Console, CueEntry, Entry, InputOptions, MAX_INPUTS, Path, Show};
use std::collections::HashMap;

enum Input<'a> {
    Builtin(usize),
    File(&'a Path),
    Title(&'a str),
}

impl Input<'_> {
    fn owned(self) -> Entry {
        match self {
            Self::Builtin(id) => Entry::Builtin(id),
            Self::File(path) => Entry::File(path.to_owned()),
            Self::Title(text) => Entry::Title(text.to_owned()),
        }
    }

    fn matches(&self, saved: &Entry) -> bool {
        match (self, saved) {
            (Self::Builtin(a), Entry::Builtin(b)) => a == b,
            (Self::File(a), Entry::File(b)) => *a == b,
            (Self::Title(a), Entry::Title(b)) => *a == b,
            _ => false,
        }
    }
}

impl Console {
    fn persisted_inputs(&self) -> impl Iterator<Item = (usize, Input<'_>, InputOptions)> {
        // sources is ordered by the same rank as order, with outstanding
        // imports still missing. A relink keeps the original until success.
        self.catalog.slots().filter_map(move |(id, source)| {
            let item = if let Some(s) = source {
                if s.camera {
                    return None;
                }
                if id < 5 {
                    Input::Builtin(id)
                } else if let Some(path) = &s.path {
                    Input::File(path)
                } else {
                    Input::Title(&s.caption)
                }
            } else {
                Input::File(self.jobs.pending.get(&id)?)
            };
            let options = InputOptions {
                resume: self.controls.resume.get(&id).copied(),
                gain: self.controls.gain.get(&id).copied(),
                fit: self.controls.fit.get(&id).copied(),
                muted: self.controls.muted.contains(&id),
                repeat: self.controls.repeat.contains(&id),
            };
            Some((id, item, options))
        })
    }

    pub fn snapshot(&self) -> Show {
        let n = self.catalog.order().len();
        let mut entries = Vec::with_capacity(n);
        let mut inputs = Vec::with_capacity(n);
        let mut index = HashMap::with_capacity(n);
        for (id, item, options) in self.persisted_inputs() {
            index.insert(id, entries.len());
            entries.push(item.owned());
            inputs.push(options);
        }
        Show {
            hall: self.hall.remap(|id| index.get(&id).copied()),
            inputs,
            version: 1,
            entries,
            levels: self.audio.levels,
            duration: self.playout.duration,
            fit: self.studio.fit,
            ratio: self.studio.ratio,
            fps: self.studio.fps,
            out_height: self.studio.out_height,
            workspace: self.workspace,
            cues: self
                .sheet
                .cues
                .iter()
                .map(|c| CueEntry {
                    source: c.source.and_then(|id| index.get(&id).copied()),
                    page: c.page,
                    note: c.note.clone(),
                    trigger: c.trigger,
                    end: c.end,
                })
                .collect(),
        }
    }

    /// At startup / after replacement only. Never reset this baseline when
    /// the last file finishes importing: the operator may already be editing.
    pub(crate) fn set_project_baseline(&mut self) {
        self.project.saved = Some(Box::new(self.snapshot()));
        self.project.resolving = self
            .persisted_inputs()
            .enumerate()
            .filter_map(|(index, (id, _, _))| {
                self.jobs.pending.contains_key(&id).then_some((id, index))
            })
            .collect();
        self.project.dirty = false;
    }

    pub(crate) fn refresh_project_state(&mut self, refresh: bool) {
        let changed = std::mem::take(&mut self.project.changed);
        if refresh || changed {
            self.project.dirty = self.has_unsaved_edits();
        }
    }

    pub(super) fn has_unsaved_edits(&self) -> bool {
        self.project
            .saved
            .as_ref()
            .is_none_or(|show| !show.matches(self))
    }
}

impl Show {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice::<Self>(bytes)
            .ok()
            .filter(Self::valid)
    }

    pub(super) fn valid(&self) -> bool {
        let mut builtin = [false; 5];
        self.version == 1
            && self.entries.len() <= MAX_INPUTS
            && self.levels.iter().all(|v| (0.0..=1.0).contains(v))
            && self.entries.iter().all(|entry| match entry {
                Entry::Builtin(id) => builtin
                    .get_mut(*id)
                    .is_some_and(|seen| !std::mem::replace(seen, true)),
                _ => true,
            })
    }

    pub(super) fn matches(&self, app: &Console) -> bool {
        if self.levels != app.audio.levels
            || self.duration != app.playout.duration
            || self.fit != app.studio.fit
            || self.ratio != app.studio.ratio
            || self.fps != app.studio.fps
            || self.out_height != app.studio.out_height
            || self.workspace != app.workspace
            || self.cues.len() != app.sheet.cues.len()
            || self.entries.len() > MAX_INPUTS
        {
            return false;
        }
        // Project files use compact entry indices; runtime ids can be sparse
        // and arbitrarily large. Reverse-map once, on the stack, for all cues.
        let mut ids = [0; MAX_INPUTS];
        let mut count = 0;
        for (id, item, options) in app.persisted_inputs() {
            if self
                .entries
                .get(count)
                .is_none_or(|saved| !item.matches(saved))
                || self.inputs.get(count) != Some(&options)
            {
                return false;
            }
            ids[count] = id;
            count += 1;
        }
        let lookup = |i: usize| ids[..count].get(i).copied();
        let persistent_id = |id: usize| {
            if app.catalog.get(id).is_some_and(|s| s.camera) {
                None
            } else {
                Some(id)
            }
        };
        count == self.entries.len()
            && self.hall.remap(lookup) == app.hall.remap(persistent_id)
            && self
                .cues
                .iter()
                .zip(&app.sheet.cues)
                .all(|(stored, current)| {
                    let source = if let Some(i) = stored.source {
                        lookup(i) == current.source
                    } else {
                        current.source.and_then(persistent_id).is_none()
                    };
                    source
                        && stored.page == current.page
                        && stored.note == current.note
                        && stored.trigger == current.trigger
                        && stored.end == current.end
                })
    }
}
