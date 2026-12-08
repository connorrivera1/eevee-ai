"""T-60 production binds one exact artifact without spending the slot."""

from __future__ import annotations

import hashlib
import json
import sys
from datetime import date, datetime, time, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import autonomy_worker as worker_module
from rf.autonomy import AutonomyStateStore
from rf.autonomy_worker import (
    DEFAULT_BUFFER_ORGANIZATION_ID,
    default_config,
    load_config,
    prepare_upcoming,
    run_due,
    save_config,
    status,
)
from rf.buffer_mcp import BufferPostReceipt, BufferReadiness, BufferScheduledPost

NEW_YORK = ZoneInfo("America/New_York")
DAY = date(2026, 7, 25)
TOPIC = "Ranking Funniest Pranks Ever"
CHANNELS = ("youtube-channel", "tiktok-channel")


@pytest.fixture
def uploads_log(tmp_path, monkeypatch):
    path = tmp_path / "uploads.log"
    monkeypatch.setattr(worker_module, "UPLOADS_LOG_PATH", path)
    return path


@pytest.fixture
def owner_risk():
    from rf import config

    previous = config.PUBLISH_WITH_OWNER_ASSUMED_RISK

    def set_to(enabled: bool) -> None:
        config.PUBLISH_WITH_OWNER_ASSUMED_RISK = enabled

    try:
        yield set_to
    finally:
        config.PUBLISH_WITH_OWNER_ASSUMED_RISK = previous


def configured(state: Path, manifests: Path) -> None:
    payload = default_config()
    payload["buffer_channel_ids"] = list(CHANNELS)
    payload["topics"] = [TOPIC]
    payload["reviewed_manifest_dir"] = str(manifests)
    payload["hosted_media"] = {}
    save_config(state, payload)


def reviewed_manifest(directory: Path) -> Path:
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
                "topic": TOPIC,
                "reviewed_at": "2026-07-25T04:00:00Z",
                "reviewed_by": "human-test-reviewer",
                "review_policy": {"freshness_days": 365},
                "candidates": candidates,
            }
        )
    )
    return path


