"""Deterministic, durable scheduling state for RankForge autonomy.

This module deliberately does not source, render, approve, or publish media.
It answers the narrower questions a long-running worker needs to answer:

* What is today's one topic and its two-or-three posting slots?
* Is a slot due, and has another process already claimed it?
* Did the claimed attempt post, fail, or stop at a safety gate?

Every state transition is performed while holding an advisory file lock and is
committed with an atomic replacement.  A corrupt or incompatible state file is
never treated as an empty state.
"""

from __future__ import annotations

import fcntl
import hashlib
import json
import os
import tempfile
import uuid
from collections.abc import Iterator, Mapping, Sequence
from contextlib import contextmanager
from copy import deepcopy
from dataclasses import dataclass
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

DEFAULT_TIMEZONE = "America/New_York"
STATE_SCHEMA_VERSION = 1
_VALID_STATUSES = frozenset({"planned", "claimed", "blocked", "failed", "posted"})
_TERMINAL_STATUSES = frozenset({"blocked", "failed", "posted"})
_MAX_STATE_BYTES = 2 * 1024 * 1024
_MAX_TOPIC_LENGTH = 160
_MAX_REASON_LENGTH = 2_000
_MAX_PUBLICATION_ID_LENGTH = 512


class AutonomyError(RuntimeError):
    """Base exception for autonomy planning and persistence failures."""


class ScheduleConfigurationError(AutonomyError):
    """The requested schedule cannot satisfy its declared constraints."""


class NoEligibleTopicError(AutonomyError):
    """Every supplied topic is still inside the no-reuse window."""


class CorruptStateError(AutonomyError):
    """Durable state is unreadable, invalid, or from an unknown schema."""


class InvalidTransitionError(AutonomyError):
    """A caller attempted to mutate a slot from an incompatible state."""


# The shortest gap before a topic may come round again.
#
# The owner: "it should not repeat topics until a week after that topic has
# been chosen." This was 30, chosen when nothing was shipping and the worry was
# looking repetitive — but a thirty-day floor needs thirty distinct topics in
# hand before the first may repeat, which is a bar the picker stalled on.
#
# A returning topic still cannot reuse its old clips: `_load_source_history` in
# `sourcing` keeps that promise separately, and durably.
# How long yesterday's last slot stays claimable after its day ends.
#
# Shorter than a cadence gap on purpose: a straggler must never compete with
# today's own first slot for the same airtime. Three hours covers the observed
# drift (~5 minutes a slot, plus whatever a manual post or a refusal adds) with
# room to spare, and stops well short of becoming a carry-forward.
GRACE_HOURS_AFTER_DAY_END = 3

# One, not seven, since 2026-08-11.
#
# The cooldown was the anti-repeat rule while topics were CHOSEN from a pool.
# Connor replaced that with a fixed docket he dictated by name and order —
# CoryxKenshin, Stackswopo, IShowSpeed, Kai Cenat, Duke Dennis, Fanum, Druski,
# Jynxzi, Caseoh, JiDion, Sketch, KSI — walked top to bottom and started over at
# the end. The cycle IS the anti-repeat rule now, and it is a stronger one: a
# name cannot return until every other name has gone.
#
# Twelve names at six posts a day is a two-day cycle, so a seven-day floor makes
# his docket arithmetically impossible — it rejected the config outright. The
# floor stays non-zero so a topic still cannot repeat inside a single day.
MIN_TOPIC_COOLDOWN_DAYS = 1
# A day holds eight three-hour slots; the floor keeps a channel from silently
# becoming a one-post-a-day channel through a typo.
MIN_DAILY_POSTS = 2
MAX_DAILY_POSTS = 8

# A failed attempt is not a lost slot.
#
# The owner, 2026-08-09: "If something fails, DON'T SKIP THE FREAKING TIME SLOT
# TO POST A VIDEO. I don't know who taught anyone this, but I never said that.
# You diagnose, fix, and you try again until that video is posted."
#
# So a failure parks the slot instead of killing it: the attempt is appended to
# the slot's `attempts` list, the slot returns to `planned`, and `next_attempt_at`
# holds it shut until the backoff has elapsed. `claim_due_slot` will not hand it
# out before then, so "try again" cannot become a tight loop that spends a
# download and a render every fifteen seconds.
#
# The backoff is deliberately short at the front — most of last week's failures
# were transient and a five-minute retry would have posted the video — and caps
# at forty-five minutes so a slot still gets its five tries inside the three-hour
# gap before the next one is even due.
RETRY_BACKOFF_MINUTES: tuple[int, ...] = (5, 15, 45)
# The bound. Never retry forever silently: past this the slot goes terminally
# `failed` with an escalation reason a human is meant to read.
MAX_SLOT_ATTEMPTS = 5


def retry_backoff_minutes(attempt: int) -> int:
    """Minutes to wait before attempt ``attempt + 1``, capped at the last step."""

    if attempt < 1:
        raise ValueError("attempt numbers start at 1")
    return RETRY_BACKOFF_MINUTES[min(attempt, len(RETRY_BACKOFF_MINUTES)) - 1]


