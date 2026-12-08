import importlib.util
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).resolve().parents[1] / "prepare_session.py"
SPEC = importlib.util.spec_from_file_location("eevee_voice_prepare", MODULE_PATH)
PREPARE = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(PREPARE)


class PrepareSessionTests(unittest.TestCase):
    @staticmethod
    def runtime(root: Path) -> Path:
        path = root / "eevee-desktop"
        path.write_bytes(b"voice-prepare-runtime")
        return path

    def test_plan_covers_every_scenario_twice_without_recording(self):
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
        self.assertFalse(plan["passing_receipt_emitted"])
        self.assertTrue(all(case["capture_status"] == "pending" for case in plan["cases"]))
        self.assertTrue(
            all(
                set(case["expected"]) == PREPARE.EXPECTED_OUTCOME_KEYS
                and set(case["expected"].values()) == {None}
                and set(case["observed"]) == PREPARE.OBSERVED_OUTCOME_KEYS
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
            "bench/eevee-voice/real-environment-schema.json",
        )
        self.assertEqual(
            plan["capture_runner"],
            "bench/eevee-voice/capture_session.py",
        )

    def test_other_person_cases_fail_closed_on_consent(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            plan = PREPARE.build_plan(
                "office", "v1", root / "recordings", 2, self.runtime(root)
            )
        other_cases = [case for case in plan["cases"] if case["contains_other_people"]]
        self.assertTrue(other_cases)
        self.assertTrue(
            all(case["consent"]["other_people"] == "pending" for case in other_cases)
        )
        playback_cases = [
            case for case in plan["cases"] if case["scenario"] in PREPARE.PLAYBACK_SCENARIOS
        ]
        self.assertTrue(playback_cases)
        self.assertTrue(
            all(
                case["consent"]["playback_fixture_rights"] == "pending"
                for case in playback_cases
            )
        )

    def test_single_repetition_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            with self.assertRaisesRegex(ValueError, "two repetitions"):
                PREPARE.build_plan(
                    "office", "v1", root / "recordings", 1, self.runtime(root)
                )


if __name__ == "__main__":
    unittest.main()
