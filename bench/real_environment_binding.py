#!/usr/bin/env python3
"""Bind reviewed real-environment evidence to the exact implementation under test."""

from __future__ import annotations

import hashlib
import json
import os
import stat
from pathlib import Path
from typing import Any


MANIFEST_RELATIVE_PATH = Path("bench/eevee-bench/manifest.json")
DEFAULT_RUNTIME_ARTIFACT = Path(
    "/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop"
)
MAX_RUNTIME_ARTIFACT_BYTES = 1024 * 1024 * 1024


class BindingError(RuntimeError):
    """The executable suite contract cannot be bound safely."""


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def _sha256_json(value: Any) -> str:
    encoded = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    return hashlib.sha256(encoded).hexdigest()


def runtime_artifact_binding(path: Path) -> dict[str, Any]:
    """Hash one regular executable without following a caller-controlled link."""

    artifact = Path(os.path.abspath(path.expanduser()))
    try:
        before = artifact.lstat()
    except OSError as error:
        raise BindingError(f"runtime artifact is unavailable: {artifact}") from error
    if (
        stat.S_ISLNK(before.st_mode)
        or not stat.S_ISREG(before.st_mode)
        or not 0 < before.st_size <= MAX_RUNTIME_ARTIFACT_BYTES
    ):
        raise BindingError(f"runtime artifact is linked, empty, or not regular: {artifact}")
    flags = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW
    try:
        descriptor = os.open(artifact, flags)
    except OSError as error:
        raise BindingError(f"runtime artifact could not be opened safely: {artifact}") from error
    digest = hashlib.sha256()
    try:
        opened = os.fstat(descriptor)
        if (
            not stat.S_ISREG(opened.st_mode)
            or opened.st_dev != before.st_dev
            or opened.st_ino != before.st_ino
            or opened.st_size != before.st_size
        ):
            raise BindingError("runtime artifact changed while opening")
        while True:
            block = os.read(descriptor, 1024 * 1024)
            if not block:
                break
            digest.update(block)
        after = os.fstat(descriptor)
        if (
            after.st_dev != opened.st_dev
            or after.st_ino != opened.st_ino
            or after.st_size != opened.st_size
        ):
            raise BindingError("runtime artifact changed while hashing")
    finally:
        os.close(descriptor)
    return {
        "path": str(artifact),
        "sha256": digest.hexdigest(),
        "size_bytes": before.st_size,
    }


def _read_manifest(repo_root: Path) -> dict[str, Any]:
    path = repo_root / MANIFEST_RELATIVE_PATH
    if path.is_symlink() or not path.is_file():
        raise BindingError(f"benchmark manifest is missing or linked: {path}")
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise BindingError(f"benchmark manifest is unreadable: {error}") from error
    if not isinstance(value, dict) or not isinstance(value.get("suites"), list):
        raise BindingError("benchmark manifest has an unsupported shape")
    return value


def implementation_binding(repo_root: Path, suite_id: str) -> dict[str, Any]:
    """Return a deterministic binding to one suite's exact contract-path bytes."""

    root = repo_root.expanduser().resolve(strict=True)
    manifest = _read_manifest(root)
    matches = [suite for suite in manifest["suites"] if suite.get("id") == suite_id]
    if len(matches) != 1:
        raise BindingError(f"expected exactly one manifest suite named {suite_id}")
    runner = matches[0].get("runner")
    configured_paths = runner.get("contract_paths") if isinstance(runner, dict) else None
    if (
        not isinstance(configured_paths, list)
        or not configured_paths
        or any(not isinstance(value, str) or not value for value in configured_paths)
    ):
        raise BindingError(f"suite {suite_id} has no usable contract paths")

    prefix = "{repo_root}/"
    dependencies: dict[str, str] = {}
    for configured in configured_paths:
        if not configured.startswith(prefix):
            raise BindingError(
                f"suite {suite_id} has a non-repository contract path: {configured}"
            )
        relative = configured[len(prefix) :]
        if not relative or relative in dependencies:
            raise BindingError(f"suite {suite_id} has a duplicate or empty contract path")
        candidate = root / relative
        if candidate.is_symlink() or not candidate.is_file():
            raise BindingError(f"contract dependency is missing or linked: {relative}")
        resolved = candidate.resolve(strict=True)
        try:
            resolved.relative_to(root)
        except ValueError as error:
            raise BindingError(f"contract dependency escapes the repository: {relative}") from error
        dependencies[relative] = sha256_file(resolved)

    ordered_dependencies = dict(sorted(dependencies.items()))
    contract = {
        "suite_id": suite_id,
        "contract_paths": sorted(ordered_dependencies),
    }
    contract_sha256 = _sha256_json(contract)
    fingerprint_sha256 = _sha256_json(
        {
            "suite_id": suite_id,
            "contract_sha256": contract_sha256,
            "dependencies": ordered_dependencies,
        }
    )
    return {
        "schema_version": 1,
        "contract_sha256": contract_sha256,
        "fingerprint_sha256": fingerprint_sha256,
        "dependencies": ordered_dependencies,
    }
