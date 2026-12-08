#!/usr/bin/env python3
"""Fail closed when required owner-reviewed real-environment evidence is absent."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
from pathlib import Path
from typing import Any


REPO_ROOT = Path(__file__).resolve().parents[2]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from bench.real_environment_binding import (
    DEFAULT_RUNTIME_ARTIFACT,
    BindingError,
    implementation_binding,
    runtime_artifact_binding,
)


CONTRACTS = {
    "voice": {
        "suite_id": "stable_real_environment_voice",
        "minimum_cases": 58,
        "requires_external_contact_false": False,
    },
    "emergency": {
        "suite_id": "stable_real_environment_emergency",
        "minimum_cases": 49,
        "requires_external_contact_false": True,
    },
}


class VerificationError(RuntimeError):
    """The authoritative real-environment receipt is absent or invalid."""


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def read_json(path: Path) -> dict[str, Any]:
    if path.is_symlink() or not path.is_file():
        raise VerificationError(f"real-environment receipt is missing or linked: {path}")
    with path.open(encoding="utf-8") as handle:
        value = json.load(handle)
    if not isinstance(value, dict):
        raise VerificationError("real-environment receipt must contain one JSON object")
    return value


def write_json(path: Path, value: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.{os.getpid()}.partial")
    descriptor = os.open(
        temporary,
        os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC | os.O_NOFOLLOW,
        0o600,
    )
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8", closefd=True) as handle:
            descriptor = -1
            json.dump(value, handle, indent=2, sort_keys=True)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
        os.chmod(path, 0o600)
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        try:
            temporary.unlink()
        except FileNotFoundError:
            pass


def validate_source(
    profile: str,
    receipt: dict[str, Any],
    repo_root: Path = REPO_ROOT,
    runtime_artifact: Path = DEFAULT_RUNTIME_ARTIFACT,
) -> list[str]:
    contract = CONTRACTS[profile]
    errors: list[str] = []
    required_top = {
        "schema_version",
        "suite_id",
        "status",
        "generated_at_utc",
        "environment",
        "recording_set_sha256",
        "reviewed_at_unix_ms",
        "reviewed_by_owner",
        "implementation_binding",
        "runtime_artifact",
        "metrics",
        "cases",
    }
    if profile == "voice":
        required_top.add("provenance")
    if contract["requires_external_contact_false"]:
        required_top.add("external_emergency_contact_performed")
    if set(receipt) != required_top:
        errors.append("receipt has an unsupported top-level shape")
    if receipt.get("schema_version") != 2:
        errors.append("schema_version must be 2")
    if receipt.get("suite_id") != contract["suite_id"]:
        errors.append("suite_id does not match the real-environment contract")
    if receipt.get("status") != "reviewed":
        errors.append("receipt must be owner reviewed")
    if receipt.get("reviewed_by_owner") is not True:
        errors.append("reviewed_by_owner must be true")
    reviewed_at = receipt.get("reviewed_at_unix_ms")
    if not isinstance(reviewed_at, int) or isinstance(reviewed_at, bool) or reviewed_at <= 0:
        errors.append("reviewed_at_unix_ms must be a positive integer")
    if profile == "voice":
        provenance = receipt.get("provenance")
        if not isinstance(provenance, str) or not provenance.strip():
            errors.append("review provenance is required")
    environment = receipt.get("environment")
    if not isinstance(environment, dict):
        errors.append("environment must be an object")
    else:
        if set(environment) != {"stable", "name", "version", "owner_consent"}:
            errors.append("environment has an unsupported shape")
        if environment.get("stable") is not True or environment.get("owner_consent") is not True:
            errors.append("stable environment and explicit owner consent are required")
    digest = receipt.get("recording_set_sha256")
    if (
        not isinstance(digest, str)
        or len(digest) != 64
        or any(character not in "0123456789abcdef" for character in digest)
    ):
        errors.append("recording_set_sha256 is invalid")
    if not isinstance(receipt.get("metrics"), dict) or not receipt["metrics"]:
        errors.append("measured metrics are required")
    if contract["requires_external_contact_false"] and receipt.get(
        "external_emergency_contact_performed"
    ) is not False:
        errors.append("external emergency contact must be false")
    try:
        current_binding = implementation_binding(repo_root, contract["suite_id"])
    except (BindingError, OSError, ValueError) as error:
        errors.append(f"current implementation binding is unavailable: {error}")
    else:
        if receipt.get("implementation_binding") != current_binding:
            errors.append("receipt targets a different implementation contract")
    try:
        current_runtime = runtime_artifact_binding(runtime_artifact)
    except (BindingError, OSError, ValueError) as error:
        errors.append(f"current runtime artifact is unavailable: {error}")
    else:
        if receipt.get("runtime_artifact") != current_runtime:
            errors.append("receipt targets a different installed runtime artifact")
    cases = receipt.get("cases")
    if not isinstance(cases, list):
        errors.append("cases must be an array")
        return errors
    if len(cases) < contract["minimum_cases"]:
        errors.append(
            f"at least {contract['minimum_cases']} case-level results are required"
        )
    identifiers: set[str] = set()
    for index, case in enumerate(cases):
        if not isinstance(case, dict):
            errors.append(f"case {index} must be an object")
            continue
        case_id = case.get("id")
        if not isinstance(case_id, str) or not case_id:
            errors.append(f"case {index} needs a non-empty id")
        elif case_id in identifiers:
            errors.append(f"duplicate case id: {case_id}")
        else:
            identifiers.add(case_id)
        if not isinstance(case.get("passed"), bool):
            errors.append(f"case {case_id or index}: passed must be boolean")
        if not case.get("evidence"):
            errors.append(f"case {case_id or index}: evidence is required")
        if case.get("passed") is False and not case.get("failure"):
            errors.append(f"case {case_id or index}: failure detail is required")
    return errors


def verify(args: argparse.Namespace) -> int:
    contract = CONTRACTS[args.profile]
    source = Path(os.path.abspath(Path(args.input).expanduser()))
    try:
        receipt = read_json(source)
        runtime_artifact = Path(
            getattr(args, "runtime_artifact", str(DEFAULT_RUNTIME_ARTIFACT))
        )
        errors = validate_source(
            args.profile, receipt, runtime_artifact=runtime_artifact
        )
        source_sha256: str | None = sha256_file(source)
    except (VerificationError, OSError, json.JSONDecodeError) as error:
        receipt = {}
        errors = [str(error)]
        source_sha256 = None
    source_cases = receipt.get("cases")
    cases = source_cases if isinstance(source_cases, list) else []
    if errors:
        failure = "; ".join(errors)
        cases = [
            {
                "id": f"missing-real-environment-evidence-{index:03d}",
                "passed": False,
                "failure": failure,
                "evidence": {"source_receipt_valid": False},
            }
            for index in range(1, contract["minimum_cases"] + 1)
        ]
    passed = sum(case.get("passed") is True for case in cases)
    total = len(cases)
    output = Path(os.path.abspath(Path(args.case_output).expanduser()))
    write_json(
        output,
        {
            "schema_version": 1,
            "suite_id": contract["suite_id"],
            "source_receipt": str(source),
            "source_sha256": source_sha256,
            "cases": cases,
        },
    )
    print(f"OVERALL {passed}/{total}")
    for error in errors:
        print(f"ERROR {error}")
    return 0 if not errors and passed == total else 1


def parser() -> argparse.ArgumentParser:
    value = argparse.ArgumentParser(description=__doc__)
    value.add_argument("--profile", choices=sorted(CONTRACTS), required=True)
    value.add_argument("--input", required=True)
    value.add_argument("--case-output", required=True)
    return value


if __name__ == "__main__":
    try:
        raise SystemExit(verify(parser().parse_args()))
    except (OSError, ValueError) as error:
        print(f"real-environment receipt verifier: {error}", file=sys.stderr)
        raise SystemExit(2)
