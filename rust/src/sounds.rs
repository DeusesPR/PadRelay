//! Local connection sounds. Only opt-in, transient playback. The original
//! recordings, settings and local clip names never enter a shared layout.
use crate::{
    feedback,
    locator::Level,
    profiles::{self, Store},
};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[cfg(feature = "editor")]
pub mod import;
#[cfg(test)]
mod tests;

pub(crate) const SETTINGS_FILE: &str = "padrelay-next-sounds.json";
const CLIPS: &str = "controller-sounds";
const MAX_LIBRARY: usize = 24;
const MAX_SETTINGS: u64 = 32 * 1024;
pub const MAX_MS: u32 = 30_000;
pub const GOODBYE_MS: u32 = 1500;
pub const HOLD_MS: u64 = 3000;
const MAX_BYTES: u64 = 44 + 96_000 * 2 * 2 * (MAX_MS as u64 / 1000);
const DAMAGED: &str =
    "This clip is missing or damaged. Import it again or choose a built-in sound.";
const BAD_CONFIG: &str = "Couldn’t read controller sounds. Your settings have been left untouched.";

pub struct Builtin {
    pub id: &'static str,
    pub name: &'static str,
    pub wav: &'static [u8],
}

macro_rules! tone {
    ($id:literal, $name:literal) => {
        Builtin {
            id: $id,
            name: $name,
            wav: include_bytes!(concat!("../assets/chimes/", $id, ".wav")),
        }
    };
}

pub const BUILTINS: [Builtin; 8] = [
    tone!("glass-on", "Glass · Rise"),
    tone!("glass-off", "Glass · Fall"),
    tone!("arcade-on", "Arcade · Rise"),
    tone!("arcade-off", "Arcade · Fall"),
    tone!("orbit-on", "Orbit · Rise"),
    tone!("orbit-off", "Orbit · Fall"),
    tone!("velvet-on", "Velvet · Rise"),
    tone!("velvet-off", "Velvet · Fall"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    Connect,
    SteamHold,
    Disconnect,
}

impl Event {
    pub const ALL: [Self; 3] = [Self::Connect, Self::SteamHold, Self::Disconnect];

    pub fn limit_ms(self) -> u32 {
        if self == Self::SteamHold {
            GOODBYE_MS
        } else {
            MAX_MS
        }
    }

    pub fn default_cue(self) -> Cue {
        Cue {
            enabled: false,
            on_pc: self == Self::Disconnect,
            sound: BUILTINS[usize::from(self != Self::Connect)].id.into(),
            level: Level::Normal,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    pub enabled: bool,
    pub on_pc: bool,
    pub sound: String,
    pub level: Level,
}

/// Requests across the private relay pipe contain only preset names or
/// hashes. An audition can address exactly one short-lived local copy.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub sound: String,
    pub level: Level,
    pub draft: bool,
    pub goodbye: bool,
}

impl Selection {
    pub fn from_cue(cue: &Cue, event: Event) -> Self {
        Self {
            sound: cue.sound.clone(),
            level: cue.level,
            draft: false,
            goodbye: event == Event::SteamHold,
        }
    }

    pub fn valid(&self) -> bool {
        feedback::valid_custom_id(&self.sound) || (!self.draft && builtin(&self.sound).is_some())
    }

    pub fn audio(&self, root: &Path) -> Result<Vec<u8>, &'static str> {
        let mut wav = if self.draft {
            read_clip(root, &self.sound, true)?
        } else {
            load(root, &self.sound)?
        };
        if self.goodbye {
            limit(&mut wav, GOODBYE_MS)?;
        }
        Ok(wav)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub name: String,
    pub id: String,
    pub duration_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub events: [Cue; 3],
    pub library: Vec<Item>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            events: Event::ALL.map(Event::default_cue),
            library: vec![],
        }
    }
}

fn builtin(id: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|item| item.id == id)
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= 48
        && feedback::acceptable_label(&format!("{name}.wav"))
}

