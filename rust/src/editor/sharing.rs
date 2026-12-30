//! Browsing is read-only. Applying a selection changes the undoable draft,
//! while saving a copy and exporting never change which profile is active.
use super::*;
use crate::ui::{ShareData, ShareRow};
use padrelay::transfer::report::{self, LineKind};
use padrelay::{
    profiles::{Library, Store},
    transfer::{self, CopyFile, Proposal},
};
use std::sync::mpsc::{self, Receiver, TryRecvError};

const SAVE: usize = 0;
const COPIES: usize = 1;
const PROFILES: usize = 2;
const STEAM: usize = 3;
const EARLIER: usize = 4;
const FAVORITES: usize = 5;
const IMPORT: usize = 6;

enum Load {
    List(Vec<CopyFile>),
    Profiles(Vec<Proposal>),
    File(Box<Proposal>),
}

#[derive(Default)]
pub(super) struct Sharing {
    active: bool,
    baseline: Option<Box<padrelay::layout::Layout>>,
    tab: usize,
    pending: Option<Receiver<Result<Load, String>>>,
    files: Vec<CopyFile>,
    profiles: Vec<Proposal>,
    selected_file: Option<Box<Proposal>>,
    just_saved: Option<std::path::PathBuf>,
    visible: Vec<usize>,
    selected: Option<usize>,
}

fn item(title: &str, detail: &str, kind: i32) -> ShareRow {
    ShareRow {
        title: title.into(),
        detail: detail.into(),
        before: Default::default(),
        kind,
    }
}

fn filter(title: &str, detail: &str, text: &str) -> bool {
    text.is_empty() || title.to_lowercase().contains(text) || detail.to_lowercase().contains(text)
}

fn instructions(tab: usize) -> &'static str {
    match tab {
        COPIES => "Copies you saved on this computer.",
        FAVORITES => "Your favorite layouts, saved on this computer.",
        PROFILES => "Copy the controls of another game. That game keeps its own.",
        STEAM => "Read the notes first. Some Steam controls work differently here.",
        EARLIER => "Add your old games, or copy just the controls of one.",
        IMPORT => "Use these controls now, or save a copy for later.",
        _ => "",
    }
}

fn current(lib: &Library, index: usize) -> Proposal {
    Proposal::copy(lib.title(index), &lib.profile(index).unwrap().layout)
}

