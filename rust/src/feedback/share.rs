//! Layout attachments and export names. Callers write the files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::wav::{clean_wav, decode_wave_b64, encode_wave_b64, sound_id};
use super::{
    BUILTIN_SOUND, Cue, ERR_EXPORT_NAME, ERR_EXPORT_RESERVED, ERR_SOUND_MISSING, ERR_SOUND_SHARE,
    ERR_SOUND_SIZE, MAX_EXPORT_AUDIO, PROFILES_FILE, SETTINGS_FILE,
};

pub fn custom_ids(cues: &[Cue]) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for cue in cues {
        for id in [&cue.on_sound, &cue.off_sound] {
            if !id.is_empty() && id != BUILTIN_SOUND {
                ids.insert(id.clone());
            }
        }
    }
    ids
}

pub fn validate_sounds(
    cues: &[Cue],
    sounds: &BTreeMap<String, Vec<u8>>,
) -> Result<(), &'static str> {
    if sounds.is_empty() {
        return Ok(());
    }
    let ids = custom_ids(cues);
    if ids.len() != sounds.len() {
        return Err(ERR_SOUND_SHARE);
    }
    for (id, wave) in sounds {
        if !ids.contains(id)
            || sound_id(wave) != *id
            || clean_wav(wave).ok().as_deref() != Some(wave.as_slice())
        {
            return Err(ERR_SOUND_SHARE);
        }
    }
    Ok(())
}

pub fn replace_missing(cues: &mut [Cue], mut present: impl FnMut(&str) -> bool) -> bool {
    let mut changed = false;
    for cue in cues {
        for sound in [&mut cue.on_sound, &mut cue.off_sound] {
            if !sound.is_empty() && sound.as_str() != BUILTIN_SOUND && !present(sound) {
                *sound = BUILTIN_SOUND.to_string();
                changed = true;
            }
        }
    }
    changed
}

pub fn use_builtin_sounds(cues: &mut [Cue]) {
    for cue in cues {
        if !cue.on_sound.is_empty() {
            cue.on_sound = BUILTIN_SOUND.to_string();
        }
        if !cue.off_sound.is_empty() {
            cue.off_sound = BUILTIN_SOUND.to_string();
        }
    }
}

pub fn bundle_sounds(
    cues: &[Cue],
    attached: &BTreeMap<String, Vec<u8>>,
    mut load: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<BTreeMap<String, Vec<u8>>, &'static str> {
    let mut out = BTreeMap::new();
    let mut total = 0usize;
    for id in custom_ids(cues) {
        let wave = attached
            .get(&id)
            .cloned()
            .or_else(|| load(&id))
            .ok_or(ERR_SOUND_MISSING)?;
        total = total.saturating_add(wave.len());
        if total > MAX_EXPORT_AUDIO {
            return Err(ERR_SOUND_SIZE);
        }
        out.insert(id, wave);
    }
    Ok(out)
}

pub fn encode_sounds(sounds: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, String> {
    sounds
        .iter()
        .map(|(id, wave)| (id.clone(), encode_wave_b64(wave)))
        .collect()
}

pub fn decode_sounds(
    sounds: BTreeMap<String, String>,
) -> Result<BTreeMap<String, Vec<u8>>, &'static str> {
    if sounds.len() > 256 {
        return Err(ERR_SOUND_SIZE);
    }
    let mut out = BTreeMap::new();
    let mut total = 0usize;
    for (id, text) in sounds {
        let wave = decode_wave_b64(&text)?;
        total = total.saturating_add(wave.len());
        if total > MAX_EXPORT_AUDIO {
            return Err(ERR_SOUND_SIZE);
        }
        out.insert(id, wave);
    }
    Ok(out)
}

pub fn layout_export_name(title: &str) -> String {
    let title = title.trim();
    let bad = title.is_empty()
        || title == "."
        || title == ".."
        || title.chars().any(|ch| {
            matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control()
        });
    if bad {
        return "PadRelay layout.json".to_string();
    }
    let mut name: String = title.chars().take(64).collect();
    name.push_str(".json");
    name
}

pub fn export_filename_ok(base: &str) -> bool {
    let Some(cut) = base
        .len()
        .checked_sub(5)
        .filter(|cut| base.is_char_boundary(*cut) && base[*cut..].eq_ignore_ascii_case(".json"))
    else {
        return false;
    };
    let stem = base[..cut].trim();
    !stem.is_empty() && stem != "." && stem != ".." && !base.contains([':', '\\', '/'])
}

