//! Shared input, mapping and output code. Builds without the Slint editor.
pub mod actions;
pub mod analog;
pub mod axis;
pub mod calibration;
pub mod desktop;
pub mod engine;
pub mod feedback;
pub mod games;
pub mod health;
pub mod input;
pub mod layout;
#[cfg(target_os = "linux")]
mod linux_output;
pub mod migrate;
pub mod profiles;
pub mod relay;
pub mod runtime;
pub mod signal;
pub mod steam_layout;
pub mod transfer;
#[cfg(feature = "editor")]
pub mod tray;
#[cfg(feature = "editor")]
pub mod updates;
#[cfg(windows)]
mod windows_output;
