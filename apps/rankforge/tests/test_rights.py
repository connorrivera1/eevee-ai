"""A CC tick-box is not a grant, and a channel name is not an owner.

Every one of these cases is a video that YouTube's own Creative Commons filter
returned for one of this channel's topics. The licence field on all of them is
genuinely CC. Most of them are still a strike waiting to happen, because the
uploader is a compilation channel reuploading somebody else's stream, and a
reuploader cannot grant rights it never held.

So the tests below are mostly not about the licence string. They are about the
second question — is this uploader the party whose footage this is — and each
one is named after the failure it exists to prevent.
"""

from __future__ import annotations

import hashlib
import json
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import rights, sourcing  # noqa: E402

NOW = datetime(2026, 7, 25, 12, 0, tzinfo=timezone.utc)

# The exact string yt-dlp reports for a CC-BY upload. Written out in full
# because the whole point of `verified_licence` is that these words came off
# the platform rather than out of the codebase.
CC = "Creative Commons Attribution license (reuse allowed)"


def upload(channel: str | None = None, **extra: object) -> dict:
    """A search hit or probe result, as much of one as these tests need."""
    record: dict = dict(extra)
    if channel is not None:
        record["channel"] = channel
    return record


# --- 1. The licence has to be readable off the video ------------------------


def test_a_cc_upload_reports_its_licence_verbatim() -> None:
    """The evidence record quotes the platform, so nothing may be reworded."""
    assert rights.verified_licence({"license": CC}) == CC


@pytest.mark.parametrize(
    ("reported", "what_it_is"),
    [
        (None, "an ordinary YouTube upload, which exposes no licence at all"),
        ("", "an empty licence field"),
        ("unknown", "sourcing's placeholder for a licence it could not read"),
        ("Standard YouTube License", "all rights reserved, stated plainly"),
        (123, "a non-string the platform should never send but might"),
        ({"type": "cc"}, "a structured value from a future yt-dlp"),
    ],
)
def test_a_licence_that_is_not_cc_verifies_as_nothing(
    reported: object, what_it_is: str
) -> None:
    assert rights.verified_licence({"license": reported}) is None, what_it_is


def test_a_missing_licence_field_and_a_missing_record_both_verify_as_nothing() -> None:
    assert rights.verified_licence({}) is None
    assert rights.verified_licence(None) is None  # type: ignore[arg-type]


@pytest.mark.parametrize(
    "reported",
    [
        CC,
        CC.upper(),
        "creative commons attribution license (reuse allowed)",
        # The marker is a substring test on purpose: if YouTube ever appends to
        # the wording, a whole-string match would report "no CC content exists"
        # rather than "the wording changed".
        f"{CC} — CC BY 4.0",
        f"  {CC}  ",
    ],
)
def test_the_cc_marker_survives_casing_and_a_reworded_suffix(reported: str) -> None:
    assert rights.verified_licence({"license": reported}) == reported.strip()


# --- 2. Who the topic is about ----------------------------------------------


@pytest.mark.parametrize(
    ("topic", "creator"),
    [
        ("Funniest Agent00 Moments", "Agent00"),
        ("Ranking Funniest Markiplier Moments", "Markiplier"),
        ("funniest deji moments", "deji"),
        ("  Funniest IShowSpeed Moments  ", "IShowSpeed"),
        ("Funniest Best Friend Pranks", "Best Friend"),
        ("Funniest Kai Cenat Fails", "Kai Cenat"),
        ("Funniest Markiplier Bloopers", "Markiplier"),
        ("Funniest Jynxzi Clips", "Jynxzi"),
    ],
)
def test_the_framing_is_stripped_and_the_person_is_left(
    topic: str, creator: str
) -> None:
    assert rights.creator_from_topic(topic) == creator


@pytest.mark.parametrize("topic", ["", "   ", "Funniest Moments", None])
def test_a_topic_naming_no_one_returns_a_string_rather_than_exploding(
    topic: object,
) -> None:
    """Fail-safe, not fail-loud: this feeds a comparison, not a lookup."""
    creator = rights.creator_from_topic(topic)  # type: ignore[arg-type]
    assert isinstance(creator, str)
    assert creator == creator.strip()


# --- 3. The reupload trap, case by case -------------------------------------
#
# Each of these is a real result from the CC search filter. Non-empty means
# rejected.


def test_a_podcast_reuploading_a_stream_cannot_grant_the_streamers_rights() -> None:
    """The exact failure that blocked every slot: CC-marked, not CC-ownable.

    "WTF Podcast" carries no republisher word in its name, so the only thing
    standing between it and a strike is the test that the uploader must BE the
    subject of the footage.
    """
    reasons = rights.first_party_reasons(
        upload("WTF Podcast"), "Funniest IShowSpeed Moments"
    )
    assert reasons
    assert any("IShowSpeed" in reason and "WTF Podcast" in reason for reason in reasons)


