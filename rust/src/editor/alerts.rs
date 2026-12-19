//! UI-side feedback. Gameplay motor pulses are already applied by the relay.
use super::{App, Editor, Request, Snapshot, strings};
use crate::ui::AlertForm;
use padrelay::{
    feedback::{self, BatteryWatch, Cue, Player, Power, Switch},
    layout::Layout,
};
use slint::{ModelRc, SharedString};
use std::path::Path;

// A pause, a status heartbeat and the first battery reading leave the
// physical device ID alone. Only an arrival or replacement gets a card.
fn arrivals(previous: &Snapshot, current: &Snapshot) -> Option<String> {
    let mut pads = String::new();
    let mut count = 0;
    for (slot, id) in current.ids.iter().enumerate() {
        if id.is_some() && *id != previous.ids[slot] {
            if count != 0 {
                pads.push_str(", ");
            }
            pads.push(char::from(b'1' + slot as u8));
            count += 1;
        }
    }
    match count {
        0 => None,
        1 => Some(format!("Pad {pads} connected")),
        _ => Some(format!("Pads {pads} connected")),
    }
}

#[derive(Default)]
pub(super) struct Alerts {
    watches: [Option<(u32, BatteryWatch)>; 4],
    player: Option<Player>,
    selected: usize,
}

impl Alerts {
    pub(super) fn speaker(&mut self) -> Result<&Player, String> {
        if self.player.is_none() {
            #[cfg(windows)]
            let sink = feedback::winmm_output()?;
            #[cfg(not(windows))]
            let sink = feedback::sdl_output(&padrelay::runtime::sdl_path()?)?;
            self.player = Some(Player::with_output(sink));
        }
        Ok(self.player.as_ref().unwrap())
    }
    pub(super) fn playback_failed(&self) -> bool {
        self.player.as_ref().is_some_and(Player::take_failure)
    }

    pub(super) fn stop_audio(&self) {
        if let Some(player) = &self.player {
            player.stop_playback();
        }
    }

    fn observe(&mut self, snapshot: &Snapshot, threshold: u8, playing: bool) -> Option<String> {
        let mut low = [0; 4];
        let mut count = 0;
        let mut lowest = 100;
        for (slot, watch) in self.watches.iter_mut().enumerate() {
            let (Some(id), Some(frame)) = (snapshot.ids[slot], snapshot.frames[slot]) else {
                *watch = None;
                continue;
            };
            let info = snapshot.devices[slot];
            if watch.as_ref().is_none_or(|(old, _)| *old != id) {
                *watch = Some((
                    id,
                    BatteryWatch::new(feedback::is_wired_product(info.product)),
                ));
            }
            let (_, watch) = watch.as_mut().unwrap();
            watch.set_threshold(threshold);
            if let Some(p) = watch.observe(
                Power::from_sdl(info.power),
                frame.battery.try_into().unwrap_or(-1),
                playing,
            ) {
                low[count] = (slot + 1) as u8;
                count += 1;
                lowest = lowest.min(p);
            }
        }
        if count == 0 {
            return None;
        }
        Some(if snapshot.ids.iter().flatten().count() == 1 {
            feedback::battery_notice(lowest)
        } else {
            feedback::battery_pads_notice(&low[..count], lowest, threshold)
        })
    }
}

fn transition(layout: &Layout, previous: usize, current: usize) -> Option<Switch> {
    let names = layout.names();
    let titles = names.iter().skip(1).map(String::as_str).collect::<Vec<_>>();
    feedback::switch_cue(&layout.cues(), &titles, previous, current)
}

fn sounds(dir: &Path, id: &str) -> (ModelRc<SharedString>, i32) {
    let mut values = vec![
        "Off".to_owned(),
        "Built-in chime".to_owned(),
        "Choose WAV…".to_owned(),
    ];
    let selected = match id {
        "" => 0,
        feedback::BUILTIN_SOUND => 1,
        _ => {
            let label = feedback::read_sound_label(dir, id);
            values.push(feedback::sound_title(id, label.as_deref()));
            3
        }
    };
    (strings(values), selected)
}

