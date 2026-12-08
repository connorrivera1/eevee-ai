import argparse
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).resolve().parents[1] / "verify_real_environment_receipt.py"
SPEC = importlib.util.spec_from_file_location("eevee_real_receipt_verify", MODULE_PATH)
VERIFY = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(VERIFY)


class RealEnvironmentReceiptVerifierTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.runtime_artifact = Path(self.temporary.name) / "eevee-desktop"
        self.runtime_artifact.write_bytes(b"real-environment-verifier-runtime")

    def tearDown(self):
        self.temporary.cleanup()

    def receipt(self, profile: str) -> dict:
        contract = VERIFY.CONTRACTS[profile]
        value = {
            "schema_version": 2,
            "suite_id": contract["suite_id"],
            "status": "reviewed",
            "generated_at_utc": "2026-08-14T00:00:00+00:00",
            "environment": {
                "stable": True,
                "name": "fixture",
                "version": "1",
                "owner_consent": True,
            },
            "recording_set_sha256": "a" * 64,
            "reviewed_at_unix_ms": 1,
            "reviewed_by_owner": True,
            "implementation_binding": VERIFY.implementation_binding(
                VERIFY.REPO_ROOT, contract["suite_id"]
            ),
            "runtime_artifact": VERIFY.runtime_artifact_binding(
                self.runtime_artifact
            ),
            "metrics": {"fixture": 1},
            "cases": [
                {"id": f"case-{index}", "passed": True, "evidence": "fixture"}
                for index in range(contract["minimum_cases"])
            ],
        }
        if profile == "voice":
            value["provenance"] = "unit fixture"
        if contract["requires_external_contact_false"]:
            value["external_emergency_contact_performed"] = False
        return value

    def test_valid_receipts_preserve_exact_cases(self):
        for profile in VERIFY.CONTRACTS:
            with self.subTest(profile=profile), tempfile.TemporaryDirectory() as temporary:
                source = Path(temporary) / "source.json"
                output = Path(temporary) / "output.json"
                VERIFY.write_json(source, self.receipt(profile))
                status = VERIFY.verify(
                    argparse.Namespace(
                        profile=profile,
                        input=str(source),
                        case_output=str(output),
                        runtime_artifact=str(self.runtime_artifact),
                    )
                )
                derived = json.loads(output.read_text())
                self.assertEqual(status, 0)
                self.assertEqual(len(derived["cases"]), VERIFY.CONTRACTS[profile]["minimum_cases"])

    def test_missing_receipts_emit_explicit_minimum_zero_cases(self):
        for profile, contract in VERIFY.CONTRACTS.items():
            with self.subTest(profile=profile), tempfile.TemporaryDirectory() as temporary:
                output = Path(temporary) / "output.json"
                status = VERIFY.verify(
                    argparse.Namespace(
                        profile=profile,
                        input=str(Path(temporary) / "missing.json"),
                        case_output=str(output),
                        runtime_artifact=str(self.runtime_artifact),
                    )
                )
                derived = json.loads(output.read_text())
                self.assertEqual(status, 1)
                self.assertEqual(len(derived["cases"]), contract["minimum_cases"])
                self.assertTrue(all(case["passed"] is False for case in derived["cases"]))

    def test_review_and_emergency_transport_fail_closed(self):
        voice = self.receipt("voice")
        voice["reviewed_by_owner"] = False
        self.assertTrue(
            VERIFY.validate_source(
                "voice", voice, runtime_artifact=self.runtime_artifact
            )
        )
        emergency = self.receipt("emergency")
        emergency["external_emergency_contact_performed"] = True
        self.assertTrue(
            VERIFY.validate_source(
                "emergency", emergency, runtime_artifact=self.runtime_artifact
            )
        )

    def test_implementation_drift_fails_closed(self):
        for profile in VERIFY.CONTRACTS:
            with self.subTest(profile=profile):
                receipt = self.receipt(profile)
                receipt["implementation_binding"]["fingerprint_sha256"] = "0" * 64
                errors = VERIFY.validate_source(
                    profile, receipt, runtime_artifact=self.runtime_artifact
                )
                self.assertIn(
                    "receipt targets a different implementation contract", errors
                )

    def test_linked_receipt_is_not_resolved_into_apparent_evidence(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / "source.json"
            linked = directory / "linked.json"
            output = directory / "output.json"
            VERIFY.write_json(source, self.receipt("voice"))
            linked.symlink_to(source)
            status = VERIFY.verify(
                argparse.Namespace(
                    profile="voice",
                    input=str(linked),
                    case_output=str(output),
                    runtime_artifact=str(self.runtime_artifact),
                )
            )
            derived = json.loads(output.read_text())
            self.assertEqual(status, 1)
            self.assertTrue(all(case["passed"] is False for case in derived["cases"]))

    def test_runtime_artifact_drift_fails_closed(self):
        receipt = self.receipt("voice")
        self.runtime_artifact.write_bytes(b"changed-runtime-bytes")
        errors = VERIFY.validate_source(
            "voice", receipt, runtime_artifact=self.runtime_artifact
        )
        self.assertIn(
            "receipt targets a different installed runtime artifact", errors
        )


if __name__ == "__main__":
    unittest.main()
