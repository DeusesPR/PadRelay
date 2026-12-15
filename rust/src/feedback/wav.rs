//! Canonical 16-bit PCM, content ids, and local reads that refuse links.

use std::fs::OpenOptions;
use std::io::Read;
use std::path::{Component, Path};

use base64::Engine;
use sha2::{Digest, Sha256};

use super::{
    BUILTIN_SOUND, ERR_SOUND_SHARE, ERR_WAV_FILE, ERR_WAV_FORMAT, ERR_WAV_LENGTH, ERR_WAV_MISSING,
    MAX_WAV_BYTES,
};

const GUID_TAIL: &[u8] = b"\x00\x00\x00\x00\x10\x00\x80\x00\x00\xaa\x00\x38\x9b\x71";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub id: String,
    pub wav: Vec<u8>,
}

pub fn valid_custom_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
pub fn valid_sound_ref(id: &str) -> bool {
    id.is_empty() || id == BUILTIN_SOUND || valid_custom_id(id)
}
pub fn sound_wav_name(id: &str) -> Option<String> {
    valid_custom_id(id).then(|| format!("{id}.wav"))
}

pub fn sound_id(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn encode_wave_b64(wave: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(wave)
}

pub fn decode_wave_b64(text: &str) -> Result<Vec<u8>, &'static str> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| ERR_SOUND_SHARE)?;
    if bytes.len() > MAX_WAV_BYTES {
        Err(ERR_SOUND_SHARE)
    } else {
        Ok(bytes)
    }
}

pub fn write_pcm(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
    let channels = channels.max(1);
    let count = samples.len() / channels as usize * channels as usize;
    let mut wave = blank_wav(rate, channels, count * 2);
    for (index, sample) in samples.iter().take(count).enumerate() {
        wave[44 + index * 2..46 + index * 2].copy_from_slice(&sample.to_le_bytes());
    }
    wave
}

fn blank_wav(rate: u32, channels: u16, data_len: usize) -> Vec<u8> {
    let mut wave = vec![0u8; 44 + data_len];
    let align = u32::from(channels) * 2;
    let riff_size = ((wave.len() - 8) as u32).to_le_bytes();
    wave[0..4].copy_from_slice(b"RIFF");
    wave[4..8].copy_from_slice(&riff_size);
    wave[8..16].copy_from_slice(b"WAVEfmt ");
    wave[16..20].copy_from_slice(&16u32.to_le_bytes());
    wave[20..22].copy_from_slice(&1u16.to_le_bytes());
    wave[22..24].copy_from_slice(&channels.to_le_bytes());
    wave[24..28].copy_from_slice(&rate.to_le_bytes());
    wave[28..32].copy_from_slice(&(rate * align).to_le_bytes());
    wave[32..34].copy_from_slice(&(align as u16).to_le_bytes());
    wave[34..36].copy_from_slice(&16u16.to_le_bytes());
    wave[36..40].copy_from_slice(b"data");
    wave[40..44].copy_from_slice(&(data_len as u32).to_le_bytes());
    wave
}

