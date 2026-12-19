use std::collections::VecDeque;

use crate::domain::{AudioConfig, Hns};

pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: u16 = 2;
pub const TICK_FRAMES: usize = 960;
pub const TICK_SAMPLES: usize = 1_920;
pub const TICK_DURATION_HNS: Hns = Hns(200_000);
pub const MAX_BUFFER_SAMPLES: usize = 11_520;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    F32,
    I16,
    I32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcmFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: SampleFormat,
}

impl PcmFormat {
    fn bytes_per_sample(self) -> usize {
        match self.sample_format {
            SampleFormat::I16 => 2,
            SampleFormat::F32 | SampleFormat::I32 => 4,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResamplerState {
    format: PcmFormat,
    carry: Option<[f32; 2]>,
    pos: f64,
}

impl ResamplerState {
    pub fn new(format: PcmFormat) -> Result<Self, String> {
        if format.sample_rate == 0 {
            return Err("sample rate must be greater than zero".into());
        }
        if format.channels == 0 {
            return Err("channel count must be greater than zero".into());
        }
        Ok(Self {
            format,
            carry: None,
            pos: 0.0,
        })
    }

    pub fn process_bytes(&mut self, bytes: &[u8]) -> Vec<f32> {
        let frames = decode_frames(bytes, self.format);
        if self.format.sample_rate == AUDIO_SAMPLE_RATE {
            let mut out = Vec::with_capacity(frames.len() * 2);
            for [left, right] in frames {
                out.push(left);
                out.push(right);
            }
            return out;
        }

        let mut available = Vec::with_capacity(frames.len() + 1);
        if let Some(previous) = self.carry.take() {
            available.push(previous);
        }
        available.extend(frames);

        if available.len() < 2 {
            if let Some(frame) = available.first().copied() {
                self.carry = Some(frame);
            }
            return Vec::new();
        }

        let step = f64::from(self.format.sample_rate) / f64::from(AUDIO_SAMPLE_RATE);
        let last_index = (available.len() - 1) as f64;
        let mut out = Vec::with_capacity((available.len() as f64 / step) as usize * 2 + 2);
        while self.pos < last_index {
            let index = self.pos.floor() as usize;
            let frac = (self.pos - index as f64) as f32;
            let a = available[index];
            let b = available[index + 1];
            let left = a[0] + (b[0] - a[0]) * frac;
            let right = a[1] + (b[1] - a[1]) * frac;
            out.push(left);
            out.push(right);
            self.pos += step;
        }
        self.pos -= last_index;
        self.carry = available.last().copied();
        out
    }
}

fn decode_frames(bytes: &[u8], format: PcmFormat) -> Vec<[f32; 2]> {
    let bytes_per_sample = format.bytes_per_sample();
    let frame_bytes = bytes_per_sample * usize::from(format.channels);
    let mut frames = Vec::with_capacity(bytes.len() / frame_bytes);
    for chunk in bytes.chunks_exact(frame_bytes) {
        let mut left = 0.0;
        let mut right = 0.0;
        for channel in 0..usize::from(format.channels).min(2) {
            let start = channel * bytes_per_sample;
            let value = decode_sample(
                &chunk[start..start + bytes_per_sample],
                format.sample_format,
            );
            if channel == 0 {
                left = value;
            } else {
                right = value;
            }
        }
        if format.channels == 1 {
            right = left;
        }
        frames.push([left, right]);
    }
    frames
}

fn decode_sample(bytes: &[u8], format: SampleFormat) -> f32 {
    let value = match format {
        SampleFormat::F32 => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        SampleFormat::I16 => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32_768.0,
        SampleFormat::I32 => {
            i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32 / 2_147_483_648.0
        }
    };
    if value.is_finite() { value } else { 0.0 }
}

#[derive(Debug, Clone, Default)]
pub struct AudioMixer {
    pub system_buf: VecDeque<f32>,
    pub mic_buf: VecDeque<f32>,
}

impl AudioMixer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_system(&mut self, samples: &[f32]) {
        push_capped(&mut self.system_buf, samples);
    }

    pub fn push_mic(&mut self, samples: &[f32]) {
        push_capped(&mut self.mic_buf, samples);
    }

    pub fn pop_mixed_tick_i16(&mut self, config: AudioConfig) -> Vec<i16> {
        let mut out = Vec::with_capacity(TICK_SAMPLES);
        for _ in 0..TICK_SAMPLES {
            let system = if config.has_system() {
                self.system_buf.pop_front().unwrap_or(0.0)
            } else {
                0.0
            };
            let mic = if config.has_mic() {
                self.mic_buf.pop_front().unwrap_or(0.0)
            } else {
                0.0
            };
            let mixed = match config {
                AudioConfig::Silent => 0.0,
                AudioConfig::SystemOnly => system,
                AudioConfig::MicOnly => mic,
                AudioConfig::MicAndSystem => (system + mic).tanh(),
            };
            out.push(to_i16(mixed));
        }
        out
    }
}

fn push_capped(buffer: &mut VecDeque<f32>, samples: &[f32]) {
    let paired = samples.len() & !1;
    buffer.extend(samples[..paired].iter().copied());
    if buffer.len() > MAX_BUFFER_SAMPLES {
        let excess = buffer.len() - MAX_BUFFER_SAMPLES;
        for _ in 0..excess {
            buffer.pop_front();
        }
    }
}

fn to_i16(sample: f32) -> i16 {
    let clamped = sample.clamp(-1.0, 1.0);
    let scaled = if clamped >= 0.0 {
        clamped * 32_767.0
    } else {
        clamped * 32_768.0
    };
    scaled.round() as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_bytes(samples: &[f32]) -> Vec<u8> {
        samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect()
    }

    #[test]
    fn constants_match_twenty_millisecond_ticks() {
        assert_eq!(TICK_FRAMES, 960);
        assert_eq!(TICK_SAMPLES, TICK_FRAMES * usize::from(AUDIO_CHANNELS));
        assert_eq!(TICK_DURATION_HNS.as_millis(), 20);
        assert_eq!(MAX_BUFFER_SAMPLES, 11_520);
    }

    #[test]
    fn mono_is_duplicated_to_stereo() {
        let mut resampler = ResamplerState::new(PcmFormat {
            sample_rate: 48_000,
            channels: 1,
            sample_format: SampleFormat::F32,
        })
        .unwrap();
        let out = resampler.process_bytes(&f32_bytes(&[0.25, -0.5]));
        assert_eq!(out, vec![0.25, 0.25, -0.5, -0.5]);
    }

    #[test]
    fn i16_input_is_normalized() {
        let mut resampler = ResamplerState::new(PcmFormat {
            sample_rate: 48_000,
            channels: 2,
            sample_format: SampleFormat::I16,
        })
        .unwrap();
        let bytes: Vec<u8> = [16_384i16, -16_384]
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect();
        let out = resampler.process_bytes(&bytes);
        assert_eq!(out, vec![0.5, -0.5]);
    }

    #[test]
    fn resamples_44k1_to_48k() {
        let mut resampler = ResamplerState::new(PcmFormat {
            sample_rate: 44_100,
            channels: 2,
            sample_format: SampleFormat::F32,
        })
        .unwrap();
        let frames = 4_410;
        let mut input = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let value = (i as f32 / frames as f32).sin();
            input.push(value);
            input.push(-value);
        }
        let out = resampler.process_bytes(&f32_bytes(&input));
        let output_frames = out.len() / 2;
        assert!((4_780..=4_800).contains(&output_frames));
        assert!(out.iter().all(|value| value.is_finite()));
        assert!((out[0] - input[0]).abs() < 1e-4);
    }

    #[test]
    fn resampler_handles_chunked_input() {
        let mut resampler = ResamplerState::new(PcmFormat {
            sample_rate: 44_100,
            channels: 1,
            sample_format: SampleFormat::F32,
        })
        .unwrap();
        let first = f32_bytes(&[0.5f32; 441]);
        let second = f32_bytes(&[-0.5f32; 441]);
        let mut out = resampler.process_bytes(&first);
        out.extend(resampler.process_bytes(&second));
        assert!(out.len() > 900);
        assert!(out.iter().all(|value| value.is_finite()));
    }

    #[test]
    fn silence_is_zero_padded_to_full_tick() {
        let mut mixer = AudioMixer::new();
        for config in [
            AudioConfig::Silent,
            AudioConfig::SystemOnly,
            AudioConfig::MicOnly,
            AudioConfig::MicAndSystem,
        ] {
            let tick = mixer.pop_mixed_tick_i16(config);
            assert_eq!(tick.len(), TICK_SAMPLES);
            assert!(tick.iter().all(|&sample| sample == 0));
        }
    }

    #[test]
    fn partial_input_pads_rest_of_tick() {
        let mut mixer = AudioMixer::new();
        mixer.push_system(&[1.0f32; 4]);
        let tick = mixer.pop_mixed_tick_i16(AudioConfig::SystemOnly);
        assert_eq!(tick.len(), TICK_SAMPLES);
        assert!(tick[..4].iter().all(|&sample| sample == 32_767));
        assert!(tick[4..].iter().all(|&sample| sample == 0));
    }

    #[test]
    fn buffer_caps_at_max_and_drops_oldest_pairs() {
        let mut mixer = AudioMixer::new();
        let input: Vec<f32> = (0..MAX_BUFFER_SAMPLES + 100).map(|i| i as f32).collect();
        mixer.push_system(&input);
        assert_eq!(mixer.system_buf.len(), MAX_BUFFER_SAMPLES);
        assert_eq!(mixer.system_buf.front().copied(), Some(100.0));
        assert_eq!(
            mixer.system_buf.back().copied(),
            Some((MAX_BUFFER_SAMPLES + 99) as f32)
        );
    }

    #[test]
    fn dual_source_is_soft_limited() {
        let mut mixer = AudioMixer::new();
        mixer.push_system(&[1.0f32; TICK_SAMPLES]);
        mixer.push_mic(&[1.0f32; TICK_SAMPLES]);
        let tick = mixer.pop_mixed_tick_i16(AudioConfig::MicAndSystem);
        assert_eq!(tick.len(), TICK_SAMPLES);
        assert!(
            tick.iter()
                .all(|&sample| sample > 30_000 && sample < 32_767)
        );

        let mut single = AudioMixer::new();
        single.push_system(&[1.0f32; TICK_SAMPLES]);
        let tick = single.pop_mixed_tick_i16(AudioConfig::SystemOnly);
        assert!(tick.iter().all(|&sample| sample == 32_767));
    }

    #[test]
    fn mic_only_ignores_system_samples() {
        let mut mixer = AudioMixer::new();
        mixer.push_system(&[1.0f32; TICK_SAMPLES]);
        mixer.push_mic(&[0.5f32; TICK_SAMPLES]);
        let tick = mixer.pop_mixed_tick_i16(AudioConfig::MicOnly);
        assert!(tick.iter().all(|&sample| sample == 16_384));
    }
}
