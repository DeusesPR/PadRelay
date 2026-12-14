//! A player always chooses a source, reviews its controls and applies a draft.
//! File decoding never writes to either app's saved profiles.
pub mod report;
mod shelf;
mod steam;
#[cfg(test)]
mod tests;
pub use shelf::{CopyFile, list_copies, save_copy, suggested_name};
pub use steam::steam_files;

use crate::{
    feedback, games,
    layout::{Exchange, Layout, platform},
    migrate::{self, Controls},
    profiles::{Library, Profile, Store, regular_folder},
    steam_layout,
};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};
const MIB: u64 = 1024 * 1024;

pub struct Proposal {
    pub title: String,
    pub layout: Layout,
    pub warnings: Vec<String>,
    pub(crate) sounds: BTreeMap<String, Vec<u8>>,
    /// Only for the separate, explicit "Add new games" operation.
    executables: Vec<PathBuf>,
}

impl Proposal {
    pub fn copy(title: &str, layout: &Layout) -> Self {
        Self {
            title: title.into(),
            layout: layout.clone(),
            warnings: vec![],
            sounds: BTreeMap::new(),
            executables: vec![],
        }
    }
    fn from_exchange(exchange: Exchange, fallback: &str) -> Self {
        let title = if exchange.title.trim().is_empty() {
            fallback.to_owned()
        } else {
            exchange.title
        };
        Self {
            title,
            layout: exchange.layout,
            sounds: exchange.sounds,
            warnings: exchange.warnings,
            executables: vec![],
        }
    }
    fn earlier(c: Controls) -> Result<Self, String> {
        let exchange = Layout::decode_exchange(&c.json)?;
        let mut proposal = Self::from_exchange(exchange, &c.name);
        proposal.title = c.name;
        proposal.executables = c.executables;
        proposal.warnings.extend(c.warnings);
        Ok(proposal)
    }
    pub fn attachments(&self) -> usize {
        self.sounds.len()
    }
    pub fn has_audio(&self) -> bool {
        !feedback::custom_ids(&self.layout.cues()).is_empty()
    }
    pub fn has_associations(&self) -> bool {
        !self.executables.is_empty()
    }
    pub fn install(&self, store: &Store, include: bool) -> Result<Layout, String> {
        let mut cues = self.layout.cues();
        feedback::validate_sounds(&cues, &self.sounds)?;
        if include {
            for (id, bytes) in &self.sounds {
                store.install_sound(id, bytes, None)?;
            }
            let dir = store.sounds_dir();
            feedback::replace_missing(&mut cues, |id| feedback::read_stored_wav(&dir, id).is_ok());
        } else {
            feedback::use_builtin_sounds(&mut cues);
        }
        let mut layout = self.layout.clone();
        for (i, cue) in cues.into_iter().enumerate() {
            layout.set_cue(i + 1, cue)?;
        }
        Ok(layout)
    }
    /// Export always goes through the portable schema. In particular, an
    /// imported legacy profile's title/paths, comments and raw VDF stay private.
    pub fn export(&self, store: &Store, path: &Path, include: bool) -> Result<(), String> {
        self.export_layout(store, path, include, &self.layout)
    }
    pub fn export_for_earlier_versions(
        &self,
        store: &Store,
        path: &Path,
        include: bool,
    ) -> Result<(), String> {
        self.export_layout(store, path, include, &self.layout.for_earlier_versions())
    }
    fn export_layout(
        &self,
        store: &Store,
        path: &Path,
        include: bool,
        layout: &Layout,
    ) -> Result<(), String> {
        feedback::check_export_destination(path, store.directory())?;
        if fs::symlink_metadata(path).is_ok() {
            return Err("Choose a new filename to keep the existing file.".into());
        }
        let dir = store.directory();
        if let Some(parent) = path.parent() {
            // Never write a shared layout into private backup or audio storage.
            for name in ["backups", "sounds"] {
                let blocked = dir.join(name);
                if parent.starts_with(&blocked)
                    || (blocked.exists()
                        && parent.canonicalize().is_ok_and(|real| {
                            blocked.canonicalize().is_ok_and(|b| real.starts_with(b))
                        }))
                {
                    return Err("Choose a folder outside PadRelay’s backups and sounds.".into());
                }
            }
        }
        if include {
            let dir = store.sounds_dir();
            let audio = feedback::bundle_sounds(&layout.cues(), &self.sounds, |id| {
                feedback::read_stored_wav(&dir, id).ok()
            })?;
            layout.save_with_sounds(path, audio)
        } else {
            layout.save(path)
        }
    }
}

fn read(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let file = platform::open_regular_read(path)?;
    let mut body = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    if body.len() as u64 > max {
        return Err("This input is too large to import.".into());
    }
    Ok(body)
}

