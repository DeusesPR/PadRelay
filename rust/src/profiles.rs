//! Private game library. Only a single Layout can cross the sharing boundary.
use crate::{
    analog::Tuning,
    calibration::Calibration,
    feedback,
    layout::{Layout, platform},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub layout: Layout,
    pub tuning: Tuning,
}

const MAX_PRIVATE: u64 = 12 * 1024 * 1024;
const MAX_GAMES: usize = 256;
const KEEP_BACKUPS: usize = 3;
const VERSION: u8 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Game {
    pub name: String,
    pub executables: Vec<PathBuf>,
    pub profile: Profile,
    // Snapshots of the same game share an allocation during a session. This
    // lets a pin follow a moved executable through Undo and Play saved even
    // if another game now uses its old path. The unit values compare equal,
    // so a reload still compares cleanly and nothing extra is written to disk.
    #[serde(skip)]
    lineage: Arc<()>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    version: u8,
    pub default: Profile,
    pub games: Vec<Game>,
    /// Measurements and alert preferences belong to the local controller slots.
    /// They are never embedded in a game layout.
    #[serde(default)]
    pub calibration: [Calibration; 4],
    #[serde(default)]
    pub battery_alert: u8,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            version: VERSION,
            default: Profile::default(),
            games: vec![],
            calibration: Default::default(),
            battery_alert: 0,
        }
    }
}

fn path_key(p: &Path) -> Result<String, String> {
    let text = p
        .to_str()
        .filter(|t| !t.contains('\0') && t.len() <= 32768 && p.is_absolute())
        .ok_or("Choose a local game executable.")?;
    Ok(if cfg!(windows) {
        text.replace('/', "\\").to_lowercase()
    } else {
        text.to_owned()
    })
}

fn validate_title(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name.chars().count() > 128
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return Err("Choose a game name between 1 and 128 characters.".into());
    }
    Ok(())
}

