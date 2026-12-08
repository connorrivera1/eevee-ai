"""Naming a lost post is not the same as doing something about it.

`publish-audit` has been able to say "TikTok never received this" since
2026-08-03, and until now that was the whole of it: the episode stayed missing
from the channel, and the post Buffer still calls "sent" went on holding that
lane's three-hour cadence window against slots that would actually have been
watched.

Reconciliation is the half that acts, and the two things it must never do are
the reason it is written down rather than recomputed. It must not repost the
same bytes twice — `daily.sh` runs every fifteen minutes over three days of
mail, so a decision that is not durable is a decision made ~96 times a day.
And it must not repost at all when the channel rejected the CONTENT: "media hit
some delays while processing" is a channel choking on an upload, "flagged as
potential spam" is a channel judging the video, and sending that one again
invites the strike the rights gates exist to avoid.
"""

from __future__ import annotations

import argparse
import json
import sys
from datetime import datetime, time, timedelta, timezone
from pathlib import Path
from unittest import mock

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import autonomy_worker as worker_module
from rf import cli
from rf.autonomy import AutonomyStateStore
from rf.autonomy_worker import (
    default_config,
    load_config,
    reconcile_deliveries,
    run_due,
    save_config,
)
from rf.buffer_mcp import BufferScheduledPost, exclude_undelivered_posts
from rf.publish_audit import BufferFailure, Finding, UploadRecord

from tests.test_autonomy_worker import (  # noqa: E402 - shares the suite's fakes
    CHANNELS,
    DAY,
    NEW_YORK,
    FakePrivateProducer,
    FifoPublisher,
    owner_risk,  # noqa: F401 - re-exported fixture
)

SERVICES = {CHANNELS[0]: "youtube", CHANNELS[1]: "instagram"}
TRANSIENT = "The media for this post hit some delays while processing"
POLICY = "This post was flagged as potential spam"


class ServicePublisher(FifoPublisher):
    """A fake that can say which network each channel posts to.

    Buffer's failure notice names a service and never a channel ID, so without
    this map the reconciler cannot tell which of his two destinations died —
    and picking the wrong one puts a live video out a second time.
    """

    def channel_services(self) -> dict[str, str]:
        return dict(SERVICES)


def configured(state_dir: Path, manifest_dir: Path, *, enabled: bool = True):
    payload = default_config()
    payload["enabled"] = enabled
    payload["buffer_channel_ids"] = list(CHANNELS)
    payload["topics"] = ["Funniest Kai Cenat Moments"]
    payload["reviewed_manifest_dir"] = str(manifest_dir)
    payload["hosted_media"] = {}
    return save_config(state_dir, payload)


def hoster(_stage_dir: Path) -> tuple[str, str]:
    return "https://cdn.example/hosted.mp4", "https://cdn.example/thumb.jpg"


def failure_notice(slug: str, *, service: str, error: str, at: datetime) -> Finding:
    """One Buffer notice, matched to the upload line it contradicts."""
    return Finding(
        failure=BufferFailure(
            received_at=at,
            channel="eeveesshorts",
            service=service,
            attempted_at=at,
            error=error,
            caption="funniest kai cenat moments",
        ),
        upload=UploadRecord(at=at, slug=slug, title="Funniest Kai Cenat Moments"),
    )


@pytest.fixture
def posted_episode(tmp_path: Path, owner_risk):  # noqa: F811
    """One episode confirmed on both channels, through the real worker path."""
    owner_risk(True)
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    configured(state_dir, manifest_dir)
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    publisher = ServicePublisher()
    posted_at = plan.slots[0].scheduled_for + timedelta(minutes=1)

    result = run_due(
        state_dir,
        now=posted_at,
        private_producer=FakePrivateProducer(tmp_path / "private-stages"),
        publisher_factory=lambda _config: publisher,
        media_hoster=hoster,
    )

    assert result["result"] == "posted", result
    assert set(result["remote_posts"]) == set(CHANNELS)
    attempts = json.loads((state_dir / "publication-journal.json").read_text())
    claim_id, attempt = next(iter(attempts["attempts"].items()))
    slug = Path(attempt["media_file"]).parent.name
    return state_dir, slug, claim_id, posted_at, result


def journal_channel(state_dir: Path, claim_id: str, channel_id: str) -> dict:
    attempts = json.loads((state_dir / "publication-journal.json").read_text())
    return attempts["attempts"][claim_id]["channels"][channel_id]


def ledger(state_dir: Path) -> dict:
    return json.loads((state_dir / "delivery-reconcile.json").read_text())["failures"]


