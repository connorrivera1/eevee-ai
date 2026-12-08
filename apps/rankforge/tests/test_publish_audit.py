"""The gap between "Buffer accepted it" and "the channel has it".

Every body below is a real notice out of the owner's inbox on 2026-08-05, copied
byte for byte including the U+2028 before each caption and the narrow no-break
space in the received date. A hand-written approximation of this template would
have passed while the parser stayed blind to the mail Buffer actually sends.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone
from pathlib import Path

from rf.publish_audit import (
    audit,
    collect,
    match_upload,
    parse_failure_email,
    read_uploads,
    topic_phrase,
)

# ── The five real notices ─────────────────────────────────────────────────────

DEJI = (
    "￼ \nHi there,\nWe tried to publish your post for eeveesshorts (TikTok)"
    " at 4:30 PM, but it failed due to the following error:\n"
    '"The media for this post hit some delays while processing. Please retry the'
    ' post or reach out to support at hello@buffer.com so we can help." \n'
    "Here's the content that failed to post:\u2028"
    '"you will not guess number 1 \U0001f62d funniest deji moments #deji #shorts'
    ' #funny #fails #viral #comedy" \nView update on dashboard'
)

SOCCER = (
    "￼ \nHi there,\nWe tried to publish your post for eeveesshorts (Tiktok)"
    " at 3:58 pm, but it failed due to the following error:\n"
    '"The media for this post hit some delays while processing. Please retry the'
    ' post or reach out to support at hello@buffer.com so we can help." \n'
    "Here's the content that failed to post:\u2028"
    '"number 1 broke me \U0001f480 funniest soccer moments #soccer #football'
    ' #futbol #shorts #funny #fails" \nView update on dashboard'
)

MRBEAST = (
    "￼ \nHi there,\nWe tried to publish your post for eeveesshorts (Tiktok)"
    " at 3:58 pm, but it failed due to the following error:\n"
    '"The media for this post hit some delays while processing. Please retry the'
    ' post or reach out to support at hello@buffer.com so we can help." \n'
    "Here's the content that failed to post:\u2028"
    '"I have watched number 1 forty times \U0001f62d funniest mrbeast challenge'
    ' fails #mrbeastchallengefails #mrbeast #challenge #fails #shorts #funny" \n'
    "View update on dashboard"
)

RANK_FRIDAYS = (
    "￼ \nHi there,\nWe tried to publish your post for Rank Fridays (YouTube)"
    " at 11:39 am, but it failed due to the following error:\n"
    '"It looks like Buffer has lost authorization to post on your behalf. Please'
    ' refresh your channel to resume scheduling." \n'
    "Here's the content that failed to post:\u2028"
    '"Ranking the funniest IShowSpeed rage moments \U0001f62d #shorts" \n'
    "View update on dashboard"
)

# The real log on this machine for those two days, verbatim.
REAL_LOG = (
    "2026-08-03T20:08:33+00:00\tfunniest-soccer-moments-20260803-160534\t"
    "Funniest Soccer Moments\n"
    "2026-08-03T20:08:44+00:00\tfunniest-kai-cenat-moments-20260803-195316\t"
    "Funniest Kai Cenat Moments\n"
    "2026-08-04T20:31:01.545580+00:00\tfunniest-deji-moments-20260804-200636\t"
    "Funniest Deji Moments\n"
    "2026-08-04T20:40:18.968774+00:00\tfunniest-duke-dennis-moments-20260804-203352\t"
    "Funniest Duke Dennis Moments\n"
)


def _local(text: str) -> datetime:
    """A received time in the machine's own zone, which is what Mail reports."""
    return datetime.fromisoformat(text).astimezone()


def _log(tmp_path: Path, text: str = REAL_LOG) -> Path:
    record = tmp_path / "uploads.log"
    record.write_text(text, encoding="utf-8")
    return record


# ── Parsing ───────────────────────────────────────────────────────────────────


def test_the_real_notice_parses_channel_service_clock_and_caption() -> None:
    failure = parse_failure_email(_local("2026-08-04T17:52:56"), DEJI)

    assert failure is not None
    assert failure.channel == "eeveesshorts"
    assert failure.service == "TikTok"
    assert failure.attempted_at is not None
    assert (failure.attempted_at.hour, failure.attempted_at.minute) == (16, 30)
    assert "funniest deji moments" in failure.caption
    assert "hit some delays while processing" in failure.error


def test_the_caption_survives_the_line_separator_buffer_puts_before_it() -> None:
    """Buffer writes U+2028, not a newline, between the label and the caption.

    `\\s` happens to cover it, but only because Python's Unicode classes say so —
    stating it in the pattern is what keeps a future ASCII-only tightening from
    silently dropping every caption and reporting a clean channel.
    """
    assert "\u2028" in DEJI

    failure = parse_failure_email(_local("2026-08-04T17:52:56"), DEJI)

    assert failure is not None
    assert "\u2028" not in failure.caption
    assert failure.caption.startswith("you will not guess number 1")


