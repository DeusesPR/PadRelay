//! Only request protection after setting up the matching Xbox endpoint.
//! Each lease belongs to a single SDL attachment, including on a shared puck.
use super::{Input, MAX_SLOTS, Source, VALVE_VENDOR_ID, is_steam_controller};
use serde::{Deserialize, Serialize};
use std::ffi::CStr;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
use linux::Lease;
#[cfg(windows)]
use windows::Lease;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Protection {
    #[default]
    Inactive,
    Starting,
    Active,
    Busy,
    Unavailable,
}

pub(super) trait Access {
    // A service can recover independently while a game is running. Backends
    // that would have to interrupt the live reader retry on the next Play.
    const RETRY: bool = true;
    fn poll(&mut self, now: u64) -> Protection;
}

#[cfg(not(any(target_os = "linux", windows)))]
struct Lease;
#[cfg(not(any(target_os = "linux", windows)))]
impl Lease {
    fn open(_: &libloading::Library, _: &CStr, _: u16, _: u64) -> Result<Self, Protection> {
        Err(Protection::Unavailable)
    }
}
#[cfg(not(any(target_os = "linux", windows)))]
impl Access for Lease {
    fn poll(&mut self, _: u64) -> Protection {
        Protection::Unavailable
    }
}

pub(super) struct Guard<L = Lease> {
    id: Option<u32>,
    lease: Option<L>,
    state: Protection,
    check_at: u64,
    failures: u8,
}

impl<L> Default for Guard<L> {
    fn default() -> Self {
        Self {
            id: None,
            lease: None,
            state: Protection::Inactive,
            check_at: 0,
            failures: 0,
        }
    }
}

impl<L: Access> Guard<L> {
    fn update(
        &mut self,
        id: Option<u32>,
        now: u64,
        open: impl FnOnce() -> Result<L, Protection>,
    ) -> Protection {
        if id != self.id {
            *self = Self {
                id,
                ..Self::default()
            };
        }
        if id.is_none() || now < self.check_at {
            return self.state;
        }
        let state = match &mut self.lease {
            Some(lease) => lease.poll(now),
            None => match open() {
                Ok(mut lease) => {
                    let status = lease.poll(now);
                    self.lease = Some(lease);
                    status
                }
                Err(status) => status,
            },
        };
        let delay = match state {
            Protection::Active => {
                self.failures = 0;
                250
            }
            Protection::Starting => 4,
            _ => {
                self.lease = None;
                self.failures = self.failures.saturating_add(1);
                // Recover promptly if a running access service went away.
                // Missing or incompatible services must not be respawned
                // throughout the game. Reconnecting or Play resets the budget.
                match self.failures {
                    _ if !L::RETRY => u64::MAX,
                    1 if self.state == Protection::Active => 500,
                    1 => 5_000,
                    2 => 30_000,
                    _ => u64::MAX,
                }
            }
        };
        self.check_at = now.saturating_add(delay);
        self.state = state;
        state
    }
}

