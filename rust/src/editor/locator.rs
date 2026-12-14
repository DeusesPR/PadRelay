use super::{App, Editor, Request, strings};
use crate::ui::FinderInfo;
use padrelay::{
    feedback,
    locator::{LIMIT_SECONDS, Level, Settings, Tone},
    relay::{Find, FindStatus},
};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Finder {
    settings: Option<Settings>,
    ticket: u32,
    pending: Option<Instant>,
    preview: bool,
    message: String,
    custom_title: String,
}

impl Finder {
    fn active(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn reset(&mut self) {
        self.pending = None;
        self.message.clear();
    }
}

impl Editor {
    pub(super) fn cancel_locator(&mut self) -> Result<(), String> {
        if self.finder.active() {
            self.finder.reset();
            self.send(Request::StopLocator)?;
        }
        Ok(())
    }

    pub(super) fn finder_status(&mut self, w: &App, ticket: u32, result: FindStatus) {
        if self.finder.ticket != ticket || !self.finder.active() {
            return;
        }
        // A physical acknowledgement returns to the editor immediately.
        // Keep one-shot previews in the picker so sounds can be compared.
        if result == FindStatus::Found && !self.finder.preview && w.get_page() == "locator" {
            self.finder.reset();
            w.set_page("".into());
            self.refresh(w);
            w.set_hint(format!("Found Pad {}. Normal controls restored.", self.slot + 1).into());
            return;
        }
        let buzz = self
            .finder
            .settings
            .as_ref()
            .is_some_and(|s| s.tone == Tone::Buzz);
        self.finder.message = match result {
            FindStatus::Ringing => "Playing on the controller",
            FindStatus::Vibrating if buzz => "Vibrating",
            FindStatus::Vibrating => "Audio unavailable. Vibrating instead.",
            FindStatus::Found => "Found! Normal controls restored.",
            FindStatus::Stopped => "Stopped",
            FindStatus::Finished => "Preview complete",
            FindStatus::TimedOut => "Search ended after 30 seconds",
            FindStatus::Disconnected => "Search ended. Pad disconnected.",
            FindStatus::NoAudio => "Can’t play this sound. Try USB-C or Double buzz.",
            FindStatus::InvalidClip => "Choose a WAV with a clear, audible sound.",
            FindStatus::Unavailable => "Can’t reach this pad. Check the connection.",
        }
        .to_owned();
        if !result.active() {
            self.finder.pending = None;
        }
        self.refresh_locator(w);
    }

    pub(super) fn locator_tick(&mut self, w: &App, pad_changed: bool) {
        if w.get_page() != "locator" {
            if self.finder.active() {
                let _ = self.cancel_locator();
            }
            return;
        }
        if self.client.is_none() || (pad_changed && self.snapshot.ids[self.slot].is_some()) {
            self.finder.reset();
        }
        if pad_changed {
            self.refresh_locator(w);
        }
        if let Some(started) = self.finder.pending {
            let seconds = LIMIT_SECONDS.saturating_sub(started.elapsed().as_secs()) as i32;
            if w.get_locator_seconds() != seconds {
                w.set_locator_seconds(seconds);
            }
        }
    }

    pub(super) fn refresh_locator(&self, w: &App) {
        if w.get_page() != "locator" {
            return;
        }
        let Some(settings) = &self.finder.settings else {
            return;
        };
        let connected = self.client.is_some() && self.snapshot.ids[self.slot].is_some();
        let names = Tone::ALL
            .into_iter()
            .filter(|t| *t != Tone::Custom || !settings.custom.is_empty())
            .map(Tone::title);
        let custom = settings.tone == Tone::Custom;
        w.set_finder_info(FinderInfo {
            connected,
            active: self.finder.active(),
            preview: self.finder.preview,
            streamed: settings.tone.streamed(),
            buzz: settings.tone == Tone::Buzz,
            tones: strings(names),
            tone: settings.tone.index() as i32,
            level: Level::ALL
                .iter()
                .position(|l| l == &settings.level)
                .unwrap() as i32,
            custom: if custom {
                self.finder.custom_title.as_str().into()
            } else {
                "".into()
            },
            status: self.finder.message.as_str().into(),
        });
    }