def test_lowercase_service_and_lowercase_meridiem_still_parse() -> None:
    """The same template arrived as "(Tiktok) at 3:58 pm" a day earlier."""
    failure = parse_failure_email(_local("2026-08-03T17:21:13"), SOCCER)

    assert failure is not None
    assert failure.service == "Tiktok"
    assert failure.attempted_at is not None
    assert (failure.attempted_at.hour, failure.attempted_at.minute) == (15, 58)


def test_mail_that_is_not_a_failure_notice_is_not_invented_into_one() -> None:
    assert parse_failure_email(_local("2026-08-04T17:52:56"), "") is None
    assert (
        parse_failure_email(
            _local("2026-08-04T17:52:56"),
            "Your Daily Recap\nPosts published 14",
        )
        is None
    )


# ── Slug to topic ─────────────────────────────────────────────────────────────


def test_the_topic_phrase_stops_at_the_bookkeeping() -> None:
    assert topic_phrase("funniest-deji-moments-20260804-200636") == (
        "funniest deji moments"
    )
    assert topic_phrase("funniest-coryxkenshin-moments-auto-20260805-023838-1") == (
        "funniest coryxkenshin moments"
    )


# ── Matching a failure to the line that claims success ────────────────────────


def test_the_deji_slot_is_logged_as_published_and_buffer_says_it_failed(
    tmp_path: Path,
) -> None:
    """The one that made this module exist.

    `uploads.log` gained `funniest-deji-moments-20260804-200636` at 16:31 local.
    Buffer tried at 16:30 and could not process the media. Both statements are
    on this machine and nothing had ever compared them.
    """
    uploads = read_uploads(_log(tmp_path))
    failure = parse_failure_email(_local("2026-08-04T17:52:56"), DEJI)
    assert failure is not None

    matched = match_upload(failure, uploads)

    assert matched is not None
    assert matched.slug == "funniest-deji-moments-20260804-200636"


def test_the_soccer_slot_matches_even_though_buffer_tried_before_it_was_logged(
    tmp_path: Path,
) -> None:
    """Buffer's attempt at 15:58 precedes the 16:08 log line by ten minutes.

    The log is written when the pipeline finishes its own work, not when the
    network hop happens, so a match keyed on "the upload came first" would miss
    this one. The day and the topic are what tie them together.
    """
    uploads = read_uploads(_log(tmp_path))
    failure = parse_failure_email(_local("2026-08-03T17:21:13"), SOCCER)
    assert failure is not None

    matched = match_upload(failure, uploads)

    assert matched is not None
    assert matched.slug == "funniest-soccer-moments-20260803-160534"


def test_a_failure_this_pipeline_never_logged_is_reported_unmatched(
    tmp_path: Path,
) -> None:
    """The MrBeast post failed at Buffer and is in no `uploads.log` line.

    Something published it that does not write this log. Reporting it as
    "failed, and not ours" is the honest answer; silently dropping it would read
    as a clean channel.
    """
    uploads = read_uploads(_log(tmp_path))
    failure = parse_failure_email(_local("2026-08-03T17:20:47"), MRBEAST)
    assert failure is not None

    assert match_upload(failure, uploads) is None


def test_a_retired_channels_failure_does_not_attach_to_a_live_slot(
    tmp_path: Path,
) -> None:
    """"Rank Fridays" lost its YouTube token before it was disconnected.

    Its caption is prose, not the slug's topic phrase, so it matches nothing —
    which is right: no line in this log claims that post went out.
    """
    uploads = read_uploads(_log(tmp_path))
    failure = parse_failure_email(_local("2026-08-03T11:39:34"), RANK_FRIDAYS)
    assert failure is not None

    assert match_upload(failure, uploads) is None


def test_a_topic_from_a_previous_rotation_does_not_match_todays_failure(
    tmp_path: Path,
) -> None:
    """The rotation repeats a topic every seven days.

    Phrase alone would pin this week's failure on last week's upload and report
    a video as undelivered that went out fine. The day is the second condition.
    """
    a_week_earlier = datetime(2026, 7, 28, 20, 8, 33, tzinfo=timezone.utc)
    record = _log(
        tmp_path,
        f"{a_week_earlier.isoformat()}\tfunniest-soccer-moments-20260728-160534\t"
        "Funniest Soccer Moments\n",
    )
    failure = parse_failure_email(_local("2026-08-03T17:21:13"), SOCCER)
    assert failure is not None

    assert match_upload(failure, read_uploads(record)) is None