pub fn check_export_destination(path: &Path, data_dir: &Path) -> Result<(), &'static str> {
    let base = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if !export_filename_ok(base) {
        return Err(ERR_EXPORT_NAME);
    }
    if base.eq_ignore_ascii_case(crate::sounds::SETTINGS_FILE) {
        return Err(ERR_EXPORT_RESERVED);
    }
    match std::fs::metadata(path) {
        Ok(_) => {
            for name in [PROFILES_FILE, SETTINGS_FILE, crate::sounds::SETTINGS_FILE] {
                let candidate = data_dir.join(name);
                match std::fs::metadata(&candidate) {
                    Ok(_) if same_path_file(path, &candidate) => return Err(ERR_EXPORT_RESERVED),
                    Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                        return Err(ERR_EXPORT_RESERVED);
                    }
                    _ => {}
                }
            }
        }
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(ERR_EXPORT_RESERVED),
        Err(_) => {}
    }
    if !base.eq_ignore_ascii_case(PROFILES_FILE) && !base.eq_ignore_ascii_case(SETTINGS_FILE) {
        return Ok(());
    }
    let dir = std::path::absolute(path.parent().ok_or(ERR_EXPORT_RESERVED)?)
        .map_err(|_| ERR_EXPORT_RESERVED)?;
    let data = std::path::absolute(data_dir).map_err(|_| ERR_EXPORT_RESERVED)?;
    if paths_eq(&dir, &data) {
        return Err(ERR_EXPORT_RESERVED);
    }
    if same_dir(&dir, &data) {
        Err(ERR_EXPORT_RESERVED)
    } else {
        Ok(())
    }
}

fn paths_eq(left: &Path, right: &Path) -> bool {
    let left: Vec<_> = left.components().collect();
    let right: Vec<_> = right.components().collect();
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
}

fn same_dir(left: &Path, right: &Path) -> bool {
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => paths_eq(&left, &right),
        _ => false,
    }
}

fn same_path_file(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        super::wav::file_id(left).is_some_and(|id| super::wav::file_id(right) == Some(id))
    }
    #[cfg(all(unix, not(windows)))]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(left), std::fs::metadata(right)) {
            (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
            _ => false,
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (left, right);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feedback::write_pcm;

    #[test]
    fn share_roundtrip_and_reserved_names() {
        let wave = write_pcm(8000, 1, &[7]);
        let id = sound_id(&wave);
        let mut cues = [Cue {
            on_sound: id.clone(),
            off_sound: BUILTIN_SOUND.into(),
            ..Cue::default()
        }];
        let mut sounds = BTreeMap::from([(id.clone(), wave.clone())]);
        assert!(validate_sounds(&cues, &sounds).is_ok());
        sounds.get_mut(&id).unwrap()[44] ^= 1;
        assert!(validate_sounds(&cues, &sounds).is_err());
        let encoded = encode_sounds(&BTreeMap::from([(id.clone(), wave.clone())]));
        assert_eq!(decode_sounds(encoded).unwrap()[&id], wave);
        cues[0].on_sound = "missing".into();
        assert!(replace_missing(&mut cues, |_| false));
        assert_eq!(cues[0].on_sound, BUILTIN_SOUND);
        assert_eq!(layout_export_name("a/b"), "PadRelay layout.json");
        assert_eq!(layout_export_name(&"x".repeat(80)).chars().count(), 69);
        assert!(!export_filename_ok("night.json:zone"));
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let data =
            std::env::temp_dir().join(format!("padrelay-share-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let profiles = data.join(PROFILES_FILE);
        std::fs::write(&profiles, b"{}").unwrap();
        std::fs::write(data.join(SETTINGS_FILE), b"{}").unwrap();
        assert!(check_export_destination(&profiles, &data).is_err());
        assert!(check_export_destination(&data.join("notes.json"), &data).is_ok());
        let other = std::env::temp_dir().join(format!(
            "padrelay-share-other-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&other).unwrap();
        assert!(check_export_destination(&other.join(PROFILES_FILE), &data).is_ok());
        let alias = other.join("notes.json");
        if std::fs::hard_link(&profiles, &alias).is_ok() {
            assert!(check_export_destination(&alias, &data).is_err());
        }
        let _ = std::fs::remove_dir_all(&data);
        let _ = std::fs::remove_dir_all(&other);
    }
}
