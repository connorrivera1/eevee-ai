import importlib.util
import hashlib
import json
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).resolve().parents[1] / "readiness.py"
SPEC = importlib.util.spec_from_file_location("emergency_readiness", MODULE_PATH)
READINESS = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(READINESS)


class ReadinessTests(unittest.TestCase):
    def reviewed_receipt(self):
        digest = "a" * 64
        return {
            "schema_version": 1,
            "suite_id": "stable_real_environment_emergency",
            "status": "reviewed",
            "environment": {
                "name": "test room",
                "version": "v1",
                "stable": True,
                "owner_consent": True,
            },
            "recording_set_sha256": digest,
            "reviewed_at_unix_ms": 1,
            "reviewed_by_owner": True,
            "case_count": 40,
            "required_scenarios": sorted(READINESS.REQUIRED_REAL_ROOM_SCENARIOS),
            "calibration": {
                "benchmark_receipt": f"sha256:{digest}",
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

    def stress_receipt(self, voiceprint: bytes, calibration: bytes, source: bytes):
        return {
            "schema_version": 1,
            "suite_id": "emergency_stress_speaker_verification",
            "status": "reviewed",
            "environment": {
                "name": "test room",
                "version": "v1",
                "stable": True,
                "owner_consent": True,
            },
            "trial_set_sha256": "d" * 64,
            "voiceprint_sha256": hashlib.sha256(voiceprint).hexdigest(),
            "emergency_calibration_sha256": hashlib.sha256(calibration).hexdigest(),
            "source_calibration_sha256": hashlib.sha256(source).hexdigest(),
            "reviewed_at_unix_ms": 1,
            "reviewed_by_owner": True,
            "case_count": len(READINESS.REQUIRED_STRESS_PROFILE_CONDITIONS) * 2,
            "required_conditions": sorted(
                READINESS.REQUIRED_STRESS_PROFILE_CONDITIONS
            ),
            "metrics": {
                "owner_acceptance_accuracy_bps": 10_000,
                "non_owner_rejection_accuracy_bps": 10_000,
                "playback_rejection_accuracy_bps": 10_000,
                "minimum_owner_acceptance_accuracy_bps": 9_800,
                "minimum_non_owner_rejection_accuracy_bps": 10_000,
                "minimum_playback_rejection_accuracy_bps": 10_000,
            },
        }

    def write_owner_only(self, path: Path, value: bytes):
        path.write_bytes(value)
        path.chmod(0o600)

    def test_failed_case_requires_an_explicit_failure(self):
        item = READINESS.case("missing-route", False, "/tmp/evidence.log", "route absent")
        self.assertFalse(item["passed"])
        self.assertEqual(item["failure"], "route absent")
        self.assertTrue(item["evidence"])

    def test_json_writer_replaces_partial_file(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "receipt.json"
            READINESS.write_json(path, {"ok": True})
            self.assertIn('"ok": true', path.read_text())
            self.assertFalse(path.with_suffix(".json.partial").exists())

    def test_only_owner_safe_exact_reviewed_calibration_is_available(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "reviewed.json"
            path.write_text(json.dumps(self.reviewed_receipt()))
            path.chmod(0o600)
            self.assertTrue(READINESS.reviewed_calibration_available(path))

            path.chmod(0o644)
            self.assertFalse(READINESS.reviewed_calibration_available(path))
            path.chmod(0o600)

            unreviewed = self.reviewed_receipt()
            unreviewed["reviewed_by_owner"] = False
            path.write_text(json.dumps(unreviewed))
            self.assertFalse(READINESS.reviewed_calibration_available(path))

            unknown = self.reviewed_receipt()
            unknown["unexpected"] = True
            path.write_text(json.dumps(unknown))
            self.assertFalse(READINESS.reviewed_calibration_available(path))

    def test_stress_profile_requires_exact_owner_safe_dependency_hashes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            profile = root / "stress.json"
            voiceprint = root / "voiceprint.json"
            calibration = root / "calibration.json"
            source = root / "source.json"
            voiceprint_bytes = b"voiceprint"
            calibration_bytes = b"emergency calibration"
            source_bytes = b"source calibration"
            for path, value in (
                (voiceprint, voiceprint_bytes),
                (calibration, calibration_bytes),
                (source, source_bytes),
            ):
                self.write_owner_only(path, value)
            receipt = self.stress_receipt(
                voiceprint_bytes, calibration_bytes, source_bytes
            )
            self.write_owner_only(profile, json.dumps(receipt).encode())
            self.assertTrue(
                READINESS.reviewed_stress_profile_available(
                    profile, voiceprint, calibration, source
                )
            )

            self.write_owner_only(voiceprint, b"changed")
            self.assertFalse(
                READINESS.reviewed_stress_profile_available(
                    profile, voiceprint, calibration, source
                )
            )

    def test_stress_profile_rejects_permissive_links_and_weak_security_floors(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            profile = root / "stress.json"
            voiceprint = root / "voiceprint.json"
            calibration = root / "calibration.json"
            source = root / "source.json"
            values = (b"voiceprint", b"calibration", b"source")
            for path, value in zip((voiceprint, calibration, source), values):
                self.write_owner_only(path, value)
            receipt = self.stress_receipt(*values)
            receipt["metrics"]["minimum_non_owner_rejection_accuracy_bps"] = 9_999
            self.write_owner_only(profile, json.dumps(receipt).encode())
            self.assertFalse(
                READINESS.reviewed_stress_profile_available(
                    profile, voiceprint, calibration, source
                )
            )

            receipt = self.stress_receipt(*values)
            self.write_owner_only(profile, json.dumps(receipt).encode())
            profile.chmod(0o644)
            self.assertFalse(
                READINESS.reviewed_stress_profile_available(
                    profile, voiceprint, calibration, source
                )
            )
            profile.chmod(0o600)
            linked = root / "linked.json"
            linked.symlink_to(profile)
            self.assertFalse(
                READINESS.reviewed_stress_profile_available(
                    linked, voiceprint, calibration, source
                )
            )


if __name__ == "__main__":
    unittest.main()
