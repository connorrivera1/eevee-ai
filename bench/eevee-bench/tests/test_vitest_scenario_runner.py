from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path


RUNNER_PATH = Path(__file__).resolve().parents[2] / "vitest-scenario-runner.py"
SPEC = importlib.util.spec_from_file_location("vitest_scenario_runner", RUNNER_PATH)
assert SPEC is not None and SPEC.loader is not None
RUNNER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUNNER)


class VitestScenarioRunnerTests(unittest.TestCase):
    def test_assertion_cases_bind_each_case_to_persistent_report(self) -> None:
        evidence_report = Path("/tmp/installed_voice_ui_control.vitest-report.json")
        report = {
            "testResults": [
                {
                    "name": "src/localTranscription.test.ts",
                    "assertionResults": [
                        {
                            "fullName": "LocalTranscription commits owner speech",
                            "status": "passed",
                            "duration": 7,
                        }
                    ],
                }
            ]
        }

        cases = RUNNER.assertion_cases(report, evidence_report)

        self.assertEqual(len(cases), 1)
        self.assertTrue(cases[0]["passed"])
        self.assertEqual(cases[0]["evidence"], str(evidence_report))
        self.assertEqual(cases[0]["source"], "src/localTranscription.test.ts")


if __name__ == "__main__":
    unittest.main()
