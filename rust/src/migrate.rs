//! Isolated legacy profile decoders for player-initiated migration to Rust.
//!
//! This module performs no file I/O, no network I/O, no UI, and no live device
//! or personal store access. It decodes in-memory bytes from legacy Windows
//! (`standalone-profiles.json`) and legacy Linux (`*.conf`, `games.json`)
//! formats into staged `padrelay-layout-1` JSON plus local association metadata
//! and explicit migration warnings.

mod linux;
mod schema;
mod windows;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

/// A migrated control layout staged as `padrelay-layout-1` JSON together with
/// local display name, associated game executables, and explicit warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Controls {
    pub name: String,
    pub executables: Vec<PathBuf>,
    pub json: Vec<u8>,
    pub warnings: Vec<String>,
}

/// Decode a legacy Windows `standalone-profiles.json` file into the default
/// profile followed by each game profile.
///
/// Private game/alias/title metadata is stripped from the staged
/// `padrelay-layout-1` JSON while retained in [`Controls::name`] and
/// [`Controls::executables`]. Local device/private fields such as calibration
/// and battery alerts are ignored explicitly with warnings when present.
pub fn windows(bytes: &[u8]) -> Result<Vec<Controls>, String> {
    windows::decode_windows(bytes)
}

/// Decode a legacy Linux `*.conf` profile into staged `padrelay-layout-1` JSON.
///
/// Supports all 48 button sources, all 7 analog axes, all 10 button control
/// modes, keyboard (`key-*`), mouse, `open-editor`, simultaneous (`also`)
/// outputs, and action sets (including chords and hold delays).
pub fn linux(bytes: &[u8]) -> Result<Controls, String> {
    linux::decode_linux(bytes)
}

/// Decode a legacy Linux `games.json` index into `(safe_id, display_name, executables)`
/// triples.
///
/// Executable paths are extracted solely from `exe_path` (never synthesized
/// from `install_dir`, `exe_names`, or other fields) and filtered to plausible
/// native Linux or Proton/Wine game executables. When no plausible executable
/// can be determined, the returned `Vec<PathBuf>` is empty.
pub fn linux_games(bytes: &[u8]) -> Result<Vec<(String, String, Vec<PathBuf>)>, String> {
    linux::decode_linux_games(bytes)
}
