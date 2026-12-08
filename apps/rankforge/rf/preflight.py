"""The T-60 preflight: ask the questions an hour early, not at publish time.

# Why this exists

Everything that has ever stopped a slot has been knowable an hour before it
fired, and nothing looked. The 15-minute tick calls `autonomy status`, which
answers "is anything due" — and that is a different question from "will the
thing that is due survive". Three separate outages make the case:

* **Metadata.** Every automatic slot on 2026-08-05 died at Buffer with
  "YouTube posts require a title., YouTube posts require a category." The
  request carried neither, and the first anyone knew was the HTTP 400 that ate
  the slot.
* **Auth.** `status` only reaches Buffer when a reviewed manifest matched
  (`autonomy_worker.py:662`). On the owner-assumed-risk lane — which is the
  lane every episode actually takes — the connection is never opened until the
  slot is being published, so a dead credential or a de-authorized channel is
  discovered by spending the slot on it.
* **Rights manifest.** A manifest that is missing, unreadable, ambiguous, or
  aged out changes which lane the slot takes, and that is worth knowing while
  there is still an hour to put a manifest in place.

So this runs read-only, roughly sixty minutes ahead, and says the answer out
loud in the daily log where the next person to look will find it. It claims
nothing, writes no state, publishes nothing, and never reads a secret: the
Buffer check is the same `connect()` handshake `status` already performs, which
returns an account id and a channel list and no credential material.

It is deliberately not a gate. A preflight that can stop a publish is a second
mechanism deciding what goes out, and this pipeline has already been bitten
once by two mechanisms owning one decision (see the header of `daily.sh`). The
schedule decides; this only reports truthfully whether the due worker's own
guards will allow that decision to publish.
"""

from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

from zoneinfo import ZoneInfo

from .autonomy import AutonomyStateStore, _record_to_plan, schedule_for_date

# The lead time in the owner's request: "a check ~60 min before each slot".
DEFAULT_LEAD_MINUTES = 60
# Half the tick period, so the band [lead-15, lead+15] is 30 minutes wide and a
# 15-minute launchd timer lands inside it at least once no matter the phase.
DEFAULT_WINDOW_MINUTES = 15

OK = "ok"
WARN = "warn"
FAIL = "fail"


@dataclass(frozen=True)
class Check:
    name: str
    status: str
    detail: str

    def to_payload(self) -> dict[str, str]:
        return {"name": self.name, "status": self.status, "detail": self.detail}


