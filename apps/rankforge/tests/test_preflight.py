"""The T-60 preflight: does it catch the things that have actually cost slots?

Each test here is named for a real outage. The point of the module is not that
it reports *something* an hour early — it is that the specific failures this
pipeline has already paid for are the ones it names.
"""

from __future__ import annotations

import hashlib
import json
import sys
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import autonomy_worker as worker_module
from rf.autonomy import AutonomyStateStore
from rf.autonomy_worker import default_config, load_config, save_config
from rf.buffer_mcp import BufferReadiness, BufferScheduledPost
from rf.preflight import format_report, preflight

NEW_YORK = ZoneInfo("America/New_York")
DAY = date(2026, 7, 25)
TOPIC = "Ranking Funniest Pranks Ever"
CHANNELS = ("youtube-channel", "tiktok-channel")


@pytest.fixture
def uploads_log(tmp_path, monkeypatch):
    """Point the worker's uploads.log at scratch.

    The spacing check reads it, and the real one is a live record of his
    channel — a test that reads it passes or fails on whether a video went out
    this afternoon.
    """
    path = tmp_path / "uploads.log"
    monkeypatch.setattr(worker_module, "UPLOADS_LOG_PATH", path)
    return path


@pytest.fixture
def owner_risk():
    """Set `PUBLISH_WITH_OWNER_ASSUMED_RISK` for one test and put it back."""
    from rf import config

    previous = getattr(config, "PUBLISH_WITH_OWNER_ASSUMED_RISK", False)

    def set_to(enabled: bool) -> None:
        config.PUBLISH_WITH_OWNER_ASSUMED_RISK = enabled

    try:
        yield set_to
    finally:
        config.PUBLISH_WITH_OWNER_ASSUMED_RISK = previous


class FakePublisher:
    """Answers `connect()` the way a healthy Buffer server would."""

    def __init__(
        self,
        *,
        account: str,
        channels: tuple[str, ...],
        error=None,
        remote_posts: tuple[BufferScheduledPost, ...] = (),
        schedule_error=None,
    ):
        self.account = account
        self.channels = channels
        self.error = error
        self.remote_posts = remote_posts
        self.schedule_error = schedule_error
        self.connects = 0
        self.schedule_queries = []

    def connect(self) -> BufferReadiness:
        self.connects += 1
        if self.error is not None:
            raise self.error
        return BufferReadiness(
            account_id=self.account,
            connected_channel_ids=self.channels,
            account_tool="get_account",
            channel_tool="list_channels",
            post_list_tool="list_posts",
            publish_tool="create_post",
        )

    def scheduled_posts(
        self,
        *,
        channel_ids,
        due_at_start: datetime,
        due_at_end: datetime,
    ) -> tuple[BufferScheduledPost, ...]:
        self.schedule_queries.append(
            (tuple(channel_ids), due_at_start, due_at_end)
        )
        if self.schedule_error is not None:
            raise self.schedule_error
        return self.remote_posts


def publisher_factory(publisher):
    return lambda config: publisher


def healthy_publisher(state_dir: Path, **kwargs):
    config = load_config(state_dir)
    return FakePublisher(
        account=config.buffer_organization_id,
        channels=config.buffer_channel_ids,
        **kwargs,
    )


def configured(
    state_dir: Path,
    manifest_dir: Path,
    *,
    channels: tuple[str, ...] = CHANNELS,
    enabled: bool = True,
    schedule: dict | None = None,
):
    payload = default_config()
    payload["enabled"] = enabled
    payload["buffer_channel_ids"] = list(channels)
    payload["topics"] = [TOPIC]
    payload["reviewed_manifest_dir"] = str(manifest_dir)
    payload["hosted_media"] = {}
    if schedule is not None:
        payload["schedule"] = {**payload["schedule"], **schedule}
    return save_config(state_dir, payload)


# The live cadence as of 2026-08-06: eight slots, exactly three hours apart,
# in a window wide enough to hold them. It is the only shape in which a day's
# first slot can fall inside the previous day's preflight band.
EVERY_THREE_HOURS = {
    "window_start": "00:30",
    "window_end": "23:30",
    "minimum_posts": 8,
    "maximum_posts": 8,
    "minimum_spacing_minutes": 180,
    "maximum_spacing_minutes": 180,
    "topic_cooldown_days": 7,
}


