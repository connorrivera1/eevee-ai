#!/usr/bin/env python3
"""Run an exact bounded Vitest surface and emit a case-level bench receipt."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    partial = path.with_suffix(path.suffix + ".partial")
    with partial.open("w", encoding="utf-8") as handle:
        json.dump(value, handle, indent=2, sort_keys=True)
        handle.write("\n")
    partial.replace(path)


def bounded_text(value: object, limit: int = 4_000) -> str:
    return str(value or "").strip()[:limit]


def assertion_cases(report: dict[str, Any], evidence_report: Path) -> list[dict[str, Any]]:
    cases: list[dict[str, Any]] = []
    seen: dict[str, int] = {}
    for file_result in report.get("testResults", []):
        source = str(file_result.get("name") or "unknown")
        for assertion in file_result.get("assertionResults", []):
            full_name = bounded_text(assertion.get("fullName") or assertion.get("title"), 1_000)
            base = full_name or f"unnamed assertion in {Path(source).name}"
            index = seen.get(base, 0) + 1
            seen[base] = index
            case_id = base if index == 1 else f"{base} [{index}]"
            status = str(assertion.get("status") or "unknown")
            passed = status == "passed"
            case: dict[str, Any] = {
                "id": case_id,
                "passed": passed,
                "duration_ms": int(assertion.get("duration") or 0),
                "requirement": full_name,
                "source": source,
                "evidence": str(evidence_report),
            }
            if not passed:
                messages = assertion.get("failureMessages") or file_result.get("message") or status
                if isinstance(messages, list):
                    messages = "\n".join(str(item) for item in messages)
                case["failure"] = bounded_text(messages)
            cases.append(case)
    return cases


def run(args: argparse.Namespace) -> int:
    repo_root = Path(args.repo_root).expanduser().resolve()
    ui_root = repo_root / "apps" / "desktop" / "ui"
    vitest = ui_root / "node_modules" / ".bin" / "vitest"
    if not vitest.is_file():
        raise ValueError("the pinned desktop Vitest runtime is unavailable")
    output = Path(args.output).expanduser().resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="eevee-vitest-") as directory:
        raw_report = Path(directory) / "report.json"
        argv = [
            "/usr/bin/nice",
            "-n",
            "10",
            str(vitest),
            "run",
            *args.test_file,
            "--reporter=json",
            f"--outputFile={raw_report}",
            "--no-file-parallelism",
            "--maxWorkers=1",
        ]
        started = time.monotonic()
        completed = subprocess.run(
            argv,
            cwd=ui_root,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=False,
            env={**os.environ, "CI": "1"},
        )
        elapsed_ms = round((time.monotonic() - started) * 1_000)
        if raw_report.is_file():
            with raw_report.open(encoding="utf-8") as handle:
                report = json.load(handle)
        else:
            report = {}
        evidence_report = output.with_name(f"{output.stem}.vitest-report.json")
        stdout_log = output.with_name(f"{output.stem}.vitest.log")
        write_json(evidence_report, report)
        stdout_log.write_text(completed.stdout or "", encoding="utf-8")
        cases = assertion_cases(report, evidence_report)
        if not cases:
            cases = [
                {
                    "id": "vitest-runtime",
                    "passed": False,
                    "duration_ms": elapsed_ms,
                    "requirement": "The exact installed voice UI test surface executes.",
                    "evidence": str(stdout_log),
                    "failure": bounded_text(completed.stdout or f"Vitest exited {completed.returncode}"),
                }
            ]
        receipt = {
            "schema_version": 1,
            "suite_id": args.suite_id,
            "generated_at_utc": datetime.now(timezone.utc).isoformat(),
            "environment": {
                "stable": True,
                "name": "desktop-ui-vitest",
                "version": bounded_text(report.get("version") or "4", 100),
                "real_audio": False,
                "real_emergency_services_enabled": False,
            },
            "command_exit_code": completed.returncode,
            "duration_ms": elapsed_ms,
            "artifacts": {
                "vitest_report": str(evidence_report),
                "stdout_log": str(stdout_log),
            },
            "cases": cases,
        }
        write_json(output, receipt)
    passed = sum(bool(case["passed"]) for case in cases)
    print(f"OVERALL {passed}/{len(cases)}")
    print(f"receipt: {output}")
    return 0 if completed.returncode == 0 and passed == len(cases) else 1


def parser() -> argparse.ArgumentParser:
    value = argparse.ArgumentParser(description=__doc__)
    value.add_argument("--repo-root", required=True)
    value.add_argument("--suite-id", required=True)
    value.add_argument("--output", required=True)
    value.add_argument("--test-file", action="append", required=True)
    return value


def main() -> int:
    try:
        return run(parser().parse_args())
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"Vitest scenario runner: {error}", file=os.sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
