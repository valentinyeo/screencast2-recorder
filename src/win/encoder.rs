use std::path::Path;

use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFByteStream, IMFMediaType, IMFSample, IMFSinkWriter,
    MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AVG_BITRATE,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SINK_WRITER_DISABLE_THROTTLING,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_AUDIO_STREAM,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR,
    MF_TRANSCODE_CONTAINERTYPE, MF_VERSION, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFCreateSinkWriterFromURL, MFCreateSourceReaderFromURL, MFMediaType_Audio, MFMediaType_Video,
    MFSTARTUP_LITE, MFShutdown, MFStartup, MFTranscodeContainerType_MPEG4, MFVideoFormat_H264,
    MFVideoFormat_RGB32, MFVideoInterlace_Progressive, eAVEncH264VProfile_Main,
};
use windows::core::PCWSTR;

use super::{ComGuard, to_wide_null};
use crate::domain::{CaptureConfig, Dimensions, Hns};
use crate::mixer::TICK_DURATION_HNS;
use crate::pipeline::MediaSink;

pub struct MfEncoder {
    writer: Option<IMFSinkWriter>,
    video_stream: u32,
    audio_stream: Option<u32>,
    frame_duration_hns: i64,
    hardware: bool,
    mf_started: bool,
    _com: Option<ComGuard>,
}

impl MfEncoder {
    pub fn new() -> Self {
        Self {
            writer: None,
            video_stream: 0,
            audio_stream: None,
            frame_duration_hns: 0,
            hardware: false,
            mf_started: false,
            _com: None,
        }
    }

    fn shutdown_mf(&mut self) {
        if self.mf_started {
            self.mf_started = false;
            let _ = unsafe { MFShutdown() };
        }
        self._com = None;
    }
}

impl Default for MfEncoder {
    fn default() -> Self {
        Self::new()
    }
}

// SAFETY: the Media Foundation objects are only ever used by the single encoder thread.
unsafe impl Send for MfEncoder {}

impl Drop for MfEncoder {
    fn drop(&mut self) {
        self.writer = None;
        self.shutdown_mf();
    }
}

impl MediaSink for MfEncoder {
    fn open(&mut self, config: &CaptureConfig, dimensions: Dimensions) -> Result<(), String> {
        if let Some(parent) = config.output_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create output folder: {error}"))?;
            }
        }

        let com = ComGuard::init_mta()?;
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }
            .map_err(|error| format!("MFStartup failed: {error}"))?;
        self._com = Some(com);
        self.mf_started = true;

        let mut last_error = String::new();
        for hardware in [true, false] {
            match setup_writer(config, dimensions, hardware) {
                Ok((writer, video_stream, audio_stream)) => {
                    self.writer = Some(writer);
                    self.video_stream = video_stream;
                    self.audio_stream = audio_stream;
                    self.frame_duration_hns = 10_000_000 / i64::from(config.fps.max(1));
                    self.hardware = hardware;
                    return Ok(());
                }
                Err(error) => last_error = error,
            }
        }
        Err(format!(
            "Media Foundation sink writer setup failed: {last_error}"
        ))
    }

    fn write_video(&mut self, bgra: &[u8], timestamp_hns: Hns) -> Result<usize, String> {
        let writer = self
            .writer
            .as_ref()
            .ok_or_else(|| "encoder is not open".to_string())?;
        write_buffer(
            writer,
            self.video_stream,
            bgra,
            timestamp_hns.0,
            self.frame_duration_hns,
        )?;
        Ok(bgra.len())
    }

    fn write_audio(&mut self, samples: &[i16], timestamp_hns: Hns) -> Result<usize, String> {
        let Some(stream) = self.audio_stream else {
            return Ok(0);
        };
        let writer = self
            .writer
            .as_ref()
            .ok_or_else(|| "encoder is not open".to_string())?;
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        write_buffer(writer, stream, &bytes, timestamp_hns.0, TICK_DURATION_HNS.0)?;
        Ok(bytes.len())
    }

    fn finalize(&mut self) -> Result<(), String> {
        let result = match self.writer.take() {
            Some(writer) => unsafe { writer.Finalize() }
                .map_err(|error| format!("sink writer finalize failed: {error}")),
            None => Ok(()),
        };
        self.shutdown_mf();
        result
    }

    fn hardware_encoder(&self) -> bool {
        self.hardware
    }
}

