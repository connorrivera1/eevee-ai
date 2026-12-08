import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

PRESENCE_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(PRESENCE_ROOT / "training"))
sys.path.insert(0, str(PRESENCE_ROOT / "runtime"))

from heavy_compute_guard import (
    GIB,
    ResourceLimits,
    ResourceSnapshot,
    assert_safe_to_start,
    parse_memory_free_percent,
    parse_swap_usage,
    swap_headroom_is_below,
    worktree_fingerprint,
)


class HeavyComputeGuardTests(unittest.TestCase):
    def snapshot(self, *, free: float = 80.0, load: float = 2.0) -> ResourceSnapshot:
        return ResourceSnapshot(24 * GIB, free, load, 12, 8 * GIB, 512 * 1024**2)

    def clean_repo(self, root: Path) -> Path:
        repo = root / "repo"
        repo.mkdir()
        subprocess.run(["git", "init", "-q", str(repo)], check=True)
        return repo

    def test_parses_memory_pressure_contract(self):
        self.assertEqual(
            parse_memory_free_percent("System-wide memory free percentage: 72%\n"),
            72.0,
        )
        with self.assertRaisesRegex(ValueError, "free percentage"):
            parse_memory_free_percent("no reading")
        self.assertEqual(
            parse_swap_usage(
                "vm.swapusage: total = 8192.00M used = 512.50M free = 7679.50M"
            ),
            (8192 * 1024**2, int(512.5 * 1024**2)),
        )

    def test_dirty_worktree_fails_closed_without_override(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.clean_repo(Path(directory))
            (repo / "unsaved-fix.py").write_text("value = 1\n")
            with self.assertRaisesRegex(RuntimeError, "uncommitted or untracked"):
                assert_safe_to_start(
                    repo, ResourceLimits(), snapshot=self.snapshot()
                )

    def test_pressure_and_oversized_allocator_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.clean_repo(Path(directory))
            with self.assertRaisesRegex(RuntimeError, "memory free percentage"):
                assert_safe_to_start(
                    repo, ResourceLimits(), snapshot=self.snapshot(free=40.0)
                )
            with self.assertRaisesRegex(RuntimeError, "physical-memory ceiling"):
                assert_safe_to_start(
                    repo,
                    ResourceLimits(mlx_memory_limit_bytes=8 * GIB),
                    snapshot=self.snapshot(),
                )

    def test_safe_receipt_contains_no_worktree_paths(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.clean_repo(Path(directory))
            receipt = assert_safe_to_start(
                repo, ResourceLimits(), snapshot=self.snapshot()
            )
            self.assertTrue(receipt["safe_to_start"])
            self.assertFalse(receipt["worktree"]["dirty"])
            self.assertNotIn("entries", json.dumps(receipt))

    def test_fingerprint_detects_content_changes_with_unchanged_status_paths(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.clean_repo(Path(directory))
            tracked = repo / "tracked.py"
            tracked.write_text("value = 1\n")
            subprocess.run(["git", "-C", str(repo), "add", "tracked.py"], check=True)
            subprocess.run(
                [
                    "git",
                    "-C",
                    str(repo),
                    "-c",
                    "user.name=Eevee Test",
                    "-c",
                    "user.email=eevee-test@example.invalid",
                    "commit",
                    "-qm",
                    "fixture",
                ],
                check=True,
            )
            tracked.write_text("value = 2\n")
            before = worktree_fingerprint(repo)
            tracked.write_text("value = 3\n")
            after = worktree_fingerprint(repo)
            self.assertEqual(before["status_sha256"], after["status_sha256"])
            self.assertNotEqual(before["content_sha256"], after["content_sha256"])

            untracked = repo / "notes.txt"
            untracked.write_text("first\n")
            before = worktree_fingerprint(repo)
            untracked.write_text("second\n")
            after = worktree_fingerprint(repo)
            self.assertEqual(before["status_sha256"], after["status_sha256"])
            self.assertNotEqual(before["content_sha256"], after["content_sha256"])

    def test_swap_exhaustion_is_rejected_even_when_pressure_percent_looks_ok(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.clean_repo(Path(directory))
            snapshot = ResourceSnapshot(
                24 * GIB,
                70.0,
                2.0,
                12,
                11 * GIB,
                10 * GIB,
            )
            with self.assertRaisesRegex(RuntimeError, "swap use"):
                assert_safe_to_start(repo, ResourceLimits(), snapshot=snapshot)

    def test_unallocated_swap_pool_is_not_treated_as_exhausted(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.clean_repo(Path(directory))
            snapshot = ResourceSnapshot(16 * GIB, 80.0, 1.0, 10, 0, 0)
            receipt = assert_safe_to_start(
                repo,
                ResourceLimits(mlx_memory_limit_bytes=4 * GIB),
                snapshot=snapshot,
            )
            self.assertTrue(receipt["safe_to_start"])
            self.assertFalse(swap_headroom_is_below(snapshot, 256 * 1024**2))

    def test_allocated_swap_pool_without_headroom_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.clean_repo(Path(directory))
            snapshot = ResourceSnapshot(
                16 * GIB,
                80.0,
                1.0,
                10,
                512 * 1024**2,
                512 * 1024**2,
            )
            with self.assertRaisesRegex(RuntimeError, "swap headroom"):
                assert_safe_to_start(
                    repo,
                    ResourceLimits(mlx_memory_limit_bytes=4 * GIB),
                    snapshot=snapshot,
                )

    def test_invalid_thresholds_fail_closed(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.clean_repo(Path(directory))
            with self.assertRaisesRegex(RuntimeError, "free-memory percentage"):
                assert_safe_to_start(
                    repo,
                    ResourceLimits(min_free_memory_percent=0.0),
                    snapshot=self.snapshot(),
                )
            with self.assertRaisesRegex(RuntimeError, "maximum load"):
                assert_safe_to_start(
                    repo,
                    ResourceLimits(max_load_per_cpu=0.0),
                    snapshot=self.snapshot(),
                )

if __name__ == "__main__":
    unittest.main()
