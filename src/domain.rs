use std::path::{Path, PathBuf};
use std::time::Duration;

const HNS_PER_MILLI: i64 = 10_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hns(pub i64);

impl Hns {
    pub fn from_millis(millis: u64) -> Self {
        let hns = (millis as u128).saturating_mul(HNS_PER_MILLI as u128);
        Self(hns.min(i64::MAX as u128) as i64)
    }

    pub fn from_duration(duration: Duration) -> Self {
        let hns = duration.as_nanos() / 100;
        Self(hns.min(i64::MAX as u128) as i64)
    }

    pub fn as_millis(self) -> u64 {
        (self.0.max(0) / HNS_PER_MILLI) as u64
    }

    pub fn saturating_sub(self, other: Self) -> Self {
        Self(self.0.saturating_sub(other.0).max(0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dimensions {
    pub width: u32,
    pub height: u32,
}

impl Dimensions {
    pub fn even_from(width: u32, height: u32) -> Option<Self> {
        let width = width & !1;
        let height = height & !1;
        (width >= 2 && height >= 2).then_some(Self { width, height })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioConfig {
    Silent,
    MicOnly,
    SystemOnly,
    MicAndSystem,
}

impl AudioConfig {
    pub fn from_flags(system: bool, mic: bool) -> Self {
        match (system, mic) {
            (false, false) => Self::Silent,
            (false, true) => Self::MicOnly,
            (true, false) => Self::SystemOnly,
            (true, true) => Self::MicAndSystem,
        }
    }

    pub fn has_system(self) -> bool {
        matches!(self, Self::SystemOnly | Self::MicAndSystem)
    }

    pub fn has_mic(self) -> bool {
        matches!(self, Self::MicOnly | Self::MicAndSystem)
    }

    pub fn has_any(self) -> bool {
        self != Self::Silent
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureConfig {
    pub display_index: usize,
    pub fps: u32,
    pub video_bitrate: u32,
    pub audio: AudioConfig,
    pub output_path: PathBuf,
}

pub fn recommended_bitrate(dims: Dimensions, fps: u32) -> u32 {
    let pixels = u64::from(dims.width) * u64::from(dims.height);
    let fps = u64::from(fps.clamp(1, 120));
    let bits = pixels.saturating_mul(fps).saturating_mul(6) / 100;
    bits.clamp(500_000, 50_000_000) as u32
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecorderState {
    Idle,
    Recording {
        output_path: PathBuf,
        started_ms: u64,
    },
    Stopping {
        output_path: PathBuf,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecorderEvent {
    Start { output_path: PathBuf, now_ms: u64 },
    Stop,
    Discard,
    CaptureError(String),
    EncoderFinalized,
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryMode {
    UploadToScreencast2,
    LocalOnly,
}

impl DeliveryMode {
    pub fn may_upload(self) -> bool {
        matches!(self, Self::UploadToScreencast2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordTarget {
    FullScreen,
    ActiveWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenshotKind {
    FullScreen,
    WorkArea,
    ActiveWindow,
    Region,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    Screenshot {
        kind: ScreenshotKind,
        delivery: DeliveryMode,
    },
    Record {
        target: RecordTarget,
        delivery: DeliveryMode,
    },
}

impl HotkeyAction {
    pub fn delivery(self) -> DeliveryMode {
        match self {
            Self::Screenshot { delivery, .. } | Self::Record { delivery, .. } => delivery,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeySpec {
    pub id: i32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub vk: u32,
    pub label: &'static str,
    pub action: HotkeyAction,
}

impl HotkeySpec {
    pub fn delivery(&self) -> DeliveryMode {
        self.action.delivery()
    }
}

const VK_A: u32 = b'A' as u32;
const VK_D: u32 = b'D' as u32;
const VK_R: u32 = b'R' as u32;
const VK_S: u32 = b'S' as u32;
const VK_T: u32 = b'T' as u32;
const VK_W: u32 = b'W' as u32;
const VK_Y: u32 = b'Y' as u32;

pub const HOTKEY_SPECS: &[HotkeySpec] = &[
    HotkeySpec {
        id: 1,
        ctrl: true,
        shift: false,
        alt: true,
        vk: VK_S,
        label: "Ctrl+Alt+S",
        action: HotkeyAction::Screenshot {
            kind: ScreenshotKind::FullScreen,
            delivery: DeliveryMode::UploadToScreencast2,
        },
    },
    HotkeySpec {
        id: 2,
        ctrl: true,
        shift: false,
        alt: true,
        vk: VK_D,
        label: "Ctrl+Alt+D",
        action: HotkeyAction::Screenshot {
            kind: ScreenshotKind::WorkArea,
            delivery: DeliveryMode::UploadToScreencast2,
        },
    },
    HotkeySpec {
        id: 3,
        ctrl: true,
        shift: false,
        alt: true,
        vk: VK_A,
        label: "Ctrl+Alt+A",
        action: HotkeyAction::Screenshot {
            kind: ScreenshotKind::Region,
            delivery: DeliveryMode::UploadToScreencast2,
        },
    },
    HotkeySpec {
        id: 4,
        ctrl: true,
        shift: false,
        alt: true,
        vk: VK_W,
        label: "Ctrl+Alt+W",
        action: HotkeyAction::Screenshot {
            kind: ScreenshotKind::ActiveWindow,
            delivery: DeliveryMode::UploadToScreencast2,
        },
    },
    HotkeySpec {
        id: 5,
        ctrl: true,
        shift: false,
        alt: true,
        vk: VK_R,
        label: "Ctrl+Alt+R",
        action: HotkeyAction::Record {
            target: RecordTarget::FullScreen,
            delivery: DeliveryMode::UploadToScreencast2,
        },
    },
    HotkeySpec {
        id: 6,
        ctrl: true,
        shift: false,
        alt: true,
        vk: VK_T,
        label: "Ctrl+Alt+T",
        action: HotkeyAction::Record {
            target: RecordTarget::ActiveWindow,
            delivery: DeliveryMode::UploadToScreencast2,
        },
    },
    HotkeySpec {
        id: 7,
        ctrl: true,
        shift: true,
        alt: true,
        vk: VK_S,
        label: "Ctrl+Shift+Alt+S",
        action: HotkeyAction::Screenshot {
            kind: ScreenshotKind::FullScreen,
            delivery: DeliveryMode::LocalOnly,
        },
    },
    HotkeySpec {
        id: 8,
        ctrl: true,
        shift: true,
        alt: true,
        vk: VK_D,
        label: "Ctrl+Shift+Alt+D",
        action: HotkeyAction::Screenshot {
            kind: ScreenshotKind::WorkArea,
            delivery: DeliveryMode::LocalOnly,
        },
    },
    HotkeySpec {
        id: 9,
        ctrl: true,
        shift: true,
        alt: true,
        vk: VK_A,
        label: "Ctrl+Shift+Alt+A",
        action: HotkeyAction::Screenshot {
            kind: ScreenshotKind::Region,
            delivery: DeliveryMode::LocalOnly,
        },
    },
    HotkeySpec {
        id: 10,
        ctrl: true,
        shift: true,
        alt: true,
        vk: VK_W,
        label: "Ctrl+Shift+Alt+W",
        action: HotkeyAction::Screenshot {
            kind: ScreenshotKind::ActiveWindow,
            delivery: DeliveryMode::LocalOnly,
        },
    },
    HotkeySpec {
        id: 11,
        ctrl: true,
        shift: true,
        alt: true,
        vk: VK_R,
        label: "Ctrl+Shift+Alt+R",
        action: HotkeyAction::Record {
            target: RecordTarget::FullScreen,
            delivery: DeliveryMode::LocalOnly,
        },
    },
    HotkeySpec {
        id: 12,
        ctrl: true,
        shift: true,
        alt: true,
        vk: VK_Y,
        label: "Ctrl+Shift+Alt+Y",
        action: HotkeyAction::Record {
            target: RecordTarget::ActiveWindow,
            delivery: DeliveryMode::LocalOnly,
        },
    },
];

pub fn unregistered_hotkeys(registered_ids: &[i32]) -> Vec<&'static HotkeySpec> {
    HOTKEY_SPECS
        .iter()
        .filter(|spec| !registered_ids.contains(&spec.id))
        .collect()
}

impl RecorderState {
    pub fn transition(self, event: RecorderEvent) -> Result<Self, &'static str> {
        use RecorderEvent as E;
        use RecorderState as S;

        match (self, event) {
            (
                S::Idle,
                E::Start {
                    output_path,
                    now_ms,
                },
            ) => Ok(S::Recording {
                output_path,
                started_ms: now_ms,
            }),
            (S::Idle, E::Reset) => Ok(S::Idle),
            (S::Idle, E::Stop) => Err("not recording"),
            (S::Idle, E::Discard) => Err("not recording"),
            (S::Idle, E::CaptureError(_)) => Err("no active capture"),
            (S::Idle, E::EncoderFinalized) => Err("encoder is not stopping"),

            (S::Recording { output_path, .. }, E::Stop) => Ok(S::Stopping { output_path }),
            (S::Recording { .. }, E::Discard) => Ok(S::Idle),
            (S::Recording { .. }, E::CaptureError(message)) => Ok(S::Failed { message }),
            (S::Recording { .. }, E::Start { .. }) => Err("already recording"),
            (S::Recording { .. }, E::EncoderFinalized) => Err("encoder stopped while recording"),
            (S::Recording { .. }, E::Reset) => Err("stop recording before reset"),

            (S::Stopping { .. }, E::EncoderFinalized) => Ok(S::Idle),
            (S::Stopping { .. }, E::Discard) => Ok(S::Idle),
            (S::Stopping { .. }, E::CaptureError(message)) => Ok(S::Failed { message }),
            (S::Stopping { .. }, E::Stop) => Err("already stopping"),
            (S::Stopping { .. }, E::Start { .. }) => Err("still stopping"),
            (S::Stopping { .. }, E::Reset) => Err("wait for encoder to finalize"),

            (S::Failed { .. }, E::Reset) => Ok(S::Idle),
            (S::Failed { .. }, E::Start { .. }) => Err("reset after failure"),
            (S::Failed { .. }, E::Stop) => Err("not recording"),
            (S::Failed { .. }, E::Discard) => Err("not recording"),
            (S::Failed { .. }, E::CaptureError(_)) => Err("already failed"),
            (S::Failed { .. }, E::EncoderFinalized) => Err("encoder is not stopping"),
        }
    }
}

pub fn next_unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let ext = ext.trim_start_matches('.');
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    for suffix in 2_u32.. {
        let candidate = dir.join(format!("{stem}-{suffix}.{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!("unbounded suffix loop always finds a free path")
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecordingStats {
    pub elapsed_ms: u64,
    pub video_frames: u64,
    pub audio_packets: u64,
    pub bytes_written: u64,
    pub dropped_frames: u64,
    pub capture_backend: &'static str,
    pub hardware_encoder: bool,
}

pub fn default_output_path(now_unix_secs: u64) -> PathBuf {
    let secs = now_unix_secs.min(i64::MAX as u64);
    let days = (secs / 86_400) as i64;
    let time = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = time / 3_600;
    let minute = (time % 3_600) / 60;
    let second = time % 60;
    let filename =
        format!("recording-{year:04}-{month:02}-{day:02}_{hour:02}-{minute:02}-{second:02}.mp4");

    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Videos").join("Recordings").join(filename)
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 {
        z / 146_097
    } else {
        (z - 146_096) / 146_097
    };
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hns_conversions() {
        assert_eq!(Hns::from_millis(20), Hns(200_000));
        assert_eq!(Hns::from_millis(20).as_millis(), 20);
        assert_eq!(
            Hns::from_duration(Duration::from_millis(1_500)),
            Hns(15_000_000)
        );
        assert_eq!(Hns(20).saturating_sub(Hns(50)), Hns(0));
        assert_eq!(
            Hns::from_millis(5)
                .saturating_sub(Hns::from_millis(2))
                .as_millis(),
            3
        );
    }

    #[test]
    fn dimensions_round_down_to_even() {
        assert_eq!(
            Dimensions::even_from(1921, 1081),
            Some(Dimensions {
                width: 1920,
                height: 1080
            })
        );
        assert_eq!(
            Dimensions::even_from(3, 3),
            Some(Dimensions {
                width: 2,
                height: 2
            })
        );
        assert_eq!(Dimensions::even_from(1, 720), None);
        assert_eq!(Dimensions::even_from(1280, 0), None);
    }

    #[test]
    fn audio_config_flags() {
        assert_eq!(AudioConfig::from_flags(false, false), AudioConfig::Silent);
        assert_eq!(AudioConfig::from_flags(false, true), AudioConfig::MicOnly);
        assert_eq!(
            AudioConfig::from_flags(true, false),
            AudioConfig::SystemOnly
        );
        assert_eq!(
            AudioConfig::from_flags(true, true),
            AudioConfig::MicAndSystem
        );

        assert!(!AudioConfig::Silent.has_any());
        assert!(AudioConfig::MicOnly.has_mic() && !AudioConfig::MicOnly.has_system());
        assert!(AudioConfig::SystemOnly.has_system() && !AudioConfig::SystemOnly.has_mic());
        assert!(AudioConfig::MicAndSystem.has_any());
    }

    #[test]
    fn bitrate_scales_with_pixels_and_fps() {
        let hd = Dimensions {
            width: 1920,
            height: 1080,
        };
        let small = Dimensions {
            width: 640,
            height: 360,
        };
        assert!(recommended_bitrate(hd, 60) > recommended_bitrate(hd, 30));
        assert!(recommended_bitrate(hd, 30) > recommended_bitrate(small, 30));
        assert!(recommended_bitrate(small, 1) >= 500_000);
        assert!(recommended_bitrate(hd, 120) <= 50_000_000);
    }

    #[test]
    fn recorder_happy_path_transitions() {
        let path = PathBuf::from("out.mp4");
        let idle = RecorderState::Idle;
        let recording = idle
            .transition(RecorderEvent::Start {
                output_path: path.clone(),
                now_ms: 1_000,
            })
            .unwrap();
        assert_eq!(
            recording,
            RecorderState::Recording {
                output_path: path.clone(),
                started_ms: 1_000
            }
        );
        let stopping = recording.transition(RecorderEvent::Stop).unwrap();
        assert_eq!(stopping, RecorderState::Stopping { output_path: path });
        assert_eq!(
            stopping
                .transition(RecorderEvent::EncoderFinalized)
                .unwrap(),
            RecorderState::Idle
        );
    }

    #[test]
    fn recorder_error_and_reset_transitions() {
        let idle = RecorderState::Idle;
        assert!(idle.clone().transition(RecorderEvent::Stop).is_err());
        assert!(
            idle.clone()
                .transition(RecorderEvent::EncoderFinalized)
                .is_err()
        );

        let path = PathBuf::from("out.mp4");
        let recording = idle
            .transition(RecorderEvent::Start {
                output_path: path.clone(),
                now_ms: 0,
            })
            .unwrap();
        let failed = recording
            .transition(RecorderEvent::CaptureError("boom".into()))
            .unwrap();
        assert_eq!(
            failed,
            RecorderState::Failed {
                message: "boom".into()
            }
        );
        assert!(failed.clone().transition(RecorderEvent::Stop).is_err());
        assert_eq!(
            failed.transition(RecorderEvent::Reset).unwrap(),
            RecorderState::Idle
        );

        let stopping = RecorderState::Recording {
            output_path: path,
            started_ms: 0,
        }
        .transition(RecorderEvent::Stop)
        .unwrap();
        assert!(stopping.clone().transition(RecorderEvent::Stop).is_err());
        let failed = stopping
            .transition(RecorderEvent::CaptureError("encoder failed".into()))
            .unwrap();
        assert!(matches!(failed, RecorderState::Failed { .. }));
    }

    #[test]
    fn default_path_formats_utc_timestamp() {
        let path = default_output_path(0);
        assert_eq!(
            path.file_name().unwrap(),
            "recording-1970-01-01_00-00-00.mp4"
        );
        let path = default_output_path(1_700_000_000);
        assert_eq!(
            path.file_name().unwrap(),
            "recording-2023-11-14_22-13-20.mp4"
        );
        assert!(path.to_string_lossy().contains("Recordings"));
    }

    #[test]
    fn hotkey_specs_are_twelve_unique_combinations() {
        assert_eq!(HOTKEY_SPECS.len(), 12);

        let ids: std::collections::HashSet<i32> = HOTKEY_SPECS.iter().map(|spec| spec.id).collect();
        assert_eq!(ids.len(), 12);

        let combos: std::collections::HashSet<(bool, bool, bool, u32)> = HOTKEY_SPECS
            .iter()
            .map(|spec| (spec.ctrl, spec.shift, spec.alt, spec.vk))
            .collect();
        assert_eq!(combos.len(), 12);

        let labels: std::collections::HashSet<&str> =
            HOTKEY_SPECS.iter().map(|spec| spec.label).collect();
        assert_eq!(labels.len(), 12);

        let upload_count = HOTKEY_SPECS
            .iter()
            .filter(|spec| spec.delivery() == DeliveryMode::UploadToScreencast2)
            .count();
        let local_count = HOTKEY_SPECS
            .iter()
            .filter(|spec| spec.delivery() == DeliveryMode::LocalOnly)
            .count();
        assert_eq!(upload_count, 6);
        assert_eq!(local_count, 6);

        for spec in HOTKEY_SPECS {
            if spec.delivery() == DeliveryMode::LocalOnly {
                assert!(spec.ctrl && spec.shift && spec.alt);
            } else {
                assert!(spec.ctrl && !spec.shift && spec.alt);
            }
        }

        let upload_keys: Vec<u32> = HOTKEY_SPECS
            .iter()
            .filter(|spec| spec.delivery() == DeliveryMode::UploadToScreencast2)
            .map(|spec| spec.vk)
            .collect();
        assert_eq!(upload_keys, vec![VK_S, VK_D, VK_A, VK_W, VK_R, VK_T]);

        let local_keys: Vec<u32> = HOTKEY_SPECS
            .iter()
            .filter(|spec| spec.delivery() == DeliveryMode::LocalOnly)
            .map(|spec| spec.vk)
            .collect();
        assert_eq!(local_keys, vec![VK_S, VK_D, VK_A, VK_W, VK_R, VK_Y]);
    }

    #[test]
    fn unregistered_hotkeys_tracks_remaining_specs() {
        assert_eq!(unregistered_hotkeys(&[]).len(), 12);

        let registered: Vec<i32> = HOTKEY_SPECS.iter().take(5).map(|spec| spec.id).collect();
        let remaining = unregistered_hotkeys(&registered);
        assert_eq!(remaining.len(), 7);
        assert!(remaining.iter().all(|spec| !registered.contains(&spec.id)));
        assert!(remaining.iter().any(|spec| spec.id == 6));

        let all_ids: Vec<i32> = HOTKEY_SPECS.iter().map(|spec| spec.id).collect();
        assert!(unregistered_hotkeys(&all_ids).is_empty());
    }

    #[test]
    fn local_only_delivery_never_uploads() {
        assert!(!DeliveryMode::LocalOnly.may_upload());
        assert!(DeliveryMode::UploadToScreencast2.may_upload());
        for spec in HOTKEY_SPECS {
            if spec.delivery() == DeliveryMode::LocalOnly {
                assert!(!spec.delivery().may_upload());
            }
        }
    }

    #[test]
    fn discard_returns_recording_to_idle_and_rejects_elsewhere() {
        let path = PathBuf::from("out.mp4");
        let recording = RecorderState::Idle
            .transition(RecorderEvent::Start {
                output_path: path.clone(),
                now_ms: 0,
            })
            .unwrap();
        assert_eq!(
            recording.transition(RecorderEvent::Discard).unwrap(),
            RecorderState::Idle
        );

        let stopping = RecorderState::Recording {
            output_path: path,
            started_ms: 0,
        }
        .transition(RecorderEvent::Stop)
        .unwrap();
        assert_eq!(
            stopping.transition(RecorderEvent::Discard).unwrap(),
            RecorderState::Idle
        );

        assert!(
            RecorderState::Idle
                .transition(RecorderEvent::Discard)
                .is_err()
        );
        assert!(
            RecorderState::Failed {
                message: "boom".into()
            }
            .transition(RecorderEvent::Discard)
            .is_err()
        );
    }

    #[test]
    fn next_unique_path_avoids_overwrites() {
        let dir = std::env::temp_dir().join(format!("sc2-domain-unique-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let first = next_unique_path(&dir, "SC2-20231114-221320", "mp4");
        assert_eq!(first.file_name().unwrap(), "SC2-20231114-221320.mp4");
        std::fs::write(&first, b"one").unwrap();

        let second = next_unique_path(&dir, "SC2-20231114-221320", "mp4");
        assert_eq!(second.file_name().unwrap(), "SC2-20231114-221320-2.mp4");
        std::fs::write(&second, b"two").unwrap();

        let third = next_unique_path(&dir, "SC2-20231114-221320", ".mp4");
        assert_eq!(third.file_name().unwrap(), "SC2-20231114-221320-3.mp4");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
