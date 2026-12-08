"""Current creator research must drive discovery, not merely decorate it."""

from __future__ import annotations

import json
from datetime import datetime, timezone
from pathlib import Path

from rf.autonomy_worker import DEFAULT_TOPICS
from rf import creator_research
from rf import sourcing


NOW = datetime(2026, 8, 10, 15, 0, tzinfo=timezone.utc)


def test_research_brief_uses_current_observations_and_is_project_durable(
    tmp_path: Path, monkeypatch
) -> None:
    monkeypatch.setattr(creator_research, "DATA_DIR", tmp_path / "data")
    searches: list[str] = []

    def search(query: str, _limit: int):
        searches.append(query)
        return [
            {
                "title": "Your Funniest Clips...",
                "url": "https://www.youtube.com/watch?v=current-clips",
                "channel": "Jynxzi",
                "view_count": 2_900_000,
            },
            {
                "title": "The Craziest Fan Mail Yet…",
                "url": "https://www.youtube.com/watch?v=fan-mail",
                "channel": "Jynxzi",
                "view_count": 2_300_000,
            },
        ]

    answer = json.dumps(
        {
            "formats": [
                {
                    "name": "Viewer clip reviews",
                    "query": "Jynxzi Your Funniest Clips",
                    "anchors": ["Your Funniest Clips"],
                    "evidence_titles": ["Your Funniest Clips..."],
                },
                {
                    "name": "Fan mail reactions",
                    "query": "Jynxzi Fan Mail",
                    "anchors": ["Fan Mail"],
                    "evidence_titles": ["The Craziest Fan Mail Yet…"],
                },
            ]
        }
    )
    project = tmp_path / "project"
    project.mkdir()

    brief = creator_research.research_creator_for_project(
        project,
        topic="Funniest Jynxzi Moments",
        creator="Jynxzi",
        seed_terms=["jynxzi your funniest clips", "jynxzi fan mail"],
        now=NOW,
        search=search,
        ask=lambda _system, _prompt: answer,
    )

    assert brief is not None
    assert brief["status"] == "fresh_current_research"
    assert searches and all("jynxzi" in query.casefold() for query in searches)
    assert creator_research.queries_from_brief(brief) == [
        "Jynxzi Your Funniest Clips",
        "Jynxzi Fan Mail",
    ]
    snapshot = json.loads((project / "creator_research.json").read_text())
    assert snapshot["brief_id"] == brief["brief_id"]
    assert creator_research.matching_formats(
        {"title": "Jynxzi reacts to Your Funniest Clips..."}, brief
    )[0]["name"] == "Viewer clip reviews"
    assert creator_research.matching_formats(
        {"title": "Jynxzi generic Rainbow Six game"}, brief
    ) == []


def test_seed_fallback_requires_current_evidence_and_matches_creator_between_anchor_words(
    tmp_path: Path, monkeypatch
) -> None:
    monkeypatch.setattr(creator_research, "DATA_DIR", tmp_path / "data")
    project = tmp_path / "project"
    project.mkdir()

    brief = creator_research.research_creator_for_project(
        project,
        topic="Funniest Jynxzi Moments",
        creator="Jynxzi",
        seed_terms=["jynxzi make jynxzi laugh", "jynxzi unobserved old series"],
        now=NOW,
        search=lambda _query, _limit: [
            {
                "title": "Make Jynxzi Laugh, Win Money",
                "url": "https://www.youtube.com/watch?v=make-laugh",
                "channel": "Jynxzi",
            }
        ],
        ask=None,
    )

    assert brief is not None
    assert [item["name"] for item in brief["formats"]] == ["Make Laugh"]
    assert brief["formats"][0]["evidence_titles"] == [
        "Make Jynxzi Laugh, Win Money"
    ]
    assert creator_research.matching_formats(
        {"title": "Make Jynxzi Laugh, Win Money", "channel": "Jynxzi"}, brief
    )[0]["anchor"] == "make laugh"


