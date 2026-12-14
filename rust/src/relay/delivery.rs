//! Failures are local to one virtual pad or the shared desktop. Never replay
//! old clicks, wheel ticks or relative motion after a blocked desktop recovers.
use super::{DesktopState, SLOTS};
use serde::{Deserialize, Serialize};

/// Requested on demand, with no file paths, profile names, buttons or keys.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Delivery {
    pub failures: u32,
    pub seconds_ago: u64,
    pub retrying: bool,
    pub recovered: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct OutputReport {
    pub pads: [Delivery; SLOTS],
    pub ready: [bool; SLOTS],
    pub connected: [bool; SLOTS],
    pub desktop: Delivery,
    pub desktop_used: bool,
    pub playing: bool,
}

#[derive(Default)]
pub(super) struct Fault {
    message: Option<String>,
    retry_ms: u64,
    fresh: bool,
    next_notice_ms: u64,
    failed: u32,
    last_failed_ms: u64,
    recovered: bool,
}

impl Fault {
    pub fn waiting(&self, now: u64) -> bool {
        self.message.is_some() && now < self.retry_ms
    }
    pub fn fail(&mut self, now: u64, reason: String, delay: u64) {
        if self.message.is_none() {
            self.fresh = true;
        }
        self.failed = self.failed.saturating_add(1);
        self.last_failed_ms = now;
        self.recovered = false;
        self.message = Some(reason);
        self.retry_ms = now.saturating_add(delay);
    }
    pub fn take_warning(&mut self) -> Option<&str> {
        // Some operating systems alternate failed sends with neutral
        // no-ops. Keep counting them without flooding the tray.
        if std::mem::take(&mut self.fresh) && self.last_failed_ms >= self.next_notice_ms {
            self.next_notice_ms = self.last_failed_ms.saturating_add(300_000);
            self.message.as_deref()
        } else {
            None
        }
    }
    pub fn blocked(&self) -> bool {
        self.message.is_some()
    }
    pub fn report(&self, now: u64) -> Delivery {
        Delivery {
            failures: self.failed,
            seconds_ago: if self.failed == 0 {
                0
            } else {
                now.saturating_sub(self.last_failed_ms) / 1000
            },
            retrying: self.blocked(),
            recovered: self.recovered,
        }
    }
    pub fn clear(&mut self) {
        self.message = None;
        self.fresh = false;
        self.retry_ms = 0;
    }
    pub fn needs_recovery(&self) -> bool {
        self.failed != 0 && !self.recovered
    }
    pub fn success(&mut self) {
        self.clear();
        self.recovered = self.failed > 0;
    }
}

pub(super) fn all_unavailable(
    faults: &[Fault; SLOTS],
    ids: &[Option<u32>; SLOTS],
) -> Option<String> {
    let mut first = None;
    for (slot, id) in ids.iter().enumerate() {
        if id.is_some() {
            let message = faults[slot].message.as_ref()?;
            first.get_or_insert((slot, message));
        }
    }
    first.map(|(slot, message)| format!("Pad {} could not send Xbox input. {message}", slot + 1))
}

#[derive(Default)]
pub(super) struct PendingDesktop {
    pub fault: Fault,
    pub used: bool,
    current: DesktopState,
}