def test_a_channel_named_clips_is_a_republisher_however_big_it_is() -> None:
    reasons = rights.first_party_reasons(
        upload("Caseoh Clips"), "Funniest Jynxzi Moments"
    )
    assert reasons
    assert any("republisher" in reason for reason in reasons)


def test_a_compilation_channel_borrowing_a_name_is_still_a_compilation_channel() -> None:
    assert rights.first_party_reasons(upload("Century Clips"), "Funniest Deji Moments")


def test_a_fan_channel_wearing_the_creators_name_is_not_the_creator() -> None:
    """This one slipped through a plain substring test and must never again.

    "SecretlyMarkiplier'sBarry" contains "Markiplier" and is somebody else's
    footage. Containing the name is necessary; being the name is the test.
    """
    assert rights.first_party_reasons(
        upload("SecretlyMarkiplier'sBarry"), "Funniest Markiplier Moments"
    )


def test_a_fan_clan_is_not_the_creator_it_is_named_after() -> None:
    assert rights.first_party_reasons(upload("Deji clan"), "Funniest Deji Moments")


def test_an_unidentified_uploader_is_never_first_party() -> None:
    """No channel means no owner to check, which is a rejection, not a pass."""
    reasons = rights.first_party_reasons({}, "Funniest Deji Moments")
    assert reasons
    assert any("unidentified" in reason for reason in reasons)
    assert rights.first_party_reasons({"channel": "   "}, "Funniest Deji Moments")


def test_the_subjects_own_channel_clears() -> None:
    assert (
        rights.first_party_reasons(upload("Markiplier"), "Funniest Markiplier Moments")
        == []
    )


@pytest.mark.parametrize(
    ("channel", "topic"),
    [
        # Real second channels. The residue after removing the creator's name
        # is short, which is the entire allowance and why it is kept small.
        ("Agent 00 OG", "Funniest Agent00 Moments"),
        ("Deji 2nd", "Funniest Deji Moments"),
    ],
)
def test_a_creators_real_second_channel_still_clears(channel: str, topic: str) -> None:
    assert rights.first_party_reasons(upload(channel), topic) == []


def test_the_uploader_field_stands_in_when_a_channel_name_is_absent() -> None:
    """Flat search results and full probes disagree about which key carries it."""
    assert rights.first_party_reasons(
        {"uploader": "Markiplier"}, "Funniest Markiplier Moments"
    ) == []
    assert rights.first_party_reasons(
        {"uploader": "WTF Podcast"}, "Funniest IShowSpeed Moments"
    )


# --- 4. A manifest's rights claim is checked against the video --------------


@pytest.mark.parametrize(
    "reported",
    [
        None,
        "unknown",
        "Standard YouTube License",
        "",
    ],
)
def test_a_cc_claim_the_platform_does_not_back_is_rejected(reported: object) -> None:
    reasons = sourcing._rights_claim_reasons(
        "creative_commons", {"license": reported}
    )
    assert reasons
    assert "creative_commons" in reasons[0]


def test_a_cc_claim_the_platform_confirms_passes() -> None:
    assert sourcing._rights_claim_reasons("creative_commons", {"license": CC}) == []


@pytest.mark.parametrize(
    "rights_status", ["licensed", "creator_permission", "private_review_only"]
)
@pytest.mark.parametrize("reported", [None, "unknown", "Standard YouTube License", CC])
def test_a_claim_resting_on_paperwork_is_left_to_the_human_who_wrote_it(
    rights_status: str, reported: object
) -> None:
    """These rest on a contract or a DM this process cannot see, so it may not
    pretend to have checked them — in either direction."""
    assert sourcing._rights_claim_reasons(rights_status, {"license": reported}) == []


# --- 4b. The same claim, all the way through the manifest path --------------


