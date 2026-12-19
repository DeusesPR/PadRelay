//! Opt-in pre-login and lock-screen Xbox 360 controller support on Windows.
//!
//! When enabled by an administrator, PadRelay registers a hardened Windows
//! service (`PadRelaySignIn`) running from `%ProgramFiles%\PadRelay-Next\service`
//! with a stock 1:1 Xbox 360 layout (`Layout::default()`) so users can enter
//! their Windows PIN with a controller at sign-in or lock screens. Once an
//! interactive user session unlocks and claims gameplay, the service detaches
//! its virtual Xbox endpoints and sleeps until needed again.

#[cfg(windows)]
mod manage;
#[cfg(any(windows, test))]
pub(crate) mod pad;
#[cfg(windows)]
mod runtime;
#[cfg(windows)]
pub(crate) mod session;
#[cfg(windows)]
pub(crate) mod sync;

#[cfg(windows)]
pub(crate) use sync::{SessionRoute, UserHandoff};

pub const SERVICE_NAME: &str = "PadRelaySignIn";
pub const SERVICE_DISPLAY_NAME: &str = "PadRelay Sign-in Controller";

/// Physical console logon / lock classification observed from Session 0 or
/// user sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleState {
    NoConsole,
    SignInOrLocked,
    Unlocked,
}

/// Overall health and installation state of the optional Windows sign-in
/// controller service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Unsupported,
    DriverMissing,
    Disabled,
    Stopped,
    NeedsUpdate,
    Enabled,
}

impl Status {
    pub const fn is_supported(self) -> bool {
        !matches!(self, Self::Unsupported)
    }

    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }

    pub const fn is_installed(self) -> bool {
        matches!(self, Self::Stopped | Self::NeedsUpdate | Self::Enabled)
    }

    pub const fn needs_repair(self) -> bool {
        matches!(self, Self::Stopped | Self::NeedsUpdate)
    }

    pub const fn primary_action_label(self) -> &'static str {
        match self {
            Self::Enabled => "Disable sign-in",
            Self::NeedsUpdate => "Update service",
            Self::Stopped => "Start service",
            Self::Disabled | Self::DriverMissing | Self::Unsupported => "Enable sign-in",
        }
    }

    pub const fn summary(self) -> &'static str {
        match self {
            Self::Unsupported => "Windows sign-in controller support is available on Windows only.",
            Self::DriverMissing => {
                "Install the usbip-win2 driver first (Setup or Check setup) before enabling sign-in support."
            }
            Self::Disabled => {
                "Experimental. D-pad/Left Stick highlights PIN (A picks), Right Trackpad moves pointer (R2/click left-clicks), Quick (…) toggles On-Screen Keyboard, and Left Trackpad click enters 0–9 PIN mode."
            }
            Self::Stopped => {
                "Sign-in service is installed, but not running. Start it to use your controller before signing in."
            }
            Self::NeedsUpdate => {
                "Installed sign-in service does not match this PadRelay copy. Update it to match your version."
            }
            Self::Enabled => {
                "Enabled (Experimental). D-pad/Left Stick highlights PIN (A picks), Right Trackpad + R2 is mouse, Quick (…) toggles OSK, Left Trackpad click is 0–9 PIN mode. Use Guide → Starter presets for desktop mouse after sign-in."
            }
        }
    }
}

/// Decide whether the Session 0 sign-in service should actively attach and
/// relay controllers right now.
pub const fn should_relay_at_signin(
    console: ConsoleState,
    user_playing_on_console: bool,
    yield_grace_active: bool,
) -> bool {
    matches!(console, ConsoleState::SignInOrLocked)
        && !user_playing_on_console
        && !yield_grace_active
}

/// Read-only inspection of the optional Windows sign-in controller service.
pub fn status() -> Status {
    #[cfg(windows)]
    {
        manage::status()
    }
    #[cfg(not(windows))]
    {
        Status::Unsupported
    }
}

/// Entry point for `--sign-in-service` invoked by Windows SCM.
pub fn serve() -> i32 {
    #[cfg(windows)]
    {
        runtime::serve_scm()
    }
    #[cfg(not(windows))]
    {
        1
    }
}

