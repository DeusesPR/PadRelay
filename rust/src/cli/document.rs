//! A terminal edit either targets the same private library as the editor or
//! one explicitly named layout. A missing/invalid game never means Default.
use super::options::Args;
use crate::{
    layout::{self, Layout, platform},
    migrate,
    profiles::{self, Library, Store},
    transfer::{self, Proposal},
};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub(super) struct Document {
    pub layout: Layout,
    pub title: String,
    pub store: Store,
    pub library: Library,
    pub index: usize,
    file: Option<External>,
}

struct External {
    path: PathBuf,
    original: Option<Vec<u8>>,
    audio: BTreeMap<String, Vec<u8>>,
    conf: Option<String>,
}

pub(super) fn game(library: &Library, name: Option<&str>) -> Result<usize, String> {
    let Some(want) = name else { return Ok(0) };
    let mut indices = library
        .names()
        .enumerate()
        .filter(|(_, s)| s.eq_ignore_ascii_case(want));
    let (index, _) = indices
        .next()
        .ok_or("No saved profile with that name. Run profiles to list the names.")?;
    if indices.next().is_some() {
        return Err("Several saved games share that name. Rename one in the editor.".into());
    }
    Ok(index)
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let max = 8 * 1024 * 1024;
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(_) => {}
    }
    let mut data = Vec::new();
    platform::open_regular_read(path)?
        .take(max + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > max {
        return Err("Layout exceeds 8 MiB.".into());
    }
    Ok(Some(data))
}

const EMPTY_CONF: &str = "[general]\nname = Default\nrumble_scale = 100\n";

fn conf_layout(bytes: &[u8], editing: bool) -> Result<(String, Layout), String> {
    let staged = migrate::linux(bytes)?;
    if editing && staged.warnings.iter().any(|s| s.contains("Base layer")) {
        return Err(
            "This file uses a reserved set name. Export it to a new JSON layout first.".into(),
        );
    }
    for warning in staged.warnings {
        eprintln!("Note: {warning}");
    }
    Ok((staged.name, Layout::decode(&staged.json)?))
}

impl Document {
    pub fn draft(&self) -> (Layout, String, Option<String>) {
        (
            self.layout.clone(),
            self.title.clone(),
            self.conf().map(str::to_owned),
        )
    }
    pub fn revert(&mut self, (layout, title, conf): (Layout, String, Option<String>)) {
        self.layout = layout;
        self.title = title;
        if let Some(file) = &mut self.file {
            file.conf = conf;
        }
    }

    pub fn open(args: &Args, edit: bool) -> Result<Self, String> {
        let store = Store::open(&profiles::root()?)?;
        let Some(name) = args.get("profile") else {
            let library = store.load()?;
            let index = game(&library, args.get("game"))?;
            return Ok(Self {
                title: library.title(index).to_owned(),
                layout: library.profile(index).unwrap().layout.clone(),
                index,
                library,
                store,
                file: None,
            });
        };
        let path = std::path::absolute(name).map_err(|e| e.to_string())?;
        let format = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if format == "json" {
            layout::validate_portable_path(&path)?;
        } else if format != "conf" {
            return Err("Use --profile with a portable .json layout or Linux .conf file. Use import for other formats.".into());
        }
        if edit {
            layout::check_protected_path_for_write(&path)?;
            if let Some(parent) = path.parent() {
                for private in ["backups", "sounds"] {
                    let dir = store.directory().join(private);
                    if parent.starts_with(&dir)
                        || parent
                            .canonicalize()
                            .is_ok_and(|p| dir.canonicalize().is_ok_and(|b| p.starts_with(b)))
                    {
                        return Err("Use a file outside the backups and sounds folders.".into());
                    }
                }
            }
        }
        let original = read(&path)?;
        if !edit && original.is_none() {
            return Err("The selected profile file does not exist.".into());
        }
        let mut conf = None;
        let mut audio = BTreeMap::new();
        let (title, layout) = if format == "conf" {
            let bytes = original.as_deref().unwrap_or(EMPTY_CONF.as_bytes());
            let pair = conf_layout(bytes, edit)?;
            conf = Some(
                std::str::from_utf8(bytes)
                    .map_err(|e| e.to_string())?
                    .to_string(),
            );
            pair
        } else if let Some(bytes) = original.as_ref() {
            let exchange = Layout::decode_exchange(bytes)?;
            if edit
                && (!exchange.warnings.is_empty()
                    || exchange.layout.cues().iter().any(|c| {
                        crate::feedback::valid_custom_id(&c.on_sound)
                            || crate::feedback::valid_custom_id(&c.off_sound)
                    }) && exchange.sounds.is_empty())
            {
                return Err("This layout has notes, source data or missing audio. Export a separate copy to edit.".into());
            }
            audio = exchange.sounds;
            (exchange.title, exchange.layout)
        } else {
            ("My layout".to_owned(), Layout::default())
        };
        Ok(Self {
            title,
            layout,
            store,
            index: 0,
            library: Library::default(),
            file: Some(External {
                path,
                original,
                audio,
                conf,
            }),
        })
    }

