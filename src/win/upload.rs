use std::ffi::c_void;
use std::path::Path;
use std::time::Duration;

use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

use crate::config::AppConfig;
use crate::upload_proto::{
    UploadResponse, VideoUploadMetadata, build_multipart_body, endpoint_for_screenshot,
    endpoint_for_video, generate_id, parse_upload_response,
};

struct ParsedUrl {
    secure: bool,
    host: String,
    port: u16,
    path: String,
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

pub fn upload_screenshot(
    path: &Path,
    id: &str,
    config: &AppConfig,
) -> Result<UploadResponse, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("read screenshot {}: {error}", path.display()))?;
    let filename = file_name_of(path, "screenshot.png");
    let endpoint = endpoint_for_screenshot(&config.api_base_url);
    upload_with_retries(
        &endpoint,
        config.upload_secret.trim(),
        "screenshot",
        &filename,
        "image/png",
        &bytes,
        id,
        None,
        30_000,
    )
}

pub fn upload_video(
    path: &Path,
    id: &str,
    metadata: &VideoUploadMetadata,
    config: &AppConfig,
) -> Result<UploadResponse, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("read video {}: {error}", path.display()))?;
    let filename = if metadata.filename.trim().is_empty() {
        file_name_of(path, "recording.mp4")
    } else {
        metadata.filename.clone()
    };
    let endpoint = endpoint_for_video(&config.api_base_url);
    upload_with_retries(
        &endpoint,
        config.upload_secret.trim(),
        "video",
        &filename,
        "video/mp4",
        &bytes,
        id,
        Some(metadata),
        300_000,
    )
}

pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    let url_wide = super::to_wide_null(url);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(url_wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result.0 as isize) <= 32 {
        Err(format!("ShellExecuteW failed to open {url}"))
    } else {
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn upload_with_retries(
    endpoint: &str,
    secret: &str,
    field_name: &str,
    filename: &str,
    content_type: &str,
    file_bytes: &[u8],
    id: &str,
    metadata: Option<&VideoUploadMetadata>,
    timeout_ms: i32,
) -> Result<UploadResponse, String> {
    let boundary = format!("----Screencast2Boundary{}", generate_id());
    let body = build_multipart_body(
        &boundary,
        field_name,
        filename,
        content_type,
        file_bytes,
        id,
        metadata,
    );

    let mut last_error = String::new();
    for attempt in 0..4 {
        match upload_once(endpoint, secret, &boundary, &body, timeout_ms) {
            Ok(response) => return Ok(response),
            Err(error) => {
                last_error = error;
                if attempt < 3 {
                    std::thread::sleep(Duration::from_secs(1u64 << attempt));
                }
            }
        }
    }
    Err(format!("upload failed after 4 attempts: {last_error}"))
}

fn upload_once(
    endpoint: &str,
    secret: &str,
    boundary: &str,
    body: &[u8],
    timeout_ms: i32,
) -> Result<UploadResponse, String> {
    let url = parse_url(endpoint)?;

    let session = WinHttpHandle(unsafe {
        WinHttpOpen(
            w!("VideoRecorder/0.1"),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err("WinHttpOpen failed".into());
    }
    unsafe { WinHttpSetTimeouts(session.0, 15_000, 15_000, timeout_ms, timeout_ms) }
        .map_err(|error| format!("WinHttpSetTimeouts failed: {error}"))?;

    let host_wide = super::to_wide_null(&url.host);
    let connect = WinHttpHandle(unsafe {
        WinHttpConnect(session.0, PCWSTR(host_wide.as_ptr()), url.port, 0)
    });
    if connect.0.is_null() {
        return Err("WinHttpConnect failed".into());
    }

    let path_wide = super::to_wide_null(&url.path);
    let flags = if url.secure {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let request = WinHttpHandle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            w!("POST"),
            PCWSTR(path_wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    });
    if request.0.is_null() {
        return Err("WinHttpOpenRequest failed".into());
    }

    let header_text = format!(
        "Authorization: Bearer {secret}\r\nContent-Type: multipart/form-data; boundary={boundary}\r\n"
    );
    let headers: Vec<u16> = header_text.encode_utf16().collect();
    let body_len =
        u32::try_from(body.len()).map_err(|_| "upload body exceeds 4 GB".to_string())?;
    unsafe {
        WinHttpSendRequest(
            request.0,
            Some(headers.as_slice()),
            Some(body.as_ptr().cast::<c_void>()),
            body_len,
            body_len,
            0,
        )
    }
    .map_err(|error| format!("WinHttpSendRequest failed: {error}"))?;

    unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }
        .map_err(|error| format!("WinHttpReceiveResponse failed: {error}"))?;

    let mut status: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast::<c_void>()),
            &mut status_len,
            std::ptr::null_mut(),
        )
    }
    .map_err(|error| format!("WinHttpQueryHeaders failed: {error}"))?;

    let mut response_bytes = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let mut available: u32 = 0;
        unsafe { WinHttpQueryDataAvailable(request.0, &mut available) }
            .map_err(|error| format!("WinHttpQueryDataAvailable failed: {error}"))?;
        if available == 0 {
            break;
        }
        let to_read = available.min(chunk.len() as u32);
        let mut read: u32 = 0;
        unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                to_read,
                &mut read,
            )
        }
        .map_err(|error| format!("WinHttpReadData failed: {error}"))?;
        if read == 0 {
            break;
        }
        response_bytes.extend_from_slice(&chunk[..read as usize]);
    }

    let text = String::from_utf8_lossy(&response_bytes);
    match parse_upload_response(&text) {
        Ok(response) => Ok(response),
        Err(parse_error) => {
            if (200..300).contains(&status) {
                Err(parse_error)
            } else {
                Err(format!("HTTP {status}: {parse_error} (body: {text})"))
            }
        }
    }
}

fn parse_url(url: &str) -> Result<ParsedUrl, String> {
    let trimmed = url.trim();
    let (secure, rest) = if let Some(rest) = trimmed.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err(format!("unsupported URL scheme: {url}"));
    };

    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(format!("missing host in URL: {url}"));
    }

    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let end = stripped
            .find(']')
            .ok_or_else(|| format!("invalid IPv6 host in URL: {url}"))?;
        let host = &stripped[..end];
        let after = &stripped[end + 1..];
        let port = if let Some(port_text) = after.strip_prefix(':') {
            parse_port(port_text)?
        } else if after.is_empty() {
            if secure { 443 } else { 80 }
        } else {
            return Err(format!("invalid host suffix in URL: {url}"));
        };
        (host.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port_text)) => (host.to_string(), parse_port(port_text)?),
            None => (authority.to_string(), if secure { 443 } else { 80 }),
        }
    };
    if host.is_empty() {
        return Err(format!("missing host in URL: {url}"));
    }

    let path = if path.is_empty() {
        "/".to_string()
    } else {
        path.to_string()
    };
    Ok(ParsedUrl {
        secure,
        host,
        port,
        path,
    })
}

fn parse_port(port_text: &str) -> Result<u16, String> {
    port_text
        .parse::<u16>()
        .map_err(|_| format!("invalid port: {port_text}"))
}

fn file_name_of(path: &Path, fallback: &str) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}
