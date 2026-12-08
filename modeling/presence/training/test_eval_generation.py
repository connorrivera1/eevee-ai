import json
import socket
import tempfile
import threading
import unittest
from pathlib import Path
import sys

PRESENCE_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(PRESENCE_ROOT / "training"))
sys.path.insert(0, str(PRESENCE_ROOT / "runtime"))

from eval_generation import (
    RemoteEvalModel,
    RemoteEvalTokenizer,
    generate,
    make_sampler,
    sampler_config,
)


class EvalGenerationTests(unittest.TestCase):
    def serve_once(self, path: Path, response_fields: dict):
        observed = {}
        ready = threading.Event()

        def target():
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
                server.bind(str(path))
                server.listen(1)
                ready.set()
                connection, _ = server.accept()
                with connection:
                    raw = b""
                    while not raw.endswith(b"\n"):
                        raw += connection.recv(65536)
                    request = json.loads(raw)
                    observed.update(request)
                    response = {
                        "schema_version": 1,
                        "request_id": request["request_id"],
                        "ok": True,
                        **response_fields,
                    }
                    connection.sendall(json.dumps(response).encode() + b"\n")

        thread = threading.Thread(target=target, daemon=True)
        thread.start()
        self.assertTrue(ready.wait(timeout=2))
        return thread, observed

    def test_remote_identity_handshake_is_exact(self):
        identity = {"foundation_model": "test/model", "adapter_path": None}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "worker.sock"
            thread, observed = self.serve_once(path, {"candidate": identity})
            model = RemoteEvalModel(path, identity, timeout_seconds=2)
            response = model.verify_identity()
            thread.join(timeout=2)
        self.assertEqual(response["candidate"], identity)
        self.assertEqual(observed["operation"], "health")

    def test_sampler_configuration_is_explicit_and_serializable(self):
        config = sampler_config(make_sampler(temp=0.0))
        self.assertEqual(config["temp"], 0.0)
        self.assertEqual(config["min_tokens_to_keep"], 1)
        json.dumps(config)
        with self.assertRaisesRegex(ValueError, "eval_generation.make_sampler"):
            sampler_config(lambda value: value)

    def test_remote_generation_sends_the_explicit_sampler_contract(self):
        identity = {"foundation_model": "test/model", "adapter_path": None}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "worker.sock"
            thread, observed = self.serve_once(path, {"text": "ready"})
            model = RemoteEvalModel(path, identity, timeout_seconds=2)
            text = generate(
                model,
                object(),
                prompt="probe",
                max_tokens=12,
                sampler=make_sampler(temp=0.0),
                verbose=False,
            )
            thread.join(timeout=2)
        self.assertEqual(text, "ready")
        self.assertEqual(observed["operation"], "generate")
        self.assertEqual(observed["sampler"]["temp"], 0.0)
        self.assertEqual(observed["max_tokens"], 12)

    def test_remote_chat_rendering_does_not_load_tokenizer_assets(self):
        identity = {"foundation_model": "test/model", "adapter_path": None}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "worker.sock"
            thread, observed = self.serve_once(path, {"text": "rendered"})
            model = RemoteEvalModel(path, identity, timeout_seconds=2)
            tokenizer = RemoteEvalTokenizer(model)
            text = tokenizer.apply_chat_template(
                [{"role": "user", "content": "hello"}],
                add_generation_prompt=True,
                tokenize=False,
                enable_thinking=False,
            )
            thread.join(timeout=2)
        self.assertEqual(text, "rendered")
        self.assertEqual(observed["operation"], "render_chat")
        self.assertEqual(observed["messages"][0]["content"], "hello")


if __name__ == "__main__":
    unittest.main()