fn setup_writer(
    config: &CaptureConfig,
    dimensions: Dimensions,
    hardware: bool,
) -> Result<(IMFSinkWriter, u32, Option<u32>), String> {
    let mut attributes: Option<IMFAttributes> = None;
    unsafe { MFCreateAttributes(&mut attributes, 4) }
        .map_err(|error| format!("MFCreateAttributes: {error}"))?;
    let attributes = attributes.ok_or_else(|| "sink attributes were not created".to_string())?;
    let hardware_transforms = if hardware { 1 } else { 0 };
    unsafe {
        attributes
            .SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)
            .map_err(|error| format!("sink writer attributes: {error}"))?;
        attributes
            .SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)
            .map_err(|error| format!("sink writer attributes: {error}"))?;
        attributes
            .SetUINT32(
                &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
                hardware_transforms,
            )
            .map_err(|error| format!("sink writer attributes: {error}"))?;
    }

    let wide_path = to_wide_null(&config.output_path.to_string_lossy());
    let writer = unsafe {
        MFCreateSinkWriterFromURL(
            PCWSTR(wide_path.as_ptr()),
            None::<&IMFByteStream>,
            &attributes,
        )
    }
    .map_err(|error| format!("MFCreateSinkWriterFromURL: {error}"))?;

    let video_output = video_output_type(config, dimensions)
        .map_err(|error| format!("video output media type: {error}"))?;
    let video_input = video_input_type(config, dimensions)
        .map_err(|error| format!("video input media type: {error}"))?;
    let video_stream = unsafe { writer.AddStream(&video_output) }
        .map_err(|error| format!("add video stream: {error}"))?;
    unsafe { writer.SetInputMediaType(video_stream, &video_input, None::<&IMFAttributes>) }
        .map_err(|error| format!("set video input type: {error}"))?;

    let audio_stream = if config.audio.has_any() {
        let audio_output =
            audio_output_type().map_err(|error| format!("audio output media type: {error}"))?;
        let audio_input =
            audio_input_type().map_err(|error| format!("audio input media type: {error}"))?;
        let stream = unsafe { writer.AddStream(&audio_output) }
            .map_err(|error| format!("add audio stream: {error}"))?;
        unsafe { writer.SetInputMediaType(stream, &audio_input, None::<&IMFAttributes>) }
            .map_err(|error| format!("set audio input type: {error}"))?;
        Some(stream)
    } else {
        None
    };

    unsafe { writer.BeginWriting() }.map_err(|error| format!("BeginWriting: {error}"))?;

    Ok((writer, video_stream, audio_stream))
}

fn new_media_type() -> windows::core::Result<IMFMediaType> {
    unsafe { MFCreateMediaType() }
}

fn video_output_type(
    config: &CaptureConfig,
    dimensions: Dimensions,
) -> windows::core::Result<IMFMediaType> {
    let media_type = new_media_type()?;
    let frame_size = (u64::from(dimensions.width) << 32) | u64::from(dimensions.height);
    let frame_rate = (u64::from(config.fps) << 32) | 1;
    unsafe {
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        media_type.SetUINT32(&MF_MT_AVG_BITRATE, config.video_bitrate)?;
        media_type.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
        media_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        media_type.SetUINT64(&MF_MT_FRAME_SIZE, frame_size)?;
        media_type.SetUINT64(&MF_MT_FRAME_RATE, frame_rate)?;
        media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
    }
    Ok(media_type)
}

fn video_input_type(
    config: &CaptureConfig,
    dimensions: Dimensions,
) -> windows::core::Result<IMFMediaType> {
    let media_type = new_media_type()?;
    let frame_size = (u64::from(dimensions.width) << 32) | u64::from(dimensions.height);
    let frame_rate = (u64::from(config.fps) << 32) | 1;
    unsafe {
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        media_type.SetUINT32(&MF_MT_DEFAULT_STRIDE, dimensions.width * 4)?;
        media_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        media_type.SetUINT64(&MF_MT_FRAME_SIZE, frame_size)?;
        media_type.SetUINT64(&MF_MT_FRAME_RATE, frame_rate)?;
        media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
    }
    Ok(media_type)
}

fn audio_output_type() -> windows::core::Result<IMFMediaType> {
    let media_type = new_media_type()?;
    unsafe {
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        media_type.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        media_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)?;
        media_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        media_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        media_type.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
    }
    Ok(media_type)
}

fn audio_input_type() -> windows::core::Result<IMFMediaType> {
    let media_type = new_media_type()?;
    unsafe {
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        media_type.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        media_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)?;
        media_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        media_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        media_type.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        media_type.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 192_000)?;
    }
    Ok(media_type)
}

