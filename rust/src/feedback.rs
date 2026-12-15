//! Cues, game-rumble scaling, battery hysteresis, and shared WAV ids.
//!
//! [`mapper_hot`] gates the input path. [`switch_cue`] uses 0 for Base and 1-based set
//! indexes. Play when [`Switch::wants_audio`]; rumble when [`Cue::motors`] duration is
//! non-zero, via `input::Input::rumble`. Scale game packets with [`scale_game`] or [`mix`]
//! when they change, and re-apply [`mix`] when the cue ends. Submit [`resolve_pcm`] to a
//! [`Player`] from [`sdl_output`] (same SDL3 DLL as input) or Windows [`winmm_output`].
//! Join stored files only with [`sound_wav_name`]. Legacy `sounds` maps use
//! [`encode_sounds`] / [`decode_sounds`] (standard Base64).

mod play;
mod share;
mod wav;

#[cfg(windows)]
pub use play::winmm_output;
pub use play::{AudioDevice, AudioOutput, Player, sdl_output};
pub use share::{
    bundle_sounds, check_export_destination, custom_ids, decode_sounds, encode_sounds,
    export_filename_ok, layout_export_name, replace_missing, use_builtin_sounds, validate_sounds,
};
pub(crate) use wav::read_bounded;
pub use wav::{
    Imported, acceptable_label, chime, clean_wav, decode_wave_b64, encode_wave_b64, import_wav,
    playback_wav, read_sound_label, read_stored_wav, sound_id, sound_title, sound_wav_name,
    valid_custom_id, valid_sound_ref, write_pcm,
};

use serde::{Deserialize, Serialize};

pub const BUILTIN_SOUND: &str = "chime";
pub const NOTICE_OFF: u8 = 4;
pub const WIRED_PRODUCT: u16 = 0x1302;
pub const SET_NOTICE_MS: u32 = 2000;
pub const BATTERY_NOTICE_MS: u32 = 4000;
pub const MAX_WAV_BYTES: usize = 3 << 20;
pub const MAX_LAYOUT_BYTES: usize = 8 << 20;
pub const MAX_EXPORT_AUDIO: usize = 2 * (4 << 20) * 3 / 4;
pub const PROFILES_FILE: &str = "standalone-profiles.json";
pub const SETTINGS_FILE: &str = "padrelay.json";
pub const ERR_WAV_FILE: &str =
    "Choose a WAV file stored on this PC, up to 3 MB. Shortcuts and online files won’t work.";
pub const ERR_WAV_FORMAT: &str = "Choose a mono or stereo PCM WAV file recorded at 8–96 kHz.";
pub const ERR_WAV_LENGTH: &str = "Choose a WAV sound no longer than 3 seconds.";
pub const ERR_WAV_MISSING: &str =
    "This sound is missing or damaged. Choose it again or use the built-in chime.";
pub const ERR_SOUND_SHARE: &str =
    "this layout contains missing or invalid audio. Ask for a new export without sounds";
pub const ERR_SOUND_MISSING: &str =
    "a custom sound is missing. Choose it again in Feedback or export without sounds";
pub const ERR_SOUND_SIZE: &str = "these sounds exceed the 8 MB file limit. Export without sounds";
pub const ERR_EXPORT_NAME: &str = "choose a file name ending in .json";
pub const ERR_EXPORT_RESERVED: &str =
    "choose a different file to avoid replacing PadRelay’s settings or game profiles";

const DOT: &str = "  \u{00b7}  ";
pub const NOTICE_LABELS: [&str; 5] = [
    "Top right",
    "Top left",
    "Bottom right",
    "Bottom left",
    "Off",
];
pub const STRENGTH_LABELS: [&str; 4] = ["Off", "Light", "Medium", "Strong"];
pub const STRENGTH_PCT: [u8; 4] = [0, 25, 50, 85];
pub const PULSE_LABELS: [&str; 3] = ["Standard", "Short", "Long"];
pub const PULSE_MS: [u16; 3] = [0, 60, 220];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Balance {
    pub name: &'static str,
    pub on_low: u8,
    pub on_high: u8,
    pub off_low: u8,
    pub off_high: u8,
}

