from __future__ import annotations

import sys
from pathlib import Path

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf.experiments import ExperimentConfig, ExperimentConfigurationError

def test_an_arm_the_clip_window_cannot_reach_is_refused():
    """A 3-clip ranking cannot fill a 35-45s band with 14s clips.

    Sourcing downloads every clip at exactly `MAX_SEGMENT_SECONDS`, and rank #1
    is cut at `punch + POST_PEAK_MIN_SECONDS` because the finale ends on its
    payoff rather than an outro. Two 14s clips plus a ~5s finale is 33s.

    On 2026-08-10 the CoryxKenshin episode drew `top3-extended`, sourced five
    candidates, judged them, rendered three segments cleanly at 33.12s, and was
    then refused at the staging gate for being under 35s. The slot went
    unpublished and the failure looked like thin sourcing rather than an arm
    that could never have worked on any night.
    """

    with pytest.raises(ExperimentConfigurationError, match="never satisfy"):
        ExperimentConfig(
            experiment_id="top3-extended",
            ranking_count=3,
            duration_band="35_45",
            target_duration_seconds=40,
        )


def test_the_arms_that_can_actually_be_rendered_are_still_allowed():
    """The guard must not quietly delete the working half of the experiment."""

    for count, band, target in (
        (5, "60_65", 62),
        (4, "25_35", 33),
        (5, "25_35", 30),
        (3, "25_35", 30),
    ):
        config = ExperimentConfig(
            experiment_id=f"top{count}-{band}",
            ranking_count=count,
            duration_band=band,
            target_duration_seconds=target,
        )
        assert config.ranking_count == count
