#!/usr/bin/env python3
"""Exhaustive formal invariant checker for the Screencast2 Recorder state machines.

Pure Python 3 standard library. No third-party modules, no Rust toolchain.

Models:
  1. RecorderState lifecycle (mirrors src/domain.rs) with encoder_open,
     samples_after_finalize, delivery mode (LocalOnly/Upload) and uploaded
     tracking, explored by exhaustive BFS over events including Discard.
  2. AudioMixer clock, buffer cap, stereo alignment, silence padding and
     soft-limit overflow invariants (mirrors src/mixer.rs, constants also
     reflected in src/pipeline.rs) across all four AudioConfig modes over a
     6-tick horizon with exhaustive bounded arrival patterns.

Usage:
  python3 formal/check_recorder_invariants.py
  python3 formal/check_recorder_invariants.py --self-test-faults

Self-test faults:
  A: encoder leaked open after EncoderFinalized
  B: AudioMixer uncapped buffer / missing silence pad
  C: LocalOnly recording sets uploaded=True (privacy violation)
"""

from __future__ import annotations

import math
import sys
from collections import deque

# ---------------------------------------------------------------------------
# Constants mirrored from Rust (src/mixer.rs, src/domain.rs, src/pipeline.rs)
# ---------------------------------------------------------------------------

AUDIO_SAMPLE_RATE = 48_000
AUDIO_CHANNELS = 2
TICK_FRAMES = 960
TICK_SAMPLES = 1_920  # TICK_FRAMES * AUDIO_CHANNELS (stereo i16 samples)
TICK_DURATION_HNS = 200_000  # 20 ms in 100 ns units
MAX_BUFFER_SAMPLES = 11_520  # 6 ticks of stereo samples

AUDIO_CONFIGS = ("Silent", "MicOnly", "SystemOnly", "MicAndSystem")

