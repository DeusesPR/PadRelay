//! Aim and click in PadRelay's own window with the right pad while editing.
//! Only the desktop pointer and keys are used. No Xbox pad sees any of it.
use super::{Devices, Library, Play, Reach, SLOTS};
use crate::{desktop::DesktopState, input::Frame};

/// Presses count for this long after a finger last touched a pad. Pressing a
/// button to look up its control must not click what is under the pointer.
const AWAKE_MS: u64 = 5000;
/// A finger moves this far, for this long, before the pointer is checked.
const TRAVEL: f32 = 0.05;
const SETTLE_MS: u64 = 60;
const TRIGGER: u64 = 1 << 23;
/// A, a right pad click and R2.
const CLICKS: u64 = 1 | 1 << 20 | TRIGGER;

/// What is around the pointer. The relay looks for itself, because an open
/// file dialog keeps the editor from noticing that another app came forward.
pub(super) trait Screen {
    fn pointer(&self) -> Option<(i32, i32)>;
    /// The editor or one of its dialogs has the keyboard.
    fn front(&self) -> bool;
    /// A click here stays in the editor, or types on the on-screen keyboard.
    fn over(&self) -> bool;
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
    /// Unknown until a swipe shows whether Steam already moves the pointer.
    /// Two apps answering one pad would double every step and click.
    ours: Option<bool>,
    awake_until: u64,
    held: u64,
    /// Held since before it could count. Each needs a new press.
    stale: u64,
}

impl Aim {
    fn awake(&self, ms: u64) -> bool {
        self.ours == Some(true) && ms < self.awake_until
    }

    // shortcut: a pointer resting against the screen edge can hide Steam's
    // movement. It is checked again the next time PadRelay comes forward.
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
        if self.ours.is_none()
            && ms.saturating_sub(start.ms) >= SETTLE_MS
            && (finger.0 - start.finger.0).hypot(finger.1 - start.finger.1) >= TRAVEL
        {
            self.ours = Some(match (start.pointer, screen.pointer()) {
                (Some(a), Some(b)) => a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2,
                _ => true,
            });
        }
    }

    fn filter(&mut self, mut f: Frame, ms: u64, trigger: bool, screen: &impl Screen) -> Frame {
        let held = f.buttons | if f.axes[5] > 1000 { TRIGGER } else { 0 };
        let pressed = held & !std::mem::replace(&mut self.held, held);
        let front = screen.front();
        if front {
            self.claim(&f, ms, screen);
            if self.ours == Some(true) && f.pads.iter().any(Option::is_some) {
                self.awake_until = ms + AWAKE_MS;
            }
        }
        if !front || !self.awake(ms) {
            self.stale = held;
            return Frame::default();
        }
        self.stale &= held;
        if !trigger {
            self.stale |= held & TRIGGER;
        }
        // Only starting over another app is refused. A drag may leave the
        // window, and letting go always counts.
        let clicks = pressed & CLICKS & !self.stale;
        if (clicks != 0 || f.pads[0].is_some()) && !screen.over() {
            self.stale |= clicks;
            f.pads[0] = None;
        }
        f.buttons &= !self.stale;
        if self.stale & TRIGGER != 0 {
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
        Desktop(self.reach.process)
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
        let f = self.pads[slot].filter(f, ms, self.reach.trigger, screen);
        self.play
            .sample(&mut DesktopOnly(devices), &self.library, slot, f, ms)
            .map(drop)
    }
}

/// The real screen, seen from the process that owns the editor.
pub(super) struct Desktop(u32);

#[cfg(windows)]
impl Screen for Desktop {
    fn pointer(&self) -> Option<(i32, i32)> {
        win::pointer().map(|p| (p.x, p.y))
    }
    fn front(&self) -> bool {
        crate::games::foreground_pid() == Some(self.0)
    }
    fn over(&self) -> bool {
        win::pointer().is_some_and(|p| win::belongs(p, self.0))
    }
}

// shortcut: Linux has no such question for every desktop. There the editor
// alone stops the pointer, as soon as its window loses the focus.
#[cfg(not(windows))]
impl Screen for Desktop {
    fn pointer(&self) -> Option<(i32, i32)> {
        None
    }
    fn front(&self) -> bool {
        self.0 != 0
    }
    fn over(&self) -> bool {
        true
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
