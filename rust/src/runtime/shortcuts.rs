//! Optional physical key state for gyro. No hooks, grabs, text input,
//! recording, or new permissions. The mapper also sees its own mapped
//! actions directly, including on desktops with private keyboard state.
use crate::axis::activation::DesktopButtons;

#[cfg(all(target_os = "linux", feature = "editor"))]
mod x11;

#[derive(Default)]
pub struct GyroKeys {
    #[cfg(all(target_os = "linux", feature = "editor"))]
    selected: DesktopButtons,
    #[cfg(all(target_os = "linux", feature = "editor"))]
    worker: Option<x11::Worker>,
    #[cfg(all(target_os = "linux", feature = "editor"))]
    warned: bool,
}

impl GyroKeys {
    pub fn guidance() -> &'static str {
        if physical_desktop() {
            "Use a real key or mouse button, or map it to the controller. Its usual action still works."
        } else {
            "Only keys and mouse buttons mapped to this controller work here. Physical shortcuts need Windows or a local X11 session."
        }
    }

    /// Pass an empty mask to stop observing physical inputs immediately.
    pub fn read(&mut self, selected: DesktopButtons) -> DesktopButtons {
        #[cfg(windows)]
        {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn GetAsyncKeyState(key: i32) -> i16;
            }
            sample_windows(selected, |key| {
                // The high bit alone means down now. The low bit can refer
                // to a press since a previous call by another program.
                unsafe { GetAsyncKeyState(i32::from(key)) }
            })
        }
        #[cfg(all(target_os = "linux", feature = "editor"))]
        {
            if selected != self.selected {
                self.selected = selected;
                self.worker = if selected.is_empty() {
                    None
                } else {
                    x11::Worker::start(selected)
                };
                self.warned = self.worker.is_none() && !physical_desktop();
            }
            self.worker
                .as_mut()
                .map_or_else(DesktopButtons::default, x11::Worker::read)
        }
        #[cfg(not(any(windows, all(target_os = "linux", feature = "editor"))))]
        {
            let _ = selected;
            DesktopButtons::default()
        }
    }

    /// A pending X11 query is not a report with every key up. Play needs
    /// the first real snapshot to distinguish an existing hold from a press.
    pub(crate) fn read_for_play(&mut self, selected: DesktopButtons) -> Option<DesktopButtons> {
        let down = self.read(selected);
        #[cfg(all(target_os = "linux", feature = "editor"))]
        if self.worker.as_ref().is_some_and(x11::Worker::pending) {
            return None;
        }
        Some(down)
    }

    /// A cached desktop sample from before a mapped key-up cannot confirm
    /// that the OS has released that key yet. Windows polls synchronously.
    pub(crate) fn sampled_after(&self, time: Option<std::time::Instant>) -> bool {
        #[cfg(all(target_os = "linux", feature = "editor"))]
        if let Some(time) = time {
            return self.worker.as_ref().is_some_and(|w| w.sampled_after(time));
        }
        let _ = time;
        true
    }

    /// Report an interruption once per shortcut selection. A missing local
    /// X11 session is already explained in the picker on other desktops.
    pub fn take_warning(&mut self) -> Option<&'static str> {
        #[cfg(all(target_os = "linux", feature = "editor"))]
        if !self.warned && !self.selected.is_empty() {
            let warning = match &self.worker {
                Some(worker) => worker.warning()?,
                None => "Could not start the X11 gyro shortcut reader. Use a controller input.",
            };
            self.warned = true;
            return Some(warning);
        }
        None
    }
}

fn physical_desktop() -> bool {
    #[cfg(all(target_os = "linux", feature = "editor"))]
    return crate::games::local_x11().is_some();
    #[cfg(not(all(target_os = "linux", feature = "editor")))]
    cfg!(windows)
}

#[cfg(any(windows, test))]
fn sample_windows(selected: DesktopButtons, mut state: impl FnMut(u8) -> i16) -> DesktopButtons {
    use crate::axis::activation::{KEY_START, MOUSE_START, desktop_action};
    let mut down = DesktopButtons::default();
    for id in selected.iter() {
        let key = if id < KEY_START {
            [1, 2, 4, 5, 6][id - MOUSE_START]
        } else {
            crate::actions::VKS[desktop_action(id).unwrap()]
        };
        down.set(id, state(key) < 0);
    }
    down
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axis::Activation;

    #[test]
    fn only_requested_buttons_are_queried_and_taps_are_not_latched() {
        let empty = DesktopButtons::default();
        assert_eq!(sample_windows(empty, |_| panic!("inactive")), empty);
        let keys = "key-65+key-162+mouse-right+mouse-back"
            .parse::<Activation>()
            .unwrap()
            .desktop();
        let mut queries = Vec::new();
        let down = sample_windows(keys, |vk| {
            queries.push(vk);
            match vk {
                65 => 1,
                162 => i16::MIN,
                2 => -32767,
                5 => 0,
                _ => unreachable!(),
            }
        });
        queries.sort();
        assert_eq!(queries, [2, 5, 65, 162]);
        assert_eq!(
            down,
            "key-162+mouse-right"
                .parse::<Activation>()
                .unwrap()
                .desktop()
        );
    }
}
