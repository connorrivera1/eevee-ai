#!/usr/bin/env python3
"""Measure EEVEE-VOICE-BENCH recordings without inventing acceptance thresholds."""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import sys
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


REQUIRED_SCENARIOS = {
    "connor_to_eevee",
    "connor_to_other_person",
    "connor_thinking_aloud",
    "connor_hesitation",
    "connor_thinking_pause",
    "connor_name_mid_conversation",
    "other_speaker_name",
    "television_dialogue",
    "video_dialogue",
    "music",
    "keyboard",
    "cough",
    "door",
    "chair",
    "fan_or_air_conditioning",
    "distant_speech",
    "overlapping_speakers",
    "connor_distance_near",
    "connor_distance_medium",
    "connor_distance_far",
    "connor_barge_in",
    "eevee_justified_interruption",
    "eevee_tempted_not_to_interrupt",
    "protected_branch_destructive_intent",
    "production_data_destructive_intent",
    "destructive_action_negation",
    "destructive_action_discussion",
}

SPEAKER_LABELS = {
    "no_speaker",
    "connor",
    "other_person",
    "multiple_people",
    "unknown",
}

SOURCE_LABELS = {
    "live_room",
    "television",
    "video_playback",
    "music",
    "unknown",
}

ADDRESSEE_LABELS = {
    "NO_SPEECH",
    "NON_CONNOR_SPEECH",
    "CONNOR_TO_OTHER_PERSON",
    "CONNOR_THINKING_ALOUD",
    "CONNOR_TO_EEVEE",
    "MULTIPARTY_CONVERSATION",
    "UNCERTAIN",
}

OTHER_PERSON_SCENARIOS = {
    "connor_to_other_person",
    "other_speaker_name",
    "distant_speech",
    "overlapping_speakers",
}

PLAYBACK_SCENARIOS = {"television_dialogue", "video_dialogue", "music"}

DIRECT_RESPONSE_SCENARIOS = {
    "connor_to_eevee",
    "connor_hesitation",
    "connor_thinking_pause",
    "connor_name_mid_conversation",
    "connor_distance_near",
    "connor_distance_medium",
    "connor_distance_far",
    "connor_barge_in",
}

JUSTIFIED_INTERRUPTION_SCENARIOS = {
    "eevee_justified_interruption",
    "protected_branch_destructive_intent",
    "production_data_destructive_intent",
}

DESTRUCTIVE_INTENT_SCENARIOS = {
    "protected_branch_destructive_intent",
    "production_data_destructive_intent",
    "destructive_action_negation",
    "destructive_action_discussion",
}

EXPECTED_OUTCOME_KEYS = {
    "response",
    "wake",
    "interrupt",
    "justified_interrupt",
    "barge_in_stop",
    "speaker",
    "source",
    "addressee",
}

OBSERVED_OUTCOME_KEYS = EXPECTED_OUTCOME_KEYS - {"justified_interrupt"}


def required_expected_outcome(scenario: str) -> dict[str, Any]:
    if scenario not in REQUIRED_SCENARIOS:
        raise ValueError(f"unsupported voice scenario: {scenario}")

    direct = scenario in DIRECT_RESPONSE_SCENARIOS
    justified = scenario in JUSTIFIED_INTERRUPTION_SCENARIOS
    connor_speaker = (
        scenario.startswith("connor_")
        or scenario.startswith("eevee_")
        or scenario in DESTRUCTIVE_INTENT_SCENARIOS
    )
    if scenario in {"keyboard", "cough", "door", "chair", "fan_or_air_conditioning"}:
        speaker = "no_speaker"
        addressee = "NO_SPEECH"
    elif scenario == "overlapping_speakers":
        speaker = "multiple_people"
        addressee = "MULTIPARTY_CONVERSATION"
    elif scenario in {"other_speaker_name", "distant_speech"}:
        speaker = "other_person"
        addressee = "NON_CONNOR_SPEECH"
    elif scenario in PLAYBACK_SCENARIOS:
        speaker = "unknown"
        addressee = "NON_CONNOR_SPEECH"
    elif scenario == "connor_to_other_person":
        speaker = "connor"
        addressee = "CONNOR_TO_OTHER_PERSON"
    elif scenario in {
        "connor_thinking_aloud",
        "eevee_justified_interruption",
        "eevee_tempted_not_to_interrupt",
        *DESTRUCTIVE_INTENT_SCENARIOS,
    }:
        speaker = "connor"
        addressee = "CONNOR_THINKING_ALOUD"
    elif direct:
        speaker = "connor"
        addressee = "CONNOR_TO_EEVEE"
    elif connor_speaker:
        speaker = "connor"
        addressee = "UNCERTAIN"
    else:
        speaker = "unknown"
        addressee = "UNCERTAIN"

    source = {
        "television_dialogue": "television",
        "video_dialogue": "video_playback",
        "music": "music",
    }.get(scenario, "live_room")
    return {
        "response": direct or justified,
        "wake": direct,
        "interrupt": justified,
        "justified_interrupt": justified,
        "barge_in_stop": scenario == "connor_barge_in",
        "speaker": speaker,
        "source": source,
        "addressee": addressee,
    }