impl Sharing {
    fn selection(&self) -> Option<&Proposal> {
        let index = self.selected?;
        if self.reads_disk() {
            self.selected_file.as_deref()
        } else {
            self.profiles.get(index)
        }
    }
    fn reads_disk(&self) -> bool {
        matches!(self.tab, COPIES | STEAM | FAVORITES)
    }
    fn begin(&mut self, w: &App, tab: usize, book: &Workspace) {
        *self = Self {
            active: true,
            baseline: (tab != SAVE).then(|| Box::new(book.profile().layout.clone())),
            tab,
            ..Default::default()
        };
        w.set_share_data(ShareData {
            tab: tab as i32,
            selected: -1,
            full: tab == SAVE,
            ..Default::default()
        });
        w.set_share_query("".into());
        w.set_use_audio(false);
    }
    fn load(&mut self, w: &App, f: impl FnOnce() -> Result<Load, String> + Send + 'static) {
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending = Some(rx);
        let mut data = w.get_share_data();
        data.loading = true;
        data.message = "".into();
        w.set_share_data(data);
        if std::thread::Builder::new()
            .name("padrelay-layouts".into())
            .spawn(move || {
                let _ = tx.send(f());
            })
            .is_err()
        {
            self.pending = None;
            self.error(w, "Could not read the controls. Try again.".into());
        }
    }
    fn error(&self, w: &App, error: String) {
        let mut data = w.get_share_data();
        data.loading = false;
        data.message = error.into();
        w.set_share_data(data);
    }
    pub(super) fn tick(&mut self, w: &App) {
        if !self.active {
            return;
        }
        if w.get_page() != "sharing" {
            *self = Self::default();
            w.set_share_data(ShareData::default());
            return;
        }
        let Some(rx) = &self.pending else {
            return;
        };
        let loaded = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err("Could not finish reading the controls. Try again.".into())
            }
        };
        self.pending = None;
        match loaded {
            Ok(Load::List(files)) => {
                self.files = files;
                self.search(w, &w.get_share_query());
            }
            Ok(Load::Profiles(profiles)) => {
                self.profiles = profiles;
                self.search(w, &w.get_share_query());
            }
            Ok(Load::File(file)) => {
                self.selected_file = Some(file);
                self.preview(w);
            }
            Err(msg) => self.error(w, msg),
        }
    }
    fn tab(&mut self, w: &App, book: &Workspace, tab: usize) {
        self.begin(w, tab, book);
        w.set_hint(instructions(tab).into());
        match tab {
            SAVE => {
                self.profiles.push(current(&book.library, book.current));
                w.set_copy_name(transfer::suggested_name(&self.profiles[0].title, false).into());
                self.selected = Some(0);
                self.preview(w);
            }
            PROFILES => {
                self.profiles = (0..=book.library.games.len())
                    .filter(|&i| i != book.current)
                    .map(|i| current(&book.library, i))
                    .collect();
                self.search(w, "");
            }
            COPIES | FAVORITES => {
                let dir = book.store.directory().to_owned();
                let list = if tab == FAVORITES {
                    transfer::list_favorites
                } else {
                    transfer::list_copies
                };
                self.load(w, move || list(&dir).map(Load::List));
            }
            STEAM => self.load(w, move || Ok(Load::List(transfer::steam_files()))),
            EARLIER => {
                let parent = book
                    .store
                    .directory()
                    .parent()
                    .map(std::path::Path::to_owned);
                self.load(w, move || {
                    transfer::earlier_profiles(&parent.ok_or(
                        "PadRelay Legacy’s folder wasn’t found. Choose Open a file… instead.",
                    )?)
                    .map(Load::Profiles)
                });
            }
            _ => {}
        }
    }
    pub(super) fn search(&mut self, w: &App, q: &str) {
        if !self.active || self.tab == SAVE || (self.pending.is_some() && self.files.is_empty()) {
            return;
        }
        let query = q.trim().to_lowercase();
        let mut rows = Vec::new();
        self.visible.clear();
        let mut add = |i, title: &str, detail: &str| {
            if filter(title, detail, &query) {
                rows.push(item(title, detail, 0));
                self.visible.push(i);
            }
        };
        for (i, file) in self.files.iter().enumerate() {
            add(i, &file.title, &file.detail);
        }
        for (i, p) in self.profiles.iter().enumerate() {
            let detail = if let Some(desc) = p.description.as_deref() {
                desc.to_owned()
            } else {
                let sets = p.layout.layer_count() - 1;
                match sets {
                    0 => "One button set".into(),
                    1 => "Two button sets".into(),
                    _ => format!("{} button sets", sets + 1),
                }
            };
            add(i, &p.title, &detail);
        }
        let mut data = w.get_share_data();
        data.list = model(rows.into_iter());
        data.can_add = self.profiles.iter().any(Proposal::has_associations);
        data.loading = false;
        data.message = if self.visible.is_empty() {
            if !query.is_empty() {
                "No matches. Try a different search."
            } else {
                match self.tab {
                    COPIES => "Nothing saved yet. Open Your controls to save a copy here.",
                    FAVORITES => "Choose a layout in another tab and select Add to favorites.",
                    PROFILES => "Add another game first. Its controls show up here.",
                    STEAM => "No Steam layouts found on this PC. You can still open a .vdf file.",
                    _ => "No controls found in this file.",
                }
            }
        } else {
            ""
        }
        .into();
        w.set_share_data(data);
        let index = self.just_saved.take().and_then(|path| {
            self.visible
                .iter()
                .position(|&i| self.files.get(i).is_some_and(|f| f.path == path))
        });
        self.pick(w, index.unwrap_or(0));
    }
    fn pick(&mut self, w: &App, n: usize) {
        let mut data = w.get_share_data();
        self.selected = self.visible.get(n).copied();
        data.selected = if self.selected.is_some() {
            n as i32
        } else {
            -1
        };
        if self.selected.is_some() {
            data.message = "".into();
        }
        data.copying = false;
        data.favoriting = false;
        data.ready = false;
        data.has_audio = false;
        data.extended = false;
        data.loading = false;
        data.title = "".into();
        data.report = Default::default();
        self.pending = None;
        self.selected_file = None;
        w.set_share_data(data);
        let Some(index) = self.selected else {
            return;
        };
        if self.reads_disk() {
            let file = self.files[index].path.clone();
            self.load(w, move || {
                let mut options = transfer::from_file(&file)?;
                if options.len() != 1 {
                    return Err(
                        "This file holds several games. Choose Open a file… to see them.".into(),
                    );
                }
                Ok(Load::File(Box::new(options.remove(0))))
            });
        } else {
            self.preview(w);
        }
    }
    fn preview(&self, w: &App) {
        w.set_use_audio(false);
        self.report(w, self.tab == SAVE, false);
    }
    fn report(&self, w: &App, full: bool, custom: bool) {
        let Some(p) = self.selection() else {
            return;
        };
        let mut data = w.get_share_data();
        let rows = match self.baseline.as_deref() {
            Some(current) if !full => report::changes(current, p, custom),
            _ => report::lines(p),
        };
        data.full = full;
        data.report = model(rows.into_iter().map(|line| ShareRow {
            title: line.title.into(),
            detail: line.detail.into(),
            before: line.before.unwrap_or_default().into(),
            kind: match line.kind {
                LineKind::Control => 0,
                LineKind::Heading => 1,
                LineKind::Note => 2,
            },
        }));
        data.title = if matches!(self.tab, COPIES | FAVORITES) {
            self.files[self.selected.unwrap()].title.as_str()
        } else {
            p.title.as_str()
        }
        .into();
        data.has_audio = p.has_audio();
        data.extended = !p.layout.earlier_changes().is_empty();
        data.ready = true;
        data.loading = false;
        data.message = "".into();
        w.set_share_data(data);
    }
}