impl Settings {
    pub fn blocked_by(layout: &crate::layout::Layout) -> bool {
        layout.steam_hold_in_use()
    }

    pub fn valid_cues(cues: &[Cue; 3]) -> bool {
        cues[Event::Disconnect as usize].on_pc
            && !cues[Event::SteamHold as usize].on_pc
            && cues
                .iter()
                .all(|c| builtin(&c.sound).is_some() || feedback::valid_custom_id(&c.sound))
    }

    fn valid(&self) -> bool {
        self.library.len() <= MAX_LIBRARY
            && self.library.iter().enumerate().all(|(i, item)| {
                feedback::valid_custom_id(&item.id)
                    && valid_name(&item.name)
                    && (10..=MAX_MS).contains(&item.duration_ms)
                    && !self.library[..i].iter().any(|v| v.id == item.id)
            })
            && Self::valid_cues(&self.events)
            && self.events.iter().all(|c| self.contains(&c.sound))
    }

    pub fn cue(&self, event: Event) -> &Cue {
        &self.events[event as usize]
    }

    pub fn contains(&self, id: &str) -> bool {
        builtin(id).is_some() || self.library.iter().any(|v| v.id == id)
    }

    fn unique_name(&self, name: &str) -> String {
        let mut choice = name.to_owned();
        let mut n = 2;
        while self
            .sounds()
            .any(|(_, s, _)| s.eq_ignore_ascii_case(&choice))
        {
            let suffix = format!(" ({n})");
            choice = name.chars().take(48 - suffix.len()).collect();
            choice.push_str(&suffix);
            n += 1;
        }
        choice
    }

    pub fn sounds(&self) -> impl Iterator<Item = (&str, &str, u32)> {
        BUILTINS
            .iter()
            .map(|v| (v.id, v.name, duration_ms(v.wav).unwrap()))
            .chain(
                self.library
                    .iter()
                    .map(|v| (v.id.as_str(), v.name.as_str(), v.duration_ms)),
            )
    }

    pub fn any_enabled(&self) -> bool {
        self.events.iter().any(|c| c.enabled)
    }

    pub fn reset_events(&mut self) {
        self.events = Event::ALL.map(Event::default_cue);
    }
}

/// Only our exact, bounded PCM representation is eligible for playback.
/// A file extension, a valid hash or a duration from settings isn't proof
/// that the contents are safe to pass to a native audio device.
fn spec(wav: &[u8]) -> Option<(u32, usize, usize)> {
    if !(44..=MAX_BYTES).contains(&(wav.len() as u64))
        || &wav[..4] != b"RIFF"
        || &wav[8..16] != b"WAVEfmt "
        || &wav[36..40] != b"data"
    {
        return None;
    }
    let word = |i| u16::from_le_bytes([wav[i], wav[i + 1]]);
    let dword = |i| u32::from_le_bytes(wav[i..i + 4].try_into().unwrap());
    let rate = dword(24);
    let channels = word(22);
    let align = channels.checked_mul(2)?;
    let len = wav.len() - 44;
    if !matches!(channels, 1 | 2)
        || !(8000..=96000).contains(&rate)
        || dword(4) as usize != wav.len() - 8
        || dword(16) != 16
        || word(20) != 1
        || word(34) != 16
        || word(32) != align
        || dword(28) != rate * u32::from(align)
        || dword(40) as usize != len
        || !len.is_multiple_of(align as usize)
    {
        return None;
    }
    let frames = len / align as usize;
    if (frames as u64 * 1000) < u64::from(rate) * 10
        || frames as u64 * 1000 > u64::from(rate) * u64::from(MAX_MS)
    {
        return None;
    }
    Some((rate, channels as usize, frames))
}

pub fn duration_ms(wav: &[u8]) -> Option<u32> {
    let (rate, _, frames) = spec(wav)?;
    Some((frames as u64 * 1000).div_ceil(u64::from(rate)) as u32)
}

