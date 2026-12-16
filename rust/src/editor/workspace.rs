use padrelay::games::Players;
use padrelay::profiles::{Backup, Library, Profile, Store, root};
use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant},
};

const MAX_UNDO: usize = 64;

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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DraftChoice {
    Keep,
    Discard,
}

// During play the active library must match the relay's saved revision.
// Keep the draft and its history until the player returns to the editor
// or the relay accepts an explicit discard and starts playing.
struct Parked {
    choice: DraftChoice,
    draft: Library,
    game: usize,
    layer: usize,
    draft_pins: [Option<usize>; 4],
    play_pins: [Option<usize>; 4],
}

pub struct Workspace {
    parked: Option<Parked>,
    pub store: Store,
    pub library: Library,
    pub saved: Library,
    pub current: usize,
    pub recovery: bool,
    past: VecDeque<History>,
    future: Vec<History>,
    last_edit: Option<(usize, usize, usize, String, Instant)>,
}

impl Workspace {
    pub fn load() -> Result<Option<Self>, String> {
        Self::review(Store::open(&root()?)?, confirm)
    }

    fn review(store: Store, ask: impl FnOnce(&str, &str) -> bool) -> Result<Option<Self>, String> {
        let library = match store.load() {
            Ok(lib) => lib,
            Err(_) => {
                let backup = store.list().into_iter().next();
                let prompt = if backup.is_some() {
                    "PadRelay could not open the settings file. Load the newest backup for review? The original stays untouched until you choose Save."
                } else {
                    "PadRelay could not open the settings file and found no usable backup. Open the default controls for review? Saving will preserve the original file in Backups before replacing it."
                };
                if !ask("Recover saved profiles?", prompt) {
                    return Ok(None);
                }
                let lib = backup
                    .map(|b| store.restore(&b))
                    .transpose()?
                    .unwrap_or_default();
                let mut workspace = Self::new(store, Library::default());
                workspace.library = lib;
                workspace.recovery = true;
                return Ok(Some(workspace));
            }
        };
        Ok(Some(Self::new(store, library)))
    }
    fn new(store: Store, library: Library) -> Self {
        Self {
            store,
            saved: library.clone(),
            parked: None,
            library,
            current: 0,
            past: Default::default(),
            future: vec![],
            last_edit: None,
            recovery: false,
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
        self.parked.is_some() || self.recovery || self.library != self.saved
    }
    pub fn park(
        &mut self,
        players: &mut Players,
        layer: usize,
        choice: DraftChoice,
    ) -> Result<(), String> {
        if self.recovery || self.parked.is_some() {
            return Err("Save the recovered profiles before playing.".into());
        }
        let draft_pins = players.pinned;
        players.rebind(&self.library, &self.saved);
        self.parked = Some(Parked {
            choice,
            draft: std::mem::replace(&mut self.library, self.saved.clone()),
            game: std::mem::take(&mut self.current),
            layer,
            draft_pins,
            play_pins: players.pinned,
        });
        self.last_edit = None;
        Ok(())
    }

    /// A failed Play (including a changed file on disk) must restore the
    /// whole draft. Only commit a discard when the relay starts playing.
    pub fn play_started(&mut self) {
        if self
            .parked
            .as_ref()
            .is_some_and(|p| p.choice == DraftChoice::Discard)
        {
            self.parked = None;
            self.past.clear();
            self.future.clear();
        }
    }

    /// A draft can add, remove, relink or reorder game profiles. Resolve a
    /// controller's request in that draft before switching the active game.
    pub fn unpark(&mut self, players: &mut Players, requested: Option<usize>) -> Option<usize> {
        let parked = self.parked.take()?;
        let changed = players.pinned;
        players.rebind(&self.library, &parked.draft);
        for (i, pin) in players.pinned.iter_mut().enumerate() {
            if changed[i] == parked.play_pins[i] {
                *pin = parked.draft_pins[i];
            }
        }
        self.current = requested
            .and_then(|n| parked.draft.corresponding(&self.library, n))
            .unwrap_or(parked.game);
        self.library = parked.draft;
        Some(if self.current == parked.game {
            parked.layer
        } else {
            0
        })
    }

    pub fn can_revert(&self) -> bool {
        !self.recovery && self.parked.is_none() && self.library != self.saved
    }

    /// Undo all edits as a single undoable change. This never writes to disk.
    pub fn revert(&mut self, players: &mut Players, layer: usize, source: usize) -> bool {
        if !self.can_revert() {
            return false;
        }
        self.remember(layer, source, true, "");
        players.rebind(&self.library, &self.saved);
        self.current = self
            .saved
            .corresponding(&self.library, self.current)
            .unwrap_or(0);
        self.library.clone_from(&self.saved);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    pub fn remember(&mut self, layer: usize, source: usize, structural: bool, coalesce: &str) {
        self.future.clear();
        if !coalesce.is_empty()
            && let Some((profile, l, i, key, time)) = &mut self.last_edit
            && (*profile, *l, *i) == (self.current, layer, source)
            && key == coalesce
            && time.elapsed() < Duration::from_millis(450)
        {
            *time = Instant::now();
            return;
        }
        self.last_edit = Some((
            self.current,
            layer,
            source,
            coalesce.to_owned(),
            Instant::now(),
        ));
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
            .ok_or("Choose a game profile.")?;
        let name = self.library.games[i].name.clone();
        let files = self.library.games[i].executables.clone();
        edit(&mut self.library)?;
        let next = &self.library.games[i];
        if name == next.name && files == next.executables {
            return Ok(false);
        }
        self.future.clear();
        self.last_edit = None;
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
        Some(destination)
    }
    pub fn save(&mut self) -> Result<Option<String>, String> {
        if self.parked.is_some() {
            return Err("Pause to edit before saving changes.".into());
        }
        let warning = self.store.save(&self.library)?;
        self.saved = self.library.clone();
        self.recovery = false;
        self.last_edit = None;
        Ok(warning)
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
                return Err("These files use separate profiles. Pick one file or store.".into());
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
        self.remember(layer, source, true, "");
        self.library = next;
        self.current = game;
        Ok(())
    }
}

pub fn confirm(title: &str, text: &str) -> bool {
    rfd::MessageDialog::new()
        .set_title(title)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broken_preferences_without_backups_can_be_reviewed_and_saved_safely() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = dir.path().join("preferences.json");
        let bytes = b"{unfinished settings";
        std::fs::write(&prefs, bytes).unwrap();
        let store = || Store::open(dir.path()).unwrap();
        assert!(Workspace::review(store(), |_, _| false).unwrap().is_none());
        let mut book = Workspace::review(store(), |_, text| {
            assert!(text.contains("default controls"));
            true
        })
        .unwrap()
        .unwrap();
        assert_eq!(std::fs::read(&prefs).unwrap(), bytes);
        assert!(book.recovery && book.dirty());
        assert!(
            book.park(&mut Players::default(), 0, DraftChoice::Keep)
                .is_err()
        );
        assert_eq!(book.library, Library::default());
        book.save().unwrap();
        assert!(!book.dirty());
        assert!(
            std::fs::read_dir(dir.path().join("backups"))
                .unwrap()
                .flatten()
                .any(|p| p.file_name().to_string_lossy().starts_with("damaged-")
                    && std::fs::read(p.path()).unwrap() == bytes)
        );
        assert_eq!(store().load().unwrap(), Library::default());
        std::fs::write(&prefs, b"{bad again").unwrap();
        let recovered = Workspace::review(store(), |_, text| text.contains("newest backup"))
            .unwrap()
            .unwrap();
        assert!(recovered.recovery);
        assert_eq!(std::fs::read(&prefs).unwrap(), b"{bad again");
    }
    #[test]
    fn discard_requires_a_successful_play_and_clears_only_the_unsaved_work() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::default();
        lib.add("Saved", dir.path().join("Saved.exe"), None)
            .unwrap();
        let mut book = Workspace::new(Store::open(dir.path()).unwrap(), lib);
        book.save().unwrap();
        let bytes = std::fs::read(dir.path().join("preferences.json")).unwrap();
        let revision = book.store.revision();
        let mut players = Players::default();
        book.remember(0, 0, true, "");
        book.library.battery_alert = 15;
        book.current = book
            .library
            .add("New", dir.path().join("New.exe"), None)
            .unwrap();
        players.pinned = [Some(2), Some(1), None, Some(0)];
        let layer = book
            .profile_mut()
            .layout
            .add_layer("Flight", 15, false, 0)
            .unwrap();
        book.remember(layer, 17, false, "");
        book.profile_mut().layout.set_reduction(50).unwrap();
        book.travel(&mut players, false, layer, 17).unwrap();
        let draft = book.library.clone();
        assert!(book.can_undo() && book.can_redo());
        book.park(&mut players, layer, DraftChoice::Discard)
            .unwrap();
        assert_eq!(players.pinned, [None, Some(1), None, Some(0)]);
        // A rejected revision must preserve the draft, pins and both histories.
        assert_eq!(book.unpark(&mut players, None), Some(layer));
        assert_eq!(book.library, draft);
        assert_eq!(players.pinned[0], Some(2));
        assert!(book.can_undo() && book.can_redo());
        book.park(&mut players, layer, DraftChoice::Keep).unwrap();
        book.play_started();
        assert_eq!(book.unpark(&mut players, None), Some(layer));
        assert_eq!(book.library, draft);
        book.park(&mut players, layer, DraftChoice::Discard)
            .unwrap();
        book.play_started();
        assert!(!book.dirty() && !book.can_undo() && !book.can_redo());
        assert_eq!(book.unpark(&mut players, None), None);
        assert_eq!(book.library, book.saved);
        assert_eq!(book.store.revision(), revision);
        assert_eq!(
            std::fs::read(dir.path().join("preferences.json")).unwrap(),
            bytes
        );
        book.recovery = true;
        assert!(book.park(&mut players, 0, DraftChoice::Discard).is_err());
    }

