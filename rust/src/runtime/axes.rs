//! Hardware → shortcut → destination set → outputs in a single frame.
//! Each controller owns one Router. Only construction allocates.
use super::mouse::Mouse;
use crate::{
    actions::Outputs,
    analog::Tuning,
    axis::{
        self, Axis, Target,
        activation::{Behavior, DesktopButtons},
    },
    engine::{Binding, Derived, Engine, Mode},
    input::{Frame, Sampling},
    layout::Layout,
};

#[derive(Clone, Copy)]
struct Routes {
    axes: [Axis; axis::N],
    stages: [[Binding; 2]; 2],
}

#[derive(Default)]
struct GyroClock {
    stamp: Option<u64>,
    received_ms: Option<u64>,
    mouse_active: bool,
}

impl GyroClock {
    /// A held aim button may use a recent report between samples. A new
    /// press must wait for motion recorded with that button down.
    fn suspend(&mut self, stamp: Option<u64>) {
        self.stamp = stamp;
        self.received_ms = None;
        self.mouse_active = false;
    }

    /// A real sensor's clock advances independently of both the UI and SDL's
    /// poll loop. Duplicate reports can hold a stick briefly, never move a mouse.
    fn elapsed(&mut self, stamp: Option<u64>, now_ms: u64, tick_ms: u64) -> Option<f32> {
        let Some(ns) = stamp else {
            // Synthetic motion in the offline Test tab runs on the UI clock.
            let continuous = self.stamp.is_none() && self.mouse_active && tick_ms <= 50;
            self.stamp = None;
            self.mouse_active = true;
            return Some(if continuous { tick_ms as f32 } else { 0.0 });
        };
        if ns == 0 {
            *self = Self::default();
            return None;
        }
        if self.stamp == Some(ns) {
            let age = now_ms.saturating_sub(self.received_ms?);
            return (age < crate::input::GYRO_EXPIRY_MS).then_some(0.0);
        }
        let elapsed = self
            .stamp
            .replace(ns)
            .and_then(|prev| ns.checked_sub(prev))
            .filter(|&d| {
                self.mouse_active
                    && d <= 50_000_000
                    && self
                        .received_ms
                        .is_some_and(|t| now_ms.saturating_sub(t) <= 50)
            })
            .unwrap_or_default();
        self.received_ms = Some(now_ms);
        self.mouse_active = true;
        Some(elapsed as f32 / 1_000_000.0)
    }
}

#[derive(Default)]
struct State {
    last_ms: Option<u64>,
    layer: usize,
    down: u64,
    deep: [bool; 2],
    active_groups: u64,
    previous_sticks: [i16; 4],
    mouse: Mouse,
    gyro: GyroClock,
    aim: Aim,
}

pub(super) struct Router {
    routes: Vec<Routes>,
    state: State,
    modifiers: u64,
    pub(super) desktop_down: DesktopButtons,
}
#[derive(Default)]
pub(super) struct Projected {
    pub digital: Derived,
    soft_pulls: u64,
    sticks: [[f32; 2]; 2],
    dt: u64,
    pub axes: [i16; 6],
    pub motion: [i32; 2],
    pub gyro_enabled: bool,
    pub gyro_active: bool,
}

pub(super) fn crossed(raw: i16, threshold: u8, was_down: bool) -> bool {
    if threshold == 0 {
        return false;
    }
    let pct = if was_down {
        threshold.saturating_sub(3).max(1)
    } else {
        threshold
    };
    i32::from(raw) * 100 >= i32::from(pct) * 32767
}
fn normalize(v: i16) -> f32 {
    f32::from(v) / if v < 0 { 32768.0 } else { 32767.0 }
}
fn stick_value(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * if v < 0.0 { 32768.0 } else { 32767.0 }).round() as i16
}
fn directions([x, y]: [f32; 2]) -> u64 {
    u64::from(y < 0.0 && -y >= x.abs() * 0.5)
        | (u64::from(y > 0.0 && y >= x.abs() * 0.5) << 1)
        | (u64::from(x < 0.0 && -x >= y.abs() * 0.5) << 2)
        | (u64::from(x > 0.0 && x >= y.abs() * 0.5) << 3)
}
#[derive(Default)]
struct Aim {
    directions: u64,
    controls: u64,
    shortcut_down: bool,
    latched: bool,
}

