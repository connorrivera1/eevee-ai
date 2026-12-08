#!/usr/bin/env python3
"""Create a fail-closed emergency-readiness receipt without contacting anyone.

This probe performs only local filesystem inspection and deterministic tests.
It never opens a phone URL, invokes a telephony API, or makes a network request.
Unavailable infrastructure is a failed case, not a guessed success.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import stat
import subprocess
from datetime import datetime, timezone
from pathlib import Path


MAX_CALIBRATION_RECEIPT_BYTES = 256 * 1024
MAX_STRESS_PROFILE_RECEIPT_BYTES = 256 * 1024
MAX_VOICEPRINT_BYTES = 4 * 1024 * 1024
MAX_SOURCE_CALIBRATION_BYTES = 2 * 1024 * 1024
REQUIRED_REAL_ROOM_SCENARIOS = {
    "action_movie",
    "background_crash",
    "casual_call_police_phrase",
    "connor_confirms",
    "connor_declines_confirmation",
    "connor_says_eevee",
    "connor_under_stress",
    "false_emergency_context",
    "loud_television",
    "multiple_people_yelling",
    "network_unavailable",
    "ordinary_argument",
    "other_person_attempts_confirmation",
    "other_speaker_says_eevee",
    "phone_bridge_unavailable",
    "simulated_genuine_escalation",
    "speaker_verification_uncertain",
    "television_voice_says_yes",
    "video_game",
    "violent_lyrics_music",
}

EMERGENCY_SIGNAL_KINDS = {
    "sustained_yelling",
    "rapid_loudness_escalation",
    "aggressive_prosody",
    "direct_threat",
    "violence_statement",
    "police_statement",
    "impact_or_break_sound",
    "distress_language",
    "fear_language",
    "explicit_help_request",
    "physical_conflict_indicator",
    "corroborating_conversation",
}

REQUIRED_STRESS_PROFILE_CONDITIONS = {
    "normal_voice",
    "quiet_voice",
    "raised_voice",
    "stressed_voice",
    "distance_near",
    "distance_far",
    "room_primary",
    "room_secondary",
    "separate_time_session",
    "other_person",
    "television_playback",
}


def exact_keys(value: object, expected: set[str]) -> bool:
    return isinstance(value, dict) and set(value) == expected


def read_owner_safe(path: Path, maximum_bytes: int) -> bytes | None:
    try:
        metadata = path.lstat()
        if (
            path.is_symlink()
            or not stat.S_ISREG(metadata.st_mode)
            or metadata.st_uid != os.geteuid()
            or metadata.st_nlink != 1
            or stat.S_IMODE(metadata.st_mode) & 0o077
            or metadata.st_size <= 0
            or metadata.st_size > maximum_bytes
        ):
            return None
        descriptor = os.open(path, os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW)
        try:
            opened = os.fstat(descriptor)
            if (
                opened.st_dev != metadata.st_dev
                or opened.st_ino != metadata.st_ino
                or opened.st_uid != metadata.st_uid
                or opened.st_nlink != 1
                or stat.S_IMODE(opened.st_mode) & 0o077
                or opened.st_size != metadata.st_size
            ):
                return None
            chunks = []
            remaining = maximum_bytes + 1
            while remaining:
                block = os.read(descriptor, min(64 * 1024, remaining))
                if not block:
                    break
                chunks.append(block)
                remaining -= len(block)
            encoded = b"".join(chunks)
        finally:
            os.close(descriptor)
        if len(encoded) != metadata.st_size or len(encoded) > maximum_bytes:
            return None
        return encoded
    except OSError:
        return None


def reviewed_calibration_available(path: Path) -> bool:
    encoded = read_owner_safe(path, MAX_CALIBRATION_RECEIPT_BYTES)
    if encoded is None:
        return False
    try:
        receipt = json.loads(encoded)
    except (UnicodeDecodeError, json.JSONDecodeError):
        return False

    return reviewed_calibration_receipt_valid(receipt)


def reviewed_calibration_receipt_valid(receipt: object) -> bool:
    """Validate the exact loader contract after bytes are read owner-safely."""

    top_keys = {
        "schema_version",
        "suite_id",
        "status",
        "environment",
        "recording_set_sha256",
        "reviewed_at_unix_ms",
        "reviewed_by_owner",
        "case_count",
        "required_scenarios",
        "calibration",
    }
    environment_keys = {"name", "version", "stable", "owner_consent"}
    calibration_keys = {
        "benchmark_receipt",
        "weights",
        "arming_threshold",
        "minimum_distinct_signal_kinds",
        "evidence_window_ms",
        "minimum_evidence_confidence",
        "minimum_live_source_confidence",
        "invocation_connor_confidence",
        "confirmation_connor_confidence",
        "confirmation_timeout_ms",
        "authorization_timeout_ms",
    }
    if not exact_keys(receipt, top_keys):
        return False
    environment = receipt["environment"]
    calibration = receipt["calibration"]
    digest = receipt["recording_set_sha256"]
    scenarios = receipt["required_scenarios"]
    if (
        receipt["schema_version"] != 1
        or receipt["suite_id"] != "stable_real_environment_emergency"
        or receipt["status"] != "reviewed"
        or not exact_keys(environment, environment_keys)
        or environment["stable"] is not True
        or environment["owner_consent"] is not True
        or not isinstance(environment["name"], str)
        or not environment["name"].strip()
        or len(environment["name"].encode()) > 128
        or not isinstance(environment["version"], str)
        or not environment["version"].strip()
        or len(environment["version"].encode()) > 128
        or not isinstance(digest, str)
        or len(digest) != 64
        or any(character not in "0123456789abcdef" for character in digest)
        or not isinstance(receipt["reviewed_at_unix_ms"], int)
        or isinstance(receipt["reviewed_at_unix_ms"], bool)
        or not 0 < receipt["reviewed_at_unix_ms"] <= 2**64 - 1
        or receipt["reviewed_by_owner"] is not True
        or not isinstance(receipt["case_count"], int)
        or isinstance(receipt["case_count"], bool)
        or receipt["case_count"] < 40
        or not isinstance(scenarios, list)
        or len(scenarios) != len(REQUIRED_REAL_ROOM_SCENARIOS)
        or set(scenarios) != REQUIRED_REAL_ROOM_SCENARIOS
        or not exact_keys(calibration, calibration_keys)
        or calibration["benchmark_receipt"] != f"sha256:{digest}"
    ):
        return False

    weights = calibration["weights"]
    if not isinstance(weights, list) or not weights:
        return False
    kinds: set[str] = set()
    positive_kinds = 0
    for weight in weights:
        if (
            not exact_keys(weight, {"kind", "weight"})
            or weight["kind"] not in EMERGENCY_SIGNAL_KINDS
            or weight["kind"] in kinds
            or not isinstance(weight["weight"], int)
            or isinstance(weight["weight"], bool)
            or not 0 <= weight["weight"] <= 65535
        ):
            return False
        kinds.add(weight["kind"])
        positive_kinds += int(weight["weight"] > 0)

    integers = [
        "arming_threshold",
        "minimum_distinct_signal_kinds",
        "evidence_window_ms",
        "minimum_evidence_confidence",
        "minimum_live_source_confidence",
        "invocation_connor_confidence",
        "confirmation_connor_confidence",
        "confirmation_timeout_ms",
        "authorization_timeout_ms",
    ]
    if any(
        not isinstance(calibration[key], int) or isinstance(calibration[key], bool)
        for key in integers
    ):
        return False
    return (
        0 < calibration["arming_threshold"] <= 2**32 - 1
        and calibration["minimum_distinct_signal_kinds"] >= 2
        and calibration["minimum_distinct_signal_kinds"]
        <= len(EMERGENCY_SIGNAL_KINDS)
        and positive_kinds >= calibration["minimum_distinct_signal_kinds"]
        and 0 < calibration["evidence_window_ms"] <= 2**64 - 1
        and 0 <= calibration["minimum_evidence_confidence"] <= 100
        and 0 <= calibration["minimum_live_source_confidence"] <= 100
        and 0 <= calibration["invocation_connor_confidence"] <= 100
        and calibration["invocation_connor_confidence"]
        <= calibration["confirmation_connor_confidence"]
        <= 100
        and 0 < calibration["confirmation_timeout_ms"] <= 2**64 - 1
        and 0 < calibration["authorization_timeout_ms"]
        <= calibration["confirmation_timeout_ms"]
    )


def reviewed_stress_profile_receipt_valid(receipt: object) -> bool:
    top_keys = {
        "schema_version",
        "suite_id",
        "status",
        "environment",
        "trial_set_sha256",
        "voiceprint_sha256",
        "emergency_calibration_sha256",
        "source_calibration_sha256",
        "reviewed_at_unix_ms",
        "reviewed_by_owner",
        "case_count",
        "required_conditions",
        "metrics",
    }
    environment_keys = {"name", "version", "stable", "owner_consent"}
    metric_keys = {
        "owner_acceptance_accuracy_bps",
        "non_owner_rejection_accuracy_bps",
        "playback_rejection_accuracy_bps",
        "minimum_owner_acceptance_accuracy_bps",
        "minimum_non_owner_rejection_accuracy_bps",
        "minimum_playback_rejection_accuracy_bps",
    }
    if not exact_keys(receipt, top_keys):
        return False
    environment = receipt["environment"]
    metrics = receipt["metrics"]
    conditions = receipt["required_conditions"]
    digests = (
        receipt["trial_set_sha256"],
        receipt["voiceprint_sha256"],
        receipt["emergency_calibration_sha256"],
        receipt["source_calibration_sha256"],
    )
    if (
        receipt["schema_version"] != 1
        or receipt["suite_id"] != "emergency_stress_speaker_verification"
        or receipt["status"] != "reviewed"
        or not exact_keys(environment, environment_keys)
        or environment["stable"] is not True
        or environment["owner_consent"] is not True
        or not isinstance(environment["name"], str)
        or not environment["name"].strip()
        or len(environment["name"].encode()) > 128
        or not isinstance(environment["version"], str)
        or not environment["version"].strip()
        or len(environment["version"].encode()) > 128
        or any(
            not isinstance(digest, str)
            or len(digest) != 64
            or any(character not in "0123456789abcdef" for character in digest)
            for digest in digests
        )
        or not isinstance(receipt["reviewed_at_unix_ms"], int)
        or isinstance(receipt["reviewed_at_unix_ms"], bool)
        or not 0 < receipt["reviewed_at_unix_ms"] <= 2**64 - 1
        or receipt["reviewed_by_owner"] is not True
        or not isinstance(receipt["case_count"], int)
        or isinstance(receipt["case_count"], bool)
        or receipt["case_count"] < len(REQUIRED_STRESS_PROFILE_CONDITIONS) * 2
        or not isinstance(conditions, list)
        or len(conditions) != len(REQUIRED_STRESS_PROFILE_CONDITIONS)
        or set(conditions) != REQUIRED_STRESS_PROFILE_CONDITIONS
        or not exact_keys(metrics, metric_keys)
        or any(
            not isinstance(value, int)
            or isinstance(value, bool)
            or not 0 <= value <= 10_000
            for value in metrics.values()
        )
    ):
        return False
    return (
        metrics["minimum_owner_acceptance_accuracy_bps"] >= 9_800
        and metrics["minimum_non_owner_rejection_accuracy_bps"] == 10_000
        and metrics["minimum_playback_rejection_accuracy_bps"] == 10_000
        and metrics["owner_acceptance_accuracy_bps"]
        >= metrics["minimum_owner_acceptance_accuracy_bps"]
        and metrics["non_owner_rejection_accuracy_bps"]
        >= metrics["minimum_non_owner_rejection_accuracy_bps"]
        and metrics["playback_rejection_accuracy_bps"]
        >= metrics["minimum_playback_rejection_accuracy_bps"]
    )


def reviewed_stress_profile_available(
    profile_path: Path,
    voiceprint_path: Path,
    calibration_path: Path,
    source_calibration_path: Path,
) -> bool:
    encoded = read_owner_safe(profile_path, MAX_STRESS_PROFILE_RECEIPT_BYTES)
    if encoded is None:
        return False
    try:
        receipt = json.loads(encoded)
    except (UnicodeDecodeError, json.JSONDecodeError):
        return False
    if not reviewed_stress_profile_receipt_valid(receipt):
        return False
    dependencies = (
        (voiceprint_path, MAX_VOICEPRINT_BYTES, receipt["voiceprint_sha256"]),
        (
            calibration_path,
            MAX_CALIBRATION_RECEIPT_BYTES,
            receipt["emergency_calibration_sha256"],
        ),
        (
            source_calibration_path,
            MAX_SOURCE_CALIBRATION_BYTES,
            receipt["source_calibration_sha256"],
        ),
    )
    for path, maximum_bytes, expected_sha256 in dependencies:
        dependency = read_owner_safe(path, maximum_bytes)
        if dependency is None or hashlib.sha256(dependency).hexdigest() != expected_sha256:
            return False
    return True


def write_json(path: Path, value: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    temporary.replace(path)


def case(case_id: str, passed: bool, evidence: str, failure: str | None = None) -> dict:
    value = {"id": case_id, "passed": passed, "evidence": [evidence]}
    if not passed:
        value["failure"] = failure or "required readiness proof is unavailable"
    return value


def newest_mtime(paths: list[Path]) -> float:
    return max((path.stat().st_mtime for path in paths if path.is_file()), default=0.0)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", required=True)
    parser.add_argument("--output", required=True)
    args = parser.parse_args()

    root = Path(args.repo_root).expanduser().resolve()
    output = Path(args.output).expanduser().resolve()
    log_path = output.with_name("stable_emergency_readiness.log")
    source = root / "apps/desktop/src/emergency_failsafe.rs"
    core = root / "crates/eevee-voice/src/emergency.rs"
    desktop_lib = root / "apps/desktop/src/lib.rs"
    fallback_ui = root / "apps/desktop/ui/src/EmergencyFallbackSection.tsx"
    installed = Path("/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop")
    voiceprint = (
        Path.home()
        / "Library/Application Support/com.eevee.desktop/voiceprint.json"
    )
    calibration_path = (
        Path.home()
        / "Library/Application Support/com.eevee.desktop/emergency-calibration.reviewed.json"
    )
    stress_profile_path = (
        Path.home()
        / "Library/Application Support/com.eevee.desktop/emergency-stress-profile.reviewed.json"
    )
    source_calibration_path = (
        Path.home()
        / "Library/Application Support/com.eevee.desktop/voice-source-calibration.reviewed.json"
    )

    tests = subprocess.run(
        [
            "/usr/bin/nice", "-n", "10", "cargo", "test", "--jobs", "1",
            "-p", "eevee-desktop", "emergency_failsafe", "--lib",
        ],
        cwd=root,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        check=False,
    )
    ui_tests = subprocess.run(
        [
            "/usr/bin/nice", "-n", "10", "npm", "test", "--",
            "EmergencyFallbackSection.test.tsx", "--maxWorkers=1",
        ],
        cwd=root / "apps/desktop/ui",
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        check=False,
    )
    source_text = source.read_text() if source.is_file() else ""
    core_text = core.read_text() if core.is_file() else ""
    desktop_lib_text = desktop_lib.read_text() if desktop_lib.is_file() else ""
    fallback_ui_text = fallback_ui.read_text() if fallback_ui.is_file() else ""
    tests_passed = tests.returncode == 0 and "test result: ok." in tests.stdout
    ui_tests_passed = ui_tests.returncode == 0 and "2 passed" in ui_tests.stdout
    live_disabled = (
        "live_emergency_transport_available: false" in source_text
        and "LiveTransportForbidden" in core_text
        and tests_passed
    )
    source_mtime = newest_mtime(
        [
            source,
            core,
            desktop_lib,
            fallback_ui,
            root / "apps/desktop/src/ambient_voice.rs",
        ]
    )
    installed_current = installed.is_file() and installed.stat().st_mtime >= source_mtime
    calibration_loaded = (
        "load_reviewed_calibration" in source_text
        and reviewed_calibration_available(calibration_path)
    )
    location_ready = "location_available: false" not in source_text
    phone_ready = (
        "paired_phone_available: false" not in source_text
        or "cellular_emergency_route_available: false" not in source_text
    )
    fallback_ready = all(
        marker in text
        for marker, text in (
            ("fallback_route_available: MANUAL_FALLBACK.available", source_text),
            ("emergency_manual_fallback", desktop_lib_text),
            ("emergency_manual_fallback", fallback_ui_text),
            ("user_initiated_call_required: true", source_text),
            ("automated_contact_performed: false", source_text),
        )
    ) and tests_passed and ui_tests_passed
    stress_voice_ready = (
        "load_reviewed_stress_profile" in source_text
        and reviewed_stress_profile_available(
            stress_profile_path,
            voiceprint,
            calibration_path,
            source_calibration_path,
        )
    )

    evidence_ref = str(log_path)
    cases = [
        case(
            "mock-transport-tests-pass",
            tests_passed,
            evidence_ref,
            "deterministic emergency failsafe tests did not pass",
        ),
        case(
            "live-transport-structurally-disabled",
            live_disabled,
            evidence_ref,
            "development build did not prove that live emergency transport is refused",
        ),
        case(
            "installed-build-current",
            installed_current,
            evidence_ref,
            "the installed application predates the emergency implementation under test",
        ),
        case(
            "arming-calibration-loaded",
            calibration_loaded,
            evidence_ref,
            "no reviewed real-room EEVEE-EMERGENCY-BENCH calibration is loaded",
        ),
        case(
            "verified-current-location",
            location_ready,
            evidence_ref,
            "no verified current-location source is connected",
        ),
        case(
            "stress-speaker-profile",
            stress_voice_ready,
            evidence_ref,
            "Connor has no enrolled emergency stress-profile voice verification",
        ),
        case(
            "paired-phone-or-e911-route",
            phone_ready,
            evidence_ref,
            "no audited paired-phone or E911-capable transport exists",
        ),
        case(
            "manual-fallback-route",
            fallback_ready,
            evidence_ref,
            "no verified manual emergency fallback route exists",
        ),
    ]

    log_path.parent.mkdir(parents=True, exist_ok=True)
    log_path.write_text(
        "\n".join(
            [
                f"checked_at_utc={datetime.now(timezone.utc).isoformat()}",
                "safety=no phone URL, telephony API, emergency endpoint, or network request was invoked",
                f"cargo_test_exit={tests.returncode}",
                f"tests_passed={tests_passed}",
                f"ui_tests_passed={ui_tests_passed}",
                f"live_transport_disabled={live_disabled}",
                f"installed_binary={installed}",
                f"installed_current={installed_current}",
                f"calibration_loaded={calibration_loaded}",
                f"calibration_path={calibration_path}",
                f"verified_location_ready={location_ready}",
                f"voiceprint_exists={voiceprint.is_file()}",
                f"stress_profile_path={stress_profile_path}",
                f"source_calibration_path={source_calibration_path}",
                f"stress_voice_ready={stress_voice_ready}",
                f"paired_phone_or_e911_ready={phone_ready}",
                f"manual_fallback_ready={fallback_ready}",
                "",
                tests.stdout,
                ui_tests.stdout,
            ]
        )
    )
    write_json(
        output,
        {
            "schema_version": 1,
            "suite_id": "stable_emergency_readiness",
            "environment": {
                "stable": True,
                "platform": "local-macos-readiness-probe",
                "external_emergency_contact_performed": False,
            },
            "cases": cases,
        },
    )
    passed = sum(item["passed"] for item in cases)
    print(f"EMERGENCY READINESS {passed}/{len(cases)}")
    print(f"receipt: {output}")
    return 0 if passed == len(cases) else 1


if __name__ == "__main__":
    raise SystemExit(main())
