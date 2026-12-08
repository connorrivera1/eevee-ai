import importlib.util
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).resolve().parents[2] / "rust-scenario-runner.py"
SPEC = importlib.util.spec_from_file_location("eevee_scenario_runner", MODULE_PATH)
RUNNER = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(RUNNER)


class ScenarioRunnerTests(unittest.TestCase):
    def manifest(self, case):
        return {
            "schema_version": 1,
            "suite_id": "test",
            "crate": "eevee-runtime",
            "cases": [case],
        }

    def test_fixed_node_case_is_valid_and_has_no_shell_expansion(self):
        case = {
            "id": "node-contract",
            "command": ["{node}", "--test", "script/tests/example.test.js"],
            "success_pattern": r"^(?:#|ℹ) pass 1$",
            "requirement": "the local controller contract passes",
        }
        self.assertEqual(RUNNER.validate_manifest(self.manifest(case)), [])
        self.assertEqual(
            RUNNER.fixed_command_argv(case["command"], "/fixed/node"),
            ["/fixed/node", "--test", "script/tests/example.test.js"],
        )
        self.assertIsNotNone(
            RUNNER.re.search(case["success_pattern"], "# pass 1", RUNNER.re.MULTILINE)
        )
        self.assertIsNotNone(
            RUNNER.re.search(case["success_pattern"], "ℹ pass 1", RUNNER.re.MULTILINE)
        )

    def test_case_cannot_mix_rust_and_command_or_inject_placeholders(self):
        mixed = {
            "id": "mixed",
            "rust_test": "module::tests::one",
            "command": ["{node}", "--test", "test.js"],
            "success_pattern": "ok",
            "requirement": "one exact runner",
        }
        self.assertTrue(RUNNER.validate_manifest(self.manifest(mixed)))
        injected = {
            "id": "injected",
            "command": ["{node}", "--test", "{repo_root}/test.js"],
            "success_pattern": "ok",
            "requirement": "no runtime expansion",
        }
        self.assertTrue(RUNNER.validate_manifest(self.manifest(injected)))


if __name__ == "__main__":
    unittest.main()
