#!/usr/bin/env python3
"""Smoke-test the frozen speaker verifier without opening the microphone."""

from __future__ import annotations

import base64
import json
import math
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time


def request(socket_path: Path, secret: str, payload: dict) -> dict:
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.settimeout(5)
        client.connect(str(socket_path))
        client.sendall(
            (json.dumps({"secret": secret, **payload}) + "\n").encode("utf-8")
        )
        response = bytearray()
        while not response.endswith(b"\n"):
            chunk = client.recv(65_536)
            if not chunk:
                break
            response.extend(chunk)
    return json.loads(response)


def synthetic_pcm(rate: int) -> bytes:
    return b"".join(
        struct.pack(
            "<h", int(math.sin(index * 2 * math.pi * 220 / rate) * 5_000)
        )
        for index in range(rate)
    )


def main() -> int:
    if len(sys.argv) != 3:
        print("usage: test_voice_verifier_bundle.py BINARY MODEL", file=sys.stderr)
        return 2
    binary = Path(sys.argv[1]).resolve()
    model = Path(sys.argv[2]).resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK) or not model.is_file():
        print("voice-verifier smoke-test inputs are missing", file=sys.stderr)
        return 2

    with tempfile.TemporaryDirectory(prefix="eevee-voice-verifier-test.") as temporary:
        temporary_path = Path(temporary)
        socket_path = temporary_path / "verify.sock"
        ready_path = temporary_path / "ready"
        secret = "eevee-bundle-smoke-test"
        environment = os.environ.copy()
        environment.update(
            {
                "EEVEE_VERIFY_SOCKET": str(socket_path),
                "EEVEE_VERIFY_READY_FILE": str(ready_path),
                "EEVEE_VERIFY_SECRET": secret,
                "EEVEE_VERIFY_MODEL": str(model),
                "EEVEE_VERIFY_PARENT_PID": str(os.getpid()),
            }
        )
        process = subprocess.Popen(
            [str(binary)],
            env=environment,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            deadline = time.monotonic() + 30
            while (
                not ready_path.exists()
                and process.poll() is None
                and time.monotonic() < deadline
            ):
                time.sleep(0.05)
            if not ready_path.exists():
                stdout, stderr = process.communicate(timeout=2)
                print(
                    f"voice verifier did not become ready: {process.returncode} {stdout} {stderr}",
                    file=sys.stderr,
                )
                return 1

            ping = request(socket_path, secret, {"op": "ping"})
            rate = 16_000
            embedding = request(
                socket_path,
                secret,
                {
                    "op": "embed",
                    "rate": rate,
                    "pcm_b64": base64.b64encode(synthetic_pcm(rate)).decode("ascii"),
                },
            )
            if not (
                ping.get("status") == "ok"
                and ping.get("ready") is True
                and embedding.get("status") == "ok"
                and len(embedding.get("embedding", [])) == 256
            ):
                print(json.dumps({"ping": ping, "embedding": embedding}), file=sys.stderr)
                return 1
            print(
                json.dumps(
                    {
                        "status": "passed",
                        "model": ping.get("model"),
                        "embedding_dimensions": len(embedding["embedding"]),
                        "embedding_ms": embedding.get("ms"),
                    },
                    sort_keys=True,
                )
            )
            return 0
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)


if __name__ == "__main__":
    raise SystemExit(main())
