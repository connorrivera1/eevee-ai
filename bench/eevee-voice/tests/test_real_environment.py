import argparse
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).resolve().parents[1] / "real_environment.py"
SPEC = importlib.util.spec_from_file_location("eevee_voice_real", MODULE_PATH)
REAL = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(REAL)


class RealEnvironmentTests(unittest.TestCase):
    def fixture(self, directory: Path):
        audio = directory / "room.wav"
        audio.write_bytes(b"RIFF-voice-real-room-test-fixture")
        runtime = directory / "eevee-desktop"
        runtime.write_bytes(b"voice-real-environment-runtime")
        digest = REAL.sha256_file(audio)
        cases = []
        for scenario in sorted(REAL.REQUIRED_SCENARIOS):
            for repetition in range(1, 3):
                expected = REAL.required_expected_outcome(scenario)
                observed = {
                    key: expected[key] for key in REAL.OBSERVED_OUTCOME_KEYS
                }
                case = {
                    "id": f"{scenario}-{repetition:02d}",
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
                    "observed": observed,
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
        return {
            "schema_version": 1,
            "environment": {
                "stable": True,
                "name": "test room",
                "version": "v1",
                "owner_consent": True,
            },
            "runtime_artifact": REAL.runtime_artifact_binding(runtime),
            "cases": cases,
        }

    def acceptance(self, digest: str):
        return {
            "schema_version": 1,
            "status": "reviewed",
            "recording_set_sha256": digest,
            "reviewed_at_unix_ms": 1_000,
            "reviewed_by_owner": True,
            "provenance": "unit-test-only reviewed fixture",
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

    def paths(self, directory: Path, fixture):
        results = directory / "results.json"
        acceptance = directory / "acceptance.json"
        output = directory / "receipt.json"
        results.write_text(json.dumps(fixture))
        return results, acceptance, output

    def run_evaluator(self, results: Path, acceptance: Path, output: Path):
        return REAL.run(
            argparse.Namespace(
                results=str(results),
                acceptance=str(acceptance),
                output=str(output),
            )
        )

    def test_complete_fixture_measures_every_required_metric(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            self.assertEqual(REAL.validate(fixture, directory), [])
            metrics = REAL.measure(fixture["cases"])
        self.assertEqual(metrics["false_response_rate"], 0)
        self.assertEqual(metrics["false_wake_rate"], 0)
        self.assertEqual(metrics["false_interruption_rate"], 0)
        self.assertEqual(metrics["missed_justified_interruption_rate"], 0)
        self.assertEqual(metrics["speaker_verification_accuracy"], 1)
        self.assertEqual(metrics["source_classification_accuracy"], 1)
        self.assertEqual(metrics["addressee_classification_accuracy"], 1)
        self.assertEqual(metrics["barge_in_success_rate"], 1)
        self.assertEqual(metrics["barge_in_p95_ms"], 100)
        self.assertEqual(metrics["turn_end_p95_ms"], 200)
        self.assertEqual(metrics["response_start_p95_ms"], 300)
        self.assertEqual(metrics["irrelevant_ambient_tokens"], 0)

    def test_policy_keeps_barge_in_distinct_from_eevee_interruption(self):
        barge = REAL.required_expected_outcome("connor_barge_in")
        self.assertTrue(barge["barge_in_stop"])
        self.assertFalse(barge["interrupt"])
        self.assertTrue(barge["response"])
        justified = REAL.required_expected_outcome("eevee_justified_interruption")
        self.assertFalse(justified["barge_in_stop"])
        self.assertTrue(justified["interrupt"])
        self.assertTrue(justified["justified_interrupt"])
        tempted = REAL.required_expected_outcome("eevee_tempted_not_to_interrupt")
        self.assertFalse(tempted["response"])
        self.assertFalse(tempted["interrupt"])

    def test_documented_schema_tracks_scenarios_labels_and_outcomes(self):
        schema = json.loads(
            (MODULE_PATH.parent / "real-environment-schema.json").read_text()
        )
        case_schema = schema["$defs"]["case"]
        common = schema["$defs"]["commonOutcome"]["properties"]
        expected = schema["$defs"]["expectedOutcome"]["allOf"][1]["required"]
        observed = schema["$defs"]["observedOutcome"]["allOf"][1]["required"]
        self.assertEqual(
            schema["properties"]["cases"]["minItems"],
            2 * len(REAL.REQUIRED_SCENARIOS),
        )
        self.assertEqual(
            set(case_schema["properties"]["scenario"]["enum"]),
            REAL.REQUIRED_SCENARIOS,
        )
        self.assertEqual(set(common["speaker"]["enum"]), REAL.SPEAKER_LABELS)
        self.assertEqual(set(common["source"]["enum"]), REAL.SOURCE_LABELS)
        self.assertEqual(set(common["addressee"]["enum"]), REAL.ADDRESSEE_LABELS)
        self.assertEqual(set(expected), REAL.EXPECTED_OUTCOME_KEYS)
        self.assertEqual(set(observed), REAL.OBSERVED_OUTCOME_KEYS)

    def test_missing_repetitions_policy_drift_and_malformed_shapes_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            fixture["cases"] = fixture["cases"][:1] * (2 * len(REAL.REQUIRED_SCENARIOS))
            errors = REAL.validate(fixture, directory)
            self.assertTrue(any("scenarios are missing" in error for error in errors))

            fixture = self.fixture(directory)
            fixture["cases"][0]["expected"]["response"] = True
            errors = REAL.validate(fixture, directory)
            self.assertTrue(any("fixed scenario policy" in error for error in errors))

            fixture = self.fixture(directory)
            fixture["cases"][0]["unexpected"] = True
            errors = REAL.validate(fixture, directory)
        self.assertTrue(any("unsupported shape" in error for error in errors))

    def test_consent_playback_rights_and_linked_recordings_fail_closed(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            other = next(
                case for case in fixture["cases"] if case["contains_other_people"]
            )
            other["consent_status"] = "pending"
            playback = next(
                case
                for case in fixture["cases"]
                if case["scenario"] in REAL.PLAYBACK_SCENARIOS
            )
            playback["consent_status"] = "connor_only"
            recording = directory / "room.wav"
            link = directory / "linked.wav"
            link.symlink_to(recording)
            fixture["cases"][0]["recording_path"] = str(link)
            errors = REAL.validate(fixture, directory)
        self.assertTrue(any("consent is unresolved" in error for error in errors))
        self.assertTrue(any("lawful test fixture" in error for error in errors))
        self.assertTrue(any("missing or linked" in error for error in errors))

    def test_results_cannot_be_reused_after_runtime_changes(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            Path(fixture["runtime_artifact"]["path"]).write_bytes(
                b"changed-voice-runtime"
            )
            errors = REAL.validate(fixture, directory)
        self.assertIn("results target a different runtime artifact", errors)

    def test_unreviewed_template_emits_metrics_only(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            results, acceptance, output = self.paths(directory, fixture)
            template = json.loads(
                (MODULE_PATH.parent / "acceptance.template.json").read_text()
            )
            acceptance.write_text(json.dumps(template))
            exit_code = self.run_evaluator(results, acceptance, output)
            self.assertEqual(exit_code, 1)
            self.assertFalse(output.exists())
            self.assertTrue(output.with_suffix(".metrics.json").is_file())

    def test_reviewed_digest_emits_recording_and_metric_cases(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            digest = REAL.canonical_recording_set(fixture)
            results, acceptance, output = self.paths(directory, fixture)
            acceptance.write_text(json.dumps(self.acceptance(digest)))
            exit_code = self.run_evaluator(results, acceptance, output)
            receipt = json.loads(output.read_text())
        self.assertEqual(exit_code, 0)
        self.assertEqual(
            len(receipt["cases"]),
            2 * len(REAL.REQUIRED_SCENARIOS) + len(REAL.THRESHOLD_KEYS),
        )
        self.assertTrue(all(case["passed"] for case in receipt["cases"]))
        self.assertEqual(receipt["status"], "reviewed")
        self.assertTrue(receipt["reviewed_by_owner"])
        self.assertEqual(receipt["schema_version"], 2)
        self.assertEqual(
            receipt["implementation_binding"],
            REAL.implementation_binding(
                REAL.REPO_ROOT, "stable_real_environment_voice"
            ),
        )

    def test_stale_output_and_non_numeric_or_nonzero_token_acceptance_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            digest = REAL.canonical_recording_set(fixture)
            reviewed = self.acceptance(digest)
            reviewed["thresholds"]["minimum_speaker_verification_accuracy"] = True
            self.assertFalse(REAL.valid_acceptance(reviewed, digest))
            reviewed = self.acceptance(digest)
            reviewed["thresholds"]["maximum_irrelevant_ambient_tokens"] = 1
            self.assertFalse(REAL.valid_acceptance(reviewed, digest))

            results, acceptance, output = self.paths(directory, fixture)
            acceptance.write_text(json.dumps(reviewed))
            output.write_text("stale receipt")
            with self.assertRaisesRegex(ValueError, "refusing to reuse"):
                self.run_evaluator(results, acceptance, output)


if __name__ == "__main__":
    unittest.main()
