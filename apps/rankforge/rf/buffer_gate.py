"""One Buffer budget, shared by every process that talks to Buffer.

# Why this module exists

Buffer's API is a rate-limited shared resource and, until 2026-08-11, nothing
in this pipeline treated it as one.

`daily.sh` runs every 900 seconds. Each tick calls up to six rankforge
subcommands, and four of them independently build a publisher and call
`connect()` — which is four Buffer requests on its own (`initialize`,
`tools/list`, the account lookup, the channel lookup). `scheduled_posts` and
`schedule_video` re-`connect()` internally whenever their tool handles are
unset, and the post lookup paginates on top of that. Nothing was cached, and no
caller anywhere honoured a `Retry-After`.

That is roughly 1,500-2,400 Buffer requests a day to publish eight videos.
Buffer answered the only way it could:

    429 Too many requests from this client ... (Retry-After: 30514)

An eight-hour lockout. For those eight hours every publish failed preflight
with `buffer_not_ready`, so due slots passed unpublished — while the 15-minute
poll kept calling straight through the penalty, spending a budget it could not
use, on a question whose answer had not changed in a week.

# The shape of the bug the owner kept reporting

"You make a fix, say it's working, it works for like 2 videos, then stops."

That is this, exactly, and it is arithmetic rather than bad luck. A fix lands
while the quota happens to be fresh; the next two slots publish over the
following six hours; the poll burns the budget back down; Buffer locks the
account for eight hours; the channel goes dark until someone looks. Every
previous fix was real, and none of them touched the thing doing the spending.

# The two rules

Both live here, at the transport, so that no caller can forget one:

1. **A 429 is remembered on disk.** `Retry-After` becomes an absolute instant
   in `buffer-cooldown.json`, and every Buffer request short-circuits until it
   passes, making zero network calls. Per-process backoff is not enough when
   six subcommands each back off independently and still call.

2. **Verification is cached, not repeated.** The organization and channel
   binding is stable, and the account lookup is the exact call Buffer
   rate-limited. Re-proving it every fifteen minutes is what spent the budget.

A cooldown is deliberately *not* a silent failure. `run_due` routes a slot it
cannot publish into the manual-upload queue so the video still goes out, by
hand, instead of the slot dying quietly. Slots dying quietly is what kept this
invisible for a week.
"""

from __future__ import annotations

import json
import os
import re
from collections.abc import Callable, Mapping, Sequence
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

COOLDOWN_FILENAME = "buffer-cooldown.json"
VERIFICATION_FILENAME = "buffer-verification.json"

SCHEMA_VERSION = 1

# How long a proven organization/channel binding stays good without being
# re-proven. Long enough that the eight publishing slots in a day cost at most
# one verification, short enough that a channel the owner disconnects is
# noticed the same day.
VERIFICATION_TTL = timedelta(hours=12)

# A `Retry-After` is trusted, but not unboundedly: a malformed or hostile value
# must not be able to brick publishing for a week. Buffer's real penalty has
# been ~8.5h, so this leaves headroom without becoming a denial of service.
MAX_COOLDOWN = timedelta(hours=12)

# When Buffer says "too many requests" without saying for how long, assume the
# smallest penalty that actually protects the budget. One slot, not one day.
DEFAULT_COOLDOWN = timedelta(minutes=30)

_RETRY_AFTER_RE = re.compile(r"retry-?after[\"']?\s*[:=]\s*[\"']?(\d+)", re.I)
_RATE_LIMIT_MARKERS = (
    "429",
    "too many requests",
    "rate limit",
    "ratelimit",
)


def _utcnow() -> datetime:
    return datetime.now(timezone.utc)


class BufferCoolingDown(RuntimeError):
    """Buffer told us to stop, and we are still inside the window it named.

    Raised *without* making a network call. That is the entire point: the
    previous behaviour hammered a rate-limited endpoint every fifteen minutes,
    which spends budget that could otherwise have gone to the one call that
    matters — the publish itself.
    """

    def __init__(self, until: datetime, *, reason: str = "") -> None:
        self.until = until
        self.reason = reason
        remaining = max(0, int((until - _utcnow()).total_seconds()))
        self.seconds_remaining = remaining
        # Deliberately does NOT echo the original 429 payload.
        #
        # It did at first, and the result was that every blocker line in
        # `rankforge-daily.log` reprinted the raw `429 Too many requests` JSON
        # — four to eight times a tick, on ticks that made no network call at
        # all. A log that keeps showing a rate-limit error reads as "still
        # failing" rather than "waiting on purpose", which is precisely the
        # kind of misleading signal that made the owner stop believing a fix
        # had landed. The full payload is kept in `buffer-cooldown.json` for
        # forensics; what belongs in a blocker is when it clears.
        super().__init__(
            f"Buffer rate limit in effect for another {remaining // 60}m "
            f"(until {until.astimezone().strftime('%Y-%m-%d %H:%M %Z')}); "
            "no Buffer calls are being made until then — see "
            "buffer-cooldown.json for the original error"
        )


