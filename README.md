# Screencast2 Recorder

A Windows 11 screen recorder and screenshot tool with Screencast2 parity. Records video, takes screenshots in four modes, and either uploads to Screencast2 or saves privately on your PC.

## Quickstart (Windows 11)

1. Download `screencast2-recorder.exe` (or `screencast2-recorder-windows-x64.zip`) from the [GitHub Releases page](https://github.com/valentinyeo/screencast2-recorder/releases) and double-click it.
2. It sits in your Windows taskbar tray with the Screencast2 icon. **Left-click** the tray icon to show or hide the floating bar; **right-click** it to open the full menu (screenshots, recordings, Discard/Restart, audio toggles, folders, Screencast2 Admin, settings, quit).
3. Screencast2 uploads reuse your existing Screencast2 Go config at `%LOCALAPPDATA%\screencast2-go\config.toml`. If `upload_secret` is already set there, uploads work with no extra setup. Use the tray menu's **Settings (config.toml)** to edit it.

## Global shortcuts

There are 12 global shortcuts. `Ctrl+Alt` always **uploads to Screencast2**. `Ctrl+Shift+Alt` always stays **private and local** (screenshots save a file and copy it to the clipboard; recordings save a file only). Private shortcuts never upload anything.

| Shortcut | What it does | Saves to |
|---|---|---|
| `Ctrl+Alt+S` | Screenshot: full screen | Upload to Screencast2 |
| `Ctrl+Alt+D` | Screenshot: screen without taskbar (work area) | Upload to Screencast2 |
| `Ctrl+Alt+A` | Screenshot: region (drag selection) | Upload to Screencast2 |
| `Ctrl+Alt+W` | Screenshot: active window | Upload to Screencast2 |
| `Ctrl+Alt+R` | Start/stop recording: full screen | Upload to Screencast2 |
| `Ctrl+Alt+T` | Start/stop recording: active window | Upload to Screencast2 |
| `Ctrl+Shift+Alt+S` | Screenshot: full screen | Private local + clipboard |
| `Ctrl+Shift+Alt+D` | Screenshot: screen without taskbar (work area) | Private local + clipboard |
| `Ctrl+Shift+Alt+A` | Screenshot: region (drag selection) | Private local + clipboard |
| `Ctrl+Shift+Alt+W` | Screenshot: active window | Private local + clipboard |
| `Ctrl+Shift+Alt+R` | Start/stop recording: full screen | Private local (never uploaded) |
| `Ctrl+Shift+Alt+Y` | Start/stop recording: active window | Private local (never uploaded) |

## Where files go

- Private local recordings: `Videos\Screencast2\SC2-YYYYMMDD-HHMMSS.mp4` under your user profile.
- Private local screenshots: `Pictures\Screenshots\SC2-YYYYMMDD-HHMMSS.png` under your user profile (also copied to the clipboard).
- Screencast2 uploads: the URL is copied to your clipboard and opened in your browser. Recording temp files are deleted after a successful upload; a failed upload keeps the file and shows its name in the status line.
- Both folders can be changed with `local_videos_dir` and `local_screenshots_dir` in `config.toml`.

## While recording

The floating bar shows elapsed time and file size, and the tray icon changes state (idle, recording, uploading). Right-click the tray icon to **Discard Recording (Delete)** or **Restart Recording**. Closing the floating bar hides it to the tray; use **Quit** in the tray menu to exit.

## What's used for verification

- CI on `windows-latest` runs formatting, clippy, tests, a `< 2 MB` binary footprint check, three headless MP4 end-to-end checks (`VERIFY_OK`), and a Windows WIC PNG screenshot check (`--verify-png`, `VERIFY_PNG_OK`).
- Formal invariants in `formal/check_recorder_invariants.py` model the recording lifecycle (including privacy and discard) and the audio mixer.
