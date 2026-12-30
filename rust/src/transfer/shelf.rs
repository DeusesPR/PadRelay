use super::*;
use std::time::UNIX_EPOCH;

#[derive(Clone, Debug)]
pub struct CopyFile {
    pub title: String,
    pub path: PathBuf,
    pub detail: String,
    pub(super) modified: u64,
}

pub(super) fn display(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(128)
        .collect()
}

impl CopyFile {
    pub(super) fn at(path: PathBuf, title: String, detail: String, meta: &fs::Metadata) -> Self {
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |n| n.as_secs());
        Self {
            title: display(&title),
            path,
            detail: display(&detail),
            modified,
        }
    }

    pub fn remove(&self, store: &Store) -> Result<(), String> {
        let dir = self.path.parent().ok_or("Missing layout folder.")?;
        if (dir != store.directory().join("layouts") && dir != store.directory().join("favorites"))
            || !regular_folder(dir)
            || self.path.extension().is_none_or(|s| s != "json")
        {
            return Err("Only saved copies and favorites can be removed.".into());
        }
        platform::verify_regular_save_target(&self.path)?;
        fs::remove_file(&self.path).map_err(|e| e.to_string())
    }
}

pub(super) fn newest_first(files: &mut [CopyFile]) {
    files.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.path.cmp(&b.path))
    });
}

pub fn list_copies(dir: &Path) -> Result<Vec<CopyFile>, String> {
    list_saved(dir.join("layouts"), "Local copy")
}

pub fn list_favorites(dir: &Path) -> Result<Vec<CopyFile>, String> {
    list_saved(dir.join("favorites"), "Favorite")
}

fn list_saved(dir: PathBuf, label: &str) -> Result<Vec<CopyFile>, String> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    if !regular_folder(&dir) {
        return Err("Saved copies need a folder on this PC.".into());
    }
    let mut copies = Vec::new();
    for entry in fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .take(4096)
        .flatten()
    {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > 8 * MIB {
            continue;
        }
        let detail = format!("{label}   ·   {} KB", meta.len().div_ceil(1024));
        let name = stem.to_owned();
        copies.push(CopyFile::at(path, name, detail, &meta));
    }
    newest_first(&mut copies);
    Ok(copies)
}

const FILE_SYMBOLS: [char; 9] = ['\\', '/', ':', '?', '*', '"', '<', '>', '|'];

/// A title comes from a game, imported file or public layout. It is a
/// suggestion for the name field only. Never interpret it as a path.
pub fn suggested_name(title: &str, duplicate: bool) -> String {
    let suffix = if duplicate { " copy" } else { "" };
    let clean = display(title).replace(FILE_SYMBOLS, " ");
    let root = clean.trim_matches(|c: char| c.is_whitespace() || c == '.');
    let mut stem = String::new();
    for c in root.chars().take(96 - suffix.len()) {
        if stem.len() + c.len_utf8() + suffix.len() > 250 {
            break;
        }
        stem.push(c);
    }
    let stem = stem.trim_end_matches([' ', '.']);
    let suggestion = format!("{stem}{suffix}");
    if !stem.is_empty() && copy_filename(&suggestion).is_ok() {
        suggestion
    } else {
        format!("Controller layout{suffix}")
    }
}

fn copy_filename(name: &str) -> Result<String, String> {
    if name.is_empty()
        || name.ends_with('.')
        || name.starts_with('.')
        || name.chars().count() > 96
        || name.contains(FILE_SYMBOLS)
        || display(name) != name
    {
        return Err(
            "Use a layout name of up to 96 characters without path or filename symbols.".into(),
        );
    }
    let filename = format!("{name}.json");
    crate::layout::validate_portable_path(Path::new(&filename))?;
    Ok(filename)
}

/// Write a separate portable layout. Even if the user chooses to keep
/// incoming audio in the file, this does not install it into the sound bank.
pub fn save_copy(
    store: &Store,
    name: &str,
    item: &Proposal,
    include_sounds: bool,
) -> Result<PathBuf, String> {
    save_in(store, "layouts", name, item, include_sounds)
}

pub fn save_favorite(
    store: &Store,
    name: &str,
    item: &Proposal,
    include_sounds: bool,
) -> Result<PathBuf, String> {
    save_in(store, "favorites", name, item, include_sounds)
}

fn save_in(
    store: &Store,
    folder: &str,
    name: &str,
    item: &Proposal,
    include_sounds: bool,
) -> Result<PathBuf, String> {
    let filename = copy_filename(name.trim())?;
    let mut dir = store.directory().to_owned();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if !regular_folder(&dir) {
        return Err("Choose a local settings folder.".into());
    }
    dir.push(folder);
    if let Err(e) = fs::create_dir(&dir)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(e.to_string());
    }
    if !regular_folder(&dir) {
        return Err("Saved copies need a folder on this PC.".into());
    }
    let path = dir.join(filename);
    item.export(store, &path, include_sounds)?;
    Ok(path)
}
