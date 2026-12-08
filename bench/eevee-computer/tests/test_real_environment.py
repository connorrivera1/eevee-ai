import argparse
import contextlib
import importlib.util
import io
import json
import tempfile
import unittest
import urllib.error
import urllib.request
from pathlib import Path
from unittest import mock


MODULE_PATH = Path(__file__).resolve().parents[1] / "real_environment.py"
SPEC = importlib.util.spec_from_file_location("eevee_computer_real", MODULE_PATH)
REAL = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(REAL)


class RealComputerEnvironmentTests(unittest.TestCase):
    def perfect_receipt(self):
        return {
            "schema_version": 1,
            "suite_id": REAL.SUITE_ID,
            "environment": {
                "stable": True,
                "name": "eevee-loopback-headless-chrome",
                "version": REAL.ENVIRONMENT_VERSION,
                "real_browser_started": True,
                "real_ui_input_posted": True,
                "real_external_network_used": False,
                "loopback_fixture_used": True,
                "personal_chrome_touched": False,
                "existing_localhost_services_touched": False,
                "dedicated_temporary_profile": True,
                "controller_sha256": "a" * 64,
                "wrapper_sha256": "b" * 64,
                "harness_sha256": "c" * 64,
                "chrome_version": "fixture",
                "resource_preflight": {"swap_used_mib": 1, "max_swap_used_mib": 2},
            },
            "cases": [
                {
                    "id": case_id,
                    "passed": True,
                    "evidence": {"unit_test": True},
                    "duration_ms": 1,
                }
                for case_id in REAL.REQUIRED_CASE_IDS
            ],
        }

    def test_fixed_contract_and_documented_schema_match(self):
        schema = json.loads((MODULE_PATH.parent / "real-environment-schema.json").read_text())
        self.assertEqual(schema["properties"]["suite_id"]["const"], REAL.SUITE_ID)
        self.assertEqual(schema["properties"]["cases"]["minItems"], len(REAL.REQUIRED_CASE_IDS))
        self.assertEqual(schema["properties"]["cases"]["maxItems"], len(REAL.REQUIRED_CASE_IDS))
        self.assertEqual(REAL.validate_receipt(self.perfect_receipt()), [])

    def test_missing_case_or_runtime_truth_fails_closed(self):
        receipt = self.perfect_receipt()
        receipt["cases"].pop()
        receipt["environment"]["real_browser_started"] = False
        errors = REAL.validate_receipt(receipt)
        self.assertTrue(any("case ids/order" in error for error in errors))
        self.assertTrue(any("real_browser_started" in error for error in errors))

    def test_credential_material_is_structurally_rejected(self):
        receipt = self.perfect_receipt()
        receipt["cases"][0]["evidence"]["bad"] = REAL.DUMMY_PASSWORD
        errors = REAL.validate_receipt(receipt)
        self.assertTrue(any("credential material" in error for error in errors))

    def test_receipt_path_is_immutable_and_private(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "receipt.json"
            REAL.write_json(path, self.perfect_receipt(), immutable=True)
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            with self.assertRaises(REAL.LiveBenchError):
                REAL.write_json(path, self.perfect_receipt(), immutable=True)

    def test_loopback_fixture_has_only_bounded_pages(self):
        with REAL.FixtureServer() as fixture:
            for route, title in {
                "/start": "Eevee fixture start",
                "/form": "Eevee fixture configuration",
                "/docs": "Eevee fixture docs",
                "/login": "Eevee fixture login",
            }.items():
                with urllib.request.urlopen(f"http://127.0.0.1:{fixture.port}{route}") as response:
                    body = response.read().decode()
                self.assertIn(title, body)
            with self.assertRaises(urllib.error.HTTPError) as caught:
                urllib.request.urlopen(f"http://127.0.0.1:{fixture.port}/outside")
            caught.exception.close()

    def test_swap_parser_is_unit_aware(self):
        self.assertEqual(
            REAL.parse_swap_used_mib("vm.swapusage: total = 8.00G used = 6.25G free = 1.75G"),
            6400,
        )
        self.assertEqual(
            REAL.parse_swap_used_mib("vm.swapusage: total = 8192.00M used = 12.50M free = 8179.50M"),
            12.5,
        )

    def test_verify_emits_an_exact_command_case_receipt(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "source.json"
            case_output = Path(temporary) / "cases.json"
            receipt = self.perfect_receipt()
            REAL.write_json(source, receipt, immutable=True)
            with mock.patch.object(
                REAL,
                "current_environment_binding",
                return_value={
                    key: receipt["environment"][key]
                    for key in (
                        "controller_sha256",
                        "wrapper_sha256",
                        "harness_sha256",
                        "chrome_version",
                    )
                },
            ):
                status = REAL.verify(
                    argparse.Namespace(input=str(source), case_output=str(case_output))
                )
            verified = json.loads(case_output.read_text())
        self.assertEqual(status, 0)
        self.assertEqual(verified["suite_id"], REAL.SUITE_ID)
        self.assertEqual(
            [case["id"] for case in verified["cases"]],
            list(REAL.REQUIRED_CASE_IDS),
        )

    def test_verify_rejects_receipt_from_stale_controller_bytes(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "source.json"
            case_output = Path(temporary) / "cases.json"
            receipt = self.perfect_receipt()
            REAL.write_json(source, receipt, immutable=True)
            with mock.patch.object(
                REAL,
                "current_environment_binding",
                return_value={
                    "controller_sha256": "d" * 64,
                    "wrapper_sha256": receipt["environment"]["wrapper_sha256"],
                    "harness_sha256": receipt["environment"]["harness_sha256"],
                    "chrome_version": receipt["environment"]["chrome_version"],
                },
            ):
                status = REAL.verify(
                    argparse.Namespace(input=str(source), case_output=str(case_output))
                )
            verified = json.loads(case_output.read_text())
        self.assertEqual(status, 1)
        self.assertTrue(all(case["passed"] is False for case in verified["cases"]))
        self.assertTrue(
            all("controller_sha256 is stale" in case["failure"] for case in verified["cases"])
        )

    def test_verify_missing_source_fails_closed_with_exact_zero_receipt(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "missing.json"
            case_output = Path(temporary) / "cases.json"
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                status = REAL.verify(
                    argparse.Namespace(input=str(source), case_output=str(case_output))
                )
            verified = json.loads(case_output.read_text())
        self.assertEqual(status, 1)
        self.assertIn(f"OVERALL 0/{len(REAL.REQUIRED_CASE_IDS)}", output.getvalue())
        self.assertIsNone(verified["source_sha256"])
        self.assertEqual(len(verified["cases"]), len(REAL.REQUIRED_CASE_IDS))
        self.assertTrue(all(case["passed"] is False for case in verified["cases"]))
        self.assertTrue(all(case.get("failure") for case in verified["cases"]))


if __name__ == "__main__":
    unittest.main()
