# Tray and Hotkey

Control recording from a compact floating bar, the Windows system tray, or a global `Ctrl+Shift+R` hotkey.

## Sub-features

- Topmost floating control bar (`WS_EX_TOPMOST`, dark title bar) implemented in `src/win/ui.rs`.
- Display selector, Record/Stop button, **Computer audio** and **Microphone** checkboxes.
- System tray icon with Show / Open Folder / Exit menu (`Shell_NotifyIconW`, popup menu).
- Global record/stop hotkey `Ctrl+Shift+R` via `RegisterHotKey` in `src/win/ui.rs`.
- Self-exclusion from capture with `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` so the bar does not appear in recordings.

## How to get to it (user POV)

1. Launch `video-recorder.exe` with no arguments; the floating bar appears and adds a tray icon.
2. Click the tray icon with the left button to toggle recording, or right-click it for **Toggle Recording**, **Open Folder**, **Show**, and **Exit**.
3. Press `Ctrl+Shift+R` anywhere in Windows to start/stop a recording.
4. Clicking the bar's close button minimizes/hides to tray instead of quitting; use the tray **Exit** item to terminate.

## Driving it with windows-latest CI / Windows 11

- GitHub Actions `windows-latest` is non-interactive, so CI cannot click the tray icon or press a global hotkey. CI proves the GUI compiles and links (`cargo build --release`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`) and exercises the same recording pipeline through the headless E2E cases in `.github/workflows/ci.yml`.
- On a real Windows 11 desktop, drive it manually:
  1. Launch `video-recorder.exe`; confirm the topmost bar and tray icon appear.
  2. Hover/inspect the tray icon tooltip, right-click for the menu, and click **Show** / **Open Folder**.
  3. Press `Ctrl+Shift+R`, confirm the status changes to recording, press `Ctrl+Shift+R` again, then confirm a new `.mp4` exists in `Videos\Recordings\`.
  4. Start a recording and confirm the floating bar is excluded from the captured video (`WDA_EXCLUDEFROMCAPTURE`).
- Also validate CLI/release wiring with `video-recorder.exe --version`, `--help`, and the headless E2E runs from `.claude/skills/verify-video-recorder/SKILL.md`.

## Gotchas

- `RegisterHotKey` can fail if another app already owns `Ctrl+Shift+R`; the UI should start recording via the button/tray even when registration returns an error.
- The hotkey and tray message loop only run in GUI mode (no `--headless`); headless CI cannot substitute for manual interactive verification here.
- `WDA_EXCLUDEFROMCAPTURE` is best-effort; older Windows builds or capture APIs may ignore it.
- The tray icon uses `NIM_ADD`/`NIM_DELETE` and must be cleaned up on exit to avoid a ghost icon until hover.
- Run GUI checks in an interactive desktop session with access to the display and audio devices; GitHub Actions `windows-latest` runners do not provide a real desktop for these interactions.
- Never run local `cargo`/`rustc` builds on the shared VPS; use CI or a Windows 11 machine.
