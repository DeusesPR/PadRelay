//! Fit the first editor window to its monitor once. The window manager owns
//! all subsequent resizing, including user-selected tiling and snapping.
#[cfg(any(target_os = "linux", windows))]
use crate::ui::ContrastStyle;
use crate::ui::{App, Highlight, Ink};
use padrelay::profiles::{DisplayOptions, Store};
use slint::{ComponentHandle, PhysicalSize, winit_030::WinitWindowAccessor};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
mod windows;

fn apply(app: &App, settings: DisplayOptions) {
    let pref = match settings.oled {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    app.global::<Ink>().set_preference(pref);
    app.set_open_maximized(settings.open_maximized);
    app.set_play_on_switch(settings.play_on_switch);
    app.set_protect_input(settings.protect_input);
    app.set_pad_pointer(settings.pad_pointer);
    app.global::<Highlight>()
        .set_reduce_motion(settings.reduce_motion);
    #[cfg(windows)]
    windows::title_bar(app);
}

pub fn initialize(app: &App, store: &Store) {
    #[cfg(windows)]
    windows::follow(app);
    #[cfg(target_os = "linux")]
    follow_window_events(app);
    #[cfg(target_os = "linux")]
    if std::env::var_os("GTK_THEME").is_some_and(|name| {
        name.to_string_lossy().split(':').next().is_some_and(|x| {
            x.eq_ignore_ascii_case("HighContrast") || x.eq_ignore_ascii_case("HighContrastInverse")
        })
    }) {
        desktop_contrast(app, true);
    }
    apply(app, store.display_options().unwrap_or_default());
}

#[cfg(target_os = "linux")]
static POINTER_INSIDE: AtomicBool = AtomicBool::new(false);

/// The controller must not click beside this window. On Windows the relay sees
/// what is under the pointer.
pub fn pointer_inside() -> bool {
    #[cfg(target_os = "linux")]
    return POINTER_INSIDE.load(Ordering::Relaxed);
    #[cfg(not(target_os = "linux"))]
    true
}

#[cfg(target_os = "linux")]
fn follow_window_events(app: &App) {
    use slint::winit_030::{EventResult, winit::event::WindowEvent};

    // Wayland accepts a minimize request but cannot report the inverse
    // transition. Without this, Slint keeps its last requested value and
    // the editor can stay in Play even after it gets keyboard focus back.
    let weak = app.as_weak();
    app.window().on_winit_window_event(move |window, event| {
        match event {
            WindowEvent::KeyboardInput { .. } => {
                if let Some(app) = weak.upgrade() {
                    crate::editor::keep_focus(&app);
                }
            }
            // A drag still reports the pointer after it has left the window.
            WindowEvent::CursorMoved { position: at, .. } => {
                let size = window.size();
                let inside = (0.0..f64::from(size.width)).contains(&at.x)
                    && (0.0..f64::from(size.height)).contains(&at.y);
                POINTER_INSIDE.store(inside, Ordering::Relaxed);
            }
            WindowEvent::CursorLeft { .. } => POINTER_INSIDE.store(false, Ordering::Relaxed),
            _ => {}
        }
        if matches!(event, WindowEvent::Focused(true))
            && window.is_minimized()
            && window.with_winit_window(|w| w.is_minimized().is_none()) == Some(true)
        {
            window.set_minimized(false);
        }
        EventResult::Propagate
    });
}

#[cfg(target_os = "linux")]
pub fn desktop_contrast(app: &App, enabled: bool) {
    use slint::Color;
    app.global::<Ink>().set_system(ContrastStyle {
        enabled,
        light: false,
        surface: Color::from_rgb_u8(0, 0, 0),
        text: Color::from_rgb_u8(255, 255, 255),
        accent: Color::from_rgb_u8(255, 237, 101),
        on_accent: Color::from_rgb_u8(0, 0, 0),
        link: Color::from_rgb_u8(99, 255, 237),
    });
}

pub fn change(app: &App, store: &Store, key: &str, value: usize) -> Result<(), String> {
    let mut next = store.display_options()?;
    let message = match (key, value) {
        ("theme", 0..=2) => {
            next.oled = match value {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            };
            "Theme changed."
        }
        ("reduce-motion", 0..=1) => {
            next.reduce_motion = value != 0;
            if next.reduce_motion {
                "Paddles will move straight to the pressed or released position."
            } else {
                "Paddles will show their press and return in the editor."
            }
        }
        ("protect-input", 0..=1) => {
            next.protect_input = value != 0;
            if next.protect_input {
                "Automatic protection starts when you choose Play."
            } else {
                "Other apps can read the physical controller during Play."
            }
        }
        ("pad-pointer", 0..=1) => {
            next.pad_pointer = value != 0;
            if next.pad_pointer {
                "Right pad points, R2 or A selects and B goes back."
            } else {
                "The controller no longer moves the pointer in this window."
            }
        }
        ("play-on-switch", 0..=1) => {
            next.play_on_switch = value != 0;
            if next.play_on_switch {
                "Switch from PadRelay to a game you’ve added and saved to play."
            } else {
                "Use Play or minimize the editor to resume game input."
            }
        }
        ("maximize", 0..=1) => {
            next.open_maximized = value != 0;
            if next.open_maximized {
                "The editor will open maximized next time."
            } else {
                "The editor will use its usual size next time."
            }
        }
        _ => return Err("Choose an available display option.".into()),
    };
    store.save_display_options(&next)?;
    if key == "protect-input" {
        app.set_protection_status("".into());
        app.set_protection_help("".into());
    }
    apply(app, next);
    app.set_hint(message.into());
    Ok(())
}

fn fit(available: PhysicalSize, outer: PhysicalSize, client: PhysicalSize) -> Option<PhysicalSize> {
    if available.width == 0 || available.height == 0 || client.width == 0 || client.height == 0 {
        return None;
    }
    let width = client
        .width
        .saturating_sub(outer.width.saturating_sub(available.width));
    let height = client
        .height
        .saturating_sub(outer.height.saturating_sub(available.height));
    let size = PhysicalSize::new(width, height);
    (width != 0 && height != 0 && size != client).then_some(size)
}

// Return false until the editor is actually visible. In particular a
// sign-in launch must not unminimize itself to determine the screen size.
pub fn first_show(app: &App) -> bool {
    let window = app.window();
    if !window.is_visible() || window.is_minimized() {
        return false;
    }
    #[cfg(windows)]
    windows::title_bar(app);
    if window.is_maximized() || window.is_fullscreen() {
        return true;
    }
    let Some(target) = window.with_winit_window(|native| {
        let monitor = native.current_monitor()?;
        let bounds = monitor.size();
        let size = native.inner_size();
        let outer = native.outer_size();
        #[cfg(windows)]
        let available = {
            use slint::winit_030::winit::platform::windows::MonitorHandleExtWindows;
            crate::popup::work_area(monitor.hmonitor())
                .map(|area| PhysicalSize::new(area.width() as u32, area.height() as u32))
                .unwrap_or(PhysicalSize::new(bounds.width, bounds.height))
        };
        #[cfg(not(windows))]
        let available = {
            // Some compositors expose only the full display bounds. Allow
            // for desktop panels and let the WM choose the maximized area.
            let margin = (64. * native.scale_factor()).round() as u32;
            PhysicalSize::new(bounds.width, bounds.height.saturating_sub(margin))
        };
        fit(
            available,
            PhysicalSize::new(outer.width, outer.height),
            PhysicalSize::new(size.width, size.height),
        )
    }) else {
        return false;
    };
    if let Some(size) = target {
        // Set the restore size too. On displays with no window manager,
        // maximizing alone has no effect.
        window.set_size(size);
    }
    if app.get_open_maximized() || target.is_some() {
        window.set_maximized(true);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_oversized_window_needs_fitting() {
        let px = PhysicalSize::new;
        let preferred = px(1360, 810);
        let framed = px(1376, 849);
        assert_eq!(fit(px(1920, 1032), framed, preferred), None);
        assert_eq!(fit(framed, framed, preferred), None);
        assert_eq!(fit(px(1366, 720), framed, preferred), Some(px(1350, 681)));
        assert_eq!(fit(px(1280, 960), framed, preferred), Some(px(1264, 810)));
        assert_eq!(fit(px(1920, 703), framed, preferred), Some(px(1360, 664)));
        assert_eq!(fit(px(0, 0), framed, preferred), None);
        // Account for decorations in physical pixels at 150% scaling.
        assert_eq!(
            fit(px(1920, 1008), px(2064, 1274), px(2040, 1215)),
            Some(px(1896, 949))
        );
    }
}