def retry_after_seconds(text: str) -> int | None:
    """Pull a `Retry-After` out of Buffer's error text, if it named one.

    Buffer does not return the header through the MCP boundary — it embeds the
    value in the message body, like::

        {"error":"Too many requests ... (Retry-After: 28628): Request failed
         with status code 429","httpCode":429}

    so this reads the text rather than a header map.
    """

    match = _RETRY_AFTER_RE.search(text or "")
    if match is None:
        return None
    try:
        seconds = int(match.group(1))
    except (TypeError, ValueError):  # pragma: no cover - regex guarantees digits
        return None
    return seconds if seconds > 0 else None


def looks_rate_limited(text: str) -> bool:
    """Is this error Buffer refusing us for spending, rather than for being wrong?

    Deliberately generous in what it recognises. Mistaking a rate limit for an
    ordinary failure is what produced the eight-hour hammer loop; mistaking an
    ordinary failure for a rate limit costs one delayed slot and says so.
    """

    lowered = (text or "").casefold()
    return any(marker in lowered for marker in _RATE_LIMIT_MARKERS)


def _atomic_write(path: Path, payload: Mapping[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n")
    os.replace(tmp, path)


def _read_json(path: Path) -> dict[str, Any] | None:
    try:
        raw = path.read_text()
    except (FileNotFoundError, NotADirectoryError):
        return None
    except OSError:
        return None
    try:
        loaded = json.loads(raw)
    except json.JSONDecodeError:
        # A corrupt budget file must not be able to stop publishing. Treating
        # it as absent re-proves readiness once, which is cheap; treating it as
        # fatal would take the channel down for the rest of the day.
        return None
    return loaded if isinstance(loaded, dict) else None


def verification_fingerprint(
    account_id: str,
    channel_ids: Sequence[str],
) -> str:
    """What a cached verification is actually a proof *of*.

    Cached readiness may only be reused for the exact organization and ordered
    channel allow-list it was proven against — otherwise a config edit would
    silently publish to a channel nobody verified, which is the failure mode
    `_verify_buffer_readiness` exists to prevent.
    """

    return json.dumps(
        {"account_id": account_id, "channel_ids": list(channel_ids)},
        sort_keys=True,
    )


class BufferBudget:
    """The shared, on-disk Buffer spending state for one autonomy state dir.

    Every process — the 15-minute poll, a `status` call Eevee makes while
    talking, an agent's one-off check — reads and writes the same two files, so
    a penalty observed by any one of them is honoured by all of them.
    """

    def __init__(
        self,
        root: Path,
        *,
        now: Callable[[], datetime] = _utcnow,
    ) -> None:
        self.root = Path(root)
        self._now = now

    # ---- cooldown ---------------------------------------------------------

    @property
    def cooldown_path(self) -> Path:
        return self.root / COOLDOWN_FILENAME

    def cooldown_until(self) -> datetime | None:
        """When the current penalty expires, or None if we are free to call."""

        payload = _read_json(self.cooldown_path)
        if payload is None:
            return None
        raw = payload.get("until")
        if not isinstance(raw, str):
            return None
        try:
            until = datetime.fromisoformat(raw)
        except ValueError:
            return None
        if until.tzinfo is None:
            until = until.replace(tzinfo=timezone.utc)
        if until <= self._now():
            # Expired penalties are cleared on read so the next status call
            # reports the truth rather than a stale scare.
            self.clear_cooldown()
            return None
        return until

    def cooldown_reason(self) -> str:
        payload = _read_json(self.cooldown_path) or {}
        reason = payload.get("reason")
        return reason if isinstance(reason, str) else ""

    def require_available(self) -> None:
        """Raise if we are inside a penalty window. Makes no network call."""

        until = self.cooldown_until()
        if until is not None:
            raise BufferCoolingDown(until, reason=self.cooldown_reason())

    def record_rate_limit(self, detail: str) -> datetime:
        """Convert Buffer's `Retry-After` into an absolute instant on disk.

        Absolute, not a duration, because the consumer is a different process
        every fifteen minutes and a duration would restart on each read.
        """

        seconds = retry_after_seconds(detail)
        window = (
            timedelta(seconds=seconds)
            if seconds is not None
            else DEFAULT_COOLDOWN
        )
        window = min(window, MAX_COOLDOWN)
        until = self._now() + window
        _atomic_write(
            self.cooldown_path,
            {
                "schema_version": SCHEMA_VERSION,
                "until": until.isoformat(),
                "observed_at": self._now().isoformat(),
                "retry_after_seconds": seconds,
                "reason": (detail or "")[:500],
            },
        )
        return until

    def clear_cooldown(self) -> None:
        try:
            self.cooldown_path.unlink()
        except FileNotFoundError:
            return
        except OSError:
            return

    # ---- verification cache ----------------------------------------------

    @property
    def verification_path(self) -> Path:
        return self.root / VERIFICATION_FILENAME

    def cached_verification(self, fingerprint: str) -> dict[str, Any] | None:
        """A still-valid proof for this exact org/channel binding, or None."""

        payload = _read_json(self.verification_path)
        if payload is None:
            return None
        if payload.get("fingerprint") != fingerprint:
            return None
        raw = payload.get("verified_at")
        if not isinstance(raw, str):
            return None
        try:
            verified_at = datetime.fromisoformat(raw)
        except ValueError:
            return None
        if verified_at.tzinfo is None:
            verified_at = verified_at.replace(tzinfo=timezone.utc)
        if self._now() - verified_at > VERIFICATION_TTL:
            return None
        channels = payload.get("connected_channel_ids")
        if not isinstance(channels, list) or not all(
            isinstance(item, str) for item in channels
        ):
            return None
        services = payload.get("channel_services")
        if not isinstance(services, dict):
            services = {}
        return {
            "connected_channel_ids": tuple(channels),
            "channel_services": {
                str(key): str(value) for key, value in services.items()
            },
            "verified_at": verified_at,
        }

    def store_verification(
        self,
        fingerprint: str,
        *,
        connected_channel_ids: Sequence[str],
        channel_services: Mapping[str, str],
    ) -> None:
        _atomic_write(
            self.verification_path,
            {
                "schema_version": SCHEMA_VERSION,
                "fingerprint": fingerprint,
                "verified_at": self._now().isoformat(),
                "connected_channel_ids": list(connected_channel_ids),
                "channel_services": dict(channel_services),
            },
        )

    def invalidate_verification(self) -> None:
        """Drop the cached proof, so the next connect re-earns it.

        Called when Buffer rejects us for *authorization* rather than for
        spending: a revoked token or a disconnected channel must not be masked
        by a proof we made this morning.
        """

        try:
            self.verification_path.unlink()
        except FileNotFoundError:
            return
        except OSError:
            return


class BudgetedTransport:
    """An MCP transport that cannot spend a budget Buffer has already refused.

    This wraps the transport rather than the adapter on purpose. The adapter
    re-`connect()`s from inside `scheduled_posts` and `schedule_video` whenever
    its tool handles are unset, so a guard placed around `connect()` is not a
    guard at all — those internal calls walk straight past it. Every Buffer
    request in the process funnels through `request()` here, which makes this
    the only place the rule can actually be enforced.
    """

    def __init__(self, inner: Any, budget: BufferBudget) -> None:
        self.inner = inner
        self.budget = budget

    def request(
        self, method: str, params: Mapping[str, Any] | None = None
    ) -> Mapping[str, Any]:
        self.budget.require_available()
        try:
            result = self.inner.request(method, params)
        except Exception as error:  # noqa: BLE001 - provider boundary
            self._note(error)
            raise
        self._note_payload(result)
        return result

    def notify(
        self, method: str, params: Mapping[str, Any] | None = None
    ) -> None:
        self.budget.require_available()
        self.inner.notify(method, params)

    def _note(self, error: Exception) -> None:
        detail = f"{type(error).__name__}: {error}"
        if looks_rate_limited(detail):
            self.budget.record_rate_limit(detail)

    def _note_payload(self, result: Mapping[str, Any] | None) -> None:
        """Catch the 429 Buffer reports as a *successful* MCP tool result.

        Buffer's MCP server answers a rate-limited tool call with a normal JSON-
        RPC result whose content carries `httpCode: 429`. Watching only for
        raised exceptions would therefore miss the exact error that caused this
        outage, and we would keep calling.
        """

        if not isinstance(result, Mapping):
            return
        try:
            rendered = json.dumps(result)[:4000]
        except (TypeError, ValueError):
            return
        if "429" in rendered and looks_rate_limited(rendered):
            self.budget.record_rate_limit(rendered)
