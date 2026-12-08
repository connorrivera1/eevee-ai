"""Fail-closed orchestration for Friday's autonomous ranking-shorts worker.

The scheduler in :mod:`rf.autonomy` owns durable plans and slot transitions.
This module owns the boundaries around those transitions:

* non-secret operator configuration;
* human-reviewed, publishable source manifests;
* a fresh local RankForge render staged before any claim is made;
* exact-byte hosted-media binding;
* verified Buffer destinations; and
* terminal handling for every uncertain or partial remote result.

Expected configuration failures never claim a slot. Any channel whose Buffer
mutation may have started is terminally held. Channels durably proven
``not_called`` or ``cadence_blocked`` continue FIFO on their next eligible lane
without replaying confirmed destinations.
"""

from __future__ import annotations

import base64
import fcntl
import hashlib
import json
import os
import re
import tempfile
from collections.abc import Callable, Iterator, Mapping, Sequence
from contextlib import contextmanager
from dataclasses import dataclass
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path
from typing import Any, Protocol
from urllib.parse import urlparse
from zoneinfo import ZoneInfo

from .autonomy import (
    ESCALATION_PREFIXES,
    MAX_SLOT_ATTEMPTS,
    AutonomyStateStore,
    DailyPlan,
    NoEligibleTopicError,
    SchedulePolicy,
    ScheduledSlot,
    SlotClaim,
    schedule_for_date,
)
from .buffer_gate import (
    BufferBudget,
    BufferCoolingDown,
    verification_fingerprint,
)
from .buffer_mcp import (
    BufferMcpAdapter,
    BufferMcpConfig,
    BufferMcpConfigurationError,
    BufferPostReceipt,
    BufferPostRequest,
    BufferReadiness,
    BufferScheduledPost,
    exclude_undelivered_posts,
)
from .config import DATA_DIR, OUTBOX_DIR, PROJECTS_DIR, ensure_dirs
from .util import log, safe_remote_http_url, slugify

CONFIG_SCHEMA_VERSION = 1
PREPARED_SCHEMA_VERSION = 1
PRIVATE_DRAFT_SCHEMA_VERSION = 1
DEFAULT_BUFFER_ORGANIZATION_ID = "6a5b221d5ac55b0d9eadcd31"
DEFAULT_TIMEZONE = "America/New_York"
DEFAULT_REVIEWED_MANIFEST_DIR = Path(__file__).resolve().parents[1] / "manifests"
# The record `deliver` appends to when Buffer accepts a post. The worker keeps
# its own publication journal, but both write to the same two channels, so
# spacing has to be judged against both books.
UPLOADS_LOG_PATH = Path(__file__).resolve().parents[1] / "uploads.log"
DEFAULT_AUTOMATIC_CLIP_COUNT = 5
DEFAULT_PREPARE_LEAD_MINUTES = 60
DEFAULT_PREPARE_WINDOW_MINUTES = 15
WORKER_CLAIMANT = "friday-autonomy-worker-v1"

_CONFIG_FILENAME = "config.json"
_STATE_FILENAME = "autonomy.json"
_PREPARED_FILENAME = "prepared.json"
_PRIVATE_DRAFT_FILENAME = "private-drafts.json"
_PUBLICATION_JOURNAL_FILENAME = "publication-journal.json"
# One entry per audited delivery failure, ever — the same shape as
# `delivery-failures-notified.txt` in `daily.sh`, but structured, because this
# ledger also has to say whether the failure earned its single automatic
# repost and which remote post ID must stop occupying the cadence window.
_DELIVERY_RECONCILE_FILENAME = "delivery-reconcile.json"
_WORKER_LOCK_FILENAME = "worker.lock"
_MAX_JSON_BYTES = 2 * 1024 * 1024
_MAX_TOPICS = 500
_MAX_HOSTED_MEDIA = 2_000
_MAX_CHANNELS = 20
_MAX_IDENTIFIER_LENGTH = 200
_MAX_PUBLICATION_ID = 512
_MAX_RECONCILE_FAILURES = 2_000
_CONTINUATION_SNAPSHOT_VERSION = 1
_REMOTE_SCHEDULE_LEAD = timedelta(minutes=30)
_REMOTE_SCHEDULE_SAFETY = timedelta(minutes=5)
_SHA256 = re.compile(r"^[a-f0-9]{64}$")
_IDENTIFIER = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._:@/-]{0,199}$")
# A staged private draft is held back for exactly two kinds of reason, and the
# registry refuses any other so a hand-edited receipt cannot invent a third.
# The second only occurs with `PUBLISH_WITH_OWNER_ASSUMED_RISK` on: the owner
# has answered the rights question, so what stops the post is a hosted-media or
# Buffer gate, and calling that "rights review required" would be a lie the
# owner reads every morning in `autonomy.json`.
_PRIVATE_DRAFT_OUTCOMES = (
    "rights_review_required:",
    "owner_assumed_risk_publish_blocked:",
)
# The publication journal binds every attempt to the reviewed manifest that
# authorized it. An owner-assumed-risk post has no manifest — that absence is
# the reason it took this path — so the field records which authority it ran
# under instead of carrying a SHA-256 that never existed.
_OWNER_ASSUMED_RISK_MANIFEST = "owner_assumed_risk:no_reviewed_manifest"
_PUBLISHABLE_RIGHTS = frozenset({"licensed", "creator_permission", "creative_commons"})

# Named streamers, and nothing else.
#
# # Why this list is what it is
#
# The owner, 2026-08-05, after fixing it by hand four separate times: "The ONLY
# media she should be publishing from here on out are the videos of Funniest
# (insert popular streamer here) moments. None of these extra bullshit of
# 'Funniest Crowd Moments'. Not yet."
#
# # Why fixing his config was never enough
#
# `_default_config` below writes `list(DEFAULT_TOPICS)` whenever it has to seed
# a config — which happens any time the state directory is missing or
# unreadable. His curated roster was overwritten by exactly that: the backup
# beside his live config, `config.json.bak`, is these forty generic topics
# verbatim. So every hand-fix survived only until the next reseed, and the
# channel went back to posting crowd shots and mascot bloopers.
#
# The fallback therefore has to BE the thing he wants, not a neutral placeholder
# that quietly disagrees with him. A default is not a harmless value; on this
# machine it is the value that wins whenever something goes wrong.
#
# Every entry names a person. That is the rule — "Funniest Soccer Moments" and
# "Funniest Crowd Moments" are the shape he is rejecting, and they are excluded
# here even though they read like the others. `test_default_topics_name_people`
# pins it so the fifth recurrence fails a test instead of reaching his channel.
# His second correction, minutes later: "Only popular streamers/youtubers.
# Literally the big names. Lacy, kai Cenat, Speed, Jidion, CoryKenshin, all the
# greats. They keep viewers."
#
# So the bar is audience size, not merely "is a person" — a named streamer
# nobody searches for fails for the same reason a crowd shot does. Jidion was
# not in his config at all and is added here because he named him.
DEFAULT_TOPICS = (
    "Funniest Kai Cenat Moments",
    "Funniest IShowSpeed Moments",
    "Funniest Jidion Moments",
    "Funniest CoryxKenshin Moments",
    "Funniest Lacy Moments",
    "Funniest Duke Dennis Moments",
    "Funniest Fanum Moments",
    "Funniest Adin Ross Moments",
    "Funniest KSI Moments",
    "Funniest Deji Moments",
    "Funniest Markiplier Moments",
    "Funniest Sidemen Moments",
    # Swapped out on 2026-08-11, the owner's reason: MrBeast "isn't really
    # someone people watch [to] laugh". He is a challenge and philanthropy
    # format, so a "Funniest ... Moments" episode was always sourcing against
    # the grain of what he actually makes — which is the same mismatch
    # `judge.py` was hardened for, arriving through the topic instead of the
    # clips.
    "Funniest Stackswopo Moments",
    "Funniest Jynxzi Moments",
    "Funniest Druski Moments",
    "Funniest Caseoh Moments",
    "Funniest Sketch Moments",
    # Named by the owner on 2026-08-05 alongside the others and simply not
    # here — the roster was written from his earlier list. Added rather than
    # left for him to notice a second time.
    "Funniest Marlon Moments",
)

# Named people who were in his roster but are not the tier he asked for.
#
# Kept separate rather than deleted because "big name" is his judgement, not a
# fact this file can compute — these are the ones I could not defend as greats,
# and moving one back is a single line if he disagrees.
SMALLER_NAMES = (
    "Funniest Agent00 Moments",
    "Funniest Plaqueboymax Moments",
    "Funniest YourRAGE Moments",
    "Funniest Stableronaldo Moments",
    "Funniest Silky Moments",
    "Funniest Ray Moments",
    "Funniest Kounotori Moments",
    "Funniest Nadia Moments",
    "Funniest ExtraEmily Moments",
)

# The topics he has explicitly rejected, kept by name so they cannot drift back.
#
# Not a general filter — there is no mechanical test for "is this a streamer".
# This is the exact set that was in his live config on 2026-08-05 and that he
# ruled out, and it exists so a future edit reintroducing one fails loudly.
REJECTED_TOPICS = (
    "Funniest Soccer Moments",
    "Funniest Football Moments",
    "Funniest NBA Moments",
    "Funniest Basketball Bloopers",
    "Funniest Streamer Fails",
    "Funniest Gaming Rage Moments",
    "Funniest Streamer Jump Scares",
    "Funniest Live TV Bloopers",
    "Funniest Sports Bloopers",
    "Funniest Mascot Moments",
    "Funniest Referee Moments",
    "Funniest Golf Fails",
    "Funniest Wrestling Moments",
    "Funniest Commentator Moments",
    "Funniest Crowd Moments",
    "Funniest Halftime Moments",
    "Funniest Post-Game Interviews",
    "Funniest Sideline Moments",
    "Funniest Trick Shot Fails",
    "Funniest Locker Room Moments",
)


_TOPIC_FRAMING_PREFIX = "ranking "


def _topic_key(topic: str) -> str:
    """A topic reduced to what it is actually about.

    `REJECTED_TOPICS` is written without framing — "Funniest Sports
    Bloopers" — and the config on disk carries it: "Ranking Funniest Sports
    Bloopers". Compared as strings the two are simply different, so on
    2026-08-05 a live config holding three explicitly rejected topics
    matched none of them and the guard reported a clean list.

    Reducing both sides through here means the rejection is about the
    subject rather than the wording, and a topic cannot slip past by
    gaining or losing a prefix.
    """
    subject = " ".join(topic.split())
    while subject.casefold().startswith(_TOPIC_FRAMING_PREFIX):
        subject = subject[len(_TOPIC_FRAMING_PREFIX) :].lstrip()
    return subject.casefold()


_REJECTED_TOPIC_KEYS = frozenset(_topic_key(topic) for topic in REJECTED_TOPICS)


class AutonomyWorkerError(RuntimeError):
    """Base worker configuration, preflight, or execution error."""


class WorkerConfigurationError(AutonomyWorkerError):
    """The non-secret worker configuration is malformed or unsafe."""


class WorkerPreflightError(AutonomyWorkerError):
    """A recoverable prerequisite is not ready."""

    def __init__(self, code: str, detail: str) -> None:
        self.code = _clean_code(code)
        self.detail = _clean_detail(detail)
        super().__init__(f"{self.code}: {self.detail}")


class WorkerExecutionError(AutonomyWorkerError):
    """Local production or staged-artifact validation failed."""


@dataclass(frozen=True)
class WorkerConfig:
    enabled: bool
    buffer_organization_id: str
    buffer_channel_ids: tuple[str, ...]
    topics: tuple[str, ...]
    reviewed_manifest_dir: Path
    hosted_media: Mapping[str, str]
    policy: SchedulePolicy
    fingerprint: str

    def to_payload(self) -> dict[str, Any]:
        return {
            "schema_version": CONFIG_SCHEMA_VERSION,
            "enabled": self.enabled,
            "buffer_organization_id": self.buffer_organization_id,
            "buffer_channel_ids": list(self.buffer_channel_ids),
            "topics": list(self.topics),
            "reviewed_manifest_dir": str(self.reviewed_manifest_dir),
            "hosted_media": dict(sorted(self.hosted_media.items())),
            "schedule": {
                "timezone": self.policy.timezone_name,
                "window_start": self.policy.window_start.strftime("%H:%M"),
                "window_end": self.policy.window_end.strftime("%H:%M"),
                "minimum_posts": self.policy.minimum_posts,
                "maximum_posts": self.policy.maximum_posts,
                "minimum_spacing_minutes": (self.policy.minimum_spacing_minutes),
                "maximum_spacing_minutes": (self.policy.maximum_spacing_minutes),
                "topic_cooldown_days": self.policy.topic_cooldown_days,
                "channel_spacing_minutes": {
                    channel_id: minutes
                    for channel_id, minutes in self.policy.channel_spacing_minutes
                },
            },
        }


@dataclass(frozen=True)
class ReviewedManifest:
    path: Path
    sha256: str
    topic: str
    candidate_count: int
    source_rights: tuple[str, ...]


@dataclass(frozen=True)
class DraftArtifact:
    stage_dir: Path
    video_file: Path
    video_sha256: str
    caption: str
    source_rights: tuple[str, ...]
    slug: str


@dataclass(frozen=True)
class PrivateDraftArtifact:
    stage_dir: Path
    video_file: Path
    video_sha256: str
    source_count: int
    rights_blockers: tuple[str, ...]
    slug: str


@dataclass(frozen=True)
class PrivateDraftReceipt:
    slot_id: str
    topic: str
    artifact: PrivateDraftArtifact
    reviewed_manifest_blocker: str
    outcome_reason: str
    created_at: datetime


class DraftProducer(Protocol):
    def produce(
        self,
        *,
        topic: str,
        manifest_path: Path,
        candidate_count: int,
        slot_id: str,
        now: datetime,
    ) -> Path: ...


class PrivateDraftProducer(Protocol):
    def produce_private(
        self,
        *,
        topic: str,
        candidate_count: int,
        slot_id: str,
        now: datetime,
    ) -> Path: ...


class Publisher(Protocol):
    def connect(self) -> BufferReadiness: ...

    def scheduled_posts(
        self,
        *,
        channel_ids: Sequence[str],
        due_at_start: datetime,
        due_at_end: datetime,
    ) -> tuple[BufferScheduledPost, ...]: ...

    def verify_hosted_media(
        self,
        media_url: str,
        sha256: str,
        size: int,
    ) -> None: ...

    def schedule_video(
        self,
        request: BufferPostRequest,
    ) -> BufferPostReceipt: ...


@dataclass(frozen=True)
class _PublisherLane:
    """A verified Buffer publisher plus this slot's per-channel cadence lane."""

    publisher: Publisher
    eligible_channel_ids: tuple[str, ...]
    blocked_channels: tuple[tuple[str, str], ...]


@dataclass(frozen=True)
class _PendingChannelDelivery:
    """One provably uncalled destination bound to its original post envelope."""

    claim_id: str
    slot_id: str
    channel_id: str
    artifact: DraftArtifact
    hosted_media_url: str
    title: str
    authorization_id: str
    scheduled_for: datetime
    had_confirmed_channel: bool


@dataclass(frozen=True)
class _ChannelDeliveryQueue:
    """The oldest actionable item or the evidence that freezes one channel."""

    pending: _PendingChannelDelivery | None = None
    hold: str | None = None


@dataclass(frozen=True)
class _ContinuationResult:
    """Receipts and durable follow-up state from one FIFO continuation pass."""

    receipts: tuple[BufferPostReceipt, ...]
    completed_slots: tuple[str, ...]
    blockers: tuple[tuple[str, str], ...]
    post_calls: int


PublisherFactory = Callable[[WorkerConfig], Publisher]

# Hosts one staged render and returns its public URL (and a thumbnail URL,
# unused by this module). `None` — the default everywhere except the live CLI
# entrypoint — means exactly what it always has: `hosted_media` is strict
# pre-validated input and nothing calls out to fill it. Passing one is what
# makes filling it automatic; see `_host_pending_media`.
MediaHoster = Callable[[Path], tuple[str, str]]


class RankForgeDraftProducer:
    """Direct, non-shell composition of RankForge's source/edit/stage APIs."""

    def produce(
        self,
        *,
        topic: str,
        manifest_path: Path,
        candidate_count: int,
        slot_id: str,
        now: datetime,
    ) -> Path:
        from .editing import edit_project
        from .publish import publish_project
        from .sourcing import source_clips_from_manifest

        project_dir = self._new_project(
            topic=topic,
            candidate_count=candidate_count,
            slot_id=slot_id,
            now=now,
            source_mode="reviewed_manifest",
        )
        project = json.loads((project_dir / "project.json").read_text())
        ranking_count = int(project["count"])
        records = source_clips_from_manifest(
            project_dir,
            manifest_path,
            ranking_count,
        )
        if len(records) != ranking_count:
            raise WorkerExecutionError(
                "reviewed manifest produced "
                f"{len(records)}/{ranking_count} eligible recent clips"
            )
        edit_project(project_dir)
        return publish_project(project_dir)

    def produce_private(
        self,
        *,
        topic: str,
        candidate_count: int,
        slot_id: str,
        now: datetime,
    ) -> Path:
        """Automatically source and stage one explicitly non-publishable draft."""

        from .editing import edit_project
        from .publish import publish_project
        from .sourcing import source_clips

        project_dir = self._new_project(
            topic=topic,
            candidate_count=candidate_count,
            slot_id=slot_id,
            now=now,
            source_mode="automatic_metadata_gated_private",
        )
        project = json.loads((project_dir / "project.json").read_text())
        ranking_count = int(project["count"])
        records = source_clips(
            project_dir,
            topic,
            ranking_count,
            query_extra="funny viral recent creator clip",
        )
        if len(records) != ranking_count:
            raise WorkerExecutionError(
                "automatic sourcing produced "
                f"{len(records)}/{ranking_count} eligible fresh clips; "
                f"all {ranking_count} are required"
            )

        # Discovery metadata can name a licence, but it is not evidence of a
        # transferable publication right.  Preserve the claim for review while
        # forcing every automatic source to remain private and non-publishable.
        for record in records:
            record["discovered_license"] = str(record.get("license") or "unknown")
            record["rights_status"] = "private_review_only"
            record["private_review_only"] = True
            record["publishable"] = False
            record["rights_evidence"] = None
        _atomic_write_json(project_dir / "clips.json", records)

        edit_project(project_dir)
        return publish_project(project_dir)

    @staticmethod
    def _new_project(
        *,
        topic: str,
        candidate_count: int,
        slot_id: str,
        now: datetime,
        source_mode: str,
    ) -> Path:
        from .experiments import assign_experiment

        ensure_dirs()
        timestamp = now.astimezone(timezone.utc).strftime("%Y%m%d-%H%M%S")
        slot_suffix = slot_id.rsplit("#", 1)[-1]
        base = f"{slugify(topic)}-auto-{timestamp}-{slot_suffix}"
        project_dir: Path | None = None
        slug = base
        for attempt in range(1, 100):
            if attempt > 1:
                slug = f"{base}-{attempt}"
            candidate = PROJECTS_DIR / slug
            try:
                candidate.mkdir(parents=True, exist_ok=False)
            except FileExistsError:
                continue
            project_dir = candidate
            break
        if project_dir is None:
            raise WorkerExecutionError(
                f"could not create a unique RankForge project for {slot_id}"
            )

        # The autonomous publisher still transports one staged byte sequence to
        # its configured Buffer destinations.  Treat TikTok as the primary
        # creative profile for this shared artifact; analytics nevertheless
        # records TikTok and YouTube outcomes independently, and a platform
        # winner can be selected for the next render without mixing their data.
        experiment = assign_experiment(slug=slug, topic=topic, platform="tiktok")
        project = {
            "topic": topic,
            "slug": slug,
            "count": experiment.ranking_count,
            "source_candidate_count": candidate_count,
            "privacy": "private",
            "created_at": now.astimezone(timezone.utc).isoformat(),
            "autonomy_slot_id": slot_id,
            "source_mode": source_mode,
            "platform": experiment.platform,
            "experiment": experiment.to_dict(),
        }
        _atomic_write_json(project_dir / "project.json", project)
        return project_dir


class _BufferPublisher:
    """Expose Buffer's media verifier as an explicit pre-claim seam."""

    def __init__(self, adapter: BufferMcpAdapter) -> None:
        self.adapter = adapter

    def connect(self) -> BufferReadiness:
        return self.adapter.connect()

    def scheduled_posts(
        self,
        *,
        channel_ids: Sequence[str],
        due_at_start: datetime,
        due_at_end: datetime,
    ) -> tuple[BufferScheduledPost, ...]:
        return self.adapter.scheduled_posts(
            channel_ids=channel_ids,
            due_at_start=due_at_start,
            due_at_end=due_at_end,
        )

    def verify_hosted_media(
        self,
        media_url: str,
        sha256: str,
        size: int,
    ) -> None:
        self.adapter.media_verifier(media_url, sha256, size)

    def schedule_video(
        self,
        request: BufferPostRequest,
    ) -> BufferPostReceipt:
        return self.adapter.schedule_video(request)

    def channel_services(self) -> dict[str, str]:
        return self.adapter.channel_services()


def default_config() -> dict[str, Any]:
    """Return a fresh non-secret default configuration payload."""

    return {
        "schema_version": CONFIG_SCHEMA_VERSION,
        "enabled": True,
        "buffer_organization_id": DEFAULT_BUFFER_ORGANIZATION_ID,
        "buffer_channel_ids": [],
        "topics": list(DEFAULT_TOPICS),
        "reviewed_manifest_dir": str(DEFAULT_REVIEWED_MANIFEST_DIR),
        "hosted_media": {},
        "schedule": {
            "timezone": DEFAULT_TIMEZONE,
            "window_start": "09:00",
            "window_end": "20:00",
            "minimum_posts": 2,
            "maximum_posts": 3,
            "minimum_spacing_minutes": 180,
            "maximum_spacing_minutes": 240,
            "topic_cooldown_days": 30,
        },
    }


def save_config(
    state_dir: Path | str,
    payload: Mapping[str, Any],
) -> WorkerConfig:
    """Strictly validate and atomically save non-secret worker configuration."""

    root = _state_root(state_dir)
    config = _parse_config(payload)
    _atomic_write_json(root / _CONFIG_FILENAME, config.to_payload())
    return load_config(root)


def load_config(state_dir: Path | str) -> WorkerConfig:
    """Load configuration, creating the safe default when it is absent."""

    root = _state_root(state_dir)
    path = root / _CONFIG_FILENAME
    if not path.exists():
        if path.is_symlink():
            raise WorkerConfigurationError(f"configuration path is a symlink: {path}")
        _atomic_write_json(path, default_config())
    payload = _read_json(path, purpose="worker configuration")
    return _parse_config(payload)


def status(
    state_dir: Path | str,
    *,
    now: datetime | None = None,
    publisher_factory: PublisherFactory | None = None,
) -> dict[str, Any]:
    """Report today's plan and exact blockers without claiming or posting."""

    # Local, matching every other use in this module (the two modules import
    # each other and a top-level import would be circular).
    from .publish import owner_assumed_risk

    instant = _aware_now(now)
    root = _state_root(state_dir)
    try:
        config = load_config(root)
    except AutonomyWorkerError as error:
        return _status_error(root, instant, "config_invalid", str(error))

    store = AutonomyStateStore(root / _STATE_FILENAME, policy=config.policy)
    try:
        plan = store.daily_plan(now=instant)
        if plan is None:
            plan = store.ensure_daily_plan(config.topics, now=instant)
    except (
        AutonomyWorkerError,
        NoEligibleTopicError,
        RuntimeError,
        ValueError,
    ) as error:
        return _status_error(
            root,
            instant,
            "daily_plan_unavailable",
            str(error),
        )

    blockers: list[str] = []
    snapshot = store.readonly_snapshot()
    active = _active_claim(snapshot)
    if active is not None:
        blockers.append(
            _blocker(
                "unresolved_claim",
                f"{active['slot_id']} has an unresolved prior attempt",
            )
        )

    target = _next_planned_slot(plan)
    if not config.enabled:
        blockers.append(_blocker("autonomy_disabled", "config.enabled is false"))

    private_drafts: list[PrivateDraftReceipt] = []
    try:
        private_drafts = _private_drafts_for_plan(root, plan)
    except WorkerPreflightError as error:
        blockers.append(str(error))

    reviewed: ReviewedManifest | None = None
    reviewed_error: WorkerPreflightError | None = None
    try:
        reviewed = _find_reviewed_manifest(
            config.reviewed_manifest_dir,
            _slot_topic(plan, target),
            now=instant,
        )
    except WorkerPreflightError as error:
        reviewed_error = error
        # A missing human rights review is not a blocker when the owner has
        # taken that exposure onto himself.
        #
        # `run_due` already honours the switch — it routes past the review and
        # publishes the private draft. This STATUS call did not, so `blockers`
        # kept reporting "no human-reviewed manifest matches today's topic"
        # and Eevee read it back to him as "someone needs to clear the rights
        # on the clips". His answer, four times over: "fuck the rights review",
        # and: "You're not going to get copyrighted by clipping popular
        # streamers and ranking them. In fact, they encourage it."
        #
        # Reporting a blocker the code no longer enforces is worse than either
        # enforcing it or dropping it, because it sends him to fix something
        # that is not what is stopping him. The real blocker — hosted media,
        # sourcing, Buffer — is still reported, below, and is what he needs.
        if not owner_assumed_risk():
            blockers.append(str(error))

    publisher: Publisher | None = None
    needs_buffer_readiness = reviewed is not None or owner_assumed_risk()
    if needs_buffer_readiness and not config.buffer_channel_ids:
        blockers.append(
            _blocker(
                "buffer_channels_missing",
                "buffer_channel_ids is an empty explicit allow-list",
            )
        )
    if needs_buffer_readiness and config.enabled and config.buffer_channel_ids:
        # `status` is a REPORT, not a probe.
        #
        # It is called by the 15-minute poll, by Eevee mid-conversation, and by
        # every agent that wants to know where things stand — comfortably 96+
        # times a day against a Buffer budget that only has to cover eight
        # publishes. Until 2026-08-11 each of those calls did a full `connect()`
        # (four Buffer requests, one of them the account lookup Buffer
        # rate-limits), which is how a diagnostic ended up being the thing that
        # took the channel down for eight hours at a time.
        #
        # Constructing a publisher is free; only `connect()` spends. So the
        # object is still built for the hosted-media check below, and the
        # network question is answered from the shared budget instead.
        budget = BufferBudget(root)
        cooling_until = budget.cooldown_until()
        cached = budget.cached_verification(
            verification_fingerprint(
                config.buffer_organization_id,
                config.buffer_channel_ids,
            )
        )
        if cooling_until is not None:
            blockers.append(
                _blocker(
                    "buffer_cooling_down",
                    "Buffer rate limit in effect until "
                    + cooling_until.astimezone().isoformat(timespec="seconds")
                    + "; due slots route to the manual-upload queue rather "
                    "than being lost",
                )
            )
        elif cached is None:
            # A cooldown means every Buffer call must be a no-op.  Building
            # the default adapter is not harmless here: it resolves the API
            # key first, so a read-only status check could fail (or touch the
            # Keychain) before it reported the cached penalty.
            try:
                publisher = _make_publisher(config, publisher_factory, root)
            except BufferMcpConfigurationError as error:
                blockers.append(_blocker("buffer_not_ready", _safe_error(error)))
            # No recent proof and no penalty in force: this is the one case
            # worth paying a probe for, and with a 12-hour TTL it happens about
            # twice a day instead of ninety-six times.
            if publisher is not None:
                try:
                    _verify_buffer_readiness(publisher.connect(), config)
                except BufferCoolingDown as error:
                    blockers.append(_blocker("buffer_cooling_down", str(error)))
                except Exception as error:  # noqa: BLE001 - injected/provider errors
                    blockers.append(_blocker("buffer_not_ready", _safe_error(error)))

    prepared: DraftArtifact | None = None
    if target is not None and reviewed is not None:
        try:
            prepared = _prepared_artifact(
                root,
                target.slot_id,
                _slot_topic(plan, target),
                reviewed,
            )
        except WorkerPreflightError as error:
            blockers.append(str(error))

        if prepared is None:
            blockers.append(
                _blocker(
                    "draft_not_prepared",
                    "run-due must stage the reviewed draft before its exact "
                    "hosted-media SHA-256 can be selected",
                )
            )
        else:
            hosted_url = config.hosted_media.get(prepared.video_sha256)
            if hosted_url is None:
                blockers.append(
                    _blocker(
                        "hosted_media_missing",
                        "config.hosted_media has no URL for staged SHA-256 "
                        f"{prepared.video_sha256}",
                    )
                )
            elif publisher is not None:
                try:
                    publisher.verify_hosted_media(
                        hosted_url,
                        prepared.video_sha256,
                        prepared.video_file.stat().st_size,
                    )
                except Exception as error:  # noqa: BLE001 - provider verifier
                    blockers.append(
                        _blocker(
                            "hosted_media_not_ready",
                            _safe_error(error),
                        )
                    )

    if reviewed_error is not None and target is not None:
        if not any(receipt.slot_id == target.slot_id for receipt in private_drafts):
            # Same reason as above: with the switch on this draft is not
            # waiting for a rights review, it is simply not staged yet. Saying
            # "rights-review draft" describes a step that no longer runs.
            blockers.append(
                _blocker(
                    "draft_not_staged_yet",
                    "the due worker will source and stage the draft for "
                    f"{target.slot_id}",
                )
                if owner_assumed_risk()
                else _blocker(
                    "automatic_private_draft_pending",
                    "the due worker will use expanded metadata-gated sourcing "
                    "and stage a private rights-review draft for "
                    f"{target.slot_id}",
                )
            )
    if target is not None:
        blockers.extend(
            receipt.outcome_reason
            for receipt in private_drafts
            if receipt.slot_id == target.slot_id
        )

    # A slot that ran out of retries has to arrive HERE, at the top level of the
    # one command that is required before answering any publishing question.
    # "Never retry forever silently" is only half the rule; the other half is
    # that the moment it stops retrying, someone is told.
    blockers.extend(_escalated_blockers(root, plan))

    return _status_payload(
        root=root,
        instant=instant,
        config=config,
        plan=plan,
        blockers=blockers,
        prepared=prepared,
        private_drafts=private_drafts,
    )


