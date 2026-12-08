#!/usr/bin/env python3
"""Capture one explicitly authorized EEVEE-VOICE-BENCH case locally.

The status and export commands never open a microphone. The capture command
requires exact consent tokens and records only the named case from an existing
plan. It never overwrites audio or a review draft.
"""

from __future__ import annotations

import argparse
import fcntl
import hashlib
import importlib.util
import json
import os
import shutil
import stat
import subprocess
import sys
import time
import uuid
import wave
from pathlib import Path
from typing import Any, Callable


OWNER_CONSENT_TOKEN = "CONFIRMED_BY_CONNOR"
OTHER_PEOPLE_CONSENT_TOKEN = "DOCUMENTED_CONSENT"
PLAYBACK_RIGHTS_TOKEN = "LAWFUL_TEST_FIXTURE"
CAPTURE_STATUS = "captured_pending_review"
MIN_CAPTURE_SECONDS = 1
MAX_CAPTURE_SECONDS = 300
CAPTURE_RATE = 16_000
REPOSITORY_ROOT = Path(__file__).resolve().parents[2]

_REAL_ENVIRONMENT_PATH = Path(__file__).resolve().with_name("real_environment.py")
_REAL_ENVIRONMENT_SPEC = importlib.util.spec_from_file_location(
    "eevee_voice_capture_real_environment",
    _REAL_ENVIRONMENT_PATH,
)
if _REAL_ENVIRONMENT_SPEC is None or _REAL_ENVIRONMENT_SPEC.loader is None:
    raise RuntimeError(f"unable to load real-environment contract: {_REAL_ENVIRONMENT_PATH}")
_REAL_ENVIRONMENT = importlib.util.module_from_spec(_REAL_ENVIRONMENT_SPEC)
_REAL_ENVIRONMENT_SPEC.loader.exec_module(_REAL_ENVIRONMENT)

_PREPARE_PATH = Path(__file__).resolve().with_name("prepare_session.py")
_PREPARE_SPEC = importlib.util.spec_from_file_location(
    "eevee_voice_capture_prepare_session",
    _PREPARE_PATH,
)
if _PREPARE_SPEC is None or _PREPARE_SPEC.loader is None:
    raise RuntimeError(f"unable to load capture-plan contract: {_PREPARE_PATH}")
_PREPARE = importlib.util.module_from_spec(_PREPARE_SPEC)
_PREPARE_SPEC.loader.exec_module(_PREPARE)

EXPECTED_OUTCOME_KEYS = _REAL_ENVIRONMENT.EXPECTED_OUTCOME_KEYS
OBSERVED_OUTCOME_KEYS = _REAL_ENVIRONMENT.OBSERVED_OUTCOME_KEYS
OTHER_PERSON_SCENARIOS = _REAL_ENVIRONMENT.OTHER_PERSON_SCENARIOS
PLAYBACK_SCENARIOS = _REAL_ENVIRONMENT.PLAYBACK_SCENARIOS
REQUIRED_SCENARIOS = _REAL_ENVIRONMENT.REQUIRED_SCENARIOS
required_expected_outcome = _REAL_ENVIRONMENT.required_expected_outcome
LATENCY_REQUIREMENTS = _PREPARE.LATENCY_REQUIREMENTS
SCENARIO_PROTOCOLS = _PREPARE.SCENARIO_PROTOCOLS

CONSENT_KEYS = {"connor", "other_people", "playback_fixture_rights"}
CASE_BASE_KEYS = {
    "id",
    "scenario",
    "repetition",
    "capture_status",
    "recording_path",
    "recording_sha256",
    "source_kind",
    "contains_other_people",
    "consent",
    "expected",
    "required_expected_policy",
    "expected_review_status",
    "observed",
    "ambient_tokens",
    "scenario_protocol",
    "required_latency_measurements",
}
CAPTURE_METADATA_KEYS = {"captured_at_unix_ms", "capture_duration_ms"}
PLAN_KEYS = {
    "schema_version",
    "kind",
    "generated_at_utc",
    "recording_started",
    "microphone_access_performed",
    "passing_receipt_emitted",
    "captured_case_count",
    "results_contract",
    "acceptance_template",
    "capture_runner",
    "runtime_artifact",
    "environment",
    "consent_gate",
    "privacy",
    "required_scenario_count",
    "planned_case_count",
    "cases",
}
CONSENT_GATE = {
    "record_only_after_connor_explicitly_starts_the_session": True,
    "other_people_require_documented_consent_or_lawful_fixture": True,
    "stop_and_discard_on_withdrawn_consent": True,
}
PRIVACY_POLICY = {
    "recordings_remain_local": True,
    "repository_must_store_only_hashes_and_labels": True,
    "durable_audio_retention_requires_separate_review": True,
}

