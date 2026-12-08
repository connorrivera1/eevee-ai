#!/usr/bin/env python3
"""Fail closed before local model training can disrupt Connor's Mac.

The active E.E.V.E. repository is often intentionally dirty.  A training run
must never start merely because an orchestration loop reached its next step:
it requires a clean worktree (unless Connor explicitly overrides that gate),
adequate current memory pressure, bounded system load, and a small MLX allocator
budget relative to physical unified memory.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import stat
import subprocess
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any


GIB = 1024**3


@dataclass(frozen=True)
class ResourceSnapshot:
    physical_memory_bytes: int
    memory_free_percent: float
    load_1m: float
    logical_cpus: int
    swap_total_bytes: int = 0
    swap_used_bytes: int = 0

    @property
    def load_per_cpu(self) -> float:
        return self.load_1m / max(self.logical_cpus, 1)

    @property
    def swap_free_bytes(self) -> int:
        return max(self.swap_total_bytes - self.swap_used_bytes, 0)


def swap_headroom_is_below(
    snapshot: ResourceSnapshot,
    minimum_free_bytes: int,
) -> bool:
    """Return whether an allocated macOS swap pool lacks the required margin.

    macOS creates its swap pool on demand. An idle, newly installed machine can
    therefore report a zero-byte pool with zero bytes used. That is not swap
    exhaustion and must not prevent a local model from starting.
    """
    if snapshot.swap_total_bytes == 0 and snapshot.swap_used_bytes == 0:
        return False
    return snapshot.swap_free_bytes < minimum_free_bytes


@dataclass(frozen=True)
class ResourceLimits:
    min_free_memory_percent: float = 60.0
    max_load_per_cpu: float = 0.75
    mlx_memory_limit_bytes: int = 6 * GIB
    mlx_cache_limit_bytes: int = 256 * 1024**2
    max_mlx_fraction_of_physical: float = 0.30
    max_swap_used_bytes: int = 2 * GIB
    min_swap_free_bytes: int = 4 * GIB


def run_text(argv: list[str]) -> str:
    completed = subprocess.run(
        argv,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if completed.returncode != 0:
        detail = completed.stderr.strip() or completed.stdout.strip()
        raise RuntimeError(f"resource probe failed ({' '.join(argv)}): {detail}")
    return completed.stdout


def parse_memory_free_percent(output: str) -> float:
    match = re.search(r"System-wide memory free percentage:\s*([0-9]+(?:\.[0-9]+)?)%", output)
    if not match:
        raise ValueError("memory_pressure did not report a free percentage")
    return float(match.group(1))


def parse_swap_usage(output: str) -> tuple[int, int]:
    match = re.search(
        r"total\s*=\s*([0-9]+(?:\.[0-9]+)?)M\s+used\s*=\s*([0-9]+(?:\.[0-9]+)?)M",
        output,
    )
    if not match:
        raise ValueError("sysctl vm.swapusage did not report total and used memory")
    return int(float(match.group(1)) * 1024**2), int(float(match.group(2)) * 1024**2)


def current_snapshot() -> ResourceSnapshot:
    physical = int(run_text(["/usr/sbin/sysctl", "-n", "hw.memsize"]).strip())
    free = parse_memory_free_percent(run_text(["/usr/bin/memory_pressure"]))
    load_1m = float(os.getloadavg()[0])
    swap_total, swap_used = parse_swap_usage(
        run_text(["/usr/sbin/sysctl", "vm.swapusage"])
    )
    return ResourceSnapshot(
        physical_memory_bytes=physical,
        memory_free_percent=free,
        load_1m=load_1m,
        logical_cpus=max(os.cpu_count() or 1, 1),
        swap_total_bytes=swap_total,
        swap_used_bytes=swap_used,
    )


def worktree_fingerprint(repo: Path) -> dict[str, Any]:
    completed = subprocess.run(
        [
            "/usr/bin/git",
            "-C",
            str(repo),
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=normal",
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if completed.returncode != 0:
        detail = completed.stderr.decode(errors="replace").strip()
        raise RuntimeError(f"cannot verify worktree safety for {repo}: {detail}")
    entries = [entry for entry in completed.stdout.split(b"\0") if entry]

    # A porcelain status digest alone is insufficient for an intentionally
    # dirty repository: changing the contents of an already-modified file does
    # not change its status line.  Benchmark receipts use this fingerprint
    # before and after a run, so bind the exact worktree bytes for every tracked
    # and non-ignored untracked path as well.  Ignored build/benchmark artifacts
    # remain outside the digest and can be written normally.
    listed = subprocess.run(
        [
            "/usr/bin/git",
            "-C",
            str(repo),
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if listed.returncode != 0:
        detail = listed.stderr.decode(errors="replace").strip()
        raise RuntimeError(f"cannot inventory worktree contents for {repo}: {detail}")
    paths = sorted(path for path in listed.stdout.split(b"\0") if path)
    content = hashlib.sha256()
    for raw_path in paths:
        relative = Path(os.fsdecode(raw_path))
        if relative.is_absolute() or ".." in relative.parts:
            raise RuntimeError("git returned an unsafe worktree path")
        path = repo / relative
        content.update(len(raw_path).to_bytes(8, "big"))
        content.update(raw_path)
        try:
            metadata = path.lstat()
        except FileNotFoundError:
            content.update(b"missing\0")
            continue
        content.update(metadata.st_mode.to_bytes(8, "big", signed=False))
        if stat.S_ISLNK(metadata.st_mode):
            target = os.fsencode(os.readlink(path))
            content.update(b"symlink\0")
            content.update(len(target).to_bytes(8, "big"))
            content.update(target)
        elif stat.S_ISREG(metadata.st_mode):
            content.update(b"file\0")
            with path.open("rb") as handle:
                for block in iter(lambda: handle.read(1024 * 1024), b""):
                    content.update(block)
        elif stat.S_ISDIR(metadata.st_mode):
            content.update(b"directory\0")
        else:
            content.update(f"mode:{metadata.st_mode}\0".encode())
    return {
        "dirty": bool(entries),
        "entry_count": len(entries),
        "status_sha256": hashlib.sha256(completed.stdout).hexdigest(),
        "content_path_count": len(paths),
        "content_sha256": content.hexdigest(),
    }


def assert_safe_to_start(
    repo: Path,
    limits: ResourceLimits,
    *,
    allow_dirty_worktree: bool = False,
    snapshot: ResourceSnapshot | None = None,
) -> dict[str, Any]:
    repo = repo.expanduser().resolve()
    observed = snapshot or current_snapshot()
    worktree = worktree_fingerprint(repo)
    errors: list[str] = []

    if worktree["dirty"] and not allow_dirty_worktree:
        errors.append(
            f"worktree has {worktree['entry_count']} uncommitted or untracked entries; "
            "save/commit them or obtain Connor's explicit dirty-worktree authorization"
        )
    if observed.memory_free_percent < limits.min_free_memory_percent:
        errors.append(
            f"memory free percentage {observed.memory_free_percent:.1f}% is below "
            f"the {limits.min_free_memory_percent:.1f}% start threshold"
        )
    if observed.load_per_cpu > limits.max_load_per_cpu:
        errors.append(
            f"one-minute load per CPU {observed.load_per_cpu:.2f} exceeds "
            f"the {limits.max_load_per_cpu:.2f} start threshold"
        )
    if observed.swap_used_bytes > limits.max_swap_used_bytes:
        errors.append(
            f"swap use {observed.swap_used_bytes / GIB:.2f} GiB exceeds "
            f"the {limits.max_swap_used_bytes / GIB:.2f} GiB start ceiling"
        )
    if swap_headroom_is_below(observed, limits.min_swap_free_bytes):
        errors.append(
            f"swap headroom {observed.swap_free_bytes / GIB:.2f} GiB is below "
            f"the {limits.min_swap_free_bytes / GIB:.2f} GiB start floor"
        )
    if limits.mlx_memory_limit_bytes <= 0 or limits.mlx_cache_limit_bytes < 0:
        errors.append("MLX memory and cache limits must be positive/nonnegative")
    if not 0.0 < limits.min_free_memory_percent <= 100.0:
        errors.append("minimum free-memory percentage must be within (0, 100]")
    if limits.max_load_per_cpu <= 0.0:
        errors.append("maximum load per CPU must be positive")
    if limits.max_swap_used_bytes < 0 or limits.min_swap_free_bytes < 0:
        errors.append("swap ceilings and floors must be nonnegative")
    if not 0.0 < limits.max_mlx_fraction_of_physical <= 1.0:
        errors.append("maximum MLX fraction of physical memory must be within (0, 1]")
    if limits.mlx_cache_limit_bytes > limits.mlx_memory_limit_bytes:
        errors.append("MLX cache limit cannot exceed the MLX memory limit")
    maximum = int(
        observed.physical_memory_bytes * limits.max_mlx_fraction_of_physical
    )
    if limits.mlx_memory_limit_bytes > maximum:
        errors.append(
            f"MLX limit {limits.mlx_memory_limit_bytes / GIB:.2f} GiB exceeds "
            f"the {limits.max_mlx_fraction_of_physical:.0%} physical-memory ceiling "
            f"({maximum / GIB:.2f} GiB)"
        )

    receipt = {
        "schema_version": 1,
        "safe_to_start": not errors,
        "allow_dirty_worktree": allow_dirty_worktree,
        "worktree": worktree,
        "snapshot": {**asdict(observed), "load_per_cpu": observed.load_per_cpu},
        "limits": asdict(limits),
        "errors": errors,
    }
    if errors:
        raise RuntimeError("heavy compute blocked: " + "; ".join(errors))
    return receipt


def parser() -> argparse.ArgumentParser:
    command = argparse.ArgumentParser(description=__doc__)
    command.add_argument("--repo-root", required=True)
    command.add_argument("--allow-dirty-worktree", action="store_true")
    command.add_argument("--min-free-memory-percent", type=float, default=60.0)
    command.add_argument("--max-load-per-cpu", type=float, default=0.75)
    command.add_argument("--mlx-memory-limit-gib", type=float, default=6.0)
    command.add_argument("--mlx-cache-limit-mib", type=float, default=256.0)
    command.add_argument("--max-swap-used-gib", type=float, default=2.0)
    command.add_argument("--min-swap-free-gib", type=float, default=4.0)
    return command


def main() -> int:
    args = parser().parse_args()
    limits = ResourceLimits(
        min_free_memory_percent=args.min_free_memory_percent,
        max_load_per_cpu=args.max_load_per_cpu,
        mlx_memory_limit_bytes=int(args.mlx_memory_limit_gib * GIB),
        mlx_cache_limit_bytes=int(args.mlx_cache_limit_mib * 1024**2),
        max_swap_used_bytes=int(args.max_swap_used_gib * GIB),
        min_swap_free_bytes=int(args.min_swap_free_gib * GIB),
    )
    try:
        receipt = assert_safe_to_start(
            Path(args.repo_root),
            limits,
            allow_dirty_worktree=args.allow_dirty_worktree,
        )
    except RuntimeError as error:
        print(str(error))
        return 1
    print(json.dumps(receipt, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
