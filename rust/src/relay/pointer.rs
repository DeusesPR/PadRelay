//! Use PadRelay's own window with the controller while editing. The right pad
//! aims the pointer and the D-pad moves between controls with the arrow keys.
//! Only the desktop pointer and keys are used. No Xbox pad sees any of it.
use super::{Devices, Library, Play, Reach, SLOTS};
use crate::{desktop::DesktopState, input::Frame, layout::Layout, runtime::capture_buttons};

/// Presses count for this long after a finger last touched a pad. Pressing a
/// button to look up its control must not click what is under the pointer.
const AWAKE_MS: u64 = 5000;
/// A finger moves this far, for this long, before the pointer is checked.
const TRAVEL: f32 = 0.05;
const SETTLE_MS: u64 = 60;
const A: u64 = 1;
const X: u64 = 1 << 2;
const DPAD: u64 = 15 << 11;
const PAD_CLICK: u64 = 1 << 20;
/// Both stages count as one press.
const R2: u64 = 1 << 23 | 1 << 25;

/// What is around the pointer. The relay looks for itself, because an open
/// file dialog keeps the editor from noticing that another app came forward.
pub(super) trait Screen {
    fn pointer(&self) -> Option<(i32, i32)>;
    /// The editor or one of its dialogs has the keyboard.
    fn front(&self) -> bool;
    /// A click here stays in the editor, or types on the on-screen keyboard.
    fn over(&self) -> bool;
    /// Something is pressing an arrow key.
    fn arrow(&self) -> bool {
        false
    }
    /// The edge of the screen stops a pointer at `from` that moves `by`.
    fn walled(&self, _from: (i32, i32), _by: (f32, f32)) -> bool {
        false
    }
}

struct DesktopOnly<'a, D>(&'a mut D);
impl<D: Devices> Devices for DesktopOnly<'_, D> {
    fn send(&mut self, _: usize, _: u64, _: [i16; 6]) -> Result<(), String> {
        Ok(())
    }
    fn keys(&mut self, held: DesktopState, motion: [i32; 2]) -> Result<(), String> {
        self.0.keys(held, motion)
    }
    fn unplug(&mut self, _: usize) {}
    fn pause(&mut self) -> Result<(), String> {
        self.0.pause()
    }
}

struct Touch {
    finger: (f32, f32),
    pointer: Option<(i32, i32)>,
    ms: u64,
}

#[derive(Default)]
struct Aim {
    touch: Option<Touch>,
    /// Unknown until a swipe shows whether Steam already moves the pointer with
    /// this pad. Two apps would double every step and click.
    ours: Option<bool>,
    /// The same for the D-pad. Steam can answer one of them and not the other.
    steps_ours: bool,
    awake_until: u64,
    /// The D-pad was used last, so A picks the control it reached.
    steps: bool,
    /// Where the fingers rested then. Only a move makes A click again.
    rest: [Option<(f32, f32)>; 2],
    /// This press of A picks. The next one may click instead.
    enter: bool,
    /// D-pad buttons that wait for Steam's arrow keys, and since when.
    asked: Option<(u64, u64)>,
    held: u64,
    /// Held since before it could count. Each needs a new press.
    stale: u64,
}

impl Aim {
    fn aiming(&self, ms: u64) -> bool {
        self.ours == Some(true) && ms < self.awake_until
    }

    fn awake(&self, ms: u64) -> bool {
        self.steps || self.aiming(ms)
    }

    fn claim(&mut self, f: &Frame, ms: u64, screen: &impl Screen) {
        if self.ours == Some(true) {
            return;
        }
        let Some(finger) = f.pads[1] else {
            (self.touch, self.ours) = (None, None);
            return;
        };
        let Some(start) = &self.touch else {
            self.touch = Some(Touch {
                finger,
                pointer: screen.pointer(),
                ms,
            });
            return;
        };
        let by = (finger.0 - start.finger.0, finger.1 - start.finger.1);
        if self.ours.is_none()
            && ms.saturating_sub(start.ms) >= SETTLE_MS
            && by.0.hypot(by.1) >= TRAVEL
        {
            self.ours = match (start.pointer, screen.pointer()) {
                (Some(a), Some(b)) if a.0.abs_diff(b.0) > 2 || a.1.abs_diff(b.1) > 2 => Some(false),
                // It rests, but nobody could have moved it that way.
                (Some(a), _) if screen.walled(a, by) => None,
                _ => Some(true),
            };
        }
    }

