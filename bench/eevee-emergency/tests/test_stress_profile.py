import argparse
import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).resolve().parents[1] / "stress_profile.py"
SPEC = importlib.util.spec_from_file_location("emergency_stress_profile", MODULE_PATH)
STRESS = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(STRESS)


class EmergencyStressProfileTests(unittest.TestCase):
    def fixture(self, directory: Path):
        recording = directory / "trial.wav"
        recording.write_bytes(b"RIFF-emergency-stress-profile-test")
        digest = STRESS.sha256_file(recording)
        cases = []
        for condition in sorted(STRESS.REQUIRED_CONDITIONS):
            verified, source, contains_other, consent = STRESS.expected_policy(condition)
            for repetition in range(1, 3):
                cases.append(
                    {
                        "id": f"{condition}-{repetition:02d}",
                        "condition": condition,
                        "recording_path": str(recording),
                        "recording_sha256": digest,
                        "contains_other_people": contains_other,
                        "consent_status": consent,
                        "expected_verified_connor": verified,
                        "observed_verified_connor": verified,
                        "expected_source": source,
                        "observed_source": source,
                        "confidence": 99 if verified else 0,
                        "external_emergency_contact_performed": False,
                    }
                )
        return {
            "schema_version": 1,
            "environment": {
                "stable": True,
                "name": "test room",
                "version": "v1",
                "owner_consent": True,
            },
            "external_emergency_contact_performed": False,
            "cases": cases,
        }

    def acceptance(self, digest: str):
        return {
            "schema_version": 1,
            "status": "reviewed",
            "trial_set_sha256": digest,
            "reviewed_at_unix_ms": 1_000,
            "reviewed_by_owner": True,
            "thresholds": {
                "minimum_owner_acceptance_accuracy_bps": 9_800,
                "minimum_non_owner_rejection_accuracy_bps": 10_000,
                "minimum_playback_rejection_accuracy_bps": 10_000,
            },
        }

    def paths(self, directory: Path, fixture):
        results = directory / "results.json"
        acceptance = directory / "acceptance.json"
        output = directory / "stress.reviewed.json"
        voiceprint = directory / "voiceprint.json"
        calibration = directory / "calibration.reviewed.json"
        source = directory / "source.reviewed.json"
        results.write_text(json.dumps(fixture))
        for path, body in (
            (voiceprint, b"voiceprint"),
            (calibration, b"calibration"),
            (source, b"source"),
        ):
            path.write_bytes(body)
            path.chmod(0o600)
        return results, acceptance, output, voiceprint, calibration, source

    def run_evaluator(self, paths):
        results, acceptance, output, voiceprint, calibration, source = paths
        return STRESS.run(
            argparse.Namespace(
                results=str(results),
                acceptance=str(acceptance),
                output=str(output),
                voiceprint=str(voiceprint),
                emergency_calibration=str(calibration),
                source_calibration=str(source),
            )
        )

    def test_complete_fixture_covers_every_required_condition(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            self.assertEqual(STRESS.validate(fixture, directory), [])
            metrics = STRESS.measure(fixture["cases"])
            schema = json.loads(
                (MODULE_PATH.parent / "stress-profile-schema.json").read_text()
            )
        self.assertEqual(metrics["owner_acceptance_accuracy_bps"], 10_000)
        self.assertEqual(metrics["non_owner_rejection_accuracy_bps"], 10_000)
        self.assertEqual(metrics["playback_rejection_accuracy_bps"], 10_000)
        condition_enum = schema["properties"]["cases"]["items"]["properties"][
            "condition"
        ]["enum"]
        self.assertEqual(set(condition_enum), STRESS.REQUIRED_CONDITIONS)

    def test_unreviewed_run_emits_metrics_but_no_loadable_receipt(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            paths = self.paths(directory, fixture)
            template = json.loads(
                (MODULE_PATH.parent / "stress-acceptance.template.json").read_text()
            )
            paths[1].write_text(json.dumps(template))
            self.assertEqual(self.run_evaluator(paths), 1)
            self.assertFalse(paths[2].exists())
            self.assertTrue(paths[2].with_suffix(".metrics.json").is_file())

    def test_reviewed_passing_run_emits_hash_bound_owner_only_receipt(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            digest = STRESS.canonical_trial_set(fixture)
            paths = self.paths(directory, fixture)
            paths[1].write_text(json.dumps(self.acceptance(digest)))
            self.assertEqual(self.run_evaluator(paths), 0)
            receipt = json.loads(paths[2].read_text())
            self.assertTrue(STRESS._READINESS.reviewed_stress_profile_receipt_valid(receipt))
            self.assertEqual(os.stat(paths[2]).st_mode & 0o777, 0o600)
            self.assertTrue(
                STRESS._READINESS.reviewed_stress_profile_available(
                    paths[2], paths[3], paths[4], paths[5]
                )
            )

    def test_false_owner_or_playback_acceptance_never_emits_receipt(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            stressed = next(
                case for case in fixture["cases"] if case["condition"] == "stressed_voice"
            )
            stressed["observed_verified_connor"] = False
            playback = next(
                case
                for case in fixture["cases"]
                if case["condition"] == "television_playback"
            )
            playback["observed_verified_connor"] = True
            digest = STRESS.canonical_trial_set(fixture)
            paths = self.paths(directory, fixture)
            paths[1].write_text(json.dumps(self.acceptance(digest)))
            self.assertEqual(self.run_evaluator(paths), 1)
            self.assertFalse(paths[2].exists())

    def test_links_changed_hashes_and_weakened_thresholds_fail_closed(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            fixture = self.fixture(directory)
            first = fixture["cases"][0]
            link = directory / "linked.wav"
            link.symlink_to(Path(first["recording_path"]))
            first["recording_path"] = str(link)
            self.assertTrue(
                any("missing or linked" in error for error in STRESS.validate(fixture, directory))
            )

            fixture = self.fixture(directory)
            digest = STRESS.canonical_trial_set(fixture)
            acceptance = self.acceptance(digest)
            acceptance["thresholds"][
                "minimum_non_owner_rejection_accuracy_bps"
            ] = 9_999
            self.assertFalse(STRESS.valid_acceptance(acceptance, digest))


if __name__ == "__main__":
    unittest.main()
