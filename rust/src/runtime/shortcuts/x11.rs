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
const EXPIRY: Duration = Duration::from_millis(250);
const IDLE: Duration = Duration::from_millis(120);
const RETRY: Duration = Duration::from_secs(2);

struct Cache {
    used: Instant,
    sample: Option<(Instant, DesktopButtons)>,
    missing_thumbs: bool,
}

pub(super) struct Worker {
    cache: Arc<Mutex<Cache>>,
    thread: thread::Thread,
    started: Instant,
    last: Option<(Instant, DesktopButtons)>,
    expired: bool,
    rearm: DesktopButtons,
    missing_thumbs: bool,
}

impl Worker {
    pub(super) fn start(selected: DesktopButtons) -> Option<Self> {
        let name = crate::games::local_x11()?;
        let now = Instant::now();
        let cache = Arc::new(Mutex::new(Cache {
            used: now,
            sample: None,
            missing_thumbs: false,
        }));
        let weak = Arc::downgrade(&cache);
        let worker = thread::Builder::new()
            .name("gyro-shortcut".into())
            .spawn(move || {
                let mut source = None;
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
                    if source.is_none() {
                        source = Source::open(&name, selected);
                    }
                    let Some((buttons, missing_thumbs)) =
                        source.as_mut().and_then(|s| s.read(selected))
                    else {
                        source = None;
                        thread::park_timeout(RETRY);
                        continue;
                    };
                    let Some(shared) = weak.upgrade() else {
                        return;
                    };
                    {
                        let mut cache = shared.lock().unwrap();
                        cache.sample = Some((start, buttons));
                        cache.missing_thumbs = missing_thumbs;
                    }
                    drop(shared);
                    thread::park_timeout(PERIOD);
                }
            })
            .ok()?;
        Some(Self {
            cache,
            thread: worker.thread().clone(),
            started: now,
            last: None,
            expired: false,
            rearm: DesktopButtons::default(),
            missing_thumbs: false,
        })
    }

    pub(super) fn read(&mut self) -> DesktopButtons {
        self.read_at(Instant::now())
    }

    fn read_at(&mut self, now: Instant) -> DesktopButtons {
        if let Ok(mut cache) = self.cache.try_lock() {
            if now.saturating_duration_since(cache.used) > IDLE {
                self.thread.unpark();
            }
            cache.used = now;
            self.last = cache.sample;
            self.missing_thumbs = cache.missing_thumbs;
        }
        let (time, down) = self
            .last
            .unwrap_or((self.started, DesktopButtons::default()));
        self.expired = now.saturating_duration_since(time) > EXPIRY;
        if self.expired {
            // Never turn a server stall into an extra press. After a long
            // interruption, a key held through it must return up first.
            self.rearm = self.rearm.union(down);
            return DesktopButtons::default();
        }
        self.rearm = self.rearm.intersection(down);
        down.without(self.rearm)
    }

    pub(super) fn pending(&self) -> bool {
        self.last.is_none()
    }

    pub(super) fn sampled_after(&self, time: Instant) -> bool {
        !self.expired && self.last.is_some_and(|(stamp, _)| stamp > time)
    }

    pub(super) fn warning(&self) -> Option<&'static str> {
        if self.expired {
            Some(
                "X11 gyro shortcuts were interrupted. Release and press again, or use a controller input.",
            )
        } else if self.missing_thumbs {
            Some(
                "X11 mouse side buttons are unavailable. Use a different gyro shortcut or map the button to your controller.",
            )
        } else {
            None
        }
    }
}

struct Source {
    connection: RustConnection,
    keyboard: bool,
    root: Option<u32>,
    thumbs: bool,
    pointer: Option<u16>,
}

impl Source {
    fn master_pointer(connection: &RustConnection) -> Option<u16> {
        connection
            .xinput_xi_query_version(2, 0)
            .ok()?
            .reply()
            .ok()?;
        let devices = connection
            .xinput_xi_query_device(Device::ALL_MASTER)
            .ok()?
            .reply()
            .ok()?;
        devices
            .infos
            .iter()
            .find(|d| d.enabled && d.type_ == DeviceType::MASTER_POINTER)
            .map(|d| d.deviceid)
    }

