mod alerts;
mod background;
mod diagnostics;
mod dialog;
mod find;
mod focus;
mod input;
mod library;
mod live;
mod locator;
mod map;
mod navigate;
pub(crate) use map::practice;
mod photo;
pub(crate) use navigate::{bind as bind_arrows, keep as keep_focus};
pub(crate) use photo::{bind_highlights, locate_live as locate};
mod picker;
mod pointer;
mod preview;
mod repair;
mod sharing;
mod shell;
mod sounds;
mod tuning;
mod version;
pub mod workspace;
use crate::ui::{App, Nav, Point};
#[cfg(test)]
use padrelay::engine::Mode;
use padrelay::games::{Matching, Players};
use padrelay::labels::{MODE_NAMES, MODES, NAMES, binding_text, shortcut_buttons, switch_text};
use padrelay::relay::client::Client;
use padrelay::{
    actions::{self, EDITOR, LABELS as OUTPUT, Outputs},
    engine::Binding,
    layout::{Layout, Shortcut},
    profiles::Backup,
    relay::{Notice, Request, Snapshot},
    runtime::Mapper,
};
use picker::Picker;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{rc::Rc, time::Instant};
use workspace::{Workspace, confirm};
const FRONT: [(usize, i32, i32); 18] = [
    (4, 239, 46),
    (8, 304, 75),
    (10, 400, 110),
    (9, 496, 75),
    (5, 560, 46),
    (13, 205, 114),
    (11, 234, 86),
    (12, 233, 138),
    (14, 262, 112),
    (2, 535, 110),
    (3, 566, 83),
    (0, 567, 141),
    (1, 598, 113),
    (6, 321, 143),
    (21, 296, 250),
    (19, 400, 250),
    (20, 503, 250),
    (7, 479, 143),
];
const REAR: [(usize, i32, i32); 12] = [
    (5, 233, 36),
    (23, 231, 62),
    (25, 265, 55),
    (24, 535, 55),
    (22, 569, 62),
    (4, 567, 36),
    (29, 158, 289),
    (17, 227, 325),
    (15, 248, 246),
    (16, 552, 246),
    (18, 573, 325),
    (28, 642, 289),
];
fn model<T: Clone + 'static>(items: impl Iterator<Item = T>) -> ModelRc<T> {
    Rc::new(VecModel::from(items.collect::<Vec<_>>())).into()
}
fn strings<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> ModelRc<SharedString> {
    model(items.into_iter().map(|s| s.as_ref().into()))
}
fn describe(mask: u64, labels: &[&str]) -> SharedString {
    let values: Vec<_> = labels
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, s)| *s)
        .collect();
    if values.is_empty() {
        "—".into()
    } else {
        values.join(" + ").into()
    }
}
#[derive(Default, Clone, Copy)]
enum AfterPause {
    #[default]
    Edit,
    Controller(padrelay::relay::EditorShortcut),
    Test,
    Input,
}

/// What the map is for right now, once a page over it closes.
fn map_hint(w: &App) -> &'static str {
    if w.get_playing() {
        "Pause to edit your controls."
    } else if w.get_testing() {
        "Testing only. Nothing goes to your game or desktop."
    } else {
        "Click any control to edit it."
    }
}

/// The pages behind the open one. Back retraces the way here, and the places
/// on the navigation rail start over.
#[derive(Default)]
struct Trail(Vec<SharedString>);

impl Trail {
    fn place(page: &str) -> bool {
        matches!(
            page,
            "" | "tools" | "settings" | "sharing" | "manage" | "guide"
        )
    }
    fn moved(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        if Self::place(from) || Self::place(to) {
            self.0.clear();
        }
        if let Some(n) = self.0.iter().position(|p| p == to) {
            self.0.truncate(n);
        } else if !Self::place(to) {
            self.0.push(from.into());
        }
    }
}

pub struct Editor {
    book: Workspace,
    trail: Trail,
    layer: usize,
    source: usize,
    slot: usize,
    client: Option<Client>,
    route: input::Route,
    snapshot: Snapshot,
    physical: u64,
    live: live::Live,
    preview: preview::Preview,
    players: Players,
    tools: diagnostics::Tools,
    alerts: alerts::Alerts,
    sounds: sounds::Panel,
    finder: locator::Finder,
    shell: shell::Shell,
    background: background::Background,
    pointer: pointer::Pointer,
    version: version::Version,
    repair: repair::Repair,
    picker: Picker,
    sharing: sharing::Sharing,
    backups: Vec<Backup>,
    return_buttons: u64,
    game_window: focus::GameWindow,
    opening: bool,
    after_pause: AfterPause,
    last_big_picture: Option<Instant>,
    message: Option<String>,
}

