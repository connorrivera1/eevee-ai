"""He asked to be told when she uploads, and only the failures ever rang.

His words: "I want Eevee to let me know when she uploads new videos." An upload
he has to go and discover is one he cannot react to, and the whole point of a
channel that posts on its own is that he is not watching it post.

`daily.sh` has an `announce` call at the bottom for exactly this and it is dead
code — the posted, failed and blocked guards above it all exit first, so the
autonomous path has never reached it. Meanwhile the delivery-failure audit
rings, which left him hearing about the broken uploads and none of the good
ones. The notification belongs where the worker records the post: the same
receipts that put a line in `uploads.log` are what make "it is live" true.
"""

from __future__ import annotations

import sys
from datetime import datetime, time, timedelta
from pathlib import Path
from unittest import mock
from zoneinfo import ZoneInfo

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import autonomy_worker as worker_module
from rf.autonomy import AutonomyStateStore
from rf.autonomy_worker import default_config, load_config, run_due, save_config

from tests.test_autonomy_worker import (  # noqa: E402 - shares the suite's fakes
    CHANNELS,
    DAY,
    NEW_YORK,
    FakePrivateProducer,
    FakePublisher,
    owner_risk,  # noqa: F401 - re-exported fixture
)

SERVICES = {CHANNELS[0]: "youtube", CHANNELS[1]: "instagram"}


class ServicePublisher(FakePublisher):
    def channel_services(self) -> dict[str, str]:
        return dict(SERVICES)


def _configured(state_dir: Path, manifest_dir: Path):
    payload = default_config()
    payload["enabled"] = True
    payload["buffer_channel_ids"] = list(CHANNELS)
    payload["topics"] = ["Funniest Kai Cenat Moments"]
    payload["reviewed_manifest_dir"] = str(manifest_dir)
    payload["hosted_media"] = {}
    return save_config(state_dir, payload)


def _hoster(_stage_dir: Path) -> tuple[str, str]:
    return "https://cdn.example/hosted.mp4", "https://cdn.example/thumb.jpg"


def _run_one_slot(tmp_path: Path, publisher):
    state_dir = tmp_path / "state"
    manifest_dir = tmp_path / "manifests"
    manifest_dir.mkdir()
    _configured(state_dir, manifest_dir)
    config = load_config(state_dir)
    store = AutonomyStateStore(state_dir / "autonomy.json", policy=config.policy)
    plan = store.ensure_daily_plan(
        config.topics,
        now=datetime.combine(DAY, time(8), tzinfo=NEW_YORK),
    )
    return run_due(
        state_dir,
        now=plan.slots[0].scheduled_for + timedelta(minutes=1),
        private_producer=FakePrivateProducer(tmp_path / "private-stages"),
        publisher_factory=lambda _config: publisher,
        media_hoster=_hoster,
    )


def test_a_posted_slot_tells_him_once_and_names_the_channels(
    tmp_path: Path,
    owner_risk,  # noqa: F811
) -> None:
    owner_risk(True)
    announced: list[tuple] = []
    real = worker_module._announce_posted

    def spy(title, services, *, instant):
        announced.append((title, tuple(services)))
        return real(title, services, instant=instant)

    with mock.patch.object(worker_module, "_announce_posted", spy):
        result = _run_one_slot(tmp_path, ServicePublisher())

    assert result["result"] == "posted", result
    assert announced == [(result["topic"], ("instagram", "youtube"))], (
        "one post, one note: two destinations for the same episode are one "
        "upload as far as he is concerned"
    )
    assert result["announcement"] == (
        f"{result['topic']} is live on Instagram and YouTube."
    )


def test_a_slot_that_did_not_post_says_nothing(
    tmp_path: Path,
    owner_risk,  # noqa: F811
) -> None:
    """A note about an upload that did not happen is worse than silence."""
    owner_risk(True)
    with mock.patch.object(worker_module, "_announce_posted") as announce:
        result = _run_one_slot(
            tmp_path,
            ServicePublisher(fail_post_number=1),
        )

    assert result["result"] == "failed", result
    announce.assert_not_called()
    assert "announcement" not in result


def test_the_note_falls_back_to_the_connected_channels_when_unknowable(
    tmp_path: Path,
    owner_risk,  # noqa: F811
) -> None:
    """`channel_services` is optional on the Publisher seam, and a missing map
    degrades the sentence rather than guessing a network name."""
    owner_risk(True)

    result = _run_one_slot(tmp_path, FakePublisher())

    assert result["result"] == "posted", result
    assert result["announcement"] == (
        f"{result['topic']} is live on the connected channels."
    )


def test_the_note_reaches_him_through_a_single_osascript_notification(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """It runs from launchd, where the app may not be open, so the route is the
    same AppleScript the delivery-failure notice already uses."""
    monkeypatch.delenv("RANKFORGE_NO_NOTIFY", raising=False)
    afternoon = datetime.combine(DAY, time(15, 30), tzinfo=NEW_YORK)

    with mock.patch("subprocess.run") as spawned:
        body = worker_module._announce_posted(
            "Funniest Kai Cenat Moments",
            ("youtube", "tiktok"),
            instant=afternoon,
        )

    assert body == "Funniest Kai Cenat Moments is live on YouTube and TikTok."
    (call,) = [c for c in spawned.call_args_list if c.args[0][0] == "osascript"]
    assert body in call.args[0][-1]
    assert '"Eevee"' in call.args[0][-1]


def test_an_upload_that_lands_in_his_quiet_hours_does_not_ring(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Silent 00:00-08:00 is his rule, and the same one `daily.sh` applies to
    the delivery-failure notice. The sentence still comes back so the tick log
    keeps it."""
    monkeypatch.delenv("RANKFORGE_NO_NOTIFY", raising=False)
    small_hours = datetime.combine(DAY, time(2, 15), tzinfo=NEW_YORK)

    with mock.patch("subprocess.run") as spawned:
        body = worker_module._announce_posted(
            "Funniest Kai Cenat Moments",
            ("youtube",),
            instant=small_hours,
        )

    assert body == "Funniest Kai Cenat Moments is live on YouTube."
    assert spawned.call_args_list == []


def test_a_dead_notifier_never_turns_a_posted_slot_into_a_failed_one(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.delenv("RANKFORGE_NO_NOTIFY", raising=False)
    afternoon = datetime.combine(DAY, time(15, 30), tzinfo=ZoneInfo("America/New_York"))

    with mock.patch("subprocess.run", side_effect=OSError("osascript is missing")):
        body = worker_module._announce_posted(
            "Funniest Kai Cenat Moments",
            (),
            instant=afternoon,
        )

    assert body == "Funniest Kai Cenat Moments is live on the connected channels."