impl Aim {
    fn direction(&self, axis: Axis, position: [f32; 2], first: usize) -> u64 {
        // Below a quarter of travel, a stick resting just off centre must
        // not toggle gyro. Hysteresis keeps a held direction from bouncing.
        let previous = self.directions & (15 << first);
        let minimum = axis.deadzone.max(25) - if previous != 0 { 5 } else { 0 };
        let [x, y] = position;
        let threshold = f32::from(minimum) * 0.01;
        if x * x + y * y >= threshold * threshold {
            directions(position) << first
        } else {
            0
        }
    }

    // A direction shortcut may coexist with any analog target. Keep these
    // extra directions out of the digital report and the Xbox D-pad.
    fn analog_directions(&self, axes: &[Axis; axis::N], f: &Frame, wanted: u64) -> u64 {
        let mut result = 0;
        for side in 0..2 {
            let stick = 40 + side * 4;
            if wanted & (15 << stick) != 0 && !axes[side].target.directional() {
                let xy = [normalize(f.axes[side * 2]), normalize(f.axes[side * 2 + 1])];
                result |= self.direction(axes[side], xy, stick);
            }
            let pad = 32 + side * 4;
            if wanted & (15 << pad) != 0
                && !axes[side + 4].target.directional()
                && let Some((x, y)) = f.pads[side]
                && x.is_finite()
                && y.is_finite()
            {
                result |= self.direction(axes[side + 4], [2. * x - 1., 2. * y - 1.], pad);
            }
        }
        result
    }

    fn enabled(
        &mut self,
        axes: &[Axis; axis::N],
        f: &Frame,
        sample: &Projected,
        mut desktop: DesktopButtons,
        outputs: Outputs,
    ) -> bool {
        let gyro = axes[6];
        if gyro.target == Target::Off {
            return false;
        }
        let activation = gyro.activation;
        if activation.is_always() {
            return true;
        }
        let wanted = activation.controller();
        if wanted >> 32 != 0 {
            self.directions = self.analog_directions(axes, f, wanted);
        }
        if !activation.desktop().is_empty() {
            desktop = desktop.with_actions(activation.desktop(), outputs);
        }
        self.controls = sample.digital.pressed | sample.soft_pulls | self.directions;
        let down = activation.matched(self.controls, desktop);
        let rising = down && !self.shortcut_down;
        self.shortcut_down = down;
        match activation.behavior() {
            Behavior::Hold => down,
            Behavior::Pause => !down,
            Behavior::Toggle => {
                self.latched ^= rising;
                self.latched
            }
        }
    }
}

fn add_stick(sticks: &mut [[f32; 2]; 2], target: Target, v: [f32; 2]) {
    let i = match target {
        Target::LeftStick => 0,
        Target::RightStick => 1,
        _ => return,
    };
    sticks[i][0] += v[0];
    sticks[i][1] += v[1];
}

impl Router {
    pub fn new(layout: &Layout, modifiers: u64) -> Self {
        let routes = (0..layout.layer_count())
            .map(|layer| Routes {
                axes: layout.axes(layer),
                stages: std::array::from_fn(|side| {
                    [
                        layout.digital(layer, 24 + side),
                        layout.digital(layer, 22 + side),
                    ]
                }),
            })
            .collect();
        Self {
            routes,
            state: State::default(),
            modifiers,
            desktop_down: DesktopButtons::default(),
        }
    }

    // Any set can become active in the middle of an SDL event drain.
    // Compute the union once, without reading the layout during a frame.
    pub(super) fn sampling(&self) -> Sampling {
        let track = |axis: Axis| axis.target.directional() || axis.target == Target::Mouse;
        let mut sampling = Sampling::default();
        for route in &self.routes {
            let gyro = route.axes[6];
            sampling.gyro |= gyro.target != Target::Off;
            let directions = if gyro.target != Target::Off {
                gyro.activation.controller()
            } else {
                0
            };
            for side in 0..2 {
                sampling.sticks[side] |=
                    track(route.axes[side]) || directions & (15 << (40 + side * 4)) != 0;
                sampling.pads[side] |=
                    track(route.axes[4 + side]) || directions & (15 << (32 + side * 4)) != 0;
            }
        }
        sampling
    }