    pub fn is_conf(&self) -> bool {
        self.conf().is_some()
    }
    fn conf(&self) -> Option<&str> {
        self.file.as_ref()?.conf.as_deref()
    }
    pub fn show(&self) -> Result<String, String> {
        if let Some(text) = self.conf() {
            return Ok(text.into());
        }
        self.layout
            .portable_json(self.title.clone(), BTreeMap::new())
    }

    pub fn reset(&mut self) -> Result<(), String> {
        if self.is_conf() {
            self.layout = conf_layout(EMPTY_CONF.as_bytes(), true)?.1;
        } else {
            self.layout = Layout::default();
        }
        if let Some(conf) = self.file.as_mut().and_then(|file| file.conf.as_mut()) {
            *conf = EMPTY_CONF.into();
        }
        Ok(())
    }

    pub fn patch(&mut self, section: &str, updates: &[(&str, String)]) -> Result<(), String> {
        if let Some(text) = self.file.as_mut().and_then(|f| f.conf.as_mut()) {
            let next = super::conf::edit(text, section, updates)?;
            let (title, layout) = conf_layout(next.as_bytes(), true)?;
            self.layout = layout;
            self.title = title;
            *text = next;
        }
        Ok(())
    }

    pub fn save(&mut self) -> Result<(), String> {
        let Some(file) = self.file.as_mut() else {
            self.library
                .profile_mut(self.index)
                .ok_or("The selected game is missing.")?
                .layout = self.layout.clone();
            // The app lists these copies under Go back to earlier controls.
            let before = self.store.load()?;
            if before != Library::default() {
                self.store.keep(&before)?;
            }
            if let Some(message) = self.store.save(&self.library)? {
                eprintln!("Note: {message}");
            }
            return Ok(());
        };
        let bytes = if let Some(s) = &file.conf {
            s.as_bytes().to_vec()
        } else {
            let audio = if self.layout.layer_count() > 1 {
                file.audio.clone()
            } else {
                BTreeMap::new()
            };
            let json = self.layout.portable_json(self.title.clone(), audio)?;
            Layout::decode_exchange(json.as_bytes())?;
            json.into_bytes()
        };
        layout::check_protected_path_for_write(&file.path)?;
        if read(&file.path)? != file.original {
            return Err("The layout changed outside this session. Reopen it before saving.".into());
        }
        if file.original.as_ref() != Some(&bytes) {
            profiles::write_bytes(&file.path, &bytes, file.original.is_some())?;
            file.original = Some(bytes);
        }
        Ok(())
    }

    pub fn proposal(&self) -> Proposal {
        let mut proposal = Proposal::copy(&self.title, &self.layout);
        if let Some(file) = self.file.as_ref() {
            proposal.sounds = file.audio.clone();
        }
        proposal
    }
}

