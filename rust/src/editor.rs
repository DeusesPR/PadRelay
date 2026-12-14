use crate::ui::{App, Point};
use padrelay::{
    analog::Tuning,
    engine::{Binding, Mode},
    input::Input,
    layout::Layout,
    runtime::{Mapper, Sample, sdl_path},
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    rc::Rc,
    time::Instant,
};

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
const OUTPUT: [&str; 18] = [
    "Off",
    "Xbox A",
    "Xbox B",
    "Xbox X",
    "Xbox Y",
    "Xbox LB",
    "Xbox RB",
    "Xbox LS",
    "Xbox RS",
    "Xbox Back",
    "Xbox Start",
    "Xbox Guide",
    "D-pad up",
    "D-pad down",
    "D-pad left",
    "D-pad right",
    "Xbox LT",
    "Xbox RT",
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
    (8, 304, 75),
    (10, 400, 110),
    (9, 496, 75),
    (6, 321, 143),
    (7, 479, 143),
    (19, 400, 250),
    (11, 234, 86),
    (13, 205, 114),
    (12, 233, 138),
    (14, 262, 112),
    (21, 296, 250),
    (20, 503, 250),
    (2, 535, 110),
    (3, 566, 83),
    (0, 567, 141),
    (1, 598, 113),
    (4, 239, 46),
    (5, 560, 46),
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
#[derive(Default, Clone, PartialEq)]
pub struct Draft {
    pub layout: Layout,
    pub tuning: Tuning,
}
impl Draft {
    pub fn root() -> Result<PathBuf, String> {
        let mut root = std::env::var_os(if cfg!(windows) {
            "APPDATA"
        } else {
            "XDG_CONFIG_HOME"
        })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
        if !cfg!(windows) && root.is_none() {
            root = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"));
        }
        Ok(root
            .ok_or("Could not find your settings folder")?
            .join("PadRelay-Next"))
    }
    pub fn load() -> Result<Self, String> {
        let (layout, tuning) = Layout::preferences(&Self::root()?.join("preferences.json"))?;
        Ok(Self { layout, tuning })
    }
    fn save(&self) -> Result<(), String> {
        self.layout
            .save_preferences(&self.tuning, &Self::root()?.join("preferences.json"))
    }
}
pub struct Editor {
    draft: Draft,
    saved: Draft,
    undo: Vec<(Draft, usize)>,
    layer: usize,
    source: usize,
    slot: usize,
    input: Option<Input>,
    mapper: Mapper,
    started: Instant,
    sim: u64,
    last: u64,
    child: Option<Child>,
    last_out: u64,
    last_seen: Instant,
    physical: u64,
    connected: bool,
    last_axes: [i16; 6],
    last_layer: usize,
    pulses: u64,
    repeat_start: u64,
    slot_id: Option<u32>,
}
impl Drop for Editor {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Editor {
    pub fn new(w: &App, draft: Draft) -> Self {
        w.set_sources(strings(NAMES));
        w.set_outputs(strings(OUTPUT));
        w.set_modes(strings([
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
        ]));
        let input = sdl_path().and_then(|p| Input::open(&p)).ok();
        let state = Self {
            saved: draft.clone(),
            mapper: Mapper::new(&draft.layout, draft.tuning.clone()),
            draft,
            undo: vec![],
            layer: 0,
            source: 0,
            slot: 0,
            input,
            started: Instant::now(),
            sim: 0,
            last: 0,
            child: None,
            last_out: 0,
            last_seen: Instant::now(),
            physical: 0,
            connected: false,
            last_axes: [0; 6],
            last_layer: 0,
            pulses: 0,
            repeat_start: 0,
            slot_id: None,
        };
        state.refresh(w);
        w.set_hint("Select a control to remap it. Use Test to try changes offline.".into());
        state
    }
    fn points(&self, layer: usize, items: &[(usize, i32, i32)]) -> ModelRc<Point> {
        let stock = Layout::default();
        model(items.iter().map(|&(i, x, y)| {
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
                lit: self.last & (1 << i) != 0,
                changed: self.draft.layout.binding(layer, i)
                    != if layer == 0 {
                        stock.binding(0, i)
                    } else {
                        self.draft.layout.binding(0, i)
                    },
            }
        }))
    }
    fn map(&self, w: &App) {
        let layer = if w.get_testing() {
            self.last_layer
        } else {
            self.layer
        };
        w.set_front(self.points(layer, &FRONT));
        w.set_rear(self.points(layer, &REAR));
    }
    fn refresh(&self, w: &App) {
        let l = &self.draft.layout;
        w.set_sets(strings(l.names()));
        w.set_layer(self.layer as i32);
        w.set_chosen(self.source as i32);
        w.set_player(self.slot as i32);
        w.set_dirty(self.draft != self.saved);
        w.set_can_undo(!self.undo.is_empty());
        let names = l.names();
        let switch = (1..names.len()).find(|&n| {
            l.shortcut(n)
                .is_some_and(|(id, _, delay)| id == self.source && delay == 0)
        });
        w.set_reserved(if let Some(id)=switch{
            format!("{} switches to {}. Choose another control to remap it. To free this shortcut, remove the {} set.",NAMES[self.source],names[id],names[id]).into()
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
        let t = &self.draft.tuning;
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
            self.last_layer
        } else {
            self.layer
        };
        w.set_shortcut(match self.draft.layout.shortcut(layer) {
            Some((id, t, d)) => format!(
                "{} {}{}{}",
                if t { "Toggle with" } else { "Hold" },
                NAMES[id],
                if d > 0 {
                    format!(" for {d} ms")
                } else {
                    String::new()
                },
                if t { "" } else { " · Release to return" }
            )
            .into(),
            None => "Hold or toggle a button to switch controls.".into(),
        });
    }
    fn record(&mut self) {
        if self.undo.len() >= 64 {
            self.undo.remove(0);
        }
        self.undo.push((self.draft.clone(), self.layer));
    }
    fn restart(&mut self, w: &App) {
        self.mapper = Mapper::new(&self.draft.layout, self.draft.tuning.clone());
        w.set_listening(false);
        self.last_axes = [0; 6];
        w.set_meters("".into());
        self.sim = 0;
        self.last = 0;
        self.last_out = 0;
        self.pulses = 0;
        self.repeat_start = 0;
        self.last_layer = 0;
        self.started = Instant::now();
        self.refresh(w);
        w.set_live_set("Base controls".into());
        w.set_count("".into());
        w.set_result("—".into());
        w.set_input("—".into());
    }
    pub fn pick(&mut self, w: &App, id: usize) {
        if id >= NAMES.len() || w.get_playing() {
            return;
        }
        if w.get_testing() {
            self.sim ^= 1 << id;
            return;
        }
        w.set_tuning(false);
        w.set_listening(false);
        self.source = id;
        self.refresh(w);
        let b = self.draft.layout.binding(self.layer, id);
        if w.get_reserved().is_empty() {
            w.set_hint(format!("{}  →  {}", NAMES[id], OUTPUT[b.output as usize]).into());
        } else {
            w.set_hint("Set shortcut".into());
        }
    }
    pub fn create(&mut self, w: &App, name: &str, latch: bool, delay: u16) -> Result<(), String> {
        if self.source >= 32 {
            return Err("Choose a button, touch or trigger as the shortcut.".into());
        }
        let mut next = self.draft.layout.clone();
        if (1..next.names().len()).any(|l| next.shortcut(l).unwrap().0 == self.source) {
            return Err("That button already switches sets.".into());
        }
        let id = next.add_layer(name, self.source, latch, delay)?;
        self.record();
        self.draft.layout = next;
        self.layer = id;
        w.set_creating(false);
        w.set_new_name(format!("Custom {id}").into());
        w.set_hold(0);
        w.set_latch(false);
        w.set_hint(
            "Choose the buttons to change in this set. Other buttons follow Base controls.".into(),
        );
        self.refresh(w);
        Ok(())
    }
    pub fn change(&mut self, w: &App, key: &str, n: usize) {
        if key == "player" {
            self.slot = n.min(3);
            self.physical = 0;
            self.connected = false;
            self.slot_id = None;
            self.restart(w);
            return;
        }
        if key == "set" {
            self.layer = n;
            w.set_creating(false);
            self.refresh(w);
            return;
        }
        let mut b = self.draft.layout.binding(self.layer, self.source);
        match key {
            "output" => {
                b.output = n as u8;
                if n == 0 {
                    b = Binding::default()
                } else if b.output == b.also {
                    b.also = 0
                }
            }
            "also" => b.also = if n == b.output as usize { 0 } else { n as u8 },
            "mode" => {
                b.mode = MODES[n];
                b.rate = w.get_rate() as u8;
                b.delay_ms = w.get_delay() as u16
            }
            "rate" => b.rate = n as u8,
            "delay" => b.delay_ms = n as u16,
            _ => return,
        }
        self.record();
        self.draft.layout.set_binding(self.layer, self.source, b);
        self.refresh(w);
        w.set_hint("Try the new mapping in Test before saving.".into());
    }
    pub fn adjust(&mut self, w: &App, i: usize, n: i32) {
        self.record();
        let t = &mut self.draft.tuning;
        match i {
            0 => t.deadzone = n.clamp(0, 95) as u8,
            1 => t.sensitivity = n.clamp(1, 300) as u16,
            2 => t.soft = n.clamp(0, t.full as i32 - 1) as u8,
            3 => t.full = n.clamp(t.soft as i32 + 1, 100) as u8,
            4 => t.gyro = n.clamp(0, 300) as u16,
            5 => t.invert_y = n != 0,
            6 => t.pads = n != 0,
            _ => {}
        }
        self.refresh(w)
    }
    pub fn cadence(&self, w: &App) -> u64 {
        if self.child.is_some() {
            250
        } else if w.get_testing() || self.connected {
            8
        } else {
            100
        }
    }
    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            drop(c.stdin.take());
            let start = Instant::now();
            while matches!(c.try_wait(), Ok(None)) {
                if start.elapsed().as_secs() >= 3 {
                    let _ = c.kill();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let _ = c.wait();
        }
    }
    pub fn command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        let dialog = || rfd::FileDialog::new().add_filter("PadRelay layout", &["json"]);
        match cmd {
            "open" => {
                if let Some(p) = dialog().pick_file() {
                    let next = Layout::load(&p)?;
                    self.record();
                    self.draft.layout = next;
                    self.layer = 0;
                    w.set_creating(false);
                    self.restart(w);
                    w.set_hint("Layout opened. Save changes to keep it.".into())
                }
            }
            "export" => {
                if let Some(p) = dialog().set_file_name("PadRelay-layout.json").save_file() {
                    if p.exists() {
                        return Err(
                            "Choose a new filename to avoid overwriting an existing file.".into(),
                        );
                    }
                    self.draft.layout.save(&p)?;
                    w.set_hint(
                        "Button layout exported. Analog tuning stays on this computer.".into(),
                    );
                }
            }
            "test" | "edit" => {
                if self.child.is_some() {
                    self.stop();
                    self.input = sdl_path().and_then(|p| Input::open(&p)).ok();
                }
                w.set_testing(cmd == "test");
                w.set_playing(false);
                w.set_tuning(false);
                w.set_creating(false);
                self.restart(w);
                w.set_hint(
                    if w.get_testing() {
                        "Testing only. Click controls to simulate a combination."
                    } else {
                        "Game output is paused while editing."
                    }
                    .into(),
                );
            }
            "save" | "play" => {
                self.draft.save()?;
                self.saved = self.draft.clone();
                w.set_hint("Saved in PadRelay Next.".into());
                if cmd == "play" {
                    self.input = None;
                    let child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
                        .arg("--relay")
                        .stdin(Stdio::piped())
                        .spawn();
                    match child {
                        Ok(c) => self.child = Some(c),
                        Err(e) => {
                            self.input = sdl_path().and_then(|p| Input::open(&p)).ok();
                            return Err(e.to_string());
                        }
                    }
                    w.set_playing(true);
                    w.set_testing(false);
                    w.set_tuning(false);
                    self.restart(w);
                    w.set_status("Playing".into());
                    w.set_hint("Restore PadRelay and choose Edit to pause game input.".into());
                    w.window().set_minimized(true);
                }
            }
            "reset" => {
                self.record();
                self.draft.layout.reset(self.layer, self.source);
            }
            "remove" => {
                self.record();
                self.draft.layout.remove_layer(self.layer);
                self.layer = 0;
                w.set_hint("Set removed. Choose Undo to restore it.".into());
            }
            "undo" => {
                if let Some((old, id)) = self.undo.pop() {
                    self.draft = old;
                    self.layer = id;
                    self.restart(w);
                    w.set_creating(false);
                }
            }
            _ => {}
        }
        self.refresh(w);
        Ok(())
    }
    fn sample(&mut self, w: &App, s: Sample) {
        if s.pressed != self.last {
            self.last = s.pressed;
            self.map(w);
            w.set_input(describe(s.pressed, &NAMES));
        }
        let mut out = s.buttons | s.repeating;
        for i in 0..2 {
            if s.axes[4 + i] > 0 {
                out |= 1 << (16 + i)
            }
        }
        if out != 0 {
            self.last_seen = Instant::now();
        }
        if out != self.last_out && (out != 0 || self.last_seen.elapsed().as_millis() > 140) {
            self.last_out = out;
            w.set_result(describe(out, &OUTPUT));
        }
        if self.last_layer != s.layer {
            self.last_layer = s.layer;
            self.shortcut_hint(w);
            self.map(w);
            w.set_live_set(self.draft.layout.names()[s.layer].as_str().into());
        }
        let percent = s.axes.map(|v| (v as i32 * 100 / 32767) as i16);
        if percent != self.last_axes {
            self.last_axes = percent;
            let [lx, ly, rx, ry, lt, rt] = percent;
            w.set_meters(
                format!("L2 {lt}%   ·   R2 {rt}%\nLS {lx}, {ly}   ·   RS {rx}, {ry}").into(),
            );
        }
        if s.repeating == 0 {
            self.repeat_start = s.pulses;
            self.pulses = s.pulses;
            if !w.get_count().is_empty() {
                w.set_count("".into());
            }
            return;
        }
        if s.pulses == self.pulses {
            return;
        }
        self.pulses = s.pulses;
        let info = format!(
            "Rapid presses  ·  {}",
            s.pulses.saturating_sub(self.repeat_start)
        );
        if info != w.get_count().as_str() {
            w.set_count(info.into())
        }
    }
    pub fn tick(&mut self, w: &App) {
        if let Some(child) = &mut self.child {
            if child.try_wait().ok().flatten().is_some() {
                let _ = self.command(w, "edit");
                w.window().set_minimized(false);
                w.set_hint(
                    "Relay stopped. Check SDL, the output driver and device permissions.".into(),
                );
            }
            return;
        }
        if self.input.is_none() && !w.get_testing() && !w.get_status().is_empty() {
            return;
        }
        let mut edge_pressed = 0;
        let frame = self.input.as_mut().and_then(|h| {
            h.poll_with_edges(|i, f| {
                if i == self.slot {
                    edge_pressed |= f.buttons;
                    if w.get_testing() {
                        let s = self.mapper.update(
                            &f,
                            self.sim,
                            self.started.elapsed().as_millis() as u64,
                        );
                        if s.buttons != 0 {
                            self.last_seen = Instant::now();
                            self.last_out = s.buttons;
                            w.set_result(describe(s.buttons, &OUTPUT));
                        }
                    }
                }
            })[self.slot]
        });
        let status = match frame {
            Some(f) if f.battery >= 0 => format!("Connected  ·  {}%", f.battery),
            Some(_) => "Connected".into(),
            None => "Offline preview".into(),
        };
        if status != w.get_status().as_str() {
            w.set_status(status.into());
        }
        w.set_can_play(frame.is_some() && cfg!(any(windows, target_os = "linux")));
        let id = self.input.as_ref().and_then(|h| h.slot_id(self.slot));
        if self.slot_id != id {
            self.slot_id = id;
            self.connected = frame.is_some();
            self.restart(w);
        }
        let f = frame.unwrap_or_default();
        let mut held = f.buttons;
        for (i, value) in f.axes[4..].iter().enumerate() {
            if *value > 20000 {
                held |= 1 << (22 + i);
            }
        }
        let down = (edge_pressed | held) & !self.physical;
        self.physical = held;
        if w.get_testing() {
            let s = self
                .mapper
                .update(&f, self.sim, self.started.elapsed().as_millis() as u64);
            self.sample(w, s);
        } else if down != 0 && (w.get_listening() || w.get_creating()) {
            self.pick(w, down.trailing_zeros() as usize);
        }
    }
}