    fn save_locator(&mut self, w: &App, settings: Settings) -> Result<(), String> {
        let result = self.book.store.save_finder_settings(&settings);
        self.finder.settings = Some(settings);
        self.finder.message.clear();
        self.refresh_locator(w);
        result.map_err(|_| "Using this sound for now. Couldn’t save the selection.".to_owned())
    }

    pub(super) fn choose_locator(&mut self, w: &App, key: &str, n: usize) -> Result<(), String> {
        if w.get_page() != "locator" || self.finder.active() || w.get_playing() {
            return Ok(());
        }
        let Some(mut settings) = self.finder.settings.clone() else {
            return Ok(());
        };
        match key {
            "locator-tone" if n < Tone::ALL.len() => settings.tone = Tone::ALL[n],
            "locator-level" if n < Level::ALL.len() => settings.level = Level::ALL[n],
            _ => return Ok(()),
        }
        if settings.valid() {
            self.save_locator(w, settings)?;
        }
        Ok(())
    }

    pub(super) fn locator_command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if cmd == "locator" {
            if self.finder.settings.is_none() {
                let settings = self.book.store.finder_settings().unwrap_or_default();
                self.finder.settings = Some(settings);
            }
            self.finder.reset();
            self.load_custom_label();
            w.set_listening(false);
            w.set_capturing(false);
            w.set_page("locator".into());
            w.set_hint("Sound choices stay on this PC and don’t change your layouts.".into());
            self.refresh_locator(w);
            return Ok(());
        }
        if w.get_page() != "locator" {
            return Ok(());
        }
        if cmd == "locator-stop" {
            self.cancel_locator()?;
            self.finder.message = "Stopped".into();
            self.refresh_locator(w);
            return Ok(());
        }
        if self.finder.active() {
            return Ok(());
        }
        let Some(mut settings) = self.finder.settings.clone() else {
            return Ok(());
        };
        match cmd {
            "locator-import" => {
                let Some(id) = super::alerts::import_sound(self)? else {
                    return Ok(());
                };
                settings.custom = id;
                settings.tone = Tone::Custom;
                let result = self.save_locator(w, settings);
                self.load_custom_label();
                self.refresh_locator(w);
                result?;
            }
            "locator-listen" if settings.tone.streamed() && !self.shell.offline => {
                let wav = settings.wav(&self.book.store.sounds_dir())?;
                self.alerts.speaker()?.submit(&feedback::playback_wav(&wav));
                w.set_hint("Playing on this PC. The controller will sound different.".into());
            }
            "locator-start" | "locator-preview" => {
                let slot = self.slot;
                let id = self.snapshot.ids[slot].ok_or("Select a connected controller.")?;
                let preview = cmd == "locator-preview";
                self.finder.ticket = self.finder.ticket.wrapping_add(1);
                if settings.tone != Tone::Custom {
                    settings.custom.clear();
                }
                self.send(Request::Locate(Find {
                    ticket: self.finder.ticket,
                    slot,
                    id,
                    product: self.snapshot.devices[slot].product,
                    sound: settings,
                    preview,
                }))?;
                self.finder.preview = preview;
                self.finder.pending = Some(Instant::now());
                self.finder.message = "Starting…".into();
                w.set_locator_seconds(LIMIT_SECONDS as i32);
                self.refresh_locator(w);
            }
            _ => {}
        }
        Ok(())
    }

    fn load_custom_label(&mut self) {
        if let Some(s) = &self.finder.settings
            && !s.custom.is_empty()
        {
            let name = feedback::read_sound_label(&self.book.store.sounds_dir(), &s.custom);
            self.finder.custom_title = feedback::sound_title(&s.custom, name.as_deref());
        }
    }
}
