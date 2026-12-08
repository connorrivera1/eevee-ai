import hashlib
import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = (
    Path(__file__).resolve().parents[1] / "install_reviewed_calibration.py"
)
SPEC = importlib.util.spec_from_file_location("eevee_emergency_installer", MODULE_PATH)
INSTALL = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(INSTALL)


class InstallReviewedCalibrationTests(unittest.TestCase):
    def receipt(self):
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
            "reviewed_at_unix_ms": 1_000,
            "reviewed_by_owner": True,
            "case_count": 40,
            "required_scenarios": sorted(
                INSTALL._READINESS.REQUIRED_REAL_ROOM_SCENARIOS
            ),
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

    def source(self, directory: Path):
        source = directory / "reviewed.json"
        source.write_text(json.dumps(self.receipt()))
        source.chmod(0o600)
        digest = hashlib.sha256(source.read_bytes()).hexdigest()
        return source, digest

    def test_explicit_owner_confirmation_and_exact_digest_are_required(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source, digest = self.source(directory)
            destination = directory / "installed" / "calibration.json"
            with self.assertRaisesRegex(ValueError, "explicit owner confirmation"):
                INSTALL.install(
                    source,
                    destination,
                    digest,
                    owner_confirmed_review=False,
                )
            with self.assertRaisesRegex(ValueError, "does not match"):
                INSTALL.install(
                    source,
                    destination,
                    "b" * 64,
                    owner_confirmed_review=True,
                )
            self.assertFalse(destination.exists())

    def test_valid_receipt_is_installed_once_with_owner_only_permissions(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source, digest = self.source(directory)
            destination = directory / "installed" / "calibration.json"
            installed_digest = INSTALL.install(
                source,
                destination,
                digest,
                owner_confirmed_review=True,
            )
            self.assertEqual(installed_digest, digest)
            self.assertEqual(os.stat(destination).st_mode & 0o777, 0o600)
            self.assertEqual(source.read_bytes(), destination.read_bytes())
            self.assertTrue(
                INSTALL._READINESS.reviewed_calibration_available(destination)
            )
            with self.assertRaisesRegex(ValueError, "refusing to overwrite"):
                INSTALL.install(
                    source,
                    destination,
                    digest,
                    owner_confirmed_review=True,
                )

    def test_linked_or_permissive_source_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source, digest = self.source(directory)
            destination = directory / "installed" / "calibration.json"
            link = directory / "linked.json"
            link.symlink_to(source)
            with self.assertRaisesRegex(ValueError, "not owner-safe"):
                INSTALL.install(
                    link,
                    destination,
                    digest,
                    owner_confirmed_review=True,
                )
            source.chmod(0o644)
            with self.assertRaisesRegex(ValueError, "not owner-safe"):
                INSTALL.install(
                    source,
                    destination,
                    digest,
                    owner_confirmed_review=True,
                )


if __name__ == "__main__":
    unittest.main()