@dataclass(frozen=True)
class SchedulePolicy:
    """Configuration for a deterministic local-day schedule.

    The default window is intentionally daytime-only.  The post-count bounds
    run from MIN_DAILY_POSTS to MAX_DAILY_POSTS — a day holds eight three-hour
    slots, which is the owner's standing cadence as of 2026-08-05 ("every 3
    hours, upload a new video").  What guards the channel is SPACING, not the
    count: the strike came from three posts inside seventy minutes, and the
    spacing bound below plus `require_publish_spacing` at delivery are what
    prevent that.
    """

    timezone_name: str = DEFAULT_TIMEZONE
    window_start: time = time(9, 0)
    window_end: time = time(20, 0)
    minimum_posts: int = 2
    maximum_posts: int = 3
    minimum_spacing_minutes: int = 180
    maximum_spacing_minutes: int = 240
    topic_cooldown_days: int = MIN_TOPIC_COOLDOWN_DAYS
    deterministic_seed: str = "friday-rankforge-autonomy-v1"
    # Per-channel spacing floors, as (channel_id, minutes) pairs.
    #
    # One shared number could not describe the real constraint. On 2026-08-08
    # and 2026-08-10 TikTok blocked three posts outright as "potential spam"
    # (marlon, jynxzi, kai-cenat) at eight posts a day, while YouTube took the
    # same eight without complaint. A single global floor forces a choice
    # between throttling the channel that is fine and getting flagged on the
    # one that is not.
    #
    # Owner's decision, 2026-08-11: TikTok to four a day, YouTube stays at
    # eight. So the floor became per-destination, and the global value remains
    # the default for any channel without an override.
    channel_spacing_minutes: tuple[tuple[str, int], ...] = ()

    def spacing_minutes_for(self, channel_id: str) -> int:
        """The cadence floor this destination is actually held to."""

        for candidate, minutes in self.channel_spacing_minutes:
            if candidate == channel_id:
                return minutes
        return self.minimum_spacing_minutes

    def __post_init__(self) -> None:
        try:
            ZoneInfo(self.timezone_name)
        except (ZoneInfoNotFoundError, ValueError) as error:
            raise ScheduleConfigurationError(
                f"unknown timezone: {self.timezone_name!r}"
            ) from error
        if self.window_start.tzinfo is not None or self.window_end.tzinfo is not None:
            raise ScheduleConfigurationError("schedule window times must be naive")
        if any(
            value.second or value.microsecond
            for value in (self.window_start, self.window_end)
        ):
            raise ScheduleConfigurationError(
                "schedule window must use whole-minute boundaries"
            )
        if self.window_start >= self.window_end:
            raise ScheduleConfigurationError(
                "schedule window must start and end on the same local date"
            )
        # The owner's cadence, 2026-08-05: "Every 3 hours, upload a new video.
        # Yes, I'm sure." The old {2,3} literal encoded his PREVIOUS order
        # (three a day) as a law of the pipeline, so raising the cadence made
        # the whole worker refuse with config_invalid and no slot ran at all.
        # What actually protects the channel is spacing — the strike came from
        # three posts inside seventy minutes, not from the count — and that is
        # enforced separately below and again at delivery.
        if (
            not (MIN_DAILY_POSTS <= self.minimum_posts <= MAX_DAILY_POSTS)
            or not (MIN_DAILY_POSTS <= self.maximum_posts <= MAX_DAILY_POSTS)
            or self.minimum_posts > self.maximum_posts
        ):
            raise ScheduleConfigurationError(
                "daily post count must fall between "
                f"{MIN_DAILY_POSTS} and {MAX_DAILY_POSTS} slots"
            )
        if not 180 <= self.minimum_spacing_minutes <= 240:
            raise ScheduleConfigurationError(
                "minimum spacing must be between 180 and 240 minutes"
            )
        if not 180 <= self.maximum_spacing_minutes <= 240:
            raise ScheduleConfigurationError(
                "maximum spacing must be between 180 and 240 minutes"
            )
        if self.minimum_spacing_minutes > self.maximum_spacing_minutes:
            raise ScheduleConfigurationError(
                "minimum spacing cannot exceed maximum spacing"
            )
        seen: set[str] = set()
        for channel_id, minutes in self.channel_spacing_minutes:
            if not isinstance(channel_id, str) or not channel_id.strip():
                raise ScheduleConfigurationError(
                    "channel spacing needs a non-empty channel id"
                )
            if channel_id in seen:
                raise ScheduleConfigurationError(
                    f"channel spacing repeats channel {channel_id}"
                )
            seen.add(channel_id)
            if isinstance(minutes, bool) or not isinstance(minutes, int):
                raise ScheduleConfigurationError(
                    "channel spacing minutes must be an integer"
                )
            # An override may only ever be STRICTER than the global floor.
            # A per-channel value that loosened it would quietly reintroduce
            # the close-posting that earned the community-guidelines strike,
            # from a config key rather than from code.
            if minutes < self.minimum_spacing_minutes:
                raise ScheduleConfigurationError(
                    f"channel {channel_id} spacing {minutes} is looser than the "
                    f"global floor of {self.minimum_spacing_minutes} minutes"
                )
            if minutes > 1440:
                raise ScheduleConfigurationError(
                    f"channel {channel_id} spacing exceeds a day"
                )
        # Seven, not thirty.
        #
        # Thirty was chosen when nothing was shipping and the worry was looking
        # repetitive. The owner's instruction is the opposite: publish daily,
        # and "it should not repeat topics until a week after that topic has
        # been chosen". A thirty-day floor needs thirty distinct topics in hand
        # before the first one may come round again, which is a bar the picker
        # could not clear and a reason for it to stall.
        #
        # The floor stays non-zero because a topic repeated on consecutive days
        # is the thing the cooldown exists to prevent, and because the clip
        # history — see `_load_source_history` — guarantees a returning topic
        # gets different clips regardless.
        if self.topic_cooldown_days < MIN_TOPIC_COOLDOWN_DAYS:
            raise ScheduleConfigurationError(
                f"topic cooldown must be at least "
                f"{MIN_TOPIC_COOLDOWN_DAYS} days"
            )
        if not self.deterministic_seed.strip():
            raise ScheduleConfigurationError("deterministic seed cannot be empty")


DEFAULT_POLICY = SchedulePolicy()


@dataclass(frozen=True)
class ScheduledSlot:
    slot_id: str
    scheduled_for: datetime
    status: str
    # The creator this ONE video is about.
    #
    # It used to live on the plan, so all three of a day's videos were the same
    # person — "three Dejis in an evening", which is not a channel. The owner:
    # "One creator at different time schedules. An hour ago was Speed, next is
    # Deji, next should be like Kai Cenat... It's not one creator with three
    # videos of that creator per day."
    topic: str = ""
    # How many attempts this slot has already spent and failed.
    attempts: int = 0
    # The earliest this slot may be claimed again after a failed attempt.
    # ``None`` on a slot that has never failed, which is every slot in a fresh
    # plan and every slot written before retries existed.
    next_attempt_at: datetime | None = None


@dataclass(frozen=True)
class DailyPlan:
    local_date: date
    timezone_name: str
    topic: str
    created_at: datetime
    slots: tuple[ScheduledSlot, ...]


@dataclass(frozen=True)
class SlotClaim:
    slot_id: str
    local_date: date
    topic: str
    scheduled_for: datetime
    claim_id: str
    claimant: str
    claimed_at: datetime
    replayed: bool


@dataclass(frozen=True)
class SlotAttempt:
    """What one failed attempt did to its slot: park and retry, or escalate."""

    slot_id: str
    claim_id: str
    attempt: int
    reason: str
    recorded_at: datetime
    # True while the slot is still going to be tried again.
    retrying: bool
    # When the retry becomes claimable; ``None`` once the slot has escalated.
    next_attempt_at: datetime | None
    # The loud sentence a human is meant to read; ``None`` while retrying.
    escalation: str | None = None


@dataclass(frozen=True)
class SlotOutcome:
    slot_id: str
    claim_id: str
    status: str
    recorded_at: datetime
    reason: str | None = None
    publication_id: str | None = None


def _stable_number(*parts: object) -> int:
    material = "\x1f".join(str(part) for part in parts).encode("utf-8")
    return int.from_bytes(hashlib.sha256(material).digest(), "big")


def _require_aware(value: datetime, field: str) -> datetime:
    if value.tzinfo is None or value.utcoffset() is None:
        raise ValueError(f"{field} must be timezone-aware")
    return value


def _now_utc() -> datetime:
    return datetime.now(timezone.utc)


def _utc_iso(value: datetime) -> str:
    aware = _require_aware(value, "datetime")
    return (
        aware.astimezone(timezone.utc)
        .isoformat(timespec="seconds")
        .replace("+00:00", "Z")
    )


def _parse_instant(value: object, field: str) -> datetime:
    if not isinstance(value, str) or not value:
        raise CorruptStateError(f"{field} must be a non-empty ISO datetime")
    candidate = value[:-1] + "+00:00" if value.endswith("Z") else value
    try:
        parsed = datetime.fromisoformat(candidate)
    except ValueError as error:
        raise CorruptStateError(f"{field} is not a valid ISO datetime") from error
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise CorruptStateError(f"{field} must include a UTC offset")
    return parsed


def _minute_of_day(value: time) -> int:
    return value.hour * 60 + value.minute


def _inside_window(value: datetime, policy: SchedulePolicy) -> bool:
    minute = value.hour * 60 + value.minute
    return _minute_of_day(policy.window_start) <= minute <= _minute_of_day(
        policy.window_end
    )


