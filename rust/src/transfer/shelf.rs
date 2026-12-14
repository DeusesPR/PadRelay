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
        let dir = store.directory().join("layouts");
        if !regular_folder(&dir)
            || self.path.parent() != Some(dir.as_path())
            || self.path.extension().is_none_or(|s| s != "json")
        {
            return Err("Only copies in My layouts can be removed.".into());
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
    let dir = dir.join("layouts");
    if !dir.exists() {
        return Ok(Vec::new());
    }
    if !regular_folder(&dir) {
        return Err("My layouts needs a local folder.".into());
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
        let detail = format!("Local copy   ·   {} KB", meta.len().div_ceil(1024));
        let name = stem.to_owned();
        copies.push(CopyFile::at(path, name, detail, &meta));
    }
    newest_first(&mut copies);
    Ok(copies)
}

pub fn save_copy(store: &Store, name: &str, item: &Proposal) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty()
        || name.ends_with('.')
        || name.starts_with('.')
        || name.chars().count() > 96
        || name.contains(['\\', '/', ':', '?', '*', '"', '<', '>', '|'])
        || display(name) != name
    {
        return Err(
            "Use a layout name of up to 96 characters without path or filename symbols.".into(),
        );
    }
    let mut dir = store.directory().to_owned();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if !regular_folder(&dir) {
        return Err("Choose a local settings folder.".into());
    }
    dir.push("layouts");
    if let Err(e) = fs::create_dir(&dir)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(e.to_string());
    }
    if !regular_folder(&dir) {
        return Err("My layouts needs a local folder.".into());
    }
    let path = dir.join(format!("{name}.json"));
    item.export(store, &path, true)?;
    Ok(path)
}