    #[test]
    fn undo_all_is_one_reversible_edit_across_profiles() {
        let temp = tempfile::tempdir().unwrap();
        let mut lib = Library::default();
        lib.add("Alpha", temp.path().join("Alpha.exe"), None)
            .unwrap();
        lib.add("Beta", temp.path().join("Beta.exe"), None).unwrap();
        let mut book = Workspace::new(Store::open(temp.path()).unwrap(), lib);
        book.save().unwrap();
        let mut players = Players::default();
        assert!(!book.revert(&mut players, 0, 0));
        book.library.games.remove(0);
        book.current = 1;
        players.pinned[2] = Some(1);
        book.library.battery_alert = 25;
        let layer = book
            .profile_mut()
            .layout
            .add_layer("Aim", 17, false, 0)
            .unwrap();
        let draft = book.library.clone();
        assert!(book.revert(&mut players, layer, 17));
        assert!(!book.dirty());
        assert_eq!(book.current, 2);
        assert_eq!(players.pinned[2], Some(2));
        assert_eq!(
            book.travel(&mut Players::default(), false, 0, 0),
            Some(Destination::Library(layer, 17))
        );
        assert_eq!(book.library, draft);
        assert_eq!(book.current, 1);
        book.travel(&mut Players::default(), true, layer, 17)
            .unwrap();
        assert_eq!(book.current, 2);
        assert_eq!(book.library, book.saved);
        assert_eq!(book.store.load().unwrap(), book.saved);
        book.recovery = true;
        book.library.battery_alert = 15;
        assert!(!book.revert(&mut players, 0, 0));
        assert_eq!(book.library.battery_alert, 15);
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
    fn game_pins_follow_a_move_across_play_saved_and_undo() {
        let temp = tempfile::tempdir().unwrap();
        let mut lib = Library::default();
        let old = temp.path().join("A.exe");
        lib.add("Alpha", old.clone(), None).unwrap();
        lib.add("Beta", temp.path().join("B.exe"), None).unwrap();
        let mut book = Workspace::new(Store::open(temp.path()).unwrap(), lib);
        let mut players = Players {
            automatic: 2,
            pinned: [Some(1), Some(2), Some(0), None],
            ..Default::default()
        };
        book.save().unwrap();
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
        book.park(&mut players, 0, DraftChoice::Keep).unwrap();
        assert_eq!(players.resolve(), [1, 2, 0, 2]);
        assert_eq!(book.unpark(&mut players, Some(1)), Some(0));
        assert_eq!(book.current, 2);
        assert_eq!(players.resolve(), [2, 1, 0, 1]);
        assert!(book.revert(&mut players, 0, 0));
        assert_eq!(book.current, 1);
        assert_eq!(players.resolve(), [1, 2, 0, 2]);
        assert!(matches!(
            book.travel(&mut players, false, 0, 0),
            Some(Destination::Library(_, _))
        ));
        assert_eq!(players.resolve(), [2, 1, 0, 1]);
    }

    #[test]
    fn play_saved_preserves_draft_history_and_tracks_games_by_path() {
        let temp = tempfile::tempdir().unwrap();
        let mut lib = Library::default();
        let alpha = temp.path().join("Alpha.exe");
        let beta = temp.path().join("Beta.exe");
        lib.add("Alpha", alpha, None).unwrap();
        lib.add("Beta", beta, None).unwrap();
        let mut book = Workspace::new(Store::open(temp.path()).unwrap(), lib);
        book.save().unwrap();
        let revision = book.store.revision();
        book.remember(0, 0, true, "");
        book.library.games.remove(0);
        book.current = book
            .library
            .add("New", temp.path().join("New.exe"), None)
            .unwrap();
        let layer = book
            .profile_mut()
            .layout
            .add_layer("Flight", 15, false, 0)
            .unwrap();
        let draft = book.library.clone();
        let mut players = Players {
            pinned: [Some(1), Some(2), None, Some(0)],
            ..Default::default()
        };
        book.park(&mut players, layer, DraftChoice::Keep).unwrap();
        assert!(book.dirty());
        assert!(book.save().is_err());
        assert_eq!(book.library, book.saved);
        assert_eq!(players.pinned, [Some(2), None, None, Some(0)]);
        players.pinned[2] = Some(2);
        assert_eq!(book.unpark(&mut players, None), Some(layer));
        assert_eq!(book.library, draft);
        assert_eq!(book.current, 2);
        assert_eq!(players.pinned, [Some(1), Some(2), Some(1), Some(0)]);
        book.park(&mut players, layer, DraftChoice::Keep).unwrap();
        assert_eq!(book.unpark(&mut players, Some(2)), Some(0));
        assert_eq!(book.current, 1);
        assert_eq!(book.library.title(1), "Beta");
        assert_eq!(book.store.revision(), revision);
        assert_eq!(book.store.load().unwrap(), book.saved);
        book.travel(&mut Players::default(), false, 0, 0).unwrap();
        assert!(!book.dirty());
        book.travel(&mut Players::default(), true, 0, 0).unwrap();
        assert_eq!(book.library, draft);
        book.recovery = true;
        assert!(book.park(&mut players, layer, DraftChoice::Keep).is_err());
        assert_eq!(book.library, draft);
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
        w.save().unwrap();
        assert!(!w.dirty());
        w.travel(&mut Players::default(), false, 0, 1).unwrap();
        assert!(w.dirty());
    }
}