fn review(index: usize, item: &Proposal, detail: bool, compare: Option<(&Layout, bool)>) {
    eprintln!(
        "{}. {} · {} sets · {}% game vibration · {} attached sounds",
        index + 1,
        item.title,
        item.layout.layer_count(),
        100 - item.layout.reduction(),
        item.attachments()
    );
    if !detail && item.layout.uses_desktop() {
        eprintln!("   This layout includes keyboard or mouse actions.");
    }
    if detail {
        let report = match compare {
            Some((current, custom)) => transfer::report::changes(current, item, custom),
            None => transfer::report::lines(item),
        };
        for line in report {
            if let Some(before) = line.before {
                eprintln!("     {}  ·  {before}  →  {}", line.title, line.detail);
            } else if line.detail.is_empty() {
                eprintln!("   {}", line.title);
            } else {
                eprintln!("     {}  ·  {}", line.title, line.detail);
            }
        }
    } else if !item.warnings.is_empty() {
        eprintln!("   {} import notes", item.warnings.len());
    }
}

pub(super) fn import(args: &Args) -> Result<(), String> {
    let proposals = transfer::from_file(Path::new(&args.words[0]))?;
    if proposals.is_empty() {
        return Err("No layouts found.".into());
    }
    let requested = args.number("index", 1usize)?;
    let index = requested
        .checked_sub(1)
        .filter(|i| *i < proposals.len())
        .ok_or("No layout at that index.")?;
    if args.verb == "validate" || !args.has("apply") {
        let target = if args.has("changes") {
            if proposals.len() > 1 && !args.has("index") {
                return Err("Use --index N to compare one layout.".into());
            }
            let document = Document::open(args, false)?;
            eprintln!("Changes to {}", document.title);
            Some(document.layout)
        } else {
            None
        };
        for (i, p) in proposals.iter().enumerate() {
            if args.has("index") && index != i {
                continue;
            }
            review(
                i,
                p,
                proposals.len() == 1 || args.has("index"),
                target.as_ref().map(|current| (current, args.has("sounds"))),
            );
        }
        if args.verb == "import" {
            if proposals.len() > 1 && !args.has("index") {
                eprintln!("Use --index N to review a single layout.");
            }
            eprintln!("Nothing saved. Review the file before using --apply.");
        }
        return Ok(());
    }
    if proposals.len() > 1 && !args.has("index") {
        return Err("Use --index N to choose one of the listed layouts.".into());
    }
    let item = &proposals[index];
    review(index, item, false, None);
    for warning in &item.warnings {
        eprintln!("   {warning}");
    }
    if !item.warnings.is_empty() && !args.has("accept-warnings") {
        return Err("Review the warnings before using --accept-warnings.".into());
    }
    let mut target = Document::open(args, true)?;
    target.layout = item.install(&target.store, args.has("sounds"))?;
    target.save()?;
    eprintln!("Saved controls for {}.", target.title);
    Ok(())
}

pub(super) fn preset(args: &Args) -> Result<String, String> {
    let name = &args.words[0];
    if name.eq_ignore_ascii_case("list") {
        let mut out = String::new();
        for (slug, title, desc) in transfer::preset_catalog() {
            out.push_str(&format!("{slug}\t{title}\t{desc}\n"));
        }
        return Ok(out);
    }
    let item = transfer::preset_by_name(name)
        .ok_or_else(|| format!("Unknown preset '{name}'. Run 'preset list' to see options."))?;
    if !args.has("apply") {
        let target = Document::open(args, false)?;
        eprintln!("Changes to {}", target.title);
        review(0, &item, true, Some((&target.layout, false)));
        eprintln!("Nothing saved. Add --apply to save this preset.");
        return Ok(String::new());
    }
    let mut target = Document::open(args, true)?;
    target.layout = item.install(&target.store, false)?;
    target.save()?;
    Ok(format!(
        "Applied preset '{}' to {}.\n",
        item.title, target.title
    ))
}
