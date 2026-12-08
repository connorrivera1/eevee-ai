#!/usr/bin/env python3
"""Atomically maintain Eevee's bounded project-health report."""

from __future__ import annotations

import argparse
import json
import os
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict


SCHEMA_VERSION = 1
SUMMARY_LIMIT = 240
REPORT_SIZE_LIMIT = 64 * 1024
TOP_LEVEL_STATUSES = {"running", "passed", "failed"}
STAGE_STATUSES = {"pending", "running", "passed", "failed"}
STAGE_NAMES = (
    "ui_typecheck",
    "ui_lint",
    "ui_tests",
    "rust_tests",
    "bundle_build",
    "code_signature",
    "install",
    "launch",
)
TOP_LEVEL_FIELDS = {
    "schema_version",
    "status",
    "started_at",
    "updated_at",
    "completed_at",
    "failed_stage",
    "stages",
}
STAGE_FIELDS = {
    "status",
    "started_at",
    "updated_at",
    "completed_at",
    "summary",
}


def utc_timestamp() -> str:
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def bounded_summary(value: str) -> str:
    normalized = " ".join(value.split())
    if not normalized:
        raise ValueError("summary must contain visible text")
    return normalized[:SUMMARY_LIMIT]


def pending_stage() -> Dict[str, Any]:
    return {
        "status": "pending",
        "started_at": None,
        "updated_at": None,
        "completed_at": None,
        "summary": None,
    }


def initial_report(now: str) -> Dict[str, Any]:
    return {
        "schema_version": SCHEMA_VERSION,
        "status": "running",
        "started_at": now,
        "updated_at": now,
        "completed_at": None,
        "failed_stage": None,
        "stages": {name: pending_stage() for name in STAGE_NAMES},
    }


def require_timestamp(value: Any, field: str, nullable: bool) -> None:
    if value is None and nullable:
        return
    if not isinstance(value, str):
        raise ValueError(f"{field} must be an RFC3339 UTC timestamp")
    try:
        parsed = datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ")
    except ValueError as error:
        raise ValueError(f"{field} must use YYYY-MM-DDTHH:MM:SSZ") from error
    if parsed.tzinfo is not None:
        raise ValueError(f"{field} must use the literal UTC Z suffix")


def validate_report(report: Dict[str, Any]) -> None:
    if set(report) != TOP_LEVEL_FIELDS:
        raise ValueError("project-health report has unknown or missing top-level fields")
    if report["schema_version"] != SCHEMA_VERSION:
        raise ValueError("project-health report schema version is unsupported")
    if report["status"] not in TOP_LEVEL_STATUSES:
        raise ValueError("project-health report status is invalid")
    require_timestamp(report["started_at"], "started_at", nullable=False)
    require_timestamp(report["updated_at"], "updated_at", nullable=False)
    require_timestamp(report["completed_at"], "completed_at", nullable=True)

    stages = report["stages"]
    if not isinstance(stages, dict) or tuple(stages) != STAGE_NAMES:
        raise ValueError("project-health report stages do not match the fixed schema")
    for name, stage in stages.items():
        if not isinstance(stage, dict) or set(stage) != STAGE_FIELDS:
            raise ValueError(f"stage {name} has unknown or missing fields")
        if stage["status"] not in STAGE_STATUSES:
            raise ValueError(f"stage {name} has an invalid status")
        require_timestamp(stage["started_at"], f"{name}.started_at", nullable=True)
        require_timestamp(stage["updated_at"], f"{name}.updated_at", nullable=True)
        require_timestamp(stage["completed_at"], f"{name}.completed_at", nullable=True)
        summary = stage["summary"]
        if summary is not None and (
            not isinstance(summary, str)
            or not summary
            or len(summary) > SUMMARY_LIMIT
            or summary != " ".join(summary.split())
        ):
            raise ValueError(f"stage {name} has an invalid bounded summary")
        if stage["status"] == "pending":
            if any(stage[field] is not None for field in STAGE_FIELDS - {"status"}):
                raise ValueError(f"pending stage {name} must not claim activity")
        elif stage["status"] == "running":
            if (
                stage["started_at"] is None
                or stage["updated_at"] is None
                or stage["completed_at"] is not None
                or summary is None
            ):
                raise ValueError(f"running stage {name} has incomplete timing")
        elif (
            stage["started_at"] is None
            or stage["updated_at"] is None
            or stage["completed_at"] is None
            or summary is None
        ):
            raise ValueError(f"terminal stage {name} has incomplete timing")

    failed_stage = report["failed_stage"]
    if report["status"] == "running":
        if report["completed_at"] is not None or failed_stage is not None:
            raise ValueError("running report cannot claim completion or failure")
    elif report["status"] == "passed":
        if report["completed_at"] is None or failed_stage is not None:
            raise ValueError("passed report has contradictory terminal fields")
        if any(stage["status"] != "passed" for stage in stages.values()):
            raise ValueError("passed report requires every stage to pass")
    else:
        if (
            report["completed_at"] is None
            or failed_stage not in STAGE_NAMES
            or stages[failed_stage]["status"] != "failed"
        ):
            raise ValueError("failed report must identify its failed stage")


