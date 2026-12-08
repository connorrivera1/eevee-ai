"""`autonomy status` has to show her the videos that are already made.

Since 2026-08-08 Buffer delivers nothing and the upload is hers by hand.
`goals.md` says a slot stamped `missed_publication_window` is still hers to
publish late — but `autonomy status`, the one command she must run before
answering any publishing question, reported those slots as nothing but
"failed". On 2026-08-09 that hid 58 finished renders while the owner sat in
what he called low view jail.
"""

from __future__ import annotations

import json
from datetime import datetime, timedelta, timezone
from pathlib import Path

import pytest

from rf.autonomy_worker import _awaiting_manual_upload


class _Slot:
    def __init__(self, slot_id: str, status: str, topic: str) -> None:
        self.slot_id = slot_id
        self.status = status
        self.topic = topic
        self.scheduled_for = datetime(2026, 8, 9, 5, 2, tzinfo=timezone.utc)


class _Plan:
    def __init__(self, slots: list[_Slot]) -> None:
        self.slots = slots


def _render(outbox: Path, slug: str) -> Path:
    directory = outbox / f"{slug}-auto-20260809-010203-1"
    directory.mkdir(parents=True)
    video = directory / f"{slug}.mp4"
    video.write_bytes(b"\x00")
    # The web cut is never the upload; it must not be picked.
    (directory / f"{slug}_web.mp4").write_bytes(b"\x00")
    return video


def _state(root: Path, slot_id: str, reason: str) -> None:
    root.mkdir(parents=True, exist_ok=True)
    (root / "autonomy.json").write_text(json.dumps({
        "plans": {"2026-08-09": {"slots": [
            {"slot_id": slot_id, "resolution": {"reason": reason}},
        ]}},
    }))


@pytest.fixture
def outbox(tmp_path, monkeypatch):
    directory = tmp_path / "outbox"
    directory.mkdir()
    monkeypatch.setattr("rf.autonomy_worker.OUTBOX_DIR", directory)
    return directory


def test_a_delivery_failure_with_a_finished_video_is_offered(tmp_path, outbox):
    _render(outbox, "funniest-agent00-moments")
    root = tmp_path / "state"
    _state(root, "2026-08-09#2", "missed_publication_window: the slot's Buffer dueAt passed")
    plan = _Plan([_Slot("2026-08-09#2", "failed", "Funniest Agent00 Moments")])

    waiting = _awaiting_manual_upload(root, plan)
    assert len(waiting) == 1
    assert waiting[0]["topic"] == "Funniest Agent00 Moments"
    assert waiting[0]["video_file"].endswith("funniest-agent00-moments.mp4")
    assert not waiting[0]["video_file"].endswith("_web.mp4"), "the web cut is not the upload"
    assert "missed_publication_window" in waiting[0]["failed_because"]


def test_a_draft_that_never_cleared_rights_is_never_offered(tmp_path, outbox):
    """The one that matters.

    A rendered file looks finished whether or not it passed rights review.
    Offering this for upload walks her straight past the gate with something
    that is rendered but not cleared.
    """
    _render(outbox, "funniest-adin-ross-moments")
    root = tmp_path / "state"
    _state(root, "2026-08-09#1",
           "automatic_private_draft_failed: automatic sourcing produced 0/5 eligible fresh clips")
    plan = _Plan([_Slot("2026-08-09#1", "failed", "Funniest Adin Ross Moments")])

    assert _awaiting_manual_upload(root, plan) == []


def test_a_failed_slot_with_no_render_is_not_offered(tmp_path, outbox):
    root = tmp_path / "state"
    _state(root, "2026-08-09#3", "missed_publication_window: nothing was ever made")
    plan = _Plan([_Slot("2026-08-09#3", "failed", "Funniest Nobody Moments")])

    assert _awaiting_manual_upload(root, plan) == []


def test_a_posted_slot_is_not_offered_again(tmp_path, outbox):
    """Listing a published video as awaiting upload is how it goes out twice."""
    _render(outbox, "funniest-ksi-moments")
    root = tmp_path / "state"
    _state(root, "2026-08-09#4", "")
    plan = _Plan([_Slot("2026-08-09#4", "posted", "Funniest KSI Moments")])

    assert _awaiting_manual_upload(root, plan) == []


def test_a_missing_outbox_is_not_an_error(tmp_path, monkeypatch):
    monkeypatch.setattr("rf.autonomy_worker.OUTBOX_DIR", tmp_path / "gone")
    root = tmp_path / "state"
    _state(root, "2026-08-09#2", "missed_publication_window")
    plan = _Plan([_Slot("2026-08-09#2", "failed", "Funniest Agent00 Moments")])

    assert _awaiting_manual_upload(root, plan) == []


