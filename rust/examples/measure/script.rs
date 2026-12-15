//! Deterministic synthetic frames for `Mapper::update`. Time advances only in
//! the simulated millisecond clock; nothing sleeps and no device is opened.

use padrelay::actions::{self, KEYBOARD};
use padrelay::analog::Tuning;
use padrelay::calibration::{Calibration, GyroBias, StickCenter, TriggerRange};
use padrelay::engine::{Binding, Mode};
use padrelay::input::Frame;
use padrelay::layout::Layout;
use padrelay::runtime::{Mapper, Sample};

use crate::count;

pub const SCRIPT_ID: u32 = 0x5349_5352;
pub const WARMUP_FRAMES: u64 = 36;
pub const PROBE_FRAMES: u64 = 36;
pub const DT_MS: [u64; 12] = [7, 16, 8, 17, 6, 15, 11, 18, 7, 16, 9, 20];
const START_MS: u64 = 10_000;
const MIX_INIT: u64 = 0x9E37_79B9_7F4A_7C15;
const MAX_PLAYERS: usize = 4;

const CIRCLE: [(i16, i16); 8] = [
    (32767, 0),
    (23170, 23170),
    (0, 32767),
    (-23170, 23170),
    (-32767, 0),
    (-23170, -23170),
    (0, -32767),
    (23170, -23170),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Workload {
    IdleHeld,
    Ordinary,
    RapidLayers,
    CalibratedStickGyro,
}

impl Workload {
    pub const ALL: [Self; 4] = [
        Self::IdleHeld,
        Self::Ordinary,
        Self::RapidLayers,
        Self::CalibratedStickGyro,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::IdleHeld => "idle_held",
            Self::Ordinary => "ordinary",
            Self::RapidLayers => "rapid_layers",
            Self::CalibratedStickGyro => "calibrated_stick_gyro",
        }
    }

    const fn desktop(self) -> bool {
        matches!(self, Self::CalibratedStickGyro)
    }
}

pub struct Plan {
    workload: Workload,
    players: usize,
    layout: Layout,
    tuning: Option<Tuning>,
    calibrations: Vec<Calibration>,
}

impl Plan {
    pub fn prepare(workload: Workload, players: usize) -> Result<Self, String> {
        if !matches!(players, 1 | 2 | 4) {
            return Err(format!("player count {players} is not 1, 2, or 4"));
        }
        let (layout, tuning, calibrations) = match workload {
            Workload::IdleHeld | Workload::Ordinary => (Layout::default(), None, Vec::new()),
            Workload::RapidLayers => (rapid_layout()?, None, Vec::new()),
            Workload::CalibratedStickGyro => {
                let tuning = calibrated_tuning()?;
                let calibrations = (0..players).map(calibration_for).collect::<Vec<_>>();
                for (player, cal) in calibrations.iter().enumerate() {
                    if !cal.valid() || cal.is_identity() {
                        return Err(format!("player {player} calibration is not a real offset"));
                    }
                    let raw = Frame::default();
                    if cal.for_mapping(&raw) == raw {
                        return Err(format!(
                            "player {player} calibration did not change a resting frame"
                        ));
                    }
                }
                (calibrated_layout(), Some(tuning), calibrations)
            }
        };
        Ok(Self {
            workload,
            players,
            layout,
            tuning,
            calibrations,
        })
    }

    pub fn desktop(&self) -> bool {
        self.workload.desktop()
    }

