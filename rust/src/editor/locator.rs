use super::{App, Editor, Request, strings};
use crate::ui::FinderInfo;
use padrelay::{
    feedback,
    locator::{LIMIT_SECONDS, Level, Settings, Tone},
    relay::{Find, FindStatus},
};
use std::time::{Duration, Instant};

const HINT: &str = "Sound choices stay on this PC and don’t change your controls.";

#[derive(Default)]
pub(super) struct Finder {
    settings: Option<Settings>,
    ticket: u32,
    pending: Option<Instant>,
    preview: bool,
    speaker_until: Option<Instant>,
    message: String,
    custom_title: String,
}

impl Finder {
    pub(super) fn listening(&self) -> bool {
        self.speaker_until.is_some()
    }

    pub(super) fn active(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn reset(&mut self) {
        self.pending = None;
        self.message.clear();
    }
}

impl Editor {
    pub(super) fn stop_locator_pc(&mut self) {
        if self.finder.speaker_until.take().is_some() {
            self.alerts.stop_audio();
        }
    }

    pub(super) fn cancel_locator(&mut self) -> Result<(), String> {
        if self.sounds.reading_for_find() {
            self.sounds.cancel_read();
        }
        self.stop_locator_pc();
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
            FindStatus::InvalidClip => "Choose a clip with a clear, audible sound.",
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
            if self.finder.active() || self.finder.listening() {
                let _ = self.cancel_locator();
            }
            return;
        }
        if self
            .finder
            .speaker_until
            .is_some_and(|t| Instant::now() >= t)
        {
            self.finder.speaker_until = None;
            w.set_hint(HINT.into());
            self.refresh_locator(w);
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
        // Keep the original seven finder choices first, followed by the
        // shared local library and any pre-library WAV the player chose.
        let mut names: Vec<&str> = Tone::ALL
            .into_iter()
            .take(Tone::Custom.index())
            .map(Tone::title)
            .collect();
        let custom = settings.tone == Tone::Custom;
        let mut tone = settings.tone.index();
        for (id, name) in self.locator_clips(settings) {
            if custom && settings.custom == id {
                tone = names.len();
            }
            names.push(name);
        }
        w.set_finder_info(FinderInfo {
            connected,
            loading: self.sounds.reading_for_find(),
            active: self.finder.active(),
            listening: self.finder.listening(),
            preview: self.finder.preview,
            streamed: settings.tone.streamed(),
            buzz: settings.tone == Tone::Buzz,
            tones: strings(names),
            tone: tone as i32,
            level: Level::ALL
                .iter()
                .position(|l| l == &settings.level)
                .unwrap() as i32,
            custom,
            status: self.finder.message.as_str().into(),
        });
    }

    fn locator_clips<'a>(
        &'a self,
        settings: &'a Settings,
    ) -> impl Iterator<Item = (&'a str, &'a str)> {
        let legacy = (!settings.custom.is_empty()
            && !self.sounds.settings.contains(&settings.custom))
        .then_some((settings.custom.as_str(), self.finder.custom_title.as_str()));
        self.sounds
            .settings
            .sounds()
            .map(|(id, name, _)| (id, name))
            .chain(legacy)
    }

    fn save_locator(&mut self, w: &App, settings: Settings) -> Result<(), String> {
        let result = self.book.store.save_finder_settings(&settings);
        self.finder.settings = Some(settings);
        self.finder.message.clear();
        self.refresh_locator(w);
        result.map_err(|_| "Using this sound for now. Couldn’t save the selection.".to_owned())
    }

    pub(super) fn choose_locator(&mut self, w: &App, key: &str, n: usize) -> Result<(), String> {
        if w.get_page() != "locator"
            || self.finder.active()
            || self.sounds.reading_for_find()
            || self.presence.playing
        {
            return Ok(());
        }
        let Some(mut settings) = self.finder.settings.clone() else {
            return Ok(());
        };
        match key {
            "locator-tone" if n < Tone::Custom.index() => settings.tone = Tone::ALL[n],
            "locator-tone" => {
                let index = n - Tone::Custom.index();
                let Some((id, _)) = self.locator_clips(&settings).nth(index) else {
                    return Ok(());
                };
                settings.custom = id.to_owned();
                settings.tone = Tone::Custom;
            }
            "locator-level" if n < Level::ALL.len() => settings.level = Level::ALL[n],
            _ => return Ok(()),
        }
        if settings.valid() {
            self.stop_locator_pc();
            w.set_hint(HINT.into());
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
            w.set_hint(HINT.into());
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
        if self.finder.active() || self.sounds.reading_for_find() {
            return Ok(());
        }
        if self.finder.listening() {
            self.stop_locator_pc();
            self.refresh_locator(w);
            w.set_hint(HINT.into());
            if cmd == "locator-listen" {
                return Ok(());
            }
        }
        let Some(mut settings) = self.finder.settings.clone() else {
            return Ok(());
        };
        match cmd {
            "locator-import" => {
                self.sounds.pick_audio(w, Some(settings.level))?;
                self.refresh_locator(w);
            }
            "locator-listen" if settings.tone.streamed() && !self.shell.offline => {
                let wav = settings.wav(&self.book.store.sounds_dir())?;
                let ms = padrelay::sounds::duration_ms(&wav).ok_or("Choose another sound.")?;
                self.alerts.speaker()?.preview(wav, settings.level);
                self.finder.speaker_until =
                    Some(Instant::now() + Duration::from_millis(u64::from(ms) + 100));
                self.finder.message.clear();
                self.refresh_locator(w);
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
            && !self.sounds.settings.contains(&s.custom)
        {
            let name = feedback::read_sound_label(&self.book.store.sounds_dir(), &s.custom);
            self.finder.custom_title = feedback::sound_title(&s.custom, name.as_deref());
        }
    }

    pub(super) fn reload_finder(&mut self) {
        self.finder.settings = None;
    }
}
