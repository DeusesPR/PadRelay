//! Use this window with the controller alone. The relay moves the desktop
//! pointer only while PadRelay is in front and nothing is playing.
use super::{App, Editor, Request, focus};
use padrelay::{input::Frame, relay::Reach};
use std::time::{Duration, Instant};

const B: u64 = 1 << 1;
/// Everything up to the full trigger pulls is a deliberate press.
pub(super) const PRESSES: u64 = (1 << 24) - 1;
/// How long "Press to pick" waits for a press.
const PICK: Duration = Duration::from_secs(5);
const L1: u64 = 1 << 4;
const R1: u64 = 1 << 5;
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
    pick: Option<Pick>,
    /// L1 and R1, for changing the page.
    turning: [u64; 4],
}

/// Waiting for one press on the controller.
enum Pick {
    /// The press that started it must end first.
    Release,
    Until(Instant),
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

    pub fn listen(&mut self, w: &App) {
        self.pick = Some(Pick::Release);
        w.set_countdown(PICK.as_secs() as i32);
        w.set_listening(true);
    }

    /// Whether a press counts now.
    pub fn hears(&self) -> bool {
        !matches!(self.pick, Some(Pick::Release))
    }

    /// The seconds left, or nothing once the time is up.
    fn waiting(&mut self, held: bool, now: Instant) -> Option<i32> {
        let end = match self.pick {
            Some(Pick::Until(end)) => end,
            _ if held => now + PICK,
            _ => {
                self.pick = Some(Pick::Until(now + PICK));
                now + PICK
            }
        };
        let left = end.saturating_duration_since(now);
        (!left.is_zero()).then(|| left.as_secs_f32().ceil() as i32)
    }

    /// -1 for L1, 1 for R1. Only a new press counts.
    fn turned(&mut self, frames: &[Option<Frame>; 4], ready: bool) -> i32 {
        let mut way = 0;
        for (frame, held) in frames.iter().zip(&mut self.turning) {
            let now = frame.map_or(0, |f| f.buttons & (L1 | R1));
            match now & !std::mem::replace(held, now) {
                L1 => way = -1,
                R1 => way = 1,
                _ => {}
            }
        }
        if ready { way } else { 0 }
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
            && !self.presence.playing;
        let testing = w.get_testing() && w.get_page().is_empty();
        self.pick_tick(w);
        let ready = usable
            && w.get_couch()
            && !(testing || w.get_listening() || w.get_creating() || w.get_capturing())
            && !w.get_cal_running()
            && w.get_page() != "steam-tutorial"
            && focus::editor_focus(w) == Some(true);
        let way = self.pointer.turned(&self.snapshot.frames, ready);
        if way != 0 {
            // The same as choosing the tab beside the lit one.
            let tab = (w.get_tab() + way).clamp(0, 2) as usize;
            if tab as i32 != w.get_tab()
                && let Err(e) = self.command(w, ["edit", "manage", "settings"][tab])
            {
                w.set_hint(e.into());
            }
        }
        let frame = self.snapshot.frames[self.slot].filter(|_| usable);
        // Presses belong to the control being tried or looked up. Without that
        // pad, another one must still be able to get out of there.
        let answering = frame.is_some() && (testing || w.get_listening());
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

    fn pick_tick(&mut self, w: &App) {
        if !w.get_listening() || w.get_gyro_setup() || !w.get_page().is_empty() {
            self.pointer.pick = None;
            return;
        }
        let held = self.pointer.asked.is_some()
            || self.pointer.awake != [false; 4]
            || (self.snapshot.frames.iter().flatten()).any(|f| f.buttons & PRESSES != 0);
        match self.pointer.waiting(held, Instant::now()) {
            Some(left) => w.set_countdown(left),
            None => {
                w.set_listening(false);
                w.set_hint("No button was pressed.".into());
            }
        }
    }

    pub(super) fn pointing(&mut self, w: &App, awake: [bool; 4]) {
        self.pointer.awake = awake;
        // The hints for the controller stay until the player leaves.
        if awake != [false; 4] {
            w.set_couch(true);
        }
        // The finger still resting on the pad is not a new press on the map.
        self.physical = self.snapshot.frames[self.slot].map_or(0, |f| {
            self.captured(&self.pointer.without_own(self.slot, f), 0)
        });
    }
}

#[test]
fn the_controller_moves_picks_and_leaves_without_stray_presses() {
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

    // The press that chose "Press to pick" ends before the five seconds start.
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    p.pick = Some(Pick::Release);
    assert_eq!(p.waiting(true, at(0)), Some(5));
    assert!(!p.hears() && p.waiting(true, at(9000)) == Some(5));
    assert_eq!(p.waiting(false, at(9100)), Some(5));
    assert!(p.hears() && p.waiting(true, at(10_200)) == Some(4));
    assert_eq!(p.waiting(false, at(14_100)), None);

    let press = |buttons| {
        [
            None,
            Some(Frame {
                buttons,
                ..Default::default()
            }),
            None,
            None,
        ]
    };
    assert_eq!(p.turned(&press(R1 | 1), true), 1);
    assert_eq!(p.turned(&press(R1), true), 0);
    // Held since before it could count.
    assert_eq!(p.turned(&press(L1), false), 0);
    assert_eq!(p.turned(&press(L1), true), 0);
    assert_eq!(p.turned(&press(0), true), 0);
    assert_eq!(p.turned(&press(L1), true), -1);

    assert!(!p.held_long_enough(true, at(0)) && !p.held_long_enough(true, at(1400)));
    assert!(!p.held_long_enough(false, at(1450)) && !p.held_long_enough(true, at(1600)));
    assert!(p.held_long_enough(true, at(3100)));
}