def test_current_research_terms_lead_but_do_not_consume_the_query_budget() -> None:
    """Researched formats lead; name-anchored searches still get a real share.

    This previously asserted the opposite — that a brief DISABLES generic
    creator discovery — and that is the search-side half of the 2026-08-14
    outage. Three researched formats became nine queries out of a budget of 32,
    so a creator with hundreds of uploads was searched as though they had
    three, and CoryxKenshin returned zero candidates. Not zero eligible: zero.

    The ban existed because bare-name queries once let off-brand footage reach
    a render. The floor that actually stops that is downstream and did not
    exist then — ``subject_is_identifiable`` rejects any clip that is not this
    creator, and the judge still makes the creative call. Breadth here only
    decides what gets looked at.
    """

    queries = sourcing._discovery_queries(
        "Funniest Jynxzi Moments",
        now=NOW,
        creator_format_terms=["Jynxzi Your Funniest Clips", "Jynxzi Fan Mail"],
        creator_name="Jynxzi",
    )
    text = [query.casefold() for query, _newest in queries]

    assert text
    # Every query is still anchored to this creator, and never a bare name.
    assert all("jynxzi" in query for query in text)
    assert not any(query == "jynxzi" for query in text)
    # The researched formats still lead the list.
    assert any("your funniest clips" in query for query in text)
    assert any("fan mail" in query for query in text)
    assert "your funniest clips" in text[0]
    # ...and the name-anchored angles are present, which is what fills the pool
    # when a brief is narrow or its series are poorly indexed.
    assert "jynxzi funny moments" in text
    assert len(text) > 6


def test_a_narrow_brief_still_fills_the_pool_from_the_same_creator(
    tmp_path: Path, monkeypatch
) -> None:
    """A brief that matches NOTHING must not produce a dark slot.

    The exact failure this pins: on 2026-08-13/14 five creators in a row failed
    at "0/5 eligible fresh clips" because every candidate was refused for not
    matching one of a handful of researched series. Identity was never in
    doubt — the clips were the right creator. An episode of real clips beats a
    slot that publishes nothing.
    """

    project = tmp_path / "project"
    project.mkdir()
    (project / "project.json").write_text(
        json.dumps({"topic": "Funniest Jynxzi Moments", "slug": "jynxzi-narrow"})
    )
    monkeypatch.setattr(sourcing, "PROJECTS_DIR", tmp_path / "history/projects")
    monkeypatch.setattr(sourcing, "OUTBOX_DIR", tmp_path / "history/outbox")
    monkeypatch.setattr(sourcing, "DATA_DIR", tmp_path / "history/data")
    monkeypatch.setattr(sourcing, "_utcnow", lambda: NOW)
    brief = {
        "brief_id": "jynxzi-narrow-brief",
        "creator": "Jynxzi",
        "researched_at": NOW.isoformat(),
        "research_year": 2026,
        "status": "fresh_current_research",
        "formats": [
            {
                "id": "never-matches",
                "name": "A series with no uploads indexed",
                "query": "Jynxzi Unobserved Series",
                "anchors": ["Unobserved Series"],
            }
        ],
    }
    monkeypatch.setattr(
        sourcing, "_fresh_creator_research", lambda *_args, **_kwargs: brief
    )

    url = "https://video.test/off-brief-but-real"
    candidate = {
        "id": "off-brief",
        "url": url,
        "title": "Jynxzi funniest rage moments",
        "channel": "Jynxzi",
        "duration": 42,
    }
    info = {
        "id": "off-brief",
        "title": "Jynxzi funniest rage moments",
        "channel": "Jynxzi",
        "uploader": "Jynxzi",
        "channel_id": "UCjynxzi",
        "channel_follower_count": 5_000_000,
        "view_count": 2_000_000,
        "duration": 42,
        "upload_date": "20260801",
        "webpage_url": url,
        "license": "Standard YouTube License",
    }

    monkeypatch.setattr(
        sourcing, "_search_candidates", lambda *_a, **_k: [dict(candidate)]
    )
    monkeypatch.setattr(sourcing, "_probe_metadata", lambda _url: (dict(info), None))
    monkeypatch.setattr(sourcing, "judge_clip", lambda *_a, **_k: (True, "kept: funny"))
    monkeypatch.setattr(sourcing, "_probe_media_seconds", lambda _path: 20.0)

    def fake_download(url_arg, clips_dir, index, **_kwargs):
        Path(clips_dir).mkdir(parents=True, exist_ok=True)
        (Path(clips_dir) / f"clip{index}.mp4").write_bytes(b"x")
        return {"id": "off-brief", "file": f"clip{index}.mp4", "url": url_arg}

    monkeypatch.setattr(sourcing, "_download", fake_download)

    records = sourcing.source_clips(project, "Funniest Jynxzi Moments", 1)

    assert [record["id"] for record in records] == ["off-brief"]