fn family(id: u8) -> i32 {
    if actions::is_keyboard(id) {
        1
    } else if actions::is_mouse(id) {
        2
    } else if actions::is_padrelay(id) {
        3
    } else {
        0
    }
}
impl Editor {
    pub fn new(
        w: &App,
        book: Workspace,
        offline: bool,
        input: padrelay::input::Source,
        after_update: bool,
    ) -> Self {
        live::Live::initialize(w);
        w.set_sources(strings((0..NAMES.len()).map(map::control_name)));
        let gyro_inputs = (0..NAMES.len()).map(padrelay::axis::activation::label);
        w.set_activators(strings(
            std::iter::once("Always on").chain(gyro_inputs.clone()),
        ));
        w.set_gyro_pad_choices(strings(
            std::iter::once("Choose a controller input").chain(gyro_inputs),
        ));
        w.set_gyro_desktop_note(padrelay::runtime::GyroKeys::guidance().into());
        w.set_outputs(strings(OUTPUT));
        w.set_other_outputs(strings(
            OUTPUT
                .into_iter()
                .enumerate()
                .filter(|&(i, _)| !actions::is_padrelay(i as u8))
                .map(|(_, s)| s),
        ));
        w.set_key_list(strings(
            std::iter::once("Choose a key").chain(
                OUTPUT[actions::KEYBOARD as usize..actions::KEYBOARD_END as usize]
                    .iter()
                    .map(|n| n.strip_prefix("Key ").unwrap_or(n)),
            ),
        ));
        w.set_switch_buttons(strings(
            std::iter::once("None").chain(NAMES[..32].iter().copied()),
        ));
        w.set_modes(strings(MODE_NAMES));
        let mut message = None;
        let client = if offline {
            None
        } else {
            Client::new(input).map_err(|e| message = Some(e)).ok()
        };
        let preview = preview::Preview::new(book.profile());
        let mut state = Self {
            sounds: sounds::Panel::new(&book.store),
            version: version::Version::new(w, book.store.directory(), offline, after_update),
            book,
            trail: Trail::default(),
            layer: 0,
            source: 0,
            slot: 0,
            client,
            route: input::Route::new(input),
            snapshot: Snapshot::default(),
            physical: 0,
            live: live::Live::default(),
            preview,
            players: Players::default(),
            tools: Default::default(),
            alerts: Default::default(),
            finder: Default::default(),
            shell: shell::Shell::new(offline),
            background: Default::default(),
            pointer: Default::default(),
            repair: Default::default(),
            picker: Picker::default(),
            sharing: sharing::Sharing::default(),
            backups: vec![],
            return_buttons: 0,
            game_window: Default::default(),
            opening: false,
            after_pause: AfterPause::Edit,
            last_big_picture: None,
            message,
        };
        state.refresh(w);
        state.sync_sound_cues(w);
        state.status(w);
        w.set_hint(
            if state.book.recovery {
                "Review your controls. Save to recover your profiles."
            } else {
                ""
            }
            .into(),
        );
        if let Some(note) = state.version.outcome_note() {
            w.set_hint(note.into());
        }
        // Setup just added the driver or removed Legacy: show the result.
        if state.version.outcome_check()
            && let Err(e) = state.setup(w)
        {
            w.set_hint(e.into());
        }
        state
    }

    pub fn welcome(&mut self, w: &App) {
        // Back from a Setup change, Check setup shows its result first.
        if !self.book.recovery && !self.version.outcome_check() && self.book.store.needs_welcome() {
            w.set_welcome(true);
            self.show_guide(w);
        }
    }
    fn show_guide(&mut self, w: &App) {
        w.set_page("guide".into());
        w.set_hint("".into());
        // The first step reports the driver and device access by itself.
        if let Err(e) = self.check_setup(w) {
            w.set_hint(e.into());
        }
    }
    fn refresh(&self, w: &App) {
        let l = &self.book.profile().layout;
        let mut names = l.names();
        names[0] = if w.get_testing() {
            "Automatic"
        } else {
            "Base controls"
        }
        .into();
        w.set_sets(strings(&names));
        w.set_layer(self.layer as i32);
        w.set_player(self.slot as i32);
        w.set_chosen(self.source as i32);
        w.set_dirty(self.book.dirty());
        w.set_can_undo(self.book.can_undo());
        w.set_can_revert(self.book.can_revert());
        w.set_can_redo(self.book.can_redo());
        self.refresh_library(w);
        self.refresh_alerts(w);
        let switch = l.switch_for(self.source);
        w.set_switch_name(
            switch.map_or_else(SharedString::default, |id| names[id].as_str().into()),
        );
        w.set_reserved(if let Some(n)=switch && l.reserves_button(self.source) {
            format!("{} switches to {} immediately. Set a hold delay to keep a separate tap action.",NAMES[self.source],names[n]).into()
        }else{"".into()});
        let b = l.digital(self.layer, self.source);
        w.set_output(b.output.into());
        w.set_also(b.also.into());
        w.set_mode(MODES.iter().position(|m| *m == b.mode).unwrap_or(0) as i32);
        w.set_rate(if b.rate == 0 { 10 } else { b.rate.into() });
        w.set_delay(if b.delay_ms == 0 {
            250
        } else {
            b.delay_ms.into()
        });
        self.shortcut_hint(w);
        self.refresh_axis(w);
        self.map(w);
    }
    fn shortcut_hint(&self, w: &App) {
        let layer = if w.get_testing() {
            self.preview.layer
        } else {
            self.layer
        };
        let l = &self.book.profile().layout;
        let names = l.names();
        let n = if layer == 0 {
            w.get_example().max(1) as usize
        } else {
            layer
        };
        w.set_shortcut(if let Some(s) = l.switch(n) {
            switch_text(s, &names[n]).into()
        } else {
            "Base controls".into()
        });
    }
    fn record(&mut self) {
        self.book.remember(self.layer, self.source, false, "");
    }
    fn restart(&mut self, w: &App) {
        self.reset_preview(w, self.layer);
    }
    // Reset latches on reconnect, player change or an explicit reset, keeping
    // the set that was chosen for on-screen tests of this same profile.
    fn reset_preview(&mut self, w: &App, example: usize) {
        self.live.clear(w);
        self.preview = preview::Preview::new(self.book.profile());
        w.set_listening(false);
        self.preview.update_movement_ui(w);
        w.set_delay_reading("".into());
        w.set_meters("".into());
        w.set_example(example as i32);
        w.set_screen_test(false);
        w.set_simulating_switch(false);
        w.set_live_set("Base controls".into());
        Self::test_gyro(w, &self.book.profile().layout, 0);
        w.set_count("".into());
        w.set_result("—".into());
        w.set_input("—".into());
        self.refresh(w);
        if w.get_testing() && example > 0 && self.snapshot.ids[self.slot].is_none() {
            self.select_example(w, example);
        }
    }

