//! Emergency is an application command. All other events, including Esc and
//! page navigation, belong exclusively to the viewport which received them.
use super::{Children, Console, Context, Event, Key, ROOT, RawInput};
use crate::keys::{Action, Keys};

fn emergency(keys: &Keys, event: &Event) -> bool {
    let Event::Key {
        key,
        pressed: true,
        modifiers,
        repeat,
        ..
    } = event
    else {
        return false;
    };
    // F12 is always available, even with a modifier held or while rebinding.
    // Match the chord at key-down, not after a later Ctrl/Shift release.
    *key == Key::F12
        || (!repeat
            && keys.get(Action::Emergency).is_some_and(|binding| {
                modifiers.ctrl == binding.ctrl
                    && modifiers.shift == binding.shift
                    && Key::from_name(&binding.key) == Some(*key)
            }))
}

impl Console {
    pub(crate) fn emergency_requested(&self, ctx: &Context) -> bool {
        (ctx.viewport_id() == ROOT && stage_window::take_emergency(self.audience.controller))
            || ctx.input(|i| i.events.iter().any(|e| emergency(&self.keys, e)))
    }
}

impl Children {
    pub(super) fn take_root_input(&mut self, keys: &Keys, root_hwnd: isize) -> (RawInput, bool) {
        let root = self.inputs.remove(&ROOT).expect("desktop has a root");
        // A protected stage press and a focused monitor press may arrive
        // together. Drain both before the root sees their combined command.
        let mut latch = stage_window::take_emergency(root_hwnd);
        // Consume all matching child presses once, before the root can apply
        // a queued job or TAKE. Keep key-up so egui can reset its key state.
        for input in self.inputs.values_mut() {
            input.events.retain(|e| {
                let pressed = emergency(keys, e);
                latch |= pressed;
                !pressed
            });
        }
        (root, latch)
    }
}