def test_a_rate_limited_slot_is_surfaced_even_though_it_never_failed(
    tmp_path, outbox
) -> None:
    """The door the list did not watch.

    On 2026-08-11 Buffer returned an eight-hour `Retry-After`, so the 01:54,
    04:54 and 07:54 slots were refused in *preflight* — before any attempt was
    recorded. They stayed `planned` with `attempts: 0`, so the "failed" test
    skipped them, and three finished renders were invisible to the one command
    she is required to run. Silent loss through a new door is still silent loss.
    """

    root = tmp_path / "state"
    _render(outbox, "funniest-mrbeast-moments")
    _state(root, "2026-08-09#1", "")

    plan = _Plan([_Slot("2026-08-09#1", "planned", "Funniest MrBeast Moments")])
    waiting = _awaiting_manual_upload(
        root,
        plan,
        blocked_now=True,
        now=datetime(2026, 8, 9, 9, 0, tzinfo=timezone.utc),
    )

    assert len(waiting) == 1
    assert waiting[0]["slot_id"] == "2026-08-09#1"
    assert waiting[0]["failed_because"].startswith("buffer_cooling_down")
    assert waiting[0]["video_file"].endswith("funniest-mrbeast-moments.mp4")


def test_a_slot_that_is_not_due_yet_is_not_offered_for_manual_upload(
    tmp_path, outbox
) -> None:
    # A cooldown does not make tonight's 22:54 slot publishable at 09:00.
    root = tmp_path / "state"
    _render(outbox, "funniest-mrbeast-moments")
    _state(root, "2026-08-09#1", "")

    plan = _Plan([_Slot("2026-08-09#1", "planned", "Funniest MrBeast Moments")])
    waiting = _awaiting_manual_upload(
        root,
        plan,
        blocked_now=True,
        now=datetime(2026, 8, 9, 4, 0, tzinfo=timezone.utc),
    )

    assert waiting == []


def test_a_planned_slot_is_not_offered_when_buffer_is_healthy(
    tmp_path, outbox
) -> None:
    # Without a penalty in force the automatic path still owns the slot, and
    # offering it for manual upload would double-post it.
    root = tmp_path / "state"
    _render(outbox, "funniest-mrbeast-moments")
    _state(root, "2026-08-09#1", "")

    plan = _Plan([_Slot("2026-08-09#1", "planned", "Funniest MrBeast Moments")])
    waiting = _awaiting_manual_upload(
        root,
        plan,
        blocked_now=False,
        now=datetime(2026, 8, 9, 9, 0, tzinfo=timezone.utc),
    )

    assert waiting == []


def test_a_video_already_in_the_uploads_log_is_not_offered_again(
    tmp_path, outbox, monkeypatch
) -> None:
    """This list asks a human to upload something; it must not ask twice.

    On 2026-08-11 the Sidemen episode was published directly through the
    YouTube Data API and then kept appearing here as "needs manual upload" —
    a duplicate post waiting for someone helpful to act on it. The dedupe
    guards already read `uploads.log`; anything that ASKS for an upload has to
    read it too.
    """

    root = tmp_path / "state"
    video = _render(outbox, "funniest-sidemen-moments")
    _state(root, "2026-08-09#1", "missed_publication_window: buffer never delivered")

    uploads = tmp_path / "uploads.log"
    uploads.write_text(
        f"2026-08-09T06:00:00+00:00\t{video.parent.name}\tFunniest Sidemen Moments\n"
    )
    monkeypatch.setattr(
        "rf.autonomy_worker._uploads_log_path", lambda: uploads
    )

    plan = _Plan([_Slot("2026-08-09#1", "failed", "Funniest Sidemen Moments")])
    waiting = _awaiting_manual_upload(root, plan)

    assert waiting == []


def test_renders_still_surface_once_buffer_is_deprecated(tmp_path, outbox) -> None:
    """Buffer being GONE must surface renders, not silence them.

    Since 2026-08-11 `buffer_channel_ids` is empty on purpose: YouTube goes via
    the YouTube Data API and TikTok via its connector, neither of which this
    worker can drive. It sources and stages; publishing belongs to Eevee and
    the cadence agent.

    The first version keyed this list solely off an active rate-limit cooldown,
    so the moment that expired every finished render would have gone invisible
    to the only command anyone runs — the same silent loss as this morning,
    through a different door.
    """

    root = tmp_path / "state"
    _render(outbox, "funniest-sketch-moments")
    _state(root, "2026-08-09#1", "")

    plan = _Plan([_Slot("2026-08-09#1", "planned", "Funniest Sketch Moments")])
    waiting = _awaiting_manual_upload(
        root,
        plan,
        blocked_now=True,  # what status passes when buffer_channel_ids is empty
        now=datetime(2026, 8, 9, 9, 0, tzinfo=timezone.utc),
    )

    assert len(waiting) == 1
    assert waiting[0]["topic"] == "Funniest Sketch Moments"