def prepare_upcoming(
    state_dir: Path | str,
    *,
    now: datetime | None = None,
    lead_minutes: int = DEFAULT_PREPARE_LEAD_MINUTES,
    window_minutes: int = DEFAULT_PREPARE_WINDOW_MINUTES,
    producer: DraftProducer | None = None,
    private_producer: PrivateDraftProducer | None = None,
    media_hoster: MediaHoster | None = None,
) -> dict[str, Any]:
    """Stage the exact slot roughly an hour out without claiming or posting.

    The due worker remains the only owner of slot transitions and Buffer.  This
    producer only commits the daily plan, writes the existing prepared/private
    registry, and optionally hosts those exact bytes.  Repeated launchd ticks
    therefore reuse one artifact instead of rendering a replacement.
    """

    instant = _aware_now(now)
    root = _state_root(state_dir)
    reviewed_producer = producer or RankForgeDraftProducer()
    automatic_producer = private_producer
    if automatic_producer is None and hasattr(
        reviewed_producer,
        "produce_private",
    ):
        automatic_producer = reviewed_producer  # type: ignore[assignment]

    with _worker_lock(root) as acquired:
        if not acquired:
            return {
                "result": "blocked",
                "slot_id": None,
                "slot_status": None,
                "blockers": [
                    _blocker(
                        "worker_busy",
                        "another autonomy worker owns the execution lock",
                    )
                ],
                "post_calls": 0,
            }
        return _prepare_upcoming_locked(
            root,
            instant,
            lead_minutes,
            window_minutes,
            reviewed_producer,
            automatic_producer,
            media_hoster,
        )


def _prepare_upcoming_locked(
    root: Path,
    instant: datetime,
    lead_minutes: int,
    window_minutes: int,
    producer: DraftProducer,
    private_producer: PrivateDraftProducer | None,
    media_hoster: MediaHoster | None,
) -> dict[str, Any]:
    if (
        isinstance(lead_minutes, bool)
        or not isinstance(lead_minutes, int)
        or lead_minutes < 1
        or lead_minutes > 24 * 60
        or isinstance(window_minutes, bool)
        or not isinstance(window_minutes, int)
        or window_minutes < 0
        or window_minutes > lead_minutes
    ):
        return _planned_blocked(
            None,
            "prepare_window_invalid",
            "lead_minutes must be 1-1440 and window_minutes must be "
            "between zero and lead_minutes",
        )

    try:
        config = load_config(root)
    except AutonomyWorkerError as error:
        return _planned_blocked(None, "config_invalid", str(error))
    if not config.enabled:
        return _planned_blocked(
            None,
            "autonomy_disabled",
            "config.enabled is false",
        )

    store = AutonomyStateStore(root / _STATE_FILENAME, policy=config.policy)
    try:
        target = _preparation_target(
            store,
            config,
            instant=instant,
            lead_minutes=lead_minutes,
            window_minutes=window_minutes,
        )
    except Exception as error:  # noqa: BLE001 - plan/config boundaries vary
        return _planned_blocked(
            None,
            "daily_plan_unavailable",
            _safe_error(error),
        )
    if target is None:
        return {
            "result": "idle",
            "reason": "no_slot_in_prepare_window",
            "checked_at": instant.astimezone(timezone.utc).isoformat(),
            "post_calls": 0,
        }
    plan, slot = target
    topic = _slot_topic(plan, slot)

    try:
        reviewed = _find_reviewed_manifest(
            config.reviewed_manifest_dir,
            topic,
            now=instant,
        )
    except WorkerPreflightError as error:
        if private_producer is None:
            return _planned_blocked(slot.slot_id, error.code, error.detail)
        return _prepare_private_artifact(
            root=root,
            config=config,
            slot=slot,
            topic=topic,
            instant=instant,
            producer=private_producer,
            media_hoster=media_hoster,
            reviewed_manifest_error=error,
        )

    try:
        artifact = _prepared_artifact(
            root,
            slot.slot_id,
            topic,
            reviewed,
        )
    except WorkerPreflightError as error:
        return _planned_blocked(slot.slot_id, error.code, error.detail)

    produced = artifact is None
    if artifact is None:
        try:
            stage_dir = producer.produce(
                topic=topic,
                manifest_path=reviewed.path,
                candidate_count=reviewed.candidate_count,
                slot_id=slot.slot_id,
                now=instant,
            )
            artifact = _validate_staged_artifact(
                Path(stage_dir),
                expected_topic=topic,
            )
            _save_prepared_artifact(
                root,
                slot.slot_id,
                topic,
                reviewed,
                artifact,
                instant,
            )
        except SystemExit as error:
            return _planned_blocked(
                slot.slot_id,
                "draft_production_failed",
                f"RankForge exited with status {error.code}",
            )
        except Exception as error:  # noqa: BLE001 - render boundaries vary
            return _planned_blocked(
                slot.slot_id,
                "draft_production_failed",
                _safe_error(error),
            )

    hosted_url = config.hosted_media.get(artifact.video_sha256)
    if hosted_url is None and media_hoster is not None:
        hosted_url = _host_pending_media(root, artifact, media_hoster)
    if hosted_url is None:
        return {
            **_planned_blocked(
                slot.slot_id,
                "hosted_media_missing",
                "the exact prepared bytes were staged but not hosted",
            ),
            **_prepared_result_fields(
                slot=slot,
                topic=topic,
                artifact=artifact,
                source_mode="reviewed_manifest",
                produced=produced,
                hosted_url=None,
            ),
        }
    return {
        "result": "prepared",
        "slot_status": "planned",
        "post_calls": 0,
        **_prepared_result_fields(
            slot=slot,
            topic=topic,
            artifact=artifact,
            source_mode="reviewed_manifest",
            produced=produced,
            hosted_url=hosted_url,
        ),
    }


def _prepare_private_artifact(
    *,
    root: Path,
    config: WorkerConfig,
    slot: ScheduledSlot,
    topic: str,
    instant: datetime,
    producer: PrivateDraftProducer,
    media_hoster: MediaHoster | None,
    reviewed_manifest_error: WorkerPreflightError,
) -> dict[str, Any]:
    from .publish import owner_assumed_risk

    try:
        receipt = _private_draft_for_slot(
            root,
            slot.slot_id,
            expected_topic=topic,
        )
    except WorkerPreflightError as error:
        return _planned_blocked(slot.slot_id, error.code, error.detail)

    produced = receipt is None
    if receipt is None:
        try:
            stage_dir = producer.produce_private(
                topic=topic,
                candidate_count=DEFAULT_AUTOMATIC_CLIP_COUNT,
                slot_id=slot.slot_id,
                now=instant,
            )
            artifact = _validate_private_staged_artifact(
                Path(stage_dir),
                expected_topic=topic,
            )
            reason = (
                _blocker(
                    "owner_assumed_risk_publish_blocked",
                    "prepared at T-60; publication is deferred to the exact slot",
                )
                if owner_assumed_risk()
                else _private_rights_review_reason(artifact)
            )
            receipt = _save_private_draft(
                root,
                slot_id=slot.slot_id,
                topic=topic,
                artifact=artifact,
                reviewed_manifest_blocker=str(reviewed_manifest_error),
                outcome_reason=reason,
                instant=instant,
            )
        except SystemExit as error:
            return _planned_blocked(
                slot.slot_id,
                "automatic_private_draft_failed",
                f"RankForge exited with status {error.code}",
            )
        except Exception as error:  # noqa: BLE001 - render boundaries vary
            return _planned_blocked(
                slot.slot_id,
                "automatic_private_draft_failed",
                _safe_error(error),
            )

    artifact = receipt.artifact
    hosted_url = config.hosted_media.get(artifact.video_sha256)
    if owner_assumed_risk() and hosted_url is None and media_hoster is not None:
        hosted_url = _host_pending_media(root, artifact, media_hoster)
    if owner_assumed_risk() and hosted_url is None:
        return {
            **_planned_blocked(
                slot.slot_id,
                "hosted_media_missing",
                "the exact private-lane bytes were staged but not hosted",
            ),
            **_prepared_result_fields(
                slot=slot,
                topic=topic,
                artifact=artifact,
                source_mode="automatic_metadata_gated_private",
                produced=produced,
                hosted_url=None,
            ),
        }
    return {
        "result": "prepared",
        "slot_status": "planned",
        "post_calls": 0,
        "reviewed_manifest_blocker": receipt.reviewed_manifest_blocker,
        **_prepared_result_fields(
            slot=slot,
            topic=topic,
            artifact=artifact,
            source_mode="automatic_metadata_gated_private",
            produced=produced,
            hosted_url=hosted_url,
        ),
    }


def _prepared_result_fields(
    *,
    slot: ScheduledSlot,
    topic: str,
    artifact: DraftArtifact | PrivateDraftArtifact,
    source_mode: str,
    produced: bool,
    hosted_url: str | None,
) -> dict[str, Any]:
    return {
        "slot_id": slot.slot_id,
        "scheduled_for": slot.scheduled_for.isoformat(),
        "topic": topic,
        "source_mode": source_mode,
        "prepared_stage": str(artifact.stage_dir),
        "prepared_video": str(artifact.video_file),
        "prepared_video_sha256": artifact.video_sha256,
        "produced": produced,
        "hosted_media_url": hosted_url,
    }


def _preparation_target(
    store: AutonomyStateStore,
    config: WorkerConfig,
    *,
    instant: datetime,
    lead_minutes: int,
    window_minutes: int,
) -> tuple[DailyPlan, ScheduledSlot] | None:
    """Commit and return the planned slot worth producing for now.

    # Overdue slots are prepared too, and that is not a widening of the band

    The band is `[now + lead - window, now + lead + window]`, and the CLI
    refuses `window_minutes > lead_minutes`, so it can never reach backwards.
    A slot that has passed its scheduled time is therefore unpreparable — for
    ever, by construction.

    That is not a harmless gap. On 2026-08-10 slot #4 published two hours late,
    which pushed slot #5 behind the three-hour spacing gate; by the time #5 was
    allowed to publish its scheduled time was 135 minutes gone, so the T-60
    prepare had long since skipped it and the due worker had to source five
    clips and render a video before it could post anything. That is another
    ~40 minutes added at publish time, to every remaining slot, compounding all
    night — the difference between a day that runs late and a day that loses
    its last slot.

    So an overdue slot that is still `planned` counts as in-band. Its real
    publish moment is now, not the time printed in the plan, and producing for
    it is exactly what this function is for. The earliest one wins, because
    publishing runs in slot order.
    """

    zone_for_overdue = ZoneInfo(config.policy.timezone_name)
    today_local = instant.astimezone(zone_for_overdue).date()
    overdue: list[tuple[datetime, DailyPlan, ScheduledSlot]] = []
    for local_date in (today_local - timedelta(days=1), today_local):
        for index, scheduled_for in enumerate(
            schedule_for_date(local_date, config.policy),
            start=1,
        ):
            if scheduled_for.astimezone(timezone.utc) > instant.astimezone(timezone.utc):
                continue
            # Never manufacture yesterday's plan merely because this recovery
            # scan is looking for an overdue slot.  An existing overdue plan is
            # eligible; an absent one is historical fiction and would pre-empt
            # today's correctly pre-produced T-60 artifact.
            try:
                plan = store.daily_plan(now=scheduled_for)
            except Exception:  # noqa: BLE001 - a missing plan is simply not a target
                continue
            if plan is None:
                continue
            slot_id = f"{local_date.isoformat()}#{index}"
            slot = next(
                (candidate for candidate in plan.slots if candidate.slot_id == slot_id),
                None,
            )
            if slot is not None and slot.status == "planned":
                overdue.append((scheduled_for, plan, slot))
    if overdue:
        overdue.sort(key=lambda entry: entry[0])
        _, plan, slot = overdue[0]
        return plan, slot

    earliest = instant + timedelta(minutes=lead_minutes - window_minutes)
    latest = instant + timedelta(minutes=lead_minutes + window_minutes)
    zone = ZoneInfo(config.policy.timezone_name)
    today = instant.astimezone(zone).date()
    for local_date in (today, today + timedelta(days=1)):
        for index, scheduled_for in enumerate(
            schedule_for_date(local_date, config.policy),
            start=1,
        ):
            scheduled_utc = scheduled_for.astimezone(timezone.utc)
            if not earliest.astimezone(timezone.utc) <= scheduled_utc <= latest.astimezone(
                timezone.utc
            ):
                continue
            plan = store.ensure_daily_plan(config.topics, now=scheduled_for)
            slot_id = f"{local_date.isoformat()}#{index}"
            slot = next(
                (candidate for candidate in plan.slots if candidate.slot_id == slot_id),
                None,
            )
            if slot is None or slot.status != "planned":
                return None
            return plan, slot
    return None


def run_due(
    state_dir: Path | str,
    *,
    now: datetime | None = None,
    producer: DraftProducer | None = None,
    private_producer: PrivateDraftProducer | None = None,
    publisher_factory: PublisherFactory | None = None,
    media_hoster: MediaHoster | None = None,
) -> dict[str, Any]:
    """Prepare and cross-post at most one due slot.

    All local and read-only remote prerequisites are checked before the claim.
    Any destination whose Buffer mutation may have started becomes a hard hold;
    other independently journaled channel lanes can continue safely.
    """

    instant = _aware_now(now)
    root = _state_root(state_dir)
    reviewed_producer = producer or RankForgeDraftProducer()
    automatic_producer = private_producer
    if automatic_producer is None and hasattr(
        reviewed_producer,
        "produce_private",
    ):
        automatic_producer = reviewed_producer  # type: ignore[assignment]
    with _worker_lock(root) as acquired:
        if not acquired:
            return {
                "result": "blocked",
                "blockers": [
                    _blocker(
                        "worker_busy",
                        "another autonomy worker owns the execution lock",
                    )
                ],
            }
        return _run_due_locked(
            root,
            instant,
            reviewed_producer,
            automatic_producer,
            publisher_factory,
            media_hoster,
        )


def repair_interrupted_failures(
    state_dir: Path | str,
    *,
    now: datetime | None = None,
) -> dict[str, Any]:
    """Repair only legacy local interruptions; never source, render, or post."""

    instant = _aware_now(now)
    root = _state_root(state_dir)
    with _worker_lock(root) as acquired:
        if not acquired:
            return {
                "result": "blocked",
                "repaired_slots": [],
                "post_calls": 0,
                "blockers": [
                    _blocker(
                        "worker_busy",
                        "another autonomy worker owns the execution lock",
                    )
                ],
            }
        try:
            config = load_config(root)
            store = AutonomyStateStore(root / _STATE_FILENAME, policy=config.policy)
            plan = store.daily_plan(now=instant)
            repaired = (
                _repair_legacy_interrupted_failures(
                    root=root,
                    store=store,
                    plan=plan,
                    instant=instant,
                )
                if plan is not None
                else ()
            )
        except Exception as error:  # noqa: BLE001 - a repair must report, not guess
            return {
                "result": "blocked",
                "repaired_slots": [],
                "post_calls": 0,
                "blockers": [
                    _blocker("interrupted_repair_failed", _safe_error(error))
                ],
            }
    return {
        "result": "repaired" if repaired else "idle",
        "repaired_slots": list(repaired),
        "post_calls": 0,
    }


def _run_due_locked(
    root: Path,
    instant: datetime,
    producer: DraftProducer,
    private_producer: PrivateDraftProducer | None,
    publisher_factory: PublisherFactory | None,
    media_hoster: MediaHoster | None = None,
) -> dict[str, Any]:
    try:
        config = load_config(root)
    except AutonomyWorkerError as error:
        return _planned_blocked(
            None,
            "config_invalid",
            str(error),
        )

    store = AutonomyStateStore(root / _STATE_FILENAME, policy=config.policy)
    try:
        plan = store.ensure_daily_plan(config.topics, now=instant)
    except (NoEligibleTopicError, ValueError, RuntimeError) as error:
        return _planned_blocked(
            None,
            "daily_plan_unavailable",
            str(error),
        )

    try:
        repaired_legacy_slots = _repair_legacy_interrupted_failures(
            root=root,
            store=store,
            plan=plan,
            instant=instant,
        )
        if repaired_legacy_slots:
            # `plan` is immutable and predates the recovery write.  Re-read it
            # so this same tick can work the newly owed slot rather than waiting
            # another scheduler interval.
            plan = store.ensure_daily_plan(config.topics, now=instant)
    except Exception as error:  # noqa: BLE001 - migration ambiguity blocks safely
        return _planned_blocked(
            None,
            "interrupted_repair_failed",
            _safe_error(error),
        )

    snapshot = store.snapshot()
    active = _active_claim(snapshot)
    if active is not None:
        if active["claimant"] != WORKER_CLAIMANT:
            return _planned_blocked(
                active["slot_id"],
                "unresolved_foreign_claim",
                "another claimant owns the unresolved slot",
            )
        try:
            private_receipt = _private_draft_for_slot(
                root,
                active["slot_id"],
                expected_topic=active["topic"],
            )
        except WorkerPreflightError as error:
            private_receipt = None
            private_receipt_error = str(error)
        else:
            private_receipt_error = None
        if private_receipt is not None:
            outcome = store.mark_blocked(
                active["claim_id"],
                private_receipt.outcome_reason,
                at=max(instant, active["claimed_at"]),
            )
            return _private_draft_result(
                outcome.slot_id,
                private_receipt,
                recovered=True,
            )
        try:
            journal_attempt = _journal_attempt(
                root,
                active["claim_id"],
            )
        except Exception as error:  # noqa: BLE001 - fail terminally below
            journal_attempt = {
                "status": "journal_invalid",
                "detail": _safe_error(error),
            }
        if (
            journal_attempt is not None
            and journal_attempt.get("status") == "posted"
            and isinstance(journal_attempt.get("publication_id"), str)
            and journal_attempt["publication_id"]
        ):
            outcome = store.mark_posted(
                active["claim_id"],
                journal_attempt["publication_id"],
                at=max(instant, active["claimed_at"]),
            )
            return {
                "result": "posted",
                "slot_id": outcome.slot_id,
                "slot_status": "posted",
                "publication_id": outcome.publication_id,
                "post_calls": 0,
                "recovered_from_journal": True,
            }
        return _resolve_interrupted_claim(
            root=root,
            store=store,
            claim=_slot_claim_from_active(active),
            journal_attempt=journal_attempt,
            instant=instant,
            private_receipt_error=private_receipt_error,
        )

    due_slot = _earliest_due_planned_slot(plan, instant)
    if due_slot is None:
        idle_result: dict[str, Any] = {
            "result": "idle",
            "local_date": plan.local_date.isoformat(),
            # There is no slot to dereference on an idle tick.  ``_slot_topic``
            # is defensive about ``None``, but spelling out the plan fallback
            # here keeps this response independent of that implementation detail.
            "topic": plan.topic,
            "slots": _slot_payloads(plan, instant),
            "post_calls": 0,
        }
        if not config.enabled or not config.buffer_channel_ids:
            return idle_result
        return _resume_idle_channel_deliveries(
            root=root,
            config=config,
            publisher_factory=publisher_factory,
            instant=instant,
            idle_result=idle_result,
        )

    if not config.enabled:
        return _planned_blocked(
            due_slot.slot_id,
            "autonomy_disabled",
            "config.enabled is false",
        )

    # Preparation owns the artifact choice for this exact slot.  In
    # particular, a private-lane render staged at T-60 must not be silently
    # replaced by a reviewed-manifest render that appeared later.
    try:
        prepared_private = _private_draft_for_slot(
            root,
            due_slot.slot_id,
            expected_topic=_slot_topic(plan, due_slot),
        )
    except WorkerPreflightError as error:
        return _planned_blocked(due_slot.slot_id, error.code, error.detail)
    if prepared_private is not None:
        return _run_existing_private_draft_due(
            root=root,
            store=store,
            config=config,
            due_slot=due_slot,
            instant=instant,
            receipt=prepared_private,
            publisher_factory=publisher_factory,
            media_hoster=media_hoster,
        )

    try:
        reviewed = _find_reviewed_manifest(
            config.reviewed_manifest_dir,
            _slot_topic(plan, due_slot),
            now=instant,
        )
    except WorkerPreflightError as error:
        if private_producer is not None:
            return _run_private_draft_due(
                root=root,
                store=store,
                config=config,
                plan=plan,
                due_slot=due_slot,
                instant=instant,
                producer=private_producer,
                publisher_factory=publisher_factory,
                media_hoster=media_hoster,
                reviewed_manifest_error=error,
            )
        return _planned_blocked(
            due_slot.slot_id,
            error.code,
            error.detail,
        )

    # Buffer is deprecated, and that must not stop the worker WORKING.
    #
    # An empty `buffer_channel_ids` is deliberate: YouTube publishes through the
    # Data API and TikTok through its connector, neither of which this worker
    # can drive. But the Buffer readiness check sat in front of sourcing, so
    # `run-due` refused the slot before it made anything — `result: blocked`,
    # `post_calls: 0`, nothing staged. Its own status text promised the opposite
    # ("the due worker will source and stage the draft"), and on 2026-08-12 two
    # slots sat all morning waiting for a render no code path could ever build.
    #
    # A due slot with nothing rendered is a video dropped at day end. So when
    # there is no Buffer lane, do the half this worker still owns — source,
    # render, stage — and stop cleanly before publishing. The slot stays
    # `planned`, which is what `_awaiting_manual_upload` keys off together with
    # the empty allow-list to surface the finished render to whoever publishes.
    publish_lane_is_manual = not config.buffer_channel_ids
    publisher_lane = None
    if not publish_lane_is_manual:
        try:
            publisher_lane = _publisher_after_remote_spacing(
                config=config,
                slot=due_slot,
                publisher_factory=publisher_factory,
                root=root,
                now=instant,
            )
        except WorkerPreflightError as error:
            return _planned_blocked(
                due_slot.slot_id,
                error.code,
                error.detail,
            )

    remote_schedule = _remote_schedule_time(due_slot.scheduled_for, now=instant)

    try:
        artifact = _prepared_artifact(
            root,
            due_slot.slot_id,
            _slot_topic(plan, due_slot),
            reviewed,
        )
    except WorkerPreflightError as error:
        return _planned_blocked(
            due_slot.slot_id,
            error.code,
            error.detail,
        )

    if artifact is None:
        try:
            stage_dir = producer.produce(
                topic=_slot_topic(plan, due_slot),
                manifest_path=reviewed.path,
                candidate_count=reviewed.candidate_count,
                slot_id=due_slot.slot_id,
                now=instant,
            )
            artifact = _validate_staged_artifact(
                Path(stage_dir),
                expected_topic=_slot_topic(plan, due_slot),
            )
            _save_prepared_artifact(
                root,
                due_slot.slot_id,
                _slot_topic(plan, due_slot),
                reviewed,
                artifact,
                instant,
            )
        except SystemExit as error:
            return _planned_blocked(
                due_slot.slot_id,
                "draft_production_failed",
                f"RankForge exited with status {error.code}",
            )
        except Exception as error:  # noqa: BLE001 - pipeline boundaries vary
            return _planned_blocked(
                due_slot.slot_id,
                "draft_production_failed",
                _safe_error(error),
            )

    if publish_lane_is_manual:
        # Stop here, deliberately and successfully. Everything below this line
        # is Buffer's lane — hosted media, the remote spacing ledger, the claim,
        # the post — and none of it can run without channels. The video exists,
        # which is the part that was missing; publishing it is the cadence
        # agent's job through the YouTube API and the TikTok connector.
        #
        # The slot is left `planned` and unclaimed on purpose. A claim this
        # worker cannot resolve would read as an interrupted attempt to the next
        # tick, and `_awaiting_manual_upload` already surfaces a due `planned`
        # slot whose render is finished whenever the allow-list is empty.
        return {
            "result": "staged",
            "slot_id": due_slot.slot_id,
            "slot_status": "planned",
            "post_calls": 0,
            "prepared_stage": str(artifact.stage_dir),
            "prepared_video": str(artifact.video_file),
            "prepared_video_sha256": artifact.video_sha256,
            "blockers": [
                _blocker(
                    "publish_is_manual",
                    "buffer_channel_ids is empty by design; the render is "
                    "staged and awaits the YouTube API / TikTok connector",
                )
            ],
        }

    hosted_url = config.hosted_media.get(artifact.video_sha256)
    if hosted_url is None and media_hoster is not None:
        hosted_url = _host_pending_media(root, artifact, media_hoster)
        if hosted_url is not None:
            config = load_config(root)
    if hosted_url is None:
        return {
            **_planned_blocked(
                due_slot.slot_id,
                "hosted_media_missing",
                "config.hosted_media has no URL for staged SHA-256 "
                f"{artifact.video_sha256}",
            ),
            "prepared_stage": str(artifact.stage_dir),
            "prepared_video": str(artifact.video_file),
            "prepared_video_sha256": artifact.video_sha256,
        }

    try:
        publisher_lane.publisher.verify_hosted_media(
            hosted_url,
            artifact.video_sha256,
            artifact.video_file.stat().st_size,
        )
    except Exception as error:  # noqa: BLE001 - injected/provider verifier
        return _planned_blocked(
            due_slot.slot_id,
            "hosted_media_not_ready",
            _safe_error(error),
        )

    # Re-read every mutable local binding immediately before the claim.
    try:
        current_config = load_config(root)
        if current_config.fingerprint != config.fingerprint:
            raise WorkerPreflightError(
                "config_changed",
                "config.json changed during preflight; the next run will "
                "evaluate the new authorization",
            )
        current_manifest = _find_reviewed_manifest(
            config.reviewed_manifest_dir,
            _slot_topic(plan, due_slot),
            now=instant,
        )
        if current_manifest.sha256 != reviewed.sha256:
            raise WorkerPreflightError(
                "manifest_changed",
                "the reviewed manifest changed during preflight",
            )
        artifact = _validate_staged_artifact(
            artifact.stage_dir,
            expected_topic=_slot_topic(plan, due_slot),
            expected_sha256=artifact.video_sha256,
        )
    except WorkerPreflightError as error:
        return _planned_blocked(
            due_slot.slot_id,
            error.code,
            error.detail,
        )
    except Exception as error:  # noqa: BLE001 - all local bindings fail closed
        return _planned_blocked(
            due_slot.slot_id,
            "preclaim_revalidation_failed",
            _safe_error(error),
        )

    claim = store.claim_due_slot(claimant=WORKER_CLAIMANT, now=instant)
    if claim is None:
        return _planned_blocked(
            due_slot.slot_id,
            "slot_claim_lost",
            "the due slot changed before the atomic claim",
        )
    if claim.replayed:
        try:
            journal_attempt = _journal_attempt(root, claim.claim_id)
        except Exception as error:  # noqa: BLE001 - ambiguity stays terminal
            journal_attempt = {
                "status": "journal_invalid",
                "detail": _safe_error(error),
            }
        return _resolve_interrupted_claim(
            root=root,
            store=store,
            claim=claim,
            journal_attempt=journal_attempt,
            instant=instant,
        )
    if claim.slot_id != due_slot.slot_id:
        reason = (
            "claim_binding_mismatch: the claimed slot did not match the "
            "prepared draft; no remote call was made"
        )
        return _fail_slot_attempt(store, claim, reason, instant=instant)

    try:
        artifact = _validate_staged_artifact(
            artifact.stage_dir,
            # The slot's creator, for the same reason as the owner-risk path
            # below: `claim.topic` is the plan header, which is slot #1's topic
            # for every slot. Production staged this against `_slot_topic`.
            expected_topic=_slot_topic(plan, due_slot),
            expected_sha256=artifact.video_sha256,
        )
    except Exception as error:  # noqa: BLE001 - all local bindings fail closed
        # Still no remote call: the artifact changed under a claim that has not
        # been spent. Re-preparing it is exactly the "diagnose, fix, try again"
        # the owner asked for, so this parks the slot instead of retiring it.
        reason = _terminal_reason(
            "postclaim_artifact_changed",
            _safe_error(error),
            (),
        )
        return _fail_slot_attempt(store, claim, reason, instant=instant)

    return _publish_claimed_artifact(
        root=root,
        store=store,
        config=config,
        publisher=publisher_lane.publisher,
        eligible_channel_ids=publisher_lane.eligible_channel_ids,
        cadence_blocked_channels=dict(publisher_lane.blocked_channels),
        claim=claim,
        artifact=artifact,
        expected_topic=_slot_topic(plan, due_slot),
        hosted_url=hosted_url,
        manifest_sha256=reviewed.sha256,
        remote_schedule=remote_schedule,
        instant=instant,
    )