def target_slot(state: Path):
    config = load_config(state)
    store = AutonomyStateStore(state / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    return store, plan.slots[0]


class FakeProducer:
    def __init__(self, root: Path, *, video_bytes: bytes = b"reviewed-render"):
        self.root = root
        self.video_bytes = video_bytes
        self.calls: list[dict] = []

    def produce(self, **kwargs) -> Path:
        self.calls.append(kwargs)
        slug = f"prepared-{kwargs['slot_id'].replace('#', '-')}"
        stage = self.root / slug
        stage.mkdir(parents=True, exist_ok=True)
        video = stage / f"{slug}.mp4"
        video.write_bytes(self.video_bytes)
        video_sha256 = hashlib.sha256(self.video_bytes).hexdigest()
        (stage / "metadata.json").write_text(
            json.dumps(
                {
                    "schema_version": 2,
                    "slug": slug,
                    "topic": kwargs["topic"],
                    "video": video.name,
                    "video_sha256": video_sha256,
                    "status": "pending_approval",
                    "rights_blockers": [],
                    "source_rights": [
                        {
                            "id": f"source-{index}",
                            "url": f"https://media.example/source-{index}",
                            "rights_status": "licensed",
                        }
                        for index in range(1, 4)
                    ],
                    "metadata": {
                        "title": kwargs["topic"],
                        "description": "Licensed sources credited.",
                    },
                }
            )
        )
        return stage


class FakePrivateProducer:
    def __init__(self, root: Path, *, video_bytes: bytes = b"private-render"):
        self.root = root
        self.video_bytes = video_bytes
        self.calls: list[dict] = []

    def produce_private(self, **kwargs) -> Path:
        self.calls.append(kwargs)
        slug = f"private-{hashlib.sha256(self.video_bytes).hexdigest()[:8]}"
        stage = self.root / slug
        stage.mkdir(parents=True, exist_ok=True)
        video = stage / f"{slug}.mp4"
        video.write_bytes(self.video_bytes)
        video_sha256 = hashlib.sha256(self.video_bytes).hexdigest()
        blockers = [
            f"source-{index}: private_review_only" for index in range(1, 6)
        ]
        (stage / "metadata.json").write_text(
            json.dumps(
                {
                    "schema_version": 2,
                    "slug": slug,
                    "topic": kwargs["topic"],
                    "video": video.name,
                    "video_sha256": video_sha256,
                    "status": "rights_review_required",
                    "rights_blockers": blockers,
                    "source_rights": [
                        {
                            "id": f"source-{index}",
                            "url": f"https://media.example/private-{index}",
                            "rights_status": "private_review_only",
                        }
                        for index in range(1, 6)
                    ],
                    "metadata": {
                        "title": kwargs["topic"],
                        "description": "Owner-assumed-risk private draft.",
                    },
                }
            )
        )
        return stage


class FakeHoster:
    def __init__(self):
        self.calls: list[Path] = []

    def __call__(self, stage: Path):
        self.calls.append(Path(stage))
        video = next(Path(stage).glob("*.mp4"))
        digest = hashlib.sha256(video.read_bytes()).hexdigest()
        return f"https://media.example/{digest}.mp4", None


class FakePublisher:
    def __init__(self, *, on_verify=None):
        self.on_verify = on_verify
        self.connect_calls = 0
        self.verify_calls: list[tuple[str, str, int]] = []
        self.post_requests = []

    def connect(self) -> BufferReadiness:
        self.connect_calls += 1
        return BufferReadiness(
            account_id=DEFAULT_BUFFER_ORGANIZATION_ID,
            connected_channel_ids=CHANNELS,
            account_tool="account-read",
            channel_tool="channel-read",
            post_list_tool="post-list-read",
            publish_tool="post-create",
        )

    def scheduled_posts(
        self,
        *,
        channel_ids,
        due_at_start: datetime,
        due_at_end: datetime,
    ) -> tuple[BufferScheduledPost, ...]:
        return ()

    def verify_hosted_media(self, url: str, sha256: str, size: int) -> None:
        self.verify_calls.append((url, sha256, size))
        if self.on_verify is not None:
            self.on_verify()

    def schedule_video(self, request) -> BufferPostReceipt:
        self.post_requests.append(request)
        return BufferPostReceipt(
            remote_post_id=f"remote-{request.channel_id}",
            tool_name="post-create",
            account_id=DEFAULT_BUFFER_ORGANIZATION_ID,
            channel_id=request.channel_id,
            scheduled_for=request.scheduled_for.isoformat(),
            media_file=str(request.media_file),
            hosted_media_url=request.hosted_media_url,
            media_sha256=request.expected_sha256,
            caption_sha256=hashlib.sha256(request.caption.encode()).hexdigest(),
            authorization_id=request.authorization_id,
        )


def plan_slot_record(store: AutonomyStateStore, slot_id: str) -> dict:
    snapshot = store.snapshot()
    return next(
        slot
        for plan in snapshot["plans"].values()
        for slot in plan["slots"]
        if slot["slot_id"] == slot_id
    )


def test_t60_stages_and_hosts_once_without_claim_or_buffer(
    tmp_path, uploads_log, monkeypatch
):
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    store, slot = target_slot(state)
    producer = FakeProducer(tmp_path / "stages")
    hoster = FakeHoster()

    monkeypatch.setattr(
        worker_module,
        "_make_publisher",
        lambda *_args, **_kwargs: pytest.fail("T-60 opened Buffer"),
    )
    first = prepare_upcoming(
        state,
        now=slot.scheduled_for - timedelta(minutes=60),
        producer=producer,
        media_hoster=hoster,
    )
    retry = prepare_upcoming(
        state,
        now=slot.scheduled_for - timedelta(minutes=55),
        producer=producer,
        media_hoster=hoster,
    )

    assert first["result"] == "prepared"
    assert first["slot_id"] == slot.slot_id
    assert first["produced"] is True
    assert retry["result"] == "prepared"
    assert retry["produced"] is False
    assert retry["prepared_video_sha256"] == first["prepared_video_sha256"]
    assert len(producer.calls) == 1
    assert len(hoster.calls) == 1
    record = plan_slot_record(store, slot.slot_id)
    assert record["status"] == "planned"
    assert record["claim"] is None
    assert not uploads_log.exists()


def test_no_slot_and_blocked_hosting_never_claim_or_post(
    tmp_path, uploads_log, monkeypatch
):
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    store, slot = target_slot(state)
    producer = FakeProducer(tmp_path / "stages")

    monkeypatch.setattr(
        worker_module,
        "_make_publisher",
        lambda *_args, **_kwargs: pytest.fail("prepare opened Buffer"),
    )
    idle = prepare_upcoming(
        state,
        now=datetime.combine(DAY, time(3), tzinfo=NEW_YORK),
        producer=producer,
    )

    def failed_hoster(_stage):
        raise RuntimeError("host unavailable")

    blocked = prepare_upcoming(
        state,
        now=slot.scheduled_for - timedelta(minutes=60),
        producer=producer,
        media_hoster=failed_hoster,
    )

    assert idle["result"] == "idle"
    assert blocked["result"] == "blocked"
    assert blocked["blockers"][0].startswith("hosted_media_missing:")
    assert plan_slot_record(store, slot.slot_id)["status"] == "planned"
    assert plan_slot_record(store, slot.slot_id)["claim"] is None
    assert not uploads_log.exists()


def test_due_consumes_the_exact_t60_reviewed_artifact(tmp_path, uploads_log):
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    reviewed_manifest(manifests)
    _store, slot = target_slot(state)
    producer = FakeProducer(tmp_path / "stages")
    hoster = FakeHoster()

    prepared = prepare_upcoming(
        state,
        now=slot.scheduled_for - timedelta(minutes=60),
        producer=producer,
        media_hoster=hoster,
    )
    publisher = FakePublisher()
    posted = run_due(
        state,
        now=slot.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert posted["result"] == "posted"
    assert len(producer.calls) == 1
    assert len(publisher.post_requests) == len(CHANNELS)
    assert {
        request.expected_sha256 for request in publisher.post_requests
    } == {prepared["prepared_video_sha256"]}
@pytest.mark.parametrize("changed", ["topic", "manifest", "artifact"])
def test_changed_t60_binding_fails_before_claim_or_post(
    tmp_path, uploads_log, changed
):
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    configured(state, manifests)
    manifest = reviewed_manifest(manifests)
    store, slot = target_slot(state)
    producer = FakeProducer(tmp_path / "stages")
    hoster = FakeHoster()
    prepared = prepare_upcoming(
        state,
        now=slot.scheduled_for - timedelta(minutes=60),
        producer=producer,
        media_hoster=hoster,
    )

    if changed == "topic":
        registry_path = state / "prepared.json"
        registry = json.loads(registry_path.read_text())
        registry["slots"][slot.slot_id]["topic"] = "Different Creator"
        registry_path.write_text(json.dumps(registry))
    elif changed == "manifest":
        manifest.write_text(manifest.read_text() + "\n")
    else:
        Path(prepared["prepared_video"]).write_bytes(b"changed-after-t60")

    publisher = FakePublisher()
    result = run_due(
        state,
        now=slot.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "blocked"
    assert publisher.post_requests == []
    record = plan_slot_record(store, slot.slot_id)
    assert record["status"] == "planned"
    assert record["claim"] is None


def test_owner_risk_private_lane_prepares_once_and_due_consumes_it(
    tmp_path, uploads_log, owner_risk
):
    owner_risk(True)
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    manifests.mkdir()
    configured(state, manifests)
    store, slot = target_slot(state)
    producer = FakePrivateProducer(tmp_path / "private-stages")
    hoster = FakeHoster()

    prepared = prepare_upcoming(
        state,
        now=slot.scheduled_for - timedelta(minutes=60),
        private_producer=producer,
        media_hoster=hoster,
    )
    retry = prepare_upcoming(
        state,
        now=slot.scheduled_for - timedelta(minutes=55),
        private_producer=producer,
        media_hoster=hoster,
    )

    assert prepared["result"] == "prepared"
    assert prepared["source_mode"] == "automatic_metadata_gated_private"
    assert retry["produced"] is False
    assert len(producer.calls) == 1
    assert len(hoster.calls) == 1
    assert plan_slot_record(store, slot.slot_id)["claim"] is None

    publisher = FakePublisher()
    posted = run_due(
        state,
        now=slot.scheduled_for + timedelta(minutes=1),
        private_producer=producer,
        publisher_factory=lambda _config: publisher,
    )
    assert posted["result"] == "posted"
    assert len(producer.calls) == 1
    assert len(publisher.post_requests) == len(CHANNELS)
    assert {
        request.expected_sha256 for request in publisher.post_requests
    } == {prepared["prepared_video_sha256"]}
    registry = json.loads((state / "private-drafts.json").read_text())
    old_outcome = registry["slots"][slot.slot_id]["outcome_reason"]
    next_status = status(
        state,
        now=slot.scheduled_for + timedelta(minutes=2),
        publisher_factory=lambda _config: publisher,
    )
    assert old_outcome not in next_status["blockers"]
    assert all(
        not blocker.startswith("owner_assumed_risk_publish_blocked:")
        for blocker in next_status["blockers"]
    )


def test_private_sha_swap_after_host_verification_stays_unclaimed(
    tmp_path, uploads_log, owner_risk
):
    owner_risk(True)
    state = tmp_path / "state"
    state.mkdir()
    manifests = tmp_path / "manifests"
    manifests.mkdir()
    configured(state, manifests)
    store, slot = target_slot(state)
    producer = FakePrivateProducer(tmp_path / "private-stages")
    hoster = FakeHoster()
    prepare_upcoming(
        state,
        now=slot.scheduled_for - timedelta(minutes=60),
        private_producer=producer,
        media_hoster=hoster,
    )

    replacement = FakePrivateProducer(
        tmp_path / "replacement-stages",
        video_bytes=b"replacement-private-render",
    )

    def swap_registry_binding() -> None:
        stage = replacement.produce_private(
            topic=TOPIC,
            candidate_count=5,
            slot_id=slot.slot_id,
            now=slot.scheduled_for,
        )
        metadata = json.loads((stage / "metadata.json").read_text())
        registry_path = state / "private-drafts.json"
        registry = json.loads(registry_path.read_text())
        record = registry["slots"][slot.slot_id]
        record["stage_dir"] = str(stage.resolve())
        record["video_file"] = str((stage / metadata["video"]).resolve())
        record["video_sha256"] = metadata["video_sha256"]
        registry_path.write_text(json.dumps(registry))

    publisher = FakePublisher(on_verify=swap_registry_binding)
    result = run_due(
        state,
        now=slot.scheduled_for + timedelta(minutes=1),
        private_producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "blocked"
    assert result["blockers"][0].startswith("private_draft_changed:")
    assert publisher.post_requests == []
    record = plan_slot_record(store, slot.slot_id)
    assert record["status"] == "planned"
    assert record["claim"] is None


def test_daily_runs_prepare_as_reporting_only_before_run_due() -> None:
    body = (RANKFORGE_ROOT / "daily.sh").read_text()
    prepare_call = body.index('PREP_OUT="$(./rankforge autonomy prepare')
    due_call = body.index('RUN_OUT="$(./rankforge autonomy run-due', prepare_call)
    blocked_report = body.index("T-60 PREPARE BLOCKED", prepare_call)

    assert prepare_call < blocked_report < due_call
    assert "upcoming slot remains unclaimed and unposted" in body
    assert "RUN_OUT" not in body[prepare_call:due_call]


def test_daily_recognizes_a_retrying_slot_and_refuses_to_publish_it() -> None:
    """The fail-closed guard has to know the new result exists.

    `daily.sh` refuses to publish anything when `run-due` returns a result it
    does not recognize — correctly, that guard exists because two unscheduled
    videos reached the channel through a fall-through. But it means adding a
    result to the worker without adding it here turns every retry into
    "REFUSING TO PUBLISH: run-due reported no recognized result" in the tick
    log, which is safe and useless.

    A retrying slot must land where `failed` lands: nothing published. Its
    render is half-finished at best, and the publish at the bottom of the script
    picks up whatever is newest in `outbox` without asking whose it is.
    """
    body = (RANKFORGE_ROOT / "daily.sh").read_text()

    guard = body.index('if ! echo "$RUN_OUT" | grep -qE')
    recognized = body[guard : body.index("\n", guard)]
    assert "retrying" in recognized

    handler = body.index("""'"result": *"retrying"'""", guard)
    publish = body.index('echo "publishing $NEWEST"', guard)
    assert handler < publish
    assert "not publishing anything" in body[handler : handler + 400]
    # And it stops the script rather than falling through to the publish.
    assert "exit 0" in body[handler : publish]


def test_daily_logs_a_compact_run_due_result_before_interpreting_it() -> None:
    body = (RANKFORGE_ROOT / "daily.sh").read_text()

    capture = body.index('RUN_OUT="$(./rankforge autonomy run-due')
    summary = body.index('echo "RUN-DUE SUMMARY: $RUN_SUMMARY"', capture)
    result_guard = body.index(
        'if ! echo "$RUN_OUT" | grep -qE',
        summary,
    )
    summary_source = body[summary - 1_600 : summary]

    assert capture < summary < result_guard
    assert '"result",' in summary_source
    assert '"blockers",' in summary_source
    assert '"continuation_blockers",' in summary_source
    assert '"slots",' not in summary_source