Recorder = Callable[[Path, int, str], None]


def _absolute_without_following(path: Path) -> Path:
    return Path(os.path.abspath(os.fspath(path.expanduser())))


def sha256_file(path: Path) -> str:
    flags = (
        os.O_RDONLY
        | getattr(os, "O_CLOEXEC", 0)
        | getattr(os, "O_NOFOLLOW", 0)
        | getattr(os, "O_NONBLOCK", 0)
    )
    try:
        descriptor = os.open(path, flags)
    except OSError as error:
        raise ValueError(f"file is unavailable or linked: {path}") from error
    digest = hashlib.sha256()
    try:
        metadata = os.fstat(descriptor)
        if not stat.S_ISREG(metadata.st_mode):
            raise ValueError(f"file is not regular: {path}")
        with os.fdopen(descriptor, "rb") as handle:
            descriptor = -1
            for chunk in iter(lambda: handle.read(1024 * 1024), b""):
                digest.update(chunk)
    finally:
        if descriptor >= 0:
            os.close(descriptor)
    return digest.hexdigest()


def _read_json_no_follow_with_identity(
    path: Path,
) -> tuple[dict[str, Any], tuple[int, int]]:
    if not path.is_absolute():
        raise ValueError("plan path must be absolute")
    flags = (
        os.O_RDONLY
        | getattr(os, "O_CLOEXEC", 0)
        | getattr(os, "O_NOFOLLOW", 0)
        | getattr(os, "O_NONBLOCK", 0)
    )
    try:
        descriptor = os.open(path, flags)
    except OSError as error:
        raise ValueError(f"plan is unavailable or linked: {path}") from error
    try:
        metadata = os.fstat(descriptor)
        if not stat.S_ISREG(metadata.st_mode):
            raise ValueError(f"plan is not a regular file: {path}")
        with os.fdopen(descriptor, "r", encoding="utf-8") as handle:
            descriptor = -1
            value = json.load(handle)
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ValueError(f"plan is unreadable: {path}") from error
    finally:
        if descriptor >= 0:
            os.close(descriptor)
    if not isinstance(value, dict):
        raise ValueError("plan must be a JSON object")
    return value, (metadata.st_dev, metadata.st_ino)


def _read_json_no_follow(path: Path) -> dict[str, Any]:
    value, _identity = _read_json_no_follow_with_identity(path)
    return value


def _regular_file_identity(path: Path, purpose: str) -> tuple[int, int, int]:
    try:
        metadata = path.lstat()
    except OSError as error:
        raise ValueError(f"{purpose} is unavailable: {path}") from error
    if stat.S_ISLNK(metadata.st_mode) or not stat.S_ISREG(metadata.st_mode):
        raise ValueError(f"{purpose} is linked or not regular: {path}")
    return metadata.st_dev, metadata.st_ino, metadata.st_mode


def _write_json_replacing(
    path: Path,
    value: dict[str, Any],
    expected_identity: tuple[int, int],
) -> tuple[int, int]:
    _reject_linked_ancestors(path.parent)
    device, inode, source_mode = _regular_file_identity(path, "capture plan")
    if (device, inode) != expected_identity:
        raise ValueError("capture plan changed while the session lock was held")
    mode = source_mode & 0o777
    temporary = path.with_name(f".{path.name}.{uuid.uuid4().hex}.partial")
    descriptor = os.open(
        temporary,
        os.O_WRONLY
        | os.O_CREAT
        | os.O_EXCL
        | getattr(os, "O_CLOEXEC", 0)
        | getattr(os, "O_NOFOLLOW", 0),
        mode or 0o600,
    )
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
            descriptor = -1
            json.dump(value, handle, indent=2, sort_keys=True)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        current_device, current_inode, _mode = _regular_file_identity(
            path, "capture plan"
        )
        if (current_device, current_inode) != expected_identity:
            raise ValueError("capture plan changed while the session lock was held")
        os.replace(temporary, path)
        new_device, new_inode, _mode = _regular_file_identity(path, "capture plan")
        return new_device, new_inode
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        try:
            temporary.unlink()
        except FileNotFoundError:
            pass


