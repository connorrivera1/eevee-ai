#!/usr/bin/env python3
import importlib.util
import pathlib
import unittest


ROOT = pathlib.Path(__file__).resolve().parents[3]
SPEC = importlib.util.spec_from_file_location(
    "eevee_resource_soak", ROOT / "bench/eevee-resource/soak.py"
)
SOAK = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(SOAK)


def capture(hours=72, memory_growth=0, interrupted=False):
    interval_ms = 30_000
    count = int(hours * 3_600_000 / interval_ms) + 1
    samples = []
    for index in range(count):
        samples.append(
            {
                "measured_at_unix_ms": 1_000 + index * interval_ms,
                "memory_total_bytes": 16 * SOAK.GIB,
                "memory_used_bytes": 8 * SOAK.GIB,
                "swap_used_bytes": index * 1024,
                "aggregate_cpu_percent": 5.0,
                "browser_process_count": 8,
                "eevee_process_count": 1,
                "eevee_rss_bytes": 512 * 1024 * 1024
                + int(memory_growth * index / max(count - 1, 1)),
                "listener_ports": {
                    "8177": True,
                    "8178": True,
                    "8179": True,
                    "9333": True,
                },
                "model_probe": {
                    "healthy": True,
                    "latency_ms": 100,
                    "response_bytes": 2,
                    "error": None,
                },
            }
        )
    return {
        "schema_version": 1,
        "environment": {
            "actual_hardware": True,
            "machine": "arm64",
            "machine_name": "Mac mini",
        },
        "configured_duration_seconds": hours * 3600,
        "configured_interval_seconds": 30,
        "required_ports": [8177, 8178, 8179, 9333],
        "interrupted": interrupted,
        "samples": samples,
    }


class ResourceSoakTests(unittest.TestCase):
    def test_clean_seventy_two_hour_capture_passes_every_case(self):
        cases = SOAK.verification_cases(capture(), 72, True)
        self.assertTrue(all(case["passed"] for case in cases), cases)

    def test_short_or_interrupted_capture_never_passes_duration(self):
        for value in (capture(hours=4), capture(hours=72, interrupted=True)):
            cases = {case["id"]: case for case in SOAK.verification_cases(value, 72, True)}
            self.assertFalse(cases["duration-window"]["passed"])

    def test_development_macbook_cannot_pass_the_permanent_host_gate(self):
        value = capture()
        value["environment"]["machine_name"] = "MacBook Pro"
        value["samples"][0]["memory_total_bytes"] = 24 * SOAK.GIB
        cases = {case["id"]: case for case in SOAK.verification_cases(value, 72, True)}
        self.assertFalse(cases["permanent-host-envelope"]["passed"])

    def test_memory_creep_and_missing_model_are_named_failures(self):
        value = capture(memory_growth=2 * SOAK.GIB)
        for sample in value["samples"]:
            sample["model_probe"]["healthy"] = False
        cases = {case["id"]: case for case in SOAK.verification_cases(value, 72, True)}
        self.assertFalse(cases["eevee-memory-creep"]["passed"])
        self.assertFalse(cases["model-stability"]["passed"])


if __name__ == "__main__":
    unittest.main()
