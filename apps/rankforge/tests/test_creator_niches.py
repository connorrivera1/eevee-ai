"""Sourcing looks for what a creator is actually funny FOR.

Owner instruction, 2026-08-09, watching a Druski episode go out: "it should
pertain to the coulda been records clips that people do, then his skits and
funny moments from that. Not all these irrelevant clips [...] Each creator is
known for having specific funny niches. I don't know why they all source such
generic videos."

Every discovery query used to be a template with a name dropped in. That finds
whatever an algorithm surfaces for a name, which for a streamer with years of
uploads is mostly not the thing they are known for.
"""

from __future__ import annotations

import json
from pathlib import Path

from rf.sourcing import _creator_niches, _discovery_queries

NICHES = Path(__file__).resolve().parent.parent / "data" / "creator-niches.json"

# Words that describe a clip rather than name a thing to search for.
VAGUE = {"funny", "funniest", "hilarious", "best", "top", "moments",
         "compilation", "clips", "viral", "epic", "crazy"}


def _queries(topic: str) -> list[str]:
    return [q for q, _ in _discovery_queries(topic)]


def test_druski_searches_coulda_been_records() -> None:
    """The exact example he gave."""
    queries = _queries("Funniest Druski Moments")
    assert any("coulda been records" in q for q in queries), queries[:8]
    assert any("skit" in q for q in queries), queries[:8]


def test_the_niche_queries_come_first() -> None:
    """A query budget spent on the niche beats the same budget on a template.

    The list is truncated at MAX_DISCOVERY_QUERIES, so anything at the back may
    never run at all — position is not cosmetic here.
    """
    queries = _queries("Funniest CoryxKenshin Moments")
    assert "horror" in queries[0] or "scared" in queries[0], queries[:4]


def test_an_unknown_creator_is_researched_rather_than_left_generic() -> None:
    """His objection was to the fallback itself.

    "That applies to all of the creators. They're all known for SOMETHING. Do
    not source just generic clips." A table of twenty is always missing the
    twenty-first, so an unknown name is asked about once and cached — the
    generic set is what remains only if the lookup cannot answer at all.
    """
    import rf.sourcing as sourcing

    asked = {}

    def fake_learn(topic: str) -> list[str]:
        asked["topic"] = topic
        return ["somename park randoms", "somename rage quit"]

    original = sourcing._learn_creator_niches
    remember = sourcing._remember_creator_niches
    sourcing._learn_creator_niches = fake_learn
    sourcing._remember_creator_niches = lambda *a, **k: None
    try:
        terms = sourcing._creator_niches("Funniest Somename Moments")
    finally:
        sourcing._learn_creator_niches = original
        sourcing._remember_creator_niches = remember

    assert terms == ["somename park randoms", "somename rage quit"]
    assert "Somename" in asked["topic"]


def test_a_lookup_that_cannot_answer_still_falls_back(monkeypatch) -> None:
    """Never an empty search: no answer means the old generic set."""
    import rf.sourcing as sourcing

    monkeypatch.setattr(sourcing, "_learn_creator_niches", lambda topic: [])
    queries = [q for q, _ in _discovery_queries("Funniest Nobody Moments")]
    assert len(queries) >= 8
    assert any("compilation" in q for q in queries)


def test_the_longest_matching_name_wins() -> None:
    """So a short name cannot shadow a longer one containing it."""
    kai = _creator_niches("Funniest Kai Cenat Moments")
    assert any("kai cenat" in term for term in kai), kai


def test_matching_ignores_case() -> None:
    assert _creator_niches("FUNNIEST DRUSKI MOMENTS")
    assert _creator_niches("funniest druski moments")


def test_every_listed_creator_has_usable_terms() -> None:
    """A creator with an empty or adjective-only list is worse than absent —
    it spends the niche budget and finds nothing."""
    table = json.loads(NICHES.read_text())["creators"]
    for name, terms in table.items():
        assert terms, f"{name} has no terms"
        for term in terms:
            # A single word is fine when it is a series people actually search
            # for — "mafiathon" is Kai Cenat's subathon and finds more than
            # "kai cenat funny" ever will. What must not appear is an
            # adjective, which describes the clip instead of naming it.
            assert term.casefold() not in VAGUE, (
                f"{name}: {term!r} describes a clip instead of naming one"
            )


def test_the_file_is_data_not_code() -> None:
    """Adding a creator must never require a code change — that is the point."""
    table = json.loads(NICHES.read_text())["creators"]
    assert len(table) >= 15, "the roster should cover the streamers actually used"
