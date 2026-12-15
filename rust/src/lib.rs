//! Shared input, mapping and output code. Builds without the Slint editor.
pub mod actions;
pub mod analog;
pub mod axis;
pub mod calibration;
pub mod cli;
pub mod desktop;
pub mod engine;
pub mod feedback;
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
pub mod runtime;
pub mod signal;
pub mod sounds;
pub mod steam_layout;
pub mod transfer;
#[cfg(feature = "editor")]
pub mod tray;
#[cfg(feature = "editor")]
pub mod updates;
#[cfg(all(windows, feature = "legacy-bridge"))]
mod windows_output;
#[cfg(any(all(windows, not(feature = "legacy-bridge")), all(test, not(windows))))]
mod windows_xbox;
#[cfg(all(windows, not(feature = "legacy-bridge")))]
use windows_xbox as windows_output;
