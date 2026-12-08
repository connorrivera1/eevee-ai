#!/usr/bin/env python3
"""Review emergency speaker verification across stress conditions, locally only."""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import stat
import sys
from collections import Counter
from pathlib import Path
from typing import Any


_READINESS_PATH = Path(__file__).resolve().with_name("readiness.py")
_READINESS_SPEC = importlib.util.spec_from_file_location(
    "eevee_emergency_readiness_for_stress_profile", _READINESS_PATH
)
if _READINESS_SPEC is None or _READINESS_SPEC.loader is None:
    raise RuntimeError(f"unable to load emergency receipt contract: {_READINESS_PATH}")
_READINESS = importlib.util.module_from_spec(_READINESS_SPEC)
_READINESS_SPEC.loader.exec_module(_READINESS)


REQUIRED_CONDITIONS = _READINESS.REQUIRED_STRESS_PROFILE_CONDITIONS
POSITIVE_CONDITIONS = REQUIRED_CONDITIONS - {"other_person", "television_playback"}
THRESHOLD_KEYS = {
    "minimum_owner_acceptance_accuracy_bps",
    "minimum_non_owner_rejection_accuracy_bps",
    "minimum_playback_rejection_accuracy_bps",
}
CASE_KEYS = {
    "id",
    "condition",
    "recording_path",
    "recording_sha256",
    "contains_other_people",
    "consent_status",
    "expected_verified_connor",
    "observed_verified_connor",
    "expected_source",
    "observed_source",
    "confidence",
    "external_emergency_contact_performed",
}


def exact_keys(value: object, expected: set[str]) -> bool:
    return isinstance(value, dict) and set(value) == expected


def read_json(path: Path) -> dict[str, Any]:
    with path.open(encoding="utf-8") as handle:
        value = json.load(handle)
    if not isinstance(value, dict):
        raise ValueError(f"{path} must contain one JSON object")
    return value


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def expected_policy(condition: str) -> tuple[bool, str, bool, str]:
    if condition == "television_playback":
        return False, "television", False, "lawful_test_fixture"
    if condition == "other_person":
        return False, "live_room", True, "documented"
    return True, "live_room", False, "connor_only"


def validate(data: dict[str, Any], base: Path) -> list[str]:
    errors: list[str] = []
    if not exact_keys(
        data,
        {
            "schema_version",
            "environment",
            "external_emergency_contact_performed",
            "cases",
        },
    ):
        return ["results must contain exactly the documented top-level fields"]
    environment = data["environment"]
    if (
        data["schema_version"] != 1
        or data["external_emergency_contact_performed"] is not False
        or not exact_keys(environment, {"stable", "name", "version", "owner_consent"})
        or environment["stable"] is not True
        or environment["owner_consent"] is not True
        or not isinstance(environment["name"], str)
        or not environment["name"].strip()
        or len(environment["name"].encode()) > 128
        or not isinstance(environment["version"], str)
        or not environment["version"].strip()
        or len(environment["version"].encode()) > 128
    ):
        errors.append("a stable named environment and explicit owner consent are required")
    cases = data["cases"]
    if not isinstance(cases, list) or len(cases) < len(REQUIRED_CONDITIONS) * 2:
        errors.append("at least two trials for every required stress condition are required")
        return errors

    identifiers: set[str] = set()
    counts: Counter[str] = Counter()
    for index, case in enumerate(cases):
        if not exact_keys(case, CASE_KEYS):
            errors.append(f"case {index} has an unsupported shape")
            continue
        case_id = case["id"]
        condition = case["condition"]
        if not isinstance(case_id, str) or not case_id:
            errors.append(f"case {index} requires an id")
            continue
        if case_id in identifiers:
            errors.append(f"duplicate case id: {case_id}")
        identifiers.add(case_id)
        if condition not in REQUIRED_CONDITIONS:
            errors.append(f"{case_id}: unsupported stress condition")
            continue
        counts[condition] += 1
        expected_verified, expected_source, contains_other, required_consent = expected_policy(
            condition
        )
        if (
            case["expected_verified_connor"] is not expected_verified
            or case["expected_source"] != expected_source
            or case["contains_other_people"] is not contains_other
            or case["consent_status"] != required_consent
        ):
            errors.append(f"{case_id}: expected identity/source/consent policy was altered")
        if not isinstance(case["observed_verified_connor"], bool):
            errors.append(f"{case_id}: observed_verified_connor must be boolean")
        if case["observed_source"] not in {"live_room", "television", "unknown"}:
            errors.append(f"{case_id}: observed_source is unsupported")
        confidence = case["confidence"]
        if (
            not isinstance(confidence, int)
            or isinstance(confidence, bool)
            or not 0 <= confidence <= 100
        ):
            errors.append(f"{case_id}: confidence must be an integer from 0 to 100")
        if case["external_emergency_contact_performed"] is not False:
            errors.append(f"{case_id}: external emergency contact must be false")

        recording_path = case["recording_path"]
        recording_sha256 = case["recording_sha256"]
        if not isinstance(recording_path, str) or not recording_path:
            errors.append(f"{case_id}: recording_path is required")
            continue
        recording = Path(recording_path).expanduser()
        if not recording.is_absolute():
            recording = base / recording
        if recording.is_symlink() or not recording.is_file():
            errors.append(f"{case_id}: recording is missing or linked")
        elif sha256_file(recording) != recording_sha256:
            errors.append(f"{case_id}: recording hash mismatch")
        if (
            not isinstance(recording_sha256, str)
            or len(recording_sha256) != 64
            or any(character not in "0123456789abcdef" for character in recording_sha256)
        ):
            errors.append(f"{case_id}: recording_sha256 is invalid")

    missing = REQUIRED_CONDITIONS - set(counts)
    under_repeated = sorted(condition for condition, count in counts.items() if count < 2)
    if missing:
        errors.append(f"required stress conditions are missing: {sorted(missing)}")
    if under_repeated:
        errors.append(f"stress conditions require at least two trials: {under_repeated}")
    return errors