pub const BALANCES: [Balance; 6] = [
    Balance {
        name: "Auto (on / off)",
        on_low: 50,
        on_high: 100,
        off_low: 100,
        off_high: 50,
    },
    Balance {
        name: "Even (both)",
        on_low: 100,
        on_high: 100,
        off_low: 100,
        off_high: 100,
    },
    Balance {
        name: "Left only (heavy)",
        on_low: 100,
        on_high: 0,
        off_low: 100,
        off_high: 0,
    },
    Balance {
        name: "More left",
        on_low: 100,
        on_high: 40,
        off_low: 100,
        off_high: 40,
    },
    Balance {
        name: "More right",
        on_low: 40,
        on_high: 100,
        off_low: 40,
        off_high: 100,
    },
    Balance {
        name: "Right only (crisp)",
        on_low: 0,
        on_high: 100,
        off_low: 0,
        off_high: 100,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub name: &'static str,
    pub strength: u8,
    pub balance: u8,
    pub pulse_ms: u16,
}

pub const PRESETS: [Preset; 6] = [
    Preset {
        name: "Off",
        strength: 0,
        balance: 0,
        pulse_ms: 0,
    },
    Preset {
        name: "Subtle tap",
        strength: 1,
        balance: 5,
        pulse_ms: 60,
    },
    Preset {
        name: "Crisp click",
        strength: 2,
        balance: 5,
        pulse_ms: 60,
    },
    Preset {
        name: "Balanced (on / off)",
        strength: 2,
        balance: 0,
        pulse_ms: 0,
    },
    Preset {
        name: "Heavy thump",
        strength: 3,
        balance: 2,
        pulse_ms: 0,
    },
    Preset {
        name: "Strong pulse",
        strength: 3,
        balance: 1,
        pulse_ms: 220,
    },
];

/// Feedback fields of one action set. JSON keys are camelCase.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Cue {
    pub vibration: u8,
    pub pulse_ms: u16,
    pub notice: u8,
    pub on_sound: String,
    pub off_sound: String,
}

impl Cue {
    pub fn valid(&self) -> bool {
        self.notice <= NOTICE_OFF
            && decode_vibration(self.vibration).is_some()
            && PULSE_MS.contains(&self.pulse_ms)
            && valid_sound_ref(&self.on_sound)
            && valid_sound_ref(&self.off_sound)
    }

    /// `(low, high, duration_ms)`. Duration is 0 when this cue does not rumble.
    /// Stored pulse `0` means 120 ms. `entering` selects the on-balance.
    pub fn motors(&self, entering: bool) -> (u16, u16, u32) {
        let Some((strength, balance)) = decode_vibration(self.vibration) else {
            return (0, 0, 0);
        };
        if strength == 0 {
            return (0, 0, 0);
        }
        let power = ((65535 * u32::from(STRENGTH_PCT[strength as usize])) / 100) as u16;
        let bal = BALANCES.get(balance as usize).unwrap_or(&BALANCES[0]);
        let (low_pct, high_pct) = if entering {
            (bal.on_low, bal.on_high)
        } else {
            (bal.off_low, bal.off_high)
        };
        let side = |pct: u8| ((u32::from(power) * u32::from(pct)) / 100) as u16;
        let ms = match self.pulse_ms {
            60 | 220 => u32::from(self.pulse_ms),
            _ => 120,
        };
        (side(low_pct), side(high_pct), ms)
    }

    #[inline]
    pub fn engaged(&self) -> bool {
        self.notice != NOTICE_OFF
            || self.vibration != 0
            || !self.on_sound.is_empty()
            || !self.off_sound.is_empty()
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.notice != NOTICE_OFF {
            parts.push("Pop-up");
        }
        if !self.on_sound.is_empty() || !self.off_sound.is_empty() {
            parts.push("Sound");
        }
        if self.vibration != 0 {
            parts.push("Vibration");
        }
        if parts.is_empty() {
            "Off".to_string()
        } else {
            parts.join(" + ")
        }
    }

    /// `0` is off or undecodable, `-1` is a custom mix.
    pub fn preset_index(&self) -> i8 {
        preset_index(self.vibration, self.pulse_ms)
    }