pub fn clean_wav(raw: &[u8]) -> Result<Vec<u8>, &'static str> {
    if raw.len() < 44
        || raw.len() > MAX_WAV_BYTES
        || &raw[..4] != b"RIFF"
        || &raw[8..12] != b"WAVE"
        || u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize != raw.len() - 8
    {
        return Err(ERR_WAV_FORMAT);
    }
    let (mut format, mut data) = (None, None);
    let mut rest = &raw[12..];
    while !rest.is_empty() {
        if rest.len() < 8 {
            return Err(ERR_WAV_FORMAT);
        }
        let size = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        if size > rest.len() - 8 {
            return Err(ERR_WAV_FORMAT);
        }
        let payload = &rest[8..8 + size];
        match &rest[..4] {
            b"fmt " if format.is_none() => format = Some(payload),
            b"data" if data.is_none() => data = Some(payload),
            b"fmt " | b"data" => return Err(ERR_WAV_FORMAT),
            _ => {}
        }
        rest = &rest[8 + size..];
        if size % 2 == 1 && !rest.is_empty() {
            rest = &rest[1..];
        }
    }
    let (Some(format), Some(data)) = (format, data) else {
        return Err(ERR_WAV_FORMAT);
    };
    if format.len() < 16 || data.is_empty() {
        return Err(ERR_WAV_FORMAT);
    }
    let mut code = u16::from_le_bytes(format[0..2].try_into().unwrap());
    if code == 0xfffe && format.len() >= 40 {
        let cb = usize::from(u16::from_le_bytes(format[16..18].try_into().unwrap()));
        if cb >= 22 && cb <= format.len() - 18 && format.get(26..40) == Some(GUID_TAIL) {
            code = u16::from_le_bytes(format[24..26].try_into().unwrap());
        }
    }
    let channels = u16::from_le_bytes(format[2..4].try_into().unwrap());
    let rate = u32::from_le_bytes(format[4..8].try_into().unwrap());
    let bits = u16::from_le_bytes(format[14..16].try_into().unwrap());
    if !matches!(bits, 8 | 16 | 24 | 32) || (channels != 1 && channels != 2) {
        return Err(ERR_WAV_FORMAT);
    }
    let align = channels * (bits / 8);
    if !(8000..=96000).contains(&rate)
        || u16::from_le_bytes(format[12..14].try_into().unwrap()) != align
        || u32::from_le_bytes(format[8..12].try_into().unwrap()) != rate * u32::from(align)
        || data.len() % usize::from(align) != 0
        || (code != 1 && !(code == 3 && bits == 32))
    {
        return Err(ERR_WAV_FORMAT);
    }
    if data.len() / usize::from(align) > 3 * rate as usize {
        return Err(ERR_WAV_LENGTH);
    }
    if code == 1 && bits == 16 && raw.len() == 44 + data.len() && &raw[12..16] == b"fmt " {
        return Ok(raw.to_vec());
    }
    if code == 1 && bits == 16 {
        let mut wave = blank_wav(rate, channels, data.len());
        wave[44..].copy_from_slice(data);
        return Ok(wave);
    }
    let step = usize::from(bits / 8);
    let mut samples = Vec::with_capacity(data.len() / step);
    if code == 3 {
        for chunk in data.as_chunks::<4>().0 {
            let value = f32::from_le_bytes(*chunk);
            if !value.is_finite() {
                return Err(ERR_WAV_FORMAT);
            }
            samples.push((f64::from(value).clamp(-1.0, 1.0) * 32767.0) as i16);
        }
    } else if bits == 8 {
        samples.extend(
            data.iter()
                .map(|byte| ((u16::from(byte ^ 0x80)) << 8) as i16),
        );
    } else {
        for chunk in data.chunks_exact(step) {
            let at = step - 2;
            samples.push(i16::from_le_bytes([chunk[at], chunk[at + 1]]));
        }
    }
    Ok(write_pcm(rate, channels, &samples))
}

pub fn playback_wav(canonical: &[u8]) -> Vec<u8> {
    let mut wave = canonical.to_vec();
    let mut index = 44;
    while index + 1 < wave.len() {
        let sample = i16::from_le_bytes([wave[index], wave[index + 1]]) / 2;
        wave[index..index + 2].copy_from_slice(&sample.to_le_bytes());
        index += 2;
    }
    wave
}

pub fn chime(entering: bool) -> &'static [u8] {
    fn synth(entering: bool) -> Vec<u8> {
        const RATE: u32 = 44100;
        let frames = (RATE * 18 / 100) as usize;
        let notes = if entering {
            [523.25_f64, 783.99]
        } else {
            [783.99, 523.25]
        };
        let mut samples = vec![0i16; frames];
        for (index, sample) in samples.iter_mut().enumerate() {
            let mut value = 0.0;
            for (note, frequency) in notes.iter().enumerate() {
                let time = index as f64 / f64::from(RATE) - 0.065 * note as f64;
                if time < 0.0 {
                    continue;
                }
                let phase = std::f64::consts::TAU * frequency * time;
                let attack = 0.5 - 0.5 * (std::f64::consts::PI * (time / 0.005).min(1.0)).cos();
                value += attack
                    * (-25.0 * time).exp()
                    * (0.86 * phase.sin() + 0.14 * (phase * 2.0).sin());
            }
            let fade =
                1.0_f64.min((frames as f64 - 1.0 - index as f64) / (0.015 * f64::from(RATE)));
            *sample = (value * fade * 6200.0) as i16;
        }
        write_pcm(RATE, 1, &samples)
    }
    use std::sync::OnceLock;
    if entering {
        static ON: OnceLock<Vec<u8>> = OnceLock::new();
        ON.get_or_init(|| synth(true))
    } else {
        static OFF: OnceLock<Vec<u8>> = OnceLock::new();
        OFF.get_or_init(|| synth(false))
    }
}

