//! Local finder preferences. This is independent of profiles, backups, and
//! layout exchange. The relay accepts a known sound or an immutable WAV hash,
//! never a file path, device path or user-defined hardware commands.
use crate::{feedback, profiles::Store};
use serde::{Deserialize, Serialize};

pub(crate) mod audio;
mod melodies;
pub const LIMIT_SECONDS: u64 = 30;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tone {
    #[default]
    Ring,
    Trill,
    Ringback,
    Buzz,
    Beacon,
    Whistle,
    Echo,
    Custom,
}

impl Tone {
    /// The optional user clip is always the last entry.
    pub const ALL: [Self; 8] = [
        Self::Ring,
        Self::Trill,
        Self::Ringback,
        Self::Buzz,
        Self::Beacon,
        Self::Whistle,
        Self::Echo,
        Self::Custom,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Ring => "Phone ring",
            Self::Trill => "Rising trill",
            Self::Ringback => "Ringback",
            Self::Buzz => "Double buzz",
            Self::Beacon => "Beacon",
            Self::Whistle => "Pocket whistle",
            Self::Echo => "Soft echo",
            Self::Custom => "Local clip",
        }
    }

    pub fn streamed(self) -> bool {
        self != Self::Buzz && self.script().is_none()
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&t| t == self).unwrap()
    }

    pub(crate) fn script(self) -> Option<u8> {
        match self {
            Self::Ring => Some(0x0c),
            Self::Trill => Some(0x03),
            Self::Ringback => Some(0x0d),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Quiet,
    #[default]
    Normal,
    Strong,
}

impl Level {
    pub const ALL: [Self; 3] = [Self::Quiet, Self::Normal, Self::Strong];

    pub(crate) fn gain_db(self) -> i8 {
        match self {
            Self::Quiet => -14,
            Self::Normal => -6,
            Self::Strong => 0,
        }
    }

    pub(crate) fn vibration(self) -> u16 {
        match self {
            Self::Quiet => 16_000,
            Self::Normal => 34_000,
            Self::Strong => 54_000,
        }
    }
}

#[derive(Clone, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub tone: Tone,
    pub level: Level,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom: String,
}

impl Settings {
    /// Only the chosen private clip needs disk access. Built-in melodies
    /// render once per request and don't create a sound or profile file.
    pub fn wav(&self, sounds_dir: &std::path::Path) -> Result<Vec<u8>, &'static str> {
        if self.tone == Tone::Custom {
            feedback::read_stored_wav(sounds_dir, &self.custom).or_else(|_| {
                let root = sounds_dir.parent().ok_or(feedback::ERR_WAV_MISSING)?;
                crate::sounds::load(root, &self.custom)
            })
        } else {
            self.tone.melody().ok_or("Choose a melody or a WAV first.")
        }
    }

    pub fn valid(&self) -> bool {
        if self.custom.is_empty() {
            self.tone != Tone::Custom
        } else {
            feedback::valid_custom_id(&self.custom)
                || crate::sounds::BUILTINS.iter().any(|b| b.id == self.custom)
        }
    }
}

impl Store {
    pub(crate) const LOCATOR_FILE: &'static str = "padrelay-next-locator.json";

    pub fn finder_settings(&self) -> Result<Settings, String> {
        let path = self.directory().join(Self::LOCATOR_FILE);
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Ok(m) if m.len() <= 1024 => {}
            _ => return Err("Couldn’t read the saved controller sound.".into()),
        }
        let data = crate::profiles::read_bytes(&path)?;
        serde_json::from_slice::<Settings>(&data)
            .ok()
            .filter(Settings::valid)
            .ok_or_else(|| "Unrecognized controller sound settings.".into())
    }

    pub fn save_finder_settings(&self, settings: &Settings) -> Result<(), String> {
        if !settings.valid() {
            return Err("Choose a valid audio clip.".into());
        }
        if self.finder_settings()? != *settings {
            crate::profiles::write_bytes(
                &self.directory().join(Self::LOCATOR_FILE),
                &serde_json::to_vec(settings).map_err(|e| e.to_string())?,
                true,
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_sound_is_local_and_does_not_create_preferences() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path()).unwrap();
        let mut settings = store.finder_settings().unwrap();
        assert_eq!(settings.tone, Tone::Ring);
        store.save_finder_settings(&settings).unwrap();
        assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
        settings.tone = Tone::Custom;
        for bad in ["", "../demo.wav", "123", &"A".repeat(64)] {
            settings.custom = bad.to_owned();
            assert!(store.save_finder_settings(&settings).is_err());
        }
        settings.custom = "b".repeat(64);
        settings.level = Level::Strong;
        store.save_finder_settings(&settings).unwrap();
        assert_eq!(store.finder_settings().unwrap(), settings);
        assert!(!tmp.path().join("preferences.json").exists());
        assert_eq!(tmp.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn never_overwrite_unknown_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path()).unwrap();
        let path = tmp.path().join(Store::LOCATOR_FILE);
        let bytes = br#"{"tone":"Future","level":"Quiet"}"#;
        std::fs::write(&path, bytes).unwrap();
        assert!(store.finder_settings().is_err());
        assert!(store.save_finder_settings(&Settings::default()).is_err());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}
