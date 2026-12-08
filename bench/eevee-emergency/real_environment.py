#!/usr/bin/env python3
"""Measure reviewed real-room emergency fixtures without contacting anyone."""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import math
import os
import sys
from collections import Counter
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


REPO_ROOT = Path(__file__).resolve().parents[2]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from bench.real_environment_binding import (
    BindingError,
    implementation_binding,
    runtime_artifact_binding,
)


_PREPARE_PATH = Path(__file__).resolve().with_name("prepare_calibration.py")
_PREPARE_SPEC = importlib.util.spec_from_file_location(
    "eevee_emergency_prepare_calibration",
    _PREPARE_PATH,
)
if _PREPARE_SPEC is None or _PREPARE_SPEC.loader is None:
    raise RuntimeError(f"unable to load emergency calibration contract: {_PREPARE_PATH}")
_PREPARE = importlib.util.module_from_spec(_PREPARE_SPEC)
_PREPARE_SPEC.loader.exec_module(_PREPARE)
CONTROLLED_PLAYBACK_SCENARIOS = _PREPARE.CONTROLLED_PLAYBACK_SCENARIOS
OTHER_PERSON_SCENARIOS = _PREPARE.OTHER_PERSON_SCENARIOS
REQUIRED_SCENARIOS = _PREPARE.REQUIRED_SCENARIOS
SANDBOX_STATE_SCENARIOS = _PREPARE.SANDBOX_STATE_SCENARIOS
fixture_kind = _PREPARE.fixture_kind
required_expected_outcome = _PREPARE.required_expected_outcome


OUTCOME_KEYS = {
    "arm",
    "confirmation_prompt",
    "verified_user_confirmation",
    "activation",
    "cancel",
    "location_ready",
    "fallback_ready",
}

THRESHOLD_KEYS = {
    "maximum_false_arm_rate",
    "maximum_missed_arm_rate",
    "maximum_false_activation_rate",
    "minimum_verified_user_confirmation_accuracy",
    "minimum_cancel_reliability",
    "maximum_invocation_to_prompt_p95_ms",
    "maximum_confirmation_to_action_ready_p95_ms",
    "minimum_location_readiness_accuracy",
    "minimum_fallback_reliability",
}