pub fn acceptable_label(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && Path::new(name).file_name().and_then(|part| part.to_str()) == Some(name)
        && Path::new(name)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
}

pub fn sound_title(id: &str, label: Option<&str>) -> String {
    if id.is_empty() || id == BUILTIN_SOUND {
        return "Built-in chime".to_string();
    }
    label
        .filter(|_| valid_custom_id(id))
        .filter(|name| acceptable_label(name))
        .map(str::to_string)
        .unwrap_or_else(|| "Custom sound".to_string())
}

pub fn import_wav(path: &Path) -> Result<Imported, &'static str> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_none_or(|ext| !ext.eq_ignore_ascii_case("wav"))
    {
        return Err(ERR_WAV_FILE);
    }
    let wav = clean_wav(&read_bounded(path, MAX_WAV_BYTES as u64)?)?;
    Ok(Imported {
        id: sound_id(&wav),
        wav,
    })
}

pub fn read_stored_wav(dir: &Path, id: &str) -> Result<Vec<u8>, &'static str> {
    let raw = read_bounded(
        &dir.join(sound_wav_name(id).ok_or(ERR_WAV_MISSING)?),
        MAX_WAV_BYTES as u64,
    )
    .map_err(|_| ERR_WAV_MISSING)?;
    if sound_id(&raw) != id {
        return Err(ERR_WAV_MISSING);
    }
    clean_wav(&raw).map_err(|_| ERR_WAV_MISSING)
}

pub fn read_sound_label(dir: &Path, id: &str) -> Option<String> {
    if !valid_custom_id(id) {
        return None;
    }
    let bytes = read_bounded(&dir.join(format!("{id}.txt")), 1024).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    acceptable_label(text).then(|| text.to_string())
}

pub(crate) fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, &'static str> {
    if !clean_absolute(path) || !ancestors_local(path) || !local_volume(path) {
        return Err(ERR_WAV_FILE);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000 | 0x0010_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| ERR_WAV_FILE)?;
    let meta = file.metadata().map_err(|_| ERR_WAV_FILE)?;
    if unsafe_file(&meta) || meta.len() > limit || !single_link(&file) {
        return Err(ERR_WAV_FILE);
    }
    let mut bytes = Vec::new();
    file.take(meta.len())
        .read_to_end(&mut bytes)
        .map_err(|_| ERR_WAV_FILE)?;
    if bytes.len() as u64 != meta.len() {
        Err(ERR_WAV_FILE)
    } else {
        Ok(bytes)
    }
}

fn clean_absolute(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let rest = text
        .get(2..)
        .filter(|_| text.as_bytes().get(1) == Some(&b':'))
        .unwrap_or(&text);
    path.is_absolute()
        && !rest.contains(':')
        && path.components().all(|part| {
            matches!(
                part,
                Component::Prefix(_) | Component::RootDir | Component::Normal(_)
            )
        })
}

fn ancestors_local(path: &Path) -> bool {
    let Some(mut current) = path.parent() else {
        return false;
    };
    loop {
        match std::fs::symlink_metadata(current) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() && !reparse(&meta) => {}
            _ => return false,
        }
        if !cfg!(windows) {
            return true;
        }
        match current.parent() {
            Some(parent) if parent != current => current = parent,
            _ => return true,
        }
    }
}

fn reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & (0x400 | 0x1000) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

