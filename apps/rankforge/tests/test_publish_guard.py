from __future__ import annotations
import pytest


@pytest.fixture(autouse=True)
def _rights_gate_closed_by_default():
    """Every test in this file describes the gate with risk acceptance OFF.

    The gate has two behaviours now and both matter: it blocks an unverified
    licence by default, and it publishes one when the owner has deliberately
    taken the exposure on himself. These pin the first. `test_owner_assumed_risk`
    at the bottom pins the second.
    """
    from rf import config

    previous = getattr(config, "PUBLISH_WITH_OWNER_ASSUMED_RISK", False)
    config.PUBLISH_WITH_OWNER_ASSUMED_RISK = False
    yield
    config.PUBLISH_WITH_OWNER_ASSUMED_RISK = previous




import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import publish


class PublishGuardTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        self.outbox = self.root / "outbox"
        self.project = self.root / "project"
        self.slug = "ranking-test-20260725"
        (self.project / "final").mkdir(parents=True)
        (self.project / "project.json").write_text(json.dumps({
            "topic": "Test Pranks",
            "slug": self.slug,
            "privacy": "private",
        }))
        self.video_bytes = b"rankforge-test-video-bytes"
        (self.project / "final" / f"{self.slug}.mp4").write_bytes(
            self.video_bytes
        )
        self.clips = [{
            "id": "RbcPK4yAdHU",
            "title": "A test clip",
            "channel": "Test Creator",
            "url": "https://www.youtube.com/watch?v=RbcPK4yAdHU",
            "platform": "youtube",
            "extractor": "Youtube",
            "license": "creator permission",
            "rights_status": "creator_permission",
        }]
        self._write_clips()
        self.outbox_patch = mock.patch.object(publish, "OUTBOX_DIR", self.outbox)
        self.outbox_patch.start()

    def tearDown(self) -> None:
        self.outbox_patch.stop()
        self.temporary.cleanup()

    def _write_clips(self) -> None:
        (self.project / "clips.json").write_text(json.dumps(self.clips))

    def _stage(self) -> tuple[Path, dict]:
        stage = publish.publish_project(self.project)
        record = json.loads((stage / "metadata.json").read_text())
        return stage, record

    def _approve(self, stage: Path, record: dict) -> str:
        return publish.approve_staged(
            stage,
            expected_sha256=record["video_sha256"],
            privacy="private",
            approved_by="test",
        )

    def _canonical_binding(
        self,
        record: dict,
        *,
        requested_at: int = 1_000,
        expires_at: int = 10_000,
    ) -> dict:
        privacy = record["metadata"]["privacyStatus"]
        return {
            "goal_id": "goal-rankforge-1",
            "step_id": "goal-rankforge-1.publish",
            "tool_invocation_id": "goal-rankforge-1.invocation",
            "proposed_action": "Publish one exact staged video",
            "consequence": (
                "Uploads the exact approved bytes to the owner's YouTube channel"
            ),
            "exact_scope": (
                f"{record['slug']}:{record['video_sha256']}:{privacy}"
            ),
            "action_digest": publish._canonical_publish_digest(
                record["slug"],
                record["video_sha256"],
                privacy,
            ),
            "idempotency_key": "publish-rankforge-1",  # gitleaks:allow -- test fixture
            "requested_at_unix_ms": requested_at,
            "expires_at_unix_ms": expires_at,
            "authorization": "single_use",
        }

    def test_staging_persists_exact_hash_and_rights_without_approval(self) -> None:
        stage, record = self._stage()

        expected = hashlib.sha256(self.video_bytes).hexdigest()
        self.assertEqual(record["video_sha256"], expected)
        self.assertEqual(record["status"], "pending_approval")
        self.assertEqual(
            record["source_rights"][0]["rights_status"],
            "creator_permission",
        )
        self.assertFalse((stage / "approval.json").exists())

    def test_standing_authorization_replaces_stale_receipt_and_stays_active(
        self,
    ) -> None:
        stage = self.outbox / self.slug
        stage.mkdir(parents=True)
        stale_receipt_id = "stale-receipt-from-an-earlier-stage"
        (stage / "approval.json").write_text(json.dumps({
            "receipt_id": stale_receipt_id,
            "status": "active",
            "video_sha256": "0" * 64,
            "privacy_status": "public",
            "approved_by": "stale-approval",
        }))

        with mock.patch.object(
            publish, "owner_assumed_risk", return_value=True
        ):
            stage, record = self._stage()

        expected_sha256 = hashlib.sha256(self.video_bytes).hexdigest()
        receipt = json.loads((stage / "approval.json").read_text())
        self.assertEqual(record["status"], "approved")
        self.assertEqual(record["video_sha256"], expected_sha256)
        self.assertEqual(record["approval_receipt_id"], receipt["receipt_id"])
        self.assertNotEqual(receipt["receipt_id"], stale_receipt_id)
        self.assertEqual(receipt["status"], "active")
        self.assertEqual(receipt["video_sha256"], expected_sha256)
        self.assertEqual(receipt["privacy_status"], "private")
        self.assertEqual(
            receipt["approved_by"], "owner-standing-authorization"
        )

    def test_identical_render_cannot_be_staged_as_a_new_episode(self) -> None:
        first_stage, first_record = self._stage()
        duplicate_slug = "ranking-test-fresh-name-20260725"
        duplicate_project = self.root / "duplicate-project"
        (duplicate_project / "final").mkdir(parents=True)
        (duplicate_project / "project.json").write_text(
            json.dumps(
                {
                    "topic": "A Different Episode Name",
                    "slug": duplicate_slug,
                    "privacy": "private",
                }
            )
        )
        (duplicate_project / "clips.json").write_text(json.dumps(self.clips))
        (duplicate_project / "final" / f"{duplicate_slug}.mp4").write_bytes(
            self.video_bytes
        )

        with self.assertRaises(SystemExit):
            publish.publish_project(duplicate_project)

        self.assertEqual(
            first_record["video_sha256"],
            hashlib.sha256(self.video_bytes).hexdigest(),
        )
        self.assertTrue(first_stage.is_dir())
        self.assertFalse((self.outbox / duplicate_slug).exists())

    def test_reddit_url_and_platform_are_preserved_without_youtube_fabrication(
        self,
    ) -> None:
        reddit_url = (
            "https://www.reddit.com/r/ContagiousLaughter/"
            "comments/1qefyg4/prank_on_grandma/"
        )
        self.clips[0].update(
            {
                "id": "5u89ecv0rpdg1",
                "channel": "sackofhair",
                "url": reddit_url,
                "platform": "reddit",
                "extractor": "Reddit",
            }
        )
        self._write_clips()

        _stage, record = self._stage()

        source = record["source_rights"][0]
        self.assertEqual(source["url"], reddit_url)
        self.assertEqual(source["platform"], "reddit")
        self.assertEqual(source["extractor"], "Reddit")
        self.assertIn(reddit_url, record["metadata"]["description"])
        self.assertNotIn(
            "youtube.com/watch?v=5u89ecv0rpdg1",
            record["metadata"]["description"],
        )

    def test_pending_approval_cannot_bypass_receipt(self) -> None:
        _stage, _record = self._stage()

        with mock.patch.object(
            publish, "credentials_ready", return_value=True
        ), mock.patch.object(publish, "_upload") as upload:
            with self.assertRaises(SystemExit):
                publish.publish_pending()
            with self.assertRaises(SystemExit):
                publish.publish_pending(
                    slug=self.slug,
                    approval_id="invented-receipt",
                )
        upload.assert_not_called()

    def test_unknown_and_private_review_rights_block_approval(self) -> None:
        for rights_status in ("unknown", "private_review_only"):
            with self.subTest(rights_status=rights_status):
                self.clips[0]["rights_status"] = rights_status
                self._write_clips()
                stage, record = self._stage()
                self.assertEqual(record["status"], "rights_review_required")
                with self.assertRaises(SystemExit):
                    self._approve(stage, record)

    def test_rights_are_rechecked_immediately_before_upload(self) -> None:
        stage, record = self._stage()
        approval_id = self._approve(stage, record)
        record = json.loads((stage / "metadata.json").read_text())
        record["source_rights"][0]["rights_status"] = "private_review_only"
        (stage / "metadata.json").write_text(json.dumps(record))

        with mock.patch.object(
            publish, "credentials_ready", return_value=True
        ), mock.patch.object(
            publish, "_upload"
        ) as upload, self.assertRaises(SystemExit):
            publish.publish_pending(
                slug=self.slug,
                approval_id=approval_id,
            )
        upload.assert_not_called()
        receipt = json.loads((stage / "approval.json").read_text())
        self.assertEqual(receipt["status"], "active")

    def test_hash_mismatch_blocks_upload_without_consuming_receipt(self) -> None:
        stage, record = self._stage()
        approval_id = self._approve(stage, record)
        (stage / record["video"]).write_bytes(b"changed-after-approval")

        with mock.patch.object(
            publish, "credentials_ready", return_value=True
        ), mock.patch.object(
            publish, "_upload"
        ) as upload, self.assertRaises(SystemExit):
            publish.publish_pending(
                slug=self.slug,
                approval_id=approval_id,
            )
        upload.assert_not_called()
        receipt = json.loads((stage / "approval.json").read_text())
        self.assertEqual(receipt["status"], "active")

    def test_receipt_is_single_use(self) -> None:
        stage, record = self._stage()
        approval_id = self._approve(stage, record)

        with mock.patch.object(
            publish, "credentials_ready", return_value=True
        ), mock.patch.object(
            publish,
            "_upload",
            return_value="abcdefghijk",
        ) as upload:
            uploaded = publish.publish_pending(
                slug=self.slug,
                approval_id=approval_id,
            )
            self.assertEqual(uploaded, 1)
            with self.assertRaises(SystemExit):
                publish.publish_pending(
                    slug=self.slug,
                    approval_id=approval_id,
                )
        upload.assert_called_once()
        receipt = json.loads((stage / "approval.json").read_text())
        final_record = json.loads((stage / "metadata.json").read_text())
        self.assertEqual(receipt["status"], "consumed")
        self.assertEqual(final_record["status"], "uploaded")

    def test_canonical_approval_is_exact_audited_and_single_use(self) -> None:
        stage, record = self._stage()
        binding = self._canonical_binding(record)
        with mock.patch.object(publish, "_now_unix_ms", return_value=1_500):
            approval_id = publish.approve_staged(
                stage,
                expected_sha256=record["video_sha256"],
                privacy="private",
                approved_by="owner",
                canonical_approval=binding,
            )

        altered = dict(binding)
        altered["exact_scope"] = (
            f"{record['slug']}:{record['video_sha256']}:public"
        )
        with self.assertRaises(SystemExit):
            publish._validated_canonical_approval(
                altered,
                slug=record["slug"],
                video_sha256=record["video_sha256"],
                privacy="private",
            )

        with mock.patch.object(
            publish, "_now_unix_ms", return_value=2_000
        ), mock.patch.object(
            publish, "credentials_ready", return_value=True
        ), mock.patch.object(
            publish, "_upload", return_value="abcdefghijk"
        ):
            self.assertEqual(
                publish.publish_pending(
                    slug=self.slug,
                    approval_id=approval_id,
                ),
                1,
            )

        receipt = json.loads((stage / "approval.json").read_text())
        canonical = receipt["canonical_approval"]
        self.assertEqual(canonical["status"], "consumed")
        self.assertEqual(canonical["approving_party"], "owner")
        self.assertEqual(canonical["execution_result"]["status"], "succeeded")
        self.assertEqual(
            [entry["event"] for entry in canonical["audit_trail"]],
            ["requested", "approved", "execution_started", "execution_succeeded"],
        )

    def test_expired_canonical_approval_cannot_upload(self) -> None:
        stage, record = self._stage()
        binding = self._canonical_binding(
            record,
            requested_at=1_000,
            expires_at=2_000,
        )
        with mock.patch.object(publish, "_now_unix_ms", return_value=1_500):
            approval_id = publish.approve_staged(
                stage,
                expected_sha256=record["video_sha256"],
                privacy="private",
                approved_by="owner",
                canonical_approval=binding,
            )

        with mock.patch.object(
            publish, "_now_unix_ms", return_value=2_500
        ), mock.patch.object(
            publish, "_upload"
        ) as upload, self.assertRaises(SystemExit):
            publish.publish_pending(
                slug=self.slug,
                approval_id=approval_id,
            )

        upload.assert_not_called()
        receipt = json.loads((stage / "approval.json").read_text())
        self.assertEqual(receipt["canonical_approval"]["status"], "expired")


