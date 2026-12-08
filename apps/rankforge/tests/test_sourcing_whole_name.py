"""A person is not half their name.

`matches_topic` accepted a clip if ANY word of the subject appeared in the
title. On 2026-08-05 an episode of "Funniest Best Friend Pranks" was staged
from three *Friends* clips — the sitcom, Warner Bros footage off reupload
channels — because the subject word "friend" is a substring of "Friends".

With a roster of creators the same hole is worse: every loose token is a real
word someone else's video is about.
"""

from __future__ import annotations

import pytest

from rf import sourcing


def clip(title: str, channel: str = "Clips", description: str = "") -> dict:
    return {"title": title, "channel": channel, "description": description}


# --- The failure that shipped -----------------------------------------------


def test_the_sitcom_does_not_belong_in_best_friend_pranks() -> None:
    for title in (
        "Friends - Bagpipes Blooper",
        "Friends | Bloopers Couch Scene ''PIVOT'' [HD]",
        "Hilarious Friends Bloopers! ~ Ben and Emma Cute",
    ):
        assert not sourcing.matches_topic(clip(title), "Funniest Best Friend Pranks")


# --- The same hole, on the creator roster -----------------------------------


@pytest.mark.parametrize(
    ("title", "topic"),
    [
        ("Duke basketball funniest moments of the season", "Funniest Duke Dennis Moments"),
        ("Dennis Rodman funniest interview moments", "Funniest Duke Dennis Moments"),
        ("Funniest Ross Geller moments", "Funniest Adin Ross Moments"),
        ("Kai Havertz funniest moments", "Funniest Kai Cenat Moments"),
    ],
)
def test_half_a_creator_name_is_rejected(title: str, topic: str) -> None:
    assert not sourcing.matches_topic(clip(title), topic)


@pytest.mark.parametrize(
    ("title", "topic"),
    [
        ("Duke Dennis funniest moments", "Funniest Duke Dennis Moments"),
        ("dukedennis funniest moments", "Funniest Duke Dennis Moments"),
        ("Kai Cenat funny moments #16", "Funniest Kai Cenat Moments"),
        ("Adin Ross funniest stream moments", "Funniest Adin Ross Moments"),
        ("IShowSpeed Funniest Moments Compilation", "Funniest IShowSpeed Moments"),
        ("CoryxKenshin funniest voice cracks compilation", "Funniest CoryxKenshin Moments"),
        ("Jynxzi funniest rage moments", "Funniest Jynxzi Moments"),
        ("Marlon funniest moments compilation", "Funniest Marlon Moments"),
    ],
)
def test_the_whole_creator_name_is_accepted(title: str, topic: str) -> None:
    assert sourcing.matches_topic(clip(title), topic)


def test_a_name_only_in_the_description_is_still_rejected() -> None:
    """The earlier fix this must not undo."""
    assert not sourcing.matches_topic(
        clip("Top 10 Funniest Streamer Fails", description="ft MrBeast and others"),
        "Funniest MrBeast Moments",
    )


# --- What must keep working -------------------------------------------------


def test_synonyms_still_work_for_a_niche_topic() -> None:
    """Cross-dialect matching stays: the topic says soccer, FIFA says football."""
    assert sourcing.matches_topic(
        clip("Unforgettable FIFA World Cup funny moments! 😂", channel="FIFA"),
        "funniest soccer moments",
    )


def test_an_off_topic_drill_is_still_rejected() -> None:
    assert not sourcing.matches_topic(
        clip(
            "Thomas Müller RECORD BREAKING MLS All-Star Shooting",
            channel="Major League Soccer",
        ),
        "funniest soccer moments",
    )


def test_a_clip_with_no_funny_marker_is_still_rejected() -> None:
    assert not sourcing.matches_topic(
        clip("Kai Cenat announces his new stream schedule"),
        "Funniest Kai Cenat Moments",
    )
