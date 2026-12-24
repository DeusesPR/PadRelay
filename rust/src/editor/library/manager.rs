//! The list of games, and one game's name and files. None of this touches the
//! game files or changes which controls are open.
use super::*;
use crate::ui::{GameFile, GameRow};

/// `playing` is the game that is open right now, by name.
fn games(lib: &Library, query: &str, playing: &str) -> Vec<GameRow> {
    let needle = query.trim().to_lowercase();
    let mut rows: Vec<_> = lib
        .games
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            needle.is_empty()
                || entry.name.to_lowercase().contains(&needle)
                || entry
                    .executables
                    .iter()
                    .any(|p| p.to_string_lossy().to_lowercase().contains(&needle))
        })
        .map(|(i, entry)| GameRow {
            id: i as i32 + 1,
            name: entry.name.as_str().into(),
            detail: map::changes(&entry.profile.layout).into(),
            playing: entry.name == playing,
        })
        .collect();
    rows.sort_by_key(|row| !row.playing);
    rows
}

impl Editor {
    pub(super) fn game_list(&self, query: &str) -> Vec<GameRow> {
        let mut rows = games(&self.book.library, query, self.presence.behind());
        let name = self.game_title(0);
        if name.to_lowercase().contains(&query.trim().to_lowercase()) {
            rows.push(GameRow {
                id: 0,
                name: name.into(),
                detail: map::changes(&self.book.library.default.layout).into(),
                playing: false,
            });
        }
        rows
    }

    pub(super) fn show_one_game(&self, w: &App, game: usize) {
        let Some(entry) = game
            .checked_sub(1)
            .and_then(|i| self.book.library.games.get(i))
        else {
            w.set_page("manage".into());
            return;
        };
        w.set_game(game as i32);
        w.set_game_name(entry.name.as_str().into());
        w.set_game_files(model(entry.executables.iter().map(|path| {
            GameFile {
                name: path
                    .file_name()
                    .map_or_else(|| "Game file".into(), |n| n.to_string_lossy())
                    .as_ref()
                    .into(),
                folder: path
                    .parent()
                    .unwrap_or(path)
                    .to_string_lossy()
                    .as_ref()
                    .into(),
            }
        })));
        w.set_page("game".into());
    }

    pub(super) fn manage_action(
        &mut self,
        w: &App,
        action: &str,
        value: Option<usize>,
    ) -> Result<(), String> {
        let page = w.get_page();
        if page != "manage" && page != "game" {
            return Ok(());
        }
        w.set_hint("".into());
        let named = value.unwrap_or(0);
        match action {
            "manage-open" => {
                self.select_game(w, named);
                return Ok(());
            }
            "manage-ready" | "manage-share" => {
                if self.book.library.profile(named).is_some() {
                    self.book.current = named;
                    self.layer = 0;
                    self.restart(w);
                    let next = action.strip_prefix("manage-").unwrap_or_default();
                    self.command(w, if next == "share" { "sharing" } else { next })?;
                }
                return Ok(());
            }
            "manage-edit" => {
                self.show_one_game(w, named);
                self.trail.moved(&page, &w.get_page());
                return Ok(());
            }
            _ => {}
        }
        let index = if action == "manage-remove" {
            named
        } else {
            w.get_game() as usize
        };
        if index == 0 || index > self.book.library.games.len() {
            return Err("Choose a game first.".into());
        }
        let title = self.game_title(index);
        let (done, changed) = match action {
            "manage-rename" => (
                "Renamed",
                self.book
                    .edit_links(index, |lib| lib.rename(index, &w.get_game_name()))?,
            ),
            "manage-link" | "manage-relink" => {
                let Some(path) = Self::choose_executable(w)? else {
                    return Ok(());
                };
                self.book
                    .edit_links(index, |lib| match value {
                        Some(file) => lib.relink(index, file, path),
                        None => lib.link(index, path),
                    })
                    .map(|changed| ("Game file added", changed))?
            }
            "manage-unlink" => (
                "Game file removed from PadRelay",
                self.book
                    .edit_links(index, |lib| lib.unlink(index, named))?,
            ),
            "manage-remove" => {
                if !confirm(
                    &format!("Remove {title}?"),
                    "It goes back to the controls of every other game. The game itself stays on this computer, and you can undo this.",
                ) {
                    return Ok(());
                }
                let old = self.book.library.clone();
                self.book.remember(self.layer, self.source, true, "");
                self.book.library.games.remove(index - 1);
                self.players.rebind(&old, &self.book.library);
                if self.book.current == index {
                    self.book.current = 0;
                    self.layer = 0;
                } else if self.book.current > index {
                    self.book.current -= 1;
                }
                self.restart(w);
                self.trail = Trail::default();
                w.set_query("".into());
                w.set_page("manage".into());
                w.set_done(format!("Removed {title}").into());
                return Ok(());
            }
            _ => return Ok(()),
        };
        if changed {
            w.set_done(done.into());
        }
        self.show_one_game(w, index);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_keep_their_numbers_and_the_open_one_comes_first() {
        let root = tempfile::tempdir().unwrap();
        let file = |name| root.path().join(name);
        let mut lib = Library::default();
        assert!(games(&lib, "", "").is_empty());
        lib.add("Circuit", file("circuit.exe"), None).unwrap();
        lib.add("Orbit", file("test.exe"), None).unwrap();
        lib.link(2, file("Proton copy.exe")).unwrap();
        let ids = |rows: Vec<GameRow>| rows.iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(games(&lib, "", "")), [1, 2]);
        assert_eq!(ids(games(&lib, "", "Orbit")), [2, 1]);
        assert_eq!(ids(games(&lib, "  PROTON ", "")), [2]);
        assert_eq!(ids(games(&lib, "cIrcuit", "")), [1]);
        assert!(games(&lib, "Not a game", "").is_empty());
        let rows = games(&lib, "", "Orbit");
        assert!(rows[0].playing && !rows[1].playing);
        assert_eq!(rows[0].detail, "Nothing changed yet");
    }
}
