use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::domain::{AudioConfig, CaptureConfig, Dimensions, Hns, RecordingStats};
use crate::mixer::{
    AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, AudioMixer, PcmFormat, ResamplerState, SampleFormat,
    TICK_DURATION_HNS, TICK_FRAMES,
};

pub const SYNTHETIC_WIDTH: u32 = 640;
pub const SYNTHETIC_HEIGHT: u32 = 360;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStatus {
    NewFrame,
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioChannel {
    System,
    Mic,
}

pub trait FrameSource: Send {
    fn dimensions(&self) -> Dimensions;
    fn next_frame(&mut self) -> Result<FrameStatus, String>;
    fn bgra(&self) -> &[u8];
    fn backend_name(&self) -> &'static str {
        "unknown"
    }
}

pub trait AudioSource: Send {
    fn format(&self, channel: AudioChannel) -> PcmFormat;
    fn read_chunk(&mut self, channel: AudioChannel) -> Result<Vec<u8>, String>;
}

pub trait MediaSink: Send {
    fn open(&mut self, config: &CaptureConfig, dimensions: Dimensions) -> Result<(), String>;
    fn write_video(&mut self, bgra: &[u8], timestamp_hns: Hns) -> Result<usize, String>;
    fn write_audio(&mut self, samples: &[i16], timestamp_hns: Hns) -> Result<usize, String>;
    fn finalize(&mut self) -> Result<(), String>;
    fn hardware_encoder(&self) -> bool {
        false
    }
}

pub struct SyntheticFrameSource {
    dimensions: Dimensions,
    frame_index: u64,
    buffer: Vec<u8>,
}

impl SyntheticFrameSource {
    pub fn new() -> Self {
        let dimensions = Dimensions {
            width: SYNTHETIC_WIDTH,
            height: SYNTHETIC_HEIGHT,
        };
        let mut source = Self {
            dimensions,
            frame_index: 0,
            buffer: vec![0; (SYNTHETIC_WIDTH * SYNTHETIC_HEIGHT * 4) as usize],
        };
        source.paint_base();
        source.paint_stripe();
        source
    }

    fn paint_base(&mut self) {
        let width = self.dimensions.width as usize;
        let height = self.dimensions.height as usize;
        let half = height / 2;
        for y in 0..height {
            let (b, g, r) = if y < half {
                (220, 100, 30)
            } else {
                (30, 100, 220)
            };
            let row = y * width * 4;
            for x in 0..width {
                let index = row + x * 4;
                self.buffer[index] = b;
                self.buffer[index + 1] = g;
                self.buffer[index + 2] = r;
                self.buffer[index + 3] = 255;
            }
        }
    }

    fn paint_stripe(&mut self) {
        const STRIPE_WIDTH: usize = 40;
        let width = self.dimensions.width as usize;
        let height = self.dimensions.height as usize;
        let start_x = (self.frame_index as usize * 8) % width;
        for dx in 0..STRIPE_WIDTH {
            let x = (start_x + dx) % width;
            for y in 0..height {
                let index = (y * width + x) * 4;
                self.buffer[index] = 255;
                self.buffer[index + 1] = 255;
                self.buffer[index + 2] = 255;
                self.buffer[index + 3] = 255;
            }
        }
    }
}

impl Default for SyntheticFrameSource {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameSource for SyntheticFrameSource {
    fn dimensions(&self) -> Dimensions {
        self.dimensions
    }

    fn next_frame(&mut self) -> Result<FrameStatus, String> {
        self.frame_index = self.frame_index.wrapping_add(1);
        self.paint_base();
        self.paint_stripe();
        Ok(FrameStatus::NewFrame)
    }

    fn bgra(&self) -> &[u8] {
        &self.buffer
    }

    fn backend_name(&self) -> &'static str {
        "synthetic"
    }
}

pub struct SyntheticAudioSource {
    format: PcmFormat,
    system_phase: f32,
    mic_phase: f32,
}

