//! Inspect and repair private game associations without switching the editor
//! to the selected game or touching the game files.
use super::*;
use crate::ui::ManagedGames;

fn managed_games(lib: &Library, query: &str, prefer: usize) -> ManagedGames {
    let needle = query.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut selected = 0;
    for (i, entry) in lib.games.iter().enumerate() {
        if !needle.is_empty()
            && !entry.name.to_lowercase().contains(&needle)
            && !entry
                .executables
                .iter()
                .any(|p| p.to_string_lossy().to_lowercase().contains(&needle))
        {
            continue;
        }
        if i + 1 == prefer {
            selected = rows.len();
        }
        let name = entry
            .executables
            .first()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Game file");
        rows.push(ShareRow {
            kind: (i + 1) as i32,
            title: entry.name.as_str().into(),
            detail: if entry.executables.len() > 1 {
                format!("{name}  ·  +{} more", entry.executables.len() - 1).into()
            } else {
                name.into()
            },
            ..Default::default()
        });
    }
    let Some(row) = rows.get(selected) else {
        return ManagedGames::default();
    };
    let game = row.kind;
    let files = model(lib.games[game as usize - 1].executables.iter().map(|path| {
        ShareRow {
            title: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Game file")
                .into(),
            detail: path
                .parent()
                .unwrap_or(path)
                .to_string_lossy()
                .as_ref()
                .into(),
            ..Default::default()
        }
    }));
    ManagedGames {
        selected: selected as i32,
        game,
        files,
        title: row.title.clone(),
        rows: model(rows.into_iter()),
    }
}

impl Editor {
    pub(super) fn manage_list(&self, w: &App, query: &str, prefer: usize) {
        w.set_renaming_game(false);
        w.set_managed_games(managed_games(&self.book.library, query, prefer));
    }

    pub(super) fn manage_action(
        &mut self,
        w: &App,
        action: &str,
        value: Option<usize>,
    ) -> Result<(), String> {
        if w.get_page() != "manage" || w.get_playing() || w.get_creating() {
            return Ok(());
        }
        if action == "manage-pick" {
            self.manage_list(w, &w.get_query(), value.unwrap_or(0));
            return Ok(());
        }
        let index = w.get_managed_games().game as usize;
        if index == 0 || index > self.book.library.games.len() {
            return Err("Select a game profile first.".into());
        }
        if action == "manage-open" {
            self.select_game(w, index);
            return Ok(());
        }
        let (hint, changed) = match action {
            "manage-rename" => {
                let changed = self
                    .book
                    .edit_links(index, |lib| lib.rename(index, &w.get_game_name()))?;
                w.set_renaming_game(false);
                ("Renamed the profile.", changed)
            }
            "manage-link" | "manage-relink" => {
                let Some(path) = Self::choose_executable(w)? else {
                    return Ok(());
                };
                if let Some(file) = value {
                    (
                        "Updated the game file location.",
                        self.book
                            .edit_links(index, |lib| lib.relink(index, file, path))?,
                    )
                } else {
                    if !confirm(
                        "Link another game file?",
                        &format!(
                            "Use {} when you play {}?",
                            self.book.library.title(index),
                            path.display()
                        ),
                    ) {
                        return Ok(());
                    }
                    (
                        "Linked another game file.",
                        self.book.edit_links(index, |lib| lib.link(index, path))?,
                    )
                }
            }
            "manage-unlink" => {
                let file = value.ok_or("Choose a linked game file.")?;
                (
                    "Unlinked the file. It stays on this computer.",
                    self.book.edit_links(index, |lib| lib.unlink(index, file))?,
                )
            }
            "manage-remove" => {
                if !confirm(
                    "Remove game profile?",
                    &format!(
                        "Remove {} and all its links from the draft? Your game files stay on this computer.",
                        self.book.library.title(index)
                    ),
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
                ("Removed the profile from your draft.", true)
            }
            _ => return Ok(()),
        };
        if !changed {
            return Ok(());
        }
        // A search for the old file or title may no longer match. Show
        // the changed profile instead of silently selecting a different one.
        w.set_query("".into());
        self.manage_list(w, "", index.min(self.book.library.games.len()));
        w.set_hint(format!("{hint} Save to keep the change or Undo to restore it.").into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    #[test]
    fn search_and_preview_keep_library_ids_and_show_all_links() {
        let root = tempfile::tempdir().unwrap();
        let file = |name| root.path().join(name);
        let mut lib = Library::default();
        assert_eq!(managed_games(&lib, "", 0).game, 0);
        lib.add("Circuit", file("circuit.exe"), None).unwrap();
        lib.add("Circuit", file("test.exe"), None).unwrap();
        lib.link(2, file("Proton copy.exe")).unwrap();
        let old = lib.clone();
        let selection = managed_games(&lib, "  PROTON ", 1);
        assert_eq!((selection.selected, selection.game), (0, 2));
        assert_eq!(selection.rows.row_count(), 1);
        assert_eq!(selection.files.row_count(), 2);
        assert_eq!(
            selection.files.row_data(1).unwrap().title,
            "Proton copy.exe"
        );
        assert!(
            selection
                .files
                .row_data(0)
                .unwrap()
                .detail
                .ends_with(root.path().file_name().unwrap().to_str().unwrap())
        );
        let all = managed_games(&lib, "cIrcuit", 2);
        assert_eq!((all.selected, all.game), (1, 2));
        assert_eq!(all.rows.row_data(0).unwrap().kind, 1);
        let none = managed_games(&lib, "Not a real profile", 2);
        assert_eq!(none.game, 0);
        assert_eq!(none.files.row_count(), 0);
        assert_eq!(lib, old);
    }
}