/// CLI handler for `padrelay-next sign-in status | enable | disable`.
#[cfg(test)]
pub fn cli_command(action: &str) -> Result<String, String> {
    cli_command_code(action).map_err(|(_, msg)| msg)
}

/// CLI handler returning a structured exit code across UAC elevation.
pub fn cli_command_code(action: &str) -> Result<String, (i32, String)> {
    match action {
        "status" => {
            let current = status();
            let label = match current {
                Status::Unsupported => "unsupported",
                Status::DriverMissing => "driver-missing",
                Status::Disabled => "disabled",
                Status::Stopped => "stopped",
                Status::NeedsUpdate => "needs-update",
                Status::Enabled => "enabled",
            };
            Ok(format!("sign-in: {label}\n{}\n", current.summary()))
        }
        "enable" => {
            #[cfg(windows)]
            {
                let next = manage::enable_cli()?;
                Ok(format!("{}\n", next.summary()))
            }
            #[cfg(not(windows))]
            {
                Err((
                    1,
                    "Windows sign-in controller support is only available on Windows.".into(),
                ))
            }
        }
        "disable" => {
            #[cfg(windows)]
            {
                let next = manage::disable_cli()?;
                Ok(format!("{}\n", next.summary()))
            }
            #[cfg(not(windows))]
            {
                Err((
                    1,
                    "Windows sign-in controller support is only available on Windows.".into(),
                ))
            }
        }
        _ => Err((1, "Use: sign-in status | enable | disable".into())),
    }
}

/// Always install, update, or start the sign-in service (never disables).
/// Designed to run off the UI thread while Windows UAC is shown.
pub fn repair_from_ui(owner_hwnd: isize) -> Result<Status, String> {
    #[cfg(windows)]
    {
        manage::enable_with_owner(owner_hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = owner_hwnd;
        Err("Windows sign-in controller support is only available on Windows.".into())
    }
}

/// Toggle, repair, or disable the sign-in service from the UI updates panel.
/// Designed to run off the UI thread while Windows UAC is shown.
pub fn toggle_or_repair_from_ui_with_owner(
    current: Status,
    force_disable: bool,
    owner_hwnd: isize,
) -> Result<Status, String> {
    #[cfg(windows)]
    {
        if force_disable || current.is_enabled() {
            manage::disable_with_owner(owner_hwnd)
        } else {
            manage::enable_with_owner(owner_hwnd)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (current, force_disable, owner_hwnd);
        Err("Windows sign-in controller support is only available on Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_relay_decision_covers_all_console_and_handoff_states() {
        assert!(should_relay_at_signin(
            ConsoleState::SignInOrLocked,
            false,
            false
        ));
        assert!(!should_relay_at_signin(
            ConsoleState::SignInOrLocked,
            true,
            false
        ));
        assert!(!should_relay_at_signin(
            ConsoleState::SignInOrLocked,
            false,
            true
        ));
        for state in [ConsoleState::NoConsole, ConsoleState::Unlocked] {
            for playing in [false, true] {
                for yielding in [false, true] {
                    assert!(!should_relay_at_signin(state, playing, yielding));
                }
            }
        }
    }

    #[test]
    fn status_labels_and_cli_validation_are_consistent() {
        assert!(!Status::Unsupported.is_supported());
        assert!(Status::Disabled.is_supported());
        assert!(!Status::DriverMissing.is_installed());
        assert!(Status::Stopped.needs_repair());
        assert!(Status::NeedsUpdate.needs_repair());
        assert!(!Status::Enabled.needs_repair());
        assert_eq!(Status::Enabled.primary_action_label(), "Disable sign-in");
        assert_eq!(Status::NeedsUpdate.primary_action_label(), "Update service");
        assert_eq!(Status::Stopped.primary_action_label(), "Start service");
        assert_eq!(Status::Disabled.primary_action_label(), "Enable sign-in");
        assert!(cli_command("status").is_ok());
        assert!(cli_command("invalid").is_err());
    }
}
