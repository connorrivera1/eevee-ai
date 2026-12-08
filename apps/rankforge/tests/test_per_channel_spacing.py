"""A channel that received nothing cannot be bursting.

2026-08-10. The 07:20 Jynxzi post was accepted by Buffer, journaled
`status: posted`, and TikTok refused it as spam at 08:38. YouTube had it;
TikTok had nothing. The spacing anchor counted the slot for both, so TikTok's
next post was held three hours from a video that only existed on YouTube — and
every further refusal pushed it further behind.

He spotted it before I did: "The last scheduled post, at least from what I see
on tiktok, was 4 hours ago. Yes, that's late."
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from rf import autonomy_worker as worker

YOUTUBE = "6a70e3c799afb44349f56e9d"
TIKTOK = "6a70e77e99afb44349f5bc0f"


def _journal(root: Path, *, tiktok_status: str, tiktok_post_id: str) -> None:
    root.mkdir(parents=True, exist_ok=True)
    (root / "publication-journal.json").write_text(json.dumps({
        "schema_version": 1,
        "attempts": {
            "a1": {
                "slot_id": "2026-08-10#3",
                "status": "posted",
                "updated_at": "2026-08-10T12:38:00+00:00",
                "posted_at": "2026-08-10T12:38:00+00:00",
                "channels": {
                    YOUTUBE: {"status": "confirmed", "remote_post_id": "yt-1"},
                    TIKTOK: {"status": tiktok_status, "remote_post_id": tiktok_post_id},
                },
            }
        }
    }))


def test_a_refused_tiktok_post_does_not_gate_the_next_tiktok_post(tmp_path, monkeypatch):
    """The bug, exactly as it happened."""
    _journal(tmp_path, tiktok_status="confirmed", tiktok_post_id="tt-refused")
    # The reconciler has proven that remote post never reached the channel.
    monkeypatch.setattr(
        worker, "_undelivered_remote_post_ids", lambda root: frozenset({"tt-refused"})
    )

    assert worker._last_journal_anchor(tmp_path, YOUTUBE) is not None, (
        "YouTube did receive it and must still be spaced"
    )
    assert worker._last_journal_anchor(tmp_path, TIKTOK) is None, (
        "TikTok received nothing, so nothing should be holding its next post"
    )


def test_a_delivered_post_still_spaces_its_own_channel(tmp_path, monkeypatch):
    """The guard has to keep working, or this fix becomes the burst."""
    _journal(tmp_path, tiktok_status="confirmed", tiktok_post_id="tt-live")
    monkeypatch.setattr(worker, "_undelivered_remote_post_ids", lambda root: frozenset())

    assert worker._last_journal_anchor(tmp_path, TIKTOK) is not None


def test_a_channel_never_attempted_is_not_spaced_by_the_others(tmp_path, monkeypatch):
    _journal(tmp_path, tiktok_status="confirmed", tiktok_post_id="tt-live")
    monkeypatch.setattr(worker, "_undelivered_remote_post_ids", lambda root: frozenset())

    assert worker._last_journal_anchor(tmp_path, "a-channel-never-used") is None


def test_without_a_channel_it_behaves_exactly_as_before(tmp_path, monkeypatch):
    """Callers with no destination in hand keep the global guard."""
    _journal(tmp_path, tiktok_status="confirmed", tiktok_post_id="tt-refused")
    monkeypatch.setattr(
        worker, "_undelivered_remote_post_ids", lambda root: frozenset({"tt-refused"})
    )

    assert worker._last_journal_anchor(tmp_path) is not None


def test_a_channel_override_holds_a_stricter_floor_than_the_global_one() -> None:
    """TikTok flagged three posts as spam at the cadence YouTube accepted.

    2026-08-08 and 2026-08-10: marlon, jynxzi and kai-cenat were blocked
    outright by TikTok as "potential spam" at eight posts a day, while YouTube
    took the same eight without complaint. One shared number cannot describe
    that, so the floor is per destination and the owner set TikTok to four a
    day on 2026-08-11.
    """

    from rf.autonomy import SchedulePolicy

    policy = SchedulePolicy(
        minimum_posts=8,
        maximum_posts=8,
        minimum_spacing_minutes=180,
        maximum_spacing_minutes=180,
        channel_spacing_minutes=(("tiktok-channel", 360),),
    )

    assert policy.spacing_minutes_for("tiktok-channel") == 360
    # Anything without an override keeps the global cadence exactly.
    assert policy.spacing_minutes_for("youtube-channel") == 180


def test_an_override_may_not_loosen_the_global_floor() -> None:
    """A looser per-channel value would reintroduce the strike from config.

    The community-guidelines strike came from three posts inside seventy
    minutes. An override that could go BELOW the global floor would make that
    reachable again without touching code, which is the kind of regression
    nobody reviews.
    """

    import pytest

    from rf.autonomy import ScheduleConfigurationError, SchedulePolicy

    with pytest.raises(ScheduleConfigurationError):
        SchedulePolicy(
            minimum_posts=8,
            maximum_posts=8,
            minimum_spacing_minutes=180,
            maximum_spacing_minutes=180,
            channel_spacing_minutes=(("tiktok-channel", 60),),
        )