def _valid_local_instants(
    local_date: date, minute_of_day: int, zone: ZoneInfo
) -> tuple[datetime, ...]:
    """Return the real instants represented by one wall-clock minute.

    A spring-forward gap returns no instants, an ordinary minute returns one,
    and an autumn overlap returns both folds.  Round-tripping through UTC keeps
    imaginary local times from entering a persisted plan.
    """

    naive = datetime.combine(
        local_date,
        time(hour=minute_of_day // 60, minute=minute_of_day % 60),
    )
    candidates: dict[datetime, datetime] = {}
    for fold in (0, 1):
        local = naive.replace(tzinfo=zone, fold=fold)
        utc = local.astimezone(timezone.utc)
        round_trip = utc.astimezone(zone)
        if round_trip.replace(tzinfo=None) == naive and round_trip.fold == fold:
            candidates[utc] = local
    return tuple(candidates[key] for key in sorted(candidates))


def schedule_for_date(
    local_date: date,
    policy: SchedulePolicy = DEFAULT_POLICY,
) -> tuple[datetime, ...]:
    """Build the deterministic two-or-three-slot schedule for ``local_date``.

    Gaps are measured as elapsed time rather than naive wall-clock subtraction,
    so an unusual window that crosses a daylight-saving transition cannot
    create a two-hour or five-hour real gap by accident.
    """

    count_range = policy.maximum_posts - policy.minimum_posts + 1
    count = policy.minimum_posts + (
        _stable_number(policy.deterministic_seed, local_date, "count") % count_range
    )
    gap_range = (
        policy.maximum_spacing_minutes - policy.minimum_spacing_minutes + 1
    )
    gaps = tuple(
        policy.minimum_spacing_minutes
        + (
            _stable_number(
                policy.deterministic_seed,
                local_date,
                "gap",
                index,
            )
            % gap_range
        )
        for index in range(count - 1)
    )

    zone = ZoneInfo(policy.timezone_name)
    start_minute = _minute_of_day(policy.window_start)
    end_minute = _minute_of_day(policy.window_end)
    candidates: list[tuple[datetime, ...]] = []
    for wall_minute in range(start_minute, end_minute + 1):
        for first in _valid_local_instants(local_date, wall_minute, zone):
            instants = [first]
            cursor = first.astimezone(timezone.utc)
            for gap in gaps:
                cursor += timedelta(minutes=gap)
                instants.append(cursor.astimezone(zone))
            if all(
                instant.date() == local_date and _inside_window(instant, policy)
                for instant in instants
            ):
                candidates.append(tuple(instants))

    if not candidates:
        raise ScheduleConfigurationError(
            "schedule window cannot fit the selected daily slots with "
            "three-to-four-hour elapsed spacing"
        )
    selected = _stable_number(
        policy.deterministic_seed,
        local_date,
        "start",
    ) % len(candidates)
    return candidates[selected]


def _normalise_topics(topics: Sequence[str]) -> list[tuple[str, str]]:
    unique: dict[str, str] = {}
    for raw_topic in topics:
        if not isinstance(raw_topic, str):
            raise TypeError("topics must contain strings")
        topic = " ".join(raw_topic.split())
        if not topic:
            raise ValueError("topics cannot be empty")
        if len(topic) > _MAX_TOPIC_LENGTH:
            raise ValueError(
                f"topic exceeds {_MAX_TOPIC_LENGTH} characters: {topic[:32]!r}"
            )
        if any(not character.isprintable() for character in topic):
            raise ValueError("topics cannot contain control characters")
        unique.setdefault(topic.casefold(), topic)
    if not unique:
        raise NoEligibleTopicError("no topics were supplied")
    # CONFIGURED ORDER, not alphabetical.
    #
    # Sorting was harmless while a topic was hashed out of the pool — the order
    # of the list never meant anything. Since 2026-08-11 it means everything:
    # Connor dictated the docket by position and the rotation walks it, so
    # sorting silently replaced his sequence (CoryxKenshin, Stackswopo,
    # IShowSpeed, ...) with an alphabetical one (Caseoh, CoryxKenshin,
    # Druski, ...). `dict` preserves insertion order, so this is the config's
    # order verbatim.
    return list(unique.items())


def choose_topic(
    local_date: date,
    topics: Sequence[str],
    topic_history: Mapping[str, date],
    policy: SchedulePolicy = DEFAULT_POLICY,
) -> str:
    """Walk the docket in order and start over at the end.

    Connor dictated this list by name AND order on 2026-08-11 — CoryxKenshin,
    Stackswopo, IShowSpeed, Kai Cenat, Duke Dennis, Fanum, Druski, Jynxzi,
    Caseoh, JiDion, Sketch, KSI — and the order is the point: "we rotate these
    creators and these creators only, and now we make it in sync."

    So this is no longer a pick. The old version hashed the seed and date into
    an index over whatever happened to be eligible, which is deterministic but
    arbitrary — it could follow Kai Cenat with Kai Cenat's neighbour or with the
    far end of the list, and across a cooldown-shrunk `eligible` the position
    drifted. That is exactly the inconsistency he is describing.

    The rule now: find the most recently used name's position in the docket and
    take the next one, wrapping at the end. A name cannot return until every
    other name has gone, which is a stronger guarantee than the cooldown it
    replaces. A new name appended to the docket is reached on the next pass with
    no other change.
    """

    ordered = _normalise_topics(topics)
    if not ordered:
        raise NoEligibleTopicError("the docket is empty")

    # Where the rotation currently stands: the docket entry used most recently.
    # Ties break toward the LATER docket position so a day that already placed
    # several names advances past all of them rather than back to the first.
    newest_date: date | None = None
    newest_index: int | None = None
    for index, (canonical, _display) in enumerate(ordered):
        used_on = None
        for topic, when in topic_history.items():
            if topic.casefold() == canonical:
                used_on = when
                break
        if used_on is None:
            continue
        if newest_date is None or (used_on, index) >= (newest_date, newest_index or 0):
            newest_date, newest_index = used_on, index

    if newest_index is None:
        # Nothing has run yet: start at the top of his list.
        return ordered[0][1]

    start = (newest_index + 1) % len(ordered)
    # Skip anything already used inside the cooldown (same-day repeats), but
    # never leave the docket order to do it.
    for step in range(len(ordered)):
        index = (start + step) % len(ordered)
        canonical, display = ordered[index]
        used_on = next(
            (
                when
                for topic, when in topic_history.items()
                if topic.casefold() == canonical
            ),
            None,
        )
        if used_on is None or abs((local_date - used_on).days) >= (
            policy.topic_cooldown_days
        ):
            return display
    raise NoEligibleTopicError(
        "no topic is eligible: every docket entry was used within "
        f"{policy.topic_cooldown_days} days"
    )



def upcoming_topics(
    start: date,
    days: int,
    topics: Sequence[str],
    topic_history: Mapping[str, date],
    policy: SchedulePolicy = DEFAULT_POLICY,
) -> list[tuple[date, str]]:
    """What she will pick over the next `days`, without committing to any of it.

    # Why this can be known in advance

    `choose_topic` is deterministic: the same seed, date and history always
    produce the same answer. So the schedule is knowable before it is written —
    it simply was never surfaced, and the owner asked the reasonable question of
    what is on deck.

    This is a *forecast*, not a plan. Nothing is written and no slot is claimed,
    so today's real plan still wins. It will drift from reality if the topic
    list is edited or a day is skipped, and that is fine: it answers "roughly
    what is coming", which is the question.
    """
    forecast: list[tuple[date, str]] = []
    # A local copy, so a projected pick blocks the ones after it exactly as a
    # committed one would. Without this every day forecasts the same topic.
    history = dict(topic_history)
    for offset in range(days):
        day = start + timedelta(days=offset)
        try:
            topic = choose_topic(day, topics, history, policy)
        except NoEligibleTopicError:
            break
        forecast.append((day, topic))
        history[topic.casefold()] = day
    return forecast

def _due_slots(plan: dict, now_utc: datetime) -> list[dict]:
    """Slots in this plan that are ready to be claimed right now.

    Lifted out of `claim_due_slot` when the grace window arrived, so the
    due-ness rules are stated once and both the current day and yesterday's
    tail are judged by identical criteria.
    """
    return [
        slot
        for slot in plan["slots"]
        if slot["status"] == "planned"
        and _parse_instant(slot["scheduled_for"], "slot.scheduled_for").astimezone(
            timezone.utc
        )
        <= now_utc
        # A parked retry is planned but not yet due. Without this the backoff
        # would exist only in the record and "try again" would become a
        # tick-rate loop that re-sources and re-renders.
        and (
            not slot.get("next_attempt_at")
            or _parse_instant(
                slot["next_attempt_at"], "slot.next_attempt_at"
            ).astimezone(timezone.utc)
            <= now_utc
        )
    ]


def build_daily_plan(
    local_date: date,
    topics: Sequence[str],
    topic_history: Mapping[str, date],
    *,
    policy: SchedulePolicy = DEFAULT_POLICY,
    created_at: datetime | None = None,
    videos_before: int = 0,
) -> DailyPlan:
    """Purely construct a daily plan from inputs without reading or writing."""

    created = _require_aware(created_at or _now_utc(), "created_at")
    scheduled = schedule_for_date(local_date, policy)
    # Walk the roster one video at a time and wrap.
    #
    # `choose_topic` picks per DAY against a cooldown, which cannot express
    # "through the list, then start again" — with three videos a day and
    # nineteen creators a day-based cooldown either repeats people or starves.
    # A rotation keyed on how many videos have been planned before this one
    # cycles exactly once through the roster and restarts on its own, and the
    # clip history keeps the second pass off the first pass's footage.
    roster = [display for _canonical, display in _normalise_topics(topics)]
    if not roster:
        raise NoEligibleTopicError("no topics are configured")
    start = max(0, int(videos_before))
    slots = tuple(
        ScheduledSlot(
            slot_id=f"{local_date.isoformat()}#{index}",
            scheduled_for=instant,
            status="planned",
            topic=roster[(start + index - 1) % len(roster)],
        )
        for index, instant in enumerate(scheduled, start=1)
    )
    topic = slots[0].topic if slots else ""
    return DailyPlan(
        local_date=local_date,
        timezone_name=policy.timezone_name,
        topic=topic,
        created_at=created.astimezone(timezone.utc),
        slots=slots,
    )


def _plan_to_record(plan: DailyPlan) -> dict:
    return {
        "local_date": plan.local_date.isoformat(),
        "timezone": plan.timezone_name,
        "topic": plan.topic,
        "created_at": _utc_iso(plan.created_at),
        "slots": [
            {
                "slot_id": slot.slot_id,
                "scheduled_for": slot.scheduled_for.isoformat(timespec="seconds"),
                "status": "planned",
                "topic": slot.topic,
                "claim": None,
                "resolution": None,
                "attempts": [],
                "next_attempt_at": None,
            }
            for slot in plan.slots
        ],
    }


def _record_to_plan(record: dict) -> DailyPlan:
    return DailyPlan(
        local_date=date.fromisoformat(record["local_date"]),
        timezone_name=record["timezone"],
        topic=record["topic"],
        created_at=_parse_instant(record["created_at"], "plan.created_at"),
        slots=tuple(
            ScheduledSlot(
                slot_id=slot["slot_id"],
                scheduled_for=_parse_instant(
                    slot["scheduled_for"], "slot.scheduled_for"
                ),
                status=slot["status"],
                # Restored, not recomputed: the plan on disk is the record of
                # what was decided, and a re-read that silently dropped this
                # made a saved plan differ from the one just written.
                topic=slot.get("topic", ""),
                attempts=len(slot.get("attempts") or ()),
                next_attempt_at=(
                    _parse_instant(slot["next_attempt_at"], "slot.next_attempt_at")
                    if slot.get("next_attempt_at")
                    else None
                ),
            )
            for slot in record["slots"]
        ),
    )


def _new_state() -> dict:
    return {"schema_version": STATE_SCHEMA_VERSION, "plans": {}}


def _reject_duplicate_keys(pairs: list[tuple[str, object]]) -> dict:
    result = {}
    for key, value in pairs:
        if key in result:
            raise CorruptStateError(f"state contains duplicate key: {key!r}")
        result[key] = value
    return result


def _validate_claim(claim: object, field: str) -> dict:
    if not isinstance(claim, dict):
        raise CorruptStateError(f"{field} must be an object")
    if set(claim) != {"id", "claimant", "claimed_at"}:
        raise CorruptStateError(f"{field} has unexpected fields")
    claim_id = claim.get("id")
    claimant = claim.get("claimant")
    if not isinstance(claim_id, str) or not claim_id.strip():
        raise CorruptStateError(f"{field}.id must be non-empty")
    if not isinstance(claimant, str) or not claimant.strip():
        raise CorruptStateError(f"{field}.claimant must be non-empty")
    _parse_instant(claim.get("claimed_at"), f"{field}.claimed_at")
    return claim


def _validate_resolution(resolution: object, status: str, field: str) -> dict:
    if not isinstance(resolution, dict):
        raise CorruptStateError(f"{field} must be an object")
    if resolution.get("kind") != status:
        raise CorruptStateError(f"{field}.kind does not match slot status")
    _parse_instant(resolution.get("recorded_at"), f"{field}.recorded_at")
    if status in {"blocked", "failed"}:
        if set(resolution) != {"kind", "recorded_at", "reason"}:
            raise CorruptStateError(f"{field} has unexpected fields")
        reason = resolution.get("reason")
        if (
            not isinstance(reason, str)
            or not reason.strip()
            or len(reason) > _MAX_REASON_LENGTH
        ):
            raise CorruptStateError(f"{field}.reason must be precise and non-empty")
    elif status == "posted":
        if set(resolution) != {"kind", "recorded_at", "publication_id"}:
            raise CorruptStateError(f"{field} has unexpected fields")
        publication_id = resolution.get("publication_id")
        if (
            not isinstance(publication_id, str)
            or not publication_id.strip()
            or len(publication_id) > _MAX_PUBLICATION_ID_LENGTH
        ):
            raise CorruptStateError(
                f"{field}.publication_id must be non-empty"
            )
    return resolution


_REQUIRED_SLOT_FIELDS = frozenset(
    {"slot_id", "scheduled_for", "status", "topic", "claim", "resolution"}
)
# Present on every slot this version writes, and absent from every slot written
# before retries existed. Treating their absence as corruption would declare the
# owner's live state file unreadable on the first tick after deploy, and
# `daily_plan_unavailable` stops the whole channel — the exact failure the
# comment at the end of this function was written about.
_OPTIONAL_SLOT_FIELDS = frozenset({"attempts", "next_attempt_at"})


def _validate_attempts(
    attempts: object,
    field: str,
    claim_ids: set[str],
    own_claim_id: str | None = None,
) -> list:
    """Validate one slot's history of failed attempts.

    ``own_claim_id`` is this slot's live claim, which is legitimately also the
    last attempt when the slot escalated: the attempt that ran out of tries is
    both the history's final entry and the claim the resolution belongs to.
    Every other repeat is a real duplicate.
    """

    if attempts is None:
        return []
    if not isinstance(attempts, list):
        raise CorruptStateError(f"{field} must be a list")
    if len(attempts) > MAX_SLOT_ATTEMPTS:
        raise CorruptStateError(
            f"{field} records more than the {MAX_SLOT_ATTEMPTS}-attempt bound"
        )
    for index, attempt in enumerate(attempts, start=1):
        entry = f"{field}[{index - 1}]"
        if not isinstance(attempt, dict):
            raise CorruptStateError(f"{entry} must be an object")
        if set(attempt) != {"attempt", "claim_id", "reason", "recorded_at"}:
            raise CorruptStateError(f"{entry} has unexpected fields")
        if attempt.get("attempt") != index:
            raise CorruptStateError(f"{entry}.attempt is out of order")
        claim_id = attempt.get("claim_id")
        if not isinstance(claim_id, str) or not claim_id.strip():
            raise CorruptStateError(f"{entry}.claim_id must be non-empty")
        # Attempt claim ids share one namespace with live claims: the worker
        # sends the claim id to Buffer as its idempotency key, so a reused one
        # would let a retry be deduplicated against the attempt that failed.
        if claim_id != own_claim_id:
            if claim_id in claim_ids:
                raise CorruptStateError(f"claim id is duplicated: {claim_id!r}")
            claim_ids.add(claim_id)
        elif index != len(attempts):
            raise CorruptStateError(
                f"{entry}.claim_id reuses this slot's live claim"
            )
        reason = attempt.get("reason")
        if (
            not isinstance(reason, str)
            or not reason.strip()
            or len(reason) > _MAX_REASON_LENGTH
        ):
            raise CorruptStateError(f"{entry}.reason must be precise and non-empty")
        _parse_instant(attempt.get("recorded_at"), f"{entry}.recorded_at")
    return attempts


def _validate_state(state: object) -> dict:
    if not isinstance(state, dict):
        raise CorruptStateError("state root must be an object")
    if set(state) != {"schema_version", "plans"}:
        raise CorruptStateError("state root has unexpected fields")
    if state.get("schema_version") != STATE_SCHEMA_VERSION:
        raise CorruptStateError(
            f"unsupported state schema: {state.get('schema_version')!r}"
        )
    plans = state.get("plans")
    if not isinstance(plans, dict):
        raise CorruptStateError("state.plans must be an object")

    active_claimants: set[str] = set()
    claim_ids: set[str] = set()
    slot_ids: set[str] = set()
    for plan_key, plan in plans.items():
        try:
            parsed_date = date.fromisoformat(plan_key)
        except (TypeError, ValueError) as error:
            raise CorruptStateError(
                f"invalid plan date key: {plan_key!r}"
            ) from error
        if not isinstance(plan, dict):
            raise CorruptStateError(f"plan {plan_key} must be an object")
        if set(plan) != {
            "local_date",
            "timezone",
            "topic",
            "created_at",
            "slots",
        }:
            raise CorruptStateError(f"plan {plan_key} has unexpected fields")
        if plan.get("local_date") != plan_key:
            raise CorruptStateError(f"plan {plan_key} local date does not match key")
        topic = plan.get("topic")
        if (
            not isinstance(topic, str)
            or not topic.strip()
            or len(topic) > _MAX_TOPIC_LENGTH
        ):
            raise CorruptStateError(f"plan {plan_key} has an invalid topic")
        timezone_name = plan.get("timezone")
        if not isinstance(timezone_name, str):
            raise CorruptStateError(f"plan {plan_key} timezone must be a string")
        try:
            zone = ZoneInfo(timezone_name)
        except (ZoneInfoNotFoundError, ValueError) as error:
            raise CorruptStateError(
                f"plan {plan_key} has an unknown timezone"
            ) from error
        _parse_instant(plan.get("created_at"), f"plan {plan_key}.created_at")
        slots = plan.get("slots")
        # Same widening as the policy: the count is bounded, not a literal
        # pair, so raising his cadence cannot make a valid plan read as
        # corrupt state.
        if not isinstance(slots, list) or not (
            MIN_DAILY_POSTS <= len(slots) <= MAX_DAILY_POSTS
        ):
            raise CorruptStateError(
                f"plan {plan_key} must contain between {MIN_DAILY_POSTS} and "
                f"{MAX_DAILY_POSTS} slots"
            )

        previous_utc: datetime | None = None
        for index, slot in enumerate(slots, start=1):
            field = f"plan {plan_key}.slots[{index - 1}]"
            if not isinstance(slot, dict):
                raise CorruptStateError(f"{field} must be an object")
            present = set(slot)
            if (
                not _REQUIRED_SLOT_FIELDS <= present
                or present - _REQUIRED_SLOT_FIELDS - _OPTIONAL_SLOT_FIELDS
            ):
                raise CorruptStateError(f"{field} has unexpected fields")
            live_claim = slot.get("claim")
            attempts = _validate_attempts(
                slot.get("attempts"),
                f"{field}.attempts",
                claim_ids,
                live_claim.get("id") if isinstance(live_claim, dict) else None,
            )
            expected_id = f"{plan_key}#{index}"
            if slot.get("slot_id") != expected_id or expected_id in slot_ids:
                raise CorruptStateError(f"{field}.slot_id is invalid or duplicated")
            slot_ids.add(expected_id)
            scheduled = _parse_instant(
                slot.get("scheduled_for"), f"{field}.scheduled_for"
            )
            local_scheduled = scheduled.astimezone(zone)
            if (
                local_scheduled.date() != parsed_date
                or local_scheduled.replace(tzinfo=None)
                != scheduled.replace(tzinfo=None)
                or local_scheduled.utcoffset() != scheduled.utcoffset()
            ):
                raise CorruptStateError(
                    f"{field}.scheduled_for is not valid in the plan timezone"
                )
            scheduled_utc = scheduled.astimezone(timezone.utc)
            if previous_utc is not None:
                spacing = (scheduled_utc - previous_utc).total_seconds() / 60
                if not 180 <= spacing <= 240:
                    raise CorruptStateError(
                        f"{field}.scheduled_for violates the spacing contract"
                    )
            previous_utc = scheduled_utc

            status = slot.get("status")
            if status not in _VALID_STATUSES:
                raise CorruptStateError(f"{field}.status is invalid")
            claim = slot.get("claim")
            resolution = slot.get("resolution")
            next_attempt_at = slot.get("next_attempt_at")
            if next_attempt_at is not None:
                # A parked retry is a PLANNED slot with a floor under it. On any
                # other status the field would be a second, contradictory
                # opinion about whether the slot is still owed a video.
                if status != "planned":
                    raise CorruptStateError(
                        f"{field}.next_attempt_at belongs to a planned retry only"
                    )
                if not attempts:
                    raise CorruptStateError(
                        f"{field}.next_attempt_at has no failed attempt behind it"
                    )
                _parse_instant(next_attempt_at, f"{field}.next_attempt_at")
            if status == "planned":
                if claim is not None or resolution is not None:
                    raise CorruptStateError(
                        f"{field} planned slot cannot have claim or resolution"
                    )
                # `attempts` is deliberately allowed here, and is the whole
                # point: a planned slot carrying three failures is a slot that
                # is still owed a video, which is what the owner asked for.
            else:
                valid_claim = _validate_claim(claim, f"{field}.claim")
                claim_id = valid_claim["id"]
                if claim_id in claim_ids:
                    raise CorruptStateError(
                        f"claim id is duplicated: {claim_id!r}"
                    )
                claim_ids.add(claim_id)
                claimed_at = _parse_instant(
                    valid_claim["claimed_at"], f"{field}.claim.claimed_at"
                )
                if claimed_at < scheduled_utc:
                    raise CorruptStateError(
                        f"{field}.claim predates its scheduled time"
                    )
                if status == "claimed":
                    if resolution is not None:
                        raise CorruptStateError(
                            f"{field} claimed slot cannot have a resolution"
                        )
                    claimant = valid_claim["claimant"]
                    if claimant in active_claimants:
                        raise CorruptStateError(
                            f"claimant {claimant!r} has multiple active claims"
                        )
                    active_claimants.add(claimant)
                elif status in _TERMINAL_STATUSES:
                    valid_resolution = _validate_resolution(
                        resolution, status, f"{field}.resolution"
                    )
                    recorded_at = _parse_instant(
                        valid_resolution["recorded_at"],
                        f"{field}.resolution.recorded_at",
                    )
                    if recorded_at < claimed_at:
                        raise CorruptStateError(
                            f"{field}.resolution predates its claim"
                        )
    # Topic reuse across days is deliberately NOT validated here. The roster
    # rotation in `build_daily_plan` walks the list one video at a time and
    # wraps — at his every-3-hours cadence a name legitimately returns well
    # inside any cooldown window. When this loop still enforced the old 7-day
    # rule, the state the rotation had legitimately written was declared
    # corrupt ON LOAD, and the whole channel sat at daily_plan_unavailable
    # until a human deleted history. Reuse policy belongs to planning; this
    # function owns structure only.
    return state


class AutonomyStateStore:
    """Locked, atomic persistence for daily plans and slot transitions."""

    def __init__(
        self,
        path: Path,
        *,
        policy: SchedulePolicy = DEFAULT_POLICY,
    ) -> None:
        self.path = Path(path)
        self.policy = policy
        self.lock_path = self.path.with_name(f"{self.path.name}.lock")

    @contextmanager
    def _exclusive_lock(self) -> Iterator[None]:
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            descriptor = os.open(
                self.lock_path,
                os.O_CREAT | os.O_RDWR,
                0o600,
            )
        except OSError as error:
            raise AutonomyError(f"could not open autonomy state lock: {error}") from error
        try:
            with os.fdopen(descriptor, "a+") as lock_file:
                fcntl.flock(lock_file.fileno(), fcntl.LOCK_EX)
                yield
        except OSError as error:
            raise AutonomyError(f"could not lock autonomy state: {error}") from error

    @contextmanager
    def _shared_lock(self) -> Iterator[None]:
        """Lock an existing state file for a read-only operation.

        Status checks must not require permission to create or modify the
        lockfile.  A missing lock still means there is no durable state writer
        to synchronize with, so callers that may create state retain the
        exclusive path above.
        """

        try:
            descriptor = os.open(self.lock_path, os.O_RDONLY)
        except OSError as error:
            raise AutonomyError(f"could not open autonomy state lock: {error}") from error
        try:
            with os.fdopen(descriptor, "r") as lock_file:
                fcntl.flock(lock_file.fileno(), fcntl.LOCK_SH)
                yield
        except OSError as error:
            raise AutonomyError(f"could not lock autonomy state: {error}") from error

    def _load_unlocked(self) -> dict:
        if not self.path.exists():
            return _new_state()
        try:
            if self.path.stat().st_size > _MAX_STATE_BYTES:
                raise CorruptStateError(
                    f"state exceeds the {_MAX_STATE_BYTES}-byte safety limit"
                )
            raw = self.path.read_text(encoding="utf-8")
            state = json.loads(raw, object_pairs_hook=_reject_duplicate_keys)
        except CorruptStateError:
            raise
        except (OSError, UnicodeError, json.JSONDecodeError) as error:
            raise CorruptStateError(
                f"could not read valid autonomy state: {error}"
            ) from error
        return _validate_state(state)

    def _save_unlocked(self, state: dict) -> None:
        _validate_state(state)
        temporary_path: Path | None = None
        try:
            descriptor, name = tempfile.mkstemp(
                prefix=f".{self.path.name}.",
                suffix=".tmp",
                dir=self.path.parent,
            )
            temporary_path = Path(name)
            os.chmod(temporary_path, 0o600)
            with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
                json.dump(state, handle, indent=2, sort_keys=True)
                handle.write("\n")
                handle.flush()
                os.fsync(handle.fileno())
            os.replace(temporary_path, self.path)
            temporary_path = None
            directory = os.open(self.path.parent, os.O_RDONLY)
            try:
                os.fsync(directory)
            finally:
                os.close(directory)
        except OSError as error:
            raise AutonomyError(f"could not atomically save autonomy state: {error}") from error
        finally:
            if temporary_path is not None:
                try:
                    temporary_path.unlink()
                except FileNotFoundError:
                    pass

    def snapshot(self) -> dict:
        """Return an isolated copy of validated durable state."""

        with self._exclusive_lock():
            return deepcopy(self._load_unlocked())

    def readonly_snapshot(self) -> dict:
        """Return an isolated snapshot without creating or changing a lockfile."""

        with self._shared_lock():
            return deepcopy(self._load_unlocked())

    def daily_plan(self, *, now: datetime | None = None) -> DailyPlan | None:
        """Return today's existing plan without creating or modifying state."""

        instant = _require_aware(now or _now_utc(), "now")
        local_date = instant.astimezone(ZoneInfo(self.policy.timezone_name)).date()
        if not self.lock_path.exists():
            return None
        with self._shared_lock():
            record = self._load_unlocked()["plans"].get(local_date.isoformat())
            return None if record is None else _record_to_plan(record)

    def ensure_daily_plan(
        self,
        topics: Sequence[str],
        *,
        now: datetime | None = None,
    ) -> DailyPlan:
        instant = _require_aware(now or _now_utc(), "now")
        local_date = instant.astimezone(ZoneInfo(self.policy.timezone_name)).date()
        with self._exclusive_lock():
            state = self._load_unlocked()
            existing = state["plans"].get(local_date.isoformat())
            if existing is not None:
                return _record_to_plan(existing)

            history: dict[str, date] = {}
            for key, plan in state["plans"].items():
                used_on = date.fromisoformat(key)
                canonical = plan["topic"].casefold()
                if (
                    canonical not in history
                    or abs((local_date - used_on).days)
                    < abs((local_date - history[canonical]).days)
                ):
                    history[canonical] = used_on
            # Counted from the plans themselves, which is the only record that
            # does not lose days as topics are reused.
            videos_before = sum(
                len(existing.get("slots", []))
                for day, existing in state["plans"].items()
                if day < local_date.isoformat()
            )
            plan = build_daily_plan(
                local_date,
                topics,
                history,
                policy=self.policy,
                created_at=instant,
                videos_before=videos_before,
            )
            state["plans"][local_date.isoformat()] = _plan_to_record(plan)
            self._save_unlocked(state)
            return plan

    def claim_due_slot(
        self,
        *,
        claimant: str,
        now: datetime | None = None,
    ) -> SlotClaim | None:
        """Claim one due slot, replaying this claimant's active claim.

        A stable ``claimant`` name gives a restarted worker the same persisted
        claim id.  That id should also be sent to the eventual publisher as its
        idempotency key.
        """

        clean_claimant = claimant.strip() if isinstance(claimant, str) else ""
        if not clean_claimant:
            raise ValueError("claimant must be a non-empty string")
        if len(clean_claimant) > 200:
            raise ValueError("claimant exceeds 200 characters")
        instant = _require_aware(now or _now_utc(), "now")
        zone = ZoneInfo(self.policy.timezone_name)

        with self._exclusive_lock():
            state = self._load_unlocked()
            active: list[tuple[str, dict, dict]] = []
            for plan_key, plan in state["plans"].items():
                for slot in plan["slots"]:
                    if slot["status"] == "claimed":
                        active.append((plan_key, plan, slot))
            active.sort(
                key=lambda item: _parse_instant(
                    item[2]["scheduled_for"], "slot.scheduled_for"
                ).astimezone(timezone.utc)
            )
            if active:
                plan_key, plan, slot = active[0]
                claim = slot["claim"]
                if claim["claimant"] != clean_claimant:
                    return None
                return SlotClaim(
                    slot_id=slot["slot_id"],
                    local_date=date.fromisoformat(plan_key),
                    topic=plan["topic"],
                    scheduled_for=_parse_instant(
                        slot["scheduled_for"], "slot.scheduled_for"
                    ),
                    claim_id=claim["id"],
                    claimant=claim["claimant"],
                    claimed_at=_parse_instant(
                        claim["claimed_at"], "slot.claim.claimed_at"
                    ),
                    replayed=True,
                )

            # Today's plan, plus a grace window on yesterday's.
            #
            # A slot used to become unreachable at EXACTLY midnight: this
            # scoped to today, nothing under `rf/` reads an earlier date, and
            # the slot vanished with no failure and no log line. Eight were
            # found stranded across 08-03 and 08-05, and tonight's 22:20 Marlon
            # slot was projected to go the same way — its gate lands at 01:59,
            # two hours the wrong side of a date boundary.
            #
            # A few hours of grace is not a carry-forward. Yesterday's last slot
            # finishes late and today proceeds normally; a bad day does not
            # become permanent debt, and there is never a backlog to burst
            # through — which is what earned the strike and what makes the
            # treadmill option worse than the loss it fixes.
            #
            # The window is deliberately shorter than a full cadence gap, so a
            # slot can never compete with today's own first slot for the same
            # airtime.
            local_now = instant.astimezone(zone)
            plan_keys = [local_now.date().isoformat()]
            if local_now.hour < GRACE_HOURS_AFTER_DAY_END:
                plan_keys.append((local_now.date() - timedelta(days=1)).isoformat())

            now_utc = instant.astimezone(timezone.utc)
            due = []
            plan = None
            for key in plan_keys:
                candidate_plan = state["plans"].get(key)
                if candidate_plan is None:
                    continue
                found = _due_slots(candidate_plan, now_utc)
                if found:
                    plan, plan_key, due = candidate_plan, key, found
                    break
            if plan is None:
                return None
            if not due:
                return None
            slot = min(
                due,
                key=lambda candidate: _parse_instant(
                    candidate["scheduled_for"], "slot.scheduled_for"
                ).astimezone(timezone.utc),
            )
            claim_id = uuid.uuid4().hex
            claim = {
                "id": claim_id,
                "claimant": clean_claimant,
                "claimed_at": _utc_iso(instant),
            }
            slot["status"] = "claimed"
            slot["claim"] = claim
            # The backoff floor has been honoured; it describes a wait that is
            # over. Leaving it behind would be a second opinion about a slot
            # that is now claimed, which the validator refuses on purpose.
            slot["next_attempt_at"] = None
            self._save_unlocked(state)
            return SlotClaim(
                slot_id=slot["slot_id"],
                local_date=date.fromisoformat(plan_key),
                topic=plan["topic"],
                scheduled_for=_parse_instant(
                    slot["scheduled_for"], "slot.scheduled_for"
                ),
                claim_id=claim_id,
                claimant=clean_claimant,
                claimed_at=instant.astimezone(timezone.utc),
                replayed=False,
            )

    def _record_outcome(
        self,
        claim_id: str,
        *,
        status: str,
        at: datetime,
        reason: str | None = None,
        publication_id: str | None = None,
    ) -> SlotOutcome:
        if not isinstance(claim_id, str) or not claim_id.strip():
            raise ValueError("claim_id must be a non-empty string")
        instant = _require_aware(at, "at")
        with self._exclusive_lock():
            state = self._load_unlocked()
            match: dict | None = None
            for plan in state["plans"].values():
                for slot in plan["slots"]:
                    claim = slot.get("claim")
                    if isinstance(claim, dict) and claim.get("id") == claim_id:
                        if match is not None:
                            raise CorruptStateError(
                                f"claim id is duplicated: {claim_id!r}"
                            )
                        match = slot
            if match is None:
                raise InvalidTransitionError(f"unknown claim id: {claim_id!r}")

            if match["status"] in _TERMINAL_STATUSES:
                resolution = match["resolution"]
                same = (
                    match["status"] == status
                    and resolution.get("reason") == reason
                    and resolution.get("publication_id") == publication_id
                )
                if not same:
                    raise InvalidTransitionError(
                        f"claim {claim_id!r} is already {match['status']}"
                    )
                return SlotOutcome(
                    slot_id=match["slot_id"],
                    claim_id=claim_id,
                    status=status,
                    recorded_at=_parse_instant(
                        resolution["recorded_at"], "slot.resolution.recorded_at"
                    ),
                    reason=resolution.get("reason"),
                    publication_id=resolution.get("publication_id"),
                )
            if match["status"] != "claimed":
                raise InvalidTransitionError(
                    f"claim {claim_id!r} is not active"
                )
            claimed_at = _parse_instant(
                match["claim"]["claimed_at"], "slot.claim.claimed_at"
            )
            if instant.astimezone(timezone.utc) < claimed_at.astimezone(
                timezone.utc
            ):
                raise InvalidTransitionError(
                    f"claim {claim_id!r} cannot be resolved before it was claimed"
                )

            resolution = {
                "kind": status,
                "recorded_at": _utc_iso(instant),
            }
            if status in {"blocked", "failed"}:
                resolution["reason"] = reason
            else:
                resolution["publication_id"] = publication_id
            match["status"] = status
            match["resolution"] = resolution
            self._save_unlocked(state)
            return SlotOutcome(
                slot_id=match["slot_id"],
                claim_id=claim_id,
                status=status,
                recorded_at=instant.astimezone(timezone.utc),
                reason=reason,
                publication_id=publication_id,
            )

    def mark_blocked(
        self,
        claim_id: str,
        reason: str,
        *,
        at: datetime | None = None,
    ) -> SlotOutcome:
        clean_reason = _clean_reason(reason)
        return self._record_outcome(
            claim_id,
            status="blocked",
            at=at or _now_utc(),
            reason=clean_reason,
        )

    def mark_failed(
        self,
        claim_id: str,
        reason: str,
        *,
        at: datetime | None = None,
    ) -> SlotOutcome:
        clean_reason = _clean_reason(reason)
        return self._record_outcome(
            claim_id,
            status="failed",
            at=at or _now_utc(),
            reason=clean_reason,
        )

    def recover_legacy_interrupted_failure(
        self,
        claim_id: str,
        reason: str,
        *,
        at: datetime | None = None,
    ) -> SlotAttempt:
        """Reopen one failure created by the retired restart policy.

        This is intentionally not a general "retry failed slot" escape hatch.
        It accepts only a terminal `uncertain_previous_attempt` written by the
        old worker, and the caller must first prove from the publication journal
        that no remote request began.  That narrow migration repairs videos the
        old policy abandoned without making content failures or ambiguous
        Buffer calls replayable.
        """

        clean_reason = _clean_reason(reason)
        instant = _require_aware(at or _now_utc(), "at")
        if not isinstance(claim_id, str) or not claim_id.strip():
            raise ValueError("claim_id must be a non-empty string")

        with self._exclusive_lock():
            state = self._load_unlocked()
            for plan_key, plan in state["plans"].items():
                for slot in plan["slots"]:
                    for recorded in slot.get("attempts") or ():
                        if recorded.get("claim_id") == claim_id:
                            return SlotAttempt(
                                slot_id=slot["slot_id"],
                                claim_id=claim_id,
                                attempt=recorded["attempt"],
                                reason=recorded["reason"],
                                recorded_at=_parse_instant(
                                    recorded["recorded_at"],
                                    "attempt.recorded_at",
                                ),
                                retrying=slot["status"] == "planned",
                                next_attempt_at=(
                                    _parse_instant(
                                        slot["next_attempt_at"],
                                        "slot.next_attempt_at",
                                    )
                                    if slot.get("next_attempt_at")
                                    else None
                                ),
                            )
                    claim = slot.get("claim")
                    if not isinstance(claim, dict) or claim.get("id") != claim_id:
                        continue
                    resolution = slot.get("resolution") or {}
                    old_reason = resolution.get("reason")
                    if (
                        slot.get("status") != "failed"
                        or not isinstance(old_reason, str)
                        or not old_reason.startswith("uncertain_previous_attempt:")
                    ):
                        raise InvalidTransitionError(
                            "only a legacy uncertain_previous_attempt failure "
                            "can be recovered"
                        )
                    zone = ZoneInfo(plan["timezone"])
                    if instant.astimezone(zone).date() != date.fromisoformat(plan_key):
                        raise InvalidTransitionError(
                            "an interrupted failure cannot be reopened after "
                            "its local schedule day"
                        )
                    recorded_at = _parse_instant(
                        resolution.get("recorded_at"),
                        "slot.resolution.recorded_at",
                    )
                    if instant.astimezone(timezone.utc) < recorded_at.astimezone(
                        timezone.utc
                    ):
                        raise InvalidTransitionError(
                            "recovery cannot predate the terminal resolution"
                        )
                    attempts = list(slot.get("attempts") or ())
                    number = len(attempts) + 1
                    if number >= MAX_SLOT_ATTEMPTS:
                        raise InvalidTransitionError(
                            "legacy interruption already exhausted its retry bound"
                        )
                    attempts.append(
                        {
                            "attempt": number,
                            "claim_id": claim_id,
                            "reason": clean_reason,
                            "recorded_at": _utc_iso(instant),
                        }
                    )
                    slot["attempts"] = attempts
                    slot["status"] = "planned"
                    slot["claim"] = None
                    slot["resolution"] = None
                    # The old terminal decision may have sat for hours.  It has
                    # already served more than the normal backoff, so recovery
                    # is eligible immediately rather than adding another wait.
                    slot["next_attempt_at"] = _utc_iso(instant)
                    self._save_unlocked(state)
                    return SlotAttempt(
                        slot_id=slot["slot_id"],
                        claim_id=claim_id,
                        attempt=number,
                        reason=clean_reason,
                        recorded_at=instant.astimezone(timezone.utc),
                        retrying=True,
                        next_attempt_at=instant.astimezone(timezone.utc),
                    )
            raise InvalidTransitionError(f"unknown claim id: {claim_id!r}")

    def record_failed_attempt(
        self,
        claim_id: str,
        reason: str,
        *,
        at: datetime | None = None,
        max_attempts: int = MAX_SLOT_ATTEMPTS,
    ) -> SlotAttempt:
        """Fail one attempt without giving up on the slot.

        The old shape of this was `mark_failed`, which is terminal: `"failed"` is
        in `_TERMINAL_STATUSES` and `claim_due_slot` only ever looks at
        `"planned"` slots, so one bad attempt retired that time slot for good.
        Thirteen of last week's twenty-two failures were a twenty-five-minute
        watchdog spending a whole slot without making a single remote call.

        The owner's rule is the opposite: "you diagnose, fix, and you try again
        until that video is posted". So the attempt is recorded, the slot goes
        back to `planned`, and `next_attempt_at` holds it until the backoff has
        run. The claim is cleared, which means the next attempt gets a fresh
        claim id and therefore a fresh Buffer idempotency key — a retry that
        reused the failed attempt's key would be deduplicated into nothing.

        It is bounded in two directions, because "never give up" and "never
        retry forever silently" are both true: `max_attempts` tries, and the
        slot's own local day. Past either the slot goes terminally `failed` with
        an escalation reason written to be read by a person.

        This never posts anything and never relaxes spacing. Retrying an
        unposted slot is free; the gate that decides whether a video may
        actually go out is unchanged and lives at delivery.
        """

        clean_reason = _clean_reason(reason)
        instant = _require_aware(at or _now_utc(), "at")
        if not isinstance(claim_id, str) or not claim_id.strip():
            raise ValueError("claim_id must be a non-empty string")
        if max_attempts < 1:
            raise ValueError("max_attempts must be at least 1")

        with self._exclusive_lock():
            state = self._load_unlocked()
            match: dict | None = None
            match_key: str | None = None
            for plan_key, plan in state["plans"].items():
                for slot in plan["slots"]:
                    claim = slot.get("claim")
                    if isinstance(claim, dict) and claim.get("id") == claim_id:
                        if match is not None:
                            raise CorruptStateError(
                                f"claim id is duplicated: {claim_id!r}"
                            )
                        match, match_key = slot, plan_key
                    for recorded in slot.get("attempts") or ():
                        if recorded.get("claim_id") == claim_id:
                            # Already recorded. A worker that crashed between the
                            # state write and its own bookkeeping must not be able
                            # to spend a second attempt on the same failure.
                            return SlotAttempt(
                                slot_id=slot["slot_id"],
                                claim_id=claim_id,
                                attempt=recorded["attempt"],
                                reason=recorded["reason"],
                                recorded_at=_parse_instant(
                                    recorded["recorded_at"], "attempt.recorded_at"
                                ),
                                retrying=slot["status"] == "planned",
                                next_attempt_at=(
                                    _parse_instant(
                                        slot["next_attempt_at"],
                                        "slot.next_attempt_at",
                                    )
                                    if slot.get("next_attempt_at")
                                    else None
                                ),
                                escalation=(
                                    (slot.get("resolution") or {}).get("reason")
                                    if slot["status"] == "failed"
                                    else None
                                ),
                            )
            if match is None or match_key is None:
                raise InvalidTransitionError(f"unknown claim id: {claim_id!r}")
            if match["status"] != "claimed":
                raise InvalidTransitionError(f"claim {claim_id!r} is not active")
            claimed_at = _parse_instant(
                match["claim"]["claimed_at"], "slot.claim.claimed_at"
            )
            if instant.astimezone(timezone.utc) < claimed_at.astimezone(timezone.utc):
                raise InvalidTransitionError(
                    f"claim {claim_id!r} cannot be resolved before it was claimed"
                )

            attempts = list(match.get("attempts") or ())
            number = len(attempts) + 1
            attempts.append(
                {
                    "attempt": number,
                    "claim_id": claim_id,
                    "reason": clean_reason,
                    "recorded_at": _utc_iso(instant),
                }
            )
            match["attempts"] = attempts

            zone = ZoneInfo(state["plans"][match_key]["timezone"])
            plan_date = date.fromisoformat(match_key)
            retry_at = instant.astimezone(timezone.utc) + timedelta(
                minutes=retry_backoff_minutes(number)
            )
            exhausted = number >= max_attempts
            # Measured on the RETRY's local date, not on now: parking a slot
            # until 00:20 tomorrow is the same as abandoning it without saying
            # so, and the owner's rule is that nothing gets abandoned quietly.
            rolled_over = retry_at.astimezone(zone).date() > plan_date

            if not exhausted and not rolled_over:
                match["status"] = "planned"
                match["claim"] = None
                match["resolution"] = None
                match["next_attempt_at"] = _utc_iso(retry_at)
                self._save_unlocked(state)
                return SlotAttempt(
                    slot_id=match["slot_id"],
                    claim_id=claim_id,
                    attempt=number,
                    reason=clean_reason,
                    recorded_at=instant.astimezone(timezone.utc),
                    retrying=True,
                    next_attempt_at=retry_at,
                )

            escalation = _escalation_reason(
                slot_id=match["slot_id"],
                attempts=number,
                exhausted=exhausted,
                last_reason=clean_reason,
            )
            match["status"] = "failed"
            match["next_attempt_at"] = None
            match["resolution"] = {
                "kind": "failed",
                "recorded_at": _utc_iso(instant),
                "reason": escalation,
            }
            self._save_unlocked(state)
            return SlotAttempt(
                slot_id=match["slot_id"],
                claim_id=claim_id,
                attempt=number,
                reason=clean_reason,
                recorded_at=instant.astimezone(timezone.utc),
                retrying=False,
                next_attempt_at=None,
                escalation=escalation,
            )

    def mark_posted(
        self,
        claim_id: str,
        publication_id: str,
        *,
        at: datetime | None = None,
    ) -> SlotOutcome:
        clean_publication_id = (
            publication_id.strip() if isinstance(publication_id, str) else ""
        )
        if not clean_publication_id:
            raise ValueError("publication_id must be a non-empty string")
        if len(clean_publication_id) > _MAX_PUBLICATION_ID_LENGTH:
            raise ValueError(
                f"publication_id exceeds {_MAX_PUBLICATION_ID_LENGTH} characters"
            )
        if any(not character.isprintable() for character in clean_publication_id):
            raise ValueError("publication_id cannot contain control characters")
        return self._record_outcome(
            claim_id,
            status="posted",
            at=at or _now_utc(),
            publication_id=clean_publication_id,
        )


ESCALATION_PREFIXES = ("retries_exhausted", "retry_day_rolled_over")


def _escalation_reason(
    *,
    slot_id: str,
    attempts: int,
    exhausted: bool,
    last_reason: str,
) -> str:
    """The sentence that stops a retry loop, written to be read by a person.

    A slot that gives up has to say so loudly and in one line, because the only
    thing that reads it in practice is `autonomy status` and the only thing that
    acts on it is a human at two in the morning. The last real failure is kept
    verbatim on the end: the escalation says the retries stopped, and the
    diagnosis is the reason they never worked.
    """

    head = (
        f"retries_exhausted: slot {slot_id} was never posted after {attempts} "
        f"attempts and will NOT be retried again"
        if exhausted
        else f"retry_day_rolled_over: slot {slot_id} was never posted, and its "
        f"local day ended after {attempts} attempt(s), so the retry window closed"
    )
    reason = f"{head} — ESCALATE TO A HUMAN. last failure: {last_reason}"
    return reason[:_MAX_REASON_LENGTH]


def _clean_reason(reason: str) -> str:
    clean = reason.strip() if isinstance(reason, str) else ""
    if not clean:
        raise ValueError("reason must be a precise, non-empty string")
    if len(clean) > _MAX_REASON_LENGTH:
        raise ValueError(f"reason exceeds {_MAX_REASON_LENGTH} characters")
    if any(not character.isprintable() for character in clean):
        raise ValueError("reason cannot contain control characters")
    return clean


__all__ = [
    "DEFAULT_TIMEZONE",
    "ESCALATION_PREFIXES",
    "MAX_SLOT_ATTEMPTS",
    "RETRY_BACKOFF_MINUTES",
    "AutonomyError",
    "AutonomyStateStore",
    "CorruptStateError",
    "DailyPlan",
    "InvalidTransitionError",
    "NoEligibleTopicError",
    "ScheduleConfigurationError",
    "SchedulePolicy",
    "ScheduledSlot",
    "SlotAttempt",
    "SlotClaim",
    "SlotOutcome",
    "build_daily_plan",
    "choose_topic",
    "retry_backoff_minutes",
    "schedule_for_date",
]
