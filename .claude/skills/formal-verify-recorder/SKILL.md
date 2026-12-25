---
name: formal-verify-recorder
description: Model-check the Windows Screencast2 Recorder's RecorderState lifecycle (including LocalOnly privacy and Discard) and AudioMixer clock, buffer, silence-gap, and overflow invariants using the pure Python 3 BFS checker formal/check_recorder_invariants.py. Use when changing src/domain.rs, src/mixer.rs, or src/pipeline.rs, when reviewing formal verification evidence, or when interpreting a formal checker failure.
---

# Formal Verification: Screencast2 Recorder

Exhaustive bounded model checking for the recorder's core state machine and audio mixer, implemented as a pure Python 3 stdlib BFS checker. No cargo, no third-party Python packages, and no local Rust builds on the shared VPS.

## Covered source (synced to commit `ecabd16`)

The Rust model mirrors these files at commit `ecabd16` (branch `feat/screencast2-parity`):

- `src/domain.rs` — `RecorderState` (`Idle`, `Recording`, `Stopping`, `Failed`), `RecorderEvent` (`Start`, `Stop`, `Discard`, `CaptureError`, `EncoderFinalized`, `Reset`), `DeliveryMode` (`UploadToScreencast2`, `LocalOnly`), `AudioConfig` (`Silent`, `MicOnly`, `SystemOnly`, `MicAndSystem`), and transitions.
- `src/mixer.rs` — `AudioMixer`, `push_capped`, `pop_mixed_tick_i16`, `to_i16`, and constants (`AUDIO_SAMPLE_RATE = 48_000`, `AUDIO_CHANNELS = 2`, `TICK_FRAMES = 960`, `TICK_SAMPLES = 1_920`, `TICK_DURATION_HNS = 200_000`, `MAX_BUFFER_SAMPLES = 11_520`).
- `src/pipeline.rs` — the same tick/Hz constants and how the mixer is driven per tick in the encoder pipeline.

## Tool

- **Checker:** `formal/check_recorder_invariants.py` (executable, pure Python 3 stdlib).
- **Model 1 (`RecorderState` lifecycle, delivery and privacy):** exhaustive BFS over all reachable `(phase, encoder_open, samples_after_finalize, delivery, uploaded)` states using the six lifecycle events (`Start`, `Stop`, `Discard`, `CaptureError`, `EncoderFinalized`, `Reset`) plus an auxiliary sample-write admission check, starting from both `Upload` and `LocalOnly` idle states. Verifies:
  1. Encoder open only in `Recording` or `Stopping`, never leaked in `Idle` or `Failed`.
  2. Samples are never written after `EncoderFinalized` or while `Idle`/`Failed`.
  3. Every reachable `Failed` state returns to `Idle` via `Reset`.
  4. Every reachable `Recording` state reaches clean `Idle` via `Stop -> EncoderFinalized`, and finalizing an `Upload` session sets `uploaded=True` while `LocalOnly` leaves it `False`.
  5. **`LocalOnly` privacy invariant:** a `LocalOnly` session never reaches `uploaded=True` in any phase; only `UploadToScreencast2` may upload on finalize (mirrors `DeliveryMode::may_upload` in `src/domain.rs`).
  6. **`Discard` invariant:** `Discard` from `Recording` or `Stopping` returns to `Idle`, closes the encoder immediately, leaves the upload flag unchanged (never uploads), and is rejected in all other phases. In the GUI (`src/win/ui.rs`) this corresponds to stopping the encoder and deleting the temporary file.
- **Model 2 (`AudioMixer` clock and mix invariants):** exhaustive BFS over a 6-tick horizon across all 4 `AudioConfig` modes and all 25 pairs of bounded arrival patterns (0, half-tick, full-tick, 2x burst, 8x overflow). Verifies:
  1. Every emitted tick has exact length `1920` stereo `i16` samples (`TICK_SAMPLES`).
  2. Timestamps advance strictly monotonically by `200_000` Hns per tick.
  3. Internal buffer lengths stay `<= MAX_BUFFER_SAMPLES` (`11_520`) and stereo-aligned (even).
  4. Mixed output stays within `[-32768, 32767]` with zero overflow, including simultaneous full-scale `+1.0 + +1.0` mic/system input soft-limited by `tanh`.
- **Fault self-test (`--self-test-faults`):** injects Fault A (`EncoderFinalized` leaves encoder open), Fault B (uncapped mixer buffer / missing silence pad), and **Fault C** (`LocalOnly` session sets `uploaded=True`, both on `Discard` and on `EncoderFinalized`), asserting the checker detects each fault, then exits `0` with `SELF_TEST_FAULTS_OK`.

## Bounds and scope

- **Bounded, not unbounded proof:** lifecycle BFS explores the full finite state space (4 phases x open flag x post-finalize flag x 2 delivery modes x uploaded flag); mixer BFS is bounded to 6 ticks, 4 audio modes, and 5 arrival patterns per source (25 pairs per tick). Input sample values are uniform full-scale `+1.0` in the exhaustive BFS, plus an explicit full-scale soft-limit check.
- **In scope:** Rust state transitions, `DeliveryMode`, and `Discard` handling in `src/domain.rs`; mixer constants and buffer/clock/padding/overflow math in `src/mixer.rs`; the tick contract used by `src/pipeline.rs`.
- **Out of scope:** Windows Win32/COM/Media Foundation API behavior (`src/win/*`), real WASAPI device timing, file system failures, PNG/WIC encoding (`src/win/screenshot.rs`), MP4 container structure (`src/mp4_check.rs`), CLI parsing (`src/cli.rs`), and concurrency/thread scheduling in `src/pipeline.rs` beyond constants.

## Rerun commands

Run these on the VPS (pure Python, fast):

```sh
python3 formal/check_recorder_invariants.py
python3 formal/check_recorder_invariants.py --self-test-faults
```

A healthy run exits `0` and prints `FORMAL_CHECK_OK` for the first command and `SELF_TEST_FAULTS_OK` for the self-test. CI job `formal-and-core` in `.github/workflows/ci.yml` runs both commands on `ubuntu-latest`.

## Interpreting failures

- A lifecycle `FAIL` naming a phase and `encoder_open=True` means a transition now leaks or closes the encoder in the wrong phase; compare `recorder_transition` against `RecorderState::transition` in `src/domain.rs`.
- A lifecycle `FAIL` about `Failed`/`Recording` reachability means `Reset` or `Stop -> EncoderFinalized` no longer returns to clean `Idle`.
- A lifecycle `FAIL` about `LocalOnly` reaching `uploaded=True` means the delivery/upload gate diverged from `DeliveryMode::may_upload` in `src/domain.rs`; fix the upload guard before trusting a local recording.
- A lifecycle `FAIL` about `Discard` means discard no longer returns to `Idle` with the encoder closed and upload flag unchanged; compare `discard_recording` in `src/win/ui.rs` and the `Discard` arm in `src/domain.rs`.
- A mixer `FAIL` about tick length, timestamp delta, buffer length, or value range means the model diverged from `src/mixer.rs` constants/logic or an invariant was broken in either file.
- A self-test `MISSED` result (Fault A, Fault B, or Fault C) means the checker no longer catches an injected fault: restore detection logic before trusting the clean run.
- If the Rust source intentionally changes behavior or constants, update both the Python model in `formal/check_recorder_invariants.py` and the **Covered source (synced to commit ...)** line above to the new commit hash, then rerun both commands.
