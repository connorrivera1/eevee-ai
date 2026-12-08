"""The punchline must be inside the cut, not clamped to its last frame.

# What these pin

The judge names the punch as an absolute timestamp and may propose a segment
longer than the fixed `MAX_SEGMENT_SECONDS` window the downloader takes from the
cut start. The old reconciliation was

    judged_punch = min(punch - start, MAX_SEGMENT_SECONDS - 1.0)

which moved the ZOOM to the final frame and left the joke outside the
downloaded range entirely. Measured on the real corpus (70 clips rendered
2026-08-06..09), 45 of them — 64% — carried `punch_offset == 14.0` exactly,
the saturated clamp, against a smooth 2-12s spread for the rest.

`anchor_cut_on_punch` slides the window instead. These tests fail against the
old clamp.
"""

from __future__ import annotations

import importlib
import sys
from pathlib import Path

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

sourcing = importlib.import_module("rf.sourcing")

WINDOW = sourcing.MAX_SEGMENT_SECONDS


def test_punch_already_inside_the_window_is_left_alone() -> None:
    """The common good case must not move — this is 25 of the 70 real clips."""
    start, offset = sourcing.anchor_cut_on_punch(100.0, 107.0, duration=600.0)
    assert start == 100.0
    assert offset == 7.0


def test_far_punch_slides_the_window_instead_of_clamping() -> None:
    """A punch 46s past the start used to become offset 14.0 with the joke
    never downloaded. Now the cut moves onto it."""
    start, offset = sourcing.anchor_cut_on_punch(100.0, 146.0, duration=600.0)

    # The punch is genuinely inside the downloaded window now.
    assert start <= 146.0 <= start + WINDOW
    # And it is not pinned to the final frame.
    assert offset < WINDOW - 1.0
    # Landing about 70% through leaves setup before and a beat after.
    assert offset == WINDOW * sourcing.PUNCH_POSITION


def test_the_old_clamp_value_is_no_longer_produced_for_far_punches() -> None:
    """The 64% spike at exactly 14.0 must not reappear."""
    offsets = [
        sourcing.anchor_cut_on_punch(0.0, punch, duration=3600.0)[1]
        for punch in (20.0, 46.0, 120.0, 900.0, 3000.0)
    ]
    assert all(abs(value - (WINDOW - 1.0)) > 0.01 for value in offsets), offsets


def test_cut_never_runs_off_the_end_of_the_source() -> None:
    start, offset = sourcing.anchor_cut_on_punch(280.0, 299.0, duration=300.0)
    assert start >= 0.0
    assert start + WINDOW <= 300.0
    assert 0.0 <= offset <= WINDOW - 1.0


def test_short_source_cannot_produce_a_negative_start() -> None:
    start, offset = sourcing.anchor_cut_on_punch(0.0, 2.0, duration=10.0)
    assert start >= 0.0
    assert offset >= 0.0


def test_punch_at_or_before_start_is_aimed_inside_the_cut() -> None:
    """A malformed judge reply must not put the zoom on frame zero."""
    start, offset = sourcing.anchor_cut_on_punch(50.0, 50.0, duration=600.0)
    assert start == 50.0
    assert 0.0 < offset <= WINDOW - 1.0


def test_unknown_duration_still_anchors() -> None:
    """`duration` is absent on some probes; that must not disable anchoring."""
    start, offset = sourcing.anchor_cut_on_punch(10.0, 200.0, duration=None)
    assert start <= 200.0 <= start + WINDOW
    assert offset < WINDOW - 1.0


# --- The joke also has to have somewhere to land -----------------------------
#
# Added 2026-08-09 evening, from the two episodes rendered after the slide
# landed. The 14.0 spike collapsed (5 of 5 clips on the 08:02 Caseoh episode
# rendered before the fix; 1 of 5 and 1 of 4 after it) but did not go to zero,
# and the survivors are NOT the old clamp: Druski clip 04 recorded
# `punch_offset == 14.0` with `section=(123, 138)` against a 189s source, so
# `cut_start` is the judge's own start passed through, not `duration - window`.
# The judge simply proposes `start == punch - 14.0`, and the first version of
# `anchor_cut_on_punch` accepted anything that merely survived the download.


def test_punch_in_the_final_second_is_not_accepted() -> None:
    """The exact shape seen live: judge start 14s before its own punch.

    Before this pin the function returned `(123.0, 14.0)` — the joke plays and
    the clip ends on top of it.
    """
    start, offset = sourcing.anchor_cut_on_punch(123.0, 137.0, duration=189.0)
    assert offset <= WINDOW - sourcing.MIN_LANDING_SECONDS
    assert start + WINDOW - (offset + start) >= sourcing.MIN_LANDING_SECONDS
    # The punch is still inside the cut it was slid onto.
    assert start <= 137.0 <= start + WINDOW


def test_every_accepted_offset_leaves_room_for_the_laugh() -> None:
    """Sweep the whole domain; nothing may land in the last MIN_LANDING_SECONDS."""
    bad = [
        (punch, sourcing.anchor_cut_on_punch(100.0, punch, duration=6000.0))
        for punch in [100.0 + step * 0.5 for step in range(1, 120)]
    ]
    offenders = [
        (punch, result)
        for punch, result in bad
        if result[1] > WINDOW - sourcing.MIN_LANDING_SECONDS
    ]
    assert not offenders, offenders


def test_a_comfortable_punch_still_keeps_the_judges_setup() -> None:
    """The fix must not start overriding starts it has no reason to touch."""
    for offset_in in (2.0, 7.0, 11.0, WINDOW - sourcing.MIN_LANDING_SECONDS):
        start, offset = sourcing.anchor_cut_on_punch(
            100.0, 100.0 + offset_in, duration=600.0
        )
        assert start == 100.0, offset_in
        assert offset == offset_in


def test_punch_pinned_to_the_end_of_a_short_source_is_still_bounded() -> None:
    """When the source itself ends on the punch there is nowhere to slide to.

    The cut cannot invent footage, so the old bound still applies here — but it
    must stay inside the clip rather than past it.
    """
    start, offset = sourcing.anchor_cut_on_punch(170.0, 188.9, duration=189.0)
    assert start >= 0.0
    assert start + WINDOW <= 189.0 + 0.001
    assert 0.0 <= offset <= WINDOW - 1.0
