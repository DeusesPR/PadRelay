//! Native system tray and sign-in startup support for Windows and Linux.
//!
//! - On Windows, uses native Win32 `Shell_NotifyIconW` (v4), a hidden message
//!   window on a dedicated thread (blocking `GetMessageW`, zero idle CPU), and
//!   `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` via `advapi32`.
//! - On Linux (with the `editor` feature), uses pure-Rust D-Bus
//!   `org.kde.StatusNotifierItem` + `com.canonical.dbusmenu` +
//!   `org.freedesktop.Notifications` via `zbus`, falling back gracefully when
//!   no StatusNotifier host is available so window minimize remains usable.
//!   Sign-in startup uses XDG autostart (`padrelay-next.desktop`).

mod startup;

#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
mod linux;

/// Commands emitted by user interaction with the system tray icon or menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Editor,
    Test,
    Players,
    Input,
    Play,
    Updates,
    Startup,
    Quit,
}

pub(crate) const APP_NAME: &str = "PadRelay Next";
pub(crate) const LOGIN_FLAG: &str = "--play";

/// Shared tray state mirrored to the native icon tooltip and menu items.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TrayState {
    pub playing: bool,
    pub startup: bool,
    pub update: bool,
}

impl TrayState {
    /// Human-readable status line for tooltips and accessibility labels.
    #[cfg(any(windows, all(target_os = "linux", feature = "editor"), test))]
    pub(crate) fn status_summary(self) -> &'static str {
        match (self.playing, self.update) {
            (true, true) => "Playing — Update available",
            (true, false) => "Playing",
            (false, true) => "Idle — Update available",
            (false, false) => "Idle",
        }
    }

    /// Full tooltip text shown on hover/focus.
    #[cfg(any(windows, test))]
    pub(crate) fn tooltip(self) -> String {
        format!("{APP_NAME} — {}", self.status_summary())
    }
}

/// Native system tray controller.
///
/// Dropping `Tray` cleanly removes the tray icon and joins its background
/// message/D-Bus thread.
pub struct Tray {
    #[cfg(windows)]
    inner: windows::WindowsTray,
    #[cfg(target_os = "linux")]
    inner: linux::LinuxTray,
    #[cfg(not(any(windows, target_os = "linux")))]
    inner: UnsupportedTray,
}

#[cfg(not(any(windows, target_os = "linux")))]
struct UnsupportedTray;

impl Tray {
    /// Starts the native system tray icon.
    ///
    /// On Linux hosts without a StatusNotifierItem tray host (or without a
    /// D-Bus session), this succeeds in a dormant no-tray state so the main
    /// window can still minimize and run normally; [`Tray::is_active`] reports
    /// whether a tray host is attached.
    pub fn start() -> Result<Self, String> {
        #[cfg(windows)]
        {
            Ok(Self {
                inner: windows::WindowsTray::start()?,
            })
        }
        #[cfg(target_os = "linux")]
        {
            Ok(Self {
                inner: linux::LinuxTray::start()?,
            })
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            Ok(Self {
                inner: UnsupportedTray,
            })
        }
    }

    /// Returns the next pending [`Command`] from the tray without blocking.
    pub fn poll(&mut self) -> Option<Command> {
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.inner.poll()
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            None
        }
    }

    /// Updates tray tooltip, checkmarks, and status indicators.
    ///
    /// When `update` transitions from `false` to `true`, a best-effort desktop
    /// notification is posted if supported by the host.
    pub fn status(&mut self, playing: bool, startup: bool, update: bool) {
        let next = TrayState {
            playing,
            startup,
            update,
        };
        #[cfg(any(windows, target_os = "linux"))]
        self.inner.status(next);
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = next;
    }

    /// Posts a best-effort desktop notification from the tray icon.
    pub fn notify(&mut self, title: &str, body: &str) {
        #[cfg(any(windows, target_os = "linux"))]
        self.inner.notify(title, body);
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = (title, body);
    }

    /// Returns `true` if a native system tray icon is currently active.
    pub fn is_active(&self) -> bool {
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.inner.is_active()
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            false
        }
    }
}

/// Reports whether PadRelay Next is currently registered to start at sign-in.
pub fn startup_enabled() -> bool {
    startup::startup_enabled()
}

/// Registers or removes PadRelay Next's opt-in sign-in entry (`--play`).
///
/// Only replaces or removes entries owned by PadRelay Next; refuses to
/// overwrite or delete unrelated commands.
pub fn set_startup(enabled: bool) -> Result<(), String> {
    startup::set_startup(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_state_tooltips_and_labels() {
        let idle = TrayState::default();
        assert_eq!(idle.tooltip(), "PadRelay Next — Idle");

        let playing = TrayState {
            playing: true,
            startup: true,
            update: false,
        };
        assert_eq!(playing.tooltip(), "PadRelay Next — Playing");

        let playing_update = TrayState {
            playing: true,
            startup: false,
            update: true,
        };
        assert_eq!(
            playing_update.tooltip(),
            "PadRelay Next — Playing — Update available"
        );

        let idle_update = TrayState {
            playing: false,
            startup: false,
            update: true,
        };
        assert_eq!(
            idle_update.tooltip(),
            "PadRelay Next — Idle — Update available"
        );
    }
}