pub(super) fn import_sound(w: &App, editor: &Editor) -> Result<Option<String>, String> {
    let Some(path) = super::focus::pick_file(
        w,
        rfd::FileDialog::new()
            .set_title("Choose a WAV sound up to 3 seconds")
            .add_filter("PCM WAV", &["wav"]),
    ) else {
        return Ok(None);
    };
    let clip = feedback::import_wav(&path)?;
    editor.book.store.install_sound(
        &clip.id,
        &clip.wav,
        path.file_name().and_then(|f| f.to_str()),
    )?;
    Ok(Some(clip.id))
}

fn choose_sound(n: usize, w: &App, editor: &Editor) -> Result<Option<String>, String> {
    match n {
        0 => Ok(Some(String::new())),
        1 => Ok(Some(feedback::BUILTIN_SOUND.into())),
        2 => import_sound(w, editor),
        _ => Ok(None),
    }
}

fn edit(cue: &mut Cue, key: &str, n: usize) {
    let (strength, balance) = feedback::decode_vibration(cue.vibration).unwrap_or_default();
    match key {
        "alert-preset" => {
            cue.apply_preset(n);
        }
        "alert-strength" if n < feedback::STRENGTH_LABELS.len() => {
            cue.vibration = feedback::encode_vibration(n as u8, balance)
        }
        "alert-balance" if n < feedback::BALANCES.len() => {
            cue.vibration = feedback::encode_vibration(strength, n as u8)
        }
        "alert-duration" if n < feedback::PULSE_MS.len() => cue.pulse_ms = feedback::PULSE_MS[n],
        "alert-corner" if n < feedback::NOTICE_LABELS.len() => cue.notice = n as u8,
        _ => {}
    }
}

impl Editor {
    pub(super) fn connection_notice(&mut self, w: &App, previous: &Snapshot) {
        use slint::ComponentHandle;
        let title = if w.get_playing() || (self.opening && !w.window().is_visible()) {
            "PadRelay"
        } else if self.background.away(w) {
            "PadRelay · Input paused"
        } else {
            return;
        };
        if let Some(text) = arrivals(previous, &self.snapshot) {
            self.notify(title, &text, 0, 2400, false);
        }
    }

    pub(super) fn check_batteries(&mut self, w: &App) {
        if let Some(text) = self.alerts.observe(
            &self.snapshot,
            self.book.library.battery_alert,
            w.get_playing(),
        ) {
            self.notify(
                "Low controller battery",
                &text,
                0,
                feedback::BATTERY_NOTICE_MS,
                true,
            );
        }
    }
    pub(super) fn on_switch(
        &mut self,
        w: &App,
        slot: usize,
        profile: usize,
        previous: usize,
        current: usize,
        testing: bool,
    ) {
        let Some(p) = self.book.library.profile(profile) else {
            return;
        };
        if let Some(cue) = transition(&p.layout, previous, current) {
            self.announce(w, slot, &cue, testing);
        }
    }
    fn announce(&mut self, w: &App, slot: usize, cue: &Switch, testing: bool) {
        let label = if self.snapshot.ids.iter().flatten().count() > 1 {
            feedback::pad_prefix((slot + 1) as u8, &cue.label)
        } else {
            cue.label.clone()
        };
        if cue.wants_notice() {
            self.notify(
                "Active set",
                &label,
                cue.corner,
                feedback::SET_NOTICE_MS,
                false,
            );
        }
        // A simulated press in offline mode must have no system effects.
        if self.shell.offline {
            if w.get_page() == "alerts" {
                w.set_hint(
                    format!("Previewing {label}. Sound and vibration are silent in offline mode.")
                        .into(),
                );
            }
            return;
        }
        if !testing || w.get_page() == "alerts" {
            w.set_hint(format!("Active set   ·   {label}").into());
        }
        if cue.wants_audio() {
            match self.alerts.speaker() {
                Ok(speaker) => speaker.play_cue(self.book.store.sounds_dir(), cue),
                Err(e) => w.set_hint(e.into()),
            }
        }
        if testing
            && cue.wants_rumble()
            && self.snapshot.ids[slot].is_some()
            && let Err(e) = self.send(Request::Rumble {
                slot,
                low: cue.low,
                high: cue.high,
                ms: cue.duration_ms,
            })
        {
            w.set_hint(e.into());
        }
    }

