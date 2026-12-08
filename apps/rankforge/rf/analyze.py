"""Peak detection: find the funny moment — the laugh, crash, or scream — so
the edit can zoom-punch exactly there.

Absolute loudness is a poor proxy (music beds and crowd noise are loud for
minutes). What reads as "the moment" is a sudden ONSET: a sharp rise in
energy above the local background. We decode audio to 8 kHz mono PCM via
ffmpeg and score each window by how much it jumps over the preceding second.
"""

from __future__ import annotations

import array
import math
import re
import subprocess
from pathlib import Path

from .config import FFMPEG
from .util import log, media_duration

_RATE = 8000
_WIN = int(_RATE * 0.25)     # 0.25 s analysis windows
_LOOKBACK = 4                # windows of local background (1.0 s)
_EDGE_MARGIN = 0.08


def _rms_envelope(samples: array.array) -> list[float]:
    envelope = []
    for start in range(0, len(samples) - _WIN, _WIN):
        total = 0
        for i in range(start, start + _WIN):
            value = samples[i]
            total += value * value
        envelope.append(math.sqrt(total / _WIN))
    return envelope


def find_peak_seconds(path: Path) -> float:
    """Timestamp (seconds) of the strongest audio ONSET, away from the edges.

    Falls back to the clip midpoint when there is no usable audio."""
    duration = media_duration(path)
    midpoint = max(duration / 2.0, 0.0)

    proc = subprocess.run(
        [FFMPEG, "-v", "error", "-i", str(path), "-vn",
         "-ac", "1", "-ar", str(_RATE), "-f", "s16le", "-"],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        check=False,
    )
    raw = proc.stdout
    if proc.returncode != 0 or len(raw) < _WIN * 4:
        log(f"  no usable audio in {path.name}; using midpoint")
        return midpoint

    samples = array.array("h")
    samples.frombytes(raw[: len(raw) - (len(raw) % 2)])
    envelope = _rms_envelope(samples)
    if len(envelope) < _LOOKBACK + 4:
        return midpoint

    lo = max(int(len(envelope) * _EDGE_MARGIN), _LOOKBACK)
    hi = max(int(len(envelope) * (1.0 - _EDGE_MARGIN)), lo + 1)

    best_score = -1.0
    best_index = lo
    for index in range(lo, hi):
        background = envelope[index - _LOOKBACK:index]
        floor = sum(background) / len(background)
        # Onset strength: how far this window jumps above its own lead-in.
        # +1 avoids divide-by-zero on digital silence.
        score = (envelope[index] - floor) / (floor + 1.0)
        # Prefer genuinely loud onsets over quiet ones that merely rise.
        score *= math.log1p(envelope[index])
        if score > best_score:
            best_score = score
            best_index = index

    peak = (best_index + 0.5) * _WIN / _RATE
    return min(max(peak, 0.0), duration or peak)


def leading_silence_seconds(
    path: Path,
    *,
    start: float,
    duration: float,
    maximum: float = 1.2,
) -> float:
    """Return removable leading silence from one planned edit window.

    This is deliberately conservative.  It removes only a silence that starts
    at the beginning of the selected window and is short enough to be a pause,
    not a meaningful quiet visual beat.  Later dead space is handled by the
    bounded post-payoff cut in the editor.
    """

    if duration <= 0 or maximum <= 0:
        return 0.0
    try:
        proc = subprocess.run(
            [
                FFMPEG,
                "-v",
                "info",
                "-ss",
                f"{max(start, 0.0):.3f}",
                "-t",
                f"{duration:.3f}",
                "-i",
                str(path),
                "-vn",
                "-af",
                "silencedetect=noise=-34dB:d=0.18",
                "-f",
                "null",
                "-",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            check=False,
            text=True,
        )
    except OSError:
        return 0.0
    if proc.returncode != 0:
        return 0.0
    match = re.search(
        r"silence_start:\s*([-+0-9.eE]+).*?silence_end:\s*([-+0-9.eE]+)",
        proc.stderr or "",
        re.S,
    )
    if not match:
        return 0.0
    try:
        silence_start, silence_end = (float(value) for value in match.groups())
    except ValueError:
        return 0.0
    if silence_start > 0.12 or silence_end <= 0:
        return 0.0
    return round(min(maximum, silence_end), 3)


def pre_payoff_silence_cut(
    path: Path,
    *,
    start: float,
    duration: float,
    punch_at: float,
    maximum: float = 0.9,
) -> tuple[float, float] | None:
    """Find one removable internal pause before a known punchline.

    The cut is deliberately limited to a short, audio-silent span before the
    judge/peak-selected payoff.  It never reaches into the payoff or reaction,
    which keeps an automatic jump cut from making a joke unintelligible.
    """

    if duration <= 0 or punch_at <= 0.7 or maximum <= 0:
        return None
    try:
        proc = subprocess.run(
            [
                FFMPEG,
                "-v",
                "info",
                "-ss",
                f"{max(start, 0.0):.3f}",
                "-t",
                f"{duration:.3f}",
                "-i",
                str(path),
                "-vn",
                "-af",
                "silencedetect=noise=-34dB:d=0.22",
                "-f",
                "null",
                "-",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            check=False,
            text=True,
        )
    except OSError:
        return None
    if proc.returncode != 0:
        return None
    pairs = re.findall(
        r"silence_start:\s*([-+0-9.eE]+).*?silence_end:\s*([-+0-9.eE]+)",
        proc.stderr or "",
        re.S,
    )
    for raw_start, raw_end in pairs:
        try:
            silence_start, silence_end = float(raw_start), float(raw_end)
        except ValueError:
            continue
        if (
            silence_start < 0.25
            or silence_end - silence_start < 0.22
            or silence_end > punch_at - 0.18
        ):
            continue
        end = min(silence_end, silence_start + maximum)
        if end - silence_start >= 0.22:
            return round(silence_start, 3), round(end, 3)
    return None
