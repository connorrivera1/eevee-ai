import importlib.util
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location(
    "rust_scenario_runner", ROOT / "rust-scenario-runner.py"
)
assert SPEC is not None and SPEC.loader is not None
RUNNER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUNNER)


class ResourceSafeRunnerTests(unittest.TestCase):
    def test_rust_scenarios_are_single_job_and_low_priority(self):
        command = RUNNER.rust_test_argv(
            "eevee-voice", "emergency::tests::inferred_danger_alone_can_never_activate"
        )
        self.assertEqual(command[:3], ["/usr/bin/nice", "-n", "10"])
        self.assertEqual(command[command.index("--jobs") + 1], "1")
        self.assertEqual(command[-2:], ["--", "--exact"])


if __name__ == "__main__":
    unittest.main()
