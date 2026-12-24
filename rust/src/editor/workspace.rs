use padrelay::games::Players;
use padrelay::profiles::{Backup, Library, Profile, Store, root};
use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant},
};

const MAX_UNDO: usize = 64;
/// Changes save themselves once the player pauses for a moment.
const SETTLE: Duration = Duration::from_millis(400);
/// A layout left alone this long gets a copy before its next change.
const QUIET: Duration = Duration::from_secs(600);

enum Change {
    Profile(Box<Profile>),
    Library(Box<Library>),
    Links {
        game: usize,
        name: String,
        files: Vec<PathBuf>,
    },
}

#[derive(PartialEq, Debug)]
pub enum Destination {
    Control(usize, usize),
    Library(usize, usize),
    GameLinks(usize),
}

struct History {
    profile: usize,
    layer: usize,
    source: usize,
    change: Change,
}

pub struct Workspace {
    pub store: Store,
    pub library: Library,
    pub saved: Library,
    pub current: usize,
    /// Why the last write failed, until one works.
    pub trouble: Option<String>,
    /// A copy to go back to could not be kept.
    pub warning: Option<String>,
    changed: Option<Instant>,
    edited: Vec<(usize, Instant)>,
    past: VecDeque<History>,
    future: Vec<History>,
    last_edit: Option<(usize, usize, usize, String, Instant)>,
}

impl Workspace {
    pub fn load() -> Result<Option<Self>, String> {
        Self::review(Store::open(&root()?)?, confirm)
    }

