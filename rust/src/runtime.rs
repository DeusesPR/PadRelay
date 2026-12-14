//! One mapper per slot. The preview uses the same transformation without opening an output.
use crate::{
    actions::{self, Outputs},
    analog::{Analog, Tuning},
    engine::{Engine, Mode},
    input::Frame,
    layout::Layout,
};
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

pub struct Mapper {
    mapping: Engine,
    filter: Analog,
    analog: Vec<[bool; 2]>,
    directional_sticks: Vec<[bool; 2]>,
    pub tuning: Tuning,
}
#[derive(Default, Debug, Clone, Copy)]
pub struct Sample {
    pub pressed: u64,
    pub buttons: u64,
    pub axes: [i16; 6],
    pub layer: usize,
    pub pulses: u64,
    pub repeating: u64,
    pub actions: Outputs,
    pub repeats: Outputs,
    pub rates: u32,
    pub motion: [i32; 2],
}
impl Mapper {
    pub fn new(layout: &Layout, tuning: Tuning) -> Self {
        let names = layout.names();
        let analog: Vec<[bool; 2]> = (0..names.len())
            .map(|layer| {
                std::array::from_fn(|side| {
                    let full = layout.binding(layer, 22 + side);
                    let soft = layout.binding(layer, 24 + side);
                    let reserved = (1..names.len()).any(|n| {
                        layout
                            .switch(n)
                            .is_some_and(|s| s.mask() & (5 << (22 + side)) != 0)
                    });
                    !reserved
                        && soft.output == 0
                        && full.output == 16 + side as u8
                        && full.also == 0
                        && full.mode == Mode::Held
                })
            })
            .collect();
        // Remove only stock full-pull bindings from the digital mapper. Otherwise
        // 70% travel would force the trigger to 100%, including on layer switches.
        let mut digital = layout.clone();
        for (index, pass) in analog.iter().enumerate().rev() {
            for (side, &stock) in pass.iter().enumerate() {
                let key = 22 + side;
                let b = if stock {
                    crate::engine::Binding::default()
                } else {
                    layout.binding(index, key)
                };
                digital.set_binding(index, key, b);
            }
        }
        Self {
            directional_sticks: (0..names.len())
                .map(|layer| {
                    std::array::from_fn(|side| {
                        (0..4).any(|dir| layout.binding(layer, 40 + side * 4 + dir).output != 0)
                    })
                })
                .collect(),
            mapping: digital.engine(),
            filter: Analog::default(),
            analog,
            tuning,
        }
    }
    pub fn update(&mut self, frame: &Frame, simulated: u64, ms: u64) -> Sample {
        let (raw, mut axes) = self.filter.apply(&self.tuning, frame);
        let pressed = raw | simulated;
        // Preserve continuous travel for a stock trigger. A digital remap owns its axis.
        let mut buttons = self.mapping.update(pressed, ms) & actions::XBOX_MASK;
        let layer = self.mapping.active_layer();
        for side in 0..2 {
            // Match the D-pad target emitted by the portable layout writer.
            if self.directional_sticks[layer][side] {
                axes[side * 2..side * 2 + 2].fill(0);
            }
            if !self.analog[layer][side] {
                axes[4 + side] = 0;
            } else if simulated & (1 << (22 + side)) != 0 {
                axes[4 + side] = 32767;
            }
            if buttons & (1 << (16 + side)) != 0 {
                axes[4 + side] = 32767;
            }
        }
        buttons &= !(3 << 16);
        Sample {
            pressed,
            buttons,
            axes,
            layer,
            pulses: self.mapping.rapid_count(),
            repeating: self.mapping.repeating_outputs() & actions::XBOX_MASK,
            actions: self.mapping.outputs(),
            repeats: self.mapping.repeating(),
            rates: self.mapping.rates(),
            motion: [0; 2],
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
            if id >= actions::KEYBOARD {
                let vk = usize::from(actions::VKS[id as usize]);
                d.keys[vk / 64] |= 1 << (vk % 64);
            } else if id >= actions::MOUSE {
                d.mouse |= 1 << (id - actions::MOUSE);
            }
        }
        d
    }
}