def test_a_channel_that_choked_on_the_upload_gets_the_same_bytes_once(
    posted_episode,
) -> None:
    state_dir, slug, claim_id, posted_at, first = posted_episode
    dead_post_id = first["remote_posts"][CHANNELS[1]]
    publisher = ServicePublisher()

    result = reconcile_deliveries(
        state_dir,
        now=posted_at + timedelta(hours=4),
        findings=[
            failure_notice(
                slug,
                service="Instagram",
                error=TRANSIENT,
                at=posted_at + timedelta(hours=1),
            )
        ],
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "reconciled", result
    assert result["requeued"] == [slug]
    assert result["post_calls"] == 1
    (request,) = publisher.post_requests
    assert request.channel_id == CHANNELS[1], (
        "the notice named Instagram; reposting to the other channel would put "
        "a video that is already live out a second time"
    )
    assert request.expected_sha256 == first["video_sha256"]
    assert request.title == first["topic"]
    # The repost is a distinct Buffer post, and the ledger says which one, so
    # the record does not have to be reconstructed from the channel later.
    entry = ledger(state_dir)["instagram:" + slug]
    assert entry["classification"] == "transient"
    assert entry["disposition"] == "repost_once"
    assert entry["undelivered_post_id"] == dead_post_id
    assert entry["repost_post_id"] == result["reposted"][slug] != dead_post_id


def test_the_same_notice_on_a_later_tick_does_not_repost_it_again(
    posted_episode,
) -> None:
    """The notice sits in his mailbox for days and the tick runs every fifteen
    minutes; the decision has to be durable or it is made ninety-six times."""
    state_dir, slug, _claim_id, posted_at, _first = posted_episode
    notice = failure_notice(
        slug,
        service="Instagram",
        error=TRANSIENT,
        at=posted_at + timedelta(hours=1),
    )
    first_publisher = ServicePublisher()
    reconcile_deliveries(
        state_dir,
        now=posted_at + timedelta(hours=4),
        findings=[notice],
        publisher_factory=lambda _config: first_publisher,
    )
    assert len(first_publisher.post_requests) == 1

    second_publisher = ServicePublisher()
    again = reconcile_deliveries(
        state_dir,
        now=posted_at + timedelta(hours=4, minutes=15),
        findings=[notice],
        publisher_factory=lambda _config: second_publisher,
    )

    assert again["result"] == "idle", again
    assert again["already_reconciled"] == ["instagram:" + slug]
    assert second_publisher.post_requests == []


def test_a_channel_that_judged_the_content_is_never_reposted(
    posted_episode,
) -> None:
    state_dir, slug, claim_id, posted_at, first = posted_episode
    publisher = ServicePublisher()

    result = reconcile_deliveries(
        state_dir,
        now=posted_at + timedelta(hours=4),
        findings=[
            failure_notice(
                slug,
                service="Instagram",
                error=POLICY,
                at=posted_at + timedelta(hours=1),
            )
        ],
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "reconciled", result
    assert result["requeued"] == []
    assert publisher.post_requests == []
    entry = ledger(state_dir)["instagram:" + slug]
    assert entry["classification"] == "policy"
    assert entry["disposition"] == "terminal"
    assert entry["undelivered_post_id"] == first["remote_posts"][CHANNELS[1]]
    # Nothing was queued, so the journal must still read as the delivery it
    # was: a terminal failure is not a channel waiting its turn.
    assert journal_channel(state_dir, claim_id, CHANNELS[1])["status"] == "confirmed"


def test_wording_nobody_has_read_is_treated_as_terminal(posted_episode) -> None:
    """An unrecognized notice is the one case where guessing costs a strike."""
    state_dir, slug, _claim_id, posted_at, _first = posted_episode
    publisher = ServicePublisher()

    result = reconcile_deliveries(
        state_dir,
        now=posted_at + timedelta(hours=4),
        findings=[
            failure_notice(
                slug,
                service="Instagram",
                error="Something the template has never said before",
                at=posted_at + timedelta(hours=1),
            )
        ],
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "reconciled", result
    assert publisher.post_requests == []
    assert ledger(state_dir)["instagram:" + slug]["classification"] == "unknown"
    assert ledger(state_dir)["instagram:" + slug]["disposition"] == "terminal"


def test_a_service_no_configured_channel_posts_to_reposts_nothing(
    posted_episode,
) -> None:
    """A notice this worker cannot resolve to one destination is not a licence
    to pick one."""
    state_dir, slug, _claim_id, posted_at, _first = posted_episode
    publisher = ServicePublisher()

    result = reconcile_deliveries(
        state_dir,
        now=posted_at + timedelta(hours=4),
        findings=[
            failure_notice(
                slug,
                service="TikTok",
                error=TRANSIENT,
                at=posted_at + timedelta(hours=1),
            )
        ],
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "reconciled", result
    assert publisher.post_requests == []
    entry = ledger(state_dir)["tiktok:" + slug]
    assert entry["disposition"] == "terminal"
    assert entry["channel_id"] is None
    assert "tiktok" in entry["detail"]


def test_reconciliation_refuses_to_repost_while_autonomy_is_switched_off(
    posted_episode,
) -> None:
    state_dir, slug, _claim_id, posted_at, _first = posted_episode
    configured(state_dir, state_dir / "manifests", enabled=False)
    publisher = ServicePublisher()

    result = reconcile_deliveries(
        state_dir,
        now=posted_at + timedelta(hours=4),
        findings=[
            failure_notice(
                slug,
                service="Instagram",
                error=TRANSIENT,
                at=posted_at + timedelta(hours=1),
            )
        ],
        publisher_factory=lambda _config: publisher,
    )

    assert result["result"] == "blocked", result
    assert publisher.post_requests == []
    assert not (state_dir / "delivery-reconcile.json").exists()


def test_the_ghost_buffer_still_calls_sent_stops_holding_its_lane(
    posted_episode,
) -> None:
    """The reason the dead post ID is recorded even when nothing is reposted.

    Buffer reports an undelivered post as "sent" forever, so the read-only
    cadence scan counts it as a real publish and holds that channel for three
    hours behind a video nobody can watch.
    """
    state_dir, slug, _claim_id, posted_at, first = posted_episode
    dead_post_id = first["remote_posts"][CHANNELS[1]]
    reconcile_deliveries(
        state_dir,
        now=posted_at + timedelta(hours=4),
        findings=[
            failure_notice(
                slug,
                service="Instagram",
                error=POLICY,
                at=posted_at + timedelta(hours=1),
            )
        ],
        publisher_factory=lambda _config: ServicePublisher(),
    )
    ghost = BufferScheduledPost(
        remote_post_id=dead_post_id,
        channel_id=CHANNELS[1],
        due_at=posted_at,
        status="sent",
    )

    excluded = worker_module._undelivered_remote_post_ids(state_dir)

    assert excluded == frozenset({dead_post_id})
    assert exclude_undelivered_posts((ghost,), excluded) == ()


def test_a_repost_does_not_push_the_next_slot_three_hours_out(
    posted_episode,
) -> None:
    """Requeueing touches the journal, and the cadence guard reads the journal.

    `_last_journal_anchor` picks the newest attempt by when it was last
    written, so a reconcile that stamps a four-hour-old attempt would look like
    a publish that just happened. Repairing one lost video must not cost the
    next scheduled one, and this is the assertion that keeps it that way.

    What changed on 2026-08-09 is only WHICH earlier timestamp it falls back to.
    It used to measure from the SLOT the attempt belongs to — the plan — and the
    owner's retry rule is explicit that the plan is not the clock: "from that
    time it's posted, it's a 3 hour cadence after that." So the anchor is now
    `posted_at`, when the video actually went out, which `_journal_finish`
    writes once and no reconcile is allowed to move. That is a minute later than
    the slot here and four hours earlier than the reconcile, which is the whole
    point: this test's real subject is that `reconciled_at` never becomes the
    anchor, and it still does not.
    """
    state_dir, slug, _claim_id, posted_at, _first = posted_episode
    reconciled_at = posted_at + timedelta(hours=4)

    reconcile_deliveries(
        state_dir,
        now=reconciled_at,
        findings=[
            failure_notice(
                slug,
                service="Instagram",
                error=TRANSIENT,
                at=posted_at + timedelta(hours=1),
            )
        ],
        publisher_factory=lambda _config: ServicePublisher(),
    )

    anchor = worker_module._last_journal_anchor(state_dir)
    assert anchor.source == "journal_post"
    assert anchor.spacing_at == posted_at
    assert anchor.observed_at >= reconciled_at


def test_an_unreadable_ledger_reports_no_exclusions_instead_of_raising(
    tmp_path: Path,
) -> None:
    """This is read inside the publish path; raising here would turn a corrupt
    bookkeeping file into a blocked slot."""
    state_dir = tmp_path / "state"
    state_dir.mkdir()
    (state_dir / "delivery-reconcile.json").write_text("{not json")

    assert worker_module._undelivered_remote_post_ids(state_dir) == frozenset()


def test_the_tick_can_reach_the_reconciler_from_the_command_line(
    tmp_path: Path,
) -> None:
    """The helpers existed and nothing called them; this is the wire.

    `daily.sh` drives this exact subcommand, and it reads the printed `result`
    rather than the exit status — so the payload has to reach stdout even on a
    tick that reposts nothing.
    """
    with mock.patch.object(
        worker_module,
        "reconcile_deliveries",
        return_value={"result": "idle", "post_calls": 0},
    ) as reconciler:
        cli.main(
            [
                "autonomy",
                "reconcile-deliveries",
                "--state-dir",
                str(tmp_path),
                "--days",
                "2",
            ]
        )

    reconciler.assert_called_once_with(Path(str(tmp_path)), days=2)


def test_a_failed_repost_exits_two_so_the_tick_can_say_so(tmp_path: Path) -> None:
    args = argparse.Namespace(state_dir=str(tmp_path), days=3)

    with mock.patch.object(
        worker_module,
        "reconcile_deliveries",
        return_value={"result": "failed", "post_calls": 1},
    ):
        with pytest.raises(SystemExit) as exit_code:
            cli.cmd_autonomy_reconcile_deliveries(args)

    assert exit_code.value.code == 2