    pub fn session(&self) -> Session<'_> {
        let tuning = self.tuning.clone();
        let mappers = (0..self.players)
            .map(|_| match &tuning {
                Some(tuning) => Mapper::new(&self.layout, tuning.clone()),
                None => Mapper::from_layout(&self.layout),
            })
            .collect();
        Session {
            plan: self,
            mappers,
            ms: START_MS,
            frame: 0,
        }
    }

    /// Functional checks on a fresh session. Independent of the timed sample count.
    pub fn probe(&self) -> Result<(), String> {
        let mut session = self.session();
        let mut per_player = [MIX_INIT; MAX_PLAYERS];
        let mut saw_layer0 = [false; MAX_PLAYERS];
        let mut saw_layer1 = [false; MAX_PLAYERS];
        let mut saw_pulses = [false; MAX_PLAYERS];
        let mut saw_repeating = [false; MAX_PLAYERS];
        let mut saw_base_button = [false; MAX_PLAYERS];
        let mut saw_empty = [false; MAX_PLAYERS];
        let mut saw_axis = [false; MAX_PLAYERS];
        let mut saw_press = [false; MAX_PLAYERS];
        let mut saw_release = [false; MAX_PLAYERS];
        let mut axis_changed = [false; MAX_PLAYERS];
        let mut last_axes = [[0i16; 6]; MAX_PLAYERS];
        let mut have_axes = [false; MAX_PLAYERS];
        let mut saw_high = [false; MAX_PLAYERS];
        let mut saw_gyro_stick = [false; MAX_PLAYERS];
        let mut saw_key = [false; MAX_PLAYERS];
        let mut saw_no_key = [false; MAX_PLAYERS];
        let mut prepared = [Frame::default(); MAX_PLAYERS];

        for _ in 0..PROBE_FRAMES {
            let frame_i = session.frame;
            let ms = session.begin_frame(&mut prepared);
            for player in 0..self.players {
                let raw = raw_frame(self.workload, frame_i, player);
                let cooked = prepared[player];
                let reading =
                    read_mapper(&mut session.mappers[player], &cooked, ms, self.desktop());
                per_player[player] = mix(per_player[player], &reading);
                let sample = reading.sample;
                match self.workload {
                    Workload::IdleHeld => {
                        let expected = 1u64 << (player + 1);
                        if sample.buttons != expected
                            || sample.layer != 0
                            || sample.pulses != 0
                            || sample.repeating != 0
                            || sample.axes != [0; 6]
                            || sample.motion != [0; 2]
                        {
                            return Err(format!(
                                "idle_held player {player} frame {frame_i}: buttons={:#x} layer={} pulses={} repeating={:#x} axes={:?} motion={:?}",
                                sample.buttons,
                                sample.layer,
                                sample.pulses,
                                sample.repeating,
                                sample.axes,
                                sample.motion
                            ));
                        }
                    }
                    Workload::Ordinary => {
                        if sample.layer != 0 || sample.pulses != 0 {
                            return Err(format!(
                                "ordinary player {player} frame {frame_i} left the base layer or pulsed"
                            ));
                        }
                        if sample.axes.iter().any(|axis| axis.unsigned_abs() > 10_000) {
                            saw_axis[player] = true;
                        }
                        if sample.buttons == 0 {
                            saw_release[player] = true;
                        } else {
                            saw_press[player] = true;
                        }
                        if have_axes[player] && sample.axes != last_axes[player] {
                            axis_changed[player] = true;
                        }
                        last_axes[player] = sample.axes;
                        have_axes[player] = true;
                    }
                    Workload::RapidLayers => {
                        let pos = cycle_pos(frame_i, player);
                        if sample.layer == 0 {
                            saw_layer0[player] = true;
                        }
                        if sample.layer == 1 {
                            saw_layer1[player] = true;
                        }
                        if sample.pulses > 0 {
                            saw_pulses[player] = true;
                        }
                        if sample.repeating != 0 {
                            saw_repeating[player] = true;
                        }
                        if pos < 2 && (sample.layer != 0 || sample.buttons != 0) {
                            return Err(format!(
                                "rapid_layers player {player} frame {frame_i} was not an empty base frame"
                            ));
                        }
                        if pos == 2 {
                            if sample.layer != 0 || sample.buttons & (1 << 1) == 0 {
                                return Err(format!(
                                    "rapid_layers player {player} frame {frame_i} did not hold Xbox A on the base layer"
                                ));
                            }
                            saw_base_button[player] = true;
                        }
                        if pos < 2 {
                            saw_empty[player] = true;
                        }
                    }
                    Workload::CalibratedStickGyro => {
                        let pos = cycle_pos(frame_i, player);
                        if cooked == raw {
                            return Err(format!(
                                "calibrated frame was unchanged for player {player} frame {frame_i}"
                            ));
                        }
                        let key_down = space_down(&sample);
                        if pos < 3 {
                            if sample.axes[0] != 0 || sample.axes[1] != 0 {
                                return Err(format!(
                                    "gyro frame moved the left stick for player {player} frame {frame_i}: {:?}",
                                    sample.axes
                                ));
                            }
                            if sample.axes[2] != 0 || sample.axes[3] != 0 {
                                saw_gyro_stick[player] = true;
                            }
                        } else if sample.axes[0].unsigned_abs() > 20_000
                            || sample.axes[1].unsigned_abs() > 20_000
                        {
                            saw_high[player] = true;
                        }
                        if key_down {
                            saw_key[player] = true;
                        } else {
                            saw_no_key[player] = true;
                        }
                        let expect_key = pos.is_multiple_of(4);
                        if key_down != expect_key {
                            return Err(format!(
                                "desktop key presence {key_down} did not follow the script ({expect_key}) for player {player} frame {frame_i}"
                            ));
                        }
                    }
                }
            }
        }

        if self.players > 1 {
            let first = per_player[0];
            if per_player
                .iter()
                .take(self.players)
                .all(|sum| *sum == first)
            {
                return Err(format!(
                    "{} players produced identical checksums; the streams are not independent",
                    self.workload.name()
                ));
            }
        }

        for player in 0..self.players {
            let ok = match self.workload {
                Workload::IdleHeld => true,
                Workload::Ordinary => {
                    saw_axis[player]
                        && saw_press[player]
                        && saw_release[player]
                        && axis_changed[player]
                }
                Workload::RapidLayers => {
                    saw_layer0[player]
                        && saw_layer1[player]
                        && saw_pulses[player]
                        && saw_repeating[player]
                        && saw_base_button[player]
                        && saw_empty[player]
                }
                Workload::CalibratedStickGyro => {
                    saw_high[player]
                        && saw_gyro_stick[player]
                        && saw_key[player]
                        && saw_no_key[player]
                }
            };
            if !ok {
                return Err(format!(
                    "{} player {player} did not cover its script (high={} gyro_stick={} key={} no_key={} axis={} press={} release={} changed={} layer0={} layer1={} pulses={} repeating={} base={} empty={})",
                    self.workload.name(),
                    saw_high[player],
                    saw_gyro_stick[player],
                    saw_key[player],
                    saw_no_key[player],
                    saw_axis[player],
                    saw_press[player],
                    saw_release[player],
                    axis_changed[player],
                    saw_layer0[player],
                    saw_layer1[player],
                    saw_pulses[player],
                    saw_repeating[player],
                    saw_base_button[player],
                    saw_empty[player]
                ));
            }
        }
        Ok(())
    }
}

