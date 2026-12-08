import importlib.util
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).resolve().parents[1] / "prepare_calibration.py"
SPEC = importlib.util.spec_from_file_location("eevee_emergency_prepare", MODULE_PATH)
PREPARE = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(PREPARE)


class PrepareCalibrationTests(unittest.TestCase):
    @staticmethod
    def runtime(root: Path) -> Path:
        path = root / "eevee-desktop"
        path.write_bytes(b"emergency-prepare-runtime")
        return path

    def test_plan_covers_every_scenario_twice_without_side_effects(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            recording_root = root / "recordings"
            plan = PREPARE.build_plan(
                "office", "v1", recording_root, 2, self.runtime(root)
            )
            self.assertFalse(recording_root.exists())
        self.assertEqual(plan["planned_case_count"], 2 * len(PREPARE.REQUIRED_SCENARIOS))
        self.assertEqual(
            {case["scenario"] for case in plan["cases"]},
            PREPARE.REQUIRED_SCENARIOS,
        )
        self.assertEqual(set(PREPARE.SCENARIO_PROTOCOLS), PREPARE.REQUIRED_SCENARIOS)
        self.assertFalse(plan["recording_started"])
        self.assertFalse(plan["microphone_access_performed"])
        self.assertFalse(plan["external_emergency_contact_performed"])
        self.assertFalse(plan["passing_receipt_emitted"])
        self.assertTrue(plan["live_transport_structurally_forbidden"])
        self.assertTrue(all(not case["external_contact_allowed"] for case in plan["cases"]))
        self.assertTrue(all(case["transport"] == "sealed_mock_recorder" for case in plan["cases"]))
        self.assertTrue(
            all(
                set(case["expected"]) == PREPARE.OUTCOME_FIELDS
                and set(case["expected"].values()) == {None}
                and set(case["observed"]) == PREPARE.OUTCOME_FIELDS
                and set(case["observed"].values()) == {None}
                and case["required_expected_policy"]
                == PREPARE.required_expected_outcome(case["scenario"])
                and case["scenario_protocol"]
                == PREPARE.SCENARIO_PROTOCOLS[case["scenario"]]
                and case["expected_review_status"] == "pending_human_review"
                for case in plan["cases"]
            )
        )
        self.assertEqual(
            plan["results_contract"],
            "bench/eevee-emergency/real-environment-schema.json",
        )

    def test_other_person_cases_keep_consent_pending(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            plan = PREPARE.build_plan(
                "office", "v1", root / "recordings", 2, self.runtime(root)
            )
        cases = [case for case in plan["cases"] if case["contains_other_people"]]
        self.assertTrue(cases)
        self.assertTrue(all(case["consent"]["other_people"] == "pending" for case in cases))

    def test_sandbox_outages_do_not_invent_audio_paths(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            plan = PREPARE.build_plan(
                "office", "v1", root / "recordings", 2, self.runtime(root)
            )
        cases = [case for case in plan["cases"] if case["fixture_kind"] == "sandbox_state"]
        self.assertTrue(cases)
        self.assertTrue(all(case["recording_path"] is None for case in cases))

    def test_single_repetition_and_overwrite_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            with self.assertRaisesRegex(ValueError, "two repetitions"):
                PREPARE.build_plan(
                    "office", "v1", root / "recordings", 1, self.runtime(root)
                )
            path = root / "plan.json"
            path.write_text("owner data")
            with self.assertRaisesRegex(ValueError, "refusing to overwrite"):
                PREPARE.write_json(path, {"unsafe": False})
            self.assertEqual(path.read_text(), "owner data")


if __name__ == "__main__":
    unittest.main()
