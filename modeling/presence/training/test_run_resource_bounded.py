import json
import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

PRESENCE_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(PRESENCE_ROOT / "training"))
sys.path.insert(0, str(PRESENCE_ROOT / "runtime"))

from run_resource_bounded import (
    final_exit_status,
    parse_group_rss_kib,
    process_group_alive,
    runtime_limit_reached,
    swap_start_has_growth_headroom,
)


class ResourceBoundedRunnerTests(unittest.TestCase):
    def test_process_group_rss_parser_sums_only_target_group(self):
        output = """
          42 100
          17 999
          42 250
          malformed
        """
        self.assertEqual(parse_group_rss_kib(output, 42), 350)

    def test_missing_process_group_is_not_alive(self):
        self.assertFalse(process_group_alive(2_000_000_000))

    def test_runtime_limit_is_disabled_by_zero(self):
        self.assertFalse(runtime_limit_reached(10.0, 0.0, now_monotonic=1_000.0))

    def test_runtime_limit_uses_monotonic_deadline(self):
        self.assertFalse(runtime_limit_reached(10.0, 60.0, now_monotonic=69.9))
        self.assertTrue(runtime_limit_reached(10.0, 60.0, now_monotonic=70.0))

    def test_worktree_drift_overrides_success_or_expected_test_failure(self):
        self.assertEqual(final_exit_status(0, True), 0)
        self.assertEqual(final_exit_status(1, True), 1)
        self.assertEqual(final_exit_status(0, False), 76)
        self.assertEqual(final_exit_status(1, False), 76)

    def test_swap_start_reserves_the_entire_growth_budget(self):
        maximum = int(6.60 * 1024**3)
        growth = int(0.25 * 1024**3)
        latest_safe_start = maximum - growth
        self.assertTrue(
            swap_start_has_growth_headroom(latest_safe_start, maximum, growth)
        )
        self.assertFalse(
            swap_start_has_growth_headroom(latest_safe_start + 1, maximum, growth)
        )

    def test_external_stop_terminates_the_bounded_child_group(self):
        runner = Path(__file__).resolve().parent / "run_resource_bounded.py"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            receipt = root / "receipt.json"
            wrapper = subprocess.Popen(
                [
                    sys.executable,
                    str(runner),
                    "--cwd",
                    str(root),
                    "--receipt",
                    str(receipt),
                    "--disable-resource-watchdog",
                    "--check-interval-seconds",
                    "0.25",
                    "--",
                    sys.executable,
                    "-c",
                    "import time; time.sleep(30)",
                ],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            child_group = None
            try:
                deadline = time.monotonic() + 5.0
                while time.monotonic() < deadline:
                    if receipt.is_file():
                        state = json.loads(receipt.read_text())
                        if state.get("status") == "running":
                            child_group = int(state["pid"])
                            break
                    time.sleep(0.05)
                self.assertIsNotNone(child_group)
                os.kill(wrapper.pid, signal.SIGTERM)
                self.assertEqual(wrapper.wait(timeout=10), 75)
                state = json.loads(receipt.read_text())
                self.assertEqual(state["status"], "aborted")
                self.assertEqual(
                    state["abort_reason"],
                    "external stop requested by SIGTERM",
                )
                self.assertFalse(process_group_alive(int(child_group)))
            finally:
                if wrapper.poll() is None:
                    wrapper.terminate()
                    try:
                        wrapper.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        wrapper.kill()
                if child_group is not None and process_group_alive(child_group):
                    os.killpg(child_group, signal.SIGKILL)


if __name__ == "__main__":
    unittest.main()