pub struct Session<'a> {
    plan: &'a Plan,
    mappers: Vec<Mapper>,
    ms: u64,
    frame: u64,
}

impl Session<'_> {
    pub fn warmup(&mut self) {
        let mut prepared = [Frame::default(); MAX_PLAYERS];
        for _ in 0..WARMUP_FRAMES {
            let ms = self.begin_frame(&mut prepared);
            for player in 0..self.plan.players {
                let reading = read_mapper(
                    &mut self.mappers[player],
                    &prepared[player],
                    ms,
                    self.plan.desktop(),
                );
                std::hint::black_box(reading.sample.buttons);
            }
        }
    }

    pub fn batch(&mut self, frames: u64) -> (u64, u64) {
        let mut prepared = [Frame::default(); MAX_PLAYERS];
        let mut held = [Reading::default(); MAX_PLAYERS];
        let mut acc = MIX_INIT;
        let mut elapsed = 0u64;
        for _ in 0..frames {
            let ms = self.begin_frame(&mut prepared);
            let start = std::time::Instant::now();
            for player in 0..self.plan.players {
                held[player] = read_mapper(
                    &mut self.mappers[player],
                    &prepared[player],
                    ms,
                    self.plan.desktop(),
                );
            }
            elapsed = elapsed.saturating_add(monotonic_ns(start));
            for reading in held.iter().take(self.plan.players) {
                acc = mix(acc, reading);
            }
        }
        (acc, elapsed)
    }

    pub fn timed_samples(&mut self, frames: u64, times: &mut Vec<u64>) -> u64 {
        let mut prepared = [Frame::default(); MAX_PLAYERS];
        let mut acc = MIX_INIT;
        for _ in 0..frames {
            let ms = self.begin_frame(&mut prepared);
            for player in 0..self.plan.players {
                let start = std::time::Instant::now();
                let reading = read_mapper(
                    &mut self.mappers[player],
                    &prepared[player],
                    ms,
                    self.plan.desktop(),
                );
                let ns = monotonic_ns(start);
                times.push(ns);
                acc = mix(acc, &reading);
            }
        }
        acc
    }

    /// Counts allocations inside `read_mapper` only. Frame synthesis stays outside.
    pub fn count_updates(&mut self, frames: u64) -> (u64, count::AllocCount) {
        count::reset();
        let mut prepared = [Frame::default(); MAX_PLAYERS];
        let mut acc = MIX_INIT;
        for _ in 0..frames {
            let ms = self.begin_frame(&mut prepared);
            for player in 0..self.plan.players {
                std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
                count::record(true);
                std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
                let reading = read_mapper(
                    &mut self.mappers[player],
                    &prepared[player],
                    ms,
                    self.plan.desktop(),
                );
                std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
                count::record(false);
                std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
                acc = mix(acc, &reading);
            }
        }
        (acc, count::snapshot())
    }

    fn begin_frame(&mut self, prepared: &mut [Frame; MAX_PLAYERS]) -> u64 {
        let frame = self.frame;
        self.frame += 1;
        self.ms = self.ms.saturating_add(DT_MS[index(frame)]);
        for (player, slot) in prepared.iter_mut().enumerate().take(self.plan.players) {
            *slot = cooked_frame(self.plan, frame, player);
        }
        self.ms
    }
}