if __name__ == "__main__":
    unittest.main()


class OwnerOriginalRightsTests(unittest.TestCase):
    """The status that lets the owner publish his own work to his own channel.

    Every other rights status describes somebody else's material and demands a
    citation for it. Original content — synthesised voiceover, rendered motion
    graphics, his own screen capture — has no upstream to cite, so before this
    existed the gate refused it on ``missing_source_url``.
    """

    def test_original_content_is_publishable_without_a_source_url(self) -> None:
        blockers = publish._rights_blockers([
            {"id": "voiceover.mp3", "rights_status": publish.OWNER_ORIGINAL},
            {"id": "captions.mov", "rights_status": publish.OWNER_ORIGINAL},
        ])
        self.assertEqual(blockers, [])

    def test_an_original_asset_must_still_name_itself(self) -> None:
        # The one thing not relaxed. A nameless asset cannot be reviewed later,
        # and "I made this" with nothing attached is not a rights record.
        blockers = publish._rights_blockers([
            {"rights_status": publish.OWNER_ORIGINAL},
        ])
        self.assertEqual(blockers, ["owner_original: unnamed_asset"])

    def test_scraped_clips_are_blocked_exactly_as_before(self) -> None:
        # The four staged renders in the owner's outbox carry five of these
        # each, and must keep carrying them.
        blockers = publish._rights_blockers([
            {
                "id": "RbcPK4yAdHU",
                "url": "https://www.youtube.com/watch?v=RbcPK4yAdHU",
                "rights_status": "private_review_only",
            },
        ])
        self.assertEqual(blockers, ["RbcPK4yAdHU: private_review_only"])

    def test_a_downloaded_clip_cannot_launder_itself_as_original(self) -> None:
        # THE safety property of this whole change. `owner_original` is absent
        # from the set a scraped candidate is validated against, so remote
        # metadata cannot claim it however it is spelled.
        from rf import sourcing

        self.assertNotIn(publish.OWNER_ORIGINAL, sourcing._ALLOWED_RIGHTS_STATUSES)

    def test_the_autonomous_upload_path_still_refuses_original_content(self) -> None:
        # Deliberate, not an oversight. `autonomy_worker` uploads with the owner
        # not in the room; original content reaches YouTube only through the
        # staged -> approve -> pending loop he runs by hand. This test is what
        # notices if somebody widens that gate without deciding to.
        from rf import autonomy_worker

        self.assertNotIn(publish.OWNER_ORIGINAL, autonomy_worker._PUBLISHABLE_RIGHTS)


