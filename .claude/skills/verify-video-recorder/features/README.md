# Video Recorder Feature Map

User-facing map of the Windows 11 screen recorder. Every feature is driven through the shipped `video-recorder.exe` on GitHub Actions `windows-latest` or a real Windows 11 desktop; never build Rust locally on the shared VPS.

## Sub-features

- `features/screen-recording.md` — live display capture, synthetic test pattern, timed headless recording, MP4 verification, default output path.
- `features/audio-toggles.md` — optional computer audio and microphone toggles, CLI audio flags, stereo 48 kHz mixing and AAC track creation.
- `features/tray-and-hotkey.md` — floating control bar, tray icon and menu, `Ctrl+Shift+R` global record/stop hotkey, capture exclusion.

## How to get to it (user POV)

1. Download `video-recorder.exe` from the CI artifact or GitHub Release.
2. Double-click to open the floating bar; pick a display, toggle audio if wanted, and click **Record** or press `Ctrl+Shift+R`.
3. Saved recordings land in `Videos\Recordings\recording-YYYY-MM-DD_HH-MM-SS.mp4` under the user profile.
4. For scripted checks use `video-recorder.exe --headless --test-pattern --verify` with the flags documented in `src/cli.rs`.

## Driving it with windows-latest CI / Windows 11

- CI workflow `.github/workflows/ci.yml` runs three headless E2E cases on `windows-latest` (silent, system audio, system audio + mic) and checks `VERIFY_OK`, MP4 size `> 1024` bytes, and binary size `< 2 MB`.
- On Windows 11, run the same `Start-Process -FilePath "target/release/video-recorder.exe" -ArgumentList @(...) -Wait -PassThru` commands from `.claude/skills/verify-video-recorder/SKILL.md`.
- Start with `video-recorder.exe --version`, `--help`, and `--list-displays`.

## Gotchas

- No local `cargo`/`rustc`/`clippy`/`rustfmt` on the shared VPS; all Rust builds and tests are CI-only.
- Headless mode with `--test-pattern` works on CI; real desktop capture requires an interactive Windows desktop session.
- `windows_subsystem = "windows"` means CLI E2E tests must use `Start-Process -Wait -PassThru` to observe exit codes.
- `target/`, `dist/`, `*.mp4`, and `*.log` are generated outputs and must not be committed (they are in `.gitignore`).
