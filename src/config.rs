use std::path::PathBuf;

const DEFAULT_API_BASE_URL: &str = "https://screencast2.com";
const PLACEHOLDER_SECRET: &str = "sc2_live_YOUR_SECRET_HERE";
const DEFAULT_FPS: u32 = 30;
const MIN_FPS: u32 = 10;
const MAX_FPS: u32 = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub api_base_url: String,
    pub upload_secret: String,
    pub fps: u32,
    pub system_audio: bool,
    pub mic_audio: bool,
    pub local_videos_dir: Option<PathBuf>,
    pub local_screenshots_dir: Option<PathBuf>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            api_base_url: DEFAULT_API_BASE_URL.to_string(),
            upload_secret: String::new(),
            fps: DEFAULT_FPS,
            system_audio: true,
            mic_audio: false,
            local_videos_dir: None,
            local_screenshots_dir: None,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local_app_data)
                .join("screencast2-go")
                .join("config.toml");
        }
        let fallback = user_home().join("AppData").join("Local");
        fallback.join("screencast2-go").join("config.toml")
    }

    pub fn parse_toml(text: &str) -> Self {
        let mut config = Self::default();

        for raw_line in text.lines() {
            let line = strip_comment(raw_line).trim();
            if line.is_empty() || line.starts_with('[') {
                continue;
            }
            let Some((key, raw_value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = raw_value.trim();
            match key.as_str() {
                "api_base_url" => {
                    if let Some(parsed) = parse_string_value(value)
                        && !parsed.is_empty()
                    {
                        config.api_base_url = parsed;
                    }
                }
                "upload_secret" => {
                    if let Some(parsed) = parse_string_value(value) {
                        config.upload_secret = parsed;
                    }
                }
                "frame_rate" | "fps" => {
                    if let Some(parsed) = parse_u32_value(value) {
                        config.fps = parsed.clamp(MIN_FPS, MAX_FPS);
                    }
                }
                "system_audio" => {
                    if let Some(parsed) = parse_bool_value(value) {
                        config.system_audio = parsed;
                    }
                }
                "mic_audio" => {
                    if let Some(parsed) = parse_bool_value(value) {
                        config.mic_audio = parsed;
                    }
                }
                "local_videos_dir" => {
                    config.local_videos_dir = parse_path_value(value);
                }
                "local_screenshots_dir" => {
                    config.local_screenshots_dir = parse_path_value(value);
                }
                _ => {}
            }
        }

        config
    }

    pub fn load_or_default() -> Self {
        let path = Self::config_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse_toml(&text),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to_path(&Self::config_path())
    }

    fn save_to_path(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create config folder: {error}"))?;
        }
        let existing_text = std::fs::read_to_string(path).unwrap_or_default();
        let existing = Self::parse_toml(&existing_text);
        let preserved_unknown = collect_unknown_entries(&existing_text);
        let upload_secret = if self.upload_secret.is_empty() {
            existing.upload_secret.clone()
        } else {
            self.upload_secret.clone()
        };

        let mut output = String::new();
        output.push_str("[cloudflare]\n");
        output.push_str(&format!(
            "api_base_url = {}\n",
            quote_string(&self.api_base_url)
        ));
        output.push_str(&format!(
            "upload_secret = {}\n",
            quote_string(&upload_secret)
        ));
        append_unknown_entries(&mut output, &preserved_unknown, "cloudflare");

        output.push_str("\n[recording]\n");
        output.push_str(&format!("frame_rate = {}\n", self.fps.clamp(MIN_FPS, MAX_FPS)));
        output.push_str(&format!("system_audio = {}\n", self.system_audio));
        output.push_str(&format!("mic_audio = {}\n", self.mic_audio));
        if let Some(dir) = &self.local_videos_dir {
            output.push_str(&format!(
                "local_videos_dir = {}\n",
                quote_string(&dir.to_string_lossy())
            ));
        }
        if let Some(dir) = &self.local_screenshots_dir {
            output.push_str(&format!(
                "local_screenshots_dir = {}\n",
                quote_string(&dir.to_string_lossy())
            ));
        }
        append_unknown_entries(&mut output, &preserved_unknown, "recording");
        append_other_sections(&mut output, &preserved_unknown);

        std::fs::write(path, output).map_err(|error| format!("write config: {error}"))
    }

    pub fn has_upload_secret(&self) -> bool {
        let trimmed = self.upload_secret.trim();
        !trimmed.is_empty() && trimmed != PLACEHOLDER_SECRET
    }

    pub fn resolved_videos_dir(&self) -> PathBuf {
        self.local_videos_dir
            .clone()
            .unwrap_or_else(|| user_home().join("Videos").join("Screencast2"))
    }

    pub fn resolved_screenshots_dir(&self) -> PathBuf {
        self.local_screenshots_dir
            .clone()
            .unwrap_or_else(|| user_home().join("Pictures").join("Screenshots"))
    }
}

