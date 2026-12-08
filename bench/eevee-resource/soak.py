#!/usr/bin/env python3
"""Capture and verify real Mac resource-soak evidence without inventing gaps."""

from __future__ import annotations

import argparse
import json
import platform
import socket
import statistics
import subprocess
import sys
import time
import urllib.request
from pathlib import Path
from typing import Any


GIB = 1024 * 1024 * 1024
DEFAULT_PORTS = (8177, 8178, 8179, 9333)


def fixed_output(program: str, *arguments: str) -> str:
    completed = subprocess.run(
        [program, *arguments],
        check=False,
        capture_output=True,
        text=True,
        timeout=10,
    )
    if completed.returncode != 0:
        raise RuntimeError(f"{program} exited {completed.returncode}")
    return completed.stdout


def vm_stat_value(output: str, label: str) -> int:
    for line in output.splitlines():
        if line.startswith(f"{label}:"):
            return int(line.split(":", 1)[1].strip().rstrip("."))
    return 0


def swap_bytes(output: str, field: str) -> int:
    import re

    match = re.search(rf"\b{field}\s*=\s*([0-9.]+)([KMG])", output)
    if not match:
        return 0
    scale = {"K": 1024, "M": 1024**2, "G": 1024**3}[match.group(2)]
    return int(float(match.group(1)) * scale)


def listener_open(port: int) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
        probe.settimeout(0.3)
        return probe.connect_ex(("127.0.0.1", port)) == 0


def model_probe() -> dict[str, Any]:
    started = time.monotonic()
    try:
        with urllib.request.urlopen("http://127.0.0.1:8178/health", timeout=2) as response:
            body = response.read(4096)
            healthy = 200 <= response.status < 300
        return {
            "healthy": healthy,
            "latency_ms": round((time.monotonic() - started) * 1000),
            "response_bytes": len(body),
            "error": None,
        }
    except Exception as error:  # the absence must be explicit in the receipt
        return {
            "healthy": False,
            "latency_ms": round((time.monotonic() - started) * 1000),
            "response_bytes": 0,
            "error": str(error)[:300],
        }


def sample_host(ports: tuple[int, ...]) -> dict[str, Any]:
    total = int(fixed_output("/usr/sbin/sysctl", "-n", "hw.memsize").strip())
    vm = fixed_output("/usr/bin/vm_stat")
    swap = fixed_output("/usr/sbin/sysctl", "-n", "vm.swapusage")
    processes = fixed_output("/bin/ps", "-axo", "pid=,rss=,%cpu=,comm=")
    page_match = __import__("re").search(r"page size of (\d+) bytes", vm)
    page_size = int(page_match.group(1)) if page_match else 4096
    available = page_size * sum(
        vm_stat_value(vm, label)
        for label in ("Pages free", "Pages inactive", "Pages speculative")
    )
    browser_process_count = 0
    eevee_process_count = 0
    eevee_rss_bytes = 0
    cpu_percent = 0.0
    for line in processes.splitlines():
        fields = line.strip().split(None, 3)
        if len(fields) != 4:
            continue
        _, rss, cpu, command = fields
        cpu_percent += max(float(cpu), 0.0)
        lowered = command.lower()
        if "google chrome" in lowered or "chromium" in lowered:
            browser_process_count += 1
        if "eevee" in lowered:
            eevee_process_count += 1
            eevee_rss_bytes += int(rss) * 1024
    return {
        "measured_at_unix_ms": time.time_ns() // 1_000_000,
        "memory_total_bytes": total,
        "memory_used_bytes": max(0, total - min(total, available)),
        "swap_used_bytes": swap_bytes(swap, "used"),
        "aggregate_cpu_percent": round(cpu_percent, 2),
        "browser_process_count": browser_process_count,
        "eevee_process_count": eevee_process_count,
        "eevee_rss_bytes": eevee_rss_bytes,
        "listener_ports": {str(port): listener_open(port) for port in ports},
        "model_probe": model_probe(),
    }


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    temporary.replace(path)


