#!/usr/bin/env python3
"""Install one reviewed, dependency-bound emergency stress profile locally."""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import stat
import sys
from pathlib import Path


_READINESS_PATH = Path(__file__).resolve().with_name("readiness.py")
_SPEC = importlib.util.spec_from_file_location(
    "eevee_emergency_readiness_for_stress_installer", _READINESS_PATH
)
if _SPEC is None or _SPEC.loader is None:
    raise RuntimeError(f"unable to load emergency receipt contract: {_READINESS_PATH}")
_READINESS = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(_READINESS)


SUPPORT = Path.home() / "Library/Application Support/com.eevee.desktop"
DEFAULT_DESTINATION = SUPPORT / "emergency-stress-profile.reviewed.json"
DEFAULT_VOICEPRINT = SUPPORT / "voiceprint.json"
DEFAULT_CALIBRATION = SUPPORT / "emergency-calibration.reviewed.json"
DEFAULT_SOURCE_CALIBRATION = SUPPORT / "voice-source-calibration.reviewed.json"


def is_sha256(value: object) -> bool:
    return (
        isinstance(value, str)
        and len(value) == 64
        and all(character in "0123456789abcdef" for character in value)
    )


def owner_safe_parent(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    metadata = path.parent.lstat()
    if (
        path.parent.is_symlink()
        or not stat.S_ISDIR(metadata.st_mode)
        or metadata.st_uid != os.geteuid()
    ):
        raise ValueError("stress-profile destination directory is not owner-controlled")


def install(
    source: Path,
    destination: Path,
    expected_sha256: str,
    voiceprint: Path,
    emergency_calibration: Path,
    source_calibration: Path,
    *,
    owner_confirmed_review: bool,
) -> str:
    if not owner_confirmed_review:
        raise ValueError("explicit owner confirmation of the reviewed stress profile is required")
    if not is_sha256(expected_sha256):
        raise ValueError("expected receipt SHA-256 must be lowercase hexadecimal")
    source = Path(os.path.abspath(source.expanduser()))
    destination = Path(os.path.abspath(destination.expanduser()))
    voiceprint = Path(os.path.abspath(voiceprint.expanduser()))
    emergency_calibration = Path(os.path.abspath(emergency_calibration.expanduser()))
    source_calibration = Path(os.path.abspath(source_calibration.expanduser()))
    if source == destination:
        raise ValueError("source and destination must be different paths")
    encoded = _READINESS.read_owner_safe(
        source, _READINESS.MAX_STRESS_PROFILE_RECEIPT_BYTES
    )
    if encoded is None:
        raise ValueError("reviewed stress-profile source is not owner-safe")
    observed_sha256 = hashlib.sha256(encoded).hexdigest()
    if observed_sha256 != expected_sha256:
        raise ValueError("reviewed stress-profile receipt SHA-256 does not match")
    try:
        receipt = json.loads(encoded)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise ValueError("reviewed stress-profile receipt is malformed") from error
    if not _READINESS.reviewed_stress_profile_receipt_valid(receipt):
        raise ValueError("reviewed stress-profile receipt does not satisfy the loader contract")
    if not _READINESS.reviewed_stress_profile_available(
        source, voiceprint, emergency_calibration, source_calibration
    ):
        raise ValueError("reviewed stress-profile dependencies do not exactly match")

    owner_safe_parent(destination)
    if os.path.lexists(destination):
        raise ValueError(f"refusing to overwrite installed stress profile: {destination}")
    temporary = destination.with_name(destination.name + ".installing")
    if os.path.lexists(temporary):
        raise ValueError(f"stale stress-profile install path must be reviewed: {temporary}")
    descriptor = os.open(
        temporary,
        os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC | os.O_NOFOLLOW,
        0o600,
    )
    try:
        with os.fdopen(descriptor, "wb", closefd=True) as handle:
            descriptor = -1
            handle.write(encoded)
            handle.flush()
            os.fchmod(handle.fileno(), 0o600)
            os.fsync(handle.fileno())
        os.link(temporary, destination, follow_symlinks=False)
        temporary.unlink()
        directory_descriptor = os.open(destination.parent, os.O_RDONLY | os.O_CLOEXEC)
        try:
            os.fsync(directory_descriptor)
        finally:
            os.close(directory_descriptor)
    except Exception:
        try:
            temporary.unlink()
        except FileNotFoundError:
            pass
        raise
    finally:
        if descriptor >= 0:
            os.close(descriptor)
    installed = _READINESS.read_owner_safe(
        destination, _READINESS.MAX_STRESS_PROFILE_RECEIPT_BYTES
    )
    if installed is None or hashlib.sha256(installed).hexdigest() != observed_sha256:
        raise RuntimeError("installed stress-profile verification failed")
    return observed_sha256


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    root.add_argument("--source", required=True)
    root.add_argument("--expected-sha256", required=True)
    root.add_argument("--destination", default=str(DEFAULT_DESTINATION))
    root.add_argument("--voiceprint", default=str(DEFAULT_VOICEPRINT))
    root.add_argument("--emergency-calibration", default=str(DEFAULT_CALIBRATION))
    root.add_argument("--source-calibration", default=str(DEFAULT_SOURCE_CALIBRATION))
    root.add_argument("--owner-confirmed-review", action="store_true")
    return root


def main() -> int:
    args = parser().parse_args()
    try:
        digest = install(
            Path(args.source),
            Path(args.destination),
            args.expected_sha256,
            Path(args.voiceprint),
            Path(args.emergency_calibration),
            Path(args.source_calibration),
            owner_confirmed_review=args.owner_confirmed_review,
        )
    except (OSError, ValueError, RuntimeError) as error:
        print(f"emergency stress profile not installed: {error}", file=sys.stderr)
        return 2
    print(
        "reviewed emergency stress profile installed owner-only; "
        f"sha256={digest}; no emergency transport was contacted"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