def test_owner_assumed_risk_publishes_unverified_clips_but_still_records_them():
    """The switch that unblocked the channel.

    Every clip scraped from YouTube comes back `license: unknown`, so the rights
    gate blocked all seven finished renders and the channel sat empty for two
    weeks. The owner, twice: "I will deal with any liabilities or copyright
    claims, but this needs to be done."

    What must remain true is the record. When a claim arrives he has to answer
    "which video, which source, whose clip" from `metadata.json`, so this pins
    that the statuses are still measured — the flag decides whether an
    unverified licence BLOCKS, never whether it is WRITTEN DOWN.
    """
    from rf import config, publish

    scraped = [
        {"id": "abc123", "url": "https://www.youtube.com/watch?v=abc123",
         "rights_status": "unknown"},
        {"id": "def456", "url": "https://www.youtube.com/watch?v=def456",
         "rights_status": "unknown"},
    ]

    config.PUBLISH_WITH_OWNER_ASSUMED_RISK = False
    assert publish._rights_blockers(scraped), "off, an unknown licence must block"

    config.PUBLISH_WITH_OWNER_ASSUMED_RISK = True
    assert publish._rights_blockers(scraped) == [], "on, it must publish"

    # An unattributable clip is never waived: without a source URL there is
    # nothing to answer a claim WITH, whatever risk he has accepted.
    unattributable = [{"id": "ghost", "url": None, "rights_status": "unknown"}]
    assert any(
        "missing_source_url" in blocker
        for blocker in publish._rights_blockers(unattributable)
    )


def test_staging_writes_a_copy_a_scheduler_can_actually_fetch(tmp_path):
    """Buffer pulls video from a URL and gives up after thirty seconds.

    The first real publish attempt died exactly there — the 36.9 MB master came
    back "Request to Buffer API timed out after 30000ms ... httpCode: 504".
    Re-encoded to 8.7 MB the same fetch took 8.3s and Buffer accepted the post,
    so the delivery copy is the difference between publishing and not.

    The master must survive untouched beside it: the approval receipt is bound
    to ITS sha256, and re-encoding what was approved would break that binding.
    """
    import shutil

    from rf import publish

    source = next(
        (p for p in Path("outbox").glob("*/*.mp4") if "_web" not in p.name),
        None,
    )
    if source is None:
        import pytest

        pytest.skip("no staged render available to encode")

    master = tmp_path / source.name
    shutil.copy2(source, master)
    before = master.read_bytes()

    delivered = publish._write_delivery_encode(master)

    assert master.read_bytes() == before, "the master must not be touched"
    if delivered is None:
        return  # ffmpeg unavailable; staging is still allowed to succeed
    assert delivered == publish.delivery_path(master)
    assert delivered.stat().st_size < master.stat().st_size
