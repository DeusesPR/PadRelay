//! Deterministic virtual controls. This module never opens SDL or an output.
use super::{document::Document, edit, options::Args, terminal};
use crate::{
    input::Frame,
    layout::{INPUTS, Layout},
    runtime::{Mapper, Sample},
};
use std::{
    fmt::Write as _,
    io::{self, BufRead, BufReader},
};

#[derive(Default, Clone, Copy)]
pub(super) struct Controls {
    pub frame: Frame,
    pub held: u64,
}

fn finite(raw: &str) -> Result<f32, String> {
    raw.parse::<f32>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("Expected a finite number, got {raw}."))
}

fn raw_axis(name: &str) -> Option<usize> {
    match name {
        "lx" | "left_x" => Some(0),
        "ly" | "left_y" => Some(1),
        "rx" | "right_x" => Some(2),
        "ry" | "right_y" => Some(3),
        "lt" | "left_trigger" => Some(4),
        "rt" | "right_trigger" => Some(5),
        _ => None,
    }
}

fn stick_value(v: &str) -> Result<i16, String> {
    v.parse::<i16>()
        .map_err(|_| "Use a stick value from -32768 to 32767.".into())
}

impl Controls {
    /// Shared by offline scripts and preview. Never feed virtual control
    /// changes into the relay command channel.
    pub fn set(&mut self, fields: &[&str]) -> Result<(), String> {
        match fields {
            [op @ ("press" | "release" | "down" | "up"), name, extra @ ..] => {
                let down = matches!(*op, "press" | "down");
                if extra.len() > 2
                    || (!extra.is_empty()
                        && !matches!(
                            *name,
                            "left-stick" | "right-stick" | "left-pad" | "right-pad"
                        ))
                {
                    return Err("Use down INPUT or up INPUT. Sticks and pads also take X Y.".into());
                }
                match *name {
                    "left-stick" | "right-stick" => {
                        let id = if *name == "left-stick" { 0 } else { 2 };
                        let [x, y] = if !down {
                            [0, 0]
                        } else {
                            match extra {
                                [] => [32767, 0],
                                [x, y] => [stick_value(x)?, stick_value(y)?],
                                _ => return Err("Use down left-stick X Y.".into()),
                            }
                        };
                        self.frame.axes[id..id + 2].copy_from_slice(&[x, y]);
                    }
                    "left-pad" | "right-pad" => {
                        let i = usize::from(*name == "right-pad");
                        self.frame.pads[i] = if !down {
                            None
                        } else {
                            Some(match extra {
                                [] => (1., 0.5),
                                [x, y] => (coordinate(x)?, coordinate(y)?),
                                _ => {
                                    return Err(
                                        "Use down left-pad X Y with coordinates from 0 to 1."
                                            .into(),
                                    );
                                }
                            })
                        };
                    }
                    "left-trigger" | "right-trigger" => {
                        let i = usize::from(*name == "right-trigger");
                        self.frame.axes[4 + i] = if down { i16::MAX } else { 0 };
                    }
                    "gyro" => self.frame.gyro = if down { [0., -3.5, 0.] } else { [0.; 3] },
                    _ => {
                        let mask = 1 << edit::source(name)?;
                        if down {
                            self.held |= mask;
                        } else {
                            self.held &= !mask;
                        }
                    }
                }
            }
            ["axis", name, value] => {
                let idx = raw_axis(name).ok_or("Use an input axis lx, ly, rx, ry, lt or rt.")?;
                self.frame.axes[idx] = stick_value(value)?.max(if idx >= 4 { 0 } else { i16::MIN });
            }
            ["pad", side, "up"] => self.frame.pads[pad_side(side)?] = None,
            ["pad", side, "down" | "move", x, y] => {
                self.frame.pads[pad_side(side)?] = Some((coordinate(x)?, coordinate(y)?))
            }
            ["gyro", x, y, z] => self.frame.gyro = [finite(x)?, finite(y)?, finite(z)?],
            ["clear"] => *self = Self::default(),
            _ => {
                return Err(
                    "Use press, release, axis, pad, gyro, advance, print or an expect command."
                        .into(),
                );
            }
        }
        Ok(())
    }

