use std::path::PathBuf;

use crate::domain::AudioConfig;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Gui,
    Help,
    Version,
    ListDisplays,
    Headless(HeadlessArgs),
    VerifyPng {
        out: PathBuf,
        log_file: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessArgs {
    pub duration_secs: u64,
    pub out: Option<PathBuf>,
    pub display_index: usize,
    pub fps: u32,
    pub system_audio: bool,
    pub mic: bool,
    pub test_pattern: bool,
    pub verify: bool,
    pub log_file: Option<PathBuf>,
}

impl Default for HeadlessArgs {
    fn default() -> Self {
        Self {
            duration_secs: 5,
            out: None,
            display_index: 0,
            fps: 30,
            system_audio: false,
            mic: false,
            test_pattern: false,
            verify: false,
            log_file: None,
        }
    }
}

impl HeadlessArgs {
    pub fn audio_config(&self) -> AudioConfig {
        AudioConfig::from_flags(self.system_audio, self.mic)
    }
}

pub fn parse_args<I, S>(args: I) -> Result<CliAction, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args
        .into_iter()
        .map(|arg| arg.as_ref().to_string())
        .collect();

    for arg in &args {
        match arg.as_str() {
            "--help" | "-h" => return Ok(CliAction::Help),
            "--version" | "-V" => return Ok(CliAction::Version),
            _ => {}
        }
    }

    let mut headless = false;
    let mut headless_option_seen = false;
    let mut parsed = HeadlessArgs::default();
    let mut verify_png: Option<PathBuf> = None;
    let mut index = 0usize;

    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--headless" => {
                headless = true;
                index += 1;
            }
            "--list-displays" => return Ok(CliAction::ListDisplays),
            "--duration" => {
                let value = take_value(&args, &mut index, "--duration")?;
                let secs = value
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --duration value: {value}"))?;
                if secs == 0 {
                    return Err("--duration must be greater than zero".into());
                }
                parsed.duration_secs = secs;
                headless_option_seen = true;
                index += 1;
            }
            "--out" => {
                let value = take_value(&args, &mut index, "--out")?;
                if value.is_empty() {
                    return Err("--out must not be empty".into());
                }
                parsed.out = Some(PathBuf::from(value));
                headless_option_seen = true;
                index += 1;
            }
            "--display" => {
                let value = take_value(&args, &mut index, "--display")?;
                parsed.display_index = value
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --display value: {value}"))?;
                headless_option_seen = true;
                index += 1;
            }
            "--fps" => {
                let value = take_value(&args, &mut index, "--fps")?;
                let fps = value
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --fps value: {value}"))?;
                if !(1..=120).contains(&fps) {
                    return Err("--fps must be between 1 and 120".into());
                }
                parsed.fps = fps;
                headless_option_seen = true;
                index += 1;
            }
            "--system-audio" => {
                parsed.system_audio = true;
                headless_option_seen = true;
                index += 1;
            }
            "--no-system-audio" => {
                parsed.system_audio = false;
                headless_option_seen = true;
                index += 1;
            }
            "--mic" => {
                parsed.mic = true;
                headless_option_seen = true;
                index += 1;
            }
            "--no-mic" => {
                parsed.mic = false;
                headless_option_seen = true;
                index += 1;
            }
            "--test-pattern" => {
                parsed.test_pattern = true;
                headless_option_seen = true;
                index += 1;
            }
            "--verify" => {
                parsed.verify = true;
                headless_option_seen = true;
                index += 1;
            }
            "--log-file" => {
                let value = take_value(&args, &mut index, "--log-file")?;
                if value.is_empty() {
                    return Err("--log-file must not be empty".into());
                }
                parsed.log_file = Some(PathBuf::from(value));
                headless_option_seen = true;
                index += 1;
            }
            "--verify-png" => {
                let value = take_value(&args, &mut index, "--verify-png")?;
                if value.is_empty() {
                    return Err("--verify-png must not be empty".into());
                }
                verify_png = Some(PathBuf::from(value));
                index += 1;
            }
            unknown => return Err(format!("unknown argument: {unknown}")),
        }
    }

    if let Some(out) = verify_png {
        if headless {
            return Err("--verify-png cannot be combined with --headless".into());
        }
        return Ok(CliAction::VerifyPng {
            out,
            log_file: parsed.log_file,
        });
    }

    if headless {
        Ok(CliAction::Headless(parsed))
    } else if headless_option_seen {
        Err("headless options require --headless".into())
    } else {
        Ok(CliAction::Gui)
    }
}

fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_arguments_launches_gui() {
        assert_eq!(parse_args(Vec::<String>::new()).unwrap(), CliAction::Gui);
    }

    #[test]
    fn help_version_and_list_displays() {
        assert_eq!(parse_args(["--help"]).unwrap(), CliAction::Help);
        assert_eq!(parse_args(["-h"]).unwrap(), CliAction::Help);
        assert_eq!(parse_args(["--version"]).unwrap(), CliAction::Version);
        assert_eq!(parse_args(["-V"]).unwrap(), CliAction::Version);
        assert_eq!(
            parse_args(["--list-displays"]).unwrap(),
            CliAction::ListDisplays
        );
        assert_eq!(
            parse_args(["--headless", "--help"]).unwrap(),
            CliAction::Help
        );
    }

    #[test]
    fn headless_defaults() {
        let action = parse_args(["--headless"]).unwrap();
        let CliAction::Headless(args) = action else {
            panic!("expected headless action");
        };
        assert_eq!(args.duration_secs, 5);
        assert_eq!(args.display_index, 0);
        assert_eq!(args.fps, 30);
        assert!(!args.system_audio);
        assert!(!args.mic);
        assert!(!args.test_pattern);
        assert!(!args.verify);
        assert!(args.out.is_none());
        assert!(args.log_file.is_none());
    }

    #[test]
    fn parses_all_headless_options() {
        let action = parse_args([
            "--headless",
            "--duration",
            "12",
            "--out",
            "C:\\temp\\demo.mp4",
            "--display",
            "2",
            "--fps",
            "60",
            "--system-audio",
            "--mic",
            "--test-pattern",
            "--verify",
            "--log-file",
            "C:\\temp\\run.log",
        ])
        .unwrap();
        let CliAction::Headless(args) = action else {
            panic!("expected headless action");
        };
        assert_eq!(args.duration_secs, 12);
        assert_eq!(args.out, Some(PathBuf::from("C:\\temp\\demo.mp4")));
        assert_eq!(args.display_index, 2);
        assert_eq!(args.fps, 60);
        assert_eq!(args.audio_config(), AudioConfig::MicAndSystem);
        assert!(args.test_pattern);
        assert!(args.verify);
        assert_eq!(args.log_file, Some(PathBuf::from("C:\\temp\\run.log")));
    }

    #[test]
    fn later_audio_toggle_wins() {
        let action = parse_args([
            "--headless",
            "--system-audio",
            "--no-system-audio",
            "--mic",
            "--no-mic",
        ])
        .unwrap();
        let CliAction::Headless(args) = action else {
            panic!("expected headless action");
        };
        assert_eq!(args.audio_config(), AudioConfig::Silent);
    }

    #[test]
    fn rejects_invalid_arguments() {
        assert!(parse_args(["--bogus"]).is_err());
        assert!(parse_args(["--headless", "--duration"]).is_err());
        assert!(parse_args(["--headless", "--duration", "abc"]).is_err());
        assert!(parse_args(["--headless", "--duration", "0"]).is_err());
        assert!(parse_args(["--headless", "--fps", "0"]).is_err());
        assert!(parse_args(["--headless", "--fps", "500"]).is_err());
        assert!(parse_args(["--headless", "--display", "-1"]).is_err());
        assert!(parse_args(["--fps", "60"]).is_err());
        assert!(parse_args(["--headless", "--out", ""]).is_err());
        assert!(parse_args(["--verify-png"]).is_err());
        assert!(parse_args(["--verify-png", ""]).is_err());
        assert!(parse_args(["--headless", "--verify-png", "out.png"]).is_err());
    }

    #[test]
    fn parses_verify_png_action_with_optional_log_file() {
        assert_eq!(
            parse_args(["--verify-png", "C:\\temp\\verify.png"]).unwrap(),
            CliAction::VerifyPng {
                out: PathBuf::from("C:\\temp\\verify.png"),
                log_file: None,
            }
        );

        assert_eq!(
            parse_args([
                "--verify-png",
                "verify.png",
                "--log-file",
                "verify.log",
            ])
            .unwrap(),
            CliAction::VerifyPng {
                out: PathBuf::from("verify.png"),
                log_file: Some(PathBuf::from("verify.log")),
            }
        );
    }
}
