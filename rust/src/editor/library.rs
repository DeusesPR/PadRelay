mod manager;
use super::picker::{Plan, plan};
use super::*;
use crate::ui::{GameInfo, ShareRow};
use padrelay::{
    games::valid_executable,
    profiles::{Library, Profile},
    transfer::presets,
};

impl Editor {
    /// The controls for every game without its own come first everywhere.
    pub(super) fn game_title(&self, n: usize) -> String {
        let lib = &self.book.library;
        match n {
            0 if lib.games.is_empty() => "All games".into(),
            0 => "Every other game".into(),
            n => lib.title(n).into(),
        }
    }
    fn game_titles(&self) -> impl Iterator<Item = String> {
        (0..=self.book.library.games.len()).map(|n| self.game_title(n))
    }

    pub(super) fn refresh_library(&self, w: &App) {
        let rows = |items: Vec<String>| items.iter().map(|s| s.as_str().into()).collect();
        let add = std::iter::once("Add a game…".to_owned());
        w.set_profiles(map::keep_rows(
            w.get_profiles(),
            rows(self.game_titles().chain(add).collect()),
        ));
        w.set_profile(self.book.current as i32);
        let follow = std::iter::once("Follow the game".to_owned());
        w.set_pin_choices(map::keep_rows(
            w.get_pin_choices(),
            rows(follow.chain(self.game_titles()).collect()),
        ));
        w.set_pins(map::keep_rows(
            w.get_pins(),
            self.players
                .pinned
                .into_iter()
                .map(|n| n.map_or(0, |i| (i + 1) as i32))
                .collect(),
        ));
        self.refresh_games(w);
    }

    /// The Games page lists the game being played first.
    pub(super) fn refresh_games(&self, w: &App) {
        if w.get_page() == "manage" {
            w.set_game_list(map::keep_rows(
                w.get_game_list(),
                self.game_list(&w.get_query()),
            ));
        }
    }

    fn select_game(&mut self, w: &App, index: usize) {
        if self.book.library.profile(index).is_none() {
            return;
        }
        self.book.current = index;
        self.layer = 0;
        self.close_panel(w);
        self.restart(w);
        w.set_hint("".into());
    }

    pub fn search(&mut self, w: &App, q: &str) {
        match w.get_page().as_str() {
            "" => self.filter_controls(w, q),
            "manage" => self.refresh_games(w),
            _ => self.filter_games(w, q, false),
        }
    }
    pub(super) fn filter_games(&mut self, w: &App, q: &str, keep_manual: bool) {
        let selected = self.picker.current().map(|e| e.paths(self.picker.file));
        let name = w.get_game_name();
        self.picker.filter(q, keep_manual);
        w.set_game_rows(model(self.picker.rows.iter().map(|r| ShareRow {
            title: r.title.as_str().into(),
            detail: r.detail().into(),
            before: Default::default(),
            kind: 0,
        })));
        w.set_game_stores(strings(
            std::iter::once("All stores").chain(self.picker.stores.iter().map(String::as_str)),
        ));
        w.set_game_store(self.picker.store as i32);
        self.review_game(w);
        if let Some(paths) = selected
            && self
                .picker
                .current()
                .is_some_and(|entry| entry.paths(self.picker.file) == paths)
        {
            w.set_game_name(name);
        }
    }

    fn review_game(&self, w: &App) {
        let Some(entry) = self.picker.current() else {
            w.set_game_info(GameInfo {
                selected: -1,
                ..Default::default()
            });
            w.set_game_name("".into());
            return;
        };
        let book = &self.book.library;
        let n = self.picker.file;
        let paths = entry.paths(n);
        let copies = entry.multiple_stores(n);
        let action = plan(book, &paths);
        let (button, explain) = match action {
            Plan::New if paths.len() > 16 => (
                "Choose one file",
                "This game has more files than PadRelay can follow. Choose the one that stays open while you play.".into(),
            ),
            Plan::New if copies => (
                "Add game",
                "You have it in more than one store. All of them will use the same controls. To keep them apart, choose one file.".into(),
            ),
            Plan::New if paths.len() > 1 => (
                "Add game",
                "All of these files belong to it and will use the same controls.".into(),
            ),
            Plan::New => ("Add game", String::new()),
            Plan::Open(i) => (
                "Change its controls",
                format!("PadRelay already has this game as {}.", book.title(i)),
            ),
            Plan::Link(i) => (
                "Add these files",
                format!("{} will also use its controls for all of the files below.", book.title(i)),
            ),
            Plan::Separate => (
                "Choose one file",
                "These files belong to different games in PadRelay. Choose one file.".into(),
            ),
        };
        w.set_game_info(GameInfo {
            title: entry.title.as_str().into(),
            selected: self.picker.selected.map_or(-1, |i| i as i32),
            options: strings(entry.options()),
            file: n as i32,
            action: button.into(),
            explain: explain.into(),
            creating: action == Plan::New,
            available: action != Plan::Separate && !paths.is_empty() && paths.len() <= 16,
            paths: strings(paths.iter().map(|p| p.display().to_string())),
        });
        let name = entry.proposed_name(book, n);
        w.set_game_name(name.into());
    }

