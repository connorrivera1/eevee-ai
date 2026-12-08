from __future__ import annotations

import json
import sys
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path
from unittest import mock
from zoneinfo import ZoneInfo

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf.autonomy import (
    MAX_SLOT_ATTEMPTS,
    RETRY_BACKOFF_MINUTES,
    AutonomyError,
    AutonomyStateStore,
    CorruptStateError,
    InvalidTransitionError,
    NoEligibleTopicError,
    ScheduleConfigurationError,
    SchedulePolicy,
    choose_topic,
    retry_backoff_minutes,
    schedule_for_date,
)

NEW_YORK = ZoneInfo("America/New_York")
TOPICS = [f"Funny Topic {index:02d}" for index in range(40)]


def local_instant(day: date, hour: int, minute: int = 0) -> datetime:
    return datetime.combine(day, time(hour, minute), tzinfo=NEW_YORK)


@pytest.mark.parametrize(
    "day",
    [
        date(2026, 3, 8),  # spring-forward date
        date(2026, 7, 25),
        date(2026, 11, 1),  # fall-back date
    ],
)
def test_schedule_is_deterministic_local_and_three_to_four_hours_apart(
    day: date,
) -> None:
    first = schedule_for_date(day)
    second = schedule_for_date(day)

    assert first == second
    assert len(first) in {2, 3}
    assert all(value.tzinfo is not None for value in first)
    assert all(value.astimezone(NEW_YORK).date() == day for value in first)
    assert all(
        time(9, 0) <= value.astimezone(NEW_YORK).time().replace(tzinfo=None)
        <= time(20, 0)
        for value in first
    )
    for index in range(1, len(first)):
        previous, current = first[index - 1], first[index]
        elapsed = (
            current.astimezone(timezone.utc)
            - previous.astimezone(timezone.utc)
        ).total_seconds() / 3600
        assert 3 <= elapsed <= 4


def test_configurable_window_is_honoured() -> None:
    policy = SchedulePolicy(window_start=time(8, 15), window_end=time(18, 30))
    slots = schedule_for_date(date(2026, 7, 25), policy)

    assert all(
        time(8, 15) <= slot.astimezone(NEW_YORK).time().replace(tzinfo=None)
        <= time(18, 30)
        for slot in slots
    )


def test_impossible_window_is_rejected_without_relaxing_spacing() -> None:
    policy = SchedulePolicy(
        window_start=time(9, 0),
        window_end=time(12, 0),
        minimum_posts=3,
        maximum_posts=3,
    )

    with pytest.raises(ScheduleConfigurationError, match="cannot fit"):
        schedule_for_date(date(2026, 7, 25), policy)


def test_the_docket_rotates_in_configured_order_and_starts_over() -> None:
    """Connor's docket, walked in HIS order, wrapping at the end.

    This replaces a seven-day cooldown test. The cooldown was the anti-repeat
    rule while a topic was hashed out of a pool; on 2026-08-11 Connor replaced
    that with a fixed list dictated by name AND position — "we rotate these
    creators and these creators only" — and, on the pace: "If TikTok only has
    six posts a day, then you deal with the first six, and then the next six,
    and then the next six after that, and then it restarts."

    The cycle is a stronger guarantee than the cooldown it replaces: a name
    cannot return until every other name has gone. Twelve names at six a day is
    a two-day cycle, which a seven-day floor made arithmetically impossible.
    """

    docket = [
        "Funniest CoryxKenshin Moments",
        "Funniest Stackswopo Moments",
        "Funniest IShowSpeed Moments",
        "Funniest Kai Cenat Moments",
        "Funniest Duke Dennis Moments",
        "Funniest Fanum Moments",
        "Funniest Druski Moments",
        "Funniest Jynxzi Moments",
        "Funniest Caseoh Moments",
        "Funniest JiDion Moments",
        "Funniest Sketch Moments",
        "Funniest KSI Moments",
    ]
    policy = SchedulePolicy(
        minimum_posts=6,
        maximum_posts=6,
        minimum_spacing_minutes=240,
        maximum_spacing_minutes=240,
        topic_cooldown_days=1,
    )

    history: dict[str, date] = {}
    day = date(2026, 8, 12)
    days: list[list[str]] = []
    for _ in range(3):
        picks = []
        for _ in range(6):
            topic = choose_topic(day, docket, history, policy)
            picks.append(topic)
            history[topic] = day
        days.append(picks)
        day += timedelta(days=1)

    assert days[0] == docket[:6], "day one is the first six, in his order"
    assert days[1] == docket[6:], "day two is the next six"
    assert days[2] == docket[:6], "then it restarts"


