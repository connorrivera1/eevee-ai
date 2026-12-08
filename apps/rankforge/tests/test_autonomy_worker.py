from __future__ import annotations

import hashlib
import json
import stat
import sys
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path
from unittest import mock
from zoneinfo import ZoneInfo

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf.autonomy import AutonomyStateStore
from rf import autonomy_worker as worker_module
from rf.autonomy_worker import (
    DEFAULT_AUTOMATIC_CLIP_COUNT,
    DEFAULT_BUFFER_ORGANIZATION_ID,
    RankForgeDraftProducer,
    WorkerConfigurationError,
    default_config,
    load_config,
    run_due,
    save_config,
    status,
)
from rf.buffer_mcp import (
    BufferPostReceipt,
    BufferReadiness,
    BufferScheduledPost,
)
from rf.preflight import preflight

NEW_YORK = ZoneInfo("America/New_York")
DAY = date(2026, 7, 25)
TOPIC = "Ranking Funniest Pranks Ever"
CHANNELS = ("youtube-channel", "instagram-channel")


@pytest.fixture
def owner_risk():
    """Set `PUBLISH_WITH_OWNER_ASSUMED_RISK` for one test and put it back.

    The live default is ON (`rf/config.py`), so a test that does not say which
    side of the switch it describes is really describing whatever the owner last
    set — which is how the private-draft path came to be asserted as terminal
    while his switch said otherwise.
    """
    from rf import config

    previous = getattr(config, "PUBLISH_WITH_OWNER_ASSUMED_RISK", False)

    def set_to(enabled: bool) -> None:
        config.PUBLISH_WITH_OWNER_ASSUMED_RISK = enabled

    try:
        yield set_to
    finally:
        config.PUBLISH_WITH_OWNER_ASSUMED_RISK = previous


