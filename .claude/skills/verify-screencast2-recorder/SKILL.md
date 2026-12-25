---
name: verify-screencast2-recorder
description: Drive and verify the Windows 11 Screencast2-parity screen recorder (screencast2-recorder.exe) end to end. Use when checking that recording, MP4 verification, WIC PNG screenshots, private local vs Screencast2 upload, audio toggles, tray icons and 12 global hotkeys, Discard/Restart, or release binary footprint still work on GitHub Actions windows-latest or a real Windows 11 desktop. Never run local Rust builds on the shared VPS.
---

# Verify Screencast2 Recorder

Feature map: `.claude/skills/verify-screencast2-recorder/features/README.md`

## Launch

- **Canonical build and verification environment:** GitHub Actions `windows-latest` (workflow `.github/workflows/ci.yml`). Do **not** run `cargo`, `rustc`, `cargo fmt`, or `clippy` on the shared VPS.
- **Source entry points:** `src/main.rs` (CLI dispatch, headless runner, `--verify-png`), `src/cli.rs` (flags), `src/config.rs` (config path/TOML), `src/domain.rs` (state machine, delivery modes, 12 hotkeys), `src/upload_proto.rs` (upload protocol), `src/win/mod.rs` (Win32 module root), `src/win/display.rs`, `src/win/capture.rs`, `src/win/audio.rs`, `src/win/encoder.rs`, `src/win/screenshot.rs`, `src/win/upload.rs`, `src/win/icons.rs`, `src/win/sound.rs`, `src/win/ui.rs`.
- **Local VPS checks (allowed):** `python3 formal/check_recorder_invariants.py` and `python3 formal/check_recorder_invariants.py --self-test-faults`.
- **Windows 11 direct use:** download `screencast2-recorder.exe` from the `windows-build-verification` CI artifact or from the GitHub Release (`screencast2-recorder.exe` / `screencast2-recorder-windows-x64.zip`), then run it from an interactive desktop session for GUI checks, or from PowerShell for `--headless` and `--verify-png` checks. Uploads reuse `%LOCALAPPDATA%\screencast2-go\config.toml`; private local mode never uploads.

```powershell
# On a Windows 11 machine or GitHub Actions windows-latest (never on the VPS)
cargo build --release
target\release\screencast2-recorder.exe --headless --test-pattern --duration 2 --no-system-audio --no-mic --verify --out target\e2e-silent.mp4 --log-file target\e2e-silent.log
target\release\screencast2-recorder.exe --verify-png target\e2e-shot.png --log-file target\e2e-shot.log
```

## Doctor

1. Confirm the latest `ci` workflow run on `windows-latest` is green:
   - `formal-and-core` on `ubuntu-latest` ran the formal checker plus `cargo fmt`, `clippy`, and tests.
   - `windows-build-and-verify` built the release binary, checked its size is `< 2 MB` (`<= 2097152` bytes), ran the three MP4 E2E recording cases, and ran `Verify Windows WIC PNG screenshot encoding`.
   - Release job `release-windows` runs only on pushes to `main` or `v*` tags.
2. On a Windows machine, verify prerequisites:
   ```powershell
   Test-Path .\screencast2-recorder.exe
   .\screencast2-recorder.exe --version
   .\screencast2-recorder.exe --list-displays
   ```
3. If an E2E step fails, read the uploaded `target/e2e-*.log` files and the failing MP4/PNG size from the workflow artifact before rerunning. MP4 logs must contain `VERIFY_OK`; the PNG log must contain `VERIFY_PNG_OK`.
4. Confirm binary footprint from the `Check binary footprint (< 2 MB)` CI log or:
   ```powershell
   $bytes = (Get-Item .\target\release\screencast2-recorder.exe).Length
   "{0} bytes ({1:N3} MB)" -f $bytes, ($bytes / 1MB)
   if ($bytes -gt 2097152) { throw "binary exceeds 2 MB" }
   ```

## Drive

### On GitHub Actions `windows-latest` (preferred for every change)

Use the exact three MP4 cases plus the PNG case already wired into `.github/workflows/ci.yml`:

```powershell
# Case 1: video only
Start-Process -FilePath "target/release/screencast2-recorder.exe" -ArgumentList @(
  "--headless", "--test-pattern", "--duration", "2",
  "--no-system-audio", "--no-mic", "--verify",
  "--out", "target/e2e-silent.mp4", "--log-file", "target/e2e-silent.log"
) -Wait -PassThru

# Case 2: video + computer audio
Start-Process -FilePath "target/release/screencast2-recorder.exe" -ArgumentList @(
  "--headless", "--test-pattern", "--duration", "2",
  "--system-audio", "--no-mic", "--verify",
  "--out", "target/e2e-system.mp4", "--log-file", "target/e2e-system.log"
) -Wait -PassThru

# Case 3: video + computer audio + microphone
Start-Process -FilePath "target/release/screencast2-recorder.exe" -ArgumentList @(
  "--headless", "--test-pattern", "--duration", "2",
  "--system-audio", "--mic", "--verify",
  "--out", "target/e2e-both.mp4", "--log-file", "target/e2e-both.log"
) -Wait -PassThru

# Case 4: WIC PNG screenshot encoding
Start-Process -FilePath "target/release/screencast2-recorder.exe" -ArgumentList @(
  "--verify-png", "target/e2e-shot.png", "--log-file", "target/e2e-shot.log"
) -Wait -PassThru
```