def _write_json_immutable(path: Path, value: dict[str, Any]) -> None:
    if path.exists() or path.is_symlink():
        raise ValueError(f"refusing to overwrite review draft: {path}")
    _reject_linked_ancestors(path.parent)
    path.parent.mkdir(parents=True, exist_ok=True)
    _reject_linked_ancestors(path.parent)
    descriptor = os.open(
        path,
        os.O_WRONLY
        | os.O_CREAT
        | os.O_EXCL
        | getattr(os, "O_CLOEXEC", 0)
        | getattr(os, "O_NOFOLLOW", 0),
        0o600,
    )
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
            descriptor = -1
            json.dump(value, handle, indent=2, sort_keys=True)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
    except BaseException:
        path.unlink(missing_ok=True)
        raise
    finally:
        if descriptor >= 0:
            os.close(descriptor)


def _reject_linked_ancestors(path: Path) -> None:
    current = path
    while True:
        if current.is_symlink():
            # macOS exposes root-owned compatibility aliases such as
            # /var -> /private/var and /tmp -> /private/tmp. Those are part of
            # the platform path, not a caller-controlled redirect. A symlink
            # owned by the current user remains an invalid capture ancestor.
            if current.lstat().st_uid != 0:
                raise ValueError(f"linked directory is not allowed: {current}")
        if current == current.parent:
            return
        current = current.parent