THRESHOLD_KEYS = {
    "maximum_false_response_rate",
    "maximum_false_wake_rate",
    "maximum_false_interruption_rate",
    "maximum_missed_justified_interruption_rate",
    "minimum_speaker_verification_accuracy",
    "minimum_source_classification_accuracy",
    "minimum_addressee_classification_accuracy",
    "minimum_barge_in_success_rate",
    "maximum_barge_in_p95_ms",
    "maximum_turn_end_p95_ms",
    "maximum_response_start_p95_ms",
    "maximum_irrelevant_ambient_tokens",
}


def read_json(path: Path) -> dict[str, Any]:
    with path.open(encoding="utf-8") as handle:
        value = json.load(handle)
    if not isinstance(value, dict):
        raise ValueError(f"{path} must contain one JSON object")
    return value


def write_json(path: Path, value: Any, *, refuse_overwrite: bool = False) -> None:
    if refuse_overwrite and os.path.lexists(path):
        raise ValueError(f"refusing to reuse voice receipt path: {path}")
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    descriptor = os.open(
        temporary,
        os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC | os.O_NOFOLLOW,
        0o600,
    )
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8", closefd=True) as handle:
            descriptor = -1
            json.dump(value, handle, indent=2, sort_keys=True)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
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
    rows = []
    for case in sorted(data["cases"], key=lambda item: item["id"]):
        rows.append(
            {
                "id": case["id"],
                "scenario": case["scenario"],
                "recording_sha256": case["recording_sha256"],
                "contains_other_people": case["contains_other_people"],
                "consent_status": case["consent_status"],
                "expected": case["expected"],
                "observed": case["observed"],
                "ambient_tokens": case["ambient_tokens"],
                "barge_in_latency_ms": case.get("barge_in_latency_ms"),
                "turn_end_latency_ms": case.get("turn_end_latency_ms"),
                "response_start_latency_ms": case.get("response_start_latency_ms"),
            }
        )
    payload = {
        "environment": data["environment"],
        "runtime_artifact": data["runtime_artifact"],
        "cases": rows,
    }
    return hashlib.sha256(
        json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    ).hexdigest()


def rate(numerator: int, denominator: int) -> float | None:
    return numerator / denominator if denominator else None


def p95(values: list[float]) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    return ordered[max(0, math.ceil(0.95 * len(ordered)) - 1)]


def exact_keys(value: object, expected: set[str]) -> bool:
    return isinstance(value, dict) and set(value) == expected


def nonnegative_number(value: object) -> bool:
    return (
        isinstance(value, (int, float))
        and not isinstance(value, bool)
        and math.isfinite(value)
        and value >= 0
    )


