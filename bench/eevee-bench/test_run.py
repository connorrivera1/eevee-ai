import argparse
import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch


HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("eevee_bench_run", HERE / "run.py")
assert SPEC is not None and SPEC.loader is not None
BENCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BENCH)


class ProtocolFingerprintTests(unittest.TestCase):
    def bindings(self):
        repo = HERE.parent.parent
        args = argparse.Namespace(
            repo_root=str(repo),
            brain_root=str(repo.parent / "E.E.V.E.E-brain"),
            evidence_dir=None,
            checkpoint="probe",
            dataset="data/v15-qwen35-iteration2b",
            foundation_model="mlx-community/Qwen3.5-9B-4bit",
        )
        return BENCH.placeholders(args)

    def test_fingerprint_captures_runner_and_evaluator_dependencies(self):
        manifest_path = HERE / "manifest.json"
        fingerprint = BENCH.protocol_fingerprint(
            manifest_path, BENCH.read_json(manifest_path), self.bindings()
        )
        self.assertEqual(len(fingerprint["sha256"]), 64)
        self.assertIn("repo/bench/eevee-bench/run.py", fingerprint["files"])
        self.assertIn("brain/scripts/model_runtime.py", fingerprint["files"])
        self.assertIn("brain/scripts/eval_case_receipt.py", fingerprint["files"])
        self.assertIn("repo/bench/eevee-messaging/manifest.json", fingerprint["files"])
        self.assertIn("repo/crates/eevee-runtime/src/messaging.rs", fingerprint["files"])
        self.assertIn("repo/crates/eevee-runtime/src/email_awareness.rs", fingerprint["files"])
        self.assertIn("repo/crates/eevee-agents/src/codex.rs", fingerprint["files"])
        self.assertIn("brain/scripts/eval_generation.py", fingerprint["files"])
        self.assertIn("brain/scripts/eval_model_server.py", fingerprint["files"])
        self.assertIn("brain/scripts/serve_anthropic.py", fingerprint["files"])
        self.assertIn("brain/scripts/no_spend_corpus_policy.py", fingerprint["files"])
        self.assertIn("brain/scripts/credential_corpus_policy.py", fingerprint["files"])
        self.assertIn("brain/scripts/eval_training_corpus_policy.py", fingerprint["files"])
        self.assertIn("brain/scripts/test_corpus_hygiene.py", fingerprint["files"])
        self.assertIn("repo/apps/desktop/src/ambient_voice.rs", fingerprint["files"])
        self.assertIn("repo/crates/eevee-voice/src/awareness.rs", fingerprint["files"])
        self.assertIn("repo/crates/eevee-voice/src/pipeline.rs", fingerprint["files"])
        self.assertIn("repo/crates/eevee-voice/src/retention.rs", fingerprint["files"])
        self.assertIn("repo/crates/eevee-voice/src/source.rs", fingerprint["files"])
        self.assertIn("repo/apps/desktop/ui/src/ambientAudioTurn.ts", fingerprint["files"])
        self.assertIn("repo/apps/desktop/ui/src/useRealtimeVoice.ts", fingerprint["files"])

    def test_checkpoint_suite_uses_one_persistent_worker(self):
        suite = {
            "runner": {
                "kind": "command",
                "argv": ["{python}", "scripts/eval_hard.py", "{checkpoint}"],
            }
        }
        self.assertTrue(BENCH.suite_uses_candidate_model(suite))
        bindings = self.bindings()
        argv = BENCH.model_worker_argv(
            bindings, Path("/tmp/worker.sock"), Path("/tmp/ready.json")
        )
        self.assertEqual(argv.count(bindings["checkpoint"]), 1)
        self.assertIn("eval_model_server.py", argv[1])

    def test_every_checkpoint_evaluator_uses_the_remote_capable_generation_layer(self):
        manifest = BENCH.read_json(HERE / "manifest.json")
        model_suites = [
            suite for suite in manifest["suites"] if BENCH.suite_uses_candidate_model(suite)
        ]
        self.assertEqual(len(model_suites), 15)
        for suite in model_suites:
            script = Path(suite["runner"]["cwd"].format_map(self.bindings())) / suite["runner"]["argv"][1]
            self.assertIn(
                "from eval_generation import",
                script.read_text(),
                suite["id"],
            )

    def test_persistent_worker_lifecycle_is_bounded_and_cleans_its_socket(self):
        source = """
import argparse, json, os, signal, socket, sys, time
p = argparse.ArgumentParser()
p.add_argument('--brain-root')
p.add_argument('--checkpoint')
p.add_argument('--socket')
p.add_argument('--ready')
a = p.parse_args()
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind(a.socket)
s.listen(1)
with open(a.ready, 'w', encoding='utf-8') as f:
    json.dump({'schema_version': 1, 'status': 'ready', 'pid': os.getpid()}, f)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
while True:
    time.sleep(0.05)
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            server = root / "fake_server.py"
            server.write_text(source)
            raw = root / "raw"
            worker = BENCH.start_persistent_eval_worker(
                self.bindings(), raw, server_script=server
            )
            socket_path = Path(worker.environment["EEVEE_EVAL_SOCKET"])
            self.assertTrue(worker.alive())
            self.assertTrue(socket_path.exists())
            worker.stop()
            self.assertFalse(socket_path.exists())
            receipt = json.loads((raw / "model-worker.json").read_text())
            self.assertEqual(receipt["status"], "stopped_by_runner")
            self.assertTrue(receipt["process_group_inherited"])

    def test_persistent_worker_retries_preserve_every_attempt_receipt(self):
        source = """