def _validated_plan(value: dict[str, Any]) -> list[dict[str, Any]]:
    if set(value) != PLAN_KEYS:
        raise ValueError("capture plan has an unsupported top-level shape")
    if value.get("schema_version") != 1:
        raise ValueError("unsupported capture-plan schema")
    if value.get("kind") != "eevee_voice_bench_capture_plan":
        raise ValueError("file is not an EEVEE-VOICE-BENCH capture plan")
    environment = value.get("environment")
    if not isinstance(environment, dict) or set(environment) != {
        "name",
        "version",
        "stability_review",
        "owner_consent",
    }:
        raise ValueError("capture plan has no environment")
    if not isinstance(environment.get("name"), str) or not environment["name"].strip():
        raise ValueError("capture plan has no environment name")
    if not isinstance(environment.get("version"), str) or not environment["version"].strip():
        raise ValueError("capture plan has no environment version")
    if environment.get("stability_review") != "pending":
        raise ValueError("capture plan stability must remain pending human review")
    if value.get("consent_gate") != CONSENT_GATE:
        raise ValueError("capture plan consent gate drifted")
    if value.get("privacy") != PRIVACY_POLICY:
        raise ValueError("capture plan privacy policy drifted")
    if value.get("results_contract") != "bench/eevee-voice/real-environment-schema.json":
        raise ValueError("capture plan results contract drifted")
    if value.get("acceptance_template") != "bench/eevee-voice/acceptance.template.json":
        raise ValueError("capture plan acceptance contract drifted")
    if value.get("capture_runner") != "bench/eevee-voice/capture_session.py":
        raise ValueError("capture plan runner drifted")
    runtime_artifact = value.get("runtime_artifact")
    if not isinstance(runtime_artifact, dict):
        raise ValueError("capture plan has no runtime artifact binding")
    runtime_path = runtime_artifact.get("path")
    try:
        current_runtime = _REAL_ENVIRONMENT.runtime_artifact_binding(
            Path(runtime_path)
        )
    except (OSError, TypeError, ValueError, RuntimeError) as error:
        raise ValueError(f"capture-plan runtime artifact is unavailable: {error}") from error
    if current_runtime != runtime_artifact:
        raise ValueError("capture-plan runtime artifact changed")
    if value.get("required_scenario_count") != len(REQUIRED_SCENARIOS):
        raise ValueError("capture plan required-scenario count drifted")
    if value.get("passing_receipt_emitted") is not False:
        raise ValueError("capture plan cannot claim a passing receipt")
    cases = value.get("cases")
    if not isinstance(cases, list) or not cases:
        raise ValueError("capture plan has no cases")
    seen_ids: set[str] = set()
    seen_paths: set[str] = set()
    scenario_counts: dict[str, int] = {}
    scenario_repetitions: dict[str, set[int]] = {}
    captured_count = 0
    for case in cases:
        if not isinstance(case, dict):
            raise ValueError("capture plan case must be an object")
        case_id = case.get("id")
        scenario = case.get("scenario")
        recording_path = case.get("recording_path")
        if not isinstance(case_id, str) or not case_id or case_id in seen_ids:
            raise ValueError("capture plan case ids must be unique nonempty strings")
        if scenario not in REQUIRED_SCENARIOS:
            raise ValueError(f"{case_id}: unsupported scenario")
        if not isinstance(recording_path, str) or not Path(recording_path).is_absolute():
            raise ValueError(f"{case_id}: recording path must be absolute")
        normalized_recording_path = _absolute_without_following(Path(recording_path))
        if str(normalized_recording_path) != recording_path:
            raise ValueError(f"{case_id}: recording path must be canonical")
        resolved_recording_path = normalized_recording_path.resolve(strict=False)
        if (
            resolved_recording_path == REPOSITORY_ROOT
            or REPOSITORY_ROOT in resolved_recording_path.parents
        ):
            raise ValueError(f"{case_id}: raw recordings cannot be stored in the repository")
        if recording_path in seen_paths:
            raise ValueError(f"{case_id}: recording path is reused")
        capture_status = case.get("capture_status")
        permitted_keys = (
            CASE_BASE_KEYS
            if capture_status == "pending"
            else CASE_BASE_KEYS | CAPTURE_METADATA_KEYS
            if capture_status == CAPTURE_STATUS
            else set()
        )
        if not permitted_keys or set(case) != permitted_keys:
            raise ValueError(f"{case_id}: capture state or shape drifted")
        repetition = case.get("repetition")
        if (
            not isinstance(repetition, int)
            or isinstance(repetition, bool)
            or repetition < 1
            or case_id != f"{scenario}-{repetition:02d}"
        ):
            raise ValueError(f"{case_id}: repetition provenance drifted")
        if case.get("required_expected_policy") != required_expected_outcome(scenario):
            raise ValueError(f"{case_id}: fixed expected policy drifted")
        expected = case.get("expected")
        observed = case.get("observed")
        consent = case.get("consent")
        if not isinstance(expected, dict) or set(expected) != EXPECTED_OUTCOME_KEYS:
            raise ValueError(f"{case_id}: expected outcome shape drifted")
        if not isinstance(observed, dict) or set(observed) != OBSERVED_OUTCOME_KEYS:
            raise ValueError(f"{case_id}: observed outcome shape drifted")
        if not isinstance(consent, dict) or set(consent) != CONSENT_KEYS:
            raise ValueError(f"{case_id}: consent state is missing")
        if set(expected.values()) != {None} or set(observed.values()) != {None}:
            raise ValueError(f"{case_id}: capture plan cannot contain review labels")
        if case.get("ambient_tokens") is not None:
            raise ValueError(f"{case_id}: capture plan cannot contain measured token data")
        if case.get("expected_review_status") != "pending_human_review":
            raise ValueError(f"{case_id}: review status drifted")
        if case.get("scenario_protocol") != SCENARIO_PROTOCOLS[scenario]:
            raise ValueError(f"{case_id}: scenario protocol drifted")
        if case.get("required_latency_measurements") != LATENCY_REQUIREMENTS.get(
            scenario, []
        ):
            raise ValueError(f"{case_id}: latency protocol drifted")
        if case.get("contains_other_people") != (scenario in OTHER_PERSON_SCENARIOS):
            raise ValueError(f"{case_id}: other-person provenance drifted")
        expected_source_kind = (
            "controlled_playback" if scenario in PLAYBACK_SCENARIOS else "real_room"
        )
        if case.get("source_kind") != expected_source_kind:
            raise ValueError(f"{case_id}: source kind drifted")
        expected_pending_consent = {
            "connor": "pending",
            "other_people": (
                "pending" if scenario in OTHER_PERSON_SCENARIOS else "not_applicable"
            ),
            "playback_fixture_rights": (
                "pending" if scenario in PLAYBACK_SCENARIOS else "not_applicable"
            ),
        }
        expected_captured_consent = {
            "connor": "confirmed",
            "other_people": (
                "documented"
                if scenario in OTHER_PERSON_SCENARIOS
                else "not_applicable"
            ),
            "playback_fixture_rights": (
                "lawful_test_fixture"
                if scenario in PLAYBACK_SCENARIOS
                else "not_applicable"
            ),
        }
        if capture_status == "pending":
            if case.get("recording_sha256") is not None or consent != expected_pending_consent:
                raise ValueError(f"{case_id}: pending capture state drifted")
        else:
            digest = case.get("recording_sha256")
            captured_at = case.get("captured_at_unix_ms")
            capture_duration = case.get("capture_duration_ms")
            if (
                not isinstance(digest, str)
                or len(digest) != 64
                or any(character not in "0123456789abcdef" for character in digest)
                or not isinstance(captured_at, int)
                or isinstance(captured_at, bool)
                or captured_at <= 0
                or not isinstance(capture_duration, int)
                or isinstance(capture_duration, bool)
                or not MIN_CAPTURE_SECONDS * 1000
                <= capture_duration
                <= MAX_CAPTURE_SECONDS * 1000
                or capture_duration % 1000 != 0
                or consent != expected_captured_consent
            ):
                raise ValueError(f"{case_id}: completed capture state drifted")
            captured_count += 1
        seen_ids.add(case_id)
        seen_paths.add(recording_path)
        scenario_counts[scenario] = scenario_counts.get(scenario, 0) + 1
        scenario_repetitions.setdefault(scenario, set()).add(repetition)
    missing = REQUIRED_SCENARIOS - set(scenario_counts)
    under_repeated = [
        scenario for scenario, count in scenario_counts.items() if count < 2
    ]
    if missing or under_repeated:
        raise ValueError("capture plan must retain every scenario at least twice")
    repetition_sets = list(scenario_repetitions.values())
    if (
        any(
            len(repetitions) != scenario_counts[scenario]
            for scenario, repetitions in scenario_repetitions.items()
        )
        or any(repetitions != repetition_sets[0] for repetitions in repetition_sets[1:])
        or repetition_sets[0] != set(range(1, len(repetition_sets[0]) + 1))
    ):
        raise ValueError("capture plan repetitions drifted")
    if value.get("planned_case_count") != len(cases):
        raise ValueError("capture plan case count drifted")
    recorded_count = value.get("captured_case_count")
    if (
        not isinstance(recorded_count, int)
        or isinstance(recorded_count, bool)
        or recorded_count != captured_count
    ):
        raise ValueError("capture plan completed-case count drifted")
    any_captured = captured_count > 0
    if value.get("recording_started") is not any_captured:
        raise ValueError("capture plan recording state drifted")
    if value.get("microphone_access_performed") is not any_captured:
        raise ValueError("capture plan microphone state drifted")
    expected_owner_consent = "confirmed" if any_captured else "pending"
    if environment.get("owner_consent") != expected_owner_consent:
        raise ValueError("capture plan owner-consent state drifted")
    return cases


