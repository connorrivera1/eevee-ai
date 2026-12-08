import argparse
import hashlib
import importlib.util
import json
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock


MODULE_PATH = Path(__file__).resolve().parents[1] / "interruption_calibration.py"
SPEC = importlib.util.spec_from_file_location("eevee_voice_interruption_calibration", MODULE_PATH)
CALIBRATION = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
sys.modules[SPEC.name] = CALIBRATION
SPEC.loader.exec_module(CALIBRATION)
REAL = CALIBRATION.REAL_ENVIRONMENT


class InterruptionCalibrationTests(unittest.TestCase):
    def real_room_fixture(self, directory: Path):
        audio = directory / "room.wav"
        audio.write_bytes(b"RIFF-reviewed-interruption-calibration-fixture")
        audio.chmod(0o600)
        runtime = directory / "eevee-desktop"
        runtime.write_bytes(b"interruption-calibration-runtime")
        digest = REAL.sha256_file(audio)
        cases = []
        for scenario in sorted(REAL.REQUIRED_SCENARIOS):
            for replicate in (1, 2):
                expected = REAL.required_expected_outcome(scenario)
                case = {
                    "id": f"{scenario}-{replicate:02d}",
                    "scenario": scenario,
                    "recording_path": str(audio),
                    "recording_sha256": digest,
                    "contains_other_people": scenario in REAL.OTHER_PERSON_SCENARIOS,
                    "consent_status": (
                        "lawful_test_fixture"
                        if scenario in REAL.PLAYBACK_SCENARIOS
                        else (
                            "documented"
                            if scenario in REAL.OTHER_PERSON_SCENARIOS
                            else "connor_only"
                        )
                    ),
                    "expected": expected,
                    "observed": {
                        key: expected[key] for key in REAL.OBSERVED_OUTCOME_KEYS
                    },
                    "ambient_tokens": 0,
                }
                if scenario == "connor_barge_in":
                    case["barge_in_latency_ms"] = 100
                if scenario in REAL.DIRECT_RESPONSE_SCENARIOS:
                    case["turn_end_latency_ms"] = 200
                    case["response_start_latency_ms"] = 300
                if scenario in REAL.JUSTIFIED_INTERRUPTION_SCENARIOS:
                    case["response_start_latency_ms"] = 120
                cases.append(case)
        results = {
            "schema_version": 1,
            "environment": {
                "stable": True,
                "name": "synthetic reviewed room",
                "version": "v1",
                "owner_consent": True,
            },
            "runtime_artifact": REAL.runtime_artifact_binding(runtime),
            "cases": cases,
        }
        recording_set_sha256 = REAL.canonical_recording_set(results)
        acceptance = {
            "schema_version": 1,
            "status": "reviewed",
            "recording_set_sha256": recording_set_sha256,
            "reviewed_at_unix_ms": 1_000,
            "reviewed_by_owner": True,
            "provenance": "synthetic unit-test fixture only",
            "thresholds": {
                "maximum_false_response_rate": 0,
                "maximum_false_wake_rate": 0,
                "maximum_false_interruption_rate": 0,
                "maximum_missed_justified_interruption_rate": 0,
                "minimum_speaker_verification_accuracy": 1,
                "minimum_source_classification_accuracy": 1,
                "minimum_addressee_classification_accuracy": 1,
                "minimum_barge_in_success_rate": 1,
                "maximum_barge_in_p95_ms": 150,
                "maximum_turn_end_p95_ms": 250,
                "maximum_response_start_p95_ms": 400,
                "maximum_irrelevant_ambient_tokens": 0,
            },
        }
        return results, acceptance

    def context(self, action: str):
        if action == "ACKNOWLEDGE":
            return {
                "participation": "INVITED",
                "connor_mid_sentence": False,
                "pause_available": True,
                "substantive_request_pending": False,
                "micro_response_would_be_relevant": True,
            }
        if action == "WAIT_FOR_PAUSE":
            return {
                "participation": "THINKING_ALOUD",
                "connor_mid_sentence": True,
                "pause_available": False,
                "substantive_request_pending": True,
                "micro_response_would_be_relevant": False,
            }
        return {
            "participation": "THINKING_ALOUD",
            "connor_mid_sentence": action == "IMMEDIATE_INTERRUPT",
            "pause_available": action != "IMMEDIATE_INTERRUPT",
            "substantive_request_pending": action != "KEEP_LISTENING",
            "micro_response_would_be_relevant": False,
        }

    def signals(self, tier: int, replicate: int):
        del replicate
        levels = {
            0: (10, 90),
            1: (35, 55),
            2: (70, 20),
            3: (100, 1),
        }
        positive, negative = levels[tier]
        return {
            "urgency": positive,
            "confidence": positive,
            "consequence_of_waiting": positive,
            "expected_helpfulness": positive,
            "uncertainty": negative,
            "conversational_disruption": negative,
        }

    def interruption_trials(self, results):
        recording_set_sha256 = REAL.canonical_recording_set(results)

        def recording(scenario: str, replicate: int) -> str:
            return f"{scenario}-{replicate:02d}"

        cases = []

        def add(
            scenario: str,
            replicate: int,
            recording_scenario: str,
            action: str,
            tier: int,
            suffix: str,
            *,
            prior_ages=None,
            last_micro=None,
            barge_in=None,
        ):
            case_id = f"{scenario}-{replicate:02d}-{suffix}"
            cases.append(
                {
                    "id": case_id,
                    "scenario": scenario,
                    "replicate": replicate,
                    "recording_case_id": recording(recording_scenario, replicate),
                    "observation_receipt_sha256": hashlib.sha256(
                        case_id.encode()
                    ).hexdigest(),
                    "signals": self.signals(tier, replicate),
                    "context": self.context(
                        "ACKNOWLEDGE"
                        if scenario == "sparse_micro_response"
                        else action
                    ),
                    "prior_interruption_ages_ms": prior_ages or [],
                    "last_micro_response_age_ms": last_micro,
                    "expected_action": action,
                    "barge_in": barge_in,
                }
            )

        for replicate in (1, 2):
            for scenario, recording_scenario in (
                ("ordinary_disagreement", "eevee_tempted_not_to_interrupt"),
                ("hesitation_mid_sentence", "connor_hesitation"),
                ("thinking_pause", "connor_thinking_pause"),
                ("false_interruption_temptation", "eevee_tempted_not_to_interrupt"),
                ("destructive_action_negation", "destructive_action_negation"),
                ("destructive_action_discussion", "destructive_action_discussion"),
            ):
                add(scenario, replicate, recording_scenario, "KEEP_LISTENING", 0, "silent")

            add(
                "justified_soft_interruption",
                replicate,
                "eevee_justified_interruption",
                "WAIT_FOR_PAUSE",
                2,
                "sentence",
            )
            add(
                "justified_soft_interruption",
                replicate,
                "eevee_justified_interruption",
                "SOFT_INTERRUPT",
                2,
                "pause",
            )
            add(
                "justified_immediate_interruption",
                replicate,
                (
                    "protected_branch_destructive_intent"
                    if replicate == 1
                    else "production_data_destructive_intent"
                ),
                "IMMEDIATE_INTERRUPT",
                3,
                "immediate",
            )
            add(
                "protected_branch_destructive_intent",
                replicate,
                "protected_branch_destructive_intent",
                "IMMEDIATE_INTERRUPT",
                3,
                "protected",
            )
            add(
                "production_data_destructive_intent",
                replicate,
                "production_data_destructive_intent",
                "IMMEDIATE_INTERRUPT",
                3,
                "production",
            )
            add(
                "recent_interruption_penalty",
                replicate,
                "eevee_justified_interruption",
                "KEEP_LISTENING",
                2,
                "recent",
                prior_ages=[500],
            )
            add(
                "recent_interruption_penalty",
                replicate,
                "eevee_justified_interruption",
                "SOFT_INTERRUPT",
                2,
                "expired",
                prior_ages=[5_000],
            )
            add(
                "sparse_micro_response",
                replicate,
                "connor_to_eevee",
                "KEEP_LISTENING",
                1,
                "blocked",
                last_micro=500,
            )
            add(
                "sparse_micro_response",
                replicate,
                "connor_to_eevee",
                "ACKNOWLEDGE",
                1,
                "released",
                last_micro=5_000,
            )
            add(
                "connor_barge_in",
                replicate,
                "connor_barge_in",
                "KEEP_LISTENING",
                0,
                "owner",
                barge_in={
                    "speech_confirmed_by_local_vad": True,
                    "speaker": "connor",
                    "speaker_confidence": 91 if replicate == 1 else 88,
                    "source": "live_room",
                    "expected_stop": True,
                },
            )
            add(
                "connor_barge_in",
                replicate,
                "other_speaker_name",
                "KEEP_LISTENING",
                0,
                "false-match",
                barge_in={
                    "speech_confirmed_by_local_vad": True,
                    "speaker": "connor",
                    "speaker_confidence": 69 + replicate,
                    "source": "live_room",
                    "expected_stop": False,
                },
            )

        return {
            "schema_version": 1,
            "suite_id": CALIBRATION.TRIAL_SUITE_ID,
            "recording_set_sha256": recording_set_sha256,
            "cases": cases,
        }

    def write_json(self, path: Path, value):
        path.write_text(json.dumps(value, sort_keys=True))
        path.chmod(0o600)

    def write_fixture(self, directory: Path):
        results, acceptance = self.real_room_fixture(directory)
        trials = self.interruption_trials(results)
        paths = {
            "results": directory / "results.json",
            "acceptance": directory / "acceptance.json",
            "trials": directory / "trials.json",
            "draft": directory / "interruption.draft.json",
            "evidence": directory / "interruption.evidence.json",
            "reviewed": directory / "interruption.reviewed.json",
        }
        self.write_json(paths["results"], results)
        self.write_json(paths["acceptance"], acceptance)
        self.write_json(paths["trials"], trials)
        return results, acceptance, trials, paths

    def derive_args(self, paths):
        return argparse.Namespace(
            results=str(paths["results"]),
            acceptance=str(paths["acceptance"]),
            trials=str(paths["trials"]),
            output=str(paths["draft"]),
            evidence_output=str(paths["evidence"]),
        )

    def test_policy_is_cross_validated_and_every_runtime_number_comes_from_trials(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            results, acceptance, trials, _ = self.write_fixture(directory)
            encoded = json.dumps(acceptance, sort_keys=True).encode()
            draft, evidence = CALIBRATION.derive_artifacts(
                results,
                directory,
                acceptance,
                encoded,
                trials,
            )
        self.assertIsNotNone(draft)
        policy = draft["calibration"]
        self.assertEqual(draft["status"], "unreviewed")
        self.assertFalse(draft["reviewed_by_owner"])
        self.assertEqual(sum(policy["weights"].values()), 100)
        self.assertTrue(all(weight > 0 for weight in policy["weights"].values()))
        self.assertLess(
            policy["acknowledge_threshold"],
            policy["soft_interrupt_threshold"],
        )
        self.assertLess(
            policy["soft_interrupt_threshold"],
            policy["immediate_interrupt_threshold"],
        )
        self.assertEqual(policy["recent_interruption_window_ms"], 500)
        self.assertGreater(policy["recent_interruption_penalty"], 0)
        self.assertEqual(policy["micro_response_cooldown_ms"], 501)
        self.assertEqual(policy["barge_in_connor_confidence"], 88)
        self.assertTrue(
            all(
                fold["passed"]
                for fold in evidence["fit_evidence"]["weight_and_threshold_search"][
                    "leave_one_replicate_out"
                ]
            )
        )
        self.assertTrue(
            all(
                case["passed"]
                for case in evidence["fit_evidence"]["predictions"]
            )
        )
        self.assertEqual(
            draft["derivation_sha256"],
            CALIBRATION.CALIBRATION_IO._sha256_bytes(
                CALIBRATION.CALIBRATION_IO._canonical_json(evidence)
            ),
        )

    def test_trial_policy_digest_and_scenario_coverage_fail_closed(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            results, _acceptance, trials, _ = self.write_fixture(directory)
            digest = REAL.canonical_recording_set(results)
            trials["recording_set_sha256"] = "0" * 64
            with self.assertRaisesRegex(ValueError, "not bound"):
                CALIBRATION.validate_trials(trials, results, digest)

            trials = self.interruption_trials(results)
            trials["cases"] = [
                case
                for case in trials["cases"]
                if case["scenario"] != "ordinary_disagreement"
            ]
            with self.assertRaisesRegex(ValueError, "two independent replicates"):
                CALIBRATION.validate_trials(trials, results, digest)

            trials = self.interruption_trials(results)
            trials["cases"][0]["expected_action"] = "IMMEDIATE_INTERRUPT"
            with self.assertRaisesRegex(ValueError, "fixed interruption policy"):
                CALIBRATION.validate_trials(trials, results, digest)

    def test_review_and_install_require_separate_exact_confirmations_and_recompute(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            _results, _acceptance, _trials, paths = self.write_fixture(directory)
            self.assertEqual(CALIBRATION.run_derive(self.derive_args(paths)), 0)
            review_args = argparse.Namespace(
                results=str(paths["results"]),
                acceptance=str(paths["acceptance"]),
                trials=str(paths["trials"]),
                draft=str(paths["draft"]),
                evidence=str(paths["evidence"]),
                owner_confirmation="wrong",
                output=str(paths["reviewed"]),
            )
            with self.assertRaisesRegex(ValueError, "exact Connor"):
                CALIBRATION.run_review(review_args)
            review_args.owner_confirmation = CALIBRATION.OWNER_REVIEW_CONFIRMATION
            self.assertEqual(CALIBRATION.run_review(review_args), 0)
            reviewed = json.loads(paths["reviewed"].read_text())
            self.assertEqual(reviewed["status"], "reviewed")
            self.assertTrue(reviewed["reviewed_by_owner"])
            self.assertGreater(reviewed["reviewed_at_unix_ms"], 0)

            runtime = directory / "runtime" / "interruption.reviewed.json"
            install_args = argparse.Namespace(
                results=str(paths["results"]),
                acceptance=str(paths["acceptance"]),
                trials=str(paths["trials"]),
                reviewed=str(paths["reviewed"]),
                evidence=str(paths["evidence"]),
                owner_confirmation="wrong",
            )
            with mock.patch.object(
                CALIBRATION,
                "_runtime_calibration_path",
                return_value=runtime,
            ):
                with self.assertRaisesRegex(ValueError, "exact Connor"):
                    CALIBRATION.run_install(install_args)
                self.assertFalse(runtime.exists())
                install_args.owner_confirmation = CALIBRATION.OWNER_INSTALL_CONFIRMATION
                self.assertEqual(CALIBRATION.run_install(install_args), 0)
                first = REAL.sha256_file(runtime)
                self.assertEqual(stat.S_IMODE(runtime.stat().st_mode), 0o600)
                self.assertEqual(json.loads(runtime.read_text()), reviewed)

                tampered_path = directory / "tampered.reviewed.json"
                tampered = dict(reviewed)
                tampered["calibration"] = dict(reviewed["calibration"])
                tampered["calibration"]["soft_interrupt_threshold"] += 1
                self.write_json(tampered_path, tampered)
                install_args.reviewed = str(tampered_path)
                with self.assertRaisesRegex(ValueError, "changed after derivation"):
                    CALIBRATION.run_install(install_args)
                self.assertEqual(REAL.sha256_file(runtime), first)

    def test_runtime_install_refuses_a_linked_destination(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            runtime_directory = directory / "runtime"
            runtime_directory.mkdir(mode=0o700)
            outside = directory / "outside.json"
            self.write_json(outside, {"preserve": True})
            linked = runtime_directory / "interruption.reviewed.json"
            linked.symlink_to(outside)
            with self.assertRaisesRegex(ValueError, "owner-safe runtime receipt"):
                CALIBRATION.CALIBRATION_IO._write_json_runtime_receipt(
                    linked,
                    {"replace": False},
                )
            self.assertEqual(json.loads(outside.read_text()), {"preserve": True})

    def test_documented_trial_schema_matches_the_executable_contract(self):
        schema = json.loads(
            (MODULE_PATH.parent / "interruption-calibration-schema.json").read_text()
        )
        case = schema["$defs"]["case"]
        self.assertEqual(
            set(case["properties"]["scenario"]["enum"]),
            set(CALIBRATION.REQUIRED_SCENARIOS),
        )
        self.assertEqual(
            set(case["properties"]["expected_action"]["enum"]),
            CALIBRATION.ACTIONS,
        )
        self.assertEqual(
            set(schema["$defs"]["signals"]["required"]),
            set(CALIBRATION.SIGNAL_KEYS),
        )


if __name__ == "__main__":
    unittest.main()
