"""YouTube gets a title, and it has to name the creator the video is about.

The claim/slot topic drift has now been found in three places. `claim_due_slot`
copies `plan["topic"]` onto the claim, and `build_daily_plan` sets that to
`slots[0].topic` — so `claim.topic` names the day's FIRST creator for every slot
of the day. Two validators that re-read staged metadata were fixed for this.
This is the third reader, and the only one whose answer leaves the machine:
`_publish_claimed_artifact` sent `title=claim.topic` to Buffer.

Production stages against `_slot_topic`, so the video genuinely is about the
slot's creator. Only the title was wrong — which is the worst shape for this
bug, because nothing in the pipeline disagrees with itself and the mismatch is
visible only on the channel, under someone else's name.

On the live 2026-08-06 plan that meant slot #2 (Marlon) and slot #3 (MrBeast)
would both have gone out titled "Funniest Markiplier Moments".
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


def _configured(state_dir: Path, manifest_dir: Path):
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


def _run_the_whole_day(tmp_path: Path):
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    _configured(state_dir, manifest_dir)
    plan = _plan(state_dir)
    producer = FakePrivateProducer(tmp_path / "private-stages")
    publisher = FakePublisher()

    for slot in plan.slots:
        run_due(
            state_dir,
            now=slot.scheduled_for + timedelta(minutes=1),
            private_producer=producer,
            publisher_factory=lambda _config: publisher,
            media_hoster=_hoster,
        )
    return plan, publisher


def test_each_slot_is_titled_with_its_own_creator(
    tmp_path: Path,
    owner_risk,  # noqa: F811
) -> None:
    owner_risk(True)
    plan, publisher = _run_the_whole_day(tmp_path)

    # One post per channel per slot; the title must track the slot, not the plan.
    titles_by_slot: dict[str, set[str]] = {}
    for request, slot in zip(
        publisher.post_requests,
        [s for s in plan.slots for _ in CHANNELS],
        strict=True,
    ):
        titles_by_slot.setdefault(slot.topic, set()).add(request.title)

    wrong = {
        topic: titles
        for topic, titles in titles_by_slot.items()
        if titles != {topic}
    }
    assert not wrong, (
        "these slots went to Buffer under another creator's name: " + str(wrong)
    )


def test_the_plan_topic_is_not_silently_used_for_every_slot(
    tmp_path: Path,
    owner_risk,  # noqa: F811
) -> None:
    """The regression's exact signature: every title identical to slot #1's."""
    owner_risk(True)
    plan, publisher = _run_the_whole_day(tmp_path)

    titles = {request.title for request in publisher.post_requests}
    assert len(titles) > 1, (
        f"every slot of the day was titled {titles!r} — that is plan['topic'], "
        "which is slot #1's creator"
    )
    assert titles == {slot.topic for slot in plan.slots}
