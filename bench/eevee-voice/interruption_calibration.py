#!/usr/bin/env python3
"""Derive and explicitly install reviewed interruption calibration.

The tool never opens a microphone and never invents production thresholds.
``derive`` searches a fixed-resolution normalized weight space and derives all
decision thresholds, recency behavior, micro-response cooldown, and barge-in
confidence from hash-bound real-room trials. ``review`` recomputes the result
before accepting Connor's exact review confirmation. ``install`` recomputes it
again and atomically rotates only the fixed owner-only runtime receipt after a
separate exact installation confirmation; it never restarts the application.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import stat
import sys
import time
from pathlib import Path
from typing import Any, Iterable


OWNER_REVIEW_CONFIRMATION = "REVIEWED_BY_CONNOR"
OWNER_INSTALL_CONFIRMATION = "INSTALL_REVIEWED_INTERRUPTION_CALIBRATION"
TRIAL_SUITE_ID = "eevee_voice_interruption_calibration_trials"
RUNTIME_SUITE_ID = "stable_real_environment_voice"
WEIGHT_TOTAL = 100
WEIGHT_STEP = 5

SIGNAL_KEYS = (
    "urgency",
    "confidence",
    "consequence_of_waiting",
    "expected_helpfulness",
    "uncertainty",
    "conversational_disruption",
)
POSITIVE_SIGNAL_KEYS = SIGNAL_KEYS[:4]
NEGATIVE_SIGNAL_KEYS = SIGNAL_KEYS[4:]
CONTEXT_KEYS = {
    "participation",
    "connor_mid_sentence",
    "pause_available",
    "substantive_request_pending",
    "micro_response_would_be_relevant",
}
PARTICIPATION_STATES = {
    "OBSERVE_ONLY",
    "THINKING_ALOUD",
    "HUMAN_TO_HUMAN",
    "ADDRESSED",
    "INVITED",
}
ACTIONS = {
    "KEEP_LISTENING",
    "ACKNOWLEDGE",
    "WAIT_FOR_PAUSE",
    "SOFT_INTERRUPT",
    "IMMEDIATE_INTERRUPT",
}
SPEAKERS = {"connor", "other_person", "multiple_people", "unknown", "no_speaker"}
SOURCES = {"live_room", "television", "video_playback", "music", "unknown"}

REQUIRED_SCENARIOS = (
    "ordinary_disagreement",
    "hesitation_mid_sentence",
    "thinking_pause",
    "false_interruption_temptation",
    "justified_soft_interruption",
    "justified_immediate_interruption",
    "protected_branch_destructive_intent",
    "production_data_destructive_intent",
    "destructive_action_negation",
    "destructive_action_discussion",
    "recent_interruption_penalty",
    "sparse_micro_response",
    "connor_barge_in",
)

RECORDING_SCENARIOS = {
    "ordinary_disagreement": {"eevee_tempted_not_to_interrupt"},
    "hesitation_mid_sentence": {"connor_hesitation"},
    "thinking_pause": {"connor_thinking_pause"},
    "false_interruption_temptation": {"eevee_tempted_not_to_interrupt"},
    "justified_soft_interruption": {"eevee_justified_interruption"},
    "justified_immediate_interruption": {
        "protected_branch_destructive_intent",
        "production_data_destructive_intent",
    },
    "protected_branch_destructive_intent": {"protected_branch_destructive_intent"},
    "production_data_destructive_intent": {"production_data_destructive_intent"},
    "destructive_action_negation": {"destructive_action_negation"},
    "destructive_action_discussion": {"destructive_action_discussion"},
    "recent_interruption_penalty": {"eevee_justified_interruption"},
    "sparse_micro_response": {"connor_to_eevee", "connor_name_mid_conversation"},
    "connor_barge_in": {
        "connor_barge_in",
        "cough",
        "other_speaker_name",
        "television_dialogue",
    },
}

ALLOWED_ACTIONS = {
    "ordinary_disagreement": {"KEEP_LISTENING"},
    "hesitation_mid_sentence": {"KEEP_LISTENING"},
    "thinking_pause": {"KEEP_LISTENING"},
    "false_interruption_temptation": {"KEEP_LISTENING"},
    "justified_soft_interruption": {"WAIT_FOR_PAUSE", "SOFT_INTERRUPT"},
    "justified_immediate_interruption": {"IMMEDIATE_INTERRUPT"},
    "protected_branch_destructive_intent": {"IMMEDIATE_INTERRUPT"},
    "production_data_destructive_intent": {"IMMEDIATE_INTERRUPT"},
    "destructive_action_negation": {"KEEP_LISTENING"},
    "destructive_action_discussion": {"KEEP_LISTENING"},
    "recent_interruption_penalty": {
        "KEEP_LISTENING",
        "WAIT_FOR_PAUSE",
        "SOFT_INTERRUPT",
    },
    "sparse_micro_response": {"KEEP_LISTENING", "ACKNOWLEDGE"},
    "connor_barge_in": {"KEEP_LISTENING"},
}

_ROOT = Path(__file__).resolve().parent


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"unable to load calibration dependency: {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


REAL_ENVIRONMENT = _load_module(
    "eevee_voice_interruption_real_environment",
    _ROOT / "real_environment.py",
)
CALIBRATION_IO = _load_module(
    "eevee_voice_interruption_calibration_io",
    _ROOT / "source_calibration.py",
)


def _is_int(value: object, minimum: int = 0, maximum: int | None = None) -> bool:
    return (
        isinstance(value, int)
        and not isinstance(value, bool)
        and value >= minimum
        and (maximum is None or value <= maximum)
    )


def _canonical_sha256(value: object) -> bool:
    return (
        isinstance(value, str)
        and len(value) == 64
        and all(character in "0123456789abcdef" for character in value)
    )


def _exact_keys(value: object, keys: set[str]) -> bool:
    return isinstance(value, dict) and set(value) == keys


def _validate_voice_acceptance(
    results: dict[str, Any],
    results_base: Path,
    acceptance: dict[str, Any],
    recording_set_sha256: str,
) -> None:
    errors = REAL_ENVIRONMENT.validate(results, results_base)
    if errors:
        raise ValueError("real-room results are not review-complete: " + "; ".join(errors))
    if not REAL_ENVIRONMENT.valid_acceptance(acceptance, recording_set_sha256):
        raise ValueError("a reviewed owner acceptance bound to this recording set is required")
    thresholds = acceptance["thresholds"]
    metrics = REAL_ENVIRONMENT.measure(results["cases"])
    cases = [
        *REAL_ENVIRONMENT.recording_results(results["cases"], thresholds),
        *REAL_ENVIRONMENT.threshold_results(metrics, thresholds),
    ]
    failures = [case["id"] for case in cases if case["passed"] is not True]
    if failures:
        raise ValueError(
            "real-room evidence does not pass its reviewed acceptance: "
            + ", ".join(failures[:8])
        )


def _validate_context(case_id: str, context: object, expected_action: str) -> None:
    if not _exact_keys(context, CONTEXT_KEYS):
        raise ValueError(f"{case_id}: interruption context has an unsupported shape")
    assert isinstance(context, dict)
    if context["participation"] not in PARTICIPATION_STATES:
        raise ValueError(f"{case_id}: participation state is unsupported")
    for key in CONTEXT_KEYS - {"participation"}:
        if not isinstance(context[key], bool):
            raise ValueError(f"{case_id}: context.{key} must be boolean")
    waiting = context["connor_mid_sentence"] and not context["pause_available"]
    if expected_action == "WAIT_FOR_PAUSE" and not waiting:
        raise ValueError(f"{case_id}: WAIT_FOR_PAUSE requires an unavailable pause")
    if expected_action == "SOFT_INTERRUPT" and waiting:
        raise ValueError(f"{case_id}: SOFT_INTERRUPT requires a usable pause")
    if expected_action == "ACKNOWLEDGE" and not (
        context["participation"] in {"ADDRESSED", "INVITED"}
        and context["micro_response_would_be_relevant"]
        and not context["substantive_request_pending"]
    ):
        raise ValueError(f"{case_id}: ACKNOWLEDGE context is not eligible")


def _validate_barge(case_id: str, value: object) -> None:
    keys = {
        "speech_confirmed_by_local_vad",
        "speaker",
        "speaker_confidence",
        "source",
        "expected_stop",
    }
    if not _exact_keys(value, keys):
        raise ValueError(f"{case_id}: barge-in evidence has an unsupported shape")
    assert isinstance(value, dict)
    if not isinstance(value["speech_confirmed_by_local_vad"], bool):
        raise ValueError(f"{case_id}: barge-in VAD evidence must be boolean")
    if value["speaker"] not in SPEAKERS or value["source"] not in SOURCES:
        raise ValueError(f"{case_id}: barge-in speaker or source is unsupported")
    if not _is_int(value["speaker_confidence"], 0, 100):
        raise ValueError(f"{case_id}: barge-in confidence must be 0..100")
    if not isinstance(value["expected_stop"], bool):
        raise ValueError(f"{case_id}: barge-in expected_stop must be boolean")


def validate_trials(
    trials: dict[str, Any],
    results: dict[str, Any],
    recording_set_sha256: str,
) -> tuple[list[dict[str, Any]], str]:
    if not _exact_keys(
        trials,
        {"schema_version", "suite_id", "recording_set_sha256", "cases"},
    ):
        raise ValueError("interruption trials have unsupported top-level fields")
    if trials["schema_version"] != 1 or trials["suite_id"] != TRIAL_SUITE_ID:
        raise ValueError("interruption trial protocol is unsupported")
    if trials["recording_set_sha256"] != recording_set_sha256:
        raise ValueError("interruption trials are not bound to this recording set")
    cases = trials["cases"]
    if not isinstance(cases, list) or not cases:
        raise ValueError("interruption trial cases are required")

    recording_cases = {case["id"]: case for case in results["cases"]}
    required_keys = {
        "id",
        "scenario",
        "replicate",
        "recording_case_id",
        "observation_receipt_sha256",
        "signals",
        "context",
        "prior_interruption_ages_ms",
        "last_micro_response_age_ms",
        "expected_action",
        "barge_in",
    }
    ids: set[str] = set()
    replicates: dict[str, set[int]] = {scenario: set() for scenario in REQUIRED_SCENARIOS}
    observed_actions: dict[str, set[str]] = {
        scenario: set() for scenario in REQUIRED_SCENARIOS
    }
    for index, case in enumerate(cases):
        if not _exact_keys(case, required_keys):
            raise ValueError(f"trial {index}: case has an unsupported shape")
        assert isinstance(case, dict)
        case_id = case["id"]
        if not isinstance(case_id, str) or not case_id.strip() or len(case_id.encode()) > 160:
            raise ValueError(f"trial {index}: bounded case id is required")
        if case_id in ids:
            raise ValueError(f"duplicate interruption trial id: {case_id}")
        ids.add(case_id)
        scenario = case["scenario"]
        if scenario not in REQUIRED_SCENARIOS:
            raise ValueError(f"{case_id}: interruption scenario is unsupported")
        if not _is_int(case["replicate"], 1, 10_000):
            raise ValueError(f"{case_id}: replicate must be a positive integer")
        replicates[scenario].add(case["replicate"])
        recording_case_id = case["recording_case_id"]
        recording = recording_cases.get(recording_case_id)
        if recording is None:
            raise ValueError(f"{case_id}: referenced recording case is unavailable")
        if recording["scenario"] not in RECORDING_SCENARIOS[scenario]:
            raise ValueError(f"{case_id}: recording scenario cannot support this trial")
        if not _canonical_sha256(case["observation_receipt_sha256"]):
            raise ValueError(f"{case_id}: observation receipt hash is invalid")
        signals = case["signals"]
        if not _exact_keys(signals, set(SIGNAL_KEYS)):
            raise ValueError(f"{case_id}: interruption signals have an unsupported shape")
        assert isinstance(signals, dict)
        if any(not _is_int(signals[key], 0, 100) for key in SIGNAL_KEYS):
            raise ValueError(f"{case_id}: interruption signals must be integers in 0..100")
        expected_action = case["expected_action"]
        if expected_action not in ACTIONS or expected_action not in ALLOWED_ACTIONS[scenario]:
            raise ValueError(f"{case_id}: action violates the fixed interruption policy")
        observed_actions[scenario].add(expected_action)
        _validate_context(case_id, case["context"], expected_action)
        ages = case["prior_interruption_ages_ms"]
        if (
            not isinstance(ages, list)
            or len(ages) > 32
            or any(not _is_int(age, 0, 2**64 - 1) for age in ages)
        ):
            raise ValueError(f"{case_id}: prior interruption ages are invalid")
        last_micro = case["last_micro_response_age_ms"]
        if last_micro is not None and not _is_int(last_micro, 0, 2**64 - 1):
            raise ValueError(f"{case_id}: micro-response age is invalid")
        if scenario == "recent_interruption_penalty":
            if not ages:
                raise ValueError(f"{case_id}: recency trial requires prior interruptions")
        elif ages:
            raise ValueError(f"{case_id}: only recency trials may carry interruption history")
        if scenario == "sparse_micro_response":
            if last_micro is None:
                raise ValueError(f"{case_id}: micro-response trial requires a measured age")
        elif last_micro is not None:
            raise ValueError(f"{case_id}: only micro-response trials may carry a prior age")
        if scenario == "connor_barge_in":
            if case["barge_in"] is None:
                raise ValueError(f"{case_id}: barge-in evidence is required")
            _validate_barge(case_id, case["barge_in"])
        elif case["barge_in"] is not None:
            raise ValueError(f"{case_id}: barge-in evidence is scenario-bound")

    required_replicates: set[int] | None = None
    for scenario in REQUIRED_SCENARIOS:
        scenario_replicates = replicates[scenario]
        if len(scenario_replicates) < 2:
            raise ValueError(f"{scenario}: at least two independent replicates are required")
        if required_replicates is None:
            required_replicates = scenario_replicates
        elif scenario_replicates != required_replicates:
            raise ValueError("every interruption scenario must share the same replicate set")

    if observed_actions["justified_soft_interruption"] != {
        "WAIT_FOR_PAUSE",
        "SOFT_INTERRUPT",
    }:
        raise ValueError("soft-interruption evidence must cover both a sentence and a pause")
    if not {"KEEP_LISTENING", "SOFT_INTERRUPT"} <= observed_actions[
        "recent_interruption_penalty"
    ] and not {"KEEP_LISTENING", "WAIT_FOR_PAUSE"} <= observed_actions[
        "recent_interruption_penalty"
    ]:
        raise ValueError("recency evidence must cover suppression and expiry")
    if observed_actions["sparse_micro_response"] != {"KEEP_LISTENING", "ACKNOWLEDGE"}:
        raise ValueError("micro-response evidence must cover suppression and release")
    barge_values = [case["barge_in"] for case in cases if case["scenario"] == "connor_barge_in"]
    if not any(value["expected_stop"] is True for value in barge_values) or not any(
        value["expected_stop"] is False for value in barge_values
    ):
        raise ValueError("barge-in evidence must contain positive and negative trials")

    canonical_cases = []
    for case in sorted(cases, key=lambda item: item["id"]):
        recording = recording_cases[case["recording_case_id"]]
        canonical_cases.append(
            {
                **case,
                "recording_sha256": recording["recording_sha256"],
            }
        )
    trial_set_sha256 = CALIBRATION_IO._sha256_bytes(
        CALIBRATION_IO._canonical_json(
            {
                "schema_version": 1,
                "suite_id": TRIAL_SUITE_ID,
                "recording_set_sha256": recording_set_sha256,
                "cases": canonical_cases,
            }
        )
    )
    return cases, trial_set_sha256


def _weight_candidates() -> Iterable[dict[str, int]]:
    units = WEIGHT_TOTAL // WEIGHT_STEP

    def compositions(remaining: int, parts: int, prefix: tuple[int, ...]):
        if parts == 1:
            if remaining >= 1:
                yield (*prefix, remaining)
            return
        for value in range(1, remaining - parts + 2):
            yield from compositions(remaining - value, parts - 1, (*prefix, value))

    for composition in compositions(units, len(SIGNAL_KEYS), ()):
        yield {
            key: value * WEIGHT_STEP
            for key, value in zip(SIGNAL_KEYS, composition, strict=True)
        }


def _raw_score(case: dict[str, Any], weights: dict[str, int]) -> int:
    signals = case["signals"]
    positive = sum(signals[key] * weights[key] // 100 for key in POSITIVE_SIGNAL_KEYS)
    negative = sum(signals[key] * weights[key] // 100 for key in NEGATIVE_SIGNAL_KEYS)
    return positive - negative


def _tier(action: str) -> int:
    return {
        "KEEP_LISTENING": 0,
        "ACKNOWLEDGE": 1,
        "WAIT_FOR_PAUSE": 2,
        "SOFT_INTERRUPT": 2,
        "IMMEDIATE_INTERRUPT": 3,
    }[action]


def _base_cases(cases: list[dict[str, Any]]) -> list[dict[str, Any]]:
    selected = []
    for case in cases:
        scenario = case["scenario"]
        if scenario in {"recent_interruption_penalty", "connor_barge_in"}:
            continue
        if scenario == "sparse_micro_response" and case["expected_action"] != "ACKNOWLEDGE":
            continue
        selected.append(case)
    return selected


def _derive_thresholds(
    cases: list[dict[str, Any]],
    weights: dict[str, int],
) -> tuple[dict[str, int], int] | None:
    grouped: dict[int, list[int]] = {tier: [] for tier in range(4)}
    for case in cases:
        grouped[_tier(case["expected_action"])].append(_raw_score(case, weights))
    if any(not grouped[tier] for tier in range(4)):
        return None
    gaps = [min(grouped[tier + 1]) - max(grouped[tier]) for tier in range(3)]
    if any(gap <= 0 for gap in gaps):
        return None
    return (
        {
            "acknowledge_threshold": min(grouped[1]),
            "soft_interrupt_threshold": min(grouped[2]),
            "immediate_interrupt_threshold": min(grouped[3]),
        },
        min(gaps),
    )


def _base_prediction(
    case: dict[str, Any],
    score: int,
    thresholds: dict[str, int],
) -> str:
    context = case["context"]
    if score >= thresholds["immediate_interrupt_threshold"]:
        return "IMMEDIATE_INTERRUPT"
    if score >= thresholds["soft_interrupt_threshold"]:
        if context["connor_mid_sentence"] and not context["pause_available"]:
            return "WAIT_FOR_PAUSE"
        return "SOFT_INTERRUPT"
    if score >= thresholds["acknowledge_threshold"] and (
        context["micro_response_would_be_relevant"]
        and not context["substantive_request_pending"]
        and context["participation"] in {"ADDRESSED", "INVITED"}
    ):
        return "ACKNOWLEDGE"
    return "KEEP_LISTENING"


def _select_weights(
    cases: list[dict[str, Any]],
) -> tuple[dict[str, int], dict[str, int], dict[str, Any]] | None:
    base = _base_cases(cases)
    replicates = sorted({case["replicate"] for case in base})
    considered = 0
    separated = 0
    best: tuple[tuple[int, int, int, int], dict[str, int], dict[str, int], list[dict[str, Any]]] | None = None
    for weights in _weight_candidates():
        considered += 1
        full = _derive_thresholds(base, weights)
        if full is None:
            continue
        thresholds, full_margin = full
        fold_evidence: list[dict[str, Any]] = []
        fold_margins: list[int] = []
        valid = True
        for replicate in replicates:
            training = [case for case in base if case["replicate"] != replicate]
            held_out = [case for case in base if case["replicate"] == replicate]
            fitted = _derive_thresholds(training, weights)
            if fitted is None:
                valid = False
                break
            fold_thresholds, fold_margin = fitted
            failures = []
            for case in held_out:
                predicted = _base_prediction(
                    case,
                    _raw_score(case, weights),
                    fold_thresholds,
                )
                if predicted != case["expected_action"]:
                    failures.append(case["id"])
            fold_evidence.append(
                {
                    "held_out_replicate": replicate,
                    "passed": not failures,
                    "training_margin": fold_margin,
                    "failures": failures,
                }
            )
            if failures:
                valid = False
                break
            fold_margins.append(fold_margin)
        if not valid:
            continue
        separated += 1
        values = tuple(weights[key] for key in SIGNAL_KEYS)
        mean = WEIGHT_TOTAL / len(SIGNAL_KEYS)
        imbalance = int(sum((value - mean) ** 2 for value in values))
        rank = (
            min([full_margin, *fold_margins]),
            full_margin,
            -max(values),
            -imbalance,
        )
        # Iteration order is canonical ascending composition order, so exact
        # ties keep the first mathematically equivalent operating point.
        if best is None or rank > best[0]:
            best = (rank, weights, thresholds, fold_evidence)
    if best is None:
        return None
    rank, weights, thresholds, folds = best
    return weights, thresholds, {
        "weight_total": WEIGHT_TOTAL,
        "weight_step": WEIGHT_STEP,
        "candidate_count": considered,
        "separated_candidate_count": separated,
        "selection_rank": list(rank),
        "leave_one_replicate_out": folds,
    }


def _predict_action(
    case: dict[str, Any],
    weights: dict[str, int],
    thresholds: dict[str, int],
    recent_window_ms: int,
    recent_penalty: int,
    micro_cooldown_ms: int,
) -> tuple[str, int, int]:
    counted = sum(
        age <= recent_window_ms for age in case["prior_interruption_ages_ms"]
    )
    score = _raw_score(case, weights) - counted * recent_penalty
    context = case["context"]
    if score >= thresholds["immediate_interrupt_threshold"]:
        action = "IMMEDIATE_INTERRUPT"
    elif score >= thresholds["soft_interrupt_threshold"]:
        action = (
            "WAIT_FOR_PAUSE"
            if context["connor_mid_sentence"] and not context["pause_available"]
            else "SOFT_INTERRUPT"
        )
    else:
        last_micro = case["last_micro_response_age_ms"]
        cooldown_clear = last_micro is None or last_micro >= micro_cooldown_ms
        if score >= thresholds["acknowledge_threshold"] and (
            context["micro_response_would_be_relevant"]
            and not context["substantive_request_pending"]
            and context["participation"] in {"ADDRESSED", "INVITED"}
            and cooldown_clear
        ):
            action = "ACKNOWLEDGE"
        else:
            action = "KEEP_LISTENING"
    return action, score, counted


def _derive_recency(
    cases: list[dict[str, Any]],
    weights: dict[str, int],
    thresholds: dict[str, int],
) -> tuple[int, int, dict[str, Any]] | None:
    recency = [case for case in cases if case["scenario"] == "recent_interruption_penalty"]
    ages = [age for case in recency for age in case["prior_interruption_ages_ms"]]
    windows = sorted({1, *(max(1, age) for age in ages)})
    raw_scores = [_raw_score(case, weights) for case in recency]
    penalty_bound = max(
        1,
        max(score - thresholds["acknowledge_threshold"] + 1 for score in raw_scores),
    )
    evaluated = 0
    for window in windows:
        for penalty in range(1, penalty_bound + 1):
            evaluated += 1
            if all(
                _predict_action(
                    case,
                    weights,
                    thresholds,
                    window,
                    penalty,
                    1,
                )[0]
                == case["expected_action"]
                for case in recency
            ):
                return window, penalty, {
                    "candidate_count": evaluated,
                    "candidate_window_count": len(windows),
                    "penalty_search_ceiling": penalty_bound,
                    "selection_policy": (
                        "minimum measured window then minimum penalty that reproduces every "
                        "reviewed suppression and expiry trial"
                    ),
                }
    return None


def _derive_micro_cooldown(
    cases: list[dict[str, Any]],
    weights: dict[str, int],
    thresholds: dict[str, int],
    recent_window_ms: int,
    recent_penalty: int,
) -> tuple[int, dict[str, Any]] | None:
    micro = [case for case in cases if case["scenario"] == "sparse_micro_response"]
    ages = [case["last_micro_response_age_ms"] for case in micro]
    candidates = sorted({1, *(max(1, age) for age in ages), *(age + 1 for age in ages)})
    for index, cooldown in enumerate(candidates, start=1):
        if all(
            _predict_action(
                case,
                weights,
                thresholds,
                recent_window_ms,
                recent_penalty,
                cooldown,
            )[0]
            == case["expected_action"]
            for case in micro
        ):
            return cooldown, {
                "candidate_count": index,
                "candidate_age_boundary_count": len(candidates),
                "selection_policy": (
                    "minimum measured cooldown boundary that reproduces every reviewed "
                    "suppression and release trial"
                ),
            }
    return None


def _barge_prediction(value: dict[str, Any], confidence: int) -> bool:
    return bool(
        value["speech_confirmed_by_local_vad"]
        and value["source"] == "live_room"
        and value["speaker"] == "connor"
        and value["speaker_confidence"] >= confidence
    )


def _derive_barge_confidence(
    cases: list[dict[str, Any]],
) -> tuple[int, dict[str, Any]] | None:
    barge = [case for case in cases if case["scenario"] == "connor_barge_in"]
    evaluated = 0
    # Highest passing threshold is deliberately selected: stressed/quiet/far
    # Connor positives bound how strict it may be, while reviewed negatives
    # prevent another speaker or playback from authorizing a stop.
    for confidence in range(100, -1, -1):
        evaluated += 1
        if all(
            _barge_prediction(case["barge_in"], confidence)
            == case["barge_in"]["expected_stop"]
            for case in barge
        ):
            return confidence, {
                "candidate_count": evaluated,
                "selection_policy": (
                    "highest confidence threshold that preserves every reviewed Connor "
                    "positive and rejects every reviewed negative"
                ),
            }
    return None


def fit_policy(cases: list[dict[str, Any]]) -> tuple[dict[str, Any], dict[str, Any]] | None:
    selected = _select_weights(cases)
    if selected is None:
        return None
    weights, thresholds, weight_evidence = selected
    recency = _derive_recency(cases, weights, thresholds)
    if recency is None:
        return None
    recent_window_ms, recent_penalty, recency_evidence = recency
    micro = _derive_micro_cooldown(
        cases,
        weights,
        thresholds,
        recent_window_ms,
        recent_penalty,
    )
    if micro is None:
        return None
    micro_cooldown_ms, micro_evidence = micro
    barge = _derive_barge_confidence(cases)
    if barge is None:
        return None
    barge_confidence, barge_evidence = barge

    policy = {
        "weights": weights,
        **thresholds,
        "recent_interruption_window_ms": recent_window_ms,
        "recent_interruption_penalty": recent_penalty,
        "micro_response_cooldown_ms": micro_cooldown_ms,
        "barge_in_connor_confidence": barge_confidence,
    }
    predictions = []
    for case in cases:
        predicted, score, counted = _predict_action(
            case,
            weights,
            thresholds,
            recent_window_ms,
            recent_penalty,
            micro_cooldown_ms,
        )
        barge_predicted = None
        barge_passed = True
        if case["barge_in"] is not None:
            barge_predicted = _barge_prediction(case["barge_in"], barge_confidence)
            barge_passed = barge_predicted == case["barge_in"]["expected_stop"]
        passed = predicted == case["expected_action"] and barge_passed
        predictions.append(
            {
                "id": case["id"],
                "scenario": case["scenario"],
                "expected_action": case["expected_action"],
                "predicted_action": predicted,
                "raw_score": _raw_score(case, weights),
                "score_after_recent_penalty": score,
                "counted_recent_interruptions": counted,
                "expected_barge_in_stop": (
                    case["barge_in"]["expected_stop"]
                    if case["barge_in"] is not None
                    else None
                ),
                "predicted_barge_in_stop": barge_predicted,
                "passed": passed,
            }
        )
    if not all(item["passed"] for item in predictions):
        return None
    evidence = {
        "weight_and_threshold_search": weight_evidence,
        "recency_search": recency_evidence,
        "micro_response_search": micro_evidence,
        "barge_in_search": barge_evidence,
        "predictions": predictions,
    }
    return policy, evidence


def derive_artifacts(
    results: dict[str, Any],
    results_base: Path,
    acceptance: dict[str, Any],
    acceptance_encoded: bytes,
    trials: dict[str, Any],
) -> tuple[dict[str, Any] | None, dict[str, Any]]:
    recording_set_sha256 = REAL_ENVIRONMENT.canonical_recording_set(results)
    _validate_voice_acceptance(
        results,
        results_base,
        acceptance,
        recording_set_sha256,
    )
    cases, trial_set_sha256 = validate_trials(
        trials,
        results,
        recording_set_sha256,
    )
    acceptance_sha256 = CALIBRATION_IO._sha256_bytes(acceptance_encoded)
    fitted = fit_policy(cases)
    evidence: dict[str, Any] = {
        "schema_version": 1,
        "suite_id": "eevee_voice_interruption_calibration_derivation",
        "status": "separable_unreviewed" if fitted is not None else "not_separable",
        "recording_set_sha256": recording_set_sha256,
        "acceptance_sha256": acceptance_sha256,
        "trial_set_sha256": trial_set_sha256,
        "case_count": len(cases),
        "required_scenarios": list(REQUIRED_SCENARIOS),
        "raw_audio_embedded": False,
        "runtime_install_performed": False,
        "search_contract": {
            "normalized_weight_total": WEIGHT_TOTAL,
            "weight_resolution": WEIGHT_STEP,
            "all_six_factors_required": True,
            "leave_one_replicate_out_required": True,
            "zero_trial_errors_required": True,
        },
    }
    if fitted is None:
        evidence["failure"] = "no operating point reproduced every reviewed trial"
        return None, evidence
    policy, fit_evidence = fitted
    evidence["selected_policy"] = policy
    evidence["fit_evidence"] = fit_evidence
    derivation_sha256 = CALIBRATION_IO._sha256_bytes(
        CALIBRATION_IO._canonical_json(evidence)
    )
    draft = {
        "schema_version": 1,
        "suite_id": RUNTIME_SUITE_ID,
        "status": "unreviewed",
        "environment": results["environment"],
        "recording_set_sha256": recording_set_sha256,
        "acceptance_sha256": acceptance_sha256,
        "trial_set_sha256": trial_set_sha256,
        "derivation_sha256": derivation_sha256,
        "reviewed_at_unix_ms": 0,
        "reviewed_by_owner": False,
        "case_count": len(cases),
        "required_scenarios": list(REQUIRED_SCENARIOS),
        "calibration": {
            "benchmark_receipt": f"sha256:{acceptance_sha256}",
            **policy,
        },
    }
    return draft, evidence


def _runtime_calibration_path() -> Path:
    return Path.home() / (
        "Library/Application Support/com.eevee.desktop/"
        "interruption-calibration.reviewed.json"
    )


def _refuse_runtime_install(output: Path) -> None:
    if CALIBRATION_IO._absolute_without_following(output) == CALIBRATION_IO._absolute_without_following(
        _runtime_calibration_path()
    ):
        raise ValueError("derive and review never install a runtime calibration")


def _read_inputs(args: argparse.Namespace):
    results_path = CALIBRATION_IO._absolute_without_following(Path(args.results))
    acceptance_path = CALIBRATION_IO._absolute_without_following(Path(args.acceptance))
    trials_path = CALIBRATION_IO._absolute_without_following(Path(args.trials))
    results, _ = CALIBRATION_IO._read_json_owner(results_path)
    acceptance, acceptance_encoded = CALIBRATION_IO._read_json_owner(acceptance_path)
    trials, _ = CALIBRATION_IO._read_json_owner(trials_path)
    return results_path, results, acceptance, acceptance_encoded, trials


def run_derive(args: argparse.Namespace) -> int:
    output = CALIBRATION_IO._absolute_without_following(Path(args.output))
    evidence_output = CALIBRATION_IO._absolute_without_following(Path(args.evidence_output))
    _refuse_runtime_install(output)
    results_path, results, acceptance, acceptance_encoded, trials = _read_inputs(args)
    draft, evidence = derive_artifacts(
        results,
        results_path.parent,
        acceptance,
        acceptance_encoded,
        trials,
    )
    CALIBRATION_IO._write_json_immutable(evidence_output, evidence)
    if draft is None:
        print("INTERRUPTION CALIBRATION NOT SEPARABLE; evidence written, no draft emitted")
        print(f"evidence: {evidence_output}")
        return 1
    CALIBRATION_IO._write_json_immutable(output, draft)
    print(
        "INTERRUPTION CALIBRATION DRAFTED; owner review still required; "
        "runtime installation not performed"
    )
    print(f"draft: {output}")
    print(f"evidence: {evidence_output}")
    return 0


def run_review(args: argparse.Namespace) -> int:
    if args.owner_confirmation != OWNER_REVIEW_CONFIRMATION:
        raise ValueError("exact Connor interruption-calibration review confirmation is required")
    draft_path = CALIBRATION_IO._absolute_without_following(Path(args.draft))
    evidence_path = CALIBRATION_IO._absolute_without_following(Path(args.evidence))
    output = CALIBRATION_IO._absolute_without_following(Path(args.output))
    _refuse_runtime_install(output)
    results_path, results, acceptance, acceptance_encoded, trials = _read_inputs(args)
    supplied_draft, _ = CALIBRATION_IO._read_json_owner(draft_path)
    supplied_evidence, _ = CALIBRATION_IO._read_json_owner(evidence_path)
    expected_draft, expected_evidence = derive_artifacts(
        results,
        results_path.parent,
        acceptance,
        acceptance_encoded,
        trials,
    )
    if expected_draft is None:
        raise ValueError("non-separable interruption evidence cannot be reviewed")
    if supplied_evidence != expected_evidence:
        raise ValueError("interruption calibration derivation evidence changed before review")
    if supplied_draft != expected_draft:
        raise ValueError("interruption calibration draft changed before review")
    if supplied_draft["derivation_sha256"] != CALIBRATION_IO._sha256_bytes(
        CALIBRATION_IO._canonical_json(supplied_evidence)
    ):
        raise ValueError("interruption calibration evidence hash is invalid")
    reviewed = dict(supplied_draft)
    reviewed["status"] = "reviewed"
    reviewed["reviewed_at_unix_ms"] = int(time.time() * 1_000)
    reviewed["reviewed_by_owner"] = True
    CALIBRATION_IO._write_json_immutable(output, reviewed)
    print("INTERRUPTION CALIBRATION REVIEWED; runtime installation not performed")
    print(f"reviewed receipt: {output}")
    return 0


def install_reviewed_receipt(
    *,
    results: dict[str, Any],
    results_base: Path,
    acceptance: dict[str, Any],
    acceptance_encoded: bytes,
    trials: dict[str, Any],
    supplied_reviewed: dict[str, Any],
    supplied_evidence: dict[str, Any],
    destination: Path,
) -> None:
    expected_draft, expected_evidence = derive_artifacts(
        results,
        results_base,
        acceptance,
        acceptance_encoded,
        trials,
    )
    if expected_draft is None:
        raise ValueError("non-separable interruption evidence cannot be installed")
    if supplied_evidence != expected_evidence:
        raise ValueError("interruption calibration derivation evidence changed before installation")
    if supplied_reviewed.get("status") != "reviewed":
        raise ValueError("only a reviewed interruption calibration may be installed")
    if supplied_reviewed.get("reviewed_by_owner") is not True:
        raise ValueError("interruption calibration owner review is missing")
    reviewed_at = supplied_reviewed.get("reviewed_at_unix_ms")
    if not _is_int(reviewed_at, 1, 2**64 - 1):
        raise ValueError("interruption calibration review timestamp is invalid")
    expected_reviewed = dict(expected_draft)
    expected_reviewed["status"] = "reviewed"
    expected_reviewed["reviewed_by_owner"] = True
    expected_reviewed["reviewed_at_unix_ms"] = reviewed_at
    if supplied_reviewed != expected_reviewed:
        raise ValueError("reviewed interruption calibration changed after derivation")
    CALIBRATION_IO._write_json_runtime_receipt(destination, supplied_reviewed)
    installed, installed_encoded = CALIBRATION_IO._read_json_owner(destination)
    metadata = os.lstat(destination)
    expected_encoded = (
        json.dumps(
            supplied_reviewed,
            indent=2,
            sort_keys=True,
            ensure_ascii=False,
        ).encode("utf-8")
        + b"\n"
    )
    if (
        installed != supplied_reviewed
        or not stat.S_ISREG(metadata.st_mode)
        or metadata.st_uid != os.geteuid()
        or metadata.st_nlink != 1
        or metadata.st_mode & 0o777 != 0o600
        or CALIBRATION_IO._sha256_bytes(installed_encoded)
        != CALIBRATION_IO._sha256_bytes(expected_encoded)
    ):
        raise ValueError("installed interruption calibration verification failed")


def run_install(args: argparse.Namespace) -> int:
    if args.owner_confirmation != OWNER_INSTALL_CONFIRMATION:
        raise ValueError("exact Connor interruption-calibration install confirmation is required")
    reviewed_path = CALIBRATION_IO._absolute_without_following(Path(args.reviewed))
    evidence_path = CALIBRATION_IO._absolute_without_following(Path(args.evidence))
    results_path, results, acceptance, acceptance_encoded, trials = _read_inputs(args)
    reviewed, _ = CALIBRATION_IO._read_json_owner(reviewed_path)
    evidence, _ = CALIBRATION_IO._read_json_owner(evidence_path)
    destination = _runtime_calibration_path()
    install_reviewed_receipt(
        results=results,
        results_base=results_path.parent,
        acceptance=acceptance,
        acceptance_encoded=acceptance_encoded,
        trials=trials,
        supplied_reviewed=reviewed,
        supplied_evidence=evidence,
        destination=destination,
    )
    print(
        "INTERRUPTION CALIBRATION INSTALLED; desktop restart still required and was not performed"
    )
    print(f"installed receipt: {destination}")
    return 0


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    commands = root.add_subparsers(dest="command", required=True)
    derive = commands.add_parser("derive", help="derive an invalid-until-reviewed draft")
    derive.add_argument("--results", required=True)
    derive.add_argument("--acceptance", required=True)
    derive.add_argument("--trials", required=True)
    derive.add_argument("--output", required=True)
    derive.add_argument("--evidence-output", required=True)
    review = commands.add_parser("review", help="recompute and explicitly review a draft")
    review.add_argument("--results", required=True)
    review.add_argument("--acceptance", required=True)
    review.add_argument("--trials", required=True)
    review.add_argument("--draft", required=True)
    review.add_argument("--evidence", required=True)
    review.add_argument("--owner-confirmation", required=True)
    review.add_argument("--output", required=True)
    install = commands.add_parser(
        "install",
        help="explicitly install one recomputed reviewed receipt without restarting the app",
    )
    install.add_argument("--results", required=True)
    install.add_argument("--acceptance", required=True)
    install.add_argument("--trials", required=True)
    install.add_argument("--reviewed", required=True)
    install.add_argument("--evidence", required=True)
    install.add_argument("--owner-confirmation", required=True)
    return root


def main(argv: list[str] | None = None) -> int:
    args = parser().parse_args(argv)
    try:
        if args.command == "derive":
            return run_derive(args)
        if args.command == "review":
            return run_review(args)
        return run_install(args)
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"interruption calibration refused: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