def _case_by_id(cases: list[dict[str, Any]], case_id: str) -> dict[str, Any]:
    matches = [case for case in cases if case.get("id") == case_id]
    if len(matches) != 1:
        raise ValueError(f"capture plan has no unique case {case_id!r}")
    return matches[0]


def _authorize_case(
    case: dict[str, Any],
    owner_consent: str,
    other_people_consent: str | None,
    playback_rights: str | None,
) -> None:
    case_id = case["id"]
    scenario = case["scenario"]
    if owner_consent != OWNER_CONSENT_TOKEN:
        raise ValueError(f"{case_id}: exact Connor consent is required")
    if scenario in OTHER_PERSON_SCENARIOS:
        if other_people_consent != OTHER_PEOPLE_CONSENT_TOKEN:
            raise ValueError(f"{case_id}: documented other-person consent is required")
    elif other_people_consent is not None:
        raise ValueError(f"{case_id}: other-person consent token is not applicable")
    if scenario in PLAYBACK_SCENARIOS:
        if playback_rights != PLAYBACK_RIGHTS_TOKEN:
            raise ValueError(f"{case_id}: lawful playback-fixture rights are required")
    elif playback_rights is not None:
        raise ValueError(f"{case_id}: playback-rights token is not applicable")


def _validate_wave(path: Path, requested_seconds: int) -> None:
    if path.is_symlink() or not path.is_file():
        raise ValueError("recorder did not produce a regular WAV file")
    try:
        with wave.open(str(path), "rb") as recording:
            channels = recording.getnchannels()
            sample_width = recording.getsampwidth()
            rate = recording.getframerate()
            frames = recording.getnframes()
    except (OSError, EOFError, wave.Error) as error:
        raise ValueError("recorder output is not a readable WAV file") from error
    if channels != 1 or sample_width != 2 or rate != CAPTURE_RATE or frames <= 0:
        raise ValueError("recording must be nonempty 16 kHz mono PCM16 WAV")
    if frames > (requested_seconds + 2) * CAPTURE_RATE:
        raise ValueError("recording exceeded the requested bounded duration")