    /// A new game starts like every other game, like one of the others, or
    /// with ready-made controls.
    fn game_options(&self) -> Vec<String> {
        (0..=self.book.library.games.len())
            .map(|n| match n {
                0 => "The same controls as now".into(),
                n => format!("The same as {}", self.book.library.title(n)),
            })
            .chain(presets().into_iter().map(|p| p.title))
            .collect()
    }

    fn accept_game(&mut self, w: &App) -> Result<(), String> {
        if w.get_page() != "games" {
            return Ok(());
        }
        let entry = (self.picker.current()).ok_or("Choose a game first.")?;
        let files = entry.paths(self.picker.file);
        let action = plan(&self.book.library, &files);
        if !matches!(action, Plan::Open(_)) && files.iter().any(|p| !valid_executable(p)) {
            return Err(
                "One of its files is gone. Choose Look again, or choose the game file yourself."
                    .into(),
            );
        }
        let title = w.get_game_name();
        if action == Plan::New && self.book.library.name_taken(&title, None) {
            return Err("Another game already has that name. Choose a different one.".into());
        }
        let start = usize::try_from(w.get_game_source()).unwrap_or(0);
        let copied = Some(start).filter(|&n| n <= self.book.library.games.len());
        let ready = copied
            .is_none()
            .then(|| {
                presets()
                    .into_iter()
                    .nth(start - self.book.library.games.len() - 1)
            })
            .flatten();
        self.book
            .add(&title, &files, copied, self.layer, self.source)?;
        if action == Plan::New
            && let Some(ready) = ready
        {
            self.book.profile_mut().layout = ready.layout;
        }
        self.select_game(w, self.book.current);
        if !matches!(action, Plan::Open(_)) {
            let name = self.game_title(self.book.current);
            w.set_done(if action == Plan::New && copied == Some(0) {
                format!("{name} starts with a copy of All games").into()
            } else {
                format!("Added {name}").into()
            });
        }
        Ok(())
    }

    /// Swap in whole new controls for the open game. Undo brings them back.
    fn replace_controls(&mut self, w: &App, profile: Profile, done: &str) {
        self.book.replace(profile, self.layer, self.source);
        self.layer = 0;
        self.close_panel(w);
        self.restart(w);
        w.set_done(done.into());
    }

    pub(super) fn library_change(&mut self, w: &App, key: &str, n: usize) -> Result<(), String> {
        match key {
            "pin" => {
                let player = n / 1000;
                let next = n % 1000;
                if player >= 4 || next > self.book.library.games.len() + 1 {
                    return Ok(());
                }
                self.players.pinned[player] = next.checked_sub(1);
                self.sync_choices()?;
            }
            _ if key.starts_with("manage-") => {
                self.manage_action(w, key, Some(n))?;
                self.refresh(w);
                return Ok(());
            }
            "profile" => self.select_game(w, n),
            "ready" if w.get_page() == "ready" => {
                let ready = presets().into_iter().nth(n).ok_or("Choose one first.")?;
                let profile = Profile {
                    layout: ready.layout,
                    ..self.book.profile().clone()
                };
                let done = format!(
                    "{} now uses {}",
                    self.game_title(self.book.current),
                    ready.title
                );
                self.replace_controls(w, profile, &done);
                return Ok(());
            }
            "game-row" | "game-store" | "game-file" if w.get_page() == "games" => {
                match key {
                    "game-store" if n <= self.picker.stores.len() => {
                        self.picker.store = n;
                        self.search(w, &w.get_query());
                        return Ok(());
                    }
                    "game-file" => self.picker.file = n,
                    "game-row" => self.picker.select(n),
                    _ => return Ok(()),
                }
                self.review_game(w);
                return Ok(());
            }
            "restore" => {
                let item = self.backups.get(n).ok_or("Choose a copy first.")?;
                let when = age(item.date);
                if confirm(
                    "Open this copy?",
                    &format!(
                        "All of your games go back to the controls they had {when}. You can undo this."
                    ),
                ) {
                    let old = self.book.library.clone();
                    self.book.restore(item, self.layer, self.source)?;
                    self.players.rebind(&old, &self.book.library);
                    self.select_game(w, 0);
                    w.set_done(format!("Opened the copy from {when}").into());
                }
            }
            _ => {}
        }
        self.refresh_library(w);
        Ok(())
    }