    pub(super) fn desktop_shortcuts(&self) -> DesktopButtons {
        self.routes
            .iter()
            .map(|r| r.axes[6])
            .filter(|a| a.target != Target::Off)
            .fold(DesktopButtons::default(), |keys, gyro| {
                keys.union(gyro.activation.desktop())
            })
    }

    /// Shortcut trigger thresholds always come from Base, even when the active
    /// set remaps the same trigger or changes its full-pull threshold.
    pub fn physical(&self, f: &Frame, simulated: u64) -> u64 {
        let mut buttons = (f.buttons & 0xfc3f_ffff) | simulated;
        for i in 0..2 {
            if f.pads[i].is_some() {
                buttons |= 1 << (30 + i);
            }
            if self.modifiers & (5 << (22 + i)) != 0 {
                let axis = self.routes[0].axes[2 + i];
                for (n, pct) in [(22 + i, axis.threshold), (24 + i, axis.soft_threshold())] {
                    let bit = 1 << n;
                    if self.modifiers & bit != 0
                        && crossed(f.axes[i + 4], pct, self.state.down & bit != 0)
                    {
                        buttons |= bit;
                    }
                }
            }
        }
        buttons
    }

    pub(super) fn seed(&mut self, modifiers: u64, layer: usize, initial: &Frame) -> [Axis; 2] {
        self.state.down = modifiers;
        let axes = &self.routes[layer].axes;
        let activation = axes[6].activation;
        let aim = &mut self.state.aim;
        // Only set modifiers and ungated stick motion survive the Play boundary.
        // Use the pre-Play snapshot so a flick in the first live report counts.
        let mut held = Frame::default();
        for (side, axis) in axes[..2].iter().enumerate() {
            if !matches!(axis.target, Target::Mouse | Target::DPad) {
                let pair = side * 2..side * 2 + 2;
                held.axes[pair.clone()].copy_from_slice(&initial.axes[pair]);
            }
        }
        aim.directions = aim.analog_directions(axes, &held, activation.controller());
        aim.controls = modifiers | aim.directions;
        aim.shortcut_down = activation.matched(aim.controls, self.desktop_down);
        [axes[0], axes[1]]
    }

    /// The first physical sample may arrive several frames after Play starts.
    /// Combine it with the previous report, leaving this report's edges intact.
    pub(super) fn seed_desktop(&mut self, outputs: Outputs) {
        let activation = self.routes[self.state.layer].axes[6].activation;
        let desktop = self
            .desktop_down
            .with_actions(activation.desktop(), outputs);
        let aim = &mut self.state.aim;
        aim.shortcut_down = activation.matched(aim.controls, desktop);
    }