    fn close_panel(&self, w: &App) {
        w.set_gyro_setup(false);
        w.set_creating(false);
        w.set_editing_switch(0);
        w.set_tuning(false);
        w.set_details(false);
        w.set_listening(false);
        w.set_pairing(false);
        w.set_capturing(false);
        w.set_advanced(false);
        w.set_page("".into());
    }
    fn switch_panel(&self, w: &App, edit: Option<usize>, here: bool) -> Result<(), String> {
        self.close_panel(w);
        let l = &self.book.profile().layout;
        let names = l.names();
        let mut name = "Custom".to_string();
        for i in 2..=34 {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                break;
            }
            name = format!("Custom {i}");
        }
        let switch = if let Some(n) = edit {
            let s = l.switch(n).ok_or("Choose a set first.")?;
            name = names[n].clone();
            w.set_editing_switch(n as i32);
            Some(s)
        } else {
            None
        };
        w.set_switch_targets(if here && edit.is_none() && names.len() > 1 {
            let mut options = names;
            options[0] = "Create a new set".into();
            strings(&options)
        } else {
            ModelRc::default()
        });
        w.set_previous_switch("".into());
        w.set_new_name(name.into());
        w.set_first(switch.map_or_else(
            || {
                if here && self.source < 32 {
                    self.source as i32
                } else {
                    -1
                }
            },
            |s| s.source as i32,
        ));
        w.set_second(switch.and_then(|s| s.second).map_or(-1, |n| n as i32));
        w.set_latch(switch.is_some_and(|s| s.toggle));
        w.set_hold(switch.map_or(0, |s| s.hold_ms as i32));
        w.set_creating(true);
        w.set_hint("Choose a shortcut, then Edit buttons to customize the set.".into());
        Ok(())
    }
    pub fn pick(&mut self, w: &App, id: usize) {
        if w.get_ask_resume() || self.opening {
            return;
        }
        if id >= NAMES.len() || w.get_playing() {
            return;
        }
        if w.get_testing() {
            self.prepare_click(w, 1 << id);
            self.preview.toggle_input(id);
            self.simulate(w);
            return;
        }
        if w.get_gyro_setup() {
            w.set_listening(false);
            w.set_capturing(false);
            self.change(w, "gyro-pad", id);
            return;
        }
        if w.get_creating() {
            if id >= 32 {
                w.set_hint("Pick a button, touch or trigger as the shortcut.".into());
                return;
            }
            if w.get_pairing() && w.get_first() >= 0 {
                w.set_second(id as i32);
            } else {
                w.set_first(id as i32);
            }
            return;
        }
        if matches!(id, 6 | 7 | 20..=23)
            && let Some(index) = padrelay::axis::source_axis(id)
        {
            self.open_axis(w, index);
        } else {
            self.digital_page(w, id);
        }
    }
    pub fn create(&mut self, w: &App, name: &str, toggle: bool, delay: u16) -> Result<(), String> {
        let source =
            usize::try_from(w.get_first()).map_err(|_| "Choose the first switch button.")?;
        let second = usize::try_from(w.get_second()).ok();
        let switch = Shortcut {
            source,
            second,
            toggle,
            hold_ms: delay,
        };
        let mut next = self.book.profile().layout.clone();
        let edit = w.get_editing_switch() as usize;
        let n = next.configure_set((edit != 0).then_some(edit), name, switch)?;
        self.record();
        self.book.profile_mut().layout = next;
        self.layer = n;
        self.close_panel(w);
        self.restart(w);
        w.set_hint(
            format!(
                "{}  ·  Choose a control to change in this set.",
                switch_text(switch, name.trim())
            )
            .into(),
        );
        Ok(())
    }
    pub fn change(&mut self, w: &App, key: &str, n: usize) {
        if w.get_ask_resume() || self.opening {
            return;
        }
        if let Err(e) = self.change_value(w, key, n) {
            self.refresh(w);
            w.set_hint(e.into());
        }
    }
    fn change_value(&mut self, w: &App, key: &str, n: usize) -> Result<(), String> {
        if w.get_page() == "practice" && key == "practice-edit" && (15..=18).contains(&n) {
            self.digital_page(w, n);
            return Ok(());
        }
        match key {
            "maximize" | "theme" | "reduce-motion" | "play-on-switch" | "protect-input"
            | "pad-pointer" => {
                return crate::display::change(w, &self.book.store, key, n);
            }
            "update-format" => {
                self.version.choose(w, n);
                return Ok(());
            }
            _ if key.starts_with("share-") => {
                self.change_sharing(w, key, n);
                return Ok(());
            }
            _ if key.starts_with("alert-") => return self.change_alerts(w, key, n),
            _ if key.starts_with("locator-") => return self.choose_locator(w, key, n),
            _ if key.starts_with("sound-") => return self.change_sound(w, key, n),
            "cal-tab" => {
                self.calibration_tab(w, n as i32);
                return Ok(());
            }
            "player" => {
                if self.slot != n.min(3) && w.get_page() == "sounds" {
                    self.stop_sound_preview(w);
                }
                if self.slot != n.min(3) && w.get_page() == "locator" {
                    self.cancel_locator()?;
                    self.finder.reset();
                }
                self.slot = n.min(3);
                if w.get_page() == "cal" {
                    self.calibration_tab(w, w.get_cal_tab());
                }
                self.physical = self.snapshot.frames[self.slot].map_or(0, |f| self.captured(&f, 0));
                self.return_buttons = 0;
                self.reset_preview(w, w.get_example() as usize);
                self.status(w);
                self.refresh_locator(w);
                self.refresh_sounds(w);
                return Ok(());
            }
            "manage-pick" | "manage-unlink" | "manage-relink" | "pin" | "profile" | "restore"
            | "game-row" | "game-store" | "game-file" => {
                return self.library_change(w, key, n);
            }
            "example" => {
                if w.get_testing() && n < self.book.profile().layout.layer_count() {
                    self.select_example(w, n);
                }
                return Ok(());
            }
            "switch-target" if w.get_creating() => {
                let l = &self.book.profile().layout;
                let original = l.switch(n);
                if n > 0 && original.is_none() {
                    return Err("Choose an existing set or create a new one.".into());
                }
                // Keep the proposed controls (including any chord the player
                // picked). Use the existing set’s timing and toggle behavior.
                w.set_editing_switch(n as i32);
                w.set_previous_switch(original.map(shortcut_buttons).unwrap_or_default().into());
                w.set_hold(original.map_or(0, |s| i32::from(s.hold_ms)));
                w.set_latch(original.is_some_and(|s| s.toggle));
                return Ok(());
            }
            "first" | "second" => {
                let selected = n.min(32) as i32 - 1;
                if key == "first" {
                    w.set_first(selected);
                } else {
                    w.set_second(selected);
                }
                return Ok(());
            }
            "set" => {
                if n < self.book.profile().layout.names().len() {
                    self.layer = n;
                    self.close_panel(w);
                    self.restart(w);
                    w.set_hint(if n > 0 {
                        w.get_shortcut()
                    } else {
                        "Editing Base controls.".into()
                    });
                }
                return Ok(());
            }
            _ => {}
        }
        if w.get_testing() || w.get_playing() || self.opening {
            return Ok(());
        }
        if key.starts_with("gyro-") {
            return self.change_gyro(w, key, n);
        }
        if key == "digital" {
            self.digital_page(w, n);
            return Ok(());
        }
        if key == "axis" {
            self.open_axis(w, n);
            return Ok(());
        }
        let mut b = self.book.profile().layout.digital(self.layer, self.source);
        let before = b;
        match key {
            "output" if n < OUTPUT.len() => {
                b.output = n as u8;
                if n == 0 || actions::is_padrelay(b.output) {
                    b = Binding {
                        output: n as u8,
                        ..Default::default()
                    };
                    w.set_advanced(false);
                } else if b.output == b.also {
                    b.also = 0;
                }
            }
            "also" if n < OUTPUT.len() && !actions::is_padrelay(n as u8) => {
                if n > 0 && n == b.output as usize {
                    return Err("Choose a different second action.".into());
                }
                b.also = n as u8;
            }
            "mode" if n < MODES.len() => {
                b.mode = MODES[n];
                b.rate = w.get_rate() as u8;
                b.delay_ms = w.get_delay() as u16;
            }
            "rate" => b.rate = n.clamp(1, 25) as u8,
            "delay" => b.delay_ms = n.clamp(50, 3000) as u16,
            _ => return Ok(()),
        }
        if b != before {
            self.book.remember(
                self.layer,
                self.source,
                false,
                if matches!(key, "rate" | "delay") {
                    key
                } else {
                    ""
                },
            );
            if self
                .book
                .profile_mut()
                .layout
                .assign_action(self.layer, self.source, b)
            {
                self.refresh(w);
                w.set_hint("Analog travel turned off to avoid double input. Use Analog to turn it back on.".into());
                return Ok(());
            }
        }
        self.refresh(w);
        let b = self.book.profile().layout.digital(self.layer, self.source);
        w.set_hint(
            format!(
                "{}   →   {}   ·   Try it in Test.",
                NAMES[self.source],
                binding_text(b)
            )
            .into(),
        );
        Ok(())
    }
    pub fn capture(&mut self, w: &App, text: &str) {
        if w.get_ask_resume() || self.opening {
            return;
        }
        w.set_capturing(false);
        let code = match text.chars().next().map(|c| c.to_ascii_uppercase() as u32) {
            Some(v @ (48..=57 | 65..=90 | 8 | 9 | 13 | 20 | 32)) => v as u8,
            Some(k @ 16..=19) => [160, 162, 164, 165][(k - 16) as usize],
            Some(21) => 161,
            Some(22) => 163,
            Some(127) => 46,
            Some(k @ 0xf700..=0xf703) => [38, 40, 37, 39][(k - 0xf700) as usize],
            Some(k @ 0xf704..=0xf71b) => (k - 0xf704 + 112) as u8,
            Some(0xf727) => 45,
            Some(0xf729) => 36,
            Some(0xf72b) => 35,
            Some(0xf72c) => 33,
            Some(0xf72d) => 34,
            Some(0xf72f) => 145,
            Some(0xf730) => 19,
            Some(ch) => match ";=,-./\u{60}[\\]'".chars().position(|v| v as u32 == ch) {
                Some(n) => [186, 187, 188, 189, 190, 191, 192, 219, 220, 221, 222][n],
                None => 0,
            },
            _ => 0,
        };
        if code != 0
            && let Some(n) = actions::VKS[..actions::KEYBOARD_END as usize]
                .iter()
                .position(|v| *v == code)
        {
            if w.get_gyro_setup() {
                self.change(w, "gyro-key", n - actions::KEYBOARD as usize);
            } else {
                self.change(w, "output", n);
            }
        } else {
            w.set_hint("That key couldn’t be captured. Choose a key from the list.".into());
        }
    }
    fn send(&mut self, request: Request) -> Result<(), String> {
        self.client
            .as_mut()
            .ok_or("Choose a source in Tools → Controller input to play.")?
            .send(request)
    }
    fn sync_choices(&mut self, w: &App) -> Result<(), String> {
        if w.get_playing() {
            self.send(Request::Switch(self.players.resolve()))?;
            self.book.current = self.players.resolve()[self.slot];
        }
        Ok(())
    }

    fn pause_for_editor(&mut self, target: AfterPause) -> Result<(), String> {
        self.send(Request::Pause)?;
        self.route.cancel_launch();
        self.editor_returning();
        self.after_pause = target;
        self.opening = true;
        Ok(())
    }

    fn save_controls(&mut self, w: &App, play: bool) -> Result<(), String> {
        if w.get_creating() {
            return Err("Finish editing the shortcut before saving.".into());
        }
        if play && !w.get_can_play() {
            return Err("Connect a controller to play.".into());
        }
        let warning = if self.book.dirty() {
            self.book.save()?
        } else {
            None
        };
        if let Some(e) = warning {
            w.set_hint(format!("Saved. Could not refresh backups. {e}").into());
        } else {
            w.set_hint("Changes saved.".into());
        }
        if play {
            self.start_play(w)?;
        }
        Ok(())
    }

    pub fn command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        let from = w.get_page();
        let result = self.dispatch(w, cmd);
        if cmd != "close" {
            self.trail.moved(&from, &w.get_page());
        }
        result
    }

    /// Return to the page this one was opened from. Page names double as
    /// commands, so its form is filled in again.
    fn back(&mut self, w: &App) -> Result<(), String> {
        let from = w.get_page();
        let page = self.trail.0.pop().unwrap_or_default();
        w.set_page("".into());
        match page.as_str() {
            "" => {
                if w.get_playing() && from == "players" {
                    // The tray switcher never paused the relay. Leave the new
                    // session choices in effect and give the player the screen.
                    w.window().set_minimized(true);
                }
                w.set_hint(map_hint(w).into());
            }
            "input-advanced" => self.show_advanced_input(w),
            "double-input" => self.show_game_launch(w),
            "release" => self.update_command(w, "update-review")?,
            // Opening Controller input asks a running game to pause.
            "input" if w.get_playing() => {}
            page => self.dispatch(w, page)?,
        }
        Ok(())
    }

    fn dispatch(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if self.opening {
            return Ok(());
        }
        if w.get_ask_resume() {
            return self.resume_choice(w, cmd);
        }
        if w.get_page() == "sounds" && !cmd.starts_with("sound-") {
            self.leave_sounds(w);
        }
        if w.get_page() == "locator" && !cmd.starts_with("locator-") {
            self.cancel_locator()?;
            self.refresh_locator(w);
            w.set_hint("Game input is paused while you edit.".into());
        }
        if cmd == "guide-help" && w.get_page() == "guide" {
            version::Community::Help.open(self.shell.offline);
            return Ok(());
        }
        if w.get_playing()
            && !cmd.starts_with("update-")
            && !matches!(
                cmd,
                "edit"
                    | "test"
                    | "guide"
                    | "tools"
                    | "input"
                    | "health"
                    | "fix-driver"
                    | "fix-legacy"
                    | "fix-signin-update"
                    | "fix-signin-start"
                    | "players"
                    | "quit"
                    | "settings"
                    | "startup"
                    | "close"
                    | "map"
                    | "automatic"
            )
        {
            return Ok(());
        }
        if w.get_page() == "guide" && cmd != "guide" && w.get_welcome() {
            // Failure to save this optional marker must never block editing.
            let _ = self.book.store.dismiss_welcome();
            w.set_welcome(false);
        }
        match cmd {
            "test" | "edit" | "input" if w.get_playing() => {
                self.request_editor(match cmd {
                    "test" => AfterPause::Test,
                    "input" => AfterPause::Input,
                    _ => AfterPause::Edit,
                });
                return Ok(());
            }
            "test" | "edit" => {
                self.close_panel(w);
                let example = if w.get_testing() && cmd == "test" {
                    w.get_example() as usize
                } else {
                    self.layer
                };
                w.set_testing(cmd == "test");
                self.reset_preview(w, example);
                w.set_hint(
                    if w.get_testing() {
                        "Testing only. Nothing goes to your game or desktop."
                    } else {
                        "Game input is paused while you edit."
                    }
                    .into(),
                );
            }
            "save" | "play" => self.save_controls(w, cmd == "play")?,
            "map" | "cancel-set" => {
                self.close_panel(w);
                w.set_hint(map_hint(w).into());
            }
            "new" | "new-here" => self.switch_panel(w, None, cmd == "new-here")?,
            "switch" | "shortcut" => {
                let n = if cmd == "shortcut" {
                    Some(self.layer)
                } else {
                    self.book.profile().layout.switch_for(self.source)
                };
                self.switch_panel(w, n, false)?;
            }
            "example" => self.example(w),
            "tuning" => {
                if w.get_tuning() && w.get_axis_index() == 6 {
                    self.close_panel(w);
                } else {
                    self.open_axis(w, 6);
                }
            }
            "reset-axis" => self.reset_axis(w),
            "reset" => {
                self.record();
                self.book
                    .profile_mut()
                    .layout
                    .reset_digital(self.layer, self.source);
                self.digital_page(w, self.source);
            }
            "remove" => {
                let n = w.get_editing_switch() as usize;
                if n > 0
                    && confirm(
                        "Remove button set?",
                        "Remove this shortcut and its button changes from the draft? You can choose Undo to get them back.",
                    )
                {
                    self.record();
                    self.book.profile_mut().layout.remove_layer(n);
                    self.layer = 0;
                    self.close_panel(w);
                    self.restart(w);
                    w.set_hint("Set removed. Choose Undo to restore it.".into());
                }
            }
            "undo" | "redo" => self.travel(w, cmd == "redo"),
            "practice" if !w.get_creating() && !w.get_playing() => {
                if w.get_testing() {
                    self.command(w, "edit")?;
                }
                w.set_capturing(false);
                w.set_listening(false);
                w.set_page("practice".into());
                w.set_hint("Practice only. Your own controls stay unchanged.".into());
                practice(w, 16, 0, false);
            }
            "find" => self.find_controls(w),
            "undo-all" if !w.get_creating() => {
                if self.book.revert(&mut self.players, self.layer, self.source) {
                    self.layer = 0;
                    self.close_panel(w);
                    self.restart(w);
                    w.set_hint(
                        "All profiles reset to the last save. Choose Undo to bring back the draft."
                            .into(),
                    );
                }
            }
            "close" => self.back(w)?,
            _ if cmd == "sharing" || cmd.starts_with("share-") => {
                return self.share_command(w, cmd);
            }
            "guide" => {
                w.set_capturing(false);
                w.set_listening(false);
                self.show_guide(w);
            }
            "tools" | "players" | "connect" => {
                w.set_hint(
                    match (cmd, w.get_playing()) {
                        ("players", true) => "Changes apply now and reset when you quit.",
                        ("players", false) => "These choices last until you quit.",
                        (_, true) => "Some tools open after you pause.",
                        _ => "",
                    }
                    .into(),
                );
                w.set_capturing(false);
                w.set_listening(false);
                w.set_page(cmd.into());
            }
            "input" => self.show_input(w),
            "double-input" if w.get_page() == "input" => self.show_game_launch(w),
            "choose-launch" | "launch-game" if w.get_page() == "double-input" => {
                self.game_command(w, cmd)?;
            }
            "input-advanced" if w.get_page() == "input" => self.show_advanced_input(w),
            "steam-tutorial" if w.get_page() == "input-advanced" => {
                w.set_tutorial_running(true);
                w.set_page("steam-tutorial".into());
            }
            "input-direct" | "input-steam" | "input-release" => self.input_command(w, cmd)?,
            "input-library" if !self.shell.offline && w.get_page() == "input-advanced" => {
                version::steam_library()?;
                w.set_hint("In Steam, choose Games → Add a Non-Steam Game.".into());
            }
            "health" => self.setup(w)?,
            "fix-driver" => self.fix_command(w, padrelay::health::Fix::Driver)?,
            "fix-legacy" => self.fix_command(w, padrelay::health::Fix::Legacy)?,
            "fix-signin-update" => self.fix_command(w, padrelay::health::Fix::SigninUpdate)?,
            "fix-signin-start" => self.fix_command(w, padrelay::health::Fix::SigninStart)?,
            "startup" => self.shell.toggle_startup(w)?,
            "quit" => self.quit(w)?,
            _ if cmd == "settings" || cmd.starts_with("update-") => self.update_command(w, cmd)?,
            _ if cmd == "alerts" || cmd.starts_with("alert-") => self.alert_command(w, cmd)?,
            _ if cmd == "locator" || cmd.starts_with("locator-") => self.locator_command(w, cmd)?,
            _ if cmd == "sounds" || cmd.starts_with("sound-") => return self.sound_command(w, cmd),
            _ if cmd == "cal" || cmd.starts_with("cal-") || cmd.starts_with("gyro-speed-") => {
                self.cal_command(w, cmd)?
            }
            _ => self.library_command(w, cmd)?,
        }
        self.refresh(w);
        Ok(())
    }
    fn handle(&mut self, w: &App, event: Notice) {
        match event {
            Notice::OpenEditor(shortcut) => self.open_from_controller(w, shortcut),
            Notice::OpenBigPicture => {
                let now = Instant::now();
                if !self.shell.offline
                    && self.last_big_picture.is_none_or(|t| {
                        now.saturating_duration_since(t) >= std::time::Duration::from_millis(1500)
                    })
                {
                    self.last_big_picture = Some(now);
                    if !padrelay::desktop::open_steam_big_picture() {
                        self.notify(
                            "Steam Big Picture",
                            "Open Steam to use Big Picture Mode",
                            0,
                            3000,
                            false,
                        );
                    }
                }
            }
            Notice::Protection(status) => self.route.protection(w, status),
            Notice::Pointing(awake) => self.pointing(awake),
            Notice::FirstUse(ticket, status) => self.first_use(w, ticket, status),
            Notice::SoundPreview(ticket, status) => self.sound_status(w, ticket, status),
            Notice::Speaker(event) => self.connection_sound(w, event),
            Notice::Finder(ticket, status) => self.finder_status(w, ticket, status),
            Notice::Started => {
                self.opening = false;
                self.book.play_started();
                self.return_buttons = 0;
                self.layer = 0;
                self.book.current = self.players.resolve()[self.slot];
                w.set_playing(true);
                w.set_testing(false);
                if self.background.parked() {
                    self.leave_editor(w);
                    if self.background.auto_started() {
                        self.game_window = Default::default();
                    } else {
                        self.game_window.resume();
                    }
                    w.set_hint(
                        "Playing with saved controls. Your editor is ready to resume.".into(),
                    );
                    return;
                }
                self.restart(w);
                w.set_hint("Pause to edit. Tools lets you switch profiles while you play.".into());
                if w.window().is_visible() {
                    self.leave_editor(w);
                }
                if self.route.launching() {
                    self.game_window = Default::default();
                } else {
                    self.game_window.resume();
                }
            }
            Notice::Editing {
                player,
                profile,
                layers,
                state,
            } => {
                self.route.cancel_launch();
                self.pointer = Default::default();
                let returning = self.opening && w.get_playing();
                self.opening = false;
                self.players.matcher = None;
                let target = std::mem::take(&mut self.after_pause);
                let shortcut = match target {
                    AfterPause::Controller(request) => Some(request),
                    _ => None,
                };
                // Focus can leave again while the relay is releasing held
                // outputs. Never leave an unseen editor blocking play.
                if returning && !focus::ready(w) {
                    self.game_window = Default::default();
                    match self.play_saved_revision(w) {
                        Ok(()) => return,
                        Err(error) => self.input_issue(w, error),
                    }
                }
                let player = shortcut.map(|s| s.player).or(player);
                let slot = player.unwrap_or(self.slot).min(3);
                let id = if player.is_some() {
                    shortcut.map_or(profile, |s| s.profile)
                } else {
                    self.players.resolve()[slot]
                };
                if self.book.library.profile(id).is_some() {
                    self.book.current = id;
                }
                self.slot = slot;
                // Use the binding that actually opened the editor even if
                // its draft maps that button to something else.
                self.return_buttons = if state.ids[slot] == self.snapshot.ids[slot]
                    && shortcut.is_none_or(|s| Some(s.id) == state.ids[slot])
                {
                    self.book
                        .profile()
                        .layout
                        .return_buttons(shortcut.map_or(layers[slot], |s| s.layer))
                } else {
                    0
                };
                if shortcut.is_none() {
                    self.game_window = Default::default();
                }
                w.set_playing(false);
                w.set_testing(matches!(target, AfterPause::Test));
                if !self.restore_view(
                    w,
                    matches!(target, AfterPause::Edit | AfterPause::Controller(_)),
                ) {
                    self.layer = self
                        .book
                        .unpark(&mut self.players, player.map(|_| id))
                        .unwrap_or(0);
                    self.close_panel(w);
                    self.restart(w);
                }
                self.physical = state.frames[slot].map_or(0, |f| self.captured(&f, 0));
                // Reactivating on a late Pause reply can steal focus back
                // from a game the user just switched to.
                if !returning && !self.background.away(w) {
                    focus::show(w);
                }
                if matches!(target, AfterPause::Input) {
                    self.show_input(w);
                    self.refresh(w);
                    return;
                }
                w.set_hint(
                    if player.is_some() && self.return_buttons != 0 {
                        "Press the same button again to return to play."
                    } else if state.ids.iter().any(Option::is_some) {
                        "Game input is paused while you edit."
                    } else {
                        "No controller connected. You can still edit and test your layout."
                    }
                    .into(),
                );
            }
            Notice::Warning(error) => {
                if let Some(tray) = &mut self.shell.tray {
                    tray.notify("Check controller output", &error);
                }
                w.set_hint(error.into());
            }
            Notice::Error(error) => {
                self.route.cancel_launch();
                self.message = Some(error.clone());
                self.after_pause = AfterPause::Edit;
                self.opening = false;
                self.players.matcher = None;
                self.return_buttons = 0;
                self.recover_draft(w);
                w.set_playing(false);
                self.input_issue(w, error);
            }
            Notice::Set {
                player,
                profile,
                previous,
                layer,
            } => self.on_switch(w, player, profile, previous, layer, false),
            Notice::Output(ticket, report) => {
                self.route.game_output(ticket, &report);
                self.tools.report(ticket, *report);
            }
            Notice::Signal { slot, id, reading } => self.display_signal(slot, id, reading),
            Notice::Timing { slot, id, stats } => self.display_stats(w, slot, id, *stats),
            Notice::Input(_, _) => {}
        }
    }
    fn status(&self, w: &App) {
        self.input_status(w);
        let describe = |i: usize| match self.snapshot.frames[i] {
            Some(f) if f.battery >= 0 => format!(
                "{}  ·  {}%",
                self.snapshot.devices[i].connection(),
                f.battery
            ),
            Some(_) => self.snapshot.devices[i].connection().into(),
            None => "Offline".into(),
        };
        let connected = self.snapshot.ids.iter().any(Option::is_some);
        let device = self.snapshot.devices[self.slot];
        let frame = self.snapshot.frames[self.slot];
        let link = crate::ui::LinkInfo {
            connection: frame.map_or("", |_| device.connection()).into(),
            dbm: self.signal().dbm.unwrap_or(0),
            battery: frame.map_or(-1, |f| f.battery),
            charging: device.power == 3,
            full: device.power == 4,
        };
        if w.get_link_info() != link {
            w.set_link_info(link);
        }
        w.set_pad_status(strings((0..4).map(describe)));
        w.set_can_play(connected && cfg!(any(windows, target_os = "linux")));
    }

    pub fn cadence(&self, w: &App) -> u64 {
        if self.opening
            || self.shell.activating()
            || w.get_cal_running()
            || (w.get_testing() && (self.snapshot.ids[self.slot].is_some() || self.preview.busy()))
        {
            8
        } else if w.get_playing() {
            60
        } else if self.snapshot.ids.iter().any(Option::is_some) {
            16
        } else {
            100
        }
    }

    fn captured(&self, frame: &padrelay::input::Frame, previous: u64) -> u64 {
        let cal = self.calibration().apply(frame);
        padrelay::runtime::capture_buttons(&self.book.profile().layout, self.layer, &cal, previous)
    }
    pub fn tick(&mut self, w: &App) {
        dialog::follow(w);
        let tick = self.version.tick(w, self.can_open_update(w));
        if let Some(ready) = tick.update {
            self.launch_update(w, ready);
        }
        if tick.recheck_setup {
            self.recheck_after_signin(w);
        }
        self.repair_tick(w);
        self.sharing.tick(w);
        self.input_tick(w);
        self.shell_tick(w);
        self.background_tick(w);
        self.pointer_tick(w);
        // Let the viewer follow a step in Steam without missing the next one.
        if w.get_page() == "steam-tutorial"
            && w.get_tutorial_running()
            && (w.window().is_minimized() || focus::editor_focus(w) == Some(false))
        {
            w.set_tutorial_running(false);
        }
        if self.alerts.playback_failed() {
            self.pc_preview_failed(w);
            w.set_hint("Couldn’t play the chime. Check your audio output and try again.".into());
        }
        if self.picker.receive() {
            w.set_scanning(false);
            if w.get_page() == "games" {
                self.filter_games(w, &w.get_query(), true);
            }
        }
        if w.get_playing()
            && let Some(next) = self.players.matcher.as_ref().and_then(Matching::latest)
        {
            self.players.automatic = next;
            if let Err(e) = self.sync_choices(w) {
                w.set_hint(e.into());
            }
            self.refresh_library(w);
        }
        let inbox = self.client.as_ref().map(Client::read).unwrap_or_default();
        let mut previous = self.snapshot;
        if let Some(s) = inbox.latest {
            self.snapshot = s;
        }
        let has_event = inbox
            .events
            .iter()
            .any(|n| !matches!(n, Notice::Timing { .. }));
        for event in inbox.events {
            // Entering Edit seeds the held controls and return shortcut from
            // this exact report. A connection earlier in the same batch is
            // already accounted for. Only a later replacement may disarm it.
            if let Notice::Editing { state, .. } = &event {
                previous = **state;
            }
            self.handle(w, event);
        }
        if inbox.stopped {
            self.route.cancel_launch();
            w.set_ask_resume(false);
            self.recover_draft(w);
            self.retire_input();
            self.snapshot = Snapshot::default();
            self.opening = false;
            self.players.matcher = None;
            w.set_playing(false);
            let message = self.message.clone().unwrap_or_else(|| {
                "Controller service closed. Choose a source in Tools → Controller input to retry.".into()
            });
            self.input_issue(w, message);
        }
        if self.route.launching() && w.get_playing() {
            self.launch_tick(w);
        }
        let changed_ids = previous.ids != self.snapshot.ids;
        if changed_ids && self.client.is_some() {
            self.connection_notice(w, &previous);
        }
        if changed_ids
            && self.client.is_some()
            && !w.get_playing()
            && matches!(w.get_page().as_str(), "input" | "input-advanced")
        {
            let connected = self.snapshot.ids.iter().any(Option::is_some);
            let text = match (self.route.steam(), connected) {
                (true, true) => "Steam Input connected. Try Test before playing.",
                (true, false) => "Waiting for a Steam Controller mapped by Steam Input.",
                (false, true) => "PadRelay input connected. Try Test before playing.",
                (false, false) => "PadRelay input selected. Connect your Steam Controller.",
            };
            w.set_hint(text.into());
        }
        if changed_ids
            || previous.devices != self.snapshot.devices
            || has_event
            || inbox.stopped
            || (0..4).any(|n| {
                previous.frames[n].map(|f| f.battery) != self.snapshot.frames[n].map(|f| f.battery)
            })
        {
            if previous.ids[self.slot] != self.snapshot.ids[self.slot] {
                self.physical = self.snapshot.frames[self.slot].map_or(0, |f| self.captured(&f, 0));
                self.return_buttons = 0;
                if w.get_testing() {
                    self.reset_preview(w, w.get_example() as usize);
                } else {
                    self.live.clear(w);
                    self.map(w);
                }
            }
            self.status(w);
            self.refresh_alerts(w);
        }
        if inbox.latest.is_some() || has_event || inbox.stopped {
            self.check_batteries(w);
        }
        self.diagnostic_tick(w);
        self.sounds_tick(
            w,
            previous.ids[self.slot] != self.snapshot.ids[self.slot] || inbox.stopped,
        );
        self.locator_tick(
            w,
            previous.ids[self.slot] != self.snapshot.ids[self.slot] || inbox.stopped,
        );
        if w.get_page() == "locator" || w.get_page() == "sounds" {
            // Keep a button held during the search from firing as a new
            // press on return. The relay removes the acknowledgement itself.
            if inbox.latest.is_some() {
                self.physical =
                    self.snapshot.frames[self.slot].map_or(0, |f| self.captured(&f, self.physical));
            }
            return;
        }
        if w.get_playing() || self.opening || w.get_page() == "cal" {
            return;
        }
        let mut down = 0;
        let mut combo = 0;
        let mut held = self.physical;
        for edge in inbox.edges {
            if edge.slot != self.slot || Some(edge.id) != self.snapshot.ids[self.slot] {
                continue;
            }
            let seen = self.pointer.without_own(self.slot, edge.frame);
            let now = self.captured(&seen, held);
            let pressed = now & !held;
            down |= pressed;
            held = now;
            if pressed != 0
                && let Some(pair) = capture_pair(held, pressed)
            {
                combo = pair;
            }
            if w.get_testing() {
                self.preview_frame(w, &edge.frame, Some(edge.time_ms));
            }
        }
        let frame = self.snapshot.frames[self.slot].unwrap_or_default();
        let frame = self.pointer.without_own(self.slot, frame);
        let now = self.captured(&frame, held);
        down |= now & !held;
        if let Some(pair) = capture_pair(now, now & !held) {
            combo = pair;
        }
        self.physical = now;
        if w.get_testing() {
            self.simulate(w);
            return;
        }
        if !w.get_page().is_empty() || w.get_capturing() {
            return;
        }
        if self.snapshot.ids[self.slot].is_some() {
            let corrected = self.calibration().apply(&frame);
            self.show_pad(w, &corrected, down);
        }
        if down == 0 || w.get_ask_resume() {
            return;
        }
        if w.get_gyro_setup() {
            if w.get_listening() && focus::active(w) {
                // Ignore incidental grip touches when a click arrives with them.
                let clicks = down & ((1 << 26) - 1);
                let mut selected = if clicks != 0 { clicks } else { down };
                w.set_listening(false);
                while selected != 0 {
                    self.change(w, "gyro-pad", selected.trailing_zeros() as usize);
                    selected &= selected - 1;
                }
            }
            return;
        }
        if (w.get_listening() || w.get_creating()) && focus::active(w) {
            if w.get_creating() && combo != 0 {
                let bits = combo;
                w.set_first(bits.trailing_zeros() as i32);
                w.set_second(63 - bits.leading_zeros() as i32);
            } else {
                self.pick(w, down.trailing_zeros() as usize);
                w.global::<Nav>().invoke_enter();
            }
        } else if self.return_buttons & down != 0
            && focus::active(w)
            && let Err(e) = self.request_resume(w)
        {
            w.set_hint(e.into());
        }
    }
}

