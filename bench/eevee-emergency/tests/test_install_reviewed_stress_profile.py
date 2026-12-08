import hashlib
import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = (
    Path(__file__).resolve().parents[1] / "install_reviewed_stress_profile.py"
)
SPEC = importlib.util.spec_from_file_location("stress_profile_installer", MODULE_PATH)
INSTALL = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(INSTALL)


class InstallStressProfileTests(unittest.TestCase):
    def write_owner_only(self, path: Path, body: bytes):
        path.write_bytes(body)
        path.chmod(0o600)

    def fixture(self, directory: Path):
        voiceprint = directory / "voiceprint.json"
        calibration = directory / "calibration.json"
        source_calibration = directory / "source.json"
        values = (b"voiceprint", b"calibration", b"source")
        for path, body in zip((voiceprint, calibration, source_calibration), values):
            self.write_owner_only(path, body)
        receipt = {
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
            "voiceprint_sha256": hashlib.sha256(values[0]).hexdigest(),
            "emergency_calibration_sha256": hashlib.sha256(values[1]).hexdigest(),
            "source_calibration_sha256": hashlib.sha256(values[2]).hexdigest(),
            "reviewed_at_unix_ms": 1,
            "reviewed_by_owner": True,
            "case_count": len(INSTALL._READINESS.REQUIRED_STRESS_PROFILE_CONDITIONS) * 2,
            "required_conditions": sorted(
                INSTALL._READINESS.REQUIRED_STRESS_PROFILE_CONDITIONS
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
        profile = directory / "stress.json"
        self.write_owner_only(profile, json.dumps(receipt).encode())
        digest = hashlib.sha256(profile.read_bytes()).hexdigest()
        return profile, digest, voiceprint, calibration, source_calibration

    def test_install_requires_confirmation_exact_hash_and_dependencies(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            profile, digest, voiceprint, calibration, source = self.fixture(directory)
            destination = directory / "installed" / "stress.json"
            with self.assertRaisesRegex(ValueError, "explicit owner confirmation"):
                INSTALL.install(
                    profile,
                    destination,
                    digest,
                    voiceprint,
                    calibration,
                    source,
                    owner_confirmed_review=False,
                )
            self.write_owner_only(voiceprint, b"changed")
            with self.assertRaisesRegex(ValueError, "dependencies"):
                INSTALL.install(
                    profile,
                    destination,
                    digest,
                    voiceprint,
                    calibration,
                    source,
                    owner_confirmed_review=True,
                )

    def test_valid_profile_installs_once_owner_only(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            profile, digest, voiceprint, calibration, source = self.fixture(directory)
            destination = directory / "installed" / "stress.json"
            observed = INSTALL.install(
                profile,
                destination,
                digest,
                voiceprint,
                calibration,
                source,
                owner_confirmed_review=True,
            )
            self.assertEqual(observed, digest)
            self.assertEqual(os.stat(destination).st_mode & 0o777, 0o600)
            with self.assertRaisesRegex(ValueError, "refusing to overwrite"):
                INSTALL.install(
                    profile,
                    destination,
                    digest,
                    voiceprint,
                    calibration,
                    source,
                    owner_confirmed_review=True,
                )


if __name__ == "__main__":
    unittest.main()
