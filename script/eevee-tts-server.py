#!/usr/bin/env python3
"""Eevee's local voice: a resident Kokoro TTS server.

Why a server rather than a CLI
------------------------------
The same law the STT side already paid to learn: `whisper-cli` re-read its
model on every call and took 7.7s for a clip the resident server does in
58ms. Kokoro's ONNX graph takes about a second to load; a per-call process
would spend that second before every sentence Eevee speaks. Loaded once and
kept resident, synthesis of a short sentence is a few hundred milliseconds
on this machine's CPU — under the bar the phrase pipeline needs.

Why Kokoro
----------
Evaluated for Phase 10 (local TTS, EEVEE_REBUILD_PLAN.md): kokoro-onnx is
82M parameters, runs well on Apple Silicon CPU, and its default voices are
natural enough to ship tonight. F5-TTS / XTTS clone a specific voice better
but are 5-20x slower to first audio and miss the latency bar. When voice
samples of her ElevenLabs voice are exported, cloning can be revisited; the
HTTP contract here stays the same, so only this file would change.

Protocol
--------
    GET  /health          -> {"ok": true, "voice": ..., "model": ...}
    POST /tts             body {"text": "...", "voice"?: ..., "speed"?: 1.0}
                          -> audio/wav (mono, 24 kHz, 16-bit PCM)

Bound to loopback only. Nothing leaves the machine.

Files (all under ~/Library/Application Support/com.eevee.desktop/tts/):
    venv/                 python 3.12 + kokoro-onnx + soundfile
    kokoro-v1.0.onnx      the model (310MB)
    voices-v1.0.bin       voice embeddings
    server.log            stdout/stderr when launched by tts-serverctl
"""

from __future__ import annotations

import io
import json
import os
import socketserver
import sys
import time
from http.server import BaseHTTPRequestHandler

PORT = int(os.environ.get("EEVEE_TTS_PORT", "8179"))
# af_heart is Kokoro's strongest American-female voice — the closest default
# register to her ElevenLabs voice until real samples exist to clone from.
DEFAULT_VOICE = os.environ.get("EEVEE_TTS_VOICE", "af_heart")
DEFAULT_SPEED = float(os.environ.get("EEVEE_TTS_SPEED", "1.0"))
MAX_TEXT_CHARS = 4_000

APP_SUPPORT = os.path.expanduser("~/Library/Application Support/com.eevee.desktop/tts")
MODEL_PATH = os.environ.get("EEVEE_TTS_MODEL", os.path.join(APP_SUPPORT, "kokoro-v1.0.onnx"))
VOICES_PATH = os.environ.get("EEVEE_TTS_VOICES", os.path.join(APP_SUPPORT, "voices-v1.0.bin"))


def load_engine():
    from kokoro_onnx import Kokoro

    started = time.monotonic()
    engine = Kokoro(MODEL_PATH, VOICES_PATH)
    sys.stderr.write(f"kokoro resident in {time.monotonic() - started:.2f}s\n")
    return engine


ENGINE = load_engine()


def synthesize_wav(text: str, voice: str, speed: float) -> bytes:
    import soundfile as sf

    samples, sample_rate = ENGINE.create(text, voice=voice, speed=speed, lang="en-us")
    buffer = io.BytesIO()
    sf.write(buffer, samples, sample_rate, format="WAV", subtype="PCM_16")
    return buffer.getvalue()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):  # quiet: one line per request is noise
        pass

    def _json(self, status: int, payload: dict) -> None:
        body = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/health":
            self._json(200, {"ok": True, "voice": DEFAULT_VOICE, "model": os.path.basename(MODEL_PATH)})
        else:
            self._json(404, {"error": "unknown path"})

    def do_POST(self):
        if self.path != "/tts":
            self._json(404, {"error": "unknown path"})
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
            request = json.loads(self.rfile.read(length) or b"{}")
            text = str(request.get("text", "")).strip()
            if not text:
                self._json(400, {"error": "text is required"})
                return
            if len(text) > MAX_TEXT_CHARS:
                self._json(400, {"error": f"text exceeds {MAX_TEXT_CHARS} characters"})
                return
            voice = str(request.get("voice") or DEFAULT_VOICE)
            speed = float(request.get("speed") or DEFAULT_SPEED)
            started = time.monotonic()
            wav = synthesize_wav(text, voice, speed)
            elapsed = time.monotonic() - started
            sys.stderr.write(f"tts {len(text)} chars -> {len(wav)} bytes in {elapsed * 1000:.0f}ms\n")
            self.send_response(200)
            self.send_header("Content-Type", "audio/wav")
            self.send_header("Content-Length", str(len(wav)))
            # The Tauri webview fetches from a tauri:// origin; without this
            # the browser drops the response on the floor after the server has
            # already paid for the synthesis.
            self.send_header("Access-Control-Allow-Origin", "*")
            self.end_headers()
            self.wfile.write(wav)
        except Exception as error:  # noqa: BLE001 — one bad request must not kill the voice
            sys.stderr.write(f"tts error: {error}\n")
            try:
                self._json(500, {"error": str(error)})
            except Exception:
                pass

    def do_OPTIONS(self):
        self.send_response(204)
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Methods", "POST, GET, OPTIONS")
        self.send_header("Access-Control-Allow-Headers", "Content-Type")
        self.send_header("Content-Length", "0")
        self.end_headers()


class ThreadingServer(socketserver.ThreadingMixIn, socketserver.TCPServer):
    daemon_threads = True
    allow_reuse_address = True


def main() -> None:
    # Warm the graph so the first real sentence does not pay compile cost.
    synthesize_wav("Ready.", DEFAULT_VOICE, DEFAULT_SPEED)
    server = ThreadingServer(("127.0.0.1", PORT), Handler)
    sys.stderr.write(f"eevee-tts listening on 127.0.0.1:{PORT}\n")
    server.serve_forever()


if __name__ == "__main__":
    main()