def reviewed_manifest(directory: Path, *, topic: str = TOPIC) -> Path:
    directory.mkdir(parents=True, exist_ok=True)
    candidates = []
    for index in range(1, 4):
        source_url = f"https://media.example/source-{index}"
        candidates.append(
            {
                "url": source_url,
                "label": f"PRANK {index}",
                "curation_reason": "Human reviewer confirmed the payoff.",
                "humor_score": 8.5,
                "rights_status": "licensed",
                "rights_evidence": {
                    "rights_status": "licensed",
                    "source_url_sha256": hashlib.sha256(
                        source_url.encode()
                    ).hexdigest(),
                    "evidence_sha256": hashlib.sha256(
                        f"license-{index}".encode()
                    ).hexdigest(),
                    "reference": f"license-record-{index}",
                    "verified_at": "2026-07-25T04:00:00Z",
                },
            }
        )
    path = directory / "reviewed-pranks.json"
    path.write_text(
        json.dumps(
            {
                "topic": topic,
                "reviewed_at": "2026-07-25T04:00:00Z",
                "reviewed_by": "human-test-reviewer",
                "review_policy": {"freshness_days": 365},
                "candidates": candidates,
            }
        )
    )
    return path


def plan_for(state_dir: Path, *, now: datetime):
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    return store.ensure_daily_plan(config.topics, now=now)


def sixty_minutes_before_a_slot(state_dir: Path) -> tuple[datetime, str]:
    """An instant exactly T-60 from the day's second slot, and that slot's id.

    The second, not the first: the first can be earlier in the day than T-60
    from it, which would make the "now" of the test land on the day before and
    plan a different day.
    """
    morning = datetime.combine(DAY, time(8), tzinfo=NEW_YORK)
    plan = plan_for(state_dir, now=morning)
    slot = plan.slots[1]
    return slot.scheduled_for - timedelta(minutes=60), slot.slot_id


def names(payload) -> dict[str, str]:
    return {check["name"]: check["status"] for check in payload["checks"]}


def detail(payload, name: str) -> str:
    return next(
        check["detail"] for check in payload["checks"] if check["name"] == name
    )


def test_nothing_in_the_window_reports_nothing(tmp_path, uploads_log):
    """A quiet tick says one line and spends no Buffer call doing it."""

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    _, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK) - timedelta(hours=6),
        publisher_factory=publisher_factory(publisher),
    )

    assert payload["result"] == "no_slot_in_window"
    assert payload["checks"] == []
    assert publisher.connects == 0
    assert format_report(payload) == (
        "T-60 PREFLIGHT: no slot inside the preflight window"
    )


def test_healthy_slot_is_ready_an_hour_out(tmp_path, uploads_log):
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    when, slot_id = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "ready"
    assert payload["slot_id"] == slot_id
    assert payload["minutes_until"] == 60
    assert names(payload) == {
        "config": "ok",
        "prior_claim": "ok",
        "rights_manifest": "ok",
        "metadata": "ok",
        "buffer_auth": "ok",
        "spacing": "ok",
    }
    assert publisher.connects == 1


def test_the_band_is_one_tick_wide_so_no_slot_is_missed(tmp_path, uploads_log):
    """launchd fires every 15 minutes at an arbitrary phase.

    A point check at exactly T-60 would be hit only by luck. The band is
    [T-75, T-45], so every 15-minute phase lands inside it.
    """

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    when, slot_id = sixty_minutes_before_a_slot(state)
    seen = set()
    for offset in range(0, 15):
        payload = preflight(
            state,
            now=when - timedelta(minutes=offset),
            publisher_factory=publisher_factory(publisher),
        )
        assert payload["result"] != "no_slot_in_window"
        seen.add(payload["slot_id"])
    assert seen == {slot_id}


def test_missing_manifest_is_a_warning_on_the_owner_assumed_risk_lane(
    tmp_path, uploads_log, owner_risk
):
    """The lane he chose is not a failure, and reporting it as one sends him
    to fix something that is not stopping him."""

    owner_risk(True)
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    manifests.mkdir()
    configured(state, manifests)
    publisher = healthy_publisher(state)

    when, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "ready"
    assert names(payload)["rights_manifest"] == "warn"
    assert "owner-assumed-risk" in detail(payload, "rights_manifest")


def test_missing_manifest_is_a_failure_when_the_switch_is_off(
    tmp_path, uploads_log, owner_risk
):
    owner_risk(False)
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    manifests.mkdir()
    configured(state, manifests)
    publisher = healthy_publisher(state)

    when, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "blocked"
    assert payload["failures"] == ["rights_manifest"]


