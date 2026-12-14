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
}

struct History {
    profile: usize,
    layer: usize,
    source: usize,
    change: Change,
}

// When someone minimizes without saving, all lookups during play (including
// player pins, automatic switching, alerts and controller return buttons)
// must refer to the exact revision the relay is reading. The draft and its
// history remain in memory until the player returns to the editor.
struct Parked {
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
    pub fn load() -> Result<Self, String> {
        let store = Store::open(&root()?)?;
        let library = match store.load() {
            Ok(lib) => lib,
            Err(error) => {
                let Some(newest) = store.list().into_iter().next() else {
                    return Err(format!(
                        "{error}\nNo backup was found. Your settings have been left untouched."
                    ));
                };
                if !confirm(
                    "Recover saved profiles?",
                    "PadRelay could not open the settings file. Load the newest backup for review? The damaged file stays untouched until you choose Save.",
                ) {
                    return Err("Recovery cancelled. Your saved profiles are unchanged.".into());
                }
                let lib = store.restore(&newest)?;
                let mut workspace = Self::new(store, Library::default());
                workspace.library = lib;
                workspace.recovery = true;
                return Ok(workspace);
            }
        };
        Ok(Self::new(store, library))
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
    pub fn park(&mut self, players: &mut Players, layer: usize) -> Result<(), String> {
        if self.recovery || self.parked.is_some() {
            return Err("Save the recovered profiles before playing.".into());
        }
        let draft_pins = players.pinned;
        players.rebind(&self.library, &self.saved);
        self.parked = Some(Parked {
            draft: std::mem::replace(&mut self.library, self.saved.clone()),
            game: std::mem::take(&mut self.current),
            layer,
            draft_pins,
            play_pins: players.pinned,
        });
        self.last_edit = None;
        Ok(())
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
    pub fn travel(
        &mut self,
        redo: bool,
        layer: usize,
        source: usize,
    ) -> Option<(usize, usize, bool)> {
        let mut h = if redo {
            self.future.pop()
        } else {
            self.past.pop_back()
        }?;
        let structural = matches!(h.change, Change::Library(_));
        match &mut h.change {
            Change::Profile(p) => std::mem::swap(p.as_mut(), self.library.profile_mut(h.profile)?),
            Change::Library(lib) => std::mem::swap(lib.as_mut(), &mut self.library),
        }
        let destination = (h.layer, h.source, structural);
        if structural {
            std::mem::swap(&mut self.current, &mut h.profile);
        } else {
            if self.current != h.profile {
                // Redo must still refer to the game whose edit was undone.
                h.layer = 0;
                h.source = source;
            }
            self.current = h.profile;
        }
        if h.layer == destination.0 && h.source == destination.1 {
            h.layer = layer;
            h.source = source;
        }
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
        assert_eq!(book.travel(false, 0, 0), Some((layer, 17, true)));
        assert_eq!(book.library, draft);
        assert_eq!(book.current, 1);
        book.travel(true, layer, 17).unwrap();
        assert_eq!(book.current, 2);
        assert_eq!(book.library, book.saved);
        assert_eq!(book.store.load().unwrap(), book.saved);
        book.recovery = true;
        book.library.battery_alert = 15;
        assert!(!book.revert(&mut players, 0, 0));
        assert_eq!(book.library.battery_alert, 15);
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
        book.park(&mut players, 0).unwrap();
        assert_eq!(players.resolve(), [1, 2, 0, 2]);
        assert_eq!(book.unpark(&mut players, Some(1)), Some(0));
        assert_eq!(book.current, 2);
        assert_eq!(players.resolve(), [2, 1, 0, 1]);
        assert!(book.revert(&mut players, 0, 0));
        assert_eq!(book.current, 1);
        assert_eq!(players.resolve(), [1, 2, 0, 2]);
        let old = book.library.clone();
        assert!(book.travel(false, 0, 0).unwrap().2);
        players.rebind(&old, &book.library);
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
        book.park(&mut players, layer).unwrap();
        assert!(book.dirty());
        assert!(book.save().is_err());
        assert_eq!(book.library, book.saved);
        assert_eq!(players.pinned, [Some(2), None, None, Some(0)]);
        players.pinned[2] = Some(2);
        assert_eq!(book.unpark(&mut players, None), Some(layer));
        assert_eq!(book.library, draft);
        assert_eq!(book.current, 2);
        assert_eq!(players.pinned, [Some(1), Some(2), Some(1), Some(0)]);
        book.park(&mut players, layer).unwrap();
        assert_eq!(book.unpark(&mut players, Some(2)), Some(0));
        assert_eq!(book.current, 1);
        assert_eq!(book.library.title(1), "Beta");
        assert_eq!(book.store.revision(), revision);
        assert_eq!(book.store.load().unwrap(), book.saved);
        book.travel(false, 0, 0).unwrap();
        assert!(!book.dirty());
        book.travel(true, 0, 0).unwrap();
        assert_eq!(book.library, draft);
        book.recovery = true;
        assert!(book.park(&mut players, layer).is_err());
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
        w.travel(false, 0, 0).unwrap();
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
        w.travel(false, 0, 0).unwrap();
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
        w.travel(false, 0, 0).unwrap();
        assert_eq!(w.current, 1);
        assert_eq!(w.profile().tuning.deadzone, 9);
        w.travel(false, 0, 0).unwrap();
        assert_eq!(w.current, 0);
        assert!(w.library.games.is_empty());
        w.travel(false, 0, 0).unwrap();
        assert!(!w.dirty());
        for _ in 0..3 {
            w.travel(true, 0, 0).unwrap();
        }
        assert_eq!(w.current, 1);
        assert_eq!(w.profile().tuning.deadzone, 60);
        w.save().unwrap();
        assert!(!w.dirty());
        w.travel(false, 0, 1).unwrap();
        assert!(w.dirty());
    }
}
