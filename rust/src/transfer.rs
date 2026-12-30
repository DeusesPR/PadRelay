//! A player always chooses a source, reviews its controls and applies a draft.
//! File decoding never writes to either app's saved profiles.
mod earlier;
mod presets;
pub(crate) use presets::editor_pointer;
#[cfg(windows)]
pub(crate) use presets::enable_stock_pointer;
pub mod report;
mod shelf;
mod steam;
#[cfg(test)]
mod tests;
pub use earlier::earlier_profiles;
pub use presets::{preset_by_name, preset_catalog, presets};
pub use shelf::{CopyFile, list_copies, list_favorites, save_copy, save_favorite, suggested_name};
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
    pub description: Option<String>,
    pub layout: Layout,
    pub warnings: Vec<String>,
    pub(crate) sounds: BTreeMap<String, Vec<u8>>,
    earlier_sounds: Option<PathBuf>,
    /// Only for the separate, explicit "Add new games" operation.
    executables: Vec<PathBuf>,
}

impl Proposal {
    pub fn copy(title: &str, layout: &Layout) -> Self {
        Self {
            title: title.into(),
            description: None,
            layout: layout.clone(),
            warnings: vec![],
            sounds: BTreeMap::new(),
            earlier_sounds: None,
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
            description: None,
            layout: exchange.layout,
            sounds: exchange.sounds,
            warnings: exchange.warnings,
            earlier_sounds: None,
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
    pub fn offers_sound_copy(&self) -> bool {
        self.earlier_sounds.is_some() || !self.sounds.is_empty()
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
            earlier::Sounds::default().resolve(store, self.earlier_sounds.as_deref(), &mut cues)?;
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
                feedback::read_stored_wav(&dir, id)
                    .ok()
                    .or_else(|| feedback::read_stored_wav(self.earlier_sounds.as_deref()?, id).ok())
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
        return linux_library(path, None);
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

fn linux_library(path: &Path, signals: Option<&earlier::Signals>) -> Result<Vec<Proposal>, String> {
    let root = path
        .parent()
        .ok_or("Select the games.json file from the earlier app.")?;
    let mut result = Vec::new();
    let mut failed = 0;
    let default = root.join("profile.conf");
    if default.is_file() {
        let mut item = Proposal::earlier(migrate::linux(&read(&default, MIB / 2)?)?)?;
        item.title = "Default profile".into();
        if let Some(signals) = signals {
            signals.apply("", &mut item);
        }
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
            if let Some(signals) = signals {
                signals.apply(&id, &mut item);
            }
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

pub struct Addition {
    pub draft: Library,
    pub added: usize,
    pub skipped: usize,
    pub warnings: Vec<String>,
    pub desktop: bool,
    earlier_sounds: Vec<(usize, PathBuf)>,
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
        earlier_sounds: Vec::new(),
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
        let name = plan.draft.free_name(&p.title);
        let n = plan.draft.add(&name, paths[0].clone(), None)?;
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
        // A game collection can refer to older local WAVs. Keep planning
        // read-only. Only resolve those references after the user chooses.
        if p.attachments() != 0 {
            return Err("Use this shared layout in one game at a time.".into());
        }
        plan.desktop |= p.layout.uses_desktop();
        let layout = if let Some(dir) = &p.earlier_sounds {
            plan.earlier_sounds.push((n, dir.clone()));
            p.layout.clone()
        } else {
            p.install(store, true)?
        };
        let profile = Profile {
            layout,
            ..Default::default()
        };
        *plan.draft.profile_mut(n).unwrap() = profile;
        plan.added += 1;
    }
    plan.draft.validate()?;
    Ok(plan)
}