    /// Returns the D-pad buttons to press now, even after a tap that ended
    /// while it was unclear who answers it.
    fn claim_steps(&mut self, pressed: u64, ms: u64, screen: &impl Screen) -> u64 {
        let pressed = pressed & DPAD;
        if self.steps_ours {
            return pressed;
        }
        if pressed != 0 {
            let (buttons, since) = self.asked.unwrap_or((0, ms));
            self.asked = Some((buttons | pressed, since));
        }
        let Some((buttons, since)) = self.asked else {
            return 0;
        };
        if screen.arrow() {
            self.asked = None;
        } else if ms.saturating_sub(since) >= SETTLE_MS {
            (self.steps_ours, self.asked) = (true, None);
            return buttons;
        }
        0
    }

    fn filter(
        &mut self,
        mut f: Frame,
        ms: u64,
        layout: &Layout,
        trigger: bool,
        screen: &impl Screen,
    ) -> Frame {
        // The thresholds that click. A light touch over the window must not
        // become a click once the pointer has left it.
        let mut held = capture_buttons(layout, 0, &f, self.held);
        if held & R2 != 0 {
            held |= R2;
        }
        let pressed = held & !std::mem::replace(&mut self.held, held);
        let front = screen.front();
        let mut steps = 0;
        if front {
            self.claim(&f, ms, screen);
            steps = self.claim_steps(pressed, ms, screen);
            if steps != 0 {
                (self.steps, self.rest) = (true, f.pads);
                self.stale &= !DPAD;
            }
            for (finger, rest) in f.pads.iter().zip(&mut self.rest) {
                let Some(at) = finger else {
                    *rest = None;
                    continue;
                };
                if self.ours == Some(true) {
                    self.awake_until = ms + AWAKE_MS;
                }
                let from = rest.get_or_insert(*at);
                if self.ours.is_some() && (at.0 - from.0).hypot(at.1 - from.1) >= TRAVEL {
                    self.steps = false;
                }
            }
        } else {
            (self.steps, self.asked) = (false, None);
        }
        if !front || !self.awake(ms) {
            self.stale = held;
            return Frame::default();
        }
        self.stale &= held;
        // Steam may be the one that moves the pointer, or answers the D-pad.
        if self.ours != Some(true) {
            f.pads = [None; 2];
        }
        if !self.steps_ours {
            self.stale |= held & DPAD;
        }
        if pressed & A != 0 {
            self.enter = self.steps;
        }
        if !trigger {
            self.stale |= held & R2;
        }
        if !self.aiming(ms) {
            self.stale |= pressed & (PAD_CLICK | R2);
        }
        // Only starting over another app is refused. A drag may leave the
        // window, and letting go always counts.
        let clicks = if self.enter { 0 } else { A } | PAD_CLICK | R2;
        let clicks = pressed & clicks & !self.stale;
        if (clicks != 0 || f.pads[0].is_some()) && !screen.over() {
            self.stale |= clicks;
            f.pads[0] = None;
        }
        f.buttons = (f.buttons & !X | steps) & !self.stale;
        if self.enter && f.buttons & A != 0 {
            f.buttons ^= A | X;
        }
        if self.stale & R2 != 0 {
            f.axes[5] = 0;
        }
        f
    }
}

#[derive(Default)]
pub(super) struct Pointer {
    play: Play,
    library: Library,
    reach: Reach,
    pads: [Aim; SLOTS],
    told: [bool; SLOTS],
}

impl Pointer {
    pub fn running(&self) -> bool {
        self.play.running
    }
    /// Tell the editor only when this changes.
    pub fn woke(&mut self, ms: u64) -> Option<[bool; SLOTS]> {
        let awake = self.pads.each_ref().map(|p| p.awake(ms));
        (std::mem::replace(&mut self.told, awake) != awake).then_some(awake)
    }
    pub fn start(&mut self, devices: &mut impl Devices, reach: Reach) -> Result<(), String> {
        self.reach = reach;
        self.pads = Default::default();
        self.library.default.layout = crate::transfer::editor_pointer();
        self.play.select(
            &mut DesktopOnly(devices),
            &self.library,
            [0; SLOTS],
            &[None; SLOTS],
            [true; SLOTS],
        )
    }
    pub fn screen(&self) -> Desktop {
        Desktop(self.reach)
    }
    /// Only where the pointer is has changed. Keep what is held.
    pub fn reposition(&mut self, reach: Reach) -> bool {
        let same = Reach {
            over: self.reach.over,
            ..reach
        } == self.reach;
        if self.play.running && same {
            self.reach = reach;
            return true;
        }
        false
    }
    pub fn stop(&mut self, devices: &mut impl Devices) -> Result<(), String> {
        if !self.play.running {
            return Ok(());
        }
        self.pads = Default::default();
        self.play.pause(&mut DesktopOnly(devices))
    }
    pub fn disconnect(&mut self, devices: &mut impl Devices, slot: usize) -> Result<(), String> {
        self.pads[slot] = Aim::default();
        self.play.disconnect(&mut DesktopOnly(devices), slot)
    }
    pub fn sample(
        &mut self,
        devices: &mut impl Devices,
        slot: usize,
        f: Frame,
        ms: u64,
        screen: &impl Screen,
    ) -> Result<(), String> {
        let layout = &self.library.default.layout;
        let f = self.pads[slot].filter(f, ms, layout, self.reach.trigger, screen);
        self.play
            .sample(&mut DesktopOnly(devices), &self.library, slot, f, ms)
            .map(drop)
    }
}