    pub fn combine(&self, physical: Option<Frame>) -> Frame {
        let Some(mut raw) = physical else {
            return self.frame;
        };
        for (dst, src) in raw.axes.iter_mut().zip(self.frame.axes) {
            if src != 0 {
                *dst = src;
            }
        }
        for (dst, src) in raw.pads.iter_mut().zip(self.frame.pads) {
            if src.is_some() {
                *dst = src;
            }
        }
        if self.frame.gyro != [0.; 3] {
            raw.gyro = self.frame.gyro;
            raw.gyro_ns = None;
        }
        raw
    }
}

fn pad_side(s: &str) -> Result<usize, String> {
    match s {
        "left" | "l" => Ok(0),
        "right" | "r" => Ok(1),
        _ => Err("Choose the left or right pad.".into()),
    }
}
fn coordinate(s: &str) -> Result<f32, String> {
    let n = finite(s)?;
    if (0.0..=1.0).contains(&n) {
        Ok(n)
    } else {
        Err("Trackpad coordinates must be between 0 and 1.".into())
    }
}

pub(super) fn action(s: &Sample, id: u8) -> bool {
    match id {
        16 | 17 => s.axes[id as usize - 12] > 0,
        _ => s.actions.contains(id),
    }
}

fn value(s: &Sample, name: &str) -> Option<i32> {
    let down = |i| i32::from(action(s, i));
    match name {
        "hat_x" => Some(down(15) - down(14)),
        "hat_y" => Some(down(13) - down(12)),
        "mouse_x" => Some(s.motion[0]),
        "mouse_y" => Some(s.motion[1]),
        "rapid" => Some(31i32.saturating_sub(s.rates.leading_zeros() as i32).max(0)),
        _ => {
            let index = raw_axis(name)?;
            let n = i32::from(s.axes[index]);
            Some(if index < 4 {
                n
            } else {
                (n.max(0) * 255 + 16383) / 32767
            })
        }
    }
}

fn describe(s: &Sample) -> String {
    let buttons = [
        "A", "B", "X", "Y", "LB", "RB", "LS", "RS", "Back", "Start", "Guide", "Up", "Down", "Left",
        "Right",
    ];
    let down = buttons
        .iter()
        .enumerate()
        .filter_map(|(i, name)| action(s, i as u8 + 1).then_some(*name))
        .collect::<Vec<_>>()
        .join(",");
    let extra = s
        .actions
        .iter()
        .filter(|id| *id > 17)
        .map(|id| crate::actions::IDS[id as usize])
        .collect::<Vec<_>>();
    let mut line = format!(
        "buttons=[{down}] L=({},{}) R=({},{}) LT={} RT={} HAT=({},{})",
        s.axes[0],
        s.axes[1],
        s.axes[2],
        s.axes[3],
        value(s, "lt").unwrap(),
        value(s, "rt").unwrap(),
        value(s, "hat_x").unwrap(),
        value(s, "hat_y").unwrap()
    );
    if !extra.is_empty() {
        line.push_str(&format!(" actions=[{}]", extra.join(",")));
    }
    if s.motion != [0; 2] {
        line.push_str(&format!(" mouse=({},{})", s.motion[0], s.motion[1]));
    }
    line
}

struct Simulation {
    mapper: Mapper,
    raw: Controls,
    last: Sample,
    sets: Vec<String>,
    time: u64,
    checks: u64,
}
impl Simulation {
    fn new(layout: &Layout) -> Self {
        let mut mapper = Mapper::from_layout(layout);
        let last = mapper.update(&Frame::default(), 0, 0);
        Self {
            mapper,
            raw: Controls::default(),
            last,
            sets: layout.names(),
            time: 0,
            checks: 0,
        }
    }