pub fn waveform(wav: &[u8], count: usize) -> Result<Vec<f32>, &'static str> {
    let (_, channels, frames) = spec(wav).ok_or(DAMAGED)?;
    let count = count.clamp(1, 2048);
    let samples = &wav[44..];
    Ok((0..count)
        .map(|i| {
            let start = i * frames / count;
            let end = ((i + 1) * frames / count).max(start + 1);
            let peak = samples[start * channels * 2..end * channels * 2]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| i16::from_le_bytes(*p).unsigned_abs())
                .max()
                .unwrap_or(0);
            (f32::from(peak) / 32768.0).sqrt()
        })
        .collect())
}

/// Shorten only the hold cue. A long original stays intact for the library,
/// Find, connection and PC playback. Fade the new edge instead of clicking.
pub fn limit(wav: &mut Vec<u8>, ms: u32) -> Result<(), &'static str> {
    let (rate, channels, frames) = spec(wav).ok_or(DAMAGED)?;
    let keep = (u64::from(ms.min(MAX_MS)) * u64::from(rate) / 1000) as usize;
    if keep < (rate as usize).div_ceil(100) {
        return Err(DAMAGED);
    }
    if keep >= frames {
        return Ok(());
    }
    let len = keep * channels * 2;
    wav.truncate(44 + len);
    wav[4..8].copy_from_slice(&(36 + len as u32).to_le_bytes());
    wav[40..44].copy_from_slice(&(len as u32).to_le_bytes());
    let fade = (rate as usize / 40).min(keep);
    for (n, frame) in wav[44..]
        .rchunks_exact_mut(channels * 2)
        .take(fade)
        .enumerate()
    {
        for pair in frame.as_chunks_mut::<2>().0 {
            let s = i16::from_le_bytes(*pair);
            pair.copy_from_slice(&((s as i32 * n as i32 / fade as i32) as i16).to_le_bytes());
        }
    }
    Ok(())
}

pub fn speaker_wav(mut wav: Vec<u8>, level: Level) -> Result<Vec<u8>, &'static str> {
    spec(&wav).ok_or(DAMAGED)?;
    let gain = 0.8 * 10.0_f32.powf(level.gain_db() as f32 / 20.0);
    for pair in wav[44..].as_chunks_mut::<2>().0 {
        let sample = i16::from_le_bytes(*pair);
        pair.copy_from_slice(&((sample as f32 * gain).round() as i16).to_le_bytes());
    }
    Ok(wav)
}

pub fn load(root: &Path, id: &str) -> Result<Vec<u8>, &'static str> {
    if let Some(sound) = builtin(id) {
        return Ok(sound.wav.to_vec());
    }
    read_clip(root, id, false)
}

fn read_clip(root: &Path, id: &str, draft: bool) -> Result<Vec<u8>, &'static str> {
    let file = feedback::sound_wav_name(id).ok_or(DAMAGED)?;
    let path = root.join(CLIPS).join(if draft {
        format!("preview-{file}")
    } else {
        file
    });
    let wav = feedback::read_bounded(&path, MAX_BYTES).map_err(|_| DAMAGED)?;
    if duration_ms(&wav).is_none() || feedback::sound_id(&wav) != id {
        return Err(DAMAGED);
    }
    Ok(wav)
}

pub fn settings(root: &Path) -> Result<Settings, String> {
    let path = root.join(SETTINGS_FILE);
    if matches!(path.symlink_metadata(), Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
        return Ok(Settings::default());
    }
    let data = feedback::read_bounded(&path, MAX_SETTINGS).map_err(|_| BAD_CONFIG)?;
    serde_json::from_slice::<Settings>(&data)
        .ok()
        .filter(Settings::valid)
        .ok_or_else(|| BAD_CONFIG.into())
}

