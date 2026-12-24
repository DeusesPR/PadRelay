//! Use this window with the controller alone. The relay moves the desktop
//! pointer only while PadRelay is in front and nothing is playing.
use super::{App, Editor, Request, focus};
use padrelay::{input::Frame, relay::Reach};
use std::time::{Duration, Instant};

const B: u64 = 1 << 1;
/// Everything up to the full trigger pulls is a deliberate press.
const PRESSES: u64 = (1 << 24) - 1;
/// Long enough to try a held or repeating B in Test without leaving it.
const LEAVE_TEST: Duration = Duration::from_millis(1500);
/// A, B, ···, both pad clicks and touches. R2 and the pads have their own axes.
const OWN: u64 = 1 | B | 7 << 19 | 3 << 30;
const DPAD: u64 = 15 << 11;

#[derive(Default)]
pub(super) struct Pointer {
    asked: Option<Reach>,
    awake: [bool; 4],
    leaving: Option<Instant>,
}

impl Pointer {
    /// While a pad moves the pointer, its clicks belong to the window. They
    /// must not also select or highlight a control on the map. The first D-pad
    /// press already moves, so that one never does.
    pub fn without_own(&self, slot: usize, mut frame: Frame) -> Frame {
        if self.asked.is_some() {
            frame.buttons &= !DPAD;
        }
        if self.awake[slot] {
            frame.buttons &= !OWN;
            frame.pads = [None; 2];
            frame.axes[5] = 0;
        }
        frame
    }

    fn held_long_enough(&mut self, alone: bool, now: Instant) -> bool {
        if !alone {
            self.leaving = None;
            return false;
        }
        now.saturating_duration_since(*self.leaving.get_or_insert(now)) >= LEAVE_TEST
    }
}

impl Editor {
    pub(super) fn pointer_tick(&mut self, w: &App) {
        let usable = w.get_pad_pointer()
            && self.client.is_some()
            && !self.route.steam()
            && !self.opening
            && !w.get_playing();
        // The question about unsaved changes covers the page behind it.
        let asking = w.get_ask_resume();
        let testing = w.get_testing() && w.get_page().is_empty() && !asking;
        let frame = self.snapshot.frames[self.slot].filter(|_| usable);
        // Presses belong to the control being tried or looked up. Without that
        // pad, another one must still be able to get out of there.
        let answering = frame.is_some() && (testing || (w.get_listening() && !asking));
        // Measuring triggers ends with a click. Everything else ends by itself.
        let measuring = w.get_cal_running();
        let asked = (usable
            && !answering
            && (!measuring || w.get_cal_tab() == 1)
            && focus::keeps_pointer(w, self.pointer.asked.is_some()))
        .then(|| Reach {
            process: std::process::id(),
            trigger: !measuring,
            over: crate::display::pointer_inside(),
        });
        if asked != self.pointer.asked && self.send(Request::Navigate(asked)).is_ok() {
            self.pointer.asked = asked;
        }
        w.set_pad_pointing(usable && self.snapshot.frames.iter().any(Option::is_some));
        let alone = testing
            && frame.is_some_and(|f| f.buttons & PRESSES == B)
            && focus::editor_focus(w) == Some(true);
        if self.pointer.held_long_enough(alone, Instant::now())
            && let Err(e) = self.command(w, "edit")
        {
            w.set_hint(e.into());
        }
    }

    pub(super) fn pointing(&mut self, awake: [bool; 4]) {
        self.pointer.awake = awake;
        // The finger still resting on the pad is not a new press on the map.
        self.physical = self.snapshot.frames[self.slot].map_or(0, |f| {
            self.captured(&self.pointer.without_own(self.slot, f), 0)
        });
    }
}

#[test]
fn a_pointing_pad_keeps_other_controls_and_only_a_long_lone_b_leaves_test() {
    let mut p = Pointer::default();
    let mut held = Frame {
        buttons: OWN | 1 << 4 | 1 << 16,
        pads: [Some((0.5, 0.5)); 2],
        ..Default::default()
    };
    held.axes = [9; 6];
    assert_eq!(p.without_own(1, held), held);
    p.awake[1] = true;
    assert_eq!(p.without_own(0, held), held);
    let seen = p.without_own(1, held);
    assert_eq!(seen.buttons, 1 << 4 | 1 << 16);
    assert_eq!((seen.axes, seen.pads), ([9, 9, 9, 9, 9, 0], [None; 2]));

    // The D-pad is never a look-up while it moves between the controls.
    held.buttons |= 1 << 12;
    p.awake = [false; 4];
    p.asked = Some(Reach::default());
    assert_eq!(p.without_own(1, held).buttons, held.buttons & !DPAD);

    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    assert!(!p.held_long_enough(true, at(0)) && !p.held_long_enough(true, at(1400)));
    assert!(!p.held_long_enough(false, at(1450)) && !p.held_long_enough(true, at(1600)));
    assert!(p.held_long_enough(true, at(3100)));
}