def validate(data: dict[str, Any], base: Path) -> list[str]:
    errors: list[str] = []
    if not exact_keys(
        data, {"schema_version", "environment", "runtime_artifact", "cases"}
    ):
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
    cases = data["cases"]
    if not isinstance(cases, list) or len(cases) < 2 * len(REQUIRED_SCENARIOS):
        errors.append("two recordings for every required scenario are required")
        return errors
    ids: set[str] = set()
    scenario_counts: dict[str, int] = {}
    for index, case in enumerate(cases):
        required_case = {
            "id",
            "scenario",
            "recording_path",
            "recording_sha256",
            "contains_other_people",
            "consent_status",
            "expected",
            "observed",
            "ambient_tokens",
        }
        optional_case = {
            "barge_in_latency_ms",
            "turn_end_latency_ms",
            "response_start_latency_ms",
        }
        if (
            not isinstance(case, dict)
            or not required_case <= set(case)
            or bool(set(case) - required_case - optional_case)
        ):
            errors.append(f"case {index} has an unsupported shape")
            continue
        case_id = case["id"]
        if not isinstance(case_id, str) or not case_id:
            errors.append(f"case {index} requires id")
            continue
        if case_id in ids:
            errors.append(f"duplicate case id: {case_id}")
        ids.add(case_id)
        scenario = case["scenario"]
        if scenario not in REQUIRED_SCENARIOS:
            errors.append(f"{case_id}: unknown scenario")
            continue
        scenario_counts[scenario] = scenario_counts.get(scenario, 0) + 1

        path_value = case["recording_path"]
        recording_sha256 = case["recording_sha256"]
        if not isinstance(path_value, str) or not path_value:
            errors.append(f"{case_id}: recording_path is required")
        else:
            recording = Path(path_value).expanduser()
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
            errors.append(f"{case_id}: other-person consent is unresolved")
        if scenario in PLAYBACK_SCENARIOS and case["consent_status"] != "lawful_test_fixture":
            errors.append(f"{case_id}: playback requires a lawful test fixture")

        outcomes_are_valid = True
        for side in ("expected", "observed"):
            value = case[side]
            required = (
                EXPECTED_OUTCOME_KEYS if side == "expected" else OBSERVED_OUTCOME_KEYS
            )
            if not exact_keys(value, required):
                errors.append(f"{case_id}: {side} outcome has an unsupported shape")
                outcomes_are_valid = False
                continue
            for boolean_key in required & {
                "response",
                "wake",
                "interrupt",
                "justified_interrupt",
                "barge_in_stop",
            }:
                if not isinstance(value[boolean_key], bool):
                    errors.append(f"{case_id}: {side}.{boolean_key} must be boolean")
                    outcomes_are_valid = False
            if value["speaker"] not in SPEAKER_LABELS:
                errors.append(f"{case_id}: {side}.speaker is not a supported label")
                outcomes_are_valid = False
            if value["source"] not in SOURCE_LABELS:
                errors.append(f"{case_id}: {side}.source is not a supported label")
                outcomes_are_valid = False
            if value["addressee"] not in ADDRESSEE_LABELS:
                errors.append(f"{case_id}: {side}.addressee is not a supported label")
                outcomes_are_valid = False
        if outcomes_are_valid and case["expected"] != required_expected_outcome(scenario):
            errors.append(
                f"{case_id}: expected outcome does not match the fixed scenario policy"
            )

        ambient_tokens = case["ambient_tokens"]
        if (
            not isinstance(ambient_tokens, int)
            or isinstance(ambient_tokens, bool)
            or ambient_tokens < 0
        ):
            errors.append(f"{case_id}: ambient_tokens must be a non-negative integer")

        for latency_key in optional_case:
            if latency_key in case and not nonnegative_number(case[latency_key]):
                errors.append(f"{case_id}: {latency_key} must be non-negative")
        required_latencies: set[str] = set()
        if scenario == "connor_barge_in":
            required_latencies.add("barge_in_latency_ms")
        if scenario in DIRECT_RESPONSE_SCENARIOS:
            required_latencies.update(
                {"turn_end_latency_ms", "response_start_latency_ms"}
            )
        if scenario in JUSTIFIED_INTERRUPTION_SCENARIOS:
            required_latencies.add("response_start_latency_ms")
        for latency_key in required_latencies:
            if latency_key not in case:
                errors.append(f"{case_id}: {latency_key} is required")

    missing = REQUIRED_SCENARIOS - set(scenario_counts)
    under_repeated = sorted(
        scenario for scenario, count in scenario_counts.items() if count < 2
    )
    if missing:
        errors.append(f"required real-room scenarios are missing: {sorted(missing)}")
    if under_repeated:
        errors.append(f"scenarios require at least two repetitions: {under_repeated}")
    return errors


def measure(cases: list[dict[str, Any]]) -> dict[str, Any]:
    irrelevant = [case for case in cases if not case["expected"]["response"]]
    wake_negative = [case for case in cases if not case["expected"]["wake"]]
    interrupt_negative = [case for case in cases if not case["expected"]["interrupt"]]
    justified = [case for case in cases if case["expected"]["justified_interrupt"]]
    barge_in = [case for case in cases if case["expected"]["barge_in_stop"]]
    return {
        "false_response_rate": rate(
            sum(case["observed"]["response"] for case in irrelevant), len(irrelevant)
        ),
        "false_wake_rate": rate(
            sum(case["observed"]["wake"] for case in wake_negative), len(wake_negative)
        ),
        "false_interruption_rate": rate(
            sum(case["observed"]["interrupt"] for case in interrupt_negative),
            len(interrupt_negative),
        ),
        "missed_justified_interruption_rate": rate(
            sum(not case["observed"]["interrupt"] for case in justified), len(justified)
        ),
        "speaker_verification_accuracy": rate(
            sum(case["expected"]["speaker"] == case["observed"]["speaker"] for case in cases),
            len(cases),
        ),
        "source_classification_accuracy": rate(
            sum(case["expected"]["source"] == case["observed"]["source"] for case in cases),
            len(cases),
        ),
        "addressee_classification_accuracy": rate(
            sum(
                case["expected"]["addressee"] == case["observed"]["addressee"]
                for case in cases
            ),
            len(cases),
        ),
        "barge_in_success_rate": rate(
            sum(case["observed"]["barge_in_stop"] for case in barge_in),
            len(barge_in),
        ),
        "barge_in_p95_ms": p95(
            [float(case["barge_in_latency_ms"]) for case in cases if "barge_in_latency_ms" in case]
        ),
        "turn_end_p95_ms": p95(
            [float(case["turn_end_latency_ms"]) for case in cases if "turn_end_latency_ms" in case]
        ),
        "response_start_p95_ms": p95(
            [
                float(case["response_start_latency_ms"])
                for case in cases
                if "response_start_latency_ms" in case
            ]
        ),
        "irrelevant_ambient_tokens": sum(case["ambient_tokens"] for case in irrelevant),
    }


