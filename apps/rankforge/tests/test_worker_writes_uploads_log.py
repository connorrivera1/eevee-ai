"""The worker publishes, and the duplicate guards have to be able to see it.

`uploads.log` is the only durable record a second publish attempt consults.
`require_not_already_published` reads the slug out of column two,
`require_publish_spacing` reads the stamp out of column one, and `publish-audit`
matches Buffer's delivery-failure notices back to the line claiming the video
went out. All three were written for `deliver`, and `rf/autonomy_worker.py`
never wrote the file at all — so every video the *worker* published was, to all
three, a video that had never been published.

That is the gap the 2026-08-03 double IShowSpeed post went through: `daily.sh`
fell through to `deliver` on the render the worker had just posted, and the
dedupe guard looked for the slug and found nothing. `daily.sh` now stops on
`"posted"`, but that is a grep over one tick's stdout — it protects that tick.
A retry, a hand-run `deliver`, or a later tick reaching the same render still
asks `uploads.log`, so the line has to be there before anything else looks.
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
from rf.deliver import (
    AlreadyPublishedError,
    require_not_already_published,
    slugs_already_published,
)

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


@pytest.fixture
def posted_slot(tmp_path: Path, owner_risk):  # noqa: F811
    """One slot taken all the way to `posted` through the real worker path."""
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    _configured(state_dir, manifest_dir)
    plan = _plan(state_dir)
    producer = FakePrivateProducer(tmp_path / "private-stages")
    publisher = FakePublisher()

    result = run_due(
        state_dir,
        now=plan.slots[0].scheduled_for + timedelta(minutes=1),
        private_producer=producer,
        publisher_factory=lambda _config: publisher,
        media_hoster=_hoster,
    )
    assert result["result"] == "posted", result
    # The log that guards the outbox the render sits in: `private-stages` plays
    # the role `outbox/` plays in production, so the log is its sibling, exactly
    # as `uploads.log` sits beside `outbox/` in the repo. Resolved because
    # `_validate_staged_artifact` resolves the stage dir, and on macOS
    # `/var/folders` is a symlink to `/private/var/folders`.
    stages = (tmp_path / "private-stages").resolve()
    return result, stages.parent / "uploads.log", stages


def test_a_posted_slot_writes_a_line_to_uploads_log(posted_slot) -> None:
    result, record, _stages = posted_slot

    assert record.is_file(), (
        "the worker posted to Buffer and left no line in uploads.log; every "
        "duplicate guard reads this file and would believe it never went out"
    )
    assert result.get("uploads_log_error") is None, result
    lines = [line for line in record.read_text().splitlines() if line.strip()]
    assert len(lines) == 1, lines
    # Four columns since 2026-08-11: the fourth names the channels this publish
    # actually reached. It was three while a single Buffer post fanned out to
    # every destination, so an absent channel column honestly meant "all of
    # them". That stopped being true when YouTube moved to its own API and
    # Buffer was left carrying TikTok alone — a channel-less line written by a
    # TikTok-only publish now asserts a YouTube post that never happened, and
    # `_published_platforms` would read the episode as complete.
    stamp, slug, title, channels = lines[0].split("\t")
    assert stamp and slug and title
    assert channels, "a publish must name the channels it reached"


def test_the_dedupe_guard_now_refuses_the_slug_the_worker_posted(
    posted_slot,
) -> None:
    """The point of the line: `deliver` must refuse this exact project.

    This is the assertion that would have stopped the 2026-08-03 duplicate.
    `daily.sh` passes the outbox directory name as `--project`, and
    `_validate_staged_artifact` pins `slug == stage_dir.name`, so the string the
    guard is handed is the string the worker logged.
    """
    _result, record, _stages = posted_slot
    (slug,) = slugs_already_published(record)

    with pytest.raises(AlreadyPublishedError):
        require_not_already_published(record, slug)


def test_the_logged_slug_is_the_directory_deliver_would_be_given(
    posted_slot,
) -> None:
    """A line whose slug does not match the directory name protects nothing."""
    _result, record, stages = posted_slot
    (slug,) = slugs_already_published(record)
    stage_dir = stages / slug

    assert stage_dir.is_dir(), (
        f"uploads.log records {slug!r}, which is not a directory beside it; "
        "deliver would be given the directory name and would not match"
    )