impl PendingDesktop {
    // Forget pending holds on pause. A neutral no-op is not evidence
    // that the OS will accept the next mapped action.
    pub fn pause(&mut self, now: u64, release: Result<(), String>) {
        self.current = DesktopState::default();
        self.fault.clear();
        if let Err(error) = release {
            self.fault.fail(now, error, 400);
        }
    }
    pub fn send(
        &mut self,
        now: u64,
        state: DesktopState,
        motion: [i32; 2],
        sink: impl FnOnce(DesktopState, [i32; 2]) -> Result<(), String>,
    ) {
        if self.fault.waiting(now) {
            self.current = state;
            self.current.mouse &= 31;
            return;
        }
        match sink(state, motion) {
            Ok(()) if state != DesktopState::default() || motion != [0; 2] => {
                self.used = true;
                self.fault.success();
            }
            Ok(()) => self.fault.clear(),
            Err(error) => {
                self.current = state;
                self.current.mouse &= 31;
                self.fault.fail(now, error, 400);
            }
        }
    }
    pub fn retry(
        &mut self,
        now: u64,
        sink: impl FnOnce(DesktopState, [i32; 2]) -> Result<(), String>,
    ) {
        if self.fault.blocked() && !self.fault.waiting(now) {
            self.send(now, self.current, [0; 2], sink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_history_survives_pause_and_requires_a_real_retry_to_claim_recovery() {
        let mut desktop = PendingDesktop::default();
        let none = DesktopState::default();
        let click = DesktopState { mouse: 1, ..none };
        desktop.send(50, click, [0; 2], |_, _| Err("private details".into()));
        assert!(desktop.fault.report(51).retrying);
        desktop.send(51, none, [0; 2], |_, _| panic!("backoff"));
        desktop.retry(450, |s, _| {
            assert_eq!(s, none);
            Ok(())
        });
        desktop.pause(451, Ok(()));
        assert_eq!(
            desktop.fault.report(5050),
            Delivery {
                failures: 1,
                seconds_ago: 5,
                ..Default::default()
            }
        );
        assert!(!desktop.used);
        desktop.send(5100, click, [0; 2], |_, _| Ok(()));
        assert!(desktop.used && desktop.fault.report(5150).recovered);
        desktop.pause(5300, Err("release blocked".into()));
        let last = desktop.fault.report(5500);
        assert_eq!(last.failures, 2);
        assert!(last.retrying && !last.recovered);
        desktop.retry(5800, |s, m| {
            assert_eq!((s, m), (none, [0; 2]));
            Ok(())
        });
        assert!(!desktop.fault.report(5800).retrying);
        let json = serde_json::to_string(&last).unwrap();
        assert!(!json.contains("private") && !json.contains("blocked"));
    }

    #[test]
    fn keep_other_pads_live_and_announce_one_outage_once() {
        let mut faults = std::array::from_fn(|_| Fault::default());
        let ids = [Some(11), None, Some(19), None];
        assert_eq!(all_unavailable(&faults, &ids), None);
        faults[0].fail(10, "busy".into(), 2000);
        assert_eq!(all_unavailable(&faults, &ids), None);
        assert!(faults[0].waiting(2009));
        assert_eq!(faults[0].take_warning(), Some("busy"));
        assert!(!faults[0].waiting(2010));
        faults[0].fail(2010, "busy".into(), 2000);
        assert_eq!(faults[0].take_warning(), None);
        faults[2].fail(2100, "closed".into(), 2000);
        assert!(all_unavailable(&faults, &ids).unwrap().contains("busy"));
        faults[0].clear();
        assert_eq!(all_unavailable(&faults, &ids), None);
        assert_eq!(all_unavailable(&faults, &[None; 4]), None);
    }
    #[test]
    fn resume_current_held_keys_only_and_retry_releases() {
        let mut p = PendingDesktop::default();
        let a = DesktopState {
            mouse: 0x20,
            keys: [1, 0, 0, 0],
        };
        let b = DesktopState {
            mouse: 0x42,
            keys: [0, 2, 0, 0],
        };
        p.send(0, a, [5, 6], |_, _| Err("busy".into()));
        assert_eq!(p.fault.take_warning(), Some("busy"));
        p.send(100, b, [7, 8], |_, _| panic!("retry during backoff"));
        p.retry(399, |_, _| panic!("early"));
        let mut sent = vec![];
        p.retry(400, |held, motion| {
            sent.push((held, motion));
            Ok(())
        });
        assert_eq!(sent, [(DesktopState { mouse: 2, ..b }, [0, 0])]);
        assert!(!p.fault.blocked());
        p.send(450, DesktopState::default(), [0, 0], |_, _| {
            Err("blocked".into())
        });
        assert_eq!(p.fault.take_warning(), None);
        p.retry(850, |held, motion| {
            sent.push((held, motion));
            Ok(())
        });
        assert_eq!(sent.last(), Some(&(DesktopState::default(), [0, 0])));
        p.retry(1200, |_, _| panic!("redundant"));
        p.send(300_100, b, [0; 2], |_, _| Err("blocked again".into()));
        assert_eq!(p.fault.take_warning(), Some("blocked again"));
        assert_eq!(p.fault.report(300_200).failures, 3);
    }
}