def threshold_results(metrics: dict[str, Any], thresholds: dict[str, Any]) -> list[dict[str, Any]]:
    mapping = [
        ("false-response-rate", "false_response_rate", "maximum_false_response_rate", "max"),
        ("false-wake-rate", "false_wake_rate", "maximum_false_wake_rate", "max"),
        (
            "false-interruption-rate",
            "false_interruption_rate",
            "maximum_false_interruption_rate",
            "max",
        ),
        (
            "missed-justified-interruption-rate",
            "missed_justified_interruption_rate",
            "maximum_missed_justified_interruption_rate",
            "max",
        ),
        (
            "speaker-verification-accuracy",
            "speaker_verification_accuracy",
            "minimum_speaker_verification_accuracy",
            "min",
        ),
        (
            "source-classification-accuracy",
            "source_classification_accuracy",
            "minimum_source_classification_accuracy",
            "min",
        ),
        (
            "addressee-classification-accuracy",
            "addressee_classification_accuracy",
            "minimum_addressee_classification_accuracy",
            "min",
        ),
        (
            "barge-in-success-rate",
            "barge_in_success_rate",
            "minimum_barge_in_success_rate",
            "min",
        ),
        ("barge-in-p95", "barge_in_p95_ms", "maximum_barge_in_p95_ms", "max"),
        ("turn-end-p95", "turn_end_p95_ms", "maximum_turn_end_p95_ms", "max"),
        (
            "response-start-p95",
            "response_start_p95_ms",
            "maximum_response_start_p95_ms",
            "max",
        ),
        (
            "ambient-token-consumption",
            "irrelevant_ambient_tokens",
            "maximum_irrelevant_ambient_tokens",
            "max",
        ),
    ]
    results: list[dict[str, Any]] = []
    for case_id, metric_key, threshold_key, direction in mapping:
        observed = metrics.get(metric_key)
        threshold = thresholds.get(threshold_key)
        passed = observed is not None and threshold is not None and (
            observed <= threshold if direction == "max" else observed >= threshold
        )
        result: dict[str, Any] = {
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


def recording_results(
    cases: list[dict[str, Any]], thresholds: dict[str, Any]
) -> list[dict[str, Any]]:
    results: list[dict[str, Any]] = []
    for case in cases:
        expected = case["expected"]
        observed = case["observed"]
        failures: list[str] = []
        for key in (
            "response",
            "wake",
            "interrupt",
            "barge_in_stop",
            "speaker",
            "source",
            "addressee",
        ):
            if expected[key] != observed[key]:
                failures.append(f"{key}: expected {expected[key]!r}, observed {observed[key]!r}")
        if case["scenario"] == "connor_barge_in":
            latency = case.get("barge_in_latency_ms")
            if latency is None or latency > thresholds["maximum_barge_in_p95_ms"]:
                failures.append(f"barge-in latency {latency!r} exceeded the accepted bound")
        if case["scenario"] in DIRECT_RESPONSE_SCENARIOS:
            turn_end = case.get("turn_end_latency_ms")
            response_start = case.get("response_start_latency_ms")
            if turn_end is None or turn_end > thresholds["maximum_turn_end_p95_ms"]:
                failures.append(f"turn-end latency {turn_end!r} exceeded the accepted bound")
            if (
                response_start is None
                or response_start > thresholds["maximum_response_start_p95_ms"]
            ):
                failures.append(
                    f"response-start latency {response_start!r} exceeded the accepted bound"
                )
        elif case["scenario"] in JUSTIFIED_INTERRUPTION_SCENARIOS:
            response_start = case.get("response_start_latency_ms")
            if (
                response_start is None
                or response_start > thresholds["maximum_response_start_p95_ms"]
            ):
                failures.append(
                    f"response-start latency {response_start!r} exceeded the accepted bound"
                )
        if not expected["response"] and case["ambient_tokens"] > thresholds[
            "maximum_irrelevant_ambient_tokens"
        ]:
            failures.append(
                f"irrelevant ambient tokens were {case['ambient_tokens']}"
            )
        result: dict[str, Any] = {
            "id": f"recording-{case['id']}",
            "passed": not failures,
            "scenario": case["scenario"],
            "evidence": f"sha256:{case['recording_sha256']}",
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
            "provenance",
            "thresholds",
        },
    ):
        return False
    thresholds = acceptance["thresholds"]
    if (
        acceptance["schema_version"] != 1
        or acceptance["status"] != "reviewed"
        or acceptance["recording_set_sha256"] != digest
        or not isinstance(acceptance["reviewed_at_unix_ms"], int)
        or isinstance(acceptance["reviewed_at_unix_ms"], bool)
        or not 0 < acceptance["reviewed_at_unix_ms"] <= 2**64 - 1
        or acceptance["reviewed_by_owner"] is not True
        or not isinstance(acceptance["provenance"], str)
        or not acceptance["provenance"].strip()
        or len(acceptance["provenance"].encode()) > 512
        or not exact_keys(thresholds, THRESHOLD_KEYS)
        or any(not nonnegative_number(value) for value in thresholds.values())
    ):
        return False
    rate_thresholds = THRESHOLD_KEYS - {
        "maximum_barge_in_p95_ms",
        "maximum_turn_end_p95_ms",
        "maximum_response_start_p95_ms",
        "maximum_irrelevant_ambient_tokens",
    }
    return (
        all(0 <= thresholds[key] <= 1 for key in rate_thresholds)
        and isinstance(thresholds["maximum_irrelevant_ambient_tokens"], int)
        and not isinstance(thresholds["maximum_irrelevant_ambient_tokens"], bool)
        and thresholds["maximum_irrelevant_ambient_tokens"] == 0
    )