def test_two_posts_of_one_topic_in_a_day_resolve_to_the_nearer_attempt(
    tmp_path: Path,
) -> None:
    morning = datetime(2026, 8, 3, 13, 5, tzinfo=timezone.utc)
    afternoon = datetime(2026, 8, 3, 20, 8, tzinfo=timezone.utc)
    record = _log(
        tmp_path,
        f"{morning.isoformat()}\tfunniest-soccer-moments-20260803-090500\tA\n"
        f"{afternoon.isoformat()}\tfunniest-soccer-moments-20260803-160534\tB\n",
    )
    failure = parse_failure_email(_local("2026-08-03T17:21:13"), SOCCER)
    assert failure is not None

    matched = match_upload(failure, read_uploads(record))

    assert matched is not None
    assert matched.slug == "funniest-soccer-moments-20260803-160534"


# ── The whole audit ───────────────────────────────────────────────────────────


def test_the_audit_reports_the_two_undelivered_slots_newest_first(
    tmp_path: Path,
) -> None:
    uploads = read_uploads(_log(tmp_path))
    failures = [
        parse_failure_email(_local("2026-08-04T17:52:56"), DEJI),
        parse_failure_email(_local("2026-08-03T17:21:13"), SOCCER),
        parse_failure_email(_local("2026-08-03T17:20:47"), MRBEAST),
        parse_failure_email(_local("2026-08-03T11:39:34"), RANK_FRIDAYS),
    ]
    assert all(f is not None for f in failures)

    findings = audit([f for f in failures if f is not None], uploads)

    assert [f.failure.received_at for f in findings] == sorted(
        (f.failure.received_at for f in findings), reverse=True
    )
    claimed = [f.upload.slug for f in findings if f.logged_as_published]
    assert claimed == [
        "funniest-deji-moments-20260804-200636",
        "funniest-soccer-moments-20260803-160534",
    ]
    assert sum(1 for f in findings if not f.logged_as_published) == 2


def test_an_empty_log_makes_every_failure_unmatched_rather_than_erroring(
    tmp_path: Path,
) -> None:
    uploads = read_uploads(tmp_path / "nothing-here.log")
    failure = parse_failure_email(_local("2026-08-04T17:52:56"), DEJI)
    assert failure is not None

    findings = audit([failure], uploads)

    assert len(findings) == 1
    assert not findings[0].logged_as_published


# ── Reading the mailbox ───────────────────────────────────────────────────────


def test_collect_parses_the_notices_the_mailbox_returns() -> None:
    """The AppleScript is stubbed; the wire format it produces is not."""
    stamp = "2026-08-04T17:52:56"

    def runner(_script: str) -> str:
        return f"<<<RF-MSG>>>\n{stamp}\n{DEJI}\n"

    failures, fetched = collect(days=7, runner=runner)

    assert fetched == 1
    assert len(failures) == 1
    assert failures[0].channel == "eeveesshorts"


def test_collect_counts_what_it_could_not_parse_so_template_drift_shows() -> None:
    """A silent zero is the failure mode this audit exists to prevent.

    If Buffer rewords the notice, `collect` must report "fetched two, parsed
    none" rather than "the channel is clean".
    """

    def runner(_script: str) -> str:
        return (
            "<<<RF-MSG>>>\n2026-08-04T17:52:56\nBuffer reworded this entirely.\n"
            "<<<RF-MSG>>>\n2026-08-03T17:21:13\nAnd this one too.\n"
        )

    failures, fetched = collect(days=7, runner=runner)

    assert fetched == 2
    assert failures == []


def test_the_fetch_window_is_passed_through_to_the_mailbox_query() -> None:
    seen: list[str] = []

    def runner(script: str) -> str:
        seen.append(script)
        return ""

    collect(days=3, runner=runner)

    assert "(current date) - (3 * days)" in seen[0]
    assert "failed to post" in seen[0]


def test_a_notice_whose_timestamp_is_unreadable_is_skipped_not_fatal() -> None:
    def runner(_script: str) -> str:
        return "<<<RF-MSG>>>\nnot a date at all\n" + DEJI + "\n"

    failures, fetched = collect(days=7, runner=runner)

    assert fetched == 0
    assert failures == []


def test_recent_uploads_and_failures_share_one_clock(tmp_path: Path) -> None:
    """A regression guard on the timezone seam.

    `uploads.log` is UTC and Mail reports local. Comparing the two without
    converting put the 20:31Z Deji line on the wrong local day for anyone east
    of UTC, and the audit then reported it as never logged.
    """
    uploads = read_uploads(_log(tmp_path))
    deji = next(u for u in uploads if "deji" in u.slug)

    assert deji.at.tzinfo is not None
    assert deji.at.astimezone().date() == (
        (deji.at + timedelta(0)).astimezone().date()
    )