def preflight(
    state_dir: Path | str,
    *,
    now: datetime | None = None,
    lead_minutes: int = DEFAULT_LEAD_MINUTES,
    window_minutes: int = DEFAULT_WINDOW_MINUTES,
    publisher_factory: Any | None = None,
    check_buffer: bool = True,
) -> dict[str, Any]:
    """Check the slot due in about ``lead_minutes``, without touching it."""

    # Imported here for the same reason every other cross-import in this
    # package is: `autonomy_worker` and `publish` import each other.
    from .autonomy_worker import (
        AutonomyWorkerError,
        WorkerPreflightError,
        _active_claim,
        _aware_now,
        _channel_delivery_queues,
        _find_reviewed_manifest,
        _journal_attempt,
        _journal_proves_no_remote_call,
        _make_publisher,
        _remote_channel_spacing_blockers,
        _remote_schedule_time,
        _safe_error,
        _slot_topic,
        _state_root,
        _STATE_FILENAME,
        _verify_buffer_readiness,
        load_config,
    )
    from .buffer_mcp import _YOUTUBE_COMEDY_CATEGORY_ID
    from .publish import owner_assumed_risk

    instant = _aware_now(now)
    checks: list[Check] = []

    try:
        root = _state_root(state_dir)
    except AutonomyWorkerError as error:
        return _payload(instant, None, [Check("config", FAIL, _safe_error(error))])

    try:
        config = load_config(root)
    except AutonomyWorkerError as error:
        # Nothing downstream is meaningful without a config, and this is the
        # failure that empties a whole day: `daily.sh` refuses to tick at all.
        return _payload(instant, None, [Check("config", FAIL, _safe_error(error))])

    target = _slot_in_window(
        root,
        config,
        instant=instant,
        lead=timedelta(minutes=lead_minutes),
        window=timedelta(minutes=window_minutes),
        store_factory=lambda: AutonomyStateStore(
            root / _STATE_FILENAME, policy=config.policy
        ),
        slot_topic=_slot_topic,
    )
    if target is None:
        return _payload(instant, None, [])

    # The Buffer `dueAt` this slot will actually ask for. Every spacing question
    # below is asked here rather than at `target.scheduled_for`, because that is
    # the instant the publish path measures against.
    target_remote_schedule = _remote_schedule_time(target.scheduled_for)

    checks.append(
        Check(
            "config",
            OK if config.enabled else FAIL,
            "config.json loads and autonomy is enabled"
            if config.enabled
            else "config.enabled is false; this slot will not run",
        )
    )

    # An unresolved claim from an earlier slot must be reconciled before the
    # next one can proceed.  The publication journal now decides how: a worker
    # that stopped before any remote call is retried, while an attempt whose
    # remote outcome is ambiguous is quarantined to prevent a duplicate.
    #
    # Judged by age, not by the worker lock. A slot being worked right now has
    # an unresolved claim by definition — sourcing and rendering take minutes —
    # so a bare "claim exists" reads FAIL on every healthy publish. And probing
    # the lock is not free: `_worker_lock` is `LOCK_EX|LOCK_NB`, so a preflight
    # that grabbed it for even an instant could hand a real `run-due` starting
    # in that instant a `worker_busy` and cost the tick. Age is a pure read.
    try:
        active = _active_claim(
            AutonomyStateStore(root / _STATE_FILENAME, policy=config.policy).snapshot()
        )
    except Exception as error:  # noqa: BLE001 - a corrupt state file, reported
        checks.append(Check("prior_claim", FAIL, _safe_error(error)))
    else:
        if active is None:
            checks.append(
                Check("prior_claim", OK, "no unresolved claim from an earlier slot")
            )
        else:
            age = instant - active["claimed_at"]
            stale_after = timedelta(minutes=lead_minutes)
            minutes = round(age.total_seconds() / 60)
            if age >= stale_after:
                try:
                    journal_attempt = _journal_attempt(root, active["claim_id"])
                except Exception:  # noqa: BLE001 - unreadable is not proof
                    safe_to_retry = False
                else:
                    safe_to_retry = _journal_proves_no_remote_call(journal_attempt)
                checks.append(
                    Check(
                        "prior_claim",
                        FAIL,
                        f"{active['slot_id']} has held claim "
                        f"{active['claim_id']} unresolved for {minutes}m; a "
                        "worker died holding it and the next run will "
                        + (
                            "reopen it as an automatic retry because no remote "
                            "publication call began"
                            if safe_to_retry
                            else "quarantine it because a remote publication "
                            "call may have begun"
                        ),
                    )
                )
            else:
                checks.append(
                    Check(
                        "prior_claim",
                        WARN,
                        f"{active['slot_id']} is claimed and still running "
                        f"({minutes}m); if it stops, its publication journal "
                        "will decide whether it retries or is quarantined",
                    )
                )

    # --- rights manifest -------------------------------------------------
    if not target.topic:
        checks.append(
            Check("rights_manifest", WARN, "slot has no topic yet; nothing to match")
        )
    else:
        try:
            reviewed = _find_reviewed_manifest(
                config.reviewed_manifest_dir,
                target.topic,
                now=instant,
            )
        except WorkerPreflightError as error:
            code = _error_code(error)
            if code in {"reviewed_manifest_dir_missing", "reviewed_manifest_dir_unsafe"}:
                # Not a missing review — a broken configuration. This one is a
                # failure on either lane.
                checks.append(Check("rights_manifest", FAIL, str(error)))
            elif code == "reviewed_manifest_missing":
                checks.append(
                    Check(
                        "rights_manifest",
                        WARN if owner_assumed_risk() else FAIL,
                        f"{error}; "
                        + (
                            "owner-assumed-risk lane will publish without one"
                            if owner_assumed_risk()
                            else "this slot cannot publish"
                        ),
                    )
                )
            else:
                # Ambiguous, unreadable, expired, or failing validation: the
                # manifest lane is armed and broken, which is worse than absent
                # because its mere presence overrides the other lane.
                checks.append(Check("rights_manifest", FAIL, str(error)))
        else:
            checks.append(
                Check(
                    "rights_manifest",
                    OK,
                    f"{reviewed.path.name} matches {target.topic!r} "
                    f"(sha256 {reviewed.sha256[:12]})",
                )
            )

    # --- metadata --------------------------------------------------------
    #
    # This is the exact pair Buffer rejected every automatic slot for. The
    # title the post will carry is the slot topic (`autonomy_worker.py:1233`),
    # and the category is a module constant, so both are answerable now.
    title = target.topic.strip()
    if not title:
        checks.append(
            Check(
                "metadata",
                FAIL,
                "no episode title: the slot carries no topic, and YouTube "
                "refuses a post without a title",
            )
        )
    elif not _YOUTUBE_COMEDY_CATEGORY_ID.strip():
        checks.append(
            Check("metadata", FAIL, "no YouTube category id; Buffer will reject")
        )
    else:
        checks.append(
            Check(
                "metadata",
                OK,
                f"title {title[:100]!r}, YouTube categoryId "
                f"{_YOUTUBE_COMEDY_CATEGORY_ID}",
            )
        )

    # --- auth ------------------------------------------------------------
    remote_posts = None
    remote_spacing_error = None
    if not config.buffer_channel_ids:
        checks.append(
            Check("buffer_auth", FAIL, "buffer_channel_ids is an empty allow-list")
        )
    elif not check_buffer:
        checks.append(Check("buffer_auth", WARN, "skipped by request"))
    else:
        try:
            publisher = _make_publisher(config, publisher_factory, root)
            _verify_buffer_readiness(publisher.connect(), config)
            minimum = timedelta(minutes=config.policy.minimum_spacing_minutes)
            remote_posts = publisher.scheduled_posts(
                channel_ids=config.buffer_channel_ids,
                due_at_start=target_remote_schedule - minimum,
                due_at_end=target_remote_schedule + minimum,
            )
        except Exception as error:  # noqa: BLE001 - provider/network/auth
            remote_spacing_error = _safe_error(error)
            checks.append(Check("buffer_auth", FAIL, remote_spacing_error))
        else:
            checks.append(
                Check(
                    "buffer_auth",
                    OK,
                    "Buffer authenticated "
                    f"{config.buffer_organization_id} with "
                    f"{len(config.buffer_channel_ids)} connected channel(s)",
                )
            )

    # --- spacing ---------------------------------------------------------
    #
    # Asked at the instant the guard will actually be asked, which is NOT the
    # slot's own time: the publish path measures spacing at
    # `_remote_schedule_time(slot)` — the Buffer `dueAt`, a fixed
    # `_REMOTE_SCHEDULE_LEAD` (30m) after the slot — and this report has to ask
    # the identical question or it is not a preflight, it is a rumour.
    #
    # Asking 30 minutes early is not a harmless conservatism. The grid is 180
    # minutes and the minimum gap is 180 minutes, so understating the gap by 30
    # guarantees a FAIL on every slot whose predecessor published on time. On
    # 2026-08-09 slots #7 and #8 were both reported "T-60 PREFLIGHT BLOCKED:
    # spacing" at 150/180 minutes and both published normally at 180 exactly.
    # A gate that cries wolf on every single slot cannot be used to spot the
    # one slot where the wolf is real, which is the entire point of a preflight.
    #
    # The slot stays planned by design, but an immutable spacing conflict means
    # the due worker cannot publish it. That is a hard readiness failure even
    # though this read-only report remains a non-gate.
    try:
        spacing = None
        partial_spacing: str | None = None
        continuation_check: Check | None = None
        if spacing is None:
            if remote_posts is not None:
                blocked_channels = _remote_channel_spacing_blockers(
                    remote_posts,
                    channel_ids=config.buffer_channel_ids,
                    policy=config.policy,
                    instant=target_remote_schedule,
                )
                eligible_channels = tuple(
                    channel_id
                    for channel_id in config.buffer_channel_ids
                    if channel_id not in blocked_channels
                )
                blocked_detail = "; ".join(
                    f"{channel_id}: {blocked_channels[channel_id]}"
                    for channel_id in config.buffer_channel_ids
                    if channel_id in blocked_channels
                )
                if not eligible_channels:
                    spacing = ("publish_spacing_not_met", blocked_detail)
                elif blocked_channels:
                    partial_spacing = (
                        "eligible channels: "
                        + ", ".join(eligible_channels)
                        + "; cadence-blocked channels: "
                        + blocked_detail
                    )
                queues = _channel_delivery_queues(
                    root,
                    config.buffer_channel_ids,
                )
                pending_channels = {
                    channel_id: queues[channel_id].pending
                    for channel_id in eligible_channels
                    if queues[channel_id].pending is not None
                }
                held_channels = {
                    channel_id: queues[channel_id].hold
                    for channel_id in eligible_channels
                    if queues[channel_id].hold is not None
                }
                if pending_channels or held_channels:
                    details: list[str] = []
                    if pending_channels:
                        details.append(
                            "FIFO continuation: "
                            + ", ".join(
                                f"{channel_id} resumes "
                                f"{pending.slot_id if pending is not None else '?'}; "
                                f"{target.slot_id} queues"
                                for channel_id, pending in pending_channels.items()
                            )
                        )
                    if held_channels:
                        details.append(
                            "hard-held channels: "
                            + "; ".join(
                                f"{channel_id}: {detail}"
                                for channel_id, detail in held_channels.items()
                            )
                        )
                    actionable = tuple(
                        channel_id
                        for channel_id in eligible_channels
                        if channel_id not in held_channels
                    )
                    continuation_check = Check(
                        "continuation",
                        WARN if actionable else FAIL,
                        "; ".join(details),
                    )
            elif remote_spacing_error is not None:
                spacing = (
                    "buffer_schedule_unavailable",
                    "remote spacing could not be proven: "
                    f"{remote_spacing_error}",
                )
    except Exception as error:  # noqa: BLE001 - fail closed on an unknown gap
        checks.append(Check("spacing", FAIL, _safe_error(error)))
    else:
        if spacing is not None:
            checks.append(Check("spacing", FAIL, f"{spacing[0]}: {spacing[1]}"))
        elif partial_spacing is not None:
            checks.append(Check("spacing", WARN, partial_spacing))
        else:
            checks.append(
                Check("spacing", OK, "three-hour gap is honest at this slot's time")
            )
        if continuation_check is not None:
            checks.append(continuation_check)

    return _payload(instant, target, checks)


