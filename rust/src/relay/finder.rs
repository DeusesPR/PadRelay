//! Only the relay sees the physical Steam button and knows whether the
//! original controller still occupies this slot. Stop here, before Test,
//! shortcut capture, the return-to-game shortcut, or live mappings see it.
use super::{Edge, Input, Notice, SLOTS, Snapshot, notify};
use crate::{
    input::Buffer,
    locator::{
        LIMIT_SECONDS, Settings, Tone,
        audio::{Clip, PACKET},
    },
    profiles,
};
use serde::{Deserialize, Serialize};

const STEAM: u64 = 1 << 10;
const SECOND: u64 = 1_000_000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Find {
    pub ticket: u32,
    pub slot: usize,
    pub id: u32,
    pub product: u16,
    pub sound: Settings,
    pub preview: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FindStatus {
    Ringing,
    Vibrating,
    Found,
    Stopped,
    Finished,
    TimedOut,
    Disconnected,
    InvalidClip,
    NoAudio,
    Unavailable,
}

impl FindStatus {
    pub fn active(self) -> bool {
        matches!(self, Self::Ringing | Self::Vibrating)
    }
}

pub(super) struct Search {
    pub request: Find,
    clip: Option<Clip>,
    start: u64,
    next: u64,
    phase: Phase,
    buzzing: bool,
    announced: bool,
    wait_release: bool,
    found: bool,
}

#[derive(Default)]
enum Phase {
    #[default]
    Begin,
    SecondBuzz,
    Clip {
        offset: usize,
        start: u64,
    },
    End,
}

impl Search {
    // Run on the command reader. Only a hash can select audio in the same
    // private, bounded sound store used for action set cues.
    pub fn prepare(request: Find) -> Self {
        let steam = request.product == crate::input::STEAM_VIRTUAL_PRODUCT;
        let streamed = request.sound.tone.streamed();
        let clip = if !steam && streamed && request.sound.valid() {
            profiles::root()
                .ok()
                .and_then(|dir| request.sound.wav(&dir.join("sounds")).ok())
                .and_then(|wav| Clip::encode(&wav, request.product, request.sound.level))
        } else {
            None
        };
        Self {
            buzzing: request.sound.tone == Tone::Buzz
                || !request.preview && (steam || (streamed && clip.is_none())),
            request,
            clip,
            start: 0,
            next: 0,
            phase: Phase::Begin,
            announced: false,
            wait_release: false,
            found: false,
        }
    }

    fn notice(&self, status: FindStatus) -> Result<(), String> {
        notify(Notice::Finder(self.request.ticket, status))
    }

    fn keep(&self, snapshot: &Snapshot) -> bool {
        let q = &self.request;
        q.slot < SLOTS
            && snapshot.ids[q.slot] == Some(q.id)
            && snapshot.devices[q.slot].product == q.product
            && snapshot.frames[q.slot].is_some()
    }

    fn step(&mut self, input: &mut Input, now: u64) -> Option<FindStatus> {
        let q = &self.request;
        if self.found {
            return Some(FindStatus::Found);
        }
        // The last sample still has to leave the device buffer. A single
        // 30-second preview gets a brief drain window. Find always stops at 30.
        let limit = LIMIT_SECONDS * SECOND + if q.preview { 350_000 } else { 0 };
        if now.saturating_sub(self.start) >= limit {
            return Some(FindStatus::TimedOut);
        }
        if now < self.next {
            return None;
        }
        match self.phase {
            Phase::Begin if self.buzzing => {
                if !input.buzz(q.slot, q.id, q.sound.level.vibration(), 210) {
                    return Some(FindStatus::Unavailable);
                }
                self.phase = Phase::SecondBuzz;
                self.next = now + 340_000;
            }
            Phase::Begin => {
                if let Some(script) = q.sound.tone.script() {
                    if !input.chime(q.slot, q.id, script, q.sound.level.gain_db()) {
                        return Some(FindStatus::NoAudio);
                    }
                    self.phase = Phase::End;
                    self.next = now
                        + if q.sound.tone == Tone::Trill {
                            700_000
                        } else {
                            1_600_000
                        };
                } else {
                    let Some(clip) = &self.clip else {
                        return Some(FindStatus::InvalidClip);
                    };
                    if !input.start_clip(q.slot, q.id, clip.format()) {
                        return Some(FindStatus::NoAudio);
                    }
                    // Allow time for a configuration response before sending PCM.
                    self.next = now + 12_000;
                    self.phase = Phase::Clip {
                        offset: 0,
                        start: self.next,
                    };
                }
            }
            Phase::SecondBuzz => {
                if !input.buzz(q.slot, q.id, q.sound.level.vibration(), 300) {
                    return Some(FindStatus::Unavailable);
                }
                self.phase = Phase::End;
                self.next = now + 310_000;
            }
            Phase::Clip { offset, start } => {
                let clip = self.clip.as_ref()?;
                match input.clip_buffer() {
                    Buffer::Failed => return Some(FindStatus::NoAudio),
                    Buffer::Full if now - self.next < 100_000 => return None,
                    Buffer::Full => return Some(FindStatus::NoAudio),
                    Buffer::Ready => {}
                }
                if !input.clip_packet(&clip.packet(offset)) {
                    return Some(FindStatus::NoAudio);
                }
                let offset = (offset + PACKET).min(clip.len());
                // Preserve fractional packet periods. If the host stalls,
                // shift the anchor instead of flooding the radio to catch up.
                let later = start + (now - self.next).saturating_sub(clip.elapsed_us(PACKET));
                self.next = later + clip.elapsed_us(offset);
                if offset == clip.len() {
                    self.next += 25_000;
                    self.phase = Phase::End;
                } else {
                    self.phase = Phase::Clip {
                        offset,
                        start: later,
                    };
                }
            }
            Phase::End => {
                if q.preview {
                    return Some(FindStatus::Finished);
                }
                input.end_chime();
                self.phase = Phase::Begin;
                self.next = now + 950_000;
            }
        }
        None
    }
}

#[derive(Default)]
pub(super) struct Finder {
    current: Option<Search>,
    // Stops survive the panel closing and a fast Play request. The next
    // fresh press after release follows the player's normal Steam binding.
    held: [Option<u32>; SLOTS],
}

impl Finder {
    pub fn engaged(&self) -> bool {
        self.current.is_some() || self.held != [None; SLOTS]
    }

    pub fn streaming(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|s| matches!(s.phase, Phase::Clip { .. }))
    }

    pub fn owns(&self, slot: usize) -> bool {
        self.current
            .as_ref()
            .is_some_and(|s| s.request.slot == slot)
    }

    pub fn begin(&mut self, mut s: Search, snapshot: &Snapshot, now: u64) -> Result<(), String> {
        if !s.keep(snapshot) {
            return s.notice(FindStatus::Disconnected);
        }
        let q = &s.request;
        if q.product == crate::input::STEAM_VIRTUAL_PRODUCT && !s.buzzing {
            return s.notice(FindStatus::NoAudio);
        }
        if !q.sound.valid() || (q.sound.tone.streamed() && s.clip.is_none() && !s.buzzing) {
            return s.notice(FindStatus::InvalidClip);
        }
        s.start = now * 1000;
        s.wait_release = self.held[q.slot] == Some(q.id)
            || snapshot.frames[q.slot].is_some_and(|f| f.buttons & STEAM != 0);
        self.current = Some(s);
        Ok(())
    }

    fn filter(&mut self, slot: usize, id: u32, buttons: &mut u64) {
        let pressed = *buttons & STEAM != 0;
        if let Some(s) = self.current.as_mut()
            && s.request.slot == slot
            && s.request.id == id
            && !s.found
        {
            if pressed && !s.wait_release {
                s.found = true;
            }
            if !pressed {
                s.wait_release = false;
            }
            self.held[slot] = pressed.then_some(id);
            *buttons &= !STEAM;
        } else if self.held[slot] == Some(id) {
            if !pressed {
                self.held[slot] = None;
            }
            *buttons &= !STEAM;
        }
    }

    fn filter_inputs(&mut self, snapshot: &mut Snapshot, edges: &mut [Edge]) {
        for e in edges {
            self.filter(e.slot, e.id, &mut e.frame.buttons);
        }
        for i in 0..SLOTS {
            if self.held[i] != snapshot.ids[i] {
                self.held[i] = None;
            }
            if let (Some(id), Some(f)) = (snapshot.ids[i], snapshot.frames[i].as_mut()) {
                self.filter(i, id, &mut f.buttons);
            }
        }
    }

    pub fn stop(&mut self, input: &mut Input, reason: FindStatus) -> Result<(), String> {
        if let Some(s) = self.current.take() {
            input.end_chime();
            if s.buzzing && s.announced {
                input.buzz(s.request.slot, s.request.id, 0, 0);
            }
            s.notice(reason)?;
        }
        Ok(())
    }

    pub fn poll(
        &mut self,
        input: &mut Input,
        snapshot: &mut Snapshot,
        edges: &mut [Edge],
    ) -> Result<(), String> {
        self.filter_inputs(snapshot, edges);
        let Some(s) = &mut self.current else {
            return Ok(());
        };
        if !s.keep(snapshot) {
            return self.stop(input, FindStatus::Disconnected);
        }
        let now = input.ticks_ns() / 1000;
        let mut outcome = s.step(input, now);
        if outcome == Some(FindStatus::NoAudio) && !s.request.preview {
            input.end_chime();
            s.phase = Phase::Begin;
            s.next = now;
            s.buzzing = true;
            s.announced = false;
            outcome = s.step(input, now);
        }
        if let Some(reason) = outcome {
            return self.stop(input, reason);
        }
        if !s.announced {
            s.announced = true;
            s.notice(if s.buzzing {
                FindStatus::Vibrating
            } else {
                FindStatus::Ringing
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Frame;

    fn snapshot(id: u32, buttons: u64) -> Snapshot {
        let mut s = Snapshot::default();
        s.ids[0] = Some(id);
        s.devices[0].product = 0x1302;
        s.frames[0] = Some(Frame {
            buttons,
            ..Default::default()
        });
        s
    }

    fn start(s: &Snapshot) -> Finder {
        let mut finder = Finder::default();
        let q = Find {
            ticket: 1,
            slot: 0,
            id: 11,
            product: 0x1302,
            sound: Settings::default(),
            preview: false,
        };
        finder.begin(Search::prepare(q), s, 0).unwrap();
        finder
    }

    #[test]
    fn require_a_new_steam_press_and_keep_the_next_tap_in_the_same_poll() {
        let mut s = snapshot(11, STEAM);
        let mut finder = start(&s);
        finder.filter_inputs(&mut s, &mut []);
        assert_eq!(s.frames[0].unwrap().buttons, 0);
        assert!(!finder.current.as_ref().unwrap().found);

        let mut edges = [0, STEAM | 1, 1, STEAM | 1, 1].map(|buttons| Edge {
            id: 11,
            slot: 0,
            frame: Frame {
                buttons,
                ..Default::default()
            },
            time_ms: 1,
        });
        finder.filter_inputs(&mut s, &mut edges);
        assert!(finder.current.as_ref().unwrap().found);
        assert_eq!(edges.map(|e| e.frame.buttons), [0, 1, 1, STEAM | 1, 1]);
        assert_eq!(finder.held[0], None);
    }

    #[test]
    fn closing_while_steam_is_down_cannot_leak_into_play_or_swallow_a_replacement() {
        let mut s = snapshot(11, 0);
        let mut finder = start(&s);
        s.frames[0].as_mut().unwrap().buttons = STEAM;
        finder.filter_inputs(&mut s, &mut []);
        finder.current = None;
        assert!(finder.engaged());
        let mut held = snapshot(11, STEAM | 2);
        finder.filter_inputs(&mut held, &mut []);
        assert_eq!(held.frames[0].unwrap().buttons, 2);
        let mut replacement = snapshot(12, STEAM);
        finder.filter_inputs(&mut replacement, &mut []);
        assert_eq!(replacement.frames[0].unwrap().buttons, STEAM);
        assert!(!finder.engaged());
    }
}