def capture(
    output: Path,
    duration_seconds: float,
    interval_seconds: float,
    ports: tuple[int, ...],
) -> int:
    if duration_seconds <= 0 or interval_seconds <= 0:
        raise ValueError("duration and interval must be positive")
    started_monotonic = time.monotonic()
    samples: list[dict[str, Any]] = []
    interrupted = False
    try:
        while True:
            samples.append(sample_host(ports))
            elapsed = time.monotonic() - started_monotonic
            if elapsed >= duration_seconds:
                break
            time.sleep(min(interval_seconds, max(0.0, duration_seconds - elapsed)))
    except KeyboardInterrupt:
        interrupted = True
    hardware = json.loads(fixed_output(
        "/usr/sbin/system_profiler", "SPHardwareDataType", "-json"
    )).get("SPHardwareDataType", [{}])[0]
    value = {
        "schema_version": 1,
        "environment": {
            "actual_hardware": True,
            "hostname": platform.node(),
            "platform": platform.platform(),
            "machine": platform.machine(),
            "hardware_model": fixed_output("/usr/sbin/sysctl", "-n", "hw.model").strip(),
            "machine_name": hardware.get("machine_name"),
        },
        "configured_duration_seconds": duration_seconds,
        "configured_interval_seconds": interval_seconds,
        "required_ports": list(ports),
        "interrupted": interrupted,
        "samples": samples,
    }
    write_json(output, value)
    return 130 if interrupted else 0


