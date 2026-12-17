//! Observe connection changes and Steam holds without consuming, delaying
//! or editing any input. Only Find controller can consume a Steam press.
use super::{
    Edge, FindStatus, Haptic, Input, Notice, Play, SLOTS, Snapshot, finder::Finder, notify,
};
use crate::{
    input::{AudioOutcome, Source},
    sounds::{Cue, Event, HOLD_MS, Selection},
};
use serde::{Deserialize, Serialize};

const STEAM: u64 = 1 << 10;
const BUTTONS: u64 = (1 << 22) - 1;
const SETTLE: u64 = 450;
const COOLDOWN: u64 = 3_000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Audition {
    pub ticket: u32,
    pub slot: usize,
    pub id: u32,
    pub product: u16,
    pub selection: Selection,
}

impl Audition {
    pub(super) fn valid(&self) -> bool {
        self.slot < SLOTS && self.id != 0 && self.ticket != 0 && self.selection.valid()
    }
}

#[derive(Default, Clone, Copy)]
struct Watch {
    initialized: bool,
    id: Option<u32>,
    stable_at: u64,
    connected: bool,
    announce: bool,
    lost: bool,
    cooldown: u64,
    steam: bool,
    held_since: Option<u64>,
}

impl Watch {
    fn connection(&mut self, id: Option<u32>, buttons: u64, now: u64) -> Option<Event> {
        if !self.initialized || id != self.id {
            // An app launch, source change or preferences update isn't a
            // physical connection. A power-on press isn't a shutdown hold.
            let announce =
                self.initialized && self.id.is_none() && !self.lost && now >= self.cooldown;
            self.lost = self.connected && id.is_none();
            self.connected = false;
            self.announce = announce && id.is_some();
            self.initialized = true;
            self.id = id;
            self.stable_at = now.saturating_add(SETTLE);
            self.steam = buttons & STEAM != 0;
            self.held_since = None;
            return None;
        }
        if now < self.stable_at {
            return None;
        }
        if self.lost {
            self.lost = false;
            return Some(Event::Disconnect);
        }
        self.connected = id.is_some();
        if self.announce {
            self.announce = false;
            self.cooldown = now.saturating_add(COOLDOWN);
            return Some(Event::Connect);
        }
        None
    }

    // Called for every ordered edge as well as the final sample. A release
    // and re-press inside one SDL poll must start a completely new hold.
    fn press(&mut self, buttons: u64, now: u64, blocked: bool) {
        let down = buttons & STEAM != 0;
        if !down || blocked || buttons & BUTTONS != STEAM {
            self.held_since = None;
        } else if !self.steam {
            self.held_since = Some(now);
        }
        self.steam = down;
    }

    fn goodbye(&mut self, now: u64) -> bool {
        if let Some(start) = self.held_since
            && now.saturating_sub(start) >= HOLD_MS
        {
            self.held_since = None;
            // Do not deliver a stale event after sleep or a stalled service.
            return now.saturating_sub(start) < HOLD_MS + 500;
        }
        false
    }
}

struct Voice {
    id: u32,
    ticket: Option<u32>,
    event: Option<Event>,
    steam_down: bool,
}

#[derive(Default)]
pub(super) struct Playback {
    cues: Option<Box<[Cue; 3]>>,
    watches: [Watch; SLOTS],
    voices: [Option<Voice>; SLOTS],
    pub editor_blocked: bool,
    active_count: u8,
}

impl Playback {
    pub fn active(&self) -> bool {
        self.cues.is_some() || self.active_count != 0
    }

    pub fn busy(&self, slot: usize) -> bool {
        self.active_count != 0 && self.voices[slot].is_some()
    }

    pub fn stop(&self, input: &Input, previews_only: bool) {
        for (i, v) in self.voices.iter().enumerate() {
            if v.as_ref()
                .is_some_and(|v| !previews_only || v.ticket.is_some())
            {
                input.stop_sound(i, false);
            }
        }
    }

    pub fn configure(&mut self, input: &Input, cues: Box<[Cue; 3]>) {
        self.stop(input, false);
        self.watches = Default::default();
        self.cues = cues.iter().any(|c| c.enabled).then_some(cues);
    }