impl Library {
    pub fn profile(&self, n: usize) -> Option<&Profile> {
        if n == 0 {
            Some(&self.default)
        } else {
            self.games.get(n - 1).map(|g| &g.profile)
        }
    }
    pub fn profile_mut(&mut self, n: usize) -> Option<&mut Profile> {
        if n == 0 {
            Some(&mut self.default)
        } else {
            self.games.get_mut(n - 1).map(|g| &mut g.profile)
        }
    }
    pub fn title(&self, n: usize) -> &str {
        n.checked_sub(1)
            .and_then(|i| self.games.get(i))
            .map_or("All games", |g| g.name.as_str())
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        (0..=self.games.len()).map(|i| self.title(i))
    }
    pub fn match_list(&self) -> (Vec<PathBuf>, Vec<usize>) {
        self.games
            .iter()
            .enumerate()
            .flat_map(|(i, g)| g.executables.iter().cloned().map(move |p| (p, i + 1)))
            .unzip()
    }
    pub fn find(&self, path: &Path) -> Option<usize> {
        let key = path_key(path).ok()?;
        self.games
            .iter()
            .position(|g| {
                g.executables
                    .iter()
                    .any(|p| path_key(p).as_ref() == Ok(&key))
            })
            .map(|i| i + 1)
    }
    /// Resolve an index from a different revision. A separately loaded
    /// database (such as a backup) can only be matched by a linked file.
    pub fn corresponding(&self, previous: &Self, index: usize) -> Option<usize> {
        if index == 0 {
            return Some(0);
        }
        let game = previous.games.get(index - 1)?;
        self.games
            .iter()
            .position(|g| Arc::ptr_eq(&g.lineage, &game.lineage))
            .map(|i| i + 1)
            .or_else(|| game.executables.iter().find_map(|p| self.find(p)))
    }
    /// Adding a previously seen executable opens its existing profile without replacing it.
    pub fn add(
        &mut self,
        name: &str,
        path: PathBuf,
        start: Option<usize>,
    ) -> Result<usize, String> {
        path_key(&path)?;
        if let Some(n) = self.find(&path) {
            return Ok(n);
        }
        if self.games.len() >= MAX_GAMES {
            return Err("The game library is full.".into());
        }
        let name = name.trim();
        validate_title(name)?;
        let profile = match start {
            None => Profile::default(),
            Some(n) => self.profile(n).ok_or("Select a profile to copy.")?.clone(),
        };
        self.games.push(Game {
            name: name.to_owned(),
            executables: vec![path],
            profile,
            lineage: Arc::default(),
        });
        Ok(self.games.len())
    }
    fn game_mut(&mut self, index: usize) -> Result<&mut Game, String> {
        index
            .checked_sub(1)
            .and_then(|i| self.games.get_mut(i))
            .ok_or("Choose a game profile first.".into())
    }
    /// The pin menu already reserves Automatic and the default profile, which
    /// older versions show as "Default profile".
    /// Older libraries with duplicate names remain readable.
    pub fn name_taken(&self, title: &str, except: Option<usize>) -> bool {
        let name = title.trim();
        ["Automatic", "Default profile"]
            .iter()
            .any(|used| used.eq_ignore_ascii_case(name))
            || self
                .names()
                .enumerate()
                .any(|(i, other)| Some(i) != except && other.eq_ignore_ascii_case(name))
    }
    /// This name, or the first numbered one that no profile uses. For games
    /// that arrive without anyone choosing their name.
    pub fn free_name(&self, title: &str) -> String {
        let title = title.trim();
        let mut name = title.to_owned();
        for n in 2.. {
            if !self.name_taken(&name, None) {
                break;
            }
            let number = format!(" ({n})");
            name = title.chars().take(128 - number.len()).collect::<String>() + &number;
        }
        name
    }
    pub fn rename(&mut self, index: usize, title: &str) -> Result<(), String> {
        let title = title.trim();
        validate_title(title)?;
        if self.title(index) != title && self.name_taken(title, Some(index)) {
            return Err("That name is in use. Choose another profile name.".into());
        }
        self.game_mut(index)?.name = title.to_owned();
        Ok(())
    }
    /// Change only the link. Neither the old file nor the new one is modified.
    pub fn relink(&mut self, index: usize, file: usize, path: PathBuf) -> Result<(), String> {
        let key = path_key(&path)?;
        let current = self
            .game_mut(index)?
            .executables
            .get(file)
            .ok_or("Choose a linked game file.")?;
        if key == path_key(current)? {
            return Ok(());
        }
        if self.find(&path).is_some() {
            return Err("This file already has a game profile.".into());
        }
        self.game_mut(index)?.executables[file] = path;
        Ok(())
    }
    pub fn unlink(&mut self, index: usize, file: usize) -> Result<(), String> {
        let files = &mut self.game_mut(index)?.executables;
        if file >= files.len() {
            return Err("Choose a linked game file.".into());
        }
        if files.len() == 1 {
            return Err("Keep one game file linked or remove the profile.".into());
        }
        files.remove(file);
        Ok(())
    }
    pub fn link(&mut self, game: usize, path: PathBuf) -> Result<(), String> {
        path_key(&path)?;
        if self.find(&path).is_some() {
            return Err("This file already has a game profile.".into());
        }
        let g = self.game_mut(game)?;
        if g.executables.len() >= 16 {
            return Err("A game can have up to 16 linked files.".into());
        }
        g.executables.push(path);
        Ok(())
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION || self.games.len() > MAX_GAMES {
            return Err("Unsupported profile database.".into());
        }
        if !self.calibration.iter().all(Calibration::valid) {
            return Err("Controller calibration is out of range.".into());
        }
        if !crate::feedback::valid_threshold(self.battery_alert) {
            return Err("Choose a low battery alert between 5% and 50%, or Off.".into());
        }
        let mut paths = HashSet::new();
        for g in &self.games {
            validate_title(&g.name)?;
            if !(1..=16).contains(&g.executables.len()) {
                return Err("Invalid number of game files.".into());
            }
            for p in &g.executables {
                if !paths.insert(path_key(p)?) {
                    return Err("A game file is linked to more than one profile.".into());
                }
            }
        }
        Ok(())
    }

    fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_PRIVATE {
            return Err("Profile database is too large.".into());
        }
        #[derive(Deserialize)]
        struct Header {
            version: u8,
        }
        let version = serde_json::from_slice::<Header>(bytes)
            .map_err(|e| format!("Could not read profiles. {e}"))?
            .version;
        let value = match version {
            1 | 3 => Self {
                default: serde_json::from_slice(bytes).map_err(|e| e.to_string())?,
                ..Self::default()
            },
            VERSION => serde_json::from_slice::<Self>(bytes)
                .map_err(|e| format!("Could not open profiles. {e}"))?,
            _ => return Err("A different version of PadRelay saved these settings.".into()),
        };
        value.validate()?;
        Ok(value)
    }
}

pub fn root() -> Result<PathBuf, String> {
    let mut root = std::env::var_os(if cfg!(windows) {
        "APPDATA"
    } else {
        "XDG_CONFIG_HOME"
    })
    .map(PathBuf::from)
    .filter(|p| p.is_absolute());
    if root.is_none() && !cfg!(windows) {
        root = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(".config"));
    }
    Ok(root
        .ok_or("Could not find your settings folder.")?
        .join("PadRelay-Next"))
}