import argparse, json, os, signal, socket, sys, time
p = argparse.ArgumentParser()
p.add_argument('--brain-root')
p.add_argument('--checkpoint')
p.add_argument('--socket')
p.add_argument('--ready')
a = p.parse_args()
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind(a.socket)
s.listen(1)
with open(a.ready, 'w', encoding='utf-8') as f:
    json.dump({'schema_version': 1, 'status': 'ready', 'pid': os.getpid()}, f)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
while True:
    time.sleep(0.05)
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            server = root / "fake_server.py"
            server.write_text(source)
            raw = root / "raw"
            first = BENCH.start_persistent_eval_worker(
                self.bindings(), raw, server_script=server
            )
            first.stop()
            second = BENCH.start_persistent_eval_worker(
                self.bindings(), raw, server_script=server
            )
            second.stop()
            receipts = BENCH.model_worker_receipts(raw)
            self.assertTrue((raw / "model-worker.json").is_file())
            self.assertTrue((raw / "model-worker-attempt-0002.json").is_file())
            self.assertEqual(len(receipts), 2)

    def test_comparison_rejects_missing_or_different_executable_contract(self):
        base = {
            "benchmark_id": "eevee-bench",
            "benchmark_version": "1.4.0",
            "manifest_sha256": "manifest",
            "evaluation_data": {
                "canonical_tool_holdout": {"sha256": "holdout"},
                "protocol_fingerprint": {"sha256": "protocol-a"},
            },
        }
        compatible, reasons = BENCH.comparison_compatibility(base, dict(base))
        self.assertTrue(compatible, reasons)
        changed = {
            **base,
            "evaluation_data": {
                **base["evaluation_data"],
                "protocol_fingerprint": {"sha256": "protocol-b"},
            },
        }
        compatible, reasons = BENCH.comparison_compatibility(base, changed)
        self.assertFalse(compatible)
        self.assertIn(
            "executable protocol fingerprint differs or is unrecorded", reasons
        )

    def test_full_benchmark_refuses_an_unbounded_invocation(self):
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(
                BENCH.run_benchmark(argparse.Namespace(profile="full")),
                75,
            )


if __name__ == "__main__":
    unittest.main()