/// The real screen, seen from the process that owns the editor.
pub(super) struct Desktop(Reach);

#[cfg(windows)]
impl Screen for Desktop {
    fn pointer(&self) -> Option<(i32, i32)> {
        win::pointer().map(|p| (p.x, p.y))
    }
    fn front(&self) -> bool {
        crate::games::foreground_pid() == Some(self.0.process)
    }
    fn over(&self) -> bool {
        win::pointer().is_some_and(|p| win::belongs(p, self.0.process))
    }
    fn arrow(&self) -> bool {
        win::arrow()
    }
    fn walled(&self, (x, y): (i32, i32), by: (f32, f32)) -> bool {
        // Ignore the small drift of a finger that goes along the edge.
        let next = |by: f32| match by {
            _ if by.abs() < TRAVEL / 2.0 => 0,
            _ if by < 0.0 => -1,
            _ => 1,
        };
        let (right, down) = (next(by.0), next(by.1));
        (right == 0 || !win::on_screen(x + right, y)) && (down == 0 || !win::on_screen(x, y + down))
    }
}

// shortcut: Linux has no such question for every desktop. The editor reports
// when the pointer leaves its window, and stops it all when it loses the focus.
#[cfg(not(windows))]
impl Screen for Desktop {
    fn pointer(&self) -> Option<(i32, i32)> {
        None
    }
    fn front(&self) -> bool {
        self.0.process != 0
    }
    fn over(&self) -> bool {
        self.0.over
    }
}

#[cfg(windows)]
mod win {
    type Hwnd = *mut std::ffi::c_void;
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }
    const GA_ROOT: u32 = 2;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
        fn GetAsyncKeyState(key: i32) -> i16;
        fn MonitorFromPoint(point: Point, flags: u32) -> *mut std::ffi::c_void;
        fn WindowFromPoint(point: Point) -> Hwnd;
        fn GetAncestor(window: Hwnd, flags: u32) -> Hwnd;
        fn GetWindowThreadProcessId(window: Hwnd, process: *mut u32) -> u32;
        fn GetClassNameW(window: Hwnd, name: *mut u16, len: i32) -> i32;
    }

    pub fn pointer() -> Option<Point> {
        let mut p = Point::default();
        // SAFETY: the pointer names a live, correctly laid out POINT.
        (unsafe { GetCursorPos(&mut p) } != 0).then_some(p)
    }

    pub fn arrow() -> bool {
        // SAFETY: only takes a key code. The top bit says that it is down.
        (37..=40).any(|key| unsafe { GetAsyncKeyState(key) } < 0)
    }

    pub fn on_screen(x: i32, y: i32) -> bool {
        // SAFETY: only takes values. Zero returns null beside every monitor.
        !unsafe { MonitorFromPoint(Point { x, y }, 0) }.is_null()
    }

    /// The window there is the editor's, or the keyboard that ··· opens. That
    /// one types without taking the focus.
    pub fn belongs(at: Point, editor: u32) -> bool {
        let (mut process, mut name) = (0, [0; 16]);
        // SAFETY: every call accepts a missing or closed window. Both buffers
        // are live, and the length is the one of the name.
        let n = unsafe {
            let window = GetAncestor(WindowFromPoint(at), GA_ROOT);
            GetWindowThreadProcessId(window, &mut process);
            GetClassNameW(window, name.as_mut_ptr(), name.len() as i32)
        };
        process == editor || String::from_utf16_lossy(&name[..n.max(0) as usize]) == "OSKMainClass"
    }
}