def test_a_video_on_one_platform_is_still_owed_the_other(
    tmp_path, outbox, monkeypatch
) -> None:
    """YouTube-published is not published.

    On 2026-08-11 Stackswopo went to YouTube, the YouTube-only `uploads.log`
    line was written, and the slug then looked completely done — because the
    check asked "has this reached ANY channel". The missing TikTok post was
    invisible to every guard in the system and the OWNER was the one who
    caught it. That is the failure this pins.
    """

    root = tmp_path / "state"
    video = _render(outbox, "funniest-stackswopo-moments")
    _state(root, "2026-08-09#1", "missed_publication_window: only YouTube got it")

    uploads = tmp_path / "uploads.log"
    uploads.write_text(
        f"2026-08-09T06:00:00+00:00\t{video.parent.name}\tFunniest Stackswopo Moments"
        f"\t6a70e3c799afb44349f56e9d\n"  # YouTube only
    )
    monkeypatch.setattr("rf.autonomy_worker._uploads_log_path", lambda: uploads)

    plan = _Plan([_Slot("2026-08-09#1", "failed", "Funniest Stackswopo Moments")])
    waiting = _awaiting_manual_upload(root, plan)

    assert len(waiting) == 1
    assert waiting[0]["missing_platforms"] == ["tiktok"]


def test_a_video_on_both_platforms_is_finally_done(
    tmp_path, outbox, monkeypatch
) -> None:
    root = tmp_path / "state"
    video = _render(outbox, "funniest-stackswopo-moments")
    _state(root, "2026-08-09#1", "missed_publication_window: x")

    uploads = tmp_path / "uploads.log"
    uploads.write_text(
        f"2026-08-09T06:00:00+00:00\t{video.parent.name}\tS\t6a70e3c799afb44349f56e9d\n"
        f"2026-08-09T07:00:00+00:00\t{video.parent.name}\tS\ttiktok\n"
    )
    monkeypatch.setattr("rf.autonomy_worker._uploads_log_path", lambda: uploads)

    plan = _Plan([_Slot("2026-08-09#1", "failed", "Funniest Stackswopo Moments")])
    assert _awaiting_manual_upload(root, plan) == []


def test_a_posted_slot_that_only_reached_youtube_is_still_offered(
    tmp_path, outbox, monkeypatch
) -> None:
    """`posted` is not `delivered`.

    On 2026-08-12 the CoryxKenshin slot was published straight to the YouTube
    Data API — the only route that still works — and the slot went `posted`.
    `posted` slots were skipped before this list even looked at platforms, so
    the owed TikTok half was invisible to the one command the publisher runs.
    The channels would have drifted apart another video with nothing anywhere
    reporting a problem, which is the exact shape of the silence this file
    exists to break.
    """

    root = tmp_path / "state"
    video = _render(outbox, "funniest-coryxkenshin-moments")
    _state(root, "2026-08-09#1", "")

    uploads = tmp_path / "uploads.log"
    uploads.write_text(
        f"2026-08-09T06:00:00+00:00\t{video.parent.name}\tFunniest CoryxKenshin"
        f" Moments\tyoutube\n"
    )
    monkeypatch.setattr("rf.autonomy_worker._uploads_log_path", lambda: uploads)

    plan = _Plan([_Slot("2026-08-09#1", "posted", "Funniest CoryxKenshin Moments")])
    waiting = _awaiting_manual_upload(root, plan)

    assert len(waiting) == 1
    assert waiting[0]["missing_platforms"] == ["tiktok"]
    assert "half_delivered" in waiting[0]["failed_because"]


def test_the_newest_render_wins_even_when_the_older_one_sorts_higher(
    tmp_path, outbox, monkeypatch
) -> None:
    """Pick the freshest cut by mtime, never by directory name.

    Two naming shapes coexist in the outbox: the worker's
    `<slug>-auto-<stamp>-<n>` and the CLI's `<slug>-<stamp>`. A reverse sort by
    NAME puts every `-auto-` render above every plain one no matter the date,
    because "a" outranks a digit. On 2026-08-12 that would have offered the
    already-published 08-10 CoryxKenshin cut as the thing to upload for a
    render made minutes earlier — a duplicate post wearing the costume of
    finishing the sync.
    """

    import os

    root = tmp_path / "state"
    _state(root, "2026-08-09#1", "missed_publication_window: x")

    stale = outbox / "funniest-coryxkenshin-moments-auto-20260810-221136-5"
    stale.mkdir(parents=True)
    (stale / "funniest-coryxkenshin-moments.mp4").write_bytes(b"\x00")

    fresh = outbox / "funniest-coryxkenshin-moments-20260812-125422"
    fresh.mkdir(parents=True)
    (fresh / "funniest-coryxkenshin-moments.mp4").write_bytes(b"\x00")

    # Name order and time order deliberately disagree.
    assert sorted([stale.name, fresh.name], reverse=True)[0] == stale.name
    os.utime(stale / "funniest-coryxkenshin-moments.mp4", (1_000_000, 1_000_000))
    os.utime(fresh / "funniest-coryxkenshin-moments.mp4", (2_000_000, 2_000_000))

    uploads = tmp_path / "uploads.log"
    uploads.write_text("")
    monkeypatch.setattr("rf.autonomy_worker._uploads_log_path", lambda: uploads)

    plan = _Plan([_Slot("2026-08-09#1", "failed", "Funniest CoryxKenshin Moments")])
    waiting = _awaiting_manual_upload(root, plan)

    assert len(waiting) == 1
    assert waiting[0]["stage_dir"].endswith(fresh.name)
