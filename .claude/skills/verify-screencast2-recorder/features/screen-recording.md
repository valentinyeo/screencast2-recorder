# Screen Recording

Record the user's live Windows 11 display or active window, or the built-in synthetic test pattern, to an `.mp4` file. Recordings deliver either to Screencast2 cloud upload or to a private local folder that never uploads.

## Sub-features

- Display enumeration (`--list-displays`) and display selection (`--display <index>`).
- Live full-desktop capture through `src/win/display.rs` and `src/win/capture.rs`; active-window capture (`DesktopCapturer::open_window`) via the tray menu or `Ctrl+Alt+T` / `Ctrl+Shift+Alt+Y`.
- Synthetic test pattern via `--test-pattern` for deterministic CI verification.
- Headless timed recording (`--headless --duration <secs> --out <path>`).
- MP4 verification (`--verify`) through `src/mp4_check.rs` and `src/win/encoder.rs`, logging `VERIFY_OK`.
- **Private local mode** (`DeliveryMode::LocalOnly`): saves `SC2-YYYYMMDD-HHMMSS.mp4` (next unique name) under `Videos\Screencast2` by default, or `local_videos_dir` from `%LOCALAPPDATA%\screencast2-go\config.toml`. Never uploads (enforced by formal invariants and the `HOTKEY_SPECS` tests; sends no network request).
- **Screencast2 upload mode** (`DeliveryMode::UploadToScreencast2`): records to a temp file, then uploads via WinHTTP (`src/win/upload.rs`) to `POST {api_base_url}/api/upload` using `upload_secret`; on success deletes the temp file, copies the URL to the clipboard, and opens it in the browser; on failure keeps the temp file and names it in the status line.
- Floating bar buttons **Record Local** / **Record Upload** (`src/win/ui.rs`), plus tray menu actions and 12 global hotkeys.
- Tray menu **Discard Recording (Delete)** stops and deletes the in-progress file without uploading; **Restart Recording** stops, deletes, and starts a new recording with the same target and delivery mode.
- Windows Media Foundation H.264/MP4 encoding via `src/win/encoder.rs`.

## How to get to it (user POV)

1. Double-click `screencast2-recorder.exe`; the Screencast2 tray icon appears. Left-click it to toggle the floating control bar (`src/win/ui.rs`).
2. Choose the display from the dropdown (defaults to the primary display, index `0`).
3. Click **Record Local** (private save, never uploaded) or **Record Upload** (Screencast2 upload), or use a recording hotkey: `Ctrl+Alt+R` full screen upload, `Ctrl+Alt+T` active window upload, `Ctrl+Shift+Alt+R` full screen local, `Ctrl+Shift+Alt+Y` active window local.
4. Stop with the same hotkey (or bar button) to finalize. Local recordings open in Explorer under `Videos\Screencast2\`; uploads copy/open the Screencast2 URL.
5. While recording, right-click the tray icon to **Discard Recording (Delete)** or **Restart Recording**.

For an automated check, run from PowerShell on Windows:

```powershell
.\screencast2-recorder.exe --list-displays
.\screencast2-recorder.exe --headless --test-pattern --duration 2 --no-system-audio --no-mic --verify --out target\e2e-silent.mp4 --log-file target\e2e-silent.log
```

## Driving it with windows-latest CI / Windows 11

- CI job `windows-build-and-verify` in `.github/workflows/ci.yml` runs `cargo build --release`, asserts `target/release/screencast2-recorder.exe` is `<= 2097152` bytes (`< 2 MB`), then runs the three headless MP4 cases (silent, system audio, system audio + mic) with `Start-Process -Wait -PassThru`, followed by the `Verify Windows WIC PNG screenshot encoding` step.
- MP4 assertions: process `ExitCode -eq 0`, output exists with `Length -gt 1024`, log contains `VERIFY_OK`.
- On Windows 11 with a real desktop, omit `--test-pattern` and optionally pass `--display <index>`; confirm the MP4 plays and the log contains `VERIFY_OK` when `--verify` is supplied. Also verify local vs upload delivery from the GUI and tray menu.
- Test-pattern recording uses `SyntheticFrameSource` in `src/pipeline.rs` (640x360) so it works without an interactive desktop.

## Gotchas

- `src/main.rs` uses `#![cfg_attr(windows, windows_subsystem = "windows")]`; in PowerShell use `Start-Process -FilePath ... -ArgumentList @(...) -Wait -PassThru` to reliably capture the exit code.
- `--headless` options require `--headless`; `--duration` must be greater than zero; `--fps` must be `1..=120` (parsed in `src/cli.rs`).
- Without `--test-pattern`, capture needs a live desktop session; CI `windows-latest` uses `--test-pattern`.
- Active-window recording fails with `no active window to record (focus a target window first)` if nothing but the recorder bar is focused.
- Upload mode fails fast with a status message when `config.toml` has no valid `upload_secret`; local mode never touches the network.
- Recording audio defaults come from `config.toml` (`system_audio = true`, `mic_audio = false` in `AppConfig::default`), while headless CLI audio flags default to off unless passed.
- Frames are rounded down to even dimensions (`Dimensions::even_from` in `src/domain.rs`) before encoding.
- The release binary footprint is guarded at `< 2 MB`; adding heavy dependencies or debug symbols will fail the CI footprint step.