def test_the_docket_is_never_reordered_alphabetically() -> None:
    """His order is the whole point; sorting silently replaced it.

    `_normalise_topics` sorted, which was harmless while position meant
    nothing. Once the rotation walked the list, sorting turned
    CoryxKenshin -> Stackswopo -> IShowSpeed into
    Caseoh -> CoryxKenshin -> Druski.
    """

    docket = ["Zeta Topic", "Alpha Topic", "Mid Topic"]
    assert choose_topic(date(2026, 8, 12), docket, {}) == "Zeta Topic"


def test_one_plan_and_one_topic_are_persisted_per_local_date(tmp_path: Path) -> None:
    state_path = tmp_path / "autonomy.json"
    store = AutonomyStateStore(state_path)
    day = date(2026, 7, 25)
    morning = local_instant(day, 8)

    first = store.ensure_daily_plan(TOPICS, now=morning)
    second = store.ensure_daily_plan(
        ["This later catalog must not replace today's topic"],
        now=morning + timedelta(hours=8),
    )
    next_day = store.ensure_daily_plan(
        TOPICS,
        now=morning + timedelta(days=1),
    )

    assert first == second
    assert next_day.topic != first.topic
    state = store.snapshot()
    assert sorted(state["plans"]) == ["2026-07-25", "2026-07-26"]
    assert len({plan["topic"] for plan in state["plans"].values()}) == 2


def test_claim_is_atomic_and_replayed_after_store_restart(tmp_path: Path) -> None:
    state_path = tmp_path / "autonomy.json"
    day = date(2026, 7, 25)
    store = AutonomyStateStore(state_path)
    plan = store.ensure_daily_plan(TOPICS, now=local_instant(day, 8))
    due_at = plan.slots[0].scheduled_for + timedelta(minutes=1)

    claim = store.claim_due_slot(claimant="friday-launchd", now=due_at)
    assert claim is not None
    assert claim.replayed is False

    restarted = AutonomyStateStore(state_path)
    replay = restarted.claim_due_slot(
        claimant="friday-launchd",
        now=due_at + timedelta(minutes=5),
    )
    assert replay is not None
    assert replay.claim_id == claim.claim_id
    assert replay.slot_id == claim.slot_id
    assert replay.replayed is True
    assert (
        restarted.claim_due_slot(claimant="other-worker", now=due_at) is None
    )


@pytest.mark.parametrize("terminal_status", ["blocked", "failed"])
def test_blocked_and_failed_reasons_never_mark_a_slot_posted(
    tmp_path: Path,
    terminal_status: str,
) -> None:
    store = AutonomyStateStore(tmp_path / f"{terminal_status}.json")
    day = date(2026, 7, 25)
    plan = store.ensure_daily_plan(TOPICS, now=local_instant(day, 8))
    claim = store.claim_due_slot(
        claimant="friday-launchd",
        now=plan.slots[0].scheduled_for + timedelta(minutes=1),
    )
    assert claim is not None
    reason = (
        "buffer_mcp_unavailable: no authenticated Buffer server was discovered"
    )

    if terminal_status == "blocked":
        outcome = store.mark_blocked(claim.claim_id, reason)
    else:
        outcome = store.mark_failed(claim.claim_id, reason)

    assert outcome.status == terminal_status
    assert outcome.reason == reason
    slot = store.snapshot()["plans"][day.isoformat()]["slots"][0]
    assert slot["status"] == terminal_status
    assert slot["resolution"] == {
        "kind": terminal_status,
        "reason": reason,
        "recorded_at": slot["resolution"]["recorded_at"],
    }
    assert "publication_id" not in slot["resolution"]


def test_posted_requires_external_publication_id_and_is_idempotent(
    tmp_path: Path,
) -> None:
    store = AutonomyStateStore(tmp_path / "posted.json")
    day = date(2026, 7, 25)
    plan = store.ensure_daily_plan(TOPICS, now=local_instant(day, 8))
    claim = store.claim_due_slot(
        claimant="friday-launchd",
        now=plan.slots[0].scheduled_for + timedelta(minutes=1),
    )
    assert claim is not None

    with pytest.raises(ValueError, match="publication_id"):
        store.mark_posted(claim.claim_id, "")
    posted = store.mark_posted(claim.claim_id, "buffer-update-123")
    replay = store.mark_posted(claim.claim_id, "buffer-update-123")

    assert posted.status == "posted"
    assert replay.publication_id == "buffer-update-123"
    with pytest.raises(InvalidTransitionError, match="already posted"):
        store.mark_posted(claim.claim_id, "different-update")


