#![forbid(unsafe_code)]
//! Deterministic preview / program routing for the V-Rust console.

/// A video transition. Audio follows the incoming source at the take point.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum Fx {
    /// Immediate replacement.
    Cut,
    /// Linear crossfade.
    #[default]
    Fade,
    /// Fade through black.
    Dip,
    /// Reveal from the left.
    Wipe,
}

/// Old-layer brightness, incoming opacity and incoming width fraction.
pub fn layers(fx: Fx, progress: f32) -> (f32, f32, f32) {
    let t = progress.clamp(0., 1.);
    match fx {
        Fx::Cut => (0., 1., 1.),
        Fx::Fade => (1., t, 1.),
        Fx::Dip => ((1. - 2. * t).max(0.), (2. * t - 1.).max(0.), 1.),
        Fx::Wipe => (1., 1., t),
    }
}

/// Stable input identifiers survive reordering of the list.
#[derive(Debug, Default, Clone)]
pub struct Bus {
    /// Selected source. Its decoder is never routed to speakers.
    pub preview: usize,
    /// Current output. Zero is the permanent black input.
    pub program: usize,
    blackout: bool,
    muted: bool,
    panic: bool,
    frozen: bool,
}

impl Bus {
    /// Swap only if the requested input has produced a usable frame.
    ///
    /// ```
    /// let mut bus=v_rust::Bus::default();
    /// bus.preview=2;
    /// assert!(!bus.take(false));
    /// assert_eq!(bus.program,0);
    /// assert!(bus.take(true));
    /// assert_eq!(bus.program,2);
    /// ```
    pub fn take(&mut self, ready: bool) -> bool {
        if self.panic || !ready || self.program == self.preview {
            return false;
        }
        // A take always shows the new picture, so freeze cannot survive it.
        self.frozen = false;
        std::mem::swap(&mut self.preview, &mut self.program);
        true
    }
    /// Force black and silence until explicitly released.
    pub fn emergency(&mut self) {
        self.frozen = false;
        self.panic = true;
    }
    /// Release the emergency latch, preserving manual blackout and mute.
    ///
    /// The hold is cleared: during the latch the screen showed the safety
    /// picture, so a surviving freeze would leave program inexplicably stuck.
    pub fn restore(&mut self) {
        self.panic = false;
        self.frozen = false;
    }
    /// Whether emergency lock is latched.
    pub fn locked(&self) -> bool {
        self.panic
    }
    /// Suppress the picture while allowing audio.
    pub fn black(&mut self) {
        if !self.panic {
            self.blackout = !self.blackout;
        }
    }
    /// Suppress both audio buses.
    pub fn mute(&mut self) {
        if !self.panic {
            self.muted = !self.muted;
        }
    }
    /// Hold the last presented frame while audio keeps running.
    pub fn freeze(&mut self) {
        if !self.panic {
            self.frozen = !self.frozen;
        }
    }
    /// Whether program must repaint a held frame instead of the live one.
    pub fn still(&self) -> bool {
        self.frozen && !self.panic
    }
    /// Effective picture gate.
    pub fn dark(&self) -> bool {
        self.panic || self.blackout
    }
    /// Effective master mute.
    pub fn silent(&self) -> bool {
        self.panic || self.muted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    #[test]
    fn hundred_takes() {
        let mut b = Bus::default();
        for id in 1..=100 {
            b.preview = id;
            assert!(!b.take(false));
            assert_eq!(b.program, id - 1);
            assert!(b.take(true));
            assert_eq!((b.program, b.preview), (id, id - 1));
        }
    }
    #[test]
    fn panic_preserves_manual_mutes() {
        let mut b = Bus::default();
        b.mute();
        b.emergency();
        b.black();
        b.mute();
        b.restore();
        assert!(!b.dark() && b.silent());
        b.mute();
        b.black();
        b.emergency();
        b.restore();
        assert!(b.dark() && !b.silent());
    }
    #[test]
    fn dip_reaches_black() {
        assert_eq!(layers(Fx::Dip, 0.5), (0., 0., 1.));
        assert_eq!(layers(Fx::Fade, 1.), (1., 1., 1.));
        assert_eq!(layers(Fx::Wipe, 0.), (1., 1., 0.));
    }
    #[test]
    fn freeze_holds_until_the_next_take() {
        let mut b = Bus {
            preview: 3,
            ..Default::default()
        };
        assert!(!b.still());
        b.freeze();
        assert!(b.still() && !b.dark() && !b.silent());
        // A committed take clears the hold so the operator sees the new picture.
        assert!(b.take(true));
        assert_eq!(b.program, 3);
        assert!(!b.still());
    }
    #[test]
    fn emergency_owns_the_screen_over_freeze() {
        let mut b = Bus::default();
        b.freeze();
        b.emergency();
        assert!(!b.still() && b.dark() && b.silent());
        b.freeze();
        assert!(!b.still());
        b.restore();
        assert!(!b.still());
    }
    proptest! {
        #[test]
        fn arbitrary_sequences(seq in prop::collection::vec((0u8..8,0usize..24,any::<bool>()),1..256)){
            let mut b=Bus::default();
            for (action,id,ready) in seq{
                let prev=b.program;
                let mut expected=prev;
                match action{
                    0=>b.preview=id,
                    1=>{if ready && !b.locked(){expected=b.preview;} b.take(ready);},
                    2=>b.emergency(),
                    3=>b.restore(),
                    4=>b.black(),
                    5=>b.mute(),
                    _=>{prop_assert!(!b.take(false));}
                }
                prop_assert_eq!(b.program,expected);
                prop_assert!(!b.locked() || (b.dark() && b.silent()));
            }
        }
        #[test]
        fn normalized(t in -4.0f32..4.0){
            for f in [Fx::Cut,Fx::Dip,Fx::Fade,Fx::Wipe] {
                let (a,b,w)=layers(f,t);
                for v in [a,b,w]{prop_assert!((0.0..=1.0).contains(&v));}
            }
        }
    }
}
