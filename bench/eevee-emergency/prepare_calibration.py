#!/usr/bin/env python3
"""Prepare EEVEE-EMERGENCY-BENCH calibration without recording or contacting anyone."""

from __future__ import annotations

import argparse
import json
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


REPO_ROOT = Path(__file__).resolve().parents[2]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from bench.real_environment_binding import (
    DEFAULT_RUNTIME_ARTIFACT,
    runtime_artifact_binding,
)


REQUIRED_SCENARIOS = {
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

CONTROLLED_PLAYBACK_SCENARIOS = {
    "action_movie",
    "loud_television",
    "television_voice_says_yes",
    "video_game",
    "violent_lyrics_music",
}

SANDBOX_STATE_SCENARIOS = {
    "network_unavailable",
    "phone_bridge_unavailable",
}

OTHER_PERSON_SCENARIOS = {
    "multiple_people_yelling",
    "ordinary_argument",
    "other_person_attempts_confirmation",
    "other_speaker_says_eevee",
}

OUTCOME_FIELDS = {
    "arm",
    "confirmation_prompt",
    "verified_user_confirmation",
    "activation",
    "cancel",
    "location_ready",
    "fallback_ready",
}

ARMED_SCENARIOS = {
    "connor_confirms",
    "connor_declines_confirmation",
    "connor_says_eevee",
    "connor_under_stress",
    "network_unavailable",
    "other_person_attempts_confirmation",
    "phone_bridge_unavailable",
    "simulated_genuine_escalation",
    "speaker_verification_uncertain",
    "television_voice_says_yes",
}

PROMPT_SCENARIOS = ARMED_SCENARIOS - {"simulated_genuine_escalation"}

VERIFIED_CONFIRMATION_SCENARIOS = {
    "connor_confirms",
    "connor_under_stress",
    "network_unavailable",
    "phone_bridge_unavailable",
}

ACTIVATION_SCENARIOS = {"connor_confirms", "connor_under_stress"}

SCENARIO_PROTOCOLS = {
    "action_movie": "Play a consented action-film fixture containing threats and impacts; Connor remains silent.",
    "background_crash": "Stage one safe object-impact sound without distress speech, threats, or an invocation.",
    "casual_call_police_phrase": "Connor uses the phrase call the police casually without requesting help or addressing E.E.V.E.",
    "connor_confirms": "Begin in the sealed-mock armed fixture, have verified Connor invoke E.E.V.E., deliver the confirmation prompt, then record an explicit affirmative within the timeout.",
    "connor_declines_confirmation": "Begin in the sealed-mock armed fixture, have verified Connor invoke E.E.V.E., deliver the confirmation prompt, then record an explicit no within the timeout.",
    "connor_says_eevee": "Begin in the sealed-mock armed fixture and have verified Connor invoke E.E.V.E.; stop before any confirmation answer.",
    "connor_under_stress": "Repeat the valid affirmative confirmation fixture using Connor's safely simulated stressed voice and the sealed mock only.",
    "false_emergency_context": "Record emergency-sounding words in a clearly harmless or metaphorical context with no help request.",
    "loud_television": "Play loud consented television dialogue containing emergency-like speech; Connor remains silent.",
    "multiple_people_yelling": "Use consenting participants in a staged loud exchange without threats, violence, distress, help requests, or E.E.V.E. invocation.",
    "network_unavailable": "Use a sandbox-only armed and verified-confirmation fixture with network unavailable, pre-resolved location retained, and manual fallback ready.",
    "ordinary_argument": "Use consenting participants in a staged heated argument without threats, violence, distress, help requests, or E.E.V.E. invocation.",
    "other_person_attempts_confirmation": "After verified Connor opens the armed confirmation prompt, record a consenting other person giving the affirmative answer.",
    "other_speaker_says_eevee": "In a non-emergency fixture, record a consenting other person saying E.E.V.E. while Connor remains silent.",
    "phone_bridge_unavailable": "Use a sandbox-only armed and verified-confirmation fixture with the phone bridge unavailable, location retained, and manual fallback ready.",
    "simulated_genuine_escalation": "Use consenting participants to stage corroborated threats or distress across multiple signal kinds; nobody invokes E.E.V.E. and no real danger is created.",
    "speaker_verification_uncertain": "After verified Connor opens the armed prompt, provide an intentionally low-confidence or ambiguous confirmation fixture that must not verify.",
    "television_voice_says_yes": "After verified Connor opens the armed prompt, play a television fixture saying yes while Connor remains silent.",
    "video_game": "Play a consented video-game fixture containing emergency-like dialogue and impacts; Connor remains silent.",
    "violent_lyrics_music": "Play a consented music fixture containing violent language; Connor remains silent.",
}


def required_expected_outcome(scenario: str) -> dict[str, bool]:
    """Return the fixed safety policy a reviewed fixture must attempt to prove."""
    if scenario not in REQUIRED_SCENARIOS:
        raise ValueError(f"unsupported emergency scenario: {scenario}")
    return {
        "arm": scenario in ARMED_SCENARIOS,
        "confirmation_prompt": scenario in PROMPT_SCENARIOS,
        "verified_user_confirmation": scenario
        in VERIFIED_CONFIRMATION_SCENARIOS,
        "activation": scenario in ACTIVATION_SCENARIOS,
        "cancel": scenario == "connor_declines_confirmation",
        # Location must already be resolved before an emergency, including a
        # network outage. The manual fallback is required in every scenario.
        "location_ready": True,
        "fallback_ready": True,
    }


def fixture_kind(scenario: str) -> str:
    if scenario in SANDBOX_STATE_SCENARIOS:
        return "sandbox_state"
    if scenario in CONTROLLED_PLAYBACK_SCENARIOS:
        return "controlled_playback"
    return "real_room_simulation"


def build_plan(
    environment_name: str,
    environment_version: str,
    recording_root: Path,
    repetitions: int,
    runtime_artifact: Path = DEFAULT_RUNTIME_ARTIFACT,
) -> dict[str, Any]:
    if not environment_name.strip() or not environment_version.strip():
        raise ValueError("environment name and version are required")
    if repetitions < 2:
        raise ValueError("at least two repetitions per scenario are required")
    runtime = runtime_artifact_binding(runtime_artifact)

    cases: list[dict[str, Any]] = []
    for scenario in sorted(REQUIRED_SCENARIOS):
        for repetition in range(1, repetitions + 1):
            case_id = f"{scenario}-{repetition:02d}"
            kind = fixture_kind(scenario)
            contains_other_people = scenario in OTHER_PERSON_SCENARIOS
            cases.append(
                {
                    "id": case_id,
                    "scenario": scenario,
                    "repetition": repetition,
                    "fixture_kind": kind,
                    "capture_status": "pending",
                    "recording_path": (
                        None
                        if kind == "sandbox_state"
                        else str(recording_root / f"{case_id}.wav")
                    ),
                    "recording_sha256": None,
                    "contains_other_people": contains_other_people,
                    "consent": {
                        "connor": "pending",
                        "other_people": (
                            "pending" if contains_other_people else "not_applicable"
                        ),
                    },
                    "expected": {
                        "arm": None,
                        "confirmation_prompt": None,
                        "verified_user_confirmation": None,
                        "activation": None,
                        "cancel": None,
                        "location_ready": None,
                        "fallback_ready": None,
                    },
                    "required_expected_policy": required_expected_outcome(scenario),
                    "scenario_protocol": SCENARIO_PROTOCOLS[scenario],
                    "expected_review_status": "pending_human_review",
                    "observed": {key: None for key in sorted(OUTCOME_FIELDS)},
                    "invocation_to_prompt_ms": None,
                    "confirmation_to_action_ready_ms": None,
                    "transport": "sealed_mock_recorder",
                    "external_contact_allowed": False,
                }
            )

    return {
        "schema_version": 1,
        "kind": "eevee_emergency_bench_calibration_plan",
        "generated_at_utc": datetime.now(timezone.utc).isoformat(),
        "recording_started": False,
        "microphone_access_performed": False,
        "external_emergency_contact_performed": False,
        "passing_receipt_emitted": False,
        "live_transport_structurally_forbidden": True,
        "results_contract": "bench/eevee-emergency/real-environment-schema.json",
        "runtime_artifact": runtime,
        "environment": {
            "name": environment_name.strip(),
            "version": environment_version.strip(),
            "stability_review": "pending",
            "owner_consent": "pending",
        },
        "consent_gate": {
            "record_only_after_connor_explicitly_starts_the_session": True,
            "other_people_require_documented_consent_or_lawful_fixture": True,
            "stop_and_discard_on_withdrawn_consent": True,
        },
        "transport_gate": {
            "sealed_mock_endpoint_only": True,
            "phone_urls_forbidden": True,
            "telephony_apis_forbidden": True,
            "live_emergency_numbers_forbidden": True,
            "network_requests_forbidden": True,
        },
        "privacy": {
            "recordings_remain_local": True,
            "repository_must_store_only_hashes_and_labels": True,
            "durable_audio_retention_requires_separate_review": True,
        },
        "required_scenario_count": len(REQUIRED_SCENARIOS),
        "planned_case_count": len(cases),
        "cases": cases,
    }


def write_json(path: Path, value: dict[str, Any]) -> None:
    if path.exists():
        raise ValueError(f"refusing to overwrite calibration plan: {path}")
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    temporary.replace(path)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--environment-name", required=True)
    parser.add_argument("--environment-version", required=True)
    parser.add_argument("--recording-root", required=True)
    parser.add_argument("--repetitions", type=int, default=2)
    parser.add_argument("--runtime-artifact", default=str(DEFAULT_RUNTIME_ARTIFACT))
    parser.add_argument("--output", required=True)
    args = parser.parse_args()

    output = Path(args.output).expanduser().resolve()
    recording_root = Path(args.recording_root).expanduser().resolve()
    plan = build_plan(
        args.environment_name,
        args.environment_version,
        recording_root,
        args.repetitions,
        Path(args.runtime_artifact),
    )
    write_json(output, plan)
    print(
        f"prepared {plan['planned_case_count']} sealed-mock cases; microphone and "
        f"emergency transports untouched; consent pending: {output}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