    pub(super) fn choose_executable(w: &App) -> Result<Option<std::path::PathBuf>, String> {
        let dialog =
            rfd::FileDialog::new().set_title("Choose the file that stays open while you play");
        #[cfg(windows)]
        let dialog = dialog.add_filter("Game file", &["exe"]);
        match super::focus::pick_file(w, dialog) {
            Some(p) if !valid_executable(&p) => {
                Err("That isn’t a game file on this computer.".into())
            }
            choice => Ok(choice),
        }
    }

    pub(super) fn library_command(&mut self, w: &App, key: &str) -> Result<(), String> {
        match key {
            "games" | "scan" => {
                self.close_panel(w);
                w.set_testing(false);
                if key == "games" {
                    w.set_query("".into());
                    self.picker.reset();
                    w.set_game_options(strings(self.game_options()));
                    w.set_game_source(0);
                }
                w.set_page("games".into());
                w.set_hint("".into());
                if key == "games" {
                    self.search(w, &w.get_query());
                }
                if !self.picker.scanned || key == "scan" {
                    self.picker.scan();
                }
                w.set_scanning(self.picker.pending.is_some());
            }
            "game-accept" => self.accept_game(w)?,
            "manual" => {
                if let Some(p) = Self::choose_executable(w)? {
                    self.picker.manual(p);
                    self.review_game(w);
                }
            }
            "manage" => {
                self.close_panel(w);
                w.set_testing(false);
                w.set_query("".into());
                w.set_page("manage".into());
                w.set_hint("".into());
            }
            "game" => self.show_one_game(w, w.get_game() as usize),
            _ if key.starts_with("manage-") => self.manage_action(w, key, None)?,
            "ready" => {
                self.close_panel(w);
                w.set_ready_rows(model(presets().into_iter().map(|p| ShareRow {
                    title: p.title.into(),
                    detail: p.description.unwrap_or_default().into(),
                    ..Default::default()
                })));
                w.set_page(key.into());
                w.set_hint("".into());
            }
            "earlier" => {
                let title = self.game_title(self.book.current);
                let Some((date, profile)) = self.book.earlier() else {
                    w.set_hint("PadRelay has no older copy of these controls yet.".into());
                    return Ok(());
                };
                let when = age(date);
                if confirm(
                    "Go back to how it was?",
                    &format!("{title} gets back the controls it had {when}. You can undo this."),
                ) {
                    let done = format!("Back to the controls from {when}");
                    self.replace_controls(w, profile, &done);
                }
            }
            "wipe" => {
                let title = self.game_title(self.book.current);
                if confirm(
                    "Put every button back to normal?",
                    &format!("{title} will work like a normal Xbox controller. You can undo this."),
                ) {
                    self.replace_controls(w, Profile::default(), "Every button is back to normal");
                }
            }
            "backups" => {
                self.backups = self.book.store.list();
                w.set_backup_rows(strings(self.backups.iter().map(|b| {
                    let when = age(b.date);
                    match b.games {
                        0 => when,
                        1 => format!("{when}, with 1 game"),
                        n => format!("{when}, with {n} games"),
                    }
                })));
                w.set_page(key.into());
                w.set_hint("".into());
            }
            "automatic" => {
                self.players.pinned = [None; 4];
                self.sync_choices()?;
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn travel(&mut self, w: &App, redo: bool) {
        use workspace::Destination;
        let page = w.get_page();
        let open = w.get_details();
        let Some(destination) = self
            .book
            .travel(&mut self.players, redo, self.layer, self.source)
        else {
            return;
        };
        let (layer, source, control) = match destination {
            Destination::Control(layer, source) => (layer, source, true),
            Destination::Library(layer, source) => (layer, source, false),
            Destination::GameLinks(_) => (self.layer, self.source, false),
        };
        self.layer = layer.min(self.book.profile().layout.layer_count() - 1);
        self.source = source;
        self.close_panel(w);
        self.restart(w);
        if page == "manage" || page == "game" {
            // A game that came back or went away is on this list.
            w.set_page("manage".into());
        } else if control && open {
            self.pick(w, source);
        }
        w.set_done(if redo { "Done again" } else { "Undone" }.into());
    }
}

/// How long ago a copy was made, from its date in milliseconds.
fn age(date: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    padrelay::labels::age(now.saturating_sub(date / 1000))
}