pub(crate) fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    platform::open_regular_read(path)?
        .take(MAX_PRIVATE + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_PRIVATE {
        return Err("Profile database is too large.".into());
    }
    Ok(data)
}
pub(crate) fn write_bytes(path: &Path, data: &[u8], replace: bool) -> Result<(), String> {
    let dir = path.parent().ok_or("Invalid settings folder.")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if !regular_folder(dir) {
        return Err("Choose a local settings folder.".into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    tmp.write_all(data)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    if replace {
        tmp.persist(path)
    } else {
        tmp.persist_noclobber(path)
    }
    .map_err(|e| e.error.to_string())?;
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Backup {
    pub path: PathBuf,
    pub date: u64,
    pub games: usize,
}

pub(crate) const DISPLAY_FILE: &str = "padrelay-next-display.json";

/// Display choices apply immediately and are never part of a controller layout.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DisplayOptions {
    /// None follows a contrast theme on the desktop. The file keeps the name
    /// from when true still meant high contrast.
    #[serde(rename = "contrast")]
    pub oled: Option<bool>,
    pub open_maximized: bool,
    pub reduce_motion: bool,
    pub play_on_switch: bool,
    // Keep older installations' settings readable unless the user opts out.
    #[serde(skip_serializing_if = "on_by_default")]
    pub protect_input: bool,
    /// Point and click in PadRelay's own window with the controller.
    #[serde(skip_serializing_if = "pointer_by_default")]
    pub pad_pointer: bool,
}

fn on_by_default(enabled: &bool) -> bool {
    *enabled
}

// Only Windows can tell that Steam already moves the pointer from this pad.
const PAD_POINTER: bool = cfg!(windows);
fn pointer_by_default(enabled: &bool) -> bool {
    *enabled == PAD_POINTER
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            oled: None,
            open_maximized: false,
            reduce_motion: false,
            play_on_switch: true,
            protect_input: true,
            pad_pointer: PAD_POINTER,
        }
    }
}

pub struct Store {
    path: PathBuf,
    original: Option<Vec<u8>>,
}