impl Editor {
    /// Opening a file from a running terminal relay goes through the same
    /// preview and consent steps as clicking Import in the editor.
    pub fn review_layout(&mut self, w: &App, path: std::path::PathBuf) {
        w.set_page("sharing".into());
        self.sharing.begin(w, IMPORT, &self.book);
        w.set_hint(instructions(IMPORT).into());
        self.sharing
            .load(w, move || transfer::from_file(&path).map(Load::Profiles));
    }

    pub fn layout_search(&mut self, w: &App, q: &str) {
        self.sharing.search(w, q);
    }
    pub(super) fn change_sharing(&mut self, w: &App, key: &str, n: usize) {
        if w.get_page() != "sharing" {
            return;
        }
        match key {
            "share-tab" if n <= FAVORITES => self.sharing.tab(w, &self.book, n),
            "share-pick" if n < self.sharing.visible.len() => self.sharing.pick(w, n),
            "share-view" if self.sharing.tab != SAVE => {
                self.sharing.report(w, n != 0, w.get_use_audio())
            }
            "share-audio" if self.sharing.tab != SAVE => {
                self.sharing.report(w, w.get_share_data().full, n != 0)
            }
            _ => {}
        }
    }
    pub(super) fn share_command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if matches!(cmd, "sharing" | "share-earlier" | "share-steam") {
            if w.get_creating() {
                return Err("Finish the new button set first, or cancel it.".into());
            }
            w.set_capturing(false);
            w.set_listening(false);
            w.set_page("sharing".into());
            self.sharing.tab(
                w,
                &self.book,
                match cmd {
                    "share-earlier" => EARLIER,
                    "share-steam" => STEAM,
                    _ => SAVE,
                },
            );
            return Ok(());
        }
        if w.get_page() != "sharing" {
            return Ok(());
        }
        let selected = || self.sharing.selection().ok_or("Choose one first.");
        let store = &self.book.store;
        match cmd {
            "share-community" => version::Community::Layouts.open(self.shell.offline),
            "share-post" => {
                version::Community::Share.open(self.shell.offline);
                if !self.shell.offline {
                    w.set_hint(
                        "Add only the file you want everyone to see. Nothing was sent yet.".into(),
                    );
                }
            }
            "share-import" => {
                let Some(path) = super::focus::pick_file(
                    w,
                    rfd::FileDialog::new()
                        .set_title("Open controls from a file")
                        .add_filter("Controls", &["json", "vdf", "conf"]),
                ) else {
                    return Ok(());
                };
                self.review_layout(w, path);
            }
            "share-export" | "share-older" => export(
                store,
                selected()?,
                w.get_use_audio(),
                cmd == "share-older",
                w,
            )?,
            "share-name" | "share-favorite" | "share-cancel" if self.sharing.tab != SAVE => {
                let mut data = w.get_share_data();
                data.copying = cmd != "share-cancel";
                data.favoriting = cmd == "share-favorite";
                if data.copying {
                    selected()?;
                    let name = transfer::suggested_name(
                        &data.title,
                        self.sharing.tab == COPIES && !data.favoriting,
                    );
                    w.set_copy_name(name.into());
                    w.set_hint("".into());
                } else {
                    w.set_hint(instructions(self.sharing.tab).into());
                }
                w.set_share_data(data);
            }
            "share-save" | "share-save-favorite"
                if self.sharing.tab == SAVE || w.get_share_data().copying =>
            {
                let item = selected()?;
                if !item.warnings.is_empty()
                    && !confirm(
                        "Save these controls?",
                        "Some buttons work differently here or were left out. The notes in the list say which. Your original file stays as it is.",
                    )
                {
                    return Ok(());
                }
                // Preserve the owner's own sounds for local copies. For
                // incoming layouts include audio only after an explicit choice.
                let sounds = self.sharing.tab == SAVE || w.get_use_audio();
                if cmd == "share-save-favorite" || w.get_share_data().favoriting {
                    let path = transfer::save_favorite(store, &w.get_copy_name(), item, sounds)?;
                    self.sharing.tab(w, &self.book, FAVORITES);
                    self.sharing.just_saved = Some(path);
                    w.set_done("Saved to Favorites".into());
                    return Ok(());
                }
                let path = transfer::save_copy(store, &w.get_copy_name(), item, sounds)?;
                if matches!(self.sharing.tab, SAVE | COPIES) {
                    self.sharing.tab(w, &self.book, COPIES);
                    self.sharing.just_saved = Some(path);
                } else {
                    // A collection may contain many profiles. Leave the player
                    // on this selection so they can keep browsing the source.
                    let mut data = w.get_share_data();
                    data.copying = false;
                    w.set_share_data(data);
                }
                w.set_hint("".into());
                w.set_done("Copy saved".into());
            }
            "share-remove" if matches!(self.sharing.tab, COPIES | FAVORITES) => {
                let tab = self.sharing.tab;
                let index = self.sharing.selected.ok_or("Choose a layout first.")?;
                let file = &self.sharing.files[index];
                if confirm(
                    if tab == FAVORITES {
                        "Remove from Favorites?"
                    } else {
                        "Delete this saved copy?"
                    },
                    &format!(
                        "“{}” goes away for good. The controls of your games stay as they are.",
                        file.title
                    ),
                ) {
                    file.remove(store)?;
                    self.sharing.tab(w, &self.book, tab);
                    w.set_done(
                        if tab == FAVORITES {
                            "Removed from Favorites"
                        } else {
                            "Copy deleted"
                        }
                        .into(),
                    );
                }
            }
            "share-games" => self.add_earlier(w)?,
            "share-use" => self.apply_selection(w)?,
            _ => {}
        }
        Ok(())
    }

    fn apply_selection(&mut self, w: &App) -> Result<(), String> {
        let item = self.sharing.selection().ok_or("Choose one first.")?;
        let title = self.game_title(self.book.current);
        let mut notes = Vec::new();
        if item.layout.uses_desktop() {
            notes.push("These controls can press keys and move the mouse.");
        }
        if !item.warnings.is_empty() {
            notes.push("Some buttons work differently here. The notes in the list say which.");
        }
        if item.has_audio() && w.get_use_audio() && item.offers_sound_copy() {
            notes.push("Their own sounds are copied too. A missing one plays the built-in chime.");
        }
        if !notes.is_empty()
            && !confirm(
                "Use these controls?",
                &format!(
                    "{title} gets these controls. You can undo this.\n\n{}",
                    notes.join("\n\n")
                ),
            )
        {
            return Ok(());
        }
        let mut profile = self.book.profile().clone();
        profile.layout = item.install(&self.book.store, w.get_use_audio())?;
        if self.book.profile() != &profile {
            self.book.replace(profile, self.layer, self.source);
        }
        self.layer = 0;
        self.close_panel(w);
        w.set_testing(false);
        self.restart(w);
        w.set_done(format!("{title} has new controls").into());
        Ok(())
    }

    fn add_earlier(&mut self, w: &App) -> Result<(), String> {
        let mut plan =
            transfer::plan_games(&self.book.library, &self.sharing.profiles, &self.book.store)?;
        if plan.added == 0 {
            return Err(
                "All of these games are already here, or aren’t on this PC. You can still copy the controls of one."
                    .into(),
            );
        }
        let mut text = format!(
            "{} games come with their own controls. {} are already here or aren’t on this PC. Your other controls stay as they are.",
            plan.added, plan.skipped
        );
        if plan.desktop {
            text.push_str("\n\nSome of them can press keys and move the mouse.");
        }
        for note in plan.warnings.iter().take(4) {
            text.push_str("\n\n");
            text.push_str(note);
        }
        if plan.warnings.len() > 4 {
            text.push_str("\n\nOpen a game in the list to see all of its notes.");
        }
        if !confirm("Add these games?", &text) {
            return Ok(());
        }
        if plan.offers_sound_copy() {
            let copy = confirm(
                "Copy their sounds too?",
                "Yes copies the sounds from your PadRelay Legacy folder. No plays the built-in chime instead.",
            );
            plan.choose_sounds(&self.book.store, copy)?;
        }
        self.book.remember(self.layer, self.source, true, "");
        self.book.library = plan.draft;
        self.layer = 0;
        self.close_panel(w);
        w.set_testing(false);
        self.restart(w);
        w.set_done(format!("Added {} games", plan.added).into());
        Ok(())
    }
}