def test_corrupt_state_fails_closed_and_is_not_replaced(tmp_path: Path) -> None:
    state_path = tmp_path / "autonomy.json"
    corrupt = '{"schema_version": 1, "plans": '
    state_path.write_text(corrupt)
    store = AutonomyStateStore(state_path)

    with pytest.raises(CorruptStateError, match="valid autonomy state"):
        store.ensure_daily_plan(
            TOPICS,
            now=local_instant(date(2026, 7, 25), 8),
        )

    assert state_path.read_text() == corrupt


def test_atomic_replace_failure_preserves_last_valid_state(
    tmp_path: Path,
) -> None:
    state_path = tmp_path / "autonomy.json"
    store = AutonomyStateStore(state_path)
    day = date(2026, 7, 25)
    store.ensure_daily_plan(TOPICS, now=local_instant(day, 8))
    original = state_path.read_bytes()

    with mock.patch(
        "rf.autonomy.os.replace",
        side_effect=OSError("simulated interrupted replacement"),
    ), pytest.raises(AutonomyError, match="atomically save"):
        store.ensure_daily_plan(
            TOPICS,
            now=local_instant(day + timedelta(days=1), 8),
        )

    assert state_path.read_bytes() == original
    assert not list(tmp_path.glob(".autonomy.json.*.tmp"))


def test_semantically_invalid_state_fails_closed(tmp_path: Path) -> None:
    state_path = tmp_path / "autonomy.json"
    state_path.write_text(
        json.dumps(
            {
                "schema_version": 1,
                "plans": {
                    "2026-07-25": {
                        "local_date": "2026-07-25",
                        "timezone": "America/New_York",
                        "topic": "Unsafe invented success",
                        "created_at": "2026-07-25T12:00:00Z",
                        "slots": [
                            {
                                "slot_id": "2026-07-25#1",
                                "scheduled_for": "2026-07-25T09:00:00-04:00",
                                "status": "posted",
                                "topic": "Funniest Test Moments",
                                "claim": None,
                                "resolution": None,
                            },
                            {
                                "slot_id": "2026-07-25#2",
                                "scheduled_for": "2026-07-25T12:30:00-04:00",
                                "status": "planned",
                                "topic": "Funniest Test Moments",
                                "claim": None,
                                "resolution": None,
                            },
                        ],
                    }
                },
            }
        )
    )

    with pytest.raises(CorruptStateError, match="claim"):
        AutonomyStateStore(state_path).snapshot()


def test_the_roster_advances_one_creator_per_video_and_then_restarts(
    tmp_path: Path,
) -> None:
    """The owner, after seeing three of the same creator planned for one day:

    "One creator at different time schedules. An hour ago was Speed, next is
    Deji, next should be like Kai Cenat or something. Then tomorrow it
    continues down the chain."

    A day-based cooldown could not express that. With three videos a day and
    nineteen creators, a nineteen-day cooldown starves after two days and a
    seven-day one repeats people while others wait. The rotation is keyed on
    how many videos have been planned, so it walks the list once and wraps.
    """
    from rf.autonomy import SchedulePolicy, build_daily_plan

    roster = [f"Funniest Creator {n:02d} Moments" for n in range(1, 6)]
    policy = SchedulePolicy(
        minimum_posts=3,
        maximum_posts=3,
        minimum_spacing_minutes=180,
        maximum_spacing_minutes=180,
        window_start=time(15, 30),
        window_end=time(21, 30),
    )

    start = date(2026, 8, 4)
    history: dict[str, date] = {}
    seen: list[str] = []
    for offset in range(4):
        day = start + timedelta(days=offset)
        plan = build_daily_plan(
            day, roster, history, policy=policy, videos_before=offset * 3
        )
        # Every video in a day is a different creator.
        topics = [slot.topic for slot in plan.slots]
        assert len(set(topics)) == len(topics), topics
        seen.extend(topics)
        for topic in topics:
            history[topic.casefold()] = day

    # Twelve videos over five creators: the list is walked in order and wraps,
    # rather than a creator being skipped or repeated inside one pass.
    assert seen[:5] == roster, seen
    assert seen[5:10] == roster, seen
    assert len(seen) == 12


