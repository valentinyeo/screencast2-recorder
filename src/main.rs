#![cfg_attr(windows, windows_subsystem = "windows")]
#![deny(unsafe_code)]
#![allow(dead_code)]

mod cli;
mod config;
mod domain;
mod mixer;
mod mp4_check;
mod pipeline;
mod upload_proto;
#[cfg(windows)]
mod win;

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use cli::{CliAction, HeadlessArgs, parse_args};

fn main() -> ExitCode {
    #[cfg(windows)]
    if std::env::args_os().len() > 1 {
        win::attach_parent_console();
    }

    let mut logger = Logger::default();
    match run(&mut logger) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            logger.error(&format!("error: {message}"));
            ExitCode::FAILURE
        }
    }
}

#[derive(Default)]
struct Logger {
    file: Option<File>,
}

impl Logger {
    fn attach(&mut self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else {
            return Ok(());
        };
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create log folder: {error}"))?;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|error| format!("open log file {}: {error}", path.display()))?;
        self.file = Some(file);
        Ok(())
    }

    fn info(&mut self, message: &str) {
        println!("{message}");
        self.write(message);
    }

    fn error(&mut self, message: &str) {
        eprintln!("{message}");
        self.write(message);
    }

    fn write(&mut self, message: &str) {
        if let Some(file) = self.file.as_mut() {
            let _ = writeln!(file, "{message}");
            let _ = file.flush();
        }
    }
}

fn run(logger: &mut Logger) -> Result<(), String> {
    let action = parse_args(std::env::args().skip(1))?;
    match action {
        CliAction::Help => {
            print_help();
            Ok(())
        }
        CliAction::Version => {
            let version = env!("CARGO_PKG_VERSION");
            println!("screencast2-recorder {version}");
            Ok(())
        }
        CliAction::Gui => launch_gui(logger),
        CliAction::ListDisplays => list_displays(logger),
        CliAction::Headless(args) => {
            logger.attach(args.log_file.as_deref())?;
            run_headless(&args, logger)
        }
        CliAction::VerifyPng { out, log_file } => {
            logger.attach(log_file.as_deref())?;
            run_verify_png(&out, logger)
        }
    }
}

#[cfg(windows)]
fn launch_gui(_logger: &mut Logger) -> Result<(), String> {
    win::ui::run_gui()
}

#[cfg(not(windows))]
fn launch_gui(logger: &mut Logger) -> Result<(), String> {
    logger.info("Screencast2 Recorder: the Windows GUI is not available in this build.");
    Ok(())
}

