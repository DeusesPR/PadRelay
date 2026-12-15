//! A short WAV is prepared on the command reader, once, before the relay
//! starts a search. No decoding, file access or resampling in an input poll.
use super::Level;
use crate::feedback;
use std::f32::consts::PI;

pub(crate) const PACKET: usize = 31;

pub(crate) struct Clip {
    frames: Vec<[u8; 2]>,
    rate: u32,
}

impl Clip {
    /// Use a lower packet rate on the radio. Stream only to the internal
    /// actuators, leaving both trackpads free. Format 8..11 is G.711 µ-law.
    pub(crate) fn encode(wav: &[u8], product: u16, level: Level) -> Option<Self> {
        crate::sounds::duration_ms(wav)?;
        let rate = match product {
            feedback::WIRED_PRODUCT => 8000,
            0x1304 | 0x1305 => 4000,
            0x1303 if cfg!(windows) => 4000,
            0x1303 => 1000,
            _ => return None,
        };
        // read_stored_wav has already checked the RIFF chunks and converted
        // them to interleaved 16-bit PCM. Check the bounds at this boundary too.
        let channels = u16::from_le_bytes(wav.get(22..24)?.try_into().ok()?) as usize;
        let source_rate = u32::from_le_bytes(wav.get(24..28)?.try_into().ok()?);
        let data = wav.get(44..)?;
        if !matches!(channels, 1 | 2)
            || !(8000..=96000).contains(&source_rate)
            || data.is_empty()
            || !data.len().is_multiple_of(channels * 2)
            || data.len() / (channels * 2)
                > source_rate as usize * (crate::sounds::MAX_MS / 1000) as usize
        {
            return None;
        }
        let count = (data.len() / (channels * 2) * rate as usize).div_ceil(source_rate as usize);
        let mut pcm = Vec::with_capacity(count);
        let mut channels_fx = [Filter::new(source_rate, rate); 2];
        let mut previous = [0.0_f32; 2];
        let mut peak = 0.0_f32;
        let mut phase = 0;
        for (i, pair) in data.chunks_exact(channels * 2).enumerate() {
            let l = i16::from_le_bytes([pair[0], pair[1]]);
            let r = if channels == 2 {
                i16::from_le_bytes([pair[2], pair[3]])
            } else {
                l
            };
            if i == 0 {
                // A DC offset is not a sound. Avoid creating a click from
                // the initial difference between a recording and zero.
                channels_fx[0].dc = f32::from(l);
                channels_fx[1].dc = f32::from(r);
            }
            let current = [channels_fx[0].apply(l), channels_fx[1].apply(r)];
            phase += rate;
            if phase >= source_rate {
                phase -= source_rate;
                // Interpolate at the exact fractional sample time. Merely
                // selecting the next sample adds jitter at e.g. 44.1 kHz.
                let back = phase as f32 / rate as f32;
                let lr = std::array::from_fn::<_, 2, _>(|c| {
                    current[c] + back * (previous[c] - current[c])
                });
                peak = peak.max(lr[0].abs()).max(lr[1].abs());
                pcm.push(lr);
            }
            previous = current;
        }
        if peak < 8.0 || pcm.len() < (rate / 100) as usize {
            return None;
        }
        // Never amplify a quiet recording beyond +6 dB. Leave headroom even
        // at the strongest setting and taper the ends to avoid sharp clicks.
        let gain = (24576.0 / peak).min(2.0) * 10.0_f32.powf(level.gain_db() as f32 / 20.0);
        let last = pcm.len() - 1;
        let fade = (rate as f32 * 0.005).max(1.0);
        let mut audible = 0;
        let frames = pcm
            .into_iter()
            .enumerate()
            .map(|(i, lr)| {
                let envelope = ((i.min(last - i) as f32) / fade).min(1.0);
                let scaled = lr.map(|x| (x * gain * envelope).round() as i16);
                // Count actual signal after filtering and fades, so an
                // empty clip or an isolated click never starts a search.
                if scaled.iter().any(|x| x.unsigned_abs() >= 64) {
                    audible += 1;
                }
                scaled.map(mulaw)
            })
            .collect();
        (audible >= rate / 250).then_some(Self { frames, rate })
    }

    pub(crate) fn format(&self) -> u8 {
        match self.rate {
            8000 => 8,
            4000 => 9,
            _ => 11,
        }
    }

    pub(crate) fn elapsed_us(&self, frames: usize) -> u64 {
        frames as u64 * 1_000_000 / u64::from(self.rate)
    }

    pub(crate) fn len(&self) -> usize {
        self.frames.len()
    }

    pub(crate) fn packet(&self, offset: usize) -> [u8; 64] {
        let mut report = [0xff; 64]; // µ-law silence, also in the unused tail.
        report[0] = 0x88;
        let chunk = &self.frames[offset..(offset + PACKET).min(self.len())];
        report[1] = chunk.len() as u8;
        for (i, &[left, right]) in chunk.iter().enumerate() {
            report[i + 2] = left;
            report[i + 33] = right;
        }
        report
    }
}