@dataclass(frozen=True)
class _Target:
    slot_id: str
    scheduled_for: datetime
    topic: str


def _slot_in_window(
    root: Path,
    config: Any,
    *,
    instant: datetime,
    lead: timedelta,
    window: timedelta,
    store_factory: Any,
    slot_topic: Any,
) -> _Target | None:
    """The planned slot roughly ``lead`` ahead, or None if none is that close.

    Plans are READ, never built. `status` and `run_due` both call
    `ensure_daily_plan`, which writes a day's plan — with its topics chosen —
    the first time anything asks for that day. Calling it here would mean the
    preflight is what picks a day's creators, at whatever minute the band first
    reaches into that day, from a state file it has no business writing. It
    would also make "this claims nothing and writes nothing" untrue, which is
    the whole reason it is safe to run on every tick.

    So a day whose plan does not exist yet is answered from `schedule_for_date`
    instead: the same deterministic generator `ensure_daily_plan` would use, so
    the times are right, with an empty topic because the topic genuinely has
    not been chosen. That is also what makes the first slot of a day checkable
    at all — 22:51 and 00:45 are 114 minutes apart, so its T-60 falls on the
    previous evening, hours before any plan for it exists.
    """

    earliest = instant + lead - window
    latest = instant + lead + window
    zone = ZoneInfo(config.policy.timezone_name)

    try:
        plans = store_factory().snapshot()["plans"]
    except Exception:  # noqa: BLE001 - a corrupt state file is status's news
        plans = {}

    # The band can reach into the next local day, so check both.
    today = instant.astimezone(zone).date()
    for local_date in (today, today + timedelta(days=1)):
        record = plans.get(local_date.isoformat())
        if record is not None:
            plan = _record_to_plan(record)
            for slot in plan.slots:
                if slot.status != "planned":
                    continue
                when = slot.scheduled_for.astimezone(timezone.utc)
                if earliest <= when <= latest:
                    return _Target(
                        slot.slot_id, slot.scheduled_for, slot_topic(plan, slot)
                    )
            continue
        try:
            upcoming = schedule_for_date(local_date, config.policy)
        except Exception:  # noqa: BLE001 - an unbuildable schedule is status's
            continue
        for index, when_local in enumerate(upcoming, start=1):
            when = when_local.astimezone(timezone.utc)
            if earliest <= when <= latest:
                return _Target(f"{local_date.isoformat()}#{index}", when_local, "")
    return None


