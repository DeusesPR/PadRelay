//! Short original melodies with a low fundamental for the narrowest link
//! and harmonics that carry on a wired controller or a laptop speaker.
use super::Tone;
use crate::feedback;
use std::f64::consts::{PI, TAU};

const RATE: usize = 16_000;

impl Tone {
    pub fn melody(self) -> Option<Vec<u8>> {
        // Start and duration in ms, start/end frequency, relative amplitude.
        let notes: &[(usize, usize, f64, f64, f64)] = match self {
            Self::Beacon => &[
                (0, 165, 246.94, 246.94, 0.93),
                (191, 165, 293.66, 293.66, 0.96),
                (382, 440, 369.99, 369.99, 1.0),
                (840, 145, 369.99, 369.99, 0.65),
            ],
            Self::Whistle => &[
                (0, 305, 245.0, 391.0, 1.0),
                (368, 210, 390.0, 320.0, 0.90),
                (595, 390, 315.0, 417.0, 0.96),
            ],
            Self::Echo => &[
                (0, 375, 329.63, 329.63, 1.0),
                (245, 475, 261.63, 261.63, 0.90),
                (645, 375, 329.63, 329.63, 0.50),
                (890, 500, 261.63, 261.63, 0.40),
            ],
            _ => return None,
        };
        let frames = |ms: usize| ms * (RATE / 1000);
        let len = notes.iter().map(|n| frames(n.0 + n.1)).max()?;
        let mut samples = vec![0.0_f64; len];
        for &(start, ms, from, to, volume) in notes {
            let len = frames(ms);
            let samples = &mut samples[frames(start)..][..len];
            let mut phase = 0.0_f64;
            for (i, s) in samples.iter_mut().enumerate() {
                let u = i as f64 / (len - 1) as f64;
                let t = i as f64 / RATE as f64;
                let fade = |x: f64| (1.0 - (PI * x.min(1.0)).cos()) * 0.5;
                let envelope = fade(t / 0.009) * fade((1.0 - u) / 0.20);
                let frequency = from + (to - from) * (u * u * (3.0 - 2.0 * u));
                let (fundamental, overtone, decay) = match self {
                    Self::Whistle => (0.30, 0.66, 0.6),
                    Self::Echo => (0.80, 0.14, 4.2),
                    _ => (0.58, 0.34, 1.9),
                };
                let note = fundamental * phase.sin()
                    + overtone * (2.0 * phase).sin()
                    + 0.05 * (3.0 * phase).sin();
                *s += volume * envelope * (-decay * u).exp() * note;
                phase += TAU * frequency / RATE as f64;
            }
        }
        let samples: Vec<_> = samples
            .iter()
            .map(|&v| (v * 15000.0).round() as i16)
            .collect();
        Some(feedback::write_pcm(RATE as u32, 1, &samples))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locator::{Level, audio::Clip};

    #[test]
    fn example_sounds_work_as_user_clips_on_every_connection() {
        let dir = tempfile::tempdir().unwrap();
        let mut ids = std::collections::HashSet::new();
        for t in Tone::ALL {
            let Some(wav) = t.melody() else {
                assert!(!t.streamed() || t == Tone::Custom);
                continue;
            };
            assert!(t.streamed());
            let path = dir.path().join(format!("{}.wav", t.title()));
            std::fs::write(&path, &wav).unwrap();
            let imported = feedback::import_wav(&path).unwrap();
            assert_eq!(imported.wav, wav);
            assert!(ids.insert(imported.id));
            assert!(wav[44..46] == [0, 0] && wav[wav.len() - 2..] == [0, 0]);
            for product in 0x1302..=0x1305 {
                for level in Level::ALL {
                    let clip = Clip::encode(&wav, product, level).unwrap();
                    assert!((900_000..1_500_000).contains(&clip.elapsed_us(clip.len())));
                }
            }
        }
        assert_eq!(ids.len(), 3);
    }
}
