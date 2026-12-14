//! Line-oriented live Test mode. Only the Read/Monitor side of the controller
//! service is exposed here. Simulated presses stay in this process.
use super::{
    document::Document,
    options::Args,
    simulate::{self, Controls},
    terminal,
};
use crate::{
    actions,
    input::{Frame, Source},
    instance,
    layout::INPUTS,
    relay::{Notice, Request, SLOTS, Snapshot, client::Client},
    runtime::{Mapper, Sample},
};
use serde::Serialize;
use std::{
    io::{self, Write},
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

pub(super) fn source(a: &Args) -> Source {
    if a.has("steam-input") {
        Source::Steam
    } else {
        Source::launch()
    }
}
pub(super) fn claim() -> Result<instance::Instance, String> {
    instance::acquire(false, false)
        .map_err(|e| e.to_string())?
        .ok_or(
            "Another PadRelay session owns the controllers. Quit it or use preview --offline."
                .into(),
        )
}

pub(super) fn devices(a: &Args) -> Result<String, String> {
    let _instance = claim()?;
    let client = Client::new(source(a))?;
    let start = Instant::now();
    loop {
        let inbox = client.read();
        for event in inbox.events {
            if let Notice::Error(e) = event {
                return Err(e);
            }
        }
        if let Some(state) = inbox.latest {
            let mut text = String::new();
            for (slot, raw) in state.frames.iter().enumerate() {
                let Some(frame) = raw else { continue };
                let battery = match frame.battery {
                    b @ 0..=100 => format!(" · {b}%"),
                    _ => String::new(),
                };
                text.push_str(&format!(
                    "Pad {} · {}{battery}\n",
                    slot + 1,
                    state.devices[slot].connection()
                ));
            }
            if text.is_empty() {
                text.push_str("No supported controller connected.\n");
            }
            return Ok(text);
        }
        if inbox.stopped || start.elapsed() > Duration::from_secs(10) {
            return Err("Controller reader did not respond.".into());
        }
        std::thread::sleep(Duration::from_millis(12));
    }
}

struct Pad {
    mapper: Mapper,
    controls: Controls,
    pulse_base: u64,
    last_layer: usize,
}
impl Pad {
    fn new(doc: &Document) -> Self {
        Self {
            mapper: Mapper::from_layout(&doc.layout),
            controls: Controls::default(),
            pulse_base: 0,
            last_layer: 0,
        }
    }
    fn step(&mut self, raw: Option<Frame>, ms: u64) -> (Frame, Sample, u64) {
        let frame = self.controls.combine(raw);
        let sample = self.mapper.update(&frame, self.controls.held, ms);
        if sample.rates == 0 {
            self.pulse_base = sample.pulses;
        } else if sample.layer != self.last_layer {
            self.pulse_base = sample.pulses.saturating_sub(1);
        }
        self.last_layer = sample.layer;
        (frame, sample, sample.pulses.saturating_sub(self.pulse_base))
    }
}

#[derive(Serialize, PartialEq)]
struct Report<'a> {
    players: usize,
    player: usize,
    battery: i32,
    pressed: Vec<&'static str>,
    outputs: Vec<&'static str>,
    set: &'a str,
    axes: [i16; 6],
    rapid: u32,
    count: u64,
}

