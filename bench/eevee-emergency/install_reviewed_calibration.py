#!/usr/bin/env python3
"""Install one owner-reviewed emergency calibration without touching a transport."""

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
_READINESS_SPEC = importlib.util.spec_from_file_location(
    "eevee_emergency_readiness_for_installer",
    _READINESS_PATH,
)
if _READINESS_SPEC is None or _READINESS_SPEC.loader is None:
    raise RuntimeError(f"unable to load emergency receipt contract: {_READINESS_PATH}")
_READINESS = importlib.util.module_from_spec(_READINESS_SPEC)
_READINESS_SPEC.loader.exec_module(_READINESS)


DEFAULT_DESTINATION = (
    Path.home()
    / "Library/Application Support/com.eevee.desktop/emergency-calibration.reviewed.json"
)
MAX_RECEIPT_BYTES = _READINESS.MAX_CALIBRATION_RECEIPT_BYTES


def is_sha256(value: object) -> bool:
    return (
        isinstance(value, str)
        and len(value) == 64
        and all(character in "0123456789abcdef" for character in value)
    )


def read_owner_safe(path: Path) -> bytes:
    try:
        before = path.lstat()
    except OSError as error:
        raise ValueError("reviewed calibration source is unavailable") from error
    if (
        path.is_symlink()
        or not stat.S_ISREG(before.st_mode)
        or before.st_uid != os.geteuid()
        or stat.S_IMODE(before.st_mode) & 0o077
        or not 0 < before.st_size <= MAX_RECEIPT_BYTES
    ):
        raise ValueError("reviewed calibration source is not owner-safe")

    flags = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW
    try:
        descriptor = os.open(path, flags)
    except OSError as error:
        raise ValueError("reviewed calibration source could not be opened safely") from error
    try:
        opened = os.fstat(descriptor)
        if (
            opened.st_dev != before.st_dev
            or opened.st_ino != before.st_ino
            or opened.st_uid != before.st_uid
            or stat.S_IMODE(opened.st_mode) & 0o077
            or opened.st_size != before.st_size
        ):
            raise ValueError("reviewed calibration source changed while opening")
        chunks = []
        remaining = MAX_RECEIPT_BYTES + 1
        while remaining:
            block = os.read(descriptor, min(64 * 1024, remaining))
            if not block:
                break
            chunks.append(block)
            remaining -= len(block)
        encoded = b"".join(chunks)
    finally:
        os.close(descriptor)
    if len(encoded) != before.st_size or len(encoded) > MAX_RECEIPT_BYTES:
        raise ValueError("reviewed calibration source changed while reading")
    return encoded


def owner_safe_parent(path: Path) -> None:
    parent = path.parent
    parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    metadata = parent.lstat()
    if parent.is_symlink() or not stat.S_ISDIR(metadata.st_mode):
        raise ValueError("calibration destination directory is linked or invalid")
    if metadata.st_uid != os.geteuid():
        raise ValueError("calibration destination directory is not owner-controlled")


def install(
    source: Path,
    destination: Path,
    expected_sha256: str,
    *,
    owner_confirmed_review: bool,
) -> str:
    if not owner_confirmed_review:
        raise ValueError("explicit owner confirmation of the reviewed receipt is required")
    if not is_sha256(expected_sha256):
        raise ValueError("expected receipt SHA-256 must be lowercase hexadecimal")
    source = Path(os.path.abspath(source.expanduser()))
    expanded_destination = Path(os.path.abspath(destination.expanduser()))
    destination = expanded_destination.parent.resolve(strict=False) / expanded_destination.name
    if source == destination:
        raise ValueError("source and destination must be different paths")

    encoded = read_owner_safe(source)
    observed_sha256 = hashlib.sha256(encoded).hexdigest()
    if observed_sha256 != expected_sha256:
        raise ValueError("reviewed calibration receipt SHA-256 does not match")
    try:
        receipt = json.loads(encoded)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise ValueError("reviewed calibration receipt is malformed") from error
    if not _READINESS.reviewed_calibration_receipt_valid(receipt):
        raise ValueError("reviewed calibration receipt does not satisfy the loader contract")

    owner_safe_parent(destination)
    if os.path.lexists(destination):
        raise ValueError(f"refusing to overwrite installed calibration: {destination}")
    temporary = destination.with_name(destination.name + ".installing")
    if os.path.lexists(temporary):
        raise ValueError(f"stale calibration install path must be reviewed: {temporary}")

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

    if hashlib.sha256(destination.read_bytes()).hexdigest() != observed_sha256:
        raise RuntimeError("installed calibration verification failed")
    return observed_sha256


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    root.add_argument("--source", required=True)
    root.add_argument("--expected-sha256", required=True)
    root.add_argument("--destination", default=str(DEFAULT_DESTINATION))
    root.add_argument("--owner-confirmed-review", action="store_true")
    return root


def main() -> int:
    args = parser().parse_args()
    try:
        receipt_sha256 = install(
            Path(args.source),
            Path(args.destination),
            args.expected_sha256,
            owner_confirmed_review=args.owner_confirmed_review,
        )
    except (OSError, ValueError, RuntimeError) as error:
        print(f"emergency calibration not installed: {error}", file=sys.stderr)
        return 2
    print(
        "reviewed emergency calibration installed owner-only; "
        f"sha256={receipt_sha256}; no emergency transport was contacted"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