def test_automatic_sourcing_prefers_the_on_brief_clip_after_current_research(
    tmp_path: Path, monkeypatch
) -> None:
    project = tmp_path / "project"
    project.mkdir()
    (project / "project.json").write_text(
        json.dumps({"topic": "Funniest Jynxzi Moments", "slug": "jynxzi-test"})
    )
    monkeypatch.setattr(sourcing, "PROJECTS_DIR", tmp_path / "history/projects")
    monkeypatch.setattr(sourcing, "OUTBOX_DIR", tmp_path / "history/outbox")
    monkeypatch.setattr(sourcing, "DATA_DIR", tmp_path / "history/data")
    monkeypatch.setattr(sourcing, "_utcnow", lambda: NOW)
    brief = {
        "brief_id": "jynxzi-current-brief",
        "creator": "Jynxzi",
        "researched_at": NOW.isoformat(),
        "research_year": 2026,
        "status": "fresh_current_research",
        "formats": [
            {
                "id": "viewer-clips",
                "name": "Viewer clip reviews",
                "query": "Jynxzi Viewer Submissions",
                "anchors": ["Viewer Submissions"],
            }
        ],
    }
    monkeypatch.setattr(sourcing, "_fresh_creator_research", lambda *_args, **_kwargs: brief)
    generic_url = "https://video.test/generic"
    on_brief_url = "https://video.test/on-brief"
    candidates = [
        {"id": "generic", "url": generic_url, "title": "Jynxzi reacts to chat", "channel": "Jynxzi", "duration": 42},
        {"id": "on-brief", "url": on_brief_url, "title": "Jynxzi reacts to Viewer Submissions", "channel": "Jynxzi", "duration": 42},
    ]
    metadata = {
        url: {
            "id": item["id"],
            "title": item["title"],
            "channel": "Jynxzi",
            "channel_id": "jynxzi",
            "webpage_url": url,
            "duration": 42,
            "view_count": 1_000_000,
            "like_count": 20_000,
            "channel_follower_count": 1_000_000,
            "upload_date": "20260701",
            "license": "Standard",
        }
        for item, url in ((candidates[0], generic_url), (candidates[1], on_brief_url))
    }
    searched: list[str] = []
    downloaded: list[str] = []
    download_options: list[dict] = []
    judged: list[str] = []

    def fake_search(query: str, _limit: int, *, newest_first: bool = False, failed_queries=None):
        searched.append(query)
        return candidates

    def fake_download(url, _dest, index, *, metadata=None, now=None, **_kwargs):
        downloaded.append(url)
        download_options.append(_kwargs)
        record, reasons = sourcing._metadata_record(metadata, url, now=now)
        assert record is not None and reasons == []
        record["file"] = f"{index:02d}_{record['id']}.mp4"
        return record

    monkeypatch.setattr(sourcing, "_search_candidates", fake_search)
    monkeypatch.setattr(
        sourcing,
        "_channel_upload_candidates",
        lambda *_args, **_kwargs: [],
    )
    monkeypatch.setattr(sourcing, "_probe_metadata", lambda url: (metadata[url], None))
    def fake_judge(info, *_args, **_kwargs):
        judged.append(info["webpage_url"])
        # The research proof is stronger than a generic "funny" keyword when
        # this bounded screen call is unavailable.  The source path must carry
        # its rewatch-only guard into the media selector.
        return True, "judge unavailable"

    monkeypatch.setattr(sourcing, "judge_clip", fake_judge)
    monkeypatch.setattr(sourcing, "_download", fake_download)

    records = sourcing.source_clips(project, "Funniest Jynxzi Moments", 1)

    assert [record["id"] for record in records] == ["on-brief"]
    assert downloaded == [on_brief_url]
    assert len(download_options) == 1
    assert download_options[0]["topic"] == "Funniest Jynxzi Moments"
    assert download_options[0]["allow_heatmap_fallback"] is True
    assert judged == [on_brief_url]
    assert searched and all("jynxzi" in query.casefold() for query in searched)
    assert records[0]["creator_research"]["brief_id"] == "jynxzi-current-brief"
    assert records[0]["creator_research"]["matched_formats"][0]["id"] == "viewer-clips"
    # The brief PREFERS, it no longer refuses.
    #
    # This used to assert the generic clip was rejected outright with "off
    # current creator research". That hard floor is what dried the channel up:
    # a brief naming three series rejected everything else by the same creator,
    # so a Sketch run on 2026-08-13 probed 101 real candidates and staged zero.
    # What matters — and what is still asserted above — is that the on-brief
    # clip WINS and is the only one judged and downloaded. The generic clip is
    # merely held; it appears here because the pool filled without it.
    rejections = json.loads((project / "source_rejections.json").read_text())
    assert "held outside the researched formats" in rejections[0]["reasons"][0]


