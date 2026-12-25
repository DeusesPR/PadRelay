//! Local game discovery, executable validation, and active-game matching.
//!
//! # Guarantees and Constraints
//! - **Local-only**: inspects only local store metadata and verified local
//!   files; never accesses the network, spawns subprocesses, or launches games.
//! - **Bounded**: enforces hard limits on metadata file sizes, VDF nesting
//!   depth, visited directories, directory entries, and returned candidates.
//! - **Privacy**: emits no logs containing raw process names or file paths.
//! - **Zero work on empty watchlists**: [`running`] returns `None` immediately
//!   when `executables` is empty without performing OS queries or `/proc` scans.
//! - **Platform matching**:
//!   - Windows: matches the exact foreground window executable path via native
//!     Win32 FFI (`GetForegroundWindow`, `GetWindowThreadProcessId`,
//!     `OpenProcess`, `QueryFullProcessImageNameW`).
//!   - Linux: looks up the active X11 or Sway window when available. During
//!     play it can fall back to scanning the current user's processes in `/proc`,
//!     matching native binaries and Wine/Proton targets while ignoring desktop,
//!     Steam, and Wine background helpers and avoiding arbitrary command-line
//!     argument false positives.

mod discover;
pub(crate) use discover::{steam_libraries, steam_roots};
pub(crate) use select::local_directory;
mod match_proc;
mod watch;
pub use match_proc::{Focus, Matcher};
#[cfg(windows)]
pub use match_proc::{foreground_pid, process_open};
#[cfg(all(windows, feature = "editor"))]
pub(crate) use match_proc::{normalize_windows_path, win_executable};
pub use watch::{Matching, Players};
mod select;
#[cfg(all(target_os = "linux", feature = "editor"))]
mod sway;
pub(crate) mod vdf;
#[cfg(all(target_os = "linux", feature = "editor"))]
mod x11;
#[cfg(all(target_os = "linux", feature = "editor"))]
pub use x11::ReturnTarget;
#[cfg(all(target_os = "linux", feature = "editor"))]
pub(crate) use x11::session_name as local_x11;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

/// A locally discovered game installation with a verified plausible executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameCandidate {
    /// Human-readable display title from the store manifest.
    pub title: String,
    /// Verified absolute path to the selected game executable.
    pub executable: PathBuf,
    /// Other verified launch files in the same game's executable family.
    pub aliases: Vec<PathBuf>,
    /// Store identifier (e.g. `"Steam"`, `"Epic Games"`, `"GOG"`, `"Heroic"`, `"Lutris"`, `"Xbox"`).
    pub store: String,
}

/// Discover locally installed games across supported PC stores.
///
/// Selects only plausible, verified game executables on disk and skips
/// redistributables, runtimes, uninstallers, crash handlers, and helpers.
/// Results are deduplicated and deterministically sorted by title, store, and
/// executable path.
pub fn discover() -> Vec<GameCandidate> {
    discover::discover_all()
}

/// Return the index of the currently active/running game in `executables`.
///
/// Returns `None` immediately without OS queries or `/proc` access when
/// `executables` is empty.
///
/// - On Windows, matches the exact foreground window's executable path.
/// - On Linux, matches the focused X11 process or a running process in `/proc`,
///   handling both native binaries and Wine/Proton processes.
pub fn running(executables: &[PathBuf]) -> Option<usize> {
    if executables.is_empty() {
        return None;
    }
    match Matcher::new(executables).poll() {
        Focus::Game(index) => Some(index),
        Focus::PadRelay | Focus::Other => None,
    }
}

/// Return `true` if `path` is a valid existing local executable suitable for
/// manual selection.
///
/// Constraints:
/// - `path` must be absolute, contain no NUL bytes, and resolve to an existing
///   regular file.
/// - On Windows, `path` must have a `.exe` extension (case-insensitive) and
///   must not reference an NTFS alternate data stream (`:` after the drive
///   prefix).
/// - On Linux/Unix, `path` must either have a `.exe` extension
///   (case-insensitive, allowing Wine/Proton executables without Unix `+x`
///   permission bits) or have an execute permission bit set (`mode & 0o111 != 0`)
///   while not being a shared library (`.so`, `.so.*`, `.dll`).
pub fn valid_executable(path: &Path) -> bool {
    select::valid_executable(path)
}