    fn review(store: Store, ask: impl FnOnce(&str, &str) -> bool) -> Result<Option<Self>, String> {
        match store.load() {
            Ok(library) => Ok(Some(Self::new(store, library))),
            Err(_) => {
                let copy = store.newest();
                let prompt = if copy.is_some() {
                    "PadRelay could not read your saved controls. Open the newest good copy? The damaged file is kept with your copies."
                } else {
                    "PadRelay could not read your saved controls and found no good copy. Start with the normal buttons? The damaged file is kept with your copies."
                };
                if !ask("Recover your controls?", prompt) {
                    return Ok(None);
                }
                let mut workspace = Self::new(store, copy.unwrap_or_default());
                // A failure stays in `trouble`, and the next change tries again.
                let _ = workspace.write();
                Ok(Some(workspace))
            }
        }
    }
    fn new(store: Store, library: Library) -> Self {
        Self {
            store,
            saved: library.clone(),
            library,
            current: 0,
            trouble: None,
            warning: None,
            changed: None,
            edited: vec![],
            past: Default::default(),
            future: vec![],
            last_edit: None,
        }
    }
    pub fn profile(&self) -> &Profile {
        self.library.profile(self.current).expect("selected game")
    }
    pub fn profile_mut(&mut self) -> &mut Profile {
        self.library
            .profile_mut(self.current)
            .expect("selected game")
    }
    pub fn dirty(&self) -> bool {
        self.trouble.is_some() || self.library != self.saved
    }
    /// The last change has settled and should be written now.
    pub fn due(&self) -> bool {
        self.changed.is_some_and(|at| at.elapsed() >= SETTLE)
    }
    /// Write anything not saved yet. The changes stay on screen if it fails.
    pub fn flush(&mut self) -> Result<Option<String>, String> {
        if self.dirty() {
            self.write()
        } else {
            self.changed = None;
            Ok(None)
        }
    }
    fn write(&mut self) -> Result<Option<String>, String> {
        self.changed = None;
        match self.store.save(&self.library) {
            Ok(warning) => {
                self.saved = self.library.clone();
                self.trouble = None;
                Ok(warning)
            }
            Err(e) => {
                self.trouble = Some(e.clone());
                Err(e)
            }
        }
    }
    /// Keep a copy to go back to, including changes not written yet.
    fn keep(&mut self) {
        let now = Instant::now();
        self.edited.retain(|(game, _)| *game != self.current);
        self.edited.push((self.current, now));
        if self.library != Library::default()
            && let Err(e) = self.store.keep(&self.library)
        {
            self.warning = Some(e);
        }
    }
    fn left_alone(&self) -> bool {
        !self
            .edited
            .iter()
            .any(|(game, at)| *game == self.current && at.elapsed() < QUIET)
    }
    /// Swap in a whole layout, such as a ready-made one, as a single step.
    pub fn replace(&mut self, profile: Profile, layer: usize, source: usize) {
        self.keep();
        self.push(layer, source, false);
        *self.profile_mut() = profile;
    }
    /// The newest kept copy in which this game had other controls.
    pub fn earlier(&self) -> Option<(u64, Profile)> {
        self.store.earlier(&self.library, self.current)
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    pub fn remember(&mut self, layer: usize, source: usize, structural: bool, coalesce: &str) {
        if !coalesce.is_empty()
            && let Some((profile, l, i, key, time)) = &mut self.last_edit
            && (*profile, *l, *i) == (self.current, layer, source)
            && key == coalesce
            && time.elapsed() < Duration::from_millis(450)
        {
            *time = Instant::now();
            self.changed = Some(*time);
            return;
        }
        if structural || self.left_alone() {
            self.keep();
        } else if let Some((_, at)) = self.edited.iter_mut().find(|(n, _)| *n == self.current) {
            *at = Instant::now();
        }
        self.push(layer, source, structural);
        self.last_edit = Some((
            self.current,
            layer,
            source,
            coalesce.to_owned(),
            Instant::now(),
        ));
    }
    fn push(&mut self, layer: usize, source: usize, structural: bool) {
        self.future.clear();
        self.last_edit = None;
        self.changed = Some(Instant::now());
        if structural {
            // Game numbers can move.
            self.edited.clear();
        }
        if self.past.len() >= MAX_UNDO {
            self.past.pop_front();
        }
        let change = if structural {
            // A restored database can be much larger than one profile. Keep the
            // most recent structural revisions within a bounded memory budget.
            while self
                .past
                .iter()
                .filter(|h| matches!(h.change, Change::Library(_)))
                .count()
                >= 3
            {
                self.past.pop_front();
            }
            Change::Library(Box::new(self.library.clone()))
        } else {
            Change::Profile(Box::new(self.profile().clone()))
        };
        self.past.push_back(History {
            profile: self.current,
            layer,
            source,
            change,
        });
    }
    /// A metadata edit changes neither the order of the profiles nor
    /// their controls. Keep only the edited links and name in history.
    pub fn edit_links(
        &mut self,
        game: usize,
        edit: impl FnOnce(&mut Library) -> Result<(), String>,
    ) -> Result<bool, String> {
        let i = game
            .checked_sub(1)
            .filter(|&i| i < self.library.games.len())
            .ok_or("Choose a game first.")?;
        let name = self.library.games[i].name.clone();
        let files = self.library.games[i].executables.clone();
        edit(&mut self.library)?;
        let next = &self.library.games[i];
        if name == next.name && files == next.executables {
            return Ok(false);
        }
        self.future.clear();
        self.last_edit = None;
        self.changed = Some(Instant::now());
        if self.past.len() >= MAX_UNDO {
            self.past.pop_front();
        }
        self.past.push_back(History {
            profile: self.current,
            layer: 0,
            source: 0,
            change: Change::Links { game, name, files },
        });
        Ok(true)
    }

    pub fn travel(
        &mut self,
        players: &mut Players,
        redo: bool,
        layer: usize,
        source: usize,
    ) -> Option<Destination> {
        let mut h = if redo {
            self.future.pop()
        } else {
            self.past.pop_back()
        }?;
        let destination = match &mut h.change {
            Change::Links { game, name, files } => {
                let entry = self.library.games.get_mut(*game - 1)?;
                std::mem::swap(name, &mut entry.name);
                std::mem::swap(files, &mut entry.executables);
                Destination::GameLinks(*game)
            }
            Change::Profile(p) => {
                std::mem::swap(p.as_mut(), self.library.profile_mut(h.profile)?);
                let target = Destination::Control(h.layer, h.source);
                // Redo still refers to the game whose edit was undone.
                h.layer = if h.profile == self.current { layer } else { 0 };
                h.source = source;
                self.current = h.profile;
                target
            }
            Change::Library(lib) => {
                let target = Destination::Library(h.layer, h.source);
                std::mem::swap(lib.as_mut(), &mut self.library);
                players.rebind(lib, &self.library);
                std::mem::swap(&mut self.current, &mut h.profile);
                h.layer = layer;
                h.source = source;
                target
            }
        };
        if redo {
            self.past.push_back(h);
        } else {
            self.future.push(h);
        }
        self.last_edit = None;
        self.edited.clear();
        self.changed = Some(Instant::now());
        Some(destination)
    }
    pub fn restore(&mut self, backup: &Backup, layer: usize, source: usize) -> Result<(), String> {
        let data = self.store.restore(backup)?;
        self.remember(layer, source, true, "");
        self.library = data;
        self.current = 0;
        Ok(())
    }
    pub fn add(
        &mut self,
        title: &str,
        files: &[PathBuf],
        source_profile: Option<usize>,
        layer: usize,
        source: usize,
    ) -> Result<(), String> {
        use super::picker::{Plan, plan};
        let first = files.first().ok_or("Choose a game file.")?;
        // A multi-file change must be undoable as one operation. An invalid
        // path or the 16-file limit must not leave a partially linked profile.
        let mut next = self.library.clone();
        let game = match plan(&self.library, files) {
            Plan::New => next.add(title, first.clone(), source_profile)?,
            Plan::Link(id) => id,
            Plan::Separate => {
                return Err(
                    "These files belong to different games in PadRelay. Pick one file or store."
                        .into(),
                );
            }
            Plan::Open(id) => {
                self.current = id;
                return Ok(());
            }
        };
        for path in files {
            if next.find(path) != Some(game) {
                next.link(game, path.clone())?;
            }
        }
        self.push(layer, source, true);
        self.library = next;
        self.current = game;
        Ok(())
    }
}

pub fn confirm(title: &str, text: &str) -> bool {
    super::dialog::confirm(title, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(dir: &std::path::Path, library: Library) -> Workspace {
        let mut book = Workspace::new(Store::open(dir).unwrap(), library);
        book.write().unwrap();
        book
    }

    #[test]
    fn a_damaged_file_is_kept_and_the_newest_good_copy_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = dir.path().join("preferences.json");
        let bytes = b"{unfinished settings";
        std::fs::write(&prefs, bytes).unwrap();
        let store = || Store::open(dir.path()).unwrap();
        assert!(Workspace::review(store(), |_, _| false).unwrap().is_none());
        assert_eq!(std::fs::read(&prefs).unwrap(), bytes);
        let mut book = Workspace::review(store(), |_, text| text.contains("normal buttons"))
            .unwrap()
            .unwrap();
        assert!(!book.dirty());
        assert_eq!(store().load().unwrap(), Library::default());
        assert!(
            std::fs::read_dir(dir.path().join("backups"))
                .unwrap()
                .flatten()
                .any(|p| p.file_name().to_string_lossy().starts_with("damaged-")
                    && std::fs::read(p.path()).unwrap() == bytes)
        );
        // The newest save comes back even when no dated copy was kept.
        book.push(0, 0, false);
        book.profile_mut().tuning.deadzone = 23;
        book.flush().unwrap();
        assert!(store().list().is_empty());
        std::fs::write(&prefs, b"{bad again").unwrap();
        let book = Workspace::review(store(), |_, text| text.contains("newest good copy"))
            .unwrap()
            .unwrap();
        assert_eq!(book.library.default.tuning.deadzone, 23);
        assert_eq!(store().load().unwrap(), book.library);
    }

    #[test]
    fn changes_save_after_a_pause_and_a_failed_save_keeps_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut book = book(dir.path(), Library::default());
        assert!(!book.due() && !book.dirty());
        book.remember(0, 11, false, "");
        book.profile_mut().tuning.gyro = 100;
        assert!(book.dirty() && !book.due());
        book.changed = Some(Instant::now() - SETTLE);
        assert!(book.due());
        book.flush().unwrap();
        assert!(!book.dirty() && !book.due() && book.can_undo());
        assert_eq!(book.store.load().unwrap(), book.library);
        // Something else wrote the file. Never overwrite it, never lose the edit.
        let prefs = dir.path().join("preferences.json");
        let ours = std::fs::read(&prefs).unwrap();
        std::fs::write(&prefs, b"{}").unwrap();
        book.remember(0, 11, false, "");
        book.profile_mut().tuning.gyro = 50;
        assert!(book.flush().is_err());
        assert!(book.dirty() && book.trouble.is_some() && !book.due());
        assert_eq!(book.profile().tuning.gyro, 50);
        assert_eq!(book.saved.default.tuning.gyro, 100);
        assert_eq!(std::fs::read(&prefs).unwrap(), b"{}");
        // Undoing back to the saved controls still has to report the trouble.
        book.travel(&mut Players::default(), false, 0, 0).unwrap();
        assert!(book.dirty());
        std::fs::write(&prefs, ours).unwrap();
        book.flush().unwrap();
        assert!(!book.dirty() && book.trouble.is_none());
    }

