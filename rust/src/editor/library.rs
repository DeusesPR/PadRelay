use super::*;
use padrelay::{games::valid_executable, profiles::Library};
use std::path::PathBuf;

impl Editor {
    pub(super) fn refresh_library(&self, w: &App) {
        let lib = &self.book.library;
        w.set_profiles(strings(lib.names()));
        w.set_profile(self.book.current as i32);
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
        w.set_game_folder(if self.book.current == 0 {
            "Applies to games without their own profile.".into()
        } else {
            lib.games[self.book.current - 1]
                .executables
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n")
                .into()
        });
    }
    fn select_game(&mut self, w: &App, index: usize) {
        if self.book.library.profile(index).is_none() {
            return;
        }
        self.book.current = index;
        self.layer = 0;
        self.close_panel(w);
        self.restart(w);
        w.set_hint(format!("Editing {}.", self.book.library.title(index)).into());
    }

    pub fn search(&mut self, w: &App, q: &str) {
        self.picker.filter(q);
        let lib = &self.book.library;
        w.set_game_rows(strings(self.picker.shown.iter().map(|&i| {
            let g = &self.picker.games[i];
            let suffix = if lib.find(&g.executable).is_some() {
                "Open profile"
            } else {
                "Add game"
            };
            format!("{}     ·     {}     ·     {}", g.title, g.store, suffix)
        })));
    }
    fn add_game(&mut self, w: &App, title: &str, path: PathBuf) -> Result<(), String> {
        if !valid_executable(&path) {
            return Err("Choose the local game file that stays open while you play.".into());
        }
        let start = usize::try_from(w.get_game_source() - 1).ok();
        self.book.add(title, path, start, self.layer, self.source)?;
        self.select_game(w, self.book.current);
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
            "profile" if !w.get_playing() => self.select_game(w, n),
            "game-row" if !w.get_playing() => {
                let game = self
                    .picker
                    .shown
                    .get(n)
                    .and_then(|i| self.picker.games.get(*i))
                    .ok_or("Select a game first.")?
                    .clone();
                self.add_game(w, &game.title, game.executable)?;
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

    fn manual(&mut self, w: &App, link: bool) -> Result<(), String> {
        let dialog = rfd::FileDialog::new().set_title("Choose the game executable");
        #[cfg(windows)]
        let dialog = dialog.add_filter("Game executable", &["exe"]);
        let Some(p) = dialog.pick_file() else {
            return Ok(());
        };
        if !valid_executable(&p) {
            return Err("Select a local game executable.".into());
        }
        if link {
            let mut next = self.book.library.clone();
            next.link(self.book.current, p.clone())?;
            if confirm(
                "Link another game file?",
                &format!(
                    "Use {} when you play {}?",
                    self.book.library.title(self.book.current),
                    p.display()
                ),
            ) {
                self.book.remember(self.layer, self.source, true, "");
                self.book.library = next;
                w.set_hint("Game file linked. Choose Save changes to keep it.".into());
            }
        } else {
            let title = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Game")
                .to_string();
            self.add_game(w, &title, p)?;
        }
        Ok(())
    }

    pub(super) fn library_command(&mut self, w: &App, key: &str) -> Result<(), String> {
        match key {
            "games" | "scan" => {
                self.close_panel(w);
                w.set_testing(false);
                if key == "games" {
                    w.set_query("".into());
                    w.set_game_source(0);
                }
                w.set_page("games".into());
                self.search(w, &w.get_query());
                if !self.picker.scanned || key == "scan" {
                    self.picker.scan();
                }
                w.set_scanning(self.picker.pending.is_some());
            }
            "manual" | "link" => self.manual(w, key == "link")?,
            "forget" if self.book.current > 0 => {
                if confirm(
                    "Remove game profile?",
                    &format!(
                        "Remove {} and all its linked files from the draft? The game files stay on this computer.",
                        self.book.library.title(self.book.current)
                    ),
                ) {
                    let old = self.book.library.clone();
                    self.book.remember(self.layer, self.source, true, "");
                    self.book.library.games.remove(self.book.current - 1);
                    self.players.rebind(&old, &self.book.library);
                    self.book.current = 0;
                    self.select_game(w, 0);
                    w.set_hint(
                        "Removed from the draft. Choose Undo to restore the profile.".into(),
                    );
                }
            }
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
            "open" => {
                let Some(p) = layout_dialog().pick_file() else {
                    return Ok(());
                };
                let l = Layout::load(&p)?;
                if l.uses_desktop()
                    && !confirm(
                        "This layout includes keyboard or mouse actions",
                        "When you play, these controls can send keys or mouse clicks to the active window. Open the layout in Test to review it before saving?",
                    )
                {
                    return Ok(());
                }
                self.record();
                self.book.profile_mut().layout = l;
                self.layer = 0;
                self.close_panel(w);
                w.set_testing(true);
                self.restart(w);
                w.set_hint(
                    "Reviewing a layout. Nothing is sent to your game. Save to keep it.".into(),
                );
            }
            "export" => {
                let Some(mut p) = layout_dialog()
                    .set_file_name("PadRelay-layout.json")
                    .save_file()
                else {
                    return Ok(());
                };
                if p.extension().is_none() {
                    p.set_extension("json");
                }
                if p.exists() {
                    return Err("Choose a new filename to keep the existing layout.".into());
                }
                self.book.profile().layout.save(&p)?;
                w.set_hint("Layout exported without personal game paths.".into());
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn travel(&mut self, w: &App, redo: bool) {
        let old: Library = self.book.library.clone();
        if let Some((layer, source, structural)) = self.book.travel(redo, self.layer, self.source) {
            self.layer = layer.min(self.book.profile().layout.names().len() - 1);
            self.source = source;
            if structural {
                self.players.rebind(&old, &self.book.library);
            }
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

fn layout_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("PadRelay layout", &["json"])
}