def reviewed_manifest(
    directory: Path,
    *,
    rights_status: str = "licensed",
) -> Path:
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / "reviewed-pranks.json"
    candidates = []
    for index in range(1, 4):
        source_url = f"https://media.example/source-{index}"
        candidates.append(
            {
                "url": source_url,
                "label": f"PRANK {index}",
                "curation_reason": "Human reviewer confirmed the payoff.",
                "humor_score": 8.5,
                "rights_status": rights_status,
                "rights_evidence": {
                    "rights_status": rights_status,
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


def configured(
    state_dir: Path,
    manifest_dir: Path,
    *,
    channels: tuple[str, ...] = CHANNELS,
    hosted_media: dict[str, str] | None = None,
    enabled: bool = True,
    exact_spacing_minutes: int | None = None,
):
    payload = default_config()
    payload["enabled"] = enabled
    payload["buffer_channel_ids"] = list(channels)
    payload["topics"] = [TOPIC]
    payload["reviewed_manifest_dir"] = str(manifest_dir)
    payload["hosted_media"] = hosted_media or {}
    if exact_spacing_minutes is not None:
        payload["schedule"]["minimum_spacing_minutes"] = exact_spacing_minutes
        payload["schedule"]["maximum_spacing_minutes"] = exact_spacing_minutes
    return save_config(state_dir, payload)


def first_due(state_dir: Path) -> datetime:
    config = load_config(state_dir)
    store = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=config.policy,
    )
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    return plan.slots[0].scheduled_for + timedelta(minutes=1)


class FakeProducer:
    def __init__(self, root: Path) -> None:
        self.root = root
        self.video_bytes = b"fresh-rights-cleared-ranking-render"
        self.video_sha256 = hashlib.sha256(self.video_bytes).hexdigest()
        self.calls: list[dict] = []

    def produce(self, **kwargs) -> Path:
        self.calls.append(kwargs)
        slug = f"prepared-{kwargs['slot_id'].replace('#', '-')}"
        stage = self.root / slug
        stage.mkdir(parents=True, exist_ok=True)
        video = stage / f"{slug}.mp4"
        video.write_bytes(self.video_bytes)
        rights = [
            {
                "id": f"source-{index}",
                "url": f"https://media.example/source-{index}",
                "rights_status": "licensed",
            }
            for index in range(1, 4)
        ]
        (stage / "metadata.json").write_text(
            json.dumps(
                {
                    "schema_version": 2,
                    "slug": slug,
                    "topic": kwargs["topic"],
                    "video": video.name,
                    "video_sha256": self.video_sha256,
                    "status": "pending_approval",
                    "rights_blockers": [],
                    "source_rights": rights,
                    "metadata": {
                        "title": "Ranking Funniest Pranks Ever",
                        "description": "Licensed sources credited.",
                    },
                }
            )
        )
        return stage


class FakePrivateProducer:
    def __init__(self, root: Path) -> None:
        self.root = root
        self.video_bytes = b"fresh-private-ranking-render"
        self.video_sha256 = hashlib.sha256(self.video_bytes).hexdigest()
        self.calls: list[dict] = []

    def produce_private(self, **kwargs) -> Path:
        self.calls.append(kwargs)
        slug = f"private-{kwargs['slot_id'].replace('#', '-')}"
        stage = self.root / slug
        stage.mkdir(parents=True, exist_ok=True)
        video = stage / f"{slug}.mp4"
        video.write_bytes(self.video_bytes)
        rights = [
            {
                "id": f"fresh-source-{index}",
                "url": f"https://media.example/fresh-source-{index}",
                "rights_status": "private_review_only",
            }
            for index in range(1, kwargs["candidate_count"] + 1)
        ]
        (stage / "metadata.json").write_text(
            json.dumps(
                {
                    "schema_version": 2,
                    "slug": slug,
                    "topic": kwargs["topic"],
                    "video": video.name,
                    "video_sha256": self.video_sha256,
                    "status": "rights_review_required",
                    "rights_blockers": [
                        f"fresh-source-{index}: private_review_only"
                        for index in range(1, kwargs["candidate_count"] + 1)
                    ],
                    "source_rights": rights,
                    "metadata": {
                        "title": kwargs["topic"],
                        "description": "Private draft for rights review.",
                    },
                }
            )
        )
        return stage


class FakePublisher:
    def __init__(
        self,
        *,
        organization_id: str = DEFAULT_BUFFER_ORGANIZATION_ID,
        channel_ids: tuple[str, ...] = CHANNELS,
        fail_verify: bool = False,
        fail_post_number: int | None = None,
        duplicate_remote_ids: bool = False,
        remote_posts: tuple[BufferScheduledPost, ...] = (),
        remote_schedule_error: Exception | None = None,
    ) -> None:
        self.organization_id = organization_id
        self.channel_ids = channel_ids
        self.fail_verify = fail_verify
        self.fail_post_number = fail_post_number
        self.duplicate_remote_ids = duplicate_remote_ids
        self.remote_posts = remote_posts
        self.remote_schedule_error = remote_schedule_error
        self.connect_calls = 0
        self.remote_schedule_calls = 0
        self.remote_schedule_queries = []
        self.verify_calls: list[tuple[str, str, int]] = []
        self.post_requests = []

    def connect(self) -> BufferReadiness:
        self.connect_calls += 1
        return BufferReadiness(
            account_id=self.organization_id,
            connected_channel_ids=self.channel_ids,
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
        self.remote_schedule_calls += 1
        self.remote_schedule_queries.append(
            (tuple(channel_ids), due_at_start, due_at_end)
        )
        if self.remote_schedule_error is not None:
            raise self.remote_schedule_error
        return self.remote_posts

    def verify_hosted_media(
        self,
        media_url: str,
        sha256: str,
        size: int,
    ) -> None:
        self.verify_calls.append((media_url, sha256, size))
        if self.fail_verify:
            raise RuntimeError("hosted bytes do not match staged SHA-256")

    def schedule_video(self, request) -> BufferPostReceipt:
        self.post_requests.append(request)
        post_number = len(self.post_requests)
        if self.fail_post_number == post_number:
            raise RuntimeError("remote outcome unknown after transport reset")
        remote_id = (
            "duplicate-remote-id"
            if self.duplicate_remote_ids
            else f"remote-{request.channel_id}"
        )
        return BufferPostReceipt(
            remote_post_id=remote_id,
            tool_name="post-create",
            account_id=self.organization_id,
            channel_id=request.channel_id,
            scheduled_for=request.scheduled_for.isoformat(),
            media_file=str(request.media_file),
            hosted_media_url=request.hosted_media_url,
            media_sha256=request.expected_sha256,
            caption_sha256=hashlib.sha256(request.caption.encode()).hexdigest(),
            authorization_id=request.authorization_id,
        )


class FifoPublisher(FakePublisher):
    """A restart-safe fake whose receipt ID is bound to authorization."""

    def __init__(self, *, fail_authorization: str | None = None, **kwargs) -> None:
        super().__init__(**kwargs)
        self.fail_authorization = fail_authorization

    def schedule_video(self, request) -> BufferPostReceipt:
        self.post_requests.append(request)
        if request.authorization_id == self.fail_authorization:
            raise RuntimeError("remote outcome unknown after transport reset")
        remote_id = "remote-" + hashlib.sha256(
            request.authorization_id.encode()
        ).hexdigest()[:20]
        return BufferPostReceipt(
            remote_post_id=remote_id,
            tool_name="post-create",
            account_id=self.organization_id,
            channel_id=request.channel_id,
            scheduled_for=request.scheduled_for.isoformat(),
            media_file=str(request.media_file),
            hosted_media_url=request.hosted_media_url,
            media_sha256=request.expected_sha256,
            caption_sha256=hashlib.sha256(request.caption.encode()).hexdigest(),
            authorization_id=request.authorization_id,
        )


def configured_eight_slot_fifo(
    state_dir: Path,
    manifest_dir: Path,
    producer: FakeProducer,
) -> None:
    payload = default_config()
    payload["buffer_channel_ids"] = list(CHANNELS)
    payload["topics"] = [TOPIC]
    payload["reviewed_manifest_dir"] = str(manifest_dir)
    payload["hosted_media"] = {
        producer.video_sha256: "https://cdn.example/ranking.mp4"
    }
    payload["schedule"].update(
        {
            "window_start": "00:00",
            "window_end": "23:59",
            "minimum_posts": 8,
            "maximum_posts": 8,
            "minimum_spacing_minutes": 180,
            "maximum_spacing_minutes": 180,
        }
    )
    save_config(state_dir, payload)


def test_default_config_is_enabled_non_secret_and_written_atomically_0600(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"

    config = load_config(state_dir)
    payload = json.loads((state_dir / "config.json").read_text())

    assert config.enabled is True
    assert config.buffer_organization_id == DEFAULT_BUFFER_ORGANIZATION_ID
    assert config.buffer_channel_ids == ()
    assert config.policy.timezone_name == "America/New_York"
    assert payload["hosted_media"] == {}
    assert all(
        forbidden not in json.dumps(payload).casefold()
        for forbidden in ("api_key", "access_token", "secret")
    )
    assert stat.S_IMODE((state_dir / "config.json").stat().st_mode) == 0o600


def test_config_rejects_secret_or_unknown_fields_and_preserves_last_write(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    reviewed_manifest(tmp_path / "manifests")
    configured(state_dir, tmp_path / "manifests")
    original = (state_dir / "config.json").read_bytes()
    unsafe = default_config()
    unsafe["buffer_api_key"] = "must-never-be-stored"

    with pytest.raises(WorkerConfigurationError, match="unexpected fields"):
        save_config(state_dir, unsafe)

    valid = default_config()
    with (
        mock.patch(
            "rf.autonomy_worker.os.replace",
            side_effect=OSError("simulated interrupted replace"),
        ),
        pytest.raises(WorkerConfigurationError, match="atomically write"),
    ):
        save_config(state_dir, valid)

    assert (state_dir / "config.json").read_bytes() == original
    assert not list(state_dir.glob(".config.json.*.tmp"))


def test_status_creates_plan_but_never_claims_or_connects_without_channels(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    configured(state_dir, manifest_dir, channels=())
    factory_calls = []

    report = status(
        state_dir,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
        publisher_factory=lambda config: factory_calls.append(config),
    )

    assert report["topic"] == TOPIC
    assert len(report["slots"]) in {2, 3}
    assert any(
        blocker.startswith("buffer_channels_missing:") for blocker in report["blockers"]
    )
    assert factory_calls == []
    snapshot = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=load_config(state_dir).policy,
    ).snapshot()
    assert all(
        slot["status"] == "planned"
        for slot in snapshot["plans"][DAY.isoformat()]["slots"]
    )


def test_status_reports_a_cached_cooldown_without_constructing_buffer(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A read-only status report must work when no credential is available.

    The cached penalty is already the authoritative answer.  Constructing the
    adapter merely to discover it needs a secret is both incorrect and defeats
    the cooldown's no-Buffer-call guarantee.
    """
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    configured(state_dir, manifest_dir)
    until = datetime.now(timezone.utc) + timedelta(hours=1)
    (state_dir / "buffer-cooldown.json").write_text(json.dumps({
        "schema_version": 1,
        "until": until.isoformat(),
        "observed_at": datetime.now(timezone.utc).isoformat(),
        "reason": "429 test cooldown",
    }))

    monkeypatch.setattr(
        worker_module,
        "_make_publisher",
        lambda *_args: (_ for _ in ()).throw(
            AssertionError("status constructed Buffer during a cooldown")
        ),
    )

    report = status(state_dir)

    assert any(
        blocker.startswith("buffer_cooling_down:")
        for blocker in report["blockers"]
    )


def test_status_reads_an_existing_plan_without_an_exclusive_lock(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    config = configured(state_dir, manifest_dir, channels=())
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    instant = datetime.combine(DAY, time(8), tzinfo=NEW_YORK)
    expected = store.ensure_daily_plan(config.topics, now=instant)

    with mock.patch.object(
        AutonomyStateStore,
        "_exclusive_lock",
        side_effect=AssertionError("status must not take an exclusive lock"),
    ):
        report = status(state_dir, now=instant)

    assert report["topic"] == expected.topic
    assert {slot["slot_id"] for slot in report["slots"]} == {
        slot.slot_id for slot in expected.slots
    }


def test_run_due_before_the_first_slot_is_idle_without_touching_buffer(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    config = configured(state_dir, manifest_dir)
    store = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=config.policy,
    )
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    publisher = FakePublisher()

    report = run_due(
        state_dir,
        now=plan.slots[0].scheduled_for - timedelta(minutes=1),
        producer=FakeProducer(tmp_path / "stages"),
        publisher_factory=lambda _config: publisher,
    )

    assert report["result"] == "idle"
    assert report["topic"] == plan.topic
    assert report["post_calls"] == 0
    assert all(slot["status"] == "planned" for slot in report["slots"])
    assert publisher.connect_calls == 0
    assert publisher.remote_schedule_calls == 0
    assert publisher.post_requests == []


def test_unpublishable_manifest_blocks_before_download_or_buffer(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir, rights_status="private_review_only")
    configured(state_dir, manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    publisher = FakePublisher()

    report = run_due(
        state_dir,
        now=first_due(state_dir),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert report["result"] == "blocked"
    assert report["slot_status"] == "planned"
    assert report["blockers"][0].startswith("source_rights_not_publishable:")
    assert producer.calls == []
    assert publisher.connect_calls == 0
    assert publisher.post_requests == []


def test_missing_reviewed_manifest_stages_one_terminal_private_draft(
    tmp_path: Path,
    owner_risk,
) -> None:
    # Terminal *with the owner's switch off*, which is the state this described
    # when it was written. It read as unconditional only because nothing
    # consulted the switch; `test_owner_assumed_risk_carries_a_private_draft_
    # to_the_publisher` below pins the other side.
    owner_risk(False)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    configured(state_dir, manifest_dir, hosted_media={})
    reviewed_producer = FakeProducer(tmp_path / "reviewed-stages")
    private_producer = FakePrivateProducer(tmp_path / "private-stages")
    publisher = FakePublisher()
    due = first_due(state_dir)

    result = run_due(
        state_dir,
        now=due,
        producer=reviewed_producer,
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "blocked"
    assert result["slot_status"] == "blocked"
    assert result["source_mode"] == "automatic_metadata_gated_private"
    assert result["prepared_video_sha256"] == private_producer.video_sha256
    assert result["prepared_source_count"] == DEFAULT_AUTOMATIC_CLIP_COUNT
    assert result["automatic_retry"] is False
    assert result["post_calls"] == 0
    assert result["reason"].startswith("rights_review_required:")
    assert result["reviewed_manifest_blocker"].startswith(
        "reviewed_manifest_missing:"
    )
    assert len(private_producer.calls) == 1
    assert private_producer.calls[0]["candidate_count"] == DEFAULT_AUTOMATIC_CLIP_COUNT
    assert reviewed_producer.calls == []
    assert publisher.connect_calls == 0
    assert publisher.post_requests == []

    replay = run_due(
        state_dir,
        now=due + timedelta(minutes=1),
        producer=reviewed_producer,
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )
    assert replay["result"] == "idle"
    assert len(private_producer.calls) == 1
    assert publisher.connect_calls == 0

    worker_status = status(
        state_dir,
        now=due + timedelta(minutes=1),
        publisher_factory=lambda _config: publisher,
    )
    assert worker_status["private_drafts"] == [
        {
            "slot_id": result["slot_id"],
            "source_mode": "automatic_metadata_gated_private",
            "stage_dir": result["prepared_stage"],
            "video_file": result["prepared_video"],
            "video_sha256": private_producer.video_sha256,
            "source_count": DEFAULT_AUTOMATIC_CLIP_COUNT,
            "rights_blockers": result["rights_blockers"],
            "reviewed_manifest_blocker": result[
                "reviewed_manifest_blocker"
            ],
            "outcome_reason": result["reason"],
            "created_at": mock.ANY,
        }
    ]
    assert publisher.connect_calls == 0
    receipt = json.loads((state_dir / "private-drafts.json").read_text())
    saved = receipt["slots"][result["slot_id"]]
    assert saved["video_file"] == result["prepared_video"]
    assert saved["video_sha256"] == private_producer.video_sha256
    assert stat.S_IMODE((state_dir / "private-drafts.json").stat().st_mode) == 0o600
    snapshot = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=load_config(state_dir).policy,
    ).snapshot()
    assert snapshot["plans"][DAY.isoformat()]["slots"][0]["status"] == "blocked"


def test_unpublishable_reviewed_manifest_uses_private_path_without_buffer(
    tmp_path: Path,
    owner_risk,
) -> None:
    # "without Buffer" is a property of the switch being off, not of the path.
    owner_risk(False)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir, rights_status="private_review_only")
    configured(state_dir, manifest_dir)
    private_producer = FakePrivateProducer(tmp_path / "private-stages")
    publisher = FakePublisher()

    result = run_due(
        state_dir,
        now=first_due(state_dir),
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "blocked"
    assert result["slot_status"] == "blocked"
    assert result["reviewed_manifest_blocker"].startswith(
        "source_rights_not_publishable:"
    )
    assert result["prepared_video_sha256"] == private_producer.video_sha256
    assert publisher.connect_calls == 0
    assert publisher.verify_calls == []
    assert publisher.post_requests == []


def test_rankforge_private_producer_forces_discovery_to_private_review_only(
    tmp_path: Path,
) -> None:
    projects_dir = tmp_path / "projects"
    projects_dir.mkdir()
    captured: dict[str, object] = {}

    def fake_source(project_dir, topic, count, query_extra=""):
        captured["source_call"] = (project_dir, topic, count, query_extra)
        records = [
            {
                "id": f"clip-{index}",
                "file": f"{index:02d}_clip.mp4",
                "url": f"https://media.example/clip-{index}",
                "channel": f"Creator {index}",
                "license": "Creative Commons Attribution",
            }
            for index in range(1, 6)
        ]
        (project_dir / "clips.json").write_text(json.dumps(records))
        return records

    def fake_edit(project_dir):
        records = json.loads((project_dir / "clips.json").read_text())
        captured["records_at_edit"] = records
        return project_dir / "final" / "unused.mp4"

    def fake_publish(project_dir):
        records = json.loads((project_dir / "clips.json").read_text())
        slug = project_dir.name
        stage = tmp_path / "outbox" / slug
        stage.mkdir(parents=True)
        video = stage / f"{slug}.mp4"
        video.write_bytes(b"private-video")
        video_sha = hashlib.sha256(video.read_bytes()).hexdigest()
        rights = [
            {
                "id": record["id"],
                "url": record["url"],
                "rights_status": record["rights_status"],
            }
            for record in records
        ]
        (stage / "metadata.json").write_text(
            json.dumps(
                {
                    "slug": slug,
                    "topic": TOPIC,
                    "video": video.name,
                    "video_sha256": video_sha,
                    "status": "rights_review_required",
                    "rights_blockers": [
                        f"{record['id']}: private_review_only"
                        for record in records
                    ],
                    "source_rights": rights,
                }
            )
        )
        return stage

    with (
        mock.patch.object(worker_module, "PROJECTS_DIR", projects_dir),
        mock.patch.object(worker_module, "ensure_dirs"),
        mock.patch("rf.sourcing.source_clips", side_effect=fake_source),
        mock.patch("rf.editing.edit_project", side_effect=fake_edit),
        mock.patch("rf.publish.publish_project", side_effect=fake_publish),
    ):
        stage = RankForgeDraftProducer().produce_private(
            topic=TOPIC,
            candidate_count=DEFAULT_AUTOMATIC_CLIP_COUNT,
            slot_id="2026-07-25#1",
            now=datetime(2026, 7, 25, 14, tzinfo=timezone.utc),
        )

    assert stage.is_dir()
    assert captured["source_call"][2:] == (
        DEFAULT_AUTOMATIC_CLIP_COUNT,
        "funny viral recent creator clip",
    )
    records = captured["records_at_edit"]
    assert all(
        record["rights_status"] == "private_review_only"
        and record["private_review_only"] is True
        and record["publishable"] is False
        and record["rights_evidence"] is None
        and record["discovered_license"] == "Creative Commons Attribution"
        for record in records
    )


def test_publishable_label_without_bound_rights_evidence_is_rejected(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_path = reviewed_manifest(manifest_dir)
    payload = json.loads(manifest_path.read_text())
    del payload["candidates"][0]["rights_evidence"]
    manifest_path.write_text(json.dumps(payload))
    configured(state_dir, manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    publisher = FakePublisher()

    result = run_due(
        state_dir,
        now=first_due(state_dir),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "blocked"
    assert result["blockers"][0].startswith("source_rights_evidence_missing:")
    assert producer.calls == []
    assert publisher.post_requests == []


def test_owner_assumed_risk_carries_a_private_draft_to_the_publisher(
    tmp_path: Path,
    owner_risk,
) -> None:
    """The switch he set, finally reaching Buffer.

    `PUBLISH_WITH_OWNER_ASSUMED_RISK` was threaded into the artifact validator
    and no further: `_private_rights_review_reason` then ran unconditionally, so
    a validated draft was blocked in exactly the same words whether the switch
    was on or off. `autonomy.json` recorded 0 posted on 2026-08-03, 08-04 and
    08-05 with the switch on the whole time.

    What must NOT change is the record: the post still carries
    `private_review_only`, because the owner accepted the exposure — he did not
    clear the licence, and rewriting the status would destroy the answer to
    "whose clip" when a claim arrives.
    """
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    private_producer = FakePrivateProducer(tmp_path / "private-stages")
    configured(
        state_dir,
        manifest_dir,
        hosted_media={
            private_producer.video_sha256: "https://cdn.example/private.mp4"
        },
    )
    publisher = FakePublisher()

    result = run_due(
        state_dir,
        now=first_due(state_dir),
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "posted"
    assert result["slot_status"] == "posted"
    assert result["post_calls"] == 2
    assert result["video_sha256"] == private_producer.video_sha256
    assert [request.channel_id for request in publisher.post_requests] == list(
        CHANNELS
    )
    assert all(
        request.expected_sha256 == private_producer.video_sha256
        and request.hosted_media_url == "https://cdn.example/private.mp4"
        and request.caption.startswith(TOPIC)
        and set(request.source_rights) == {"private_review_only"}
        for request in publisher.post_requests
    )
    assert publisher.verify_calls[0][0] == "https://cdn.example/private.mp4"
    journal = json.loads((state_dir / "publication-journal.json").read_text())
    attempt = next(iter(journal["attempts"].values()))
    assert attempt["status"] == "posted"
    assert attempt["media_sha256"] == private_producer.video_sha256
    assert attempt["manifest_sha256"] == "owner_assumed_risk:no_reviewed_manifest"
    snapshot = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=load_config(state_dir).policy,
    ).snapshot()
    assert snapshot["plans"][DAY.isoformat()]["slots"][0]["status"] == "posted"
def test_owner_risk_status_checks_buffer_without_a_reviewed_manifest(
    tmp_path: Path,
    owner_risk,
) -> None:
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    configured(state_dir, manifest_dir)
    publisher = FakePublisher()

    report = status(
        state_dir,
        now=first_due(state_dir) - timedelta(hours=1),
        publisher_factory=lambda _config: publisher,
    )

    assert publisher.connect_calls == 1
    assert publisher.post_requests == []
    assert not any(
        blocker.startswith("buffer_not_ready:")
        or blocker.startswith("buffer_channels_missing:")
        for blocker in report["blockers"]
    )


def test_owner_risk_status_reports_missing_channels_and_bad_buffer_auth(
    tmp_path: Path,
    owner_risk,
) -> None:
    owner_risk(True)
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()

    missing_state = tmp_path / "missing"
    configured(missing_state, manifest_dir, channels=())
    missing = status(missing_state, now=first_due(missing_state))
    assert any(
        blocker.startswith("buffer_channels_missing:")
        for blocker in missing["blockers"]
    )

    bad_state = tmp_path / "bad"
    configured(bad_state, manifest_dir)

    class BadPublisher(FakePublisher):
        def connect(self):
            self.connect_calls += 1
            raise RuntimeError("authentication rejected")

    publisher = BadPublisher()
    bad = status(
        bad_state,
        now=first_due(bad_state),
        publisher_factory=lambda _config: publisher,
    )
    assert publisher.connect_calls == 1
    assert any(
        blocker.startswith("buffer_not_ready: authentication rejected")
        for blocker in bad["blockers"]
    )
    assert publisher.post_requests == []


def test_the_last_rights_gate_now_honours_the_owners_switch() -> None:
    """The gate after this one, and the owner's decision about it.

    `_BufferPublisher` is a thin wrapper; the real refusal is in
    `BufferMcpAdapter._validate_request`, which blocked any source right outside
    `buffer_mcp._PUBLISHABLE_RIGHTS`. `private_review_only` is outside it, so a
    draft could clear every earlier check with the switch on and still be
    refused by the adapter that actually talks to Buffer.

    This test used to assert that gate stays shut. The owner opened it, in
    these words: "This 'rights review' thing has got to go, it keeps stopping
    the agents from publishing a video [...] You're not going to get
    copyrighted by clipping popular streamers and ranking them. In fact, they
    encourage it."

    `private_review_only` is still outside `_PUBLISHABLE_RIGHTS` — the
    CLASSIFICATION is unchanged and the record of what each clip is stays
    intact. What changed is only whether that classification stops a post.
    """
    from rf import buffer_mcp

    assert "private_review_only" not in buffer_mcp._PUBLISHABLE_RIGHTS
    assert "owner_assumed_risk" in Path(buffer_mcp.__file__).read_text()


def test_without_owner_assumed_risk_the_same_draft_still_blocks(
    tmp_path: Path,
    owner_risk,
) -> None:
    """The default, and the thing the switch must stay easy to flip back to."""

    owner_risk(False)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    private_producer = FakePrivateProducer(tmp_path / "private-stages")
    configured(
        state_dir,
        manifest_dir,
        hosted_media={
            private_producer.video_sha256: "https://cdn.example/private.mp4"
        },
    )
    publisher = FakePublisher()

    result = run_due(
        state_dir,
        now=first_due(state_dir),
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "blocked"
    assert result["slot_status"] == "blocked"
    assert result["reason"].startswith("rights_review_required:")
    assert result["post_calls"] == 0
    assert publisher.connect_calls == 0
    assert publisher.verify_calls == []
    assert publisher.post_requests == []
    assert not (state_dir / "publication-journal.json").exists()


def test_owner_assumed_risk_without_hosted_media_blocks_and_keeps_the_draft(
    tmp_path: Path,
    owner_risk,
) -> None:
    """The gate immediately behind the rights one, named honestly.

    Nothing fills `config.hosted_media` — no code path uploads a render or
    computes a URL for one — so this is what the switch actually hits on his
    machine today. It must not be reported as a rights review he never needs to
    do, and the staged render must survive the claim rather than vanish with it.
    """

    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    configured(state_dir, manifest_dir, hosted_media={})
    private_producer = FakePrivateProducer(tmp_path / "private-stages")
    publisher = FakePublisher()

    result = run_due(
        state_dir,
        now=first_due(state_dir),
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "blocked"
    assert result["slot_status"] == "blocked"
    assert result["reason"].startswith(
        "owner_assumed_risk_publish_blocked: hosted_media_missing:"
    )
    assert result["prepared_video_sha256"] == private_producer.video_sha256
    assert publisher.post_requests == []
    assert not (state_dir / "publication-journal.json").exists()
    receipt = json.loads((state_dir / "private-drafts.json").read_text())
    assert receipt["slots"][result["slot_id"]]["outcome_reason"] == result["reason"]


def test_owner_assumed_risk_with_a_media_hoster_hosts_and_posts_in_one_tick(
    tmp_path: Path,
    owner_risk,
) -> None:
    """A `media_hoster` closes the gap the test above documents.

    `cmd_autonomy_run_due` is the one live entrypoint that passes a real one
    (`rf.deliver.host_media`); this proves the wiring end to end with a fake
    one instead of touching the real GitHub-CDN push. Nothing about the
    rights gate, the Buffer gate, or any other check moves — only the one
    gate that had no filler before now has one, on the very first attempt for
    this slot.
    """

    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    configured(state_dir, manifest_dir, hosted_media={})
    private_producer = FakePrivateProducer(tmp_path / "private-stages")
    publisher = FakePublisher()
    hoster_calls: list[Path] = []

    def fake_hoster(stage_dir: Path) -> tuple[str, str]:
        hoster_calls.append(stage_dir)
        return "https://cdn.example/auto-hosted.mp4", "https://cdn.example/auto-thumb.jpg"

    result = run_due(
        state_dir,
        now=first_due(state_dir),
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
        media_hoster=fake_hoster,
    )

    assert len(hoster_calls) == 1
    expected_slug = f"private-{result['slot_id'].replace('#', '-')}"
    assert hoster_calls[0] == private_producer.root / expected_slug
    assert result["result"] == "posted"
    assert result["slot_status"] == "posted"
    assert result["video_sha256"] == private_producer.video_sha256
    assert all(
        request.hosted_media_url == "https://cdn.example/auto-hosted.mp4"
        for request in publisher.post_requests
    )
    saved = load_config(state_dir)
    assert saved.hosted_media[private_producer.video_sha256] == (
        "https://cdn.example/auto-hosted.mp4"
    )


def test_missing_host_mapping_prepares_once_then_exact_mapping_cross_posts(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(state_dir, manifest_dir)
    due = first_due(state_dir)
    publisher = FakePublisher()

    blocked = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert blocked["result"] == "blocked"
    assert blocked["slot_status"] == "planned"
    assert blocked["prepared_video_sha256"] == producer.video_sha256
    assert blocked["blockers"][0].startswith("hosted_media_missing:")
    assert len(producer.calls) == 1
    assert publisher.post_requests == []

    payload = load_config(state_dir).to_payload()
    payload["hosted_media"] = {producer.video_sha256: "https://cdn.example/ranking.mp4"}
    save_config(state_dir, payload)

    ready = status(
        state_dir,
        now=due,
        publisher_factory=lambda _config: publisher,
    )
    assert ready["ready"] is True
    assert publisher.post_requests == []

    posted = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert posted["result"] == "posted"
    assert posted["post_calls"] == 2
    assert posted["remote_posts"] == {
        "youtube-channel": "remote-youtube-channel",
        "instagram-channel": "remote-instagram-channel",
    }
    assert posted["publication_id"].startswith("buffer-multi:v1:")
    assert len(posted["publication_id"]) <= 512
    assert len(producer.calls) == 1
    assert [request.channel_id for request in publisher.post_requests] == list(CHANNELS)
    assert all(
        request.expected_sha256 == producer.video_sha256
        for request in publisher.post_requests
    )
    state = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=load_config(state_dir).policy,
    ).snapshot()
    first_slot = state["plans"][DAY.isoformat()]["slots"][0]
    first_scheduled = datetime.fromisoformat(first_slot["scheduled_for"])
    assert (
        publisher.post_requests[0].scheduled_for
        - first_scheduled.astimezone(timezone.utc)
    ) == timedelta(minutes=30)
    journal = json.loads((state_dir / "publication-journal.json").read_text())
    attempt = next(iter(journal["attempts"].values()))
    assert attempt["status"] == "posted"
    assert attempt["media_sha256"] == producer.video_sha256
    assert {
        channel: record["status"] for channel, record in attempt["channels"].items()
    } == {
        "youtube-channel": "confirmed",
        "instagram-channel": "confirmed",
    }


def test_reviewed_manifest_path_with_a_media_hoster_hosts_and_posts_in_one_tick(
    tmp_path: Path,
) -> None:
    """The reviewed-manifest counterpart of the owner-assumed-risk hoster test.

    The test above this shows the same gap resolved by hand across two
    `run_due` calls with a manual config edit in between. A `media_hoster`
    does that automatically, in the one call `cmd_autonomy_run_due` actually
    makes each tick.
    """

    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(state_dir, manifest_dir)
    due = first_due(state_dir)
    publisher = FakePublisher()
    hoster_calls: list[Path] = []

    def fake_hoster(stage_dir: Path) -> tuple[str, str]:
        hoster_calls.append(stage_dir)
        return "https://cdn.example/auto-hosted.mp4", "https://cdn.example/auto-thumb.jpg"

    posted = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
        media_hoster=fake_hoster,
    )

    assert len(hoster_calls) == 1
    assert posted["result"] == "posted"
    assert posted["post_calls"] == 2
    assert len(producer.calls) == 1
    assert all(
        request.hosted_media_url == "https://cdn.example/auto-hosted.mp4"
        for request in publisher.post_requests
    )
    saved = load_config(state_dir)
    assert saved.hosted_media[producer.video_sha256] == (
        "https://cdn.example/auto-hosted.mp4"
    )


def test_hosted_byte_verification_failure_leaves_slot_planned(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(
        state_dir,
        manifest_dir,
        hosted_media={producer.video_sha256: "https://cdn.example/ranking.mp4"},
    )
    publisher = FakePublisher(fail_verify=True)

    report = run_due(
        state_dir,
        now=first_due(state_dir),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert report["result"] == "blocked"
    assert report["slot_status"] == "planned"
    assert report["blockers"][0].startswith("hosted_media_not_ready:")
    assert publisher.post_requests == []


def test_partial_remote_result_is_terminal_and_never_retried(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(
        state_dir,
        manifest_dir,
        hosted_media={producer.video_sha256: "https://cdn.example/ranking.mp4"},
    )
    due = first_due(state_dir)
    publisher = FakePublisher(fail_post_number=2)

    failed = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert failed["result"] == "failed"
    assert failed["slot_status"] == "failed"
    assert failed["automatic_retry"] is False
    assert failed["confirmed_remote_posts"] == {
        "youtube-channel": "remote-youtube-channel"
    }
    assert len(publisher.post_requests) == 2
    journal = json.loads((state_dir / "publication-journal.json").read_text())
    attempt = next(iter(journal["attempts"].values()))
    assert attempt["status"] == "failed"
    assert attempt["media_sha256"] == producer.video_sha256
    assert attempt["channels"]["youtube-channel"]["status"] == "confirmed"
    assert attempt["channels"]["instagram-channel"]["status"] == "uncertain"

    replay = run_due(
        state_dir,
        now=due + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert replay["result"] == "idle"
    assert len(publisher.post_requests) == 2
    state = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=load_config(state_dir).policy,
    ).snapshot()
    assert state["plans"][DAY.isoformat()]["slots"][0]["status"] == "failed"


def test_confirmed_channel_is_never_replayed_when_next_fails_and_third_is_blocked(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    channels = ("youtube-channel", "tiktok-channel", "instagram-channel")
    configured(
        state_dir,
        manifest_dir,
        channels=channels,
        hosted_media={producer.video_sha256: "https://cdn.example/ranking.mp4"},
        exact_spacing_minutes=180,
    )
    due = first_due(state_dir)
    slot_time = due - timedelta(minutes=1)
    publisher = FakePublisher(
        channel_ids=channels,
        fail_post_number=2,
        remote_posts=(
            BufferScheduledPost(
                remote_post_id="remote-instagram-conflict",
                channel_id=channels[2],
                due_at=slot_time - timedelta(minutes=30),
                status="sent",
            ),
        ),
    )

    failed = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert failed["result"] == "failed"
    assert failed["confirmed_remote_posts"] == {
        channels[0]: f"remote-{channels[0]}"
    }
    assert [request.channel_id for request in publisher.post_requests] == [
        channels[0],
        channels[1],
    ]
    journal = json.loads((state_dir / "publication-journal.json").read_text())
    attempt = next(iter(journal["attempts"].values()))
    assert attempt["channels"][channels[0]]["status"] == "confirmed"
    assert attempt["channels"][channels[1]]["status"] == "uncertain"
    assert attempt["channels"][channels[2]]["status"] == "cadence_blocked"

    replay = run_due(
        state_dir,
        now=due + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert replay["result"] == "idle"
    assert len(publisher.post_requests) == 2


def test_cadence_blocked_channel_resumes_exact_fifo_item_without_duplicate(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured_eight_slot_fifo(state_dir, manifest_dir, producer)
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(0), tzinfo=NEW_YORK),
    )
    first, second = plan.slots[:2]
    first_publisher = FifoPublisher(
        remote_posts=(
            BufferScheduledPost(
                remote_post_id="recent-tiktok",
                channel_id=CHANNELS[1],
                due_at=first.scheduled_for - timedelta(minutes=105),
                status="sent",
            ),
        )
    )

    initial = run_due(
        state_dir,
        now=first.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: first_publisher,
    )

    assert initial["result"] == "posted"
    assert [request.channel_id for request in first_publisher.post_requests] == [
        CHANNELS[0]
    ]
    journal_path = state_dir / "publication-journal.json"
    initial_journal = json.loads(journal_path.read_text())
    first_claim, first_attempt = next(iter(initial_journal["attempts"].items()))
    original_caption = first_attempt["caption"]
    metadata_path = Path(first_attempt["media_file"]).parent / "metadata.json"
    changed_metadata = json.loads(metadata_path.read_text())
    changed_metadata["metadata"]["description"] = "changed after first attempt"
    metadata_path.write_text(json.dumps(changed_metadata))

    preview_publisher = FifoPublisher()
    preview = preflight(
        state_dir,
        now=second.scheduled_for - timedelta(minutes=60),
        publisher_factory=lambda _config: preview_publisher,
    )
    continuation = next(
        check for check in preview["checks"] if check["name"] == "continuation"
    )
    assert continuation["status"] == "warn"
    assert f"{CHANNELS[1]} resumes {first.slot_id}" in continuation["detail"]
    assert f"{second.slot_id} queues" in continuation["detail"]
    assert preview_publisher.post_requests == []

    restarted_publisher = FifoPublisher()
    resumed = run_due(
        state_dir,
        now=second.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: restarted_publisher,
    )

    assert resumed["result"] == "posted"
    assert resumed["completed_pending_slots"] == [first.slot_id]
    assert set(resumed["resumed_remote_posts"]) == {CHANNELS[1]}
    assert [request.channel_id for request in restarted_publisher.post_requests] == [
        CHANNELS[0],
        CHANNELS[1],
    ]
    youtube_current, tiktok_pending = restarted_publisher.post_requests
    assert youtube_current.authorization_id != first_attempt["channels"][CHANNELS[0]][
        "authorization_id"
    ]
    assert tiktok_pending.authorization_id == first_attempt["channels"][CHANNELS[1]][
        "authorization_id"
    ]
    assert tiktok_pending.caption == original_caption
    assert tiktok_pending.hosted_media_url == first_attempt["hosted_media_url"]
    assert tiktok_pending.expected_sha256 == first_attempt["media_sha256"]
    assert sum(
        request.authorization_id
        == first_attempt["channels"][CHANNELS[0]]["authorization_id"]
        for request in first_publisher.post_requests
        + restarted_publisher.post_requests
    ) == 1
    finished = json.loads(journal_path.read_text())["attempts"][first_claim]
    assert finished["delivery_status"] == "complete"
    assert {
        channel_id: channel["status"]
        for channel_id, channel in finished["channels"].items()
    } == {CHANNELS[0]: "confirmed", CHANNELS[1]: "confirmed"}
    current_attempt = next(
        attempt
        for attempt in json.loads(journal_path.read_text())["attempts"].values()
        if attempt["slot_id"] == second.slot_id
    )
    assert current_attempt["channels"][CHANNELS[0]]["status"] == "confirmed"
    assert current_attempt["channels"][CHANNELS[1]]["status"] == "not_called"
    assert "FIFO queued" in current_attempt["channels"][CHANNELS[1]]["detail"]
    current_pending_authorization = current_attempt["channels"][CHANNELS[1]][
        "authorization_id"
    ]

    same_lane_restart = FifoPublisher()
    continued = run_due(
        state_dir,
        now=second.scheduled_for + timedelta(minutes=2),
        producer=producer,
        publisher_factory=lambda _config: same_lane_restart,
    )
    assert continued["result"] == "posted"
    assert continued["continuation_only"] is True
    assert len(same_lane_restart.post_requests) == 1
    assert (
        same_lane_restart.post_requests[0].authorization_id
        == current_pending_authorization
    )

    duplicate_guard = FifoPublisher()
    idle = run_due(
        state_dir,
        now=second.scheduled_for + timedelta(minutes=3),
        producer=producer,
        publisher_factory=lambda _config: duplicate_guard,
    )
    assert idle["result"] == "idle"
    assert duplicate_guard.post_requests == []


def test_idle_tick_resumes_eligible_channel_without_waiting_for_next_slot(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured_eight_slot_fifo(state_dir, manifest_dir, producer)
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(0), tzinfo=NEW_YORK),
    )
    first = plan.slots[0]
    prior_remote_post = BufferScheduledPost(
        remote_post_id="recent-instagram",
        channel_id=CHANNELS[1],
        due_at=first.scheduled_for - timedelta(minutes=105),
        status="sent",
    )
    initial_publisher = FifoPublisher(remote_posts=(prior_remote_post,))

    initial = run_due(
        state_dir,
        now=first.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: initial_publisher,
    )

    assert initial["result"] == "posted"
    assert [request.channel_id for request in initial_publisher.post_requests] == [
        CHANNELS[0]
    ]
    journal_path = state_dir / "publication-journal.json"
    initial_attempts = json.loads(journal_path.read_text())["attempts"]
    assert len(initial_attempts) == 1
    first_claim, first_attempt = next(iter(initial_attempts.items()))
    pending_authorization = first_attempt["channels"][CHANNELS[1]][
        "authorization_id"
    ]

    eligible_at = first.scheduled_for + timedelta(minutes=76)
    continuation_publisher = FifoPublisher(remote_posts=(prior_remote_post,))
    resumed = run_due(
        state_dir,
        now=eligible_at,
        producer=producer,
        publisher_factory=lambda _config: continuation_publisher,
    )

    assert resumed["result"] == "posted"
    assert resumed["continuation_only"] is True
    assert resumed["post_calls"] == 1
    assert resumed["completed_pending_slots"] == [first.slot_id]
    assert set(resumed["resumed_remote_posts"]) == {CHANNELS[1]}
    assert len(continuation_publisher.post_requests) == 1
    request = continuation_publisher.post_requests[0]
    assert request.channel_id == CHANNELS[1]
    assert request.authorization_id == pending_authorization
    assert request.caption == first_attempt["caption"]
    assert request.expected_sha256 == first_attempt["media_sha256"]
    assert request.scheduled_for == eligible_at.astimezone(timezone.utc) + timedelta(
        minutes=30
    )
    finished_attempts = json.loads(journal_path.read_text())["attempts"]
    assert set(finished_attempts) == {first_claim}
    assert finished_attempts[first_claim]["delivery_status"] == "complete"
    assert finished_attempts[first_claim]["channels"][CHANNELS[0]][
        "remote_post_id"
    ] == initial["remote_posts"][CHANNELS[0]]

    duplicate_guard = FifoPublisher(remote_posts=(prior_remote_post,))
    idle = run_due(
        state_dir,
        now=eligible_at + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: duplicate_guard,
    )
    assert idle["result"] == "idle"
    assert duplicate_guard.post_requests == []


def test_legacy_channel_records_are_quarantined_from_fifo_replay(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    state_dir.mkdir()
    (state_dir / "publication-journal.json").write_text(
        json.dumps(
            {
                "schema_version": 1,
                "attempts": {
                    "legacy-claim": {
                        "slot_id": "2026-08-06#2",
                        "status": "failed",
                        "channels": {
                            CHANNELS[0]: {"status": "uncertain"},
                            CHANNELS[1]: {"status": "not_called"},
                        },
                    }
                },
            }
        ),
        encoding="utf-8",
    )

    queues = worker_module._channel_delivery_queues(state_dir, CHANNELS)

    assert all(queue.pending is None for queue in queues.values())
    assert all(queue.hold is None for queue in queues.values())


def test_fifo_restart_uses_next_lane_for_oldest_not_called_channel(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured_eight_slot_fifo(state_dir, manifest_dir, producer)
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(0), tzinfo=NEW_YORK),
    )
    first, second, third = plan.slots[:3]
    initial_publisher = FifoPublisher(
        remote_posts=(
            BufferScheduledPost(
                remote_post_id="recent-tiktok",
                channel_id=CHANNELS[1],
                due_at=first.scheduled_for - timedelta(minutes=105),
                status="sent",
            ),
        )
    )
    run_due(
        state_dir,
        now=first.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: initial_publisher,
    )
    second_publisher = FifoPublisher()
    run_due(
        state_dir,
        now=second.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: second_publisher,
    )
    after_second = json.loads(
        (state_dir / "publication-journal.json").read_text()
    )["attempts"]
    second_claim = next(
        claim_id
        for claim_id, attempt in after_second.items()
        if attempt["slot_id"] == second.slot_id
    )
    second_tiktok_authorization = after_second[second_claim]["channels"][CHANNELS[1]][
        "authorization_id"
    ]

    third_publisher = FifoPublisher()
    third_result = run_due(
        state_dir,
        now=third.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: third_publisher,
    )

    assert third_result["result"] == "posted"
    assert third_result["completed_pending_slots"] == [second.slot_id]
    tiktok_requests = [
        request
        for request in third_publisher.post_requests
        if request.channel_id == CHANNELS[1]
    ]
    assert len(tiktok_requests) == 1
    assert tiktok_requests[0].authorization_id == second_tiktok_authorization
    assert all(
        request.authorization_id != second_tiktok_authorization
        for request in initial_publisher.post_requests + second_publisher.post_requests
    )


def test_uncertain_fifo_continuation_holds_only_that_channel(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured_eight_slot_fifo(state_dir, manifest_dir, producer)
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(0), tzinfo=NEW_YORK),
    )
    first, second, third = plan.slots[:3]
    initial_publisher = FifoPublisher(
        remote_posts=(
            BufferScheduledPost(
                remote_post_id="recent-tiktok",
                channel_id=CHANNELS[1],
                due_at=first.scheduled_for - timedelta(minutes=105),
                status="sent",
            ),
        )
    )
    run_due(
        state_dir,
        now=first.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: initial_publisher,
    )
    journal = json.loads((state_dir / "publication-journal.json").read_text())
    first_attempt = next(iter(journal["attempts"].values()))
    pending_authorization = first_attempt["channels"][CHANNELS[1]][
        "authorization_id"
    ]
    uncertain_publisher = FifoPublisher(
        fail_authorization=pending_authorization,
    )
    second_result = run_due(
        state_dir,
        now=second.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: uncertain_publisher,
    )
    assert second_result["result"] == "posted"
    assert CHANNELS[1] in second_result["continuation_blockers"]

    later_publisher = FifoPublisher()
    third_result = run_due(
        state_dir,
        now=third.scheduled_for + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: later_publisher,
    )

    assert third_result["result"] == "posted"
    assert [request.channel_id for request in later_publisher.post_requests] == [
        CHANNELS[0]
    ]
    assert CHANNELS[1] in third_result["continuation_blockers"]
    assert "uncertain" in third_result["continuation_blockers"][CHANNELS[1]]


def test_duplicate_remote_ids_make_cross_post_terminal_failed(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(
        state_dir,
        manifest_dir,
        hosted_media={producer.video_sha256: "https://cdn.example/ranking.mp4"},
    )
    publisher = FakePublisher(duplicate_remote_ids=True)

    result = run_due(
        state_dir,
        now=first_due(state_dir),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "failed"
    assert "same remote post ID" in result["reason"]
    assert result["automatic_retry"] is False


def test_restarted_unresolved_claim_retries_when_no_remote_call_was_possible(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    config = configured(state_dir, manifest_dir)
    due = first_due(state_dir)
    store = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=config.policy,
    )
    claim = store.claim_due_slot(
        claimant="friday-autonomy-worker-v1",
        now=due,
    )
    assert claim is not None
    publisher = FakePublisher()

    result = run_due(
        state_dir,
        now=due + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "retrying"
    assert result["slot_status"] == "planned"
    assert result["post_calls"] == 0
    assert result["automatic_retry"] is True
    assert result["recovered_interrupted_attempt"] is True
    assert result["remote_outcome"] == "not_called"
    assert "before any publication request" in result["reason"]
    assert publisher.connect_calls == 0
    assert publisher.post_requests == []


def test_restarted_claim_stays_terminal_when_a_remote_call_may_have_begun(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    config = configured(state_dir, manifest_dir)
    due = first_due(state_dir)
    store = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=config.policy,
    )
    claim = store.claim_due_slot(
        claimant="friday-autonomy-worker-v1",
        now=due,
    )
    assert claim is not None
    (state_dir / "publication-journal.json").write_text(
        json.dumps(
            {
                "schema_version": 1,
                "attempts": {
                    claim.claim_id: {
                        "continuation_snapshot_version": 1,
                        "status": "in_progress",
                        "publication_id": None,
                        "detail": None,
                        "channels": {
                            "youtube-channel": {
                                "status": "calling",
                                "remote_post_id": None,
                            }
                        },
                    }
                },
            }
        )
    )
    publisher = FakePublisher()

    result = run_due(
        state_dir,
        now=due + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "failed"
    assert result["slot_status"] == "failed"
    assert result["automatic_retry"] is False
    assert result["remote_outcome"] == "uncertain"
    assert "prevent a duplicate" in result["reason"]
    assert publisher.connect_calls == 0
    assert publisher.post_requests == []


def test_legacy_terminal_interruption_is_reopened_only_without_remote_calls(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    config = configured(state_dir, manifest_dir)
    due = first_due(state_dir)
    store = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=config.policy,
    )
    claim = store.claim_due_slot(
        claimant="friday-autonomy-worker-v1",
        now=due,
    )
    assert claim is not None
    store.mark_failed(
        claim.claim_id,
        "uncertain_previous_attempt: automatic retry is disabled",
        at=due + timedelta(minutes=1),
    )

    result = worker_module.repair_interrupted_failures(
        state_dir,
        now=due + timedelta(minutes=2),
    )

    assert result == {
        "result": "repaired",
        "repaired_slots": [claim.slot_id],
        "post_calls": 0,
    }
    repaired = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=config.policy,
    ).snapshot()["plans"][DAY.isoformat()]["slots"][0]
    assert repaired["status"] == "planned"
    assert repaired["claim"] is None
    assert repaired["resolution"] is None
    assert repaired["next_attempt_at"] is not None
    assert len(repaired["attempts"]) == 1
    assert repaired["attempts"][0]["claim_id"] == claim.claim_id


def test_legacy_terminal_interruption_is_not_reopened_after_a_remote_call(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    config = configured(state_dir, manifest_dir)
    due = first_due(state_dir)
    store = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=config.policy,
    )
    claim = store.claim_due_slot(
        claimant="friday-autonomy-worker-v1",
        now=due,
    )
    assert claim is not None
    store.mark_failed(
        claim.claim_id,
        "uncertain_previous_attempt: automatic retry is disabled",
        at=due + timedelta(minutes=1),
    )
    (state_dir / "publication-journal.json").write_text(
        json.dumps(
            {
                "schema_version": 1,
                "attempts": {
                    claim.claim_id: {
                        "continuation_snapshot_version": 1,
                        "status": "failed",
                        "publication_id": None,
                        "detail": "worker ended without a receipt",
                        "channels": {
                            "youtube-channel": {
                                "status": "uncertain",
                                "remote_post_id": None,
                            }
                        },
                    }
                },
            }
        )
    )

    result = worker_module.repair_interrupted_failures(
        state_dir,
        now=due + timedelta(minutes=2),
    )

    assert result == {"result": "idle", "repaired_slots": [], "post_calls": 0}
    unchanged = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=config.policy,
    ).snapshot()["plans"][DAY.isoformat()]["slots"][0]
    assert unchanged["status"] == "failed"
    assert unchanged["resolution"]["reason"].startswith(
        "uncertain_previous_attempt:"
    )


def test_a_slot_past_its_remote_window_still_posts_on_a_floated_due_at(
    tmp_path: Path,
    uploads_log,
) -> None:
    """A late slot catches up instead of being thrown away.

    This test asserted the opposite until 2026-08-09: twenty-five minutes past
    its time the slot went terminally `failed` with `missed_publication_window`,
    no remote call, no video. It was the single largest source of failures on
    the channel — thirteen of twenty-two in one week — and the owner's answer
    was unambiguous: "DON'T SKIP THE FREAKING TIME SLOT TO POST A VIDEO... you
    try again until that video is posted."

    The old behaviour was not arbitrary. Buffer will not accept a `dueAt` in the
    past, and the alternative the old code refused was "compress the cadence by
    inventing a later dueAt". Inventing one is now safe, and that is the actual
    change: the floated `dueAt` is re-checked against Buffer's per-channel ledger
    AND against the local books at the floated time, so a catch-up can only move
    into a gap that is genuinely three hours wide. It cannot compress anything;
    it can only decline to happen yet.
    """
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(
        state_dir,
        manifest_dir,
        hosted_media={producer.video_sha256: "https://cdn.example/ranking.mp4"},
    )
    publisher = FakePublisher()
    due = first_due(state_dir)
    late = due + timedelta(minutes=25)

    result = run_due(
        state_dir,
        now=late,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "posted"
    assert result["slot_status"] == "posted"
    assert result["post_calls"] == len(CHANNELS)
    # The slot's nominal dueAt is unusable, so it asks for one measured off now.
    assert publisher.post_requests[0].scheduled_for == late + timedelta(minutes=30)
    assert len(producer.calls) == 1


def test_spacing_blocked_missed_slot_cannot_starve_the_next_valid_slot(
    tmp_path: Path,
    uploads_log,
) -> None:
    """A spacing-blocked slot waits for its gap and then posts. It is not skipped.

    Until 2026-08-09 this asserted that twenty-five minutes past its time the
    slot became a terminal `missed_publication_window` skip, on the reasoning
    that a slot kept `planned` past its recoverable Buffer window would be
    re-selected forever and starve every later slot. The starvation is real; the
    remedy was wrong, and it is the one the owner named: "DON'T SKIP THE
    FREAKING TIME SLOT TO POST A VIDEO."

    Starvation is now bounded from the other end — five attempts, or the end of
    the slot's local day — so nothing has to be thrown away to keep the queue
    moving. The slot below is blocked, stays blocked while a real publish is
    still inside the three-hour window, and goes out the moment the gap is
    honest. Note what it does NOT do at any point: post inside the window.
    """

    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    config = configured(
        state_dir,
        manifest_dir,
        hosted_media={producer.video_sha256: "https://cdn.example/ranking.mp4"},
        exact_spacing_minutes=180,
    )
    store = AutonomyStateStore(
        state_dir / "autonomy.json",
        policy=config.policy,
    )
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    missed, next_valid = plan.slots[:2]
    newest_unbound_publish = missed.scheduled_for - timedelta(minutes=20)
    uploads_log.write_text(
        f"{newest_unbound_publish.astimezone(timezone.utc).isoformat()}"
        "\tbackfill\tBackfill\n",
        encoding="utf-8",
    )
    publisher = FakePublisher(
        remote_posts=tuple(
            BufferScheduledPost(
                remote_post_id=f"remote-backfill-{channel_id}",
                channel_id=channel_id,
                due_at=newest_unbound_publish,
                status="sent",
            )
            for channel_id in CHANNELS
        )
    )

    blocked = run_due(
        state_dir,
        now=missed.scheduled_for,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )
    assert blocked["result"] == "blocked"
    assert blocked["slot_id"] == missed.slot_id
    assert blocked["slot_status"] == "planned"
    assert blocked["blockers"][0].startswith("publish_spacing_not_met:")

    # Past the old twenty-five-minute expiry the slot is STILL alive, and still
    # refusing to post — the backfill is only forty-five minutes old.
    still_waiting = run_due(
        state_dir,
        now=missed.scheduled_for + timedelta(minutes=25),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )
    assert still_waiting["result"] == "blocked"
    assert still_waiting["slot_id"] == missed.slot_id
    assert still_waiting["slot_status"] == "planned"
    assert still_waiting["blockers"][0].startswith("publish_spacing_not_met:")
    assert still_waiting["post_calls"] == 0
    assert producer.calls == []
    assert publisher.post_requests == []

    # A block is not an attempt: nothing has been spent, so the retry budget is
    # untouched and the slot is exactly as publishable as it was.
    waiting_state = store.snapshot()["plans"][DAY.isoformat()]["slots"]
    assert waiting_state[0]["status"] == "planned"
    assert waiting_state[0].get("attempts") == []
    assert waiting_state[1]["status"] == "planned"

    # Three hours after the backfill actually posted, the gap is honest and the
    # slot finally goes out — on a dueAt floated off now, not its dead one.
    catch_up_at = newest_unbound_publish + timedelta(minutes=180)
    posted = run_due(
        state_dir,
        now=catch_up_at,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )
    assert posted["result"] == "posted"
    assert posted["slot_id"] == missed.slot_id
    assert posted["slot_status"] == "posted"
    assert posted["post_calls"] == len(CHANNELS)
    assert len(producer.calls) == 1
    assert {request.scheduled_for for request in publisher.post_requests} == {
        catch_up_at + timedelta(minutes=30)
    }

    # And the next slot's nominal time is now only twenty minutes behind a real
    # post, so it waits its turn rather than following it out.
    assert next_valid.scheduled_for - catch_up_at == timedelta(minutes=20)
    crowded = run_due(
        state_dir,
        now=next_valid.scheduled_for,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )
    assert crowded["result"] == "blocked"
    assert crowded["slot_id"] == next_valid.slot_id
    assert crowded["slot_status"] == "planned"
    assert crowded["blockers"][0].startswith("publish_spacing_not_met:")
    assert len(publisher.post_requests) == len(CHANNELS)


def test_prepared_video_tamper_blocks_without_claim_or_post(
    tmp_path: Path,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(state_dir, manifest_dir)
    due = first_due(state_dir)
    publisher = FakePublisher()
    prepared = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )
    Path(prepared["prepared_video"]).write_bytes(b"tampered")
    payload = load_config(state_dir).to_payload()
    payload["hosted_media"] = {producer.video_sha256: "https://cdn.example/ranking.mp4"}
    save_config(state_dir, payload)

    result = run_due(
        state_dir,
        now=due + timedelta(minutes=1),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "blocked"
    assert result["slot_status"] == "planned"
    assert result["blockers"][0].startswith("prepared_draft_invalid:")
    assert publisher.post_requests == []


def test_an_owner_authorised_draft_is_not_treated_as_corruption():
    """The interaction that threw away a video a day.

    The unattended worker asserted an automatic draft must stay
    `rights_review_required`. That was right while every scraped clip was
    blocked on its unknown licence. Once the owner took the copyright exposure
    on himself the blockers cleared by design, the draft landed in
    `pending_approval`, and this invariant called that corruption and failed the
    whole slot — the pipeline rendered an episode, staged it, then binned it.

    Observed on 2026-08-03:
        "automatic_private_draft_failed: automatic draft must remain
         rights_review_required"
    """
    from rf import config
    from rf.publish import owner_assumed_risk

    previous = getattr(config, "PUBLISH_WITH_OWNER_ASSUMED_RISK", False)
    try:
        config.PUBLISH_WITH_OWNER_ASSUMED_RISK = False
        assert not owner_assumed_risk()

        config.PUBLISH_WITH_OWNER_ASSUMED_RISK = True
        assert owner_assumed_risk()
    finally:
        config.PUBLISH_WITH_OWNER_ASSUMED_RISK = previous


def test_the_validator_and_staging_agree_on_the_status(owner_risk):
    """Writer/reader drift, found by one of her own agents on slot 2026-08-05#7.

    With `owner_assumed_risk` on, `publish.stage` writes the approval receipt
    itself and the record lands as "approved". This validator permitted only
    the two PRE-approval statuses, so the unattended worker rejected the exact
    drafts the same switch had just created — every scheduled slot failed with
    "automatic draft must remain ... got 'approved'", and the channel produced
    a video a day and threw each one away.

    Pins the AGREEMENT rather than either side's list, so moving one without
    the other fails here instead of at 22:38 on his channel.
    """
    import inspect

    from rf import autonomy_worker, publish

    owner_risk(True)
    assert publish.owner_assumed_risk()

    source = inspect.getsource(autonomy_worker._validate_private_staged_artifact)
    # The status staging writes when it self-approves.
    assert '"approved"' in source, source[:400]
    assert 'permitted.add("approved")' in source

    # And the guard is still conditional on the switch, so turning it off is a
    # real off rather than a comment.
    assert "if owner_assumed_risk():" in source


@pytest.fixture
def uploads_log(tmp_path, monkeypatch):
    """Point the worker's uploads.log at scratch.

    The real one is a live record of his channel, so a test that reads it
    passes or fails on whether a video went out this afternoon.
    """
    path = tmp_path / "uploads.log"
    monkeypatch.setattr(worker_module, "UPLOADS_LOG_PATH", path)
    return path


def _journal_posted(
    state_dir: Path,
    *,
    at: datetime,
    status: str = "posted",
    slot_id: str = "slot-not-in-plan",
) -> None:
    """One publication-journal attempt, as the worker itself would leave it."""
    (state_dir / "publication-journal.json").write_text(
        json.dumps(
            {
                "schema_version": 1,
                "attempts": {
                    "claim-from-an-earlier-slot": {
                        "status": status,
                        "slot_id": slot_id,
                        "updated_at": at.astimezone(timezone.utc).isoformat(),
                    }
                },
            }
        ),
        encoding="utf-8",
    )


def test_a_late_post_pushes_the_next_slot_three_hours_past_the_real_post(
    tmp_path: Path,
    uploads_log,
) -> None:
    """The cadence is measured from the post, not from the plan.

    This asserted the opposite until 2026-08-09, under the heading "a late
    worker must not make every later fixed slot five minutes later". The worry
    was drift: anchor on the real post time and each late publish drags the rest
    of the day along behind it.

    The drift is real and it is now the specification. The owner, on the retry
    rule: "you try again until that video is posted. And then from that time
    it's posted, it's a 3 hour cadence after that." Anchoring on the plan meant
    a video that went out thirty minutes late was followed two and a half hours
    later by the next one — inside the three-hour floor on the only clock a
    platform can see, and that floor is what the channel took a strike for
    crossing. Inverting this is not working around the old test; it is deleting
    a reading of the schedule that let a real gap be shorter than the rule.

    Nothing here is loosened: the anchor moved strictly later, so every gap this
    computes is longer than the one it used to allow. Each new day rebuilds the
    nominal grid, so the drift cannot compound past a single day.
    """
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    configured(state_dir, manifest_dir, exact_spacing_minutes=180)
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    previous, current = plan.slots[:2]
    actually_posted_at = previous.scheduled_for + timedelta(minutes=30)
    _journal_posted(
        state_dir,
        slot_id=previous.slot_id,
        at=actually_posted_at,
    )

    assert current.scheduled_for - previous.scheduled_for == timedelta(minutes=180)

    # At the next slot's nominal time only 150 minutes have passed since the
    # video went out. That is the gap the platform sees, and it is short.
    blocker = worker_module._publish_spacing_blocker(
        state_dir,
        policy=config.policy,
        instant=current.scheduled_for,
    )
    assert blocker is not None
    assert blocker[0] == "publish_spacing_not_met"
    assert "the last video actually posted 150 minutes ago" in blocker[1]

    # And it clears exactly three hours after the post, not after the plan.
    assert (
        worker_module._publish_spacing_blocker(
            state_dir,
            policy=config.policy,
            instant=actually_posted_at + timedelta(minutes=180),
        )
        is None
    )


def test_unbound_upload_log_keeps_the_conservative_post_time_fallback(
    tmp_path: Path,
    uploads_log,
) -> None:
    """A manual or backfill publish cannot be assigned to an invented slot."""
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    configured(state_dir, manifest_dir, exact_spacing_minutes=180)
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    previous, current = plan.slots[:2]
    observed = previous.scheduled_for + timedelta(minutes=30)
    uploads_log.write_text(
        f"{observed.astimezone(timezone.utc).isoformat()}\tbackfill\tBackfill\n",
        encoding="utf-8",
    )

    blocker = worker_module._publish_spacing_blocker(
        state_dir,
        policy=config.policy,
        instant=current.scheduled_for,
    )

    assert blocker is not None
    assert blocker[0] == "publish_spacing_not_met"
    assert "unbound publish reached Buffer 150 minutes ago" in blocker[1]


def test_live_1206_tiktok_post_leaves_youtube_eligible_at_1351(
    tmp_path: Path,
) -> None:
    """The local books missed this live TikTok post; Buffer already knew it."""

    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    config = configured(state_dir, manifest_dir, exact_spacing_minutes=180)
    remote = BufferScheduledPost(
        remote_post_id="remote-kai-cenat-1206",
        channel_id=CHANNELS[1],
        due_at=datetime(2026, 8, 6, 12, 6, tzinfo=NEW_YORK),
        status="scheduled",
    )

    blockers = worker_module._remote_channel_spacing_blockers(
        (remote,),
        channel_ids=CHANNELS,
        policy=config.policy,
        instant=datetime(2026, 8, 6, 13, 51, tzinfo=NEW_YORK),
    )

    assert set(blockers) == {CHANNELS[1]}
    assert "105 minutes before this immutable slot" in blockers[CHANNELS[1]]
    assert worker_module._remote_publish_spacing_blocker(
        (remote,),
        channel_ids=CHANNELS,
        policy=config.policy,
        instant=datetime(2026, 8, 6, 13, 51, tzinfo=NEW_YORK),
    ) is None

    earlier_slot = worker_module._remote_channel_spacing_blockers(
        (remote,),
        channel_ids=CHANNELS,
        policy=config.policy,
        instant=datetime(2026, 8, 6, 10, 51, tzinfo=NEW_YORK),
    )
    assert set(earlier_slot) == {CHANNELS[1]}
    assert "75 minutes after this immutable slot" in earlier_slot[CHANNELS[1]]


def test_remote_tiktok_conflict_publishes_only_to_eligible_youtube_channel(
    tmp_path: Path,
    uploads_log,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(
        state_dir,
        manifest_dir,
        hosted_media={producer.video_sha256: "https://cdn.example/ranking.mp4"},
        exact_spacing_minutes=180,
    )
    due = first_due(state_dir)
    slot_time = due - timedelta(minutes=1)
    # Legacy uploads.log rows carry no destination identity. This models the
    # TikTok catch-up row that used to block YouTube globally. Buffer's exact
    # per-channel ledger below is the authority for the autonomous lane.
    uploads_log.write_text(
        f"{(slot_time - timedelta(minutes=105)).astimezone(timezone.utc).isoformat()}"
        "\ttiktok-catch-up\tTikTok Catch-up\n",
        encoding="utf-8",
    )
    publisher = FakePublisher(
        remote_posts=(
            BufferScheduledPost(
                remote_post_id="remote-on-tiktok",
                channel_id=CHANNELS[1],
                due_at=slot_time - timedelta(minutes=105),
                status="sent",
            ),
        )
    )

    report = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert report["result"] == "posted"
    assert report["slot_status"] == "posted"
    assert report["post_calls"] == 1
    assert report["remote_posts"] == {
        CHANNELS[0]: f"remote-{CHANNELS[0]}"
    }
    assert set(report["cadence_blocked_channels"]) == {CHANNELS[1]}
    # The Buffer-side check measures this slot's actual remote post time, not
    # its nominal local schedule, so the fixture's real gap is 135 minutes.
    assert "135 minutes before this immutable slot" in report[
        "cadence_blocked_channels"
    ][CHANNELS[1]]
    assert publisher.remote_schedule_calls == 1
    remote_schedule = slot_time + timedelta(minutes=30)
    assert publisher.remote_schedule_queries == [
        (
            CHANNELS,
            remote_schedule - timedelta(minutes=180),
            remote_schedule + timedelta(minutes=180),
        )
    ]
    assert len(producer.calls) == 1
    assert len(publisher.verify_calls) == 1
    assert [request.channel_id for request in publisher.post_requests] == [
        CHANNELS[0]
    ]
    journal = json.loads((state_dir / "publication-journal.json").read_text())
    attempt = next(iter(journal["attempts"].values()))
    assert attempt["status"] == "posted"
    assert attempt["channels"][CHANNELS[0]]["status"] == "confirmed"
    assert attempt["channels"][CHANNELS[1]]["status"] == "cadence_blocked"
    assert attempt["channels"][CHANNELS[1]]["remote_post_id"] is None


def test_remote_spacing_check_uses_this_slots_own_real_post_time(
    tmp_path: Path,
    uploads_log,
) -> None:
    """A 173-minute nominal gap is a safe 203-minute remote Buffer gap."""
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(
        state_dir,
        manifest_dir,
        hosted_media={producer.video_sha256: "https://cdn.example/ranking.mp4"},
        exact_spacing_minutes=180,
    )
    due = first_due(state_dir)
    slot_time = due - timedelta(minutes=1)
    publisher = FakePublisher(
        remote_posts=tuple(
            BufferScheduledPost(
                remote_post_id=f"remote-prior-{channel_id}",
                channel_id=channel_id,
                due_at=slot_time - timedelta(minutes=173),
                status="sent",
            )
            for channel_id in CHANNELS
        )
    )

    report = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert report["result"] == "posted"
    assert report["slot_status"] == "posted"
    assert report.get("cadence_blocked_channels", {}) == {}
    assert set(report["remote_posts"]) == set(CHANNELS)


def test_remote_schedule_failure_blocks_before_claim_render_or_post(
    tmp_path: Path,
    uploads_log,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    configured(
        state_dir,
        manifest_dir,
        hosted_media={producer.video_sha256: "https://cdn.example/ranking.mp4"},
    )
    publisher = FakePublisher(
        remote_schedule_error=RuntimeError("list_posts transport reset")
    )

    report = run_due(
        state_dir,
        now=first_due(state_dir),
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert report["result"] == "blocked"
    assert report["slot_status"] == "planned"
    assert report["blockers"] == [
        "buffer_schedule_unavailable: list_posts transport reset"
    ]
    assert producer.calls == []
    assert publisher.verify_calls == []
    assert publisher.post_requests == []
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    assert worker_module._active_claim(store.snapshot()) is None


def test_a_backlog_of_due_slots_cannot_empty_itself_onto_the_channel(
    tmp_path: Path,
    uploads_log,
) -> None:
    """His "3 hours apart" held only because slots were planned that way.

    A plan reset that marks eight past-due slots planned again hands a
    claim-one-per-tick worker eight due slots, and a 15-minute launchd timer
    then publishes them four an hour. Three an hour cost the channel a
    community-guidelines strike on 2026-08-04. Blocked, not failed: the slot
    stays planned and goes out when the gap is real.
    """
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    configured(state_dir, manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    due = first_due(state_dir)
    _journal_posted(state_dir, at=due - timedelta(minutes=20))
    publisher = FakePublisher(
        remote_posts=tuple(
            BufferScheduledPost(
                remote_post_id=f"remote-backlog-{channel_id}",
                channel_id=channel_id,
                due_at=due - timedelta(minutes=20),
                status="sent",
            )
            for channel_id in CHANNELS
        )
    )

    report = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert report["result"] == "blocked"
    assert report["slot_status"] == "planned"
    assert report["blockers"][0].startswith("publish_spacing_not_met:")
    # Nothing at all is touched. The local books already prove the gap is short,
    # so the backlog is refused before sourcing, before rendering, and before
    # Buffer is even connected to — which is what "checked before sourcing" in
    # the guard's own commit message meant. It used to cost a Buffer round trip
    # to reach the same answer, because the only check still running on this
    # path was the remote one.
    assert producer.calls == []
    assert publisher.connect_calls == 0
    assert publisher.remote_schedule_calls == 0
    assert publisher.post_requests == []


def test_a_failed_attempt_does_not_hold_the_next_slot_for_three_hours(
    tmp_path: Path,
    uploads_log,
) -> None:
    """A video that never reached the channel is not a video he got."""
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    configured(state_dir, manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    publisher = FakePublisher()
    due = first_due(state_dir)
    _journal_posted(state_dir, at=due - timedelta(minutes=20), status="failed")

    report = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert not str(report.get("blockers", [""])[0]).startswith(
        "publish_spacing_not_met:"
    )


def test_a_publish_three_hours_back_is_not_what_blocks(
    tmp_path: Path,
    uploads_log,
) -> None:
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    configured(state_dir, manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    publisher = FakePublisher()
    due = first_due(state_dir)
    _journal_posted(state_dir, at=due - timedelta(minutes=181))

    report = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert not str(report.get("blockers", [""])[0]).startswith(
        "publish_spacing_not_met:"
    ), report


def test_other_publish_path_holds_only_destinations_proven_by_remote_ledger(
    tmp_path: Path,
    uploads_log,
) -> None:
    """Two paths publish to his channels and they keep separate books.

    At 00:21 on 2026-08-06 the T-60 preflight put the Jidion episode on both
    channels through `deliver`, which writes `uploads.log`; this worker's own
    journal had no `posted` attempt in it at all. A guard that reads only its
    own book would have let slot #2 out fourteen minutes behind it.
    """
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    reviewed_manifest(manifest_dir)
    configured(state_dir, manifest_dir)
    producer = FakeProducer(tmp_path / "stages")
    due = first_due(state_dir)
    # Nothing in the worker's own journal — the other path published this.
    stamp = (due - timedelta(minutes=14)).astimezone(timezone.utc).isoformat()
    uploads_log.write_text(
        f"{stamp}\tfunniest-jidion-moments-auto\tFunniest Jidion Moments\n",
        encoding="utf-8",
    )
    publisher = FakePublisher(
        remote_posts=tuple(
            BufferScheduledPost(
                remote_post_id=f"remote-manual-{channel_id}",
                channel_id=channel_id,
                due_at=due - timedelta(minutes=14),
                status="sent",
            )
            for channel_id in CHANNELS
        )
    )

    report = run_due(
        state_dir,
        now=due,
        producer=producer,
        publisher_factory=lambda _config: publisher,
    )

    assert report["result"] == "blocked"
    assert report["slot_status"] == "planned"
    assert report["blockers"][0].startswith("publish_spacing_not_met:")
    assert producer.calls == []
    assert publisher.remote_schedule_calls == 1
    assert publisher.post_requests == []


# ── Retry until posted, end to end ────────────────────────────────────────────
#
# "If something fails, DON'T SKIP THE FREAKING TIME SLOT TO POST A VIDEO. I
# don't know who taught anyone this, but I never said that. You diagnose, fix,
# and you try again until that video is posted. And then from that time it's
# posted, it's a 3 hour cadence after that." — the owner, 2026-08-09


class FlakyPrivateProducer:
    """Sourcing that fails a fixed number of times and then works.

    Which is what most of last week's failures actually were: a clip host
    returning 403 for ten minutes, not a topic with nothing in it.
    """

    def __init__(self, root: Path, *, failures: int) -> None:
        self._inner = FakePrivateProducer(root)
        self._failures = failures
        self.calls: list[dict] = []

    @property
    def video_sha256(self) -> str:
        return self._inner.video_sha256

    def produce_private(self, **kwargs) -> Path:
        self.calls.append(kwargs)
        if len(self.calls) <= self._failures:
            raise RuntimeError("yt-dlp returned HTTP 403 for every candidate")
        return self._inner.produce_private(**kwargs)


def test_a_sourcing_failure_retries_the_slot_until_the_video_is_posted(
    tmp_path: Path,
    owner_risk,
) -> None:
    """The headline behaviour, on the path that produced the failures.

    Before this, `_run_private_draft_due` called `store.mark_failed` when
    production raised — terminal, slot gone, no video that afternoon. Now the
    attempt is recorded, the slot goes back to `planned` behind a five-minute
    floor, and the next tick re-sources from scratch.
    """
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    private_producer = FlakyPrivateProducer(tmp_path / "private-stages", failures=1)
    configured(
        state_dir,
        manifest_dir,
        hosted_media={
            private_producer.video_sha256: "https://cdn.example/private.mp4"
        },
    )
    publisher = FakePublisher()
    due = first_due(state_dir)

    first = run_due(
        state_dir,
        now=due,
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )

    assert first["result"] == "retrying"
    assert first["slot_status"] == "planned"
    assert first["attempt"] == 1
    assert first["attempts_remaining"] == 4
    assert first["automatic_retry"] is True
    assert first["post_calls"] == 0
    assert "403" in first["reason"]
    assert datetime.fromisoformat(first["next_attempt_at"]) == due + timedelta(
        minutes=5
    )

    # Inside the backoff nothing is re-sourced: the slot is planned but not due.
    quiet = run_due(
        state_dir,
        now=due + timedelta(minutes=3),
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )
    assert quiet["result"] == "idle"
    assert len(private_producer.calls) == 1

    posted = run_due(
        state_dir,
        now=due + timedelta(minutes=5),
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )

    assert posted["result"] == "posted"
    assert posted["slot_id"] == first["slot_id"]
    assert posted["post_calls"] == len(CHANNELS)
    # Re-run from scratch, not resumed from the wreckage of the failed attempt.
    assert len(private_producer.calls) == 2
    assert private_producer.calls[1]["slot_id"] == first["slot_id"]


def test_five_failures_stop_retrying_and_say_so_where_a_human_looks(
    tmp_path: Path,
    owner_risk,
) -> None:
    """The other half of the rule: never retry forever silently.

    `autonomy status` is the one command that must be run before answering any
    publishing question, so a slot that gave up has to appear in its blockers —
    not only in a state file nobody opens.
    """
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    private_producer = FlakyPrivateProducer(tmp_path / "private-stages", failures=99)
    configured(
        state_dir,
        manifest_dir,
        hosted_media={
            private_producer.video_sha256: "https://cdn.example/private.mp4"
        },
    )
    publisher = FakePublisher()
    when = first_due(state_dir)

    results = []
    for _ in range(5):
        result = run_due(
            state_dir,
            now=when,
            private_producer=private_producer,
            publisher_factory=lambda _config: publisher,
        )
        results.append(result)
        if result["result"] != "retrying":
            break
        when = datetime.fromisoformat(result["next_attempt_at"])

    assert [result["result"] for result in results] == [
        "retrying",
        "retrying",
        "retrying",
        "retrying",
        "failed",
    ]
    final = results[-1]
    assert final["escalated"] is True
    assert final["attempts_remaining"] == 0
    assert final["automatic_retry"] is False
    assert final["reason"].startswith("retries_exhausted:")
    assert "ESCALATE TO A HUMAN" in final["reason"]
    assert "403" in final["reason"]
    assert len(private_producer.calls) == 5

    report = status(state_dir, now=when)
    loud = [
        blocker
        for blocker in report["blockers"]
        if blocker.startswith("slot_needs_a_human:")
    ]
    assert len(loud) == 1
    assert "retries_exhausted" in loud[0]
    assert report["slots"][0]["status"] == "failed"
    assert report["slots"][0]["attempts"] == 5


def test_a_retry_cannot_post_inside_the_three_hour_gap(
    tmp_path: Path,
    owner_risk,
    uploads_log,
) -> None:
    """The hard constraint. Retrying an unposted slot is free; bursting is not.

    Three posts inside seventy minutes is what earned this channel a
    community-guidelines strike. A retry is allowed to keep trying forever
    inside its budget, and is never allowed to turn that persistence into a
    second video too close behind the first.
    """
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    private_producer = FakePrivateProducer(tmp_path / "private-stages")
    config = configured(
        state_dir,
        manifest_dir,
        hosted_media={
            private_producer.video_sha256: "https://cdn.example/private.mp4"
        },
        exact_spacing_minutes=180,
    )
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    # A real publish forty minutes ago, in this worker's own book.
    posted_at = plan.slots[0].scheduled_for - timedelta(minutes=40)
    _journal_posted(state_dir, at=posted_at, slot_id=plan.slots[0].slot_id)
    publisher = FakePublisher()

    # The slot is due, its draft is ready, and it still does not go out.
    held = run_due(
        state_dir,
        now=plan.slots[0].scheduled_for,
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )
    assert held["result"] == "blocked"
    assert held["slot_status"] == "planned"
    assert held["blockers"][0].startswith("publish_spacing_not_met:")
    assert "the last video actually posted" in held["blockers"][0]
    assert publisher.post_requests == []

    # Still refused two and a half hours later — the gap is measured from the
    # post, not from the slot the post belonged to.
    stubborn = run_due(
        state_dir,
        now=posted_at + timedelta(minutes=179),
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )
    assert stubborn["result"] == "blocked"
    assert stubborn["blockers"][0].startswith("publish_spacing_not_met:")
    assert publisher.post_requests == []

    # And it goes out on the far side of three hours, not a minute before.
    released = run_due(
        state_dir,
        now=posted_at + timedelta(minutes=180),
        private_producer=private_producer,
        publisher_factory=lambda _config: publisher,
    )
    assert released["result"] == "posted"
    assert len(publisher.post_requests) == len(CHANNELS)


def test_a_spacing_block_never_spends_a_retry_attempt(
    tmp_path: Path,
    owner_risk,
    uploads_log,
) -> None:
    """Waiting for a gap is not failing, and must not use up the budget.

    Otherwise a slot held for its own safety would burn its five attempts on
    ticks that never tried anything, and escalate having never been attempted.
    """
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    private_producer = FakePrivateProducer(tmp_path / "private-stages")
    config = configured(
        state_dir,
        manifest_dir,
        hosted_media={
            private_producer.video_sha256: "https://cdn.example/private.mp4"
        },
        exact_spacing_minutes=180,
    )
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    _journal_posted(
        state_dir,
        at=plan.slots[0].scheduled_for - timedelta(minutes=30),
        slot_id=plan.slots[0].slot_id,
    )
    publisher = FakePublisher()

    for minutes in range(0, 60, 10):
        report = run_due(
            state_dir,
            now=plan.slots[0].scheduled_for + timedelta(minutes=minutes),
            private_producer=private_producer,
            publisher_factory=lambda _config: publisher,
        )
        assert report["result"] == "blocked"

    slot = store.snapshot()["plans"][DAY.isoformat()]["slots"][0]
    assert slot["status"] == "planned"
    assert slot["attempts"] == []
    assert private_producer.calls == []


def test_a_single_channel_manual_upload_does_not_gate_every_channel(tmp_path, monkeypatch):
    """His own hand-upload to one channel must not hold the other for three hours.

    On 2026-08-10 TikTok refused the Jynxzi video, he uploaded it by hand from
    his phone at 14:56Z, and the row landed in `uploads.log` carrying that one
    channel's id. The on-grid gate asks for an anchor without naming a channel,
    and the row was counted as UNBOUND — so a post that reached one destination
    held both, and slot #4 sat 119 minutes past its mark on its way to being
    lost at day end.

    The cadence itself is not relaxed here by one second: a row with no
    destination still gates everything, the named channel still gets its full
    interval, and Buffer's own per-destination ledger is still consulted right
    after this gate.
    """
    log = tmp_path / "uploads.log"
    log.write_text(
        "2026-08-10T12:38:09+00:00\tjynxzi-3\tFunniest Jynxzi Moments\n"
        "2026-08-10T14:56:44+00:00\tjynxzi-3\tby hand\t6a70e77e99afb44349f5bc0f\n"
    )
    monkeypatch.setattr(worker_module, "_uploads_log_path", lambda: log)

    everywhere = worker_module._last_upload_log_anchor(None)
    assert everywhere is not None and everywhere.observed_at.hour == 12, (
        "a post that reached one channel must not speak for every channel"
    )

    its_own = worker_module._last_upload_log_anchor("6a70e77e99afb44349f5bc0f")
    assert its_own is not None and its_own.observed_at.hour == 14, (
        "it still gates the channel it actually reached"
    )

    untouched = worker_module._last_upload_log_anchor("6a70e3c799afb44349f56e9d")
    assert untouched is not None and untouched.observed_at.hour == 12, (
        "the channel he did not touch keeps its own anchor"
    )


def test_a_legacy_row_with_no_destination_still_gates_everything(tmp_path, monkeypatch):
    """The conservative reading survives for rows that genuinely name nobody.

    The fix above keys entirely on the fourth column being present. A row
    without one carries no evidence about where it went, and guessing it went
    somewhere harmless is how a burst gets out.
    """
    log = tmp_path / "uploads.log"
    log.write_text("2026-08-10T14:56:44+00:00\tjynxzi-3\tno destination recorded\n")
    monkeypatch.setattr(worker_module, "_uploads_log_path", lambda: log)

    for asked in (None, "6a70e3c799afb44349f56e9d", "6a70e77e99afb44349f5bc0f"):
        anchor = worker_module._last_upload_log_anchor(asked)
        assert anchor is not None and anchor.observed_at.hour == 14, (
            f"an unbound row must gate {asked or 'every channel'}"
        )


def test_an_empty_buffer_allow_list_still_sources_and_stages(
    tmp_path: Path,
    owner_risk,
) -> None:
    """Buffer being gone must not stop the worker MAKING the video.

    `buffer_channel_ids` is empty on purpose since 2026-08-11 — YouTube
    publishes through the Data API and TikTok through its connector, neither of
    which this worker drives. But the Buffer readiness check ran before the
    claim and before `produce_private`, so `run-due` answered
    `buffer_channels_missing` with `post_calls: 0` having staged nothing at all.

    On 2026-08-12 that left the 03:27 and 07:27 slots with no render on a day
    the channel was meant to post six, and `autonomy status` reported the
    cheerful opposite — "the due worker will source and stage the draft" — for a
    worker that could never reach its own producer. A due slot with nothing
    rendered is a video dropped at midnight, which is the whole failure.

    The render is what this pins. Publishing is somebody else's lane now.
    """
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    private_producer = FakePrivateProducer(tmp_path / "private-stages")
    configured(state_dir, manifest_dir, channels=())

    def no_publisher(_config):  # pragma: no cover - must never be reached
        raise AssertionError("no Buffer channels means no publisher is built")

    result = run_due(
        state_dir,
        now=first_due(state_dir),
        private_producer=private_producer,
        publisher_factory=no_publisher,
    )

    assert result["post_calls"] == 0
    assert private_producer.calls, "the producer was never reached"
    staged = Path(result["prepared_video"])
    assert staged.is_file(), "the due slot finished with no render on disk"
    codes = {
        str(blocker).split(":", 1)[0] for blocker in result.get("blockers", ())
    }
    assert "buffer_channels_missing" not in codes