fn write_buffer(
    writer: &IMFSinkWriter,
    stream: u32,
    bytes: &[u8],
    timestamp_hns: i64,
    duration_hns: i64,
) -> Result<(), String> {
    if bytes.is_empty() {
        return Ok(());
    }
    let length = u32::try_from(bytes.len()).map_err(|_| "media sample is too large".to_string())?;
    let sample = unsafe { MFCreateSample() }.map_err(|error| format!("MFCreateSample: {error}"))?;
    let buffer = unsafe { MFCreateMemoryBuffer(length) }
        .map_err(|error| format!("MFCreateMemoryBuffer: {error}"))?;
    let mut pointer: *mut u8 = std::ptr::null_mut();
    unsafe { buffer.Lock(&mut pointer, None, None) }
        .map_err(|error| format!("sample buffer lock: {error}"))?;
    if !pointer.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len()) };
    }
    unsafe {
        buffer
            .Unlock()
            .map_err(|error| format!("sample buffer unlock: {error}"))?;
        buffer
            .SetCurrentLength(length)
            .map_err(|error| format!("sample buffer length: {error}"))?;
        sample
            .AddBuffer(&buffer)
            .map_err(|error| format!("sample add buffer: {error}"))?;
        sample
            .SetSampleTime(timestamp_hns)
            .map_err(|error| format!("sample timestamp: {error}"))?;
        sample
            .SetSampleDuration(duration_hns)
            .map_err(|error| format!("sample duration: {error}"))?;
        writer
            .WriteSample(stream, &sample)
            .map_err(|error| format!("WriteSample: {error}"))?;
    }
    Ok(())
}

pub struct DecodeReport {
    pub video_frames: u32,
    pub audio_samples: u32,
    pub top_left_bgr: [u8; 3],
    pub bottom_left_bgr: [u8; 3],
}

pub fn verify_mp4_decode(
    path: &Path,
    expect_audio: bool,
    check_test_pattern: bool,
) -> Result<DecodeReport, String> {
    let _com = ComGuard::init_mta()?;
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }
        .map_err(|error| format!("MFStartup failed: {error}"))?;
    let result = verify_mp4_inner(path, expect_audio, check_test_pattern);
    let _ = unsafe { MFShutdown() };
    result
}

