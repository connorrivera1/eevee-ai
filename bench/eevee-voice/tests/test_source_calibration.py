import argparse
import importlib.util
import json
import math
import os
import stat
import sys
import tempfile
import unittest
import wave
from pathlib import Path
from unittest import mock


MODULE_PATH = Path(__file__).resolve().parents[1] / "source_calibration.py"
SPEC = importlib.util.spec_from_file_location("eevee_voice_source_calibration", MODULE_PATH)
CALIBRATION = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
sys.modules[SPEC.name] = CALIBRATION
SPEC.loader.exec_module(CALIBRATION)
REAL = CALIBRATION.REAL_ENVIRONMENT


class SourceCalibrationTests(unittest.TestCase):
    def feature_samples(self, *, separated: bool = True):
        samples = []
        for source_index, source in enumerate(CALIBRATION.REQUIRED_SOURCES):
            for repetition in range(2):
                vector = [0.0] * CALIBRATION.SOURCE_FEATURE_DIMENSIONS
                if separated:
                    vector[source_index] = 4.0 + repetition * 0.1
                    vector[(source_index + 4) % len(vector)] = 0.05 * repetition
                else:
                    vector[0] = 1.0
                samples.append(
                    CALIBRATION.FeatureSample(
                        f"{source}-{repetition + 1:02d}",
                        source,
                        tuple(vector),
                    )
                )
        return samples

    def write_tone(self, path: Path, frequency: float, amplitude: int = 8_000):
        frames = bytearray()
        for index in range(CALIBRATION.SOURCE_SAMPLE_RATE * 2 // 5):
            sample = int(
                amplitude
                * math.sin(
                    2.0
                    * math.pi
                    * frequency
                    * index
                    / CALIBRATION.SOURCE_SAMPLE_RATE
                )
            )
            frames.extend(sample.to_bytes(2, "little", signed=True))
        with wave.open(str(path), "wb") as recording:
            recording.setnchannels(1)
            recording.setsampwidth(2)
            recording.setframerate(CALIBRATION.SOURCE_SAMPLE_RATE)
            recording.writeframes(frames)
        path.chmod(0o600)

    def reviewed_fixture(self, directory: Path):
        runtime = directory / "eevee-desktop"
        runtime.write_bytes(b"source-calibration-runtime")
        frequencies = {
            "live_room": 250.0,
            "television": 1_000.0,
            "video_playback": 3_000.0,
            "music": 5_500.0,
        }
        recordings = {}
        for source, frequency in frequencies.items():
            for repetition in (1, 2):
                path = directory / f"{source}-{repetition}.wav"
                self.write_tone(path, frequency, 7_500 + repetition * 250)
                recordings[(source, repetition)] = (
                    path,
                    REAL.sha256_file(path),
                )
        cases = []
        for scenario in sorted(REAL.REQUIRED_SCENARIOS):
            for repetition in (1, 2):
                expected = REAL.required_expected_outcome(scenario)
                path, digest = recordings[(expected["source"], repetition)]
                observed = {
                    key: expected[key] for key in REAL.OBSERVED_OUTCOME_KEYS
                }
                case = {
                    "id": f"{scenario}-{repetition:02d}",
                    "scenario": scenario,
                    "recording_path": str(path),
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
        results = {
            "schema_version": 1,
            "environment": {
                "stable": True,
                "name": "synthetic unit-test room",
                "version": "v1",
                "owner_consent": True,
            },
            "runtime_artifact": REAL.runtime_artifact_binding(runtime),
            "cases": cases,
        }
        digest = REAL.canonical_recording_set(results)
        acceptance = {
            "schema_version": 1,
            "status": "reviewed",
            "recording_set_sha256": digest,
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
        encoded = json.dumps(acceptance, sort_keys=True).encode()
        return results, acceptance, encoded

    def write_json(self, path: Path, value):
        path.write_text(json.dumps(value, sort_keys=True))
        path.chmod(0o600)

    def test_feature_extractor_matches_the_runtime_golden_vector(self):
        pcm = [
            int(8_000.0 * math.sin(2.0 * math.pi * 440.0 * index / 16_000.0))
            for index in range(16_000)
        ]
        observed = CALIBRATION.extract_source_features(pcm)
        expected = (
            -1.756649375,
            1.414305329,
            0.05494093522,
            0.0,
            0.0,
            -1.756668091,
            0.006112897303,
            0.01626777276,
            -27.63101196,
            -27.63086891,
            -27.61821938,
            -27.61334419,
            -27.63099861,
            -20.27926445,
            -27.6310215,
            -27.6310215,
            -27.6310215,
            -19.69555473,
            -27.6310215,
            -27.6310215,
            -27.6310215,
            -27.6310215,
            -27.6310215,
            -24.88886261,
        )
        self.assertIsNotNone(observed)
        self.assertEqual(len(observed), CALIBRATION.SOURCE_FEATURE_DIMENSIONS)
        for actual, wanted in zip(observed, expected, strict=True):
            self.assertAlmostEqual(actual, wanted, places=5)
        self.assertIsNone(CALIBRATION.extract_source_features([0] * 16_000))

    def test_operating_point_is_loo_derived_and_preserves_zero_variance_features(self):
        fitted = CALIBRATION.fit_operating_point(self.feature_samples(), 400)
        self.assertEqual(fitted["case_count"], 8)
        self.assertEqual(fitted["minimum_audio_ms"], 400)
        self.assertTrue(all(item["passed"] for item in fitted["leave_one_recording_out"]))
        self.assertGreater(fitted["minimum_margin"], 0)
        self.assertTrue(any(scale == 0 for scale in fitted["feature_scale"]))
        self.assertEqual(
            {entry["source"] for entry in fitted["classes"]},
            set(CALIBRATION.REQUIRED_SOURCES),
        )

    def test_nonseparable_evidence_refuses_an_operating_point(self):
        with self.assertRaisesRegex(ValueError, "held-out source predicted|collapsed"):
            CALIBRATION.fit_operating_point(self.feature_samples(separated=False), 400)

    def test_reviewed_real_room_inputs_derive_but_do_not_install_a_draft(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            results, acceptance, acceptance_encoded = self.reviewed_fixture(directory)
            draft, evidence = CALIBRATION.derive_artifacts(
                results,
                directory,
                acceptance,
                acceptance_encoded,
            )
        self.assertIsNotNone(draft)
        self.assertEqual(draft["status"], "unreviewed")
        self.assertFalse(draft["reviewed_by_owner"])
        self.assertEqual(draft["reviewed_at_unix_ms"], 0)
        self.assertEqual(evidence["status"], "separable_unreviewed")
        self.assertEqual(evidence["selected_minimum_audio_ms"], 200)
        self.assertFalse(evidence["runtime_install_performed"])
        self.assertEqual(
            draft["derivation_sha256"],
            CALIBRATION._sha256_bytes(CALIBRATION._canonical_json(evidence)),
        )

    def test_review_recomputes_evidence_requires_exact_confirmation_and_stays_uninstalled(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            results, acceptance, _ = self.reviewed_fixture(directory)
            results_path = directory / "results.json"
            acceptance_path = directory / "acceptance.json"
            draft_path = directory / "source.draft.json"
            evidence_path = directory / "source.evidence.json"
            reviewed_path = directory / "source.reviewed.json"
            self.write_json(results_path, results)
            self.write_json(acceptance_path, acceptance)
            derive_args = argparse.Namespace(
                results=str(results_path),
                acceptance=str(acceptance_path),
                output=str(draft_path),
                evidence_output=str(evidence_path),
            )
            self.assertEqual(CALIBRATION.run_derive(derive_args), 0)
            self.assertEqual(stat.S_IMODE(draft_path.stat().st_mode), 0o600)
            review_args = argparse.Namespace(
                results=str(results_path),
                acceptance=str(acceptance_path),
                draft=str(draft_path),
                evidence=str(evidence_path),
                owner_confirmation="wrong",
                output=str(reviewed_path),
            )
            with self.assertRaisesRegex(ValueError, "exact Connor"):
                CALIBRATION.run_review(review_args)
            review_args.owner_confirmation = CALIBRATION.OWNER_REVIEW_CONFIRMATION
            self.assertEqual(CALIBRATION.run_review(review_args), 0)
            reviewed = json.loads(reviewed_path.read_text())
        self.assertEqual(reviewed["status"], "reviewed")
        self.assertTrue(reviewed["reviewed_by_owner"])
        self.assertGreater(reviewed["reviewed_at_unix_ms"], 0)
        self.assertNotEqual(reviewed_path, CALIBRATION._runtime_calibration_path())

    def test_install_requires_separate_confirmation_recomputes_and_rotates_safely(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            results, acceptance, _ = self.reviewed_fixture(directory)
            results_path = directory / "results.json"
            acceptance_path = directory / "acceptance.json"
            draft_path = directory / "source.draft.json"
            evidence_path = directory / "source.evidence.json"
            reviewed_path = directory / "source.reviewed.json"
            runtime_path = directory / "runtime" / "source.reviewed.json"
            self.write_json(results_path, results)
            self.write_json(acceptance_path, acceptance)
            self.assertEqual(
                CALIBRATION.run_derive(
                    argparse.Namespace(
                        results=str(results_path),
                        acceptance=str(acceptance_path),
                        output=str(draft_path),
                        evidence_output=str(evidence_path),
                    )
                ),
                0,
            )
            self.assertEqual(
                CALIBRATION.run_review(
                    argparse.Namespace(
                        results=str(results_path),
                        acceptance=str(acceptance_path),
                        draft=str(draft_path),
                        evidence=str(evidence_path),
                        owner_confirmation=CALIBRATION.OWNER_REVIEW_CONFIRMATION,
                        output=str(reviewed_path),
                    )
                ),
                0,
            )
            install_args = argparse.Namespace(
                results=str(results_path),
                acceptance=str(acceptance_path),
                reviewed=str(reviewed_path),
                evidence=str(evidence_path),
                owner_confirmation="wrong",
            )
            with mock.patch.object(
                CALIBRATION,
                "_runtime_calibration_path",
                return_value=runtime_path,
            ):
                with self.assertRaisesRegex(ValueError, "exact Connor"):
                    CALIBRATION.run_install(install_args)
                self.assertFalse(runtime_path.exists())

                install_args.owner_confirmation = CALIBRATION.OWNER_INSTALL_CONFIRMATION
                self.assertEqual(CALIBRATION.run_install(install_args), 0)
                first_hash = REAL.sha256_file(runtime_path)
                self.assertEqual(stat.S_IMODE(runtime_path.stat().st_mode), 0o600)
                self.assertEqual(
                    json.loads(runtime_path.read_text()),
                    json.loads(reviewed_path.read_text()),
                )

                # Reinstalling a verified receipt is an atomic rotation, not an
                # immutable-path dead end.
                self.assertEqual(CALIBRATION.run_install(install_args), 0)
                self.assertEqual(REAL.sha256_file(runtime_path), first_hash)

                tampered_path = directory / "source.tampered.json"
                tampered = json.loads(reviewed_path.read_text())
                tampered["calibration"]["minimum_margin"] += 0.01
                self.write_json(tampered_path, tampered)
                install_args.reviewed = str(tampered_path)
                with self.assertRaisesRegex(ValueError, "changed after derivation"):
                    CALIBRATION.run_install(install_args)
                self.assertEqual(REAL.sha256_file(runtime_path), first_hash)

    def test_runtime_install_refuses_a_linked_destination(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            runtime_directory = directory / "runtime"
            runtime_directory.mkdir(mode=0o700)
            outside = directory / "outside.json"
            self.write_json(outside, {"preserve": True})
            linked = runtime_directory / "source.reviewed.json"
            linked.symlink_to(outside)
            with self.assertRaisesRegex(ValueError, "owner-safe runtime receipt"):
                CALIBRATION._write_json_runtime_receipt(linked, {"replace": False})
            self.assertEqual(json.loads(outside.read_text()), {"preserve": True})

    def test_private_audio_and_reviewed_hash_binding_fail_closed(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            results, acceptance, encoded = self.reviewed_fixture(directory)
            Path(results["cases"][0]["recording_path"]).chmod(0o644)
            with self.assertRaisesRegex(ValueError, "owner-safe regular file"):
                CALIBRATION.derive_artifacts(results, directory, acceptance, encoded)

            Path(results["cases"][0]["recording_path"]).chmod(0o600)
            acceptance["recording_set_sha256"] = "0" * 64
            with self.assertRaisesRegex(ValueError, "reviewed owner acceptance"):
                CALIBRATION.derive_artifacts(
                    results,
                    directory,
                    acceptance,
                    json.dumps(acceptance).encode(),
                )


if __name__ == "__main__":
    unittest.main()
