# Tray and Hotkey

Control screen recording and screenshots from a floating bar, the Windows taskbar tray with Screencast2 icons, or 12 global hotkeys.

## Sub-features

- Topmost floating control bar (`WS_EX_TOPMOST`, dark title bar) implemented in `src/win/ui.rs`: display selector, **Record Local**, **Record Upload**, **Computer audio** and **Microphone** checkboxes, **Folder** button, status line (`Ready | Ctrl+Shift+Alt+R local | Ctrl+Alt+R upload`).
- Screencast2 tray icons (`src/win/icons.rs`) with idle, recording, and uploading states in light and dark variants from `assets/tray-idle-dark.png`, `assets/tray-idle-white.png`, `assets/tray-recording-dark.png`, `assets/tray-recording-white.png`, `assets/tray-uploading-dark.png`, and `assets/tray-uploading-white.png`; theme changes are watched via the registry.
- App icon `assets/app.ico` applied to the floating bar (`WM_SETICON`).
- Tray behavior: **left-click toggles the floating bar**, **right-click opens the full Screencast2 menu** (`Shell_NotifyIconW` callback in `src/win/ui.rs`).
- Full tray menu: 4 upload screenshot actions, 4 local + clipboard screenshot actions, 4 upload recording actions, 4 private local recording actions, **Discard Recording (Delete)** and **Restart Recording** while recording, **Computer Audio** and **Microphone** check toggles, **Show/Hide Control Bar**, **Open Recordings Folder**, **Open Screenshots Folder**, **Screencast2 Admin** (`https://screencast2.com/admin`), **Settings (config.toml)**, hotkey-conflict warnings, and **Quit**.
- **12 global hotkeys** via `RegisterHotKey` from `HOTKEY_SPECS` in `src/domain.rs`: 6 under `Ctrl+Alt` deliver to Screencast2 upload, 6 under `Ctrl+Shift+Alt` deliver privately to local disk (+ clipboard for screenshots) and never upload.
- **Discard** (`discard_recording` in `src/win/ui.rs`) stops the encoder, deletes the in-progress output file, and never uploads. **Restart** stops, deletes, and immediately starts a new recording with the same target and delivery mode.
- Self-exclusion from capture with `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` so the bar does not appear in recordings; start/stop chimes in `src/win/sound.rs`.
- Single-instance mutex (`Global\VideoRecorder_Screencast2_SingleInstance`) prevents duplicate tray icons.

## How to get to it (user POV)

1. Launch `video-recorder.exe` with no arguments; the tray icon appears (the floating bar starts hidden until toggled or shown via menu). Left-click the tray icon to show/hide the floating bar; right-click for the full menu.
2. Click **Record Local** / **Record Upload** in the floating bar, or pick any recording/screenshot item from the tray menu.
3. Use the global hotkeys anywhere in Windows:

| Shortcut | Action | Delivery |
|---|---|---|
| `Ctrl+Alt+S` | Screenshot: full screen | Screencast2 upload |
| `Ctrl+Alt+D` | Screenshot: region | Screencast2 upload |
| `Ctrl+Alt+A` | Screenshot: active window | Screencast2 upload |
| `Ctrl+Alt+W` | Screenshot: work area (no taskbar) | Screencast2 upload |
| `Ctrl+Alt+R` | Start/stop recording: full screen | Screencast2 upload |
| `Ctrl+Alt+T` | Start/stop recording: active window | Screencast2 upload |
| `Ctrl+Shift+Alt+S` | Screenshot: full screen | Private local save + clipboard |
| `Ctrl+Shift+Alt+D` | Screenshot: region | Private local save + clipboard |
| `Ctrl+Shift+Alt+A` | Screenshot: active window | Private local save + clipboard |
| `Ctrl+Shift+Alt+W` | Screenshot: work area (no taskbar) | Private local save + clipboard |
| `Ctrl+Shift+Alt+R` | Start/stop recording: full screen | Private local save (never uploaded) |
| `Ctrl+Shift+Alt+Y` | Start/stop recording: active window | Private local save (never uploaded) |

4. While recording, right-click the tray icon and choose **Discard Recording (Delete)** to throw it away, **Restart Recording** to start over, or **Show/Hide Control Bar** to bring the bar back.
5. Close on the floating bar hides it to the tray; use the tray **Quit** item to exit.

## Driving it with windows-latest CI / Windows 11

- GitHub Actions `windows-latest` is non-interactive, so CI cannot click the tray icon or press a global hotkey. CI proves the GUI compiles and links (`cargo build --release`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`), exercises the recording pipeline through the three headless MP4 E2E cases, exercises WIC PNG encoding via `--verify-png`, and checks binary size `< 2 MB` in `.github/workflows/ci.yml`.
- Unit tests in `src/domain.rs` assert there are exactly 12 unique hotkey combinations, 6 upload and 6 local, with `Ctrl+Alt` vs `Ctrl+Shift+Alt` modifier sets and no `LocalOnly` hotkey allowed to upload.
- On a real Windows 11 desktop, drive it manually:
  1. Launch `video-recorder.exe`; confirm the Screencast2 tray icon appears and the floating bar toggles on left-click.
  2. Right-click for the full menu and confirm all listed items, check states for Computer Audio/Microphone, and **Settings (config.toml)** opens `%LOCALAPPDATA%\screencast2-go\config.toml` in Notepad.
  3. Press each of the 12 shortcuts and confirm the delivery mode: upload hotkeys copy a Screencast2 URL and open the browser; local hotkeys save files under `Videos\Screencast2` or `Pictures\Screenshots` and screenshots also copy to clipboard.
  4. Start a recording, apply **Restart Recording**, then **Discard Recording (Delete)** and confirm no `.mp4` remains.
  5. Start a recording and confirm the floating bar is excluded from the captured video (`WDA_EXCLUDEFROMCAPTURE`).

## Gotchas

- The tray menu text labels for `Ctrl+Alt+D/A/W` (`No Taskbar`, `Region`, `Window`) disagree with the actual registered actions in `HOTKEY_SPECS` (`D` = Region, `A` = Active window, `W` = Work area). The table above follows `HOTKEY_SPECS` in `src/domain.rs`, which is what executes.
- `RegisterHotKey` can fail when another app owns a combination; the hotkey is skipped and the tray menu shows `! Hotkey busy: <label>` as a disabled item. The button and tray actions still work.
- Upload hotkeys fail fast with a status message when `config.toml` lacks a valid `upload_secret`.
- Discard/Restart only work while a recording is active; they are absent from the menu otherwise.
- The hotkey and tray message loop only run in GUI mode (no `--headless`); headless CI cannot substitute for manual interactive verification here.
- `WDA_EXCLUDEFROMCAPTURE` is best-effort; older Windows builds or capture APIs may ignore it.
- Run GUI checks in an interactive desktop session with access to the display and audio devices; GitHub Actions `windows-latest` runners do not provide a real desktop for these interactions.
- Never run local `cargo`/`rustc` builds on the shared VPS; use CI or a Windows 11 machine.
