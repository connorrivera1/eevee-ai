#!/usr/bin/env python3
"""Run exact deterministic scenario tests and emit a case-level receipt.

Most cases name one Rust unit test. A manifest may also name a fixed local
Node test command when the installed runtime delegates to a script executable;
that command remains manifest-authored, bounded, and free of shell expansion.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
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
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def validate_manifest(manifest: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    if manifest.get("schema_version") != 1:
        errors.append("schema_version must be 1")
    if not isinstance(manifest.get("suite_id"), str) or not manifest.get("suite_id"):
        errors.append("suite_id is required")
    crate = manifest.get("crate", "eevee-voice")
    if not isinstance(crate, str) or not crate:
        errors.append("crate must be a non-empty string")
    cases = manifest.get("cases")
    if not isinstance(cases, list) or not cases:
        return [*errors, "cases must be a non-empty array"]
    ids: set[str] = set()
    tests: set[tuple[str, str]] = set()
    commands: set[tuple[str, ...]] = set()
    for index, case in enumerate(cases):
        if not isinstance(case, dict):
            errors.append(f"case {index} must be an object")
            continue
        case_id = case.get("id")
        test = case.get("rust_test")
        command = case.get("command")
        case_crate = case.get("crate", crate)
        if not isinstance(case_id, str) or not case_id:
            errors.append(f"case {index} requires id")
        elif case_id in ids:
            errors.append(f"duplicate case id: {case_id}")
        else:
            ids.add(case_id)
        has_rust_test = isinstance(test, str)
        has_command = isinstance(command, list)
        if has_rust_test == has_command:
            errors.append(
                f"case {case_id or index} requires exactly one Rust test or fixed command"
            )
        elif has_rust_test:
            if not isinstance(case_crate, str) or not case_crate:
                errors.append(f"case {case_id or index} crate must be a non-empty string")
            if re.fullmatch(r"[A-Za-z0-9_]+(?:::[A-Za-z0-9_]+)+", test) is None:
                errors.append(f"case {case_id or index} requires one exact Rust test")
            elif (case_crate, test) in tests:
                errors.append(f"duplicate Rust test: {case_crate}:{test}")
            else:
                tests.add((case_crate, test))
        else:
            if (
                not command
                or len(command) > 32
                or any(not isinstance(item, str) or not item for item in command)
                or command[0] != "{node}"
                or any("{" in item or "}" in item for item in command[1:])
            ):
                errors.append(
                    f"case {case_id or index} command must be a bounded fixed Node argv"
                )
            else:
                identity = tuple(command)
                if identity in commands:
                    errors.append(f"duplicate fixed command: {' '.join(command)}")
                else:
                    commands.add(identity)
            pattern = case.get("success_pattern")
            if not isinstance(pattern, str) or not pattern:
                errors.append(f"case {case_id or index} command requires success_pattern")
            else:
                try:
                    re.compile(pattern)
                except re.error:
                    errors.append(f"case {case_id or index} success_pattern is invalid")
        if not isinstance(case.get("requirement"), str) or not case.get("requirement"):
            errors.append(f"case {case_id or index} requires requirement")
    return errors


def resolve_cargo() -> str:
    resolved = shutil.which("cargo")
    if resolved:
        return resolved
    fallback = Path.home() / ".cargo" / "bin" / "cargo"
    if fallback.is_file():
        return str(fallback)
    raise ValueError("Cargo runtime is unavailable")


def resolve_node() -> str:
    resolved = shutil.which("node")
    if resolved:
        return resolved
    fallback = Path.home() / ".local" / "bin" / "node"
    if fallback.is_file():
        return str(fallback)
    raise ValueError("Node runtime is unavailable")


def rust_test_argv(
    crate: str, rust_test: str, cargo: str = "cargo"
) -> list[str]:
    """Keep every deterministic scenario single-job and low priority."""
    return [
        "/usr/bin/nice",
        "-n",
        "10",
        cargo,
        "test",
        "--jobs",
        "1",
        "-p",
        crate,
        "--lib",
        rust_test,
        "--",
        "--exact",
    ]


def fixed_command_argv(command: list[str], node: str) -> list[str]:
    """Expand the one trusted runtime token without invoking a shell."""
    return [node if item == "{node}" else item for item in command]


def measured_metrics(
    manifest: dict[str, Any], cases: list[dict[str, Any]]
) -> dict[str, Any]:
    """Derive reproducible rates from named scenario groups when supplied."""
    groups = manifest.get("metric_case_groups")
    if not isinstance(groups, dict):
        return {}
    by_id = {case["id"]: case for case in cases}
    measurements: dict[str, Any] = {}
    failure_metrics = {
        "human_intervention_rate",
        "wrong_app_interaction_rate",
        "wrong_tab_interaction_rate",
        "false_success_claims",
        "interference_with_connor",
    }
    overall_passed = sum(bool(case["passed"]) for case in cases)
    measurements["task_completion"] = {
        "value": overall_passed / len(cases),
        "passed_cases": overall_passed,
        "total_cases": len(cases),
    }
    for name, case_ids in groups.items():
        if not isinstance(name, str) or not isinstance(case_ids, list) or not case_ids:
            continue
        selected = [by_id[case_id] for case_id in case_ids if case_id in by_id]
        if len(selected) != len(case_ids):
            continue
        passed = sum(bool(case["passed"]) for case in selected)
        success_rate = passed / len(selected)
        value = 1.0 - success_rate if name in failure_metrics else success_rate
        measurements[name] = {
            "value": value,
            "passed_cases": passed,
            "total_cases": len(selected),
            "case_ids": case_ids,
        }
    targets = manifest.get("targets")
    if isinstance(targets, dict):
        for target_name, target in targets.items():
            if not isinstance(target, (int, float)):
                continue
            suffix = "_min" if target_name.endswith("_min") else "_max" if target_name.endswith("_max") else None
            if suffix is None:
                continue
            metric_name = target_name[: -len(suffix)]
            measurement = measurements.get(metric_name)
            if not isinstance(measurement, dict):
                continue
            measurement["target"] = float(target)
            measurement["target_direction"] = suffix[1:]
            measurement["target_met"] = (
                measurement["value"] >= target
                if suffix == "_min"
                else measurement["value"] <= target
            )
    return measurements


def run(args: argparse.Namespace) -> int:
    manifest_path = Path(args.manifest).expanduser().resolve()
    repo_root = Path(args.repo_root).expanduser().resolve()
    output = Path(args.output).expanduser().resolve()
    manifest = read_json(manifest_path)
    errors = validate_manifest(manifest)
    if errors:
        for error in errors:
            print(f"manifest error: {error}", file=sys.stderr)
        return 2
    logs = output.parent / f"{output.stem}-logs"
    logs.mkdir(parents=True, exist_ok=True)
    cases: list[dict[str, Any]] = []
    crate = manifest.get("crate", "eevee-voice")
    cargo = resolve_cargo() if any("rust_test" in case for case in manifest["cases"]) else None
    node = resolve_node() if any("command" in case for case in manifest["cases"]) else None
    for case in manifest["cases"]:
        case_crate = case.get("crate", crate)
        started = time.monotonic()
        if "rust_test" in case:
            assert cargo is not None
            argv = rust_test_argv(case_crate, case["rust_test"], cargo)
            success_pattern = r"1 passed; 0 failed"
        else:
            assert node is not None
            argv = fixed_command_argv(case["command"], node)
            success_pattern = case["success_pattern"]
        completed = subprocess.run(
            argv,
            cwd=repo_root,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=False,
        )
        duration_ms = round((time.monotonic() - started) * 1000)
        log = logs / f"{case['id']}.log"
        log.write_text(completed.stdout, encoding="utf-8")
        passed = completed.returncode == 0 and re.search(
            success_pattern, completed.stdout, re.MULTILINE
        ) is not None
        result: dict[str, Any] = {
            "id": case["id"],
            "passed": passed,
            "duration_ms": duration_ms,
            "requirement": case["requirement"],
            "evidence": str(log),
        }
        if "rust_test" in case:
            result.update(crate=case_crate, rust_test=case["rust_test"])
        else:
            result.update(command=case["command"], success_pattern=success_pattern)
        if not passed:
            tail = "\n".join(completed.stdout.splitlines()[-12:]).strip()
            result["failure"] = tail or f"cargo exited {completed.returncode}"
        cases.append(result)
        print(f"CASE {case['id']} {'PASS' if passed else 'FAIL'}", flush=True)
    environment = {
        "stable": True,
        "name": f"{crate}-rust-simulation",
        "version": "1",
        "real_emergency_services_enabled": False,
        "real_audio": False,
    }
    environment.update(manifest.get("environment") or {})
    effective_suite_id = args.suite_id or manifest["suite_id"]
    receipt = {
        "schema_version": 1,
        "suite_id": effective_suite_id,
        "manifest_sha256": sha256_file(manifest_path),
        "generated_at_utc": datetime.now(timezone.utc).isoformat(),
        "environment": environment,
        "cases": cases,
    }
    metrics = measured_metrics(manifest, cases)
    if metrics:
        receipt["metrics"] = metrics
    if isinstance(manifest.get("targets"), dict):
        receipt["targets"] = manifest["targets"]
    write_json(output, receipt)
    passed = sum(case["passed"] for case in cases)
    if manifest["suite_id"] == "eevee_computer_bench":
        print(f"EEVEE-COMPUTER-BENCH {passed}/{len(cases)}")
    print(f"OVERALL {passed}/{len(cases)}")
    print(f"receipt: {output}")
    return 0 if passed == len(cases) else 1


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
    for command in ("validate", "run"):
        item = sub.add_parser(command)
        item.add_argument("--manifest", required=True)
        item.add_argument("--suite-id")
        item.set_defaults(func=validate if command == "validate" else run)
        if command == "run":
            item.add_argument("--repo-root", required=True)
            item.add_argument("--output", required=True)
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