#[derive(Clone, Copy, Default)]
struct Reading {
    sample: Sample,
    desktop_fold: u64,
}

fn read_mapper(mapper: &mut Mapper, frame: &Frame, ms: u64, desktop: bool) -> Reading {
    let sample = std::hint::black_box(mapper.update(
        std::hint::black_box(frame),
        std::hint::black_box(0u64),
        std::hint::black_box(ms),
    ));
    let desktop_fold = if desktop {
        let state = std::hint::black_box(sample.actions.desktop());
        let mut fold = u64::from(state.mouse);
        for word in state.keys {
            fold = fold.wrapping_add(word);
        }
        std::hint::black_box(fold)
    } else {
        0
    };
    Reading {
        sample,
        desktop_fold,
    }
}

fn mix(acc: u64, reading: &Reading) -> u64 {
    let sample = &reading.sample;
    let visible = sample.visible_actions();
    let mut acc = acc
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(sample.pressed)
        .wrapping_add(sample.buttons)
        .wrapping_add(u64::try_from(sample.layer).unwrap_or(u64::MAX))
        .wrapping_add(sample.pulses)
        .wrapping_add(sample.repeating)
        .wrapping_add(u64::from(sample.rates))
        .wrapping_add(sample.actions.low())
        .wrapping_add(sample.repeats.low())
        .wrapping_add(visible.low())
        .wrapping_add(reading.desktop_fold);
    for axis in sample.axes {
        acc = mix_i16(acc, axis);
    }
    for motion in sample.motion {
        acc = mix_i32(acc, motion);
    }
    std::hint::black_box(acc)
}

fn mix_i16(acc: u64, value: i16) -> u64 {
    acc.wrapping_mul(0x100_0000_01B3)
        .wrapping_add(u64::from(u16::from_le_bytes(value.to_le_bytes())))
}

fn mix_i32(acc: u64, value: i32) -> u64 {
    acc.wrapping_mul(0x100_0000_01B3)
        .wrapping_add(u64::from(u32::from_le_bytes(value.to_le_bytes())))
}