fn verify_mp4_inner(
    path: &Path,
    expect_audio: bool,
    check_test_pattern: bool,
) -> Result<DecodeReport, String> {
    let mut attributes: Option<IMFAttributes> = None;
    unsafe { MFCreateAttributes(&mut attributes, 2) }
        .map_err(|error| format!("MFCreateAttributes: {error}"))?;
    let attributes = attributes.ok_or_else(|| "reader attributes were not created".to_string())?;
    unsafe { attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1) }
        .map_err(|error| format!("enable video processing: {error}"))?;

    let wide_path = to_wide_null(&path.to_string_lossy());
    let reader = unsafe { MFCreateSourceReaderFromURL(PCWSTR(wide_path.as_ptr()), &attributes) }
        .map_err(|error| format!("MFCreateSourceReaderFromURL: {error}"))?;

    let video_type = new_media_type().map_err(|error| format!("video media type: {error}"))?;
    unsafe {
        video_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|error| format!("video media type: {error}"))?;
        video_type
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            .map_err(|error| format!("video media type: {error}"))?;
        reader
            .SetCurrentMediaType(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                None,
                &video_type,
            )
            .map_err(|error| format!("set RGB32 output: {error}"))?;
    }

    let current_type =
        unsafe { reader.GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32) }
            .map_err(|error| format!("read video media type: {error}"))?;
    let frame_size = unsafe { current_type.GetUINT64(&MF_MT_FRAME_SIZE) }
        .map_err(|error| format!("read frame size: {error}"))?;
    let width = (frame_size >> 32) as usize;
    let height = (frame_size & 0xFFFF_FFFF) as usize;
    if width == 0 || height == 0 {
        return Err("decoded video has zero dimensions".into());
    }
    let mut stride = unsafe { current_type.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
        .map(|value| value as i32)
        .unwrap_or((width * 4) as i32);
    if stride == 0 || stride.unsigned_abs() < (width * 4) as u32 {
        stride = (width * 4) as i32;
    }

    let video_stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let mut video_frames = 0u32;
    let mut top_left_bgr = [0u8; 3];
    let mut bottom_left_bgr = [0u8; 3];
    let mut have_pixels = false;
    let mut have_clear = false;
    let mut attempts = 0u32;

    while (video_frames < 3 || (check_test_pattern && !have_clear)) && attempts < 300 {
        attempts += 1;
        let mut actual_stream = 0u32;
        let mut flags = 0u32;
        let mut timestamp = 0i64;
        let mut sample: Option<IMFSample> = None;
        unsafe {
            reader.ReadSample(
                video_stream,
                0,
                Some(&mut actual_stream),
                Some(&mut flags),
                Some(&mut timestamp),
                Some(&mut sample),
            )
        }
        .map_err(|error| format!("read video frame: {error}"))?;
        if (flags & MF_SOURCE_READERF_ERROR.0 as u32) != 0 {
            return Err("source reader reported a video error".into());
        }
        if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            break;
        }
        let Some(sample) = sample else {
            continue;
        };
        let buffer = unsafe { sample.ConvertToContiguousBuffer() }
            .map_err(|error| format!("video sample buffer: {error}"))?;
        let mut pointer: *mut u8 = std::ptr::null_mut();
        let mut length = 0u32;
        unsafe { buffer.Lock(&mut pointer, None, Some(&mut length)) }
            .map_err(|error| format!("video buffer lock: {error}"))?;
        if !pointer.is_null() && length > 0 {
            let bytes = unsafe { std::slice::from_raw_parts(pointer, length as usize) };
            let top_y = 4.min(height - 1);
            let bottom_y = height.saturating_sub(5);
            let left_x = 4.min(width - 1);
            let middle_x = width / 2;
            for x in [left_x, middle_x] {
                if let (Some(top), Some(bottom)) = (
                    pixel_bgr(bytes, width, height, stride, x, top_y),
                    pixel_bgr(bytes, width, height, stride, x, bottom_y),
                ) {
                    let clear = !is_white(top) && !is_white(bottom);
                    if !have_pixels {
                        top_left_bgr = top;
                        bottom_left_bgr = bottom;
                        have_pixels = true;
                    }
                    if clear || !check_test_pattern {
                        top_left_bgr = top;
                        bottom_left_bgr = bottom;
                        have_clear = true;
                        break;
                    }
                }
            }
        }
        unsafe { buffer.Unlock() }.map_err(|error| format!("video buffer unlock: {error}"))?;
        video_frames += 1;
    }

    if video_frames == 0 {
        return Err("no video frames could be decoded".into());
    }
    if have_pixels && check_test_pattern {
        let top_blue = i32::from(top_left_bgr[0]) > i32::from(top_left_bgr[2]) + 50;
        let bottom_orange = i32::from(bottom_left_bgr[2]) > i32::from(bottom_left_bgr[0]) + 50;
        if !top_blue {
            return Err(format!(
                "top pixel is not predominantly blue: {top_left_bgr:?}"
            ));
        }
        if !bottom_orange {
            return Err(format!(
                "bottom pixel is not predominantly orange: {bottom_left_bgr:?}"
            ));
        }
    }

    let mut audio_samples = 0u32;
    if expect_audio {
        let audio_type = new_media_type().map_err(|error| format!("audio media type: {error}"))?;
        unsafe {
            audio_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(|error| format!("audio media type: {error}"))?;
            audio_type
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                .map_err(|error| format!("audio media type: {error}"))?;
            reader
                .SetCurrentMediaType(
                    MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32,
                    None,
                    &audio_type,
                )
                .map_err(|error| format!("set PCM output: {error}"))?;
        }

        let audio_stream = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        let mut audio_attempts = 0u32;
        while audio_samples == 0 && audio_attempts < 300 {
            audio_attempts += 1;
            let mut actual_stream = 0u32;
            let mut flags = 0u32;
            let mut timestamp = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe {
                reader.ReadSample(
                    audio_stream,
                    0,
                    Some(&mut actual_stream),
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )
            }
            .map_err(|error| format!("read audio sample: {error}"))?;
            if (flags & MF_SOURCE_READERF_ERROR.0 as u32) != 0 {
                return Err("source reader reported an audio error".into());
            }
            if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                break;
            }
            let Some(sample) = sample else {
                continue;
            };
            let buffer = unsafe { sample.ConvertToContiguousBuffer() }
                .map_err(|error| format!("audio sample buffer: {error}"))?;
            let mut pointer: *mut u8 = std::ptr::null_mut();
            let mut length = 0u32;
            unsafe { buffer.Lock(&mut pointer, None, Some(&mut length)) }
                .map_err(|error| format!("audio buffer lock: {error}"))?;
            audio_samples = audio_samples.saturating_add(length / 2);
            unsafe { buffer.Unlock() }.map_err(|error| format!("audio buffer unlock: {error}"))?;
        }
        if audio_samples == 0 {
            return Err("no audio samples could be decoded".into());
        }
    }

    Ok(DecodeReport {
        video_frames,
        audio_samples,
        top_left_bgr,
        bottom_left_bgr,
    })
}

fn pixel_bgr(
    bytes: &[u8],
    width: usize,
    height: usize,
    stride: i32,
    x: usize,
    y: usize,
) -> Option<[u8; 3]> {
    if x >= width || y >= height {
        return None;
    }
    let row = if stride > 0 {
        y.checked_mul(stride as usize)?
    } else {
        (height - 1 - y).checked_mul(stride.unsigned_abs() as usize)?
    };
    let offset = row.checked_add(x.checked_mul(4)?)?;
    (offset + 3 <= bytes.len()).then(|| [bytes[offset], bytes[offset + 1], bytes[offset + 2]])
}

fn is_white(pixel: [u8; 3]) -> bool {
    pixel.iter().all(|&channel| channel >= 230)
}
