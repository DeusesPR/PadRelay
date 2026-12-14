//! One mapper per slot. The preview uses the same transformation without opening an output.
#[cfg(target_os = "linux")]
use crate::linux_output::Output;
#[cfg(windows)]
use crate::windows_output::Output;
use crate::{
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
                            .shortcut(n)
                            .is_some_and(|(id, _, _)| id == 22 + side || id == 24 + side)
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
        let mut buttons = self.mapping.update(pressed, ms);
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
            repeating: self.mapping.repeating_outputs(),
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub fn relay(layout: &Layout, tuning: &Tuning) -> Result<(), String> {
    use crate::input::Input;
    use std::io::Read;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::{Duration, Instant};
    let stop = Arc::new(AtomicBool::new(false));
    let end = stop.clone();
    std::thread::spawn(move || {
        // EOF also stops the relay if the editor dies.
        let _ = std::io::stdin().read(&mut [0u8; 1]);
        end.store(true, Ordering::Release);
    });
    let mut input = Input::open(&sdl_path()?)?;
    #[cfg(windows)]
    let _session = crate::windows_output::RelaySession;
    let mut pads: [Option<(Mapper, Output)>; 4] = std::array::from_fn(|_| None);
    let start = Instant::now();
    let mut edges = Vec::with_capacity(64);
    let mut ids = [None; 4];
    let mut motors = [(0u16, 0u16, 0u64); 4];
    while !stop.load(Ordering::Acquire) {
        edges.clear();
        let frames = input.poll_with_edges(|slot, frame| edges.push((slot, frame)));
        for (slot, frame) in frames.into_iter().enumerate() {
            let id = input.slot_id(slot);
            let replaced = ids[slot].is_some() && ids[slot] != id;
            if replaced {
                pads[slot] = None;
                motors[slot] = (0, 0, 0);
            }
            ids[slot] = id;
            let Some(frame) = frame else {
                pads[slot] = None;
                continue;
            };
            if pads[slot].is_none() {
                pads[slot] = Some((Mapper::new(layout, tuning.clone()), Output::new(slot)?));
            }
            let (mapper, out) = pads[slot].as_mut().unwrap();
            let now = start.elapsed().as_millis() as u64;
            if !replaced {
                for (_, edge) in edges.iter().filter(|(index, _)| *index == slot) {
                    let sample = mapper.update(edge, 0, now);
                    out.submit(sample.buttons, sample.axes)?;
                }
            }
            let sample = mapper.update(&frame, 0, now);
            out.submit(sample.buttons, sample.axes)?;
            let motor = &mut motors[slot];
            if let Some((low, high)) = out.feedback() {
                *motor = (low, high, now + 150);
                input.rumble(slot, low, high, 250);
            } else if (motor.0 | motor.1) != 0 && now >= motor.2 {
                input.rumble(slot, motor.0, motor.1, 250);
                motor.2 = now + 150;
            }
        }
        // Keep serving healthy pads while a failed slot backs off. Surface
        // setup errors to the editor if no attached output can make progress.
        #[cfg(windows)]
        if let Some(error) = pads.iter().flatten().find_map(|(_, out)| out.failure())
            && pads
                .iter()
                .flatten()
                .all(|(_, out)| out.failure().is_some())
        {
            return Err(error.to_owned());
        }
        std::thread::sleep(if pads.iter().any(Option::is_some) {
            Duration::from_millis(1)
        } else {
            Duration::from_millis(40)
        });
    }
    Ok(())
}
