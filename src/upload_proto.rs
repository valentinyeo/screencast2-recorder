use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

const ID_LEN: usize = 5;
const ID_ALPHABET: &[u8; 62] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadResponse {
    pub success: bool,
    pub url: String,
    pub id: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoUploadMetadata {
    pub filename: String,
    pub date_rfc3339: String,
}

pub fn generate_id() -> String {
    let mut seed = RandomState::new().build_hasher().finish();
    let mut out = String::with_capacity(ID_LEN);
    for _ in 0..ID_LEN {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(seed);
        let mixed = hasher.finish();
        seed = mixed.rotate_left(17) ^ 0x9e37_79b9_7f4a_7c15;
        let index = (mixed % ID_ALPHABET.len() as u64) as usize;
        out.push(ID_ALPHABET[index] as char);
    }
    out
}

pub fn build_multipart_body(
    boundary: &str,
    field_name: &str,
    filename: &str,
    content_type: &str,
    file_bytes: &[u8],
    id: &str,
    metadata: Option<&VideoUploadMetadata>,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(file_bytes.len() + 512);

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"{field_name}\"; filename=\"{filename}\"\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
    body.extend_from_slice(file_bytes);
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"id\"\r\n\r\n");
    body.extend_from_slice(id.as_bytes());
    body.extend_from_slice(b"\r\n");

    if let Some(metadata) = metadata {
        let json = format!(
            "{{\"filename\":\"{}\",\"date\":\"{}\"}}",
            json_escape(&metadata.filename),
            json_escape(&metadata.date_rfc3339)
        );
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"metadata\"\r\n");
        body.extend_from_slice(b"Content-Type: application/json\r\n\r\n");
        body.extend_from_slice(json.as_bytes());
        body.extend_from_slice(b"\r\n");
    }

    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

pub fn parse_upload_response(json_text: &str) -> Result<UploadResponse, String> {
    let mut parser = JsonParser::new(json_text);
    parser.skip_whitespace();
    parser.expect(b'{')?;

    let mut success = false;
    let mut url = String::new();
    let mut id = String::new();
    let mut error = None;

    loop {
        parser.skip_whitespace();
        if parser.peek() == Some(b'}') {
            parser.pos += 1;
            break;
        }
        let key = parser.parse_string()?;
        parser.skip_whitespace();
        parser.expect(b':')?;
        parser.skip_whitespace();
        match key.as_str() {
            "success" => success = parser.parse_bool()?,
            "url" => url = parser.parse_string()?,
            "id" => id = parser.parse_string()?,
            "error" => error = parser.parse_optional_string()?,
            _ => parser.skip_value()?,
        }
        parser.skip_whitespace();
        match parser.peek() {
            Some(b',') => parser.pos += 1,
            Some(b'}') => {
                parser.pos += 1;
                break;
            }
            _ => return Err("malformed JSON object: expected ',' or '}'".to_string()),
        }
    }

    parser.skip_whitespace();
    if parser.pos != parser.input.len() {
        return Err("malformed JSON: trailing characters".to_string());
    }

    Ok(UploadResponse {
        success,
        url,
        id,
        error,
    })
}

pub fn endpoint_for_screenshot(api_base_url: &str) -> String {
    format!(
        "{}/api/upload-screenshot",
        api_base_url.trim().trim_end_matches('/')
    )
}

pub fn endpoint_for_video(api_base_url: &str) -> String {
    format!("{}/api/upload", api_base_url.trim().trim_end_matches('/'))
}

pub fn screenshot_edit_url(url: &str) -> String {
    format!("{url}?edit=1")
}

