"""A slot the day ended on is lost, and it used to be lost in silence.

`claim_due_slot` scopes to today and nothing under `rf/` reads an earlier
date's plan, so a slot still `planned` at midnight becomes permanently
unreachable — no failure, no escalation, no log line. `autonomy status` only
showed today, so nobody counted them: eight were stranded across 2026-08-03 and
08-05 before an agent went looking.

His rule is "DON'T SKIP THE FREAKING TIME SLOT TO POST A VIDEO". Losing one
without saying so is the worst form of skipping it.
"""

from __future__ import annotations

import json
from datetime import date
from pathlib import Path

from rf.autonomy_worker import _slots_lost_at_day_end


class _Plan:
    def __init__(self, day: str) -> None:
        self.local_date = date.fromisoformat(day)


def _state(root: Path, plans: dict) -> None:
    root.mkdir(parents=True, exist_ok=True)
    (root / "autonomy.json").write_text(json.dumps({"plans": plans}))


def test_a_slot_stranded_on_a_previous_day_is_reported(tmp_path):
    _state(tmp_path, {
        "2026-08-05": {"slots": [
            {"slot_id": "2026-08-05#1", "status": "planned",
             "topic": "Funniest Druski Moments",
             "scheduled_for": "2026-08-05T07:38:00-04:00"},
        ]},
    })
    lost = _slots_lost_at_day_end(tmp_path, _Plan("2026-08-10"))
    assert len(lost) == 1
    assert lost[0]["topic"] == "Funniest Druski Moments"
    assert lost[0]["day"] == "2026-08-05"


def test_todays_planned_slots_are_not_lost_they_are_pending(tmp_path):
    """The distinction that makes this useful rather than alarming."""
    _state(tmp_path, {
        "2026-08-10": {"slots": [
            {"slot_id": "2026-08-10#4", "status": "planned",
             "topic": "Funniest Kai Cenat Moments",
             "scheduled_for": "2026-08-10T10:20:00-04:00"},
        ]},
    })
    assert _slots_lost_at_day_end(tmp_path, _Plan("2026-08-10")) == []


def test_a_slot_that_posted_or_failed_is_not_lost(tmp_path):
    _state(tmp_path, {
        "2026-08-05": {"slots": [
            {"slot_id": "2026-08-05#1", "status": "posted", "topic": "A",
             "scheduled_for": "2026-08-05T07:38:00-04:00"},
            {"slot_id": "2026-08-05#2", "status": "failed", "topic": "B",
             "scheduled_for": "2026-08-05T10:38:00-04:00"},
        ]},
    })
    assert _slots_lost_at_day_end(tmp_path, _Plan("2026-08-10")) == []


def test_unreadable_state_reports_nothing_rather_than_raising(tmp_path):
    """A status call must never fail over its own bookkeeping."""
    assert _slots_lost_at_day_end(tmp_path, _Plan("2026-08-10")) == []
