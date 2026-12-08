#!/usr/bin/env python3
"""Run a non-ML test command inside a small, fail-closed resource envelope."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import signal
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "runtime"))

from heavy_compute_guard import GIB, current_snapshot, worktree_fingerprint


class ExternalStopRequested(Exception):
    def __init__(self, signum: int) -> None:
        super().__init__(signum)
        self.signum = signum


def atomic_json(path: Path, value: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    temporary.replace(path)


def parse_group_rss_kib(output: str, process_group: int) -> int:
    total = 0
    for line in output.splitlines():
        fields = line.split()
        if len(fields) != 2:
            continue
        try:
            pgid, rss_kib = map(int, fields)
        except ValueError:
            continue
        if pgid == process_group:
            total += max(rss_kib, 0)
    return total


def process_group_rss_bytes(process_group: int) -> int:
    completed = subprocess.run(
        ["/bin/ps", "-axo", "pgid=,rss="],
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if completed.returncode != 0:
        raise RuntimeError("could not inspect bounded command memory")
    return parse_group_rss_kib(completed.stdout, process_group) * 1024


def process_group_alive(process_group: int) -> bool:
    try:
        os.killpg(process_group, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def runtime_limit_reached(
    started_monotonic: float,
    max_runtime_seconds: float,
    *,
    now_monotonic: float | None = None,
) -> bool:
    if max_runtime_seconds <= 0.0:
        return False
    now = time.monotonic() if now_monotonic is None else now_monotonic
    return now - started_monotonic >= max_runtime_seconds


def swap_start_has_growth_headroom(
    initial_swap_used_bytes: int,
    max_swap_used_bytes: int,
    max_swap_growth_bytes: int,
) -> bool:
    """Require the absolute ceiling to contain the full configured growth budget."""
    return (
        initial_swap_used_bytes + max_swap_growth_bytes
        <= max_swap_used_bytes
    )


def final_exit_status(child_status: int, worktree_unchanged: bool) -> int:
    """Make source-state drift fail closed even when the child also failed.

    Some benchmark commands intentionally return 1 when quality gates miss,
    and their caller accepts that code so it can inspect the run receipt.  A
    worktree mutation must override that ordinary benchmark result; otherwise
    a simultaneous test failure hides the integrity violation.
    """
    return child_status if worktree_unchanged else 76


def stop_group(process: subprocess.Popen[Any], grace_seconds: float = 3.0) -> None:
    process_group = process.pid
    if not process_group_alive(process_group):
        return
    try:
        os.killpg(process_group, signal.SIGTERM)
    except ProcessLookupError:
        return
    except PermissionError:
        return
    deadline = time.monotonic() + grace_seconds
    while process_group_alive(process_group) and time.monotonic() < deadline:
        time.sleep(0.05)
    if process_group_alive(process_group):
        try:
            os.killpg(process_group, signal.SIGKILL)
        except ProcessLookupError:
            pass
        except PermissionError:
            pass
    try:
        process.wait(timeout=1.0)
    except subprocess.TimeoutExpired:
        pass


def parser() -> argparse.ArgumentParser:
    command = argparse.ArgumentParser(description=__doc__)
    command.add_argument("--cwd", required=True)
    command.add_argument("--receipt", required=True)
    command.add_argument("--repo-root")
    command.add_argument("--require-clean-worktree", action="store_true")
    command.add_argument("--min-free-memory-percent", type=float, default=60.0)
    command.add_argument("--max-group-rss-mib", type=float, default=2048.0)
    command.add_argument("--max-load-per-cpu", type=float, default=0.75)
    command.add_argument("--max-swap-used-gib", type=float, default=2.0)
    command.add_argument("--min-swap-free-gib", type=float, default=4.0)
    command.add_argument("--max-swap-growth-gib", type=float, default=0.5)
    command.add_argument("--check-interval-seconds", type=float, default=1.0)
    command.add_argument("--memory-pressure-breach-samples", type=int, default=3)
    command.add_argument("--termination-grace-seconds", type=float, default=3.0)
    command.add_argument(
        "--max-runtime-seconds",
        type=float,
        default=0.0,
        help="stop the bounded process group after this many seconds; zero disables the deadline",
    )
    command.add_argument(
        "--disable-resource-watchdog",
        action="store_true",
        help="retain the runtime deadline but do not stop for memory, swap, load, or RSS thresholds",
    )
    command.add_argument("--nice", type=int, default=10)
    command.add_argument("argv", nargs=argparse.REMAINDER)
    return command


def main() -> int:
    args = parser().parse_args()
    argv = list(args.argv)
    if argv and argv[0] == "--":
        argv.pop(0)
    if not argv:
        raise ValueError("a command is required after --")
    if not 0.0 < args.min_free_memory_percent <= 100.0:
        raise ValueError("minimum free-memory percentage must be within (0, 100]")
    if args.max_group_rss_mib <= 0.0:
        raise ValueError("maximum process-group RSS must be positive")
    if args.max_load_per_cpu <= 0.0:
        raise ValueError("maximum load per CPU must be positive")
    if min(args.max_swap_used_gib, args.min_swap_free_gib, args.max_swap_growth_gib) < 0:
        raise ValueError("swap limits must be nonnegative")
    if args.check_interval_seconds < 0.25:
        raise ValueError("check interval must be at least 0.25 seconds")
    if args.memory_pressure_breach_samples < 1:
        raise ValueError("memory-pressure breach samples must be positive")
    if not 1.0 <= args.termination_grace_seconds <= 30.0:
        raise ValueError("termination grace must be within [1, 30] seconds")
    if args.max_runtime_seconds < 0.0:
        raise ValueError("maximum runtime must be nonnegative")
    if not 0 <= args.nice <= 20:
        raise ValueError("nice value must be within [0, 20]")

    cwd = Path(args.cwd).expanduser().resolve()
    receipt_path = Path(args.receipt).expanduser().resolve()
    repo = Path(args.repo_root).expanduser().resolve() if args.repo_root else None
    before_worktree = worktree_fingerprint(repo) if repo else None
    snapshot = current_snapshot()
    state: dict[str, Any] = {
        "schema_version": 1,
        "status": "preflight",
        "started_at_utc": datetime.now(timezone.utc).isoformat(),
        "command_executable": argv[0],
        "command_argument_count": len(argv),
        "command_argv_sha256": hashlib.sha256(
            json.dumps(argv, ensure_ascii=False).encode()
        ).hexdigest(),
        "cwd": str(cwd),
        "limits": {
            "min_free_memory_percent": args.min_free_memory_percent,
            "max_group_rss_bytes": int(args.max_group_rss_mib * 1024**2),
            "max_load_per_cpu": args.max_load_per_cpu,
            "max_swap_used_bytes": int(args.max_swap_used_gib * GIB),
            "min_swap_free_bytes": int(args.min_swap_free_gib * GIB),
            "max_swap_growth_bytes": int(args.max_swap_growth_gib * GIB),
            "check_interval_seconds": args.check_interval_seconds,
            "memory_pressure_breach_samples": args.memory_pressure_breach_samples,
            "termination_grace_seconds": args.termination_grace_seconds,
            "max_runtime_seconds": args.max_runtime_seconds,
            "resource_watchdog_disabled": args.disable_resource_watchdog,
            "nice": args.nice,
        },
        "preflight": {
            "memory_free_percent": snapshot.memory_free_percent,
            "load_per_cpu": snapshot.load_per_cpu,
            "swap_used_bytes": snapshot.swap_used_bytes,
            "swap_free_bytes": snapshot.swap_free_bytes,
            "worktree": before_worktree,
        },
        "minimum_observed_free_percent": snapshot.memory_free_percent,
        "peak_group_rss_bytes": 0,
        "initial_swap_used_bytes": snapshot.swap_used_bytes,
        "peak_swap_used_bytes": snapshot.swap_used_bytes,
        "maximum_consecutive_memory_pressure_breaches": 0,
    }
    errors = []
    if not args.disable_resource_watchdog and snapshot.memory_free_percent < args.min_free_memory_percent:
        errors.append("initial memory pressure is outside the bounded envelope")
    if not args.disable_resource_watchdog and snapshot.load_per_cpu > args.max_load_per_cpu:
        errors.append("initial system load is outside the bounded envelope")
    if (
        not args.disable_resource_watchdog
        and snapshot.swap_used_bytes > state["limits"]["max_swap_used_bytes"]
    ):
        errors.append("initial swap use is outside the bounded envelope")
    if (
        not args.disable_resource_watchdog
        and not swap_start_has_growth_headroom(
            snapshot.swap_used_bytes,
            state["limits"]["max_swap_used_bytes"],
            state["limits"]["max_swap_growth_bytes"],
        )
    ):
        errors.append(
            "initial swap use does not leave the configured swap-growth headroom"
        )
    if (
        not args.disable_resource_watchdog
        and snapshot.swap_free_bytes < state["limits"]["min_swap_free_bytes"]
    ):
        errors.append("initial swap headroom is outside the bounded envelope")
    if args.require_clean_worktree and before_worktree and before_worktree["dirty"]:
        errors.append("the bounded command requires a clean worktree")
    if errors:
        state.update(
            status="blocked",
            errors=errors,
            finished_at_utc=datetime.now(timezone.utc).isoformat(),
        )
        atomic_json(receipt_path, state)
        return 75

    command_argv = ["/usr/bin/nice", "-n", str(args.nice), *argv]
    child_environment = os.environ.copy()
    child_environment["EEVEE_RESOURCE_BOUNDED"] = "1"
    child_environment["EEVEE_RESOURCE_BOUND_RECEIPT"] = str(receipt_path)
    process = subprocess.Popen(
        command_argv,
        cwd=cwd,
        env=child_environment,
        start_new_session=True,
    )
    state.update(status="running", pid=process.pid)
    atomic_json(receipt_path, state)
    started_monotonic = time.monotonic()
    abort_reason: str | None = None
    deadline_expired = False
    consecutive_memory_pressure_breaches = 0
    prior_signal_handlers = {
        signum: signal.getsignal(signum)
        for signum in (signal.SIGINT, signal.SIGTERM)
    }

    def request_external_stop(signum: int, _frame: Any) -> None:
        raise ExternalStopRequested(signum)

    for signum in prior_signal_handlers:
        signal.signal(signum, request_external_stop)
    try:
        while process.poll() is None:
            time.sleep(args.check_interval_seconds)
            if runtime_limit_reached(
                started_monotonic,
                args.max_runtime_seconds,
                now_monotonic=time.monotonic(),
            ):
                deadline_expired = True
                abort_reason = (
                    f"maximum runtime of {args.max_runtime_seconds:.1f} seconds elapsed"
                )
                break
            if args.disable_resource_watchdog:
                continue
            observed = current_snapshot()
            free = observed.memory_free_percent
            rss = process_group_rss_bytes(process.pid)
            state["minimum_observed_free_percent"] = min(
                state["minimum_observed_free_percent"], free
            )
            state["peak_group_rss_bytes"] = max(state["peak_group_rss_bytes"], rss)
            state["peak_swap_used_bytes"] = max(
                state["peak_swap_used_bytes"], observed.swap_used_bytes
            )
            if free < args.min_free_memory_percent:
                consecutive_memory_pressure_breaches += 1
            else:
                consecutive_memory_pressure_breaches = 0
            state["maximum_consecutive_memory_pressure_breaches"] = max(
                state["maximum_consecutive_memory_pressure_breaches"],
                consecutive_memory_pressure_breaches,
            )
            if (
                consecutive_memory_pressure_breaches
                >= args.memory_pressure_breach_samples
            ):
                abort_reason = (
                    f"memory free percentage stayed below "
                    f"{args.min_free_memory_percent:.1f}% for "
                    f"{consecutive_memory_pressure_breaches} samples "
                    f"(latest {free:.1f}%)"
                )
                break
            if rss > state["limits"]["max_group_rss_bytes"]:
                abort_reason = (
                    f"process-group RSS {rss} exceeded "
                    f"{state['limits']['max_group_rss_bytes']} bytes"
                )
                break
            if observed.swap_used_bytes > state["limits"]["max_swap_used_bytes"]:
                abort_reason = "swap use exceeded the bounded envelope"
                break
            if observed.swap_free_bytes < state["limits"]["min_swap_free_bytes"]:
                abort_reason = "swap headroom fell outside the bounded envelope"
                break
            if (
                observed.swap_used_bytes - state["initial_swap_used_bytes"]
                > state["limits"]["max_swap_growth_bytes"]
            ):
                abort_reason = "swap growth exceeded the bounded envelope"
                break
    except ExternalStopRequested as error:
        abort_reason = (
            "external stop requested by "
            f"{signal.Signals(error.signum).name}"
        )
    except BaseException as error:
        abort_reason = f"resource watchdog failed: {type(error).__name__}: {error}"
    finally:
        for signum, handler in prior_signal_handlers.items():
            signal.signal(signum, handler)

    if abort_reason is not None:
        state.update(
            status="deadline_expired" if deadline_expired else "aborted",
            abort_reason=abort_reason,
            finished_at_utc=datetime.now(timezone.utc).isoformat(),
        )
        atomic_json(receipt_path, state)
        stop_group(
            process,
            grace_seconds=(
                30.0 if deadline_expired else args.termination_grace_seconds
            ),
        )
        return 75

    status = process.wait()
    after_worktree = worktree_fingerprint(repo) if repo else None
    worktree_unchanged = before_worktree == after_worktree
    state.update(
        status="completed" if status == 0 and worktree_unchanged else "failed",
        exit_status=status,
        worktree_unchanged=worktree_unchanged,
        finished_at_utc=datetime.now(timezone.utc).isoformat(),
    )
    if not worktree_unchanged:
        state["error"] = "bounded command changed the repository worktree"
    atomic_json(receipt_path, state)
    return final_exit_status(status, worktree_unchanged)


if __name__ == "__main__":
    raise SystemExit(main())
