//! Stage the file list separately from the player's profiles. Opening a row
//! never writes or links anything. The final button confirms exactly one plan.
use padrelay::{
    games::{self, GameCandidate},
    profiles::Library,
};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plan {
    New,
    Open(usize),
    Link(usize),
    Separate,
}

pub(super) fn plan(lib: &Library, paths: &[PathBuf]) -> Plan {
    let mut owner = None;
    let mut unlinked = false;
    for file in paths {
        if let Some(index) = lib.find(file) {
            if owner.is_some_and(|n| n != index) {
                return Plan::Separate;
            }
            owner = Some(index);
        } else {
            unlinked = true;
        }
    }
    match owner {
        Some(i) if unlinked => Plan::Link(i),
        Some(i) => Plan::Open(i),
        None => Plan::New,
    }
}

pub(super) struct Entry {
    pub title: String,
    pub stores: Vec<String>,
    files: Vec<(String, PathBuf)>,
}

fn display_leaf(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
impl Entry {
    fn append(&mut self, game: &GameCandidate) {
        if !self.stores.contains(&game.store) {
            self.stores.push(game.store.clone());
        }
        for path in std::iter::once(&game.executable).chain(&game.aliases) {
            if !self.files.iter().any(|(_, p)| p == path) {
                self.files.push((game.store.clone(), path.clone()));
            }
        }
    }

    pub fn detail(&self) -> String {
        let stores = self.stores.join(" · ");
        if self.files.len() > 1 {
            format!("{stores}   ·   {} files", self.files.len())
        } else {
            stores
        }
    }
    pub fn options(&self) -> Vec<String> {
        if self.files.len() < 2 {
            return Vec::new();
        }
        let mut names = vec![format!("All {} game files", self.files.len())];
        let mut used = HashMap::new();
        for (store, path) in &self.files {
            let name = format!("{}  ·  {}", store, display_leaf(path));
            let n = used.entry(name.clone()).or_insert(0);
            *n += 1;
            names.push(if *n > 1 {
                format!("{name}  ({n})")
            } else {
                name
            });
        }
        names
    }
    pub fn paths(&self, n: usize) -> Vec<PathBuf> {
        if n == 0 {
            self.files.iter().map(|(_, p)| p.clone()).collect()
        } else {
            self.files
                .get(n - 1)
                .map(|(_, p)| vec![p.clone()])
                .unwrap_or_default()
        }
    }
    pub fn multiple_stores(&self, n: usize) -> bool {
        n == 0 && self.stores.len() > 1
    }

    pub fn proposed_name(&self, lib: &Library, n: usize) -> String {
        let store = n
            .checked_sub(1)
            .and_then(|idx| self.files.get(idx))
            .map(|(s, _)| s)
            .or_else(|| self.stores.first())
            .map_or("Game", String::as_str);
        let base = self.title.trim().chars().take(128).collect::<String>();
        let taken = |s: &str| lib.names().any(|name| name.eq_ignore_ascii_case(s));
        if !taken(&base) {
            return base;
        }
        for i in 1..=260 {
            let suffix = if i == 1 {
                format!(" ({store})")
            } else {
                format!(" ({store} {i})")
            };
            let candidate = format!(
                "{}{}",
                base.chars()
                    .take(128usize.saturating_sub(suffix.chars().count()))
                    .collect::<String>(),
                suffix
            );
            if !taken(&candidate) {
                return candidate;
            }
        }
        base
    }
}

#[derive(Default)]
pub(super) struct Picker {
    pub pending: Option<Receiver<Vec<GameCandidate>>>,
    games: Vec<GameCandidate>,
    pub rows: Vec<Entry>,
    pub stores: Vec<String>,
    pub store: usize,
    pub selected: Option<usize>,
    manual: Option<Entry>,
    pub file: usize,
    pub scanned: bool,
}

impl Picker {
    pub fn scan(&mut self) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(games::discover());
        });
        self.pending = Some(rx);
    }
    pub fn receive(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        let games = match rx.try_recv() {
            Ok(games) => games,
            Err(mpsc::TryRecvError::Disconnected) => Vec::new(),
            Err(mpsc::TryRecvError::Empty) => return false,
        };
        self.pending = None;
        self.catalog(games);
        true
    }
    fn catalog(&mut self, games: Vec<GameCandidate>) {
        let old = self
            .store
            .checked_sub(1)
            .and_then(|n| self.stores.get(n))
            .cloned();
        self.stores = games
            .iter()
            .map(|g| g.store.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        self.store = old
            .and_then(|s| self.stores.iter().position(|t| *t == s))
            .map_or(0, |i| i + 1);
        self.scanned = true;
        self.games = games;
    }
    pub fn reset(&mut self) {
        self.store = 0;
        self.selected = None;
        self.manual = None;
        self.file = 0;
    }
    pub fn manual(&mut self, file: PathBuf) {
        let title = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.selected = None;
        self.file = 0;
        self.manual = Some(Entry {
            title,
            stores: vec!["Manual".into()],
            files: vec![("Manual".into(), file)],
        });
    }
    pub fn select(&mut self, n: usize) {
        if n < self.rows.len() {
            self.manual = None;
            self.selected = Some(n);
            self.file = 0;
        }
    }
    pub fn current(&self) -> Option<&Entry> {
        self.manual
            .as_ref()
            .or_else(|| self.selected.and_then(|i| self.rows.get(i)))
    }
    pub fn filter(&mut self, query: &str, keep_manual: bool) {
        let title = self
            .selected
            .and_then(|i| self.rows.get(i))
            .map(|row| row.title.clone());
        // Preserve the chosen executable by path when a rescan reorders entries.
        let file = self
            .file
            .checked_sub(1)
            .and_then(|i| self.current()?.files.get(i).map(|(_, path)| path.clone()));
        if !keep_manual {
            self.manual = None;
        }
        self.rows.clear();
        self.selected = None;
        let q = query.trim().to_lowercase();
        let store = self.store.checked_sub(1).and_then(|n| self.stores.get(n));
        let mut group = HashMap::new();
        for g in &self.games {
            if store.is_some_and(|s| s != &g.store) {
                continue;
            }
            let key = g.title.to_lowercase();
            if !q.is_empty() && !key.contains(&q) && !g.store.to_lowercase().contains(&q) {
                continue;
            }
            let i = *group.entry(key).or_insert_with(|| {
                self.rows.push(Entry {
                    title: g.title.clone(),
                    stores: Vec::new(),
                    files: Vec::new(),
                });
                self.rows.len() - 1
            });
            self.rows[i].append(g);
        }
        if self.manual.is_none() {
            self.file = 0;
            self.selected = title
                .and_then(|t| self.rows.iter().position(|row| row.title == t))
                .or_else(|| {
                    (self.rows.len() == 1 && (!q.is_empty() || self.store != 0)).then_some(0)
                });
            if let (Some(path), Some(entry)) = (file, self.current()) {
                if let Some(i) = entry.files.iter().position(|(_, p)| *p == path) {
                    if entry.files.len() > 1 {
                        self.file = i + 1;
                    }
                } else if keep_manual {
                    // Losing a single chosen executable must never opt into all copies.
                    self.selected = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn game(title: &str, store: &str, exe: PathBuf) -> GameCandidate {
        GameCandidate {
            title: title.into(),
            store: store.into(),
            executable: exe,
            aliases: vec![],
        }
    }
    #[test]
    fn rescan_preserves_individual_file_consent_even_after_a_reorder_or_removal() {
        let a = game("Flight", "Store", "one.exe".into());
        let b = game("Flight", "Store", "two.exe".into());
        let mut picker = Picker::default();
        picker.catalog(vec![a.clone(), b.clone()]);
        picker.filter("flight", true);
        picker.file = 2;
        picker.catalog(vec![b, a.clone()]);
        picker.filter("flight", true);
        assert_eq!(picker.file, 1);
        picker.catalog(vec![a]);
        picker.filter("flight", true);
        assert!(picker.current().is_none());
    }
    #[test]
    fn review_keeps_stores_separable_and_never_merges_existing_profiles() {
        let d = tempfile::tempdir().unwrap();
        let one = d.path().join("a/game.exe");
        let two = d.path().join("b/game.exe");
        let alt = d.path().join("a/game-DX12.exe");
        let mut steam = game("Islands", "Steam", one.clone());
        steam.aliases.push(alt.clone());
        let games = vec![
            steam,
            game("ISLANDS", "GOG", two.clone()),
            game("Islands 2", "Steam", d.path().join("c/game.exe")),
        ];
        let mut picker = Picker::default();
        picker.catalog(games.clone());
        picker.filter("", true);
        assert_eq!(picker.rows.len(), 2);
        assert!(picker.current().is_none());
        picker.select(0);
        let selected = picker.current().unwrap();
        assert!(selected.multiple_stores(0));
        assert_eq!(selected.options().len(), 4);
        let files = selected.paths(0);
        assert_eq!(files, [one.clone(), alt.clone(), two.clone()]);
        let mut lib = Library::default();
        assert_eq!(plan(&lib, &files), Plan::New);
        lib.add("Islands", one.clone(), None).unwrap();
        assert_eq!(plan(&lib, &files), Plan::Link(1));
        assert_eq!(plan(&lib, &selected.paths(1)), Plan::Open(1));
        assert_eq!(selected.proposed_name(&lib, 3), "Islands (GOG)");
        lib.add("Islands (GOG)", two.clone(), None).unwrap();
        assert_eq!(plan(&lib, &files), Plan::Separate);
        picker.store = 1;
        picker.filter("", false);
        assert_eq!(
            picker.current().unwrap().paths(0),
            std::slice::from_ref(&two)
        );
        assert_eq!(
            plan(&lib, &picker.current().unwrap().paths(0)),
            Plan::Open(2)
        );
        picker.store = 0;
        picker.filter("gog", false);
        assert_eq!(picker.current().unwrap().paths(0), [two]);
        picker.manual(d.path().join("manual.exe"));
        picker.catalog(games);
        picker.filter("", true);
        assert_eq!(picker.current().unwrap().title, "manual");
        picker.filter("not found", false);
        assert!(picker.current().is_none());
    }
}
