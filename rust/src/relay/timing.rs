//! Give the engine SDL's original event times. For Test only, translate a
//! physical report to a monotonic clock shared by the two local processes.
use serde::{Deserialize, Serialize};

pub(super) fn edge_ms(stamp_ns: u64, previous: u64, now: u64) -> u64 {
    // A missing timestamp is possible for synthetic or older backend events.
    // Never rewind a mapper across a tick it has already processed.
    if stamp_ns == 0 {
        return now;
    }
    (stamp_ns / 1_000_000).clamp(previous.min(now), now)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub slot: usize,
    pub stamp: u64,
    at_ns: u64,
}

impl Observation {
    pub(super) fn capture(slot: usize, stamp: u64, sdl_ns: u64) -> Option<Self> {
        Self::measured(slot, stamp, sdl_ns, shared_now_ns()?)
    }
    fn measured(slot: usize, stamp: u64, sdl_ns: u64, host_ns: u64) -> Option<Self> {
        let age = sdl_ns.checked_sub(stamp)?;
        if stamp == 0 || age > 3_000_000_000 {
            return None;
        }
        Some(Self {
            slot,
            stamp,
            at_ns: host_ns.checked_sub(age)?,
        })
    }
    /// Includes the controller queue, relay, transfer and editor mapping.
    /// It ends before painting. No network or wall-clock time is involved.
    pub fn elapsed_ns(self) -> Option<u64> {
        shared_now_ns()?.checked_sub(self.at_ns)
    }
}

#[cfg(unix)]
fn shared_now_ns() -> Option<u64> {
    let mut value = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: CLOCK_MONOTONIC fills the caller's timespec on success.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, value.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: checked successful return above.
    let value = unsafe { value.assume_init() };
    Some(value.tv_sec as u64 * 1_000_000_000 + value.tv_nsec as u64)
}

#[cfg(windows)]
fn shared_now_ns() -> Option<u64> {
    use std::sync::OnceLock;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceCounter(value: *mut i64) -> i32;
        fn QueryPerformanceFrequency(value: *mut i64) -> i32;
    }
    static HZ: OnceLock<i64> = OnceLock::new();
    let hz = *HZ.get_or_init(|| {
        let mut frequency = 0;
        // SAFETY: both performance counter APIs write a single LARGE_INTEGER.
        if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 {
            0
        } else {
            frequency
        }
    });
    let mut ticks = 0;
    // SAFETY: ticks is a writable 64-bit output.
    if hz <= 0 || unsafe { QueryPerformanceCounter(&mut ticks) } == 0 || ticks < 0 {
        return None;
    }
    u64::try_from(ticks as u128 * 1_000_000_000 / hz as u128).ok()
}

#[cfg(not(any(unix, windows)))]
fn shared_now_ns() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_poll_preserves_hold_time_and_rejects_rewinds() {
        let pressed = edge_ms(200_000_000, 190, 550);
        let released = edge_ms(450_000_000, pressed, 550);
        assert_eq!(released - pressed, 250);
        assert_eq!(edge_ms(199_600_000, released, 550), released);
        assert_eq!(edge_ms(0, released, 550), 550);
        assert_eq!(edge_ms(u64::MAX, released, 550), 550);
    }
    #[test]
    fn observation_uses_only_valid_device_stamps() {
        assert_eq!(
            Observation::measured(2, 100, 150, 7_030).unwrap().at_ns,
            6_980
        );
        for (ts, t) in [(10, 5), (0, 230), (1, 3_000_000_002)] {
            assert!(Observation::measured(0, ts, t, 9_000_000_000).is_none());
        }
        #[cfg(any(unix, windows))]
        {
            let observation = Observation::capture(2, 100, 150).unwrap();
            assert!(observation.elapsed_ns().unwrap() >= 50);
        }
    }
}
