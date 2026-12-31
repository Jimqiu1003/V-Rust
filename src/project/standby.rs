//! Warm only the built-in document helper. Starting a clip or a recording
//! should not leave a spare WPF process competing for the same memory.
//! The renderer for an in-progress import is owned by that import, never here.
use super::jobs::ImportJob;
use crossbeam_channel::{Receiver, Sender, after, never, select_biased, unbounded};
use std::time::Duration;

const DELAY: Duration = Duration::from_millis(900);
const HOLD: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Idle,
    Media,
    OnAir,
}

enum Request {
    State(Mode),
    Picker,
}

pub(super) struct Control {
    tx: Sender<Request>,
    mode: Mode,
}

pub(super) struct Lane {
    rx: Receiver<Request>,
    mode: Mode,
    next: Receiver<std::time::Instant>,
    ready: bool,
}

pub(super) fn pair() -> (Control, Lane) {
    let (tx, rx) = unbounded();
    (
        Control {
            tx,
            mode: Mode::Idle,
        },
        Lane {
            rx,
            mode: Mode::Idle,
            next: after(DELAY),
            ready: false,
        },
    )
}

impl Control {
    pub fn sync(&mut self, on_air: bool, empty: bool) {
        let mode = if on_air {
            Mode::OnAir
        } else if empty {
            Mode::Idle
        } else {
            Mode::Media
        };
        if self.mode != mode {
            self.mode = mode;
            let _ = self.tx.send(Request::State(mode));
        }
    }
    pub fn picker(&self) {
        if self.mode != Mode::OnAir {
            let _ = self.tx.send(Request::Picker);
        }
    }
}

impl Lane {
    fn prepare(&mut self) {
        if self.mode != Mode::OnAir {
            crate::pages::prewarm();
            self.ready = true;
            self.next = after(HOLD);
        }
    }
    fn release(&mut self) {
        crate::pages::release_standby();
        self.ready = false;
        self.next = never();
    }
    pub fn receive(&mut self, jobs: &Receiver<ImportJob>) -> Option<ImportJob> {
        loop {
            select_biased! {
                recv(self.rx)->msg=>match msg.ok()? {
                    Request::State(mode)=>{
                        self.mode=mode;
                        if mode==Mode::Idle {
                            self.next=after(if self.ready { HOLD } else { DELAY });
                        }else if mode==Mode::OnAir {
                            self.release();
                        }else if !self.ready{
                            self.next=never();
                        }
                    }
                    Request::Picker=>self.prepare(),
                },
                recv(jobs)->job=>return job.ok(),
                recv(self.next)->_=>{
                    if self.ready {self.release();} else {self.prepare();}
                }
            }
        }
    }
    pub fn completed(&mut self) {
        // An embedded job consumes the standby process. Schedule the next
        // warm-up only after queued live-state changes have been applied.
        if self.mode != Mode::OnAir {
            self.ready = false;
            self.next = after(Duration::ZERO);
        }
    }
}

#[test]
fn active_media_cancels_automatic_warmup_and_never_queues_per_frame() {
    let (mut c, lane) = pair();
    for _ in 0..100 {
        c.sync(false, false);
    }
    c.sync(true, false);
    c.picker();
    assert_eq!(lane.rx.len(), 2);
    assert!(matches!(
        lane.rx.try_recv(),
        Ok(Request::State(Mode::Media))
    ));
    assert!(matches!(
        lane.rx.try_recv(),
        Ok(Request::State(Mode::OnAir))
    ));
    c.sync(false, true);
    assert!(matches!(lane.rx.try_recv(), Ok(Request::State(Mode::Idle))));
}
