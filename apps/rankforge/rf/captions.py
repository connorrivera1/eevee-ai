"""Per-rank captions — the punchy one-liners that keep viewers watching.

Source of truth is labels.json in the project directory (written by
Friday's video-editor agent, which reads the clip titles and writes genuinely
funny lines):

    {"1": {"label": "R.I.P ankles 😵", "caption": "GRAVITY WON AGAIN 💀"}, ...}

When labels.json is absent (plain CLI runs), captions come from a curated
meme bank — themed by topic keywords, seeded by the slug so a video's
captions are stable across re-edits and never repeat within one video.
"""

from __future__ import annotations

import json
import random
from pathlib import Path

from .util import log

GENERIC = [
    "NEVER SAW IT COMING 💀",
    "WAIT FOR IT 😭",
    "NO WAY 😱",
    "THE TIMING 💀",
    "BRO IS DONE 😂",
    "INSTANT REGRET 🤣",
    "CAUGHT IN 4K 📸",
    "THE REACTION 😭",
    "WHY THO 😂",
    "PHYSICS SAID NO 🤯",
    "THAT HURT 😬",
    "ZERO HESITATION 💀",
]

THEMED: dict[tuple[str, ...], list[str]] = {
    ("prank",): [
        "TRUST = DELETED 💀",
        "FRIENDSHIP ENDED 😂",
        "REVENGE LOADING 😈",
        "HE FELL FOR IT 😭",
    ],
    ("fail", "parkour"): [
        "R.I.P ANKLES 💀",
        "GRAVITY WON 😂",
        "SPEEDRUN TO THE ER 🚑",
        "SKILL ISSUE 😬",
    ],
    ("soccer", "futbol", "football"): [
        "VAR NEEDED 💀",
        "RED CARD TO GRAVITY 🟥",
        "KEEPER.EXE STOPPED 💀",
        "TOP CORNER OF SHAME 😭",
        "RONALDO COULD NEVER 😂",
        "OSCAR-WORTHY DIVE 🎭",
    ],
    ("scare", "scary", "horror"): [
        "SOUL LEFT BODY 👻",
        "HE SCREAMED FIRST 😭",
    ],
}


def _clean(text: str, limit: int) -> str:
    cleaned = "".join(c for c in str(text) if c.isprintable() and c not in "<>")
    cleaned = " ".join(cleaned.split())
    return cleaned[:limit].strip()


def _bank_for(topic: str) -> list[str]:
    lowered = topic.lower()
    pool: list[str] = []
    for keywords, lines in THEMED.items():
        if any(k in lowered for k in keywords):
            pool.extend(lines)
    pool.extend(GENERIC)
    return pool


def captions_for(project: dict, project_dir: Path,
                 count: int) -> dict[int, dict]:
    """Per-rank {label?, caption} — labels.json first, meme bank fallback."""
    overrides: dict[int, dict] = {}
    labels_file = project_dir / "labels.json"
    if labels_file.exists():
        try:
            raw = json.loads(labels_file.read_text())
            for key, value in raw.items():
                rank = int(key)
                if 1 <= rank <= count and isinstance(value, dict):
                    entry = {}
                    if value.get("label"):
                        entry["label"] = _clean(value["label"], 26)
                    if value.get("caption"):
                        entry["caption"] = _clean(value["caption"], 28)
                    overrides[rank] = entry
            log(f"using {len(overrides)} caption(s) from labels.json")
        except (json.JSONDecodeError, ValueError, OSError) as error:
            log(f"ignoring malformed labels.json ({error})")

    pool = _bank_for(project["topic"])
    rng = random.Random(project["slug"])
    rng.shuffle(pool)
    result: dict[int, dict] = {}
    next_pick = 0
    for rank in range(1, count + 1):
        entry = dict(overrides.get(rank, {}))
        if not entry.get("caption"):
            entry["caption"] = pool[next_pick % len(pool)]
            next_pick += 1
        result[rank] = entry
    return result