pub(crate) fn regular_folder(dir: &Path) -> bool {
    fs::symlink_metadata(dir).is_ok_and(|m| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
        m.is_dir()
    })
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let path = dir.join("preferences.json");
        let original = match fs::symlink_metadata(&path) {
            Ok(_) => Some(read_bytes(&path)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        Ok(Self { path, original })
    }
    /// A saved profile implies the user already knows this editor. Opening
    /// the guide should never create or touch the preferences file.
    pub fn needs_welcome(&self) -> bool {
        self.original.is_none()
            && matches!(fs::symlink_metadata(self.directory().join("welcome.seen")),
               Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    }

    pub fn dismiss_welcome(&self) -> std::io::Result<()> {
        let dir = self.directory();
        fs::create_dir_all(dir)?;
        if !regular_folder(dir) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        match fs::File::create_new(dir.join("welcome.seen")) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn load(&self) -> Result<Library, String> {
        self.original
            .as_deref()
            .map_or_else(|| Ok(Library::default()), Library::parse)
    }
    /// The service reopens the saved library on a different thread. Match the
    /// exact bytes that the user reviewed before enabling keyboard actions.
    pub fn revision(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        self.original
            .as_ref()
            .map_or([0; 32], |bytes| Sha256::digest(bytes).into())
    }

    pub fn load_reviewed(&self, expected: [u8; 32]) -> Result<Library, String> {
        if self.revision() != expected {
            return Err("Your saved profiles changed outside this window. Reopen PadRelay to review them before playing.".into());
        }
        self.load()
    }

    pub fn display_options(&self) -> Result<DisplayOptions, String> {
        let path = self.directory().join(DISPLAY_FILE);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
            Ok(m) if m.len() <= 4096 => (),
            _ => return Err("Could not read the display settings.".into()),
        }
        let bytes = read_bytes(&path)?;
        serde_json::from_slice(&bytes).map_err(|_| "Unrecognized display settings.".into())
    }

    pub fn save_display_options(&self, next: &DisplayOptions) -> Result<(), String> {
        // Leave settings from a newer version or a linked file in place.
        if &self.display_options()? != next {
            let data = serde_json::to_vec(next).map_err(|e| e.to_string())?;
            write_bytes(&self.directory().join(DISPLAY_FILE), &data, true)?;
        }
        Ok(())
    }

    pub fn directory(&self) -> &Path {
        self.path
            .parent()
            .expect("Preferences always have a directory")
    }

    pub fn sounds_dir(&self) -> PathBuf {
        self.path.with_file_name("sounds")
    }

    /// Local labels never travel with a layout. Files are immutable by content id,
    /// so an abandoned import cannot alter the sound of a saved profile.
    pub fn install_sound(&self, id: &str, wav: &[u8], label: Option<&str>) -> Result<(), String> {
        let file = feedback::sound_wav_name(id).ok_or("Invalid sound identifier.")?;
        if wav.len() > feedback::MAX_WAV_BYTES
            || feedback::sound_id(wav) != id
            || feedback::clean_wav(wav)? != wav
        {
            return Err("The sound does not match its layout.".into());
        }
        let dir = self.sounds_dir();
        fs::create_dir_all(self.directory()).map_err(|e| e.to_string())?;
        if !regular_folder(self.directory()) {
            return Err("Choose a local settings folder.".into());
        }
        if let Err(e) = fs::create_dir(&dir)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.to_string());
        }
        if !regular_folder(&dir) {
            return Err("The sound folder must be a local directory.".into());
        }
        if feedback::read_stored_wav(&dir, id).is_err() {
            write_bytes(&dir.join(file), wav, false)?;
        }
        if let Some(label) = label.filter(|name| feedback::acceptable_label(name)) {
            // A missing or unwriteable label simply shows as “Custom sound”.
            let _ = write_bytes(&dir.join(format!("{id}.txt")), label.as_bytes(), false);
        }
        Ok(())
    }

    fn backup_dir(&self) -> PathBuf {
        self.path.with_file_name("backups")
    }
    pub fn list(&self) -> Vec<Backup> {
        let dir = self.backup_dir();
        if !regular_folder(&dir) {
            return vec![];
        }
        let Ok(files) = fs::read_dir(&dir) else {
            return vec![];
        };
        let mut names: Vec<_> = files
            .take(1024)
            .flatten()
            .filter_map(|file| {
                let name = file.file_name();
                let stamp = name
                    .to_str()?
                    .strip_prefix("profile-")?
                    .strip_suffix(".bak")?;
                if stamp.len() != 20 {
                    return None;
                }
                let date = stamp.parse::<u64>().ok()?;
                Some((date, file.path()))
            })
            .collect();
        names.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
        names
            .into_iter()
            .take(32)
            .filter_map(|(date, path)| {
                let lib = Library::parse(&read_bytes(&path).ok()?).ok()?;
                Some(Backup {
                    path,
                    date,
                    games: lib.games.len(),
                })
            })
            .collect()
    }
    pub fn restore(&self, b: &Backup) -> Result<Library, String> {
        if !regular_folder(&self.backup_dir()) || b.path.parent() != Some(&self.backup_dir()) {
            return Err("Choose a local PadRelay backup.".into());
        }
        Library::parse(&read_bytes(&b.path)?)
    }
    fn backup(&self, bytes: &[u8]) -> Result<(), String> {
        let dir = self.backup_dir();
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if !regular_folder(&dir) {
            return Err("Choose a regular backup folder.".into());
        }
        let prior = self.list();
        if prior
            .first()
            .is_some_and(|b| read_bytes(&b.path).is_ok_and(|last| last == bytes))
        {
            return Ok(());
        }
        let prefix = if Library::parse(bytes).is_ok() {
            "profile"
        } else {
            "damaged"
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let stamp = now.max(prior.first().map_or(0, |b| b.date.saturating_add(1)));
        for n in 0..64 {
            let path = dir.join(format!("{prefix}-{:020}.bak", stamp.saturating_add(n)));
            if !path.try_exists().map_err(|e| e.to_string())? {
                return write_bytes(&path, bytes, false);
            }
        }
        Err("Could not preserve the previous profile database.".into())
    }
    /// Save atomically, preserving both the previous file and the newest good version.
    /// A returned warning only concerns backup maintenance after a successful save.
    pub fn save(&mut self, lib: &Library) -> Result<Option<String>, String> {
        lib.validate()?;
        let bytes = serde_json::to_vec(lib).map_err(|e| e.to_string())?;
        if Library::parse(&bytes)? != *lib {
            return Err("Profile verification failed.".into());
        }
        let current = Self::open(self.path.parent().ok_or("Missing profile folder.")?)?;
        if current.original != self.original {
            return Err(
                "The settings file changed outside PadRelay. Reopen the editor before saving."
                    .into(),
            );
        }
        if self.original.as_ref() == Some(&bytes) {
            return Ok(None);
        }
        if let Some(old) = self.original.as_deref() {
            self.backup(old)?;
        }
        write_bytes(&self.path, &bytes, self.original.is_some())?;
        self.original = Some(bytes);
        let warning = self.backup(self.original.as_deref().unwrap()).err();
        if warning.is_none() {
            for b in self.list().into_iter().skip(KEEP_BACKUPS) {
                let _ = fs::remove_file(b.path);
            }
        }
        Ok(warning)
    }
}
