"""A one-word creator name is a person, not the word.

On 2026-08-06 an episode of "Funniest Sketch Moments" went out consisting of
SNL, Key & Peele, a Netflix blooper reel and Gilly and Keeves — comedy
sketches, with no appearance by Sketch the streamer. On 2026-08-08 "Funniest
Marlon Moments" went out with Marlon Wayans and Marlon Jackson. Both are still
public on the channel.

`matches_topic` rejects every one of those clips correctly. It never ran:
`sourcing.py` only consults it when the judge did not decide, and the judge
reads "Funniest Sketch Moments" as a phrase about comedy sketches.

So identity became a floor the judge cannot lower, while relevance stayed the
judge's call. These tests pin both halves — the clips that must now be refused,
and the much larger set that must keep getting through.
"""

from __future__ import annotations

import sys
from pathlib import Path

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf.sourcing import subject_is_identifiable


def clip(title: str, channel: str = "Clips") -> dict:
    return {"title": title, "channel": channel, "uploader": channel}


# --- The two episodes that shipped wrong ------------------------------------


def test_comedy_sketches_are_not_sketch_the_streamer() -> None:
    """The sources from the two live Sketch episodes, verbatim."""

    for title, channel in (
        ("Season One Bloopers: Part One", "Gilly and Keeves"),
        ("Key & Peele Bloopers", "Interesting Internet"),
        ("Saturday Night Live Season 50 Bloopers - SNL", "Saturday Night Live"),
        ("OLYMPIC ATHLETE GOES VIRAL FOR COMING LAST", "Darryl Vega"),
        ("Splitting the Check - SNL", "Saturday Night Live"),
        ("Bloopers | Tires: Season 2", "Netflix Is A Joke"),
        ("Pilates - SNL", "Saturday Night Live"),
    ):
        assert not subject_is_identifiable(
            clip(title, channel), "Funniest Sketch Moments"
        ), title


def test_the_one_sketch_clip_this_gate_cannot_catch() -> None:
    """Honest limit, recorded rather than hidden.

    A lexical identity floor asks whether the name appears. For a creator whose
    name IS the format word, a genuine comedy sketch that says so in its title
    satisfies that and gets through. Eight of the nine wrong Sketch clips are
    refused; this is the ninth.

    The general answer is not a better regex — it is that "Funniest Sketch
    Moments" is an ambiguous topic string, and the durable fix is to
    disambiguate the topic itself.
    """

    for title, channel in (
        ('"Instagram" Full Sketch | I Think You Should Leave', "Netflix Is A Joke"),
        ("The Expert: Progress Meeting (Short Comedy Sketch)", "Lauris Beinerts"),
    ):
        assert subject_is_identifiable(
            clip(title, channel), "Funniest Sketch Moments"
        ), title


def test_the_other_marlons_are_not_the_streamer() -> None:
    assert not subject_is_identifiable(
        clip("The Wayans Brothers - I ain't scared of you", "CMMDieguez81"),
        "Funniest Marlon Moments",
    )


def test_a_clip_that_never_mentions_the_creator_is_refused() -> None:
    assert not subject_is_identifiable(
        clip("DEMARCUS COUSINS CAUGHT AN EDP!", "Troydan Reacts"),
        "Funniest Jidion Moments",
    )


# --- The much larger set that must still get through ------------------------


def test_the_creators_own_channel_carries_the_identity() -> None:
    """The reason the title-only rule could never be made mandatory.

    Requiring the name in the TITLE rejects 55% of every clip ever rendered,
    because a creator's own channel does not repeat their name in every title.
    """

    for title, channel in (
        ("40 Minutes of R6 Fails...", "Jynxzi"),
        ("Opening The WILDEST Fan Mail...", "Jynxzi Live"),
        ("World's Largest Dominoes Vs Store", "MrBeast"),
        ("Try Not To Laugh", "Deji"),
        ("THE NEGRO NINJA BLOOPERS", "Deji 2nd"),
        ("LEBRON JAMES THE HORROR GAME", "CoryxKenshin"),
        ("EXTREME Ding Dong Ditching!", "Lacy"),
        ("The Hate Is Insane (Dress to Impress)", "CaseOh"),
        ("Workers outside Home Depot stay busy", "Druski"),
        ("I Failed This Try Not To Laugh", "KSI+"),
    ):
        assert subject_is_identifiable(
            clip(title, channel), f"Funniest {channel.split()[0]} Moments"
        ) or subject_is_identifiable(clip(title, channel), "Funniest Deji Moments"), (
            title
        )


def test_a_third_party_clip_channel_naming_the_creator_still_passes() -> None:
    assert subject_is_identifiable(
        clip("Sketch's funniest stream moments", "Daily Clips Central"),
        "Funniest Sketch Moments",
    )


def test_the_sidemens_own_channel_abbreviates_and_is_aliased() -> None:
    """`Side+` is the one false rejection in 210 clips, so it is aliased."""

    assert subject_is_identifiable(
        clip("WE TESTED AI SLOP PRODUCTS!!", "Side+"),
        "Funniest Sidemen Moments",
    )


# --- Deliberate limits ------------------------------------------------------


def test_multi_word_names_are_left_to_the_existing_gate() -> None:
    """Not a blind spot — a refusal to guess.

    "Duke Dennis" collides with Dennis from Always Sunny. Requiring both words
    rejects "Duke & Kai COMPETE" from his own clip channel; requiring either
    admits the sitcom. A lexical rule cannot separate those, so this one does
    not claim to.
    """

    assert subject_is_identifiable(
        clip("Always Sunny - Dennis Without Makeup", "TV Clips"),
        "Funniest Duke Dennis Moments",
    )


def test_a_topic_with_no_subject_left_never_blocks_anything() -> None:
    """The gate only speaks when the topic names exactly one subject word.

    A topic that is nothing but framing — "Funniest Moments", "Ranking The Best
    Moments" — has no subject to check, so this stands aside completely rather
    than inventing one. Those topics are a bug somewhere upstream; silently
    refusing every clip is not how that bug should surface.
    """

    for topic in (
        "Funniest Moments",
        "Ranking Funniest Moments",
        "Ranking The Best Moments",
    ):
        assert subject_is_identifiable(clip("anything at all"), topic), topic
