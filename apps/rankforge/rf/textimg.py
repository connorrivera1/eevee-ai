"""Text-overlay PNGs rendered via macOS CoreText (assets/render_text.js).

This ffmpeg build has no drawtext/libass, so every piece of on-screen text is
rendered to a transparent PNG once (content-hash cached) and composited with
the `overlay` filter."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

from .config import ASSETS_DIR
from .util import die, run

_RENDERER = ASSETS_DIR / "render_text.js"
_CACHE = ASSETS_DIR / "textcache"

Runs = list[tuple[str, str]]  # [(text, "RRGGBB"), ...]

WHITE = "FFFFFF"
RED = "FF3B30"
YELLOW = "FFD60A"
GRAY = "8E8E93"


def render(runs: Runs, *, size: int, stroke: float = 3.0,
           pad: int = 10, spacing: float = 1.35) -> tuple[Path, int, int]:
    """Render text runs to a cached PNG; returns (path, width, height)."""
    _CACHE.mkdir(parents=True, exist_ok=True)
    key = hashlib.sha1(
        json.dumps([runs, size, stroke, pad, spacing]).encode()).hexdigest()[:20]
    png = _CACHE / f"{key}.png"
    meta = _CACHE / f"{key}.json"

    if png.exists() and meta.exists():
        try:
            dims = json.loads(meta.read_text())
            return png, dims["w"], dims["h"]
        except (json.JSONDecodeError, KeyError, OSError):
            pass  # corrupted cache entry — fall through and re-render

    result = run(
        ["osascript", "-l", "JavaScript", str(_RENDERER), str(png),
         str(size), str(stroke), str(pad), json.dumps(runs), str(spacing)],
        capture=True,
    )
    out = result.stdout.decode().strip().split()
    if len(out) != 2 or not png.exists():
        die(f"text renderer failed for {runs!r}: {out}")
    width, height = int(out[0]), int(out[1])
    meta.write_text(json.dumps({"w": width, "h": height}))
    return png, width, height


def header_runs(topic: str) -> Runs:
    """Reference 4-color header, wrapped to two lines:

        Ranking FUNNIEST
        FOOTBALL Moments

    "Ranking" white, hook red, subject yellow, remainder white."""
    words = topic.upper().split()
    runs: Runs = [("RANKING ", WHITE)]
    if words:
        runs.append((words[0], RED))
    if len(words) > 1:
        runs.append(("\n", WHITE))
        runs.append((words[1], YELLOW))
    if len(words) > 2:
        # Break the tail across lines rather than letting it run off the frame.
        #
        # Two lines was fine for "funniest football moments" and wrong for
        # anything longer: the renderer could only shrink the type, and a very
        # long topic shrank past readable and STILL overflowed. Wrapping costs
        # vertical space, which the header has, instead of horizontal, which it
        # does not.
        tail = words[2:]
        line: list[str] = []
        # Roughly the widest that reads comfortably at header size; the caller
        # still measures and shrinks, this just stops it having to shrink far.
        budget = max(len(words[1]), 14)
        for word in tail:
            if line and len(" ".join(line + [word])) > budget:
                runs.append((" " + " ".join(line), WHITE))
                runs.append(("\n", WHITE))
                line = [word]
            else:
                line.append(word)
        if line:
            runs.append((" " + " ".join(line), WHITE))
    return runs