    fn open(name: &str, selected: DesktopButtons) -> Option<Self> {
        let (connection, screen) = RustConnection::connect(Some(name)).ok()?;
        let keyboard = selected.iter().any(|i| i >= KEY_START);
        let root = if selected.iter().any(|i| i < KEY_START) {
            Some(connection.setup().roots.get(screen)?.root)
        } else {
            None
        };
        let thumbs = selected.contains(MOUSE_START + 3) || selected.contains(MOUSE_START + 4);
        let pointer = if thumbs {
            Self::master_pointer(&connection)
        } else {
            None
        };
        Some(Self {
            connection,
            keyboard,
            root,
            thumbs,
            pointer,
        })
    }

    fn buttons(connection: &RustConnection, pointer: &mut Option<u16>, root: u32) -> Option<u32> {
        // Only buttons 8 and 9 require XI2. A missing extension or a removed
        // master pointer must not disable the keyboard and standard buttons.
        if let Some(id) = *pointer {
            if let Some(reply) = connection
                .xinput_xi_query_pointer(root, id)
                .ok()
                .and_then(|r| r.reply().ok())
            {
                return Some(reply.buttons.first().copied().unwrap_or_default());
            }
            *pointer = None;
        }
        let mask = connection.query_pointer(root).ok()?.reply().ok()?.mask;
        Some((u32::from(u16::from(mask)) >> 7) & 0x0e)
    }

    fn read(&mut self, selected: DesktopButtons) -> Option<(DesktopButtons, bool)> {
        // Issue the two requests before waiting for either response. Only
        // current down state is needed, never characters or key history.
        let keymap = if self.keyboard {
            Some(self.connection.query_keymap().ok()?)
        } else {
            None
        };
        let buttons = if let Some(root) = self.root {
            Self::buttons(&self.connection, &mut self.pointer, root)?
        } else {
            0
        };
        let keys = match keymap {
            Some(request) => request.reply().ok()?.keys,
            None => [0; 32],
        };
        Some((
            mask(selected, &keys, buttons),
            self.thumbs && self.pointer.is_none(),
        ))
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
    fn a_stall_cannot_toggle_a_held_shortcut_twice() {
        let now = Instant::now();
        let keys = "key-65+mouse-right"
            .parse::<Activation>()
            .unwrap()
            .desktop();
        let empty = DesktopButtons::default();
        let cache = Arc::new(Mutex::new(Cache {
            used: now,
            sample: None,
            missing_thumbs: false,
        }));
        let mut worker = Worker {
            cache: cache.clone(),
            thread: thread::current(),
            started: now,
            last: None,
            expired: false,
            rearm: empty,
            missing_thumbs: false,
        };
        assert_eq!(worker.read_at(now), empty);
        assert!(worker.pending());
        cache.lock().unwrap().sample = Some((now, keys));
        assert_eq!(worker.read_at(now), keys);
        assert!(!worker.pending());
        assert_eq!(worker.read_at(now + Duration::from_millis(95)), keys);
        let later = now + EXPIRY + PERIOD;
        assert_eq!(worker.read_at(later), empty);
        assert!(!worker.sampled_after(now));
        assert!(worker.warning().is_some());
        cache.lock().unwrap().sample = Some((later, keys));
        assert_eq!(worker.read_at(later), empty);
        assert!(worker.sampled_after(now));
        assert!(worker.warning().is_none());
        cache.lock().unwrap().sample = Some((later + PERIOD, empty));
        assert_eq!(worker.read_at(later + PERIOD), empty);
        cache.lock().unwrap().sample = Some((later + PERIOD * 2, keys));
        assert_eq!(worker.read_at(later + PERIOD * 2), keys);
    }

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
