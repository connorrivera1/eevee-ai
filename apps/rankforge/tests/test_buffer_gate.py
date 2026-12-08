"""The Buffer budget is shared, remembered, and cannot be spent while refused.

These pin the 2026-08-11 outage. Buffer answered `429 (Retry-After: 30514)` —
an eight-hour lockout — because `daily.sh` polls every 900 seconds and each
tick built four independent publishers, each doing a four-request `connect()`.
Roughly 1,500-2,400 requests a day to publish eight videos.

The owner's description of the symptom was exact: "it works for like 2 videos,
then stops." A fix lands on a fresh quota, two slots publish over six hours,
the poll burns the budget back down, and the channel goes dark. Every test here
exists so that specific loop cannot come back quietly.
"""

from __future__ import annotations

import json
from datetime import datetime, timedelta, timezone
from pathlib import Path

import pytest

from rf.buffer_gate import (
    DEFAULT_COOLDOWN,
    MAX_COOLDOWN,
    BudgetedTransport,
    BufferBudget,
    BufferCoolingDown,
    looks_rate_limited,
    retry_after_seconds,
    verification_fingerprint,
)

# The literal body Buffer returned during the outage, kept verbatim: the
# `Retry-After` is embedded in the message text rather than sent as a header,
# so a parser written against the header spec would silently find nothing.
REAL_429 = (
    '{"error":"Too many requests from this client. Please try again later. '
    '(Retry-After: 28628): Request failed with status code 429",'
    '"httpCode":429}'
)


class RecordingTransport:
    """Counts every request that actually reached the network."""

    def __init__(self, *, raises: Exception | None = None, result=None) -> None:
        self.raises = raises
        self.result = result if result is not None else {"ok": True}
        self.requests: list[str] = []
        self.notifies: list[str] = []

    def request(self, method, params=None):
        self.requests.append(method)
        if self.raises is not None:
            raise self.raises
        return self.result

    def notify(self, method, params=None):
        self.notifies.append(method)


def test_retry_after_is_read_out_of_buffers_message_body() -> None:
    assert retry_after_seconds(REAL_429) == 28628
    assert looks_rate_limited(REAL_429)


def test_an_ordinary_failure_is_not_mistaken_for_a_rate_limit() -> None:
    # Mistaking authorization for spending would park publishing for hours on
    # a problem that waiting cannot fix.
    assert not looks_rate_limited("configured Buffer account is not authenticated")
    assert retry_after_seconds("configured Buffer account is not authenticated") is None


def test_a_429_is_remembered_across_processes(tmp_path: Path) -> None:
    # The consumer of a cooldown is always a *different* process fifteen
    # minutes later, which is why it is stored as an absolute instant.
    first = BufferBudget(tmp_path)
    first.record_rate_limit(REAL_429)

    second = BufferBudget(tmp_path)
    until = second.cooldown_until()
    assert until is not None
    with pytest.raises(BufferCoolingDown):
        second.require_available()


def test_a_cooling_budget_makes_zero_network_calls(tmp_path: Path) -> None:
    """The whole outage in one assertion.

    Backing off per-process is not backing off: six subcommands each waited
    their own turn and then called anyway, which is what kept an eight-hour
    penalty permanently topped up.
    """

    budget = BufferBudget(tmp_path)
    budget.record_rate_limit(REAL_429)
    inner = RecordingTransport()
    transport = BudgetedTransport(inner, budget)

    with pytest.raises(BufferCoolingDown):
        transport.request("initialize")
    with pytest.raises(BufferCoolingDown):
        transport.request("tools/call", {"name": "account-read"})
    with pytest.raises(BufferCoolingDown):
        transport.notify("notifications/initialized")

    assert inner.requests == []
    assert inner.notifies == []


def test_a_429_returned_as_a_successful_result_still_counts(tmp_path: Path) -> None:
    """Buffer reports a rate limit *inside* an ordinary JSON-RPC result.

    Watching only for raised exceptions misses the exact error that caused the
    outage, and the caller keeps spending against a limit it never noticed.
    """

    budget = BufferBudget(tmp_path)
    inner = RecordingTransport(
        result={"content": [{"type": "text", "text": REAL_429}]}
    )
    transport = BudgetedTransport(inner, budget)

    transport.request("tools/call", {"name": "account-read"})

    until = budget.cooldown_until()
    assert until is not None
    with pytest.raises(BufferCoolingDown):
        transport.request("tools/call", {"name": "account-read"})
    assert len(inner.requests) == 1


def test_a_raised_rate_limit_is_recorded(tmp_path: Path) -> None:
    budget = BufferBudget(tmp_path)
    inner = RecordingTransport(raises=RuntimeError(REAL_429))
    transport = BudgetedTransport(inner, budget)

    with pytest.raises(RuntimeError):
        transport.request("tools/call")

    assert budget.cooldown_until() is not None


