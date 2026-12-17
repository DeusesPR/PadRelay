//! X11 queries can block for a round trip. An opt-in worker keeps them off
//! the input thread. It only publishes configured bits and expires stale state.
use super::DesktopButtons;
use crate::{
    actions,
    axis::activation::{KEY_START, MOUSE_START, desktop_action},
    desktop::VK_TO_EVDEV,
};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::{
        xinput::{ConnectionExt as _, Device, DeviceType},
        xproto::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

const PERIOD: Duration = Duration::from_millis(4);
const EXPIRY: Duration = Duration::from_millis(60);
const IDLE: Duration = Duration::from_millis(120);

struct Cache {
    used: Instant,
    sample: (Instant, DesktopButtons),
}

pub(super) struct Worker {
    cache: Arc<Mutex<Cache>>,
    thread: thread::Thread,
    last: (Instant, DesktopButtons),
}

impl Worker {
    pub(super) fn start(selected: DesktopButtons) -> Option<Self> {
        let name = crate::games::local_x11()?;
        let now = Instant::now();
        let last = (now, DesktopButtons::default());
        let cache = Arc::new(Mutex::new(Cache {
            used: now,
            sample: last,
        }));
        let weak = Arc::downgrade(&cache);
        let worker = thread::Builder::new()
            .name("gyro-shortcut".into())
            .spawn(move || {
                let Some(source) = Source::open(&name, selected) else {
                    return;
                };
                loop {
                    let Some(shared) = weak.upgrade() else {
                        return;
                    };
                    let idle = shared.lock().unwrap().used.elapsed() > IDLE;
                    drop(shared);
                    if idle {
                        thread::park_timeout(IDLE);
                        continue;
                    }
                    let start = Instant::now();
                    let Some(buttons) = source.read(selected) else {
                        return;
                    };
                    let Some(shared) = weak.upgrade() else {
                        return;
                    };
                    shared.lock().unwrap().sample = (start, buttons);
                    drop(shared);
                    thread::park_timeout(PERIOD);
                }
            })
            .ok()?;
        Some(Self {
            cache,
            thread: worker.thread().clone(),
            last,
        })
    }

    pub(super) fn read(&mut self) -> DesktopButtons {
        let now = Instant::now();
        if let Ok(mut cache) = self.cache.try_lock() {
            if now.saturating_duration_since(cache.used) > IDLE {
                self.thread.unpark();
            }
            cache.used = now;
            self.last = cache.sample;
        }
        if now.saturating_duration_since(self.last.0) <= EXPIRY {
            self.last.1
        } else {
            DesktopButtons::default()
        }
    }
}

struct Source {
    connection: RustConnection,
    keyboard: bool,
    pointer: Option<(u32, u16)>,
}

impl Source {
    fn open(name: &str, selected: DesktopButtons) -> Option<Self> {
        let (connection, screen) = RustConnection::connect(Some(name)).ok()?;
        let keyboard = selected.iter().any(|i| i >= KEY_START);
        let pointer = if selected.iter().any(|i| i < KEY_START) {
            let root = connection.setup().roots.get(screen)?.root;
            // XI2 exposes thumb buttons 8 and 9 in addition to left/right/middle.
            connection
                .xinput_xi_query_version(2, 0)
                .ok()?
                .reply()
                .ok()?;
            let master = connection
                .xinput_xi_query_device(Device::ALL_MASTER)
                .ok()?
                .reply()
                .ok()?
                .infos
                .into_iter()
                .find(|d| d.enabled && d.type_ == DeviceType::MASTER_POINTER)?;
            Some((root, master.deviceid))
        } else {
            None
        };
        Some(Self {
            connection,
            keyboard,
            pointer,
        })
    }

    fn read(&self, selected: DesktopButtons) -> Option<DesktopButtons> {
        // Issue the two requests before waiting for either response. Only
        // current down state is needed, never characters or key history.
        let keymap = if self.keyboard {
            Some(self.connection.query_keymap().ok()?)
        } else {
            None
        };
        let buttons = if let Some((root, id)) = self.pointer {
            let reply = self
                .connection
                .xinput_xi_query_pointer(root, id)
                .ok()?
                .reply()
                .ok()?;
            reply.buttons.first().copied().unwrap_or_default()
        } else {
            0
        };
        let keys = match keymap {
            Some(request) => request.reply().ok()?.keys,
            None => [0; 32],
        };
        Some(mask(selected, &keys, buttons))
    }
}

fn mask(selected: DesktopButtons, keys: &[u8; 32], buttons: u32) -> DesktopButtons {
    let mut down = DesktopButtons::default();
    for id in selected.iter() {
        let held = if id < KEY_START {
            buttons & (1 << [1, 3, 2, 8, 9][id - MOUSE_START]) != 0
        } else {
            let vk = actions::VKS[desktop_action(id).unwrap()] as usize;
            // Xorg's evdev keycode is the Linux input code plus eight.
            let code = VK_TO_EVDEV[vk] as usize + 8;
            (9..256).contains(&code) && keys[code / 8] & (1 << (code % 8)) != 0
        };
        down.set(id, held);
    }
    down
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axis::Activation;

    #[test]
    fn only_selected_keys_and_mouse_buttons_leave_the_reader() {
        let selected = "key-65+key-162+mouse-right+mouse-back+mouse-forward"
            .parse::<Activation>()
            .unwrap()
            .desktop();
        let mut keys = [0u8; 32];
        for code in [38, 39, 40] {
            keys[code / 8] |= 1 << (code % 8);
        }
        assert_eq!(
            mask(selected, &keys, 1 << 1 | 1 << 3 | 1 << 9),
            "key-65+mouse-right+mouse-forward"
                .parse::<Activation>()
                .unwrap()
                .desktop()
        );
        assert_eq!(mask(selected, &[0; 32], 0), DesktopButtons::default());
    }
}