#[cfg(windows)]
fn list_displays(logger: &mut Logger) -> Result<(), String> {
    let displays = win::display::enumerate_displays();
    if displays.is_empty() {
        logger.info("No displays found.");
    }
    for display in displays {
        let primary = if display.primary { " (primary)" } else { "" };
        logger.info(&format!(
            "display {}: {} {}x{} at ({},{}){}",
            display.index,
            display.name,
            display.width,
            display.height,
            display.left,
            display.top,
            primary
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn list_displays(logger: &mut Logger) -> Result<(), String> {
    logger.info("Display enumeration is available on Windows builds.");
    Ok(())
}

fn resolve_output_path(args: &HeadlessArgs) -> PathBuf {
    args.out.clone().unwrap_or_else(|| {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        domain::default_output_path(now)
    })
}

#[cfg(windows)]
fn run_headless(args: &HeadlessArgs, logger: &mut Logger) -> Result<(), String> {
    use std::time::Duration;

    use crate::domain::CaptureConfig;
    use crate::pipeline::{
        AudioSource, FrameSource, MediaSink, SyntheticAudioSource, SyntheticFrameSource,
    };
    use crate::win::audio::WasapiAudioSource;
    use crate::win::capture::DesktopCapturer;
    use crate::win::encoder::MfEncoder;

    let output_path = resolve_output_path(args);
    let audio = args.audio_config();
    logger.info(&format!(
        "recording output={} duration={}s display={} fps={} audio={:?} test_pattern={}",
        output_path.display(),
        args.duration_secs,
        args.display_index,
        args.fps,
        audio,
        args.test_pattern
    ));

    let frame_source: Box<dyn FrameSource> = if args.test_pattern {
        Box::new(SyntheticFrameSource::new())
    } else {
        let displays = win::display::enumerate_displays();
        let display = displays
            .iter()
            .find(|display| display.index == args.display_index)
            .ok_or_else(|| format!("display {} not found", args.display_index))?;
        Box::new(DesktopCapturer::open(display)?)
    };
    let dimensions = frame_source.dimensions();

    let audio_source: Option<Box<dyn AudioSource>> = if audio.has_any() {
        if args.test_pattern {
            Some(Box::new(SyntheticAudioSource::new()) as Box<dyn AudioSource>)
        } else {
            Some(Box::new(WasapiAudioSource::open(audio)?) as Box<dyn AudioSource>)
        }
    } else {
        None
    };

    let config = CaptureConfig {
        display_index: args.display_index,
        fps: args.fps,
        video_bitrate: domain::recommended_bitrate(dimensions, args.fps),
        audio,
        output_path: output_path.clone(),
    };
    let sink: Box<dyn MediaSink> = Box::new(MfEncoder::new());
    let handle = pipeline::start_recording(config, frame_source, audio_source, sink)?;
    std::thread::sleep(Duration::from_secs(args.duration_secs));
    let stats = handle.stop()?;

    let file_bytes = std::fs::metadata(&output_path)
        .map(|meta| meta.len())
        .unwrap_or(0);
    logger.info(&format!(
        "backend={} hardware_encoder={} video_frames={} audio_packets={} file_bytes={}",
        stats.capture_backend,
        stats.hardware_encoder,
        stats.video_frames,
        stats.audio_packets,
        file_bytes
    ));

    if args.verify {
        let bytes = std::fs::read(&output_path)
            .map_err(|error| format!("read output for verification: {error}"))?;
        let summary = mp4_check::inspect_mp4(&bytes)?;
        let audio_matches = summary.has_aac == audio.has_any();
        if !(summary.has_ftyp
            && summary.has_moov
            && summary.has_mdat
            && summary.has_h264
            && audio_matches)
        {
            return Err(format!(
                "MP4 verification failed: ftyp={} moov={} mdat={} h264={} aac={} expected_audio={}",
                summary.has_ftyp,
                summary.has_moov,
                summary.has_mdat,
                summary.has_h264,
                summary.has_aac,
                audio.has_any()
            ));
        }
        let report =
            win::encoder::verify_mp4_decode(&output_path, audio.has_any(), args.test_pattern)?;
        logger.info(&format!(
            "VERIFY_OK video_frames={} audio_samples={} top_left_bgr={:?} bottom_left_bgr={:?}",
            report.video_frames, report.audio_samples, report.top_left_bgr, report.bottom_left_bgr
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn run_headless(args: &HeadlessArgs, logger: &mut Logger) -> Result<(), String> {
    let output_path = resolve_output_path(args);
    logger.info(&format!(
        "Headless capture is only available on Windows builds (output: {}).",
        output_path.display()
    ));
    print_headless_summary(args, logger);
    Ok(())
}

#[cfg(windows)]
fn run_verify_png(out: &Path, logger: &mut Logger) -> Result<(), String> {
    use crate::win::screenshot::save_png_wic;

    let image = verify_test_pattern(320, 180);
    save_png_wic(&image, out)?;
    let bytes = std::fs::read(out)
        .map_err(|error| format!("read verified PNG {}: {error}", out.display()))?;
    if bytes.len() <= 256 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(format!(
            "PNG verification failed for {}: bytes={} header_ok={}",
            out.display(),
            bytes.len(),
            bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        ));
    }
    logger.info(&format!("VERIFY_PNG_OK bytes={}", bytes.len()));
    Ok(())
}

#[cfg(not(windows))]
fn run_verify_png(out: &Path, logger: &mut Logger) -> Result<(), String> {
    logger.info(&format!(
        "PNG verification is only available on Windows builds (output: {}).",
        out.display()
    ));
    Ok(())
}

#[cfg(windows)]
fn verify_test_pattern(width: u32, height: u32) -> crate::win::screenshot::CapturedImage {
    let mut bgra = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height {
        for x in 0..width {
            let blue = ((x * 255) / width.max(1)) as u8;
            let green = ((y * 255) / height.max(1)) as u8;
            let red = if ((x / 32) + (y / 32)) % 2 == 0 {
                220
            } else {
                40
            };
            bgra.extend_from_slice(&[blue, green, red, 255]);
        }
    }
    crate::win::screenshot::CapturedImage {
        width,
        height,
        bgra,
    }
}

#[cfg(not(windows))]
fn print_headless_summary(args: &HeadlessArgs, logger: &mut Logger) {
    let display = args.display_index;
    let fps = args.fps;
    let duration = args.duration_secs;
    let audio = args.audio_config();
    let test_pattern = args.test_pattern;
    let verify = args.verify;
    logger.info(&format!(
        "display={display} fps={fps} duration={duration}s audio={audio:?} test-pattern={test_pattern} verify={verify}"
    ));
}

fn print_help() {
    let version = env!("CARGO_PKG_VERSION");
    println!(
        "screencast2-recorder {version}\n\
         \n\
         Usage:\n\
           screencast2-recorder                     launch the Windows GUI\n\
           screencast2-recorder --headless [options] run a timed capture\n\
         \n\
         Options:\n\
           --headless            run without a window\n\
           --duration <secs>     recording length in seconds (default 5)\n\
           --out <path>          output .mp4 path\n\
           --display <index>     display to capture (default 0)\n\
           --fps <n>             capture frame rate (default 30)\n\
           --system-audio        include computer audio\n\
           --no-system-audio     exclude computer audio\n\
           --mic                 include microphone audio\n\
           --no-mic              exclude microphone audio\n\
           --test-pattern        use the built-in synthetic frame and tone source\n\
           --verify              inspect the finished MP4 after recording\n\
           --verify-png <path>   write a test PNG and verify it\n\
           --log-file <path>     write diagnostics to a file\n\
           --list-displays       list available displays and exit\n\
           --help, -h            show this help\n\
           --version, -V         show the version"
    );
}