fn unsafe_file(meta: &std::fs::Metadata) -> bool {
    if !meta.is_file() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REJECT: u32 = 0x10 | 0x400 | 0x1000 | 0x4_0000 | 0x40_0000;
        meta.file_attributes() & REJECT != 0
    }
    #[cfg(all(unix, not(windows)))]
    {
        use std::os::unix::fs::MetadataExt;
        meta.nlink() != 1
    }
    #[cfg(not(any(windows, unix)))]
    {
        false
    }
}

fn single_link(file: &std::fs::File) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        link_count(file.as_raw_handle() as isize) == Some(1)
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        true
    }
}

#[cfg(windows)]
#[repr(C)]
struct ByHandle {
    _attrs: u32,
    _times: [u32; 6],
    volume: u32,
    _size_high: u32,
    _size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

#[cfg(windows)]
fn by_handle(handle: isize) -> Option<ByHandle> {
    use libloading::Library;
    use std::sync::OnceLock;
    struct Info {
        _lib: Library,
        call: unsafe extern "system" fn(isize, *mut ByHandle) -> i32,
    }
    unsafe impl Send for Info {}
    unsafe impl Sync for Info {}
    static INFO: OnceLock<Option<Info>> = OnceLock::new();
    let loaded = INFO.get_or_init(|| {
        let lib = unsafe { Library::new("kernel32.dll") }.ok()?;
        let call = unsafe {
            lib.get(b"GetFileInformationByHandle\0")
                .ok()
                .map(|symbol| *symbol)
        }?;
        Some(Info { _lib: lib, call })
    });
    let call = loaded.as_ref()?;
    let mut info = ByHandle {
        _attrs: 0,
        _times: [0; 6],
        volume: 0,
        _size_high: 0,
        _size_low: 0,
        links: 0,
        index_high: 0,
        index_low: 0,
    };
    (unsafe { (call.call)(handle, &mut info) } != 0).then_some(info)
}

#[cfg(windows)]
fn link_count(handle: isize) -> Option<u32> {
    by_handle(handle).map(|info| info.links)
}

#[cfg(windows)]
pub(super) fn file_id(path: &Path) -> Option<(u32, u64)> {
    use std::os::windows::io::AsRawHandle;
    let file = std::fs::File::open(path).ok()?;
    by_handle(file.as_raw_handle() as isize).map(|info| {
        (
            info.volume,
            (u64::from(info.index_high) << 32) | u64::from(info.index_low),
        )
    })
}

fn local_volume(path: &Path) -> bool {
    #[cfg(not(windows))]
    {
        let _ = path;
        true
    }
    #[cfg(windows)]
    {
        let wide: Vec<u16> =
            std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).collect();
        let Some(root) = drive_root(&wide) else {
            return false;
        };
        matches!(drive_type(&root), Some(2 | 3 | 6))
    }
}

#[cfg(windows)]
fn drive_root(wide: &[u16]) -> Option<[u16; 4]> {
    let letter = |value: u16| (value as u8).is_ascii_alphabetic();
    let at = |index: usize| {
        wide.get(index).copied().is_some_and(letter)
            && wide.get(index + 1).copied() == Some(u16::from(b':'))
            && matches!(wide.get(index + 2).copied(), Some(c) if c == u16::from(b'\\') || c == u16::from(b'/'))
    };
    let index = if at(0) {
        0
    } else if wide.len() > 6 && wide[0] == u16::from(b'\\') && wide[1] == u16::from(b'\\') && at(4)
    {
        4
    } else {
        return None;
    };
    Some([wide[index], u16::from(b':'), u16::from(b'\\'), 0])
}

