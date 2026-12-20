# Screen Recording

Record the user's live Windows 11 display, or the built-in synthetic test pattern, to a local `.mp4` file.

## Sub-features

- Display enumeration (`--list-displays`) and display selection (`--display <index>`).
- Live desktop capture through `src/win/display.rs` and `src/win/capture.rs`.
- Synthetic test pattern via `--test-pattern` for deterministic CI verification.
- Headless timed recording (`--headless --duration <secs> --out <path>`).
- MP4 verification (`--verify`) through `src/mp4_check.rs` and `src/win/encoder.rs`, logging `VERIFY_OK`.
- Default output path under `Videos\Recordings\recording-YYYY-MM-DD_HH-MM-SS.mp4`.
- Windows Media Foundation H.264/MP4 encoding via `src/win/encoder.rs`.

## How to get to it (user POV)

1. Double-click `video-recorder.exe`; the floating control bar appears (`src/win/ui.rs`).
2. Choose the display from the dropdown (defaults to the primary display, index `0`).
3. Click **Record** or press `Ctrl+Shift+R`; click **Stop** or press `Ctrl+Shift+R` again.
4. The `.mp4` is written to `Videos\Recordings\` under your user profile, or to the path you chose.

For an automated check, run from PowerShell on Windows:

```powershell
.\video-recorder.exe --list-displays
.\video-recorder.exe --headless --test-pattern --duration 2 --no-system-audio --no-mic --verify --out target\e2e-silent.mp4 --log-file target\e2e-silent.log
```

## Driving it with windows-latest CI / Windows 11

- CI job `windows-build-and-verify` in `.github/workflows/ci.yml` runs `cargo build --release`, asserts `target/release/video-recorder.exe` is `<= 2097152` bytes (`< 2 MB`), then runs the headless silent case above with `Start-Process -Wait -PassThru`.
- Assertions: process `ExitCode -eq 0`, `target\e2e-silent.mp4` exists with `Length -gt 1024`, log contains `VERIFY_OK`.
- On Windows 11 with a real desktop, omit `--test-pattern` and optionally pass `--display <index>`; confirm the MP4 plays and the log contains `VERIFY_OK` when `--verify` is supplied.
- Test-pattern recording uses `SyntheticFrameSource` in `src/pipeline.rs` (640x360) so it works without an interactive desktop.

## Gotchas

- `src/main.rs` uses `#![cfg_attr(windows, windows_subsystem = "windows")]`; in PowerShell use `Start-Process -FilePath ... -ArgumentList @(...) -Wait -PassThru` to reliably capture the exit code.
- `--headless` options require `--headless`; `--duration` must be greater than zero; `--fps` must be `1..=120` (parsed in `src/cli.rs`).
- Without `--test-pattern`, capture needs a live desktop session; CI `windows-latest` uses `--test-pattern`.
- Frames are rounded down to even dimensions (`Dimensions::even_from` in `src/domain.rs`) before encoding.
- The release binary footprint is guarded at `< 2 MB`; adding heavy dependencies or debug symbols will fail the CI footprint step.
