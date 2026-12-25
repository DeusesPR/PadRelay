//! Shared input, mapping and output code. Builds without the Slint editor.
pub mod actions;
pub mod analog;
pub mod axis;
pub mod calibration;
pub mod cli;
pub mod desktop;
pub mod engine;
pub mod feedback;
pub mod game_launch;
pub mod games;
pub mod health;
pub mod input;
pub mod instance;
pub mod labels;
pub mod layout;
#[cfg(target_os = "linux")]
mod linux_output;
pub mod locator;
pub mod migrate;
pub mod profiles;
pub mod relay;
#[cfg(target_os = "linux")]
#[path = "access/rendezvous.rs"]
mod rendezvous;
pub mod runtime;
pub mod signal;
pub mod signin;
pub mod sounds;
pub mod steam_layout;
pub mod transfer;
#[cfg(feature = "editor")]
pub mod tray;
#[cfg(feature = "editor")]
pub mod updates;
#[cfg(windows)]
pub mod wake;
#[cfg(all(windows, feature = "legacy-bridge"))]
mod windows_output;
#[cfg(any(all(windows, not(feature = "legacy-bridge")), all(test, not(windows))))]
mod windows_xbox;
#[cfg(all(windows, not(feature = "legacy-bridge")))]
use windows_xbox as windows_output;

/// Preview installers may share a package version. Display the source
/// revision locally, keeping it separate from release comparisons and HTTP.
pub fn build_label() -> String {
    let version = env!("CARGO_PKG_VERSION");
    if !env!("CARGO_PKG_VERSION_PRE").is_empty()
        && let Some(revision) = option_env!("PADRELAY_BUILD_REVISION")
        && revision.len() == 40
        && revision.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return format!("{version} ({})", &revision[..8]);
    }
    version.to_owned()
}
