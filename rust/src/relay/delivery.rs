//! Failures are local to one virtual pad or the shared desktop. Never replay
//! old clicks, wheel ticks or relative motion after a blocked desktop recovers.
use super::{DesktopState, SLOTS};

#[derive(Default)]
pub(super) struct Fault {
    message: Option<String>,
    retry_ms: u64,
    fresh: bool,
}

impl Fault {
    pub fn waiting(&self, now: u64) -> bool {
        self.message.is_some() && now < self.retry_ms
    }
    pub fn fail(&mut self, now: u64, reason: String, delay: u64) {
        if self.message.is_none() {
            self.fresh = true;
        }
        self.message = Some(reason);
        self.retry_ms = now.saturating_add(delay);
    }
    pub fn take_warning(&mut self) -> Option<&str> {
        if std::mem::take(&mut self.fresh) {
            self.message.as_deref()
        } else {
            None
        }
    }
    pub fn blocked(&self) -> bool {
        self.message.is_some()
    }
    pub fn clear(&mut self) {
        *self = Self::default();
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
    current: DesktopState,
}

impl PendingDesktop {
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
        assert_eq!(p.fault.take_warning(), Some("blocked"));
        p.retry(850, |held, motion| {
            sent.push((held, motion));
            Ok(())
        });
        assert_eq!(sent.last(), Some(&(DesktopState::default(), [0, 0])));
        p.retry(1200, |_, _| panic!("redundant"));
    }
}
