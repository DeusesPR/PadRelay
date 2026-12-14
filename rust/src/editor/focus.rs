//! Keep the previous foreground window only for controller-initiated editing.
use crate::ui::App;
use slint::{ComponentHandle, winit_030::WinitWindowAccessor};

pub(super) fn show(app: &App) {
    app.window().set_minimized(false);
    // The compositor decides whether a focus request can be honored.
    app.window().with_winit_window(|window| {
        // Wayland does not expose minimized state or honor focus_window().
        // winit's attention request issues xdg-activation on that backend.
        #[cfg(target_os = "linux")]
        if window.is_minimized().is_none() {
            use slint::winit_030::winit::window::UserAttentionType;
            window.request_user_attention(Some(UserAttentionType::Informational));
            return;
        }
        window.focus_window();
    });
}

pub(super) fn active(app: &App) -> bool {
    !app.window().is_minimized()
        && app
            .window()
            .with_winit_window(|window| window.has_focus())
            .unwrap_or(false)
}

#[derive(Default)]
pub(super) struct GameWindow {
    #[cfg(windows)]
    target: Option<(isize, u32)>,
    #[cfg(target_os = "linux")]
    target: Option<padrelay::games::ReturnTarget>,
}

#[cfg(windows)]
mod platform {
    use super::GameWindow;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(window: isize, pid: *mut u32) -> u32;
        fn IsIconic(window: isize) -> i32;
        fn ShowWindowAsync(window: isize, command: i32) -> i32;
        fn SetForegroundWindow(window: isize) -> i32;
    }
    fn owner(window: isize) -> Option<u32> {
        let mut pid = 0;
        if window != 0
            && unsafe { GetWindowThreadProcessId(window, &mut pid) } != 0
            && pid != 0
            && pid != std::process::id()
        {
            Some(pid)
        } else {
            None
        }
    }
    impl GameWindow {
        pub fn remember(&mut self) {
            let window = unsafe { GetForegroundWindow() };
            self.target = owner(window).map(|pid| (window, pid));
        }
        pub fn resume(&mut self) {
            let Some((window, pid)) = self.target.take() else {
                return;
            };
            if owner(window) == Some(pid) {
                // The game may have exited or its handle may have been recycled.
                unsafe {
                    if IsIconic(window) != 0 {
                        ShowWindowAsync(window, 9);
                    }
                    SetForegroundWindow(window);
                }
            }
        }
    }
}

// Native Wayland compositors manage their own focus stack. ReturnTarget
// only opens local X11 sessions, never the XWayland compatibility display.
#[cfg(target_os = "linux")]
impl GameWindow {
    pub fn remember(&mut self) {
        self.target = padrelay::games::ReturnTarget::remember();
    }
    pub fn resume(&mut self) {
        if let Some(game) = self.target.take() {
            game.resume();
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
impl GameWindow {
    pub fn remember(&mut self) {}
    pub fn resume(&mut self) {}
}
