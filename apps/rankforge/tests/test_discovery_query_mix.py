"""Discovery must not spend most of its questions on the current year.

# What this pins

On 2026-08-09 two slots failed at "0/5 eligible clips" and the owner rejected
that as impossible for creators of this size. He was right, and the gates were
not the problem: across the two failed runs, of 188 candidates rejected purely
on the popularity gates, 175 had under 10,000 followers and 122 had under 1,000
views. Only 13 were anywhere near the follower bar. That is chaff from tiny
channels chasing a current-year keyword — the gates correctly refused it.

The QUERIES were wrong. Ten of the sixteen built were pinned to a hardcoded
`now.year`, while the evergreen shapes that actually surface the real archives
("<name> funniest moments", "<name> compilation", "try not to laugh <name>")
were a minority. `MAX_DISCOVERY_QUERIES` is 26 and only 16 were used.

So this widens what gets looked at without touching what survives.
"""

from __future__ import annotations

import importlib
import sys
from datetime import datetime, timezone
from pathlib import Path

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

sourcing = importlib.import_module("rf.sourcing")

NOW = datetime(2026, 8, 9, 16, 0, tzinfo=timezone.utc)
TOPIC = "Funniest CoryxKenshin Moments"
EXTRA = "funny viral recent creator clip"


def _queries():
    return sourcing._discovery_queries(TOPIC, EXTRA, now=NOW)


def test_the_available_query_budget_is_actually_used() -> None:
    """16 of 26 slots were going unused while the pool starved."""
    assert len(_queries()) >= 24
    assert len(_queries()) <= sourcing.MAX_DISCOVERY_QUERIES


def test_current_year_queries_are_a_minority() -> None:
    """They were 10 of 16 (62%) and they are what returned the junk."""
    queries = _queries()
    current = [q for q, _ in queries if "2026" in q]
    assert len(current) / len(queries) < 0.45, (
        f"{len(current)}/{len(queries)} still anchored to the current year"
    )


def test_evergreen_shapes_are_present() -> None:
    """These are the queries that surface the real archives."""
    joined = " | ".join(q for q, _ in _queries())
    for shape in (
        "coryxkenshin funniest moments",
        "funniest coryxkenshin compilation",
        "try not to laugh coryxkenshin",
        "coryxkenshin best moments",
        "coryxkenshin funniest clips",
    ):
        assert shape in joined, f"missing evergreen query: {shape}"


def test_prior_years_are_reached_not_just_this_one() -> None:
    """A 2019 moment is canon, not stale — MAX_SOURCE_AGE_DAYS is 3650."""
    joined = " | ".join(q for q, _ in _queries())
    assert "2025" in joined
    assert "2024" in joined


def test_queries_are_deduplicated_and_non_empty() -> None:
    queries = _queries()
    keys = [q.casefold() for q, _ in queries]
    assert len(keys) == len(set(keys)), "duplicate queries wastes the budget"
    assert all(q.strip() for q, _ in queries)


def test_a_newest_first_query_survives_the_widening() -> None:
    """Recency still needs one dedicated angle."""
    assert any(newest for _, newest in _queries())