    pub fn preview(&mut self, input: &mut Input, s: &Snapshot, q: Audition) -> Result<(), String> {
        let slot = q.slot;
        let status = if s.ids[slot] != Some(q.id)
            || s.devices[slot].product != q.product
            || s.frames[slot].is_none()
        {
            FindStatus::Disconnected
        } else if input.source() != Source::Direct {
            FindStatus::NoAudio
        } else if self.busy(slot) {
            input.stop_sound(slot, false);
            FindStatus::Unavailable
        } else if input.play_sound(slot, q.id, q.selection) {
            self.voices[slot] = Some(Voice {
                id: q.id,
                ticket: Some(q.ticket),
                event: None,
                steam_down: s.frames[slot].is_some_and(|f| f.buttons & STEAM != 0),
            });
            self.active_count += 1;
            FindStatus::Ringing
        } else {
            FindStatus::NoAudio
        };
        notify(Notice::SoundPreview(q.ticket, status))
    }

    fn service(
        &mut self,
        input: &mut Input,
        s: &Snapshot,
        slot: usize,
        buttons: u64,
        edges: &[Edge],
        blocked: bool,
    ) -> Result<(), String> {
        let Some(v) = self.voices[slot].as_mut() else {
            return Ok(());
        };
        let disconnected = s.ids[slot] != Some(v.id);
        if disconnected {
            input.stop_sound(slot, true);
        } else if v.event == Some(Event::SteamHold) {
            // A reserved binding, gesture cancellation or a profile switch
            // still wins, even if the chime had already started.
            if blocked
                || buttons & BUTTONS != STEAM
                || edges
                    .iter()
                    .any(|e| e.slot == slot && e.frame.buttons & BUTTONS != STEAM)
            {
                input.stop_sound(slot, false);
            }
        } else {
            for pressed in edges
                .iter()
                .filter(|e| e.slot == slot)
                .map(|e| e.frame.buttons)
                .chain(std::iter::once(buttons))
            {
                let down = pressed & STEAM != 0;
                if down && !v.steam_down {
                    input.stop_sound(slot, false);
                }
                v.steam_down = down;
            }
        }
        if let Some(outcome) = input.sound_result(slot) {
            if let Some(ticket) = v.ticket {
                let status = match outcome {
                    _ if disconnected => FindStatus::Disconnected,
                    AudioOutcome::Finished => FindStatus::Finished,
                    AudioOutcome::InvalidClip => FindStatus::InvalidClip,
                    AudioOutcome::NoAudio => FindStatus::NoAudio,
                    AudioOutcome::Disconnected => FindStatus::Disconnected,
                    AudioOutcome::Stopped => FindStatus::Stopped,
                };
                notify(Notice::SoundPreview(ticket, status))?;
            }
            self.voices[slot] = None;
            self.active_count -= 1;
        }
        Ok(())
    }

