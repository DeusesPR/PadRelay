//! One mapper per slot. The preview uses the same transformation without opening an output.
mod axes;
mod mouse;
mod shortcuts;
use crate::{
    actions::{self, Outputs},
    analog::Tuning,
    axis::activation::DesktopButtons,
    engine::Engine,
    input::{Frame, Sampling},
    layout::Layout,
};
pub(crate) use axes::apply_tuning;
pub use shortcuts::GyroKeys;
use std::path::PathBuf;

pub fn sdl_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = if cfg!(windows) {
        "SDL3.dll"
    } else if cfg!(target_os = "macos") {
        "libSDL3.dylib"
    } else {
        "libSDL3.so.0"
    };
    Ok(exe.with_file_name(file))
}

/// Button and trigger edges for "Press to edit". This uses the same calibrated
/// thresholds as gameplay and never feeds a synthetic stage back into SDL.
pub fn capture_buttons(layout: &Layout, layer: usize, frame: &Frame, previous: u64) -> u64 {
    let mut held = frame.buttons & 0xfc3f_ffff;
    for side in 0..2 {
        let axis = layout.axis(layer, side + 2);
        let raw = frame.axes[4 + side];
        let full = 1u64 << (22 + side);
        let soft = 1u64 << (24 + side);
        if axes::crossed(raw, axis.threshold, previous & full != 0) {
            held |= full;
        } else if axes::crossed(raw, axis.soft_threshold(), previous & soft != 0) {
            held |= soft;
        }
    }
    held
}

pub struct Mapper {
    mapping: Engine,
    router: axes::Router,
    pub(crate) sampling: Sampling,
    gyro_buttons: DesktopButtons,
    awaiting_desktop: bool,
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub pressed: u64,
    /// The configured shortcut allows aiming, even when the sensor is still.
    pub gyro_enabled: bool,
    /// A fresh gyro sample passed the active set's enable and deadzone checks.
    pub gyro_active: bool,
    pub buttons: u64,
    pub axes: [i16; 6],
    pub layer: usize,
    pub pulses: u64,
    pub repeating: u64,
    pub actions: Outputs,
    /// Input bits that requested an app on this sample, never on a held repeat.
    pub app_presses: u64,
    pub repeats: Outputs,
    pub rates: u32,
    pub motion: [i32; 2],
}
impl Mapper {
    pub fn new(layout: &Layout, tuning: Tuning) -> Self {
        if tuning != Tuning::default() {
            let mut custom = layout.clone();
            apply_tuning(&mut custom, &tuning);
            return Self::from_layout(&custom);
        }
        Self::from_layout(layout)
    }

    pub fn from_layout(layout: &Layout) -> Self {
        let mapping = layout.engine();
        let router = axes::Router::new(layout, mapping.modifier_mask());
        let sampling = router.sampling();
        Self {
            mapping,
            gyro_buttons: router.desktop_shortcuts(),
            awaiting_desktop: false,
            router,
            sampling,
        }
    }

    pub fn gyro_buttons(&self) -> DesktopButtons {
        self.gyro_buttons
    }

    pub fn set_gyro_buttons(&mut self, down: DesktopButtons) {
        self.router.desktop_down = down;
        if std::mem::take(&mut self.awaiting_desktop) && !down.is_empty() {
            self.router.seed_desktop(self.mapping.outputs());
        }
    }

    pub(crate) fn held_modifiers(&self, frame: &Frame) -> u64 {
        self.router.physical(frame, 0) & self.mapping.modifier_mask()
    }

    pub(crate) fn resume(&mut self, frame: &Frame, ms: u64) -> (u64, [crate::axis::Axis; 2]) {
        let held = self.held_modifiers(frame);
        let layer = self.mapping.restore_modifiers(held, ms);
        self.awaiting_desktop = !self.gyro_buttons.is_empty();
        (held, self.router.seed(held, layer, frame))
    }

    pub fn update(&mut self, frame: &Frame, simulated: u64, ms: u64) -> Sample {
        let input = self.router.physical(frame, simulated);
        let mut sample = axes::Projected::default();
        let buttons = self.mapping.update_projected(input, ms, |layer| {
            sample = self.router.project(frame, input, ms, layer);
            sample.digital
        }) & actions::XBOX_MASK;
        self.router
            .finish(frame, ms, self.mapping.outputs(), &mut sample);
        self.router.travel(&self.mapping, buttons, &mut sample.axes);
        Sample {
            pressed: sample.digital.pressed,
            gyro_enabled: sample.gyro_enabled,
            gyro_active: sample.gyro_active,
            buttons: buttons & !(3 << 16),
            axes: sample.axes,
            layer: self.mapping.active_layer(),
            pulses: self.mapping.rapid_count(),
            repeating: self.mapping.repeating_outputs() & actions::XBOX_MASK,
            actions: self.mapping.outputs(),
            app_presses: self.mapping.app_presses,
            repeats: self.mapping.repeating(),
            rates: self.mapping.rates(),
            motion: sample.motion,
        }
    }
}

impl Sample {
    /// The Test readout includes both halves of a repeat, even when no Xbox bit is high.
    pub fn visible_actions(self) -> Outputs {
        let mut out = self.actions | self.repeats;
        for i in 0..2 {
            if self.axes[4 + i] > 0 {
                out |= Outputs::pair((16 + i) as u8, 0);
            }
        }
        out
    }
}

impl Outputs {
    pub fn desktop(self) -> crate::desktop::DesktopState {
        let mut d = crate::desktop::DesktopState::default();
        for id in self.iter() {
            if actions::is_keyboard(id) {
                let vk = usize::from(actions::VKS[id as usize]);
                d.keys[vk / 64] |= 1 << (vk % 64);
            } else if actions::is_mouse(id) {
                d.mouse |= 1 << (id - actions::MOUSE);
            }
        }
        d
    }
}