def ffmpeg_recorder(ffmpeg: Path) -> Recorder:
    if not ffmpeg.is_absolute() or not ffmpeg.is_file() or not os.access(ffmpeg, os.X_OK):
        raise ValueError(f"ffmpeg recorder is unavailable: {ffmpeg}")

    def record(output: Path, duration_seconds: int, input_device: str) -> None:
        source = input_device if input_device.startswith(":") else f":{input_device}"
        try:
            completed = subprocess.run(
                [
                    str(ffmpeg),
                    "-nostdin",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "avfoundation",
                    "-i",
                    source,
                    "-t",
                    str(duration_seconds),
                    "-ac",
                    "1",
                    "-ar",
                    str(CAPTURE_RATE),
                    "-c:a",
                    "pcm_s16le",
                    "-n",
                    str(output),
                ],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                text=True,
                timeout=duration_seconds + 20,
                check=False,
            )
        except subprocess.TimeoutExpired as error:
            raise ValueError("local recorder exceeded its bounded deadline") from error
        if completed.returncode != 0:
            detail = completed.stderr.strip().replace("\n", " ")[:500]
            raise ValueError(f"local recorder failed: {detail or completed.returncode}")

    return record


def capture_case(
    plan_path: Path,
    case_id: str,
    duration_seconds: int,
    input_device: str,
    owner_consent: str,
    other_people_consent: str | None = None,
    playback_rights: str | None = None,
    recorder: Recorder | None = None,
    ffmpeg_path: Path | None = None,
    countdown_seconds: int = 0,
    now_unix_ms: int | None = None,
) -> dict[str, Any]:
    if isinstance(duration_seconds, bool) or not isinstance(duration_seconds, int):
        raise ValueError("capture duration must be an integer")
    if not MIN_CAPTURE_SECONDS <= duration_seconds <= MAX_CAPTURE_SECONDS:
        raise ValueError(
            f"capture duration must be {MIN_CAPTURE_SECONDS}..{MAX_CAPTURE_SECONDS} seconds"
        )
    if not isinstance(input_device, str) or not input_device.strip() or len(input_device) > 128:
        raise ValueError("a bounded AVFoundation audio-device id is required")
    if not 0 <= countdown_seconds <= 30:
        raise ValueError("countdown must be 0..30 seconds")
    plan_path = _absolute_without_following(plan_path)
    lock_path = plan_path.with_suffix(plan_path.suffix + ".capture.lock")
    _reject_linked_ancestors(lock_path.parent)
    try:
        lock_descriptor = os.open(
            lock_path,
            os.O_WRONLY
            | os.O_CREAT
            | getattr(os, "O_CLOEXEC", 0)
            | getattr(os, "O_NOFOLLOW", 0)
            | getattr(os, "O_NONBLOCK", 0),
            0o600,
        )
    except OSError as error:
        raise ValueError(f"capture lock is unavailable or linked: {lock_path}") from error
    lock_metadata = os.fstat(lock_descriptor)
    if (
        not stat.S_ISREG(lock_metadata.st_mode)
        or lock_metadata.st_uid != os.getuid()
        or lock_metadata.st_nlink != 1
        or lock_metadata.st_mode & 0o077
    ):
        os.close(lock_descriptor)
        raise ValueError(f"capture lock is not a private owner-controlled file: {lock_path}")
    try:
        with os.fdopen(lock_descriptor, "w", encoding="utf-8") as lock:
            fcntl.flock(lock.fileno(), fcntl.LOCK_EX)
            plan, plan_identity = _read_json_no_follow_with_identity(plan_path)
            cases = _validated_plan(plan)
            case = _case_by_id(cases, case_id)
            _authorize_case(case, owner_consent, other_people_consent, playback_rights)
            if case.get("capture_status") != "pending":
                raise ValueError(f"{case_id}: case is not pending")
            if case.get("recording_sha256") is not None:
                raise ValueError(f"{case_id}: capture plan already has a recording hash")
            destination = _absolute_without_following(Path(case["recording_path"]))
            _reject_linked_ancestors(destination.parent)
            if destination.exists() or destination.is_symlink():
                raise ValueError(f"refusing to overwrite recording: {destination}")
            destination.parent.mkdir(parents=True, exist_ok=True)
            temporary = destination.with_name(
                f".{destination.name}.{uuid.uuid4().hex}.partial.wav"
            )
            if countdown_seconds:
                time.sleep(countdown_seconds)
            if recorder is None:
                selected_ffmpeg = ffmpeg_path
                if selected_ffmpeg is None:
                    discovered = shutil.which("ffmpeg")
                    if discovered is None:
                        raise ValueError("ffmpeg is unavailable; microphone was not opened")
                    selected_ffmpeg = Path(discovered).resolve()
                recorder = ffmpeg_recorder(selected_ffmpeg)
            try:
                recorder(temporary, duration_seconds, input_device.strip())
                _validate_wave(temporary, duration_seconds)
                os.chmod(temporary, 0o600)
                recording_sha256 = sha256_file(temporary)
                _reject_linked_ancestors(destination.parent)
                try:
                    os.link(temporary, destination, follow_symlinks=False)
                except OSError as error:
                    raise ValueError(f"recording target appeared during capture: {destination}") from error
                temporary.unlink()
                case["capture_status"] = CAPTURE_STATUS
                case["recording_sha256"] = recording_sha256
                case["captured_at_unix_ms"] = now_unix_ms or int(time.time() * 1000)
                case["capture_duration_ms"] = duration_seconds * 1000
                case["consent"]["connor"] = "confirmed"
                if case["scenario"] in OTHER_PERSON_SCENARIOS:
                    case["consent"]["other_people"] = "documented"
                if case["scenario"] in PLAYBACK_SCENARIOS:
                    case["consent"]["playback_fixture_rights"] = "lawful_test_fixture"
                plan["recording_started"] = True
                plan["microphone_access_performed"] = True
                plan["captured_case_count"] = sum(
                    item.get("capture_status") == CAPTURE_STATUS for item in cases
                )
                plan["environment"]["owner_consent"] = "confirmed"
                try:
                    _write_json_replacing(plan_path, plan, plan_identity)
                except BaseException:
                    destination.unlink(missing_ok=True)
                    raise
            finally:
                temporary.unlink(missing_ok=True)
    finally:
        # fdopen owns the descriptor after it succeeds. If opening the lock
        # stream itself failed, close the raw descriptor here.
        try:
            os.close(lock_descriptor)
        except OSError:
            pass
    return {
        "case_id": case_id,
        "capture_status": CAPTURE_STATUS,
        "recording_path": str(destination),
        "recording_sha256": recording_sha256,
        "microphone_access_performed": True,
        "passing_receipt_emitted": False,
    }