pub fn from_file(path: &Path) -> Result<Vec<Proposal>, String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if name.eq_ignore_ascii_case("standalone-profiles.json") {
        return migrate::windows(&read(path, 12 * MIB)?)?
            .into_iter()
            .map(Proposal::earlier)
            .collect();
    }
    if name.eq_ignore_ascii_case("games.json") {
        return linux_library(path);
    }
    if ext.eq_ignore_ascii_case("conf") {
        return Ok(vec![Proposal::earlier(migrate::linux(&read(
            path,
            MIB / 2,
        )?)?)?]);
    }
    let item = if ext.eq_ignore_ascii_case("vdf") {
        let steam = steam_layout::convert(&read(path, 4 * MIB)?)?;
        let mut proposal =
            Proposal::from_exchange(Layout::decode_exchange(&steam.json)?, "Steam layout");
        proposal.warnings.extend(steam.warnings);
        proposal
    } else if ext.eq_ignore_ascii_case("json") {
        Proposal::from_exchange(Layout::open_exchange(path)?, "PadRelay layout")
    } else {
        return Err(
            "Choose a PadRelay JSON layout, a Steam VDF or an earlier Linux .conf profile.".into(),
        );
    };
    Ok(vec![item])
}

fn linux_library(path: &Path) -> Result<Vec<Proposal>, String> {
    let root = path
        .parent()
        .ok_or("Select the games.json file from the earlier app.")?;
    let mut result = Vec::new();
    let mut failed = 0;
    let default = root.join("profile.conf");
    if default.is_file() {
        let mut item = Proposal::earlier(migrate::linux(&read(&default, MIB / 2)?)?)?;
        item.title = "Default profile".into();
        result.push(item);
    }
    let dir = root.join("games");
    let entries = migrate::linux_games(&read(path, 2 * MIB)?)?;
    let mut total = 0;
    if !entries.is_empty() && !regular_folder(&dir) {
        return Err("Choose games.json beside its original games folder.".into());
    }
    for (id, title, paths) in entries {
        let source = dir.join(format!("{id}.conf"));
        let Ok(buf) = read(&source, MIB / 2) else {
            failed += 1;
            continue;
        };
        total += buf.len();
        if total > 16 * MIB as usize {
            return Err(
                "Select the earlier .conf files individually. This library exceeds 16 MB.".into(),
            );
        }
        let parsed = migrate::linux(&buf).and_then(Proposal::earlier);
        if let Ok(mut item) = parsed {
            item.title = title;
            item.executables = paths;
            if item.executables.is_empty() {
                item.warnings.push("Select a local game to reuse these controls. The earlier profile has no exact executable path.".into());
            }
            result.push(item);
        } else {
            failed += 1;
        }
    }
    if result.is_empty() {
        return Err(
            "No readable profiles found. You can also import individual .conf files.".into(),
        );
    }
    if failed != 0 {
        for p in &mut result {
            p.warnings.push(format!(
                "{failed} earlier game files could not be read. Their originals are unchanged."
            ));
        }
    }
    Ok(result)
}

/// Look in the stable installation only after the player chooses Earlier profiles.
pub fn earlier_profiles(config_parent: &Path) -> Result<Vec<Proposal>, String> {
    let win = config_parent.join("PadRelay/data/standalone-profiles.json");
    let linux = config_parent.join("padrelay");
    let index = linux.join("games.json");
    let default = linux.join("profile.conf");
    let files = if cfg!(windows) {
        [win, index, default]
    } else {
        [index, default, win]
    };
    for path in files {
        if path.is_file() {
            return from_file(&path);
        }
    }
    Err("No earlier profiles found. Use Import to choose standalone-profiles.json, games.json or a .conf file.".into())
}

pub struct Addition {
    pub draft: Library,
    pub added: usize,
    pub skipped: usize,
    pub warnings: Vec<String>,
    pub desktop: bool,
}

/// Keep existing profiles intact even when one file from a multi-store game
/// already belongs to a different profile. Prefer skipping to splitting a game.
pub fn plan_games(
    current: &Library,
    proposals: &[Proposal],
    store: &Store,
) -> Result<Addition, String> {
    let mut plan = Addition {
        draft: current.clone(),
        added: 0,
        skipped: 0,
        warnings: Vec::new(),
        desktop: false,
    };
    let mut seen = HashSet::new();
    for p in proposals.iter().filter(|p| p.has_associations()) {
        let paths: Vec<_> = p
            .executables
            .iter()
            .filter(|path| {
                path.is_absolute()
                    && path.parent().is_some_and(games::local_directory)
                    && games::valid_executable(path)
            })
            .collect();
        if paths.is_empty()
            || p.executables
                .iter()
                .any(|path| plan.draft.find(path).is_some())
        {
            plan.skipped += 1;
            continue;
        }
        let n = plan.draft.add(&p.title, paths[0].clone(), None)?;
        for alias in paths.iter().skip(1) {
            plan.draft.link(n, (*alias).clone())?;
        }
        let mut warnings = p.warnings.clone();
        if paths.len() != p.executables.len() {
            warnings.push("Only executable paths available on this computer can be linked.".into());
        }
        for warning in warnings {
            if seen.insert(warning.clone()) {
                plan.warnings.push(warning);
            }
        }
        // Legacy decoders do not carry attachments. The confirmation can be
        // cancelled without installing any audio or changing a saved profile.
        if p.attachments() != 0 {
            return Err("Use this shared layout in one game at a time.".into());
        }
        plan.desktop |= p.layout.uses_desktop();
        let profile = Profile {
            layout: p.install(store, true)?,
            ..Default::default()
        };
        *plan.draft.profile_mut(n).unwrap() = profile;
        plan.added += 1;
    }
    plan.draft.validate()?;
    Ok(plan)
}