/// A resting finger on a grip or stick should not turn a single click into a chord.
/// Touch-only shortcuts are still available through the two explicit pickers.
fn capture_pair(held: u64, pressed: u64) -> Option<u64> {
    let clicks = held & ((1 << 26) - 1);
    (clicks.count_ones() == 2 && clicks & pressed != 0).then_some(clicks)
}

#[cfg(test)]
mod trail_tests {
    use super::*;

    #[test]
    fn back_retraces_the_way_to_a_page() {
        let mut trail = Trail::default();
        let mut open = |from: &str, to: &str| {
            trail.moved(from, to);
            trail.0.iter().map(|p| p.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(open("", "tools"), Vec::<String>::new());
        assert_eq!(open("tools", "input"), ["tools"]);
        assert_eq!(open("input", "input-advanced"), ["tools", "input"]);
        // The page is already on the way here, so Back must not loop.
        assert_eq!(open("input-advanced", "input"), ["tools"]);
        assert_eq!(open("input", "health"), ["tools", "input"]);
        // A place on the rail starts over, even with a stale way behind it.
        assert_eq!(open("", "connect"), [""]);
        assert_eq!(open("connect", "health"), ["", "connect"]);
        assert_eq!(open("health", "settings"), Vec::<String>::new());
        assert_eq!(open("settings", "release"), ["settings"]);
        assert_eq!(open("release", "release"), ["settings"]);
    }
}