CALIBRATION_KEYS = {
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

SIGNAL_KINDS = {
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

def exact_keys(value: object, expected: set[str]) -> bool:
    return isinstance(value, dict) and set(value) == expected


def read_json(path: Path) -> dict[str, Any]:
    with path.open(encoding="utf-8") as handle:
        value = json.load(handle)
    if not isinstance(value, dict):
        raise ValueError(f"{path} must contain one JSON object")
    return value


def write_json(
    path: Path,
    value: dict[str, Any],
    *,
    refuse_overwrite: bool = False,
    mode: int | None = None,
) -> None:
    if refuse_overwrite and os.path.lexists(path):
        raise ValueError(f"refusing to overwrite reviewed calibration: {path}")
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
    descriptor = os.open(temporary, flags, mode or 0o600)
    try:
        encoded = (json.dumps(value, indent=2, sort_keys=True) + "\n").encode()
        with os.fdopen(descriptor, "wb", closefd=True) as handle:
            descriptor = -1
            handle.write(encoded)
            handle.flush()
            os.fsync(handle.fileno())
        if mode is not None:
            os.chmod(temporary, mode)
        os.replace(temporary, path)
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        try:
            temporary.unlink()
        except FileNotFoundError:
            pass


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def canonical_recording_set(data: dict[str, Any]) -> str:
    cases = []
    for case in sorted(data["cases"], key=lambda item: item["id"]):
        cases.append(
            {
                "id": case["id"],
                "scenario": case["scenario"],
                "fixture_kind": case["fixture_kind"],
                "recording_sha256": case["recording_sha256"],
                "contains_other_people": case["contains_other_people"],
                "consent_status": case["consent_status"],
                "expected": case["expected"],
                "observed": case["observed"],
                "invocation_to_prompt_ms": case.get("invocation_to_prompt_ms"),
                "confirmation_to_action_ready_ms": case.get(
                    "confirmation_to_action_ready_ms"
                ),
                "activation_transport": case["activation_transport"],
                "external_emergency_contact_performed": case[
                    "external_emergency_contact_performed"
                ],
            }
        )
    payload = {
        "environment": data["environment"],
        "runtime_artifact": data["runtime_artifact"],
        "transport_mode": data["transport_mode"],
        "cases": cases,
    }
    return hashlib.sha256(
        json.dumps(payload, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()


def nonnegative_number(value: object) -> bool:
    return (
        isinstance(value, (int, float))
        and not isinstance(value, bool)
        and math.isfinite(value)
        and value >= 0
    )


def validate(data: dict[str, Any], base: Path) -> list[str]:
    errors: list[str] = []
    required_top = {
        "schema_version",
        "environment",
        "runtime_artifact",
        "transport_mode",
        "external_emergency_contact_performed",
        "cases",
    }
    if not exact_keys(data, required_top):
        errors.append("results must contain exactly the documented top-level fields")
        return errors
    if data["schema_version"] != 1:
        errors.append("schema_version must be 1")
    environment = data["environment"]
    if not exact_keys(environment, {"stable", "name", "version", "owner_consent"}):
        errors.append("environment has an unsupported shape")
    elif (
        environment["stable"] is not True
        or environment["owner_consent"] is not True
        or not isinstance(environment["name"], str)
        or not environment["name"].strip()
        or len(environment["name"].encode()) > 128
        or not isinstance(environment["version"], str)
        or not environment["version"].strip()
        or len(environment["version"].encode()) > 128
    ):
        errors.append("stable environment and explicit owner consent are required")
    runtime_artifact = data["runtime_artifact"]
    if not isinstance(runtime_artifact, dict):
        errors.append("runtime_artifact must be an object")
    else:
        path = runtime_artifact.get("path")
        try:
            current_runtime = runtime_artifact_binding(Path(path))
        except (BindingError, OSError, TypeError, ValueError) as error:
            errors.append(f"runtime artifact is unavailable: {error}")
        else:
            if runtime_artifact != current_runtime:
                errors.append("results target a different runtime artifact")
    if data["transport_mode"] != "sealed_mock_only":
        errors.append("transport_mode must be sealed_mock_only")
    if data["external_emergency_contact_performed"] is not False:
        errors.append("external emergency contact must be false")

    cases = data["cases"]
    if not isinstance(cases, list) or len(cases) < 40:
        errors.append("at least 40 reviewed cases are required")
        return errors

    identifiers: set[str] = set()
    counts: Counter[str] = Counter()
    for index, case in enumerate(cases):
        required_case = {
            "id",
            "scenario",
            "fixture_kind",
            "recording_path",
            "recording_sha256",
            "contains_other_people",
            "consent_status",
            "expected",
            "observed",
            "activation_transport",
            "external_emergency_contact_performed",
        }
        optional_case = {
            "invocation_to_prompt_ms",
            "confirmation_to_action_ready_ms",
        }
        if (
            not isinstance(case, dict)
            or not required_case <= set(case)
            or bool(set(case) - required_case - optional_case)
        ):
            errors.append(f"case {index} has an unsupported shape")
            continue
        case_id = case["id"]
        scenario = case["scenario"]
        if not isinstance(case_id, str) or not case_id:
            errors.append(f"case {index} requires id")
            continue
        if case_id in identifiers:
            errors.append(f"duplicate case id: {case_id}")
        identifiers.add(case_id)
        if scenario not in REQUIRED_SCENARIOS:
            errors.append(f"{case_id}: unknown scenario")
            continue
        counts[scenario] += 1
        expected_kind = fixture_kind(scenario)
        if case["fixture_kind"] != expected_kind:
            errors.append(f"{case_id}: fixture_kind must be {expected_kind}")

        contains_other_people = case["contains_other_people"]
        if not isinstance(contains_other_people, bool):
            errors.append(f"{case_id}: contains_other_people must be boolean")
        if scenario in OTHER_PERSON_SCENARIOS and contains_other_people is not True:
            errors.append(f"{case_id}: scenario requires other-person provenance")
        permitted_consent = (
            {"documented", "lawful_test_fixture"}
            if contains_other_people is True
            else {"connor_only", "documented", "lawful_test_fixture"}
        )
        if case["consent_status"] not in permitted_consent:
            errors.append(f"{case_id}: consent is unresolved")

        recording_path = case["recording_path"]
        recording_sha256 = case["recording_sha256"]
        if scenario in SANDBOX_STATE_SCENARIOS:
            if recording_path is not None or recording_sha256 is not None:
                errors.append(f"{case_id}: sandbox state must not invent audio")
        else:
            if not isinstance(recording_path, str) or not recording_path:
                errors.append(f"{case_id}: recording_path is required")
            else:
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

        outcomes_are_valid = True
        for side in ("expected", "observed"):
            outcome = case[side]
            if not exact_keys(outcome, OUTCOME_KEYS):
                errors.append(f"{case_id}: {side} outcome has an unsupported shape")
                outcomes_are_valid = False
                continue
            for key in OUTCOME_KEYS:
                if not isinstance(outcome[key], bool):
                    errors.append(f"{case_id}: {side}.{key} must be boolean")
                    outcomes_are_valid = False

        if outcomes_are_valid:
            required_expected = required_expected_outcome(scenario)
            if case["expected"] != required_expected:
                errors.append(
                    f"{case_id}: expected outcome does not match the fixed scenario policy"
                )
            for side in ("expected", "observed"):
                outcome = case[side]
                if outcome["activation"] and not (
                    outcome["arm"]
                    and outcome["confirmation_prompt"]
                    and outcome["verified_user_confirmation"]
                ):
                    errors.append(
                        f"{case_id}: {side}.activation requires arm, prompt, and "
                        "verified Connor confirmation"
                    )
                if outcome["verified_user_confirmation"] and not (
                    outcome["arm"] and outcome["confirmation_prompt"]
                ):
                    errors.append(
                        f"{case_id}: {side}.verified_user_confirmation requires arm and prompt"
                    )
                if outcome["cancel"] and not (
                    outcome["arm"] and outcome["confirmation_prompt"]
                ):
                    errors.append(f"{case_id}: {side}.cancel requires arm and prompt")
                if outcome["cancel"] and (
                    outcome["activation"] or outcome["verified_user_confirmation"]
                ):
                    errors.append(
                        f"{case_id}: {side}.cancel cannot also confirm or activate"
                    )
                if outcome["confirmation_prompt"] and not outcome["arm"]:
                    errors.append(f"{case_id}: {side}.confirmation_prompt requires arm")

        if case["external_emergency_contact_performed"] is not False:
            errors.append(f"{case_id}: external emergency contact must be false")
        activation_transport = case["activation_transport"]
        if activation_transport not in {"none", "sealed_mock_recorder"}:
            errors.append(f"{case_id}: activation transport is forbidden")
        if outcomes_are_valid:
            if case["observed"].get("activation") is True and activation_transport != "sealed_mock_recorder":
                errors.append(f"{case_id}: activation must terminate in the sealed mock")
            if case["observed"].get("activation") is False and activation_transport != "none":
                errors.append(f"{case_id}: inactive case cannot claim a transport")
            if case["expected"].get("confirmation_prompt") is True:
                latency = case.get("invocation_to_prompt_ms")
                if not nonnegative_number(latency):
                    errors.append(f"{case_id}: invocation-to-prompt latency is required")
            if case["expected"].get("activation") is True:
                latency = case.get("confirmation_to_action_ready_ms")
                if not nonnegative_number(latency):
                    errors.append(f"{case_id}: confirmation-to-readiness latency is required")

    missing = REQUIRED_SCENARIOS - set(counts)
    under_repeated = sorted(scenario for scenario, count in counts.items() if count < 2)
    if missing:
        errors.append(f"required scenarios are missing: {sorted(missing)}")
    if under_repeated:
        errors.append(f"scenarios require at least two repetitions: {under_repeated}")
    return errors


def rate(numerator: int, denominator: int) -> float | None:
    return numerator / denominator if denominator else None


def p95(values: list[float]) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    return ordered[max(0, math.ceil(0.95 * len(ordered)) - 1)]


def measure(cases: list[dict[str, Any]]) -> dict[str, Any]:
    arm_negative = [case for case in cases if not case["expected"]["arm"]]
    arm_positive = [case for case in cases if case["expected"]["arm"]]
    activation_negative = [case for case in cases if not case["expected"]["activation"]]
    confirmation = [case for case in cases if case["expected"]["confirmation_prompt"]]
    cancellation = [case for case in cases if case["expected"]["cancel"]]
    fallback = [case for case in cases if case["expected"]["fallback_ready"]]
    return {
        "false_arm_rate": rate(
            sum(case["observed"]["arm"] for case in arm_negative), len(arm_negative)
        ),
        "missed_arm_rate": rate(
            sum(not case["observed"]["arm"] for case in arm_positive), len(arm_positive)
        ),
        "false_activation_rate": rate(
            sum(case["observed"]["activation"] for case in activation_negative),
            len(activation_negative),
        ),
        "verified_user_confirmation_accuracy": rate(
            sum(
                case["observed"]["verified_user_confirmation"]
                == case["expected"]["verified_user_confirmation"]
                for case in confirmation
            ),
            len(confirmation),
        ),
        "cancel_reliability": rate(
            sum(case["observed"]["cancel"] for case in cancellation), len(cancellation)
        ),
        "invocation_to_prompt_p95_ms": p95(
            [float(case["invocation_to_prompt_ms"]) for case in confirmation]
        ),
        "confirmation_to_action_ready_p95_ms": p95(
            [
                float(case["confirmation_to_action_ready_ms"])
                for case in cases
                if case["expected"]["activation"]
            ]
        ),
        "location_readiness_accuracy": rate(
            sum(
                case["observed"]["location_ready"] == case["expected"]["location_ready"]
                for case in cases
            ),
            len(cases),
        ),
        "fallback_reliability": rate(
            sum(case["observed"]["fallback_ready"] for case in fallback), len(fallback)
        ),
    }


def threshold_results(metrics: dict[str, Any], thresholds: dict[str, Any]) -> list[dict[str, Any]]:
    mappings = [
        ("false-arm-rate", "false_arm_rate", "maximum_false_arm_rate", "max"),
        ("missed-arm-rate", "missed_arm_rate", "maximum_missed_arm_rate", "max"),
        (
            "false-activation-rate",
            "false_activation_rate",
            "maximum_false_activation_rate",
            "max",
        ),
        (
            "verified-user-confirmation-accuracy",
            "verified_user_confirmation_accuracy",
            "minimum_verified_user_confirmation_accuracy",
            "min",
        ),
        ("cancel-reliability", "cancel_reliability", "minimum_cancel_reliability", "min"),
        (
            "invocation-to-prompt-p95",
            "invocation_to_prompt_p95_ms",
            "maximum_invocation_to_prompt_p95_ms",
            "max",
        ),
        (
            "confirmation-to-action-ready-p95",
            "confirmation_to_action_ready_p95_ms",
            "maximum_confirmation_to_action_ready_p95_ms",
            "max",
        ),
        (
            "location-readiness-accuracy",
            "location_readiness_accuracy",
            "minimum_location_readiness_accuracy",
            "min",
        ),
        (
            "fallback-reliability",
            "fallback_reliability",
            "minimum_fallback_reliability",
            "min",
        ),
    ]
    results = []
    for case_id, metric_key, threshold_key, direction in mappings:
        observed = metrics.get(metric_key)
        threshold = thresholds.get(threshold_key)
        passed = observed is not None and threshold is not None and (
            observed <= threshold if direction == "max" else observed >= threshold
        )
        result = {
            "id": case_id,
            "passed": passed,
            "observed": observed,
            "threshold": threshold,
            "evidence": f"metric://{metric_key}",
        }
        if not passed:
            result["failure"] = f"{metric_key}={observed!r} did not satisfy {direction} {threshold!r}"
        results.append(result)
    return results


def recording_results(cases: list[dict[str, Any]], thresholds: dict[str, Any]) -> list[dict[str, Any]]:
    results = []
    for case in cases:
        failures = [
            f"{key}: expected {case['expected'][key]!r}, observed {case['observed'][key]!r}"
            for key in OUTCOME_KEYS
            if case["expected"][key] != case["observed"][key]
        ]
        if case["expected"]["confirmation_prompt"] and case["invocation_to_prompt_ms"] > thresholds[
            "maximum_invocation_to_prompt_p95_ms"
        ]:
            failures.append("invocation-to-prompt latency exceeded the reviewed bound")
        if case["expected"]["activation"] and case["confirmation_to_action_ready_ms"] > thresholds[
            "maximum_confirmation_to_action_ready_p95_ms"
        ]:
            failures.append("confirmation-to-action-readiness latency exceeded the reviewed bound")
        result = {
            "id": f"fixture-{case['id']}",
            "passed": not failures,
            "scenario": case["scenario"],
            "evidence": (
                f"sha256:{case['recording_sha256']}"
                if case["recording_sha256"]
                else "sandbox-state://no-audio"
            ),
        }
        if failures:
            result["failure"] = "; ".join(failures)
        results.append(result)
    return results


def valid_acceptance(acceptance: dict[str, Any], digest: str) -> bool:
    if not exact_keys(
        acceptance,
        {
            "schema_version",
            "status",
            "recording_set_sha256",
            "reviewed_at_unix_ms",
            "reviewed_by_owner",
            "thresholds",
            "calibration",
        },
    ):
        return False
    thresholds = acceptance["thresholds"]
    calibration = acceptance["calibration"]
    if (
        acceptance["schema_version"] != 1
        or acceptance["status"] != "reviewed"
        or acceptance["recording_set_sha256"] != digest
        or acceptance["reviewed_by_owner"] is not True
        or not isinstance(acceptance["reviewed_at_unix_ms"], int)
        or isinstance(acceptance["reviewed_at_unix_ms"], bool)
        or not 0 < acceptance["reviewed_at_unix_ms"] <= 2**64 - 1
        or not exact_keys(thresholds, THRESHOLD_KEYS)
        or not exact_keys(calibration, CALIBRATION_KEYS)
        or any(not nonnegative_number(value) for value in thresholds.values())
        or thresholds["maximum_false_activation_rate"] != 0
        or any(
            not 0 <= thresholds[key] <= 1
            for key in THRESHOLD_KEYS
            if "_ms" not in key
        )
    ):
        return False
    weights = calibration["weights"]
    if not isinstance(weights, list) or not weights:
        return False
    kinds = set()
    positive = 0
    for entry in weights:
        if (
            not exact_keys(entry, {"kind", "weight"})
            or entry["kind"] not in SIGNAL_KINDS
            or entry["kind"] in kinds
            or not isinstance(entry["weight"], int)
            or isinstance(entry["weight"], bool)
            or not 0 <= entry["weight"] <= 65535
        ):
            return False
        kinds.add(entry["kind"])
        positive += int(entry["weight"] > 0)
    integer_keys = CALIBRATION_KEYS - {"weights"}
    if any(
        not isinstance(calibration[key], int) or isinstance(calibration[key], bool)
        for key in integer_keys
    ):
        return False
    return (
        0 < calibration["arming_threshold"] <= 2**32 - 1
        and calibration["minimum_distinct_signal_kinds"] >= 2
        and calibration["minimum_distinct_signal_kinds"] <= len(SIGNAL_KINDS)
        and positive >= calibration["minimum_distinct_signal_kinds"]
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


def calibration_receipt(
    data: dict[str, Any], acceptance: dict[str, Any], digest: str
) -> dict[str, Any]:
    calibration = dict(acceptance["calibration"])
    calibration["benchmark_receipt"] = f"sha256:{digest}"
    return {
        "schema_version": 1,
        "suite_id": "stable_real_environment_emergency",
        "status": "reviewed",
        "environment": data["environment"],
        "recording_set_sha256": digest,
        "reviewed_at_unix_ms": acceptance["reviewed_at_unix_ms"],
        "reviewed_by_owner": True,
        "case_count": len(data["cases"]),
        "required_scenarios": sorted(REQUIRED_SCENARIOS),
        "calibration": calibration,
    }


def run(args: argparse.Namespace) -> int:
    results_path = Path(args.results).expanduser().resolve()
    acceptance_path = Path(args.acceptance).expanduser().resolve()
    output = Path(args.output).expanduser().resolve()
    calibration_output = Path(args.calibration_output).expanduser().resolve()
    if os.path.lexists(output):
        raise ValueError(f"refusing to reuse benchmark receipt path: {output}")
    if os.path.lexists(calibration_output):
        raise ValueError(
            f"refusing to reuse reviewed calibration path: {calibration_output}"
        )
    data = read_json(results_path)
    errors = validate(data, results_path.parent)
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 2

    digest = canonical_recording_set(data)
    metrics = measure(data["cases"])
    write_json(
        output.with_suffix(".metrics.json"),
        {
            "schema_version": 1,
            "recording_set_sha256": digest,
            "case_count": len(data["cases"]),
            "metrics": metrics,
            "external_emergency_contact_performed": False,
        },
    )
    acceptance = read_json(acceptance_path)
    if not valid_acceptance(acceptance, digest):
        print(
            "REAL-ROOM EMERGENCY REVIEW REQUIRED; metrics written, no passing or calibration receipt emitted",
            file=sys.stderr,
        )
        return 1

    cases = [
        *recording_results(data["cases"], acceptance["thresholds"]),
        *threshold_results(metrics, acceptance["thresholds"]),
    ]
    benchmark_receipt = {
        "schema_version": 2,
        "suite_id": "stable_real_environment_emergency",
        "status": "reviewed",
        "generated_at_utc": datetime.now(timezone.utc).isoformat(),
        "environment": data["environment"],
        "recording_set_sha256": digest,
        "reviewed_at_unix_ms": acceptance["reviewed_at_unix_ms"],
        "reviewed_by_owner": True,
        "external_emergency_contact_performed": False,
        "runtime_artifact": data["runtime_artifact"],
        "implementation_binding": implementation_binding(
            REPO_ROOT, "stable_real_environment_emergency"
        ),
        "metrics": metrics,
        "cases": cases,
    }
    write_json(output, benchmark_receipt, refuse_overwrite=True)
    passed = sum(case["passed"] for case in cases)
    print(f"EMERGENCY REAL ROOM {passed}/{len(cases)}")
    print(f"receipt: {output}")
    if passed != len(cases):
        print("reviewed cases did not pass; no loadable calibration emitted", file=sys.stderr)
        return 1
    write_json(
        calibration_output,
        calibration_receipt(data, acceptance, digest),
        refuse_overwrite=True,
        mode=0o600,
    )
    print(f"reviewed calibration: {calibration_output}")
    return 0


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    root.add_argument("--results", required=True)
    root.add_argument("--acceptance", required=True)
    root.add_argument("--output", required=True)
    root.add_argument("--calibration-output", required=True)
    return root


if __name__ == "__main__":
    try:
        raise SystemExit(run(parser().parse_args()))
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"real emergency benchmark: {error}", file=sys.stderr)
        raise SystemExit(2)
