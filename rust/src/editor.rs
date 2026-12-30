mod alerts;
#[cfg(windows)]
mod couch;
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
mod photo;
pub(crate) use navigate::{bind as bind_arrows, keep as keep_focus};
pub(crate) use photo::{bind_highlights, locate_live as locate};
mod picker;
mod pointer;
mod presence;
mod preview;
mod repair;
mod sharing;
mod shell;
mod sounds;
mod tuning;
mod version;
pub mod workspace;
use crate::ui::{App, Nav, Pad, Point};
#[cfg(test)]
use padrelay::engine::Mode;
use padrelay::games::{Matching, Players};
use padrelay::labels::{MODE_NAMES, MODES, NAMES, plain, shortcut_buttons, switch_text};
use padrelay::relay::client::Client;
use padrelay::{
    actions::{self, EDITOR, Outputs},
    engine::Binding,
    layout::{Layout, Shortcut},
    profiles::Backup,
    relay::{Notice, Request, Snapshot},
    runtime::Mapper,
};
use picker::Picker;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};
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
/// The pages behind the open one. Back retraces the way here, and the three
/// tabs start over.
#[derive(Default)]
struct Trail(Vec<SharedString>);

impl Trail {
    fn place(page: &str) -> bool {
        matches!(page, "" | "manage" | "settings")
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
    #[cfg(windows)]
    couch: couch::Couch,
    presence: presence::Presence,
    pointer: pointer::Pointer,
    version: version::Version,
    repair: repair::Repair,
    picker: Picker,
    sharing: sharing::Sharing,
    backups: Vec<Backup>,
    /// The controller that opened PadRelay, and its buttons that go back.
    way_back: Option<(usize, u32, u64)>,
    game_window: focus::GameWindow,
    opening: bool,
    last_big_picture: Option<Instant>,
    message: Option<String>,
    /// Windows needs a moment to list the controllers of a new connection.
    settling: Option<Instant>,
}

/// The first button set. Another one can take over with a button.
const MAIN_SET: &str = "Main";
/// How long an empty list of controllers says nothing yet.
const SETTLING: Duration = Duration::from_millis(1500);

fn is_overlay(binding: Binding) -> bool {
    matches!(
        (binding.output, binding.also),
        actions::STEAM_OVERLAY | actions::GAME_BAR
    )
}

fn button_family(source: usize, binding: Binding) -> i32 {
    if (source == 10 && matches!(binding.output, 0 | 11)) || is_overlay(binding) {
        3
    } else {
        family(binding.output)
    }
}

fn family(id: u8) -> i32 {
    if actions::is_mouse(id) {
        2
    } else if actions::is_padrelay(id) || matches!(id, 141..=147) {
        3
    } else if actions::is_keyboard(id) {
        1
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
        here: bool,
    ) -> Self {
        live::Live::initialize(w);
        w.set_gyro_pad_choices(strings(
            std::iter::once("Choose a button".to_owned())
                .chain((0..NAMES.len()).map(padrelay::axis::activation::label)),
        ));
        w.set_gyro_desktop_note(padrelay::runtime::GyroKeys::guidance().into());
        w.set_outputs(strings((0..actions::IDS.len()).map(|n| plain(n as u8))));
        w.set_key_list(strings(
            std::iter::once("Choose a key")
                .chain((actions::KEYBOARD..actions::KEYBOARD_END).map(plain)),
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
            #[cfg(windows)]
            couch: couch::Couch::new(!here && !after_update && !offline),
            presence: presence::Presence::new(here),
            pointer: Default::default(),
            repair: Default::default(),
            picker: Picker::default(),
            sharing: sharing::Sharing::default(),
            backups: vec![],
            way_back: None,
            game_window: Default::default(),
            opening: false,
            last_big_picture: None,
            message,
            settling: Some(Instant::now() + SETTLING),
        };
        state.refresh(w);
        state.sync_sound_cues(w);
        state.status(w);
        w.set_unsaved(state.book.trouble.clone().unwrap_or_default().into());
        if let Some(note) = state.version.outcome_note() {
            w.set_hint(note.into());
        }
        // Setup just added the driver or removed Legacy: show the result.
        // Otherwise look for the driver quietly, since nothing works without it.
        let checked = if state.version.outcome_check() {
            state.setup(w)
        } else if offline {
            Ok(())
        } else {
            state.check_setup(w)
        };
        if let Err(e) = checked {
            w.set_hint(e.into());
        }
        state
    }

    fn refresh(&self, w: &App) {
        let l = &self.book.profile().layout;
        let names = self.set_names();
        w.set_sets(map::keep_rows(
            w.get_sets(),
            names.iter().map(|n| n.as_str().into()).collect(),
        ));
        w.set_layer(self.layer as i32);
        w.set_player(self.slot as i32);
        w.set_chosen(self.source as i32);
        w.set_can_undo(self.book.can_undo());
        w.set_can_redo(self.book.can_redo());
        self.refresh_library(w);
        self.refresh_alerts(w);
        let switch = l.switch_for(self.source);
        w.set_switch_name(
            switch.map_or_else(SharedString::default, |id| names[id].as_str().into()),
        );
        w.set_reserved(if let Some(n)=switch && l.reserves_button(self.source) {
            format!("{} turns on {} right away. To give it something else to do too, make {} wait for a short hold.",NAMES[self.source],names[n],names[n]).into()
        }else{"".into()});
        let b = l.digital(self.layer, self.source);
        w.set_button_app(
            l.app(self.layer, self.source)
                .map(|app| app.label())
                .unwrap_or_default()
                .into(),
        );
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
        if !w.get_find_text().is_empty() {
            self.filter_controls(w, &w.get_find_text());
        }
    }
    fn shortcut_hint(&self, w: &App) {
        let layer = if w.get_testing() {
            self.preview.layer
        } else {
            self.layer
        };
        let l = &self.book.profile().layout;
        let names = self.set_names();
        let n = if layer == 0 {
            w.get_example().max(1) as usize
        } else {
            layer
        };
        w.set_shortcut(if let Some(s) = l.switch(n) {
            switch_text(s, &names[n]).into()
        } else {
            MAIN_SET.into()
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
        w.set_simulating_switch(false);
        Self::test_gyro(w, &self.book.profile().layout, 0);
        w.set_count("".into());
        w.set_log(ModelRc::default());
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
        w.set_sub(0);
        w.set_fine(false);
        w.set_page("".into());
    }
    fn switch_panel(&self, w: &App, edit: Option<usize>, here: bool) -> Result<(), String> {
        self.close_panel(w);
        let l = &self.book.profile().layout;
        let names = l.names();
        let mut name = "Second set".to_string();
        for i in 3..=35 {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                break;
            }
            name = format!("Set {i}");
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
            options[0] = "A new set".into();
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
        w.set_hint("".into());
        Ok(())
    }
    pub fn pick(&mut self, w: &App, id: usize) {
        if id >= NAMES.len() {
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
                w.set_hint("Pick a button, a touch or a trigger.".into());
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
        let source = usize::try_from(w.get_first())
            .map_err(|_| "Choose the button that turns the set on.")?;
        if name.trim().eq_ignore_ascii_case(MAIN_SET) {
            return Err("Main is the first set. Choose another name.".into());
        }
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
        w.set_done(switch_text(switch, name.trim()).into());
        Ok(())
    }
    pub fn change(&mut self, w: &App, key: &str, n: usize) {
        if let Err(e) = self.change_value(w, key, n) {
            self.refresh(w);
            w.set_hint(e.into());
        }
    }
    fn change_value(&mut self, w: &App, key: &str, n: usize) -> Result<(), String> {
        match key {
            "maximize" | "theme" | "reduce-motion" | "protect-input" | "pad-pointer" => {
                return crate::display::change(w, &self.book.store, key, n);
            }
            "xbox-only" => {
                if n >= 4 || self.shell.offline || !self.route.on() {
                    return Ok(());
                }
                self.presence.xbox_only[n] = !self.presence.xbox_only[n];
                self.status(w);
                if self.presence.playing {
                    self.play(w)?;
                }
                if self.presence.xbox_only[n] && self.presence.blind[n] {
                    self.send(Request::RetryOutput(Some(n)))?;
                    self.presence.retry_output();
                }
                w.set_hint("".into());
                w.set_done(
                    if self.presence.xbox_only[n] {
                        "Switch back to your game. Your layout is saved."
                    } else {
                        "Your layout is back. Switch back to your game."
                    }
                    .into(),
                );
                return Ok(());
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
                self.reset_preview(w, w.get_example() as usize);
                self.status(w);
                self.refresh_locator(w);
                self.refresh_sounds(w);
                return Ok(());
            }
            "manage-unlink" | "manage-relink" | "manage-open" | "manage-edit" | "manage-ready"
            | "manage-share" | "manage-remove" | "pin" | "profile" | "restore" | "ready"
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
                    w.set_hint(if n > 0 { w.get_shortcut() } else { "".into() });
                }
                return Ok(());
            }
            _ => {}
        }
        if w.get_testing() {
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
        match key {
            "output" if n < actions::IDS.len() && n != actions::OPEN_APP as usize => {
                if n == 0 || actions::is_padrelay(n as u8) || is_overlay(b) {
                    b = Binding {
                        output: n as u8,
                        ..Default::default()
                    };
                    w.set_sub(0);
                } else {
                    b.output = n as u8;
                    if b.output == b.also {
                        b.also = 0;
                    }
                }
            }
            "also" if n < actions::IDS.len() && !actions::is_padrelay(n as u8) => {
                if n > 0 && n == b.output as usize {
                    return Err("It already does that. Choose something else.".into());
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
        self.assign(
            w,
            b,
            if matches!(key, "rate" | "delay") {
                key
            } else {
                ""
            },
        );
        Ok(())
    }

    /// Give the open button something else to do, as one step to undo.
    fn assign(&mut self, w: &App, b: Binding, merge: &str) {
        let (layer, source) = (self.layer, self.source);
        if b == self.book.profile().layout.digital(layer, source) {
            self.refresh(w);
            return;
        }
        self.book.remember(layer, source, false, merge);
        let mixed = self
            .book
            .profile_mut()
            .layout
            .assign_action(layer, source, b);
        self.refresh(w);
        w.set_done(map::now(&self.book.profile().layout, layer, source).into());
        if mixed {
            w.set_hint("Pulling the trigger does only this now, so games don’t get both. Choose Analog to turn the usual pull back on.".into());
        }
    }

    /// The key pressed on the keyboard, with a Ctrl, Shift or Alt held before it.
    pub fn capture(&mut self, w: &App, text: &str, first: &str) {
        w.set_capturing(false);
        let (Some(key), held) = (Self::key(text), Self::key(first).unwrap_or(0)) else {
            w.set_hint("PadRelay can’t use that key. Choose one from the list.".into());
            return;
        };
        if w.get_gyro_setup() {
            self.change(w, "gyro-key", (key - actions::KEYBOARD) as usize);
        } else if w.get_sub() == 2 {
            self.change(w, "also", key as usize);
        } else if held != 0 && held != key {
            let now = self.book.profile().layout.digital(self.layer, self.source);
            self.assign(
                w,
                Binding {
                    output: key,
                    also: held,
                    ..now
                },
                "",
            );
        } else {
            self.change(w, "output", key as usize);
        }
    }

    fn key(text: &str) -> Option<u8> {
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
        actions::VKS[..actions::KEYBOARD_END as usize]
            .iter()
            .position(|&v| code != 0 && v == code)
            .map(|n| n as u8)
    }
    fn send(&mut self, request: Request) -> Result<(), String> {
        self.client
            .as_mut()
            .ok_or("PadRelay is getting the controller ready. Try again in a moment.")?
            .send(request)
    }
    fn sync_choices(&mut self) -> Result<(), String> {
        if self.presence.playing {
            self.send(Request::Switch(self.choices()))?;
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
        let page = self.trail.0.pop().unwrap_or_default();
        w.set_page("".into());
        w.set_hint("".into());
        match page.as_str() {
            "" => {}
            "input-advanced" => self.show_advanced_input(w),
            "double-input" => self.show_game_launch(w),
            "release" => self.update_command(w, "update-review")?,
            page => self.dispatch(w, page)?,
        }
        Ok(())
    }

    fn dispatch(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if w.get_page() == "sounds" && !cmd.starts_with("sound-") {
            self.leave_sounds(w);
        }
        if w.get_page() == "locator" && !cmd.starts_with("locator-") {
            self.cancel_locator()?;
            self.refresh_locator(w);
        }
        match cmd {
            "test" | "edit" => {
                self.close_panel(w);
                let example = if w.get_testing() && cmd == "test" {
                    w.get_example() as usize
                } else {
                    self.layer
                };
                w.set_testing(cmd == "test");
                self.reset_preview(w, example);
                w.set_hint("".into());
            }
            "map" | "cancel-set" => {
                self.close_panel(w);
                w.set_hint("".into());
            }
            "power" => self.power(w)?,
            // Something was wrong. Try again now instead of a little later.
            "retry" => {
                self.save_now(w);
                if self.client.is_some() {
                    self.send(Request::RetryOutput(None))?;
                }
                self.presence.retry_output();
                w.set_hint("".into());
                w.set_trouble("".into());
                self.settling = Some(Instant::now() + SETTLING);
                self.check_setup(w)?;
                self.status(w);
            }
            // The next press on the controller opens that button.
            "listen" => {
                self.close_panel(w);
                w.set_hint("".into());
                self.pointer.listen(w);
            }
            "steam-overlay" | "game-bar" | "xbox-guide" => {
                let (output, also) = match cmd {
                    "steam-overlay" => actions::STEAM_OVERLAY,
                    "game-bar" => actions::GAME_BAR,
                    _ => (11, 0),
                };
                self.assign(
                    w,
                    Binding {
                        output,
                        also,
                        ..Default::default()
                    },
                    "",
                );
            }
            #[cfg(windows)]
            "button-app" if w.get_details() && !w.get_testing() && w.get_sub() == 0 => {
                let Some((choice, detail)) = padrelay::tray::couch::pick(dialog::owner_hwnd())?
                else {
                    return Ok(());
                };
                let label = choice.label();
                if !dialog::confirm(
                    "Assign app to button",
                    &format!(
                        "Press {} to open {label} while playing with {}?\n\n{detail}\n\nOnly approve an app and launch options you trust. This button won’t change sign-in startup.",
                        NAMES[self.source],
                        self.book.library.title(self.book.current)
                    ),
                ) {
                    return Ok(());
                }
                self.record();
                self.book
                    .profile_mut()
                    .layout
                    .assign_app(self.layer, self.source, choice.target);
                w.set_done(format!("{} opens {label}", NAMES[self.source]).into());
            }
            "button" => {
                let b = self.book.profile().layout.digital(self.layer, self.source);
                w.set_sub(0);
                w.set_family(button_family(self.source, b));
            }
            "second" => {
                let b = self.book.profile().layout.digital(self.layer, self.source);
                w.set_sub(2);
                w.set_family(family(b.also));
            }
            "find" => self.find_controls(w),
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
                w.set_done(map::now(&self.book.profile().layout, self.layer, self.source).into());
            }
            "remove" => {
                let n = w.get_editing_switch() as usize;
                if n > 0
                    && confirm(
                        "Remove this button set?",
                        "Its buttons and the button that turns it on go away. You can undo this.",
                    )
                {
                    self.record();
                    self.book.profile_mut().layout.remove_layer(n);
                    self.layer = 0;
                    self.close_panel(w);
                    self.restart(w);
                    w.set_done("Removed the button set".into());
                }
            }
            "undo" | "redo" => self.travel(w, cmd == "redo"),
            "close" => self.back(w)?,
            _ if cmd == "sharing" || cmd.starts_with("share-") => {
                return self.share_command(w, cmd);
            }
            "players" | "connect" => {
                w.set_hint("".into());
                w.set_capturing(false);
                w.set_listening(false);
                w.set_page(cmd.into());
            }
            "double-input" => self.show_game_launch(w),
            "choose-launch" | "launch-game" if w.get_page() == "double-input" => {
                self.game_command(w, cmd)?;
            }
            "input-advanced" => self.show_advanced_input(w),
            "steam-tutorial" if w.get_page() == "input-advanced" => {
                w.set_tutorial_running(true);
                w.set_page("steam-tutorial".into());
            }
            "help" => version::Community::Help.open(self.shell.offline),
            "input-direct" | "input-steam" => self.input_command(w, cmd)?,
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
            #[cfg(windows)]
            "wake-check" | "wake-enable" | "couch-choose" | "couch-off" | "couch-return"
            | "couch-open"
                if !self.shell.offline && w.get_page() == "settings" && w.get_section() == 3 =>
            {
                self.couch.command(w, cmd, &mut self.shell)
            }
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
            #[cfg(windows)]
            Notice::OpenApp {
                profile,
                layer,
                source,
                fingerprint,
            } => {
                // Match the exact layout that supplied the press, even while a save is pending.
                if !self.shell.offline
                    && self.presence.playing
                    && !w.get_testing()
                    && let Some(target) = self
                        .presence
                        .played
                        .profile(profile)
                        .and_then(|p| p.layout.app(layer, source))
                    && target.fingerprint() == fingerprint
                    && let Err(error) = self.couch.press(target)
                {
                    self.notify("App button", &error, 0, 3000, false);
                }
            }
            #[cfg(not(windows))]
            Notice::OpenApp { .. } => (),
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
            Notice::Pointing(awake) => self.pointing(w, awake),
            Notice::FirstUse(ticket, status) => self.first_use(w, ticket, status),
            Notice::SoundPreview(ticket, status) => self.sound_status(w, ticket, status),
            Notice::Speaker(event) => self.connection_sound(w, event),
            Notice::Finder(ticket, status) => self.finder_status(w, ticket, status),
            Notice::Started => self.play_started(w),
            Notice::Editing { layers, state, .. } => self.play_paused(w, layers, &state),
            Notice::Warning(error) => {
                if let Some(tray) = &mut self.shell.tray {
                    tray.notify("PadRelay needs a look", &error);
                }
                w.set_hint(error.into());
            }
            Notice::Error(error) => {
                self.route.cancel_launch();
                self.message = Some(error.clone());
                self.play_failed(w, error);
            }
            Notice::Set {
                player,
                profile,
                previous,
                layer,
            } => self.on_switch(w, player, profile, previous, layer, false),
            Notice::Output(ticket, report) => {
                self.route.game_output(ticket, &report);
                self.output_seen(w, ticket, &report);
                self.tools.report(ticket, *report);
            }
            Notice::Signal { slot, id, reading } => self.display_signal(slot, id, reading),
            Notice::Timing { slot, id, stats } => self.display_stats(w, slot, id, *stats),
            Notice::Input(_, _) => {}
        }
    }
    /// Who has the controller, and what is in the way, in the same words on
    /// every page.
    fn status(&self, w: &App) {
        self.input_status(w);
        let connected = self.snapshot.ids.iter().any(Option::is_some);
        let waiting = self.route.changing() || self.settling.is_some();
        let trouble = w.get_trouble();
        // 1 off, 2 no controller, 3 no driver, 4 something else.
        let view = if self.shell.offline {
            0
        } else if !self.route.on() {
            1
        } else if self.tools.driver_missing {
            3
        } else if !trouble.is_empty() {
            4
        } else if !connected && !waiting {
            2
        } else {
            0
        };
        let blind: Vec<_> = (0..4)
            .filter(|&i| self.presence.blind[i] && self.snapshot.ids[i].is_some())
            .map(|i| (i + 1).to_string())
            .collect();
        let unsaved = self.book.trouble.is_some();
        let (text, tone) = match view {
            _ if self.shell.offline => ("Preview. No controller is used".to_owned(), 2),
            1 => ("Off".into(), 2),
            2 => ("No controller connected".into(), 1),
            3 => ("Games can’t see your controller".into(), 1),
            4 => ("Not working".into(), 1),
            _ if unsaved => ("Couldn’t save your last change".into(), 1),
            _ if !blind.is_empty() => (
                format!("Games can’t see Pad {}", blind.join(" and Pad ")),
                1,
            ),
            _ if !connected => ("Getting ready…".into(), 0),
            _ if self.snapshot.ids.iter().flatten().count() == 1
                && self
                    .presence
                    .xbox_only
                    .iter()
                    .enumerate()
                    .any(|(i, &on)| on && self.snapshot.ids[i].is_some()) =>
            {
                ("Xbox only".into(), 0)
            }
            _ => ("Working".into(), 0),
        };
        w.set_view(view);
        w.set_on(self.route.on() && !self.shell.offline);
        w.set_can_switch(!self.shell.offline);
        w.set_strip_text(SharedString::from(text));
        w.set_strip_tone(tone);
        w.set_xbox_only(map::keep_rows(
            w.get_xbox_only(),
            self.presence.xbox_only.to_vec(),
        ));
        w.set_strip_retry(view == 0 && (unsaved || !blind.is_empty()));
        w.set_unsaved(self.book.trouble.as_deref().unwrap_or("").into());
        w.set_behind(self.presence.behind().into());
        let link = |i: usize| match self.snapshot.devices[i].connection() {
            "Puck" => "wireless puck",
            other => other,
        };
        let pads = (0..4).filter_map(|i| {
            let frame = self.snapshot.frames[i].filter(|_| self.snapshot.ids[i].is_some())?;
            Some(Pad {
                number: i as i32 + 1,
                link: link(i).into(),
                battery: frame.battery.max(-1),
                charging: matches!(self.snapshot.devices[i].power, 3 | 4),
            })
        });
        w.set_pads(map::keep_rows(w.get_pads(), pads.collect()));
        w.set_pad_status(strings((0..4).map(|i| match self.snapshot.frames[i] {
            Some(f) if f.battery >= 0 => format!("Connected, {}, {}%", link(i), f.battery),
            Some(_) => format!("Connected, {}", link(i)),
            None => "Not connected".into(),
        })));
        let here = self.snapshot.ids[self.slot].is_some();
        w.set_player(self.slot as i32);
        w.set_has_pad(here);
        w.set_link(if here { link(self.slot) } else { "" }.into());
        w.set_can_play(connected && cfg!(any(windows, target_os = "linux")));
    }

    pub fn cadence(&self, w: &App) -> u64 {
        if self.opening
            || self.presence.visiting()
            || w.get_listening()
            || w.get_cal_running()
            || (w.get_testing() && (self.snapshot.ids[self.slot].is_some() || self.preview.busy()))
        {
            8
        } else if self.presence.playing {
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
        if self.book.due() {
            self.save_now(w);
            if let Some(e) = self.book.warning.take() {
                w.set_hint(format!("Couldn't keep a copy to go back to. {e}").into());
            }
        }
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
        #[cfg(windows)]
        if !self.shell.offline {
            self.couch.tick(w, self.shell.tray.as_mut());
        }
        self.presence_tick(w);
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
        self.follow_games(w);
        self.behind_tick(w);
        if self.settling.is_some_and(|end| Instant::now() >= end) {
            self.settling = None;
            self.status(w);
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
            self.retire_input();
            self.snapshot = Snapshot::default();
            self.presence.stopped();
            let message = self
                .message
                .take()
                .unwrap_or_else(|| "PadRelay lost the controller for a moment.".into());
            self.play_failed(w, message);
        }
        if self.route.launching() && self.presence.playing {
            self.launch_tick(w);
        }
        let changed_ids = previous.ids != self.snapshot.ids;
        self.way_back = (self.way_back).filter(|&(n, id, _)| self.snapshot.ids[n] == Some(id));
        if changed_ids && self.client.is_some() {
            self.presence.controllers_changed(&previous, &self.snapshot);
            self.connection_notice(&previous);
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
            self.check_batteries();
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
        if self.presence.playing || self.opening || w.get_page() == "cal" {
            return;
        }
        self.follow_pad(w, &inbox.edges);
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
        let back = (self.way_back).is_some_and(|(n, _, back)| n == self.slot && back & down != 0);
        if !w.get_page().is_empty() || w.get_capturing() {
            // While it rings, Steam only answers "Find my controller".
            if back && !w.get_capturing() && !self.finder.active() && focus::active(w) {
                self.back_to_game(w);
            }
            return;
        }
        if self.snapshot.ids[self.slot].is_some() {
            let corrected = self.calibration().apply(&frame);
            self.show_pad(w, &corrected, down);
        }
        if down == 0 {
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
        if !focus::active(w) {
            return;
        }
        if w.get_creating() {
            if combo != 0 {
                w.set_first(combo.trailing_zeros() as i32);
                w.set_second(63 - combo.leading_zeros() as i32);
            } else if down & pointer::PRESSES != 0 {
                self.pick(w, (down & pointer::PRESSES).trailing_zeros() as usize);
            }
        } else if w.get_listening() {
            // Fingers rest on the grips and pads, so only a real press counts.
            let pressed = down & pointer::PRESSES;
            if pressed != 0 && self.pointer.hears() {
                self.open_pressed(w, pressed);
            }
        } else if back {
            self.back_to_game(w);
        } else if down & QUICK != 0 && w.get_view() == 0 && !w.get_details() {
            self.open_pressed(w, down & QUICK);
        }
    }

    fn open_pressed(&mut self, w: &App, pressed: u64) {
        self.pick(w, pressed.trailing_zeros() as usize);
        w.global::<Nav>().invoke_enter();
    }

    /// The pictures show the controller that was pressed last.
    fn follow_pad(&mut self, w: &App, edges: &std::collections::VecDeque<padrelay::relay::Edge>) {
        if !w.get_page().is_empty() {
            return;
        }
        let pressed = edges
            .iter()
            .rev()
            .find(|e| {
                e.slot != self.slot
                    && self.snapshot.ids[e.slot] == Some(e.id)
                    && e.frame.buttons & pointer::PRESSES != 0
            })
            .map(|e| e.slot);
        let gone = self.snapshot.ids[self.slot].is_none();
        let first = || self.snapshot.ids.iter().position(Option::is_some);
        let Some(slot) = pressed.or_else(|| first().filter(|_| gone)) else {
            return;
        };
        // "Press to pick" listens to every controller.
        let listening = w.get_listening();
        self.change(w, "player", slot);
        w.set_listening(listening);
        if pressed.is_some() {
            // That press is new, not one held since before.
            self.physical = 0;
        }
    }
}

/// Buttons that PadRelay's own window never uses, so one press on Controls
/// opens them: the paddles, both stick clicks and full trigger pulls.
const QUICK: u64 = 15 << 15 | 3 << 6 | 3 << 22;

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
        assert_eq!(open("", "settings"), Vec::<String>::new());
        assert_eq!(open("settings", "input-advanced"), ["settings"]);
        assert_eq!(
            open("input-advanced", "health"),
            ["settings", "input-advanced"]
        );
        // The page is already on the way here, so Back must not loop.
        assert_eq!(open("health", "input-advanced"), ["settings"]);
        // A tab starts over, even with a stale way behind it.
        assert_eq!(open("", "connect"), [""]);
        assert_eq!(open("connect", "health"), ["", "connect"]);
        assert_eq!(open("health", "settings"), Vec::<String>::new());
        assert_eq!(open("settings", "release"), ["settings"]);
        assert_eq!(open("release", "release"), ["settings"]);
    }
}