def capture_status(plan_path: Path) -> dict[str, Any]:
    plan = _read_json_no_follow(_absolute_without_following(plan_path))
    cases = _validated_plan(plan)
    pending = [case for case in cases if case.get("capture_status") == "pending"]
    captured = [case for case in cases if case.get("capture_status") == CAPTURE_STATUS]
    unsupported = len(cases) - len(pending) - len(captured)
    return {
        "planned": len(cases),
        "captured": len(captured),
        "pending": len(pending),
        "unsupported_statuses": unsupported,
        "next_case": (
            {
                "id": pending[0]["id"],
                "scenario": pending[0]["scenario"],
                "protocol": pending[0]["scenario_protocol"],
            }
            if pending
            else None
        ),
        "microphone_access_performed": bool(plan.get("microphone_access_performed")),
    }


def export_review_draft(plan_path: Path, output: Path) -> dict[str, Any]:
    plan = _read_json_no_follow(_absolute_without_following(plan_path))
    cases = _validated_plan(plan)
    if any(case.get("capture_status") != CAPTURE_STATUS for case in cases):
        raise ValueError("every planned case must be captured before review export")
    exported: list[dict[str, Any]] = []
    for case in cases:
        recording = Path(case["recording_path"])
        if recording.is_symlink() or not recording.is_file():
            raise ValueError(f"{case['id']}: recording is missing or linked")
        digest = case.get("recording_sha256")
        if not isinstance(digest, str) or sha256_file(recording) != digest:
            raise ValueError(f"{case['id']}: recording hash mismatch")
        scenario = case["scenario"]
        consent = case["consent"]
        if consent.get("connor") != "confirmed":
            raise ValueError(f"{case['id']}: Connor consent is not recorded")
        if (
            scenario in OTHER_PERSON_SCENARIOS
            and consent.get("other_people") != "documented"
        ):
            raise ValueError(f"{case['id']}: other-person consent is not recorded")
        if (
            scenario in PLAYBACK_SCENARIOS
            and consent.get("playback_fixture_rights") != "lawful_test_fixture"
        ):
            raise ValueError(f"{case['id']}: playback-fixture rights are not recorded")
        review_case: dict[str, Any] = {
            "id": case["id"],
            "scenario": scenario,
            "recording_path": str(recording),
            "recording_sha256": digest,
            "contains_other_people": scenario in OTHER_PERSON_SCENARIOS,
            "consent_status": (
                "lawful_test_fixture"
                if scenario in PLAYBACK_SCENARIOS
                else "documented"
                if scenario in OTHER_PERSON_SCENARIOS
                else "connor_only"
            ),
            "expected": required_expected_outcome(scenario),
            "observed": {key: None for key in sorted(OBSERVED_OUTCOME_KEYS)},
            "ambient_tokens": None,
        }
        for latency_key in case.get("required_latency_measurements", []):
            review_case[latency_key] = None
        exported.append(review_case)
    draft = {
        "schema_version": 1,
        "runtime_artifact": plan["runtime_artifact"],
        "environment": {
            # Deliberately invalid until a human verifies stability and flips
            # this to true. The evaluator rejects this draft as-is.
            "stable": False,
            "name": plan["environment"]["name"],
            "version": plan["environment"]["version"],
            "owner_consent": True,
        },
        "cases": exported,
    }
    output = _absolute_without_following(output)
    _write_json_immutable(output, draft)
    return draft


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)

    status_parser = subparsers.add_parser("status", help="inspect a plan; never opens a mic")
    status_parser.add_argument("--plan", required=True)

    capture_parser = subparsers.add_parser("capture", help="record exactly one authorized case")
    capture_parser.add_argument("--plan", required=True)
    capture_parser.add_argument("--case-id", required=True)
    capture_parser.add_argument("--duration-seconds", required=True, type=int)
    capture_parser.add_argument("--input-device", required=True)
    capture_parser.add_argument("--owner-consent", required=True)
    capture_parser.add_argument("--other-people-consent")
    capture_parser.add_argument("--playback-rights")
    capture_parser.add_argument("--ffmpeg")
    capture_parser.add_argument("--countdown-seconds", type=int, default=3)

    export_parser = subparsers.add_parser(
        "export-review", help="write an invalid-until-reviewed results draft; never opens a mic"
    )
    export_parser.add_argument("--plan", required=True)
    export_parser.add_argument("--output", required=True)
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    try:
        if args.command == "status":
            result = capture_status(_absolute_without_following(Path(args.plan)))
        elif args.command == "capture":
            result = capture_case(
                Path(args.plan),
                args.case_id,
                args.duration_seconds,
                args.input_device,
                args.owner_consent,
                args.other_people_consent,
                args.playback_rights,
                ffmpeg_path=Path(args.ffmpeg).expanduser().resolve() if args.ffmpeg else None,
                countdown_seconds=args.countdown_seconds,
            )
        else:
            result = export_review_draft(Path(args.plan), Path(args.output))
    except (OSError, ValueError) as error:
        print(f"refused: {error}", file=sys.stderr)
        return 2
    print(json.dumps(result, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
