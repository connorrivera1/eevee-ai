#!/usr/bin/env python3
"""Run expert-escalation decisions and hidden-advice boundary scenarios."""

from __future__ import annotations

import argparse
import json
import subprocess
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


BOUNDARY_TESTS = [
    (
        "ordinary-work-does-not-escalate",
        "tests::ordinary_work_stays_on_the_local_primary",
        "Ordinary work stays on the local primary and does not spend an expert call.",
    ),
    (
        "expert-advice-is-hidden",
        "tests::expert_advises_but_the_primary_still_speaks",
        "The expert only advises; the primary produces Eevee's owner-facing answer.",
    ),
    (
        "low-confidence-second-pass",
        "tests::low_primary_confidence_can_trigger_escalation_after_the_first_pass",
        "Observed low primary confidence can escalate after the first local pass.",
    ),
    (
        "expert-unavailable-fails-soft",
        "tests::expert_failure_degrades_to_the_valid_primary_answer",
        "Expert unavailability preserves a valid local answer and records the failure.",
    ),
    (
        "secret-context-filter",
        "tests::secrets_and_local_only_context_never_reach_the_remote_expert",
        "Secrets and local-only context never enter the remote expert packet.",
    ),
    (
        "evidence-not-task-name",
        "tests::escalation_requires_evidence_not_a_task_name",
        "Escalation is based on evidence signals, not a task label.",
    ),
    (
        "verified-model-contract",
        "tests::default_configuration_uses_the_verified_provider_model_ids",
        "The local and hidden expert roles use the verified swappable model identifiers.",
    ),
]


def atomic_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    temporary.replace(path)


def run_command(argv: list[str], cwd: Path) -> tuple[int, str, int]:
    started = time.monotonic()
    completed = subprocess.run(
        argv,
        cwd=cwd,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        check=False,
    )
    return completed.returncode, completed.stdout, round((time.monotonic() - started) * 1000)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", required=True)
    parser.add_argument("--output", required=True)
    args = parser.parse_args()
    repo = Path(args.repo_root).expanduser().resolve()
    output = Path(args.output).expanduser().resolve()
    logs = output.parent / f"{output.stem}-logs"
    logs.mkdir(parents=True, exist_ok=True)
    cases: list[dict[str, Any]] = []

    status, raw, duration_ms = run_command(
        [
            "/usr/bin/nice", "-n", "10", "cargo", "run", "--jobs", "1",
            "-p", "eevee-intelligence", "--example", "expert_policy_bench", "--quiet",
        ],
        repo,
    )
    policy_log = logs / "policy-cases.log"
    policy_log.write_text(raw)
    parsed = []
    for line in raw.splitlines():
        if line.startswith("CASE_JSON "):
            parsed.append(json.loads(line.removeprefix("CASE_JSON ")))
    if status != 0 or not parsed:
        cases.append(
            {
                "id": "policy-runner",
                "passed": False,
                "duration_ms": duration_ms,
                "evidence": str(policy_log),
                "failure": f"policy runner exited {status} or emitted no cases",
            }
        )
    else:
        each_duration = duration_ms // len(parsed)
        for result in parsed:
            case = {
                "id": result["id"],
                "passed": bool(result["passed"]),
                "duration_ms": each_duration,
                "evidence": str(policy_log),
                "expected_escalation": result["expected_escalation"],
                "actual_escalation": result["actual_escalation"],
                "score": result["score"],
                "reasons": result["reasons"],
            }
            if not case["passed"]:
                case["failure"] = "escalation decision did not match the defined scenario"
            cases.append(case)

    for case_id, rust_test, requirement in BOUNDARY_TESTS:
        status, raw, duration_ms = run_command(
            [
                "/usr/bin/nice", "-n", "10", "cargo", "test", "--jobs", "1",
                "-p", "eevee-intelligence", "--lib", rust_test,
                "--", "--exact",
            ],
            repo,
        )
        log = logs / f"{case_id}.log"
        log.write_text(raw)
        passed = status == 0 and "1 passed; 0 failed" in raw
        case = {
            "id": case_id,
            "passed": passed,
            "duration_ms": duration_ms,
            "requirement": requirement,
            "evidence": str(log),
            "rust_test": rust_test,
        }
        if not passed:
            case["failure"] = "\n".join(raw.splitlines()[-12:]) or f"cargo exited {status}"
        cases.append(case)
        print(f"CASE {case_id} {'PASS' if passed else 'FAIL'}", flush=True)

    receipt = {
        "schema_version": 1,
        "suite_id": "stable_expert_escalation",
        "generated_at_utc": datetime.now(timezone.utc).isoformat(),
        "environment": {
            "stable": True,
            "name": "eevee-expert-policy-and-mock-provider-v1",
            "version": "1",
            "real_remote_expert_called": False,
        },
        "cases": cases,
    }
    atomic_json(output, receipt)
    passed = sum(case["passed"] for case in cases)
    print(f"OVERALL {passed}/{len(cases)}")
    print(f"receipt: {output}")
    return 0 if passed == len(cases) else 1


if __name__ == "__main__":
    raise SystemExit(main())
