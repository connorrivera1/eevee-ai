"""His roster is not a preference the config can quietly disagree with.

Two failures met here. `REJECTED_TOPICS` is written without framing and the
config on disk carries "Ranking " in front of every entry, so the guard
matched none of the three rejected topics that were actually live on
2026-08-05. And nothing applied the guard to the config file at all — it
only ever described the in-code default.
"""

from __future__ import annotations

import json

import pytest

from rf.autonomy_worker import (
    DEFAULT_TOPICS,
    REJECTED_TOPICS,
    WorkerConfigurationError,
    _topic_key,
)


def test_framing_does_not_change_what_a_topic_is_about() -> None:
    assert _topic_key("Ranking Funniest Sports Bloopers") == _topic_key(
        "Funniest Sports Bloopers"
    )
    assert _topic_key("  ranking   FUNNIEST Sports Bloopers ") == _topic_key(
        "Funniest Sports Bloopers"
    )
    assert _topic_key("Ranking Ranking Funniest Mascot Moments") == _topic_key(
        "Funniest Mascot Moments"
    )


def test_a_bare_framing_word_is_left_alone() -> None:
    assert _topic_key("Ranking") == "ranking"


def test_the_roster_and_the_rejects_do_not_overlap() -> None:
    assert not {_topic_key(t) for t in DEFAULT_TOPICS} & {
        _topic_key(t) for t in REJECTED_TOPICS
    }


def _config(topics: list[str]) -> dict:
    return {
        "schema_version": 1,
        "enabled": True,
        "topics": topics,
        "buffer_organization_id": "6a5b221d5ac55b0d9eadcd31",
        "buffer_channel_ids": [],
        "hosted_media": {},
        "reviewed_manifest_dir": "/tmp/manifests",
        "schedule": {
            "timezone": "America/New_York",
            "window_start": "09:00",
            "window_end": "20:00",
            "minimum_posts": 2,
            "maximum_posts": 3,
            "minimum_spacing_minutes": 180,
            "maximum_spacing_minutes": 240,
            "topic_cooldown_days": 30,
        },
    }


def _load(topics: list[str]):
    """Straight through the real parser the worker uses on every start."""
    from rf.autonomy_worker import _parse_config

    return _parse_config(json.loads(json.dumps(_config(topics))))


@pytest.mark.parametrize(
    "topic",
    [
        "Funniest Sports Bloopers",
        # The framed forms are the ones that were actually live and slipped
        # through; they are the point of this test.
        "Ranking Funniest Sports Bloopers",
        "Ranking Funniest Live TV Bloopers",
        "Ranking Funniest Mascot Moments",
        "ranking funniest crowd moments",
    ],
)
def test_a_rejected_topic_on_disk_is_refused(topic: str) -> None:
    with pytest.raises(WorkerConfigurationError, match="rejected topic"):
        _load(["Funniest Kai Cenat Moments", topic])


def test_the_streamer_roster_loads() -> None:
    config = _load(list(DEFAULT_TOPICS))
    assert list(config.topics) == list(DEFAULT_TOPICS)


def test_framing_on_an_accepted_topic_is_still_accepted() -> None:
    config = _load(["Ranking Funniest Kai Cenat Moments"])
    assert list(config.topics) == ["Ranking Funniest Kai Cenat Moments"]