def test_an_expired_cooldown_frees_the_budget(tmp_path: Path) -> None:
    budget = BufferBudget(tmp_path)
    budget.record_rate_limit(REAL_429)
    assert budget.cooldown_until() is not None

    future = BufferBudget(
        tmp_path,
        now=lambda: datetime.now(timezone.utc) + timedelta(hours=9),
    )
    assert future.cooldown_until() is None
    # Cleared on read, so the next status call reports the truth rather than a
    # stale scare that reads like the channel is still down.
    assert not (tmp_path / "buffer-cooldown.json").exists()


def test_a_hostile_retry_after_cannot_brick_publishing(tmp_path: Path) -> None:
    budget = BufferBudget(tmp_path)
    until = budget.record_rate_limit("429 rate limit (Retry-After: 9999999)")
    assert until <= datetime.now(timezone.utc) + MAX_COOLDOWN + timedelta(minutes=1)


def test_a_rate_limit_without_a_duration_still_backs_off(tmp_path: Path) -> None:
    budget = BufferBudget(tmp_path)
    before = datetime.now(timezone.utc)
    until = budget.record_rate_limit("429 Too many requests")
    assert until >= before + DEFAULT_COOLDOWN - timedelta(seconds=5)


def test_a_corrupt_budget_file_does_not_stop_publishing(tmp_path: Path) -> None:
    # A corrupt file must cost one extra verification, never a dark channel.
    (tmp_path / "buffer-cooldown.json").write_text("{not json")
    (tmp_path / "buffer-verification.json").write_text("{not json")
    budget = BufferBudget(tmp_path)

    assert budget.cooldown_until() is None
    budget.require_available()
    assert budget.cached_verification("anything") is None


def test_verification_is_reused_within_its_ttl(tmp_path: Path) -> None:
    budget = BufferBudget(tmp_path)
    fingerprint = verification_fingerprint("org-1", ("chan-a", "chan-b"))
    budget.store_verification(
        fingerprint,
        connected_channel_ids=("chan-a", "chan-b"),
        channel_services={"chan-a": "youtube"},
    )

    cached = BufferBudget(tmp_path).cached_verification(fingerprint)
    assert cached is not None
    assert cached["connected_channel_ids"] == ("chan-a", "chan-b")
    assert cached["channel_services"] == {"chan-a": "youtube"}


def test_verification_expires(tmp_path: Path) -> None:
    budget = BufferBudget(tmp_path)
    fingerprint = verification_fingerprint("org-1", ("chan-a",))
    budget.store_verification(
        fingerprint,
        connected_channel_ids=("chan-a",),
        channel_services={},
    )

    later = BufferBudget(
        tmp_path,
        now=lambda: datetime.now(timezone.utc) + timedelta(hours=13),
    )
    assert later.cached_verification(fingerprint) is None


def test_a_config_change_invalidates_the_cached_proof(tmp_path: Path) -> None:
    """Cached readiness is a proof about an exact org and channel list.

    Reusing it across a config edit would publish to a channel nothing ever
    verified — precisely what `_verify_buffer_readiness` exists to prevent.
    """

    budget = BufferBudget(tmp_path)
    budget.store_verification(
        verification_fingerprint("org-1", ("chan-a",)),
        connected_channel_ids=("chan-a",),
        channel_services={},
    )

    assert budget.cached_verification(
        verification_fingerprint("org-1", ("chan-a", "chan-b"))
    ) is None
    assert budget.cached_verification(
        verification_fingerprint("org-2", ("chan-a",))
    ) is None
    # Order is part of the allow-list, not incidental.
    assert budget.cached_verification(
        verification_fingerprint("org-1", ("chan-b", "chan-a"))
    ) is None


def test_channel_order_is_preserved_through_the_cache(tmp_path: Path) -> None:
    # `_verify_buffer_readiness` compares the ordered tuple, so a cache that
    # returned a set or a sorted list would fail every publish after a restore.
    budget = BufferBudget(tmp_path)
    fingerprint = verification_fingerprint("org-1", ("z-chan", "a-chan"))
    budget.store_verification(
        fingerprint,
        connected_channel_ids=("z-chan", "a-chan"),
        channel_services={},
    )
    cached = budget.cached_verification(fingerprint)
    assert cached is not None
    assert cached["connected_channel_ids"] == ("z-chan", "a-chan")


def _adapter(tmp_path: Path, budget: BufferBudget | None):
    """A real adapter over the shared Buffer protocol fake."""

    from test_buffer_mcp import FakeTransport  # noqa: PLC0415 - test-only helper

    from rf.buffer_mcp import BufferMcpAdapter, BufferMcpConfig

    fake = FakeTransport()
    config = BufferMcpConfig(
        server_url="https://mcp.buffer.com/mcp",
        api_key="test-only-token",
        account_id="org-1",
        channel_ids=("channel-1",),
    )
    return BufferMcpAdapter(config, transport=fake, budget=budget), fake


def _tool_calls(fake) -> list[str]:
    return [
        (params or {}).get("name")
        for method, params in fake.calls
        if method == "tools/call"
    ]


