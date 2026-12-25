//! Standalone digital input mapping engine.
//!
//! Maps a 64-bit input bitmask to portable Xbox, keyboard, mouse and editor actions
//! across a base layer and zero or more shortcut-activated layers.

use crate::actions::Outputs;

const DEFAULT_DELAY_MS: u64 = 250;
const DEFAULT_RATE_HZ: u8 = 10;
const PULSE_WIDTH_MS: u64 = 40;
const SHORT_PULSE_MS: u64 = 45;

#[derive(Copy, Clone, Debug, Eq, PartialEq, Default)]
pub enum Mode {
    #[default]
    Held,
    Toggle,
    Rapid,
    RapidToggle,
    Tap,
    Long,
    Double,
    Press,
    Release,
    PressRelease,
}

impl Mode {
    #[inline]
    const fn is_rapid(self) -> bool {
        matches!(self, Mode::Rapid | Mode::RapidToggle)
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct Binding {
    pub output: u8,
    pub also: u8,
    pub mode: Mode,
    pub rate: u8,
    pub delay_ms: u16,
}

impl Default for Binding {
    fn default() -> Self {
        Self {
            output: 0,
            also: 0,
            mode: Mode::Held,
            rate: 0,
            delay_ms: 0,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Layer {
    pub shortcut: u64,
    pub hold_ms: u16,
    pub toggle: bool,
    pub bindings: [Binding; 64],
}

#[derive(Copy, Clone, Debug)]
struct ButtonState {
    out_mask: Outputs,
    mode: Mode,
    rate_hz: u8,
    delay_ms: u64,
    pulse: u8,
    down: bool,
    inherited: bool,
    active: bool,
    pressed: bool,
    next: Option<u64>,
    started: Option<u64>,
    rapid_step: u64,
}

impl ButtonState {
    fn from_binding(b: Binding) -> Self {
        let delay_ms = match b.mode {
            Mode::Tap | Mode::Long | Mode::Double => {
                if b.delay_ms == 0 {
                    DEFAULT_DELAY_MS
                } else {
                    u64::from(b.delay_ms)
                }
            }
            _ => 0,
        };
        let rate_hz = if b.mode.is_rapid() {
            if b.rate == 0 { DEFAULT_RATE_HZ } else { b.rate }
        } else {
            0
        };
        Self {
            out_mask: Outputs::pair(b.output, b.also),
            mode: b.mode,
            rate_hz,
            delay_ms,
            pulse: 0,
            down: false,
            inherited: false,
            active: false,
            pressed: false,
            next: None,
            started: None,
            rapid_step: 0,
        }
    }
}

#[derive(Copy, Clone, Debug)]
struct SwitchState {
    mask: u64,
    hold_ms: u64,
    toggle: bool,
    due: Option<u64>,
    activated: Option<u64>,
    armed: bool,
}

pub struct Engine {
    buttons: [ButtonState; 64],
    layouts: Vec<[ButtonState; 64]>,
    switches: Vec<SwitchState>,
    modifier_mask: u64,
    consumed: u64,
    latch: usize,
    short_pulses: u64,
    pulse_end: [Option<u64>; 64],
    held: u64,
    report_buttons: u64,
    active_layer: usize,
    restoring: bool,
    rapid_count: u64,
    emitted: Outputs,
    pub(crate) app_presses: u64,
    repeating: Outputs,
    rates: u32,
}

/// Analog positions are evaluated once against the destination set. The
/// cancellation mask distinguishes crossing a deep pull from letting go.
#[derive(Copy, Clone, Default)]
pub(crate) struct Derived {
    pub pressed: u64,
    pub cancel: u64,
    pub carried: u64,
}

impl Engine {
    pub fn new(base: [Binding; 64], layers: Vec<Layer>) -> Self {
        let mut layouts = Vec::with_capacity(layers.len() + 1);
        layouts.push(compile_layout(&base));

        let mut switches = Vec::with_capacity(layers.len());
        let mut modifier_mask = 0u64;
        for layer in layers {
            layouts.push(compile_layout(&layer.bindings));
            if layer.shortcut != 0 {
                modifier_mask |= layer.shortcut;
            }
            switches.push(SwitchState {
                mask: layer.shortcut,
                hold_ms: u64::from(layer.hold_ms),
                toggle: layer.toggle,
                due: None,
                activated: None,
                armed: false,
            });
        }

        let buttons = layouts[0];
        Self {
            buttons,
            layouts,
            switches,
            modifier_mask,
            consumed: 0,
            latch: 0,
            short_pulses: 0,
            pulse_end: [None; 64],
            held: 0,
            report_buttons: 0,
            active_layer: 0,
            restoring: false,
            rapid_count: 0,
            emitted: Outputs::default(),
            app_presses: 0,
            repeating: Outputs::default(),
            rates: 0,
        }
    }

    pub fn active_layer(&self) -> usize {
        self.active_layer
    }

    pub fn rapid_count(&self) -> u64 {
        self.rapid_count
    }

    pub fn repeating_outputs(&self) -> u64 {
        self.repeating.low()
    }
    pub fn outputs(&self) -> Outputs {
        self.emitted
    }
    pub fn repeating(&self) -> Outputs {
        self.repeating
    }

    /// One bit per active frequency. Multiple rates remain distinguishable in Test.
    pub fn rates(&self) -> u32 {
        self.rates
    }

    pub fn update(&mut self, pressed: u64, now_ms: u64) -> u64 {
        self.update_projected(pressed, now_ms, |_| Derived {
            pressed,
            ..Default::default()
        })
    }

    pub(crate) fn modifier_mask(&self) -> u64 {
        self.modifier_mask
    }
    /// Seed an otherwise fresh engine at resume. An existing hold can keep
    /// a momentary set active, but cannot latch a toggle or produce a tap.
    pub(crate) fn restore_modifiers(&mut self, held: u64, now_ms: u64) -> usize {
        self.held = held & self.modifier_mask;
        self.consumed = self.held;
        for s in &mut self.switches {
            if !s.toggle && s.mask != 0 && self.held & s.mask == s.mask {
                s.armed = true;
                s.due = Some(now_ms.saturating_add(s.hold_ms));
            }
        }
        self.expire_switches(now_ms);
        self.next_layer()
    }

    pub(crate) fn consumed(&self) -> u64 {
        self.held & self.consumed
    }
    pub(crate) fn repeats_action(&self, source: usize, action: u8) -> bool {
        let b = &self.buttons[source];
        b.active && b.mode.is_rapid() && b.out_mask.contains(action)
    }

    pub(crate) fn update_projected(
        &mut self,
        pressed: u64,
        now_ms: u64,
        project: impl FnOnce(usize) -> Derived,
    ) -> u64 {
        self.app_presses = 0;
        // Expire pending switches and short pulses first so a release arriving
        // at the exact hold deadline still consumes the modifier.
        self.expire_switches(now_ms);

        // Batch all modifier edges for this frame before evaluating switches so
        // simultaneous chord buttons are evaluated together regardless of bit
        // index or layer order.
        let changed_mods = (self.held ^ pressed) & self.modifier_mask;
        let released_mods = self.held & !pressed & self.modifier_mask;
        if changed_mods != 0 {
            let pressed_mods = !self.held & pressed & self.modifier_mask;
            self.held = (self.held & !self.modifier_mask) | (pressed & self.modifier_mask);

            let mut pbits = pressed_mods;
            while pbits != 0 {
                let i = pbits.trailing_zeros() as usize;
                let bit = 1u64 << i;
                pbits &= pbits - 1;
                self.consumed &= !bit;
                if (self.short_pulses & bit) != 0 {
                    self.drive(i, false, now_ms);
                    self.short_pulses &= !bit;
                    self.pulse_end[i] = None;
                }
            }

            for s in &mut self.switches {
                if s.mask == 0 || (s.mask & changed_mods) == 0 {
                    continue;
                }
                if (self.held & s.mask) == s.mask {
                    s.armed = true;
                    s.due = Some(now_ms.saturating_add(s.hold_ms));
                    s.activated = None;
                } else {
                    s.armed = false;
                    s.due = None;
                    s.activated = None;
                }
            }

            self.expire_switches(now_ms);
        }

        let layer = self.next_layer();
        let projection = project(layer);
        let pressed = projection.pressed & !self.modifier_mask;

        if layer != self.active_layer {
            // Drop simultaneous releases before restoring existing holds. A stick
            // deflection may now be a D-pad input which was absent in the old set.
            self.held =
                (self.held & self.modifier_mask) | (pressed & (self.held | projection.carried));
            self.switch_to(layer, now_ms);
        } else {
            let mut cancel = projection.cancel & !self.modifier_mask;
            self.held &= !cancel;
            self.report_buttons &= !cancel;
            while cancel != 0 {
                let i = cancel.trailing_zeros() as usize;
                cancel &= cancel - 1;
                self.buttons[i] = self.layouts[layer][i];
            }
            let mut releases = self.held & !pressed & !self.modifier_mask;
            while releases != 0 {
                let i = releases.trailing_zeros() as usize;
                releases &= releases - 1;
                self.held &= !(1 << i);
                self.drive(i, false, now_ms);
            }
        }

        // A short press that did not activate a layer remains a normal tap.
        let mut rbits = released_mods & !self.consumed;
        while rbits != 0 {
            let i = rbits.trailing_zeros() as usize;
            let bit = 1u64 << i;
            rbits &= rbits - 1;
            self.drive(i, true, now_ms);
            self.short_pulses |= bit;
            self.pulse_end[i] = Some(now_ms.saturating_add(SHORT_PULSE_MS));
        }

        let pressed_normal = (!self.held & pressed) & !self.modifier_mask;
        let mut bits = pressed_normal;
        while bits != 0 {
            let i = bits.trailing_zeros() as usize;
            let bit = 1u64 << i;
            bits &= bits - 1;
            self.held |= bit;
            self.drive(i, true, now_ms);
        }

        self.evaluate_outputs(now_ms)
    }

    fn expire_switches(&mut self, now_ms: u64) {
        if !self.switches.is_empty() {
            let len = self.switches.len();
            for j in 0..len {
                if !self.switches[j].armed || self.switches[j].mask == 0 {
                    continue;
                }
                if let Some(due_ms) = self.switches[j].due {
                    if now_ms < due_ms {
                        continue;
                    }
                    // An overlapping superset chord wins over a pending subset hold.
                    let s_mask = self.switches[j].mask;
                    let s_ones = s_mask.count_ones();
                    let mut superseded = false;
                    for other in &self.switches {
                        if other.armed
                            && other.mask != s_mask
                            && (other.mask & s_mask) == s_mask
                            && other.mask.count_ones() > s_ones
                        {
                            superseded = true;
                            break;
                        }
                    }
                    if superseded {
                        self.switches[j].armed = false;
                        self.switches[j].due = None;
                        continue;
                    }
                    self.switches[j].activated = Some(due_ms);
                    self.switches[j].due = None;
                    self.consumed |= s_mask;
                    if self.switches[j].toggle {
                        if self.latch == j + 1 {
                            self.latch = 0;
                        } else {
                            self.latch = j + 1;
                        }
                    }
                }
            }
        }

        let mut pulses = self.short_pulses;
        while pulses != 0 {
            let i = pulses.trailing_zeros() as usize;
            let bit = 1u64 << i;
            pulses &= pulses - 1;
            if let Some(end_ms) = self.pulse_end[i]
                && now_ms < end_ms
            {
                continue;
            }
            self.drive(i, false, now_ms);
            self.short_pulses &= !bit;
            self.pulse_end[i] = None;
        }
    }

    fn next_layer(&self) -> usize {
        if self.switches.is_empty() {
            return 0;
        }
        let mut held_layer: usize = 0;
        let mut latest_act: u64 = 0;

        for (j, s) in self.switches.iter().enumerate() {
            if !s.armed || s.mask == 0 || s.toggle {
                continue;
            }
            if let Some(act) = s.activated {
                let wins = held_layer == 0
                    || act > latest_act
                    || (act == latest_act
                        && s.mask.count_ones() >= self.switches[held_layer - 1].mask.count_ones());
                if wins {
                    held_layer = j + 1;
                    latest_act = act;
                }
            }
        }

        if held_layer == 0 {
            held_layer = self.latch;
        }
        held_layer
    }

    fn switch_to(&mut self, index: usize, now_ms: u64) {
        let held = self.held & !self.modifier_mask;
        self.active_layer = index;
        self.short_pulses = 0;
        self.pulse_end = [None; 64];
        self.report_buttons = 0;
        self.buttons = self.layouts[index];

        self.restoring = true;
        let mut bits = held;
        while bits != 0 {
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            self.drive(i, true, now_ms);
        }
        self.restoring = false;
    }

    fn drive(&mut self, i: usize, down: bool, now_ms: u64) {
        let b = &mut self.buttons[i];
        if down == b.down {
            return;
        }
        b.down = down;
        if b.out_mask.is_empty() {
            return;
        }
        if !down && b.inherited {
            b.inherited = false;
            return;
        }
        // A held input carried across a layer change is not a fresh press
        // for toggles, taps, or edge-triggered / host actions.
        if self.restoring
            && (!matches!(b.mode, Mode::Held | Mode::Rapid)
                || b.out_mask.contains(crate::actions::EDITOR)
                || b.out_mask.contains(crate::actions::TOGGLE_OSK)
                || b.out_mask.contains(crate::actions::OPEN_APP)
                || b.out_mask.contains(crate::actions::OPEN_BIG_PICTURE))
        {
            b.inherited = true;
            return;
        }

        // Preserve the physical edge before outputs from different buttons merge.
        if down && b.out_mask.contains(crate::actions::OPEN_APP) {
            self.app_presses |= 1u64 << i;
        }
        self.report_buttons |= 1u64 << i;
        match b.mode {
            Mode::Press | Mode::Release | Mode::PressRelease => {
                if b.mode == Mode::PressRelease || (b.mode == Mode::Press) == down {
                    b.pressed = true;
                    b.next = Some(now_ms.saturating_add(PULSE_WIDTH_MS));
                }
            }
            Mode::Double => {
                if down {
                    let width = double_pulse_width(b.delay_ms);
                    b.pulse = 1;
                    b.pressed = true;
                    b.next = Some(now_ms.saturating_add(width));
                }
            }
            Mode::Tap => {
                if down {
                    b.started = Some(now_ms);
                } else {
                    if let Some(started) = b.started
                        && now_ms.saturating_sub(started) <= b.delay_ms
                    {
                        b.pressed = true;
                        b.next = Some(now_ms.saturating_add(PULSE_WIDTH_MS));
                    }
                    b.started = None;
                }
            }
            Mode::Long => {
                b.pressed = false;
                b.next = if down {
                    Some(now_ms.saturating_add(b.delay_ms))
                } else {
                    None
                };
            }
            Mode::Held | Mode::Rapid => {
                b.active = down;
                b.pressed = b.active;
                b.next = None;
                b.rapid_step = 0;
                if b.active && b.rate_hz > 0 {
                    b.started = Some(now_ms);
                    self.rapid_count = self.rapid_count.saturating_add(1);
                } else {
                    b.started = None;
                }
            }
            Mode::Toggle | Mode::RapidToggle => {
                if !down {
                    return;
                }
                b.active = !b.active;
                b.pressed = b.active;
                b.next = None;
                b.rapid_step = 0;
                if b.active && b.rate_hz > 0 {
                    b.started = Some(now_ms);
                    self.rapid_count = self.rapid_count.saturating_add(1);
                } else {
                    b.started = None;
                }
            }
        }
    }

    fn evaluate_outputs(&mut self, now_ms: u64) -> u64 {
        let mut out = Outputs::default();
        self.repeating = Outputs::default();
        self.rates = 0;
        let mut pending = self.report_buttons;
        while pending != 0 {
            let i = pending.trailing_zeros() as usize;
            let bit = 1u64 << i;
            pending &= pending - 1;

            let b = &mut self.buttons[i];
            match b.mode {
                Mode::Double => {
                    let width = double_pulse_width(b.delay_ms);
                    while let Some(next_ms) = b.next {
                        if now_ms < next_ms {
                            break;
                        }
                        match b.pulse {
                            1 => {
                                b.pressed = false;
                                b.next =
                                    Some(next_ms.saturating_add(b.delay_ms.saturating_sub(width)));
                            }
                            2 => {
                                b.pressed = true;
                                b.next = Some(next_ms.saturating_add(width));
                            }
                            _ => {
                                b.pressed = false;
                                b.next = None;
                            }
                        }
                        b.pulse = b.pulse.saturating_add(1);
                    }
                }
                Mode::Tap | Mode::Press | Mode::Release | Mode::PressRelease => {
                    if let Some(next_ms) = b.next
                        && now_ms >= next_ms
                    {
                        b.pressed = false;
                        b.next = None;
                    }
                }
                Mode::Long => {
                    if let Some(next_ms) = b.next
                        && now_ms >= next_ms
                    {
                        b.pressed = b.down;
                        b.next = None;
                    }
                }
                Mode::Rapid | Mode::RapidToggle => {
                    if b.active
                        && b.rate_hz > 0
                        && let Some(origin) = b.started
                    {
                        let dt = now_ms.saturating_sub(origin);
                        let step = ((u128::from(dt) * u128::from(b.rate_hz)) / 500) as u64;
                        if step > b.rapid_step {
                            let rising = (step / 2) - (b.rapid_step / 2);
                            self.rapid_count = self.rapid_count.saturating_add(rising);
                            b.rapid_step = step;
                            b.pressed = (step & 1) == 0;
                        }
                    }
                }
                Mode::Held | Mode::Toggle => {}
            }

            if b.mode.is_rapid() && b.active {
                self.repeating |= b.out_mask;
                self.rates |= 1u32.checked_shl(u32::from(b.rate_hz)).unwrap_or(0);
            }
            if b.pressed {
                out |= b.out_mask;
            } else if !b.active && b.next.is_none() {
                self.report_buttons &= !bit;
            }
        }
        self.emitted = out;
        out.low()
    }
}

fn compile_layout(bindings: &[Binding; 64]) -> [ButtonState; 64] {
    std::array::from_fn(|i| ButtonState::from_binding(bindings[i]))
}

#[inline]
const fn double_pulse_width(delay_ms: u64) -> u64 {
    // A 51 ms double press has a 25.5 ms pulse. At integer timestamps
    // it stays down at 25 ms and goes up on the first poll at or after 26.
    let half = delay_ms.div_ceil(2);
    let clamped = if half > PULSE_WIDTH_MS {
        PULSE_WIDTH_MS
    } else {
        half
    };
    if clamped == 0 { 1 } else { clamped }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn bit(i: usize) -> u64 {
        1u64 << i
    }

    fn empty_bindings() -> [Binding; 64] {
        [Binding::default(); 64]
    }

    fn b_held(output: u8) -> Binding {
        Binding {
            output,
            mode: Mode::Held,
            ..Binding::default()
        }
    }

    #[test]
    fn held_and_also_and_off() {
        let mut base = empty_bindings();
        base[0] = Binding {
            output: 1,
            also: 2,
            mode: Mode::Held,
            ..Binding::default()
        };
        base[1] = Binding::default(); // Off
        base[2] = Binding {
            output: 255, // unknown action, treated as Off
            also: 63,
            mode: Mode::Held,
            ..Binding::default()
        };

        let mut e = Engine::new(base, Vec::new());
        assert_eq!(e.active_layer(), 0);
        assert_eq!(e.update(bit(0) | bit(1), 0), bit(1) | bit(2));
        assert_eq!(e.update(bit(2), 10), bit(63));
        assert_eq!(e.update(0, 20), 0);
    }

    #[test]
    fn toggle_mode() {
        let mut base = empty_bindings();
        base[0] = Binding {
            output: 5,
            mode: Mode::Toggle,
            ..Binding::default()
        };
        let mut e = Engine::new(base, Vec::new());

        assert_eq!(e.update(bit(0), 0), bit(5));
        assert_eq!(e.update(0, 10), bit(5));
        assert_eq!(e.update(bit(0), 20), 0);
        assert_eq!(e.update(0, 30), 0);
    }

    #[test]
    fn rapid_and_rapid_count() {
        let mut base = empty_bindings();
        base[0] = Binding {
            output: 3,
            mode: Mode::Rapid,
            rate: 10, // 50ms half-period
            ..Binding::default()
        };
        let mut e = Engine::new(base, Vec::new());

        assert_eq!(e.update(bit(0), 0), bit(3));
        assert_eq!(e.rapid_count(), 1);
        assert_eq!(e.update(bit(0), 49), bit(3));
        assert_eq!(e.rapid_count(), 1);
        assert_eq!(e.update(bit(0), 50), 0);
        assert_eq!(e.rapid_count(), 1);
        assert_eq!(e.update(bit(0), 100), bit(3));
        assert_eq!(e.rapid_count(), 2);
        // Jump across two full cycles (150 OFF, 200 ON, 250 OFF, 300 ON).
        assert_eq!(e.update(bit(0), 300), bit(3));
        assert_eq!(e.rapid_count(), 4);
        // Release stops output cleanly and preserves rapid_count.
        assert_eq!(e.update(0, 310), 0);
        assert_eq!(e.update(0, 400), 0);
        assert_eq!(e.rapid_count(), 4);
    }

    #[test]
    fn rapid_toggle_and_default_rate() {
        let mut base = empty_bindings();
        base[0] = Binding {
            output: 4,
            mode: Mode::RapidToggle,
            rate: 0, // defaults to 10 Hz (50ms half-period)
            ..Binding::default()
        };
        let mut e = Engine::new(base, Vec::new());

        assert_eq!(e.update(bit(0), 0), bit(4));
        assert_eq!(e.update(0, 10), bit(4));
        assert_eq!(e.update(0, 50), 0);
        assert_eq!(e.update(0, 100), bit(4));
        assert_eq!(e.rapid_count(), 2);
        // Toggle off.
        assert_eq!(e.update(bit(0), 120), 0);
        assert_eq!(e.update(0, 200), 0);
    }

    #[test]
    fn tap_and_long_modes() {
        let mut base = empty_bindings();
        base[0] = Binding {
            output: 10,
            mode: Mode::Tap,
            delay_ms: 0, // defaults to 250ms
            ..Binding::default()
        };
        base[1] = Binding {
            output: 11,
            mode: Mode::Long,
            delay_ms: 200,
            ..Binding::default()
        };
        let mut e = Engine::new(base, Vec::new());

        // Short tap fires 40ms pulse on release.
        assert_eq!(e.update(bit(0), 0), 0);
        assert_eq!(e.update(0, 100), bit(10));
        assert_eq!(e.update(0, 139), bit(10));
        assert_eq!(e.update(0, 140), 0);

        // Held longer than 250ms does not fire tap.
        assert_eq!(e.update(bit(0), 200), 0);
        assert_eq!(e.update(0, 451), 0);

        // Long press fires only at >= 200ms and stops on release.
        assert_eq!(e.update(bit(1), 500), 0);
        assert_eq!(e.update(bit(1), 699), 0);
        assert_eq!(e.update(bit(1), 700), bit(11));
        assert_eq!(e.update(0, 750), 0);
    }

    #[test]
    fn odd_double_interval_never_releases_early_or_drifts() {
        for delay in 50..=81 {
            let mut base = empty_bindings();
            base[0] = Binding {
                output: 1,
                mode: Mode::Double,
                delay_ms: delay,
                ..Binding::default()
            };
            let mut e = Engine::new(base, Vec::new());
            let interval = u64::from(delay);
            let width = interval.div_ceil(2).min(40);
            assert_eq!(e.update(bit(0), 0), bit(1));
            assert_eq!(e.update(0, width - 1), bit(1));
            // Visiting the first release slightly late must not move the next pulse.
            assert_eq!(e.update(0, width + 2), 0);
            assert_eq!(e.update(0, interval - 1), 0);
            assert_eq!(e.update(0, interval), bit(1));
            assert_eq!(e.update(0, interval + width - 1), bit(1));
            assert_eq!(e.update(0, interval + width), 0);
        }
    }

    #[test]
    fn double_press_release_and_edges() {
        let mut base = empty_bindings();
        base[0] = Binding {
            output: 1,
            also: 2,
            mode: Mode::Double,
            delay_ms: 120, // width=40, gap=80, second=40
            ..Binding::default()
        };
        base[1] = Binding {
            output: 3,
            mode: Mode::Press,
            ..Binding::default()
        };
        base[2] = Binding {
            output: 4,
            mode: Mode::Release,
            ..Binding::default()
        };
        base[3] = Binding {
            output: 5,
            mode: Mode::PressRelease,
            ..Binding::default()
        };
        let mut e = Engine::new(base, Vec::new());

        // Double tap sequence.
        assert_eq!(e.update(bit(0), 0), bit(1) | bit(2));
        assert_eq!(e.update(0, 39), bit(1) | bit(2));
        assert_eq!(e.update(0, 40), 0);
        assert_eq!(e.update(0, 119), 0);
        assert_eq!(e.update(0, 120), bit(1) | bit(2));
        assert_eq!(e.update(0, 159), bit(1) | bit(2));
        assert_eq!(e.update(0, 160), 0);

        // Large jump past a double tap must not leave a late phantom pulse.
        assert_eq!(e.update(bit(0), 200), bit(1) | bit(2));
        assert_eq!(e.update(0, 1000), 0);
        assert_eq!(e.update(0, 1200), 0);

        // Press, Release, PressRelease.
        assert_eq!(e.update(bit(1) | bit(2) | bit(3), 2000), bit(3) | bit(5));
        assert_eq!(e.update(bit(1) | bit(2) | bit(3), 2040), 0);
        assert_eq!(e.update(0, 2100), bit(4) | bit(5));
        assert_eq!(e.update(0, 2140), 0);
    }

    #[test]
    fn momentary_layer_transitions_and_resets() {
        let mut base = empty_bindings();
        base[0] = b_held(1); // up
        base[1] = b_held(2); // right
        base[4] = b_held(10); // lb (modifier)

        let mut layer1 = base;
        layer1[0] = Binding {
            output: 1,
            mode: Mode::Rapid,
            rate: 10,
            ..Binding::default()
        };
        layer1[1] = Binding {
            output: 3,
            mode: Mode::RapidToggle,
            rate: 10,
            ..Binding::default()
        };

        let mut e = Engine::new(
            base,
            vec![Layer {
                shortcut: bit(4),
                hold_ms: 0,
                toggle: false,
                bindings: layer1,
            }],
        );

        // Held inputs enter momentary layer: Held -> Rapid activates, RapidToggle does not phantom-latch.
        assert_eq!(e.update(bit(0) | bit(1), 0), bit(1) | bit(2));
        assert_eq!(e.update(bit(0) | bit(1) | bit(4), 10), bit(1));
        assert_eq!(e.active_layer(), 1);
        assert_eq!(e.update(bit(0) | bit(1) | bit(4), 60), 0); // Rapid OFF-phase

        // Release modifier during OFF-phase restores Base held bindings with no LB short pulse.
        assert_eq!(e.update(bit(0) | bit(1), 60), bit(1) | bit(2));
        assert_eq!(e.active_layer(), 0);

        // Fresh press of RapidToggle inside layer 1 latches, then clears cleanly on exit.
        assert_eq!(e.update(bit(4), 100), 0);
        assert_eq!(e.update(bit(4) | bit(1), 110), bit(3));
        assert_eq!(e.update(bit(4), 120), bit(3));
        assert_eq!(e.update(bit(4), 160), 0);
        assert_eq!(e.update(bit(4), 210), bit(3));
        assert_eq!(e.update(0, 220), 0);
        assert_eq!(e.active_layer(), 0);
        assert_eq!(e.update(0, 300), 0); // no stuck rapid toggle
    }

    #[test]
    fn delayed_short_tap_repress_and_exact_boundary() {
        let mut base = empty_bindings();
        base[0] = b_held(1);
        base[4] = b_held(10); // lb

        let mut layer1 = base;
        layer1[0] = Binding {
            output: 2,
            mode: Mode::Rapid,
            rate: 20, // 25ms half-period
            ..Binding::default()
        };

        let mut e = Engine::new(
            base,
            vec![Layer {
                shortcut: bit(4),
                hold_ms: 200,
                toggle: false,
                bindings: layer1,
            }],
        );

        // Press LB at t=0, release at t=100 -> 45ms short pulse of LB (bit 10).
        assert_eq!(e.update(bit(0) | bit(4), 0), bit(1));
        assert_eq!(e.active_layer(), 0);
        assert_eq!(e.update(bit(0) | bit(4), 100), bit(1));
        assert_eq!(e.update(bit(0), 100), bit(1) | bit(10));

        // Re-press LB during short pulse at t=120 -> cancels old pulse and arms fresh 200ms delay.
        assert_eq!(e.update(bit(0) | bit(4), 120), bit(1));
        assert_eq!(e.update(bit(0) | bit(4), 319), bit(1));
        assert_eq!(e.active_layer(), 0);

        // At t=320 (exact 200ms) layer activates and converts held bit(0) to Rapid output 2.
        assert_eq!(e.update(bit(0) | bit(4), 320), bit(2));
        assert_eq!(e.active_layer(), 1);
        assert_eq!(e.update(bit(0) | bit(4), 345), 0);

        // Release LB -> restores Base without short pulse.
        assert_eq!(e.update(bit(0), 350), bit(1));
        assert_eq!(e.active_layer(), 0);

        // Releasing LB at exact 200ms deadline consumes LB with no short pulse.
        assert_eq!(e.update(bit(0) | bit(4), 400), bit(1));
        assert_eq!(e.update(bit(0), 600), bit(1));
        assert_eq!(e.active_layer(), 0);
    }

    #[test]
    fn toggle_latch_and_momentary_override() {
        let mut base = empty_bindings();
        base[0] = b_held(1);
        base[4] = b_held(10); // latch modifier
        base[5] = b_held(11); // momentary modifier

        let mut latched = base;
        latched[0] = b_held(2);
        let mut momentary = base;
        momentary[0] = b_held(3);

        let mut e = Engine::new(
            base,
            vec![
                Layer {
                    shortcut: bit(4),
                    hold_ms: 300,
                    toggle: true,
                    bindings: latched,
                },
                Layer {
                    shortcut: bit(5),
                    hold_ms: 0,
                    toggle: false,
                    bindings: momentary,
                },
            ],
        );

        // Short tap of latch modifier emits 45ms tap and stays in Base.
        assert_eq!(e.update(bit(4), 0), 0);
        assert_eq!(e.update(0, 100), bit(10));
        assert_eq!(e.update(0, 145), 0);
        assert_eq!(e.active_layer(), 0);

        // Hold 300ms latches Layer 1 on; stays active after release.
        assert_eq!(e.update(bit(4), 200), 0);
        assert_eq!(e.update(bit(4), 499), 0);
        assert_eq!(e.active_layer(), 0);
        assert_eq!(e.update(bit(4), 500), 0);
        assert_eq!(e.active_layer(), 1);
        assert_eq!(e.update(0, 600), 0);
        assert_eq!(e.active_layer(), 1);
        assert_eq!(e.update(bit(0), 610), bit(2));

        // Momentary Layer 2 overrides latched Layer 1 and returns to Layer 1 on release.
        assert_eq!(e.update(bit(0) | bit(5), 620), bit(3));
        assert_eq!(e.active_layer(), 2);
        assert_eq!(e.update(bit(0), 630), bit(2));
        assert_eq!(e.active_layer(), 1);

        // Hold latch modifier 300ms again unlatches back to Base without tap.
        assert_eq!(e.update(bit(4), 700), 0);
        assert_eq!(e.update(bit(4), 1000), 0);
        assert_eq!(e.active_layer(), 0);
        assert_eq!(e.update(0, 1050), 0);
        assert_eq!(e.active_layer(), 0);
    }

    #[test]
    fn chord_priority_and_overlapping_holds() {
        let mut base = empty_bindings();
        base[0] = b_held(1);
        base[4] = b_held(10); // lb
        base[5] = b_held(11); // rb
        base[6] = b_held(12); // l4

        let mut single_b = base;
        single_b[0] = b_held(2);
        let mut chord_b = base;
        chord_b[0] = b_held(3);

        // Delayed chord beats delayed single hold regardless of layer order.
        for chord_first in [true, false] {
            let single = Layer {
                shortcut: bit(4),
                hold_ms: 200,
                toggle: false,
                bindings: single_b,
            };
            let chord = Layer {
                shortcut: bit(4) | bit(5),
                hold_ms: 200,
                toggle: false,
                bindings: chord_b,
            };
            let (layers, want_chord) = if chord_first {
                (vec![chord, single], 1)
            } else {
                (vec![single, chord], 2)
            };
            let mut e = Engine::new(base, layers);
            assert_eq!(e.update(bit(0) | bit(4) | bit(5), 0), bit(1));
            assert_eq!(e.update(bit(0) | bit(4) | bit(5), 200), bit(3));
            assert_eq!(e.active_layer(), want_chord);
            // Releasing both chord buttons returns cleanly to Base with no short taps.
            assert_eq!(e.update(bit(0), 250), bit(1));
            assert_eq!(e.active_layer(), 0);
        }

        // Instant chord beats instant single hold regardless of layer order.
        for chord_first in [true, false] {
            let single = Layer {
                shortcut: bit(4),
                hold_ms: 0,
                toggle: false,
                bindings: single_b,
            };
            let chord = Layer {
                shortcut: bit(4) | bit(5),
                hold_ms: 0,
                toggle: false,
                bindings: chord_b,
            };
            let (layers, want_chord) = if chord_first {
                (vec![chord, single], 1)
            } else {
                (vec![single, chord], 2)
            };
            let mut e = Engine::new(base, layers);
            assert_eq!(e.update(bit(0) | bit(4) | bit(5), 0), bit(3));
            assert_eq!(e.active_layer(), want_chord);
        }

        // Overlapping independent holds: most recently activated wins, releasing falls back.
        let mut e = Engine::new(
            base,
            vec![
                Layer {
                    shortcut: bit(4),
                    hold_ms: 0,
                    toggle: false,
                    bindings: single_b,
                },
                Layer {
                    shortcut: bit(6),
                    hold_ms: 0,
                    toggle: false,
                    bindings: chord_b,
                },
            ],
        );
        assert_eq!(e.update(bit(0) | bit(4), 10), bit(2));
        assert_eq!(e.active_layer(), 1);
        assert_eq!(e.update(bit(0) | bit(4) | bit(6), 30), bit(3));
        assert_eq!(e.active_layer(), 2);
        assert_eq!(e.update(bit(0) | bit(4), 50), bit(2));
        assert_eq!(e.active_layer(), 1);
        assert_eq!(e.update(bit(0), 70), bit(1));
        assert_eq!(e.active_layer(), 0);
    }

    #[test]
    fn zero_shortcut_layer_is_ignored() {
        let mut base = empty_bindings();
        base[0] = b_held(1);
        let mut layer = empty_bindings();
        layer[0] = b_held(2);

        let mut e = Engine::new(
            base,
            vec![Layer {
                shortcut: 0,
                hold_ms: 0,
                toggle: false,
                bindings: layer,
            }],
        );
        assert_eq!(e.update(bit(0), 0), bit(1));
        assert_eq!(e.active_layer(), 0);
    }

    #[test]
    fn rapid_fractional_rates_exact_boundaries_across_minutes() {
        // 15 Hz: half-period = 500/15 = 33.333... ms, exact at 100ms (step 3) and 200ms (step 6).
        // 19 Hz: half-period = 500/19 = 26.315... ms, exact at 1000ms (step 38).
        // 24 Hz: half-period = 500/24 = 20.833... ms, exact at 125ms (step 6) and 250ms (step 12).
        for &(rate, off1, on2, exact_ms, exact_on) in &[
            (15u8, 34u64, 67u64, 100u64, false),
            (19u8, 27u64, 53u64, 1000u64, true),
            (24u8, 21u64, 42u64, 125u64, true),
        ] {
            let mut base = empty_bindings();
            base[0] = Binding {
                output: 3,
                mode: Mode::Rapid,
                rate,
                ..Binding::default()
            };
            let mut e = Engine::new(base, Vec::new());

            assert_eq!(e.update(bit(0), 0), bit(3));
            assert_eq!(e.rapid_count(), 1);
            assert_eq!(e.update(bit(0), off1 - 1), bit(3));
            assert_eq!(e.update(bit(0), off1), 0);
            assert_eq!(e.rapid_count(), 1);
            assert_eq!(e.update(bit(0), on2 - 1), 0);
            assert_eq!(e.update(bit(0), on2), bit(3));
            assert_eq!(e.rapid_count(), 2);

            // Check exact rational boundary.
            let expected_exact = if exact_on { bit(3) } else { 0 };
            assert_eq!(e.update(bit(0), exact_ms), expected_exact);

            // Verify 1-minute (60_000 ms) and 5-minute (300_000 ms) exact boundaries.
            let r = u64::from(rate);
            assert_eq!(e.update(bit(0), 59_999), 0);
            assert_eq!(e.rapid_count(), r * 60);
            assert_eq!(e.update(bit(0), 60_000), bit(3));
            assert_eq!(e.rapid_count(), r * 60 + 1);

            assert_eq!(e.update(bit(0), 299_999), 0);
            assert_eq!(e.rapid_count(), r * 300);
            assert_eq!(e.update(bit(0), 300_000), bit(3));
            assert_eq!(e.rapid_count(), r * 300 + 1);

            // Compare 1ms-stepped 1-minute run against direct jump: must match identically.
            let mut stepped = Engine::new(base, Vec::new());
            for t in 0..=60_000 {
                let out = stepped.update(bit(0), t);
                let expected_on = (((u128::from(t) * u128::from(rate)) / 500) & 1) == 0;
                assert_eq!(out, if expected_on { bit(3) } else { 0 });
            }
            assert_eq!(stepped.rapid_count(), r * 60 + 1);

            // RapidToggle shares the exact same drift-free timing and cumulative count.
            let mut rt_base = empty_bindings();
            rt_base[0] = Binding {
                output: 4,
                mode: Mode::RapidToggle,
                rate,
                ..Binding::default()
            };
            let mut rt = Engine::new(rt_base, Vec::new());
            assert_eq!(rt.update(bit(0), 1000), bit(4));
            assert_eq!(rt.update(0, 1010), bit(4));
            assert_eq!(rt.update(0, 1000 + 59_999), 0);
            assert_eq!(rt.rapid_count(), r * 60);
            assert_eq!(rt.update(0, 1000 + 60_000), bit(4));
            assert_eq!(rt.rapid_count(), r * 60 + 1);
            // Toggle off and re-enable: rapid_count remains cumulative.
            assert_eq!(rt.update(bit(0), 1000 + 60_010), 0);
            assert_eq!(rt.update(0, 1000 + 60_020), 0);
            assert_eq!(rt.update(bit(0), 1000 + 60_030), bit(4));
            assert_eq!(rt.rapid_count(), r * 60 + 2);
        }
    }

    #[test]
    fn repeating_outputs_steady_across_phases_and_secondary() {
        let mut base = empty_bindings();
        base[0] = Binding {
            output: 1,
            also: 2,
            mode: Mode::Rapid,
            rate: 15,
            ..Binding::default()
        };
        base[1] = Binding {
            output: 3,
            also: 4,
            mode: Mode::RapidToggle,
            rate: 24,
            ..Binding::default()
        };
        base[2] = Binding {
            output: 5,
            also: 6,
            mode: Mode::Held,
            ..Binding::default()
        };
        base[3] = Binding {
            output: 7,
            mode: Mode::Toggle,
            ..Binding::default()
        };

        let mut layer1 = empty_bindings();
        layer1[2] = Binding {
            output: 8,
            also: 9,
            mode: Mode::Rapid,
            rate: 19,
            ..Binding::default()
        };

        let mut e = Engine::new(
            base,
            vec![Layer {
                shortcut: bit(10),
                hold_ms: 0,
                toggle: false,
                bindings: layer1,
            }],
        );

        assert_eq!(e.repeating_outputs(), 0);

        // Held and Toggle outputs are not repeating outputs.
        assert_eq!(e.update(bit(2) | bit(3), 0), bit(5) | bit(6) | bit(7));
        assert_eq!(e.repeating_outputs(), 0);
        // Toggle bit(3) off before checking rapid combinations.
        assert_eq!(e.update(bit(2), 5), bit(5) | bit(6) | bit(7));
        assert_eq!(e.update(bit(2) | bit(3), 6), bit(5) | bit(6));
        assert_eq!(e.repeating_outputs(), 0);

        // Rapid with secondary stays steady across ON and OFF phases.
        assert_eq!(
            e.update(bit(0) | bit(2), 10),
            bit(1) | bit(2) | bit(5) | bit(6)
        );
        assert_eq!(e.repeating_outputs(), bit(1) | bit(2));
        assert_eq!(e.update(bit(0) | bit(2), 44), bit(5) | bit(6)); // OFF phase (10 + 34)
        assert_eq!(e.repeating_outputs(), bit(1) | bit(2));
        assert_eq!(
            e.update(bit(0) | bit(2), 77),
            bit(1) | bit(2) | bit(5) | bit(6)
        ); // ON phase (10 + 67)
        assert_eq!(e.repeating_outputs(), bit(1) | bit(2));

        // Add RapidToggle with secondary: combines both masks across OFF phases.
        assert_eq!(
            e.update(bit(0) | bit(1) | bit(2), 100),
            bit(1) | bit(2) | bit(3) | bit(4) | bit(5) | bit(6)
        );
        assert_eq!(e.repeating_outputs(), bit(1) | bit(2) | bit(3) | bit(4));
        assert_eq!(e.update(bit(2), 121), bit(5) | bit(6)); // bit(0) released, bit(1) in OFF phase (100 + 21)
        assert_eq!(e.repeating_outputs(), bit(3) | bit(4));

        // Layer switch clears old repeating outputs and restores held Rapid on the new layer.
        assert_eq!(e.update(bit(2) | bit(10), 200), bit(8) | bit(9));
        assert_eq!(e.repeating_outputs(), bit(8) | bit(9));
        assert_eq!(e.update(bit(2) | bit(10), 227), 0); // OFF phase at 19 Hz (200 + 27)
        assert_eq!(e.repeating_outputs(), bit(8) | bit(9));

        // Exiting layer clears layer1 rapid output.
        assert_eq!(e.update(bit(2), 230), bit(5) | bit(6));
        assert_eq!(e.repeating_outputs(), 0);
    }

    #[test]
    fn simultaneous_chord_single_fallback_and_ordering() {
        let mut base = empty_bindings();
        base[0] = b_held(1);
        base[4] = b_held(10);
        base[5] = b_held(11);

        let mut single_b = base;
        single_b[0] = Binding {
            output: 2,
            mode: Mode::Rapid,
            rate: 10,
            ..Binding::default()
        };
        let mut chord_b = base;
        chord_b[0] = b_held(3);

        // Simultaneous press of instant chord + instant single must behave identically
        // regardless of layer order AND regardless of whether single is the lower or higher bit.
        for chord_first in [true, false] {
            for single_bit in [bit(4), bit(5)] {
                let other_bit = (bit(4) | bit(5)) ^ single_bit;
                let single = Layer {
                    shortcut: single_bit,
                    hold_ms: 0,
                    toggle: false,
                    bindings: single_b,
                };
                let chord = Layer {
                    shortcut: bit(4) | bit(5),
                    hold_ms: 0,
                    toggle: false,
                    bindings: chord_b,
                };
                let (layers, want_chord) = if chord_first {
                    (vec![chord, single], 1)
                } else {
                    (vec![single, chord], 2)
                };
                let mut e = Engine::new(base, layers);

                assert_eq!(e.update(bit(0), 0), bit(1));
                // Press both chord buttons on the same frame: chord wins without activating single.
                assert_eq!(e.update(bit(0) | bit(4) | bit(5), 10), bit(3));
                assert_eq!(e.active_layer(), want_chord);
                assert_eq!(e.rapid_count(), 0);

                // Releasing the non-single chord button exits chord to Base (single was superseded).
                assert_eq!(e.update(bit(0) | single_bit, 20), bit(1));
                assert_eq!(e.active_layer(), 0);
                // Releasing the remaining chord button emits no short tap because both were consumed.
                assert_eq!(e.update(bit(0), 30), bit(1));
                assert_eq!(e.active_layer(), 0);

                // Sequential hold (single first, then chord) DOES fall back to single when chord releases,
                // but releasing both on the same frame returns directly to Base without activating single.
                assert_eq!(e.update(bit(0) | single_bit, 100), bit(2));
                assert_eq!(e.rapid_count(), 1);
                assert_eq!(e.update(bit(0) | single_bit | other_bit, 110), bit(3));
                assert_eq!(e.active_layer(), want_chord);
                // Release both on the same frame: no intermediate switch_to(single), so rapid_count stays 1.
                assert_eq!(e.update(bit(0), 120), bit(1));
                assert_eq!(e.active_layer(), 0);
                assert_eq!(e.rapid_count(), 1);
            }
        }

        // Simultaneous press of instant toggle single + instant momentary chord must not phantom-latch single.
        for chord_first in [true, false] {
            for single_bit in [bit(4), bit(5)] {
                let single = Layer {
                    shortcut: single_bit,
                    hold_ms: 0,
                    toggle: true,
                    bindings: single_b,
                };
                let chord = Layer {
                    shortcut: bit(4) | bit(5),
                    hold_ms: 0,
                    toggle: false,
                    bindings: chord_b,
                };
                let (layers, want_chord) = if chord_first {
                    (vec![chord, single], 1)
                } else {
                    (vec![single, chord], 2)
                };
                let mut e = Engine::new(base, layers);
                assert_eq!(e.update(bit(0) | bit(4) | bit(5), 0), bit(3));
                assert_eq!(e.active_layer(), want_chord);
                assert_eq!(e.update(bit(0), 20), bit(1));
                assert_eq!(e.active_layer(), 0);
            }
        }
    }

    #[test]
    fn same_frame_transition_edge_cases() {
        let mut base = empty_bindings();
        base[0] = Binding {
            output: 1,
            mode: Mode::Rapid,
            rate: 10,
            ..Binding::default()
        };
        base[4] = b_held(10);
        base[5] = b_held(11);

        let mut layer1 = empty_bindings();
        layer1[0] = Binding {
            output: 2,
            mode: Mode::Rapid,
            rate: 10,
            ..Binding::default()
        };
        layer1[1] = Binding {
            output: 3,
            mode: Mode::Rapid,
            rate: 10,
            ..Binding::default()
        };

        let mut e = Engine::new(
            base,
            vec![
                Layer {
                    shortcut: bit(4),
                    hold_ms: 0,
                    toggle: false,
                    bindings: layer1,
                },
                Layer {
                    shortcut: bit(5),
                    hold_ms: 200,
                    toggle: false,
                    bindings: layer1,
                },
            ],
        );

        // Enter layer1 while holding bit(0), then release both bit(0) and bit(4) on the same frame:
        // Base's Rapid binding on bit(0) must NOT spuriously fire.
        assert_eq!(e.update(bit(0), 0), bit(1));
        assert_eq!(e.rapid_count(), 1);
        assert_eq!(e.update(bit(0) | bit(4), 10), bit(2));
        assert_eq!(e.rapid_count(), 2);
        assert_eq!(e.update(0, 20), 0);
        assert_eq!(e.active_layer(), 0);
        assert_eq!(e.rapid_count(), 2);

        // Releasing a delayed modifier at its exact deadline while holding a normal button
        // whose layer binding is Rapid consumes the modifier without entering layer2 or bumping rapid_count.
        assert_eq!(e.update(bit(1) | bit(5), 100), 0);
        assert_eq!(e.rapid_count(), 2);
        assert_eq!(e.update(bit(1), 300), 0);
        assert_eq!(e.active_layer(), 0);
        assert_eq!(e.rapid_count(), 2);

        // Releasing an active instant modifier (bit 4) and an unconsumed delayed modifier (bit 5)
        // on the same frame preserves bit 5's short tap on Base regardless of bit order.
        assert_eq!(e.update(bit(4), 400), 0);
        assert_eq!(e.active_layer(), 1);
        assert_eq!(e.update(bit(4) | bit(5), 410), 0);
        assert_eq!(e.update(0, 450), bit(11));
        assert_eq!(e.active_layer(), 0);
        assert_eq!(e.update(0, 495), 0);
    }

    #[test]
    fn held_button_carried_across_layer_switch_does_not_trigger_osk_or_big_picture() {
        let mut base = empty_bindings();
        base[0] = b_held(1); // A -> Xbox A
        base[1] = b_held(2); // B -> Xbox B
        base[4] = b_held(10);

        let mut layer1 = empty_bindings();
        layer1[0] = b_held(crate::actions::TOGGLE_OSK);
        layer1[1] = b_held(crate::actions::OPEN_BIG_PICTURE);

        let mut e = Engine::new(
            base,
            vec![Layer {
                shortcut: bit(4),
                hold_ms: 0,
                toggle: false,
                bindings: layer1,
            }],
        );

        // Hold A and B on Base, then enter Layer 1: neither host action fires.
        assert_eq!(e.update(bit(0) | bit(1), 0), bit(1) | bit(2));
        e.update(bit(0) | bit(1) | bit(4), 10);
        assert_eq!(e.active_layer(), 1);
        assert!(!e.outputs().contains(crate::actions::TOGGLE_OSK));
        assert!(!e.outputs().contains(crate::actions::OPEN_BIG_PICTURE));

        // Release and press fresh on Layer 1: both host actions fire.
        e.update(bit(4), 20);
        assert!(!e.outputs().contains(crate::actions::TOGGLE_OSK));
        assert!(!e.outputs().contains(crate::actions::OPEN_BIG_PICTURE));
        e.update(bit(0) | bit(1) | bit(4), 30);
        assert!(e.outputs().contains(crate::actions::TOGGLE_OSK));
        assert!(e.outputs().contains(crate::actions::OPEN_BIG_PICTURE));
    }

    #[test]
    fn hold_delay_toggle_switch_stays_active_after_release_and_keeps_short_tap() {
        let mut base = empty_bindings();
        base[10] = b_held(crate::actions::EDITOR); // Steam
        base[23] = b_held(2); // R2

        let mut layer1 = empty_bindings();
        layer1[23] = Binding {
            output: 2,
            mode: Mode::Rapid,
            rate: 10,
            ..Binding::default()
        };

        let mut e = Engine::new(
            base,
            vec![Layer {
                shortcut: bit(10),
                hold_ms: 1000,
                toggle: true,
                bindings: layer1,
            }],
        );

        // Short tap (<1000 ms) stays on Base and emits Base's Steam action.
        e.update(bit(10), 0);
        assert_eq!(e.active_layer(), 0);
        e.update(0, 200);
        assert_eq!(e.active_layer(), 0);
        assert!(e.outputs().contains(crate::actions::EDITOR));
        e.update(0, 260);
        assert!(!e.outputs().contains(crate::actions::EDITOR));

        // Hold Steam for 1000 ms: latches Layer 1 and stays active after release.
        e.update(bit(10), 1000);
        assert_eq!(e.active_layer(), 0);
        e.update(bit(10), 2000);
        assert_eq!(e.active_layer(), 1);
        assert!(!e.outputs().contains(crate::actions::EDITOR));
        e.update(0, 2050);
        assert_eq!(e.active_layer(), 1);
        assert!(!e.outputs().contains(crate::actions::EDITOR));

        // Pressing R2 uses Layer 1's rapid mapping.
        assert_eq!(e.update(bit(23), 2100), bit(2));
        assert_eq!(e.rapid_count(), 1);
        assert_eq!(e.update(0, 2120), 0);

        // Hold Steam for 1000 ms again: returns to Base and stays there after release.
        e.update(bit(10), 3000);
        assert_eq!(e.active_layer(), 1);
        e.update(bit(10), 4000);
        assert_eq!(e.active_layer(), 0);
        assert!(!e.outputs().contains(crate::actions::EDITOR));
        e.update(0, 4050);
        assert_eq!(e.active_layer(), 0);
        assert!(!e.outputs().contains(crate::actions::EDITOR));
    }
}