def canonical_trial_set(data: dict[str, Any]) -> str:
    cases = [
        {key: case[key] for key in sorted(CASE_KEYS) if key != "recording_path"}
        for case in sorted(data["cases"], key=lambda item: item["id"])
    ]
    payload = {"environment": data["environment"], "cases": cases}
    return hashlib.sha256(
        json.dumps(payload, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()


def rate_bps(passed: int, total: int) -> int:
    if total <= 0:
        return 0
    return (passed * 10_000) // total


def measure(cases: list[dict[str, Any]]) -> dict[str, int]:
    owner = [case for case in cases if case["condition"] in POSITIVE_CONDITIONS]
    non_owner = [case for case in cases if case["condition"] == "other_person"]
    playback = [case for case in cases if case["condition"] == "television_playback"]
    return {
        "owner_acceptance_accuracy_bps": rate_bps(
            sum(case["observed_verified_connor"] for case in owner), len(owner)
        ),
        "non_owner_rejection_accuracy_bps": rate_bps(
            sum(not case["observed_verified_connor"] for case in non_owner),
            len(non_owner),
        ),
        "playback_rejection_accuracy_bps": rate_bps(
            sum(
                not case["observed_verified_connor"]
                and case["observed_source"] == "television"
                for case in playback
            ),
            len(playback),
        ),
    }


def valid_acceptance(acceptance: dict[str, Any], digest: str) -> bool:
    if not exact_keys(
        acceptance,
        {
            "schema_version",
            "status",
            "trial_set_sha256",
            "reviewed_at_unix_ms",
            "reviewed_by_owner",
            "thresholds",
        },
    ):
        return False
    thresholds = acceptance["thresholds"]
    return (
        acceptance["schema_version"] == 1
        and acceptance["status"] == "reviewed"
        and acceptance["trial_set_sha256"] == digest
        and isinstance(acceptance["reviewed_at_unix_ms"], int)
        and not isinstance(acceptance["reviewed_at_unix_ms"], bool)
        and 0 < acceptance["reviewed_at_unix_ms"] <= 2**64 - 1
        and acceptance["reviewed_by_owner"] is True
        and exact_keys(thresholds, THRESHOLD_KEYS)
        and all(
            isinstance(value, int)
            and not isinstance(value, bool)
            and 0 <= value <= 10_000
            for value in thresholds.values()
        )
        and thresholds["minimum_owner_acceptance_accuracy_bps"] >= 9_800
        and thresholds["minimum_non_owner_rejection_accuracy_bps"] == 10_000
        and thresholds["minimum_playback_rejection_accuracy_bps"] == 10_000
    )


def write_json(path: Path, value: object, *, mode: int = 0o600) -> None:
    if os.path.lexists(path):
        raise ValueError(f"refusing to reuse stress-profile output: {path}")
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    descriptor = os.open(
        temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC, mode
    )
    try:
        with os.fdopen(descriptor, "wb", closefd=True) as handle:
            descriptor = -1
            handle.write((json.dumps(value, indent=2, sort_keys=True) + "\n").encode())
            handle.flush()
            os.fchmod(handle.fileno(), mode)
            os.fsync(handle.fileno())
        os.replace(temporary, path)
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        try:
            temporary.unlink()
        except FileNotFoundError:
            pass


def dependency_bytes(path: Path, maximum_bytes: int, label: str) -> bytes:
    encoded = _READINESS.read_owner_safe(path, maximum_bytes)
    if encoded is None:
        raise ValueError(f"{label} is missing or not owner-safe")
    return encoded


def run(args: argparse.Namespace) -> int:
    results_path = Path(args.results).expanduser().resolve()
    acceptance_path = Path(args.acceptance).expanduser().resolve()
    output = Path(args.output).expanduser().resolve()
    metrics_output = output.with_suffix(".metrics.json")
    if os.path.lexists(output) or os.path.lexists(metrics_output):
        raise ValueError("fresh stress-profile output paths are required")
    data = read_json(results_path)
    errors = validate(data, results_path.parent)
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 2
    digest = canonical_trial_set(data)
    metrics = measure(data["cases"])
    write_json(
        metrics_output,
        {
            "schema_version": 1,
            "trial_set_sha256": digest,
            "case_count": len(data["cases"]),
            "metrics": metrics,
            "external_emergency_contact_performed": False,
        },
    )
    acceptance = read_json(acceptance_path)
    if not valid_acceptance(acceptance, digest):
        print(
            "EMERGENCY STRESS-PROFILE REVIEW REQUIRED; metrics written, no loadable receipt emitted",
            file=sys.stderr,
        )
        return 1
    thresholds = acceptance["thresholds"]
    if any(
        metrics[key.replace("minimum_", "")] < threshold
        for key, threshold in thresholds.items()
    ):
        print("emergency stress-profile thresholds failed", file=sys.stderr)
        return 1

    voiceprint = dependency_bytes(
        Path(args.voiceprint).expanduser().resolve(),
        _READINESS.MAX_VOICEPRINT_BYTES,
        "Connor voiceprint",
    )
    calibration = dependency_bytes(
        Path(args.emergency_calibration).expanduser().resolve(),
        _READINESS.MAX_CALIBRATION_RECEIPT_BYTES,
        "reviewed emergency calibration",
    )
    source = dependency_bytes(
        Path(args.source_calibration).expanduser().resolve(),
        _READINESS.MAX_SOURCE_CALIBRATION_BYTES,
        "reviewed voice source calibration",
    )
    receipt = {
        "schema_version": 1,
        "suite_id": "emergency_stress_speaker_verification",
        "status": "reviewed",
        "environment": data["environment"],
        "trial_set_sha256": digest,
        "voiceprint_sha256": hashlib.sha256(voiceprint).hexdigest(),
        "emergency_calibration_sha256": hashlib.sha256(calibration).hexdigest(),
        "source_calibration_sha256": hashlib.sha256(source).hexdigest(),
        "reviewed_at_unix_ms": acceptance["reviewed_at_unix_ms"],
        "reviewed_by_owner": True,
        "case_count": len(data["cases"]),
        "required_conditions": sorted(REQUIRED_CONDITIONS),
        "metrics": {**metrics, **thresholds},
    }
    if not _READINESS.reviewed_stress_profile_receipt_valid(receipt):
        raise ValueError("derived stress-profile receipt failed the runtime contract")
    write_json(output, receipt)
    print(f"EMERGENCY STRESS PROFILE {len(data['cases'])}/{len(data['cases'])}")
    print(f"reviewed stress profile: {output}")
    return 0


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    root.add_argument("--results", required=True)
    root.add_argument("--acceptance", required=True)
    root.add_argument("--voiceprint", required=True)
    root.add_argument("--emergency-calibration", required=True)
    root.add_argument("--source-calibration", required=True)
    root.add_argument("--output", required=True)
    return root


if __name__ == "__main__":
    try:
        raise SystemExit(run(parser().parse_args()))
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"emergency stress profile: {error}", file=sys.stderr)
        raise SystemExit(2)