pub fn monotonic_ns(start: std::time::Instant) -> u64 {
    u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

fn index(frame: u64) -> usize {
    usize::try_from(frame % u64::try_from(DT_MS.len()).expect("dt length")).expect("dt index")
}

fn cycle_pos(frame: u64, player: usize) -> u64 {
    (frame + u64::try_from(player).expect("player")) % u64::try_from(DT_MS.len()).expect("cycle")
}

fn cooked_frame(plan: &Plan, frame: u64, player: usize) -> Frame {
    let raw = raw_frame(plan.workload, frame, player);
    match plan.calibrations.get(player) {
        Some(cal) => cal.for_mapping(&raw),
        None => raw,
    }
}

fn raw_frame(workload: Workload, frame: u64, player: usize) -> Frame {
    match workload {
        Workload::IdleHeld => pack(1 << player, [0; 6], [0.0; 3], [None, None]),
        Workload::Ordinary => {
            let pos = (frame + u64::try_from(player).expect("player")) % 8;
            let (x, y) = CIRCLE[usize::try_from(pos).expect("circle")];
            let lx = x / 2;
            let ly = y / 2;
            let buttons = if pos.is_multiple_of(3) {
                1 << (player % 4)
            } else {
                0
            };
            pack(
                buttons,
                [lx, ly, ly / 2, -(lx / 2), 0, 0],
                [0.0; 3],
                [None, None],
            )
        }
        Workload::RapidLayers => {
            let pos = cycle_pos(frame, player);
            let (buttons, rt) = if pos < 2 {
                (0, 0)
            } else if pos == 2 {
                (1, 0)
            } else {
                ((1 << 16) | 1, 30_000)
            };
            pack(buttons, [0, 0, 0, 0, 0, rt], [0.0; 3], [None, None])
        }
        Workload::CalibratedStickGyro => {
            let pos = cycle_pos(frame, player);
            let key = u64::from(pos.is_multiple_of(4)) << 15;
            if pos < 3 {
                pack(key, [0; 6], [1.6, 2.4, -0.8], [None, None])
            } else {
                let (x, y) = CIRCLE[usize::try_from(pos % 8).expect("circle")];
                let slide = f32::from(u8::try_from(pos).expect("cycle position")) * 0.04;
                pack(
                    key | u64::from(pos == 7),
                    [
                        x,
                        y,
                        -y,
                        x,
                        if pos.is_multiple_of(2) { 30_000 } else { 0 },
                        22_000,
                    ],
                    [0.9, -1.4, 0.5],
                    [
                        Some((0.15 + slide, 0.85 - slide)),
                        Some((0.72, 0.22 + slide)),
                    ],
                )
            }
        }
    }
}

fn pack(buttons: u64, axes: [i16; 6], gyro: [f32; 3], pads: [Option<(f32, f32)>; 2]) -> Frame {
    Frame {
        buttons,
        stick_sensors: 3,
        axes,
        battery: -1,
        gyro,
        gyro_ns: None,
        pads,
    }
}

fn space_down(sample: &Sample) -> bool {
    let vk = usize::from(actions::VKS[usize::from(KEYBOARD)]);
    let state = sample.actions.desktop();
    state.keys[vk / 64] & (1u64 << (vk % 64)) != 0
}

fn rapid_layout() -> Result<Layout, String> {
    let mut layout = Layout::default();
    let layer = layout
        .add_layer("Rapid", 16, false, 0)
        .map_err(|err| format!("rapid layer: {err}"))?;
    layout.set_digital(
        layer,
        0,
        Binding {
            output: 1,
            mode: Mode::Rapid,
            rate: 15,
            ..Binding::default()
        },
    );
    layout.set_digital(
        layer,
        23,
        Binding {
            output: 17,
            mode: Mode::Rapid,
            rate: 12,
            ..Binding::default()
        },
    );
    Ok(layout)
}

fn calibrated_layout() -> Layout {
    let mut layout = Layout::default();
    layout.set_digital(
        0,
        15,
        Binding {
            output: KEYBOARD,
            ..Binding::default()
        },
    );
    layout
}

fn calibrated_tuning() -> Result<Tuning, String> {
    let tuning = Tuning {
        deadzone: 12,
        sensitivity: 220,
        soft: 12,
        full: 80,
        gyro: 250,
        invert_y: false,
        pads: true,
    };
    if tuning.valid() {
        Ok(tuning)
    } else {
        Err("calibrated tuning is outside the accepted range".to_string())
    }
}

fn calibration_for(player: usize) -> Calibration {
    let player_n = f64::from(u16::try_from(player).expect("player"));
    let sign = if player.is_multiple_of(2) { 1.0 } else { -1.0 };
    let shift = 0.04 + 0.004 * player_n;
    Calibration {
        sticks: [
            StickCenter {
                x: sign * shift,
                y: -shift,
            },
            StickCenter {
                x: -shift,
                y: sign * shift,
            },
        ],
        triggers: [
            TriggerRange { min: 4, max: 96 },
            TriggerRange { min: 3, max: 97 },
        ],
        gyro: GyroBias {
            pitch: 0.02 * sign,
            yaw: -0.015,
            roll: 0.01 * (player_n + 1.0),
        },
    }
}