    #[test]
    fn copies_mark_each_sitting_and_every_replaced_layout() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::default();
        lib.add("Island", dir.path().join("Island.exe"), None)
            .unwrap();
        let mut book = book(dir.path(), lib);
        book.current = 1;
        assert!(book.earlier().is_none());
        for n in 1..6 {
            book.remember(0, n, false, "");
            book.profile_mut().tuning.deadzone = n as u8;
        }
        assert_eq!(book.store.list().len(), 1);
        assert_eq!(book.earlier().unwrap().1, Profile::default());
        // Changes from a moment ago are in the copy, saved or not.
        book.replace(Profile::default(), 0, 0);
        assert_eq!(book.store.list().len(), 2);
        assert_eq!(book.earlier().unwrap().1.tuning.deadzone, 5);
        book.travel(&mut Players::default(), false, 0, 0).unwrap();
        assert_eq!(book.profile().tuning.deadzone, 5);
        // The other game has not changed, so there is nothing to go back to.
        book.current = 0;
        assert!(book.earlier().is_none());
        book.current = 1;
        for (_, at) in &mut book.edited {
            *at -= QUIET;
        }
        book.remember(0, 0, false, "");
        book.profile_mut().tuning.deadzone = 40;
        assert_eq!(book.earlier().unwrap().1.tuning.deadzone, 5);
        assert!(book.warning.is_none());
    }

    #[test]
    fn game_pins_follow_a_move_into_the_saved_file_and_undo() {
        let temp = tempfile::tempdir().unwrap();
        let mut lib = Library::default();
        let old = temp.path().join("A.exe");
        lib.add("Alpha", old.clone(), None).unwrap();
        lib.add("Beta", temp.path().join("B.exe"), None).unwrap();
        let mut book = book(temp.path(), lib);
        let mut players = Players {
            automatic: 2,
            pinned: [Some(1), Some(2), Some(0), None],
            ..Default::default()
        };
        book.current = 1;
        book.remember(0, 0, true, "");
        book.library
            .relink(1, 0, temp.path().join("Moved.exe"))
            .unwrap();
        book.library.relink(2, 0, old).unwrap();
        book.library.games.swap(0, 1);
        book.current = 2;
        players.rebind(&book.saved, &book.library);
        assert_eq!(players.resolve(), [2, 1, 0, 1]);
        // The relay may still have the last saved file.
        assert_eq!(
            players
                .resolve()
                .map(|n| book.saved.corresponding(&book.library, n)),
            [Some(1), Some(2), Some(0), Some(2)]
        );
        assert!(matches!(
            book.travel(&mut players, false, 0, 0),
            Some(Destination::Library(_, _))
        ));
        assert_eq!(players.resolve(), [1, 2, 0, 2]);
        assert_eq!(book.current, 1);
        assert_eq!(book.library, book.saved);
    }

    #[test]
    fn metadata_history_is_per_game_and_does_not_evict_the_last_control_edit() {
        let temp = tempfile::tempdir().unwrap();
        let mut lib = Library::default();
        lib.add("First", temp.path().join("A.exe"), None).unwrap();
        lib.add("Second", temp.path().join("B.exe"), None).unwrap();
        let mut book = Workspace::new(Store::open(temp.path()).unwrap(), lib);
        book.current = 1;
        book.remember(0, 11, false, "");
        book.profile_mut().tuning.gyro = 100;
        for i in 0..10 {
            assert!(
                book.edit_links(2, |lib| lib.rename(2, &format!("Second {i}")))
                    .unwrap()
            );
        }
        for _ in 0..10 {
            assert_eq!(
                book.travel(&mut Players::default(), false, 0, 0),
                Some(Destination::GameLinks(2))
            );
            assert_eq!(book.current, 1);
        }
        assert_eq!(book.library.title(2), "Second");
        assert_eq!(
            book.travel(&mut Players::default(), false, 0, 0),
            Some(Destination::Control(0, 11))
        );
        assert_eq!(book.library, book.saved);
        assert!(!book.edit_links(2, |lib| lib.rename(2, "Second")).unwrap());
        assert!(book.edit_links(2, |lib| lib.unlink(2, 0)).is_err());
        assert!(book.can_redo());
        for _ in 0..11 {
            book.travel(&mut Players::default(), true, 0, 0).unwrap();
        }
        assert_eq!(book.library.title(2), "Second 9");
        assert_eq!(book.profile().tuning.gyro, 100);
    }

    #[test]
    fn grouped_game_edits_are_atomic_and_preserve_their_source() {
        let temp = tempfile::tempdir().unwrap();
        let mut w = Workspace::new(Store::open(temp.path()).unwrap(), Library::default());
        let files = (0..19)
            .map(|i| temp.path().join(format!("build-{i}.exe")))
            .collect::<Vec<_>>();
        w.profile_mut().tuning.deadzone = 11;
        w.add("Island", &files[..2], Some(0), 0, 0).unwrap();
        assert_eq!(w.current, 1);
        assert_eq!(w.profile().tuning.deadzone, 11);
        w.profile_mut().tuning.deadzone = 7;
        assert_eq!(w.library.default.tuning.deadzone, 11);
        w.add("Wrong name", &files[..3], None, 0, 0).unwrap();
        assert_eq!(w.library.title(1), "Island");
        assert_eq!(w.profile().tuning.deadzone, 7);
        assert_eq!(w.library.games[0].executables, files[..3]);
        w.travel(&mut Players::default(), false, 0, 0).unwrap();
        assert_eq!(w.library.games[0].executables, files[..2]);
        let before = w.library.clone();
        assert!(w.add("Too many", &files, None, 0, 0).is_err());
        assert_eq!(w.library, before);
        w.add("Elsewhere", &files[2..3], None, 0, 0).unwrap();
        let before = w.library.clone();
        assert!(w.add("Mixed", &files[..3], None, 0, 0).is_err());
        assert_eq!(w.library, before);
        assert_eq!(w.current, 2);
        w.add("Already exists", &files[..1], Some(2), 0, 0).unwrap();
        assert_eq!(w.current, 1);
        assert_eq!(w.library, before);
        w.travel(&mut Players::default(), false, 0, 0).unwrap();
        assert_eq!(w.library.games.len(), 1);
    }
    #[test]
    fn history_crosses_games_and_slider_drags_safely() {
        let temp = tempfile::tempdir().unwrap();
        let mut w = Workspace::new(Store::open(temp.path()).unwrap(), Library::default());
        for n in 1..10 {
            w.remember(0, 0, false, "zone");
            w.profile_mut().tuning.deadzone = n;
        }
        w.add("Test", &[temp.path().join("test.exe")], Some(0), 0, 4)
            .unwrap();
        w.remember(0, 3, false, "");
        w.profile_mut().tuning.deadzone = 60;
        w.current = 0;
        w.travel(&mut Players::default(), false, 0, 0).unwrap();
        assert_eq!(w.current, 1);
        assert_eq!(w.profile().tuning.deadzone, 9);
        w.travel(&mut Players::default(), false, 0, 0).unwrap();
        assert_eq!(w.current, 0);
        assert!(w.library.games.is_empty());
        w.travel(&mut Players::default(), false, 0, 0).unwrap();
        assert!(!w.dirty());
        for _ in 0..3 {
            w.travel(&mut Players::default(), true, 0, 0).unwrap();
        }
        assert_eq!(w.current, 1);
        assert_eq!(w.profile().tuning.deadzone, 60);
        w.flush().unwrap();
        assert!(!w.dirty());
        w.travel(&mut Players::default(), false, 0, 1).unwrap();
        assert!(w.dirty());
    }
}