def _publish_claimed_artifact(
    *,
    root: Path,
    store: AutonomyStateStore,
    config: WorkerConfig,
    publisher: Publisher,
    eligible_channel_ids: Sequence[str],
    cadence_blocked_channels: Mapping[str, str],
    claim: SlotClaim,
    artifact: DraftArtifact,
    expected_topic: str,
    hosted_url: str,
    manifest_sha256: str,
    remote_schedule: datetime,
    instant: datetime,
) -> dict[str, Any]:
    """Journal, cross-post, and close one already-claimed slot.

    Extracted verbatim from the reviewed-manifest path so the owner-assumed-risk
    path in `_run_private_draft_due` reaches Buffer through exactly this code
    rather than a second, quietly divergent copy of it. Everything terminal
    lives here: no caller may mark the claim itself.
    """

    receipts: list[BufferPostReceipt] = []
    resumed_receipts: list[BufferPostReceipt] = []
    completed_pending_slots: list[str] = []
    continuation_blockers: dict[str, str] = {}
    post_calls = 0
    # One name for this post, used for the Buffer title, the publication
    # journal and the `uploads.log` line, so the record and the channel cannot
    # disagree about what was published.
    #
    # It is the SLOT's creator, never `claim.topic`. `claim_due_slot` copies
    # `plan["topic"]` onto the claim and `build_daily_plan` sets that to
    # `slots[0].topic`, so `claim.topic` names the day's FIRST creator for every
    # slot of the day. The same drift already had to be fixed twice, at the two
    # validators that re-read staged metadata; this is the third reader, and the
    # only one whose answer leaves the machine. Production stages against
    # `_slot_topic`, so the video really is about this slot's creator — sending
    # `claim.topic` put the wrong creator's name on it as the YouTube title.
    post_title = expected_topic
    eligible = tuple(eligible_channel_ids)
    if not eligible or any(
        channel_id not in config.buffer_channel_ids for channel_id in eligible
    ):
        raise WorkerExecutionError("publication lane has invalid eligible channels")
    if len(set(eligible)) != len(eligible):
        raise WorkerExecutionError("publication lane repeats an eligible channel")
    blocked = dict(cadence_blocked_channels)
    if set(eligible) | set(blocked) != set(config.buffer_channel_ids):
        raise WorkerExecutionError("publication lane does not cover every channel")
    if set(eligible) & set(blocked):
        raise WorkerExecutionError("publication lane both allows and blocks a channel")
    try:
        queues = _channel_delivery_queues(root, config.buffer_channel_ids)
    except Exception as error:  # noqa: BLE001 - a claimed slot must close terminally
        reason = _terminal_reason(
            "publication_queue_invalid",
            _safe_error(error),
            (),
        )
        return _fail_slot_attempt(store, claim, reason, instant=instant)
    deferred: dict[str, str] = {}
    direct_channels: list[str] = []
    for channel_id in eligible:
        queue = queues[channel_id]
        if queue.pending is not None:
            deferred[channel_id] = (
                f"this lane is delivering older pending slot "
                f"{queue.pending.slot_id}; {claim.slot_id} remains FIFO queued"
            )
        elif queue.hold is not None:
            deferred[channel_id] = f"channel continuation is held: {queue.hold}"
        else:
            direct_channels.append(channel_id)
    authorization_ids = {
        channel_id: (
            f"{claim.claim_id}.{hashlib.sha256(channel_id.encode()).hexdigest()[:16]}"
        )
        for channel_id in config.buffer_channel_ids
    }
    try:
        _journal_begin(
            root,
            claim=claim,
            topic=post_title,
            artifact=artifact,
            manifest_sha256=manifest_sha256,
            hosted_url=hosted_url,
            scheduled_for=remote_schedule,
            authorization_ids=authorization_ids,
            eligible_channel_ids=direct_channels,
            cadence_blocked_channels=blocked,
            deferred_channels=deferred,
            instant=instant,
        )
    except Exception as error:  # noqa: BLE001 - no mutation without journal
        # The journal is written BEFORE any Buffer call, so a failure here
        # means nothing left the machine and the slot is safe to try again.
        reason = _terminal_reason(
            "publication_journal_failed",
            _safe_error(error),
            (),
        )
        return _fail_slot_attempt(store, claim, reason, instant=instant)

    # Buffer IDs must be unique across the calls made by this tick.  Older test
    # transports (and some provider mocks) reuse synthetic IDs across separate
    # slots, so durable duplicate prevention is keyed by channel status and the
    # original authorization ID rather than assuming global ID uniqueness.
    seen_remote_ids: set[str] = set()
    current_errors: list[str] = []
    for channel_id in eligible:
        queue = queues[channel_id]
        if queue.hold is not None:
            continuation_blockers[channel_id] = queue.hold
            continue
        if queue.pending is not None:
            continuation = _resume_pending_channel_deliveries(
                root=root,
                config=config,
                publisher=publisher,
                eligible_channel_ids=(channel_id,),
                remote_schedule=remote_schedule,
                instant=instant,
                queues=queues,
                seen_remote_ids=seen_remote_ids,
            )
            resumed_receipts.extend(continuation.receipts)
            completed_pending_slots.extend(continuation.completed_slots)
            continuation_blockers.update(continuation.blockers)
            post_calls += continuation.post_calls
            continue

        authorization_id = authorization_ids[channel_id]
        request = BufferPostRequest(
            media_file=artifact.video_file,
            hosted_media_url=hosted_url,
            expected_sha256=artifact.video_sha256,
            caption=artifact.caption,
            channel_id=channel_id,
            scheduled_for=remote_schedule,
            authorization_id=authorization_id,
            source_rights=artifact.source_rights,
            # YouTube refuses a post without a title, and this path never
            # sent one: every automatic slot that cleared the rights and
            # approval gates died at Buffer with "Invalid post: YouTube
            # posts require a title., YouTube posts require a category."
            title=post_title,
        )
        try:
            _journal_channel(
                root,
                claim.claim_id,
                channel_id,
                status="calling",
                instant=instant,
                scheduled_for=remote_schedule,
            )
            post_calls += 1
            receipt = publisher.schedule_video(request)
            _validate_receipt(
                receipt,
                request=request,
                organization_id=config.buffer_organization_id,
            )
            if receipt.remote_post_id in seen_remote_ids:
                raise WorkerExecutionError(
                    "Buffer returned the same remote post ID already bound "
                    "to another journaled delivery"
                )
            _journal_channel(
                root,
                claim.claim_id,
                channel_id,
                status="confirmed",
                instant=instant,
                remote_post_id=receipt.remote_post_id,
                scheduled_for=remote_schedule,
            )
        except Exception as error:  # noqa: BLE001 - remote uncertainty is terminal
            detail = _safe_error(error)
            try:
                _journal_channel(
                    root,
                    claim.claim_id,
                    channel_id,
                    status="uncertain",
                    instant=instant,
                    detail=detail,
                    scheduled_for=remote_schedule,
                )
            except Exception:  # noqa: BLE001, S110 - preserve terminal path
                pass
            current_errors.append(f"{channel_id}: {detail}")
            continue
        seen_remote_ids.add(receipt.remote_post_id)
        receipts.append(receipt)

    if current_errors:
        reason = _terminal_reason(
            "partial_or_uncertain_buffer_result",
            "; ".join(current_errors),
            receipts,
        )
        try:
            _journal_finish(
                root,
                claim.claim_id,
                status="failed",
                instant=instant,
                detail=reason,
            )
        except Exception:  # noqa: BLE001, S110 - state remains authoritative
            pass
        store.mark_failed(claim.claim_id, reason, at=instant)
        return {
            "result": "failed",
            "slot_id": claim.slot_id,
            "slot_status": "failed",
            "reason": reason,
            "confirmed_remote_posts": _receipt_mapping(receipts),
            "resumed_remote_posts": _receipt_mapping(resumed_receipts),
            "post_calls": post_calls,
            "automatic_retry": False,
        }

    publication_id = (
        _compound_publication_id(receipts)
        if receipts
        else f"buffer-pending:v1:{claim.claim_id}"
    )
    _journal_finish(
        root,
        claim.claim_id,
        status="posted",
        instant=instant,
        publication_id=publication_id,
    )
    store.mark_posted(claim.claim_id, publication_id, at=instant)
    result: dict[str, Any] = {
        "result": "posted",
        "slot_id": claim.slot_id,
        "slot_status": "posted",
        "topic": post_title,
        "video_sha256": artifact.video_sha256,
        "scheduled_for": remote_schedule.isoformat(),
        "publication_id": publication_id,
        "remote_posts": _receipt_mapping(receipts),
        "resumed_remote_posts": _receipt_mapping(resumed_receipts),
        "completed_pending_slots": sorted(set(completed_pending_slots)),
        "cadence_blocked_channels": blocked,
        "fifo_deferred_channels": deferred,
        "continuation_blockers": continuation_blockers,
        "post_calls": post_calls,
    }
    # The channel now has this video. Say so in the file every duplicate guard
    # reads, or the next thing that looks will believe it never went out — and
    # tell him, on the same condition, because the same receipts are what make
    # both true. `daily.sh` has a `cmd_announce` call at the bottom, but it is
    # unreachable: the posted/failed/blocked guards above it all exit first, so
    # every video the worker published went out without a word to him.
    if receipts:
        uploads_log_error = _record_upload(
            artifact,
            title=post_title,
            instant=instant,
            channel_ids=tuple(_receipt_mapping(receipts)),
        )
        if uploads_log_error is not None:
            result["uploads_log_error"] = uploads_log_error
        result["announcement"] = _announce_posted(
            post_title,
            _posted_service_names(publisher, receipts),
            instant=instant,
        )
    return result


def _resume_idle_channel_deliveries(
    *,
    root: Path,
    config: WorkerConfig,
    publisher_factory: PublisherFactory | None,
    instant: datetime,
    idle_result: dict[str, Any],
) -> dict[str, Any]:
    """Resume safe per-channel FIFO work even when no new slot is due."""

    try:
        queues = _channel_delivery_queues(root, config.buffer_channel_ids)
    except Exception as error:  # noqa: BLE001 - no remote call has occurred
        return {
            **idle_result,
            "result": "blocked",
            "continuation_only": True,
            "blockers": [
                _blocker("publication_queue_invalid", _safe_error(error))
            ],
        }

    queue_holds = {
        channel_id: queue.hold
        for channel_id, queue in queues.items()
        if queue.hold is not None
    }
    pending_channel_ids = tuple(
        channel_id
        for channel_id in config.buffer_channel_ids
        if queues[channel_id].pending is not None
    )
    if not pending_channel_ids:
        if queue_holds:
            idle_result["continuation_blockers"] = queue_holds
        return idle_result

    continuation_slot = ScheduledSlot(
        slot_id=f"continuation:{instant.astimezone(timezone.utc).isoformat()}",
        scheduled_for=instant,
        status="planned",
    )
    try:
        publisher_lane = _publisher_after_remote_spacing(
            config=config,
            slot=continuation_slot,
            publisher_factory=publisher_factory,
            root=root,
            now=instant,
            # Finishing a delivery, not starting a publication. The local books
            # would read the half-delivered post as a reason to refuse the half
            # that is missing.
            new_publication=False,
        )
    except WorkerPreflightError as error:
        return {
            **idle_result,
            "result": "blocked",
            "continuation_only": True,
            "blockers": [_blocker(error.code, error.detail)],
        }

    cadence_blocked = dict(publisher_lane.blocked_channels)
    continuation_blockers = dict(queue_holds)
    continuation_blockers.update(
        {
            channel_id: cadence_blocked[channel_id]
            for channel_id in pending_channel_ids
            if channel_id in cadence_blocked
        }
    )
    eligible_pending = tuple(
        channel_id
        for channel_id in publisher_lane.eligible_channel_ids
        if channel_id in pending_channel_ids
    )
    if not eligible_pending:
        return {
            **idle_result,
            "continuation_only": True,
            "continuation_blockers": continuation_blockers,
        }

    remote_schedule = _remote_schedule_time(instant)
    continuation = _resume_pending_channel_deliveries(
        root=root,
        config=config,
        publisher=publisher_lane.publisher,
        eligible_channel_ids=eligible_pending,
        remote_schedule=remote_schedule,
        instant=instant,
        queues=queues,
    )
    continuation_blockers.update(continuation.blockers)
    result = "posted" if continuation.receipts else "idle"
    if continuation.post_calls and not continuation.receipts:
        result = "failed"
    return {
        **idle_result,
        "result": result,
        "continuation_only": True,
        "scheduled_for": remote_schedule.isoformat(),
        "resumed_remote_posts": _receipt_mapping(continuation.receipts),
        "completed_pending_slots": sorted(set(continuation.completed_slots)),
        "cadence_blocked_channels": cadence_blocked,
        "continuation_blockers": continuation_blockers,
        "post_calls": continuation.post_calls,
        "automatic_retry": result != "failed",
    }


def _resume_pending_channel_deliveries(
    *,
    root: Path,
    config: WorkerConfig,
    publisher: Publisher,
    eligible_channel_ids: Sequence[str],
    remote_schedule: datetime,
    instant: datetime,
    queues: Mapping[str, _ChannelDeliveryQueue] | None = None,
    seen_remote_ids: set[str] | None = None,
) -> _ContinuationResult:
    """Deliver each channel's oldest byte-bound request at most once."""

    eligible = tuple(eligible_channel_ids)
    if len(set(eligible)) != len(eligible) or any(
        channel_id not in config.buffer_channel_ids for channel_id in eligible
    ):
        raise WorkerExecutionError("continuation lane has invalid channels")
    delivery_queues = (
        queues
        if queues is not None
        else _channel_delivery_queues(root, config.buffer_channel_ids)
    )
    remote_ids = seen_remote_ids if seen_remote_ids is not None else set()
    receipts: list[BufferPostReceipt] = []
    completed_slots: list[str] = []
    blockers: dict[str, str] = {}
    post_calls = 0

    for channel_id in eligible:
        queue = delivery_queues.get(channel_id)
        if queue is None:
            raise WorkerExecutionError("continuation queue is missing a channel")
        if queue.hold is not None:
            blockers[channel_id] = queue.hold
            continue
        pending = queue.pending
        if pending is None:
            continue
        try:
            publisher.verify_hosted_media(
                pending.hosted_media_url,
                pending.artifact.video_sha256,
                pending.artifact.video_file.stat().st_size,
            )
        except Exception as error:  # noqa: BLE001 - read-only, remains retryable
            blockers[channel_id] = (
                f"{pending.slot_id} hosted media could not be reverified: "
                f"{_safe_error(error)}"
            )
            continue
        request = BufferPostRequest(
            media_file=pending.artifact.video_file,
            hosted_media_url=pending.hosted_media_url,
            expected_sha256=pending.artifact.video_sha256,
            caption=pending.artifact.caption,
            channel_id=channel_id,
            scheduled_for=remote_schedule,
            authorization_id=pending.authorization_id,
            source_rights=pending.artifact.source_rights,
            title=pending.title,
        )
        try:
            _journal_channel(
                root,
                pending.claim_id,
                channel_id,
                status="calling",
                instant=instant,
                scheduled_for=remote_schedule,
            )
            post_calls += 1
            receipt = publisher.schedule_video(request)
            _validate_receipt(
                receipt,
                request=request,
                organization_id=config.buffer_organization_id,
            )
            if receipt.remote_post_id in remote_ids:
                raise WorkerExecutionError(
                    "Buffer returned the same remote post ID already bound "
                    "to another journaled delivery"
                )
            _journal_channel(
                root,
                pending.claim_id,
                channel_id,
                status="confirmed",
                instant=instant,
                remote_post_id=receipt.remote_post_id,
                scheduled_for=remote_schedule,
            )
        except Exception as error:  # noqa: BLE001 - remote outcome is uncertain
            detail = _safe_error(error)
            try:
                _journal_channel(
                    root,
                    pending.claim_id,
                    channel_id,
                    status="uncertain",
                    instant=instant,
                    detail=detail,
                    scheduled_for=remote_schedule,
                )
            except Exception:  # noqa: BLE001, S110 - preserve hard hold
                pass
            blockers[channel_id] = f"{pending.slot_id} became uncertain: {detail}"
            continue
        remote_ids.add(receipt.remote_post_id)
        receipts.append(receipt)
        try:
            complete = _journal_reconcile_delivery(
                root,
                pending.claim_id,
                instant=instant,
            )
        except Exception as error:  # noqa: BLE001 - receipt remains confirmed
            blockers[channel_id] = (
                f"{pending.slot_id} confirmed but journal reconciliation failed: "
                f"{_safe_error(error)}"
            )
        else:
            if complete:
                completed_slots.append(pending.slot_id)
        # `had_confirmed_channel` is the once-per-episode gate: it is false only
        # for the destination that puts this render in front of a viewer for the
        # first time. Both the log line and the notification hang off it, so a
        # slot that finishes on its second channel an hour later does not write
        # a second line or ring a second time for the same video.
        if not pending.had_confirmed_channel:
            uploads_error = _record_upload(
                pending.artifact,
                title=pending.title,
                instant=instant,
            )
            if uploads_error is not None:
                blockers[channel_id] = (
                    f"{pending.slot_id} confirmed but uploads.log failed: "
                    f"{uploads_error}"
                )
            _announce_posted(
                pending.title,
                _posted_service_names(publisher, (receipt,)),
                instant=instant,
            )

    return _ContinuationResult(
        receipts=tuple(receipts),
        completed_slots=tuple(completed_slots),
        blockers=tuple(blockers.items()),
        post_calls=post_calls,
    )


def reconcile_deliveries(
    state_dir: Path | str,
    *,
    now: datetime | None = None,
    days: int = 3,
    findings: Sequence[Any] | None = None,
    publisher_factory: PublisherFactory | None = None,
) -> dict[str, Any]:
    """Decide, once per delivery failure ever, whether those bytes go out again.

    `publish-audit` has been able to name a silently-lost post since 2026-08-03
    and could do nothing about it: the log said published, the channel had
    nothing, and the only remedy was the owner noticing an email. This is the
    remedy. A "media hit some delays while processing" notice is the channel
    choking on the upload and earns exactly one automatic repost; a "flagged as
    potential spam" notice is the channel judging the CONTENT, and reposting it
    verbatim invites the strike the rights gates exist to avoid. An unrecognized
    wording is treated like policy — never repost on a sentence nobody has read.

    Once per failure, ever, not once per tick. `daily.sh` runs on a fifteen-
    minute timer over three days of mail, so a decision that is not written down
    is a decision that is made ~96 times a day; the same shape that had
    `delivery-failures-notified.txt` written for the notification. The ledger
    entry is written BEFORE the requeue, so a crash in between loses the repost
    rather than authorizing a second one.

    Runs under the same `worker.lock` as `run_due`, because it edits the
    publication journal that the due path reads and writes.
    """

    instant = _aware_now(now)
    root = _state_root(state_dir)
    with _worker_lock(root) as acquired:
        if not acquired:
            return {
                "result": "blocked",
                "blockers": [
                    _blocker(
                        "worker_busy",
                        "another autonomy worker owns the execution lock",
                    )
                ],
                "post_calls": 0,
            }
        return _reconcile_deliveries_locked(
            root,
            instant,
            days=days,
            findings=findings,
            publisher_factory=publisher_factory,
        )


def _reconcile_deliveries_locked(
    root: Path,
    instant: datetime,
    *,
    days: int,
    findings: Sequence[Any] | None,
    publisher_factory: PublisherFactory | None,
) -> dict[str, Any]:
    # Local, like every other cross-module import here: the audit reads Mail.app
    # through AppleScript and must not be paid for by an unrelated import.
    from .publish_audit import audit, classify_failure, collect, read_uploads

    try:
        config = load_config(root)
    except AutonomyWorkerError as error:
        return _reconcile_blocked("config_invalid", str(error))
    if not config.buffer_channel_ids:
        return _reconcile_blocked(
            "buffer_channels_missing",
            "buffer_channel_ids is an empty explicit allow-list",
        )
    # A repost is still a post. The switch that stops the scheduler publishing
    # has to stop this too, or turning autonomy off would leave one lane that
    # can still put a video on his channel.
    if not config.enabled:
        return _reconcile_blocked("autonomy_disabled", "config.enabled is false")

    if findings is None:
        try:
            failures, _fetched = collect(days=days)
            findings = audit(failures, read_uploads(_uploads_log_path()))
        except Exception as error:  # noqa: BLE001 - a mailbox hiccup is not fatal
            return _reconcile_blocked(
                "delivery_audit_unavailable",
                _safe_error(error),
            )

    contradicted = [finding for finding in findings if finding.logged_as_published]
    try:
        ledger = _load_delivery_reconcile_ledger(root)
    except Exception as error:  # noqa: BLE001 - no remote call has occurred
        return _reconcile_blocked("reconcile_ledger_invalid", _safe_error(error))
    keyed = [(_delivery_failure_key(finding), finding) for finding in contradicted]
    unseen = [(key, finding) for key, finding in keyed if key not in ledger["failures"]]
    payload: dict[str, Any] = {
        "result": "idle",
        "contradicted": len(contradicted),
        "already_reconciled": sorted(
            key for key, _finding in keyed if key in ledger["failures"]
        ),
        "classified": [],
        "requeued": [],
        "post_calls": 0,
    }
    # Every failure in the window has already been judged, so there is nothing
    # to decide and no reason to open Buffer. A repost that was authorized on an
    # earlier tick and has not landed yet is not stranded by this early return:
    # it sits in the same FIFO queue every idle `run_due` tick already drains.
    if not unseen:
        return payload

    try:
        publisher = _make_publisher(config, publisher_factory, root)
        _verify_buffer_readiness(publisher.connect(), config)
    except Exception as error:  # noqa: BLE001 - injected/provider errors
        return {**payload, **_reconcile_blocked("buffer_not_ready", _safe_error(error))}
    # Buffer's failure notice names a SERVICE ("TikTok") and never a channel ID,
    # so without this map there is no way to tell which of his two destinations
    # died — and reposting to the wrong one puts a live video out twice.
    channel_by_service = _channel_ids_by_service(publisher)

    requeued: list[dict[str, Any]] = []
    for key, finding in unseen:
        record = _reconcile_one_failure(
            root,
            key=key,
            finding=finding,
            classification=classify_failure(finding.failure.error),
            channel_by_service=channel_by_service,
            instant=instant,
        )
        ledger["failures"][key] = record
        _atomic_write_json(root / _DELIVERY_RECONCILE_FILENAME, ledger)
        if record["disposition"] == "repost_once":
            try:
                _requeue_channel_delivery(
                    root,
                    record["claim_id"],
                    record["channel_id"],
                    instant=instant,
                    detail=f"redelivery after {key} was never delivered",
                )
            except Exception as error:  # noqa: BLE001 - the ledger already spent it
                record["detail"] = _clean_detail(
                    f"authorized once and could not be queued: {_safe_error(error)}"
                )
                _atomic_write_json(root / _DELIVERY_RECONCILE_FILENAME, ledger)
            else:
                requeued.append(record)
        payload["classified"].append(_reconcile_summary(key, record))

    payload["requeued"] = sorted(record["slug"] for record in requeued)
    if not requeued:
        payload["result"] = "reconciled"
        return payload

    resumed = _resume_idle_channel_deliveries(
        root=root,
        config=config,
        publisher_factory=publisher_factory,
        instant=instant,
        idle_result={"result": "idle", "post_calls": 0},
    )
    delivered = resumed.get("resumed_remote_posts") or {}
    for record in requeued:
        remote_post_id = delivered.get(record["channel_id"])
        if isinstance(remote_post_id, str) and remote_post_id:
            record["repost_post_id"] = remote_post_id
    # The records above are the same objects the ledger already holds, so this
    # is the write that makes the repost's own receipt ID durable.
    _atomic_write_json(root / _DELIVERY_RECONCILE_FILENAME, ledger)
    payload.update(
        {
            "result": {
                "posted": "reconciled",
                "idle": "reconciled",
                "failed": "failed",
                "blocked": "blocked",
            }.get(str(resumed.get("result")), "failed"),
            "reposted": _reconcile_reposts(requeued),
            "post_calls": resumed.get("post_calls", 0),
        }
    )
    for field in ("blockers", "continuation_blockers", "cadence_blocked_channels"):
        if resumed.get(field):
            payload[field] = resumed[field]
    return payload


def _reconcile_one_failure(
    root: Path,
    *,
    key: str,
    finding: Any,
    classification: str,
    channel_by_service: Mapping[str, str],
    instant: datetime,
) -> dict[str, Any]:
    """One ledger entry: what failed, what it means, and what may be done once.

    Terminal is the default and every unresolved question keeps it there — an
    unmapped service, a slug no journal attempt stages, a channel that has no
    confirmed delivery to supersede. The dead remote post ID is recorded either
    way, because a ghost Buffer still calls "sent" starves that lane's cadence
    whether or not anything is reposted.
    """

    service = _service_key(finding.failure.service)
    record: dict[str, Any] = {
        "key": key,
        "slug": finding.upload.slug,
        "service": service,
        "error": _clean_detail(finding.failure.error),
        "classification": classification,
        "failed_at": finding.failure.received_at.astimezone(timezone.utc).isoformat(),
        "reconciled_at": instant.astimezone(timezone.utc).isoformat(),
        "disposition": "terminal",
        "detail": None,
        "claim_id": None,
        "channel_id": None,
        "undelivered_post_id": None,
        "repost_post_id": None,
    }
    channel_id = channel_by_service.get(service)
    if channel_id is None:
        record["detail"] = f"no configured channel posts to {service or 'that service'}"
        return record
    record["channel_id"] = channel_id
    try:
        claim_id, attempt = _journaled_delivery_for_slug(root, record["slug"])
    except Exception as error:  # noqa: BLE001 - an unreplayable slug is terminal
        record["detail"] = _safe_error(error)
        return record
    record["claim_id"] = claim_id
    channel = attempt.get("channels", {}).get(channel_id)
    remote_post_id = (
        channel.get("remote_post_id") if isinstance(channel, Mapping) else None
    )
    if (
        not isinstance(channel, Mapping)
        or channel.get("status") != "confirmed"
        or not isinstance(remote_post_id, str)
        or not remote_post_id.strip()
    ):
        record["detail"] = (
            f"{channel_id} has no confirmed delivery for {record['slug']} to supersede"
        )
        return record
    record["undelivered_post_id"] = remote_post_id.strip()
    if classification != "transient":
        record["detail"] = (
            f"{classification} failures are terminal; the same bytes are never reposted"
        )
        return record
    record["disposition"] = "repost_once"
    return record


def _reconcile_blocked(code: str, detail: str) -> dict[str, Any]:
    return {"result": "blocked", "blockers": [_blocker(code, detail)], "post_calls": 0}


def _reconcile_summary(key: str, record: Mapping[str, Any]) -> dict[str, Any]:
    return {
        "key": key,
        "slug": record["slug"],
        "service": record["service"],
        "classification": record["classification"],
        "disposition": record["disposition"],
        "detail": record["detail"],
    }


def _reconcile_reposts(records: Sequence[Mapping[str, Any]]) -> dict[str, str]:
    return {
        str(record["slug"]): str(record["repost_post_id"])
        for record in records
        if record.get("repost_post_id")
    }


def _delivery_failure_key(finding: Any) -> str:
    """One failure is one channel losing one episode, and it is keyed as that.

    The slug alone is the key `daily.sh` uses for the notification ledger,
    which is right for "ring him once"; it is wrong here, because an episode
    goes to two destinations and each can die on its own. YouTube keeping a
    video must not spend TikTok's single repost.
    """

    return f"{_service_key(finding.failure.service)}:{finding.upload.slug}"


def _service_key(value: object) -> str:
    return " ".join(str(value or "").split()).casefold()


