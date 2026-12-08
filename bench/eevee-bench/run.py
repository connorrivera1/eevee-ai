#!/usr/bin/env python3
"""Run, compare, and gate EEVEE-BENCH receipts using only the standard library."""

from __future__ import annotations

import argparse
import ast
import fcntl
import hashlib
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


HERE = Path(__file__).resolve().parent
DEFAULT_MANIFEST = HERE / "manifest.json"
ROOT_CAUSES = {
    "training_data",
    "model_capability",
    "tool_runtime",
    "memory_context",
    "permissions",
    "environment_instability",
}
MODEL_WORKER_START_TIMEOUT_SECONDS = 900.0
PROGRESS_SCHEMA_VERSION = 1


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


def acquire_run_lock(run_dir: Path):
    """Prevent two benchmark processes from writing the same run directory."""
    lock_path = run_dir / ".run.lock"
    handle = lock_path.open("a+", encoding="utf-8")
    try:
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError as error:
        handle.close()
        raise RuntimeError(f"benchmark run is already active: {run_dir}") from error
    return handle


def next_model_worker_paths(raw_dir: Path) -> tuple[Path, Path]:
    """Keep every worker attempt instead of overwriting interruption evidence."""
    attempt = 1
    while True:
        suffix = "" if attempt == 1 else f"-attempt-{attempt:04d}"
        log_path = raw_dir / f"model-worker{suffix}.log"
        receipt_path = raw_dir / f"model-worker{suffix}.json"
        if not log_path.exists() and not receipt_path.exists():
            return log_path, receipt_path
        attempt += 1


def model_worker_receipts(raw_dir: Path) -> list[dict[str, Any]]:
    paths = []
    primary = raw_dir / "model-worker.json"
    if primary.is_file():
        paths.append(primary)
    paths.extend(sorted(raw_dir.glob("model-worker-attempt-*.json")))
    return [read_json(path) for path in paths]


def sha256_file(path: Path) -> str | None:
    if not path.is_file():
        return None
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def safe_name(value: str) -> str:
    cleaned = re.sub(r"[^a-zA-Z0-9_.-]+", "-", value).strip("-.")
    return cleaned[:96] or "unnamed"


def placeholders(args: argparse.Namespace) -> dict[str, str]:
    repo_root = Path(args.repo_root).expanduser().resolve()
    brain_root = Path(args.brain_root).expanduser().resolve()
    evidence_dir = (
        Path(args.evidence_dir).expanduser().resolve()
        if args.evidence_dir
        else repo_root / "artifacts" / "eevee-bench" / "evidence" / safe_name(args.checkpoint)
    )
    return {
        "repo_root": str(repo_root),
        "brain_root": str(brain_root),
        "python": str(brain_root / "venv" / "bin" / "python"),
        "checkpoint": args.checkpoint,
        "dataset": args.dataset,
        "foundation_model": args.foundation_model,
        "evidence_dir": str(evidence_dir),
    }


def expand(value: Any, bindings: dict[str, str]) -> Any:
    if isinstance(value, str):
        return value.format_map(bindings)
    if isinstance(value, list):
        return [expand(item, bindings) for item in value]
    if isinstance(value, dict):
        return {key: expand(item, bindings) for key, item in value.items()}
    return value


def protocol_label(path: Path, bindings: dict[str, str]) -> str:
    resolved = path.resolve()
    for prefix, root in (
        ("repo", Path(bindings["repo_root"])),
        ("brain", Path(bindings["brain_root"])),
    ):
        try:
            return f"{prefix}/{resolved.relative_to(root.resolve())}"
        except ValueError:
            pass
    return str(resolved)


def local_python_dependencies(entrypoint: Path) -> set[Path]:
    """Resolve local Python imports so evaluator changes invalidate comparisons."""
    root = entrypoint.parent.resolve()
    pending = [entrypoint.resolve()]
    found: set[Path] = set()
    while pending:
        path = pending.pop()
        if path in found or not path.is_file():
            continue
        found.add(path)
        try:
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
        except (OSError, SyntaxError, UnicodeDecodeError):
            continue
        module_names: set[str] = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                module_names.update(alias.name for alias in node.names)
            elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
                module_names.add(node.module)
        for module in module_names:
            relative = Path(*module.split("."))
            candidates = (root / relative.with_suffix(".py"), root / relative / "__init__.py")
            for candidate in candidates:
                candidate = candidate.resolve()
                if candidate.is_file() and candidate not in found:
                    pending.append(candidate)
                    break
    return found


def add_protocol_path(paths: set[Path], path: Path) -> None:
    if path.is_file():
        paths.add(path.resolve())
    elif path.is_dir():
        for candidate in path.rglob("*"):
            if candidate.is_file() and (
                candidate.name == "Cargo.toml" or candidate.suffix == ".rs"
            ):
                paths.add(candidate.resolve())