def test_a_manifest_directory_that_is_gone_fails_on_either_lane(
    tmp_path, uploads_log, owner_risk
):
    """A missing review is a lane choice; a missing directory is a broken
    configuration, and the switch does not excuse it."""

    owner_risk(True)
    state = tmp_path / "state"
    state.mkdir()
    configured(state, tmp_path / "manifests-that-do-not-exist")
    publisher = healthy_publisher(state)

    when, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "blocked"
    assert names(payload)["rights_manifest"] == "fail"


def test_dead_buffer_credential_is_caught_before_the_slot_is_spent(
    tmp_path, uploads_log, owner_risk
):
    """`status` never opens Buffer on the owner-assumed-risk lane.

    So a dead credential was discovered by publishing into it. This is the
    check that makes it an hour's warning instead of a lost slot.
    """

    owner_risk(True)
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    manifests.mkdir()
    configured(state, manifests)
    publisher = healthy_publisher(
        state, error=RuntimeError("Buffer MCP rejected the configured credential")
    )

    when, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "blocked"
    assert payload["failures"] == ["buffer_auth", "spacing"]
    assert "remote spacing could not be proven" in detail(payload, "spacing")
    assert "rejected" in detail(payload, "buffer_auth")
    assert "T-60 PREFLIGHT BLOCKED" in format_report(payload)


def test_a_channel_buffer_no_longer_has_is_caught(tmp_path, uploads_log):
    """The allow-list is exact and ordered; a de-authorized channel breaks it."""

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    config = load_config(state)
    publisher = FakePublisher(
        account=config.buffer_organization_id,
        channels=config.buffer_channel_ids[:1],
    )

    when, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "blocked"
    assert names(payload)["buffer_auth"] == "fail"


def test_remote_schedule_failure_cannot_claim_spacing_is_ok(
    tmp_path, uploads_log
):
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(
        state,
        schedule_error=RuntimeError(
            "Buffer scheduled-post lookup exceeded its page cap"
        ),
    )

    when, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "blocked"
    assert names(payload)["buffer_auth"] == "fail"
    assert names(payload)["spacing"] == "fail"
    assert "remote spacing could not be proven" in detail(payload, "spacing")
    assert "page cap" in detail(payload, "spacing")


def test_empty_channel_allow_list_never_opens_a_connection(tmp_path, uploads_log):
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests, channels=())
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    when, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "blocked"
    assert names(payload)["buffer_auth"] == "fail"
    assert publisher.connects == 0


def test_metadata_check_names_the_title_and_category_buffer_rejects_without(
    tmp_path, uploads_log
):
    """"YouTube posts require a title., YouTube posts require a category."

    That HTTP 400 killed every automatic slot on 2026-08-05. The preflight
    reports both fields by value so the next one is visible before it fires.
    """

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    when, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert names(payload)["metadata"] == "ok"
    assert TOPIC in detail(payload, "metadata")
    assert "categoryId 23" in detail(payload, "metadata")


def test_disabled_autonomy_is_reported_as_a_failure(tmp_path, uploads_log):
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests, enabled=False)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    when, _ = sixty_minutes_before_a_slot(state)
    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "blocked"
    assert names(payload)["config"] == "fail"


def test_an_unreadable_config_is_the_whole_report(tmp_path):
    state = tmp_path / "state"
    state.mkdir()
    (state / "config.json").write_text("{ not json")

    payload = preflight(state, now=datetime.now(timezone.utc))

    assert payload["result"] == "blocked"
    assert payload["failures"] == ["config"]