impl Store {
    /// The editor owns this temporary PCM file until the preview is stopped.
    /// It cannot replace a saved clip or carry the original recording's tags.
    pub fn stage_sound(&self, wav: &[u8]) -> Result<(String, tempfile::TempPath), String> {
        spec(wav).ok_or(DAMAGED)?;
        let id = feedback::sound_id(wav);
        let root = self.directory();
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        if !profiles::regular_folder(root) {
            return Err(BAD_CONFIG.into());
        }
        let path = root.join(CLIPS).join(format!("preview-{id}.wav"));
        // A crash can leave an identical, unreferenced preview behind.
        // Reuse only a verified single-link file with exactly this content.
        if profiles::write_bytes(&path, wav, false).is_err()
            && read_clip(root, &id, true).as_deref() != Ok(wav)
        {
            return Err("Couldn’t prepare the controller preview.".into());
        }
        Ok((
            id,
            tempfile::TempPath::try_from_path(path).map_err(|e| e.to_string())?,
        ))
    }

    /// Changes to a profile must never undo, publish or copy these settings.
    /// Detect another running editor instead of silently discarding changes.
    pub fn save_sounds(&self, before: &Settings, next: &Settings) -> Result<(), String> {
        if !next.valid() {
            return Err("Choose a valid controller sound.".into());
        }
        let root = self.directory();
        if settings(root)? != *before {
            return Err("Controller sounds changed elsewhere. Reopen this page.".into());
        }
        if before == next {
            return Ok(());
        }
        let data = serde_json::to_vec(next).map_err(|e| e.to_string())?;
        profiles::write_bytes(&root.join(SETTINGS_FILE), &data, true)
    }

    pub fn add_clip(
        &self,
        current: &Settings,
        name: &str,
        wav: &[u8],
        event: Option<Event>,
    ) -> Result<Settings, String> {
        let duration_ms = duration_ms(wav).ok_or(DAMAGED)?;
        if !valid_name(name) {
            return Err("Choose a short clip name without slashes or colons.".into());
        }
        let id = feedback::sound_id(wav);
        let mut next = current.clone();
        if !current.library.iter().any(|v| v.id == id) {
            if current.library.len() >= MAX_LIBRARY {
                return Err(format!(
                    "Your library holds {MAX_LIBRARY} clips. Remove a clip first."
                ));
            }
            next.library.push(Item {
                name: current.unique_name(name),
                id: id.clone(),
                duration_ms,
            });
        }
        // A Find clip belongs to the same library but must never change
        // a connection sound. Explicit event assignments keep their on/off state.
        if let Some(event) = event {
            next.events[event as usize].sound = id.clone();
        }
        let root = self.directory();
        if settings(root)? != *current {
            return Err(BAD_CONFIG.into());
        }
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        if !profiles::regular_folder(root) {
            return Err(BAD_CONFIG.into());
        }
        let file = root
            .join(CLIPS)
            .join(feedback::sound_wav_name(&id).unwrap());
        let created = load(root, &id).is_err();
        if created {
            profiles::write_bytes(&file, wav, false)?;
        }
        if let Err(e) = self.save_sounds(current, &next) {
            if created
                && settings(root).is_ok_and(|s| !s.contains(&id))
                && load(root, &id).as_deref() == Ok(wav)
            {
                let _ = std::fs::remove_file(file);
            }
            return Err(e);
        }
        Ok(next)
    }

    pub fn remove_clip(&self, current: &Settings, id: &str) -> Result<Settings, String> {
        let file = feedback::sound_wav_name(id).ok_or(DAMAGED)?;
        if !current.library.iter().any(|item| item.id == id) {
            return Err("Choose a custom clip.".into());
        }
        let mut next = current.clone();
        next.library.retain(|item| item.id != id);
        for event in Event::ALL {
            if next.cue(event).sound == id {
                next.events[event as usize] = event.default_cue();
            }
        }
        self.save_sounds(current, &next)?;
        // Never follow links, erase a source, or delete an unrelated file
        // just because it was placed under a previously valid name.
        if load(self.directory(), id).is_ok() {
            let _ = std::fs::remove_file(self.directory().join(CLIPS).join(file));
        }
        Ok(next)
    }
}
