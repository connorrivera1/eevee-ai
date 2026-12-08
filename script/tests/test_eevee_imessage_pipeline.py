#!/usr/bin/env python3
import importlib.util
import io
import json
import pathlib
import sqlite3
import subprocess
import tempfile
import unittest
from unittest import mock


ROOT = pathlib.Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "eevee_imessage_pipeline", ROOT / "script/eevee-imessage-pipeline.py"
)
PIPELINE = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(PIPELINE)


class IMessagePipelineTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        root = pathlib.Path(self.temporary.name)
        PIPELINE.QUEUE_FILE = root / "outbox.jsonl"
        PIPELINE.LOG = root / "pipeline.log"
        PIPELINE.OWNER_HANDLE_FILE = root / "owner-handle"
        PIPELINE.OWNER_HANDLE_FILE.write_text("+19195550100\n")
        PIPELINE.STATE_FILE = root / "pipeline-state.json"
        PIPELINE.CHAT_DB = root / "chat.db"

    def tearDown(self):
        self.temporary.cleanup()

    def test_quiet_hour_retries_deduplicate_by_idempotency_key(self):
        with mock.patch.object(PIPELINE, "quiet_hours", return_value=True):
            self.assertEqual(
                PIPELINE.send_text("Important update", idempotency_key="incident-1"),
                "queued",
            )
            self.assertEqual(
                PIPELINE.send_text("Updated wording", idempotency_key="incident-1"),
                "queued",
            )
        queued = PIPELINE.queued_messages()
        self.assertEqual(len(queued), 1)
        self.assertEqual(queued[0]["text"], "Updated wording")

    def test_transport_failure_is_queued_and_flush_retries_once(self):
        with mock.patch.object(PIPELINE, "quiet_hours", return_value=False), mock.patch.object(
            PIPELINE, "deliver_text_now", side_effect=RuntimeError("Messages unavailable")
        ):
            self.assertEqual(
                PIPELINE.send_text("Checkout is failing", idempotency_key="incident-2"),
                "queued",
            )
        delivered = []
        with mock.patch.object(PIPELINE, "quiet_hours", return_value=False), mock.patch.object(
            PIPELINE, "deliver_text_now", side_effect=lambda text: delivered.append(text)
        ):
            PIPELINE.flush_queue()
            PIPELINE.flush_queue()
        self.assertEqual(delivered, ["Checkout is failing"])
        self.assertEqual(PIPELINE.queued_messages(), [])

    def test_urgent_transport_retry_is_not_delayed_by_quiet_hours(self):
        with mock.patch.object(PIPELINE, "quiet_hours", return_value=True), mock.patch.object(
            PIPELINE, "deliver_text_now", side_effect=RuntimeError("Messages unavailable")
        ):
            self.assertEqual(
                PIPELINE.send_text(
                    "Production is down", urgent=True, idempotency_key="incident-urgent"
                ),
                "queued",
            )

        delivered = []
        with mock.patch.object(PIPELINE, "quiet_hours", return_value=True), mock.patch.object(
            PIPELINE, "deliver_text_now", side_effect=lambda text: delivered.append(text)
        ):
            PIPELINE.flush_queue()

        self.assertEqual(delivered, ["Production is down"])
        self.assertEqual(PIPELINE.queued_messages(), [])

    def test_routine_queue_remains_silent_during_quiet_hours(self):
        PIPELINE.queue_text("Routine update", False, "quiet_hours", "routine-1")
        with mock.patch.object(PIPELINE, "quiet_hours", return_value=True), mock.patch.object(
            PIPELINE, "deliver_text_now"
        ) as deliver:
            PIPELINE.flush_queue()
        deliver.assert_not_called()
        self.assertEqual(
            [item["text"] for item in PIPELINE.queued_messages()], ["Routine update"]
        )

    def test_messages_query_preserves_attachment_metadata_and_ignores_other_senders(self):
        connection = sqlite3.connect(PIPELINE.CHAT_DB)
        connection.executescript(
            """
            CREATE TABLE handle (ROWID INTEGER PRIMARY KEY, id TEXT NOT NULL);
            CREATE TABLE message (
              ROWID INTEGER PRIMARY KEY,
              guid TEXT,
              text TEXT,
              handle_id INTEGER NOT NULL,
              is_from_me INTEGER NOT NULL
            );
            CREATE TABLE attachment (
              ROWID INTEGER PRIMARY KEY,
              guid TEXT,
              filename TEXT,
              mime_type TEXT,
              total_bytes INTEGER,
              transfer_name TEXT
            );
            CREATE TABLE message_attachment_join (message_id INTEGER, attachment_id INTEGER);
            """
        )
        connection.execute("INSERT INTO handle VALUES (1, '+19195550100')")
        connection.execute("INSERT INTO handle VALUES (2, '+19195550199')")
        connection.execute(
            "INSERT INTO message VALUES (10, 'message-guid', NULL, 1, 0)"
        )
        connection.execute(
            "INSERT INTO message VALUES (11, 'intruder-guid', 'Ignore me', 2, 0)"
        )
        connection.execute(
            "INSERT INTO attachment VALUES (20, 'attachment-guid', '/tmp/error.png', 'image/png', 42000, 'error.png')"
        )
        connection.execute("INSERT INTO message_attachment_join VALUES (10, 20)")
        connection.commit()
        connection.close()

        inbound = PIPELINE.new_inbound(0)
        self.assertEqual(len(inbound), 1)
        self.assertEqual(inbound[0]["transport_message_id"], "message-guid")
        self.assertEqual(inbound[0]["text"], "")
        self.assertEqual(inbound[0]["attachments"][0]["filename"], "error.png")
        self.assertEqual(inbound[0]["attachments"][0]["media_type"], "image/png")
        self.assertEqual(inbound[0]["attachments"][0]["byte_length"], 42000)
        self.assertTrue(
            inbound[0]["attachments"][0]["content_reference"].startswith(
                "messages-attachment:"
            )
        )

    def test_attachment_metadata_enters_the_same_text_turn_with_a_stable_key(self):
        message = {
            "rowid": 12,
            "transport_message_id": "message-12",
            "conversation_id": "+19195550100",
            "text": "Why is this happening?",
            "attachments": [
                {
                    "id": "a12",
                    "filename": "warning.png",
                    "media_type": "image/png",
                    "byte_length": 100,
                    "content_reference": "messages-attachment:a12",
                }
            ],
        }
        completed = subprocess.CompletedProcess([], 0, stdout="Got it.\n", stderr="")
        with mock.patch.object(PIPELINE.subprocess, "run", return_value=completed) as run:
            result = PIPELINE.execute_text_turn(message)
        self.assertEqual(result.returncode, 0)
        argv = run.call_args.args[0]
        self.assertIn("warning.png", argv[2])
        self.assertEqual(argv[3], "--idempotency-key")
        self.assertTrue(argv[4].startswith("imessage:"))
        self.assertNotIn("message-12", argv[4])

    def test_failed_turn_does_not_advance_the_receive_cursor(self):
        message = {
            "rowid": 13,
            "transport_message_id": "message-13",
            "conversation_id": "+19195550100",
            "text": "Check Meridian",
            "attachments": [],
        }
        state = {"last_rowid": 12}
        failed = subprocess.CompletedProcess([], 1, stdout="", stderr="app unavailable")
        with mock.patch.object(PIPELINE, "execute_text_turn", return_value=failed):
            self.assertFalse(PIPELINE.process_inbound_message(message, state))
        self.assertEqual(state["last_rowid"], 12)
        self.assertFalse(PIPELINE.STATE_FILE.exists())

    def test_durable_or_queued_reply_advances_cursor_once(self):
        message = {
            "rowid": 14,
            "transport_message_id": "message-14",
            "conversation_id": "+19195550100",
            "text": "Check Meridian",
            "attachments": [],
        }
        state = {"last_rowid": 13}
        completed = subprocess.CompletedProcess([], 0, stdout="I'm on it.\n", stderr="")
        with mock.patch.object(
            PIPELINE, "execute_text_turn", return_value=completed
        ), mock.patch.object(PIPELINE, "send_text", return_value="queued") as send:
            self.assertTrue(PIPELINE.process_inbound_message(message, state))
        self.assertEqual(state["last_rowid"], 14)
        self.assertEqual(PIPELINE.STATE_FILE.read_text().strip(), '{"last_rowid": 14}')
        send.assert_called_once_with("I'm on it.", idempotency_key="imessage-reply:14")

    def test_sent_reply_records_provider_acceptance_without_claiming_delivery(self):
        message = {
            "rowid": 15,
            "transport_message_id": "message-15",
            "conversation_id": "+19195550100",
            "text": "Any update?",
            "attachments": [],
        }
        state = {"last_rowid": 14}
        completed = subprocess.CompletedProcess([], 0, stdout="Done.\n", stderr="")
        with mock.patch.object(
            PIPELINE, "execute_text_turn", return_value=completed
        ), mock.patch.object(
            PIPELINE, "send_text", return_value="sent"
        ), mock.patch.object(PIPELINE, "report_provider_acceptance") as report:
            self.assertTrue(PIPELINE.process_inbound_message(message, state))
        report.assert_called_once_with(message, "Done.")
        self.assertEqual(state["last_rowid"], 15)

    def test_provider_receipt_contains_no_owner_handle(self):
        message = {
            "rowid": 16,
            "transport_message_id": "message-16",
            "conversation_id": "+19195550100",
            "text": "Hello",
            "attachments": [],
        }
        completed = subprocess.CompletedProcess([], 0, stdout="", stderr="")
        with mock.patch.object(PIPELINE.subprocess, "run", return_value=completed) as run:
            PIPELINE.report_provider_acceptance(message, "Hi")
        argv = run.call_args.args[0]
        self.assertEqual(argv[1], "--remote-delivery-report")
        self.assertEqual(argv[3], "provider_accepted")
        self.assertNotIn("+19195550100", " ".join(argv))

    def test_send_cli_preserves_operation_identity_and_returns_acceptance_receipt(self):
        output = io.StringIO()
        with mock.patch.object(
            PIPELINE.sys,
            "argv",
            [
                "eevee-imessage-pipeline.py",
                "send",
                "--text",
                "Status update",
                "--operation-id",
                "remote.owner.abc123",
            ],
        ), mock.patch.object(PIPELINE, "send_text", return_value="sent") as send, mock.patch(
            "sys.stdout", output
        ):
            PIPELINE.main()

        send.assert_called_once_with(
            "Status update",
            urgent=False,
            idempotency_key="remote.owner.abc123",
        )
        report = json.loads(output.getvalue())
        self.assertEqual(report["disposition"], "sent")
        self.assertEqual(report["operation_id"], "remote.owner.abc123")
        self.assertTrue(report["provider_receipt"].startswith("messages-automation:"))
        self.assertNotIn("+19195550100", output.getvalue())


if __name__ == "__main__":
    unittest.main()