fn user_home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn strip_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;

    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..index],
            _ => {}
        }
    }
    line
}

fn parse_string_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
    {
        return Some(unescape_double_quoted(inner));
    }
    if let Some(inner) = trimmed
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
    {
        return Some(inner.to_string());
    }
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_string())
}

fn parse_path_value(raw: &str) -> Option<PathBuf> {
    let parsed = parse_string_value(raw)?;
    if parsed.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(parsed))
    }
}

fn parse_u32_value(raw: &str) -> Option<u32> {
    raw.trim().parse::<u32>().ok()
}

fn parse_bool_value(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn unescape_double_quoted(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn quote_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

const KNOWN_KEYS: &[&str] = &[
    "api_base_url",
    "upload_secret",
    "frame_rate",
    "fps",
    "system_audio",
    "mic_audio",
    "local_videos_dir",
    "local_screenshots_dir",
];

fn collect_unknown_entries(text: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut section = String::new();

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(header) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = header.trim().to_ascii_lowercase();
            continue;
        }
        let key = trimmed
            .split_once('=')
            .map(|(key, _)| key.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if key.is_empty() || KNOWN_KEYS.contains(&key.as_str()) {
            continue;
        }
        entries.push((section.clone(), trimmed.to_string()));
    }

    entries
}

fn append_unknown_entries(
    output: &mut String,
    entries: &[(String, String)],
    section: &str,
) {
    for (entry_section, line) in entries {
        if entry_section == section {
            output.push_str(line);
            output.push('\n');
        }
    }
}

fn append_other_sections(output: &mut String, entries: &[(String, String)]) {
    let mut seen_sections: Vec<String> = Vec::new();
    for (section, line) in entries {
        if section == "cloudflare" || section == "recording" {
            continue;
        }
        if !seen_sections.contains(section) {
            seen_sections.push(section.clone());
            output.push_str(&format!("\n[{section}]\n"));
        }
        output.push_str(line);
        output.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL_CONFIG: &str = r#"
# Screencast2-Go configuration
[cloudflare]
api_base_url = "https://screencast2.com"
upload_secret = "sc2_live_abcdef123456"

[recording]
frame_rate = 60
system_audio = true
mic_audio = false
local_videos_dir = "C:\\Users\\Valentin\\Videos\\Screencast2"
local_screenshots_dir = 'C:\Users\Valentin\Pictures\Screenshots'
"#;

    #[test]
    fn parses_screencast2_go_config() {
        let config = AppConfig::parse_toml(REAL_CONFIG);
        assert_eq!(config.api_base_url, "https://screencast2.com");
        assert_eq!(config.upload_secret, "sc2_live_abcdef123456");
        assert_eq!(config.fps, 60);
        assert!(config.system_audio);
        assert!(!config.mic_audio);
        assert_eq!(
            config.local_videos_dir,
            Some(PathBuf::from(r"C:\Users\Valentin\Videos\Screencast2"))
        );
        assert_eq!(
            config.local_screenshots_dir,
            Some(PathBuf::from(r"C:\Users\Valentin\Pictures\Screenshots"))
        );
        assert!(config.has_upload_secret());
    }

    #[test]
    fn parses_inline_comments_and_literal_paths() {
        let text = r#"
[recording]
frame_rate = 120 # clamp me
system_audio = false # off
mic_audio = true
local_videos_dir = 'C:\Videos\SC2' # trailing comment
"#;
        let config = AppConfig::parse_toml(text);
        assert_eq!(config.fps, 60);
        assert!(!config.system_audio);
        assert!(config.mic_audio);
        assert_eq!(
            config.local_videos_dir,
            Some(PathBuf::from(r"C:\Videos\SC2"))
        );
    }

    #[test]
    fn clamps_frame_rate_into_range() {
        assert_eq!(AppConfig::parse_toml("frame_rate = 1").fps, 10);
        assert_eq!(AppConfig::parse_toml("frame_rate = 999").fps, 60);
        assert_eq!(AppConfig::parse_toml("[recording]\nfps = 45").fps, 45);
    }

    fn temp_config_dir(label: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "sc2-config-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn round_trips_save_and_parse() {
        let directory = temp_config_dir("roundtrip");
        let path = directory.join("config.toml");

        let original = AppConfig {
            api_base_url: "https://example.test".to_string(),
            upload_secret: "sc2_live_roundtrip".to_string(),
            fps: 45,
            system_audio: false,
            mic_audio: true,
            local_videos_dir: Some(directory.join("videos")),
            local_screenshots_dir: Some(directory.join("shots")),
        };

        original.save_to_path(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(AppConfig::parse_toml(&text), original);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn save_never_overwrites_secret_with_empty_and_keeps_unknown_keys() {
        let directory = temp_config_dir("preserve");
        let path = directory.join("config.toml");
        let existing = r#"[cloudflare]
api_base_url = "https://screencast2.com"
upload_secret = "sc2_live_saved"
custom_flag = true

[extra]
keep_me = 42
"#;
        std::fs::write(&path, existing).unwrap();

        let mut updated = AppConfig::parse_toml(existing);
        updated.upload_secret.clear();
        updated.fps = 50;
        updated.save_to_path(&path).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let parsed = AppConfig::parse_toml(&text);
        assert_eq!(parsed.upload_secret, "sc2_live_saved");
        assert_eq!(parsed.fps, 50);
        assert!(text.contains("custom_flag = true"));
        assert!(text.contains("keep_me = 42"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn placeholder_secret_is_not_configured() {
        let mut config = AppConfig::default();
        assert!(!config.has_upload_secret());

        config.upload_secret = "sc2_live_YOUR_SECRET_HERE".to_string();
        assert!(!config.has_upload_secret());

        config.upload_secret = "   ".to_string();
        assert!(!config.has_upload_secret());

        config.upload_secret = "sc2_live_real".to_string();
        assert!(config.has_upload_secret());
    }

    #[test]
    fn default_paths_match_expected_layout() {
        let config = AppConfig::default();
        assert_eq!(config.fps, 30);
        assert!(config.system_audio);
        assert!(!config.mic_audio);
        assert_eq!(config.api_base_url, "https://screencast2.com");

        let videos = config.resolved_videos_dir();
        assert!(videos.ends_with("Videos/Screencast2"));
        let shots = config.resolved_screenshots_dir();
        assert!(shots.ends_with("Pictures/Screenshots"));

        let custom = AppConfig {
            local_videos_dir: Some(PathBuf::from("/tmp/v")),
            local_screenshots_dir: Some(PathBuf::from("/tmp/s")),
            ..AppConfig::default()
        };
        assert_eq!(custom.resolved_videos_dir(), PathBuf::from("/tmp/v"));
        assert_eq!(custom.resolved_screenshots_dir(), PathBuf::from("/tmp/s"));

        let config_path = AppConfig::config_path();
        assert!(config_path.ends_with("screencast2-go/config.toml"));
    }
}