struct Preview {
    doc: Document,
    names: Vec<String>,
    pads: [Pad; SLOTS],
    selected: usize,
    state: Snapshot,
    last: Option<([i16; 6], i32, usize, Sample)>,
    last_ms: u64,
}
impl Preview {
    fn new(doc: Document) -> Self {
        Self {
            pads: std::array::from_fn(|_| Pad::new(&doc)),
            names: doc.layout.names(),
            doc,
            selected: 0,
            state: Snapshot::default(),
            last: None,
            last_ms: 0,
        }
    }
    fn command(&mut self, a: &Args, text: &str) -> Result<(), String> {
        let normalized = text.to_ascii_lowercase();
        let tokens: Vec<_> = normalized.split_whitespace().collect();
        match tokens.as_slice() {
            ["player", n] => {
                let next = n
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=SLOTS).contains(n))
                    .ok_or("Choose player 1 to 4.")?;
                self.selected = next - 1;
            }
            ["reload"] => {
                let doc = Document::open(a, false)?;
                for pad in &mut self.pads {
                    *pad = Pad {
                        controls: pad.controls,
                        ..Pad::new(&doc)
                    };
                }
                self.names = doc.layout.names();
                self.doc = doc;
            }
            ["reset"] => self.pads[self.selected] = Pad::new(&self.doc),
            _ => self.pads[self.selected].controls.set(&tokens)?,
        }
        Ok(())
    }
    fn show(
        &mut self,
        raw: Option<Frame>,
        ms: u64,
        force: bool,
        out: &mut impl Write,
    ) -> Result<(), String> {
        let index = self.selected;
        let calibrated = raw.map(|f| self.doc.library.calibration[index].apply(&f));
        let (frame, s, count) = self.pads[index].step(calibrated, ms);
        let players = self.state.ids.iter().flatten().count();
        let battery = raw.map_or(-1, |f| f.battery.clamp(-1, 100));
        let fingerprint = (frame.axes, battery, players, s);
        if !force && ms.saturating_sub(self.last_ms) < 1000 && self.last == Some(fingerprint) {
            return Ok(());
        }
        let mut pressed = INPUTS
            .iter()
            .enumerate()
            .filter_map(|(i, id)| (s.pressed & (1 << i) != 0).then_some(*id))
            .collect::<Vec<_>>();
        let mut outputs = s
            .actions
            .iter()
            .map(|i| actions::LABELS[i as usize])
            .collect::<Vec<_>>();
        for side in 0..2 {
            let stick = if side == 0 {
                "left-stick"
            } else {
                "right-stick"
            };
            let trigger = if side == 0 {
                "left-trigger"
            } else {
                "right-trigger"
            };
            if frame.axes[side * 2..side * 2 + 2] != [0, 0] {
                pressed.push(stick);
            }
            if frame.axes[4 + side] > 0 {
                pressed.push(trigger);
            }
            if s.axes[side * 2..side * 2 + 2] != [0, 0] {
                outputs.push(if side == 0 {
                    "Xbox Left Stick"
                } else {
                    "Xbox Right Stick"
                });
            }
            let id = (16 + side) as u8;
            if simulate::action(&s, id) && !s.actions.contains(id) {
                outputs.push(actions::LABELS[id as usize]);
            }
        }
        if s.motion != [0, 0] {
            outputs.push("Mouse movement");
        }
        let report = Report {
            players,
            player: index + 1,
            battery,
            pressed,
            outputs,
            set: if s.layer == 0 {
                "Base controls"
            } else {
                &self.names[s.layer]
            },
            axes: frame.axes,
            rapid: 31u32.saturating_sub(s.rates.leading_zeros()),
            count,
        };
        let bytes = serde_json::to_vec(&report).map_err(|e| e.to_string())?;
        out.write_all(&bytes)
            .and_then(|_| out.write_all(b"\n"))
            .and_then(|_| out.flush())
            .map_err(|e| e.to_string())?;
        self.last_ms = ms;
        self.last = Some(fingerprint);
        Ok(())
    }
    fn sample(
        &mut self,
        reader: Option<&Client>,
        ms: u64,
        force: bool,
        out: &mut impl Write,
    ) -> Result<(), String> {
        if let Some(reader) = reader {
            let inbox = reader.read();
            for n in inbox.events {
                if let Notice::Error(e) = n {
                    return Err(e);
                }
            }
            if inbox.stopped {
                return Err("Controller reader closed.".into());
            }
            if let Some(s) = inbox.latest {
                for (i, pad) in self.pads.iter_mut().enumerate() {
                    if self.state.ids[i] != s.ids[i] {
                        *pad = Pad {
                            controls: pad.controls,
                            ..Pad::new(&self.doc)
                        };
                    }
                }
                self.state = s;
                for e in inbox.edges {
                    if e.slot == self.selected && Some(e.id) == s.ids[e.slot] {
                        let time = ms.saturating_sub(s.time_ms.saturating_sub(e.time_ms));
                        self.show(Some(e.frame), time, false, out)?;
                    }
                }
            }
        }
        self.show(self.state.frames[self.selected], ms, force, out)
    }
}

pub(super) fn run(a: &Args) -> Result<String, String> {
    let mut preview = Preview::new(Document::open(a, false)?);
    let live = !a.has("offline") && crate::runtime::sdl_path()?.is_file();
    if !live && !a.has("offline") {
        eprintln!("No bundled controller reader. Previewing simulated controls only.");
    }
    let _owner = live.then(claim).transpose()?;
    let mut client = if live {
        Some(Client::new(source(a))?)
    } else {
        None
    };
    let mut output = io::stdout().lock();
    let start = Instant::now();
    preview.sample(None, 0, true, &mut output)?;
    let (tx, rx) = mpsc::sync_channel(16);
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(Some(line)) = terminal::line(&mut input) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut monitoring = None;
    let mut awake_until = 0;
    loop {
        let slot = preview.selected;
        let next = (0..preview.doc.layout.layer_count())
            .any(|i| preview.doc.layout.axis(i, 6).target != crate::axis::Target::Off)
            .then_some(slot);
        if let Some(c) = &mut client
            && next != monitoring
        {
            c.send(Request::Monitor(next))?;
            monitoring = next;
        }
        // Idle offline previews need only a heartbeat. Pending timed
        // bindings still need a clock even when the button has gone up.
        let clock = start.elapsed().as_millis() as u64;
        let repeating = preview.last.is_some_and(|(_, _, _, s)| s.rates != 0);
        let interval = if client.is_none() && clock >= awake_until && !repeating {
            preview
                .last_ms
                .saturating_add(1000)
                .saturating_sub(clock)
                .max(1)
        } else {
            8
        };
        let force = match rx.recv_timeout(Duration::from_millis(interval)) {
            Ok(cmd) if cmd.eq_ignore_ascii_case("quit") => break,
            Ok(cmd) => {
                awake_until = start.elapsed().as_millis() as u64 + 3100;
                if let Err(e) = preview.command(a, &cmd) {
                    eprintln!("PadRelay preview: {e}");
                    continue;
                }
                true
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => false,
        };
        preview.sample(
            client.as_ref(),
            start.elapsed().as_millis() as u64,
            force,
            &mut output,
        )?;
    }
    Ok(String::new())
}