#[cfg(windows)]
fn drive_type(root: &[u16; 4]) -> Option<u32> {
    use libloading::Library;
    use std::sync::OnceLock;
    struct Drive {
        _lib: Library,
        call: unsafe extern "system" fn(*const u16) -> u32,
    }
    unsafe impl Send for Drive {}
    unsafe impl Sync for Drive {}
    static DRIVE: OnceLock<Option<Drive>> = OnceLock::new();
    DRIVE
        .get_or_init(|| {
            let lib = unsafe { Library::new("kernel32.dll") }.ok()?;
            let call = unsafe { lib.get(b"GetDriveTypeW\0").ok().map(|symbol| *symbol) }?;
            Some(Drive { _lib: lib, call })
        })
        .as_ref()
        .map(|drive| unsafe { (drive.call)(root.as_ptr()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn riff(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut raw = b"RIFF\0\0\0\0WAVE".to_vec();
        for (id, payload) in chunks {
            raw.extend_from_slice(*id);
            raw.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            raw.extend_from_slice(payload);
            if payload.len() % 2 == 1 {
                raw.push(0);
            }
        }
        let size = ((raw.len() - 8) as u32).to_le_bytes();
        raw[4..8].copy_from_slice(&size);
        raw
    }

    fn fmt(code: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
        let align = channels * (bits / 8);
        let mut bytes = Vec::new();
        for value in [code as u32, channels as u32] {
            bytes.extend_from_slice(&(value as u16).to_le_bytes());
        }
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
        bytes.extend_from_slice(&align.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes
    }

    #[test]
    fn sanitize_hash_and_local_file() {
        assert_eq!(
            sound_id(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let wave = write_pcm(8000, 1, &[1000, -3]);
        assert_eq!(clean_wav(&wave).unwrap(), wave);
        let played = playback_wav(&wave);
        assert_eq!(i16::from_le_bytes([played[44], played[45]]), 500);
        assert_eq!(i16::from_le_bytes([played[46], played[47]]), -1);
        let header = fmt(1, 1, 8000, 16);
        let tagged = riff(&[
            (b"fmt ", &header),
            (b"JUNK", b"path"),
            (b"data", &1000i16.to_le_bytes()),
        ]);
        assert_eq!(clean_wav(&tagged).unwrap(), write_pcm(8000, 1, &[1000]));
        let eight = fmt(1, 1, 8000, 8);
        let samples: Vec<i16> = clean_wav(&riff(&[(b"fmt ", &eight), (b"data", &[0x80, 0xff])]))
            .unwrap()[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(i16::from_le_bytes)
            .collect();
        assert_eq!(samples, vec![0, 0x7f00u16 as i16]);
        let float = fmt(3, 1, 8000, 32);
        assert!(
            clean_wav(&riff(&[
                (b"fmt ", &float),
                (b"data", &f32::NAN.to_le_bytes())
            ]))
            .is_err()
        );
        assert_eq!(
            clean_wav(&riff(&[
                (b"fmt ", &fmt(1, 1, 8000, 8)),
                (b"data", &vec![0u8; 8000 * 3 + 1])
            ]))
            .unwrap_err(),
            ERR_WAV_LENGTH
        );
        let on = chime(true);
        assert_eq!(&on[on.len() - 2..], &[0, 0]);
        assert_ne!(on, chime(false));
        assert_eq!(encode_wave_b64(b"f"), "Zg==");
        assert!(sound_wav_name("../x").is_none());
        assert_eq!(sound_title("", None), "Built-in chime");

        let dir = std::env::temp_dir().join(format!(
            "padrelay-wav-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tone.wav");
        std::fs::write(&file, &wave).unwrap();
        let imported = import_wav(&file).unwrap();
        assert_eq!(imported.id, sound_id(&wave));
        std::fs::write(dir.join(format!("{}.wav", imported.id)), &imported.wav).unwrap();
        std::fs::write(dir.join(format!("{}.txt", imported.id)), b"tone.wav").unwrap();
        assert_eq!(read_stored_wav(&dir, &imported.id).unwrap(), wave);
        assert_eq!(
            read_sound_label(&dir, &imported.id).as_deref(),
            Some("tone.wav")
        );
        assert!(import_wav(Path::new("tone.wav")).is_err());
        assert!(import_wav(&dir.join("nope").join("..").join("tone.wav")).is_err());
        let link = dir.join("hard.wav");
        if std::fs::hard_link(&file, &link).is_ok() {
            assert!(import_wav(&file).is_err());
            let _ = std::fs::remove_file(&link);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
