//! Read-only, on-demand local setup and access diagnostics for PadRelay.
//!
//! # Guarantees
//! - **On-demand & read-only**: never polls, never spawns background threads or
//!   external commands, never accesses the network, never writes to or activates
//!   devices or drivers, and never installs components.
//! - **Privacy-safe**: [`Health::summary`] and all diagnostic lines omit
//!   personal file paths, usernames, arbitrary process lists, PIDs, and
//!   hardware serial/device IDs.
//! - **Lightweight**: uses only `std`, `libc` on Unix, and direct Win32 FFI on
//!   Windows.

mod conflicts;
#[cfg(all(windows, feature = "editor"))]
pub(crate) use conflicts::visit_processes;
mod session;
pub use session::Session;
#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(any(windows, test))]
mod windows;

#[cfg(test)]
mod tests;

use std::fs;
use std::path::{Path, PathBuf};

/// Diagnostic status severity for a single setup check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Good,
    Info,
    Warning,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            State::Good => "Ready",
            State::Info => "Note",
            State::Warning => "Needs attention",
        }
    }
}

/// A single human-readable diagnostic check result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub title: String,
    pub detail: String,
    pub state: State,
}

pub(crate) const DRIVER_MISSING: &str = "Virtual controller driver missing";
pub(crate) const LEGACY_INSTALLED: &str = "PadRelay Legacy is still installed";
pub(crate) const SIGNIN_STOPPED: &str = "Windows sign-in controller stopped (Experimental)";
pub(crate) const SIGNIN_NEEDS_UPDATE: &str =
    "Windows sign-in controller needs update (Experimental)";

/// A change PadRelay can start from a Check setup card. The check itself
/// never makes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    /// Install the usbip-win2 driver through Setup.
    Driver,
    /// Remove PadRelay Legacy through Setup, keeping its profiles and the driver.
    Legacy,
    /// Update the installed PadRelaySignIn service to match this copy.
    SigninUpdate,
    /// Start the installed PadRelaySignIn service.
    SigninStart,
}

impl Line {
    pub fn fix(&self) -> Option<Fix> {
        match self.title.as_str() {
            DRIVER_MISSING => Some(Fix::Driver),
            LEGACY_INSTALLED => Some(Fix::Legacy),
            SIGNIN_NEEDS_UPDATE => Some(Fix::SigninUpdate),
            SIGNIN_STOPPED => Some(Fix::SigninStart),
            _ => None,
        }
    }
}

/// Whether PadRelay Legacy is installed for this user (Windows only).
pub fn legacy_installed() -> bool {
    #[cfg(windows)]
    {
        windows::legacy_installed()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Results of an on-demand local setup and access check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    pub lines: Vec<Line>,
}

impl Health {
    /// Run all platform-appropriate read-only setup checks on demand.
    ///
    /// Callers should invoke this off the UI thread.
    pub fn scan() -> Self {
        Self::scan_for(Session::Reader(crate::input::Source::Direct))
    }

    pub fn scan_for(session: Session) -> Self {
        let steam = matches!(session, Session::Reader(crate::input::Source::Steam));
        let exe_dir = current_exe_dir();
        let mut lines = Vec::new();

        let sdl_name = sdl_library_name();
        let sdl_status = inspect_sdl_in_dir(exe_dir.as_deref(), sdl_name, !cfg!(windows));
        lines.push(evaluate_sdl(sdl_status, sdl_name));

        #[cfg(windows)]
        {
            lines.extend(windows::scan_windows(exe_dir.as_deref()));
        }

        #[cfg(target_os = "linux")]
        {
            lines.extend(linux::scan_linux(!steam));
        }

        lines.push(conflicts::for_source(
            conflicts::scan_running_conflicts(),
            steam,
        ));

        Self { lines }
    }

    /// Format a privacy-safe plain-text summary suitable for copying to the clipboard.
    ///
    /// Never includes personal paths, usernames, arbitrary process lists, or
    /// device/hardware IDs.
    pub fn summary(&self) -> String {
        let mut out = String::from("PadRelay Setup Check");
        for line in &self.lines {
            out.push('\n');
            out.push_str(&line.title);
            out.push_str(": ");
            out.push_str(line.state.label());
            out.push_str(" — ");
            out.push_str(&line.detail);
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SdlStatus {
    Ready,
    Missing,
    InvalidFile,
    UnknownExeDir,
}

fn current_exe_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    if dir.is_absolute() {
        Some(dir.to_path_buf())
    } else {
        None
    }
}

fn sdl_library_name() -> &'static str {
    if cfg!(windows) {
        "SDL3.dll"
    } else if cfg!(target_os = "macos") {
        "libSDL3.dylib"
    } else {
        "libSDL3.so.0"
    }
}

fn inspect_sdl_in_dir(
    exe_dir: Option<&Path>,
    lib_name: &'static str,
    allow_symlink: bool,
) -> SdlStatus {
    let Some(dir) = exe_dir else {
        return SdlStatus::UnknownExeDir;
    };
    let path = dir.join(lib_name);
    if allow_symlink {
        match fs::metadata(&path) {
            Ok(meta) if meta.is_file() => SdlStatus::Ready,
            Ok(_) => SdlStatus::InvalidFile,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => SdlStatus::Missing,
            Err(_) => SdlStatus::InvalidFile,
        }
    } else {
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return SdlStatus::Missing,
            Err(_) => return SdlStatus::InvalidFile,
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return SdlStatus::InvalidFile;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                return SdlStatus::InvalidFile;
            }
        }
        SdlStatus::Ready
    }
}

fn evaluate_sdl(status: SdlStatus, lib_name: &str) -> Line {
    match status {
        SdlStatus::Ready => Line {
            title: "Controller input library ready".to_string(),
            detail: format!("Local SDL3 library ({lib_name}) is present next to PadRelay."),
            state: State::Good,
        },
        SdlStatus::Missing => Line {
            title: "Controller input library missing".to_string(),
            detail: format!(
                "{lib_name} wasn't found next to PadRelay, so Steam Controllers can't be read. Reinstall or re-extract PadRelay so {lib_name} stays in the same folder as the app."
            ),
            state: State::Warning,
        },
        SdlStatus::InvalidFile => Line {
            title: "Controller input library invalid".to_string(),
            detail: format!(
                "{lib_name} next to PadRelay isn't a regular file. Reinstall or re-extract PadRelay to restore it."
            ),
            state: State::Warning,
        },
        SdlStatus::UnknownExeDir => Line {
            title: "Couldn't check controller input library".to_string(),
            detail: "Couldn't locate PadRelay's app folder to verify the local SDL3 library."
                .to_string(),
            state: State::Info,
        },
    }
}
