from __future__ import annotations

import argparse
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from datetime import datetime
from io import StringIO
from pathlib import Path
from unittest import mock
from zoneinfo import ZoneInfo

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import autonomy_worker, cli, publish, sourcing


class CliContractTests(unittest.TestCase):
    def test_channel_truth_never_calls_an_overdue_slot_next(self) -> None:
        plans = {
            "2026-08-10": {
                "topic": "Funniest Jynxzi Moments",
                "slots": [
                    {
                        "scheduled_for": "2026-08-10T13:20:00-04:00",
                        "status": "failed",
                        "topic": "Funniest CoryxKenshin Moments",
                        "claim": {"id": "cory-claim"},
                        "attempts": [],
                        "resolution": {
                            "kind": "failed",
                            "reason": "uncertain_previous_attempt: worker stopped",
                        },
                    },
                    {
                        "scheduled_for": "2026-08-10T16:20:00-04:00",
                        "status": "planned",
                        "topic": "Funniest Lacy Moments",
                        "attempts": [
                            {"reason": "automatic sourcing produced 0 clips"},
                            {"reason": "automatic sourcing produced 0 clips"},
                        ],
                        "next_attempt_at": "2026-08-10T21:15:00+00:00",
                    },
                    {
                        "scheduled_for": "2026-08-10T19:20:00-04:00",
                        "status": "planned",
                        "topic": "Funniest Markiplier Moments",
                        "attempts": [],
                    },
                ],
            }
        }
        now = datetime(
            2026, 8, 10, 17, 7, tzinfo=ZoneInfo("America/New_York")
        )

        truth = cli._channel_schedule_truth(
            plans,
            {"timezone": "America/New_York"},
            now=now,
        )

        self.assertEqual(
            truth["next_scheduled"]["topic"], "Funniest Markiplier Moments"
        )
        self.assertGreater(
            datetime.fromisoformat(truth["next_scheduled"]["at"]), now
        )
        self.assertEqual(truth["next_up"]["kind"], "overdue_recovery")
        self.assertEqual(truth["next_up"]["topic"], "Funniest Lacy Moments")
        self.assertEqual(truth["next_up"]["timing"], "retry_scheduled")
        self.assertGreater(
            datetime.fromisoformat(truth["next_up"]["at"]), now
        )
        self.assertEqual(
            truth["active_recovery"]["topic"], "Funniest Lacy Moments"
        )
        self.assertEqual(
            truth["active_recovery"]["temporal_state"], "retry_waiting"
        )
        self.assertEqual(truth["active_recovery"]["attempt_count"], 2)
        self.assertEqual(
            truth["terminal_failures"][0]["topic"],
            "Funniest CoryxKenshin Moments",
        )
        self.assertTrue(truth["terminal_failures"][0]["failure_terminal"])
        self.assertFalse(truth["terminal_failures"][0]["recovery_active"])

    def test_new_project_defaults_to_a_one_minute_top_five(self) -> None:
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(
            cli, "PROJECTS_DIR", Path(directory) / "projects"
        ):
            args = argparse.Namespace(
                topic="Funniest CoryxKenshin Moments",
                count=3,
                platform="tiktok",
                privacy="private",
                experiment_profile=None,
            )
            with redirect_stdout(StringIO()):
                project = cli.cmd_new(args)

            payload = json.loads((project / "project.json").read_text())

        self.assertEqual(payload["count"], 5)
        self.assertEqual(payload["experiment"]["experiment_id"], "top5-minute-core")
        self.assertEqual(payload["experiment"]["duration_band"], "60_65")
        self.assertGreaterEqual(payload["experiment"]["target_duration_seconds"], 60)

    def test_source_uses_curated_manifest_when_supplied(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            project = Path(directory)
            manifest = project / "manifest.json"
            manifest.write_text("[]")
            (project / "project.json").write_text(json.dumps({
                "topic": "Ranking Funniest Pranks Ever",
                "count": 5,
            }))
            args = argparse.Namespace(
                project=str(project),
                manifest=str(manifest),
                query_extra="ignored",
            )

            with mock.patch.object(
                sourcing,
                "source_clips_from_manifest",
                return_value=[],
            ) as curated, mock.patch.object(
                sourcing, "source_clips"
            ) as automatic:
                cli.cmd_source(args)

            curated.assert_called_once_with(project, manifest, 5)
            automatic.assert_not_called()

    def test_pending_forwards_exact_slug_and_receipt(self) -> None:
        args = argparse.Namespace(
            project="ranking-pranks-20260725",
            approval_id="receipt-id",
        )

        with mock.patch.object(publish, "publish_pending", return_value=1) as pending:
            cli.cmd_pending(args)

        pending.assert_called_once_with(
            slug="ranking-pranks-20260725",
            approval_id="receipt-id",
        )

    def test_approve_prints_the_created_receipt(self) -> None:
        args = argparse.Namespace(
            project="ranking-pranks-20260725",
            sha256="a" * 64,
            privacy="private",
            approved_by="Connor",
        )

        with mock.patch.object(
            publish,
            "approve_staged",
            return_value="receipt-id",
        ) as approve:
            output = StringIO()
            with redirect_stdout(output):
                cli.cmd_approve(args)

        approve.assert_called_once_with(
            cli.OUTBOX_DIR / "ranking-pranks-20260725",
            expected_sha256="a" * 64,
            privacy="private",
            approved_by="Connor",
        )
        self.assertEqual(output.getvalue().strip(), "receipt-id")

    def test_autonomy_status_prints_the_worker_report(self) -> None:
        state_dir = Path("/tmp/friday-autonomy-test")
        args = argparse.Namespace(state_dir=str(state_dir))

        with mock.patch.object(
            autonomy_worker,
            "status",
            return_value={"result": "idle", "post_calls": 0},
        ) as status:
            output = StringIO()
            with redirect_stdout(output):
                cli.cmd_autonomy_status(args)

        status.assert_called_once_with(state_dir)
        self.assertEqual(
            json.loads(output.getvalue()),
            {"result": "idle", "post_calls": 0},
        )

    def test_autonomy_init_writes_only_non_secret_destination_config(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as directory:
            args = argparse.Namespace(
                state_dir=directory,
                organization_id="org-1",
                channel_id=["channel-1", "channel-1"],
                topic=["Ranking Fresh Clips", "Ranking Fresh Clips"],
            )
            output = StringIO()

            with redirect_stdout(output):
                cli.cmd_autonomy_init(args)

            payload = json.loads((Path(directory) / "config.json").read_text())
            report = json.loads(output.getvalue())
            self.assertEqual(payload["buffer_channel_ids"], ["channel-1"])
            self.assertEqual(payload["topics"], ["Ranking Fresh Clips"])
            self.assertEqual(report["buffer_channel_ids"], ["channel-1"])
            self.assertNotIn("api_key", json.dumps(payload).casefold())


if __name__ == "__main__":
    unittest.main()
