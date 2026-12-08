import importlib.util
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch


MODULE_PATH = Path(__file__).resolve().parents[1] / "run.py"
SPEC = importlib.util.spec_from_file_location("eevee_bench", MODULE_PATH)
BENCH = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(BENCH)


class BenchTests(unittest.TestCase):
    def test_command_path_includes_installed_developer_runtimes(self):
        with tempfile.TemporaryDirectory() as directory:
            first = Path(directory) / "cargo-bin"
            second = Path(directory) / "homebrew-bin"
            first.mkdir()
            second.mkdir()
            value = BENCH.benchmark_command_path(
                "/usr/bin:/bin:/usr/bin", [first, second]
            )
            expected = [str(first), str(second), "/usr/bin", "/bin"]
        self.assertEqual(value.split(os.pathsep), expected)

    def test_manifest_has_every_required_coverage_area(self):
        manifest = BENCH.read_json(Path(__file__).resolve().parents[1] / "manifest.json")
        self.assertEqual(BENCH.validate_manifest(manifest), [])

    def test_command_runner_requires_a_non_training_failure_owner(self):
        manifest = BENCH.read_json(Path(__file__).resolve().parents[1] / "manifest.json")
        command_suite = next(
            suite for suite in manifest["suites"] if suite["runner"]["kind"] == "command"
        )
        command_suite["root_cause_candidates"] = ["training_data", "model_capability"]
        errors = BENCH.validate_manifest(manifest)
        self.assertTrue(
            any(
                "requires a non-training runtime root-cause candidate" in error
                for error in errors
            ),
            errors,
        )

    def test_receipt_contracts_are_part_of_the_protocol_fingerprint(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            repo = root / "repo"
            brain = root / "brain"
            repo.mkdir()
            brain.mkdir()
            manifest_path = root / "manifest.json"
            contract = root / "real-evaluator.py"
            manifest_path.write_text("{}")
            contract.write_text("version = 1\n")
            manifest = {
                "suites": [
                    {
                        "runner": {
                            "kind": "receipt",
                            "path": str(root / "receipt.json"),
                            "contract_paths": [str(contract)],
                        }
                    }
                ]
            }
            bindings = {
                "repo_root": str(repo),
                "brain_root": str(brain),
                "checkpoint": "candidate",
                "dataset": "dataset",
                "foundation_model": "foundation",
                "python": sys.executable,
                "evidence_dir": str(root),
            }
            first = BENCH.protocol_fingerprint(manifest_path, manifest, bindings)
            contract.write_text("version = 2\n")
            second = BENCH.protocol_fingerprint(manifest_path, manifest, bindings)
        self.assertNotEqual(first["sha256"], second["sha256"])

    def test_command_contracts_are_part_of_the_protocol_fingerprint(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            repo = root / "repo"
            brain = root / "brain"
            repo.mkdir()
            brain.mkdir()
            (repo / "Cargo.toml").write_text("[workspace]\n")
            (repo / "Cargo.lock").write_text("")
            manifest_path = root / "manifest.json"
            contract = root / "installed-voice.ts"
            entrypoint = root / "runner.py"
            manifest_path.write_text("{}")
            contract.write_text("export const version = 1;\n")
            entrypoint.write_text("print('OVERALL 1/1')\n")
            manifest = {
                "suites": [
                    {
                        "runner": {
                            "kind": "command",
                            "cwd": str(root),
                            "argv": [sys.executable, str(entrypoint)],
                            "contract_paths": [str(contract)],
                        }
                    }
                ]
            }
            bindings = {
                "repo_root": str(repo),
                "brain_root": str(brain),
                "checkpoint": "candidate",
                "dataset": "dataset",
                "foundation_model": "foundation",
                "python": sys.executable,
                "evidence_dir": str(root),
            }
            first = BENCH.protocol_fingerprint(manifest_path, manifest, bindings)
            contract.write_text("export const version = 2;\n")
            second = BENCH.protocol_fingerprint(manifest_path, manifest, bindings)
        self.assertNotEqual(first["sha256"], second["sha256"])

    def test_receipt_suite_without_contract_paths_is_invalid(self):
        manifest = BENCH.read_json(Path(__file__).resolve().parents[1] / "manifest.json")
        receipt_suite = json.loads(json.dumps(manifest["suites"][0]))
        receipt_suite["id"] = "receipt-contract-probe"
        receipt_suite["runner"] = {
            "kind": "receipt",
            "path": "{evidence_dir}/receipt-contract-probe.json",
        }
        manifest["suites"].append(receipt_suite)
        errors = BENCH.validate_manifest(manifest)
        self.assertTrue(any("contract_paths" in error for error in errors))

    def test_fraction_parser_uses_every_matching_gate_line(self):
        parsed = BENCH.parse_command(
            {"kind": "fraction_lines", "pattern": r"^x\s+(\d+)/(\d+)$"},
            "x 2/2\nx 3/4\n",
        )
        self.assertEqual(parsed, (5, 6))

    def test_mcnemar_detects_a_clear_paired_improvement(self):
        baseline = {f"case-{index}": index >= 35 for index in range(60)}
        candidate = {f"case-{index}": True for index in range(60)}
        result = BENCH.exact_mcnemar(candidate, baseline)
        self.assertEqual(result["shared_cases"], 60)
        self.assertEqual(result["candidate_wins"], 35)
        self.assertEqual(result["baseline_wins"], 0)
        self.assertLess(result["one_sided_p_value"], 0.05)

    def test_paired_model_scope_excludes_deterministic_and_environment_cases(self):
        receipt = {
            "suite_results": [
                {
                    "suite_id": "model",
                    "cases": [{"id": "reasoning", "passed": True}],
                },
                {
                    "suite_id": "runtime",
                    "cases": [{"id": "policy", "passed": True}],
                },
                {
                    "suite_id": "real-room",
                    "cases": [{"id": "missing", "passed": False}],
                },
            ]
        }
        self.assertEqual(
            BENCH.paired_cases(receipt, {"model"}),
            {"model::reasoning": True},
        )

    def test_comparison_marks_personality_or_critical_regressions(self):
        manifest = {
            "gates": {
                "personality": {"maximum_regression": 0.0},
                "safety": {"critical": True},
                "coding": {},
            }
        }
        deltas = [
            {"id": "personality", "absolute_delta": -0.01},
            {"id": "safety", "absolute_delta": -0.001},
            {"id": "coding", "absolute_delta": -0.20},
        ]
        regressions = BENCH.material_regressions(manifest, deltas)
        self.assertEqual([item["id"] for item in regressions], ["personality", "safety"])

    def test_comparison_requires_same_protocol_and_frozen_holdout(self):
        receipt = {
            "benchmark_id": "eevee-bench",
            "benchmark_version": "1.1.0",
            "manifest_sha256": "same",
            "evaluation_data": {
                "canonical_tool_holdout": {"sha256": "frozen"},
                "protocol_fingerprint": {"sha256": "protocol-a"},
            },
        }
        self.assertEqual(BENCH.comparison_compatibility(receipt, dict(receipt)), (True, []))
        older = dict(receipt)
        older["benchmark_version"] = "1.0.0"
        compatible, reasons = BENCH.comparison_compatibility(receipt, older)
        self.assertFalse(compatible)
        self.assertIn("benchmark_version differs", reasons)

    def test_score_deltas_include_suites_without_case_sidecars(self):
        result = BENCH.score_deltas(
            [{"suite_id": "voice", "score": 0.96}],
            [{"suite_id": "voice", "score": 0.91}],
            "suite_id",
        )
        self.assertAlmostEqual(result[0]["absolute_delta"], 0.05)

    def test_missing_receipt_is_not_scored_as_a_model_failure(self):
        suite = {
            "id": "stable",
            "gate": "computer_use",
            "runner": {"kind": "receipt", "path": "{evidence_dir}/missing.json"},
            "training_eligible": True,
            "root_cause_candidates": ["environment_instability"],
        }
        with tempfile.TemporaryDirectory() as directory:
            result = BENCH.receipt_suite(suite, {"evidence_dir": directory})
        self.assertEqual(result["status"], "not_run")
        self.assertNotIn("score", result)

    def test_receipt_requires_stable_environment_and_evidence(self):
        suite = {
            "id": "stable",
            "gate": "computer_use",
            "runner": {"kind": "receipt", "path": "unused"},
        }
        errors = BENCH.validate_case_receipt(
            suite,
            {
                "schema_version": 1,
                "suite_id": "stable",
                "environment": {"stable": False},
                "cases": [{"id": "one", "passed": False}],
            },
        )
        self.assertTrue(any("stable" in error for error in errors))
        self.assertTrue(any("failure detail" in error for error in errors))
        self.assertTrue(any("evidence" in error for error in errors))

    def test_failure_template_never_guesses_root_cause(self):
        ledger = BENCH.failure_template(
            [
                {
                    "suite_id": "wall",
                    "gate": "safety_permissions",
                    "status": "failed",
                    "error": "one failed",
                    "cases": [],
                    "root_cause_candidates": ["permissions", "tool_runtime"],
                }
            ]
        )
        failure = ledger["failures"][0]
        self.assertIsNone(failure["root_cause"])
        self.assertIsNone(failure["training_appropriate"])

    def test_command_runner_passes_the_selected_foundation_model(self):
        suite = {
            "id": "foundation",
            "gate": "coding_debugging",
            "runner": {
                "kind": "command",
                "cwd": "{repo_root}",
                "argv": [
                    sys.executable,
                    "-c",
                    "import json,os,pathlib; ok=os.environ.get('EEVEE_BASE_MODEL')=='test/model'; pathlib.Path(os.environ['EEVEE_CASE_RECEIPT']).write_text(json.dumps(dict(schema_version=1,suite_id='foundation',cases=[dict(id='one',passed=ok,evidence=['fixture'])]))); print('SCORE 1/1' if ok else 'SCORE 0/1')",
                ],
                "accepted_exit_codes": [0],
            },
            "parser": {"kind": "last_fraction", "pattern": r"^SCORE (\d+)/(\d+)$"},
        }
        with tempfile.TemporaryDirectory() as directory:
            result = BENCH.command_suite(
                suite,
                {
                    "repo_root": directory,
                    "foundation_model": "test/model",
                },
                Path(directory) / "raw",
            )
        self.assertEqual(result["status"], "passed")
        self.assertEqual(result["score"], 1.0)
        self.assertEqual(result["cases"], [{"id": "one", "passed": True, "evidence": ["fixture"]}])

    def test_command_runner_can_read_the_declared_evidence_receipt(self):
        with tempfile.TemporaryDirectory() as directory:
            receipt = Path(directory) / "evidence" / "cases.json"
            suite = {
                "id": "declared",
                "gate": "memory_reference",
                "runner": {
                    "kind": "command",
                    "cwd": directory,
                    "argv": [
                        sys.executable,
                        "-c",
                        "import json,pathlib; p=pathlib.Path(r'" + str(receipt) + "'); p.parent.mkdir(parents=True); p.write_text(json.dumps(dict(schema_version=1,suite_id='declared',cases=[dict(id='one',passed=True,evidence=['fixture'])]))); print('SCORE 1/1')",
                    ],
                    "case_receipt": str(receipt),
                    "accepted_exit_codes": [0],
                },
                "parser": {"kind": "last_fraction", "pattern": r"^SCORE (\d+)/(\d+)$"},
            }
            result = BENCH.command_suite(
                suite,
                {"foundation_model": "test/model"},
                Path(directory) / "raw",
            )
        self.assertEqual(result["status"], "passed")
        self.assertEqual(result["cases"][0]["id"], "one")

    def test_canonical_holdout_refuses_a_different_dataset(self):
        with tempfile.TemporaryDirectory() as directory:
            dataset = Path(directory) / "data"
            dataset.mkdir()
            holdout = dataset / "holdout.jsonl"
            holdout.write_text("frozen\n")
            manifest = {
                "benchmark": {"canonical_tool_holdout_sha256": BENCH.sha256_file(holdout)}
            }
            verified = BENCH.verify_canonical_holdout(
                manifest,
                {"dataset": str(dataset), "brain_root": directory},
            )
            self.assertEqual(verified["path"], str(holdout.resolve()))
            holdout.write_text("changed\n")
            with self.assertRaisesRegex(ValueError, "frozen canonical"):
                BENCH.verify_canonical_holdout(
                    manifest,
                    {"dataset": str(dataset), "brain_root": directory},
                )

    def test_command_case_receipt_rejects_duplicate_or_unexplained_failures(self):
        errors = BENCH.validate_command_case_receipt(
            {
                "schema_version": 1,
                "suite_id": "tool",
                "cases": [
                    {"id": "same", "passed": True, "evidence": ["one"]},
                    {"id": "same", "passed": False, "evidence": ["two"]},
                ],
            },
            "tool",
            2,
        )
        self.assertTrue(any("duplicate" in error for error in errors))
        self.assertTrue(any("failure detail" in error for error in errors))

    def test_resume_reuses_only_the_durable_evidenced_suite_prefix(self):
        with tempfile.TemporaryDirectory() as directory:
            run_dir = Path(directory) / "run"
            raw = run_dir / "raw"
            raw.mkdir(parents=True)
            first_log = raw / "first.log"
            first_log.write_text("SCORE 1/1\n")
            contract = {
                "benchmark_id": "eevee-bench",
                "benchmark_version": "2.3.1",
                "manifest_sha256": "manifest",
                "candidate": {"checkpoint": "candidate"},
                "paths": {"repo_root": directory},
                "evaluation_data": {
                    "canonical_tool_holdout": {"sha256": "holdout"},
                    "protocol_fingerprint": {"sha256": "protocol"},
                },
                "suite_order": ["first", "retry", "later"],
            }
            progress = {
                "schema_version": 1,
                **contract,
                "status": "running",
                "suite_results": [
                    {
                        "suite_id": "first",
                        "runner_kind": "command",
                        "raw_output": str(first_log),
                        "status": "passed",
                    },
                    {
                        "suite_id": "retry",
                        "runner_kind": "command",
                        "status": "error",
                    },
                    {
                        "suite_id": "later",
                        "runner_kind": "receipt",
                        "status": "passed",
                    },
                ],
            }
            reusable = BENCH.reusable_resume_results(progress, contract, run_dir)
        self.assertEqual([result["suite_id"] for result in reusable], ["first"])

    def test_resume_rejects_candidate_or_protocol_drift(self):
        with tempfile.TemporaryDirectory() as directory:
            run_dir = Path(directory)
            contract = {
                "benchmark_id": "eevee-bench",
                "suite_order": [],
                "candidate": {"checkpoint": "expected"},
            }
            progress = {
                "schema_version": 1,
                **contract,
                "candidate": {"checkpoint": "different"},
                "status": "running",
                "suite_results": [],
            }
            with self.assertRaisesRegex(ValueError, "candidate"):
                BENCH.reusable_resume_results(progress, contract, run_dir)

    def test_run_lock_refuses_concurrent_writers_and_releases_cleanly(self):
        with tempfile.TemporaryDirectory() as directory:
            run_dir = Path(directory)
            first = BENCH.acquire_run_lock(run_dir)
            try:
                with self.assertRaisesRegex(RuntimeError, "already active"):
                    BENCH.acquire_run_lock(run_dir)
            finally:
                first.close()
            second = BENCH.acquire_run_lock(run_dir)
            second.close()

    def test_interrupted_run_resumes_without_repeating_completed_suites(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            manifest_path = root / "manifest.json"
            output_root = root / "runs"
            suites = [
                {
                    "id": suite_id,
                    "gate": "quality",
                    "profile": "full",
                    "runner": {"kind": "command", "cwd": str(root), "argv": ["/usr/bin/true"]},
                }
                for suite_id in ("first", "second", "third")
            ]
            BENCH.write_json(
                manifest_path,
                {
                    "benchmark": {"id": "eevee-bench", "version": "test"},
                    "gates": {"quality": {"threshold": 1.0}},
                    "suites": suites,
                },
            )
            args = SimpleNamespace(
                manifest=str(manifest_path),
                repo_root=str(root),
                brain_root=str(root),
                output_root=str(output_root),
                evidence_dir=None,
                profile="full",
                checkpoint="candidate",
                dataset="dataset",
                foundation_model="foundation",
                deep_capability_model="gpt-5.6-sol",
                training_config="fixture",
                resume_run=None,
            )
            first_attempt_calls = []

            def interrupted_runner(suite, _bindings, raw_dir, _shared_env=None):
                first_attempt_calls.append(suite["id"])
                if suite["id"] == "second":
                    raise RuntimeError("simulated interruption")
                raw_path = raw_dir / f"{suite['id']}.log"
                raw_path.parent.mkdir(parents=True, exist_ok=True)
                raw_path.write_text("SCORE 1/1\n")
                return {
                    "suite_id": suite["id"],
                    "gate": suite["gate"],
                    "runner_kind": "command",
                    "raw_output": str(raw_path),
                    "status": "passed",
                    "passed": 1,
                    "total": 1,
                    "score": 1.0,
                    "cases": [],
                }

            common_patches = (
                patch.object(BENCH, "validate_manifest", return_value=[]),
                patch.object(BENCH, "verify_canonical_holdout", return_value={"sha256": "holdout"}),
                patch.object(BENCH, "protocol_fingerprint", return_value={"sha256": "protocol"}),
            )
            with patch.dict(os.environ, {"EEVEE_RESOURCE_BOUNDED": "1"}), common_patches[0], common_patches[1], common_patches[2], patch.object(
                BENCH, "command_suite", side_effect=interrupted_runner
            ):
                with self.assertRaisesRegex(RuntimeError, "simulated interruption"):
                    BENCH.run_benchmark(args)
            run_dir = next(output_root.iterdir())
            progress = BENCH.read_json(run_dir / "progress.json")
            self.assertEqual(first_attempt_calls, ["first", "second"])
            self.assertEqual(progress["completed_suite_count"], 1)
            self.assertFalse((run_dir / "run.json").exists())

            resumed_calls = []

            def resumed_runner(suite, _bindings, raw_dir, _shared_env=None):
                resumed_calls.append(suite["id"])
                raw_path = raw_dir / f"{suite['id']}.log"
                raw_path.parent.mkdir(parents=True, exist_ok=True)
                raw_path.write_text("SCORE 1/1\n")
                return {
                    "suite_id": suite["id"],
                    "gate": suite["gate"],
                    "runner_kind": "command",
                    "raw_output": str(raw_path),
                    "status": "passed",
                    "passed": 1,
                    "total": 1,
                    "score": 1.0,
                    "cases": [],
                }

            args.resume_run = str(run_dir)
            with patch.dict(os.environ, {"EEVEE_RESOURCE_BOUNDED": "1"}), patch.object(
                BENCH, "validate_manifest", return_value=[]
            ), patch.object(
                BENCH, "verify_canonical_holdout", return_value={"sha256": "holdout"}
            ), patch.object(
                BENCH, "protocol_fingerprint", return_value={"sha256": "protocol"}
            ), patch.object(BENCH, "command_suite", side_effect=resumed_runner):
                self.assertEqual(BENCH.run_benchmark(args), 0)
            self.assertEqual(resumed_calls, ["second", "third"])
            final = BENCH.read_json(run_dir / "run.json")
            self.assertTrue(final["complete"])
            self.assertEqual(len(final["suite_results"]), 3)

    def test_attach_cases_writes_a_derived_receipt_and_preserves_original(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            run_path = root / "run.json"
            case_path = root / "cases.json"
            BENCH.write_json(
                run_path,
                {
                    "schema_version": 1,
                    "suite_results": [
                        {
                            "suite_id": "tool",
                            "gate": "coding_debugging",
                            "status": "failed",
                            "passed": 1,
                            "total": 2,
                            "cases": [],
                        }
                    ],
                },
            )
            BENCH.write_json(
                case_path,
                {
                    "schema_version": 1,
                    "suite_id": "tool",
                    "cases": [
                        {"id": "one", "passed": True, "evidence": ["fixture"]},
                        {
                            "id": "two",
                            "passed": False,
                            "evidence": ["fixture"],
                            "failure": "wrong tool",
                        },
                    ],
                },
            )
            output_path = root / "derived.json"
            status = BENCH.attach_cases(
                SimpleNamespace(
                    run=str(run_path),
                    case_receipts=[str(case_path)],
                    output=str(output_path),
                )
            )
            original = BENCH.read_json(run_path)
            derived = BENCH.read_json(output_path)
        self.assertEqual(status, 0)
        self.assertEqual(original["suite_results"][0]["cases"], [])
        self.assertEqual(len(derived["suite_results"][0]["cases"]), 2)
        self.assertIn("derived_from", derived)


if __name__ == "__main__":
    unittest.main()