@pytest.fixture(autouse=True)
def isolated_source_history(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setattr(sourcing, "PROJECTS_DIR", tmp_path / "_history/projects")
    monkeypatch.setattr(sourcing, "OUTBOX_DIR", tmp_path / "_history/outbox")
    monkeypatch.setattr(sourcing, "DATA_DIR", tmp_path / "_history/data")


def source_metadata(licence: object) -> dict:
    return {
        "id": "cc-1",
        "title": "Markiplier funny moments",
        "channel": "Markiplier",
        "channel_id": "markiplier",
        "webpage_url": "https://video.test/cc",
        "duration": 42,
        "view_count": 300_000,
        "like_count": 9_000,
        "channel_follower_count": 150_000,
        "upload_date": "20260701",
        "license": licence,
    }


def cc_manifest(path: Path) -> Path:
    path.write_text(
        json.dumps(
            [
                {
                    "url": "https://video.test/cc",
                    "label": "Mirror prank",
                    "humor_score": 8,
                    "curation_reason": "Fast visual reveal",
                    "rights_status": "creative_commons",
                }
            ]
        )
    )
    return path


def test_a_manifest_cc_claim_over_an_all_rights_reserved_source_never_downloads(
    tmp_path: Path, monkeypatch
) -> None:
    manifest_path = cc_manifest(tmp_path / "manifest.json")
    monkeypatch.setattr(sourcing, "_utcnow", lambda: NOW)
    monkeypatch.setattr(
        sourcing, "_probe_metadata", lambda url: (source_metadata(None), None)
    )
    monkeypatch.setattr(
        sourcing,
        "_download",
        lambda *args, **kwargs: pytest.fail(
            "an unverified CC claim must not reach a download"
        ),
    )

    records = sourcing.source_clips_from_manifest(tmp_path, manifest_path, 1)

    assert records == []
    rejections = json.loads((tmp_path / "source_rejections.json").read_text())
    assert len(rejections) == 1
    assert "creative_commons" in rejections[0]["reasons"][0]


def test_a_manifest_cc_claim_the_video_confirms_still_sources(
    tmp_path: Path, monkeypatch
) -> None:
    """The gate has to let the real thing through, or it is just an outage."""
    manifest_path = cc_manifest(tmp_path / "manifest.json")
    monkeypatch.setattr(sourcing, "_utcnow", lambda: NOW)
    monkeypatch.setattr(
        sourcing, "_probe_metadata", lambda url: (source_metadata(CC), None)
    )

    def fake_download(url, dest_dir, index, *, metadata=None, now=None, **_kwargs):
        record, reasons = sourcing._metadata_record(metadata, url, now=now)
        assert reasons == [] and record is not None
        record["file"] = f"{index:02d}_{record['id']}.mp4"
        return record

    monkeypatch.setattr(sourcing, "_download", fake_download)

    records = sourcing.source_clips_from_manifest(tmp_path, manifest_path, 1)

    assert [record["rights_status"] for record in records] == ["creative_commons"]
    assert records[0]["publishable"] is True


# --- 5. Evidence is a file that can be re-read ------------------------------


def accepted_record() -> dict:
    return {
        "url": "https://www.youtube.com/watch?v=cc-1",
        "id": "cc-1",
        "title": "Markiplier funny moments",
        "channel": "Markiplier",
        "channel_id": "UCmarkiplier",
        "licence": CC,
        "attribution_line": "Markiplier — CC BY 3.0",
    }


def test_evidence_is_written_to_disk_and_the_digest_is_of_those_bytes(
    tmp_path: Path,
) -> None:
    evidence = rights.evidence_for(accepted_record(), evidence_dir=tmp_path / "rights")

    written = sorted((tmp_path / "rights").iterdir())
    assert len(written) == 1
    payload = written[0].read_bytes()
    assert evidence["evidence_sha256"] == hashlib.sha256(payload).hexdigest()

    observation = json.loads(payload)
    assert observation["license_reported_by_platform"] == CC
    assert observation["source_url"] == accepted_record()["url"]


def test_evidence_carries_exactly_the_five_fields_the_gate_demands(
    tmp_path: Path,
) -> None:
    evidence = rights.evidence_for(accepted_record(), evidence_dir=tmp_path / "rights")

    assert set(evidence) == {
        "rights_status",
        "source_url_sha256",
        "evidence_sha256",
        "reference",
        "verified_at",
    }
    assert evidence["rights_status"] == "creative_commons"


def test_evidence_is_bound_to_the_source_url_it_was_read_from(tmp_path: Path) -> None:
    record = accepted_record()
    evidence = rights.evidence_for(record, evidence_dir=tmp_path / "rights")

    assert (
        evidence["source_url_sha256"]
        == hashlib.sha256(record["url"].encode()).hexdigest()
    )


def test_the_verification_time_is_aware_and_never_in_the_future(
    tmp_path: Path,
) -> None:
    before = datetime.now(timezone.utc)
    evidence = rights.evidence_for(accepted_record(), evidence_dir=tmp_path / "rights")
    after = datetime.now(timezone.utc)

    verified_at = datetime.fromisoformat(evidence["verified_at"])
    assert verified_at.tzinfo is not None
    assert verified_at.utcoffset() is not None
    assert before - timedelta(seconds=1) <= verified_at <= after


def test_evidence_passes_the_workers_own_validator(tmp_path: Path) -> None:
    """The five fields are not this module's opinion; they are the gate's."""
    from rf import autonomy_worker

    record = accepted_record()
    evidence = rights.evidence_for(record, evidence_dir=tmp_path / "rights")

    autonomy_worker._validate_rights_evidence(
        evidence,
        rights_status="creative_commons",
        source_url=record["url"],
        candidate_index=1,
        now=datetime.now(timezone.utc),
    )
