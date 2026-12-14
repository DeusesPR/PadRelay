mod client;
mod games;
mod library;
mod preview;
pub mod workspace;
use crate::ui::{App, Point};
use client::Client;
use games::{Matching, Picker, Players};
use padrelay::{
    actions::{self, EDITOR, LABELS as OUTPUT, Outputs},
    engine::{Binding, Mode},
    layout::{Layout, Shortcut},
    profiles::Backup,
    relay::{Notice, Request, Snapshot},
    runtime::Mapper,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{rc::Rc, time::Instant};
use workspace::{Workspace, confirm};
const NAMES: [&str; 48] = [
    "A",
    "B",
    "X",
    "Y",
    "L1",
    "R1",
    "LS",
    "RS",
    "View",
    "Menu",
    "Steam",
    "↑",
    "↓",
    "←",
    "→",
    "R4",
    "L4",
    "R5",
    "L5",
    "Quick",
    "R pad",
    "L pad",
    "L2",
    "R2",
    "L2 soft",
    "R2 soft",
    "LS touch",
    "RS touch",
    "Left grip",
    "Right grip",
    "L pad touch",
    "R pad touch",
    "L pad up",
    "L pad down",
    "L pad left",
    "L pad right",
    "R pad up",
    "R pad down",
    "R pad left",
    "R pad right",
    "LS up",
    "LS down",
    "LS left",
    "LS right",
    "RS up",
    "RS down",
    "RS left",
    "RS right",
];
const MODES: [Mode; 10] = [
    Mode::Held,
    Mode::Toggle,
    Mode::Rapid,
    Mode::RapidToggle,
    Mode::Tap,
    Mode::Long,
    Mode::Double,
    Mode::Press,
    Mode::Release,
    Mode::PressRelease,
];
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
    (25, -100, -100),
    (24, -100, -100),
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
pub struct Editor {
    book: Workspace,
    layer: usize,
    source: usize,
    slot: usize,
    client: Option<Client>,
    snapshot: Snapshot,
    physical: u64,
    preview: preview::Preview,
    players: Players,
    picker: Picker,
    backups: Vec<Backup>,
    return_armed: bool,
    opening: bool,
    pending_test: bool,
    message: Option<String>,
}

fn family(id: u8) -> i32 {
    if id >= actions::KEYBOARD {
        1
    } else if id >= actions::MOUSE {
        2
    } else if id == EDITOR {
        3
    } else {
        0
    }
}
fn binding_text(b: Binding) -> String {
    let mut s = OUTPUT[b.output as usize].to_string();
    if b.also != 0 {
        s.push_str(" + ");
        s.push_str(OUTPUT[b.also as usize]);
    }
    match b.mode {
        Mode::Held => {}
        Mode::Toggle => s.push_str(" · Toggle"),
        Mode::Rapid | Mode::RapidToggle => s.push_str(&format!(" · Rapid {}/s", b.rate)),
        _ => s.push_str(&format!(
            " · {}",
            MODE_NAMES[MODES.iter().position(|m| *m == b.mode).unwrap()]
        )),
    }
    s
}

const MODE_NAMES: [&str; 10] = [
    "Normal press",
    "Toggle",
    "Rapid",
    "Rapid toggle",
    "Tap",
    "Long press",
    "Double press",
    "On press",
    "On release",
    "On press and release",
];

fn switch_text(s: Shortcut, name: &str) -> String {
    let buttons = match s.second {
        Some(n) => format!("{} + {}", NAMES[s.source], NAMES[n]),
        None => NAMES[s.source].to_owned(),
    };
    let delay = if s.hold_ms > 0 {
        format!(" for {} ms", s.hold_ms)
    } else {
        String::new()
    };
    if s.toggle {
        format!(
            "{} {buttons}{delay} to toggle {name}",
            if s.hold_ms > 0 { "Hold" } else { "Press" }
        )
    } else {
        format!("Hold {buttons}{delay} for {name}")
    }
}

impl Editor {
    pub fn new(w: &App, book: Workspace, offline: bool) -> Self {
        w.set_sources(strings(NAMES));
        w.set_outputs(strings(OUTPUT));
        w.set_other_outputs(strings(
            OUTPUT
                .into_iter()
                .enumerate()
                .filter(|&(i, _)| i != EDITOR as usize)
                .map(|(_, s)| s),
        ));
        w.set_key_list(strings(
            std::iter::once("Choose a key").chain(
                OUTPUT[actions::KEYBOARD as usize..]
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
            Client::new().map_err(|e| message = Some(e)).ok()
        };
        let preview = preview::Preview::new(book.profile());
        let state = Self {
            book,
            layer: 0,
            source: 0,
            slot: 0,
            client,
            snapshot: Snapshot::default(),
            physical: 0,
            preview,
            players: Players::default(),
            picker: Picker::default(),
            backups: vec![],
            return_armed: false,
            opening: false,
            pending_test: false,
            message,
        };
        state.refresh(w);
        state.status(w);
        w.set_hint(
            if state.book.recovery {
                "Backup loaded for review. Save to recover your profiles."
            } else {
                "Click a control to remap it. Test works with or without a controller."
            }
            .into(),
        );
        state
    }

    fn points(&self, layer: usize, items: &[(usize, i32, i32)]) -> (ModelRc<Point>, SharedString) {
        let stock = Layout::default();
        let layout = &self.book.profile().layout;
        let names = layout.names();
        let mut changes = 0;
        let mut switches = vec![];
        let data = model(items.iter().map(|&(i, x, y)| {
            let b = layout.binding(layer, i);
            let switch = layout.switch_for(i);
            let description = if let Some(n) = switch {
                let text = switch_text(layout.switch(n).unwrap(), &names[n]);
                switches.push(NAMES[i]);
                if layout.is_instant_switch(i) {
                    text
                } else {
                    format!("{text} · Tap for {}", binding_text(b))
                }
            } else {
                format!("{}  →  {}", NAMES[i], binding_text(b))
            };
            let changed = !layout.is_instant_switch(i)
                && b != if layer == 0 {
                    stock.binding(0, i)
                } else {
                    layout.binding(0, i)
                };
            if changed {
                changes += 1;
            }
            Point {
                id: i as i32,
                name: match i {
                    28 => "L grip",
                    29 => "R grip",
                    24 => "L soft",
                    25 => "R soft",
                    _ => NAMES[i],
                }
                .into(),
                cx: x as f32,
                cy: y as f32,
                lit: self.preview.last & (1 << i) != 0,
                changed,
                switcher: switch.is_some(),
                description: description.into(),
            }
        }));
        let mut text = String::new();
        if changes > 0 {
            text = format!(
                "●  {changes} {}",
                if layer == 0 {
                    "custom controls"
                } else {
                    "changed from Base"
                }
            );
        }
        if !switches.is_empty() {
            if !text.is_empty() {
                text.push_str("     ");
            }
            text.push_str(&format!("◆  Switch with {}", switches.join(", ")));
        }
        if text.is_empty() {
            text = if layer == 0 {
                if items == FRONT {
                    "Click a control to change what it does"
                } else {
                    "Select a paddle, grip or trigger"
                }
            } else {
                "Same as Base controls"
            }
            .into();
        }
        (data, text.into())
    }

    fn map(&self, w: &App) {
        let layer = if w.get_testing() {
            self.preview.layer
        } else {
            self.layer
        };
        let (front, a) = self.points(layer, &FRONT);
        let (rear, b) = self.points(layer, &REAR);
        w.set_front(front);
        w.set_rear(rear);
        w.set_front_summary(if w.get_testing() {
            "Click to hold or release a control".into()
        } else {
            a
        });
        w.set_rear_summary(if w.get_testing() {
            "Click a paddle, grip or trigger".into()
        } else {
            b
        });
    }

    fn refresh(&self, w: &App) {
        let l = &self.book.profile().layout;
        let mut names = l.names();
        names[0] = "Base controls".into();
        w.set_sets(strings(&names));
        w.set_layer(self.layer as i32);
        w.set_player(self.slot as i32);
        w.set_chosen(self.source as i32);
        w.set_dirty(self.book.dirty());
        w.set_can_undo(self.book.can_undo());
        w.set_can_redo(self.book.can_redo());
        self.refresh_library(w);
        let switch = l.switch_for(self.source);
        w.set_switch_name(
            switch.map_or_else(SharedString::default, |id| names[id].as_str().into()),
        );
        w.set_reserved(if let Some(n)=switch && l.is_instant_switch(self.source) {
            format!("{} switches to {} immediately. Set a hold delay to keep a separate tap action.",NAMES[self.source],names[n]).into()
        }else{"".into()});
        let b = l.binding(self.layer, self.source);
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
        let t = &self.book.profile().tuning;
        w.set_values(model(
            [
                t.deadzone as i32,
                t.sensitivity as i32,
                t.soft as i32,
                t.full as i32,
                t.gyro as i32,
                t.invert_y as i32,
                t.pads as i32,
            ]
            .into_iter(),
        ));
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
        self.preview = preview::Preview::new(self.book.profile());
        w.set_listening(false);
        w.set_meters("".into());
        w.set_example(if self.layer > 0 {
            self.layer as i32
        } else {
            (self.book.profile().layout.switch(1).is_some()) as i32
        });
        w.set_simulating_switch(false);
        w.set_live_set("Base controls".into());
        w.set_count("".into());
        w.set_result("—".into());
        w.set_input("—".into());
        self.refresh(w);
    }

    fn close_panel(&self, w: &App) {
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
        if id >= NAMES.len() || w.get_playing() || self.opening {
            return;
        }
        if w.get_testing() {
            self.preview.toggle_input(id);
            self.simulate(w);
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
        self.close_panel(w);
        self.source = id;
        w.set_details(true);
        let b = self.book.profile().layout.binding(self.layer, id);
        w.set_family(family(b.output));
        w.set_advanced(b.mode as u8 > Mode::Rapid as u8 || b.also != 0);
        self.refresh(w);
        if w.get_reserved().is_empty() {
            w.set_hint(format!("{}   →   {}", NAMES[id], binding_text(b)).into());
        } else {
            w.set_hint("This control switches sets.".into());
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
        if let Err(e) = self.change_value(w, key, n) {
            self.refresh(w);
            w.set_hint(e.into());
        }
    }
    fn change_value(&mut self, w: &App, key: &str, n: usize) -> Result<(), String> {
        match key {
            "player" => {
                self.slot = n.min(3);
                self.physical = self.snapshot.frames[self.slot].map_or(0, |f| f.buttons);
                self.return_armed = false;
                self.restart(w);
                self.status(w);
                return Ok(());
            }
            "pin" | "profile" | "restore" | "game-row" => return self.library_change(w, key, n),
            "example" => {
                if n < self.book.profile().layout.names().len() {
                    self.restart(w);
                    w.set_example(n as i32);
                    self.shortcut_hint(w);
                }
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
        let mut b = self.book.profile().layout.binding(self.layer, self.source);
        let before = b;
        match key {
            "output" if n < OUTPUT.len() => {
                b.output = n as u8;
                if n == 0 || b.output == EDITOR {
                    b = Binding {
                        output: n as u8,
                        ..Default::default()
                    };
                    w.set_advanced(false);
                } else if b.output == b.also {
                    b.also = 0;
                }
            }
            "also" if n < OUTPUT.len() && n != EDITOR as usize => {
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
            self.book
                .profile_mut()
                .layout
                .set_binding(self.layer, self.source, b);
        }
        self.refresh(w);
        let b = self.book.profile().layout.binding(self.layer, self.source);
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
            && let Some(n) = actions::VKS.iter().position(|v| *v == code)
        {
            self.change(w, "output", n);
        } else {
            w.set_hint("That key couldn’t be captured. Choose a key from the list.".into());
        }
    }
    pub fn adjust(&mut self, w: &App, i: usize, n: i32) {
        if w.get_playing() || w.get_testing() {
            return;
        }
        let mut t = self.book.profile().tuning.clone();
        match i {
            0 => t.deadzone = n.clamp(0, 95) as u8,
            1 => t.sensitivity = n.clamp(1, 300) as u16,
            2 => t.soft = n.clamp(0, t.full as i32 - 1) as u8,
            3 => t.full = n.clamp(t.soft as i32 + 1, 100) as u8,
            4 => t.gyro = n.clamp(0, 300) as u16,
            5 => t.invert_y = n != 0,
            6 => t.pads = n != 0,
            _ => return,
        }
        if t != self.book.profile().tuning {
            self.book
                .remember(self.layer, self.source, false, &format!("tune-{i}"));
            self.book.profile_mut().tuning = t;
        }
        self.refresh(w);
    }

    fn send(&mut self, request: Request) -> Result<(), String> {
        self.client
            .as_mut()
            .ok_or("Connect a controller and restart PadRelay to play.")?
            .send(request)
    }
    fn sync_choices(&mut self, w: &App) -> Result<(), String> {
        if w.get_playing() {
            self.send(Request::Switch(self.players.resolve()))?;
            self.book.current = self.players.resolve()[self.slot];
        }
        Ok(())
    }

    pub fn command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if self.opening {
            return Ok(());
        }
        if w.get_playing()
            && !matches!(
                cmd,
                "edit" | "test" | "guide" | "tools" | "players" | "close" | "automatic"
            )
        {
            return Ok(());
        }
        match cmd {
            "test" | "edit" => {
                if w.get_playing() {
                    self.pending_test = cmd == "test";
                    self.send(Request::Pause)?;
                    self.opening = true;
                    return Ok(());
                }
                self.close_panel(w);
                w.set_testing(cmd == "test");
                self.restart(w);
                w.set_hint(
                    if w.get_testing() {
                        "Testing only. Nothing goes to your game or desktop."
                    } else {
                        "Game input is paused while you edit."
                    }
                    .into(),
                );
            }
            "save" | "play" => {
                if w.get_creating() {
                    return Err("Finish editing the shortcut before saving.".into());
                }
                if cmd == "play" && !w.get_can_play() {
                    return Err("Connect a controller to play.".into());
                }
                let warning = self.book.save()?;
                if let Some(e) = warning {
                    w.set_hint(format!("Saved. Could not refresh backups. {e}").into());
                } else {
                    w.set_hint("Changes saved.".into());
                }
                if cmd == "play" {
                    self.close_panel(w);
                    self.players.matcher = Matching::start(&self.book.library);
                    self.players.automatic = 0;
                    self.send(Request::Play(self.players.resolve()))?;
                    self.opening = true;
                    self.pending_test = false;
                    w.set_hint("Starting game input…".into());
                }
            }
            "map" | "cancel-set" => {
                self.close_panel(w);
                w.set_hint("Click any control to edit it.".into());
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
                let open = !w.get_tuning();
                self.close_panel(w);
                w.set_tuning(open);
            }
            "reset" => {
                self.record();
                self.book
                    .profile_mut()
                    .layout
                    .reset(self.layer, self.source);
                self.pick(w, self.source);
            }
            "remove" => {
                let n = w.get_editing_switch() as usize;
                if n > 0
                    && confirm(
                        "Remove action set?",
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
            "close" => {
                w.set_page("".into());
            }
            "tools" | "guide" | "sharing" | "players" => {
                w.set_capturing(false);
                w.set_listening(false);
                w.set_page(cmd.into());
            }
            _ => self.library_command(w, cmd)?,
        }
        self.refresh(w);
        Ok(())
    }
    fn handle(&mut self, w: &App, event: Notice) {
        match event {
            Notice::Started => {
                self.opening = false;
                self.return_armed = false;
                self.layer = 0;
                self.book.current = self.players.resolve()[self.slot];
                w.set_playing(true);
                w.set_testing(false);
                self.restart(w);
                w.set_hint(
                    "Choose Edit to pause game input. Tools lets you switch profiles.".into(),
                );
                w.window().set_minimized(true);
            }
            Notice::Editing { player, profile } => {
                self.opening = false;
                self.players.matcher = None;
                let slot = player.unwrap_or(self.slot).min(3);
                let id = if player.is_some() {
                    profile
                } else {
                    self.players.resolve()[slot]
                };
                if self.book.library.profile(id).is_some() {
                    self.book.current = id;
                }
                self.layer = 0;
                self.slot = slot;
                self.physical = self.snapshot.frames[slot].map_or(0, |f| f.buttons);
                self.return_armed = true;
                w.set_playing(false);
                w.set_testing(std::mem::take(&mut self.pending_test));
                self.close_panel(w);
                self.restart(w);
                w.window().set_minimized(false);
                w.set_hint(
                    if player.is_some() {
                        "Press the same button again to return to play after saving."
                    } else {
                        "Input paused. Your virtual controller stays connected."
                    }
                    .into(),
                );
            }
            Notice::Error(error) => {
                self.message = Some(error.clone());
                self.opening = false;
                self.players.matcher = None;
                self.return_armed = false;
                w.set_playing(false);
                w.window().set_minimized(false);
                w.set_hint(error.into());
            }
            Notice::Set {
                player,
                profile,
                layer,
            } => {
                if let Some(p) = self.book.library.profile(profile)
                    && let Some(name) = p.layout.names().get(layer)
                {
                    w.set_hint(format!("Pad {}  ·  {name}", player + 1).into());
                }
            }
            Notice::Input(_, _) => {}
        }
    }
    fn status(&self, w: &App) {
        let describe = |i: usize| match self.snapshot.frames[i] {
            Some(f) if f.battery >= 0 => format!("Connected  ·  {}%", f.battery),
            Some(_) => "Connected".into(),
            None => "Offline".into(),
        };
        let connected = self.snapshot.ids.iter().any(Option::is_some);
        let text = if w.get_playing() {
            "Playing".to_owned()
        } else if connected {
            describe(self.slot)
        } else {
            "Offline preview".to_owned()
        };
        if text != w.get_status().as_str() {
            w.set_status(text.into());
        }
        w.set_pad_status(strings((0..4).map(describe)));
        w.set_can_play(connected && cfg!(any(windows, target_os = "linux")));
    }

    pub fn cadence(&self, w: &App) -> u64 {
        if self.opening || w.get_testing() {
            8
        } else if w.get_playing() {
            60
        } else if self.snapshot.ids.iter().any(Option::is_some) {
            16
        } else {
            100
        }
    }

    pub fn tick(&mut self, w: &App) {
        if self.picker.receive() {
            w.set_scanning(false);
            self.search(w, &w.get_query());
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
        let previous = self.snapshot;
        if let Some(s) = inbox.latest {
            self.snapshot = s;
        }
        let has_event = !inbox.events.is_empty();
        for event in inbox.events {
            self.handle(w, event);
        }
        if inbox.stopped {
            self.client = None;
            self.snapshot = Snapshot::default();
            self.opening = false;
            self.players.matcher = None;
            w.set_playing(false);
            w.window().set_minimized(false);
            let message = self.message.clone().unwrap_or_else(|| {
                "The controller service closed. You can still edit and test offline.".into()
            });
            w.set_hint(message.into());
        }
        let changed_ids = previous.ids != self.snapshot.ids;
        if changed_ids
            || has_event
            || inbox.stopped
            || (0..4).any(|n| {
                previous.frames[n].map(|f| f.battery) != self.snapshot.frames[n].map(|f| f.battery)
            })
        {
            if previous.ids[self.slot] != self.snapshot.ids[self.slot] {
                self.physical = self.snapshot.frames[self.slot].map_or(0, |f| f.buttons);
                self.return_armed = false;
                if w.get_testing() {
                    self.restart(w);
                }
            }
            self.status(w);
        }
        if w.get_playing() || self.opening {
            return;
        }
        let mut down = 0;
        let mut combo = 0;
        let mut held = self.physical;
        for edge in inbox.edges {
            if edge.slot != self.slot || Some(edge.id) != self.snapshot.ids[self.slot] {
                continue;
            }
            down |= edge.frame.buttons & !held;
            held = edge.frame.buttons;
            if held.count_ones() == 2 {
                combo = held;
            }
            if w.get_testing() {
                self.preview_frame(w, &edge.frame);
            }
        }
        let frame = self.snapshot.frames[self.slot].unwrap_or_default();
        let mut now = frame.buttons;
        for (i, axis) in frame.axes[4..].iter().enumerate() {
            if *axis > 22000 {
                now |= 1 << (22 + i);
            }
        }
        down |= now & !held;
        self.physical = now;
        if w.get_testing() {
            self.simulate(w);
            return;
        }
        if down == 0 || !w.get_page().is_empty() || w.get_capturing() {
            return;
        }
        if w.get_listening() || w.get_creating() {
            if w.get_creating() && (now.count_ones() == 2 || combo != 0) {
                let bits = if now.count_ones() == 2 { now } else { combo };
                w.set_first(bits.trailing_zeros() as i32);
                w.set_second(63 - bits.leading_zeros() as i32);
            } else {
                self.pick(w, down.trailing_zeros() as usize);
            }
        } else if self.return_armed && self.book.profile().layout.editor_buttons() & down != 0 {
            if self.book.dirty() {
                w.set_hint("Save or undo your edits before returning to play.".into());
            } else if let Err(e) = self.command(w, "play") {
                w.set_hint(e.into());
            }
        }
    }
}