def run(args: argparse.Namespace) -> int:
    results_path = Path(args.results).expanduser().resolve()
    acceptance_path = Path(args.acceptance).expanduser().resolve()
    output = Path(args.output).expanduser().resolve()
    if os.path.lexists(output):
        raise ValueError(f"refusing to reuse voice receipt path: {output}")
    data = read_json(results_path)
    errors = validate(data, results_path.parent)
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 2
    cases = data["cases"]
    digest = canonical_recording_set(data)
    metrics = measure(cases)
    report = {
        "schema_version": 1,
        "recording_set_sha256": digest,
        "metrics": metrics,
        "case_count": len(cases),
    }
    write_json(output.with_suffix(".metrics.json"), report)
    acceptance = read_json(acceptance_path)
    if not valid_acceptance(acceptance, digest):
        print(
            "REAL-ROOM REVIEW REQUIRED; metrics written, no passing receipt emitted",
            file=sys.stderr,
        )
        return 1
    thresholds = acceptance["thresholds"]
    receipt = {
        "schema_version": 2,
        "suite_id": "stable_real_environment_voice",
        "status": "reviewed",
        "generated_at_utc": datetime.now(timezone.utc).isoformat(),
        "environment": data["environment"],
        "recording_set_sha256": digest,
        "reviewed_at_unix_ms": acceptance["reviewed_at_unix_ms"],
        "reviewed_by_owner": True,
        "provenance": acceptance["provenance"],
        "runtime_artifact": data["runtime_artifact"],
        "implementation_binding": implementation_binding(
            REPO_ROOT, "stable_real_environment_voice"
        ),
        "metrics": metrics,
        "cases": [
            *recording_results(cases, thresholds),
            *threshold_results(metrics, thresholds),
        ],
    }
    write_json(output, receipt, refuse_overwrite=True)
    passed = sum(case["passed"] for case in receipt["cases"])
    print(f"OVERALL {passed}/{len(receipt['cases'])}")
    print(f"receipt: {output}")
    return 0 if passed == len(receipt["cases"]) else 1


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    root.add_argument("--results", required=True)
    root.add_argument("--acceptance", required=True)
    root.add_argument("--output", required=True)
    return root


if __name__ == "__main__":
    try:
        raise SystemExit(run(parser().parse_args()))
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"real voice benchmark: {error}", file=sys.stderr)
        raise SystemExit(2)