def test_his_every_three_hours_cadence_is_a_valid_schedule() -> None:
    """Eight slots, three hours apart, is configuration — not corruption.

    His order, 2026-08-05: "Every 3 hours, upload a new video. Yes, I'm
    sure." The count had been frozen at two-or-three in two places (the
    policy and the plan validator), so raising the cadence made the worker
    refuse every tick with config_invalid and nothing ran at all. Spacing is
    what protects the channel and it still binds.
    """
    from rf.autonomy import MAX_DAILY_POSTS, SchedulePolicy

    policy = SchedulePolicy(
        minimum_posts=MAX_DAILY_POSTS,
        maximum_posts=MAX_DAILY_POSTS,
        minimum_spacing_minutes=180,
        maximum_spacing_minutes=180,
        window_start=time(0, 30),
        window_end=time(23, 30),
        topic_cooldown_days=7,
    )
    assert policy.maximum_posts == 8


# ── The topic roster he has re-fixed by hand four times ───────────────────


def test_default_topics_name_people_and_never_the_rejected_set() -> None:
    """The fallback roster must be the thing he actually wants.

    `_default_config` writes `list(DEFAULT_TOPICS)` whenever it seeds a config,
    which happens any time the state directory is missing or unreadable. That
    is not a rare path on this machine: the backup sitting beside his live
    config, `config.json.bak`, IS the old generic default list verbatim — so a
    reseed had already overwritten his curated roster at least once, and every
    hand-fix he made survived only until the next one.

    His instruction, 2026-08-05: "The ONLY media she should be publishing from
    here on out are the videos of Funniest (insert popular streamer here)
    moments. None of these extra bullshit of 'Funniest Crowd Moments'."
    """
    from rf.autonomy_worker import DEFAULT_TOPICS, REJECTED_TOPICS, SMALLER_NAMES

    assert DEFAULT_TOPICS, "an empty roster would make the worker pick nothing"

    # Every default is a named-streamer topic in his exact house format.
    for topic in DEFAULT_TOPICS:
        assert topic.startswith("Funniest "), topic
        assert topic.endswith(" Moments"), topic

    # And not one of the twenty he ruled out. This is the assertion that turns
    # the fifth recurrence into a failing test instead of a published video.
    overlap = set(DEFAULT_TOPICS) & set(REJECTED_TOPICS)
    assert not overlap, f"rejected topics are back in the default roster: {sorted(overlap)}"

    # The generic shapes specifically, by name, because they are the ones that
    # keep coming back wearing the right format.
    for banned in ("Crowd", "Soccer", "Mascot", "Referee", "Halftime", "Sideline"):
        assert not any(banned in topic for topic in DEFAULT_TOPICS), banned

    # Nor the smaller names. His second correction: "Only popular
    # streamers/youtubers. Literally the big names... They keep viewers." A
    # named streamer nobody searches for fails for the same reason a crowd shot
    # does, so the roster is gated on audience, not on being a person.
    small = set(DEFAULT_TOPICS) & set(SMALLER_NAMES)
    assert not small, f"smaller names are back in the roster: {sorted(small)}"

    # The five he named by hand are all present, spelled his way.
    for great in ("Kai Cenat", "IShowSpeed", "Jidion", "CoryxKenshin", "Lacy"):
        assert any(great in topic for topic in DEFAULT_TOPICS), f"{great} is missing"


# ── Retry until posted ────────────────────────────────────────────────────────
#
# The owner, 2026-08-09: "If something fails, DON'T SKIP THE FREAKING TIME SLOT
# TO POST A VIDEO. I don't know who taught anyone this, but I never said that.
# You diagnose, fix, and you try again until that video is posted."


def _claimed_slot(store: AutonomyStateStore, day: date, *, at=None):
    """One claimed slot, ready to be failed."""
    plan = store.ensure_daily_plan(TOPICS, now=local_instant(day, 8))
    when = at or plan.slots[0].scheduled_for + timedelta(minutes=1)
    claim = store.claim_due_slot(claimant="friday-launchd", now=when)
    assert claim is not None
    return plan, claim, when


