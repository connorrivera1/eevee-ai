import sys
import unittest
from pathlib import Path


PRESENCE_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(PRESENCE_ROOT / "training"))
sys.path.insert(0, str(PRESENCE_ROOT / "runtime"))

from heavy_compute_guard import GIB, ResourceSnapshot
from model_runtime import assert_model_load_safe


class ModelRuntimeResourceGuardTests(unittest.TestCase):
    def test_unallocated_swap_pool_allows_model_load(self):
        snapshot = ResourceSnapshot(16 * GIB, 80.0, 1.0, 10, 0, 0)
        self.assertIs(assert_model_load_safe(snapshot=snapshot), snapshot)

    def test_allocated_swap_pool_without_headroom_blocks_model_load(self):
        snapshot = ResourceSnapshot(
            16 * GIB,
            80.0,
            1.0,
            10,
            512 * 1024**2,
            512 * 1024**2,
        )
        with self.assertRaisesRegex(RuntimeError, "swap headroom"):
            assert_model_load_safe(snapshot=snapshot)


if __name__ == "__main__":
    unittest.main()