pub fn format_rfc3339_utc(unix_secs: u64) -> String {
    let secs = unix_secs.min(i64::MAX as u64);
    let days = (secs / 86_400) as i64;
    let time = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = time / 3_600;
    let minute = (time % 3_600) / 60;
    let second = time % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

pub fn sc2_filename(prefix: &str, unix_secs: u64, ext: &str) -> String {
    let secs = unix_secs.min(i64::MAX as u64);
    let days = (secs / 86_400) as i64;
    let time = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = time / 3_600;
    let minute = (time % 3_600) / 60;
    let second = time % 60;
    let ext = ext.trim_start_matches('.');
    format!("{prefix}-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}.{ext}")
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

fn json_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

struct JsonParser<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input: input.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn skip_whitespace(&mut self) {
        while let Some(byte) = self.peek() {
            if matches!(byte, b' ' | b'\n' | b'\r' | b'\t') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        if self.peek() == Some(expected) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!(
                "malformed JSON: expected '{}' at byte {}",
                expected as char, self.pos
            ))
        }
    }

    fn parse_bool(&mut self) -> Result<bool, String> {
        if self.input[self.pos..].starts_with(b"true") {
            self.pos += 4;
            Ok(true)
        } else if self.input[self.pos..].starts_with(b"false") {
            self.pos += 5;
            Ok(false)
        } else {
            Err(format!(
                "malformed JSON: expected bool at byte {}",
                self.pos
            ))
        }
    }

    fn parse_optional_string(&mut self) -> Result<Option<String>, String> {
        if self.input[self.pos..].starts_with(b"null") {
            self.pos += 4;
            Ok(None)
        } else {
            self.parse_string().map(Some)
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        while let Some(byte) = self.peek() {
            self.pos += 1;
            match byte {
                b'"' => return Ok(out),
                b'\\' => {
                    let escaped = self
                        .peek()
                        .ok_or_else(|| "malformed JSON: trailing escape".to_string())?;
                    self.pos += 1;
                    match escaped {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            let ch = char::from_u32(u32::from(code))
                                .unwrap_or(char::REPLACEMENT_CHARACTER);
                            out.push(ch);
                        }
                        other => {
                            return Err(format!(
                                "malformed JSON: invalid escape '\\{}' at byte {}",
                                other as char, self.pos
                            ));
                        }
                    }
                }
                other if other < 0x20 => {
                    return Err(format!(
                        "malformed JSON: unescaped control byte at {}",
                        self.pos
                    ));
                }
                other if other < 0x80 => out.push(other as char),
                other => {
                    let start = self.pos - 1;
                    let width = if other >= 0xF0 {
                        4
                    } else if other >= 0xE0 {
                        3
                    } else {
                        2
                    };
                    let end = start + width;
                    if end > self.input.len() {
                        return Err("malformed JSON: truncated UTF-8".to_string());
                    }
                    let chunk = std::str::from_utf8(&self.input[start..end])
                        .map_err(|_| "malformed JSON: invalid UTF-8".to_string())?;
                    out.push_str(chunk);
                    self.pos = end;
                }
            }
        }
        Err("malformed JSON: unterminated string".to_string())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.input.len() {
            return Err("malformed JSON: truncated \\u escape".to_string());
        }
        let slice = &self.input[self.pos..self.pos + 4];
        let text = std::str::from_utf8(slice)
            .map_err(|_| "malformed JSON: invalid \\u escape".to_string())?;
        let value = u16::from_str_radix(text, 16)
            .map_err(|_| "malformed JSON: invalid \\u escape".to_string())?;
        self.pos += 4;
        Ok(value)
    }

    fn skip_value(&mut self) -> Result<(), String> {
        self.skip_whitespace();
        match self.peek() {
            Some(b'"') => {
                self.parse_string()?;
                Ok(())
            }
            Some(b'{') => {
                self.pos += 1;
                self.skip_whitespace();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_whitespace();
                    self.parse_string()?;
                    self.skip_whitespace();
                    self.expect(b':')?;
                    self.skip_value()?;
                    self.skip_whitespace();
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err("malformed JSON: expected ',' or '}'".to_string()),
                    }
                }
            }
            Some(b'[') => {
                self.pos += 1;
                self.skip_whitespace();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value()?;
                    self.skip_whitespace();
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err("malformed JSON: expected ',' or ']'".to_string()),
                    }
                }
            }
            Some(b't') | Some(b'f') => {
                self.parse_bool()?;
                Ok(())
            }
            Some(b'n') => {
                self.parse_optional_string()?;
                Ok(())
            }
            Some(byte) if byte == b'-' || byte.is_ascii_digit() => {
                while let Some(byte) = self.peek() {
                    if byte == b'-'
                        || byte == b'+'
                        || byte == b'.'
                        || byte == b'e'
                        || byte == b'E'
                        || byte.is_ascii_digit()
                    {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                Ok(())
            }
            _ => Err(format!(
                "malformed JSON: unexpected value at byte {}",
                self.pos
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_ids_are_five_alphanumeric_chars_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let id = generate_id();
            assert_eq!(id.len(), 5);
            assert!(id.chars().all(|ch| ch.is_ascii_alphanumeric()));
            seen.insert(id);
        }
        assert!(seen.len() > 190, "IDs should be highly unique");
    }

    #[test]
    fn multipart_body_contains_file_id_and_metadata() {
        let boundary = "----Screencast2TestBoundary";
        let metadata = VideoUploadMetadata {
            filename: "SC2-20231114-221320.mp4".to_string(),
            date_rfc3339: "2023-11-14T22:13:20Z".to_string(),
        };
        let body = build_multipart_body(
            boundary,
            "video",
            "SC2-20231114-221320.mp4",
            "video/mp4",
            b"VIDEO_BYTES",
            "abc12",
            Some(&metadata),
        );
        let text = String::from_utf8_lossy(&body);

        assert!(text.starts_with(&format!("--{boundary}\r\n")));
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
        assert!(text.contains("name=\"video\"; filename=\"SC2-20231114-221320.mp4\""));
        assert!(text.contains("Content-Type: video/mp4\r\n\r\nVIDEO_BYTES\r\n"));
        assert!(text.contains("name=\"id\"\r\n\r\nabc12\r\n"));
        assert!(text.contains("name=\"metadata\""));
        assert!(text.contains(
            "{\"filename\":\"SC2-20231114-221320.mp4\",\"date\":\"2023-11-14T22:13:20Z\"}"
        ));
        assert_eq!(text.matches(&format!("--{boundary}")).count(), 4);
    }

    #[test]
    fn multipart_body_without_metadata_omits_metadata_part() {
        let body = build_multipart_body(
            "bnd",
            "screenshot",
            "SC2-20231114-221320.png",
            "image/png",
            &[0_u8, 1, 2, 3],
            "x9z01",
            None,
        );
        let text = String::from_utf8_lossy(&body);
        assert!(!text.contains("name=\"metadata\""));
        assert!(text.contains("name=\"screenshot\""));
        assert!(text.contains("Content-Type: image/png"));
        assert!(text.ends_with("--bnd--\r\n"));
    }

    #[test]
    fn parses_successful_response_with_escaped_slashes() {
        let json = r#"{"success":true,"url":"https:\/\/screencast2.com\/s\/abc12","id":"abc12"}"#;
        let response = parse_upload_response(json).unwrap();
        assert!(response.success);
        assert_eq!(response.url, "https://screencast2.com/s/abc12");
        assert_eq!(response.id, "abc12");
        assert_eq!(response.error, None);
    }

    #[test]
    fn parses_error_response() {
        let json = r#"{"success":false,"error":"invalid upload secret"}"#;
        let response = parse_upload_response(json).unwrap();
        assert!(!response.success);
        assert_eq!(response.url, "");
        assert_eq!(response.id, "");
        assert_eq!(response.error.as_deref(), Some("invalid upload secret"));
    }

    #[test]
    fn rejects_malformed_json() {
        assert!(parse_upload_response("not json").is_err());
        assert!(parse_upload_response("{\"success\":true").is_err());
        assert!(parse_upload_response("{\"success\":\"yes\"}").is_err());
    }

    #[test]
    fn sibling_fields_and_unknown_keys_are_skipped() {
        let json = r#"{"success":true,"meta":{"a":[1,2,3]},"url":"u","id":"k1"}"#;
        let response = parse_upload_response(json).unwrap();
        assert!(response.success);
        assert_eq!(response.url, "u");
        assert_eq!(response.id, "k1");
    }

    #[test]
    fn endpoints_and_edit_url() {
        assert_eq!(
            endpoint_for_screenshot("https://screencast2.com/"),
            "https://screencast2.com/api/upload-screenshot"
        );
        assert_eq!(
            endpoint_for_video(" https://screencast2.com "),
            "https://screencast2.com/api/upload"
        );
        assert_eq!(
            screenshot_edit_url("https://screencast2.com/s/abc12"),
            "https://screencast2.com/s/abc12?edit=1"
        );
    }

    #[test]
    fn formats_utc_timestamp_and_filenames() {
        assert_eq!(format_rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(
            sc2_filename("SC2", 1_700_000_000, "mp4"),
            "SC2-20231114-221320.mp4"
        );
        assert_eq!(sc2_filename("SC2", 0, ".png"), "SC2-19700101-000000.png");
    }
}