    pub fn apply_preset(&mut self, index: usize) -> bool {
        let Some(preset) = PRESETS.get(index) else {
            return false;
        };
        self.vibration = encode_vibration(preset.strength, preset.balance);
        self.pulse_ms = preset.pulse_ms;
        true
    }
}

pub fn decode_vibration(value: u8) -> Option<(u8, u8)> {
    if value == 0 {
        return Some((0, 0));
    }
    let (strength, balance) = (value % 10, value / 10);
    ((1..STRENGTH_PCT.len() as u8).contains(&strength) && (balance as usize) < BALANCES.len())
        .then_some((strength, balance))
}

pub fn encode_vibration(strength: u8, balance: u8) -> u8 {
    if strength == 0 {
        0
    } else {
        let balance = if (balance as usize) < BALANCES.len() {
            balance
        } else {
            0
        };
        balance * 10 + strength.min((STRENGTH_PCT.len() - 1) as u8)
    }
}

pub fn preset_index(vibration: u8, pulse_ms: u16) -> i8 {
    let Some((strength, balance)) = decode_vibration(vibration) else {
        return 0;
    };
    if strength == 0 {
        return 0;
    }
    PRESETS
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, preset)| {
            preset.strength == strength && preset.balance == balance && preset.pulse_ms == pulse_ms
        })
        .map(|(index, _)| index as i8)
        .unwrap_or(-1)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    pub label: String,
    pub corner: u8,
    pub entering: bool,
    pub sound: String,
    pub low: u16,
    pub high: u16,
    pub duration_ms: u32,
}

impl Switch {
    pub fn audio_id(&self) -> &str {
        if self.sound == BUILTIN_SOUND {
            ""
        } else {
            self.sound.as_str()
        }
    }
    pub fn wants_audio(&self) -> bool {
        !self.sound.is_empty()
    }
    pub fn wants_rumble(&self) -> bool {
        self.duration_ms > 0
    }
    pub fn wants_notice(&self) -> bool {
        self.corner != NOTICE_OFF
    }
}

/// Direct set-to-set announces the destination. Base uses the previous set's off cue.
pub fn switch_cue(cues: &[Cue], names: &[&str], previous: usize, current: usize) -> Option<Switch> {
    if previous == current {
        return None;
    }
    let index = if current == 0 { previous } else { current };
    if index == 0 || index > cues.len() {
        return None;
    }
    let cue = &cues[index - 1];
    let entering = current != 0;
    let (low, high, duration_ms) = cue.motors(entering);
    Some(Switch {
        label: if entering {
            names.get(index - 1).copied().unwrap_or("").to_string()
        } else {
            "Base controls".to_string()
        },
        corner: cue.notice,
        entering,
        sound: if entering {
            cue.on_sound.clone()
        } else {
            cue.off_sound.clone()
        },
        low,
        high,
        duration_ms,
    })
}

pub fn pad_prefix(pad: u8, text: &str) -> String {
    format!("Pad {pad}{DOT}{text}")
}

#[inline]
pub fn mapper_hot(cues: &[Cue], reduction: u8, battery_threshold: u8) -> bool {
    reduction != 0 || battery_threshold != 0 || cues.iter().any(Cue::engaged)
}

pub fn valid_reduction(percent: u8) -> bool {
    percent <= 100
}

/// Percent of game rumble to remove. Zero leaves the motors unchanged.
#[inline]
pub fn scale_game(low: u16, high: u16, reduction: u8) -> (u16, u16) {
    if reduction == 0 {
        return (low, high);
    }
    let keep = 100u32.saturating_sub(u32::from(reduction.min(100)));
    let scale = |motor: u16| ((u32::from(motor) * keep) / 100) as u16;
    (scale(low), scale(high))
}

/// `cue_ms_left == 0` keeps the scaled game effect and reports [`u32::MAX`].
#[inline]
pub fn mix(
    game_low: u16,
    game_high: u16,
    reduction: u8,
    cue_low: u16,
    cue_high: u16,
    cue_ms_left: u32,
) -> (u16, u16, u32) {
    let (low, high) = scale_game(game_low, game_high, reduction);
    if cue_ms_left == 0 {
        return (low, high, u32::MAX);
    }
    (low.max(cue_low), high.max(cue_high), cue_ms_left)
}