def _payload(
    instant: datetime,
    target: _Target | None,
    checks: list[Check],
) -> dict[str, Any]:
    failures = [check for check in checks if check.status == FAIL]
    warnings = [check for check in checks if check.status == WARN]
    if target is None and not checks:
        result = "no_slot_in_window"
    elif failures:
        result = "blocked"
    else:
        result = "ready"
    payload: dict[str, Any] = {
        "result": result,
        "checked_at": instant.astimezone(timezone.utc).isoformat(),
        "checks": [check.to_payload() for check in checks],
        "failures": [check.name for check in failures],
        "warnings": [check.name for check in warnings],
    }
    if target is not None:
        payload["slot_id"] = target.slot_id
        payload["scheduled_for"] = target.scheduled_for.isoformat()
        payload["topic"] = target.topic
        payload["minutes_until"] = round(
            (target.scheduled_for.astimezone(timezone.utc) - instant).total_seconds()
            / 60
        )
    return payload


def _error_code(error: Exception) -> str:
    """The machine code a WorkerPreflightError carries, if it carries one.

    Read from `.code`, not from `args[0]`: the constructor collapses code and
    detail into a single formatted message before calling `super().__init__`,
    so `args` holds one string and matching on it would match nothing.
    """

    return getattr(error, "code", "") or ""


def format_report(payload: dict[str, Any]) -> str:
    """One compact block for the daily log; failures impossible to skim past."""

    if payload["result"] == "no_slot_in_window":
        return "T-60 PREFLIGHT: no slot inside the preflight window"
    verdict = "NOT READY" if payload["result"] == "blocked" else "READY"
    head = (
        f"T-60 PREFLIGHT {payload['slot_id']} "
        f"({payload.get('topic') or 'topic not yet chosen'}) "
        f"due {payload['scheduled_for']} in {payload['minutes_until']}m: "
        f"{verdict}"
    )
    lines = [head]
    for check in payload["checks"]:
        marker = {OK: "  ok  ", WARN: " WARN ", FAIL: " FAIL "}[check["status"]]
        lines.append(f"  [{marker}] {check['name']}: {check['detail']}")
    if payload["failures"]:
        lines.append(
            "T-60 PREFLIGHT BLOCKED: "
            + ", ".join(payload["failures"])
            + " — this slot will not publish unless these are fixed before "
            + payload["scheduled_for"]
        )
    return "\n".join(lines)


__all__ = [
    "DEFAULT_LEAD_MINUTES",
    "DEFAULT_WINDOW_MINUTES",
    "Check",
    "format_report",
    "preflight",
]
