//! The same local sound library and event controls on both desktops.
use super::{App, Editor, Request, confirm, model, strings};
use crate::ui::SoundForm;
use padrelay::{
    locator::{self, Level, Tone},
    profiles::Store,
    relay::{Audition, FindStatus},
    sounds::{
        self, Event, GOODBYE_MS, MAX_MS, Selection, Settings,
        import::{EXTENSIONS, Track},
    },
};
use slint::{ModelRc, SharedString};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const BARS: usize = 144;
const HINT: &str =
    "Import MP3, WAV, FLAC, Ogg, M4A or AIFF up to 64 MB. Save clips up to 30 seconds.";

struct Trim {
    track: Track,
    finder: Option<Level>,
    start: u32,
    length: u32,
    wave: ModelRc<f32>,
}

impl Trim {
    // A start point near the end temporarily shortens the selection.
    // Moving it back restores the length the player actually chose.
    fn length(&self) -> u32 {
        self.length.min(self.track.duration_ms() - self.start)
    }
}

struct Reader {
    cancel: Arc<AtomicBool>,
    finder: Option<Level>,
    worker: JoinHandle<Result<(Track, Vec<f32>), &'static str>>,
}

struct Playing {
    ticket: Option<u32>,
    started: Instant,
    ms: u32,
    _file: Option<tempfile::TempPath>,
}

pub(super) struct Panel {
    pub settings: Settings,
    event: Event,
    loader: Option<Reader>,
    trim: Option<Trim>,
    preview: Option<Playing>,
    next_ticket: u32,
    message: String,
    wave: ModelRc<f32>,
    duration: u32,
    blocked: bool,
}

impl Panel {
    pub fn new(store: &Store) -> Self {
        // Unknown or unreadable preferences always start silent. The editor
        // reports the problem when the user opens Controller sounds.
        Self {
            settings: sounds::settings(store.directory()).unwrap_or_default(),
            event: Event::Connect,
            loader: None,
            trim: None,
            preview: None,
            next_ticket: 0,
            message: String::new(),
            wave: Default::default(),
            duration: 0,
            blocked: false,
        }
    }

    fn select(&mut self, store: &Store) {
        let cue = self.settings.cue(self.event);
        let clip = Selection::from_cue(cue, self.event).audio(store.directory());
        self.wave = Default::default();
        self.duration = 0;
        self.message.clear();
        match clip {
            Ok(wav) => {
                self.wave = model(sounds::waveform(&wav, BARS).unwrap_or_default().into_iter());
                self.duration = sounds::duration_ms(&wav).unwrap_or_default();
            }
            Err(e) => self.message = e.into(),
        }
    }

    pub(super) fn reading_for_find(&self) -> bool {
        self.loader
            .as_ref()
            .is_some_and(|job| job.finder.is_some() && !job.cancel.load(Ordering::Relaxed))
    }

    pub(super) fn cancel_read(&self) {
        if let Some(job) = &self.loader {
            job.cancel.store(true, Ordering::Release);
        }
    }

    pub(super) fn pick_audio(&mut self, w: &App, finder: Option<Level>) -> Result<(), String> {
        if let Some(path) = super::focus::pick_file(
            w,
            rfd::FileDialog::new()
                .set_title("Choose a recording to trim")
                .add_filter("Audio files", EXTENSIONS),
        ) {
            self.read_file(path, finder)?;
        }
        Ok(())
    }

