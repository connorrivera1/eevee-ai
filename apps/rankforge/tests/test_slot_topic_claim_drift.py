"""The claim carries the plan's topic; the render carries the slot's.

Every scheduled slot after the first one in a day fails with "private draft
topic does not match the claim", and the existing suite cannot see it: its
helper builds a one-topic roster and only ever ticks `first_due`. With one
topic every slot is that topic, and on slot #1 `plan.topic` IS the slot topic,
so the two readings agree by accident in exactly the case the tests cover.

`build_daily_plan` sets `topic = slots[0].topic` (rf/autonomy.py), so
`plan.topic` is slot #1's creator by construction. `claim_due_slot` puts that
plan-level value on the claim (rf/autonomy.py, both SlotClaim returns), while
production stages against `_slot_topic(plan, slot)` — the per-slot creator.
`_publish_owner_assumed_risk_draft` then re-checks the staged metadata against
`claim.topic`, and slots #2..#N mismatch.
"""

from __future__ import annotations

import sys
from datetime import datetime, time, timedelta
from pathlib import Path

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf.autonomy import AutonomyStateStore
from rf.autonomy_worker import default_config, load_config, run_due, save_config

from tests.test_autonomy_worker import (  # noqa: E402 - shares the suite's fakes
    CHANNELS,
    DAY,
    NEW_YORK,
    FakePrivateProducer,
    FakePublisher,
    owner_risk,  # noqa: F401 - re-exported fixture
)

ROSTER = [
    "Funniest Kai Cenat Moments",
    "Funniest IShowSpeed Moments",
    "Funniest Jidion Moments",
]


def _configured_with_a_real_roster(state_dir: Path, manifest_dir: Path):
    """The live config has nineteen topics, not one."""
    payload = default_config()
    payload["enabled"] = True
    payload["buffer_channel_ids"] = list(CHANNELS)
    payload["topics"] = list(ROSTER)
    payload["reviewed_manifest_dir"] = str(manifest_dir)
    payload["hosted_media"] = {}
    return save_config(state_dir, payload)


def _plan(state_dir: Path):
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    return store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )


def _hoster(_stage_dir: Path) -> tuple[str, str]:
    return "https://cdn.example/hosted.mp4", "https://cdn.example/thumb.jpg"


def test_the_plan_topic_is_slot_ones_topic(tmp_path: Path) -> None:
    """Not a hand-edit artefact — the constructor guarantees the divergence."""
    state_dir = tmp_path / "state"
    _configured_with_a_real_roster(state_dir, tmp_path / "manifests")
    plan = _plan(state_dir)

    assert plan.topic == plan.slots[0].topic
    later = [slot for slot in plan.slots[1:] if slot.topic != plan.topic]
    assert later, "a multi-topic roster must give later slots a different topic"


def test_the_second_slot_of_the_day_fails_on_its_own_topic(
    tmp_path: Path,
    owner_risk,  # noqa: F811
) -> None:
    """Slot #1 posts. Slot #2 dies on the claim/render topic disagreement."""
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    _configured_with_a_real_roster(state_dir, manifest_dir)
    plan = _plan(state_dir)
    producer = FakePrivateProducer(tmp_path / "private-stages")
    publisher = FakePublisher()

    def tick(slot):
        return run_due(
            state_dir,
            now=slot.scheduled_for + timedelta(minutes=1),
            private_producer=producer,
            publisher_factory=lambda _config: publisher,
            media_hoster=_hoster,
        )

    first = tick(plan.slots[0])
    assert first["result"] == "posted", first

    second = tick(plan.slots[1])
    assert second["result"] == "posted", (
        "slot #2 was rendered and then thrown away: " + str(second.get("reason"))
    )


def test_every_later_slot_is_affected_not_just_the_second(
    tmp_path: Path,
    owner_risk,  # noqa: F811
) -> None:
    """The whole rest of the day, including the 22:38 slot."""
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    _configured_with_a_real_roster(state_dir, manifest_dir)
    plan = _plan(state_dir)
    producer = FakePrivateProducer(tmp_path / "private-stages")
    publisher = FakePublisher()

    outcomes = []
    for slot in plan.slots:
        outcomes.append(
            run_due(
                state_dir,
                now=slot.scheduled_for + timedelta(minutes=1),
                private_producer=producer,
                publisher_factory=lambda _config: publisher,
                media_hoster=_hoster,
            )
        )

    posted = [o for o in outcomes if o.get("result") == "posted"]
    assert len(posted) == len(plan.slots), [
        (o.get("slot_id"), o.get("result"), o.get("reason")) for o in outcomes
    ]
