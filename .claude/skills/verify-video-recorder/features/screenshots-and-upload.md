# Screenshots and Upload

Capture all four Screencast2 screenshot modes through WIC PNG encoding, and deliver either privately to disk + clipboard or to Screencast2 cloud storage. Covers the shared upload path used by screenshots and recordings.

## Sub-features

- Four screenshot modes (`ScreenshotKind` in `src/domain.rs`):
  - **Full screen** — capture the monitor under the cursor (`capture_fullscreen_at_cursor` in `src/win/screenshot.rs`).
  - **Work area (no taskbar)** — capture the monitor's work area minus the taskbar (`capture_workarea_at_cursor`).
  - **Active window** — capture the foreground window via DWM extended frame bounds (`capture_active_window`).
  - **Region** — drag a rectangle on a dimmed overlay, `Esc`/right-click cancels (`select_region_overlay`).
- WIC PNG encoding (`save_png_wic`, `encode_png_wic` in `src/win/screenshot.rs`) using `CLSID_WICImagingFactory` and `GUID_ContainerFormatPng`.
- **Private local delivery (`DeliveryMode::LocalOnly`)** — never uploads. Saves `SC2-YYYYMMDD-HHMMSS.png` (next unique name) into `resolved_screenshots_dir` (default `Pictures\Screenshots`, overridable via `local_screenshots_dir` in `config.toml`) and copies the image to the clipboard (`CF_DIB`).
- **Screencast2 cloud delivery (`DeliveryMode::UploadToScreencast2`)** — encodes to a temp PNG, uploads with WinHTTP (`src/win/upload.rs`) to `POST {api_base_url}/api/upload-screenshot` using the `upload_secret` from `config.toml`, copies the returned URL to the clipboard, opens the edit URL (`?edit=1`) in the browser, and deletes the temp file. Requires `has_upload_secret()` from `src/config.rs`.
- Recording upload uses the same WinHTTP path to `POST {api_base_url}/api/upload` with `video/mp4`, filename/date metadata (`src/upload_proto.rs`), 4 retry attempts with exponential backoff, and 300 s timeout. On success the temp `.mp4` is deleted and the URL is copied/opened; on failure the temp file is kept and named in the status line.
- Upload protocol parsing and multipart body construction live in `src/upload_proto.rs` (endpoints, `generate_id`, `screenshot_edit_url`, `format_rfc3339_utc`).
- Config reuses the existing Screencast2 Go install: `AppConfig::config_path()` in `src/config.rs` reads `%LOCALAPPDATA%\screencast2-go\config.toml` and preserves unknown keys when saving.
- CLI PNG verification (`--verify-png <path>` in `src/main.rs`) renders a 320x180 test pattern through WIC, checks the file has a PNG signature and `> 256` bytes, and logs `VERIFY_PNG_OK bytes=<n>`.

## How to get to it (user POV)

1. Launch `video-recorder.exe`; left-click the tray icon to toggle the floating bar, or right-click for the full Screencast2 menu.
2. Pick a screenshot entry from the menu or press one of the screenshot hotkeys:
   - `Ctrl+Alt+S` Full screen upload, `Ctrl+Alt+D` Region upload, `Ctrl+Alt+A` Active window upload, `Ctrl+Alt+W` Work area (no taskbar) upload.
   - `Ctrl+Shift+Alt+S/D/A/W` do the same four modes privately to disk + clipboard, never uploaded.
3. For Screencast2 uploads, confirm `%LOCALAPPDATA%\screencast2-go\config.toml` contains `upload_secret = "sc2_live_..."` under `[cloudflare]`; otherwise the status line reports `Upload failed: upload_secret is not configured in Settings (config.toml)`.
4. Use the tray menu's **Open Screenshots Folder**, **Open Recordings Folder**, **Screencast2 Admin**, and **Settings (config.toml)** items to inspect results and settings.

For a headless PNG check on Windows PowerShell:

```powershell
Start-Process -FilePath "target/release/video-recorder.exe" -ArgumentList @(
  "--verify-png", "target/e2e-shot.png", "--log-file", "target/e2e-shot.log"
) -Wait -PassThru
Get-Content target\e2e-shot.log
Get-Item target\e2e-shot.png | Select-Object Length
```

## Driving it with windows-latest CI / Windows 11

- CI job `windows-build-and-verify` in `.github/workflows/ci.yml` runs the `Verify Windows WIC PNG screenshot encoding` step after the three MP4 E2E cases:
  - `Start-Process -FilePath "target/release/video-recorder.exe" -ArgumentList @("--verify-png", "target/e2e-shot.png", "--log-file", "target/e2e-shot.log") -Wait -PassThru`
  - Prints `target/e2e-shot.log`, asserts exit code `0`, asserts `target/e2e-shot.png` exists with `Length -gt 256`, and asserts the log contains `VERIFY_PNG_OK`.
  - `target/e2e-*.log` (including `target/e2e-shot.log`) is uploaded in the `windows-build-verification` artifact.
- CI cannot click the tray menu or press global hotkeys on a non-interactive runner, and it must not upload to the live Screencast2 service. It proves compilation/linking, clippy, unit tests (`src/domain.rs`, `src/config.rs`, `src/upload_proto.rs`, `src/cli.rs`), and real Windows WIC PNG encoding through `--verify-png`.
- On a real Windows 11 desktop, verify each mode manually:
  1. Run all four upload screenshot hotkeys and confirm each opens the Screencast2 edit URL and copies the URL to the clipboard.
  2. Run all four local screenshot hotkeys and confirm files appear in `Pictures\Screenshots` (or `local_screenshots_dir`) and the image is pasted into Paint/Photos from the clipboard.
  3. Check the Screencast2 admin page lists uploaded screenshots and recordings.
  4. Test the missing-secret status by temporarily clearing `upload_secret` in `config.toml` (restore it afterwards).
- Unit tests in `src/config.rs` cover config path, parsing, secret preservation, and resolved local directories; `src/upload_proto.rs` tests cover multipart bodies, JSON parsing, endpoints, and filename/date formatting.

## Gotchas

- The tray menu labels for `Ctrl+Alt+D/A/W` (`No Taskbar`, `Region`, `Window`) are inconsistent with the registered `HOTKEY_SPECS` actions in `src/domain.rs` (`D` = Region, `A` = Active window, `W` = Work area). Trust the hotkey action table in `src/domain.rs` for what actually fires.
- `UploadToScreencast2` requires a non-empty, non-placeholder `upload_secret`; `PLACEHOLDER_SECRET` (`sc2_live_YOUR_SECRET_HERE`) counts as unconfigured.
- Saving config from the GUI preserves unknown keys and sections in `config.toml` so the existing Screencast2 Go settings survive (`collect_unknown_entries` in `src/config.rs`).
- A failed screenshot upload leaves no local copy because the temp PNG is removed after the attempt; a failed video upload keeps the `.mp4` and names it in the status line.
- Region selection returns `Ok(None)` when cancelled, which silently aborts without status change.
- `--verify-png` is Windows-only; on non-Windows builds it logs that PNG verification is unavailable and exits `0`, so CI runs it only on `windows-latest`.
- Never run local `cargo`/`rustc` builds on the shared VPS; verify through CI or a Windows 11 machine.