def test_a_failed_attempt_parks_the_slot_instead_of_retiring_it(
    tmp_path: Path,
) -> None:
    """The single behaviour this whole change exists for.

    `mark_failed` is terminal — `"failed"` is a terminal status and
    `claim_due_slot` only ever looks at `"planned"` slots — so one bad attempt
    used to retire that time slot for the day.
    """
    store = AutonomyStateStore(tmp_path / "retry.json")
    day = date(2026, 7, 25)
    _plan, claim, when = _claimed_slot(store, day)

    attempt = store.record_failed_attempt(
        claim.claim_id,
        "automatic_private_draft_failed: the clip download returned 403",
        at=when,
    )

    assert attempt.retrying is True
    assert attempt.attempt == 1
    assert attempt.escalation is None
    assert attempt.next_attempt_at == when + timedelta(minutes=5)

    slot = store.snapshot()["plans"][day.isoformat()]["slots"][0]
    assert slot["status"] == "planned"
    assert slot["claim"] is None
    assert slot["resolution"] is None
    assert [record["reason"] for record in slot["attempts"]] == [
        "automatic_private_draft_failed: the clip download returned 403"
    ]


def test_the_backoff_actually_holds_the_slot_shut(tmp_path: Path) -> None:
    """Otherwise "try again" is a tick-rate loop that re-sources every time."""
    store = AutonomyStateStore(tmp_path / "backoff.json")
    day = date(2026, 7, 25)
    _plan, claim, when = _claimed_slot(store, day)
    store.record_failed_attempt(claim.claim_id, "transient failure", at=when)

    too_early = store.claim_due_slot(
        claimant="friday-launchd",
        now=when + timedelta(minutes=4),
    )
    on_time = store.claim_due_slot(
        claimant="friday-launchd",
        now=when + timedelta(minutes=5),
    )

    assert too_early is None
    assert on_time is not None
    assert on_time.slot_id == claim.slot_id
    # A fresh claim id, because the old one is Buffer's idempotency key: reusing
    # it would let the retry be deduplicated against the attempt that failed.
    assert on_time.claim_id != claim.claim_id
    assert on_time.replayed is False


def test_the_backoff_is_five_fifteen_fortyfive_and_then_caps(
    tmp_path: Path,
) -> None:
    store = AutonomyStateStore(tmp_path / "growth.json")
    day = date(2026, 7, 25)
    plan, claim, when = _claimed_slot(store, day)

    waits = []
    for _ in range(MAX_SLOT_ATTEMPTS - 1):
        attempt = store.record_failed_attempt(claim.claim_id, "still broken", at=when)
        assert attempt.retrying is True
        waits.append(attempt.next_attempt_at - when)
        when = attempt.next_attempt_at
        claim = store.claim_due_slot(claimant="friday-launchd", now=when)
        assert claim is not None

    assert waits == [timedelta(minutes=minutes) for minutes in (5, 15, 45, 45)]
    assert retry_backoff_minutes(99) == RETRY_BACKOFF_MINUTES[-1]
    # Every retry fits inside the three-hour gap to the next slot, so a
    # struggling slot never eats into its successor's time.
    assert (
        sum(waits, timedelta())
        < plan.slots[1].scheduled_for - plan.slots[0].scheduled_for
    )


def test_the_last_attempt_escalates_loudly_instead_of_retrying_forever(
    tmp_path: Path,
) -> None:
    """"Never give up" and "never retry forever silently" are both true."""
    store = AutonomyStateStore(tmp_path / "escalate.json")
    day = date(2026, 7, 25)
    _plan, claim, when = _claimed_slot(store, day)

    attempt = None
    for _ in range(MAX_SLOT_ATTEMPTS):
        attempt = store.record_failed_attempt(
            claim.claim_id,
            "automatic_private_draft_failed: sourcing found nothing usable",
            at=when,
        )
        if not attempt.retrying:
            break
        when = attempt.next_attempt_at
        claim = store.claim_due_slot(claimant="friday-launchd", now=when)
        assert claim is not None

    assert attempt is not None
    assert attempt.attempt == MAX_SLOT_ATTEMPTS
    assert attempt.retrying is False
    assert attempt.next_attempt_at is None
    assert attempt.escalation.startswith("retries_exhausted:")
    assert "ESCALATE TO A HUMAN" in attempt.escalation
    # The diagnosis survives the escalation; the escalation only says it stopped.
    assert "sourcing found nothing usable" in attempt.escalation

    slot = store.snapshot()["plans"][day.isoformat()]["slots"][0]
    assert slot["status"] == "failed"
    assert slot["next_attempt_at"] is None
    assert len(slot["attempts"]) == MAX_SLOT_ATTEMPTS
    assert (
        store.claim_due_slot(
            claimant="friday-launchd",
            now=when + timedelta(hours=1),
        )
        is None
    )


