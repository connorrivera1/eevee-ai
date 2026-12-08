"""The framing prefix is applied exactly once.

Guarding a bug that was invisible at each site and only existed between
them: the autonomy config phrases every topic as "Ranking Funniest X",
and `build_metadata` prepended a "Ranking " of its own to both the title
and the description. A staged YouTube draft on 2026-08-05 carried
"Ranking Ranking Funniest Best Friend Pranks".
"""

from __future__ import annotations

import pytest

from rf.publish import build_metadata, ranking_subject


@pytest.mark.parametrize(
    ("topic", "expected"),
    [
        ("Ranking Funniest Best Friend Pranks", "Funniest Best Friend Pranks"),
        ("Funniest Best Friend Pranks", "Funniest Best Friend Pranks"),
        ("ranking funniest pet fails", "funniest pet fails"),
        ("RANKING Funniest Gym Fails", "Funniest Gym Fails"),
        ("  Ranking   Funniest Camping Fails  ", "Funniest Camping Fails"),
        ("Ranking Ranking Funniest Kid Reactions", "Funniest Kid Reactions"),
        # The prefix carries a trailing space, so the bare framing word is
        # not a prefix of itself and survives untouched. Asserted because
        # it is the reason the result can never come back empty.
        ("Ranking", "Ranking"),
        ("Ranking ", "Ranking"),
    ],
)
def test_the_framing_is_stripped_once_however_it_is_written(
    topic: str, expected: str
) -> None:
    assert ranking_subject(topic) == expected


def _metadata(topic: str) -> dict:
    return build_metadata(
        {"topic": topic, "privacy": "private"},
        [
            {
                "title": "A clip",
                "channel": "A creator",
                "url": "https://www.youtube.com/watch?v=VNbFrgqeaMM",
            }
        ],
    )


def test_the_title_says_ranking_exactly_once() -> None:
    meta = _metadata("Ranking Funniest Best Friend Pranks")
    assert meta["title"] == "Ranking Funniest Best Friend Pranks 😱 #shorts"
    assert meta["title"].lower().count("ranking") == 1


def test_the_description_says_ranking_exactly_once() -> None:
    """The double-prefix bug this file exists for.

    The framing line moved off line one on 2026-08-09 when the funny opener
    went in above it, so it is now found by its content rather than by its
    position. What is actually being defended — that "Ranking" is not
    duplicated — is unchanged and still asserted.
    """
    meta = _metadata("Ranking Funniest Best Friend Pranks")
    framing = next(
        line for line in meta["description"].splitlines() if "deserved #1?" in line
    )
    assert framing == "Ranking Funniest Best Friend Pranks — which one deserved #1? 👇"
    assert framing.lower().count("ranking") == 1


def test_an_unframed_topic_still_gets_the_prefix() -> None:
    meta = _metadata("Funniest Birthday Surprises")
    assert meta["title"] == "Ranking Funniest Birthday Surprises 😱 #shorts"


def test_the_tags_do_not_repeat_the_framing_word() -> None:
    meta = _metadata("Ranking Funniest Camping Fails")
    assert meta["tags"].count("ranking") == 1


def test_the_attribution_and_privacy_are_unchanged() -> None:
    meta = _metadata("Ranking Funniest Camping Fails")
    assert "A clip — A creator" in meta["description"]
    assert "All clips belong to their original creators." in meta["description"]
    assert meta["privacyStatus"] == "private"
    assert meta["categoryId"] == "24"


def test_the_caption_opens_with_a_joke_about_the_actual_streamer() -> None:
    """His instruction, 2026-08-09: a funny description, popular hashtags.

    The old caption opened "Ranking X — which one deserved #1? 👇" on every
    video, which reads like the template it was. The joke has to name the
    person or it is just noise in front of the same line.
    """
    meta = _metadata("Funniest Kai Cenat Moments")
    opener = meta["description"].splitlines()[0]
    assert "Kai Cenat" in opener, opener
    assert "Ranking" not in opener, "the joke is not the framing line again"
    assert opener != meta["description"].splitlines()[1]


def test_the_same_topic_captions_identically_twice() -> None:
    """A caption that changes between a dry run and the upload cannot be
    reviewed, so the joke is chosen by subject rather than at random."""
    assert (
        _metadata("Funniest Jynxzi Moments")["description"]
        == _metadata("Funniest Jynxzi Moments")["description"]
    )


def test_different_streamers_do_not_all_get_the_same_joke() -> None:
    openers = {
        _metadata(f"Funniest {who} Moments")["description"].splitlines()[0].split()[0]
        for who in ("Kai Cenat", "IShowSpeed", "CoryxKenshin", "Jynxzi", "Duke Dennis")
    }
    assert len(openers) >= 3, openers


def test_the_creators_own_hashtag_leads_the_popular_ones() -> None:
    meta = _metadata("Funniest Kai Cenat Moments")
    tags_line = next(
        line for line in meta["description"].splitlines() if line.startswith("#")
    )
    tags = tags_line.split()
    assert tags[0] == "#kaicenat", tags
    for expected in ("#shorts", "#fyp", "#foryou", "#viral", "#funny"):
        assert expected in tags, f"{expected} missing from {tags}"
    assert len(tags) >= 8, tags


def test_the_credits_and_the_removal_line_survive_the_rewrite() -> None:
    """Not decoration — for a CC-BY source the credit is the licence condition."""
    meta = _metadata("Funniest Kai Cenat Moments")
    assert "Sources / credits:" in meta["description"]
    assert "Contact us for credit or removal." in meta["description"]


def test_the_api_tags_are_bare_and_deduplicated() -> None:
    meta = _metadata("Funniest Kai Cenat Moments")
    assert not any(t.startswith("#") for t in meta["tags"]), meta["tags"]
    assert meta["tags"][0] == "kaicenat"
    assert len(meta["tags"]) == len(set(meta["tags"]))
    assert len(meta["tags"]) <= 15
    assert "funniest" not in meta["tags"], "a stop word reached the tag list"