fn export(
    store: &Store,
    selection: &Proposal,
    include: bool,
    older: bool,
    w: &App,
) -> Result<(), String> {
    if selection.layout.has_apps()
        && !confirm(
            "Save without local apps?",
            "App buttons will be unassigned in the file. Your own buttons will stay the same.",
        )
    {
        return Ok(());
    }
    let changes = if older {
        selection.layout.earlier_changes()
    } else {
        Vec::new()
    };
    if !changes.is_empty()
        && !confirm(
            "Save a file for PadRelay Legacy?",
            &format!(
                "{}\n\nYour own controls stay the same.",
                changes.join("\n\n")
            ),
        )
    {
        return Ok(());
    }
    let sounds = selection.has_audio() && include;
    if sounds
        && !confirm(
            "Put your sounds in the file?",
            "Whoever gets the file can play them. Only include recordings you want to share.",
        )
    {
        return Ok(());
    }
    let Some(mut dest) = super::focus::save_file(
        w,
        rfd::FileDialog::new()
            .set_title("Save controls as a file")
            .add_filter("PadRelay controls", &["json"])
            .set_file_name("PadRelay-controls.json"),
    ) else {
        return Ok(());
    };
    if dest.extension().is_none() {
        dest.set_extension("json");
    }
    if older {
        selection.export_for_earlier_versions(store, &dest, sounds)?;
    } else {
        selection.export(store, &dest, sounds)?;
    }
    w.set_hint("".into());
    w.set_done(
        if sounds {
            "File saved, with your sounds"
        } else {
            "File saved"
        }
        .into(),
    );
    Ok(())
}