impl SyntheticAudioSource {
    pub fn new() -> Self {
        Self {
            format: PcmFormat {
                sample_rate: AUDIO_SAMPLE_RATE,
                channels: AUDIO_CHANNELS,
                sample_format: SampleFormat::F32,
            },
            system_phase: 0.0,
            mic_phase: 0.0,
        }
    }
}

impl Default for SyntheticAudioSource {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioSource for SyntheticAudioSource {
    fn format(&self, _channel: AudioChannel) -> PcmFormat {
        self.format
    }

    fn read_chunk(&mut self, channel: AudioChannel) -> Result<Vec<u8>, String> {
        let (phase, frequency) = match channel {
            AudioChannel::System => (&mut self.system_phase, 440.0f32),
            AudioChannel::Mic => (&mut self.mic_phase, 660.0f32),
        };
        let step = std::f32::consts::TAU * frequency / AUDIO_SAMPLE_RATE as f32;
        let mut bytes = Vec::with_capacity(TICK_FRAMES * usize::from(AUDIO_CHANNELS) * 4);
        for _ in 0..TICK_FRAMES {
            let sample = phase.sin() * 0.2;
            bytes.extend_from_slice(&sample.to_le_bytes());
            bytes.extend_from_slice(&sample.to_le_bytes());
            *phase = (*phase + step).rem_euclid(std::f32::consts::TAU);
        }
        Ok(bytes)
    }
}

enum EncoderMessage {
    Video {
        bgra: Vec<u8>,
        timestamp_hns: Hns,
    },
    Audio {
        samples: Vec<i16>,
        timestamp_hns: Hns,
    },
}

pub struct RecordingHandle {
    stop_flag: Arc<AtomicBool>,
    video_frames: Arc<AtomicU64>,
    audio_packets: Arc<AtomicU64>,
    bytes_written: Arc<AtomicU64>,
    dropped_frames: Arc<AtomicU64>,
    started_at: Instant,
    capture_backend: &'static str,
    hardware_encoder: bool,
    video_thread: JoinHandle<Result<(), String>>,
    audio_thread: Option<JoinHandle<Result<(), String>>>,
    encoder_thread: JoinHandle<Result<(), String>>,
}

impl RecordingHandle {
    pub fn live_stats(&self) -> RecordingStats {
        RecordingStats {
            elapsed_ms: self.started_at.elapsed().as_millis() as u64,
            video_frames: self.video_frames.load(Ordering::Acquire),
            audio_packets: self.audio_packets.load(Ordering::Acquire),
            bytes_written: self.bytes_written.load(Ordering::Acquire),
            dropped_frames: self.dropped_frames.load(Ordering::Acquire),
            capture_backend: self.capture_backend,
            hardware_encoder: self.hardware_encoder,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.stop_flag.load(Ordering::Acquire)
    }

    pub fn stop(self) -> Result<RecordingStats, String> {
        let Self {
            stop_flag,
            video_frames,
            audio_packets,
            bytes_written,
            dropped_frames,
            started_at,
            capture_backend,
            hardware_encoder,
            video_thread,
            audio_thread,
            encoder_thread,
        } = self;

        stop_flag.store(true, Ordering::Release);

        let mut errors = Vec::new();
        if let Err(error) = join_thread("video", video_thread.join()) {
            errors.push(error);
        }
        if let Some(handle) = audio_thread
            && let Err(error) = join_thread("audio", handle.join())
        {
            errors.push(error);
        }
        if let Err(error) = join_thread("encoder", encoder_thread.join()) {
            errors.push(error);
        }

        let elapsed_ms = started_at.elapsed().as_millis() as u64;
        if !errors.is_empty() {
            return Err(errors.join("; "));
        }

        Ok(RecordingStats {
            elapsed_ms,
            video_frames: video_frames.load(Ordering::Acquire),
            audio_packets: audio_packets.load(Ordering::Acquire),
            bytes_written: bytes_written.load(Ordering::Acquire),
            dropped_frames: dropped_frames.load(Ordering::Acquire),
            capture_backend,
            hardware_encoder,
        })
    }
}

pub fn start_recording(
    config: CaptureConfig,
    frame_source: Box<dyn FrameSource>,
    audio_source: Option<Box<dyn AudioSource>>,
    sink: Box<dyn MediaSink>,
) -> Result<RecordingHandle, String> {
    if config.fps == 0 {
        return Err("frames per second must be greater than zero".into());
    }

    let dimensions = frame_source.dimensions();
    let expected_bytes = u64::from(dimensions.width)
        .checked_mul(u64::from(dimensions.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "frame dimensions overflow".to_string())?;
    let expected_bytes =
        usize::try_from(expected_bytes).map_err(|_| "frame buffer is too large".to_string())?;
    let actual_bytes = frame_source.bgra().len();
    if actual_bytes != expected_bytes {
        return Err(format!(
            "frame buffer has {actual_bytes} bytes, expected {expected_bytes}"
        ));
    }

    let audio_setup = if config.audio.has_any() {
        let source =
            audio_source.ok_or_else(|| "audio was enabled without an audio source".to_string())?;
        let system_resampler = if config.audio.has_system() {
            Some(ResamplerState::new(source.format(AudioChannel::System))?)
        } else {
            None
        };
        let mic_resampler = if config.audio.has_mic() {
            Some(ResamplerState::new(source.format(AudioChannel::Mic))?)
        } else {
            None
        };
        Some((source, system_resampler, mic_resampler))
    } else {
        None
    };

    let capture_backend = frame_source.backend_name();

    let stop_flag = Arc::new(AtomicBool::new(false));
    let video_frames = Arc::new(AtomicU64::new(0));
    let audio_packets = Arc::new(AtomicU64::new(0));
    let bytes_written = Arc::new(AtomicU64::new(0));
    let dropped_frames = Arc::new(AtomicU64::new(0));
    let started_at = Instant::now();

    let (sender, receiver) = sync_channel::<EncoderMessage>(16);
    let video_sender = sender.clone();
    let audio_sender = audio_setup.as_ref().map(|_| sender.clone());
    drop(sender);

    let (encoder_thread, open_ack) = spawn_encoder(
        sink,
        config.clone(),
        dimensions,
        receiver,
        Arc::clone(&stop_flag),
        Arc::clone(&bytes_written),
    );
    let hardware_encoder = match open_ack.recv() {
        Ok(Ok(hardware)) => hardware,
        Ok(Err(error)) => {
            stop_flag.store(true, Ordering::Release);
            let _ = encoder_thread.join();
            return Err(error);
        }
        Err(_) => {
            stop_flag.store(true, Ordering::Release);
            let _ = encoder_thread.join();
            return Err("encoder thread exited before opening the sink".into());
        }
    };

    let fps = config.fps;
    let audio_config = config.audio;

    let video_handle = {
        let stop = Arc::clone(&stop_flag);
        let frames = Arc::clone(&video_frames);
        let dropped = Arc::clone(&dropped_frames);
        let mut source = frame_source;
        thread::spawn(move || {
            let result = run_video(
                &mut *source,
                fps,
                started_at,
                &stop,
                &frames,
                &dropped,
                video_sender,
            );
            if result.is_err() {
                stop.store(true, Ordering::Release);
            }
            result
        })
    };

    let audio_thread = audio_setup.map(|(mut source, system_resampler, mic_resampler)| {
        let stop = Arc::clone(&stop_flag);
        let packets = Arc::clone(&audio_packets);
        let sender = audio_sender.expect("audio sender exists when audio is enabled");
        thread::spawn(move || {
            let result = run_audio(
                &mut *source,
                audio_config,
                started_at,
                &stop,
                &packets,
                sender,
                system_resampler,
                mic_resampler,
            );
            if result.is_err() {
                stop.store(true, Ordering::Release);
            }
            result
        })
    });

    Ok(RecordingHandle {
        stop_flag,
        video_frames,
        audio_packets,
        bytes_written,
        dropped_frames,
        started_at,
        capture_backend,
        hardware_encoder,
        video_thread: video_handle,
        audio_thread,
        encoder_thread,
    })
}

type EncoderHandles = (
    JoinHandle<Result<(), String>>,
    Receiver<Result<bool, String>>,
);

fn spawn_encoder(
    mut sink: Box<dyn MediaSink>,
    config: CaptureConfig,
    dimensions: Dimensions,
    receiver: Receiver<EncoderMessage>,
    stop: Arc<AtomicBool>,
    bytes_written: Arc<AtomicU64>,
) -> EncoderHandles {
    let (ack_sender, ack_receiver) = std::sync::mpsc::channel();
    let handle = thread::spawn(move || {
        let result = match sink.open(&config, dimensions) {
            Ok(()) => {
                let hardware = sink.hardware_encoder();
                let _ = ack_sender.send(Ok(hardware));
                run_encoder(&mut *sink, receiver, &bytes_written)
            }
            Err(error) => {
                let _ = ack_sender.send(Err(error.clone()));
                Err(error)
            }
        };
        if result.is_err() {
            stop.store(true, Ordering::Release);
        }
        result
    });
    (handle, ack_receiver)
}

fn run_encoder(
    sink: &mut dyn MediaSink,
    receiver: Receiver<EncoderMessage>,
    bytes_written: &AtomicU64,
) -> Result<(), String> {
    let mut result = Ok(());
    while let Ok(message) = receiver.recv() {
        let write_result = match message {
            EncoderMessage::Video {
                bgra,
                timestamp_hns,
            } => sink.write_video(&bgra, timestamp_hns),
            EncoderMessage::Audio {
                samples,
                timestamp_hns,
            } => sink.write_audio(&samples, timestamp_hns),
        };
        match write_result {
            Ok(bytes) => {
                bytes_written.fetch_add(bytes as u64, Ordering::Relaxed);
            }
            Err(error) => {
                result = Err(error);
                break;
            }
        }
    }

    if result.is_ok() {
        result = sink.finalize();
    } else {
        let _finalize_attempt = sink.finalize();
    }
    result
}

fn run_video(
    source: &mut dyn FrameSource,
    fps: u32,
    started_at: Instant,
    stop: &AtomicBool,
    frames: &AtomicU64,
    dropped: &AtomicU64,
    sender: SyncSender<EncoderMessage>,
) -> Result<(), String> {
    let interval = Duration::from_nanos(1_000_000_000 / u64::from(fps.max(1)));
    let mut next_tick = Instant::now();

    while !stop.load(Ordering::Acquire) {
        if source.next_frame()? == FrameStatus::NewFrame {
            let message = EncoderMessage::Video {
                bgra: source.bgra().to_vec(),
                timestamp_hns: Hns::from_duration(started_at.elapsed()),
            };
            match sender.try_send(message) {
                Ok(()) => {
                    frames.fetch_add(1, Ordering::Relaxed);
                }
                Err(TrySendError::Full(_)) => {
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
        next_tick += interval;
        sleep_until(&mut next_tick, interval);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_audio(
    source: &mut dyn AudioSource,
    config: AudioConfig,
    started_at: Instant,
    stop: &AtomicBool,
    packets: &AtomicU64,
    sender: SyncSender<EncoderMessage>,
    mut system_resampler: Option<ResamplerState>,
    mut mic_resampler: Option<ResamplerState>,
) -> Result<(), String> {
    let interval = Duration::from_nanos((TICK_DURATION_HNS.0 as u64) * 100);
    let mut next_tick = Instant::now();
    let mut mixer = AudioMixer::new();

    while !stop.load(Ordering::Acquire) {
        if config.has_system() {
            let bytes = source.read_chunk(AudioChannel::System)?;
            if let Some(resampler) = system_resampler.as_mut() {
                let samples = resampler.process_bytes(&bytes);
                mixer.push_system(&samples);
            }
        }
        if config.has_mic() {
            let bytes = source.read_chunk(AudioChannel::Mic)?;
            if let Some(resampler) = mic_resampler.as_mut() {
                let samples = resampler.process_bytes(&bytes);
                mixer.push_mic(&samples);
            }
        }

        let samples = mixer.pop_mixed_tick_i16(config);
        let message = EncoderMessage::Audio {
            samples,
            timestamp_hns: Hns::from_duration(started_at.elapsed()),
        };
        match sender.try_send(message) {
            Ok(()) => {
                packets.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => break,
        }

        next_tick += interval;
        sleep_until(&mut next_tick, interval);
    }
    Ok(())
}

fn sleep_until(next_tick: &mut Instant, interval: Duration) {
    let now = Instant::now();
    if *next_tick > now {
        thread::sleep(*next_tick - now);
    } else if now.duration_since(*next_tick) > interval {
        *next_tick = now;
    }
}

fn join_thread(name: &str, result: std::thread::Result<Result<(), String>>) -> Result<(), String> {
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(format!("{name} thread failed: {error}")),
        Err(_) => Err(format!("{name} thread panicked")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixer::TICK_SAMPLES;
    use std::path::PathBuf;
    use std::sync::Mutex;

    #[derive(Debug, Clone, Default)]
    struct MemoryData {
        opened: bool,
        dimensions: Option<Dimensions>,
        video: Vec<(Hns, Vec<u8>)>,
        audio: Vec<(Hns, Vec<i16>)>,
        finalized: bool,
        bytes_written: u64,
    }

    struct MemorySink {
        data: Arc<Mutex<MemoryData>>,
    }

    impl MediaSink for MemorySink {
        fn open(&mut self, _config: &CaptureConfig, dimensions: Dimensions) -> Result<(), String> {
            let mut data = self.data.lock().map_err(|_| "memory sink poisoned")?;
            data.opened = true;
            data.dimensions = Some(dimensions);
            Ok(())
        }

        fn write_video(&mut self, bgra: &[u8], timestamp_hns: Hns) -> Result<usize, String> {
            let mut data = self.data.lock().map_err(|_| "memory sink poisoned")?;
            data.video.push((timestamp_hns, bgra.to_vec()));
            data.bytes_written += bgra.len() as u64;
            Ok(bgra.len())
        }

        fn write_audio(&mut self, samples: &[i16], timestamp_hns: Hns) -> Result<usize, String> {
            let mut data = self.data.lock().map_err(|_| "memory sink poisoned")?;
            data.audio.push((timestamp_hns, samples.to_vec()));
            let bytes = samples.len() * 2;
            data.bytes_written += bytes as u64;
            Ok(bytes)
        }

        fn finalize(&mut self) -> Result<(), String> {
            let mut data = self.data.lock().map_err(|_| "memory sink poisoned")?;
            data.finalized = true;
            Ok(())
        }
    }

    fn test_config(audio: AudioConfig) -> CaptureConfig {
        CaptureConfig {
            display_index: 0,
            fps: 60,
            video_bitrate: 1_000_000,
            audio,
            output_path: PathBuf::from("memory.mp4"),
        }
    }

    fn run_mode(audio: AudioConfig) -> (RecordingStats, MemoryData) {
        let data = Arc::new(Mutex::new(MemoryData::default()));
        let sink = MemorySink {
            data: Arc::clone(&data),
        };
        let audio_source = audio
            .has_any()
            .then(|| Box::new(SyntheticAudioSource::new()) as Box<dyn AudioSource>);
        let handle = start_recording(
            test_config(audio),
            Box::new(SyntheticFrameSource::new()),
            audio_source,
            Box::new(sink),
        )
        .unwrap();
        thread::sleep(Duration::from_millis(100));
        let stats = handle.stop().unwrap();
        let memory = data.lock().unwrap().clone();
        (stats, memory)
    }

    #[test]
    fn synthetic_frame_layout_is_bgra_with_moving_stripe() {
        let mut source = SyntheticFrameSource::new();
        assert_eq!(
            source.dimensions(),
            Dimensions {
                width: 640,
                height: 360
            }
        );
        assert_eq!(source.bgra().len(), 640 * 360 * 4);
        assert_eq!(source.next_frame().unwrap(), FrameStatus::NewFrame);

        let frame = source.bgra();
        let top_left = (10 * 640) * 4;
        assert_eq!(&frame[top_left..top_left + 4], &[220, 100, 30, 255]);
        let bottom_left = (200 * 640) * 4;
        assert_eq!(&frame[bottom_left..bottom_left + 4], &[30, 100, 220, 255]);
        let stripe = (10 * 640 + 10) * 4;
        assert_eq!(&frame[stripe..stripe + 4], &[255, 255, 255, 255]);
    }

    #[test]
    fn records_silent_mode() {
        let (stats, memory) = run_mode(AudioConfig::Silent);
        assert!(memory.opened);
        assert_eq!(
            memory.dimensions,
            Some(Dimensions {
                width: 640,
                height: 360
            })
        );
        assert!(!memory.video.is_empty());
        assert!(memory.audio.is_empty());
        assert!(memory.finalized);
        assert_eq!(stats.video_frames as usize, memory.video.len());
        assert_eq!(stats.audio_packets, 0);
        assert!(stats.bytes_written > 0);
        assert_eq!(stats.bytes_written, memory.bytes_written);
        assert_eq!(stats.capture_backend, "synthetic");
        assert!(!stats.hardware_encoder);
    }

    #[test]
    fn records_system_only_mode() {
        let (stats, memory) = run_mode(AudioConfig::SystemOnly);
        assert!(!memory.video.is_empty());
        assert!(!memory.audio.is_empty());
        assert_eq!(stats.audio_packets as usize, memory.audio.len());
        assert!(
            memory
                .audio
                .iter()
                .all(|(_, samples)| samples.len() == TICK_SAMPLES)
        );
    }

    #[test]
    fn records_mic_only_mode() {
        let (stats, memory) = run_mode(AudioConfig::MicOnly);
        assert!(!memory.video.is_empty());
        assert!(!memory.audio.is_empty());
        assert_eq!(stats.audio_packets as usize, memory.audio.len());
        assert!(
            memory
                .audio
                .iter()
                .all(|(_, samples)| samples.len() == TICK_SAMPLES)
        );
    }

    #[test]
    fn records_mic_and_system_mode() {
        let (stats, memory) = run_mode(AudioConfig::MicAndSystem);
        assert!(!memory.video.is_empty());
        assert!(!memory.audio.is_empty());
        assert_eq!(stats.audio_packets as usize, memory.audio.len());
        assert!(
            memory
                .audio
                .iter()
                .all(|(_, samples)| samples.len() == TICK_SAMPLES)
        );
    }

    #[test]
    fn audio_modes_are_distinct() {
        let (_, system) = run_mode(AudioConfig::SystemOnly);
        let (_, mic) = run_mode(AudioConfig::MicOnly);
        let (_, mixed) = run_mode(AudioConfig::MicAndSystem);
        let system_first = &system.audio[0].1;
        let mic_first = &mic.audio[0].1;
        let mixed_first = &mixed.audio[0].1;
        assert_ne!(system_first, mic_first);
        assert_ne!(system_first, mixed_first);
        assert_ne!(mic_first, mixed_first);
        assert!(system_first.iter().any(|&sample| sample != 0));
        assert!(mic_first.iter().any(|&sample| sample != 0));
    }
}