    pub(super) fn alert_command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if cmd == "alerts" {
            self.alerts.selected = if w.get_testing() {
                if self.preview.layer > 0 {
                    self.preview.layer
                } else {
                    w.get_example().max(1) as usize
                }
            } else {
                self.layer.max(1)
            };
            w.set_listening(false);
            w.set_capturing(false);
            w.set_page("alerts".into());
            w.set_hint("Test uses your changes immediately. Save to keep them.".into());
        } else if cmd == "alert-game-sample" {
            if self.snapshot.ids[self.slot].is_none() {
                return Err("Connect a controller to try game vibration.".into());
            }
            if let Some((low, high, ms)) =
                feedback::sample_game_motors(self.book.profile().layout.reduction())
            {
                self.send(Request::Rumble {
                    slot: self.slot,
                    low,
                    high,
                    ms,
                })?;
            }
        } else if matches!(cmd, "alert-preview-on" | "alert-preview-off") {
            let set = self.alerts.selected;
            let (from, to) = if cmd.ends_with("-on") {
                (0, set)
            } else {
                (set, 0)
            };
            self.on_switch(w, self.slot, self.book.current, from, to, true);
        }
        Ok(())
    }

    pub(super) fn change_alerts(&mut self, w: &App, key: &str, n: usize) -> Result<(), String> {
        let layout = &self.book.profile().layout;
        match key {
            "alert-set" if n + 1 < layout.layer_count() => self.alerts.selected = n + 1,
            "alert-game" if n <= 100 => {
                let reduction = 100 - n as u8;
                if layout.reduction() != reduction {
                    self.book.remember(self.layer, self.source, false, key);
                    self.book.profile_mut().layout.set_reduction(reduction)?;
                }
            }
            "alert-battery" if n <= 10 => {
                let threshold = (n * 5) as u8;
                if threshold != self.book.library.battery_alert {
                    self.book.remember(self.layer, self.source, true, "");
                    self.book.library.battery_alert = threshold;
                }
            }
            _ => {
                let set = self.alerts.selected;
                let Some(initial) = layout.cue(set) else {
                    return Ok(());
                };
                let mut cue = initial.clone();
                if matches!(key, "alert-on" | "alert-off") {
                    if let Some(id) = choose_sound(n, w, self)? {
                        if key == "alert-on" {
                            cue.on_sound = id;
                        } else {
                            cue.off_sound = id;
                        }
                    }
                } else {
                    edit(&mut cue, key, n);
                }
                if &cue != initial {
                    self.record();
                    self.book.profile_mut().layout.set_cue(set, cue)?;
                }
            }
        }
        self.refresh(w);
        Ok(())
    }

    pub(super) fn refresh_alerts(&self, w: &App) {
        if w.get_page() != "alerts" {
            return;
        }
        let layout = &self.book.profile().layout;
        let set = self.alerts.selected.min(layout.layer_count() - 1);
        let cue = layout.cue(set).cloned().unwrap_or_default();
        let dir = self.book.store.sounds_dir();
        let (on, on_index) = sounds(&dir, &cue.on_sound);
        let (off, off_index) = sounds(&dir, &cue.off_sound);
        let (strength, balance) = feedback::decode_vibration(cue.vibration).unwrap_or_default();
        let preset = cue.preset_index();
        let mut presets = feedback::PRESETS.map(|p| p.name).to_vec();
        let preset_index = if preset < 0 {
            presets.push("Custom");
            (presets.len() - 1) as i32
        } else {
            preset.into()
        };
        w.set_alert_form(AlertForm {
            names: strings(layout.names().into_iter().skip(1)),
            layer: set as i32 - 1,
            game: i32::from(100 - layout.reduction()),
            battery: i32::from(self.book.library.battery_alert / 5),
            presets: strings(presets),
            preset: preset_index,
            strengths: strings(feedback::STRENGTH_LABELS),
            strength: strength.into(),
            balances: strings(feedback::BALANCES.map(|b| b.name)),
            balance: balance.into(),
            durations: strings(feedback::PULSE_LABELS),
            duration: feedback::PULSE_MS
                .iter()
                .position(|v| *v == cue.pulse_ms)
                .unwrap_or_default() as i32,
            corners: strings(feedback::NOTICE_LABELS),
            corner: cue.notice.into(),
            on,
            off,
            on_index,
            off_index,
            connected: self.snapshot.ids[self.slot].is_some(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use padrelay::input::Frame;

    #[test]
    fn connection_card_names_only_arriving_slots_even_after_replacement() {
        let empty = Snapshot::default();
        let mut last = empty;
        last.ids[0] = Some(20);
        assert_eq!(arrivals(&empty, &last).as_deref(), Some("Pad 1 connected"));
        let mut next = last;
        next.frames[0] = Some(Frame {
            battery: 76,
            ..Frame::default()
        });
        next.time_ms = 1000;
        assert_eq!(arrivals(&last, &next), None);
        next.ids[1] = Some(21);
        next.ids[3] = Some(22);
        assert_eq!(
            arrivals(&last, &next).as_deref(),
            Some("Pads 2, 4 connected")
        );
        last = next;
        next.ids[0] = None;
        next.ids[3] = Some(23);
        assert_eq!(arrivals(&last, &next).as_deref(), Some("Pad 4 connected"));
        assert_eq!(arrivals(&next, &empty), None);
    }

    #[test]
    fn notices_are_per_pad_even_when_two_batteries_fall_together() {
        let mut state = Alerts::default();
        let mut snapshot = Snapshot::default();
        for slot in [0, 1, 3] {
            snapshot.ids[slot] = Some(slot as u32 + 10);
            snapshot.frames[slot] = Some(Frame {
                battery: 5,
                ..Frame::default()
            });
            snapshot.devices[slot].power = 1;
        }
        snapshot.devices[3].product = feedback::WIRED_PRODUCT;
        assert!(state.observe(&snapshot, 10, false).is_none());
        let notice = state.observe(&snapshot, 10, true).unwrap();
        assert!(notice.contains("1, 2") && !notice.contains("4"));
        assert!(state.observe(&snapshot, 10, true).is_none());
        snapshot.ids[1] = Some(100);
        assert!(
            state
                .observe(&snapshot, 10, true)
                .unwrap()
                .contains("Pad 2")
        );
        snapshot.devices[0].power = 3;
        assert!(state.observe(&snapshot, 10, true).is_none());
        snapshot.devices[0].power = 1;
        assert!(
            state
                .observe(&snapshot, 10, true)
                .unwrap()
                .contains("Pad 1")
        );
    }

    #[test]
    fn vibration_changes_keep_custom_sounds_and_use_the_new_motors() {
        let mut cue = Cue {
            on_sound: "chime".into(),
            ..Default::default()
        };
        for n in 0..feedback::PRESETS.len() {
            edit(&mut cue, "alert-preset", n);
            assert_eq!(cue.preset_index(), n as i8);
            assert!(cue.valid());
        }
        edit(&mut cue, "alert-balance", 2);
        edit(&mut cue, "alert-duration", 2);
        let (low, high, ms) = cue.motors(false);
        assert!(low > 0 && high == 0 && ms == 220);
        assert_eq!(cue.on_sound, "chime");
    }
}
