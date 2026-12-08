#!/usr/bin/env python3
"""Prove the resident local TTS actually synthesizes speech, with numbers.

Asks the helper on 127.0.0.1:8179 for a sentence and verifies the WAV
programmatically — duration, sample rate, non-silence — because the agent
that built this cannot listen. Prints the latency so the Phase 10 bar
(first audio under ~1.5s for a short sentence) is checked, not asserted.

    python3 script/verify_local_tts.py

Exit 0 means: server up, real audio, under the bar.
"""

import io
import json
import struct
import sys
import time
import urllib.request

BASE = "http://127.0.0.1:8179"
SENTENCE = "Good evening. Local speech is resident, private, and free."
LATENCY_BAR_SECONDS = 1.5


def main() -> int:
    with urllib.request.urlopen(f"{BASE}/health", timeout=5) as response:
        health = json.load(response)
    print(f"health: {health}")

    request = urllib.request.Request(
        f"{BASE}/tts",
        data=json.dumps({"text": SENTENCE}).encode(),
        headers={"Content-Type": "application/json"},
    )
    started = time.monotonic()
    with urllib.request.urlopen(request, timeout=30) as response:
        wav = response.read()
    elapsed = time.monotonic() - started

    import wave

    reader = wave.open(io.BytesIO(wav))
    frames = reader.getnframes()
    rate = reader.getframerate()
    duration = frames / rate
    samples = struct.unpack(f"<{frames * reader.getnchannels()}h", reader.readframes(frames))
    peak = max(abs(sample) for sample in samples) / 32768

    print(f"synthesis: {elapsed:.2f}s for {duration:.2f}s of audio "
          f"({rate}Hz, {reader.getnchannels()}ch, peak {peak:.2f})")

    failures = []
    if rate != 24_000:
        failures.append(f"expected 24000Hz, got {rate}")
    if duration < 1.0:
        failures.append(f"suspiciously short audio ({duration:.2f}s) for a full sentence")
    if peak < 0.05:
        failures.append(f"audio is near-silent (peak {peak:.2f})")
    if elapsed > LATENCY_BAR_SECONDS:
        failures.append(f"latency {elapsed:.2f}s is over the {LATENCY_BAR_SECONDS}s bar")

    if failures:
        for failure in failures:
            print(f"FAIL: {failure}", file=sys.stderr)
        return 1
    print("ok: resident local TTS is real speech, under the latency bar")
    return 0


if __name__ == "__main__":
    sys.exit(main())
