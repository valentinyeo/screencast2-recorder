---
name: verify-video-recorder
description: Drive and verify the Windows 11 screen recorder (video-recorder.exe) end to end. Use when checking that recording, MP4 verification, audio toggles, tray/hotkey behavior, or release binary footprint still work on GitHub Actions windows-latest or a real Windows 11 desktop. Never run local Rust builds on the shared VPS.
---

# Verify Video Recorder

Feature map: `.claude/skills/verify-video-recorder/features/README.md`

## Launch

- **Canonical build and verification environment:** GitHub Actions `windows-latest` (workflow `.github/workflows/ci.yml`). Do **not** run `cargo`, `rustc`, `cargo fmt`, or `clippy` on the shared VPS.
- **Source entry points:** `src/main.rs` (CLI dispatch and headless runner), `src/win/mod.rs` (Win32 module root), `src/win/display.rs`, `src/win/capture.rs`, `src/win/audio.rs`, `src/win/encoder.rs`, `src/win/ui.rs`.
- **Local VPS checks (allowed):** `python3 formal/check_recorder_invariants.py` and `python3 formal/check_recorder_invariants.py --self-test-faults`.
- **Windows 11 direct use:** download `video-recorder.exe` from the `windows-build-verification` CI artifact or from the GitHub Release (`video-recorder.exe` / `video-recorder-windows-x64.zip`), then run it from an interactive desktop session for GUI checks, or from PowerShell for `--headless` checks.

```powershell
# On a Windows 11 machine or GitHub Actions windows-latest (never on the VPS)
cargo build --release
target\release\video-recorder.exe --headless --test-pattern --duration 2 --no-system-audio --no-mic --verify --out target\e2e-silent.mp4 --log-file target\e2e-silent.log
```

## Doctor

1. Confirm the latest `ci` workflow run on `windows-latest` is green:
   - `formal-and-core` on `ubuntu-latest` ran the formal checker plus `cargo fmt`, `clippy`, and tests.
   - `windows-build-and-verify` built the release binary, checked its size is `< 2 MB` (`<= 2097152` bytes), and ran the three E2E recording cases.
   - Release job `release-windows` runs only on pushes to `main` or `v*` tags.
2. On a Windows machine, verify prerequisites:
   ```powershell
   Test-Path .\video-recorder.exe
   .\video-recorder.exe --version
   .\video-recorder.exe --list-displays
   ```
3. If the E2E step fails, read the uploaded `target/e2e-*.log` files and the failing MP4 size from the workflow artifact before rerunning. The log must contain the `VERIFY_OK` line emitted by `run_headless` in `src/main.rs`.
4. Confirm binary footprint from the `Check binary footprint (< 2 MB)` CI log or:
   ```powershell
   $bytes = (Get-Item .\target\release\video-recorder.exe).Length
   "{0} bytes ({1:N3} MB)" -f $bytes, ($bytes / 1MB)
   if ($bytes -gt 2097152) { throw "binary exceeds 2 MB" }
   ```

## Drive

### On GitHub Actions `windows-latest` (preferred for every change)

Use the exact three cases already wired into `.github/workflows/ci.yml`:

```powershell
# Case 1: video only
Start-Process -FilePath "target/release/video-recorder.exe" -ArgumentList @(
  "--headless", "--test-pattern", "--duration", "2",
  "--no-system-audio", "--no-mic", "--verify",
  "--out", "target/e2e-silent.mp4", "--log-file", "target/e2e-silent.log"
) -Wait -PassThru

# Case 2: video + computer audio
Start-Process -FilePath "target/release/video-recorder.exe" -ArgumentList @(
  "--headless", "--test-pattern", "--duration", "2",
  "--system-audio", "--no-mic", "--verify",
  "--out", "target/e2e-system.mp4", "--log-file", "target/e2e-system.log"
) -Wait -PassThru

# Case 3: video + computer audio + microphone
Start-Process -FilePath "target/release/video-recorder.exe" -ArgumentList @(
  "--headless", "--test-pattern", "--duration", "2",
  "--system-audio", "--mic", "--verify",
  "--out", "target/e2e-both.mp4", "--log-file", "target/e2e-both.log"
) -Wait -PassThru
```

`Start-Process -Wait -PassThru` is required because `src/main.rs` sets `windows_subsystem = "windows"` on Windows; direct shell invocation returns before the process exits and can lose the exit code.

### On a real Windows 11 desktop

1. Launch `video-recorder.exe` with no arguments to open the floating control bar (`src/win/ui.rs`).
2. Toggle **Computer audio** / **Microphone** (both off by default), pick a display, then record with the button or `Ctrl+Shift+R`.
3. For headless verification, run the three PowerShell commands above with `--test-pattern`; for real screen capture omit `--test-pattern` and optionally pass `--display <index>`.
4. Check the output file exists and is larger than 1024 bytes, and the log contains `VERIFY_OK`.

## Evidence

- CI artifact `windows-build-verification`: `video-recorder.exe` and `target/e2e-*.log`.
- Each E2E log must contain `VERIFY_OK video_frames=... audio_samples=...` from the MP4 decode/inspect path (`src/mp4_check.rs`, `src/win/encoder.rs`).
- Each recorded `.mp4` must be `> 1024` bytes; video-only, system-audio, and both-audio cases must all succeed with exit code `0`.
- Binary footprint evidence: `video-recorder.exe` size printed in KB/MB and asserted `<= 2097152` bytes (`< 2 MB`).
- Formal evidence: `FORMAL_CHECK_OK` and `SELF_TEST_FAULTS_OK` from `python3 formal/check_recorder_invariants.py` and its `--self-test-faults` run.
- For manual Windows 11 checks, save a screenshot/log of the floating bar, tray menu, and hotkey toggling a recording.

## Cleanup

- Close the running GUI or stop any active recording before deleting files.
- Remove local verification outputs when done:
  ```powershell
  Remove-Item -Force -ErrorAction SilentlyContinue target\e2e-*.mp4, target\e2e-*.log, dist\*
  ```
- Remove downloaded release artifacts (`video-recorder.exe`, `video-recorder-windows-x64.zip`) from `Downloads` if only testing.
- Do not commit generated `.mp4`, `.log`, `target/`, or `dist/` files; they are covered by `.gitignore`.

## Helpers

- Feature map and per-feature drive recipes:
  - `.claude/skills/verify-video-recorder/features/README.md`
  - `.claude/skills/verify-video-recorder/features/screen-recording.md`
  - `.claude/skills/verify-video-recorder/features/audio-toggles.md`
  - `.claude/skills/verify-video-recorder/features/tray-and-hotkey.md`
- Formal verification skill: `.claude/skills/formal-verify-recorder/SKILL.md`
- Workflow file: `.github/workflows/ci.yml`
- CLI parser tests and flags: `src/cli.rs`
- MP4 structure checks: `src/mp4_check.rs`
