mod manager;
use super::picker::{Plan, plan};
use super::*;
use crate::ui::{GameInfo, ShareRow};
use padrelay::{games::valid_executable, profiles::Library};

impl Editor {
    pub(super) fn refresh_library(&self, w: &App) {
        let lib = &self.book.library;
        // Explain where the shared controls apply. Keep the stored profile
        // and its index unchanged, including after adding the first game.
        let general = if lib.games.is_empty() {
            "All games"
        } else {
            "All other games"
        };
        w.set_profiles(strings(std::iter::once(general).chain(lib.names().skip(1))));
        w.set_profile(self.book.current as i32);
        w.set_automatic_profile(lib.title(self.players.automatic).into());
        w.set_pin_choices(strings(std::iter::once("Automatic").chain(lib.names())));
        w.set_game_options(strings(
            std::iter::once("Standard Xbox controls".to_string())
                .chain(lib.names().map(|s| format!("Copy {s}"))),
        ));
        w.set_pins(model(
            self.players
                .pinned
                .into_iter()
                .map(|n| n.map_or(0, |i| (i + 1) as i32)),
        ));
    }
    fn select_game(&mut self, w: &App, index: usize) {
        if self.book.library.profile(index).is_none() {
            return;
        }
        self.book.current = index;
        self.layer = 0;
        self.close_panel(w);
        self.restart(w);
        w.set_hint(if index == 0 {
            "These controls apply to every game without its own layout.".into()
        } else {
            format!("Changes apply only to {}.", self.book.library.title(index)).into()
        });
    }