def test_a_retry_that_would_land_tomorrow_escalates_tonight(
    tmp_path: Path,
) -> None:
    """Parking a slot until 00:20 is abandoning it without saying so."""
    store = AutonomyStateStore(tmp_path / "rollover.json")
    day = date(2026, 7, 25)
    store.ensure_daily_plan(TOPICS, now=local_instant(day, 8))
    # Two minutes before midnight, long after every slot's own time: even the
    # shortest backoff lands on tomorrow.
    midnight_ish = local_instant(day, 23, 58)
    claim = store.claim_due_slot(claimant="friday-launchd", now=midnight_ish)
    assert claim is not None

    attempt = store.record_failed_attempt(
        claim.claim_id,
        "buffer_not_ready: Buffer lost authorization",
        at=midnight_ish,
    )

    assert attempt.retrying is False
    assert attempt.attempt == 1
    assert attempt.escalation.startswith("retry_day_rolled_over:")
    assert "ESCALATE TO A HUMAN" in attempt.escalation


def test_recording_the_same_failed_attempt_twice_is_idempotent(
    tmp_path: Path,
) -> None:
    """A worker that died between the state write and its own bookkeeping must
    not be able to spend a second attempt on one failure."""
    store = AutonomyStateStore(tmp_path / "idempotent.json")
    day = date(2026, 7, 25)
    _plan, claim, when = _claimed_slot(store, day)

    first = store.record_failed_attempt(claim.claim_id, "one failure", at=when)
    replay = store.record_failed_attempt(claim.claim_id, "one failure", at=when)

    assert replay.attempt == first.attempt == 1
    assert replay.next_attempt_at == first.next_attempt_at
    slot = store.snapshot()["plans"][day.isoformat()]["slots"][0]
    assert len(slot["attempts"]) == 1


def test_a_failed_attempt_needs_an_active_claim(tmp_path: Path) -> None:
    store = AutonomyStateStore(tmp_path / "inactive.json")
    day = date(2026, 7, 25)
    _plan, claim, when = _claimed_slot(store, day)
    store.mark_posted(claim.claim_id, "buffer-update-123", at=when)

    with pytest.raises(InvalidTransitionError, match="not active"):
        store.record_failed_attempt(claim.claim_id, "too late", at=when)
    with pytest.raises(InvalidTransitionError, match="unknown claim id"):
        store.record_failed_attempt("no-such-claim", "nothing to fail", at=when)


def test_state_written_before_retries_existed_still_loads(tmp_path: Path) -> None:
    """The live state file has no `attempts` key on any slot.

    Reading its absence as corruption would raise `CorruptStateError` on the
    first tick after deploy, and `daily_plan_unavailable` stops the whole
    channel — a worse outage than the bug being fixed.
    """
    state_path = tmp_path / "legacy.json"
    store = AutonomyStateStore(state_path)
    day = date(2026, 7, 25)
    store.ensure_daily_plan(TOPICS, now=local_instant(day, 8))

    legacy = json.loads(state_path.read_text())
    for slot in legacy["plans"][day.isoformat()]["slots"]:
        del slot["attempts"]
        del slot["next_attempt_at"]
    state_path.write_text(json.dumps(legacy))

    plan = AutonomyStateStore(state_path).daily_plan(now=local_instant(day, 9))
    assert plan is not None
    assert all(slot.attempts == 0 for slot in plan.slots)
    assert all(slot.next_attempt_at is None for slot in plan.slots)


def test_a_parked_retry_cannot_carry_a_claim_or_a_resolution(
    tmp_path: Path,
) -> None:
    """`next_attempt_at` is a floor under a planned slot and nothing else."""
    state_path = tmp_path / "invalid.json"
    store = AutonomyStateStore(state_path)
    day = date(2026, 7, 25)
    _plan, claim, when = _claimed_slot(store, day)
    store.record_failed_attempt(claim.claim_id, "transient", at=when)

    stored = json.loads(state_path.read_text())
    slot = stored["plans"][day.isoformat()]["slots"][0]
    slot["status"] = "blocked"
    state_path.write_text(json.dumps(stored))

    with pytest.raises(CorruptStateError, match="next_attempt_at"):
        AutonomyStateStore(state_path).snapshot()
