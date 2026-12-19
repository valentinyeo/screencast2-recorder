#![deny(unsafe_code)]
#![allow(dead_code)]

mod cli;
mod domain;
mod mixer;
mod mp4_check;
mod pipeline;

use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use cli::{CliAction, HeadlessArgs, parse_args};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let action = parse_args(std::env::args().skip(1))?;
    match action {
        CliAction::Help => {
            print_help();
            Ok(())
        }
        CliAction::Version => {
            let version = env!("CARGO_PKG_VERSION");
            println!("video-recorder {version}");
            Ok(())
        }
        CliAction::Gui => {
            println!("Video Recorder: the Windows GUI backend is not wired in this core build.");
            Ok(())
        }
        CliAction::ListDisplays => {
            println!("Display enumeration is available on Windows builds.");
            Ok(())
        }
        CliAction::Headless(args) => {
            let output_path = args.out.clone().unwrap_or_else(|| {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|duration| duration.as_secs())
                    .unwrap_or(0);
                domain::default_output_path(now)
            });
            let output = output_path.display();
            println!("Headless capture is not wired to a platform backend yet (output: {output}).");
            print_headless_summary(&args);
            Ok(())
        }
    }
}

fn print_headless_summary(args: &HeadlessArgs) {
    let display = args.display_index;
    let fps = args.fps;
    let duration = args.duration_secs;
    let audio = args.audio_config();
    let test_pattern = args.test_pattern;
    let verify = args.verify;
    println!(
        "display={display} fps={fps} duration={duration}s audio={audio:?} test-pattern={test_pattern} verify={verify}"
    );
}

fn print_help() {
    let version = env!("CARGO_PKG_VERSION");
    println!(
        "video-recorder {version}\n\
         \n\
         Usage:\n\
           video-recorder                     launch the Windows GUI\n\
           video-recorder --headless [options] run a timed capture\n\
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
           --log-file <path>     write diagnostics to a file\n\
           --list-displays       list available displays and exit\n\
           --help, -h            show this help\n\
           --version, -V         show the version"
    );
}