def test_the_account_lookup_is_not_repeated_within_the_ttl(tmp_path: Path) -> None:
    """The exact call Buffer rate-limited, made once instead of every tick.

    `_verify_account` is the "Buffer account lookup" named in the 429. Proving
    an organization binding that has not changed in a week, ninety-six times a
    day, is what spent the budget the publishes needed.
    """

    budget = BufferBudget(tmp_path)
    first, fake_one = _adapter(tmp_path, budget)
    readiness = first.connect()
    assert "authenticated_account_2a1" in _tool_calls(fake_one)

    # A second process, fifteen minutes later, with its own adapter.
    second, fake_two = _adapter(tmp_path, budget)
    again = second.connect()

    assert _tool_calls(fake_two) == []
    # Cached or not, the caller must get the same proof back, because
    # `_verify_buffer_readiness` compares it field by field.
    assert again.account_id == readiness.account_id
    assert again.connected_channel_ids == readiness.connected_channel_ids
    assert second.channel_services() == first.channel_services()


def test_without_a_budget_every_connect_still_verifies(tmp_path: Path) -> None:
    # The no-state-dir caller keeps the old behaviour rather than silently
    # trusting a proof it has nowhere to store.
    first, fake_one = _adapter(tmp_path, None)
    first.connect()
    second, fake_two = _adapter(tmp_path, None)
    second.connect()

    assert "authenticated_account_2a1" in _tool_calls(fake_two)


def test_a_cooling_budget_stops_the_adapter_before_it_dials(tmp_path: Path) -> None:
    budget = BufferBudget(tmp_path)
    budget.record_rate_limit(REAL_429)
    adapter, fake = _adapter(tmp_path, budget)

    with pytest.raises(BufferCoolingDown):
        adapter.connect()

    assert fake.calls == []


def test_the_cooldown_file_is_readable_by_a_human(tmp_path: Path) -> None:
    # The owner reads this file when the channel is quiet and he wants to know
    # why. It has to say when, and it has to say what Buffer actually said.
    budget = BufferBudget(tmp_path)
    budget.record_rate_limit(REAL_429)
    payload = json.loads((tmp_path / "buffer-cooldown.json").read_text())
    assert payload["retry_after_seconds"] == 28628
    assert "429" in payload["reason"]
    assert payload["until"]


def test_the_blocker_does_not_reprint_the_rate_limit_payload(tmp_path: Path) -> None:
    """A waiting log must not read like a failing one.

    The first version embedded the original 429 JSON in the exception, so every
    blocker line reprinted `Too many requests` four to eight times a tick — on
    ticks that made no network call at all. "Still erroring" and "deliberately
    waiting" then looked identical in the log, which is how a landed fix stops
    being believed.
    """

    budget = BufferBudget(tmp_path)
    budget.record_rate_limit(REAL_429)
    try:
        budget.require_available()
    except BufferCoolingDown as error:
        message = str(error)
    else:  # pragma: no cover - the cooldown was just written
        raise AssertionError("expected a cooldown")

    assert "429" not in message
    assert "Too many requests" not in message
    # The part that is actually actionable survives.
    assert "until" in message
    assert "buffer-cooldown.json" in message
    # And the payload is still recoverable where forensics belong.
    assert "429" in json.loads((tmp_path / "buffer-cooldown.json").read_text())["reason"]


def test_an_uploaded_draft_does_not_block_its_own_slot(tmp_path: Path) -> None:
    """The YouTube path writes statuses the private-draft validator must know.

    Before 2026-08-11 a staged draft could only be `rights_review_required`,
    `pending_approval` or `approved`. The direct YouTube Data API upload adds
    `upload_in_progress` -> `uploaded` / `upload_failed`, and the very first
    video published that way blocked its own slot with
    "automatic draft must remain ... got 'uploaded'" — the identical
    writer/reader drift that had already cost a day of slots on 'approved'.

    Refusing `uploaded` cannot un-publish a video; it only breaks the slot that
    published it.
    """

    from rf import autonomy_worker

    source = Path(autonomy_worker.__file__).read_text()
    # The statuses must be permitted regardless of the owner-risk switch, since
    # they describe what happened to the file rather than any rights claim.
    assert 'permitted.update({"upload_in_progress", "uploaded", "upload_failed"})' in source


def test_a_worker_publish_names_the_channels_it_reached(tmp_path: Path) -> None:
    """A channel-less log line claims a publish that did not happen.

    While one Buffer post fanned out to both destinations, omitting the channel
    column meant "went everywhere" and was true. Since 2026-08-11 YouTube
    publishes through its own API and Buffer carries TikTok alone, so a
    TikTok-only publish that writes no channel asserts a YouTube post that
    never occurred — and the per-platform check then reports the episode
    complete. Same half-published blindness that already lost a real TikTok
    post, this time from the writer's side.
    """

    from rf.autonomy_worker import _published_platforms

    log = tmp_path / "uploads.log"
    log.write_text(
        # TikTok-only publish, channel named.
        "2026-08-11T21:49:00+00:00\tep-a\tTopic A\t6a70e77e99afb44349f5bc0f\n"
        # Legacy line with no channel: still means "everywhere".
        "2026-08-10T10:00:00+00:00\tep-b\tTopic B\n"
    )
    reached = _published_platforms(log)

    assert reached["ep-a"] == {"tiktok"}, "a TikTok publish must not claim YouTube"
    assert reached["ep-b"] == {"youtube", "tiktok"}