def test_every_default_creator_is_researchable_before_discovery() -> None:
    """A scheduler roster change cannot silently reopen generic sourcing."""

    missing = [topic for topic in DEFAULT_TOPICS if not sourcing._known_creator_name(topic)]

    assert missing == []


def test_new_creator_category_project_fails_closed_without_current_research(
    tmp_path: Path, monkeypatch
) -> None:
    """An uncached creator must not get the old generic discovery fallback."""

    project = tmp_path / "project"
    project.mkdir()
    (project / "project.json").write_text(
        json.dumps(
            {
                "topic": "Funniest NewCreator Moments",
                "slug": "newcreator-test",
                "experiment": {"creator_category": "creator"},
            }
        )
    )
    monkeypatch.setattr(sourcing, "PROJECTS_DIR", tmp_path / "history/projects")
    monkeypatch.setattr(sourcing, "OUTBOX_DIR", tmp_path / "history/outbox")
    monkeypatch.setattr(sourcing, "DATA_DIR", tmp_path / "history/data")
    monkeypatch.setattr(sourcing, "_utcnow", lambda: NOW)
    captured: dict[str, object] = {}

    def no_research(_project, *, creator, seed_terms, **_kwargs):
        captured["creator"] = creator
        captured["seed_terms"] = list(seed_terms)
        return None

    searches: list[str] = []
    monkeypatch.setattr(sourcing, "research_creator_for_project", no_research)
    monkeypatch.setattr(
        sourcing,
        "_search_candidates",
        lambda query, *_args, **_kwargs: searches.append(query) or [],
    )

    records = sourcing.source_clips(project, "Funniest NewCreator Moments", 1)

    assert records == []
    assert captured == {"creator": "NewCreator", "seed_terms": []}
    assert searches == []
    rejections = json.loads((project / "source_rejections.json").read_text())
    assert rejections[0]["reasons"] == [
        "current creator research unavailable for NewCreator; generic creator discovery is disabled"
    ]