    pub fn observe(
        &mut self,
        input: &mut Input,
        s: &Snapshot,
        edges: &[Edge],
        play: &Play,
        finder: &Finder,
        haptics: &[Haptic; SLOTS],
    ) -> Result<(), String> {
        let now = s.time_ms;
        for (slot, haptic) in haptics.iter().enumerate() {
            let id = s.ids[slot];
            let buttons = s.frames[slot].map_or(0, |f| f.buttons);
            let blocked = if play.running {
                play.players[slot].block_goodbye
            } else {
                self.editor_blocked
            };
            self.service(input, s, slot, buttons, edges, blocked)?;
            let Some(cues) = &self.cues else { continue };
            let watch = &mut self.watches[slot];
            let mut event = watch.connection(id, buttons, now);
            let occupied = finder.owns(slot) || self.voices[slot].is_some();
            if id.is_some()
                && cues[Event::SteamHold as usize].enabled
                && input.source() == Source::Direct
            {
                let reserved = blocked || occupied || !watch.connected;
                for e in edges.iter().filter(|e| e.slot == slot) {
                    watch.press(e.frame.buttons, e.time_ms.min(now), reserved);
                }
                watch.press(buttons, now, reserved);
                if watch.goodbye(now) {
                    event = Some(Event::SteamHold);
                }
            }
            let Some(event) = event else { continue };
            let cue = &cues[event as usize];
            if !cue.enabled {
                continue;
            }
            if cue.on_pc {
                notify(Notice::Speaker(event))?;
                continue;
            }
            let Some(id) = id else { continue };
            if !occupied
                && input.source() == Source::Direct
                && haptic.sent == (0, 0)
                && haptic.until <= now
                && input.play_sound(slot, id, Selection::from_cue(cue, event))
            {
                self.voices[slot] = Some(Voice {
                    id,
                    ticket: None,
                    event: Some(event),
                    steam_down: watch.steam,
                });
                self.active_count += 1;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        actions::EDITOR,
        engine::{Binding, Mode},
        layout::{Layout, Shortcut},
        sounds::Settings,
    };

    #[test]
    fn silent_on_launch_and_debounce_connect_loss_and_flapping_links() {
        let mut w = Watch::default();
        assert_eq!(w.connection(Some(2), 0, 0), None);
        assert_eq!(w.connection(Some(2), 0, SETTLE), None);
        assert_eq!(w.connection(None, 0, 1000), None);
        assert_eq!(w.connection(Some(3), 0, 1250), None);
        assert_eq!(w.connection(Some(3), 0, 1750), None);
        assert_eq!(w.connection(None, 0, 1900), None);
        assert_eq!(w.connection(None, 0, 2350), Some(Event::Disconnect));
        assert_eq!(w.connection(None, 0, 4000), None);
        assert_eq!(w.connection(Some(4), 0, 4100), None);
        assert_eq!(w.connection(Some(4), 0, 4549), None);
        assert_eq!(w.connection(Some(4), 0, 4550), Some(Event::Connect));
        assert_eq!(w.connection(Some(4), 0, 6200), None);
        assert_eq!(w.connection(Some(5), 0, 6430), None);
        assert_eq!(w.connection(Some(5), 0, 7100), None);
    }

    #[test]
    fn wake_button_has_to_be_released_before_a_goodbye_can_play() {
        let mut w = Watch::default();
        w.connection(None, 0, 0);
        w.connection(Some(15), STEAM, 500);
        w.press(STEAM, 500, false);
        assert!(!w.goodbye(3500));
        w.press(0, 3600, false);
        w.press(STEAM, 3700, false);
        assert!(!w.goodbye(6699));
        assert!(w.goodbye(6700));
        w.press(STEAM, 6701, false);
        assert!(!w.goodbye(9701));
        w.press(0, 9800, false);
        w.press(STEAM, 9900, false);
        w.connection(Some(17), STEAM, 12800);
        assert!(!w.goodbye(12900));
    }

    #[test]
    fn rapid_release_repress_and_block_mid_hold_cannot_reuse_elapsed_time() {
        let mut w = Watch::default();
        w.press(STEAM, 0, false);
        w.press(0, 2999, false);
        w.press(STEAM, 3000, false);
        assert!(!w.goodbye(3001));
        w.press(STEAM, 3100, true);
        w.press(STEAM, 3200, false);
        assert!(!w.goodbye(6000));
        w.press(0, 6050, false);
        w.press(STEAM, 6100, false);
        w.press(STEAM | 1, 6200, false);
        w.press(STEAM, 6300, false);
        assert!(!w.goodbye(9100));
        w.press(0, 9150, false);
        w.press(STEAM, 9200, false);
        assert!(!w.goodbye(60_000)); // resumed from computer sleep
    }

    #[test]
    fn steam_actions_shortcuts_and_gyro_take_priority_with_no_input_consumption() {
        let mut l = Layout::default();
        assert!(!Settings::blocked_by(&l));
        l.set_digital(
            0,
            10,
            Binding {
                output: EDITOR,
                ..Default::default()
            },
        );
        assert!(!Settings::blocked_by(&l));
        l.set_digital(
            0,
            10,
            Binding {
                output: 1,
                mode: Mode::Long,
                delay_ms: 3000,
                ..Default::default()
            },
        );
        assert!(Settings::blocked_by(&l));
        let mut engine = l.engine();
        let mut w = Watch::default();
        for ms in [0, 1000, 2999, 3000, 3100] {
            w.press(STEAM, ms, Settings::blocked_by(&l));
            assert!(!w.goodbye(ms));
            let output = engine.update(STEAM, ms);
            assert_eq!(output & (1 << 1) != 0, ms >= 3000);
        }
        let mut l = Layout::default();
        l.add_layer("Aim", 10, false, 3000).unwrap();
        assert!(Settings::blocked_by(&l));
        let mut l = Layout::default();
        l.configure_set(
            None,
            "Combo",
            Shortcut {
                source: 0,
                second: Some(10),
                hold_ms: 200,
                toggle: true,
            },
        )
        .unwrap();
        assert!(Settings::blocked_by(&l));
        let mut l = Layout::default();
        let mut gyro = l.axis(0, 6);
        gyro.activation = "guide".parse().unwrap();
        gyro.target = crate::axis::Target::RightStick;
        l.set_axis(0, 6, gyro).unwrap();
        assert!(Settings::blocked_by(&l));
    }
}