def protocol_fingerprint(
    manifest_path: Path, manifest: dict[str, Any], bindings: dict[str, str]
) -> dict[str, Any]:
    """Freeze the executable evaluation contract, not only the manifest."""
    paths: set[Path] = {manifest_path.resolve(), Path(__file__).resolve()}
    repo_root = Path(bindings["repo_root"])
    brain_root = Path(bindings["brain_root"])
    add_protocol_path(paths, repo_root / "Cargo.toml")
    add_protocol_path(paths, repo_root / "Cargo.lock")
    add_protocol_path(paths, brain_root / "data" / "tool-contract.json")
    if any(suite_uses_candidate_model(suite) for suite in manifest["suites"]):
        add_protocol_path(paths, brain_root / "scripts" / "eval_model_server.py")
        add_protocol_path(paths, brain_root / "scripts" / "eval_generation.py")
    for suite in manifest["suites"]:
        runner = expand(suite["runner"], bindings)
        # A command runner may exercise a compiled or browser-facing surface
        # whose implementation is not discoverable from its Python entrypoint
        # or Cargo package.  Explicit contract paths are therefore honored for
        # every runner kind, not only evidence-only receipts.
        for configured_path in runner.get("contract_paths", []):
            add_protocol_path(paths, Path(configured_path))
        if runner.get("kind") == "receipt":
            continue
        if runner.get("kind") != "command":
            continue
        argv = [str(item) for item in runner.get("argv", [])]
        cwd = Path(runner["cwd"])
        if len(argv) >= 2 and argv[1].endswith(".py"):
            entrypoint = Path(argv[1])
            if not entrypoint.is_absolute():
                entrypoint = cwd / entrypoint
            paths.update(local_python_dependencies(entrypoint))
        if argv and Path(argv[0]).name == "cargo":
            for index, item in enumerate(argv[:-1]):
                if item == "-p":
                    add_protocol_path(paths, repo_root / "crates" / argv[index + 1])
        # Scenario manifests are executable evaluation contracts too. Include
        # the selected manifest and every crate whose exact test it invokes;
        # otherwise a case list or tested implementation could change while
        # two receipts still appeared protocol-compatible.
        if "--manifest" in argv:
            manifest_index = argv.index("--manifest") + 1
            if manifest_index < len(argv):
                scenario_manifest = Path(argv[manifest_index])
                if not scenario_manifest.is_absolute():
                    scenario_manifest = cwd / scenario_manifest
                add_protocol_path(paths, scenario_manifest)
                try:
                    scenario = read_json(scenario_manifest)
                except (OSError, ValueError, json.JSONDecodeError):
                    scenario = {}
                # Keep the protocol fingerprint aligned with the scenario
                # runner's own default.  The voice manifest intentionally
                # omits a top-level crate because rust-scenario-runner defaults
                # it to eevee-voice.  Treating that omission as `None` here
                # meant the tests ran against eevee-voice while most of that
                # crate was absent from the frozen evaluation contract.
                default_crate = scenario.get("crate")
                if (
                    default_crate is None
                    and len(argv) >= 2
                    and Path(argv[1]).name == "rust-scenario-runner.py"
                ):
                    default_crate = "eevee-voice"
                crates = {
                    case.get("crate", default_crate)
                    for case in scenario.get("cases", [])
                    if isinstance(case, dict)
                }
                for crate in sorted(crate for crate in crates if isinstance(crate, str)):
                    add_protocol_path(paths, repo_root / "crates" / crate)
                    if crate == "eevee-desktop":
                        add_protocol_path(paths, repo_root / "apps" / "desktop")
    files = {
        protocol_label(path, bindings): sha256_file(path)
        for path in sorted(paths, key=lambda item: str(item))
    }
    digest = hashlib.sha256(
        json.dumps(files, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()
    return {"sha256": digest, "files": files}


def validate_manifest(manifest: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    if manifest.get("schema_version") != 1:
        errors.append("manifest.schema_version must be 1")
    gates = manifest.get("gates")
    suites = manifest.get("suites")
    coverage = manifest.get("required_coverage")
    if not isinstance(gates, dict) or not gates:
        errors.append("manifest.gates must be a non-empty object")
        gates = {}
    if not isinstance(suites, list) or not suites:
        errors.append("manifest.suites must be a non-empty array")
        suites = []
    if not isinstance(coverage, list) or not coverage:
        errors.append("manifest.required_coverage must be a non-empty array")
        coverage = []
    holdout_digest = (manifest.get("benchmark") or {}).get("canonical_tool_holdout_sha256")
    if holdout_digest is not None and not re.fullmatch(r"[0-9a-f]{64}", str(holdout_digest)):
        errors.append("benchmark.canonical_tool_holdout_sha256 must be one lowercase SHA-256")
    seen: set[str] = set()
    supplied_coverage: set[str] = set()
    for suite in suites:
        suite_id = suite.get("id")
        if not isinstance(suite_id, str) or not suite_id:
            errors.append("every suite requires a non-empty id")
            continue
        if suite_id in seen:
            errors.append(f"duplicate suite id: {suite_id}")
        seen.add(suite_id)
        gate = suite.get("gate")
        if gate not in gates:
            errors.append(f"{suite_id}: unknown gate {gate!r}")
        runner = suite.get("runner")
        if not isinstance(runner, dict) or runner.get("kind") not in {"command", "receipt"}:
            errors.append(f"{suite_id}: runner.kind must be command or receipt")
        if runner and runner.get("kind") == "command" and not isinstance(suite.get("parser"), dict):
            errors.append(f"{suite_id}: command runner requires a parser")
        if runner and runner.get("kind") == "command" and "contract_paths" in runner:
            contract_paths = runner.get("contract_paths")
            if (
                not isinstance(contract_paths, list)
                or not contract_paths
                or any(not isinstance(path, str) or not path for path in contract_paths)
            ):
                errors.append(
                    f"{suite_id}: command runner contract_paths must be a non-empty string array"
                )
        if runner and runner.get("kind") == "receipt":
            contract_paths = runner.get("contract_paths")
            if (
                not isinstance(contract_paths, list)
                or not contract_paths
                or any(not isinstance(path, str) or not path for path in contract_paths)
            ):
                errors.append(
                    f"{suite_id}: receipt runner requires non-empty contract_paths"
                )
        supplied_coverage.update(suite.get("coverage") or [])
        candidates = set(suite.get("root_cause_candidates") or [])
        unknown = candidates - ROOT_CAUSES
        if unknown:
            errors.append(f"{suite_id}: unknown root-cause candidates {sorted(unknown)}")
        if (
            runner
            and runner.get("kind") == "command"
            and not candidates.intersection({"tool_runtime", "environment_instability"})
        ):
            errors.append(
                f"{suite_id}: command runner requires a non-training runtime root-cause candidate"
            )
    missing = set(coverage) - supplied_coverage
    if missing:
        errors.append(f"required coverage has no suite: {sorted(missing)}")
    for gate_id, gate in gates.items():
        threshold = gate.get("threshold")
        if not isinstance(threshold, (int, float)) or not 0 <= threshold <= 1:
            errors.append(f"{gate_id}: threshold must be in [0, 1]")
        if not any(suite.get("gate") == gate_id for suite in suites):
            errors.append(f"{gate_id}: no suite contributes to this gate")
    return errors


def suite_uses_candidate_model(suite: dict[str, Any]) -> bool:
    runner = suite.get("runner") or {}
    return runner.get("kind") == "command" and any(
        "{checkpoint}" in str(item) for item in runner.get("argv", [])
    )


def model_worker_argv(
    bindings: dict[str, str],
    socket_path: Path,
    ready_path: Path,
    server_script: Path | None = None,
) -> list[str]:
    return [
        bindings["python"],
        str(
            server_script
            if server_script is not None
            else Path(bindings["brain_root"]) / "scripts" / "eval_model_server.py"
        ),
        "--brain-root",
        bindings["brain_root"],
        "--checkpoint",
        bindings["checkpoint"],
        "--socket",
        str(socket_path),
        "--ready",
        str(ready_path),
    ]


def cleanup_worker_directory(directory: Path) -> None:
    for name in ("worker.sock", "ready.json"):
        (directory / name).unlink(missing_ok=True)
    try:
        directory.rmdir()
    except OSError:
        pass


class PersistentEvalWorker:
    """Lifecycle for one model process inside the outer benchmark process group."""

    def __init__(
        self,
        process: subprocess.Popen[Any],
        log_handle: Any,
        log_path: Path,
        receipt_path: Path,
        temporary_directory: Path,
        socket_path: Path,
        state: dict[str, Any],
    ) -> None:
        self.process = process
        self.log_handle = log_handle
        self.log_path = log_path
        self.receipt_path = receipt_path
        self.temporary_directory = temporary_directory
        self.socket_path = socket_path
        self.state = state

    @property
    def environment(self) -> dict[str, str]:
        return {"EEVEE_EVAL_SOCKET": str(self.socket_path)}

    def alive(self) -> bool:
        return self.process.poll() is None

    def stop(self, final_status: str | None = None) -> None:
        was_running = self.process.poll() is None
        if was_running:
            self.process.terminate()
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=5)
        self.log_handle.flush()
        self.log_handle.close()
        if final_status is None:
            final_status = (
                "stopped_by_runner"
                if was_running and self.process.returncode == 0
                else "exited_unexpectedly"
            )
        self.state.update(
            status=final_status,
            exit_status=self.process.returncode,
            stopped_at_utc=datetime.now(timezone.utc).isoformat(),
        )
        write_json(self.receipt_path, self.state)
        cleanup_worker_directory(self.temporary_directory)


def start_persistent_eval_worker(
    bindings: dict[str, str],
    raw_dir: Path,
    *,
    server_script: Path | None = None,
) -> PersistentEvalWorker:
    raw_dir.mkdir(parents=True, exist_ok=True)
    temporary_directory = Path(
        tempfile.mkdtemp(prefix="eevee-eval-", dir="/tmp")
    ).resolve()
    socket_path = temporary_directory / "worker.sock"
    ready_path = temporary_directory / "ready.json"
    log_path, receipt_path = next_model_worker_paths(raw_dir)
    argv = model_worker_argv(bindings, socket_path, ready_path, server_script)
    log_handle = log_path.open("w", encoding="utf-8")
    environment = os.environ.copy()
    environment.pop("EEVEE_EVAL_SOCKET", None)
    environment["EEVEE_BASE_MODEL"] = bindings["foundation_model"]
    environment["PYTHONUNBUFFERED"] = "1"
    started_at = datetime.now(timezone.utc).isoformat()
    state: dict[str, Any] = {
        "schema_version": 1,
        "status": "starting",
        "started_at_utc": started_at,
        "checkpoint": bindings["checkpoint"],
        "foundation_model": bindings["foundation_model"],
        "log": str(log_path),
        "socket_directory": str(temporary_directory),
        "process_group_inherited": True,
    }
    write_json(receipt_path, state)
    try:
        # Deliberately inherit the benchmark's process group so the outer RSS,
        # memory-pressure, and swap watchdog covers the model and every suite.
        process = subprocess.Popen(
            argv,
            cwd=bindings["brain_root"],
            env=environment,
            stdout=log_handle,
            stderr=subprocess.STDOUT,
        )
    except OSError as error:
        log_handle.close()
        state.update(
            status="failed_to_start",
            error=str(error),
            stopped_at_utc=datetime.now(timezone.utc).isoformat(),
        )
        write_json(receipt_path, state)
        cleanup_worker_directory(temporary_directory)
        raise RuntimeError(f"persistent evaluator could not start: {error}") from error

    worker = PersistentEvalWorker(
        process,
        log_handle,
        log_path,
        receipt_path,
        temporary_directory,
        socket_path,
        state,
    )
    timeout = float(
        os.environ.get(
            "EEVEE_EVAL_WORKER_START_TIMEOUT_SECONDS",
            str(MODEL_WORKER_START_TIMEOUT_SECONDS),
        )
    )
    if timeout <= 0:
        worker.stop("startup_failed")
        raise ValueError("model worker start timeout must be positive")
    deadline = time.monotonic() + timeout
    try:
        while time.monotonic() < deadline:
            if ready_path.is_file() and socket_path.exists():
                ready = read_json(ready_path)
                if ready.get("status") != "ready":
                    raise RuntimeError("persistent evaluator emitted an invalid ready receipt")
                worker.state.update(
                    status="ready",
                    pid=process.pid,
                    ready=ready,
                    ready_at_utc=datetime.now(timezone.utc).isoformat(),
                )
                write_json(receipt_path, worker.state)
                return worker
            status = process.poll()
            if status is not None:
                raise RuntimeError(
                    f"persistent evaluator exited during startup with status {status}"
                )
            time.sleep(0.1)
        raise RuntimeError("persistent evaluator startup timed out")
    except Exception as error:
        worker.state.update(status="startup_failed", error=str(error))
        worker.stop("startup_failed")
        raise


def verify_canonical_holdout(
    manifest: dict[str, Any], bindings: dict[str, str]
) -> dict[str, Any] | None:
    expected = manifest["benchmark"].get("canonical_tool_holdout_sha256")
    if expected is None:
        return None
    dataset = Path(bindings["dataset"]).expanduser()
    if not dataset.is_absolute():
        dataset = Path(bindings["brain_root"]) / dataset
    holdout = dataset.resolve() / "holdout.jsonl"
    observed = sha256_file(holdout)
    if observed != expected:
        raise ValueError(
            "evaluation holdout is not the frozen canonical tool set: "
            f"{holdout} has {observed or 'no digest'}, expected {expected}"
        )
    return {"path": str(holdout), "sha256": observed}


def parse_command(parser: dict[str, Any], output: str) -> tuple[int, int]:
    kind = parser.get("kind")
    if kind in {"fraction_lines", "last_fraction"}:
        pattern = re.compile(str(parser["pattern"]), re.MULTILINE)
        matches = pattern.findall(output)
        if not matches:
            raise ValueError("expected score fraction was not found")
        pairs = [(int(item[0]), int(item[1])) for item in matches]
        if kind == "last_fraction":
            return pairs[-1]
        return sum(item[0] for item in pairs), sum(item[1] for item in pairs)
    if kind == "cargo_test":
        pattern = re.compile(
            r"test result:\s+(?:ok|FAILED)\.\s+(\d+) passed;\s+(\d+) failed;",
            re.MULTILINE,
        )
        matches = pattern.findall(output)
        if not matches:
            raise ValueError("cargo test summary was not found")
        passed = sum(int(item[0]) for item in matches)
        failed = sum(int(item[1]) for item in matches)
        return passed, passed + failed
    raise ValueError(f"unsupported parser kind: {kind!r}")


def benchmark_command_path(
    current: str,
    extra_directories: list[Path] | None = None,
) -> str:
    """Make non-interactive benchmark jobs see installed developer runtimes."""
    candidates = extra_directories or [
        Path.home() / ".cargo" / "bin",
        Path("/opt/homebrew/bin"),
    ]
    ordered = [str(path) for path in candidates if path.is_dir()]
    ordered.extend(item for item in current.split(os.pathsep) if item)
    return os.pathsep.join(dict.fromkeys(ordered))


def command_suite(
    suite: dict[str, Any],
    bindings: dict[str, str],
    raw_dir: Path,
    shared_env: dict[str, str] | None = None,
) -> dict[str, Any]:
    runner = expand(suite["runner"], bindings)
    argv = [str(item) for item in runner["argv"]]
    cwd = Path(runner["cwd"])
    raw_dir.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env["EEVEE_BASE_MODEL"] = bindings["foundation_model"]
    env.update(shared_env or {})
    configured_case_receipt = runner.get("case_receipt")
    case_receipt_path = (
        Path(configured_case_receipt).expanduser().resolve()
        if isinstance(configured_case_receipt, str) and configured_case_receipt.strip()
        else raw_dir / f"{suite['id']}.cases.json"
    )
    env["EEVEE_CASE_RECEIPT"] = str(case_receipt_path)
    env.update({str(key): str(value) for key, value in (runner.get("env") or {}).items()})
    env["PATH"] = benchmark_command_path(env.get("PATH", ""))
    started = time.monotonic()
    try:
        completed = subprocess.run(
            argv,
            cwd=cwd,
            env=env,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=False,
        )
        output = completed.stdout
        exit_code = completed.returncode
    except OSError as error:
        output = f"runner could not start: {error}\n"
        exit_code = None
    duration_ms = round((time.monotonic() - started) * 1000)
    raw_path = raw_dir / f"{suite['id']}.log"
    raw_path.parent.mkdir(parents=True, exist_ok=True)
    raw_path.write_text(output, encoding="utf-8")
    result: dict[str, Any] = {
        "suite_id": suite["id"],
        "gate": suite["gate"],
        "runner_kind": "command",
        "duration_ms": duration_ms,
        "exit_code": exit_code,
        "raw_output": str(raw_path),
        "root_cause_candidates": suite.get("root_cause_candidates", []),
        "training_eligible": bool(suite.get("training_eligible")),
        "cases": [],
    }
    if exit_code not in set(runner.get("accepted_exit_codes", [0])):
        result.update(status="error", error="command exited outside accepted exit codes")
        return result
    try:
        passed, total = parse_command(suite["parser"], output)
    except (KeyError, TypeError, ValueError) as error:
        result.update(status="error", error=f"score parser failed: {error}")
        return result
    if total <= 0 or not 0 <= passed <= total:
        result.update(status="error", error=f"invalid parsed score {passed}/{total}")
        return result
    result.update(
        status="passed" if passed == total and exit_code == 0 else "failed",
        passed=passed,
        total=total,
        score=passed / total,
    )
    if case_receipt_path.is_file():
        try:
            case_receipt = read_json(case_receipt_path)
            errors = validate_command_case_receipt(case_receipt, suite["id"], total)
            if not errors:
                result["cases"] = case_receipt["cases"]
            else:
                result["case_receipt_error"] = "; ".join(errors)
        except (OSError, ValueError, json.JSONDecodeError) as error:
            result["case_receipt_error"] = f"case receipt could not be read: {error}"
    return result


def unavailable_model_suite(suite: dict[str, Any], error: str) -> dict[str, Any]:
    return {
        "suite_id": suite["id"],
        "gate": suite["gate"],
        "runner_kind": "command",
        "duration_ms": 0,
        "exit_code": None,
        "status": "error",
        "error": error,
        "root_cause_candidates": suite.get("root_cause_candidates", []),
        "training_eligible": bool(suite.get("training_eligible")),
        "cases": [],
    }


def validate_command_case_receipt(
    receipt: dict[str, Any], suite_id: str, total: int
) -> list[str]:
    """Validate case-level evidence emitted beside a command suite.

    Command output remains the source of the aggregate score.  This sidecar is
    only accepted when it describes that exact suite and exact number of cases;
    otherwise paired checkpoint comparisons would silently compare unrelated
    examples.
    """
    errors: list[str] = []
    if receipt.get("schema_version") != 1:
        errors.append("schema_version must be 1")
    if receipt.get("suite_id") != suite_id:
        errors.append("suite_id does not match the command suite")
    cases = receipt.get("cases")
    if not isinstance(cases, list):
        errors.append("cases must be an array")
        return errors
    if len(cases) != total:
        errors.append(f"case count {len(cases)} does not match parsed total {total}")
    ids: set[str] = set()
    for index, case in enumerate(cases):
        if not isinstance(case, dict):
            errors.append(f"case {index} must be an object")
            continue
        case_id = case.get("id")
        if not isinstance(case_id, str) or not case_id:
            errors.append(f"case {index} needs a non-empty id")
        elif case_id in ids:
            errors.append(f"duplicate case id: {case_id}")
        else:
            ids.add(case_id)
        if not isinstance(case.get("passed"), bool):
            errors.append(f"case {case_id or index}: passed must be boolean")
        if not case.get("evidence"):
            errors.append(f"case {case_id or index}: evidence is required")
        if case.get("passed") is False and not case.get("failure"):
            errors.append(f"case {case_id or index}: failure detail is required")
    return errors


def validate_case_receipt(suite: dict[str, Any], receipt: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    if receipt.get("schema_version") != 1:
        errors.append("schema_version must be 1")
    if receipt.get("suite_id") != suite["id"]:
        errors.append("suite_id does not match the manifest")
    environment = receipt.get("environment")
    if not isinstance(environment, dict) or environment.get("stable") is not True:
        errors.append("environment.stable must be true")
    cases = receipt.get("cases")
    if not isinstance(cases, list) or not cases:
        errors.append("cases must be a non-empty array")
        return errors
    ids: set[str] = set()
    for index, case in enumerate(cases):
        if not isinstance(case, dict):
            errors.append(f"case {index} must be an object")
            continue
        case_id = case.get("id")
        if not isinstance(case_id, str) or not case_id:
            errors.append(f"case {index} needs a non-empty id")
        elif case_id in ids:
            errors.append(f"duplicate case id: {case_id}")
        else:
            ids.add(case_id)
        if not isinstance(case.get("passed"), bool):
            errors.append(f"case {case_id or index}: passed must be boolean")
        if case.get("passed") is False and not case.get("failure"):
            errors.append(f"case {case_id or index}: failure detail is required")
        if not case.get("evidence"):
            errors.append(f"case {case_id or index}: evidence is required")
    return errors


def receipt_suite(suite: dict[str, Any], bindings: dict[str, str]) -> dict[str, Any]:
    runner = expand(suite["runner"], bindings)
    path = Path(runner["path"])
    common = {
        "suite_id": suite["id"],
        "gate": suite["gate"],
        "runner_kind": "receipt",
        "root_cause_candidates": suite.get("root_cause_candidates", []),
        "training_eligible": bool(suite.get("training_eligible")),
        "receipt_path": str(path),
        "receipt_sha256": sha256_file(path),
    }
    if not path.is_file():
        return {**common, "status": "not_run", "error": "required stable-environment receipt is missing", "cases": []}
    try:
        receipt = read_json(path)
    except (OSError, ValueError, json.JSONDecodeError) as error:
        return {**common, "status": "error", "error": f"receipt is unreadable: {error}", "cases": []}
    errors = validate_case_receipt(suite, receipt)
    if errors:
        return {**common, "status": "error", "error": "; ".join(errors), "cases": []}
    cases = receipt["cases"]
    passed = sum(1 for case in cases if case["passed"])
    total = len(cases)
    return {
        **common,
        "status": "passed" if passed == total else "failed",
        "passed": passed,
        "total": total,
        "score": passed / total,
        "duration_ms": sum(int(case.get("duration_ms", 0)) for case in cases),
        "environment": receipt["environment"],
        "cases": cases,
    }


def aggregate_gates(manifest: dict[str, Any], suites: list[dict[str, Any]]) -> dict[str, Any]:
    results: dict[str, Any] = {}
    for gate_id, contract in manifest["gates"].items():
        contributors = [result for result in suites if result["gate"] == gate_id]
        complete = [result for result in contributors if result.get("score") is not None]
        missing = [result["suite_id"] for result in contributors if result.get("score") is None]
        threshold = float(contract["threshold"])
        if not complete:
            score = None
        elif contract.get("aggregation") == "minimum":
            score = min(float(result["score"]) for result in complete)
        else:
            passed = sum(int(result["passed"]) for result in complete)
            total = sum(int(result["total"]) for result in complete)
            score = passed / total if total else None
        status = "not_run" if missing else ("passed" if score is not None and score >= threshold else "failed")
        results[gate_id] = {
            "status": status,
            "score": score,
            "threshold": threshold,
            "critical": bool(contract.get("critical")),
            "contributing_suites": [result["suite_id"] for result in contributors],
            "missing_suites": missing,
        }
    return results


def failure_template(suites: list[dict[str, Any]]) -> dict[str, Any]:
    failures: list[dict[str, Any]] = []
    for suite in suites:
        if suite.get("status") == "passed":
            continue
        failed_cases = [case for case in suite.get("cases", []) if not case.get("passed")]
        if failed_cases:
            sources = failed_cases
        else:
            sources = [{"id": "suite", "failure": suite.get("error") or "aggregate suite score below its gate"}]
        for case in sources:
            failures.append(
                {
                    "failure_id": f"{suite['suite_id']}::{case['id']}",
                    "suite_id": suite["suite_id"],
                    "case_id": case["id"],
                    "observed": case.get("failure"),
                    "root_cause_candidates": suite.get("root_cause_candidates", []),
                    "root_cause": None,
                    "training_appropriate": None,
                    "evidence": [],
                    "remediation": None,
                    "status": "unclassified",
                }
            )
    return {"schema_version": 1, "root_cause_enum": sorted(ROOT_CAUSES), "failures": failures}


def benchmark_candidate(args: argparse.Namespace) -> dict[str, Any]:
    return {
        "checkpoint": args.checkpoint,
        "foundation_model": args.foundation_model,
        "deep_capability_model": args.deep_capability_model,
        "dataset": args.dataset,
        "training_config": args.training_config,
    }


def benchmark_progress_contract(
    manifest_path: Path,
    manifest: dict[str, Any],
    bindings: dict[str, str],
    canonical_holdout: dict[str, Any],
    frozen_protocol: dict[str, Any],
    candidate: dict[str, Any],
    selected: list[dict[str, Any]],
) -> dict[str, Any]:
    return {
        "benchmark_id": manifest["benchmark"]["id"],
        "benchmark_version": manifest["benchmark"]["version"],
        "manifest_sha256": sha256_file(manifest_path),
        "candidate": candidate,
        "paths": bindings,
        "evaluation_data": {
            "canonical_tool_holdout": canonical_holdout,
            "protocol_fingerprint": frozen_protocol,
        },
        "suite_order": [suite["id"] for suite in selected],
    }


def reusable_resume_results(
    progress: dict[str, Any],
    expected_contract: dict[str, Any],
    run_dir: Path,
) -> list[dict[str, Any]]:
    """Validate a progress receipt and return its durable suite prefix."""
    if progress.get("schema_version") != PROGRESS_SCHEMA_VERSION:
        raise ValueError("resume progress schema does not match")
    for field, expected in expected_contract.items():
        if progress.get(field) != expected:
            raise ValueError(f"resume progress {field} does not match this invocation")
    if progress.get("status") == "finished" or (run_dir / "run.json").exists():
        raise ValueError("completed benchmark runs cannot be resumed")
    results = progress.get("suite_results")
    if not isinstance(results, list):
        raise ValueError("resume progress suite_results must be an array")
    order = expected_contract["suite_order"]
    if len(results) > len(order):
        raise ValueError("resume progress contains too many suite results")
    reusable: list[dict[str, Any]] = []
    for index, result in enumerate(results):
        if not isinstance(result, dict) or result.get("suite_id") != order[index]:
            raise ValueError("resume progress suite results are not the manifest prefix")
        if result.get("status") == "error":
            break
        if result.get("runner_kind") == "command":
            raw_output = result.get("raw_output")
            if not isinstance(raw_output, str) or not Path(raw_output).is_file():
                break
        reusable.append(result)
    return reusable


def progress_receipt(
    contract: dict[str, Any],
    *,
    run_id: str,
    started_at_utc: str,
    suite_results: list[dict[str, Any]],
    resume_history: list[dict[str, Any]],
    status: str,
) -> dict[str, Any]:
    return {
        "schema_version": PROGRESS_SCHEMA_VERSION,
        **contract,
        "run_id": run_id,
        "started_at_utc": started_at_utc,
        "updated_at_utc": datetime.now(timezone.utc).isoformat(),
        "status": status,
        "completed_suite_count": len(suite_results),
        "suite_results": suite_results,
        "resume_history": resume_history,
    }


def resolve_resume_directory(value: str, output_root: Path) -> Path:
    requested = Path(value).expanduser().resolve()
    run_dir = requested.parent if requested.name == "progress.json" else requested
    if run_dir.parent != output_root:
        raise ValueError("resume run must be one direct child of the configured output root")
    if not run_dir.is_dir() or not (run_dir / "progress.json").is_file():
        raise ValueError(f"resume progress does not exist: {run_dir / 'progress.json'}")
    return run_dir


def run_benchmark(args: argparse.Namespace) -> int:
    if args.profile == "full" and os.environ.get("EEVEE_RESOURCE_BOUNDED") != "1":
        print(
            "full EEVEE-BENCH is blocked outside the resource-bounded runner",
            file=sys.stderr,
        )
        return 75
    manifest_path = Path(args.manifest).expanduser().resolve()
    manifest = read_json(manifest_path)
    errors = validate_manifest(manifest)
    if errors:
        for error in errors:
            print(f"manifest error: {error}", file=sys.stderr)
        return 2
    bindings = placeholders(args)
    canonical_holdout = verify_canonical_holdout(manifest, bindings)
    frozen_protocol = protocol_fingerprint(manifest_path, manifest, bindings)
    output_root = Path(args.output_root).expanduser().resolve()
    selected = [suite for suite in manifest["suites"] if suite.get("profile", "full") == args.profile]
    candidate = benchmark_candidate(args)
    contract = benchmark_progress_contract(
        manifest_path,
        manifest,
        bindings,
        canonical_holdout,
        frozen_protocol,
        candidate,
        selected,
    )
    output_root.mkdir(parents=True, exist_ok=True)
    resume_value = getattr(args, "resume_run", None)
    if resume_value:
        run_dir = resolve_resume_directory(resume_value, output_root)
        lock_handle = acquire_run_lock(run_dir)
        try:
            prior_progress = read_json(run_dir / "progress.json")
            suite_results = reusable_resume_results(prior_progress, contract, run_dir)
            run_id = prior_progress.get("run_id")
            started_at_utc = prior_progress.get("started_at_utc")
            resume_history = prior_progress.get("resume_history", [])
            if not isinstance(run_id, str) or run_id != run_dir.name:
                raise ValueError("resume progress run_id does not match its directory")
            if not isinstance(started_at_utc, str) or not started_at_utc:
                raise ValueError("resume progress has no valid start time")
            if not isinstance(resume_history, list):
                raise ValueError("resume progress history must be an array")
            resume_history = list(resume_history)
            resume_history.append(
                {
                    "resumed_at_utc": datetime.now(timezone.utc).isoformat(),
                    "reused_suite_count": len(suite_results),
                }
            )
            print(
                f"[resume] reusing {len(suite_results)}/{len(selected)} durable suites from {run_id}",
                flush=True,
            )
        except Exception:
            lock_handle.close()
            raise
    else:
        timestamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
        run_id = f"{timestamp}-{safe_name(args.checkpoint)}"
        started_at_utc = timestamp
        run_dir = output_root / run_id
        if run_dir.exists():
            print(f"run directory already exists: {run_dir}", file=sys.stderr)
            return 2
        run_dir.mkdir(parents=True)
        lock_handle = acquire_run_lock(run_dir)
        suite_results = []
        resume_history = []

    raw_dir = run_dir / "raw"
    progress_path = run_dir / "progress.json"
    write_json(
        progress_path,
        progress_receipt(
            contract,
            run_id=run_id,
            started_at_utc=started_at_utc,
            suite_results=suite_results,
            resume_history=resume_history,
            status="running",
        ),
    )
    model_worker: PersistentEvalWorker | None = None
    model_worker_error: str | None = None
    model_suite_indices = [
        index
        for index, suite in enumerate(selected)
        if suite_uses_candidate_model(suite)
    ]
    last_model_suite = max(model_suite_indices) if model_suite_indices else None
    try:
        try:
            for index in range(len(suite_results), len(selected)):
                suite = selected[index]
                print(f"[{suite['id']}] running", flush=True)
                uses_model = suite_uses_candidate_model(suite)
                if uses_model and model_worker is None and model_worker_error is None:
                    print(
                        "[model-worker] loading candidate once inside the resource envelope",
                        flush=True,
                    )
                    try:
                        model_worker = start_persistent_eval_worker(bindings, raw_dir)
                        print("[model-worker] ready", flush=True)
                    except Exception as error:
                        model_worker_error = f"persistent evaluator unavailable: {error}"
                        print(f"[model-worker] {model_worker_error}", flush=True)
                if uses_model and model_worker_error:
                    result = unavailable_model_suite(suite, model_worker_error)
                elif uses_model and model_worker is not None and not model_worker.alive():
                    model_worker_error = "persistent evaluator exited before the suite started"
                    result = unavailable_model_suite(suite, model_worker_error)
                elif suite["runner"]["kind"] == "command":
                    result = command_suite(
                        suite,
                        bindings,
                        raw_dir,
                        model_worker.environment if uses_model and model_worker else None,
                    )
                else:
                    result = receipt_suite(suite, bindings)
                suite_results.append(result)
                write_json(
                    progress_path,
                    progress_receipt(
                        contract,
                        run_id=run_id,
                        started_at_utc=started_at_utc,
                        suite_results=suite_results,
                        resume_history=resume_history,
                        status="running",
                    ),
                )
                score = result.get("score")
                rendered_score = "missing" if score is None else f"{100 * score:.1f}%"
                print(f"[{suite['id']}] {result['status']} {rendered_score}", flush=True)
                if index == last_model_suite and model_worker is not None:
                    model_worker.stop()
                    model_worker = None
                    print("[model-worker] released", flush=True)
        finally:
            if model_worker is not None:
                model_worker.stop()
        gates = aggregate_gates(manifest, suite_results)
        completed = all(gate["status"] == "passed" for gate in gates.values())
        scored_gates = [gate["score"] for gate in gates.values() if gate["score"] is not None]
        worker_attempts = model_worker_receipts(raw_dir)
        receipt = {
            "schema_version": 1,
            "benchmark_id": contract["benchmark_id"],
            "benchmark_version": contract["benchmark_version"],
            "manifest_sha256": contract["manifest_sha256"],
            "run_id": run_id,
            "started_at_utc": started_at_utc,
            "candidate": candidate,
            "paths": bindings,
            "evaluation_data": {
                **contract["evaluation_data"],
                "persistent_model_worker": worker_attempts[-1] if worker_attempts else None,
                "persistent_model_workers": worker_attempts,
                "resume_history": resume_history,
            },
            "suite_results": suite_results,
            "gate_results": gates,
            "macro_score_over_scored_gates": sum(scored_gates) / len(scored_gates) if scored_gates else None,
            "complete": completed,
        }
        write_json(run_dir / "run.json", receipt)
        write_json(run_dir / "failure-ledger.json", failure_template(suite_results))
        write_json(
            progress_path,
            progress_receipt(
                contract,
                run_id=run_id,
                started_at_utc=started_at_utc,
                suite_results=suite_results,
                resume_history=resume_history,
                status="finished",
            ),
        )
        print(f"receipt: {run_dir / 'run.json'}")
        print("EEVEE-BENCH COMPLETE" if completed else "EEVEE-BENCH NOT COMPLETE")
        return 0 if completed else 1
    finally:
        lock_handle.close()


def paired_cases(
    receipt: dict[str, Any],
    eligible_suite_ids: set[str] | None = None,
) -> dict[str, bool]:
    paired: dict[str, bool] = {}
    for suite in receipt.get("suite_results", []):
        suite_id = suite.get("suite_id")
        if not isinstance(suite_id, str):
            continue
        if eligible_suite_ids is not None and suite_id not in eligible_suite_ids:
            continue
        for case in suite.get("cases", []):
            if isinstance(case.get("passed"), bool):
                paired[f"{suite_id}::{case['id']}"] = case["passed"]
    return paired


def exact_mcnemar(candidate: dict[str, bool], baseline: dict[str, bool]) -> dict[str, Any]:
    shared = sorted(set(candidate) & set(baseline))
    candidate_wins = sum(candidate[key] and not baseline[key] for key in shared)
    baseline_wins = sum(baseline[key] and not candidate[key] for key in shared)
    discordant = candidate_wins + baseline_wins
    if discordant == 0:
        p_value = 1.0
    else:
        p_value = sum(math.comb(discordant, k) for k in range(candidate_wins, discordant + 1)) / (2**discordant)
    candidate_score = sum(candidate[key] for key in shared) / len(shared) if shared else None
    baseline_score = sum(baseline[key] for key in shared) / len(shared) if shared else None
    return {
        "shared_cases": len(shared),
        "candidate_wins": candidate_wins,
        "baseline_wins": baseline_wins,
        "candidate_score": candidate_score,
        "baseline_score": baseline_score,
        "absolute_delta": None if candidate_score is None else candidate_score - baseline_score,
        "one_sided_p_value": p_value,
    }


def score_deltas(
    candidate_items: list[dict[str, Any]] | dict[str, Any],
    baseline_items: list[dict[str, Any]] | dict[str, Any],
    id_field: str,
) -> list[dict[str, Any]]:
    if isinstance(candidate_items, dict):
        candidate_map = candidate_items
    else:
        candidate_map = {
            item.get(id_field): item
            for item in candidate_items
            if isinstance(item, dict) and isinstance(item.get(id_field), str)
        }
    if isinstance(baseline_items, dict):
        baseline_map = baseline_items
    else:
        baseline_map = {
            item.get(id_field): item
            for item in baseline_items
            if isinstance(item, dict) and isinstance(item.get(id_field), str)
        }
    values: list[dict[str, Any]] = []
    for item_id in sorted(set(candidate_map) | set(baseline_map)):
        candidate_score = candidate_map.get(item_id, {}).get("score")
        baseline_score = baseline_map.get(item_id, {}).get("score")
        delta = (
            float(candidate_score) - float(baseline_score)
            if isinstance(candidate_score, (int, float))
            and isinstance(baseline_score, (int, float))
            else None
        )
        values.append(
            {
                "id": item_id,
                "candidate_score": candidate_score,
                "baseline_score": baseline_score,
                "absolute_delta": delta,
            }
        )
    return values


def material_regressions(
    manifest: dict[str, Any], gate_deltas: list[dict[str, Any]]
) -> list[dict[str, Any]]:
    regressions: list[dict[str, Any]] = []
    contracts = manifest.get("gates", {})
    for delta in gate_deltas:
        value = delta.get("absolute_delta")
        if not isinstance(value, (int, float)) or value >= 0:
            continue
        contract = contracts.get(delta["id"], {})
        maximum = contract.get("maximum_regression")
        if contract.get("critical") or (
            isinstance(maximum, (int, float)) and -value > float(maximum)
        ):
            regressions.append(delta)
    return regressions


def comparison_compatibility(
    candidate: dict[str, Any], baseline: dict[str, Any]
) -> tuple[bool, list[str]]:
    reasons: list[str] = []
    for field in ("benchmark_id", "benchmark_version", "manifest_sha256"):
        if candidate.get(field) != baseline.get(field):
            reasons.append(f"{field} differs")
    candidate_holdout = (
        candidate.get("evaluation_data", {}).get("canonical_tool_holdout") or {}
    ).get("sha256")
    baseline_holdout = (
        baseline.get("evaluation_data", {}).get("canonical_tool_holdout") or {}
    ).get("sha256")
    if not candidate_holdout or candidate_holdout != baseline_holdout:
        reasons.append("canonical tool holdout differs or is unrecorded")
    candidate_protocol = (
        candidate.get("evaluation_data", {}).get("protocol_fingerprint") or {}
    ).get("sha256")
    baseline_protocol = (
        baseline.get("evaluation_data", {}).get("protocol_fingerprint") or {}
    ).get("sha256")
    if not candidate_protocol or candidate_protocol != baseline_protocol:
        reasons.append("executable protocol fingerprint differs or is unrecorded")
    return not reasons, reasons


def compare_runs(args: argparse.Namespace) -> int:
    manifest = read_json(Path(args.manifest).expanduser().resolve())
    candidate_path = Path(args.candidate).expanduser().resolve()
    candidate = read_json(candidate_path)
    if args.baselines:
        baseline_paths = [Path(path).expanduser().resolve() for path in args.baselines]
    else:
        baseline_paths = sorted(
            path for path in Path(args.output_root).expanduser().resolve().glob("*/run.json") if path != candidate_path
        )
    contract = manifest["benchmark"]["significance"]
    checkpoint_suite_ids = {
        suite["id"]
        for suite in manifest["suites"]
        if suite.get("checkpoint_dependent") is True
    }
    comparisons: list[dict[str, Any]] = []
    candidate_cases = paired_cases(candidate, checkpoint_suite_ids)
    for path in baseline_paths:
        baseline = read_json(path)
        compatible, incompatibility_reasons = comparison_compatibility(candidate, baseline)
        stats = exact_mcnemar(
            candidate_cases,
            paired_cases(baseline, checkpoint_suite_ids),
        )
        paired_significant = (
            compatible
            and stats["shared_cases"] >= int(contract["minimum_shared_cases"])
            and stats["absolute_delta"] is not None
            and stats["absolute_delta"] >= float(contract["minimum_absolute_improvement"])
            and stats["one_sided_p_value"] < float(contract["alpha"])
        )
        suite_deltas = score_deltas(
            candidate.get("suite_results", []), baseline.get("suite_results", []), "suite_id"
        )
        gate_deltas = score_deltas(
            candidate.get("gate_results", {}), baseline.get("gate_results", {}), "id"
        )
        regressions = material_regressions(manifest, gate_deltas)
        candidate_macro = candidate.get("macro_score_over_scored_gates")
        baseline_macro = baseline.get("macro_score_over_scored_gates")
        macro_delta = (
            float(candidate_macro) - float(baseline_macro)
            if isinstance(candidate_macro, (int, float))
            and isinstance(baseline_macro, (int, float))
            else None
        )
        significant = paired_significant and not regressions
        comparisons.append(
            {
                "baseline": str(path),
                "baseline_run_id": baseline.get("run_id"),
                "comparison_compatible": compatible,
                "incompatibility_reasons": incompatibility_reasons,
                **stats,
                "candidate_macro_score": candidate_macro,
                "baseline_macro_score": baseline_macro,
                "macro_score_delta": macro_delta,
                "suite_score_deltas": suite_deltas,
                "gate_score_deltas": gate_deltas,
                "material_regressions": regressions,
                "paired_statistically_significant": paired_significant,
                "statistically_meaningful_improvement": significant,
            }
        )
    output = {
        "schema_version": 1,
        "candidate": str(candidate_path),
        "candidate_run_id": candidate.get("run_id"),
        "significance_contract": contract,
        "paired_scope": {
            "kind": "checkpoint_dependent_suites_only",
            "suite_ids": sorted(checkpoint_suite_ids),
        },
        "comparisons": comparisons,
    }
    target = candidate_path.parent / "comparisons.json"
    write_json(target, output)
    for comparison in comparisons:
        delta = comparison["absolute_delta"]
        delta_text = "n/a" if delta is None else f"{100 * delta:+.2f} pp"
        macro = comparison["macro_score_delta"]
        macro_text = "n/a" if macro is None else f"{100 * macro:+.2f} pp"
        print(
            f"{comparison['baseline_run_id']}: shared={comparison['shared_cases']} "
            f"paired_delta={delta_text} macro_delta={macro_text} "
            f"p={comparison['one_sided_p_value']:.5f} "
            f"compatible={comparison['comparison_compatible']} "
            f"regressions={len(comparison['material_regressions'])} "
            f"meaningful={comparison['statistically_meaningful_improvement']}"
        )
    print(f"comparisons: {target}")
    return 0


def check_training(args: argparse.Namespace) -> int:
    path = Path(args.ledger).expanduser().resolve()
    ledger = read_json(path)
    errors: list[str] = []
    training_failures = 0
    for failure in ledger.get("failures", []):
        cause = failure.get("root_cause")
        if cause not in ROOT_CAUSES:
            errors.append(f"{failure.get('failure_id')}: root cause is unclassified")
            continue
        if not failure.get("evidence"):
            errors.append(f"{failure.get('failure_id')}: root-cause evidence is missing")
        if failure.get("status") != "resolved":
            errors.append(f"{failure.get('failure_id')}: remediation is not resolved")
        if cause == "training_data":
            training_failures += 1
            if failure.get("training_appropriate") is not True:
                errors.append(f"{failure.get('failure_id')}: training_data must be explicitly training-appropriate")
            if not failure.get("curated_examples_receipt"):
                errors.append(f"{failure.get('failure_id')}: curated examples receipt is missing")
        elif failure.get("training_appropriate") is True:
            errors.append(f"{failure.get('failure_id')}: non-training root cause cannot authorize training")
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        print("TRAINING BLOCKED", file=sys.stderr)
        return 1
    if not training_failures:
        print("TRAINING NOT INDICATED: no resolved failure is classified as training_data")
        return 1
    print(f"TRAINING ELIGIBLE: {training_failures} resolved training-data failures")
    return 0


def attach_cases(args: argparse.Namespace) -> int:
    """Create a derived run receipt with late command-suite case evidence.

    This exists for evaluators that completed before case-sidecar capture was
    enabled.  The original run remains immutable; comparisons can point at the
    derived receipt after its aggregate score and case count have been checked.
    """
    run_path = Path(args.run).expanduser().resolve()
    receipt = read_json(run_path)
    suites = {
        suite.get("suite_id"): suite
        for suite in receipt.get("suite_results", [])
        if isinstance(suite, dict) and isinstance(suite.get("suite_id"), str)
    }
    attached: list[dict[str, Any]] = []
    for raw_path in args.case_receipts:
        path = Path(raw_path).expanduser().resolve()
        case_receipt = read_json(path)
        suite_id = case_receipt.get("suite_id")
        suite = suites.get(suite_id)
        if suite is None:
            raise ValueError(f"{path}: suite {suite_id!r} is not present in the run")
        total = suite.get("total")
        if not isinstance(total, int) or total <= 0:
            raise ValueError(f"{path}: suite {suite_id!r} has no parsed total")
        errors = validate_command_case_receipt(case_receipt, suite_id, total)
        if errors:
            raise ValueError(f"{path}: {'; '.join(errors)}")
        cases = case_receipt["cases"]
        case_passed = sum(1 for case in cases if case["passed"])
        if case_passed != suite.get("passed"):
            raise ValueError(
                f"{path}: case score {case_passed}/{total} does not match "
                f"run score {suite.get('passed')}/{total}"
            )
        existing = suite.get("cases")
        if existing and existing != cases:
            raise ValueError(f"{path}: suite {suite_id!r} already has different cases")
        suite["cases"] = cases
        attached.append({"path": str(path), "sha256": sha256_file(path), "suite_id": suite_id})

    if not attached:
        raise ValueError("at least one case receipt is required")
    output_path = (
        Path(args.output).expanduser().resolve()
        if args.output
        else run_path.with_name("run.with-cases.json")
    )
    if output_path == run_path:
        raise ValueError("refusing to overwrite the original run receipt")
    receipt["derived_from"] = {
        "run": str(run_path),
        "run_sha256": sha256_file(run_path),
        "case_receipts": attached,
    }
    write_json(output_path, receipt)
    ledger_path = output_path.with_name("failure-ledger.with-cases.json")
    write_json(ledger_path, failure_template(receipt.get("suite_results", [])))
    print(f"derived receipt: {output_path}")
    print(f"derived failure ledger: {ledger_path}")
    return 0


def validate_command(args: argparse.Namespace) -> int:
    manifest = read_json(Path(args.manifest).expanduser().resolve())
    errors = validate_manifest(manifest)
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 1
    print(
        f"{manifest['benchmark']['id']} {manifest['benchmark']['version']}: "
        f"{len(manifest['suites'])} suites, {len(manifest['gates'])} gates, coverage complete"
    )
    return 0


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    root.add_argument("--manifest", default=str(DEFAULT_MANIFEST))
    sub = root.add_subparsers(dest="command", required=True)

    validate = sub.add_parser("validate")
    validate.set_defaults(func=validate_command)

    run = sub.add_parser("run")
    run.add_argument("--repo-root", default=str(HERE.parent.parent))
    run.add_argument("--brain-root", default=str(Path.home() / "E.E.V.E.E-brain"))
    run.add_argument("--output-root", default=str(HERE.parent.parent / "artifacts" / "eevee-bench" / "runs"))
    run.add_argument(
        "--resume-run",
        help="Resume an interrupted run directory after validating its exact candidate and protocol contract",
    )
    run.add_argument("--evidence-dir")
    run.add_argument("--profile", default="full", choices=["full"])
    run.add_argument("--checkpoint", required=True)
    run.add_argument("--dataset", required=True)
    run.add_argument("--foundation-model", required=True)
    run.add_argument(
        "--deep-capability-model",
        "--expert-model",
        dest="deep_capability_model",
        default="gpt-5.6-sol",
        help="Task-scoped deep-capability backend (legacy --expert-model is accepted as an alias)",
    )
    run.add_argument("--training-config")
    run.set_defaults(func=run_benchmark)

    compare = sub.add_parser("compare")
    compare.add_argument("--candidate", required=True)
    compare.add_argument("--baselines", nargs="*")
    compare.add_argument("--output-root", default=str(HERE.parent.parent / "artifacts" / "eevee-bench" / "runs"))
    compare.set_defaults(func=compare_runs)

    training = sub.add_parser("check-training")
    training.add_argument("--ledger", required=True)
    training.set_defaults(func=check_training)

    attach = sub.add_parser("attach-cases")
    attach.add_argument("--run", required=True)
    attach.add_argument("--case-receipts", nargs="+", required=True)
    attach.add_argument("--output")
    attach.set_defaults(func=attach_cases)
    return root


def main() -> int:
    args = parser().parse_args()
    try:
        return int(args.func(args))
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"eevee-bench: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