def test_a_claim_a_worker_died_holding_is_a_failure(tmp_path, uploads_log):
    """A dead local-only worker is visible and recoverable an hour early."""

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    when, _ = sixty_minutes_before_a_slot(state)
    config = load_config(state)
    store = AutonomyStateStore(state / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(config.topics, now=when)
    store.claim_due_slot(
        claimant="friday-autonomy-worker-v1",
        now=plan.slots[0].scheduled_for + timedelta(minutes=1),
    )

    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "blocked"
    assert payload["failures"] == ["prior_claim"]
    assert "automatic retry" in detail(payload, "prior_claim")
    assert "no remote publication call began" in detail(payload, "prior_claim")


def test_a_slot_that_is_running_right_now_is_not_a_failure(tmp_path, uploads_log):
    """Sourcing and rendering take minutes, so an in-flight slot always has an
    unresolved claim. Reading that as a fault reports FAIL on every healthy
    publish, which is how a preflight teaches people to ignore it."""

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    when, _ = sixty_minutes_before_a_slot(state)
    config = load_config(state)
    store = AutonomyStateStore(state / "autonomy.json", policy=config.policy)
    store.ensure_daily_plan(config.topics, now=when)
    store.claim_due_slot(
        claimant="friday-autonomy-worker-v1",
        now=when - timedelta(minutes=4),
    )

    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["result"] == "ready"
    assert names(payload)["prior_claim"] == "warn"


def test_every_remote_channel_shut_at_slot_time_blocks_readiness(
    tmp_path, uploads_log
):
    """Asked at the Buffer `dueAt`, because that is when the guard is asked.

    This docstring used to say "at the slot's own time", and that was the bug:
    the publish path measures spacing at `_remote_schedule_time(slot)`, thirty
    minutes later. The assertions below are unchanged because a post thirty
    minutes before the slot is inside the shadow either way — the premise moved,
    the outcome did not.

    A slot inside the three-hour shadow stays planned by design, but the due
    worker will not publish it. The read-only preflight must say NOT READY.
    """

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    when, _ = sixty_minutes_before_a_slot(state)
    slot_time = when + timedelta(minutes=60)
    publisher = healthy_publisher(
        state,
        remote_posts=tuple(
            BufferScheduledPost(
                remote_post_id=f"remote-{channel_id}",
                channel_id=channel_id,
                due_at=slot_time - timedelta(minutes=30),
                status="sent",
            )
            for channel_id in CHANNELS
        ),
    )
    uploads_log.write_text(
        f"{(slot_time - timedelta(minutes=30)).astimezone(timezone.utc).isoformat()}"
        "\tsome-slug\tSome Episode\n"
    )

    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert names(payload)["spacing"] == "fail"
    assert payload["result"] == "blocked"
    assert format_report(payload).splitlines()[0].endswith(": NOT READY")


def test_the_previous_slot_on_its_grid_is_not_a_spacing_failure(
    tmp_path, uploads_log
):
    """2026-08-09: every slot reported BLOCKED on spacing, every slot published.

    The grid is 180 minutes and the minimum gap is 180 minutes, so the previous
    video always sits exactly 180 minutes before this slot's Buffer `dueAt` —
    and exactly 150 before the slot itself. Measuring at the slot understated
    every gap by the 30-minute `_REMOTE_SCHEDULE_LEAD` and therefore failed
    every healthy slot in the rotation.

    Live case: Duke Dennis went out at 00:32Z, the 23:02 Fanum slot was reported
    "150 minutes before this immutable slot; posts must be 180 minutes apart",
    and Fanum published normally on the 180-minute boundary. A preflight that
    fails on every good slot cannot flag the bad one.
    """

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    when, _ = sixty_minutes_before_a_slot(state)
    slot_time = when + timedelta(minutes=60)
    previous_due_at = slot_time + timedelta(minutes=30) - timedelta(minutes=180)
    publisher = healthy_publisher(
        state,
        remote_posts=tuple(
            BufferScheduledPost(
                remote_post_id=f"remote-{channel_id}",
                channel_id=channel_id,
                due_at=previous_due_at,
                status="sent",
            )
            for channel_id in CHANNELS
        ),
    )
    uploads_log.write_text(
        f"{previous_due_at.astimezone(timezone.utc).isoformat()}"
        "\tsome-slug\tSome Episode\n"
    )

    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert names(payload)["spacing"] == "ok"
    assert payload["result"] == "ready"
    assert "T-60 PREFLIGHT BLOCKED" not in format_report(payload)


def test_t60_reports_partial_channel_eligibility_without_touching_the_slot(
    tmp_path, uploads_log
):
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    when, slot_id = sixty_minutes_before_a_slot(state)
    slot_time = when + timedelta(minutes=60)
    publisher = healthy_publisher(
        state,
        remote_posts=(
            BufferScheduledPost(
                remote_post_id="remote-tiktok-1206",
                channel_id=CHANNELS[1],
                due_at=slot_time - timedelta(minutes=105),
                status="scheduled",
            ),
        ),
    )

    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["slot_id"] == slot_id
    assert names(payload)["spacing"] == "warn"
    # 105 minutes before the SLOT is 135 before the `dueAt` the publish path
    # will actually ask for. The number moved when the question was corrected
    # to be asked at the same instant the guard asks it.
    assert "135 minutes before this immutable slot" in detail(payload, "spacing")
    assert f"eligible channels: {CHANNELS[0]}" in detail(payload, "spacing")
    assert f"cadence-blocked channels: {CHANNELS[1]}" in detail(
        payload, "spacing"
    )
    minimum = timedelta(minutes=180)
    due_at = slot_time + timedelta(minutes=30)
    assert publisher.schedule_queries == [
        (CHANNELS, due_at - minimum, due_at + minimum)
    ]
    config = load_config(state)
    store = AutonomyStateStore(state / "autonomy.json", policy=config.policy)
    slot = next(
        item
        for item in store.snapshot()["plans"][DAY.isoformat()]["slots"]
        if item["slot_id"] == slot_id
    )
    assert slot["status"] == "planned"
    # One destination can honestly publish, so the slot is ready but partial.
    assert payload["result"] == "ready"
    assert payload["failures"] == []
    assert payload["warnings"] == ["spacing"]
    report = format_report(payload)
    assert report.splitlines()[0].endswith(": READY")
    assert "[ WARN ] spacing" in report
    assert "T-60 PREFLIGHT BLOCKED" not in report


def test_the_first_slot_of_tomorrow_still_gets_a_preflight(tmp_path, uploads_log):
    """22:51 and 00:45 are 114 minutes apart.

    Reading only today's plan would leave the first slot of every day as the
    one nobody checks — and it would still be unchecked at midnight, because
    the plan that names it does not exist yet.
    """

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests, schedule=EVERY_THREE_HOURS)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    config = load_config(state)
    from rf.autonomy import schedule_for_date

    # The start minute is deterministic per date, so only some days put their
    # first slot early enough for T-60 to fall on the day before. Find one
    # rather than assume today is one — the test is about the crossing, not
    # about any particular date.
    zone = ZoneInfo(config.policy.timezone_name)
    for offset in range(1, 40):
        tomorrow = DAY + timedelta(days=offset)
        first = schedule_for_date(tomorrow, config.policy)[0]
        when = first - timedelta(minutes=60)
        today = when.astimezone(zone).date()
        if today == tomorrow - timedelta(days=1):
            break
    else:  # pragma: no cover - the 00:30 window guarantees such a day exists
        pytest.fail("no day in range puts its first slot within an hour of midnight")

    payload = preflight(
        state, now=when, publisher_factory=publisher_factory(publisher)
    )

    assert payload["slot_id"] == f"{tomorrow.isoformat()}#1"
    # The topic is not chosen until the plan is built, and inventing one would
    # preflight a video nobody scheduled.
    assert payload["topic"] == ""
    assert names(payload)["metadata"] == "fail"


