"""Yesterday's straggler finishes late instead of vanishing at midnight.

A slot used to become unreachable at EXACTLY its date boundary: `claim_due_slot`
scoped to today and nothing under `rf/` reads an earlier date. Eight were found
stranded across 2026-08-03 and 08-05, and the 22:20 Marlon slot on 08-10 was
projected to go the same way — its gate landed at 01:59, two hours the wrong
side of midnight.

A grace window is NOT a carry-forward. Yesterday's straggler finishes and today
proceeds normally; a bad day never becomes permanent debt, and there is never a
backlog to burst through — which is what earned the strike and what makes the
treadmill worse than the loss it fixes.

Built against his REAL state file, copied and never touched. The validator
enforces a dozen invariants — slot counts, claim ordering, matching dates — and
a hand-rolled fixture spends its life failing those instead of testing the
thing it was written for. This one starts from a record that already passes.
"""

from __future__ import annotations

import json
from datetime import datetime, timedelta
from pathlib import Path

import pytest

from rf.autonomy import GRACE_HOURS_AFTER_DAY_END, AutonomyStateStore, SchedulePolicy

LIVE = (
    Path.home()
    / "Library/Application Support/com.eevee.desktop/rankforge-autonomy/autonomy.json"
)


@pytest.fixture
def yesterday(tmp_path):
    """One real day with at least one slot still planned, as its own file."""
    if not LIVE.exists():
        pytest.skip("no live state to build a realistic fixture from")
    state = json.loads(LIVE.read_text())
    for day in sorted(state["plans"], reverse=True):
        plan = state["plans"][day]
        planned = [s for s in plan["slots"] if s["status"] == "planned"]
        # `claim_due_slot` must replay an existing active claim instead of
        # issuing a second one.  That is a different contract from the
        # yesterday-grace behavior under test, and live state can legitimately
        # contain a worker's in-flight slot while this suite is running.
        active_claim = any(s["status"] == "claimed" for s in plan["slots"])
        if planned and not active_claim:
            path = tmp_path / "autonomy.json"
            path.write_text(json.dumps({"schema_version": 1, "plans": {day: plan}}))
            store = AutonomyStateStore(path, policy=SchedulePolicy())
            earliest = min(
                datetime.fromisoformat(s["scheduled_for"]) for s in planned
            )
            return store, earliest
    pytest.skip("no planned slot in live state")


def test_it_is_still_claimable_after_its_day_ends(yesterday):
    """The whole point: 01:59 is on the wrong side of midnight and fine."""
    store, earliest = yesterday
    next_day_early = earliest.replace(hour=1, minute=59) + timedelta(days=1)

    claim = store.claim_due_slot(claimant="worker", now=next_day_early)
    assert claim is not None, "a slot the day ended on must still be reachable"


def test_past_the_window_it_is_genuinely_gone(yesterday):
    """Bounded, or it becomes the treadmill it exists to avoid."""
    store, earliest = yesterday
    too_late = earliest.replace(
        hour=GRACE_HOURS_AFTER_DAY_END + 1, minute=0
    ) + timedelta(days=1)

    assert store.claim_due_slot(claimant="worker", now=too_late) is None


def test_the_window_never_exceeds_a_cadence_gap():
    """A straggler must not be able to outlive the spacing that protects it.

    I first asserted STRICTLY shorter, on the reasoning that a straggler could
    otherwise take airtime from today's first slot. That reasoning was wrong,
    and the failing assertion is what exposed it: spacing is what prevents two
    posts landing close together, not the length of this window. A slot claimed
    inside the window still has to clear the same three-hour gate as anything
    else, so it CANNOT burst regardless.

    What the window must not do is outlive the gap — past that a straggler
    stops being late and starts being a backlog.
    """
    assert GRACE_HOURS_AFTER_DAY_END * 60 <= SchedulePolicy().minimum_spacing_minutes