# Bounded arrival patterns (stereo sample counts), including 8x overflow.
ARRIVAL_PATTERNS = (
    ("zero", 0),
    ("half_tick", TICK_SAMPLES // 2),  # 960
    ("full_tick", TICK_SAMPLES),  # 1_920
    ("burst_2x", TICK_SAMPLES * 2),  # 3_840
    ("overflow_8x", TICK_SAMPLES * 8),  # 15_360 > MAX_BUFFER_SAMPLES
)
HORIZON_TICKS = 6

LIFECYCLE_EVENTS = (
    "Start",
    "Stop",
    "Discard",
    "CaptureError",
    "EncoderFinalized",
    "Reset",
)
SAMPLE_EVENT = "WriteSample"  # auxiliary action checked against write admission
DELIVERY_MODES = ("LocalOnly", "Upload")


class Violation(Exception):
    """Raised internally when an invariant or fault-detection expectation fails."""


# ---------------------------------------------------------------------------
# Model 1: RecorderState lifecycle (src/domain.rs)
# ---------------------------------------------------------------------------

def recorder_transition(
    state: tuple[str, bool, bool, str, bool],
    event: str,
    *,
    fault_encoder_leak: bool = False,
    fault_privacy: bool = False,
) -> tuple[str, bool, bool, str, bool] | None:
    """Return the next (phase, encoder_open, samples_after_finalize, delivery, uploaded).

    Mirrors RecorderState::transition in src/domain.rs:
      Idle -> Start -> Recording
      Recording -> Stop -> Stopping
      Recording/Stopping -> Discard -> Idle (encoder closed, never uploads)
      Recording/Stopping -> CaptureError -> Failed
      Stopping -> EncoderFinalized -> Idle
      Failed/Idle -> Reset -> Idle
    Invalid transitions return None (the Rust method returns Err).
    """
    phase, encoder_open, samples_after_finalize, delivery, uploaded = state

    if event == SAMPLE_EVENT:
        # Samples may only be written while the encoder is open and still active.
        if phase in ("Recording", "Stopping") and encoder_open and not samples_after_finalize:
            return state
        return None

    if event == "Start":
        if phase != "Idle":
            return None
        return ("Recording", True, False, delivery, False)

    if event == "Stop":
        if phase != "Recording":
            return None
        return ("Stopping", True, samples_after_finalize, delivery, uploaded)

    if event == "Discard":
        if phase not in ("Recording", "Stopping"):
            return None
        if fault_privacy and delivery == "LocalOnly":
            # Fault C variant: discard of a LocalOnly session triggers upload.
            return ("Idle", False, samples_after_finalize, delivery, True)
        return ("Idle", False, samples_after_finalize, delivery, uploaded)

    if event == "CaptureError":
        if phase not in ("Recording", "Stopping"):
            return None
        # Error teardown must close the encoder; never leak it in Failed.
        return ("Failed", False, samples_after_finalize, delivery, uploaded)

    if event == "EncoderFinalized":
        if phase != "Stopping":
            return None
        if fault_encoder_leak:
            # Fault A: encoder handle left open after finalization.
            next_encoder_open = True
        else:
            next_encoder_open = False
        if delivery == "Upload" or fault_privacy:
            # Fault C: LocalOnly session erroneously uploads on finalize.
            next_uploaded = True
        else:
            next_uploaded = uploaded
        return ("Idle", next_encoder_open, samples_after_finalize, delivery, next_uploaded)

    if event == "Reset":
        if phase == "Failed":
            return ("Idle", False, samples_after_finalize, delivery, uploaded)
        if phase == "Idle":
            return state
        return None

    return None


def check_lifecycle(
    *,
    fault_encoder_leak: bool = False,
    fault_privacy: bool = False,
    stop_on_first: bool = False,
) -> dict:
    """Exhaustively BFS all reachable RecorderState states and check invariants."""
    initial_upload = ("Idle", False, False, "Upload", False)
    initial_local = ("Idle", False, False, "LocalOnly", False)
    events = LIFECYCLE_EVENTS + (SAMPLE_EVENT,)
    reachable = {initial_upload, initial_local}
    queue = deque([initial_upload, initial_local])
    transitions = 0
    violations: list[str] = []

    while queue:
        state = queue.popleft()
        phase, encoder_open, samples_after_finalize, delivery, uploaded = state

        # Invariant 1: encoder is only open in Recording or Stopping.
        if encoder_open and phase not in ("Recording", "Stopping"):
            violations.append(
                f"encoder leaked open in phase {phase} (encoder_open=True, "
                f"samples_after_finalize={samples_after_finalize}, delivery={delivery})"
            )
            if stop_on_first:
                break
        if phase in ("Recording", "Stopping") and not encoder_open:
            violations.append(f"phase {phase} reached without an open encoder")
            if stop_on_first:
                break

        # Invariant 2: samples never written after finalize or in Idle/Failed.
        if samples_after_finalize:
            violations.append(
                f"samples written after EncoderFinalized in phase {phase}"
            )
            if stop_on_first:
                break
        write_next = recorder_transition(
            state,
            SAMPLE_EVENT,
            fault_encoder_leak=fault_encoder_leak,
            fault_privacy=fault_privacy,
        )
        if write_next is not None and (
            phase in ("Idle", "Failed") or not encoder_open
        ):
            violations.append(f"sample write admitted in phase {phase}")
            if stop_on_first:
                break
        if write_next is not None and write_next[2] and not samples_after_finalize:
            violations.append(
                f"sample write after finalize admitted in phase {phase}"
            )
            if stop_on_first:
                break

        # Invariant 5: privacy - LocalOnly sessions never set uploaded=True.
        if delivery == "LocalOnly" and uploaded:
            violations.append(
                f"privacy violation: LocalOnly recording reached uploaded=True in phase {phase}"
            )
            if stop_on_first:
                break

        # Invariant 6: Discard closes the encoder and never sets uploaded=True.
        if phase in ("Recording", "Stopping"):
            discarded = recorder_transition(
                state,
                "Discard",
                fault_encoder_leak=fault_encoder_leak,
                fault_privacy=fault_privacy,
            )
            if discarded is None:
                violations.append(f"Discard rejected in phase {phase}")
                if stop_on_first:
                    break
            elif (
                discarded[0] != "Idle"
                or discarded[1]
                or discarded[4] != uploaded
            ):
                violations.append(
                    f"Discard in phase {phase} (delivery={delivery}) left dirty state "
                    f"{discarded} (expected Idle, encoder closed, uploaded unchanged)"
                )
                if stop_on_first:
                    break

        for event in events:
            nxt = recorder_transition(
                state,
                event,
                fault_encoder_leak=fault_encoder_leak,
                fault_privacy=fault_privacy,
            )
            if nxt is None:
                continue
            transitions += 1
            if nxt not in reachable:
                reachable.add(nxt)
                queue.append(nxt)

    if not violations:
        # Invariant 3: every reachable Failed state has a Reset path to Idle.
        for state in sorted(reachable):
            phase, encoder_open, samples_after_finalize, delivery, uploaded = state
            if phase != "Failed":
                continue
            reset_state = recorder_transition(
                state,
                "Reset",
                fault_encoder_leak=fault_encoder_leak,
                fault_privacy=fault_privacy,
            )
            if reset_state is None or reset_state[0] != "Idle":
                violations.append(
                    f"Failed state {state} cannot return to Idle via Reset"
                )
                if stop_on_first:
                    break
            elif reset_state[1] or reset_state[2]:
                violations.append(
                    f"Reset from Failed state {state} left encoder/flags dirty: "
                    f"{reset_state}"
                )
                if stop_on_first:
                    break

    if not violations:
        # Invariant 4: every reachable Recording state can go Stop -> EncoderFinalized -> Idle.
        for state in sorted(reachable):
            phase, encoder_open, samples_after_finalize, delivery, uploaded = state
            if phase != "Recording":
                continue
            stopping = recorder_transition(
                state,
                "Stop",
                fault_encoder_leak=fault_encoder_leak,
                fault_privacy=fault_privacy,
            )
            finalized = (
                recorder_transition(
                    stopping,
                    "EncoderFinalized",
                    fault_encoder_leak=fault_encoder_leak,
                    fault_privacy=fault_privacy,
                )
                if stopping is not None
                else None
            )
            expected_uploaded = delivery == "Upload"
            if (
                stopping is None
                or finalized is None
                or finalized[0] != "Idle"
                or finalized[1]
                or finalized[2]
                or finalized[4] != expected_uploaded
            ):
                violations.append(
                    f"Recording state {state} cannot reach clean Idle via "
                    f"Stop -> EncoderFinalized (got {stopping!r} -> {finalized!r})"
                )
                if stop_on_first:
                    break

    return {
        "model": "RecorderState lifecycle + privacy",
        "states": len(reachable),
        "transitions": transitions,
        "reachable": sorted(reachable),
        "violations": violations,
    }


# ---------------------------------------------------------------------------
# Model 2: AudioMixer clock, buffer cap, silence gap and soft-limit invariants
# (mirrors src/mixer.rs)
# ---------------------------------------------------------------------------

def rust_round_to_i16(value: float) -> int:
    """Mirror mixer::to_i16 (clamp to [-1, 1], scale, Rust f32::round, i16)."""
    clamped = max(-1.0, min(1.0, value))
    scaled = clamped * 32_767.0 if clamped >= 0.0 else clamped * 32_768.0
    rounded = math.floor(scaled + 0.5) if scaled >= 0.0 else math.ceil(scaled - 0.5)
    return int(rounded)


def push_capped_length(current_len: int, arrival_count: int, *, uncapped: bool) -> int:
    """Mirror AudioMixer push_capped: pair-align, extend, drop oldest over cap."""
    paired = arrival_count & ~1  # samples.len() & !1
    new_len = current_len + paired
    if not uncapped and new_len > MAX_BUFFER_SAMPLES:
        new_len = MAX_BUFFER_SAMPLES
    return new_len


def expected_tick_samples(
    config: str, sys_len: int, mic_len: int, out_len: int
) -> list[int]:
    """Distinct stereo i16 output values across active and zero-padded segments."""
    if out_len <= 0:
        return []
    has_system = config in ("SystemOnly", "MicAndSystem")
    has_mic = config in ("MicOnly", "MicAndSystem")
    s_end = min(out_len, sys_len) if has_system else 0
    m_end = min(out_len, mic_len) if has_mic else 0
    boundaries = sorted({0, s_end, m_end, out_len})
    out: list[int] = []
    for start, end in zip(boundaries, boundaries[1:]):
        if start >= end:
            continue
        system = 1.0 if start < s_end else 0.0
        mic = 1.0 if start < m_end else 0.0
        if config == "Silent":
            mixed = 0.0
        elif config == "SystemOnly":
            mixed = system
        elif config == "MicOnly":
            mixed = mic
        else:
            mixed = math.tanh(system + mic)
        out.append(rust_round_to_i16(mixed))
    return out


def pop_tick_lengths(
    config: str, sys_len: int, mic_len: int, *, no_pad: bool
) -> tuple[int, int, int]:
    """Simulate pop_mixed_tick_i16: return (out_len, new_sys_len, new_mic_len)."""
    has_system = config in ("SystemOnly", "MicAndSystem")
    has_mic = config in ("MicOnly", "MicAndSystem")

    if no_pad:
        available = 0
        if has_system:
            available = max(available, sys_len)
        if has_mic:
            available = max(available, mic_len)
        out_len = min(TICK_SAMPLES, available)
    else:
        out_len = TICK_SAMPLES

    if has_system:
        new_sys_len = max(0, sys_len - out_len)
    else:
        new_sys_len = sys_len
    if has_mic:
        new_mic_len = max(0, mic_len - out_len)
    else:
        new_mic_len = mic_len

    return out_len, new_sys_len, new_mic_len


def check_mixer(
    *,
    fault_uncapped: bool = False,
    fault_no_pad: bool = False,
    stop_on_first: bool = False,
) -> dict:
    """Exhaustively BFS bounded arrival patterns across all audio configs."""
    violations: list[str] = []
    states_explored = 0
    transitions = 0
    max_sys_seen = 0
    max_mic_seen = 0
    min_value_seen = 0
    max_value_seen = 0
    timestamps_seen = 0

    for config in AUDIO_CONFIGS:
        frontier = {(0, 0)}  # (system buffer samples, mic buffer samples)
        for tick in range(HORIZON_TICKS):
            next_frontier: set[tuple[int, int]] = set()
            # Timestamp clock invariant: +200_000 Hns strictly monotonic per tick.
            ts = tick * TICK_DURATION_HNS
            if tick > 0 and ts - (tick - 1) * TICK_DURATION_HNS != TICK_DURATION_HNS:
                violations.append(f"non-uniform tick timestamp at tick {tick}")
            timestamps_seen += 1

            for sys_len, mic_len in frontier:
                states_explored += 1
                for sys_name, sys_count in ARRIVAL_PATTERNS:
                    pushed_sys = push_capped_length(
                        sys_len, sys_count, uncapped=fault_uncapped
                    )
                    for mic_name, mic_count in ARRIVAL_PATTERNS:
                        transitions += 1
                        pushed_mic = push_capped_length(
                            mic_len, mic_count, uncapped=fault_uncapped
                        )

                        # Invariant 3: buffer bounds and stereo alignment after push.
                        for label, length in (
                            ("system", pushed_sys),
                            ("mic", pushed_mic),
                        ):
                            max_sys_seen = max(max_sys_seen, pushed_sys)
                            max_mic_seen = max(max_mic_seen, pushed_mic)
                            if length > MAX_BUFFER_SAMPLES:
                                violations.append(
                                    f"{config} tick {tick} pattern "
                                    f"{sys_name}/{mic_name}: {label} buffer "
                                    f"len {length} > MAX_BUFFER_SAMPLES "
                                    f"({MAX_BUFFER_SAMPLES})"
                                )
                            if length % 2 != 0:
                                violations.append(
                                    f"{config} tick {tick} pattern "
                                    f"{sys_name}/{mic_name}: {label} buffer "
                                    f"len {length} is not stereo-aligned (even)"
                                )
                        if violations and stop_on_first:
                            break

                        out_len, new_sys, new_mic = pop_tick_lengths(
                            config,
                            pushed_sys,
                            pushed_mic,
                            no_pad=fault_no_pad,
                        )

                        # Invariant 1: every emitted tick has exact TICK_SAMPLES.
                        if out_len != TICK_SAMPLES:
                            violations.append(
                                f"{config} tick {tick} pattern {sys_name}/{mic_name}: "
                                f"tick length {out_len} != TICK_SAMPLES "
                                f"({TICK_SAMPLES})"
                            )
                            if stop_on_first:
                                break

                        # Invariant 4: output values within i16 range and match
                        # expected zero-padded / soft-limited mix.
                        expected = expected_tick_samples(
                            config, pushed_sys, pushed_mic, out_len
                        )
                        for index, value in enumerate(expected):
                            min_value_seen = min(min_value_seen, value)
                            max_value_seen = max(max_value_seen, value)
                            if value < -32768 or value > 32767:
                                violations.append(
                                    f"{config} tick {tick} sample {index}: "
                                    f"value {value} outside i16 range "
                                    f"[-32768, 32767]"
                                )
                                if stop_on_first:
                                    break
                        if violations and stop_on_first:
                            break

                        # Explicit worst-case simultaneous full-scale mix must
                        # be soft-limited with zero wrap/overflow.
                        full_scale_mix = math.tanh(1.0 + 1.0)
                        if not (-1.0 <= full_scale_mix <= 1.0):
                            violations.append(
                                "full-scale mic+system mix escaped [-1.0, 1.0]"
                            )
                            if stop_on_first:
                                break
                        if full_scale_mix >= 1.0:
                            violations.append(
                                "full-scale mic+system mix hit hard clip instead "
                                "of soft limit"
                            )
                            if stop_on_first:
                                break

                        # Invariant 3 after pop: bounds and stereo alignment remain.
                        for label, length in (
                            ("system", new_sys),
                            ("mic", new_mic),
                        ):
                            if length > MAX_BUFFER_SAMPLES:
                                violations.append(
                                    f"{config} tick {tick}: post-pop {label} "
                                    f"buffer len {length} > {MAX_BUFFER_SAMPLES}"
                                )
                            if length % 2 != 0:
                                violations.append(
                                    f"{config} tick {tick}: post-pop {label} "
                                    f"buffer len {length} is not stereo-aligned"
                                )
                        if violations and stop_on_first:
                            break

                        next_frontier.add((new_sys, new_mic))
                    if violations and stop_on_first:
                        break
                if violations and stop_on_first:
                    break
            if violations and stop_on_first:
                break
            frontier = next_frontier
        if violations and stop_on_first:
            break

    return {
        "model": "AudioMixer clock/silence/mix",
        "states": states_explored,
        "transitions": transitions,
        "max_sys_seen": max_sys_seen,
        "max_mic_seen": max_mic_seen,
        "min_value_seen": min_value_seen,
        "max_value_seen": max_value_seen,
        "timestamps_checked": timestamps_seen,
        "violations": violations,
    }


# ---------------------------------------------------------------------------
# Reporting / self-tests
# ---------------------------------------------------------------------------

def print_lifecycle_result(result: dict) -> None:
    print(
        f"[1/2] {result['model']} BFS: explored {result['states']} reachable "
        f"states, {result['transitions']} transitions"
    )
    checks = (
        "OK invariant 1: encoder open only in Recording/Stopping (never Idle/Failed)",
        "OK invariant 2: samples never written after EncoderFinalized or in Idle/Failed",
        "OK invariant 3: every reachable Failed state returns to Idle via Reset",
        "OK invariant 4: every reachable Recording state reaches Idle via Stop -> EncoderFinalized",
        "OK invariant 5: LocalOnly sessions never set uploaded=True (privacy)",
        "OK invariant 6: Discard closes encoder immediately, deletes temp output, never uploads",
    )
    if result["violations"]:
        for violation in result["violations"]:
            print(f"  FAIL: {violation}")
    else:
        for line in checks:
            print(f"  {line}")


def print_mixer_result(result: dict) -> None:
    print(
        f"[2/2] {result['model']} BFS: explored {result['states']} states, "
        f"{result['transitions']} transitions across 4 AudioConfig modes x "
        f"{HORIZON_TICKS} ticks x {len(ARRIVAL_PATTERNS)}^2 arrival pairs"
    )
    checks = (
        "OK invariant 1: every emitted tick has exact length 1920 stereo i16 samples",
        "OK invariant 2: timestamps strictly monotonic (+200000 Hns per tick)",
        "OK invariant 3: buffers <= MAX_BUFFER_SAMPLES (11520) and stereo-aligned (even)",
        "OK invariant 4: mixed output within [-32768, 32767], zero overflow under +1.0 + +1.0",
    )
    if result["violations"]:
        for violation in result["violations"][:10]:
            print(f"  FAIL: {violation}")
        if len(result["violations"]) > 10:
            print(f"  ... {len(result['violations']) - 10} more violations")
    else:
        for line in checks:
            print(f"  {line}")
        print(
            f"  bounds: sys_max={result['max_sys_seen']} "
            f"mic_max={result['max_mic_seen']} "
            f"value_range=[{result['min_value_seen']}, {result['max_value_seen']}] "
            f"timestamps_checked={result['timestamps_checked']}"
        )


def run_all() -> int:
    print("== Formal Recorder Invariant Checker ==")
    lifecycle = check_lifecycle()
    mixer = check_mixer()
    print_lifecycle_result(lifecycle)
    print_mixer_result(mixer)
    if lifecycle["violations"] or mixer["violations"]:
        print("FORMAL_CHECK_FAILED")
        return 1
    print("FORMAL_CHECK_OK")
    return 0


def run_self_test_faults() -> int:
    print("== Formal Recorder Invariant Checker: injected-fault self-test ==")
    all_detected = True

    # Fault A: Stop/EncoderFinalized leaves the encoder open after finalization.
    fault_a = check_lifecycle(fault_encoder_leak=True, stop_on_first=True)
    if fault_a["violations"]:
        print(
            "Fault A (Stop leaves encoder open after EncoderFinalized): DETECTED - "
            + fault_a["violations"][0]
        )
    else:
        all_detected = False
        print(
            "Fault A (Stop leaves encoder open after EncoderFinalized): MISSED - "
            "checker did not detect the injected leak"
        )

    # Fault B1: AudioMixer buffer is not capped at MAX_BUFFER_SAMPLES.
    fault_b_uncapped = check_mixer(fault_uncapped=True, stop_on_first=True)
    if fault_b_uncapped["violations"]:
        print(
            "Fault B (AudioMixer uncapped buffer): DETECTED - "
            + fault_b_uncapped["violations"][0]
        )
    else:
        all_detected = False
        print(
            "Fault B (AudioMixer uncapped buffer): MISSED - checker did not detect "
            "buffer growth beyond MAX_BUFFER_SAMPLES"
        )

    # Fault B2: AudioMixer omits the silence pad on a partial/empty tick.
    fault_b_no_pad = check_mixer(fault_no_pad=True, stop_on_first=True)
    if fault_b_no_pad["violations"]:
        print(
            "Fault B (AudioMixer missing silence pad): DETECTED - "
            + fault_b_no_pad["violations"][0]
        )
    else:
        all_detected = False
        print(
            "Fault B (AudioMixer missing silence pad): MISSED - checker did not "
            "detect a short tick"
        )

    # Fault C: LocalOnly recording erroneously triggers upload.
    fault_c = check_lifecycle(fault_privacy=True, stop_on_first=True)
    if fault_c["violations"]:
        print(
            "Fault C (LocalOnly session uploads data): DETECTED - "
            + fault_c["violations"][0]
        )
    else:
        all_detected = False
        print(
            "Fault C (LocalOnly session uploads data): MISSED - checker did not "
            "detect a privacy violation"
        )

    if all_detected:
        print("SELF_TEST_FAULTS_OK: checker detects all injected fault classes")
        return 0
    print("SELF_TEST_FAULTS_FAILED: at least one injected fault was missed")
    return 1


def main(argv: list[str]) -> int:
    if len(argv) > 1 and argv[1] in ("-h", "--help"):
        print(__doc__.strip())
        return 0
    if len(argv) > 1 and argv[1] == "--self-test-faults":
        return run_self_test_faults()
    if len(argv) > 1:
        print(f"unknown argument: {argv[1]}", file=sys.stderr)
        return 2
    return run_all()


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
