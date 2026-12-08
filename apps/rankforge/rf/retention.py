"""Explainable retention scoring for candidate ranking moments.

The score is a selection aid, not a claim that a local model can predict a
feed.  Its components make the actual trade-off inspectable in clips.json and
give the editor a firm hook floor before it decides an opening rank.
"""

from __future__ import annotations

import math
import re
from typing import Any, Mapping


_FIELDS = (
    "immediate_visual_hook",
    "quick_comprehension",
    "payoff_speed",
    "emotional_intensity",
    "surprise",
    "creator_recognizability",
    "context_required",
    "dead_time",
)
_HIGH_ENERGY = re.compile(
    r"\b(scream|screams|screamed|reaction|crash|falls?|fell|insane|wild|"
    r"shocks?|panic|laughs?|suddenly|unexpected|caught|slaps?|explodes?)\b",
    re.I,
)
_SURPRISE = re.compile(
    r"\b(suddenly|unexpected|wait|actually|never|caught|reveals?|turns?|"
    r"plot twist|out of nowhere)\b",
    re.I,
)
_CONTEXT_HEAVY = re.compile(
    r"\b(context|explains?|explaining|previous|earlier|inside joke|storytime|"
    r"long setup|conversation)\b",
    re.I,
)


def _number(value: Any) -> float | None:
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _score_0_10(value: Any, fallback: float) -> float:
    number = _number(value)
    if number is None:
        number = fallback
    return round(min(10.0, max(0.0, number)), 2)


def _text(record: Mapping[str, Any]) -> str:
    return " ".join(
        str(record.get(key) or "") for key in ("caption", "moment", "title", "label")
    )


def fallback_signals(record: Mapping[str, Any], topic: str = "") -> dict[str, float]:
    """Derive conservative signals when a transcript judge is unavailable."""

    punch = _number(record.get("punch_offset"))
    if punch is None:
        punch = _number(record.get("peak_seconds"))
    if punch is None:
        punch = 3.0
    clip_seconds = _number(record.get("clip_seconds")) or 12.0
    words = _text(record)
    lower = words.casefold()
    immediate = 10.0 if punch <= 0.75 else max(2.0, 10.0 - (punch - 0.75) * 1.7)
    payoff = 10.0 if punch <= 1.0 else max(1.0, 10.0 - (punch - 1.0) * 1.35)
    clarity = 8.0 if len(words.split()) >= 3 else 5.5
    if "funny moments" in lower or "compilation" in lower:
        clarity -= 2.0
    energy = 5.0 + min(4.0, len(_HIGH_ENERGY.findall(words)) * 1.5)
    surprise = 4.5 + min(4.0, len(_SURPRISE.findall(words)) * 1.75)
    context = 7.0 if _CONTEXT_HEAVY.search(words) else 2.5
    dead_time = min(10.0, max(0.0, (punch - 1.0) * 1.5))
    if clip_seconds > 12:
        dead_time = min(10.0, dead_time + (clip_seconds - 12.0) * 0.35)
    recognizability = 7.0
    topic_tokens = [token for token in re.findall(r"[a-z0-9]+", topic.casefold()) if len(token) > 3]
    if topic_tokens and any(token in lower for token in topic_tokens):
        recognizability = 8.5
    # This is not a generic creator mention: sourcing recorded an actual
    # series/recurring-bit match such as Fanum, Coulda Been Records or Talking
    # Ben.  It deserves a small selection boost because a cold viewer can more
    # quickly understand why the creator is being ranked.
    if record.get("creator_niche_evidence"):
        recognizability = max(recognizability, 9.25)
    return {
        "immediate_visual_hook": immediate,
        "quick_comprehension": clarity,
        "payoff_speed": payoff,
        "emotional_intensity": energy,
        "surprise": surprise,
        "creator_recognizability": recognizability,
        "context_required": context,
        "dead_time": dead_time,
    }


def retention_signals(
    record: Mapping[str, Any],
    topic: str = "",
    judged: Mapping[str, Any] | None = None,
) -> dict[str, float]:
    """Merge a bounded judge assessment with deterministic local fallbacks."""

    fallback = fallback_signals(record, topic)
    supplied = judged if isinstance(judged, Mapping) else record.get("retention_signals")
    if not isinstance(supplied, Mapping):
        supplied = {}
    return {
        field: _score_0_10(supplied.get(field), fallback[field])
        for field in _FIELDS
    }


def retention_score(signals: Mapping[str, Any]) -> float:
    """Score a moment 0–100, explicitly penalising setup and dead time."""

    values = {field: _score_0_10(signals.get(field), 0.0) for field in _FIELDS}
    positive = (
        0.24 * values["immediate_visual_hook"]
        + 0.18 * values["quick_comprehension"]
        + 0.18 * values["payoff_speed"]
        + 0.14 * values["emotional_intensity"]
        + 0.10 * values["surprise"]
        + 0.08 * values["creator_recognizability"]
    )
    penalties = 0.05 * values["context_required"] + 0.03 * values["dead_time"]
    return round(min(100.0, max(0.0, (positive - penalties) * 10.0)), 2)


def attach_retention_score(
    record: dict[str, Any],
    topic: str = "",
    judged: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    signals = retention_signals(record, topic, judged)
    record["retention_signals"] = signals
    record["retention_score"] = retention_score(signals)
    return record


def score_for_sort(record: Mapping[str, Any]) -> tuple[float, float, float]:
    """Highest retention first, then fast payoff and explicit funny curation."""

    signals = retention_signals(record)
    score = _number(record.get("retention_score"))
    if score is None:
        score = retention_score(signals)
    humor = _number(record.get("humor_score")) or 0.0
    return (
        round(score, 2),
        round(signals["immediate_visual_hook"] + signals["payoff_speed"], 2),
        round(humor, 2),
    )