    fn step(&mut self, fields: &[&str], log: &mut String) -> Result<(), String> {
        match fields {
            ["advance" | "wait", dt] => {
                let dt = dt.parse().map_err(|_| "Use advance MILLISECONDS.")?;
                self.time = self
                    .time
                    .checked_add(dt)
                    .ok_or("Simulation clock overflow.")?;
            }
            ["step"] => {}
            ["print"] => {
                writeln!(
                    log,
                    "{} ms  {}  {}",
                    self.time,
                    self.sets[self.last.layer],
                    describe(&self.last)
                )
                .unwrap();
                return Ok(());
            }
            ["expect_btn" | "expect_action", name, expected] => {
                let id = edit::output(name)?;
                let active = action(&self.last, id);
                if !matches!(*expected, "0" | "1") {
                    return Err("Expected 0 or 1.".into());
                }
                if active != (*expected == "1") {
                    return Err(format!(
                        "Expected {name} = {expected}, got {}. {}",
                        u8::from(active),
                        describe(&self.last)
                    ));
                }
                self.checks += 1;
                return Ok(());
            }
            ["expect_axis", name, lower, upper] => {
                let actual = value(&self.last, name).ok_or("Unknown output axis.")?;
                let lo = lower.parse::<i32>().map_err(|_| "Invalid lower bound.")?;
                let hi = upper.parse::<i32>().map_err(|_| "Invalid upper bound.")?;
                if !(lo..=hi).contains(&actual) {
                    return Err(format!(
                        "Expected {name} in [{lo}, {hi}], got {actual}. {}",
                        describe(&self.last)
                    ));
                }
                self.checks += 1;
                return Ok(());
            }
            ["expect_set", name @ ..] => {
                let want = name.join(" ");
                let actual = &self.sets[self.last.layer];
                if !(actual.eq_ignore_ascii_case(&want)
                    || self.last.layer == 0 && want == "base controls")
                {
                    return Err(format!("Expected set {want}, got {actual}."));
                }
                self.checks += 1;
                return Ok(());
            }
            _ => self.raw.set(fields)?,
        }
        self.last = self
            .mapper
            .update(&self.raw.combine(None), self.raw.held, self.time);
        Ok(())
    }
}

fn script(layout: &Layout, mut source: impl BufRead) -> Result<String, String> {
    let mut log = String::new();
    let mut sim = Simulation::new(layout);
    let mut row = 0;
    while let Some(line) = terminal::line(&mut source)? {
        row += 1;
        let raw = line.split('#').next().unwrap().trim();
        if raw.is_empty() {
            continue;
        }
        let normalized = raw.to_ascii_lowercase();
        let fields: Vec<_> = normalized.split_whitespace().collect();
        sim.step(&fields, &mut log)
            .map_err(|e| format!("Line {row}: {e}"))?;
        if log.len() > 8 * 1024 * 1024 {
            return Err("Script generated more than 8 MiB of output.".into());
        }
    }
    writeln!(log, "Simulation complete ({} check(s) passed).", sim.checks).unwrap();
    Ok(log)
}

pub(super) fn run(args: &Args) -> Result<String, String> {
    let doc = Document::open(args, false)?;
    if let Some(path) = args.get("script") {
        if path == "-" {
            return script(&doc.layout, io::stdin().lock());
        }
        let file = crate::layout::platform::open_regular_read(std::path::Path::new(path))?;
        return script(&doc.layout, BufReader::new(file));
    }
    let mut log = format!(
        "Simulating {} with game and desktop output disabled.\n",
        doc.title
    );
    let mut sim = Simulation::new(&doc.layout);
    for name in INPUTS.iter().take(22) {
        sim.step(&["press", name], &mut log)?;
        writeln!(log, "  press {name} -> {}", describe(&sim.last)).unwrap();
        sim.step(&["release", name], &mut log)?;
        sim.step(&["advance", "50"], &mut log)?;
    }
    Ok(log)
}