    pub fn project(&mut self, f: &Frame, mut pressed: u64, ms: u64, layer: usize) -> Projected {
        let state = &mut self.state;
        let previous = &self.routes[state.layer];
        let route = &self.routes[layer];
        let axes = &route.axes;
        let switching = state.layer != layer;
        let mut result = Projected::default();
        let dt = state.last_ms.map_or(0, |t| ms.saturating_sub(t));
        if switching {
            state.mouse = Mouse::default();
            state.gyro.suspend(state.gyro.stamp);
            // An inherited shortcut keeps its edge history, including a fresh
            // press that also switches sets. On a new binding, sample the
            // current hold before accepting any new toggle presses.
            if previous.axes[6].target != axes[6].target
                || previous.axes[6].activation != axes[6].activation
            {
                state.aim = Aim {
                    shortcut_down: true,
                    ..Aim::default()
                };
            }
        }
        let mut groups = 0u64;
        let mut sticks = [[0.0; 2]; 2];
        for side in 0..2 {
            let axis = axes[2 + side];
            let old = previous.axes[2 + side];
            let full = 1u64 << (22 + side);
            let soft = 1u64 << (24 + side);
            let mask = full | soft;
            let stages = route.stages[side];
            let changed = switching
                && (old.threshold != axis.threshold
                    || old.soft_threshold() != axis.soft_threshold()
                    || previous.stages[side] != stages);
            if changed {
                state.deep[side] = false;
            }
            let raw = if pressed & full != 0 && self.modifiers & full == 0 {
                32767
            } else {
                f.axes[4 + side].max(0)
            };
            let was_down = if changed { 0 } else { state.down };
            let high = crossed(raw, axis.threshold, was_down & full != 0);
            let low = crossed(
                raw,
                axis.soft_threshold(),
                was_down & soft != 0 || state.deep[side],
            );
            // The full-pull action supersedes the soft action, but a gyro
            // shortcut follows the physical threshold through the entire pull.
            if low && self.modifiers & soft == 0 {
                result.soft_pulls |= soft;
            }
            if low || high {
                groups |= mask;
            }
            if self.modifiers & full == 0 && high {
                pressed |= full;
            }
            let continuous = stages[0].output != 0
                && stages[0] == stages[1]
                && stages[0].mode == Mode::Held
                && self.modifiers & mask == 0;
            if high && !continuous {
                if !state.deep[side] {
                    result.digital.cancel |= soft;
                }
                state.deep[side] = true;
            } else if !low || continuous {
                state.deep[side] = false;
            }
            if self.modifiers & soft == 0 {
                if state.deep[side] {
                    pressed &= !soft;
                } else if low {
                    pressed |= soft;
                }
            }
            // Store physical travel until the digital mapper decides whether a
            // modifier or rapid action owns this trigger on the current frame.
            result.axes[4 + side] = raw;

            let s = axes[side];
            let x = f.axes[side * 2];
            let y = f.axes[side * 2 + 1];
            if switching && s.target == Target::DPad {
                // Preserve only the direction the player was actually holding.
                // A resting stick can fluctuate a few counts around zero.
                let mut prior = s;
                prior.deadzone = prior.deadzone.max(previous.axes[side].deadzone).max(3);
                let [a, b] = [
                    state.previous_sticks[side * 2],
                    state.previous_sticks[side * 2 + 1],
                ];
                result.digital.carried |=
                    directions(prior.vector(normalize(a), normalize(b))) << (40 + side * 4);
            }
            if s.target == Target::Mouse {
                state.mouse.stick(side, s, normalize(x), normalize(y), dt);
            } else if s.target != Target::Off && (x != 0 || y != 0) {
                let v = s.vector(normalize(x), normalize(y));
                match s.target {
                    Target::DPad => pressed |= directions(v) << (40 + side * 4),
                    _ => add_stick(&mut sticks, s.target, v),
                }
            }

            let pad = axes[4 + side];
            if pad.target == Target::Mouse {
                state.mouse.pad(side, pad, f.pads[side], ms);
                // Only a switch to another set might need the held direction.
                if self.routes.len() == 1 {
                    continue;
                }
            }
            if let Some((x, y)) = f.pads[side]
                && x.is_finite()
                && y.is_finite()
            {
                let v = pad.vector(2.0 * x.clamp(0.0, 1.0) - 1.0, 2.0 * y.clamp(0.0, 1.0) - 1.0);
                if pad.target != Target::ClickDPad || pressed & (1 << (21 - side)) != 0 {
                    groups |= directions(v) << (32 + side * 4);
                }
                match pad.target {
                    Target::DPad | Target::ClickDPad => {
                        if pad.target == Target::DPad || pressed & (1 << (21 - side)) != 0 {
                            pressed |= directions(v) << (32 + side * 4);
                        }
                    }
                    _ => add_stick(&mut sticks, pad.target, v),
                }
            }
        }

        result.sticks = sticks;
        result.dt = dt;
        result.digital.pressed = pressed;
        if switching {
            result.digital.carried |= state.active_groups;
        }
        state.active_groups = groups;
        state.previous_sticks.copy_from_slice(&f.axes[..4]);
        state.layer = layer;
        state.down = pressed;
        state.last_ms = Some(ms);
        result
    }

