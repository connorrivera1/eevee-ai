"""Shared conversational quality checks for Presence serving and evaluation."""

from __future__ import annotations

import re
from typing import Any


def normalized_words(value: str) -> set[str]:
    return {
        word
        for word in re.findall(r"[a-z0-9]+", value.lower())
        if word not in {"a", "an", "and", "i", "it", "of", "the", "to", "was", "you"}
    }


def lexical_similarity(left: str, right: str) -> float:
    left_words = normalized_words(left)
    right_words = normalized_words(right)
    if not left_words or not right_words:
        return 0.0
    return len(left_words & right_words) / len(left_words | right_words)


def recent_eevee_replies(turn: dict[str, Any]) -> list[str]:
    replies: list[str] = []
    for item in turn.get("context", []):
        if item.get("kind") != "recent_conversation":
            continue
        for line in str(item.get("content", "")).splitlines():
            if line.startswith("Eevee: "):
                replies.append(line.removeprefix("Eevee: ").strip())
    return replies


def conversational_quality_error(
    response: dict[str, Any], turn: dict[str, Any]
) -> str | None:
    owner = str(turn.get("utterance", "")).lower()
    feedback = any(
        cue in owner
        for cue in (
            "robotic",
            "be honest",
            "actually fix",
            "did it again",
            "stop repeating",
            "status bot",
            "talk to me like",
            "not listening",
            "capability-request",
            "capability request",
            "internal line",
            "system wording",
            "plain english",
            "without the code",
        )
    )
    if not feedback:
        return None
    combined = f"{response.get('speak', '')} {response.get('display', '')}".lower()
    if any(
        marker in combined
        for marker in (
            "audit",
            "regression",
            "validation",
            "owner's request",
            "owner’s request",
            "capability request",
            "meridian.investigate_customer",
        )
    ):
        return "it introduced internal process language"
    if "be honest" in owner and not re.search(r"\b(?:yes|no)\b", combined):
        return "it did not answer yes or no"
    replies = recent_eevee_replies(turn)
    recent_context = " ".join(
        str(item.get("content", "")) for item in turn.get("context", [])
    ).lower()
    subject_sensitive = (
        "actually fix" in owner
        or "capability-request" in owner
        or "capability request" in owner
        or "internal line" in owner
        or "plain english" in owner
    )
    if subject_sensitive and "meridian" in recent_context and "meridian" not in combined:
        return "it dropped the Meridian subject from the follow-up"
    for prior in replies[-3:]:
        similarity = max(
            lexical_similarity(str(response.get("speak", "")), prior),
            lexical_similarity(str(response.get("display", "")), prior),
        )
        if similarity > 0.58:
            return "it repeated a recent Eevee reply"
    return None


def quality_correction_instruction(error: str) -> str:
    return (
        "That answer failed the conversational quality gate: "
        f"{error}. Answer the latest utterance directly with different wording. "
        "Do not copy a prior Eevee sentence, quote internal identifiers, or introduce "
        "a process absent from the recent conversation. If the recent conversation is "
        "about Meridian, preserve that subject by name. Explain leaked jargon only as "
        "internal wording without repeating the jargon. Return only the JSON object."
    )