    fn read_file(&mut self, path: PathBuf, finder: Option<Level>) -> Result<(), String> {
        if self.loader.is_some() {
            return Err("A recording is already loading.".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let worker = std::thread::Builder::new()
            .name("padrelay-import".into())
            .spawn(move || {
                let track = Track::open(&path, &flag)?;
                let bars = track.waveform(BARS);
                Ok((track, bars))
            })
            .map_err(|_| "Couldn’t start the audio reader.")?;
        self.loader = Some(Reader {
            cancel,
            worker,
            finder,
        });
        self.message = "Reading the recording…".into();
        Ok(())
    }

    fn receive(&mut self, w: &App) -> bool {
        if !self
            .loader
            .as_ref()
            .is_some_and(|job| job.worker.is_finished())
        {
            return false;
        }
        let job = self.loader.take().unwrap();
        let result = job
            .worker
            .join()
            .unwrap_or(Err("Couldn’t read this audio file."));
        let origin = if job.finder.is_some() {
            "locator"
        } else {
            "sounds"
        };
        if job.cancel.load(Ordering::Relaxed) || w.get_page() != origin {
            return true;
        }
        match result {
            Ok((track, bars)) => {
                w.set_sound_name(track.name.as_str().into());
                let length = track.duration_ms().min(if job.finder.is_some() {
                    MAX_MS
                } else {
                    self.event.limit_ms()
                });
                self.trim = Some(Trim {
                    track,
                    finder: job.finder,
                    start: 0,
                    length,
                    wave: model(bars.into_iter()),
                });
                w.set_page("sounds".into());
                self.message.clear();
                w.set_hint(if job.finder.is_some() {
                    "Save this clip to use it for Find. Your automatic sounds will stay the same."
                } else {
                    "Preview your selection before saving it to the local library."
                }.into());
            }
            Err(e) => {
                self.message.clear();
                w.set_hint(e.into());
            }
        }
        true
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.cancel_read();
    }
}

fn time(ms: u32) -> String {
    if ms < 60_000 {
        format!("{}.{:03} s", ms / 1000, ms % 1000)
    } else {
        format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
    }
}

impl Editor {
    /// Show the recording in the trimmer. Opening a file must never play it,
    /// add it to the library, or enable any of the automatic sounds.
    pub fn review_sound(&mut self, w: &App, file: PathBuf) {
        let result = self.sound_command(w, "sounds").and_then(|()| {
            let path = std::path::absolute(file).map_err(|_| "Choose a local audio file.")?;
            self.sounds.read_file(path, None)
        });
        if let Err(e) = result {
            w.set_hint(e.into());
        }
        self.refresh_sounds(w);
    }

    pub(super) fn sync_sound_cues(&mut self, w: &App) {
        self.sounds.blocked = false;
        if self.client.is_some() && self.sounds.settings.any_enabled() {
            if let Err(e) = self.send(Request::SoundCues(Box::new(
                self.sounds.settings.events.clone(),
            ))) {
                w.set_hint(e.into());
            }
            self.protect_holds(w);
        }
    }

    fn protect_holds(&mut self, w: &App) {
        if self.client.is_none()
            || !self.sounds.settings.cue(Event::SteamHold).enabled
            || w.get_playing()
        {
            return;
        }
        let blocked = w.get_testing()
            || w.get_creating()
            || w.get_capturing()
            || w.get_listening()
            || w.get_page() == "cal"
            || Settings::blocked_by(&self.book.profile().layout);
        if self.sounds.blocked != blocked && self.send(Request::BlockGoodbye(blocked)).is_ok() {
            self.sounds.blocked = blocked;
        }
    }

    fn save_events(&mut self, w: &App, next: Settings) -> Result<(), String> {
        self.book.store.save_sounds(&self.sounds.settings, &next)?;
        self.adopt_events(w, next)
    }

    fn adopt_events(&mut self, w: &App, next: Settings) -> Result<(), String> {
        let changed = next.events != self.sounds.settings.events;
        self.sounds.settings = next;
        self.sounds.message.clear();
        if changed && self.client.is_some() {
            self.send(Request::SoundCues(Box::new(
                self.sounds.settings.events.clone(),
            )))?;
            self.protect_holds(w);
        }
        w.set_hint(HINT.into());
        Ok(())
    }

    pub(super) fn refresh_sounds(&self, w: &App) {
        if w.get_page() != "sounds" {
            return;
        }
        let panel = &self.sounds;
        let settings = &panel.settings;
        let cue = settings.cue(panel.event);
        let trim = panel.trim.as_ref();
        let choice = settings
            .sounds()
            .position(|(id, _, _)| id == cue.sound)
            .unwrap_or(0);
        let title = |id: &str| -> SharedString {
            settings
                .sounds()
                .find(|(k, _, _)| *k == id)
                .map_or("Missing clip", |(_, s, _)| s)
                .into()
        };
        let duration = if let Some(t) = trim {
            format!("{}  ·  {} Hz", time(t.track.duration_ms()), t.track.rate)
        } else if panel.duration == 0 {
            "Unavailable".into()
        } else if panel.event == Event::SteamHold && panel.duration == GOODBYE_MS {
            format!("{}  ·  Goodbye", time(panel.duration))
        } else {
            time(panel.duration)
        };
        let start = trim.map_or(0, |t| t.start);
        let length = trim.map_or(0, Trim::length);
        w.set_sound_form(SoundForm {
            event_index: panel.event as i32,
            enabled: cue.enabled,
            on_pc: cue.on_pc,
            level: Level::ALL.iter().position(|l| *l == cue.level).unwrap() as i32,
            choices: strings(settings.sounds().map(|(_, name, _)| name)),
            choice: choice as i32,
            current: model(settings.events.iter().map(|c| title(&c.sound))),
            states: model(settings.events.iter().map(|c| c.enabled)),
            custom: choice >= sounds::BUILTINS.len(),
            ready: trim.is_some() || panel.duration > 0,
            connected: self.client.is_some() && self.snapshot.ids[self.slot].is_some(),
            desktop: !self.shell.offline,
            steam: self.route.steam(),
            reserved: Settings::blocked_by(&self.book.profile().layout),
            status: panel.message.as_str().into(),
            duration: duration.into(),
            loading: panel.loader.is_some(),
            preview: panel
                .preview
                .as_ref()
                .map_or(0, |p| if p.ticket.is_some() { 2 } else { 1 }),
            trimming: trim.is_some(),
            total: trim.map_or(0, |t| t.track.duration_ms() as i32),
            start: start as i32,
            length: length as i32,
            start_label: time(start).into(),
            length_label: time(length).into(),
            wave: trim.map_or_else(|| panel.wave.clone(), |t| t.wave.clone()),
        });
    }

    pub(super) fn change_sound(&mut self, w: &App, key: &str, n: usize) -> Result<(), String> {
        if w.get_page() != "sounds" || w.get_playing() || self.sounds.loader.is_some() {
            return Ok(());
        }
        if key == "sound-event" && self.sounds.trim.is_none() {
            if let Some(&event) = Event::ALL.get(n) {
                self.stop_sound_preview(w);
                self.sounds.event = event;
                self.sounds.select(&self.book.store);
            }
        } else if self.sounds.preview.is_some() {
            return Ok(());
        } else if let Some(t) = self.sounds.trim.as_mut() {
            let total = t.track.duration_ms();
            match key {
                "sound-start" => t.start = (n as u32).min(total - 10),
                "sound-length" => t.length = (n as u32).clamp(10, MAX_MS.min(total - t.start)),
                _ => return Ok(()),
            }
            self.sounds.message.clear();
        } else {
            let mut next = self.sounds.settings.clone();
            let cue = &mut next.events[self.sounds.event as usize];
            match key {
                "sound-enabled" => cue.enabled = n != 0,
                "sound-level" if n < Level::ALL.len() => cue.level = Level::ALL[n],
                "sound-output" if self.sounds.event == Event::Connect => cue.on_pc = n == 1,
                "sound-choice" => {
                    let Some((id, _, _)) = self.sounds.settings.sounds().nth(n) else {
                        return Ok(());
                    };
                    cue.sound = id.to_string();
                }
                _ => return Ok(()),
            }
            self.save_events(w, next)?;
            if key == "sound-choice" {
                self.sounds.select(&self.book.store);
            }
        }
        self.refresh_sounds(w);
        Ok(())
    }

    pub(super) fn stop_sound_preview(&mut self, w: &App) {
        if let Some(playing) = self.sounds.preview.take() {
            if playing.ticket.is_some() {
                let _ = self.send(Request::StopSound);
            } else {
                self.alerts.stop_audio();
            }
        }
        w.set_sound_progress(0.0);
    }

    pub(super) fn pc_preview_failed(&mut self, w: &App) {
        if self.finder.listening() {
            self.stop_locator_pc();
            self.refresh_locator(w);
        }
        if self
            .sounds
            .preview
            .as_ref()
            .is_some_and(|p| p.ticket.is_none())
        {
            self.stop_sound_preview(w);
            self.refresh_sounds(w);
        }
    }

    pub(super) fn leave_sounds(&mut self, w: &App) {
        self.stop_sound_preview(w);
        self.sounds.trim = None;
        self.sounds.cancel_read();
        self.sounds.message.clear();
        w.set_sound_name("".into());
        w.set_hint("Game input is paused while you edit.".into());
    }

    pub(super) fn sounds_tick(&mut self, w: &App, pad_changed: bool) {
        self.protect_holds(w);
        let updated = self.sounds.receive(w);
        if w.get_page() != "sounds" {
            if updated {
                self.refresh_locator(w);
            }
            if self.sounds.preview.is_some() || self.sounds.trim.is_some() {
                self.leave_sounds(w);
            }
            return;
        }
        let mut refresh = updated || pad_changed;
        if let Some(p) = &self.sounds.preview {
            let elapsed = p.started.elapsed();
            if pad_changed && p.ticket.is_some() {
                self.stop_sound_preview(w);
                self.sounds.message = "Pad changed. Preview stopped.".into();
                w.set_hint(HINT.into());
            } else if elapsed
                >= Duration::from_millis(
                    u64::from(p.ms) + if p.ticket.is_some() { 2000 } else { 100 },
                )
            {
                if p.ticket.is_some() {
                    self.stop_sound_preview(w);
                }
                self.sounds.preview = None;
                self.sounds.message.clear();
                w.set_sound_progress(0.0);
                w.set_hint(HINT.into());
                refresh = true;
            } else {
                w.set_sound_progress(
                    (elapsed.as_secs_f32() * 1000.0 / p.ms.max(1) as f32).min(1.0),
                );
            }
        }
        if refresh {
            self.refresh_sounds(w);
        }
    }

    pub(super) fn connection_sound(&mut self, w: &App, event: Event) {
        let cue = self.sounds.settings.cue(event);
        if self.shell.offline
            || self.sounds.preview.is_some()
            || self.finder.listening()
            || !cue.enabled
            || !cue.on_pc
        {
            return;
        }
        match self.alerts.speaker() {
            Ok(speaker) => speaker.play_local(
                self.book.store.directory().to_owned(),
                Selection::from_cue(cue, event),
            ),
            Err(e) => w.set_hint(e.into()),
        }
    }

    pub(super) fn sound_status(&mut self, w: &App, ticket: u32, status: FindStatus) {
        if self.sounds.preview.as_ref().and_then(|p| p.ticket) != Some(ticket) {
            return;
        }
        if status.active() {
            return;
        }
        self.sounds.preview = None;
        w.set_sound_progress(0.0);
        match status {
            FindStatus::Finished | FindStatus::Stopped | FindStatus::Found => {
                self.sounds.message.clear();
                w.set_hint(HINT.into());
            }
            FindStatus::InvalidClip => w.set_hint(
                "Choose a clearer sound. This clip didn’t produce an audible haptic signal.".into(),
            ),
            FindStatus::Disconnected => w.set_hint("The controller disconnected.".into()),
            _ => w.set_hint("Couldn’t play that clip. Check PadRelay input or try USB-C.".into()),
        }
        self.refresh_sounds(w);
    }

    fn audition(&mut self, w: &App, pad: bool) -> Result<(), String> {
        if self.shell.offline || self.sounds.preview.is_some() || self.sounds.loader.is_some() {
            return Ok(());
        }
        let cue = self.sounds.settings.cue(self.sounds.event);
        let mut selection = Selection::from_cue(cue, self.sounds.event);
        let mut temp = None;
        let ms = if let Some(t) = &self.sounds.trim {
            selection.level = t.finder.unwrap_or(cue.level);
            let wav = t.track.clip(t.start, t.length())?;
            if pad {
                let (hash, path) = self.book.store.stage_sound(&wav)?;
                selection.sound = hash;
                selection.draft = true;
                // Audition the entire trim. Enabling a goodbye still cuts
                // the automatic version to the available shutdown window.
                selection.goodbye = false;
                temp = Some(path);
            } else {
                self.alerts.speaker()?.preview(wav, selection.level);
            }
            t.length()
        } else {
            if self.sounds.duration == 0 {
                return Err("Choose another sound first.".into());
            }
            if !pad {
                self.alerts
                    .speaker()?
                    .play_local(self.book.store.directory().into(), selection.clone());
            }
            self.sounds.duration
        };
        let ticket = if pad {
            if self.route.steam() {
                return Err("Choose PadRelay input to play audio through the controller.".into());
            }
            let slot = self.slot;
            let id = self.snapshot.ids[slot].ok_or("Connect a pad to preview this sound.")?;
            self.sounds.next_ticket = self.sounds.next_ticket.wrapping_add(1).max(1);
            let ticket = self.sounds.next_ticket;
            self.send(Request::PreviewSound(Audition {
                ticket,
                slot,
                id,
                product: self.snapshot.devices[slot].product,
                selection,
            }))?;
            Some(ticket)
        } else {
            None
        };
        self.sounds.preview = Some(Playing {
            ticket,
            started: Instant::now(),
            ms,
            _file: temp,
        });
        self.sounds.message.clear();
        w.set_hint(
            if pad {
                "Press Steam or click Stop playback to stop the preview."
            } else {
                "Controller haptics sound different from speakers."
            }
            .into(),
        );
        Ok(())
    }

    fn save_trim(&mut self, w: &App) -> Result<(), String> {
        let Some(t) = &self.sounds.trim else {
            return Ok(());
        };
        let wav = t.track.clip(t.start, t.length())?;
        let finder = t.finder;
        let next = self.book.store.add_clip(
            &self.sounds.settings,
            w.get_sound_name().trim(),
            &wav,
            finder.is_none().then_some(self.sounds.event),
        )?;
        if let Some(level) = finder {
            self.sounds.settings = next;
            let settings = locator::Settings {
                tone: Tone::Custom,
                custom: padrelay::feedback::sound_id(&wav),
                level,
            };
            self.book.store.save_finder_settings(&settings)?;
            self.reload_finder();
            self.leave_sounds(w);
            self.locator_command(w, "locator")?;
            w.set_hint("Clip saved. Choose Find to ring your controller.".into());
            return Ok(());
        }
        self.sounds.trim = None;
        w.set_sound_name("".into());
        let result = self.adopt_events(w, next);
        self.sounds.select(&self.book.store);
        self.sounds.message = "Clip saved to your local library.".into();
        result
    }

    fn delete_clip(&mut self, w: &App) -> Result<(), String> {
        let id = &self.sounds.settings.cue(self.sounds.event).sound;
        if !padrelay::feedback::valid_custom_id(id) {
            return Ok(());
        }
        if !confirm(
            "Remove this clip?",
            "This turns off any controller sounds using this clip and resets Find if needed. Your original recording stays in place.",
        ) {
            return Ok(());
        }
        let store = &self.book.store;
        let mut find = store.finder_settings()?;
        if &find.custom == id {
            find.custom.clear();
            if find.tone == Tone::Custom {
                find.tone = Tone::Ring;
            }
            store.save_finder_settings(&find)?;
            self.finder = Default::default();
        }
        let next = store.remove_clip(&self.sounds.settings, id)?;
        self.adopt_events(w, next)?;
        self.sounds.select(&self.book.store);
        w.set_hint("Clip removed. Your original file is unchanged.".into());
        Ok(())
    }

    pub(super) fn sound_command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if cmd == "sounds" {
            let settings = sounds::settings(self.book.store.directory())?;
            self.sounds.settings = settings;
            self.sounds.select(&self.book.store);
            w.set_listening(false);
            w.set_capturing(false);
            w.set_page("sounds".into());
            w.set_hint(HINT.into());
        } else if w.get_page() != "sounds" {
            return Ok(());
        } else if cmd == "sound-stop" || cmd == "sound-cancel" {
            self.stop_sound_preview(w);
            if cmd == "sound-cancel" {
                let finder = self.sounds.trim.take().and_then(|t| t.finder);
                w.set_sound_name("".into());
                if finder.is_some() {
                    return self.locator_command(w, "locator");
                }
            }
            self.sounds.message.clear();
            w.set_hint(HINT.into());
        } else if self.sounds.loader.is_none() && self.sounds.preview.is_none() {
            match cmd {
                "sound-pad" | "sound-pc" => self.audition(w, cmd == "sound-pad")?,
                "sound-add" => self.save_trim(w)?,
                _ if self.sounds.trim.is_some() => return Ok(()),
                "sound-import" => self.sounds.pick_audio(w, None)?,
                "sound-reset" => {
                    let mut settings = self.sounds.settings.clone();
                    settings.reset_events();
                    self.save_events(w, settings)?;
                    self.sounds.select(&self.book.store);
                    self.sounds.message =
                        "Automatic sounds are off. Your library is unchanged.".into();
                }
                "sound-delete" => self.delete_clip(w)?,
                "sound-finder" => {
                    let cue = self.sounds.settings.cue(self.sounds.event);
                    self.book.store.save_finder_settings(&locator::Settings {
                        tone: Tone::Custom,
                        level: cue.level,
                        custom: cue.sound.clone(),
                    })?;
                    self.reload_finder();
                    self.sounds.message =
                        "Find controller will use this sound and strength.".into();
                }
                _ => return Ok(()),
            }
        }
        self.refresh_sounds(w);
        Ok(())
    }
}