fn mulaw(pcm: i16) -> u8 {
    let sign = if pcm < 0 { 0x80 } else { 0 };
    let magnitude = pcm.unsigned_abs().min(32635) + 132;
    let exponent = 8 - magnitude.leading_zeros() as u8;
    let mantissa = ((magnitude >> (exponent + 3)) & 0x0f) as u8;
    !(sign | (exponent << 4) | mantissa)
}

// Two cascaded biquads form a fourth-order Butterworth low pass. This keeps
// high notes from aliasing into much louder, lower tones when downsampling.
#[derive(Clone, Copy)]
struct LowPass {
    b: f32,
    a1: f32,
    a2: f32,
    z: [f32; 2],
}

impl LowPass {
    fn new(k: f32, q: f32) -> Self {
        let scale = 1.0 / (1.0 + k / q + k * k);
        Self {
            b: k * k * scale,
            a1: 2.0 * (k * k - 1.0) * scale,
            a2: (1.0 - k / q + k * k) * scale,
            z: [0.0; 2],
        }
    }

    fn apply(&mut self, x: f32) -> f32 {
        let bx = x * self.b;
        let y = bx + self.z[0];
        self.z[0] = 2.0 * bx - self.a1 * y + self.z[1];
        self.z[1] = bx - self.a2 * y;
        y
    }
}

#[derive(Clone, Copy)]
struct Filter {
    dc: f32,
    alpha: f32,
    low: [LowPass; 2],
}

impl Filter {
    fn new(source: u32, target: u32) -> Self {
        let k = (PI * 0.4 * target as f32 / source as f32).tan();
        Self {
            dc: 0.0,
            alpha: 1.0 - (-2.0 * PI * 50.0 / source as f32).exp(),
            low: [LowPass::new(k, 0.5411961), LowPass::new(k, 1.306563)],
        }
    }
    fn apply(&mut self, sample: i16) -> f32 {
        let mut x = f32::from(sample);
        self.dc += self.alpha * (x - self.dc);
        x -= self.dc;
        for lp in &mut self.low {
            x = lp.apply(x);
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feedback::write_pcm;

    fn tone(rate: u32) -> Vec<i16> {
        (0..rate)
            .map(|i| (18000.0 * (2.0 * PI * 320.0 * i as f32 / rate as f32).sin()) as i16)
            .collect()
    }

    #[test]
    fn g711_silence_polarity_and_saturation() {
        assert_eq!(mulaw(0), 0xff);
        assert_eq!(mulaw(1), 0xff);
        assert_eq!(mulaw(1000), 0xce);
        assert_eq!(mulaw(-1000), 0x4e);
        assert_eq!(mulaw(i16::MIN), 0);
        assert_eq!(mulaw(i16::MAX), 0x80);
    }

    #[test]
    fn packet_duration_tail_and_stereo_order() {
        for rate in [8000, 44100, 48000, 96000] {
            let samples: Vec<_> = tone(rate).into_iter().flat_map(|x| [0, x]).collect();
            let wav = write_pcm(rate, 2, &samples);
            for (product, format) in [
                (0x1302, 8),
                (0x1304, 9),
                (0x1305, 9),
                (0x1303, if cfg!(windows) { 9 } else { 11 }),
            ] {
                let clip = Clip::encode(&wav, product, Level::Normal).unwrap();
                assert_eq!(clip.format(), format);
                assert_eq!(clip.elapsed_us(clip.len()), 1_000_000);
                assert_eq!(clip.frames[0], [0xff; 2]);
                assert_eq!(*clip.frames.last().unwrap(), [0xff; 2]);
                let p = clip.packet(60);
                assert_eq!(&p[..2], &[0x88, 31]);
                assert!(p[2..33].iter().all(|&n| n == 255));
                assert!(p[33..].iter().any(|&n| n != 255));
                let tail = clip.packet(clip.len() - 3);
                assert_eq!(tail[1], 3);
                assert!(tail[36..].iter().all(|&n| n == 255));
            }
        }
    }

    #[test]
    fn mono_has_two_matching_channels_and_limited_gain() {
        let wav = write_pcm(48000, 1, &tone(48000));
        let peaks = Level::ALL.map(|level| {
            let clip = Clip::encode(&wav, 0x1304, level).unwrap();
            assert!(clip.frames.iter().all(|p| p[0] == p[1]));
            clip.frames.iter().map(|p| !p[0] & 127).max().unwrap()
        });
        assert!(peaks[0] < peaks[1] && peaks[1] < peaks[2] && peaks[2] < 127);
    }

    #[test]
    fn no_silent_or_invalid_custom_locators() {
        for data in [
            vec![],
            vec![0; 50],
            write_pcm(8000, 1, &[0; 8000]),
            write_pcm(8000, 1, &[10000; 8000]),
            write_pcm(8000, 2, &[1200, -1300].repeat(8000)),
            write_pcm(8000, 1, &[123; 10]),
        ] {
            assert!(Clip::encode(&data, 0x1302, Level::Normal).is_none());
        }
        let valid = write_pcm(8000, 1, &tone(8000));
        assert!(Clip::encode(&valid, 0, Level::Normal).is_none());
    }
}