def read_report(path: Path) -> Dict[str, Any]:
    try:
        if path.stat().st_size > REPORT_SIZE_LIMIT:
            raise ValueError("project-health report exceeds its size limit")
        value = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as error:
        raise ValueError("project-health report has not been initialized") from error
    except (OSError, json.JSONDecodeError) as error:
        raise ValueError("project-health report is unreadable") from error
    if not isinstance(value, dict):
        raise ValueError("project-health report must be a JSON object")
    validate_report(value)
    return value


def atomic_write(path: Path, report: Dict[str, Any]) -> None:
    validate_report(report)
    path.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temporary_name = tempfile.mkstemp(
        prefix=f".{path.name}.",
        suffix=".tmp",
        dir=path.parent,
    )
    temporary = Path(temporary_name)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
            os.fchmod(handle.fileno(), 0o644)
            json.dump(report, handle, ensure_ascii=False, indent=2)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
        directory_descriptor = os.open(path.parent, os.O_RDONLY)
        try:
            os.fsync(directory_descriptor)
        finally:
            os.close(directory_descriptor)
    finally:
        try:
            temporary.unlink()
        except FileNotFoundError:
            pass


def update_stage(
    path: Path,
    stage_name: str,
    status: str,
    summary: str,
) -> None:
    if stage_name not in STAGE_NAMES:
        raise ValueError(f"unknown project-health stage: {stage_name}")
    if status not in {"running", "passed", "failed"}:
        raise ValueError(f"invalid stage transition: {status}")

    report = read_report(path)
    if report["status"] != "running":
        raise ValueError("terminal project-health report cannot be changed")
    stage = report["stages"][stage_name]
    now = utc_timestamp()
    if status == "running":
        if stage["status"] != "pending":
            raise ValueError(f"stage {stage_name} has already started")
        stage.update(
            {
                "status": "running",
                "started_at": now,
                "updated_at": now,
                "summary": bounded_summary(summary),
            }
        )
    else:
        if stage["status"] != "running":
            raise ValueError(f"stage {stage_name} is not running")
        stage.update(
            {
                "status": status,
                "updated_at": now,
                "completed_at": now,
                "summary": bounded_summary(summary),
            }
        )
        if status == "failed":
            report.update(
                {
                    "status": "failed",
                    "updated_at": now,
                    "completed_at": now,
                    "failed_stage": stage_name,
                }
            )
    report["updated_at"] = now
    atomic_write(path, report)


def complete_report(path: Path) -> None:
    report = read_report(path)
    if report["status"] != "running":
        raise ValueError("only a running project-health report can pass")
    if any(stage["status"] != "passed" for stage in report["stages"].values()):
        raise ValueError("project-health report cannot pass before every stage passes")
    now = utc_timestamp()
    report.update(
        {
            "status": "passed",
            "updated_at": now,
            "completed_at": now,
            "failed_stage": None,
        }
    )
    atomic_write(path, report)


def parse_arguments() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    subcommands = parser.add_subparsers(dest="command", required=True)
    subcommands.add_parser("init")
    subcommands.add_parser("complete")
    subcommands.add_parser("validate")
    for command in ("start", "pass", "fail"):
        transition = subcommands.add_parser(command)
        transition.add_argument("--stage", required=True, choices=STAGE_NAMES)
        transition.add_argument("--summary", required=True)
    return parser.parse_args()


def main() -> int:
    arguments = parse_arguments()
    try:
        if arguments.command == "init":
            atomic_write(arguments.output, initial_report(utc_timestamp()))
        elif arguments.command == "complete":
            complete_report(arguments.output)
        elif arguments.command == "validate":
            read_report(arguments.output)
        else:
            status = {
                "start": "running",
                "pass": "passed",
                "fail": "failed",
            }[arguments.command]
            update_stage(
                arguments.output,
                arguments.stage,
                status,
                arguments.summary,
            )
    except (OSError, ValueError) as error:
        print(f"project-health report error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