#[inline]
pub fn cue_ms_left(now_ms: u64, until_ms: u64) -> u32 {
    until_ms.saturating_sub(now_ms).min(u64::from(u32::MAX)) as u32
}

pub fn sample_game_motors(reduction: u8) -> Option<(u16, u16, u32)> {
    if !valid_reduction(reduction) || reduction >= 100 {
        return None;
    }
    let power = ((32767 * u32::from(100 - reduction)) / 100) as u16;
    Some((power, power, 180))
}

/// Empty `audio_id` is the built-in chime. Missing custom audio falls back to it.
pub fn resolve_pcm(audio_id: &str, entering: bool, loaded: Option<&[u8]>) -> Vec<u8> {
    match loaded.filter(|_| !audio_id.is_empty()) {
        Some(bytes) => playback_wav(bytes),
        None => chime(entering).to_vec(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    Unknown = 0,
    OnBattery = 1,
    NoBattery = 2,
    Charging = 3,
    Charged = 4,
}

impl Power {
    pub fn from_sdl(state: i32) -> Self {
        match state {
            1 => Self::OnBattery,
            2 => Self::NoBattery,
            3 => Self::Charging,
            4 => Self::Charged,
            _ => Self::Unknown,
        }
    }
}

pub fn is_wired_product(product: u16) -> bool {
    product == WIRED_PRODUCT
}
pub fn valid_threshold(threshold: u8) -> bool {
    threshold <= 50 && threshold.is_multiple_of(5)
}

/// One alert per discharge. Charging clears it. The level must rise 5 points
/// above the threshold before another alert. Unknown readings do not clear it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatteryWatch {
    threshold: u8,
    warned: bool,
    wired: bool,
}

impl BatteryWatch {
    pub fn new(wired: bool) -> Self {
        Self {
            threshold: 0,
            warned: false,
            wired,
        }
    }
    pub fn threshold(&self) -> u8 {
        self.threshold
    }
    pub fn reset(&mut self) {
        self.warned = false;
    }

    pub fn set_threshold(&mut self, threshold: u8) -> bool {
        if !valid_threshold(threshold) {
            return false;
        }
        if self.threshold != threshold {
            self.threshold = threshold;
            self.warned = false;
        }
        true
    }

    /// `playing` is real gameplay, not the editor or the test screen.
    pub fn observe(&mut self, power: Power, percent: i16, playing: bool) -> Option<u8> {
        match power {
            Power::Charging | Power::Charged | Power::NoBattery => {
                self.warned = false;
                None
            }
            Power::OnBattery => {
                if percent >= i16::from(self.threshold).saturating_add(5).min(100) {
                    self.warned = false;
                }
                if !self.wired
                    && playing
                    && !self.warned
                    && self.threshold > 0
                    && (0..100).contains(&percent)
                    && percent <= i16::from(self.threshold)
                {
                    self.warned = true;
                    u8::try_from(percent).ok()
                } else {
                    None
                }
            }
            Power::Unknown => None,
        }
    }
}

pub fn battery_notice(percent: u8) -> String {
    format!("{percent}% remaining")
}

pub fn battery_pads_notice(pads: &[u8], lowest: u8, threshold: u8) -> String {
    if pads.len() == 1 {
        format!("Pad {}{DOT}{lowest}% left", pads[0])
    } else if pads.is_empty() {
        battery_notice(lowest)
    } else {
        let list = pads
            .iter()
            .map(|pad| pad.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        format!("Pads {list}{DOT}{threshold}% or less")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_rumble_and_battery() {
        let cue: Cue = serde_json::from_str(r#"{"vibration":52,"onSound":"chime"}"#).unwrap();
        assert!(
            cue.valid()
                && cue.pulse_ms == 0
                && serde_json::to_string(&cue).unwrap().contains("pulseMs")
        );
        assert!(serde_json::from_str::<Cue>(r#"{"vibration":1,"extra":1}"#).is_err());
        assert!(
            !Cue {
                vibration: 4,
                ..Cue::default()
            }
            .valid()
        );
        assert!(
            !Cue {
                pulse_ms: 120,
                vibration: 1,
                ..Cue::default()
            }
            .valid()
        );
        assert!(
            !Cue {
                on_sound: "File.wav".into(),
                ..Cue::default()
            }
            .valid()
        );
        assert_eq!(encode_vibration(2, 5), 52);
        for (strength, pct) in [(1u8, 25u32), (2, 50), (3, 85)] {
            let power = ((65535 * pct) / 100) as u16;
            let set = Cue {
                vibration: strength,
                ..Cue::default()
            };
            assert_eq!(set.motors(true), (power / 2, power, 120));
            assert_eq!(set.motors(false), (power, power / 2, 120));
        }
        let mut edited = Cue::default();
        assert!(edited.apply_preset(2));
        assert_eq!(
            (edited.vibration, edited.pulse_ms, edited.preset_index()),
            (52, 60, 2)
        );
        edited.vibration = encode_vibration(2, 3);
        assert_eq!(edited.preset_index(), -1);
        assert_eq!(preset_index(2, 0), 3);
        assert_eq!(
            Cue {
                notice: 4,
                ..Cue::default()
            }
            .summary(),
            "Off"
        );
        assert!(!mapper_hot(
            &[Cue {
                notice: 4,
                ..Cue::default()
            }],
            0,
            0
        ));
        let sound = "a".repeat(64);
        let cues = [
            Cue {
                notice: 4,
                vibration: 1,
                on_sound: BUILTIN_SOUND.into(),
                off_sound: sound.clone(),
                ..Cue::default()
            },
            Cue {
                notice: 1,
                vibration: 3,
                pulse_ms: 220,
                on_sound: sound.clone(),
                ..Cue::default()
            },
        ];
        let names = ["Driving", "Camera"];
        assert!(switch_cue(&cues, &names, 1, 1).is_none());
        let on = switch_cue(&cues, &names, 0, 1).unwrap();
        assert_eq!((on.low, on.high, on.duration_ms), (8191, 16383, 120));
        assert!(on.audio_id().is_empty());
        let off = switch_cue(&cues, &names, 1, 0).unwrap();
        assert_eq!(
            (off.label.as_str(), off.audio_id()),
            ("Base controls", sound.as_str())
        );
        assert_eq!(switch_cue(&cues, &names, 1, 2).unwrap().duration_ms, 220);
        assert_eq!(
            mix(65535, 16000, 50, 10000, 30000, 120),
            (32767, 30000, 120)
        );
        assert_eq!(
            mix(65535, 16000, 100, 10000, 30000, 120),
            (10000, 30000, 120)
        );
        assert_eq!(mix(100, 200, 25, 0, 0, 0), (75, 150, u32::MAX));
        assert_eq!(sample_game_motors(50), Some((16383, 16383, 180)));
        assert!(sample_game_motors(100).is_none());
        let mut watch = BatteryWatch::new(false);
        assert!(watch.set_threshold(20));
        assert_eq!(watch.observe(Power::OnBattery, 20, true), Some(20));
        assert_eq!(watch.observe(Power::OnBattery, 24, true), None);
        assert_eq!(watch.observe(Power::Unknown, -1, true), None);
        assert_eq!(watch.observe(Power::OnBattery, 25, true), None);
        assert_eq!(watch.observe(Power::OnBattery, 20, true), Some(20));
        assert_eq!(watch.observe(Power::Charging, 50, true), None);
        assert_eq!(watch.observe(Power::OnBattery, 20, false), None);
        assert!(!watch.set_threshold(99));
        let mut wired = BatteryWatch::new(true);
        wired.set_threshold(20);
        assert_eq!(wired.observe(Power::OnBattery, 5, true), None);
        assert_eq!(
            battery_pads_notice(&[1, 4], 11, 15),
            "Pads 1, 4  \u{00b7}  15% or less"
        );
        assert_eq!(battery_notice(15), "15% remaining");
        assert_eq!(Power::from_sdl(-1), Power::Unknown);
    }
}