    pub fn search(&mut self, w: &App, q: &str) {
        if w.get_page() == "manage" {
            self.manage_list(w, q, w.get_managed_games().game as usize);
        } else if w.get_page() == "find" {
            self.filter_controls(w, q);
        } else {
            self.filter_games(w, q, false);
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
        let (button,explain)=match action {
            Plan::New if paths.len()>16=>("Choose one file","One profile can hold up to 16 files. Choose a single file or filter by store.".into()),
            Plan::New if copies=>("Add copies","Use one independent profile for these copies. Choose a single store to keep them separate.".into()),
            Plan::New if paths.len()>1=>("Add game","These files will share one profile. Choose a specific file to keep its controls separate.".into()),
            Plan::New=>("Add game","Your starting controls will be copied. Changes here will only affect this game.".into()),
            Plan::Open(i)=>("Open profile",format!("Already uses {}. Open it to review its controls.",book.title(i))),
            Plan::Link(i)=>(if copies{"Link copies"}else{"Link files"},format!("Use the existing {} profile for all the files below. Its controls will stay the same.",book.title(i))),
            Plan::Separate=>("Choose one file","These files use separate profiles. Pick a store or one file to keep the profiles separate.".into()),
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

    fn accept_game(&mut self, w: &App) -> Result<(), String> {
        if w.get_page() != "games" || w.get_playing() {
            return Ok(());
        }
        let entry = self
            .picker
            .current()
            .ok_or("Choose an installed game or select Add manually.")?;
        let files = entry.paths(self.picker.file);
        let action = plan(&self.book.library, &files);
        if !matches!(action, Plan::Open(_)) && files.iter().any(|p| !valid_executable(p)) {
            return Err(
                "A selected file is no longer available. Check again or add the file manually."
                    .into(),
            );
        }
        let title = w.get_game_name();
        if action == Plan::New && self.book.library.name_taken(&title, None) {
            return Err("Choose a different profile name to tell the two games apart.".into());
        }
        let start = usize::try_from(w.get_game_source() - 1).ok();
        self.book
            .add(&title, &files, start, self.layer, self.source)?;
        self.select_game(w, self.book.current);
        if !matches!(action, Plan::Open(_)) {
            w.set_hint(
                format!(
                    "{} is ready to edit. Save changes to use these controls in game.",
                    self.book.library.title(self.book.current)
                )
                .into(),
            );
        }
        Ok(())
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
                self.sync_choices(w)?;
            }
            _ if key.starts_with("manage-") && !w.get_playing() => {
                self.manage_action(w, key, Some(n))?;
                self.refresh(w);
                return Ok(());
            }
            "profile" if !w.get_playing() => self.select_game(w, n),
            "game-row" | "game-store" | "game-file"
                if w.get_page() == "games" && !w.get_playing() =>
            {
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
            "restore" if !w.get_playing() => {
                let item = self.backups.get(n).ok_or("Select a backup first.")?;
                if confirm(
                    "Review saved controls?",
                    "Replace all profiles in the draft with this backup? You can undo the restore before saving.",
                ) {
                    let old = self.book.library.clone();
                    self.book.restore(item, self.layer, self.source)?;
                    self.players.rebind(&old, &self.book.library);
                    self.select_game(w, 0);
                    w.set_hint(
                        "Backup loaded. Review it in Test, then Save changes or Undo.".into(),
                    );
                }
            }
            _ => {}
        }
        self.refresh_library(w);
        Ok(())
    }

    pub(super) fn choose_executable(w: &App) -> Result<Option<std::path::PathBuf>, String> {
        let dialog = rfd::FileDialog::new().set_title("Choose the game executable");
        #[cfg(windows)]
        let dialog = dialog.add_filter("Game executable", &["exe"]);
        match super::focus::pick_file(w, dialog) {
            Some(p) if !valid_executable(&p) => Err("Select a local game executable.".into()),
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
                    w.set_game_source(self.book.current as i32 + 1);
                }
                w.set_page("games".into());
                w.set_hint("Choose a game and review its files. Controls stay in your draft until you save.".into());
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
            "manage" if !w.get_creating() => {
                self.close_panel(w);
                w.set_testing(false);
                w.set_query("".into());
                w.set_page("manage".into());
                self.manage_list(w, "", self.book.current);
                w.set_hint("Only your profile changes. Game files stay on this computer.".into());
            }
            _ if key.starts_with("manage-") => self.manage_action(w, key, None)?,
            "backups" => {
                self.backups = self.book.store.list();
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                w.set_backup_rows(strings(self.backups.iter().enumerate().map(|(i, b)| {
                    let diff = now.saturating_sub(b.date / 1000);
                    let age = match diff {
                        0..=59 => "Just now".into(),
                        60..=3599 => format!("{} min ago", diff / 60),
                        3600..=86399 => format!("{} hours ago", diff / 3600),
                        _ => format!("{} days ago", diff / 86400),
                    };
                    format!(
                        "{}     ·     {age}     ·     Default + {} games",
                        ["Newest", "Previous", "Older"].get(i).unwrap_or(&"Older"),
                        b.games
                    )
                })));
                w.set_page(key.into());
            }
            "automatic" => {
                self.players.pinned = [None; 4];
                self.sync_choices(w)?;
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn travel(&mut self, w: &App, redo: bool) {
        use workspace::Destination;
        if let Some(destination) =
            self.book
                .travel(&mut self.players, redo, self.layer, self.source)
        {
            let (layer, source, structural) = match destination {
                Destination::Control(layer, source) => (layer, source, false),
                Destination::Library(layer, source) => (layer, source, true),
                Destination::GameLinks(index) => {
                    self.close_panel(w);
                    w.set_testing(false);
                    w.set_query("".into());
                    w.set_page("manage".into());
                    self.manage_list(w, "", index);
                    w.set_hint(
                        format!(
                            "{} for {}.",
                            if redo { "Redid change" } else { "Undid change" },
                            self.book.library.title(index)
                        )
                        .into(),
                    );
                    return;
                }
            };
            self.layer = layer.min(self.book.profile().layout.names().len() - 1);
            self.source = source;
            self.close_panel(w);
            self.restart(w);
            if !structural && !w.get_testing() {
                self.pick(w, source);
            }
            w.set_hint(
                format!(
                    "{} in {}.",
                    if redo { "Redid change" } else { "Undid change" },
                    self.book.library.title(self.book.current)
                )
                .into(),
            );
        }
    }
}
