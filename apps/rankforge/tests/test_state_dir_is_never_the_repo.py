"""The repo's `data/` is not a state directory, and a twin there is a lie.

`load_config` writes a generic default when the file it is pointed at does not
exist, which is right for first-time init and catastrophic anywhere else. Run
the worker once with `--state-dir data` from this checkout and the repo gains a
`config.json` and an `autonomy.json` that look exactly like the live ones and
describe a channel nobody scheduled. That is not hypothetical: an agent read
those files instead of the state dir under Application Support and reported a
plan rewrite that had never happened. Both were deleted on 2026-08-07.

`data/` is still a real directory for other features — the analytics database
and the rights evidence live there — so the fix is a refusal at the seam, not
the removal of the path.
"""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf.config import DATA_DIR
from rf.autonomy_worker import WorkerConfigurationError, load_config


def test_the_repo_data_directory_is_refused_as_a_state_directory() -> None:
    with pytest.raises(WorkerConfigurationError, match="not a state directory"):
        load_config(DATA_DIR)

    assert not (DATA_DIR / "config.json").exists(), (
        "the refusal has to come before load_config's first-time init, or the "
        "phantom channel is written by the very call that rejects it"
    )
    assert not (DATA_DIR / "autonomy.json").exists()


def test_the_absolute_spelling_of_the_same_directory_is_refused_too() -> None:
    """`--state-dir data` was how it happened; it is not the only way in."""
    with pytest.raises(WorkerConfigurationError, match="not a state directory"):
        load_config(str(DATA_DIR.resolve()))