`Start-Process -Wait -PassThru` is required because `src/main.rs` sets `windows_subsystem = "windows"` on Windows; direct shell invocation returns before the process exits and can lose the exit code.

### On a real Windows 11 desktop

1. Launch `screencast2-recorder.exe` with no arguments; the Screencast2 tray icon appears. Left-click toggles the floating control bar (`src/win/ui.rs`), right-click opens the full menu.
2. Toggle **Computer audio** / **Microphone** (loaded from `config.toml`; defaults are computer audio on, microphone off), pick a display, then record with **Record Local** (saves to `Videos\Screencast2`, never uploads) or **Record Upload** (uploads to Screencast2 using `upload_secret` from `%LOCALAPPDATA%\screencast2-go\config.toml`).
3. Exercise all **12 global hotkeys** from `HOTKEY_SPECS` in `src/domain.rs` (table in `.claude/skills/verify-screencast2-recorder/features/tray-and-hotkey.md`):
   - `Ctrl+Alt` = upload to Screencast2: `S` full screen, `D` screen without taskbar (work area), `A` region (drag selection), `W` active window screenshots; `R` full screen, `T` active window recordings.
   - `Ctrl+Shift+Alt` = private local, never uploaded: `S`, `D`, `A`, `W` screenshots (saved + clipboard); `R` full screen, `Y` active window recordings.
4. While recording, use the tray menu **Discard Recording (Delete)** to stop, discard, and delete the output, or **Restart Recording** to stop and immediately start a new recording with the same target and delivery mode.
5. For headless verification, run the four PowerShell commands above with `--test-pattern`; for real screen capture omit `--test-pattern` and optionally pass `--display <index>`.
6. Check MP4 output files exist and are larger than 1024 bytes with `VERIFY_OK` in the log; check the PNG output exists, is larger than 256 bytes, and has `VERIFY_PNG_OK` in the log.

## Evidence

- CI artifact `windows-build-verification`: `screencast2-recorder.exe` and `target/e2e-*.log` (including `target/e2e-shot.log`).
- Each MP4 E2E log must contain `VERIFY_OK video_frames=... audio_samples=...` from the MP4 decode/inspect path (`src/mp4_check.rs`, `src/win/encoder.rs`).
- Each recorded `.mp4` must be `> 1024` bytes; video-only, system-audio, and both-audio cases must all succeed with exit code `0`.
- PNG E2E must exit `0`, produce `target/e2e-shot.png` larger than 256 bytes with a valid PNG signature, and log `VERIFY_PNG_OK bytes=...` from `run_verify_png` in `src/main.rs`.
- Binary footprint evidence: `screencast2-recorder.exe` size printed in KB/MB and asserted `<= 2097152` bytes (`< 2 MB`).
- Formal evidence: `FORMAL_CHECK_OK` and `SELF_TEST_FAULTS_OK` from `python3 formal/check_recorder_invariants.py` and its `--self-test-faults` run, including the LocalOnly privacy and Discard invariants and Fault C detection.
- For manual Windows 11 checks, save a screenshot/log of the floating bar, tray menu, icons, 12 hotkeys toggling recordings/screenshots, and Discard/Restart.

## Cleanup

- Close the running GUI or stop any active recording before deleting files.
- Remove local verification outputs when done:
  ```powershell
  Remove-Item -Force -ErrorAction SilentlyContinue target\e2e-*.mp4, target\e2e-*.png, target\e2e-*.log, dist\*
  ```
- Remove downloaded release artifacts (`screencast2-recorder.exe`, `screencast2-recorder-windows-x64.zip`) from `Downloads` if only testing.
- Do not commit generated `.mp4`, `.png` under `target/`, `.log`, `target/`, or `dist/` files; they are covered by `.gitignore`.

## Helpers

- Feature map and per-feature drive recipes:
  - `.claude/skills/verify-screencast2-recorder/features/README.md`
  - `.claude/skills/verify-screencast2-recorder/features/screen-recording.md`
  - `.claude/skills/verify-screencast2-recorder/features/audio-toggles.md`
  - `.claude/skills/verify-screencast2-recorder/features/screenshots-and-upload.md`
  - `.claude/skills/verify-screencast2-recorder/features/tray-and-hotkey.md`
- Formal verification skill: `.claude/skills/formal-verify-recorder/SKILL.md`
- Workflow file: `.github/workflows/ci.yml`
- CLI parser tests and flags: `src/cli.rs`
- Config loading/saving and paths: `src/config.rs`
- Upload protocol helpers: `src/upload_proto.rs`
- State machine, delivery modes, and hotkey table: `src/domain.rs`
- Tray UI, menu, hotkey registration, screenshots and upload orchestration: `src/win/ui.rs`, `src/win/screenshot.rs`, `src/win/upload.rs`, `src/win/icons.rs`
- MP4 structure checks: `src/mp4_check.rs`
