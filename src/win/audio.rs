use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eCapture, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};

use super::ensure_thread_mta;
use crate::domain::AudioConfig;
use crate::mixer::{AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, PcmFormat, SampleFormat};
use crate::pipeline::{AudioChannel, AudioSource};

pub struct WasapiAudioSource {
    system: Option<WasapiStream>,
    mic: Option<WasapiStream>,
}

impl WasapiAudioSource {
    pub fn open(config: AudioConfig) -> Result<Self, String> {
        let system = if config.has_system() {
            Some(WasapiStream::open(true)?)
        } else {
            None
        };
        let mic = if config.has_mic() {
            Some(WasapiStream::open(false)?)
        } else {
            None
        };
        Ok(Self { system, mic })
    }
}

// SAFETY: the WASAPI handles are only ever used by the single audio thread.
unsafe impl Send for WasapiAudioSource {}

impl AudioSource for WasapiAudioSource {
    fn format(&self, channel: AudioChannel) -> PcmFormat {
        let stream = match channel {
            AudioChannel::System => self.system.as_ref(),
            AudioChannel::Mic => self.mic.as_ref(),
        };
        stream.map_or(
            PcmFormat {
                sample_rate: AUDIO_SAMPLE_RATE,
                channels: AUDIO_CHANNELS,
                sample_format: SampleFormat::F32,
            },
            |stream| stream.format,
        )
    }

    fn read_chunk(&mut self, channel: AudioChannel) -> Result<Vec<u8>, String> {
        ensure_thread_mta()?;
        let stream = match channel {
            AudioChannel::System => self.system.as_ref(),
            AudioChannel::Mic => self.mic.as_ref(),
        };
        match stream {
            Some(stream) => stream.read_available(),
            None => Ok(Vec::new()),
        }
    }
}

struct WasapiStream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    format: PcmFormat,
    block_align: usize,
}

// SAFETY: the WASAPI handles are only ever used by the single audio thread.
unsafe impl Send for WasapiStream {}

impl WasapiStream {
    fn open(loopback: bool) -> Result<Self, String> {
        ensure_thread_mta()?;

        let enumerator: IMMDeviceEnumerator = unsafe {
            CoCreateInstance(
                &MMDeviceEnumerator,
                None::<&windows::core::IUnknown>,
                CLSCTX_ALL,
            )
        }
        .map_err(|error| format!("WASAPI device enumerator: {error}"))?;
        let device = unsafe {
            enumerator.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)
        }
        .map_err(|error| format!("WASAPI default endpoint: {error}"))?;
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|error| format!("WASAPI audio client: {error}"))?;

        let mix_format = unsafe { client.GetMixFormat() }
            .map_err(|error| format!("WASAPI mix format: {error}"))?;
        let parsed = unsafe { parse_mix_format(mix_format) };
        let init_result = match parsed {
            Ok((format, block_align)) => unsafe {
                client
                    .Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        if loopback {
                            AUDCLNT_STREAMFLAGS_LOOPBACK
                        } else {
                            0
                        },
                        2_000_000,
                        0,
                        mix_format,
                        None,
                    )
                    .map(|()| (format, block_align))
                    .map_err(|error| format!("WASAPI initialize: {error}"))
            },
            Err(error) => Err(error),
        };
        unsafe { CoTaskMemFree(Some(mix_format as *const core::ffi::c_void)) };
        let (format, block_align) = init_result?;

        let capture: IAudioCaptureClient = unsafe { client.GetService() }
            .map_err(|error| format!("WASAPI capture client: {error}"))?;
        unsafe { client.Start() }.map_err(|error| format!("WASAPI start: {error}"))?;

        Ok(Self {
            client,
            capture,
            format,
            block_align,
        })
    }

    fn read_available(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        loop {
            let packet_frames = unsafe { self.capture.GetNextPacketSize() }
                .map_err(|error| format!("WASAPI packet size: {error}"))?;
            if packet_frames == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
            }
            .map_err(|error| format!("WASAPI get buffer: {error}"))?;

            let byte_count = frames as usize * self.block_align;
            if (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 {
                out.resize(out.len() + byte_count, 0);
            } else if !data.is_null() && byte_count > 0 {
                let bytes = unsafe { std::slice::from_raw_parts(data, byte_count) };
                out.extend_from_slice(bytes);
            }
            unsafe { self.capture.ReleaseBuffer(frames) }
                .map_err(|error| format!("WASAPI release buffer: {error}"))?;
            if frames == 0 {
                break;
            }
        }
        Ok(out)
    }
}

impl Drop for WasapiStream {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

unsafe fn parse_mix_format(mix_format: *const WAVEFORMATEX) -> Result<(PcmFormat, usize), String> {
    if mix_format.is_null() {
        return Err("WASAPI mix format was null".into());
    }
    let base = unsafe { *mix_format };
    let tag = base.wFormatTag;
    let channels = base.nChannels;
    let sample_rate = base.nSamplesPerSec;
    let block_align = base.nBlockAlign as usize;
    let bits = base.wBitsPerSample;

    let sample_format = if u32::from(tag) == WAVE_FORMAT_EXTENSIBLE {
        let extended = unsafe { *mix_format.cast::<WAVEFORMATEXTENSIBLE>() };
        let sub_format = extended.SubFormat;
        if sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
            SampleFormat::F32
        } else if sub_format == KSDATAFORMAT_SUBTYPE_PCM {
            match bits {
                16 => SampleFormat::I16,
                32 => SampleFormat::I32,
                _ => return Err(format!("unsupported PCM bit depth: {bits}")),
            }
        } else {
            return Err("unsupported extensible WASAPI format".into());
        }
    } else if u32::from(tag) == WAVE_FORMAT_IEEE_FLOAT {
        SampleFormat::F32
    } else if u32::from(tag) == WAVE_FORMAT_PCM {
        match bits {
            16 => SampleFormat::I16,
            32 => SampleFormat::I32,
            _ => return Err(format!("unsupported PCM bit depth: {bits}")),
        }
    } else {
        return Err(format!("unsupported WASAPI format tag: {tag}"));
    };

    if block_align == 0 {
        return Err("WASAPI block alignment was zero".into());
    }

    Ok((
        PcmFormat {
            sample_rate,
            channels,
            sample_format,
        },
        block_align,
    ))
}
