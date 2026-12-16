//! Private settings belonging to the earlier desktop app. Only the explicit
//! "Earlier profiles" picker may look beside its own local config files.
//! Opening a shared file or an arbitrary .conf never searches for audio.
use super::{MIB, Proposal, feedback, from_file, linux_library, read, regular_folder};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::Path};

pub fn earlier_profiles(config_parent: &Path) -> Result<Vec<Proposal>, String> {
    let data = config_parent.join("PadRelay/data");
    let linux = config_parent.join("padrelay");
    for windows in [cfg!(windows), !cfg!(windows)] {
        let root = if windows { &data } else { &linux };
        if !regular_folder(root) {
            continue;
        }
        let mut items = if windows {
            let path = data.join("standalone-profiles.json");
            if !path.is_file() {
                continue;
            }
            from_file(&path)?
        } else {
            let index = linux.join("games.json");
            let default = linux.join("profile.conf");
            if index.is_file() {
                linux_library(&index, Some(&Signals::load(&linux)))?
            } else if default.is_file() {
                let mut items = from_file(&default)?;
                Signals::load(&linux).apply("", &mut items[0]);
                items
            } else {
                continue;
            }
        };
        // Keep just the lookup directory. WAVs are read by their SHA-256
        // names after opt-in, never when building the list or a preview.
        let sounds = root.join("sounds");
        if regular_folder(&sounds) {
            for item in &mut items {
                if item.has_audio() {
                    item.earlier_sounds = Some(sounds.clone());
                }
            }
        }
        return Ok(items);
    }
    Err("No PadRelay Legacy profiles found. Use Import to choose standalone-profiles.json, games.json or a .conf file.".into())
}

// The Linux editor stores cues under game id and normalized action-set name,
// independently of its .conf files. Keep this legacy schema out of shared JSON.
#[derive(Default)]
pub(super) struct Signals {
    games: BTreeMap<String, BTreeMap<String, Option<feedback::Cue>>>,
    warning: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct LinuxCue {
    vibration: u8,
    notice: u8,
    pulse_ms: u16,
    on_sound: String,
    off_sound: String,
}

impl LinuxCue {
    fn decode(value: serde_json::Value) -> Option<feedback::Cue> {
        let c: Self = serde_json::from_value(value).ok()?;
        let cue = feedback::Cue {
            notice: c.notice,
            vibration: c.vibration,
            pulse_ms: if c.vibration == 0 { 0 } else { c.pulse_ms },
            on_sound: c.on_sound,
            off_sound: c.off_sound,
        };
        cue.valid().then_some(cue)
    }
}

fn key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Signals {
    fn load(root: &Path) -> Self {
        let path = root.join("feedback.json");
        if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return Self::default();
        }
        read(&path, MIB).ok().and_then(|b| Self::parse(&b)).unwrap_or_else(|| Self {
            warning: Some("The earlier vibration and alert settings could not be read. Your controls are still available.".into()),
            ..Default::default()
        })
    }

    fn parse(data: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Settings {
            version: u32,
            profiles: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
            #[serde(default)]
            battery_alert: u8,
        }
        let settings: Settings = serde_json::from_slice(data).ok()?;
        if settings.version != 1 {
            return None;
        }
        let mut signals = Self::default();
        if settings.battery_alert > 0 && feedback::valid_threshold(settings.battery_alert) {
            signals.warning = Some(format!(
                "Your earlier low-battery alert was {}%. Set it separately in Vibration & alerts on this computer.",
                settings.battery_alert
            ));
        }
        for (id, layers) in settings.profiles {
            let id = if id.trim().eq_ignore_ascii_case("default") {
                ""
            } else {
                id.trim()
            };
            let entries = signals.games.entry(id.to_owned()).or_default();
            for (name, raw) in layers {
                let name = key(&name);
                if !matches!(name.as_str(), "" | "base" | "base controls") {
                    entries.insert(name, LinuxCue::decode(raw));
                }
            }
        }
        Some(signals)
    }

    pub(super) fn apply(&self, id: &str, item: &mut Proposal) {
        if let Some(text) = &self.warning {
            item.warnings.push(text.clone());
        }
        let Some(cues) = self.games.get(id) else {
            return;
        };
        for (n, name) in item.layout.names().into_iter().enumerate().skip(1) {
            if let Some(cue) = cues.get(&key(&name)) {
                match cue {
                    Some(value) if item.layout.set_cue(n, value.clone()).is_ok() => {}
                    _ => item.warnings.push(format!(
                        "Skipped invalid vibration or alert settings for {name}."
                    )),
                }
            }
        }
    }
}

// Deduplicate repeated cues across action sets and games in one import.
// There is no need to hold the library's decoded WAVs in memory together.
#[derive(Default)]
pub(super) struct Sounds {
    available: BTreeMap<String, bool>,
    bytes: usize,
}

impl Sounds {
    pub(super) fn resolve(
        &mut self,
        store: &super::Store,
        source: Option<&Path>,
        cues: &mut [feedback::Cue],
    ) -> Result<(), String> {
        let current = store.sounds_dir();
        for id in feedback::custom_ids(cues) {
            if self.available.contains_key(&id) {
                continue;
            }
            let mut available = feedback::read_stored_wav(&current, &id).is_ok();
            if !available
                && let Some(dir) = source
                && let Ok(wav) = feedback::read_stored_wav(dir, &id)
                && feedback::sound_id(&wav) == id
            {
                self.bytes += wav.len();
                if self.bytes > 32 * MIB as usize {
                    return Err("The custom sounds exceed 32 MB. Bring over individual layouts or use built-in chimes.".into());
                }
                store.install_sound(&id, &wav, None)?;
                available = true;
            }
            self.available.insert(id, available);
        }
        feedback::replace_missing(cues, |id| self.available.get(id) == Some(&true));
        Ok(())
    }
}

impl super::Addition {
    pub fn offers_sound_copy(&self) -> bool {
        !self.earlier_sounds.is_empty()
    }

    pub fn choose_sounds(&mut self, store: &super::Store, copy: bool) -> Result<(), String> {
        let mut sounds = Sounds::default();
        for (index, dir) in &self.earlier_sounds {
            let layout = &mut self
                .draft
                .profile_mut(*index)
                .ok_or("Missing game draft.")?
                .layout;
            let mut cues = layout.cues();
            if copy {
                sounds.resolve(store, Some(dir), &mut cues)?;
            } else {
                feedback::use_builtin_sounds(&mut cues);
            }
            for (i, cue) in cues.into_iter().enumerate() {
                layout.set_cue(i + 1, cue)?;
            }
        }
        self.earlier_sounds.clear();
        Ok(())
    }
}