def _channel_ids_by_service(publisher: Publisher) -> dict[str, str]:
    """Service name to the one channel that posts there, or nothing at all.

    `channel_services` is optional on the Publisher seam — older adapters and
    test fakes may not carry it — and a service with two configured channels is
    dropped rather than picked between, so an unresolvable notice becomes a
    terminal ledger entry instead of a coin flip about what to repost.
    """

    reader = getattr(publisher, "channel_services", None)
    if not callable(reader):
        return {}
    try:
        services = reader()
    except Exception:  # noqa: BLE001 - an unreadable map resolves nothing
        return {}
    if not isinstance(services, Mapping):
        return {}
    counts: dict[str, list[str]] = {}
    for channel_id, service in services.items():
        if isinstance(channel_id, str) and isinstance(service, str):
            counts.setdefault(_service_key(service), []).append(channel_id)
    return {
        service: channel_ids[0]
        for service, channel_ids in counts.items()
        if service and len(channel_ids) == 1
    }


def _record_upload(
    artifact: DraftArtifact,
    *,
    title: str,
    instant: datetime,
    channel_ids: Sequence[str] = (),
) -> str | None:
    """Write this publish into `uploads.log` — the log the duplicate guards read.

    Three separate protections key off this one file, and all three were written
    for `deliver`: `require_not_already_published` matches the slug in column
    two, `require_publish_spacing` reads the stamp in column one, and
    `publish-audit` matches Buffer's delivery-failure notices back to the line
    that claims the video went out. Nothing on *this* path ever wrote the file,
    so for every video the worker itself published, all three were blind.

    That blindness is what let the 2026-08-03 double IShowSpeed post happen:
    `daily.sh` fell through to `deliver` on the render the worker had just
    posted, and the dedupe guard went looking for the slug and found an empty
    log. `daily.sh` now stops on `"posted"`, but that guard is a grep over one
    tick's stdout — it protects the tick, not the record. A retry, a hand-run
    `deliver`, or any later tick that reaches this render still asks
    `uploads.log`, and the answer has to already be in it.

    The path comes from the stage directory rather than `config.OUTBOX_DIR`
    because `_validate_staged_artifact` guarantees `slug == stage_dir.name`, so
    this is by construction the log that guards *this* outbox: the real one in
    production, a temp one under test, with no monkeypatching needed to stop a
    test appending to his live record. The slug written is the same string
    `daily.sh` would pass as `--project`, which is what makes the dedupe match.

    Never fatal, and that is deliberate. By the time this runs the video is on
    the channel; raising here would mark a slot `failed` that actually posted,
    which is a worse lie than a missing log line. The reason comes back to the
    caller instead, and rides out in the payload where the tick can see it.
    """
    record = artifact.stage_dir.parent.parent / "uploads.log"
    # Name the channels this publish actually reached.
    #
    # A line with no fourth field means "went everywhere", which was true while
    # one Buffer post fanned out to both destinations. Since 2026-08-11 it is
    # not: YouTube publishes through its own API and Buffer carries TikTok
    # alone, so a channel-less line written by a TikTok-only publish claims a
    # YouTube post that never happened — and `_published_platforms` would then
    # report the episode complete. That is the same half-published blindness
    # that already cost a real TikTok post, arriving from the writer's side.
    columns = [
        instant.astimezone(timezone.utc).isoformat(),
        artifact.slug,
        title,
    ]
    if channel_ids:
        columns.append(",".join(channel_ids))
    line = "\t".join(columns) + "\n"
    try:
        # Best-effort on the lock, never blocking on it. `deliver` holds this
        # same lock from its guards through its own append and only drops it
        # when its process exits, so a blocking acquire here could park a worker
        # that has already posted behind an unrelated publish. The append itself
        # is O_APPEND on one short line, which is atomic regardless; the lock
        # only ever mattered for the read-then-write window in `deliver`'s
        # guards, and this writer runs no guards.
        gate = open(record.with_name(record.name + ".lock"), "a+")
    except OSError:
        gate = None
    try:
        if gate is not None:
            try:
                fcntl.flock(gate.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                pass
        with record.open("a", encoding="utf-8") as handle:
            handle.write(line)
    except OSError as error:
        return _safe_error(error)
    finally:
        if gate is not None:
            try:
                gate.close()
            except OSError:
                pass
    return None


_SERVICE_DISPLAY_NAMES = {
    "youtube": "YouTube",
    "tiktok": "TikTok",
    "instagram": "Instagram",
}


def _announce_posted(
    title: str,
    services: Sequence[str],
    *,
    instant: datetime,
) -> str:
    """One sentence to the owner the moment a post is really out.

    His standing ask, verbatim: "I want Eevee to let me know when she uploads
    new videos." The audit failures ring; the successes never did, so the only
    uploads he heard about were the broken ones.

    AppleScript rather than a Tauri event for the same reason `cmd_announce`
    uses it: this runs from launchd and the app may not be open. Quiet hours
    are his too (silent 00:00-08:00, same rule `daily.sh` applies to the audit
    notification) and are read off the tick's own instant, not the wall clock,
    so the answer is the same whether it is a live run or a replay.
    `RANKFORGE_NO_NOTIFY` keeps the test suite off his screen. Never fatal —
    the post is already on the channel, and a dead notifier must not turn a
    posted slot into a failed one. The sentence is returned either way so the
    tick log carries it even when nothing rings.
    """
    import subprocess

    named = [
        _SERVICE_DISPLAY_NAMES.get(service, service.title())
        for service in services
        if service
    ]
    where = " and ".join(named) if named else "the connected channels"
    body = f"{title} is live on {where}."
    # Into the tick log as well as onto his screen. A notification is gone the
    # moment it is dismissed; the log is what she reads back when he asks what
    # went out, and it is the only copy on a night the notification is held.
    log(body)
    if os.environ.get("RANKFORGE_NO_NOTIFY", "").strip():
        return body
    if instant.astimezone().hour < 8:
        return body
    script = (
        f"display notification {json.dumps(body)} "
        f'with title "Eevee" subtitle "RankForge: new video"'
    )
    try:
        subprocess.run(
            ["osascript", "-e", script],
            check=False,
            capture_output=True,
            timeout=15,
        )
    except (OSError, subprocess.SubprocessError):
        pass
    return body


def _posted_service_names(
    publisher: Publisher,
    receipts: Sequence[BufferPostReceipt],
) -> list[str]:
    """The services the receipts actually reached, or [] when unknowable.

    `channel_services` is optional on the Publisher seam — test fakes and any
    older adapter may not have it — and an empty answer degrades the sentence
    to "the connected channels" rather than guessing.
    """
    reader = getattr(publisher, "channel_services", None)
    if not callable(reader):
        return []
    try:
        services = reader()
    except Exception:  # noqa: BLE001 - a broken lookup must not block the note
        return []
    if not isinstance(services, Mapping):
        return []
    named: list[str] = []
    for receipt in receipts:
        service = services.get(receipt.channel_id)
        if isinstance(service, str) and service.strip():
            named.append(service.strip().casefold())
    return sorted(set(named))


def _run_existing_private_draft_due(
    *,
    root: Path,
    store: AutonomyStateStore,
    config: WorkerConfig,
    due_slot: ScheduledSlot,
    instant: datetime,
    receipt: PrivateDraftReceipt,
    publisher_factory: PublisherFactory | None,
    media_hoster: MediaHoster | None,
) -> dict[str, Any]:
    """Consume one exact T-60 private artifact, never rendering a replacement."""

    from .publish import owner_assumed_risk

    if not owner_assumed_risk():
        claim = store.claim_due_slot(claimant=WORKER_CLAIMANT, now=instant)
        if claim is None:
            return _planned_blocked(
                due_slot.slot_id,
                "slot_claim_lost",
                "the due slot changed before its prepared private draft could "
                "be closed",
            )
        if claim.slot_id != due_slot.slot_id or claim.replayed:
            reason = (
                "automatic_draft_claim_mismatch: the claimed slot did not "
                "match the prepared private draft; no remote call was made"
            )
            return _fail_slot_attempt(store, claim, reason, instant=instant)
        outcome = store.mark_blocked(
            claim.claim_id,
            receipt.outcome_reason,
            at=instant,
        )
        return _private_draft_result(outcome.slot_id, receipt, recovered=True)

    topic = receipt.topic
    authorized_sha256 = receipt.artifact.video_sha256
    try:
        artifact = _owner_authorized_draft(
            receipt.artifact,
            expected_topic=topic,
        )
        publisher_lane = _publisher_after_remote_spacing(
            config=config,
            slot=due_slot,
            publisher_factory=publisher_factory,
            root=root,
            now=instant,
        )

        remote_schedule = _remote_schedule_time(due_slot.scheduled_for, now=instant)

        hosted_url = config.hosted_media.get(artifact.video_sha256)
        if hosted_url is None and media_hoster is not None:
            hosted_url = _host_pending_media(root, artifact, media_hoster)
            if hosted_url is not None:
                config = load_config(root)
        if hosted_url is None:
            raise WorkerPreflightError(
                "hosted_media_missing",
                "config.hosted_media has no URL for staged SHA-256 "
                f"{artifact.video_sha256}",
            )
        try:
            publisher_lane.publisher.verify_hosted_media(
                hosted_url,
                artifact.video_sha256,
                artifact.video_file.stat().st_size,
            )
        except Exception as error:  # noqa: BLE001 - provider verifier
            raise WorkerPreflightError(
                "hosted_media_not_ready",
                _safe_error(error),
            ) from error

        # Re-read every mutable local binding after hosting and immediately
        # before the one state transition this operation is allowed to make.
        current_config = load_config(root)
        if current_config.fingerprint != config.fingerprint:
            raise WorkerPreflightError(
                "config_changed",
                "config.json changed while validating the prepared draft",
            )
        current_receipt = _private_draft_for_slot(
            root,
            due_slot.slot_id,
            expected_topic=topic,
        )
        if current_receipt is None:
            raise WorkerPreflightError(
                "private_draft_missing",
                "the prepared private draft disappeared before claim",
            )
        if not _constant_time_equal(
            current_receipt.artifact.video_sha256,
            authorized_sha256,
        ):
            raise WorkerPreflightError(
                "private_draft_changed",
                "the prepared private draft SHA-256 changed after hosting",
            )
        artifact = _owner_authorized_draft(
            current_receipt.artifact,
            expected_topic=topic,
        )
    except WorkerPreflightError as error:
        return {
            **_planned_blocked(due_slot.slot_id, error.code, error.detail),
            "prepared_stage": str(receipt.artifact.stage_dir),
            "prepared_video": str(receipt.artifact.video_file),
            "prepared_video_sha256": receipt.artifact.video_sha256,
        }
    except Exception as error:  # noqa: BLE001 - local artifact boundary
        return {
            **_planned_blocked(
                due_slot.slot_id,
                "prepared_draft_invalid",
                _safe_error(error),
            ),
            "prepared_stage": str(receipt.artifact.stage_dir),
            "prepared_video": str(receipt.artifact.video_file),
            "prepared_video_sha256": receipt.artifact.video_sha256,
        }

    claim = store.claim_due_slot(claimant=WORKER_CLAIMANT, now=instant)
    if claim is None:
        return _planned_blocked(
            due_slot.slot_id,
            "slot_claim_lost",
            "the due slot changed before the atomic claim",
        )
    if claim.replayed or claim.slot_id != due_slot.slot_id:
        reason = (
            "claim_binding_mismatch: the claimed slot did not match the "
            "prepared private draft; no remote call was made"
        )
        return _fail_slot_attempt(store, claim, reason, instant=instant)

    try:
        current_receipt = _private_draft_for_slot(
            root,
            due_slot.slot_id,
            expected_topic=topic,
        )
        if current_receipt is None:
            raise WorkerExecutionError(
                "the prepared private draft disappeared after claim"
            )
        if not _constant_time_equal(
            current_receipt.artifact.video_sha256,
            authorized_sha256,
        ):
            raise WorkerExecutionError(
                "the prepared private draft SHA-256 changed after claim"
            )
        artifact = _owner_authorized_draft(
            current_receipt.artifact,
            expected_topic=topic,
        )
    except Exception as error:  # noqa: BLE001 - postclaim, but pre-remote-call
        reason = _terminal_reason(
            "postclaim_artifact_changed",
            _safe_error(error),
            (),
        )
        return _fail_slot_attempt(store, claim, reason, instant=instant)

    return _publish_claimed_artifact(
        root=root,
        store=store,
        config=config,
        publisher=publisher_lane.publisher,
        eligible_channel_ids=publisher_lane.eligible_channel_ids,
        cadence_blocked_channels=dict(publisher_lane.blocked_channels),
        claim=claim,
        artifact=artifact,
        expected_topic=topic,
        hosted_url=hosted_url,
        manifest_sha256=_OWNER_ASSUMED_RISK_MANIFEST,
        remote_schedule=remote_schedule,
        instant=instant,
    )


def _run_private_draft_due(
    *,
    root: Path,
    store: AutonomyStateStore,
    config: WorkerConfig,
    plan: DailyPlan,
    due_slot: ScheduledSlot,
    instant: datetime,
    producer: PrivateDraftProducer,
    publisher_factory: PublisherFactory | None,
    media_hoster: MediaHoster | None = None,
    reviewed_manifest_error: WorkerPreflightError,
) -> dict[str, Any]:
    """Claim one due slot, stage once, then close it — for review, or for post.

    `config` and `publisher_factory` arrive here for one reason: with
    `PUBLISH_WITH_OWNER_ASSUMED_RISK` on, this path is no longer terminal, and
    a slot that reaches Buffer has to reach it through the same publisher the
    reviewed-manifest path uses.
    """

    from .publish import owner_assumed_risk

    manifest_blocker = str(reviewed_manifest_error)
    try:
        existing = _private_draft_for_slot(
            root,
            due_slot.slot_id,
            expected_topic=_slot_topic(plan, due_slot),
        )
    except WorkerPreflightError as error:
        return _planned_blocked(due_slot.slot_id, error.code, error.detail)
    if existing is not None:
        return _run_existing_private_draft_due(
            root=root,
            store=store,
            config=config,
            due_slot=due_slot,
            instant=instant,
            receipt=existing,
            publisher_factory=publisher_factory,
            media_hoster=media_hoster,
        )

    # No Buffer lane is not a reason to refuse to MAKE the video.
    #
    # This lane is the one that actually sources automatically, and its Buffer
    # readiness check ran before the claim and before `produce_private` — so
    # with `buffer_channel_ids` empty by design, `run-due` returned
    # `buffer_channels_missing` having staged nothing at all. On 2026-08-12 that
    # left two due slots with no render on a day the channel was expected to
    # post six, and a due slot with nothing rendered is a video dropped at
    # midnight. Stage it; the draft is recorded as a private draft receipt and
    # publishing goes out through the YouTube API and the TikTok connector.
    publisher_lane: _PublisherLane | None = None
    if owner_assumed_risk() and config.buffer_channel_ids:
        try:
            publisher_lane = _publisher_after_remote_spacing(
                config=config,
                slot=due_slot,
                publisher_factory=publisher_factory,
                root=root,
                now=instant,
            )
        except WorkerPreflightError as error:
            return _planned_blocked(
                due_slot.slot_id,
                error.code,
                error.detail,
            )

    claim = store.claim_due_slot(claimant=WORKER_CLAIMANT, now=instant)
    if claim is None:
        return _planned_blocked(
            due_slot.slot_id,
            "slot_claim_lost",
            "the due slot changed before automatic draft production",
        )
    if claim.replayed or claim.slot_id != due_slot.slot_id:
        reason = (
            "automatic_draft_claim_mismatch: the claimed slot did not match "
            "the planned private draft; no production or Buffer call was made"
        )
        return _fail_slot_attempt(store, claim, reason, instant=instant)

    try:
        stage_dir = producer.produce_private(
            topic=_slot_topic(plan, due_slot),
            candidate_count=DEFAULT_AUTOMATIC_CLIP_COUNT,
            slot_id=claim.slot_id,
            now=instant,
        )
        artifact = _validate_private_staged_artifact(
            Path(stage_dir),
            expected_topic=_slot_topic(plan, due_slot),
        )
        reason = _private_rights_review_reason(artifact)
        # `publisher_lane is None` here means there is no Buffer to publish
        # through, not that the draft is unwanted. Falling through leaves
        # `reason` as the rights-review status and saves the private draft
        # receipt below, so the finished render is remembered and a retry reuses
        # it instead of re-sourcing and re-rendering the same topic.
        if owner_assumed_risk() and publisher_lane is not None:
            published, reason = _publish_owner_assumed_risk_draft(
                root=root,
                store=store,
                config=config,
                publisher=publisher_lane.publisher,
                eligible_channel_ids=publisher_lane.eligible_channel_ids,
                cadence_blocked_channels=dict(publisher_lane.blocked_channels),
                media_hoster=media_hoster,
                claim=claim,
                scheduled_for=due_slot.scheduled_for,
                artifact=artifact,
                expected_topic=_slot_topic(plan, due_slot),
                instant=instant,
            )
            if published is not None:
                return published
        receipt = _save_private_draft(
            root,
            slot_id=claim.slot_id,
            topic=_slot_topic(plan, due_slot),
            artifact=artifact,
            reviewed_manifest_blocker=manifest_blocker,
            outcome_reason=reason,
            instant=instant,
        )
    # Sourcing and production are the two things the owner meant most directly:
    # a clip download that 403s, a render that dies, a topic with nothing usable
    # today. Each retry re-enters `produce_private` from scratch, so the next
    # attempt re-sources and re-renders rather than re-reading a broken stage.
    except SystemExit as error:
        reason = _blocker(
            "automatic_private_draft_failed",
            f"RankForge exited with status {error.code}",
        )
        return {
            **_fail_slot_attempt(store, claim, reason, instant=instant),
            "reviewed_manifest_blocker": manifest_blocker,
        }
    except Exception as error:  # noqa: BLE001 - production boundaries vary
        reason = _blocker(
            "automatic_private_draft_failed",
            _safe_error(error),
        )
        return {
            **_fail_slot_attempt(store, claim, reason, instant=instant),
            "reviewed_manifest_blocker": manifest_blocker,
        }

    outcome = store.mark_blocked(
        claim.claim_id,
        receipt.outcome_reason,
        at=instant,
    )
    return _private_draft_result(outcome.slot_id, receipt, recovered=False)


def _private_draft_result(
    slot_id: str,
    receipt: PrivateDraftReceipt,
    *,
    recovered: bool,
) -> dict[str, Any]:
    artifact = receipt.artifact
    return {
        "result": "blocked",
        "slot_id": slot_id,
        "slot_status": "blocked",
        "reason": receipt.outcome_reason,
        "source_mode": "automatic_metadata_gated_private",
        "reviewed_manifest_blocker": receipt.reviewed_manifest_blocker,
        "prepared_stage": str(artifact.stage_dir),
        "prepared_video": str(artifact.video_file),
        "prepared_video_sha256": artifact.video_sha256,
        "prepared_source_count": artifact.source_count,
        "rights_blockers": list(artifact.rights_blockers),
        "post_calls": 0,
        "automatic_retry": False,
        "recovered_from_private_draft_receipt": recovered,
    }


def _private_rights_review_reason(
    artifact: PrivateDraftArtifact,
) -> str:
    # Status style, not an essay: the `rights_review_required:` prefix is the
    # part `_PRIVATE_DRAFT_OUTCOMES` validates, and the SHA-256 is what names
    # the exact draft once this string is the only record left in the registry.
    return _blocker(
        "rights_review_required",
        f"private draft awaits human rights review; "
        f"media_sha256={artifact.video_sha256}",
    )


def _publish_owner_assumed_risk_draft(
    *,
    root: Path,
    store: AutonomyStateStore,
    config: WorkerConfig,
    publisher: Publisher,
    eligible_channel_ids: Sequence[str],
    cadence_blocked_channels: Mapping[str, str],
    media_hoster: MediaHoster | None,
    claim: SlotClaim,
    scheduled_for: datetime,
    artifact: PrivateDraftArtifact,
    expected_topic: str,
    instant: datetime,
) -> tuple[dict[str, Any] | None, str]:
    """Carry an owner-authorized private draft into the publisher sequence.

    # Why this exists

    `PUBLISH_WITH_OWNER_ASSUMED_RISK` was threaded into the artifact validator
    and stopped there. The draft validated, and then
    `_private_rights_review_reason` ran anyway — unconditionally, one line
    later — so the outcome of the switch being ON was byte-identical to it
    being OFF: `mark_blocked`, three slots a day, 0 posted on 08-03, 08-04 and
    08-05. The owner's own setting was the one input the code ignored.

    This does not decide the rights question; `owner_assumed_risk()` already
    did, deliberately and off by default. It only stops the answer being
    discarded. Every gate that is not the rights gate is still in front of the
    post, in the same order the reviewed-manifest path runs them.

    Returns `(result, "")` once the publisher sequence has taken the claim to a
    terminal state, or `(None, reason)` when something short of the rights gate
    stopped it — the caller then records the staged draft and blocks the slot,
    so the render stays visible instead of vanishing with the claim.
    """

    try:
        # `expected_topic` is the SLOT's creator, not `claim.topic`.
        #
        # `claim.topic` is `plan["topic"]`, and `build_daily_plan` sets that to
        # `slots[0].topic` — so it names slot #1's creator for every slot of the
        # day. Production stages against `_slot_topic(plan, slot)`. Reading the
        # claim here asked the render to be about a creator it was never about,
        # and slots #2..#8 died on "private draft topic does not match the
        # claim" AFTER the video was rendered: 7 of 8 slots a day thrown away.
        #
        # The suite could not see it — its helper configures a one-topic roster
        # and only ever ticks `first_due`, the single case where the plan topic
        # and the slot topic agree.
        authorized = _owner_authorized_draft(artifact, expected_topic=expected_topic)

        remote_schedule = _remote_schedule_time(scheduled_for, now=instant)

        hosted_url = config.hosted_media.get(authorized.video_sha256)
        if hosted_url is None and media_hoster is not None:
            hosted_url = _host_pending_media(root, authorized, media_hoster)
            if hosted_url is not None:
                config = load_config(root)
        if hosted_url is None:
            raise WorkerPreflightError(
                "hosted_media_missing",
                "config.hosted_media has no URL for staged SHA-256 "
                f"{authorized.video_sha256}",
            )
        try:
            publisher.verify_hosted_media(
                hosted_url,
                authorized.video_sha256,
                authorized.video_file.stat().st_size,
            )
        except Exception as error:  # noqa: BLE001 - injected/provider verifier
            raise WorkerPreflightError(
                "hosted_media_not_ready",
                _safe_error(error),
            ) from error
    except WorkerPreflightError as error:
        return None, _blocker(
            "owner_assumed_risk_publish_blocked",
            f"{error.code}: {error.detail}",
        )

    return (
        _publish_claimed_artifact(
            root=root,
            store=store,
            config=config,
            publisher=publisher,
            eligible_channel_ids=eligible_channel_ids,
            cadence_blocked_channels=cadence_blocked_channels,
            claim=claim,
            artifact=authorized,
            expected_topic=expected_topic,
            hosted_url=hosted_url,
            manifest_sha256=_OWNER_ASSUMED_RISK_MANIFEST,
            remote_schedule=remote_schedule,
            instant=instant,
        ),
        "",
    )


def _owner_authorized_draft(
    artifact: PrivateDraftArtifact,
    *,
    expected_topic: str,
) -> DraftArtifact:
    """Re-read a validated private draft as the post it is about to become.

    The recorded rights status is copied across untouched. `private_review_only`
    goes to Buffer as `private_review_only`: the switch says the owner carries
    the exposure, not that the licence was ever cleared, and rewriting the
    status here would destroy the one record that answers "which video, which
    source, whose clip" when a claim arrives.
    """

    record = _read_json(
        artifact.stage_dir / "metadata.json",
        purpose="private draft metadata",
    )
    if not isinstance(record, dict):
        raise WorkerExecutionError("private draft metadata root must be an object")
    if _canonical_topic(record.get("topic")) != _canonical_topic(expected_topic):
        raise WorkerExecutionError("private draft topic does not match the claim")
    rights = tuple(
        _normalise_rights_status(source.get("rights_status"))
        for source in record.get("source_rights", [])
    )
    return DraftArtifact(
        stage_dir=artifact.stage_dir,
        video_file=artifact.video_file,
        video_sha256=artifact.video_sha256,
        caption=_staged_caption(record),
        source_rights=rights,
        slug=artifact.slug,
    )


def _normalise_rights_status(value: object) -> str:
    status = str(value or "unknown").strip().lower()
    return re.sub(r"[\s-]+", "_", status) or "unknown"


def _host_pending_media(
    root: Path,
    artifact: DraftArtifact | PrivateDraftArtifact,
    media_hoster: MediaHoster,
) -> str | None:
    """Host a staged render and record its URL, or return `None` on failure.

    Called only when the caller was given a `media_hoster` — `hosted_media`
    stays strict, pre-validated input otherwise, which is exactly why every
    slot staged a render, found no entry for its own SHA-256, and stopped at
    `hosted_media_missing` even with `PUBLISH_WITH_OWNER_ASSUMED_RISK` on:
    nothing was ever passed a way to fill it. `rf.deliver.host_media` already
    solves the actual hosting problem for the older manual `rankforge deliver`
    path — a public GitHub repo, pushed with the `gh` credentials already on
    this machine, no new signup — and is what `cmd_autonomy_run_due` passes as
    `media_hoster` in production; tests that pass none get the untouched prior
    behavior. This calls whatever was passed for the exact render this slot
    just staged, and merges the result into the worker's own saved config
    before the caller re-checks `config.hosted_media`.

    Failures are swallowed to a log line and `None`: a hosting failure must
    surface as the same `hosted_media_missing`/`hosted_media_not_ready`
    blocker the caller already reports, not as an unhandled exception that
    turns a `blocked` slot into a `failed` one.
    """
    try:
        media_url, _thumb_url = media_hoster(artifact.stage_dir)
    except Exception as error:  # noqa: BLE001 - hosting is best-effort here
        log(f"hosted_media: could not host {artifact.video_sha256[:12]}...: "
            f"{_safe_error(error)}")
        return None

    try:
        config = load_config(root)
        if config.hosted_media.get(artifact.video_sha256) == media_url:
            return media_url
        payload = config.to_payload()
        payload["hosted_media"] = {
            **payload["hosted_media"],
            artifact.video_sha256: media_url,
        }
        save_config(root, payload)
    except Exception as error:  # noqa: BLE001 - config write is best-effort
        log(f"hosted_media: hosted {artifact.video_sha256[:12]}... at "
            f"{media_url} but could not save config: {_safe_error(error)}")
        return None

    log(f"hosted_media: mapped {artifact.video_sha256[:12]}... -> {media_url}")
    return media_url


def _default_publisher_factory(
    config: WorkerConfig,
    root: Path | None = None,
) -> Publisher:
    runtime = BufferMcpConfig.from_env()
    adapter_config = BufferMcpConfig(
        server_url=runtime.server_url,
        api_key=runtime.api_key,
        account_id=config.buffer_organization_id,
        channel_ids=config.buffer_channel_ids,
    )
    # `root` is the autonomy state dir, which is where the shared Buffer budget
    # lives. Without it the adapter still works and simply spends freely — that
    # is the pre-2026-08-11 behaviour, kept only for callers with no state dir.
    budget = BufferBudget(root) if root is not None else None
    return _BufferPublisher(BufferMcpAdapter(adapter_config, budget=budget))


def _make_publisher(
    config: WorkerConfig,
    publisher_factory: PublisherFactory | None,
    root: Path | None = None,
) -> Publisher:
    # An injected factory keeps its one-argument shape: the tests construct
    # fakes that never touch the network and have no budget to protect.
    if publisher_factory is not None:
        return publisher_factory(config)
    return _default_publisher_factory(config, root)


def _verify_buffer_readiness(
    readiness: BufferReadiness,
    config: WorkerConfig,
) -> None:
    if readiness.account_id != config.buffer_organization_id:
        raise WorkerPreflightError(
            "buffer_organization_mismatch",
            "Buffer authenticated a different organization",
        )
    if tuple(readiness.connected_channel_ids) != config.buffer_channel_ids:
        raise WorkerPreflightError(
            "buffer_channel_mismatch",
            "Buffer did not verify the exact ordered channel allow-list",
        )


def _catch_up_is_off_the_planned_grid(
    slot: ScheduledSlot,
    *,
    now: datetime,
) -> bool:
    """Is this publish leaving the schedule that already guaranteed its spacing?

    A slot published at its planned time inherits the plan's spacing: slots are
    built three to four hours apart and validated that way, so nothing else has
    to prove it. That is no longer true the moment a slot is retried or its
    Buffer `dueAt` floats forward off the grid — then the plan's spacing
    describes a publish that is not happening, and the only honest source left
    is when a video LAST ACTUALLY WENT OUT.

    Which is why the local books are consulted here and not on every slot. The
    whole-log check cannot tell TikTok from YouTube: `uploads.log` rows written
    before the channel column exists gate every destination, and on 2026-08-06
    that cost the owner a real YouTube video — a channel that had received
    nothing was refused because of a TikTok catch-up. The per-channel remote
    ledger is deliberately the authority for the ordinary lane and stays that
    way. A catch-up is the new power this change introduces, and it gets the
    stricter, more conservative gate on top rather than instead.
    """

    if slot.attempts:
        return True
    nominal = slot.scheduled_for.astimezone(timezone.utc) + _REMOTE_SCHEDULE_LEAD
    return nominal <= now.astimezone(timezone.utc) + _REMOTE_SCHEDULE_SAFETY


def _publisher_after_remote_spacing(
    *,
    config: WorkerConfig,
    slot: ScheduledSlot,
    publisher_factory: PublisherFactory | None,
    root: Path,
    now: datetime,
    new_publication: bool = True,
) -> _PublisherLane:
    """Return the independently verified cadence lane for every destination.

    ``now`` is not decoration: the lane is checked at the `dueAt` this slot will
    actually ask Buffer for, which for a late or retried slot has floated
    forward off its nominal time. Checking the nominal time instead would prove
    the cadence of a publish that is not the one about to be made.

    Every NEW publication also has to clear `_publish_spacing_blocker` — the
    local books, measured from the last video that actually went out — and a
    catch-up has to clear the unbound records too. See
    `_catch_up_is_off_the_planned_grid` for that distinction.

    ``new_publication=False`` is the channel-continuation lane, and it is not an
    exception to the spacing rule so much as out of its scope: a continuation
    delivers a video that has ALREADY been published to the destination that
    missed it. The local books measure "how long since a video went out" and
    would read the half-delivered post as the reason to refuse finishing it. The
    per-channel remote ledger, which knows the destination in question received
    nothing, remains in force and is the right question to ask there.
    """

    if not config.buffer_channel_ids:
        raise WorkerPreflightError(
            "buffer_channels_missing",
            "buffer_channel_ids is an empty explicit allow-list",
        )
    if new_publication:
        too_soon = _publish_spacing_blocker(
            root,
            policy=config.policy,
            # Asked at the moment this publish is being decided, not at the
            # slot's nominal time, which for a catch-up describes a publish that
            # is not happening.
            instant=now,
            include_unbound=_catch_up_is_off_the_planned_grid(slot, now=now),
        )
        if too_soon is not None:
            raise WorkerPreflightError(*too_soon)
    try:
        publisher = _make_publisher(config, publisher_factory, root)
        readiness = publisher.connect()
        _verify_buffer_readiness(readiness, config)
    except BufferCoolingDown as error:
        # Distinct from `buffer_not_ready` on purpose. "Not ready" sends the
        # owner to check authorization, channels and tokens — none of which are
        # wrong here. The account is fine and the budget is spent, which is a
        # different problem with a different remedy (wait, or upload by hand),
        # and `_awaiting_manual_upload` keys off this to surface the render.
        raise WorkerPreflightError(
            "buffer_cooling_down",
            _safe_error(error),
        ) from error
    except Exception as error:  # noqa: BLE001 - injected/provider errors
        raise WorkerPreflightError(
            "buffer_not_ready",
            _safe_error(error),
        ) from error
    remote_schedule = _remote_schedule_time(slot.scheduled_for, now=now)
    try:
        minimum = timedelta(minutes=config.policy.minimum_spacing_minutes)
        remote_posts = publisher.scheduled_posts(
            channel_ids=config.buffer_channel_ids,
            due_at_start=remote_schedule - minimum,
            due_at_end=remote_schedule + minimum,
        )
    except Exception as error:  # noqa: BLE001 - read-only provider boundary
        raise WorkerPreflightError(
            "buffer_schedule_unavailable",
            _safe_error(error),
        ) from error
    try:
        blocked_channels = _remote_channel_spacing_blockers(
            remote_posts,
            channel_ids=config.buffer_channel_ids,
            policy=config.policy,
            instant=remote_schedule,
            undelivered_post_ids=_undelivered_remote_post_ids(root),
        )
    except Exception as error:  # noqa: BLE001 - ambiguous remote state
        raise WorkerPreflightError(
            "buffer_schedule_unavailable",
            _safe_error(error),
        ) from error
    eligible_channel_ids = tuple(
        channel_id
        for channel_id in config.buffer_channel_ids
        if channel_id not in blocked_channels
    )
    if not eligible_channel_ids:
        detail = "; ".join(
            f"{channel_id}: {blocked_channels[channel_id]}"
            for channel_id in config.buffer_channel_ids
        )
        raise WorkerPreflightError("publish_spacing_not_met", detail)
    return _PublisherLane(
        publisher=publisher,
        eligible_channel_ids=eligible_channel_ids,
        blocked_channels=tuple(
            (channel_id, blocked_channels[channel_id])
            for channel_id in config.buffer_channel_ids
            if channel_id in blocked_channels
        ),
    )


def _state_root(state_dir: Path | str) -> Path:
    root = Path(state_dir).expanduser()
    if not root.is_absolute():
        root = root.resolve()
    # The repo's own `data/` is never a state directory. Someone once ran the
    # worker with `--state-dir data` from this checkout, and `load_config`
    # seeded a scratch twin of `config.json`/`autonomy.json` there — a phantom
    # channel that an agent later read and reported as if it were the live one.
    # The twins were deleted on 2026-08-07; this is what keeps them deleted.
    #
    # Both spellings are refused, because the relative one is not the only way
    # in: `--state-dir /Users/.../apps/rankforge/data` is the same directory
    # and would otherwise miss an equality check against the resolved constant.
    if root == DATA_DIR.resolve() or root.resolve() == DATA_DIR.resolve():
        raise WorkerConfigurationError(
            f"the repo data directory is not a state directory: {root}; "
            "use the live dir under Application Support/com.eevee.desktop"
        )
    if root.is_symlink():
        raise WorkerConfigurationError(f"state directory cannot be a symlink: {root}")
    if root.exists() and not root.is_dir():
        raise WorkerConfigurationError(
            f"state directory path is not a directory: {root}"
        )
    if not root.exists():
        root.mkdir(parents=True, mode=0o700)
    return root


def _parse_config(payload: Mapping[str, Any]) -> WorkerConfig:
    if not isinstance(payload, Mapping):
        raise WorkerConfigurationError("config root must be an object")
    expected = {
        "schema_version",
        "enabled",
        "buffer_organization_id",
        "buffer_channel_ids",
        "topics",
        "reviewed_manifest_dir",
        "hosted_media",
        "schedule",
    }
    if set(payload) != expected:
        unknown = sorted(set(payload) - expected)
        missing = sorted(expected - set(payload))
        detail = []
        if unknown:
            detail.append("unexpected fields: " + ", ".join(unknown))
        if missing:
            detail.append("missing fields: " + ", ".join(missing))
        raise WorkerConfigurationError("; ".join(detail))
    if payload.get("schema_version") != CONFIG_SCHEMA_VERSION:
        raise WorkerConfigurationError("unsupported config schema_version")
    enabled = payload.get("enabled")
    if not isinstance(enabled, bool):
        raise WorkerConfigurationError("enabled must be a boolean")

    organization_id = _validated_identifier(
        payload.get("buffer_organization_id"),
        "buffer_organization_id",
    )
    raw_channels = payload.get("buffer_channel_ids")
    if not isinstance(raw_channels, list):
        raise WorkerConfigurationError("buffer_channel_ids must be an array")
    if len(raw_channels) > _MAX_CHANNELS:
        raise WorkerConfigurationError(
            f"buffer_channel_ids exceeds {_MAX_CHANNELS} destinations"
        )
    channels = tuple(
        _validated_identifier(value, "buffer_channel_ids") for value in raw_channels
    )
    if len(set(channels)) != len(channels):
        raise WorkerConfigurationError("buffer_channel_ids contains duplicates")

    raw_topics = payload.get("topics")
    if not isinstance(raw_topics, list) or not raw_topics:
        raise WorkerConfigurationError("topics must be a non-empty array")
    if len(raw_topics) > _MAX_TOPICS:
        raise WorkerConfigurationError(f"topics exceeds {_MAX_TOPICS} entries")
    topics: list[str] = []
    seen_topics: set[str] = set()
    for value in raw_topics:
        topic = _clean_topic(value)
        canonical = topic.casefold()
        if canonical in seen_topics:
            raise WorkerConfigurationError(f"topics contains a duplicate: {topic}")
        if _topic_key(topic) in _REJECTED_TOPIC_KEYS:
            raise WorkerConfigurationError(
                f"topics contains a rejected topic: {topic}"
            )
        seen_topics.add(canonical)
        topics.append(topic)

    reviewed_dir_raw = payload.get("reviewed_manifest_dir")
    if not isinstance(reviewed_dir_raw, str) or not reviewed_dir_raw.strip():
        raise WorkerConfigurationError(
            "reviewed_manifest_dir must be a non-empty absolute path"
        )
    reviewed_dir = Path(reviewed_dir_raw).expanduser()
    if not reviewed_dir.is_absolute():
        raise WorkerConfigurationError("reviewed_manifest_dir must be an absolute path")

    raw_hosted = payload.get("hosted_media")
    if not isinstance(raw_hosted, Mapping):
        raise WorkerConfigurationError(
            "hosted_media must map exact SHA-256 values to stable URLs"
        )
    if len(raw_hosted) > _MAX_HOSTED_MEDIA:
        raise WorkerConfigurationError(
            f"hosted_media exceeds {_MAX_HOSTED_MEDIA} entries"
        )
    hosted: dict[str, str] = {}
    for raw_sha, raw_url in raw_hosted.items():
        if not isinstance(raw_sha, str) or not _SHA256.fullmatch(raw_sha):
            raise WorkerConfigurationError(
                "hosted_media keys must be lowercase 64-character SHA-256"
            )
        hosted[raw_sha] = _stable_public_https_url(raw_url)

    policy = _parse_schedule(payload.get("schedule"))
    normalized = {
        "schema_version": CONFIG_SCHEMA_VERSION,
        "enabled": enabled,
        "buffer_organization_id": organization_id,
        "buffer_channel_ids": list(channels),
        "topics": topics,
        "reviewed_manifest_dir": str(reviewed_dir),
        "hosted_media": dict(sorted(hosted.items())),
        "schedule": {
            "timezone": policy.timezone_name,
            "window_start": policy.window_start.strftime("%H:%M"),
            "window_end": policy.window_end.strftime("%H:%M"),
            "minimum_posts": policy.minimum_posts,
            "maximum_posts": policy.maximum_posts,
            "minimum_spacing_minutes": policy.minimum_spacing_minutes,
            "maximum_spacing_minutes": policy.maximum_spacing_minutes,
            "topic_cooldown_days": policy.topic_cooldown_days,
        },
    }
    fingerprint = hashlib.sha256(
        json.dumps(
            normalized,
            sort_keys=True,
            separators=(",", ":"),
        ).encode("utf-8")
    ).hexdigest()
    return WorkerConfig(
        enabled=enabled,
        buffer_organization_id=organization_id,
        buffer_channel_ids=channels,
        topics=tuple(topics),
        reviewed_manifest_dir=reviewed_dir,
        hosted_media=hosted,
        policy=policy,
        fingerprint=fingerprint,
    )


def _parse_schedule(value: object) -> SchedulePolicy:
    if not isinstance(value, Mapping):
        raise WorkerConfigurationError("schedule must be an object")
    expected = {
        "timezone",
        "window_start",
        "window_end",
        "minimum_posts",
        "maximum_posts",
        "minimum_spacing_minutes",
        "maximum_spacing_minutes",
        "topic_cooldown_days",
    }
    # Optional, so every config written before 2026-08-11 still loads. An
    # absent key means "every channel uses the global floor", which is exactly
    # the old behaviour.
    optional = {"channel_spacing_minutes"}
    if set(value) - optional != expected:
        raise WorkerConfigurationError(
            "schedule must contain exactly: " + ", ".join(sorted(expected))
        )
    timezone_name = value.get("timezone")
    if not isinstance(timezone_name, str) or not timezone_name.strip():
        raise WorkerConfigurationError("schedule.timezone must be a non-empty string")
    try:
        ZoneInfo(timezone_name)
    except Exception as error:
        raise WorkerConfigurationError(
            f"schedule.timezone is unknown: {timezone_name}"
        ) from error
    integers: dict[str, int] = {}
    for field in (
        "minimum_posts",
        "maximum_posts",
        "minimum_spacing_minutes",
        "maximum_spacing_minutes",
        "topic_cooldown_days",
    ):
        raw = value.get(field)
        if isinstance(raw, bool) or not isinstance(raw, int):
            raise WorkerConfigurationError(f"schedule.{field} must be an integer")
        integers[field] = raw
    raw_channel_spacing = value.get("channel_spacing_minutes") or {}
    if not isinstance(raw_channel_spacing, Mapping):
        raise WorkerConfigurationError(
            "schedule.channel_spacing_minutes must be an object"
        )
    channel_spacing: list[tuple[str, int]] = []
    for channel_id, minutes in raw_channel_spacing.items():
        if isinstance(minutes, bool) or not isinstance(minutes, int):
            raise WorkerConfigurationError(
                f"schedule.channel_spacing_minutes.{channel_id} must be an integer"
            )
        channel_spacing.append((str(channel_id), minutes))
    try:
        return SchedulePolicy(
            channel_spacing_minutes=tuple(sorted(channel_spacing)),
            timezone_name=timezone_name,
            window_start=_parse_clock(value.get("window_start"), "window_start"),
            window_end=_parse_clock(value.get("window_end"), "window_end"),
            minimum_posts=integers["minimum_posts"],
            maximum_posts=integers["maximum_posts"],
            minimum_spacing_minutes=integers["minimum_spacing_minutes"],
            maximum_spacing_minutes=integers["maximum_spacing_minutes"],
            topic_cooldown_days=integers["topic_cooldown_days"],
        )
    except Exception as error:
        raise WorkerConfigurationError(f"schedule is invalid: {error}") from error


def _parse_clock(value: object, field: str) -> time:
    if not isinstance(value, str) or not re.fullmatch(
        r"(?:[01][0-9]|2[0-3]):[0-5][0-9]",
        value,
    ):
        raise WorkerConfigurationError(f"schedule.{field} must use HH:MM")
    hour, minute = (int(part) for part in value.split(":"))
    return time(hour, minute)


def _validated_identifier(value: object, field: str) -> str:
    if not isinstance(value, str):
        raise WorkerConfigurationError(f"{field} must contain strings")
    clean = value.strip()
    if len(clean) > _MAX_IDENTIFIER_LENGTH or not _IDENTIFIER.fullmatch(clean):
        raise WorkerConfigurationError(f"{field} contains an invalid identifier")
    return clean


def _clean_topic(value: object) -> str:
    if not isinstance(value, str):
        raise WorkerConfigurationError("topics must contain strings")
    clean = " ".join(value.split())
    if not clean or len(clean) > 160:
        raise WorkerConfigurationError("topic values must contain 1-160 characters")
    if any(not character.isprintable() for character in clean):
        raise WorkerConfigurationError("topics cannot contain control characters")
    return clean


def _stable_public_https_url(value: object) -> str:
    safe = safe_remote_http_url(value)
    if safe is None:
        raise WorkerConfigurationError("hosted_media values must be public HTTPS URLs")
    parsed = urlparse(safe)
    if parsed.scheme != "https" or parsed.query or parsed.fragment:
        raise WorkerConfigurationError(
            "hosted_media URLs must be stable HTTPS URLs without query or fragment"
        )
    return safe


def _find_reviewed_manifest(
    directory: Path,
    topic: str,
    *,
    now: datetime,
) -> ReviewedManifest:
    if directory.is_symlink():
        raise WorkerPreflightError(
            "reviewed_manifest_dir_unsafe",
            f"reviewed_manifest_dir is a symlink: {directory}",
        )
    if not directory.is_dir():
        raise WorkerPreflightError(
            "reviewed_manifest_dir_missing",
            f"reviewed_manifest_dir does not exist: {directory}",
        )
    matches: list[ReviewedManifest] = []
    for path in sorted(directory.glob("*.json")):
        if path.is_symlink() or not path.is_file():
            raise WorkerPreflightError(
                "reviewed_manifest_unsafe",
                f"reviewed manifest is not a regular file: {path}",
            )
        try:
            payload = _read_json(
                path,
                purpose="reviewed source manifest",
            )
        except WorkerConfigurationError as error:
            raise WorkerPreflightError(
                "reviewed_manifest_invalid",
                _safe_error(error),
            ) from error
        manifest_topic = payload.get("topic") if isinstance(payload, dict) else None
        if not isinstance(manifest_topic, str):
            raise WorkerPreflightError(
                "reviewed_manifest_invalid",
                f"manifest omits a string topic: {path.name}",
            )
        if _canonical_topic(manifest_topic) != _canonical_topic(topic):
            continue
        matches.append(_validate_reviewed_manifest(path, payload, topic=topic, now=now))
    if not matches:
        raise WorkerPreflightError(
            "reviewed_manifest_missing",
            f"no human-reviewed manifest matches today's topic: {topic}",
        )
    if len(matches) > 1:
        raise WorkerPreflightError(
            "reviewed_manifest_ambiguous",
            f"multiple reviewed manifests match today's topic: {topic}",
        )
    return matches[0]


def _validate_reviewed_manifest(
    path: Path,
    payload: object,
    *,
    topic: str,
    now: datetime,
) -> ReviewedManifest:
    if not isinstance(payload, dict):
        raise WorkerPreflightError(
            "reviewed_manifest_invalid",
            f"manifest root must be an object: {path.name}",
        )
    allowed_root = {
        "topic",
        "reviewed_at",
        "reviewed_by",
        "review_policy",
        "candidates",
    }
    unknown = set(payload) - allowed_root
    if unknown:
        raise WorkerPreflightError(
            "reviewed_manifest_invalid",
            f"manifest has unexpected fields: {', '.join(sorted(unknown))}",
        )
    if _canonical_topic(payload.get("topic")) != _canonical_topic(topic):
        raise WorkerPreflightError(
            "reviewed_manifest_topic_mismatch",
            f"manifest topic does not match today's topic: {path.name}",
        )
    reviewed_at = _parse_aware_datetime(
        payload.get("reviewed_at"),
        "reviewed_at",
    )
    if reviewed_at > now.astimezone(timezone.utc) + timedelta(minutes=5):
        raise WorkerPreflightError(
            "reviewed_manifest_invalid",
            f"manifest reviewed_at is in the future: {path.name}",
        )
    candidates = payload.get("candidates")
    if not isinstance(candidates, list) or not 3 <= len(candidates) <= 7:
        raise WorkerPreflightError(
            "reviewed_manifest_invalid",
            "manifest must contain three to seven reviewed candidates",
        )
    rights: list[str] = []
    for index, candidate in enumerate(candidates, start=1):
        if not isinstance(candidate, dict):
            raise WorkerPreflightError(
                "reviewed_manifest_invalid",
                f"candidate {index} is not an object",
            )
        rights_status = candidate.get("rights_status")
        if rights_status not in _PUBLISHABLE_RIGHTS:
            raise WorkerPreflightError(
                "source_rights_not_publishable",
                f"candidate {index} rights_status is "
                f"{rights_status!r}; expected licensed, "
                "creator_permission, or creative_commons",
            )
        source_url = safe_remote_http_url(candidate.get("url"))
        if source_url is None:
            raise WorkerPreflightError(
                "reviewed_manifest_invalid",
                f"candidate {index} has an unsafe or missing source URL",
            )
        _validate_rights_evidence(
            candidate.get("rights_evidence"),
            rights_status=rights_status,
            source_url=source_url,
            candidate_index=index,
            now=now,
        )
        if (
            not isinstance(candidate.get("label"), str)
            or not candidate["label"].strip()
        ):
            raise WorkerPreflightError(
                "reviewed_manifest_invalid",
                f"candidate {index} has no label",
            )
        if (
            not isinstance(
                candidate.get("curation_reason"),
                str,
            )
            or not candidate["curation_reason"].strip()
        ):
            raise WorkerPreflightError(
                "reviewed_manifest_invalid",
                f"candidate {index} has no curation_reason",
            )
        humor_score = candidate.get("humor_score")
        if (
            isinstance(humor_score, bool)
            or not isinstance(humor_score, (int, float))
            or humor_score < 7
        ):
            raise WorkerPreflightError(
                "reviewed_manifest_invalid",
                f"candidate {index} humor_score must be at least 7",
            )
        rights.append(rights_status)
    return ReviewedManifest(
        path=path,
        sha256=_sha256_file(path),
        topic=topic,
        candidate_count=len(candidates),
        source_rights=tuple(rights),
    )


def _validate_rights_evidence(
    value: object,
    *,
    rights_status: str,
    source_url: str,
    candidate_index: int,
    now: datetime,
) -> None:
    fields = {
        "rights_status",
        "source_url_sha256",
        "evidence_sha256",
        "reference",
        "verified_at",
    }
    if not isinstance(value, dict) or set(value) != fields:
        raise WorkerPreflightError(
            "source_rights_evidence_missing",
            f"candidate {candidate_index} rights_evidence must bind the "
            "rights status, source URL, evidence digest, reference, and "
            "verification time",
        )
    if value.get("rights_status") != rights_status:
        raise WorkerPreflightError(
            "source_rights_evidence_mismatch",
            f"candidate {candidate_index} evidence rights_status does not "
            "match the manifest",
        )
    expected_source_digest = hashlib.sha256(source_url.encode()).hexdigest()
    source_digest = value.get("source_url_sha256")
    if not isinstance(source_digest, str) or not _constant_time_equal(
        source_digest,
        expected_source_digest,
    ):
        raise WorkerPreflightError(
            "source_rights_evidence_mismatch",
            f"candidate {candidate_index} evidence is not bound to its source URL",
        )
    evidence_digest = value.get("evidence_sha256")
    if not isinstance(evidence_digest, str) or not _SHA256.fullmatch(evidence_digest):
        raise WorkerPreflightError(
            "source_rights_evidence_missing",
            f"candidate {candidate_index} evidence_sha256 is invalid",
        )
    reference = value.get("reference")
    if (
        not isinstance(reference, str)
        or not reference.strip()
        or len(reference) > 500
        or any(not character.isprintable() for character in reference)
    ):
        raise WorkerPreflightError(
            "source_rights_evidence_missing",
            f"candidate {candidate_index} evidence reference is invalid",
        )
    verified_at = _parse_aware_datetime(
        value.get("verified_at"),
        f"candidate {candidate_index} rights_evidence.verified_at",
    )
    if verified_at > now.astimezone(timezone.utc) + timedelta(minutes=5):
        raise WorkerPreflightError(
            "source_rights_evidence_invalid",
            f"candidate {candidate_index} evidence verification is in the future",
        )


def _validate_staged_artifact(
    stage_dir: Path,
    *,
    expected_topic: str,
    expected_sha256: str | None = None,
) -> DraftArtifact:
    raw_stage = stage_dir.expanduser()
    if raw_stage.is_symlink() or not raw_stage.is_dir():
        raise WorkerExecutionError(
            f"staged draft directory is missing or unsafe: {raw_stage}"
        )
    stage = raw_stage.resolve()
    metadata_path = stage / "metadata.json"
    if metadata_path.is_symlink() or not metadata_path.is_file():
        raise WorkerExecutionError(
            f"staged metadata is missing or unsafe: {metadata_path}"
        )
    record = _read_json(metadata_path, purpose="staged metadata")
    if not isinstance(record, dict):
        raise WorkerExecutionError("staged metadata root must be an object")
    slug = record.get("slug")
    if not isinstance(slug, str) or slug != stage.name:
        raise WorkerExecutionError("staged metadata slug does not match its directory")
    if _canonical_topic(record.get("topic")) != _canonical_topic(expected_topic):
        raise WorkerExecutionError("staged topic does not match the daily plan")
    if record.get("status") != "pending_approval":
        raise WorkerExecutionError(
            "staged draft is not rights-cleared pending_approval"
        )
    if record.get("rights_blockers") != []:
        raise WorkerExecutionError("staged metadata contains source-rights blockers")
    raw_rights = record.get("source_rights")
    if not isinstance(raw_rights, list) or not raw_rights:
        raise WorkerExecutionError("staged source_rights are missing")
    rights: list[str] = []
    for index, source in enumerate(raw_rights, start=1):
        if not isinstance(source, dict):
            raise WorkerExecutionError(
                f"staged source_rights[{index}] is not an object"
            )
        rights_status = source.get("rights_status")
        if rights_status not in _PUBLISHABLE_RIGHTS:
            raise WorkerExecutionError(
                f"staged source_rights[{index}] is not publishable"
            )
        if safe_remote_http_url(source.get("url")) is None:
            raise WorkerExecutionError(
                f"staged source_rights[{index}] has no safe source URL"
            )
        rights.append(rights_status)

    video_name = record.get("video")
    if (
        not isinstance(video_name, str)
        or not video_name
        or Path(video_name).name != video_name
    ):
        raise WorkerExecutionError("staged video filename is invalid")
    video = stage / video_name
    if video.is_symlink() or not video.is_file() or video.stat().st_size <= 0:
        raise WorkerExecutionError("staged video is missing, empty, or unsafe")
    recorded_sha = record.get("video_sha256")
    if not isinstance(recorded_sha, str) or not _SHA256.fullmatch(recorded_sha):
        raise WorkerExecutionError("staged video_sha256 is invalid")
    actual_sha = _sha256_file(video)
    if not _constant_time_equal(actual_sha, recorded_sha):
        raise WorkerExecutionError(
            "staged video bytes do not match metadata video_sha256"
        )
    if expected_sha256 is not None and not _constant_time_equal(
        actual_sha,
        expected_sha256,
    ):
        raise WorkerExecutionError(
            "staged video changed after hosted-media authorization"
        )
    return DraftArtifact(
        stage_dir=stage,
        video_file=video,
        video_sha256=actual_sha,
        caption=_staged_caption(record),
        source_rights=tuple(rights),
        slug=slug,
    )


def _staged_caption(record: Mapping[str, Any]) -> str:
    metadata = record.get("metadata")
    if not isinstance(metadata, dict):
        raise WorkerExecutionError("staged post metadata is missing")
    title = metadata.get("title")
    description = metadata.get("description")
    if not isinstance(title, str) or not title.strip():
        raise WorkerExecutionError("staged title is empty")
    if not isinstance(description, str):
        description = ""
    caption = title.strip()
    if description.strip():
        caption = f"{caption}\n\n{description.strip()}"
    return caption[:5000]


def _validate_private_staged_artifact(
    stage_dir: Path,
    *,
    expected_topic: str,
    expected_sha256: str | None = None,
) -> PrivateDraftArtifact:
    raw_stage = stage_dir.expanduser()
    if raw_stage.is_symlink() or not raw_stage.is_dir():
        raise WorkerExecutionError(
            f"private draft directory is missing or unsafe: {raw_stage}"
        )
    stage = raw_stage.resolve()
    metadata_path = stage / "metadata.json"
    if metadata_path.is_symlink() or not metadata_path.is_file():
        raise WorkerExecutionError(
            f"private draft metadata is missing or unsafe: {metadata_path}"
        )
    record = _read_json(metadata_path, purpose="private draft metadata")
    if not isinstance(record, dict):
        raise WorkerExecutionError("private draft metadata root must be an object")
    slug = record.get("slug")
    if not isinstance(slug, str) or slug != stage.name:
        raise WorkerExecutionError(
            "private draft metadata slug does not match its directory"
        )
    if _canonical_topic(record.get("topic")) != _canonical_topic(expected_topic):
        raise WorkerExecutionError(
            "private draft topic does not match the daily plan"
        )
    # An unattended draft must stop somewhere a human can see it — unless the
    # owner has already decided it should not.
    #
    # This invariant existed because nothing unattended should quietly acquire
    # publishable rights it was never granted. That reasoning still holds for
    # the licence itself, which is why `PUBLISH_WITH_OWNER_ASSUMED_RISK` is a
    # deliberate switch and off by default. What it must not do is fail the
    # whole slot: with the switch on, `rights_blockers` is empty by design and
    # the draft lands in `pending_approval`, which this then rejected as
    # corruption. The channel produced a video a day and threw every one away.
    from . import config as _config
    from .publish import owner_assumed_risk

    permitted = {"rights_review_required"}
    if owner_assumed_risk():
        permitted.add("pending_approval")
        # And "approved", which is what staging now writes.
        #
        # Writer/reader drift, diagnosed by one of her own agents on slot
        # 2026-08-05#7: with the switch on, `publish.stage` writes the approval
        # receipt itself and the record lands as "approved" — while this
        # validator still permitted only the two PRE-approval statuses. The
        # unattended worker therefore rejected the exact drafts the same switch
        # had just created, and every scheduled slot failed with
        # "automatic draft must remain ... got 'approved'".
        #
        # The invariant this guards is unchanged: an unattended draft must not
        # quietly acquire publishable rights it was never granted. "approved"
        # under `owner_assumed_risk` is not a quiet acquisition — it is his
        # standing authorization, written down as a single-use receipt bound to
        # that exact SHA-256. With the switch OFF this set is still only
        # {"rights_review_required"}, so turning it back off is a real off.
        permitted.add("approved")
    # The same drift again, one path later.
    #
    # Since 2026-08-11 there is a second way a staged draft can leave this
    # state: the direct YouTube Data API upload in `publish.py`, reached by an
    # explicit `approve` + `pending` against a single-use receipt bound to that
    # exact SHA-256. It writes `upload_in_progress`, then `uploaded` or
    # `upload_failed` — none of which this validator knew, so the first video
    # published that way immediately blocked its own slot with
    # "automatic draft must remain ... got 'uploaded'".
    #
    # These are permitted unconditionally, unlike "approved", because they are
    # not a rights claim at all — they are a record of what already happened to
    # the file. Refusing "uploaded" does not un-publish the video; it only
    # breaks the slot that published it. The rights invariant is enforced where
    # it belongs, on the receipt, which cannot be issued without a real
    # approval and cannot be replayed once consumed.
    permitted.update({"upload_in_progress", "uploaded", "upload_failed"})
    if record.get("status") not in permitted:
        raise WorkerExecutionError(
            "automatic draft must remain "
            + " or ".join(sorted(permitted))
            + f", got {record.get('status')!r}"
        )

    raw_rights = record.get("source_rights")
    if not isinstance(raw_rights, list) or len(raw_rights) < 3:
        raise WorkerExecutionError(
            "private draft must retain at least three source-rights records"
        )
    for index, source in enumerate(raw_rights, start=1):
        if not isinstance(source, dict):
            raise WorkerExecutionError(
                f"private source_rights[{index}] is not an object"
            )
        if source.get("rights_status") != "private_review_only":
            raise WorkerExecutionError(
                f"private source_rights[{index}] is not private_review_only"
            )
        if safe_remote_http_url(source.get("url")) is None:
            raise WorkerExecutionError(
                f"private source_rights[{index}] has no safe source URL"
            )

    raw_blockers = record.get("rights_blockers")
    if not isinstance(raw_blockers, list):
        raise WorkerExecutionError(
            "private draft omits one or more source-rights blockers"
        )
    # The sibling of the status accommodation above, missed when it landed:
    # with the owner-assumed-risk switch on, `_rights_blockers` in publish.py
    # deliberately emits an empty list, so demanding one blocker per source
    # here rejected every correctly staged draft — staged at 22:38, thrown
    # away at 22:52, three slots a day. The per-source `private_review_only`
    # stamp is still enforced on `source_rights` above either way.
    if not owner_assumed_risk() and len(raw_blockers) < len(raw_rights):
        raise WorkerExecutionError(
            "private draft omits one or more source-rights blockers"
        )
    rights_blockers: list[str] = []
    for blocker in raw_blockers:
        clean = _clean_detail(blocker)
        if "private_review_only" not in clean:
            raise WorkerExecutionError(
                "private draft contains an unexpected rights blocker"
            )
        rights_blockers.append(clean)

    video_name = record.get("video")
    if (
        not isinstance(video_name, str)
        or not video_name
        or Path(video_name).name != video_name
    ):
        raise WorkerExecutionError("private draft video filename is invalid")
    video = stage / video_name
    if video.is_symlink() or not video.is_file() or video.stat().st_size <= 0:
        raise WorkerExecutionError(
            "private draft video is missing, empty, or unsafe"
        )
    recorded_sha = record.get("video_sha256")
    if not isinstance(recorded_sha, str) or not _SHA256.fullmatch(recorded_sha):
        raise WorkerExecutionError("private draft video_sha256 is invalid")
    actual_sha = _sha256_file(video)
    if not _constant_time_equal(actual_sha, recorded_sha):
        raise WorkerExecutionError(
            "private draft video bytes do not match metadata video_sha256"
        )
    if expected_sha256 is not None and not _constant_time_equal(
        actual_sha,
        expected_sha256,
    ):
        raise WorkerExecutionError(
            "private draft video changed after its durable receipt"
        )
    return PrivateDraftArtifact(
        stage_dir=stage,
        video_file=video,
        video_sha256=actual_sha,
        source_count=len(raw_rights),
        rights_blockers=tuple(rights_blockers),
        slug=slug,
    )


def _private_draft_for_slot(
    root: Path,
    slot_id: str,
    *,
    expected_topic: str,
) -> PrivateDraftReceipt | None:
    registry = _load_private_draft_registry(root)
    record = registry["slots"].get(slot_id)
    if record is None:
        return None
    if _canonical_topic(record["topic"]) != _canonical_topic(expected_topic):
        raise WorkerPreflightError(
            "private_draft_stale",
            f"private draft topic does not match {slot_id}",
        )
    try:
        artifact = _validate_private_staged_artifact(
            Path(record["stage_dir"]),
            expected_topic=expected_topic,
            expected_sha256=record["video_sha256"],
        )
    except Exception as error:
        raise WorkerPreflightError(
            "private_draft_invalid",
            _safe_error(error),
        ) from error
    if str(artifact.video_file) != record["video_file"]:
        raise WorkerPreflightError(
            "private_draft_invalid",
            f"private draft video path changed for {slot_id}",
        )
    if artifact.source_count != record["source_count"]:
        raise WorkerPreflightError(
            "private_draft_invalid",
            f"private draft source count changed for {slot_id}",
        )
    if list(artifact.rights_blockers) != record["rights_blockers"]:
        raise WorkerPreflightError(
            "private_draft_invalid",
            f"private draft rights blockers changed for {slot_id}",
        )
    return PrivateDraftReceipt(
        slot_id=slot_id,
        topic=record["topic"],
        artifact=artifact,
        reviewed_manifest_blocker=record["reviewed_manifest_blocker"],
        outcome_reason=record["outcome_reason"],
        created_at=_parse_aware_datetime(record["created_at"], "created_at"),
    )


def _private_drafts_for_plan(
    root: Path,
    plan: DailyPlan,
) -> list[PrivateDraftReceipt]:
    receipts: list[PrivateDraftReceipt] = []
    for slot in plan.slots:
        receipt = _private_draft_for_slot(
            root,
            slot.slot_id,
            # Each slot's own creator: this walks every slot in the day, and
            # they are three different people now.
            expected_topic=_slot_topic(plan, slot),
        )
        if receipt is not None:
            receipts.append(receipt)
    return receipts


def _save_private_draft(
    root: Path,
    *,
    slot_id: str,
    topic: str,
    artifact: PrivateDraftArtifact,
    reviewed_manifest_blocker: str,
    outcome_reason: str,
    instant: datetime,
) -> PrivateDraftReceipt:
    registry = _load_private_draft_registry(root)
    if slot_id in registry["slots"]:
        raise WorkerExecutionError(
            f"a durable private draft already exists for {slot_id}"
        )
    registry["slots"][slot_id] = {
        "source_mode": "automatic_metadata_gated_private",
        "topic": topic,
        "stage_dir": str(artifact.stage_dir),
        "video_file": str(artifact.video_file),
        "video_sha256": artifact.video_sha256,
        "source_count": artifact.source_count,
        "rights_blockers": list(artifact.rights_blockers),
        "reviewed_manifest_blocker": _clean_detail(
            reviewed_manifest_blocker
        ),
        "outcome_reason": _clean_detail(outcome_reason),
        "created_at": instant.astimezone(timezone.utc).isoformat(),
    }
    _atomic_write_json(root / _PRIVATE_DRAFT_FILENAME, registry)
    saved = _private_draft_for_slot(
        root,
        slot_id,
        expected_topic=topic,
    )
    if saved is None:
        raise WorkerExecutionError(
            f"private draft receipt was not durably saved for {slot_id}"
        )
    return saved


def _load_private_draft_registry(root: Path) -> dict[str, Any]:
    path = root / _PRIVATE_DRAFT_FILENAME
    if not path.exists():
        if path.is_symlink():
            raise WorkerPreflightError(
                "private_draft_registry_unsafe",
                f"private draft registry is a symlink: {path}",
            )
        return {"schema_version": PRIVATE_DRAFT_SCHEMA_VERSION, "slots": {}}
    payload = _read_json(path, purpose="private draft registry")
    if not isinstance(payload, dict) or set(payload) != {
        "schema_version",
        "slots",
    }:
        raise WorkerPreflightError(
            "private_draft_registry_invalid",
            "private draft registry has unexpected fields",
        )
    if payload.get("schema_version") != PRIVATE_DRAFT_SCHEMA_VERSION:
        raise WorkerPreflightError(
            "private_draft_registry_invalid",
            "private draft registry schema_version is unsupported",
        )
    slots = payload.get("slots")
    if not isinstance(slots, dict) or len(slots) > 2_000:
        raise WorkerPreflightError(
            "private_draft_registry_invalid",
            "private draft registry slots must be a bounded object",
        )
    expected_fields = {
        "source_mode",
        "topic",
        "stage_dir",
        "video_file",
        "video_sha256",
        "source_count",
        "rights_blockers",
        "reviewed_manifest_blocker",
        "outcome_reason",
        "created_at",
    }
    for slot_id, record in slots.items():
        if (
            not isinstance(slot_id, str)
            or not isinstance(record, dict)
            or set(record) != expected_fields
        ):
            raise WorkerPreflightError(
                "private_draft_registry_invalid",
                "private draft registry contains an invalid slot record",
            )
        if record["source_mode"] != "automatic_metadata_gated_private":
            raise WorkerPreflightError(
                "private_draft_registry_invalid",
                f"private draft {slot_id} has an invalid source mode",
            )
        _clean_topic(record["topic"])
        for field in ("stage_dir", "video_file"):
            if (
                not isinstance(record[field], str)
                or not Path(record[field]).is_absolute()
            ):
                raise WorkerPreflightError(
                    "private_draft_registry_invalid",
                    f"private draft {slot_id} has invalid {field}",
                )
        if not isinstance(record["video_sha256"], str) or not _SHA256.fullmatch(
            record["video_sha256"]
        ):
            raise WorkerPreflightError(
                "private_draft_registry_invalid",
                f"private draft {slot_id} has invalid video_sha256",
            )
        if (
            isinstance(record["source_count"], bool)
            or not isinstance(record["source_count"], int)
            or record["source_count"] < 3
            or record["source_count"] > 7
        ):
            raise WorkerPreflightError(
                "private_draft_registry_invalid",
                f"private draft {slot_id} has invalid source_count",
            )
        rights_blockers = record["rights_blockers"]
        # Third twin of the owner-assumed-risk accommodation: with the switch
        # on, publish.py deliberately writes an empty blocker list, so the
        # per-source count only binds when the switch is off. The CoryxKenshin
        # slot died on the validator's copy of this predicate at 22:52 and the
        # Deji slot died on this one at 23:07 — same disease, second organ.
        from .publish import owner_assumed_risk as _owner_assumed_risk

        required_blockers = 0 if _owner_assumed_risk() else record["source_count"]
        if (
            not isinstance(rights_blockers, list)
            or len(rights_blockers) < required_blockers
            or any(not isinstance(value, str) for value in rights_blockers)
        ):
            raise WorkerPreflightError(
                "private_draft_registry_invalid",
                f"private draft {slot_id} has invalid rights_blockers",
            )
        for field in ("reviewed_manifest_blocker", "outcome_reason"):
            if (
                not isinstance(record[field], str)
                or not record[field].strip()
                or len(record[field]) > 1_500
            ):
                raise WorkerPreflightError(
                    "private_draft_registry_invalid",
                    f"private draft {slot_id} has invalid {field}",
                )
        if not record["outcome_reason"].startswith(_PRIVATE_DRAFT_OUTCOMES):
            raise WorkerPreflightError(
                "private_draft_registry_invalid",
                f"private draft {slot_id} has an invalid outcome reason",
            )
        _parse_aware_datetime(record["created_at"], "created_at")
    return payload


def _prepared_artifact(
    root: Path,
    slot_id: str,
    topic: str,
    reviewed: ReviewedManifest,
) -> DraftArtifact | None:
    try:
        registry = _load_prepared_registry(root)
    except (WorkerConfigurationError, WorkerPreflightError) as error:
        raise WorkerPreflightError(
            "prepared_registry_invalid",
            _safe_error(error),
        ) from error
    record = registry["slots"].get(slot_id)
    if record is None:
        return None
    if record["topic"] != topic:
        raise WorkerPreflightError(
            "prepared_draft_stale",
            f"prepared draft topic does not match {slot_id}",
        )
    if record["manifest_sha256"] != reviewed.sha256:
        raise WorkerPreflightError(
            "prepared_draft_stale",
            f"reviewed manifest changed after preparing {slot_id}",
        )
    try:
        return _validate_staged_artifact(
            Path(record["stage_dir"]),
            expected_topic=topic,
            expected_sha256=record["video_sha256"],
        )
    except Exception as error:
        raise WorkerPreflightError(
            "prepared_draft_invalid",
            _safe_error(error),
        ) from error


def _save_prepared_artifact(
    root: Path,
    slot_id: str,
    topic: str,
    reviewed: ReviewedManifest,
    artifact: DraftArtifact,
    instant: datetime,
) -> None:
    registry = _load_prepared_registry(root)
    registry["slots"][slot_id] = {
        "topic": topic,
        "manifest_path": str(reviewed.path),
        "manifest_sha256": reviewed.sha256,
        "stage_dir": str(artifact.stage_dir),
        "video_sha256": artifact.video_sha256,
        "created_at": instant.astimezone(timezone.utc).isoformat(),
    }
    _atomic_write_json(root / _PREPARED_FILENAME, registry)


def _load_prepared_registry(root: Path) -> dict[str, Any]:
    path = root / _PREPARED_FILENAME
    if not path.exists():
        if path.is_symlink():
            raise WorkerPreflightError(
                "prepared_registry_unsafe",
                f"prepared registry is a symlink: {path}",
            )
        return {"schema_version": PREPARED_SCHEMA_VERSION, "slots": {}}
    payload = _read_json(path, purpose="prepared draft registry")
    if not isinstance(payload, dict) or set(payload) != {
        "schema_version",
        "slots",
    }:
        raise WorkerPreflightError(
            "prepared_registry_invalid",
            "prepared registry has unexpected fields",
        )
    if payload.get("schema_version") != PREPARED_SCHEMA_VERSION:
        raise WorkerPreflightError(
            "prepared_registry_invalid",
            "prepared registry schema_version is unsupported",
        )
    slots = payload.get("slots")
    if not isinstance(slots, dict) or len(slots) > 2_000:
        raise WorkerPreflightError(
            "prepared_registry_invalid",
            "prepared registry slots must be a bounded object",
        )
    expected_fields = {
        "topic",
        "manifest_path",
        "manifest_sha256",
        "stage_dir",
        "video_sha256",
        "created_at",
    }
    for slot_id, record in slots.items():
        if (
            not isinstance(slot_id, str)
            or not isinstance(record, dict)
            or set(record) != expected_fields
        ):
            raise WorkerPreflightError(
                "prepared_registry_invalid",
                "prepared registry contains an invalid slot record",
            )
        for field in ("manifest_sha256", "video_sha256"):
            if not isinstance(record[field], str) or not _SHA256.fullmatch(
                record[field]
            ):
                raise WorkerPreflightError(
                    "prepared_registry_invalid",
                    f"prepared slot {slot_id} has invalid {field}",
                )
        for field in ("manifest_path", "stage_dir"):
            if (
                not isinstance(record[field], str)
                or not Path(record[field]).is_absolute()
            ):
                raise WorkerPreflightError(
                    "prepared_registry_invalid",
                    f"prepared slot {slot_id} has invalid {field}",
                )
        _clean_topic(record["topic"])
        _parse_aware_datetime(record["created_at"], "created_at")
    return payload


def _journal_begin(
    root: Path,
    *,
    claim: SlotClaim,
    topic: str,
    artifact: DraftArtifact,
    manifest_sha256: str,
    hosted_url: str,
    scheduled_for: datetime,
    authorization_ids: Mapping[str, str],
    eligible_channel_ids: Sequence[str],
    cadence_blocked_channels: Mapping[str, str],
    deferred_channels: Mapping[str, str],
    instant: datetime,
) -> None:
    journal = _load_publication_journal(root)
    if claim.claim_id in journal["attempts"]:
        raise WorkerExecutionError("publication journal already contains this claim")
    recorded_at = instant.astimezone(timezone.utc).isoformat()
    journal["attempts"][claim.claim_id] = {
        "continuation_snapshot_version": _CONTINUATION_SNAPSHOT_VERSION,
        "slot_id": claim.slot_id,
        "topic": topic,
        "manifest_sha256": manifest_sha256,
        "media_sha256": artifact.video_sha256,
        "media_file": str(artifact.video_file),
        "hosted_media_url": hosted_url,
        "title": topic,
        "caption": artifact.caption,
        "source_rights": list(artifact.source_rights),
        "scheduled_for": scheduled_for.astimezone(timezone.utc).isoformat(),
        "created_at": recorded_at,
        "updated_at": recorded_at,
        "status": "in_progress",
        "delivery_status": "pending",
        "publication_id": None,
        "detail": None,
        "channels": {
            channel_id: {
                "authorization_id": authorization_id,
                "status": (
                    "not_called"
                    if channel_id in eligible_channel_ids
                    or channel_id in deferred_channels
                    else "cadence_blocked"
                ),
                "updated_at": recorded_at,
                "remote_post_id": None,
                "detail": cadence_blocked_channels.get(channel_id)
                or deferred_channels.get(channel_id),
            }
            for channel_id, authorization_id in authorization_ids.items()
        },
    }
    _atomic_write_json(root / _PUBLICATION_JOURNAL_FILENAME, journal)


def _journal_channel(
    root: Path,
    claim_id: str,
    channel_id: str,
    *,
    status: str,
    instant: datetime,
    remote_post_id: str | None = None,
    detail: str | None = None,
    scheduled_for: datetime | None = None,
) -> None:
    if status not in {"calling", "confirmed", "uncertain"}:
        raise WorkerExecutionError(
            f"invalid publication journal channel status: {status}"
        )
    journal = _load_publication_journal(root)
    attempt = journal["attempts"].get(claim_id)
    if not isinstance(attempt, dict):
        raise WorkerExecutionError("publication journal claim record is missing")
    channel = attempt.get("channels", {}).get(channel_id)
    if not isinstance(channel, dict):
        raise WorkerExecutionError("publication journal channel record is missing")
    if status == "confirmed":
        if not isinstance(remote_post_id, str) or not remote_post_id.strip():
            raise WorkerExecutionError(
                "confirmed journal receipt requires a remote post ID"
            )
        channel["remote_post_id"] = remote_post_id
        channel["detail"] = None
    elif status == "uncertain":
        channel["detail"] = _clean_detail(detail or "remote outcome unknown")
    elif status == "calling":
        channel["detail"] = None
    if scheduled_for is not None:
        if scheduled_for.tzinfo is None or scheduled_for.utcoffset() is None:
            raise WorkerExecutionError("journal channel schedule has no timezone")
        channel["scheduled_for"] = scheduled_for.astimezone(timezone.utc).isoformat()
    channel["status"] = status
    channel["updated_at"] = instant.astimezone(timezone.utc).isoformat()
    attempt["updated_at"] = channel["updated_at"]
    if status == "confirmed":
        channels = attempt.get("channels")
        assert isinstance(channels, dict)
        confirmed = {
            recorded_channel_id: recorded_channel["remote_post_id"]
            for recorded_channel_id, recorded_channel in channels.items()
            if isinstance(recorded_channel_id, str)
            and isinstance(recorded_channel, dict)
            and recorded_channel.get("status") == "confirmed"
            and isinstance(recorded_channel.get("remote_post_id"), str)
            and recorded_channel["remote_post_id"]
        }
        attempt["delivery_status"] = (
            "complete"
            if len(confirmed) == len(channels) and channels
            else "pending"
        )
        attempt["publication_id"] = _compound_publication_id_from_mapping(confirmed)
    _atomic_write_json(root / _PUBLICATION_JOURNAL_FILENAME, journal)


def _journal_finish(
    root: Path,
    claim_id: str,
    *,
    status: str,
    instant: datetime,
    detail: str | None = None,
    publication_id: str | None = None,
) -> None:
    path = root / _PUBLICATION_JOURNAL_FILENAME
    if not path.exists():
        return
    if status not in {"failed", "posted"}:
        raise WorkerExecutionError(
            f"invalid publication journal terminal status: {status}"
        )
    journal = _load_publication_journal(root)
    attempt = journal["attempts"].get(claim_id)
    if not isinstance(attempt, dict):
        return
    if status == "posted":
        if (
            not isinstance(publication_id, str)
            or not publication_id.strip()
            or len(publication_id) > _MAX_PUBLICATION_ID
        ):
            raise WorkerExecutionError(
                "posted journal record requires a bounded publication ID"
            )
        attempt["publication_id"] = publication_id
        attempt["detail"] = None
        # When this video ACTUALLY went out, written once and never rewritten.
        #
        # `updated_at` cannot answer that question: it means "when this record
        # was last touched", and a per-channel reconcile touches a four-hour-old
        # attempt. Anchoring the cadence on it would make repairing one lost
        # video cost the next scheduled one — see the reconcile test that pins
        # exactly this. So the post time gets its own field, set on the
        # transition into `posted` and left alone forever after.
        attempt.setdefault(
            "posted_at", instant.astimezone(timezone.utc).isoformat()
        )
        channels = attempt.get("channels", {})
        attempt["delivery_status"] = (
            "complete"
            if isinstance(channels, dict)
            and channels
            and all(
                isinstance(channel, dict)
                and channel.get("status") == "confirmed"
                for channel in channels.values()
            )
            else "pending"
        )
    else:
        attempt["detail"] = _clean_detail(detail or "publication failed")
        for channel in attempt.get("channels", {}).values():
            if channel.get("status") == "calling":
                channel["status"] = "uncertain"
                channel["detail"] = "worker ended without a structured remote receipt"
    attempt["status"] = status
    attempt["updated_at"] = instant.astimezone(timezone.utc).isoformat()
    _atomic_write_json(path, journal)


def _journal_reconcile_delivery(
    root: Path,
    claim_id: str,
    *,
    instant: datetime,
) -> bool:
    """Refresh one posted attempt after a safe per-channel continuation.

    Returns ``True`` only when every configured destination recorded by that
    attempt is confirmed.  The autonomy slot is already terminal; this journal
    is the durable per-channel delivery truth.
    """

    journal = _load_publication_journal(root)
    attempt = journal["attempts"].get(claim_id)
    if not isinstance(attempt, dict):
        raise WorkerExecutionError("publication journal claim record is missing")
    channels = attempt.get("channels")
    if not isinstance(channels, dict) or not channels:
        raise WorkerExecutionError("publication journal channels are missing")
    confirmed: dict[str, str] = {}
    complete = True
    for channel_id, channel in channels.items():
        if not isinstance(channel_id, str) or not isinstance(channel, dict):
            raise WorkerExecutionError("publication journal channel is invalid")
        if channel.get("status") != "confirmed":
            complete = False
            continue
        remote_post_id = channel.get("remote_post_id")
        if not isinstance(remote_post_id, str) or not remote_post_id.strip():
            raise WorkerExecutionError(
                "confirmed journal channel has no remote post ID"
            )
        confirmed[channel_id] = remote_post_id
    attempt["delivery_status"] = "complete" if complete else "pending"
    if confirmed:
        attempt["publication_id"] = _compound_publication_id_from_mapping(confirmed)
    attempt["updated_at"] = instant.astimezone(timezone.utc).isoformat()
    _atomic_write_json(root / _PUBLICATION_JOURNAL_FILENAME, journal)
    return complete


def _load_delivery_reconcile_ledger(root: Path) -> dict[str, Any]:
    path = root / _DELIVERY_RECONCILE_FILENAME
    if not path.exists():
        if path.is_symlink():
            raise WorkerExecutionError(
                f"delivery reconcile ledger is a symlink: {path}"
            )
        return {"schema_version": 1, "failures": {}}
    payload = _read_json(path, purpose="delivery reconcile ledger")
    if (
        not isinstance(payload, dict)
        or set(payload) != {"schema_version", "failures"}
        or payload.get("schema_version") != 1
        or not isinstance(payload.get("failures"), dict)
        or len(payload["failures"]) > _MAX_RECONCILE_FAILURES
    ):
        raise WorkerExecutionError(
            "delivery reconcile ledger has an invalid root record"
        )
    return payload


def _undelivered_remote_post_ids(root: Path) -> frozenset[str]:
    """Every remote post the ledger has proven Buffer never actually delivered.

    Buffer keeps calling these posts "sent", so the read-only cadence scan
    counts them as real publishes and holds the lane behind them for three
    hours. On 2026-08-07 one spam-flagged TikTok ghost did exactly that. A post
    only lands here after its own failure notice was read and reconciled, so
    the exclusion always traces to Buffer's own words about that exact ID.

    Deliberately swallows a bad ledger and returns nothing. This is called
    inside the publish path, where raising would turn a corrupt bookkeeping
    file into a blocked slot — the ghost would go back to starving the lane,
    which is strictly worse than the state this reads.
    """

    try:
        ledger = _load_delivery_reconcile_ledger(root)
    except Exception:  # noqa: BLE001 - a corrupt ledger must not block publishing
        return frozenset()
    excluded = set()
    for record in ledger["failures"].values():
        if not isinstance(record, Mapping):
            continue
        post_id = record.get("undelivered_post_id")
        if isinstance(post_id, str) and post_id.strip():
            excluded.add(post_id.strip())
    return frozenset(excluded)


def _requeue_channel_delivery(
    root: Path,
    claim_id: str,
    channel_id: str,
    *,
    instant: datetime,
    detail: str,
) -> str:
    """Return one dead destination to the FIFO queue, and only that one.

    The repost itself is not performed here. Flipping the channel back to
    ``not_called`` hands it to `_channel_delivery_queues`, which re-verifies
    the exact bytes, re-uses the caption and rights envelope the journal froze,
    and refuses to touch any channel that is already confirmed — the machinery
    that has been publishing continuations for weeks. Writing a second Buffer
    call by hand here would be a quietly divergent copy of it.

    A fresh authorization ID, because the old one is bound to the post that
    died: reusing it would make the two calls indistinguishable in the journal
    and in any receipt validation that keys on it.
    """

    journal = _load_publication_journal(root)
    attempt = journal["attempts"].get(claim_id)
    if not isinstance(attempt, dict):
        raise WorkerExecutionError("publication journal claim record is missing")
    channels = attempt.get("channels")
    if not isinstance(channels, dict):
        raise WorkerExecutionError("publication journal channels are missing")
    channel = channels.get(channel_id)
    if not isinstance(channel, dict):
        raise WorkerExecutionError("publication journal channel record is missing")
    authorization_id = (
        f"{claim_id}.{hashlib.sha256(channel_id.encode()).hexdigest()[:16]}.redelivery"
    )
    channel["status"] = "not_called"
    channel["remote_post_id"] = None
    channel["authorization_id"] = authorization_id
    channel["detail"] = _clean_detail(detail)
    channel["updated_at"] = instant.astimezone(timezone.utc).isoformat()
    attempt["delivery_status"] = "pending"
    attempt["updated_at"] = channel["updated_at"]
    _atomic_write_json(root / _PUBLICATION_JOURNAL_FILENAME, journal)
    return authorization_id


def _journaled_delivery_for_slug(root: Path, slug: str) -> tuple[str, Mapping[str, Any]]:
    """The one journal attempt whose staged directory carries this slug.

    `uploads.log` records the stage directory name and the journal records the
    absolute media path, so the directory name is the only join between what
    Buffer's failure notice matched and what this worker can replay. Anything
    other than exactly one match is refused rather than guessed: the caller
    turns that into a terminal ledger entry, and a wrong guess reposts a video
    that is already live.
    """

    matches = [
        (claim_id, attempt)
        for claim_id, attempt in _load_publication_journal(root)["attempts"].items()
        if isinstance(claim_id, str)
        and isinstance(attempt, Mapping)
        and isinstance(attempt.get("media_file"), str)
        and Path(attempt["media_file"]).parent.name == slug
    ]
    if len(matches) != 1:
        raise WorkerExecutionError(
            f"{len(matches)} journaled attempts stage {slug}; exactly one is replayable"
        )
    return matches[0]


def _load_publication_journal(root: Path) -> dict[str, Any]:
    path = root / _PUBLICATION_JOURNAL_FILENAME
    if not path.exists():
        if path.is_symlink():
            raise WorkerExecutionError(f"publication journal is a symlink: {path}")
        return {"schema_version": 1, "attempts": {}}
    payload = _read_json(path, purpose="publication journal")
    if (
        not isinstance(payload, dict)
        or set(payload) != {"schema_version", "attempts"}
        or payload.get("schema_version") != 1
        or not isinstance(payload.get("attempts"), dict)
        or len(payload["attempts"]) > 5_000
    ):
        raise WorkerExecutionError("publication journal has an invalid root record")
    return payload


def _channel_delivery_queues(
    root: Path,
    channel_ids: Sequence[str],
) -> dict[str, _ChannelDeliveryQueue]:
    """Return each destination's oldest safe continuation in FIFO order.

    ``confirmed`` is terminal and skipped. ``cadence_blocked`` and
    ``not_called`` are safe because the journal proves no remote mutation was
    attempted for that channel. ``calling`` and ``uncertain`` freeze only that
    channel: retrying either can duplicate a post, but it must not silence an
    unrelated destination.
    """

    ordered_channels = tuple(channel_ids)
    journal = _load_publication_journal(root)
    attempts: list[tuple[datetime, str, Mapping[str, Any]]] = []
    for raw_claim_id, raw_attempt in journal["attempts"].items():
        if not isinstance(raw_claim_id, str) or not raw_claim_id:
            raise WorkerExecutionError("publication journal claim ID is invalid")
        if not isinstance(raw_attempt, Mapping):
            raise WorkerExecutionError("publication journal attempt is not an object")
        # Entries written before per-channel continuation existed did not bind
        # the exact caption and rights envelope. Some were subsequently
        # backfilled by hand, outside this journal. They remain useful history,
        # but automatically replaying their `not_called` fields can duplicate a
        # real post. Quarantine them from both retry and lane holds; the live
        # read-only Buffer ledger still protects the cadence of new work.
        if (
            raw_attempt.get("continuation_snapshot_version")
            != _CONTINUATION_SNAPSHOT_VERSION
        ):
            continue
        raw_channels = raw_attempt.get("channels")
        if not isinstance(raw_channels, Mapping):
            # Older spacing-only journal fixtures carry no channel ledger and
            # cannot represent a continuation.
            continue
        raw_order = raw_attempt.get("scheduled_for") or raw_attempt.get("created_at")
        try:
            order = _parse_aware_datetime(raw_order, "journal scheduled_for")
        except WorkerPreflightError:
            order = datetime.min.replace(tzinfo=timezone.utc)
        attempts.append((order, raw_claim_id, raw_attempt))
    attempts.sort(key=lambda item: (item[0], item[1]))

    queues: dict[str, _ChannelDeliveryQueue] = {}
    for channel_id in ordered_channels:
        queue = _ChannelDeliveryQueue()
        for _order, claim_id, attempt in attempts:
            channels = attempt["channels"]
            raw_channel = channels.get(channel_id)
            if raw_channel is None:
                continue
            if not isinstance(raw_channel, Mapping):
                queue = _ChannelDeliveryQueue(
                    hold=f"{claim_id} has an invalid channel record"
                )
                break
            status = raw_channel.get("status")
            if status == "confirmed":
                remote_post_id = raw_channel.get("remote_post_id")
                if not isinstance(remote_post_id, str) or not remote_post_id.strip():
                    queue = _ChannelDeliveryQueue(
                        hold=f"{claim_id} claims confirmation without a receipt ID"
                    )
                    break
                continue
            if status in {"calling", "uncertain"}:
                queue = _ChannelDeliveryQueue(
                    hold=(
                        f"{claim_id} is {status}; its remote outcome cannot be "
                        "retried safely"
                    )
                )
                break
            if status not in {"cadence_blocked", "not_called"}:
                queue = _ChannelDeliveryQueue(
                    hold=f"{claim_id} has unsupported channel status {status!r}"
                )
                break
            if attempt.get("status") == "in_progress":
                queue = _ChannelDeliveryQueue(
                    hold=f"{claim_id} is still an unresolved publication attempt"
                )
                break
            try:
                pending = _pending_channel_delivery(
                    claim_id=claim_id,
                    channel_id=channel_id,
                    attempt=attempt,
                    channel=raw_channel,
                )
            except Exception as error:  # noqa: BLE001 - unsafe replay freezes lane
                queue = _ChannelDeliveryQueue(
                    hold=f"{claim_id} cannot be replayed exactly: {_safe_error(error)}"
                )
            else:
                queue = _ChannelDeliveryQueue(pending=pending)
            break
        queues[channel_id] = queue
    return queues


def _pending_channel_delivery(
    *,
    claim_id: str,
    channel_id: str,
    attempt: Mapping[str, Any],
    channel: Mapping[str, Any],
) -> _PendingChannelDelivery:
    """Rehydrate only a byte- and metadata-bound request that was never called."""

    slot_id = attempt.get("slot_id")
    if not isinstance(slot_id, str) or not slot_id.strip():
        raise WorkerExecutionError("pending attempt has no slot ID")
    title = _clean_topic(attempt.get("title", attempt.get("topic")))
    media_sha256 = attempt.get("media_sha256")
    if not isinstance(media_sha256, str) or not _SHA256.fullmatch(media_sha256):
        raise WorkerExecutionError("pending attempt has an invalid media SHA-256")
    media_file = attempt.get("media_file")
    if not isinstance(media_file, str) or not Path(media_file).is_absolute():
        raise WorkerExecutionError("pending attempt has an invalid media path")
    video = Path(media_file)
    if (
        video.is_symlink()
        or video.parent.is_symlink()
        or not video.is_file()
        or video.stat().st_size <= 0
    ):
        raise WorkerExecutionError("pending media is missing, empty, or unsafe")
    actual_sha256 = _sha256_file(video)
    if not _constant_time_equal(actual_sha256, media_sha256):
        raise WorkerExecutionError("pending media bytes changed after authorization")
    hosted_media_url = _stable_public_https_url(attempt.get("hosted_media_url"))
    authorization_id = channel.get("authorization_id")
    if (
        not isinstance(authorization_id, str)
        or len(authorization_id) > _MAX_IDENTIFIER_LENGTH
        or not _IDENTIFIER.fullmatch(authorization_id)
    ):
        raise WorkerExecutionError("pending channel authorization ID is invalid")
    scheduled_for = _parse_aware_datetime(
        attempt.get("scheduled_for"),
        "pending scheduled_for",
    )

    caption = attempt.get("caption")
    raw_rights = attempt.get("source_rights")
    if (
        not isinstance(caption, str)
        or not caption.strip()
        or len(caption) > 5_000
        or any(
            not character.isprintable() and character not in "\n\t"
            for character in caption
        )
    ):
        raise WorkerExecutionError("pending caption snapshot is invalid")
    if (
        not isinstance(raw_rights, list)
        or not raw_rights
        or len(raw_rights) > 500
        or any(
            not isinstance(right, str)
            or not right.strip()
            or len(right) > 80
            for right in raw_rights
        )
    ):
        raise WorkerExecutionError("pending source-rights snapshot is invalid")
    artifact = DraftArtifact(
        stage_dir=video.parent.resolve(),
        video_file=video.resolve(),
        video_sha256=media_sha256,
        caption=caption,
        source_rights=tuple(raw_rights),
        slug=video.parent.name,
    )
    channels = attempt.get("channels")
    assert isinstance(channels, Mapping)
    had_confirmed = any(
        isinstance(record, Mapping) and record.get("status") == "confirmed"
        for record in channels.values()
    )
    return _PendingChannelDelivery(
        claim_id=claim_id,
        slot_id=slot_id,
        channel_id=channel_id,
        artifact=artifact,
        hosted_media_url=hosted_media_url,
        title=title,
        authorization_id=authorization_id,
        scheduled_for=scheduled_for,
        had_confirmed_channel=had_confirmed,
    )


def _publish_spacing_blocker(
    root: Path,
    *,
    policy: SchedulePolicy,
    instant: datetime,
    include_unbound: bool = True,
) -> tuple[str, str] | None:
    """Refuse a publish that is too close behind the last one.

    The schedule was the only thing holding his "3 hours apart" on this path:
    slots are planned that far apart, so nothing else had to check. That holds
    right up until the slot times stop being the publishing times — a plan
    reset that marks eight past-due slots planned again hands the worker eight
    due slots at once, and a claim-one-per-tick worker on a 15-minute timer
    then empties that backlog at four videos an hour. On 2026-08-04 three
    videos in an hour cost the channel a community-guidelines strike, and
    `deliver.require_publish_spacing` was written for exactly this — but it
    guards the manual path, and the unattended one that publishes every video
    the channel actually gets had no equivalent.

    Choose the newest real publication across both books and measure from when
    it ACTUALLY went out.  Both books now agree on that reading; see
    `_last_journal_anchor` for why the plan is no longer allowed to be the clock.

    Blocked, never failed: the slot stays planned, spends no retry attempt, and
    goes out on the tick after the gap becomes honest.  A slot deferred this way
    is not late in any sense that matters — `_remote_schedule_time` floats its
    Buffer `dueAt` forward with it.

    ``include_unbound`` decides whether records with no destination identity —
    legacy `uploads.log` rows — count.  They gate every channel at once, which
    on 2026-08-06 refused a YouTube video because of a TikTok catch-up, so the
    ordinary on-grid lane leaves those to Buffer's exact per-channel ledger.  A
    catch-up counts them: it is by definition no longer where the plan promised
    it would be, and the new power is the one that should carry the conservative
    reading.  The journal's own `posted` attempts always count, on every lane —
    that is this worker's record of what it actually put on the channel, and
    nothing about per-channel identity makes it safe to ignore.

    `RANKFORGE_ALLOW_CLOSE_PUBLISH` is the deliberate override, the same one
    the manual path honours, and it has to be set on purpose.
    """
    if os.environ.get("RANKFORGE_ALLOW_CLOSE_PUBLISH", "").strip():
        return None
    minimum = timedelta(minutes=policy.minimum_spacing_minutes)
    if minimum <= timedelta(0):
        return None
    last = _last_publication_anchor(root, include_unbound=include_unbound)
    if last is None:
        return None
    elapsed = instant - last.spacing_at
    if elapsed >= minimum or elapsed < timedelta(0):
        # A stamp ahead of `instant` is not evidence of a recent publish — it is
        # a clock or a fixture disagreeing — and reading it as one would hold
        # the channel shut for as long as the disagreement lasts.
        return None
    basis = (
        "the last video actually posted"
        if last.source == "journal_post"
        else "the newest unbound publish reached Buffer"
    )
    return (
        "publish_spacing_not_met",
        (
            f"{basis} {elapsed.total_seconds() / 60:.0f} minutes ago and the schedule is "
            f"{policy.minimum_spacing_minutes} minutes apart; this slot stays "
            "planned until the gap is honest"
        ),
    )


def _remote_publish_spacing_blocker(
    posts: Sequence[BufferScheduledPost],
    *,
    channel_ids: Sequence[str],
    policy: SchedulePolicy,
    instant: datetime,
    undelivered_post_ids: frozenset[str] = frozenset(),
) -> tuple[str, str] | None:
    """Return a blocker only when every requested destination is blocked."""

    blocked = _remote_channel_spacing_blockers(
        posts,
        channel_ids=channel_ids,
        policy=policy,
        instant=instant,
        undelivered_post_ids=undelivered_post_ids,
    )
    if len(blocked) != len(tuple(channel_ids)):
        return None
    return (
        "publish_spacing_not_met",
        "; ".join(
            f"{channel_id}: {blocked[channel_id]}" for channel_id in channel_ids
        ),
    )


def _remote_channel_spacing_blockers(
    posts: Sequence[BufferScheduledPost],
    *,
    channel_ids: Sequence[str],
    policy: SchedulePolicy,
    instant: datetime,
    undelivered_post_ids: frozenset[str] = frozenset(),
) -> dict[str, str]:
    """Return exact cadence evidence only for destinations that conflict.

    Posts the delivery ledgers have proven undelivered are dropped before the
    conflict scan: Buffer keeps reporting them "sent", and on 2026-08-07 one
    spam-flagged TikTok ghost cadence-starved that whole lane. Only ledgered
    IDs are dropped — see `exclude_undelivered_posts` for the reasoning.
    """

    if os.environ.get("RANKFORGE_ALLOW_CLOSE_PUBLISH", "").strip():
        return {}
    posts = exclude_undelivered_posts(posts, undelivered_post_ids)
    # Per destination, not one number for all of them: TikTok blocked three
    # posts as "potential spam" at the cadence YouTube accepted without a
    # murmur, so the floor that protects one channel over-throttles the other.
    minimum = timedelta(minutes=policy.minimum_spacing_minutes)
    if minimum <= timedelta(0):
        return {}
    ordered_targets = tuple(channel_ids)
    targets = frozenset(ordered_targets)
    if not targets:
        raise ValueError("remote spacing has no target channels")
    if len(targets) != len(ordered_targets):
        raise ValueError("remote spacing target channels are not unique")
    if instant.tzinfo is None or instant.utcoffset() is None:
        raise ValueError("remote spacing slot time has no timezone")
    slot_time = instant.astimezone(timezone.utc)
    conflicts: dict[
        str, list[tuple[timedelta, BufferScheduledPost, timedelta]]
    ] = {channel_id: [] for channel_id in ordered_targets}
    for post in posts:
        if not isinstance(post, BufferScheduledPost):
            raise TypeError("Buffer schedule contains an invalid post record")
        if post.channel_id not in targets:
            continue
        if post.due_at.tzinfo is None or post.due_at.utcoffset() is None:
            raise ValueError("Buffer schedule dueAt has no timezone")
        delta = slot_time - post.due_at.astimezone(timezone.utc)
        distance = abs(delta)
        channel_minimum = timedelta(
            minutes=policy.spacing_minutes_for(post.channel_id)
        )
        if distance < channel_minimum:
            conflicts[post.channel_id].append((distance, post, delta))
    blocked: dict[str, str] = {}
    for channel_id in ordered_targets:
        channel_conflicts = conflicts[channel_id]
        if not channel_conflicts:
            continue
        _, post, delta = min(
            channel_conflicts,
            key=lambda item: (
                item[0],
                item[1].due_at,
                item[1].remote_post_id,
            ),
        )
        minutes = abs(delta.total_seconds()) / 60
        relation = "before" if delta >= timedelta(0) else "after"
        blocked[channel_id] = (
            f"Buffer post {post.remote_post_id} is {post.status} at "
            f"{post.due_at.astimezone(timezone.utc).isoformat()} — "
            f"{minutes:.0f} minutes {relation} this immutable slot; posts must "
            f"be {policy.spacing_minutes_for(channel_id)} minutes apart on "
            f"this channel"
        )
    return blocked


@dataclass(frozen=True)
class _PublicationSpacingAnchor:
    """Newest observed publish and the timestamp its cadence is bound to."""

    observed_at: datetime
    spacing_at: datetime
    source: str


def _last_publication_anchor(
    root: Path,
    *,
    include_unbound: bool = True,
    channel_id: str | None = None,
) -> _PublicationSpacingAnchor | None:
    """Select the newest publish, then return its honest spacing anchor.

    Two paths publish to his channels and they keep separate books: this worker
    writes the publication journal, and `deliver` — the manual path, and the one
    the T-60 preflight drives — writes `uploads.log`. A guard that reads only
    its own book enforces spacing against its own posts and is blind to the
    other's. That is not theoretical: at 00:21 on 2026-08-06 the preflight put
    the Jidion episode on both channels while this worker was mid-sourcing on
    slot #2, and the journal had no `posted` attempt in it at all. Reading one
    book would have let the second video out fourteen minutes behind the first.

    From the journal, only `posted` attempts count: a failed one never reached
    the channel and must not silence the next real slot for three hours over a
    video nobody can watch.
    """
    # Per channel when the caller knows the destination.
    #
    # A slot posts to two channels and either can fail alone. Anchoring both to
    # the slot means a TikTok refusal is punished with a three-hour hold that
    # only YouTube earned — and each further refusal pushes TikTok further
    # behind, which is exactly what happened on 2026-08-10.
    books = [_last_journal_anchor(root, channel_id)]
    if include_unbound:
        books.append(_last_upload_log_anchor(channel_id))
    candidates = [anchor for anchor in books if anchor is not None]
    return max(candidates, key=lambda item: item.observed_at) if candidates else None


def _last_upload_log_anchor(
    channel_id: str | None = None,
) -> _PublicationSpacingAnchor | None:
    """The newest `deliver` record, conservatively anchored to post time.

    `uploads.log` has no slot ID or scheduled timestamp.  Falling back to the
    observed time is intentional: inventing an earlier slot binding can create
    a burst on one channel when the record was a manual or catch-up publish.
    """
    path = _uploads_log_path()
    try:
        text = path.read_text(errors="ignore")
    except OSError:
        return None
    latest: datetime | None = None
    for line in text.splitlines():
        columns = line.split("\t")
        head = columns[0].strip() if columns else ""
        if not head:
            continue
        # An optional fourth column names the channel this row went to.
        #
        # Rows without one are UNBOUND and gate every destination, which is the
        # conservative reading and the historical behaviour. But a post that
        # only reached one channel should only hold that channel: on 2026-08-10
        # TikTok refused a video, he uploaded it by hand from his phone, and
        # recording that as unbound would have held YouTube for three hours over
        # a video YouTube already had. The failure and the remedy would both
        # have cost him a slot.
        row_channel = columns[3].strip() if len(columns) > 3 else ""
        if row_channel and channel_id is not None and row_channel != channel_id:
            continue
        # A row that NAMES its channel is not unbound, even when the caller is
        # asking globally.
        #
        # This cost slot 2026-08-10#4 two hours. He uploaded the Jynxzi video
        # by hand to one channel at 14:56Z after TikTok refused it. The row
        # carried that channel id, but the on-grid gate asks without a channel,
        # and the `channel_id is not None` guard above let the row through — so
        # a post that reached ONE destination held BOTH for three hours, and
        # the slot behind it went 119 minutes late on its way to being lost at
        # day end.
        #
        # Dropping it here does not loosen the cadence by a second. The
        # interval is untouched; what changes is which channels a single-
        # channel post is allowed to speak for. The precise enforcement is
        # still downstream and unchanged: the journal anchor is consulted per
        # channel, and `_remote_channel_spacing_blockers` checks Buffer's own
        # per-destination ledger immediately after this gate. A genuinely
        # unbound legacy row — three columns, no destination — still gates
        # every channel, which is the conservative reading it earned.
        if row_channel and channel_id is None:
            continue
        try:
            stamp = datetime.fromisoformat(head)
        except ValueError:
            continue
        if stamp.tzinfo is None:
            stamp = stamp.replace(tzinfo=timezone.utc)
        if latest is None or stamp > latest:
            latest = stamp
    if latest is None:
        return None
    return _PublicationSpacingAnchor(
        observed_at=latest,
        spacing_at=latest,
        source="uploads_log_unbound",
    )


def _uploads_log_path() -> Path:
    return UPLOADS_LOG_PATH


def _last_journal_anchor(
    root: Path, channel_id: str | None = None
) -> _PublicationSpacingAnchor | None:
    """When a video last actually went out — optionally on ONE channel.

    # Why the channel matters

    2026-08-10. The 07:20 Jynxzi post was accepted by Buffer, journaled
    `status: posted`, and TikTok refused it as spam at 08:38. The slot is
    posted, because YouTube took it. TikTok has nothing.

    This function counted that slot for both, so TikTok's next post was held
    three hours from a video that only exists on YouTube — and every further
    refusal pushed it back again. The channel that FAILED gets punished for the
    channel that succeeded, and the gap compounds. He noticed before I did:
    "The last scheduled post, at least from what I see on tiktok, was 4 hours
    ago. Yes, that's late."

    Spacing exists to stop a burst on a platform. A platform that received
    nothing cannot be bursting, so with a `channel_id` this counts only
    attempts that channel actually confirmed, and skips any whose remote post
    the delivery ledgers have since proven undelivered.

    Called with no `channel_id` it behaves exactly as before, which keeps the
    global guard intact for callers that have no destination in hand.
    """
    try:
        journal = _load_publication_journal(root)
    except Exception:  # noqa: BLE001 - not this check's failure to report
        # An unreadable journal is a corrupt-state problem, and `_journal_begin`
        # raises on it terminally a few steps later. Turning it into a silent
        # three-hour hold here would hide that behind a spacing message.
        return None
    latest: _PublicationSpacingAnchor | None = None
    undelivered = _undelivered_remote_post_ids(root)
    for attempt in journal["attempts"].values():
        if not isinstance(attempt, dict) or attempt.get("status") != "posted":
            continue
        if channel_id is not None:
            record = (attempt.get("channels") or {}).get(channel_id)
            if not isinstance(record, dict):
                continue  # this channel was never even attempted
            if record.get("status") != "confirmed":
                continue
            # Buffer's "confirmed" means Buffer finished its hop, not that the
            # channel kept the post. A remote id the reconciler has proven
            # undelivered is not a post, and must not gate the next one.
            if str(record.get("remote_post_id") or "") in undelivered:
                continue
        observed = _journal_instant(attempt.get("updated_at"))
        if observed is None:
            continue
        # Anchored on when the video ACTUALLY went out — never on the slot time
        # that authorized it, and never on when the record was last touched.
        #
        # This used to resolve the attempt back to its scheduler slot and measure
        # the next gap from the PLAN, so a post that landed forty minutes late
        # still let the next slot go at its nominal time: forty minutes early
        # against the only clock the platform can see. The owner's rule is that
        # the plan is not the clock — "from that time it's posted, it's a 3 hour
        # cadence after that."
        #
        # `posted_at` is the honest answer and `updated_at` is the fallback for
        # attempts journaled before that field existed. Reconciles rewrite
        # `updated_at`, which is why the newest record is still SELECTED by it
        # while the gap is MEASURED from `posted_at`.
        posted = _journal_instant(attempt.get("posted_at")) or observed
        candidate = _PublicationSpacingAnchor(
            observed_at=observed,
            spacing_at=posted,
            source="journal_post",
        )
        if latest is None or candidate.observed_at > latest.observed_at:
            latest = candidate
    return latest


def _journal_instant(raw: object) -> datetime | None:
    """One journal timestamp, or None when it is missing or unreadable."""
    if not isinstance(raw, str):
        return None
    try:
        stamp = datetime.fromisoformat(raw)
    except ValueError:
        return None
    return stamp if stamp.tzinfo is not None else stamp.replace(tzinfo=timezone.utc)


def _journal_attempt(
    root: Path,
    claim_id: str,
) -> dict[str, Any] | None:
    path = root / _PUBLICATION_JOURNAL_FILENAME
    if not path.exists():
        return None
    journal = _load_publication_journal(root)
    attempt = journal["attempts"].get(claim_id)
    if attempt is None:
        return None
    if not isinstance(attempt, dict):
        raise WorkerExecutionError("publication journal attempt is not an object")
    return attempt


def _validate_receipt(
    receipt: BufferPostReceipt,
    *,
    request: BufferPostRequest,
    organization_id: str,
) -> None:
    checks = {
        "remote post ID": getattr(receipt, "remote_post_id", None),
        "account ID": getattr(receipt, "account_id", None) == organization_id,
        "channel ID": getattr(receipt, "channel_id", None) == request.channel_id,
        "media SHA-256": getattr(receipt, "media_sha256", None)
        == request.expected_sha256,
        "authorization ID": getattr(receipt, "authorization_id", None)
        == request.authorization_id,
    }
    if (
        not isinstance(checks["remote post ID"], str)
        or not checks["remote post ID"].strip()
    ):
        raise WorkerExecutionError("Buffer receipt omitted a remote post ID")
    failed = [
        name
        for name, result in checks.items()
        if name != "remote post ID" and result is not True
    ]
    if failed:
        raise WorkerExecutionError(
            "Buffer receipt binding mismatch: " + ", ".join(failed)
        )


def _compound_publication_id(
    receipts: Sequence[BufferPostReceipt],
) -> str:
    return _compound_publication_id_from_mapping(_receipt_mapping(receipts))


def _compound_publication_id_from_mapping(
    receipts: Mapping[str, str],
) -> str:
    mapping = [[channel_id, receipts[channel_id]] for channel_id in sorted(receipts)]
    raw = json.dumps(mapping, separators=(",", ":"), ensure_ascii=True)
    encoded = base64.urlsafe_b64encode(raw.encode("utf-8")).decode().rstrip("=")
    candidate = f"buffer-multi:v1:{encoded}"
    if len(candidate) <= _MAX_PUBLICATION_ID:
        return candidate
    digest = hashlib.sha256(raw.encode("utf-8")).hexdigest()
    return f"buffer-multi:v1:sha256:{digest}:channels:{len(mapping)}"


def _receipt_mapping(
    receipts: Sequence[BufferPostReceipt],
) -> dict[str, str]:
    return {receipt.channel_id: receipt.remote_post_id for receipt in receipts}


def _terminal_reason(
    code: str,
    detail: str,
    receipts: Sequence[BufferPostReceipt],
) -> str:
    confirmed = ",".join(
        f"{receipt.channel_id}={receipt.remote_post_id}" for receipt in receipts
    )
    suffix = f"; confirmed={confirmed}" if confirmed else "; confirmed=none"
    return f"{_clean_code(code)}: {_clean_detail(detail)}{suffix}"[:2_000]


def _remote_schedule_time(
    scheduled_for: datetime,
    *,
    now: datetime | None = None,
) -> datetime:
    """One fixed offset from the slot, or from now when the slot is already late.

    The offset used to be measured from the slot time alone, which meant a slot
    running more than thirty minutes late asked Buffer for a `dueAt` in the past.
    Buffer will not take that, so `_expire_missed_publication_window` closed the
    slot rather than "compress the cadence by inventing a later dueAt" — and
    thirteen of last week's twenty-two failures were that skip, each one a video
    the owner never got.

    Inventing a later `dueAt` is what he asked for: "you try again until that
    video is posted. And then from that time it's posted, it's a 3 hour cadence
    after that." It is safe to invent one now, and it was not safe before, for a
    specific reason: the cadence is no longer read off the plan. Both spacing
    gates — `_publish_spacing_blocker` locally and
    `_remote_channel_spacing_blockers` against Buffer's own book — are asked at
    THIS floated instant and measured against the last real publication, so a
    late slot can only move forward into a gap that is genuinely three hours
    wide. Nothing here compresses anything; it just stops throwing the video
    away for being late.
    """

    nominal = scheduled_for.astimezone(timezone.utc) + _REMOTE_SCHEDULE_LEAD
    if now is None:
        return nominal
    current = now.astimezone(timezone.utc)
    # The nominal time is used whenever Buffer can still take it, so an on-time
    # slot behaves exactly as it always has and the remote schedule keeps its
    # 3-4h grid. Only past the safety margin — the same boundary the old
    # twenty-five-minute skip used — does the slot get a fresh lead off now.
    if nominal > current + _REMOTE_SCHEDULE_SAFETY:
        return nominal
    return current + _REMOTE_SCHEDULE_LEAD


def _fail_slot_attempt(
    store: AutonomyStateStore,
    claim: SlotClaim,
    reason: str,
    *,
    instant: datetime,
) -> dict[str, Any]:
    """Close one failed attempt, keeping the slot alive unless it is out of tries.

    Every call site that used to `store.mark_failed(...)` on a pre-remote-call
    failure comes through here instead. The difference is the whole feature: a
    failure parks the slot with a backoff and it is tried again, and only the
    bound — five attempts, or the end of its local day — makes it terminal.

    Deliberately NOT routed here: anything that happened after a Buffer call was
    made. A retry there could put a second copy of the same video on the channel,
    and the owner's rule about never skipping a slot does not outrank the rule
    about never bursting.
    """

    attempt = store.record_failed_attempt(
        claim.claim_id,
        reason,
        at=max(instant, claim.claimed_at),
    )
    if attempt.retrying:
        assert attempt.next_attempt_at is not None
        return {
            "result": "retrying",
            "slot_id": attempt.slot_id,
            "slot_status": "planned",
            "reason": reason,
            "attempt": attempt.attempt,
            "attempts_remaining": MAX_SLOT_ATTEMPTS - attempt.attempt,
            "next_attempt_at": attempt.next_attempt_at.isoformat(),
            "post_calls": 0,
            "automatic_retry": True,
        }
    return {
        "result": "failed",
        "slot_id": attempt.slot_id,
        "slot_status": "failed",
        "reason": attempt.escalation,
        "last_failure": reason,
        "attempt": attempt.attempt,
        "attempts_remaining": 0,
        "escalated": True,
        "post_calls": 0,
        "automatic_retry": False,
    }


def _repair_legacy_interrupted_failures(
    *,
    root: Path,
    store: AutonomyStateStore,
    plan: DailyPlan,
    instant: datetime,
) -> tuple[str, ...]:
    """Reopen today's failures that the old restart policy misclassified."""

    snapshot = store.snapshot()
    plan_record = snapshot.get("plans", {}).get(plan.local_date.isoformat(), {})
    repaired: list[str] = []
    for slot in plan_record.get("slots", []):
        resolution = slot.get("resolution") or {}
        old_reason = resolution.get("reason")
        claim = slot.get("claim") or {}
        claim_id = claim.get("id")
        if (
            slot.get("status") != "failed"
            or not isinstance(old_reason, str)
            or not old_reason.startswith("uncertain_previous_attempt:")
            or not isinstance(claim_id, str)
            or not claim_id
        ):
            continue
        try:
            journal_attempt = _journal_attempt(root, claim_id)
        except Exception:  # noqa: BLE001 - unreadable journal proves nothing
            continue
        if not _journal_proves_no_remote_call(journal_attempt):
            continue
        reason = (
            "interrupted_before_remote_call: repaired a legacy terminal "
            "failure after the publication journal proved no remote request "
            "began"
        )
        attempt = store.recover_legacy_interrupted_failure(
            claim_id,
            reason,
            at=instant,
        )
        repaired.append(attempt.slot_id)
        log(
            f"recovered legacy interrupted slot {attempt.slot_id}; "
            "no remote publication call was recorded"
        )
    return tuple(repaired)


def _journal_proves_no_remote_call(
    attempt: Mapping[str, Any] | None,
) -> bool:
    """Whether a dead worker's attempt is durably safe to try again.

    No journal entry is proof that the worker stopped before publication: this
    module writes `_journal_begin` before the first Buffer request.  Once an
    entry exists, every configured channel must still be in a state that means
    no request began.  Anything malformed, calling, uncertain, confirmed, or
    posted remains fail-closed because retrying it could duplicate a video.
    """

    if attempt is None:
        return True
    if not isinstance(attempt, Mapping):
        return False
    if attempt.get("continuation_snapshot_version") != _CONTINUATION_SNAPSHOT_VERSION:
        return False
    if attempt.get("status") not in {"in_progress", "failed"}:
        return False
    if attempt.get("publication_id") not in {None, ""}:
        return False
    channels = attempt.get("channels")
    if not isinstance(channels, Mapping) or not channels:
        return False
    for channel in channels.values():
        if not isinstance(channel, Mapping):
            return False
        if channel.get("status") not in {"not_called", "cadence_blocked"}:
            return False
        if channel.get("remote_post_id") not in {None, ""}:
            return False
    return True


def _resolve_interrupted_claim(
    *,
    root: Path,
    store: AutonomyStateStore,
    claim: SlotClaim,
    journal_attempt: Mapping[str, Any] | None,
    instant: datetime,
    private_receipt_error: str | None = None,
) -> dict[str, Any]:
    """Recover a local-only interruption or quarantine remote ambiguity."""

    if _journal_proves_no_remote_call(journal_attempt):
        reason = (
            "interrupted_before_remote_call: the previous worker stopped "
            "before any publication request; retrying automatically"
        )
        if private_receipt_error is not None:
            reason += f"; private_draft={_clean_detail(private_receipt_error)}"
        try:
            _journal_finish(
                root,
                claim.claim_id,
                status="failed",
                instant=instant,
                detail=reason,
            )
        except Exception:  # noqa: BLE001, S110 - no remote call remains proven
            pass
        payload = _fail_slot_attempt(store, claim, reason, instant=instant)
        payload.update(
            {
                "recovered_interrupted_attempt": True,
                "remote_outcome": "not_called",
            }
        )
        return payload

    reason = (
        "uncertain_previous_attempt: the worker restarted after a publication "
        "request may have begun; automatic retry is disabled to prevent a "
        "duplicate"
    )
    if journal_attempt is not None and journal_attempt.get("detail"):
        reason += f"; journal={_clean_detail(journal_attempt['detail'])}"
    if private_receipt_error is not None:
        reason += f"; private_draft={_clean_detail(private_receipt_error)}"
    try:
        _journal_finish(
            root,
            claim.claim_id,
            status="failed",
            instant=instant,
            detail=reason,
        )
    except Exception:  # noqa: BLE001, S110 - state must fail terminally
        pass
    outcome = store.mark_failed(
        claim.claim_id,
        reason,
        at=max(instant, claim.claimed_at),
    )
    return {
        "result": "failed",
        "slot_id": outcome.slot_id,
        "slot_status": "failed",
        "reason": reason,
        "post_calls": 0,
        "automatic_retry": False,
        "remote_outcome": "uncertain",
    }


def _next_planned_slot(plan: DailyPlan):
    return next((slot for slot in plan.slots if slot.status == "planned"), None)



def _slot_topic(plan, slot) -> str:
    """The creator THIS video is about.

    The topic moved from the plan to the slot so a day's three videos are three
    different creators — the owner's "not one creator with three videos of that
    creator per day". `plan.topic` is kept as the fallback so a plan written
    before that change still runs instead of producing an empty topic.
    """
    return getattr(slot, "topic", "") or plan.topic


def _earliest_due_planned_slot(plan: DailyPlan, instant: datetime):
    """The slot this tick may work on, matching `claim_due_slot` exactly.

    The two selectors have to agree. If this one offered a slot whose retry
    backoff has not elapsed, the worker would prepare it, reach the claim, be
    handed a different slot or none, and burn an attempt on a mismatch it
    created itself.
    """
    current = instant.astimezone(timezone.utc)
    due = [
        slot
        for slot in plan.slots
        if slot.status == "planned"
        and slot.scheduled_for.astimezone(timezone.utc) <= current
        and (slot.next_attempt_at is None or slot.next_attempt_at <= current)
    ]
    return min(
        due,
        key=lambda slot: slot.scheduled_for.astimezone(timezone.utc),
        default=None,
    )


def _active_claim(snapshot: Mapping[str, Any]) -> dict[str, Any] | None:
    active = []
    for plan_key, plan in snapshot.get("plans", {}).items():
        for slot in plan.get("slots", []):
            if slot.get("status") != "claimed":
                continue
            claim = slot.get("claim") or {}
            active.append(
                {
                    "slot_id": slot.get("slot_id"),
                    "local_date": date.fromisoformat(plan_key),
                    "topic": slot.get("topic") or plan.get("topic"),
                    "scheduled_for": _parse_aware_datetime(
                        slot.get("scheduled_for"),
                        "scheduled_for",
                    ),
                    "claim_id": claim.get("id"),
                    "claimant": claim.get("claimant"),
                    "claimed_at": _parse_aware_datetime(
                        claim.get("claimed_at"),
                        "claimed_at",
                    ),
                }
            )
    if not active:
        return None
    active.sort(key=lambda value: value["claimed_at"])
    return active[0]


def _slot_claim_from_active(active: Mapping[str, Any]) -> SlotClaim:
    """Rebuild the typed claim already validated by `_active_claim`."""

    return SlotClaim(
        slot_id=str(active["slot_id"]),
        local_date=active["local_date"],
        topic=str(active["topic"]),
        scheduled_for=active["scheduled_for"],
        claim_id=str(active["claim_id"]),
        claimant=str(active["claimant"]),
        claimed_at=active["claimed_at"],
        replayed=True,
    )


def _status_payload(
    *,
    root: Path,
    instant: datetime,
    config: WorkerConfig,
    plan: DailyPlan,
    blockers: Sequence[str],
    prepared: DraftArtifact | None,
    private_drafts: Sequence[PrivateDraftReceipt],
) -> dict[str, Any]:
    payload: dict[str, Any] = {
        "ready": not blockers,
        "enabled": config.enabled,
        "state_dir": str(root),
        "config_path": str(root / _CONFIG_FILENAME),
        "local_date": plan.local_date.isoformat(),
        "timezone": plan.timezone_name,
        # The next creator that will actually go out, not the day's first.
        #
        # `due_slot` does not exist in this scope — a blind line-indexed edit
        # put it here and the whole status call raised NameError, which is what
        # the tests caught the moment they were run again.
        "topic": next(
            (
                slot.topic
                for slot in plan.slots
                if slot.status == "planned" and getattr(slot, "topic", "")
            ),
            plan.topic,
        ),
        "slots": _slot_payloads(plan, instant),
        "buffer_organization_id": config.buffer_organization_id,
        "buffer_channel_ids": list(config.buffer_channel_ids),
        "blockers": list(dict.fromkeys(blockers)),
    }
    if prepared is not None:
        payload["prepared"] = {
            "stage_dir": str(prepared.stage_dir),
            "video_file": str(prepared.video_file),
            "video_sha256": prepared.video_sha256,
            "hosted_media_url": config.hosted_media.get(prepared.video_sha256),
        }
    payload["private_drafts"] = [
        {
            "slot_id": receipt.slot_id,
            "source_mode": "automatic_metadata_gated_private",
            "stage_dir": str(receipt.artifact.stage_dir),
            "video_file": str(receipt.artifact.video_file),
            "video_sha256": receipt.artifact.video_sha256,
            "source_count": receipt.artifact.source_count,
            "rights_blockers": list(receipt.artifact.rights_blockers),
            "reviewed_manifest_blocker": receipt.reviewed_manifest_blocker,
            "outcome_reason": receipt.outcome_reason,
            "created_at": receipt.created_at.isoformat(),
        }
        for receipt in private_drafts
    ]
    # Two different reasons the automatic path cannot carry a due slot, and
    # both must surface the finished render rather than swallow it:
    #
    #   - Buffer is rate-limited (a cooldown is in force), or
    #   - Buffer is DEPRECATED — since 2026-08-11 `buffer_channel_ids` is empty
    #     on purpose. YouTube publishes through the YouTube Data API and TikTok
    #     through its connector, neither of which this worker can drive. Its job
    #     is now to source and stage; publishing belongs to Eevee and the
    #     cadence agent.
    #
    # Without the second clause the list would go quiet the moment the cooldown
    # expired, and every render after that would be invisible to the only
    # command anyone runs — which is exactly how three finished videos went
    # missing this morning, arriving through a different door.
    payload["awaiting_manual_upload"] = _awaiting_manual_upload(
        root,
        plan,
        blocked_now=(
            BufferBudget(root).cooldown_until() is not None
            or not config.buffer_channel_ids
        ),
        now=instant,
    )
    payload["slots_lost_at_day_end"] = _slots_lost_at_day_end(root, plan)
    return payload


def _slots_lost_at_day_end(root: Path, plan: DailyPlan) -> list[dict[str, Any]]:
    """Slots from a previous day that were never claimed, and never can be.

    `claim_due_slot` scopes to today and nothing under `rf/` ever reads an
    earlier date's plan, so a slot still `planned` at midnight becomes
    permanently unreachable — no failure, no escalation, no log line. And
    `autonomy status` only ever showed today, so nobody counted them: eight
    were sitting stranded across 08-03 and 08-05 before an agent went looking.

    His rule is "DON'T SKIP THE FREAKING TIME SLOT TO POST A VIDEO", and losing
    one silently is the worst form of skipping it, because it cannot even be
    noticed.

    They are reported rather than reopened. Marking them failed would mean
    inventing a claim — the state validator requires one on any slot that is
    not `planned` — and a fabricated claim id is exactly the sort of thing that
    later reads as a real attempt. Whether a missed day should be carried
    forward, and become a permanent one-behind treadmill, is his decision and
    not something to infer at midnight.
    """
    try:
        stored = json.loads((root / _STATE_FILENAME).read_text())
    except (OSError, ValueError):
        return []

    today = plan.local_date.isoformat()
    lost: list[dict[str, Any]] = []
    for day in sorted((stored.get("plans") or {})):
        if day >= today:
            continue
        for slot in (stored["plans"][day].get("slots") or []):
            if slot.get("status") != "planned":
                continue
            lost.append({
                "slot_id": str(slot.get("slot_id") or ""),
                "day": day,
                "topic": str(slot.get("topic") or ""),
                "scheduled_for": str(slot.get("scheduled_for") or ""),
            })
    return lost


# Every platform an episode is expected to reach. An episode is NOT done until
# it is on all of them.
PUBLISH_TARGETS: tuple[str, ...] = ("youtube", "tiktok")

# `uploads.log` column four historically held a Buffer channel id. Buffer is
# deprecated, so new lines name the platform directly — both are understood.
_CHANNEL_PLATFORMS = {
    "6a70e3c799afb44349f56e9d": "youtube",
    "6a70e77e99afb44349f5bc0f": "tiktok",
    "youtube": "youtube",
    "tiktok": "tiktok",
}


def _published_platforms(record: Path) -> dict[str, set[str]]:
    """Which platforms each slug has actually reached, per `uploads.log`.

    `deliver.slugs_already_published` answers "has this slug reached ANY
    channel", which was fine when one Buffer post fanned out to every
    destination at once. It stopped being fine on 2026-08-11, when the two
    platforms became independent publishes: Stackswopo went to YouTube, the
    YouTube-only line was written, and the slug then looked completely
    published — so the missing TikTok post was invisible to every check we had.
    The owner found it, which is the part that must not repeat.

    A line with no platform in column four predates the split and is treated as
    having reached everything, which is what it meant at the time.
    """

    published: dict[str, set[str]] = {}
    try:
        raw = record.read_text(errors="ignore")
    except OSError:
        return published
    for line in raw.splitlines():
        parts = line.split("\t")
        if len(parts) < 2 or not parts[1].strip():
            continue
        slug = parts[1].strip()
        named = parts[3].strip().casefold() if len(parts) >= 4 else ""
        reached = published.setdefault(slug, set())
        if not named:
            reached.update(PUBLISH_TARGETS)
            continue
        for token in named.replace(",", " ").split():
            platform = _CHANNEL_PLATFORMS.get(token)
            if platform:
                reached.add(platform)
    return published


def _awaiting_manual_upload(
    root: Path,
    plan: DailyPlan,
    *,
    blocked_now: bool = False,
    now: datetime | None = None,
) -> list[dict[str, Any]]:
    """Slots that failed but whose finished video is sitting on disk.

    Since 2026-08-08 Buffer creates nothing that reaches a platform; the upload
    is the owner's assistant's, by hand, and `goals.md` says plainly that a slot
    stamped `missed_publication_window` is still hers to publish late.

    She cannot act on what she cannot see. `autonomy status` is the one command
    she is required to run before answering any publishing question — rule zero,
    never from memory — and it reported these slots as nothing but `failed`. On
    2026-08-09 that hid **58 finished renders**, twenty of them belonging to
    slots that had failed on delivery alone, while the owner sat in what he
    called low view jail and the machine that made them reported itself healthy.

    Read-only, and deliberately: this lists what is publishable, it does not
    publish. Nothing here changes the spacing rule. Three posts inside seventy
    minutes is what earned the channel a strike, and a backlog is exactly the
    shape that would do it again — these go out at the schedule's cadence.
    """
    outbox = OUTBOX_DIR if isinstance(OUTBOX_DIR, Path) else Path(OUTBOX_DIR)
    if not outbox.is_dir():
        return []

    renders: dict[str, Path] = {}
    try:
        for directory in outbox.iterdir():
            if not directory.is_dir():
                continue
            finished = sorted(
                p for p in directory.glob("*.mp4") if not p.name.endswith("_web.mp4")
            )
            if finished:
                renders[directory.name] = finished[0]
    except OSError:
        return []

    # Never offer a video that already went out.
    #
    # This list is an instruction to a human: "these are finished, nothing
    # automatic can deliver them, upload them by hand." A slug that is already
    # in `uploads.log` has reached a platform — on 2026-08-11 the Sidemen slot
    # was published directly through the YouTube Data API and kept appearing
    # here afterwards, which is a duplicate post waiting for someone helpful.
    # The dedupe guards already read this file; so must anything that ASKS for
    # an upload, not just anything that performs one.
    # Per PLATFORM, not per slug. A video on YouTube but not TikTok is still
    # unfinished work, and saying otherwise is what made the owner the only
    # thing standing between a half-published episode and nobody noticing.
    try:
        published = _published_platforms(_uploads_log_path())
    except Exception:  # noqa: BLE001 - a readable list beats a raised status
        published = {}

    # The reason lives in the state file, not on `ScheduledSlot`, and it is not
    # cosmetic: it decides whether the video may go up at all.
    records = _stored_slots(root)

    instant = now or _aware_now(None)

    waiting: list[dict[str, Any]] = []
    for slot in plan.slots:
        # A slot the rate limiter stopped never becomes `failed`.
        #
        # On 2026-08-11 Buffer handed back an eight-hour `Retry-After`, so the
        # 01:54, 04:54 and 07:54 slots were refused in preflight — before any
        # attempt was recorded. They stayed `planned` with `attempts: 0`, which
        # meant the "failed" test below skipped them, which meant three
        # finished, cleared renders were invisible to the one command she is
        # required to run. That is the silent loss this list exists to prevent,
        # arriving through a door the list did not watch.
        #
        # A due slot with a finished render, during a penalty window, is a
        # missed publication window in every sense that matters: the video is
        # made, it is cleared, and nothing automatic can carry it.
        stalled_by_rate_limit = (
            blocked_now
            and slot.status == "planned"
            and slot.scheduled_for.astimezone(timezone.utc)
            <= instant.astimezone(timezone.utc)
        )
        # A slot that reached ONE platform is still unfinished work.
        #
        # On 2026-08-12 the CoryxKenshin slot was published straight to the
        # YouTube Data API — the only route that still works — and the slot went
        # `posted`. `posted` was not on this list, so the owed TikTok half was
        # invisible to the one command the publisher runs, and the channels would
        # have drifted apart another video with nothing reporting a problem.
        # The `missing` test below is what decides; a fully delivered slot still
        # falls out there, so admitting `posted` here costs nothing and closes
        # the door that let Stackswopo sit half-published.
        half_delivered = slot.status == "posted"
        if (
            slot.status != "failed"
            and not stalled_by_rate_limit
            and not half_delivered
        ):
            continue
        record = records.get(slot.slot_id, {})
        reason = str((record.get("resolution") or {}).get("reason") or "")
        # An escalation says why the retries stopped, not what went wrong. The
        # gate below is about whether a finished, cleared video exists, and only
        # the last real attempt can answer that — so judge on that, and keep
        # reporting the escalation, which is the sentence she needs to see.
        judged = reason
        if reason.startswith(ESCALATION_PREFIXES):
            attempts = record.get("attempts") or ()
            if attempts:
                judged = str(attempts[-1].get("reason") or "")
        # ONLY delivery failures. `missed_publication_window` and an uncertain
        # Buffer result mean the video was made, cleared, and never reached a
        # platform — those are exactly what she is meant to publish late.
        #
        # `automatic_private_draft_failed` is the opposite: the draft never got
        # through sourcing or rights review. Listing it here as ready to upload
        # would walk her straight past the rights gate with a file that looks
        # finished because it is rendered. Rendered is not cleared.
        if (
            not stalled_by_rate_limit
            and not half_delivered
            and not judged.startswith(
                ("missed_publication_window", "partial_or_uncertain_buffer_result")
            )
        ):
            continue
        if half_delivered:
            # Nothing failed here, so there is no failure reason to inherit and
            # an empty one would read as "no idea". Say what is actually owed.
            reason = (
                "half_delivered: this slot reached one platform and the other "
                "is still owed"
            )
        if stalled_by_rate_limit:
            # No resolution was ever written, because nothing was ever
            # attempted. Say what actually happened rather than inheriting an
            # empty reason that reads like the video is fine.
            reason = (
                "buffer_cooling_down: rate limit refused this slot before any "
                "attempt; the render is finished and needs a manual upload"
            )
        topic = getattr(slot, "topic", "") or ""
        slug = re.sub(r"[^a-z0-9]+", "-", topic.lower()).strip("-")
        if not slug:
            continue
        # Newest render for the topic. A slot may have been re-planned across
        # days and the freshest cut is the one worth putting up.
        #
        # By mtime, NOT by name. Directory names carry two shapes — the worker's
        # `<slug>-auto-<stamp>-<n>` and the CLI's `<slug>-<stamp>` — and a
        # reverse name sort puts every `-auto-` render above every plain one
        # regardless of date, because "a" outranks a digit. On 2026-08-12 that
        # would have offered the 08-10 CoryxKenshin cut, already published, as
        # the thing to upload for a render made minutes earlier: a duplicate
        # post dressed up as finishing the sync.
        def _render_mtime(name: str) -> float:
            try:
                return renders[name].stat().st_mtime
            except OSError:
                return 0.0

        matches = sorted(
            (name for name in renders if name.startswith(slug)),
            key=_render_mtime,
            reverse=True,
        )
        if not matches:
            continue
        reached = published.get(matches[0], set())
        missing = [
            platform for platform in PUBLISH_TARGETS if platform not in reached
        ]
        if not missing:
            continue
        # A `posted` slot the ledger has never heard of is taken at its word.
        #
        # "Half delivered" is only meaningful when something proves one platform
        # was reached, and `uploads.log` is that proof. With no line at all the
        # honest reading is that the slot posted and the write went somewhere
        # else — offering it here would put a published video up a second time,
        # which is the whole reason this list refuses posted slots by default.
        # A genuinely half-published slot always leaves the successful half's
        # line behind, so this costs nothing real.
        if half_delivered and not reached:
            continue
        video = renders[matches[0]]
        waiting.append({
            # Name the platforms still owed, so nobody has to diff two logs to
            # work out what is left. This is the field that would have said
            # "tiktok" while Stackswopo sat half-published.
            "missing_platforms": missing,
            "slot_id": slot.slot_id,
            "topic": topic,
            "scheduled_for": slot.scheduled_for.isoformat(),
            "failed_because": reason[:160],
            "video_file": str(video),
            "stage_dir": str(video.parent),
        })
    return waiting


def _stored_slots(root: Path) -> dict[str, Mapping[str, Any]]:
    """Every persisted slot record by id, or nothing if state is unreadable.

    `DailyPlan` carries the decisions; the raw record carries the evidence —
    resolution reasons and the attempt history. Read-only and failure-tolerant
    on purpose: a status call must never be the thing that raises on state.
    """
    try:
        stored = json.loads((root / _STATE_FILENAME).read_text())
    except (OSError, ValueError):
        return {}
    records: dict[str, Mapping[str, Any]] = {}
    for day in (stored.get("plans") or {}).values():
        for raw in (day or {}).get("slots") or []:
            if isinstance(raw, dict) and raw.get("slot_id"):
                records[str(raw["slot_id"])] = raw
    return records


def _escalated_blockers(root: Path, plan: DailyPlan) -> list[str]:
    """One loud line per slot that gave up, for today's plan."""
    records = _stored_slots(root)
    loud: list[str] = []
    for slot in plan.slots:
        if slot.status != "failed":
            continue
        reason = str(
            (records.get(slot.slot_id, {}).get("resolution") or {}).get("reason") or ""
        )
        if reason.startswith(ESCALATION_PREFIXES):
            loud.append(_blocker("slot_needs_a_human", reason))
    return loud


def _slot_payloads(
    plan: DailyPlan,
    instant: datetime,
) -> list[dict[str, Any]]:
    current = instant.astimezone(timezone.utc)
    return [
        {
            "slot_id": slot.slot_id,
            "scheduled_for": slot.scheduled_for.isoformat(),
            "status": slot.status,
            "due": slot.scheduled_for.astimezone(timezone.utc) <= current,
            # A planned slot with attempts behind it is a retry in flight, not a
            # slot nobody has touched. Reporting them the same way is how a
            # stalled channel reads as a healthy one.
            "attempts": slot.attempts,
            "next_attempt_at": (
                slot.next_attempt_at.isoformat() if slot.next_attempt_at else None
            ),
        }
        for slot in plan.slots
    ]


def _status_error(
    root: Path,
    instant: datetime,
    code: str,
    detail: str,
) -> dict[str, Any]:
    return {
        "ready": False,
        "enabled": None,
        "state_dir": str(root),
        "config_path": str(root / _CONFIG_FILENAME),
        "local_date": None,
        "timezone": None,
        "topic": None,
        "slots": [],
        "blockers": [_blocker(code, detail)],
        "checked_at": instant.astimezone(timezone.utc).isoformat(),
    }


def _planned_blocked(
    slot_id: str | None,
    code: str,
    detail: str,
) -> dict[str, Any]:
    return {
        "result": "blocked",
        "slot_id": slot_id,
        "slot_status": "planned" if slot_id else None,
        "blockers": [_blocker(code, detail)],
        "post_calls": 0,
    }


def _blocker(code: str, detail: str) -> str:
    return f"{_clean_code(code)}: {_clean_detail(detail)}"


def _clean_code(value: object) -> str:
    clean = re.sub(r"[^a-z0-9_]+", "_", str(value).strip().casefold())
    return clean[:80].strip("_") or "worker_error"


def _clean_detail(value: object) -> str:
    clean = "".join(
        character if character.isprintable() else " " for character in str(value)
    ).strip()
    clean = " ".join(clean.split())
    return clean[:1_500] or "no detail"


def _safe_error(error: BaseException) -> str:
    return _clean_detail(str(error) or error.__class__.__name__)


def _canonical_topic(value: object) -> str:
    return " ".join(str(value or "").split()).casefold()


def _parse_aware_datetime(value: object, field: str) -> datetime:
    if not isinstance(value, str) or not value.strip():
        raise WorkerPreflightError(
            "invalid_datetime",
            f"{field} must be a timezone-aware ISO datetime",
        )
    candidate = value[:-1] + "+00:00" if value.endswith("Z") else value
    try:
        parsed = datetime.fromisoformat(candidate)
    except ValueError as error:
        raise WorkerPreflightError(
            "invalid_datetime",
            f"{field} is not a valid ISO datetime",
        ) from error
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise WorkerPreflightError(
            "invalid_datetime",
            f"{field} must include a UTC offset",
        )
    return parsed.astimezone(timezone.utc)


def _aware_now(value: datetime | None) -> datetime:
    instant = value or datetime.now(timezone.utc)
    if instant.tzinfo is None or instant.utcoffset() is None:
        raise ValueError("now must be timezone-aware")
    return instant


def _constant_time_equal(left: str, right: str) -> bool:
    import hmac

    return hmac.compare_digest(left, right)


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _reject_duplicate_keys(
    pairs: list[tuple[str, object]],
) -> dict[str, object]:
    result: dict[str, object] = {}
    for key, value in pairs:
        if key in result:
            raise WorkerConfigurationError(f"JSON contains duplicate key: {key}")
        result[key] = value
    return result


def _read_json(path: Path, *, purpose: str) -> Any:
    if path.is_symlink() or not path.is_file():
        raise WorkerConfigurationError(f"{purpose} is missing or unsafe: {path}")
    try:
        if path.stat().st_size > _MAX_JSON_BYTES:
            raise WorkerConfigurationError(f"{purpose} exceeds {_MAX_JSON_BYTES} bytes")
        return json.loads(
            path.read_text(encoding="utf-8"),
            object_pairs_hook=_reject_duplicate_keys,
        )
    except WorkerConfigurationError:
        raise
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise WorkerConfigurationError(
            f"{purpose} is not valid JSON: {error}"
        ) from error


def _atomic_write_json(path: Path, payload: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.is_symlink():
        raise WorkerConfigurationError(f"refusing to replace symlink: {path}")
    temporary: Path | None = None
    try:
        descriptor, name = tempfile.mkstemp(
            prefix=f".{path.name}.",
            suffix=".tmp",
            dir=path.parent,
        )
        temporary = Path(name)
        os.chmod(temporary, 0o600)
        with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
            json.dump(payload, handle, indent=2, sort_keys=True)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
        temporary = None
        os.chmod(path, 0o600)
        directory = os.open(path.parent, os.O_RDONLY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    except OSError as error:
        raise WorkerConfigurationError(
            f"could not atomically write {path.name}: {error}"
        ) from error
    finally:
        if temporary is not None:
            try:
                temporary.unlink()
            except FileNotFoundError:
                pass


@contextmanager
def _worker_lock(root: Path) -> Iterator[bool]:
    path = root / _WORKER_LOCK_FILENAME
    descriptor = os.open(path, os.O_CREAT | os.O_RDWR, 0o600)
    try:
        with os.fdopen(descriptor, "a+") as handle:
            try:
                fcntl.flock(
                    handle.fileno(),
                    fcntl.LOCK_EX | fcntl.LOCK_NB,
                )
            except BlockingIOError:
                yield False
                return
            yield True
    except OSError as error:
        raise AutonomyWorkerError(f"could not lock autonomy worker: {error}") from error


__all__ = [
    "CONFIG_SCHEMA_VERSION",
    "DEFAULT_AUTOMATIC_CLIP_COUNT",
    "DEFAULT_BUFFER_ORGANIZATION_ID",
    "DEFAULT_PREPARE_LEAD_MINUTES",
    "DEFAULT_PREPARE_WINDOW_MINUTES",
    "DEFAULT_REVIEWED_MANIFEST_DIR",
    "DEFAULT_TIMEZONE",
    "DEFAULT_TOPICS",
    "AutonomyWorkerError",
    "DraftArtifact",
    "DraftProducer",
    "PrivateDraftArtifact",
    "PrivateDraftProducer",
    "PrivateDraftReceipt",
    "Publisher",
    "PublisherFactory",
    "RankForgeDraftProducer",
    "ReviewedManifest",
    "WorkerConfig",
    "WorkerConfigurationError",
    "WorkerExecutionError",
    "WorkerPreflightError",
    "default_config",
    "load_config",
    "prepare_upcoming",
    "reconcile_deliveries",
    "run_due",
    "save_config",
    "status",
]