def percentile(values: list[int], percentile_value: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    index = min(len(ordered) - 1, max(0, round((len(ordered) - 1) * percentile_value)))
    return float(ordered[index])


def verification_cases(
    capture_value: dict[str, Any],
    minimum_duration_hours: float,
    require_model: bool,
) -> list[dict[str, Any]]:
    samples = capture_value.get("samples")
    if not isinstance(samples, list) or not samples:
        return [{"id": "samples-present", "passed": False, "failure": "No samples"}]
    times = [int(sample["measured_at_unix_ms"]) for sample in samples]
    duration_ms = max(times) - min(times)
    total = int(samples[0]["memory_total_bytes"])
    window = max(1, len(samples) // 10)
    first_memory = statistics.median(
        int(sample["eevee_rss_bytes"]) for sample in samples[:window]
    )
    last_memory = statistics.median(
        int(sample["eevee_rss_bytes"]) for sample in samples[-window:]
    )
    first_swap = statistics.median(
        int(sample["swap_used_bytes"]) for sample in samples[:window]
    )
    last_swap = statistics.median(
        int(sample["swap_used_bytes"]) for sample in samples[-window:]
    )
    browser_first = statistics.median(
        int(sample["browser_process_count"]) for sample in samples[:window]
    )
    browser_last = statistics.median(
        int(sample["browser_process_count"]) for sample in samples[-window:]
    )
    configured_interval_ms = float(capture_value.get("configured_interval_seconds", 30)) * 1000
    max_gap = max((right - left for left, right in zip(times, times[1:])), default=0)
    required_ports = [str(port) for port in capture_value.get("required_ports", [])]
    port_failures = sum(
        not bool(sample.get("listener_ports", {}).get(port))
        for sample in samples
        for port in required_ports
    )
    probes = [sample.get("model_probe", {}) for sample in samples]
    model_healthy = sum(bool(probe.get("healthy")) for probe in probes)
    model_latencies = [int(probe.get("latency_ms", 0)) for probe in probes if probe.get("healthy")]

    def case(case_id: str, passed: bool, evidence: str) -> dict[str, Any]:
        result: dict[str, Any] = {"id": case_id, "passed": passed, "evidence": evidence}
        if not passed:
            result["failure"] = evidence
        return result

    return [
        case(
            "actual-mac-hardware",
            capture_value.get("environment", {}).get("actual_hardware") is True
            and capture_value.get("environment", {}).get("machine") in {"arm64", "x86_64"},
            f"machine={capture_value.get('environment', {}).get('machine')}; total={total}",
        ),
        case(
            "permanent-host-envelope",
            capture_value.get("environment", {}).get("machine_name") == "Mac mini"
            and total == 16 * GIB,
            "machine_name="
            f"{capture_value.get('environment', {}).get('machine_name')}; "
            f"total={total}; required=Mac mini with {16 * GIB} bytes",
        ),
        case(
            "duration-window",
            duration_ms >= minimum_duration_hours * 3_600_000
            and not capture_value.get("interrupted", False),
            f"observed_duration_ms={duration_ms}; required_hours={minimum_duration_hours}",
        ),
        case(
            "sample-cadence",
            all(right > left for left, right in zip(times, times[1:]))
            and max_gap <= max(configured_interval_ms * 2.5, configured_interval_ms + 5_000),
            f"samples={len(samples)}; max_gap_ms={max_gap}",
        ),
        case(
            "eevee-memory-creep",
            last_memory <= first_memory + max(256 * 1024 * 1024, int(total * 0.05)),
            f"first_median={first_memory}; last_median={last_memory}",
        ),
        case(
            "swap-growth",
            last_swap <= first_swap + 2 * GIB,
            f"first_median={first_swap}; last_median={last_swap}",
        ),
        case(
            "browser-process-growth",
            browser_last <= browser_first + 10
            and max(int(sample["browser_process_count"]) for sample in samples) <= 60,
            f"first_median={browser_first}; last_median={browser_last}",
        ),
        case(
            "required-listeners",
            not required_ports or port_failures == 0,
            f"required_ports={required_ports}; failed_observations={port_failures}",
        ),
        case(
            "model-stability",
            (not require_model)
            or (
                model_healthy / len(probes) >= 0.99
                and percentile(model_latencies, 0.95) <= 10_000
            ),
            f"healthy={model_healthy}/{len(probes)}; p95_latency_ms={percentile(model_latencies, 0.95)}",
        ),
    ]


def verify(
    input_path: Path,
    output_path: Path,
    minimum_duration_hours: float,
    require_model: bool,
) -> int:
    value = json.loads(input_path.read_text())
    cases = verification_cases(value, minimum_duration_hours, require_model)
    receipt = {
        "schema_version": 1,
        "suite_id": "stable_real_environment_resource_soak",
        "environment": {
            "stable": True,
            "name": "eevee-real-mac-resource-soak-v1",
            "version": "1",
            "source_capture": str(input_path.resolve()),
        },
        "cases": cases,
    }
    write_json(output_path, receipt)
    passed = sum(bool(case["passed"]) for case in cases)
    print(f"RESOURCE SOAK {passed}/{len(cases)}")
    return 0 if passed == len(cases) else 1


def main() -> int:
    parser = argparse.ArgumentParser()
    subparsers = parser.add_subparsers(dest="command", required=True)
    run_parser = subparsers.add_parser("run")
    run_parser.add_argument("--output", type=Path, required=True)
    run_parser.add_argument("--duration-hours", type=float, required=True)
    run_parser.add_argument("--interval-seconds", type=float, default=30)
    run_parser.add_argument("--port", type=int, action="append")
    verify_parser = subparsers.add_parser("verify")
    verify_parser.add_argument("--input", type=Path, required=True)
    verify_parser.add_argument("--case-output", type=Path, required=True)
    verify_parser.add_argument("--minimum-duration-hours", type=float, required=True)
    verify_parser.add_argument("--require-model", action="store_true")
    args = parser.parse_args()
    if args.command == "run":
        ports = tuple(args.port) if args.port else DEFAULT_PORTS
        return capture(
            args.output,
            args.duration_hours * 3600,
            args.interval_seconds,
            ports,
        )
    return verify(
        args.input,
        args.case_output,
        args.minimum_duration_hours,
        args.require_model,
    )


if __name__ == "__main__":
    raise SystemExit(main())
