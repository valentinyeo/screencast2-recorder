# Audio Toggles

Optionally record computer audio and/or microphone audio alongside video. Toggles live in the floating bar and tray menu, and persist to `config.toml`.

## Sub-features

- **Computer audio** checkbox in the floating bar and tray menu item, or `--system-audio` / `--no-system-audio` CLI flags. GUI default comes from `system_audio` in `%LOCALAPPDATA%\screencast2-go\config.toml` (`true` when no config exists, per `AppConfig::default` in `src/config.rs`).
- **Microphone** checkbox and tray menu item, or `--mic` / `--no-mic` CLI flags (`mic_audio` defaults to `false`). Headless CLI flags default to off unless passed (`HeadlessArgs::default` in `src/cli.rs`).
- Four `AudioConfig` modes in `src/domain.rs`: `Silent`, `MicOnly`, `SystemOnly`, `MicAndSystem`.
- 48 kHz stereo mixing in 20 ms ticks (960 frames / 1920 i16 samples) with capped buffers in `src/mixer.rs`.
- WASAPI capture in `src/win/audio.rs`; synthetic tone source with `--test-pattern`.
- Soft-limited simultaneous mix (`tanh(system + mic)`) to avoid overflow, and AAC track only when at least one audio source is enabled.
- Start/stop chimes (`src/win/sound.rs`).

## How to get to it (user POV)

1. Launch `screencast2-recorder.exe`; left-click the tray icon to toggle the floating bar or right-click for the tray menu.
2. Check **Computer audio** and/or **Microphone** in the bar (or toggle them in the tray menu). Changes save to `config.toml` and are shown with checkmarks in the menu.
3. Click **Record Local** / **Record Upload** or use a recording hotkey (`Ctrl+Alt+R`, `Ctrl+Alt+T`, `Ctrl+Shift+Alt+R`, `Ctrl+Shift+Alt+Y`); stop to finalize the `.mp4` with the selected audio tracks.

From the CLI/headless path:

```powershell
# Computer audio only
.\screencast2-recorder.exe --headless --test-pattern --duration 2 --system-audio --no-mic --verify --out target\e2e-system.mp4 --log-file target\e2e-system.log

# Computer audio + microphone
.\screencast2-recorder.exe --headless --test-pattern --duration 2 --system-audio --mic --verify --out target\e2e-both.mp4 --log-file target\e2e-both.log
```

## Driving it with windows-latest CI / Windows 11

- CI job `windows-build-and-verify` runs both cases above plus the silent case, using `Start-Process -Wait -PassThru`.
- For each case CI checks: exit code `0`, output `.mp4` exists with `Length -gt 1024`, and the log contains `VERIFY_OK`.
- `run_headless` in `src/main.rs` checks that `has_aac` matches `audio.has_any()`, and `verify_mp4_decode` in `src/win/encoder.rs` reports decoded audio samples.
- On Windows 11, test with real hardware by omitting `--test-pattern`; observe the log's `audio_packets` counter and confirm the resulting MP4 has audio in a player. Toggle the checkboxes in the bar and confirm `config.toml` updates.
- Unit tests in `src/mixer.rs` cover tick constants, mono duplication, resampling, buffer capping, soft limiting, and mic/system isolation.

## Gotchas

- GUI defaults come from `config.toml` (`system_audio = true`, `mic_audio = false` when missing); headless `--headless` defaults to both off unless `--system-audio` / `--mic` are passed.
- Later CLI flags win: `--system-audio --no-system-audio --mic --no-mic` resolves to `Silent` (`src/cli.rs` tests).
- Audio buffers are capped at `MAX_BUFFER_SAMPLES` (11520 stereo samples, 6 ticks); oldest samples are dropped on overflow while preserving stereo pairs.
- Mixer ticks are fixed at 1920 i16 samples with 200,000 Hns (20 ms) timestamps; silence padding fills short/empty buffers.
- `--test-pattern` uses `SyntheticAudioSource` tones instead of WASAPI hardware, so it runs reliably on CI.
- Never run local `cargo`/`rustc` builds on the shared VPS; verify through CI or a Windows 11 machine.