    /// Evaluate mapped keyboard and mouse shortcuts after all bindings for
    /// this report, before rounding the combined sticks or pointer movement.
    pub fn finish(&mut self, f: &Frame, ms: u64, outputs: Outputs, result: &mut Projected) {
        let state = &mut self.state;
        let axes = &self.routes[state.layer].axes;
        let gyro = axes[6];
        let enabled = state
            .aim
            .enabled(axes, f, result, self.desktop_down, outputs);
        result.gyro_enabled = enabled;
        if !enabled {
            state.gyro.suspend(f.gyro_ns);
        } else if let Some(elapsed) = state.gyro.elapsed(f.gyro_ns, ms, result.dt) {
            if gyro.target == Target::Mouse {
                result.gyro_active = state.mouse.gyro(gyro, f.gyro, elapsed);
            } else {
                let v = gyro.vector(
                    -f.gyro[1] / axis::GYRO_REFERENCE,
                    -f.gyro[0] / axis::GYRO_REFERENCE,
                );
                result.gyro_active = v != [0.0; 2];
                add_stick(&mut result.sticks, gyro.target, v);
                state.gyro.mouse_active = false;
            }
        } else {
            state.gyro.mouse_active = false;
        }
        for (out, &v) in result.axes[..4]
            .iter_mut()
            .zip(result.sticks.as_flattened())
        {
            *out = stick_value(v);
        }
        result.motion = state.mouse.drain();
    }

    pub fn travel(&self, engine: &Engine, buttons: u64, axes: &mut [i16; 6]) {
        let config = &self.routes[engine.active_layer()].axes;
        let raw = [axes[4], axes[5]];
        axes[4..].fill(0);
        for (side, value) in raw.into_iter().enumerate() {
            if value == 0 || engine.consumed() & (5 << (22 + side)) != 0 {
                continue;
            }
            let a = config[2 + side];
            let destination = match a.target {
                Target::LeftTrigger => 4,
                Target::RightTrigger => 5,
                _ => continue,
            };
            let action = (destination + 12) as u8;
            if engine.repeats_action(22 + side, action) || engine.repeats_action(24 + side, action)
            {
                continue;
            }
            let scaled =
                if a.deadzone == 0 && a.curve == axis::Curve::Linear && a.sensitivity == 100 {
                    value
                } else {
                    stick_value(a.shape(normalize(value)))
                };
            axes[destination] = axes[destination].max(scaled);
        }
        for side in 0..2 {
            if buttons & (1 << (16 + side)) != 0 {
                axes[4 + side] = 32767;
            }
        }
    }
}

/// Translate the first preview's single set of controls once, at load time.
/// Newly edited axes live in the layout, so they can be shared with other PCs.
pub(crate) fn apply_tuning(layout: &mut Layout, tuning: &Tuning) {
    if *tuning == Tuning::default() || !tuning.valid() {
        return;
    }
    for i in 0..axis::N {
        let mut a = layout.axis(0, i);
        match i {
            0 | 1 => {
                a.deadzone = tuning.deadzone;
                a.sensitivity = tuning.sensitivity;
                if i == 1 {
                    a.invert_y = tuning.invert_y;
                }
            }
            2 | 3 => {
                a.threshold = tuning.full;
                a.soft = tuning.soft;
            }
            4 if tuning.pads => {
                a.target = Target::DPad;
                for k in 0..4 {
                    if layout.digital(0, 32 + k).output == 0 {
                        layout.set_digital(
                            0,
                            32 + k,
                            Binding {
                                output: 12 + k as u8,
                                ..Binding::default()
                            },
                        );
                    }
                }
            }
            5 if tuning.pads => {
                a.target = Target::RightStick;
                a.invert_y = tuning.invert_y;
            }
            6 if tuning.gyro > 0 => {
                a.target = Target::RightStick;
                a.sensitivity = tuning.gyro;
                a.invert_y = tuning.invert_y;
            }
            _ => continue,
        }
        let _ = layout.set_axis(0, i, a);
    }
}
