# Screencast2 Recorder Feature Map

User-facing map of the Windows 11 Screencast2-parity screen recorder. Every feature is driven through the shipped `screencast2-recorder.exe` on GitHub Actions `windows-latest` or a real Windows 11 desktop; never build Rust locally on the shared VPS.

## Sub-features

- `features/screen-recording.md` — live display/active-window capture, synthetic test pattern, timed headless recording, MP4 verification, local recordings folder.
- `features/audio-toggles.md` — computer audio and microphone toggles, CLI audio flags, stereo 48 kHz mixing and AAC track creation.
- `features/screenshots-and-upload.md` — four screenshot modes (full, work area/no taskbar, active window, region), WIC PNG encoding, private local save + clipboard, Screencast2 cloud upload via `config.toml` secret, `--verify-png` in CI.
- `features/tray-and-hotkey.md` — Screencast2 tray icons and full tray menu, floating control bar, all 12 global hotkeys, private local vs upload delivery, Discard/Restart, capture exclusion.

## How to get to it (user POV)

1. Download `screencast2-recorder.exe` from the CI artifact or GitHub Release.
2. Double-click to run; it sits in the Windows taskbar tray with the Screencast2 icon. Left-click toggles the floating bar, right-click opens the full menu (screenshots, recordings, Discard/Restart, audio toggles, folders, Screencast2 Admin, settings, quit).
3. Uploads reuse `%LOCALAPPDATA%\screencast2-go\config.toml` (`upload_secret` under `[cloudflare]`, default `api_base_url = "https://screencast2.com"`).
4. Private local recordings land in `Videos\Screencast2\SC2-YYYYMMDD-HHMMSS.mp4`; private local screenshots land in `Pictures\Screenshots\SC2-YYYYMMDD-HHMMSS.png` plus clipboard.
5. For scripted checks use `screencast2-recorder.exe --headless --test-pattern --verify` or `--verify-png <path>` with the flags documented in `src/cli.rs`.

## Driving it with windows-latest CI / Windows 11

- CI workflow `.github/workflows/ci.yml` runs four E2E cases on `windows-latest`: three headless MP4 cases (silent, system audio, system audio + mic) asserting `VERIFY_OK` and MP4 size `> 1024` bytes, then `Verify Windows WIC PNG screenshot encoding` (`--verify-png`, `VERIFY_PNG_OK`, PNG size `> 256` bytes). It also checks binary size `< 2 MB`.
- On Windows 11, run the same `Start-Process -FilePath "target/release/screencast2-recorder.exe" -ArgumentList @(...) -Wait -PassThru` commands from `.claude/skills/verify-screencast2-recorder/SKILL.md`.
- Start with `screencast2-recorder.exe --version`, `--help`, and `--list-displays`.

## Gotchas

- No local `cargo`/`rustc`/`clippy`/`rustfmt` on the shared VPS; all Rust builds and tests are CI-only.
- Headless mode with `--test-pattern` works on CI; real desktop capture requires an interactive Windows desktop session.
- `windows_subsystem = "windows"` means CLI E2E tests must use `Start-Process -Wait -PassThru` to observe exit codes.
- Uploads require a real `upload_secret` in config; never exercise live Screencast2 uploads from CI.
- `target/`, `dist/`, `*.mp4`, and `*.log` are generated outputs and must not be committed (they are in `.gitignore`).
