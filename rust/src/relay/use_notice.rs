//! One status update per trip away from the editor. Observe the same ordered
//! button edges and samples as the mapper, without consuming or replaying any.
use super::{Edge, Frame, OutputReport, SLOTS, Snapshot};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputStatus {
    Paused,
    Playing,
    Starting,
    Unavailable,
    DesktopBlocked,
}

impl InputStatus {
    pub(super) fn for_pad(output: &OutputReport, slot: usize) -> Self {
        if !output.playing {
            Self::Paused
        } else if !output.connected[slot] || output.pads[slot].retrying {
            Self::Unavailable
        } else if output.desktop.retrying {
            Self::DesktopBlocked
        } else if !output.ready[slot] {
            Self::Starting
        } else {
            Self::Playing
        }
    }
}

pub(super) struct Watch {
    ticket: u32,
    ids: [Option<u32>; SLOTS],
    held: [u32; SLOTS],
}

// Ignore capacitive contact, resting drift and gyro noise. A trigger squeeze
// or deliberate stick movement should work even without a face button.
fn activity(frame: &Frame) -> u32 {
    let mut bits = frame.buttons as u32 & ((1 << 22) - 1);
    for (index, axis) in frame.axes.iter().enumerate() {
        let active = if index < 4 {
            axis.unsigned_abs() >= 10_000
        } else {
            *axis >= 6_000
        };
        bits |= u32::from(active) << (22 + index);
    }
    bits
}

impl Watch {
    pub(super) fn new(ticket: u32, current: &Snapshot) -> Self {
        Self {
            ticket,
            ids: current.ids,
            held: current
                .frames
                .each_ref()
                .map(|f| f.as_ref().map_or(0, activity)),
        }
    }
    fn press(&mut self, slot: usize, frame: &Frame) -> bool {
        let now = activity(frame);
        let previous = std::mem::replace(&mut self.held[slot], now);
        now & !previous != 0
    }
    pub(super) fn observe(&mut self, current: &Snapshot, edges: &[Edge]) -> Option<(u32, usize)> {
        for e in edges {
            if current.ids[e.slot] == Some(e.id)
                && self.ids[e.slot] == Some(e.id)
                && self.press(e.slot, &e.frame)
            {
                return Some((self.ticket, e.slot));
            }
        }
        for (slot, frame) in current.frames.iter().enumerate() {
            if self.ids[slot] != current.ids[slot] {
                self.ids[slot] = current.ids[slot];
                self.held[slot] = frame.as_ref().map_or(0, activity);
            } else if let Some(f) = frame
                && self.press(slot, f)
            {
                return Some((self.ticket, slot));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_holds_noise_and_replaced_pads_but_sees_intra_poll_taps() {
        let mut state = Snapshot::default();
        let mut frame = Frame {
            buttons: 1 | (1 << 27),
            axes: [800, -700, 50, 1200, 24, 64],
            ..Default::default()
        };
        state.ids[3] = Some(9);
        state.frames[3] = Some(frame);
        let mut watch = Watch::new(123, &state);
        frame.buttons |= 1 << 30;
        state.frames[3] = Some(frame);
        assert_eq!(watch.observe(&state, &[]), None);
        frame.buttons |= 1 << 3;
        state.ids[3] = Some(10);
        state.frames[3] = Some(frame);
        let tap = |id, buttons| Edge {
            id,
            slot: 3,
            time_ms: 30,
            frame: Frame { buttons, ..frame },
        };
        assert_eq!(watch.observe(&state, &[tap(9, 2), tap(10, 9)]), None);
        let taps = [tap(10, 0), tap(10, 1), tap(10, 0)];
        assert_eq!(watch.observe(&state, &taps), Some((123, 3)));
        assert_eq!(taps[1].frame.buttons, 1);
    }

    #[test]
    fn deliberate_motion_can_trigger_a_notice_and_failure_never_says_playing() {
        let mut s = Snapshot::default();
        s.ids[0] = Some(4);
        s.frames[0] = Some(Frame::default());
        for axis in 0..6 {
            let mut watch = Watch::new(5, &s);
            let mut moving = s;
            moving.frames[0].as_mut().unwrap().axes[axis] = if axis < 4 { i16::MIN } else { 9000 };
            assert_eq!(watch.observe(&moving, &[]), Some((5, 0)));
        }
        let mut o = OutputReport::default();
        let status = |out: &OutputReport| InputStatus::for_pad(out, 0);
        assert_eq!(status(&o), InputStatus::Paused);
        o.playing = true;
        assert_eq!(status(&o), InputStatus::Unavailable);
        o.connected[0] = true;
        assert_eq!(status(&o), InputStatus::Starting);
        o.ready[0] = true;
        assert_eq!(status(&o), InputStatus::Playing);
        o.pads[0].retrying = true;
        assert_eq!(status(&o), InputStatus::Unavailable);
        o.pads[0].retrying = false;
        o.desktop.retrying = true;
        assert_eq!(status(&o), InputStatus::DesktopBlocked);
    }
}