def test_the_preflight_claims_nothing_and_publishes_nothing(tmp_path, uploads_log):
    """The whole premise: it may be run on every tick without cost.

    A preflight that mutated a slot would be a second mechanism deciding what
    publishes, which is the failure mode `daily.sh`'s header exists to warn
    about.
    """

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    when, _ = sixty_minutes_before_a_slot(state)
    before = json.loads((state / "autonomy.json").read_text())

    for _ in range(3):
        preflight(state, now=when, publisher_factory=publisher_factory(publisher))

    assert json.loads((state / "autonomy.json").read_text()) == before
    assert not uploads_log.exists()
    assert not (state / "publication-journal.json").exists()


def test_a_day_with_no_plan_yet_is_read_not_built(tmp_path, uploads_log):
    """`ensure_daily_plan` WRITES: it picks a day's creators the first time
    anything asks for that day.

    Calling it here would make the preflight the thing that chooses what the
    channel posts, at whatever minute the band first reaches into a new day —
    and would quietly make "writes no state" false, which is the entire reason
    this is safe on every tick. The times come from the same deterministic
    generator instead, with no topic, because no topic has been chosen.
    """

    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests, schedule=EVERY_THREE_HOURS)
    reviewed_manifest(manifests)
    publisher = healthy_publisher(state)

    from rf.autonomy import schedule_for_date

    config = load_config(state)
    first = schedule_for_date(DAY, config.policy)[0]

    assert not (state / "autonomy.json").exists()
    payload = preflight(
        state,
        now=first - timedelta(minutes=60),
        publisher_factory=publisher_factory(publisher),
    )

    assert payload["slot_id"] == f"{DAY.isoformat()}#1"
    assert payload["topic"] == ""
    # The state file is still not there: nothing was planned to answer this.
    assert not (state / "autonomy.json").exists()
