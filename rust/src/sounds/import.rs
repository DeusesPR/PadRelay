//! Decode only the user's chosen local file, on the editor's import worker.
//! Keep interleaved samples while trimming. Save no tags, cover art or paths.
use super::{MAX_MS, valid_name};
use crate::feedback;
use std::{
    io::Cursor,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    common::Limit,
    formats::{FormatOptions, TrackType, probe::Hint},
    io::MediaSourceStream,
    meta::MetadataOptions,
};

pub const EXTENSIONS: &[&str] = &["wav", "mp3", "flac", "ogg", "oga", "m4a", "aif", "aiff"];
pub const MAX_SOURCE: u64 = 64 << 20;
const SECONDS: usize = 600;
const MAX_SAMPLES: usize = 48_000 * 2 * SECONDS;
const TOO_LONG: &str = "Choose a file up to 10 minutes, or up to 5 minutes at 96 kHz stereo.";
const UNREADABLE: &str = "Choose a local audio file up to 64 MB. Links aren’t supported.";
const FORMAT: &str = "Choose a playable WAV, MP3, FLAC, Ogg Vorbis, M4A or AIFF recording.";
const INVALID: &str = "Couldn’t decode that recording. Try another file or a PCM WAV.";
const SILENT: &str = "This selection sounds silent. Choose a louder section.";

pub struct Track {
    pub name: String,
    pub rate: u32,
    pub channels: u16,
    samples: Vec<i16>,
}

impl Track {
    pub fn open(path: &Path, cancel: &AtomicBool) -> Result<Self, &'static str> {
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .ok_or(FORMAT)?
            .to_ascii_lowercase();
        if !EXTENSIONS.contains(&ext.as_str()) {
            return Err(FORMAT);
        }
        let bytes = feedback::read_bounded(path, MAX_SOURCE).map_err(|_| UNREADABLE)?;
        let name = path
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or_default();
        let name: String = name.trim().chars().take(48).collect();
        let name = if valid_name(&name) {
            name
        } else {
            "My sound".into()
        };
        Self::decode(bytes, name, &ext, cancel)
    }

    fn decode(
        bytes: Vec<u8>,
        name: String,
        ext: &str,
        cancel: &AtomicBool,
    ) -> Result<Self, &'static str> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_SOURCE {
            return Err(UNREADABLE);
        }
        let mut hint = Hint::new();
        hint.with_extension(ext);
        let stream = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
        let options = MetadataOptions::default()
            .limit_visual_bytes(Limit::Maximum(0))
            .limit_tag_bytes(Limit::Maximum(4096));
        let mut file = symphonia::default::get_probe()
            .probe(&hint, stream, FormatOptions::default(), options)
            .map_err(|_| FORMAT)?;
        let track = file.default_track(TrackType::Audio).ok_or(FORMAT)?;
        let id = track.id;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|c| c.audio())
            .ok_or(FORMAT)?;
        let mut decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|_| FORMAT)?;
        let mut out = Self {
            name,
            rate: 0,
            channels: 0,
            samples: Vec::new(),
        };
        let mut packets = 0;
        while let Some(packet) = file.next_packet().map_err(|_| INVALID)? {
            if cancel.load(Ordering::Relaxed) {
                return Err("Import cancelled.");
            }
            packets += 1;
            if packets > 500_000 {
                return Err(TOO_LONG);
            }
            if packet.track_id != id {
                continue;
            }
            let audio = decoder.decode(&packet).map_err(|_| INVALID)?;
            let spec = audio.spec();
            let channels = spec.channels().count();
            let rate = spec.rate();
            if !matches!(channels, 1 | 2) || !(8000..=96000).contains(&rate) {
                return Err("Choose mono or stereo audio at 8–96 kHz.");
            }
            if out.rate != 0 && (out.rate != rate || out.channels as usize != channels) {
                return Err("This recording changes format partway through. Try a WAV copy.");
            }
            out.rate = rate;
            out.channels = channels as u16;
            let n = audio.samples_interleaved();
            let start = out.samples.len();
            let limit = MAX_SAMPLES.min(rate as usize * SECONDS * channels);
            if n > limit.saturating_sub(start) {
                return Err(TOO_LONG);
            }
            if n == 0 {
                continue;
            }
            out.samples.try_reserve(n).map_err(|_| TOO_LONG)?;
            out.samples.resize(start + n, 0);
            audio.copy_to_slice_interleaved(&mut out.samples[start..]);
        }
        if out.rate == 0
            || out.samples.len() / (out.channels as usize) < (out.rate as usize).div_ceil(100)
        {
            return Err("Choose an audible recording at least 10 ms long.");
        }
        Ok(out)
    }

    pub fn duration_ms(&self) -> u32 {
        (self.samples.len() as u64 * 1000).div_ceil(u64::from(self.rate) * u64::from(self.channels))
            as u32
    }

    /// Peak heights are computed once after decoding, independent of zoom
    /// or selection. Even a very short recording has a useful waveform.
    pub fn waveform(&self, count: usize) -> Vec<f32> {
        let count = count.clamp(1, 2048);
        let n = self.samples.len();
        (0..count)
            .map(|i| {
                let start = n * i / count;
                let end = (n * (i + 1) / count).max(start + 1);
                let peak = self.samples[start..end]
                    .iter()
                    .map(|s| s.unsigned_abs())
                    .max()
                    .unwrap_or(0);
                (f32::from(peak) / 32768.0).sqrt()
            })
            .collect()
    }

    pub fn clip(&self, start_ms: u32, length_ms: u32) -> Result<Vec<u8>, &'static str> {
        if !(10..=MAX_MS).contains(&length_ms)
            || start_ms.saturating_add(length_ms) > self.duration_ms()
        {
            return Err("Choose a section between 10 ms and 30 seconds.");
        }
        let channels = self.channels as usize;
        let start = (u64::from(start_ms) * u64::from(self.rate) / 1000) as usize;
        let frames = (u64::from(length_ms) * u64::from(self.rate) / 1000) as usize;
        let end = ((start + frames) * channels).min(self.samples.len());
        let mut clip = self.samples[start * channels..end].to_vec();
        if clip.len() / channels < (self.rate as usize).div_ceil(100) {
            return Err("Choose a slightly longer section.");
        }
        // Do not trim quiet musical attacks or normalize the entire recording.
        // Taper only at cuts to avoid discontinuities when previewing on PC.
        let fade = (self.rate as usize / 200).min(clip.len() / channels / 2);
        for i in 0..fade {
            let gain = i as f32 / fade as f32;
            for ch in 0..channels {
                let first = i * channels + ch;
                let last = clip.len() - 1 - first;
                if start > 0 {
                    clip[first] = (f32::from(clip[first]) * gain).round() as i16;
                }
                if end < self.samples.len() {
                    clip[last] = (f32::from(clip[last]) * gain).round() as i16;
                }
            }
        }
        if clip
            .iter()
            .filter(|s| s.unsigned_abs() >= 32)
            .take(8)
            .count()
            < 8
        {
            return Err(SILENT);
        }
        Ok(feedback::write_pcm(self.rate, self.channels, &clip))
    }
}
