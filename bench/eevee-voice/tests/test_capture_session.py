import importlib.util
import json
import os
import stat
import tempfile
import unittest
import wave
from pathlib import Path
from unittest.mock import Mock


VOICE_ROOT = Path(__file__).resolve().parents[1]


def load_module(name: str, filename: str):
    path = VOICE_ROOT / filename
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


CAPTURE = load_module("eevee_voice_capture_session", "capture_session.py")
PREPARE = load_module("eevee_voice_capture_prepare", "prepare_session.py")
REAL = load_module("eevee_voice_capture_real", "real_environment.py")


def write_test_wave(path: Path, seconds: int = 1, _device: str = "test") -> None:
    with wave.open(str(path), "wb") as recording:
        recording.setnchannels(1)
        recording.setsampwidth(2)
        recording.setframerate(CAPTURE.CAPTURE_RATE)
        recording.writeframes(b"\x00\x00" * CAPTURE.CAPTURE_RATE * seconds)


class CaptureSessionTests(unittest.TestCase):
    def plan(self, directory: Path):
        recording_root = directory / "private-recordings"
        runtime = directory / "eevee-desktop"
        runtime.write_bytes(b"voice-capture-runtime")
        value = PREPARE.build_plan("office", "v1", recording_root, 2, runtime)
        path = directory / "plan.json"
        path.write_text(json.dumps(value))
        return path, value, recording_root

    def capture(self, plan: Path, case: dict, recorder=write_test_wave):
        scenario = case["scenario"]
        return CAPTURE.capture_case(
            plan,
            case["id"],
            1,
            "test-device",
            CAPTURE.OWNER_CONSENT_TOKEN,
            (
                CAPTURE.OTHER_PEOPLE_CONSENT_TOKEN
                if scenario in CAPTURE.OTHER_PERSON_SCENARIOS
                else None
            ),
            (
                CAPTURE.PLAYBACK_RIGHTS_TOKEN
                if scenario in CAPTURE.PLAYBACK_SCENARIOS
                else None
            ),
            recorder=recorder,
            countdown_seconds=0,
            now_unix_ms=1_000,
        )

    def test_status_is_read_only_and_reports_the_next_fixed_protocol(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, _, recording_root = self.plan(directory)
            before = plan.read_bytes()
            status = CAPTURE.capture_status(plan)
            after = plan.read_bytes()
        self.assertEqual(status["planned"], 2 * len(PREPARE.REQUIRED_SCENARIOS))
        self.assertEqual(status["captured"], 0)
        self.assertEqual(status["pending"], status["planned"])
        self.assertEqual(status["next_case"]["id"], "chair-01")
        self.assertIn("Move a chair", status["next_case"]["protocol"])
        self.assertFalse(status["microphone_access_performed"])
        self.assertFalse(recording_root.exists())
        self.assertEqual(before, after)

    def test_missing_owner_consent_never_calls_the_recorder_or_creates_audio(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, value, recording_root = self.plan(directory)
            recorder = Mock()
            with self.assertRaisesRegex(ValueError, "exact Connor consent"):
                CAPTURE.capture_case(
                    plan,
                    value["cases"][0]["id"],
                    1,
                    "test-device",
                    "",
                    recorder=recorder,
                )
            persisted = json.loads(plan.read_text())
        recorder.assert_not_called()
        self.assertFalse(recording_root.exists())
        self.assertFalse(persisted["microphone_access_performed"])
        self.assertEqual(persisted["cases"][0]["capture_status"], "pending")

    def test_changed_runtime_is_rejected_before_opening_microphone(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, value, recording_root = self.plan(directory)
            Path(value["runtime_artifact"]["path"]).write_bytes(
                b"runtime-changed-after-plan"
            )
            recorder = Mock()
            with self.assertRaisesRegex(ValueError, "runtime artifact changed"):
                CAPTURE.capture_case(
                    plan,
                    value["cases"][0]["id"],
                    1,
                    "test-device",
                    CAPTURE.OWNER_CONSENT_TOKEN,
                    recorder=recorder,
                )
            recorder.assert_not_called()
            self.assertFalse(recording_root.exists())

    def test_other_people_and_playback_each_require_their_own_authority(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, value, _ = self.plan(directory)
            other = next(
                case
                for case in value["cases"]
                if case["scenario"] == "connor_to_other_person"
            )
            playback = next(
                case for case in value["cases"] if case["scenario"] == "music"
            )
            recorder = Mock()
            with self.assertRaisesRegex(ValueError, "other-person consent"):
                CAPTURE.capture_case(
                    plan,
                    other["id"],
                    1,
                    "test-device",
                    CAPTURE.OWNER_CONSENT_TOKEN,
                    recorder=recorder,
                )
            with self.assertRaisesRegex(ValueError, "playback-fixture rights"):
                CAPTURE.capture_case(
                    plan,
                    playback["id"],
                    1,
                    "test-device",
                    CAPTURE.OWNER_CONSENT_TOKEN,
                    recorder=recorder,
                )
        recorder.assert_not_called()

    def test_success_is_private_hashed_atomic_and_never_overwritten(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, value, _ = self.plan(directory)
            case = value["cases"][0]
            receipt = self.capture(plan, case)
            recording = Path(receipt["recording_path"])
            persisted = json.loads(plan.read_text())
            captured = next(item for item in persisted["cases"] if item["id"] == case["id"])
            with self.assertRaisesRegex(ValueError, "not pending"):
                self.capture(plan, case)

            self.assertTrue(recording.is_file())
            self.assertFalse(recording.is_symlink())
            self.assertEqual(stat.S_IMODE(recording.stat().st_mode), 0o600)
            self.assertEqual(receipt["recording_sha256"], CAPTURE.sha256_file(recording))
            self.assertTrue(receipt["microphone_access_performed"])
            self.assertFalse(receipt["passing_receipt_emitted"])
            self.assertEqual(captured["capture_status"], CAPTURE.CAPTURE_STATUS)
            self.assertEqual(captured["recording_sha256"], receipt["recording_sha256"])
            self.assertEqual(captured["consent"]["connor"], "confirmed")
            self.assertEqual(set(captured["expected"].values()), {None})
            self.assertEqual(set(captured["observed"].values()), {None})
            self.assertTrue(persisted["recording_started"])
            self.assertTrue(persisted["microphone_access_performed"])
            self.assertEqual(persisted["captured_case_count"], 1)

    def test_invalid_recorder_output_is_removed_without_claiming_capture(self):
        def invalid_recorder(path: Path, _seconds: int, _device: str):
            path.write_bytes(b"not a wave")

        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, value, _ = self.plan(directory)
            case = value["cases"][0]
            with self.assertRaisesRegex(ValueError, "readable WAV"):
                self.capture(plan, case, recorder=invalid_recorder)
            persisted = json.loads(plan.read_text())
            recording = Path(case["recording_path"])
            partials = list(recording.parent.glob("*.partial.wav")) if recording.parent.exists() else []
        self.assertFalse(recording.exists())
        self.assertEqual(partials, [])
        self.assertFalse(persisted["microphone_access_performed"])
        self.assertEqual(persisted["cases"][0]["capture_status"], "pending")

    def test_linked_plan_and_linked_output_fail_closed(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, _, _ = self.plan(directory)
            linked_plan = directory / "linked-plan.json"
            linked_plan.symlink_to(plan)
            with self.assertRaisesRegex(ValueError, "linked"):
                CAPTURE.capture_status(linked_plan)

            output_target = directory / "target.json"
            output_target.write_text("target")
            linked_output = directory / "review.json"
            linked_output.symlink_to(output_target)
            with self.assertRaisesRegex(ValueError, "overwrite"):
                CAPTURE._write_json_immutable(linked_output, {"unsafe": True})
            self.assertEqual(output_target.read_text(), "target")

    def test_linked_lock_and_nonregular_plan_fail_without_opening_microphone(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, value, _ = self.plan(directory)
            lock_target = directory / "lock-target.txt"
            lock_target.write_text("do not touch")
            lock_path = plan.with_suffix(plan.suffix + ".capture.lock")
            lock_path.symlink_to(lock_target)
            recorder = Mock()
            with self.assertRaisesRegex(ValueError, "capture lock.*linked"):
                CAPTURE.capture_case(
                    plan,
                    value["cases"][0]["id"],
                    1,
                    "test-device",
                    CAPTURE.OWNER_CONSENT_TOKEN,
                    recorder=recorder,
                )
            recorder.assert_not_called()
            self.assertEqual(lock_target.read_text(), "do not touch")

            fifo = directory / "plan-fifo"
            os.mkfifo(fifo)
            with self.assertRaisesRegex(ValueError, "not a regular file"):
                CAPTURE.capture_status(fifo)

    def test_tampered_capture_or_consent_state_is_rejected_before_recording(self):
        mutations = (
            lambda plan: plan["cases"][0]["consent"].update(connor="confirmed"),
            lambda plan: plan["cases"][0]["expected"].update(response=False),
            lambda plan: plan.update(microphone_access_performed=True),
            lambda plan: plan["cases"][0].update(capture_status="invented"),
        )
        for mutation in mutations:
            with self.subTest(mutation=mutation):
                with tempfile.TemporaryDirectory() as temporary:
                    directory = Path(temporary)
                    plan, value, _ = self.plan(directory)
                    mutation(value)
                    plan.write_text(json.dumps(value))
                    recorder = Mock()
                    with self.assertRaises(ValueError):
                        CAPTURE.capture_case(
                            plan,
                            value["cases"][0]["id"],
                            1,
                            "test-device",
                            CAPTURE.OWNER_CONSENT_TOKEN,
                            recorder=recorder,
                        )
                    recorder.assert_not_called()

    def test_raw_recording_target_inside_repository_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, value, _ = self.plan(directory)
            case = value["cases"][0]
            case["recording_path"] = str(
                CAPTURE.REPOSITORY_ROOT / "artifacts" / "forbidden-raw-audio.wav"
            )
            plan.write_text(json.dumps(value))
            recorder = Mock()
            with self.assertRaisesRegex(ValueError, "cannot be stored in the repository"):
                CAPTURE.capture_case(
                    plan,
                    case["id"],
                    1,
                    "test-device",
                    CAPTURE.OWNER_CONSENT_TOKEN,
                    recorder=recorder,
                )
            recorder.assert_not_called()

    def test_plan_replacement_during_capture_discards_new_audio(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, value, _ = self.plan(directory)
            original = plan.read_bytes()

            def replacing_recorder(path: Path, seconds: int, device: str) -> None:
                write_test_wave(path, seconds, device)
                replacement = directory / "replacement.json"
                replacement.write_bytes(original)
                replacement.replace(plan)

            case = value["cases"][0]
            with self.assertRaisesRegex(ValueError, "changed while"):
                self.capture(plan, case, recorder=replacing_recorder)
            recording = Path(case["recording_path"])
            persisted = json.loads(plan.read_text())

        self.assertFalse(recording.exists())
        self.assertFalse(persisted["microphone_access_performed"])
        self.assertEqual(persisted["cases"][0]["capture_status"], "pending")

    def test_review_export_requires_all_audio_and_remains_invalid_until_reviewed(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            plan, value, _ = self.plan(directory)
            output = directory / "review-draft.json"
            with self.assertRaisesRegex(ValueError, "every planned case"):
                CAPTURE.export_review_draft(plan, output)

            for case in value["cases"]:
                self.capture(plan, case)
            draft = CAPTURE.export_review_draft(plan, output)
            persisted = json.loads(output.read_text())
            validation_errors = REAL.validate(persisted, output.parent)
            output_mode = stat.S_IMODE(output.stat().st_mode)
            with self.assertRaisesRegex(ValueError, "overwrite"):
                CAPTURE.export_review_draft(plan, output)

        self.assertEqual(
            set(draft),
            {"schema_version", "environment", "runtime_artifact", "cases"},
        )
        self.assertFalse(draft["environment"]["stable"])
        self.assertTrue(draft["environment"]["owner_consent"])
        self.assertEqual(len(draft["cases"]), 2 * len(PREPARE.REQUIRED_SCENARIOS))
        self.assertTrue(
            all(
                case["expected"] == REAL.required_expected_outcome(case["scenario"])
                and set(case["observed"].values()) == {None}
                and case["ambient_tokens"] is None
                for case in draft["cases"]
            )
        )
        self.assertTrue(validation_errors)
        self.assertTrue(any("stable" in error for error in validation_errors))
        self.assertEqual(output_mode, 0o600)


if __name__ == "__main__":
    unittest.main()