impl Input {
    pub(crate) fn release_guards(&mut self) {
        self.guards = Default::default();
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn release_guard(&mut self, slot: usize) {
        self.guards[slot] = Guard::default();
    }

    #[cfg(windows)]
    pub(crate) fn guard_active(&self, slot: usize) -> bool {
        let guard = &self.guards[slot];
        guard.state == Protection::Active && guard.id == self.slot_id(slot)
    }

    pub(crate) fn protect_outputs(
        &mut self,
        enabled: bool,
        ready: [bool; MAX_SLOTS],
        now: u64,
    ) -> [Protection; MAX_SLOTS] {
        let direct = enabled && self.source() == Source::Direct;
        std::array::from_fn(|i| {
            let slot = self.core.slots[i].as_ref().filter(|slot| {
                direct && ready[i] && is_steam_controller(VALVE_VENDOR_ID, slot.info.product)
            });
            self.guards[i].update(slot.map(|s| s.id), now, || {
                let slot = slot.ok_or(Protection::Unavailable)?;
                let backend = &self.core.backend;
                // SAFETY: this slot is still open. The SDL path is copied by
                // the platform before the next mutable input poll.
                let path = unsafe { (backend.fns.get_gamepad_path)(slot.handle) };
                if path.is_null() {
                    return Err(Protection::Unavailable);
                }
                let path = unsafe { CStr::from_ptr(path) };
                Lease::open(&backend._lib, path, slot.info.product, now)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Probe<'a>(&'a Cell<bool>);
    impl Access for Probe<'_> {
        fn poll(&mut self, _: u64) -> Protection {
            Protection::Active
        }
    }
    impl Drop for Probe<'_> {
        fn drop(&mut self) {
            assert!(self.0.replace(false));
        }
    }

    #[test]
    fn a_lease_never_outlives_one_ready_attachment() {
        let held = Cell::new(false);
        let open = || {
            assert!(!held.replace(true), "previous controller still reserved");
            Ok(Probe(&held))
        };
        let mut guard = Guard::default();
        assert_eq!(guard.update(None, 0, open), Protection::Inactive);
        assert!(!held.get());
        assert_eq!(guard.update(Some(4), 1, open), Protection::Active);
        for now in 2..600 {
            assert_eq!(
                guard.update(Some(4), now, || panic!("reopened")),
                Protection::Active
            );
        }
        guard.update(Some(7), 601, open);
        assert!(held.get());
        guard.update(None, 602, open);
        assert!(!held.get());
        guard.update(Some(7), 603, open);
        drop(guard);
        assert!(!held.get());
    }

    #[test]
    fn unsupported_service_has_a_bounded_retry_budget() {
        let active = Cell::new(false);
        let mut guard = Guard::<Probe>::default();
        for (failures, t) in [(1, 0), (2, 5_000), (3, 35_000)] {
            assert_eq!(
                guard.update(Some(1), t, || Err(Protection::Unavailable)),
                Protection::Unavailable
            );
            assert_eq!(guard.failures, failures);
        }
        assert_eq!(
            guard.update(Some(1), 24 * 60 * 60 * 1000, || panic!("unbounded retry")),
            Protection::Unavailable
        );
        let state = guard.update(Some(2), 24 * 60 * 60 * 1000 + 1, || {
            active.set(true);
            Ok(Probe(&active))
        });
        assert_eq!(state, Protection::Active);
        drop(guard);
        assert!(!active.get());
    }

    #[test]
    fn busy_reader_is_never_interrupted_mid_game() {
        struct Reader;
        impl Access for Reader {
            const RETRY: bool = false;
            fn poll(&mut self, _: u64) -> Protection {
                Protection::Active
            }
        }
        let mut guard = Guard::<Reader>::default();
        assert_eq!(
            guard.update(Some(1), 1, || Err(Protection::Busy)),
            Protection::Busy
        );
        assert_eq!(
            guard.update(Some(1), 60_000, || panic!("interrupted a held input")),
            Protection::Busy
        );
        assert_eq!(
            guard.update(Some(2), 60_001, || Ok(Reader)),
            Protection::Active
        );
        guard.update(None, 60_002, || panic!());
        assert_eq!(
            guard.update(Some(2), 60_003, || Ok(Reader)),
            Protection::Active
        );
    }

    #[test]
    fn a_busy_pad_does_not_block_another_or_reopen_on_every_sample() {
        let held = Cell::new(false);
        let mut guard = Guard::default();
        let mut other = Guard::default();
        let open = || {
            held.set(true);
            Ok(Probe(&held))
        };
        assert_eq!(
            guard.update(Some(1), 1, || Err(Protection::Busy)),
            Protection::Busy
        );
        assert_eq!(guard.update(Some(1), 4000, || panic!()), Protection::Busy);
        assert_eq!(other.update(Some(2), 4000, open), Protection::Active);
        drop(other);
        assert_eq!(guard.update(Some(1), 5001, open), Protection::Active);
    }
}
