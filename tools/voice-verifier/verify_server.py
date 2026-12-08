#!/usr/bin/env python3
"""Private local speaker-embedding sidecar for the EEVEE desktop runtime."""

from __future__ import annotations

import base64
import json
import os
import socket
import sys
import threading
import time

import numpy as np


def runtime_setting(primary: str, legacy: str, default: str = "") -> str:
    """Prefer the current contract while accepting existing local installs."""
    return os.environ.get(primary, os.environ.get(legacy, default))


MODEL = runtime_setting(
    "EEVEE_VERIFY_MODEL",
    "FRIDAY_VERIFY_MODEL",
    os.path.join(
        os.path.dirname(os.path.abspath(__file__)),
        "models",
        "wespeaker_en_voxceleb_resnet34_LM.onnx",
    ),
)
SOCKET_PATH = runtime_setting("EEVEE_VERIFY_SOCKET", "FRIDAY_VERIFY_SOCKET")
SECRET = runtime_setting("EEVEE_VERIFY_SECRET", "FRIDAY_VERIFY_SECRET")
READY_FILE = runtime_setting(
    "EEVEE_VERIFY_READY_FILE", "FRIDAY_VERIFY_READY_FILE"
)
DEADLINE_SECONDS = float(
    runtime_setting("EEVEE_VERIFY_DEADLINE", "FRIDAY_VERIFY_DEADLINE", "2.0")
)
MAX_SECONDS = float(
    runtime_setting("EEVEE_VERIFY_MAX_SECONDS", "FRIDAY_VERIFY_MAX_SECONDS", "8.0")
)
MIN_SECONDS = float(
    runtime_setting("EEVEE_VERIFY_MIN_SECONDS", "FRIDAY_VERIFY_MIN_SECONDS", "0.35")
)
MAX_REQUEST_BYTES = 8 * 24_000 * 2 * 2 + 16_384
PARENT_PID = int(runtime_setting("EEVEE_VERIFY_PARENT_PID", "FRIDAY_VERIFY_PARENT_PID", "0") or 0)


def load_extractor():
    import sherpa_onnx

    config = sherpa_onnx.SpeakerEmbeddingExtractorConfig(
        model=MODEL, num_threads=1, provider="cpu"
    )
    return sherpa_onnx.SpeakerEmbeddingExtractor(config)


def embed(extractor, pcm: np.ndarray, rate: int) -> list[float]:
    """Return one normalized embedding using the audio's true sample rate."""
    stream = extractor.create_stream()
    stream.accept_waveform(rate, pcm)
    stream.input_finished()
    vector = np.asarray(extractor.compute(stream), dtype=np.float64)
    norm = float(np.linalg.norm(vector))
    if norm == 0.0:
        raise ValueError("degenerate embedding")
    return (vector / norm).tolist()


def handle(extractor, request: dict) -> dict:
    operation = str(request.get("op") or "embed")
    if operation == "ping":
        return {"status": "ok", "ready": True, "model": os.path.basename(MODEL)}
    if operation != "embed":
        return {"status": "error", "error": f"unknown op {operation!r}"}

    rate = int(request.get("rate") or 0)
    if rate <= 0 or rate > 192_000:
        return {"status": "error", "error": "valid rate is required"}
    raw = base64.b64decode(str(request.get("pcm_b64") or ""), validate=True)
    if not raw or len(raw) % 2:
        return {"status": "error", "error": "valid PCM16 audio is required"}

    pcm = np.frombuffer(raw, dtype="<i2").astype(np.float32) / 32768.0
    seconds = pcm.size / rate
    if seconds < MIN_SECONDS:
        return {"status": "too_short", "seconds": round(seconds, 3)}
    if seconds > MAX_SECONDS:
        pcm = pcm[-int(MAX_SECONDS * rate) :]
        seconds = pcm.size / rate

    started = time.perf_counter()
    embedding = embed(extractor, pcm, rate)
    return {
        "status": "ok",
        "embedding": embedding,
        "seconds": round(seconds, 3),
        "ms": round((time.perf_counter() - started) * 1000),
    }


def respond(extractor, connection: socket.socket) -> None:
    try:
        connection.settimeout(DEADLINE_SECONDS * 2)
        payload = bytearray()
        while not payload.endswith(b"\n"):
            chunk = connection.recv(65_536)
            if not chunk:
                break
            payload.extend(chunk)
            if len(payload) > MAX_REQUEST_BYTES:
                raise ValueError("request exceeds the verifier input bound")
        if not payload.strip():
            return
        request = json.loads(payload.decode("utf-8"))
        if not isinstance(request, dict):
            raise ValueError("request must be one JSON object")
        if SECRET and request.get("secret") != SECRET:
            reply = {"status": "error", "error": "unauthorized"}
        else:
            reply = handle(extractor, request)
        connection.sendall((json.dumps(reply, separators=(",", ":")) + "\n").encode())
    except Exception as error:  # noqa: BLE001 - process boundary must fail silent
        try:
            connection.sendall(
                (json.dumps({"status": "error", "error": str(error)}) + "\n").encode()
            )
        except OSError:
            pass
    finally:
        connection.close()


def exit_when_orphaned() -> None:
    while True:
        # A frozen one-file binary keeps a packaging wrapper between this
        # server and the desktop process. Watching getppid() alone therefore
        # watches that wrapper, and the two processes can keep each other alive
        # after E.E.V.E.E. exits. The launcher supplies the actual desktop PID.
        owner_is_gone = False
        if PARENT_PID > 0:
            try:
                os.kill(PARENT_PID, 0)
            except ProcessLookupError:
                owner_is_gone = True
            except PermissionError:
                pass
        elif os.getppid() == 1:
            owner_is_gone = True
        if owner_is_gone:
            os._exit(0)
        time.sleep(1)


def main() -> int:
    if not SOCKET_PATH:
        print("EEVEE_VERIFY_SOCKET is required", file=sys.stderr)
        return 2
    if not os.path.isfile(MODEL):
        print(f"model missing: {MODEL}", file=sys.stderr)
        return 2

    extractor = load_extractor()
    try:
        os.unlink(SOCKET_PATH)
    except FileNotFoundError:
        pass
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server.bind(SOCKET_PATH)
    os.chmod(SOCKET_PATH, 0o600)
    server.listen(8)

    if READY_FILE:
        with open(READY_FILE, "w", encoding="utf-8") as ready:
            ready.write(str(os.getpid()))
    threading.Thread(target=exit_when_orphaned, daemon=True).start()

    try:
        while True:
            connection, _ = server.accept()
            threading.Thread(
                target=respond, args=(extractor, connection), daemon=True
            ).start()
    except KeyboardInterrupt:
        pass
    finally:
        server.close()
        try:
            os.unlink(SOCKET_PATH)
        except FileNotFoundError:
            pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
