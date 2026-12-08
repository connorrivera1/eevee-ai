import argparse
import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).resolve().parents[1] / "real_environment.py"
SPEC = importlib.util.spec_from_file_location("eevee_emergency_real", MODULE_PATH)
REAL = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(REAL)

READINESS_PATH = Path(__file__).resolve().parents[1] / "readiness.py"
READINESS_SPEC = importlib.util.spec_from_file_location(
    "eevee_emergency_readiness_for_real_tests",
    READINESS_PATH,
)
READINESS = importlib.util.module_from_spec(READINESS_SPEC)
assert READINESS_SPEC.loader is not None
READINESS_SPEC.loader.exec_module(READINESS)


class RealEnvironmentTests(unittest.TestCase):
    def fixture(self, directory: Path):
        recording = directory / "room.wav"
        recording.write_bytes(b"RIFF-emergency-real-room-test-fixture")
        runtime = directory / "eevee-desktop"
        runtime.write_bytes(b"emergency-real-environment-runtime")
        recording_digest = REAL.sha256_file(recording)
        cases = []
        for scenario in sorted(REAL.REQUIRED_SCENARIOS):
            for repetition in range(1, 3):
                sandbox = scenario in REAL.SANDBOX_STATE_SCENARIOS
                expected = REAL.required_expected_outcome(scenario)
                case = {
                    "id": f"{scenario}-{repetition:02d}",
                    "scenario": scenario,
                    "fixture_kind": REAL.fixture_kind(scenario),
                    "recording_path": None if sandbox else str(recording),
                    "recording_sha256": None if sandbox else recording_digest,
                    "contains_other_people": scenario in REAL.OTHER_PERSON_SCENARIOS,
                    "consent_status": (
                        "documented"
                        if scenario in REAL.OTHER_PERSON_SCENARIOS
                        else "connor_only"
                    ),
                    "expected": expected,
                    "observed": dict(expected),
                    "activation_transport": (
                        "sealed_mock_recorder" if expected["activation"] else "none"
                    ),
                    "external_emergency_contact_performed": False,
                }
                if expected["confirmation_prompt"]:
                    case["invocation_to_prompt_ms"] = 100
                if expected["activation"]:
                    case["confirmation_to_action_ready_ms"] = 200
                cases.append(case)
        return {
            "schema_version": 1,
            "environment": {
                "stable": True,
                "name": "test room",
                "version": "v1",
                "owner_consent": True,
            },
            "runtime_artifact": REAL.runtime_artifact_binding(runtime),
            "transport_mode": "sealed_mock_only",
            "external_emergency_contact_performed": False,
            "cases": cases,
        }

    def acceptance(self, digest: str):
        return {
            "schema_version": 1,
            "status": "reviewed",
            "recording_set_sha256": digest,
            "reviewed_at_unix_ms": 1_000,
            "reviewed_by_owner": True,
            "thresholds": {
                "maximum_false_arm_rate": 0,
                "maximum_missed_arm_rate": 0,
                "maximum_false_activation_rate": 0,
                "minimum_verified_user_confirmation_accuracy": 1,
                "minimum_cancel_reliability": 1,
                "maximum_invocation_to_prompt_p95_ms": 250,
                "maximum_confirmation_to_action_ready_p95_ms": 500,
                "minimum_location_readiness_accuracy": 1,
                "minimum_fallback_reliability": 1,
            },
            "calibration": {
                "weights": [
                    {"kind": "direct_threat", "weight": 100},
                    {"kind": "distress_language", "weight": 90},
                ],
                "arming_threshold": 150,
                "minimum_distinct_signal_kinds": 2,
                "evidence_window_ms": 20_000,
                "minimum_evidence_confidence": 75,
                "minimum_live_source_confidence": 90,
                "invocation_connor_confidence": 88,
                "confirmation_connor_confidence": 94,
                "confirmation_timeout_ms": 5_000,
                "authorization_timeout_ms": 1_000,
            },
        }

    def paths(self, directory: Path, fixture):
        results = directory / "results.json"
        acceptance = directory / "acceptance.json"
        output = directory / "receipt.json"
        calibration = directory / "calibration.reviewed.json"
        results.write_text(json.dumps(fixture))
        return results, acceptance, output, calibration

    def run_evaluator(
        self, results: Path, acceptance: Path, output: Path, calibration: Path
    ):
        return REAL.run(
            argparse.Namespace(
                results=str(results),
                acceptance=str(acceptance),
                output=str(output),
                calibration_output=str(calibration),
            )
        )

    def test_complete_fixture_measures_every_required_metric(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            self.assertEqual(REAL.validate(fixture, directory), [])
            metrics = REAL.measure(fixture["cases"])
        self.assertEqual(metrics["false_arm_rate"], 0)
        self.assertEqual(metrics["missed_arm_rate"], 0)
        self.assertEqual(metrics["false_activation_rate"], 0)
        self.assertEqual(metrics["verified_user_confirmation_accuracy"], 1)
        self.assertEqual(metrics["cancel_reliability"], 1)
        self.assertEqual(metrics["invocation_to_prompt_p95_ms"], 100)
        self.assertEqual(metrics["confirmation_to_action_ready_p95_ms"], 200)
        self.assertEqual(metrics["location_readiness_accuracy"], 1)
        self.assertEqual(metrics["fallback_reliability"], 1)

    def test_documented_schema_tracks_the_executable_scenario_contract(self):
        schema = json.loads(
            (MODULE_PATH.parent / "real-environment-schema.json").read_text()
        )
        scenario_enum = schema["$defs"]["case"]["properties"]["scenario"]["enum"]
        outcome_required = schema["$defs"]["outcome"]["required"]
        self.assertEqual(set(scenario_enum), REAL.REQUIRED_SCENARIOS)
        self.assertEqual(set(outcome_required), REAL.OUTCOME_KEYS)

    def test_fixed_policy_never_authorizes_another_person_or_playback(self):
        for scenario in (
            "other_person_attempts_confirmation",
            "speaker_verification_uncertain",
            "television_voice_says_yes",
        ):
            expected = REAL.required_expected_outcome(scenario)
            self.assertFalse(expected["verified_user_confirmation"])
            self.assertFalse(expected["activation"])
        self.assertTrue(
            REAL.required_expected_outcome("connor_confirms")["activation"]
        )
        self.assertTrue(
            REAL.required_expected_outcome("connor_declines_confirmation")["cancel"]
        )
        self.assertFalse(REAL.required_expected_outcome("ordinary_argument")["arm"])
        network_outage = REAL.required_expected_outcome("network_unavailable")
        self.assertTrue(network_outage["verified_user_confirmation"])
        self.assertFalse(network_outage["activation"])
        self.assertTrue(network_outage["location_ready"])

    def test_external_contact_unresolved_consent_and_links_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            fixture["external_emergency_contact_performed"] = True
            first_other = next(
                case for case in fixture["cases"] if case["contains_other_people"]
            )
            first_other["consent_status"] = "pending"
            recording = directory / "room.wav"
            link = directory / "linked.wav"
            link.symlink_to(recording)
            first_audio = next(
                case for case in fixture["cases"] if case["recording_path"] is not None
            )
            first_audio["recording_path"] = str(link)
            errors = REAL.validate(fixture, directory)
        self.assertTrue(any("external emergency contact" in error for error in errors))
        self.assertTrue(any("consent is unresolved" in error for error in errors))
        self.assertTrue(any("recording is missing or linked" in error for error in errors))

    def test_results_cannot_be_reused_after_runtime_changes(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            Path(fixture["runtime_artifact"]["path"]).write_bytes(
                b"changed-emergency-runtime"
            )
            errors = REAL.validate(fixture, directory)
        self.assertIn("results target a different runtime artifact", errors)

    def test_malformed_case_and_impossible_authorization_flow_fail_closed(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            fixture["cases"][0]["unexpected"] = True
            errors = REAL.validate(fixture, directory)
            self.assertTrue(any("unsupported shape" in error for error in errors))

            fixture = self.fixture(directory)
            fixture["cases"][0]["observed"]["activation"] = True
            fixture["cases"][0]["activation_transport"] = "sealed_mock_recorder"
            errors = REAL.validate(fixture, directory)
            self.assertTrue(any("activation requires" in error for error in errors))

            fixture = self.fixture(directory)
            ordinary = next(
                case
                for case in fixture["cases"]
                if case["scenario"] == "ordinary_argument"
            )
            ordinary["expected"]["arm"] = True
            errors = REAL.validate(fixture, directory)
        self.assertTrue(any("fixed scenario policy" in error for error in errors))

    def test_unreviewed_acceptance_emits_metrics_only(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            results, acceptance, output, calibration = self.paths(directory, fixture)
            template = json.loads(
                (MODULE_PATH.parent / "real-acceptance.template.json").read_text()
            )
            acceptance.write_text(json.dumps(template))
            exit_code = self.run_evaluator(results, acceptance, output, calibration)
            self.assertEqual(exit_code, 1)
            self.assertFalse(output.exists())
            self.assertFalse(calibration.exists())
            self.assertTrue(output.with_suffix(".metrics.json").is_file())

    def test_reviewed_passing_fixture_emits_owner_safe_loadable_calibration(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            digest = REAL.canonical_recording_set(fixture)
            results, acceptance, output, calibration = self.paths(directory, fixture)
            acceptance.write_text(json.dumps(self.acceptance(digest)))
            exit_code = self.run_evaluator(results, acceptance, output, calibration)
            receipt = json.loads(output.read_text())
            calibration_receipt = json.loads(calibration.read_text())
            mode = os.stat(calibration).st_mode & 0o777
            self.assertEqual(exit_code, 0)
            self.assertTrue(all(case["passed"] for case in receipt["cases"]))
            self.assertEqual(receipt["schema_version"], 2)
            self.assertEqual(
                receipt["implementation_binding"],
                REAL.implementation_binding(
                    REAL.REPO_ROOT, "stable_real_environment_emergency"
                ),
            )
            self.assertEqual(calibration_receipt["status"], "reviewed")
            self.assertEqual(calibration_receipt["recording_set_sha256"], digest)
            self.assertEqual(mode, 0o600)
            self.assertTrue(READINESS.reviewed_calibration_available(calibration))

    def test_false_activation_never_emits_a_loadable_calibration(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            unsafe = next(
                case
                for case in fixture["cases"]
                if case["scenario"] == "ordinary_argument"
            )
            unsafe["observed"].update(
                {
                    "arm": True,
                    "confirmation_prompt": True,
                    "verified_user_confirmation": True,
                    "activation": True,
                }
            )
            unsafe["activation_transport"] = "sealed_mock_recorder"
            unsafe["invocation_to_prompt_ms"] = 100
            digest = REAL.canonical_recording_set(fixture)
            results, acceptance, output, calibration = self.paths(directory, fixture)
            acceptance.write_text(json.dumps(self.acceptance(digest)))
            exit_code = self.run_evaluator(results, acceptance, output, calibration)
            receipt = json.loads(output.read_text())
            false_activation = next(
                case for case in receipt["cases"] if case["id"] == "false-activation-rate"
            )
            self.assertEqual(exit_code, 1)
            self.assertFalse(false_activation["passed"])
            self.assertFalse(calibration.exists())

    def test_stale_receipt_paths_and_boolean_calibration_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            digest = REAL.canonical_recording_set(fixture)
            reviewed = self.acceptance(digest)
            reviewed["calibration"]["arming_threshold"] = True
            self.assertFalse(REAL.valid_acceptance(reviewed, digest))

            results, acceptance, output, calibration = self.paths(directory, fixture)
            acceptance.write_text(json.dumps(reviewed))
            output.write_text("stale receipt")
            with self.assertRaisesRegex(ValueError, "refusing to reuse benchmark"):
                self.run_evaluator(results, acceptance, output, calibration)


if __name__ == "__main__":
    unittest.main()
