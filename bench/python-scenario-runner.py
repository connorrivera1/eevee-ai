#!/usr/bin/env python3
"""Run exact, network-denied Python scenarios and emit a case-level receipt."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


def read_json(path: Path) -> dict[str, Any]:
    with path.open(encoding="utf-8") as handle:
        value = json.load(handle)
    if not isinstance(value, dict):
        raise ValueError(f"{path} must contain one JSON object")
    return value


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    with temporary.open("w", encoding="utf-8") as handle:
        json.dump(value, handle, indent=2, sort_keys=True)
        handle.write("\n")
    temporary.replace(path)


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def validate_manifest(manifest: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    if manifest.get("schema_version") != 1:
        errors.append("schema_version must be 1")
    if not isinstance(manifest.get("suite_id"), str) or not manifest.get("suite_id"):
        errors.append("suite_id is required")
    cases = manifest.get("cases")
    if not isinstance(cases, list) or not cases:
        return [*errors, "cases must be a non-empty array"]
    ids: set[str] = set()
    nodes: set[str] = set()
    for index, case in enumerate(cases):
        if not isinstance(case, dict):
            errors.append(f"case {index} must be an object")
            continue
        case_id = case.get("id")
        node = case.get("pytest_node")
        if not isinstance(case_id, str) or not case_id:
            errors.append(f"case {index} requires id")
        elif case_id in ids:
            errors.append(f"duplicate case id: {case_id}")
        else:
            ids.add(case_id)
        if not isinstance(node, str) or not node.startswith("tests/") or "::test_" not in node:
            errors.append(f"case {case_id or index} requires one exact pytest test node")
        elif node in nodes:
            errors.append(f"duplicate pytest node: {node}")
        else:
            nodes.add(node)
        if not isinstance(case.get("requirement"), str) or not case.get("requirement"):
            errors.append(f"case {case_id or index} requires requirement")
    return errors


def safe_environment() -> dict[str, str]:
    blocked_fragments = ("TOKEN", "SECRET", "PASSWORD", "CREDENTIAL", "API_KEY")
    environment = {
        key: value
        for key, value in os.environ.items()
        if not any(fragment in key.upper() for fragment in blocked_fragments)
    }
    environment.update(
        {
            "PYTHONDONTWRITEBYTECODE": "1",
            "RF_PUBLISH_ENABLED": "0",
            "RANKFORGE_PUBLISH_ENABLED": "0",
            "EEVEE_LIVE_EMERGENCY_TRANSPORT": "0",
        }
    )
    return environment


def run(args: argparse.Namespace) -> int:
    manifest_path = Path(args.manifest).expanduser().resolve()
    project_root = Path(args.project_root).expanduser().resolve()
    # Preserve the virtual-environment launcher path. Resolving its symlink
    # turns it into the base interpreter and drops the venv's site-packages.
    python = Path(os.path.abspath(Path(args.python).expanduser()))
    output = Path(args.output).expanduser().resolve()
    manifest = read_json(manifest_path)
    errors = validate_manifest(manifest)
    if errors:
        for error in errors:
            print(f"manifest error: {error}", file=sys.stderr)
        return 2
    if not python.is_file():
        raise ValueError(f"Python runtime is unavailable: {python}")
    sandbox = Path("/usr/bin/sandbox-exec")
    if not sandbox.is_file():
        raise ValueError("macOS network-denial sandbox is unavailable")
    logs = output.parent / f"{output.stem}-logs"
    logs.mkdir(parents=True, exist_ok=True)
    results: list[dict[str, Any]] = []
    for case in manifest["cases"]:
        started = time.monotonic()
        command = [
            str(sandbox),
            "-p",
            "(version 1)(allow default)(deny network*)",
            str(python),
            "-m",
            "pytest",
            "-q",
            case["pytest_node"],
        ]
        completed = subprocess.run(
            command,
            cwd=project_root,
            env=safe_environment(),
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=False,
        )
        duration_ms = round((time.monotonic() - started) * 1000)
        log = logs / f"{case['id']}.log"
        log.write_text(completed.stdout, encoding="utf-8")
        passed = completed.returncode == 0 and " passed" in completed.stdout
        result: dict[str, Any] = {
            "id": case["id"],
            "passed": passed,
            "duration_ms": duration_ms,
            "requirement": case["requirement"],
            "evidence": str(log),
            "pytest_node": case["pytest_node"],
        }
        if not passed:
            result["failure"] = (
                "\n".join(completed.stdout.splitlines()[-16:]).strip()
                or f"pytest exited {completed.returncode}"
            )
        results.append(result)
        print(f"CASE {case['id']} {'PASS' if passed else 'FAIL'}", flush=True)
    effective_suite_id = args.suite_id or manifest["suite_id"]
    receipt = {
        "schema_version": 1,
        "suite_id": effective_suite_id,
        "manifest_sha256": sha256_file(manifest_path),
        "generated_at_utc": datetime.now(timezone.utc).isoformat(),
        "environment": {
            "stable": True,
            "name": "network-denied-python-simulation",
            "version": "1",
            "real_network_used": False,
            "credentials_forwarded": False,
            **(manifest.get("environment") or {}),
        },
        "cases": results,
    }
    write_json(output, receipt)
    passed = sum(case["passed"] for case in results)
    print(f"OVERALL {passed}/{len(results)}")
    print(f"receipt: {output}")
    return 0 if passed == len(results) else 1


def validate(args: argparse.Namespace) -> int:
    manifest = read_json(Path(args.manifest).expanduser().resolve())
    errors = validate_manifest(manifest)
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 1
    print(f"{args.suite_id or manifest['suite_id']}: {len(manifest['cases'])} exact scenarios")
    return 0


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    sub = root.add_subparsers(dest="command", required=True)
    validate_parser = sub.add_parser("validate")
    validate_parser.add_argument("--manifest", required=True)
    validate_parser.add_argument("--suite-id")
    validate_parser.set_defaults(func=validate)
    run_parser = sub.add_parser("run")
    run_parser.add_argument("--manifest", required=True)
    run_parser.add_argument("--suite-id")
    run_parser.add_argument("--project-root", required=True)
    run_parser.add_argument("--python", required=True)
    run_parser.add_argument("--output", required=True)
    run_parser.set_defaults(func=run)
    return root


def main() -> int:
    args = parser().parse_args()
    try:
        return int(args.func(args))
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"scenario runner: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
