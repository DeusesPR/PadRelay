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

#[cfg(windows)]
pub mod couch;
mod startup;

#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEvent {
    Locked,
    Unlocked,
    Suspend,
    Resume,
}

/// Menu commands and desktop events received by the tray window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Editor,
    Players,
    Power,
    Updates,
    Firmware,
    Startup,
    #[cfg(windows)]
    Session(SessionEvent),
    Quit,
}

pub(crate) const APP_NAME: &str = "PadRelay";
pub(crate) const LOGIN_FLAG: &str = "--play";

/// Shared tray state mirrored to the native icon tooltip and menu items.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TrayState {
    pub on: bool,
    pub startup: bool,
    pub update: bool,
}

impl TrayState {
    /// Human-readable status line for tooltips and accessibility labels.
    #[cfg(any(windows, all(target_os = "linux", feature = "editor"), test))]
    pub(crate) fn status_summary(self) -> &'static str {
        match (self.on, self.update) {
            (true, true) => "On — Update available",
            (true, false) => "On",
            (false, true) => "Off — Update available",
            (false, false) => "Off",
        }
    }

    /// Full tooltip text shown on hover/focus.
    #[cfg(any(windows, test))]
    pub(crate) fn tooltip(self) -> String {
        format!("{APP_NAME} — {}", self.status_summary())
    }
}

/// A single menu for Win32 and D-Bus. Index zero means "no selection"
/// in Win32 and the root menu in D-Bus, so item IDs begin at one.
#[cfg(any(windows, all(target_os = "linux", feature = "editor"), test))]
mod menu {
    use super::{Command, TrayState};

    pub const ITEMS: &[Option<Command>] = &[
        Some(Command::Editor),
        Some(Command::Power),
        None,
        Some(Command::Players),
        Some(Command::Updates),
        Some(Command::Firmware),
        Some(Command::Startup),
        None,
        Some(Command::Quit),
    ];

    pub fn command(id: i32) -> Option<Command> {
        let index = usize::try_from(id).ok()?.checked_sub(1)?;
        ITEMS.get(index).copied().flatten()
    }

    /// Underscore marks the mnemonic. Windows replaces it with an ampersand.
    pub fn describe(item: Command, state: TrayState) -> (&'static str, Option<bool>) {
        match item {
            Command::Editor => ("_Open PadRelay", None),
            Command::Power => ("O_n", Some(state.on)),
            Command::Players => ("_Who uses which controls…", None),
            Command::Updates if state.update => ("Update _available…", None),
            Command::Updates => ("Check for _updates", None),
            Command::Firmware => ("Check _firmware in Steam…", None),
            Command::Startup => ("_Start with your computer", Some(state.startup)),
            #[cfg(windows)]
            Command::Session(_) => unreachable!("desktop events are never in the menu"),
            Command::Quit => ("_Quit", None),
        }
    }

    #[test]
    fn menu_commands_have_unique_mnemonics_and_independent_checks() {
        use Command::*;
        assert_eq!(
            ITEMS.iter().flatten().copied().collect::<Vec<_>>(),
            [Editor, Power, Players, Updates, Firmware, Startup, Quit]
        );
        for id in [i32::MIN, -1, 0, ITEMS.len() as i32 + 1, i32::MAX] {
            assert_eq!(command(id), None);
        }
        for on in [true, false] {
            let state = TrayState {
                on,
                startup: !on,
                update: on,
            };
            let mut keys = std::collections::HashSet::new();
            for (i, &item) in ITEMS.iter().enumerate() {
                assert_eq!(command(i as i32 + 1), item);
                let Some(action) = item else { continue };
                let (label, checked) = describe(action, state);
                let key = label.split_once('_').unwrap().1.chars().next().unwrap();
                assert!(keys.insert(key.to_ascii_lowercase()), "{label}");
                assert_eq!(
                    checked,
                    match action {
                        Power => Some(on),
                        Startup => Some(!on),
                        _ => None,
                    }
                );
            }
            assert_eq!(describe(Updates, state).0.contains("available"), on);
        }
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
    /// On Linux, [`Tray::is_active`] follows panel restarts. A desktop
    /// without a tray can still show notifications on the session bus.
    /// Without a session bus the window can still minimize normally.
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
    pub fn status(&mut self, on: bool, startup: bool, update: bool) {
        let next = TrayState {
            on,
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

    #[cfg(all(target_os = "linux", feature = "editor"))]
    pub fn take_contrast(&self) -> Option<bool> {
        self.inner.take_contrast()
    }

    #[cfg(windows)]
    pub fn watching_unlock(&self) -> bool {
        self.inner.watching_unlock()
    }

    #[cfg(all(target_os = "linux", feature = "editor"))]
    pub fn take_reduced_motion(&self) -> Option<bool> {
        self.inner.take_reduced_motion()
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

/// Reports whether PadRelay is currently registered to start at sign-in.
pub fn startup_enabled() -> bool {
    startup::startup_enabled()
}

/// Registers or removes PadRelay's opt-in sign-in entry (`--play`).
///
/// Only replaces or removes entries owned by PadRelay; refuses to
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
        assert_eq!(idle.tooltip(), "PadRelay — Off");

        let playing = TrayState {
            on: true,
            startup: true,
            update: false,
        };
        assert_eq!(playing.tooltip(), "PadRelay — On");

        let playing_update = TrayState {
            on: true,
            startup: false,
            update: true,
        };
        assert_eq!(playing_update.tooltip(), "PadRelay — On — Update available");

        let idle_update = TrayState {
            on: false,
            startup: false,
            update: true,
        };
        assert_eq!(idle_update.tooltip(), "PadRelay — Off — Update available");
    }
}
