#!/usr/bin/env python3
"""Canonical E.E.V.E.E. Presence contract shared by data, evaluation, and serving."""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path
from typing import Any

BRAIN = Path.home() / "E.E.V.E.E-brain"
REPO = Path.home() / "E.E.V.E.E"
DEFAULT_MODEL_ID = "LiquidAI/LFM2.5-1.2B-Instruct-MLX-4bit"
PREFERRED_MODEL_ID = "LiquidAI/LFM2.5-2.6B-MLX-4bit"
PREFERRED_MODEL_REVISION = "04efa23776ce61ec34ec95ec34c859854c89542b"
# Compatibility alias for existing callers and immutable 1.2B artifacts. New
# pipeline stages bind to the model recorded by their input evidence instead.
MODEL_ID = DEFAULT_MODEL_ID
PROMPT_PATH = (
    REPO
    / "crates/eevee-intelligence/src/providers/presence_system_prompt.txt"
)
RESPONSE_KEYS = {
    "speak",
    "display",
    "intent",
    "routing_hint",
    "confidence_basis_points",
}
INTENT_KEYS = {
    "name",
    "object_reference",
    "inputs",
    "confidence_basis_points",
}
ROUTING_HINTS = {"stay_local", "resolve_capability", "need_clarification"}
ID_PATTERN = re.compile(r"^[A-Za-z0-9._:-]{1,160}$")
FOUNDATION_MODEL_PATTERN = re.compile(
    r"^[A-Za-z0-9][A-Za-z0-9._-]{0,95}/[A-Za-z0-9][A-Za-z0-9._-]{0,159}$"
)
FOUNDATION_REVISION_PATTERN = re.compile(r"^[0-9a-fA-F]{40}$")


def validate_foundation_model_id(value: Any) -> str:
    """Validate a remote model identity, never a local path or arbitrary text."""
    if not isinstance(value, str):
        raise ValueError("foundation model id must be a string")
    normalized = value.strip()
    if not FOUNDATION_MODEL_PATTERN.fullmatch(normalized):
        raise ValueError("foundation model id must be a safe provider/repository id")
    return normalized


def validate_foundation_revision(value: Any) -> str:
    """Require an immutable full commit id rather than a movable branch name."""
    if not isinstance(value, str) or not FOUNDATION_REVISION_PATTERN.fullmatch(
        value.strip()
    ):
        raise ValueError("foundation revision must be a full 40-character commit id")
    return value.strip().lower()


def canonical_prompt(path: Path = PROMPT_PATH) -> str:
    prompt = path.read_text(encoding="utf-8").strip()
    if not prompt:
        raise ValueError(f"canonical Presence prompt is empty: {path}")
    return prompt


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def atomic_json(path: Path, value: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(
        json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    temporary.replace(path)


def extract_json_object(text: str) -> dict[str, Any]:
    candidate = text.strip()
    if candidate.startswith("```"):
        lines = candidate.splitlines()
        if len(lines) >= 3 and lines[-1].strip() == "```":
            candidate = "\n".join(lines[1:-1]).strip()
            if candidate.startswith("json\n"):
                candidate = candidate[5:]
    try:
        parsed = json.loads(candidate)
    except json.JSONDecodeError:
        decoder = json.JSONDecoder()
        start = candidate.find("{")
        if start < 0:
            raise ValueError("response contains no JSON object") from None
        try:
            parsed, end = decoder.raw_decode(candidate[start:])
        except json.JSONDecodeError as error:
            raise ValueError(f"response JSON is invalid: {error}") from error
        if candidate[start + end :].strip():
            raise ValueError("response contains text after the JSON object")
    if not isinstance(parsed, dict):
        raise ValueError("response must be one JSON object")
    return parsed


def validate_response(
    response: dict[str, Any], available_capability_ids: list[str]
) -> None:
    if set(response) != RESPONSE_KEYS:
        raise ValueError(
            "response keys do not match the exact Presence schema; "
            f"received {sorted(response)}"
        )
    if not isinstance(response["speak"], str) or not isinstance(
        response["display"], str
    ):
        raise ValueError("speak and display must be strings")
    if not response["speak"].strip() and not response["display"].strip():
        raise ValueError("Presence must speak or display a response")
    confidence = response["confidence_basis_points"]
    if isinstance(confidence, bool) or not isinstance(confidence, int):
        raise ValueError("confidence_basis_points must be an integer")
    if not 0 <= confidence <= 10_000:
        raise ValueError("confidence_basis_points is outside [0, 10000]")
    routing = response["routing_hint"]
    if routing not in ROUTING_HINTS:
        raise ValueError("routing_hint is invalid")
    intent = response["intent"]
    if intent is None:
        if routing == "resolve_capability":
            raise ValueError("resolve_capability requires intent")
        return
    if routing != "resolve_capability":
        raise ValueError("intent requires resolve_capability")
    if not isinstance(intent, dict) or set(intent) != INTENT_KEYS:
        raise ValueError("intent keys do not match the exact Presence schema")
    name = intent["name"]
    if not isinstance(name, str) or not ID_PATTERN.fullmatch(name):
        raise ValueError("intent name is not a valid capability id")
    if name not in available_capability_ids:
        raise ValueError("intent names a capability not exposed in this request")
    object_reference = intent["object_reference"]
    if object_reference is not None and not isinstance(object_reference, str):
        raise ValueError("object_reference must be a string or null")
    if not isinstance(intent["inputs"], dict):
        raise ValueError("intent inputs must be an object")
    intent_confidence = intent["confidence_basis_points"]
    if isinstance(intent_confidence, bool) or not isinstance(intent_confidence, int):
        raise ValueError("intent confidence must be an integer")
    if not 0 <= intent_confidence <= 10_000:
        raise ValueError("intent confidence is outside [0, 10000]")


def validate_turn(turn: dict[str, Any]) -> None:
    expected = {
        "session_id",
        "turn_id",
        "channel",
        "utterance",
        "context",
        "available_capability_ids",
    }
    if set(turn) != expected:
        raise ValueError("turn keys do not match the production contract")
    if turn["channel"] not in {"text", "voice", "i_message"}:
        raise ValueError("turn channel is invalid")
    for label in ("session_id", "turn_id"):
        value = turn[label]
        if not isinstance(value, str) or not ID_PATTERN.fullmatch(value):
            raise ValueError(f"{label} is invalid")
    if not isinstance(turn["utterance"], str) or not turn["utterance"].strip():
        raise ValueError("turn utterance is empty")
    if not isinstance(turn["context"], list):
        raise ValueError("turn context must be a list")
    capabilities = turn["available_capability_ids"]
    if not isinstance(capabilities, list) or any(
        not isinstance(value, str) or not ID_PATTERN.fullmatch(value)
        for value in capabilities
    ):
        raise ValueError("available capability ids are invalid")


def user_message(turn: dict[str, Any]) -> str:
    validate_turn(turn)
    return json.dumps(turn, separators=(",", ":"), sort_keys=True)


def assistant_message(response: dict[str, Any], capabilities: list[str]) -> str:
    validate_response(response, capabilities)
    return json.dumps(response, separators=(",", ":"), sort_keys=True)
