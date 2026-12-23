//! Keep the previous foreground window only for controller-initiated editing.
use crate::ui::App;
use slint::{ComponentHandle, winit_030::WinitWindowAccessor};

pub(super) fn ensure_visible(app: &App) -> bool {
    if !app.window().is_visible()
        && let Err(e) = app.show()
    {
        // If the desktop disappeared, release the relay and single-instance
        // lock instead of trapping the user in an unreachable session.
        eprintln!("Could not show the controller editor. {e}");
        let _ = slint::quit_event_loop();
        return false;
    }
    true
}

pub(super) fn show(app: &App) {
    if !ensure_visible(app) {
        return;
    }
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
        #[cfg(windows)]
        platform::request_focus(window);
        #[cfg(not(windows))]
        window.focus_window();
    });
}

pub(super) fn pick_file(app: &App, dialog: rfd::FileDialog) -> Option<std::path::PathBuf> {
    let mut dialog = Some(dialog);
    if let Some(result) = app
        .window()
        .with_winit_window(|window| dialog.take().and_then(|d| d.set_parent(window).pick_file()))
    {
        result
    } else {
        dialog.and_then(rfd::FileDialog::pick_file)
    }
}

pub(super) fn save_file(app: &App, dialog: rfd::FileDialog) -> Option<std::path::PathBuf> {
    let mut dialog = Some(dialog);
    if let Some(result) = app
        .window()
        .with_winit_window(|window| dialog.take().and_then(|d| d.set_parent(window).save_file()))
    {
        result
    } else {
        dialog.and_then(rfd::FileDialog::save_file)
    }
}

pub(super) fn active(app: &App) -> bool {
    !app.window().is_minimized()
        && app
            .window()
            .with_winit_window(|window| {
                #[cfg(windows)]
                {
                    platform::focused(window)
                }
                #[cfg(not(windows))]
                {
                    window.has_focus()
                }
            })
            .unwrap_or(false)
}

/// The application window can be restored but still underneath a game.
/// Only the visible foreground editor with keyboard focus may stop play.
pub(super) fn ready(app: &App) -> bool {
    if editor_focus(app) != Some(true) {
        return false;
    }
    #[cfg(windows)]
    app.window()
        .with_winit_window(platform::restore_keyboard_focus);
    active(app)
}

/// Ignore transitions through a native dialog, a tray menu or the brief
/// interval in which Windows has no foreground window. Only a different
/// application can automatically resume game input.
pub(super) fn editor_focus(app: &App) -> Option<bool> {
    if !app.window().is_visible() || app.window().is_minimized() {
        return None;
    }
    app.window()
        .with_winit_window(|window| {
            #[cfg(windows)]
            {
                platform::editor_focus(window)
            }
            #[cfg(not(windows))]
            {
                Some(window.has_focus())
            }
        })
        .flatten()
}

/// PadRelay's own dialogs answer the controller too, so keep an active pointer
/// while one is open. A locked desktop has no foreground window at all.
pub(super) fn keeps_pointer(app: &App, active: bool) -> bool {
    editor_focus(app).unwrap_or_else(|| {
        #[cfg(windows)]
        let shown = platform::any_foreground();
        #[cfg(not(windows))]
        let shown = true;
        active && shown && app.window().is_visible() && !app.window().is_minimized()
    })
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
    use slint::winit_030::winit::{
        raw_window_handle::{HasWindowHandle, RawWindowHandle},
        window::Window,
    };

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetActiveWindow() -> isize;
        fn GetFocus() -> isize;
        fn SetFocus(window: isize) -> isize;
        fn GetWindowThreadProcessId(window: isize, pid: *mut u32) -> u32;
        fn IsIconic(window: isize) -> i32;
        fn IsWindowVisible(window: isize) -> i32;
        fn ShowWindowAsync(window: isize, command: i32) -> i32;
        fn SetForegroundWindow(window: isize) -> i32;
    }
    fn handle(window: &Window) -> Option<isize> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        }
    }

    // Ask Windows to bring the editor forward without simulating a press of
    // Alt, which can move focus to the game's menu just as gameplay pauses.
    pub(super) fn request_focus(window: &Window) {
        if let Some(hwnd) = handle(window) {
            unsafe { SetForegroundWindow(hwnd) };
        }
    }

    // A restore without activation can leave the editor active on its own
    // thread with no keyboard recipient, even after the user switches back.
    // Only repair that local state once the desktop has granted foreground.
    pub(super) fn restore_keyboard_focus(window: &Window) {
        if let Some(hwnd) = handle(window) {
            // SAFETY: this is the live window on its own event loop thread.
            // Leave any dialog, child control or other foreground app alone.
            unsafe {
                if GetFocus() == 0
                    && GetActiveWindow() == hwnd
                    && IsWindowVisible(hwnd) != 0
                    && IsIconic(hwnd) == 0
                    && editor_focus(window) == Some(true)
                {
                    SetFocus(hwnd);
                }
            }
        }
    }

    pub(super) fn focused(window: &Window) -> bool {
        // Opening from the tray can activate the first window before winit
        // records its initial WM_NCACTIVATE and WM_SETFOCUS. Check the live
        // UI thread instead. A different foreground app always wins.
        let Some(hwnd) = handle(window) else {
            return false;
        };
        unsafe {
            let front = GetForegroundWindow();
            (front == hwnd || front == 0)
                && GetActiveWindow() == hwnd
                && GetFocus() == hwnd
                && IsWindowVisible(hwnd) != 0
                && IsIconic(hwnd) == 0
        }
    }

    pub(super) fn editor_focus(window: &Window) -> Option<bool> {
        let hwnd = handle(window)?;
        // SAFETY: this query takes no pointers and the returned HWND is
        // only used for identity and a read-only owner lookup.
        let front = unsafe { GetForegroundWindow() };
        // A null foreground during a desktop transition does not prove
        // the editor is visible to the player, even with local key focus.
        if front == hwnd {
            Some(true)
        } else {
            owner(front).map(|_| false)
        }
    }

    pub(super) fn any_foreground() -> bool {
        // SAFETY: this query takes no pointers.
        unsafe { GetForegroundWindow() != 0 }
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
