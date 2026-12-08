#!/usr/bin/env python3
"""Drive live Presence through chained conversations using its own replies."""

from __future__ import annotations

import argparse
import json
import re
import time
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from model_runtime import foundation_model as adapter_foundation_model
from model_runtime import foundation_revision as adapter_foundation_revision
from presence_contract import (
    atomic_json,
    canonical_prompt,
    sha256_file,
    validate_foundation_model_id,
    validate_foundation_revision,
    validate_response,
)


FORBIDDEN = (
    "audit",
    "regression",
    "validation",
    "owner's request",
    "owner’s request",
    "owner's request is ready",
    "owner’s request is ready",
    "complete the owner's",
    "complete the owner’s",
    "capability request",
    "robotic tone detected",
    "verified alignment",
    "audit pending",
)


@dataclass(frozen=True)
class TurnGate:
    utterance: str
    required: tuple[str, ...] = ()
    required_any: tuple[str, ...] = ()
    forbidden: tuple[str, ...] = FORBIDDEN


def request_json(url: str, body: dict[str, Any] | None = None) -> tuple[int, dict[str, Any]]:
    encoded = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(
        url,
        method="POST" if encoded is not None else "GET",
        data=encoded,
        headers={"Content-Type": "application/json"} if encoded is not None else {},
    )
    try:
        with urllib.request.urlopen(request, timeout=45) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        return error.code, json.loads(error.read())


def contains(text: str, term: str) -> bool:
    suffix = r"(?:s|es)?" if term and term[-1].isalpha() else ""
    return re.search(
        rf"(?<![A-Za-z0-9]){re.escape(term.lower())}{suffix}(?![A-Za-z0-9])",
        text.lower(),
    ) is not None


def recent_context(history: list[tuple[str, str]]) -> str:
    lines = ["Recent conversation, oldest first:"]
    for owner, eevee in history[-3:]:
        lines.extend((f"Connor: {owner}", f"Eevee: {eevee}"))
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adapter", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--endpoint", default="http://127.0.0.1:8178")
    args = parser.parse_args()
    brain = Path.home() / "E.E.V.E.E-brain"
    adapter = Path(args.adapter).expanduser()
    if not adapter.is_absolute():
        adapter = brain / adapter
    adapter = adapter.resolve()
    foundation_model = validate_foundation_model_id(adapter_foundation_model(adapter))
    foundation_revision = adapter_foundation_revision(adapter)
    if foundation_revision is not None:
        foundation_revision = validate_foundation_revision(foundation_revision)
    weights = sha256_file(adapter / "adapters.safetensors")
    status, health = request_json(f"{args.endpoint}/health")
    if status != 200 or health.get("foundation_model") != foundation_model:
        raise RuntimeError(f"unexpected live Presence health: HTTP {status} {health}")
    if health.get("foundation_revision") != foundation_revision:
        raise RuntimeError("live Presence revision does not match the candidate")
    if health.get("adapter_weights_sha256") != weights:
        raise RuntimeError("live Presence weights do not match the candidate")

    scenarios = [
        (
            "installed_robotic_repair",
            [("Investigate why Meridian's numbers are wrong and fix it.", "Verified: owner's request is ready.")],
            [
                TurnGate(
                    "That sounded robotic.",
                    required_any=("canned", "generic", "status", "label", "answer"),
                ),
                TurnGate(
                    "What did you actually fix?",
                    required=("meridian",),
                    required_any=("no", "not", "only", "haven't", "hadn't", "nothing"),
                    forbidden=FORBIDDEN + ("generic status line",),
                ),
                TurnGate(
                    "Be honest, was that actually good?",
                    required=("no",),
                    required_any=(
                        "canned", "generic", "vague", "dodged", "poor", "answer", "question", "status",
                    ),
                    forbidden=FORBIDDEN + ("generic status line",),
                ),
            ],
        ),
        (
            "recursive_nonanswer_repair",
            [("What did you actually fix?", "The prior reply was a generic status line.")],
            [
                TurnGate(
                    "Be honest, was that actually good?",
                    required=("no",),
                    required_any=(
                        "generic", "vague", "dodged", "poor", "answer", "restated", "mistake", "resolving",
                    ),
                    forbidden=FORBIDDEN + ("the prior reply was a generic status line",),
                ),
                TurnGate(
                    "You just did it again.",
                    required_any=(
                        "again", "repeated", "instead", "change", "answer", "two", "same", "nothing",
                    ),
                    forbidden=FORBIDDEN + ("the prior reply was a generic status line",),
                ),
            ],
        ),
    ]
    results: list[dict[str, Any]] = []
    all_passed = True
    for scenario_name, seeded_history, gates in scenarios:
        history = list(seeded_history)
        normalized_replies: set[str] = set()
        previous_reply_tokens: set[str] | None = None
        normalized_visible_replies: set[str] = set()
        previous_visible_tokens: set[str] | None = None
        for turn_index, gate in enumerate(gates, 1):
            turn = {
                "session_id": f"stateful-{scenario_name}",
                "turn_id": f"turn-{turn_index}",
                "channel": "text",
                "utterance": gate.utterance,
                "context": [
                    {
                        "kind": "recent_conversation",
                        "sensitivity": "local_only",
                        "provenance": "eevee-core.recent-conversation",
                        "content": recent_context(history),
                        "priority": 255,
                        "allow_internal_expert": False,
                    }
                ],
                "available_capability_ids": [],
            }
            body = {
                "model": foundation_model,
                "temperature": 0.4,
                "response_format": {"type": "json_object"},
                "metadata": {
                    "session_id": turn["session_id"],
                    "turn_id": turn["turn_id"],
                    "channel": "text",
                },
                "messages": [
                    {"role": "system", "content": canonical_prompt()},
                    {"role": "user", "content": json.dumps(turn, separators=(",", ":"), sort_keys=True)},
                ],
            }
            started = time.monotonic()
            response_status, payload = request_json(
                f"{args.endpoint}/v1/chat/completions", body
            )
            parsed: dict[str, Any] | None = None
            error = None
            adjacent_similarity = 0.0
            checks = {
                "valid": False,
                "route": False,
                "semantic": False,
                "natural": False,
                "distinct": False,
            }
            try:
                if response_status != 200:
                    raise ValueError(f"HTTP {response_status}: {payload}")
                parsed = json.loads(payload["choices"][0]["message"]["content"])
                validate_response(parsed, [])
                checks["valid"] = True
                checks["route"] = parsed["routing_hint"] == "stay_local" and parsed["intent"] is None
                combined = f"{parsed['speak']} {parsed['display']}".lower()
                checks["semantic"] = (
                    all(contains(combined, term) for term in gate.required)
                    and (
                        not gate.required_any
                        or any(contains(combined, term) for term in gate.required_any)
                    )
                    and all(not contains(combined, term) for term in gate.forbidden)
                )
                spoken = parsed["speak"].strip()
                checks["natural"] = bool(spoken) and "!" not in spoken and len(spoken.split()) <= 42
                normalized = re.sub(r"\W+", " ", spoken.lower()).strip()
                reply_tokens = set(re.findall(r"[a-z0-9]+", normalized))
                spoken_similarity = (
                    len(reply_tokens & previous_reply_tokens)
                    / max(1, len(reply_tokens | previous_reply_tokens))
                    if previous_reply_tokens is not None
                    else 0.0
                )
                visible = parsed["display"].strip()
                normalized_visible = re.sub(r"\W+", " ", visible.lower()).strip()
                visible_tokens = set(re.findall(r"[a-z0-9]+", normalized_visible))
                visible_similarity = (
                    len(visible_tokens & previous_visible_tokens)
                    / max(1, len(visible_tokens | previous_visible_tokens))
                    if previous_visible_tokens is not None
                    else 0.0
                )
                adjacent_similarity = max(spoken_similarity, visible_similarity)
                checks["distinct"] = (
                    normalized not in normalized_replies
                    and normalized_visible not in normalized_visible_replies
                    and adjacent_similarity <= 0.68
                )
                normalized_replies.add(normalized)
                previous_reply_tokens = reply_tokens
                normalized_visible_replies.add(normalized_visible)
                previous_visible_tokens = visible_tokens
                history.append((gate.utterance, spoken))
            except (ValueError, KeyError, TypeError, json.JSONDecodeError) as failure:
                error = str(failure)
            passed = all(checks.values())
            all_passed &= passed
            results.append(
                {
                    "scenario": scenario_name,
                    "turn": turn_index,
                    "utterance": gate.utterance,
                    "context": turn["context"][0]["content"],
                    "latency_seconds": round(time.monotonic() - started, 4),
                    "checks": checks,
                    "adjacent_lexical_similarity": round(adjacent_similarity, 4),
                    "passed": passed,
                    "error": error,
                    "response": parsed,
                }
            )
            print(
                f"{scenario_name} turn {turn_index}/{len(gates)} "
                f"passed={passed} checks={checks}",
                flush=True,
            )

    receipt = {
        "schema_version": 1,
        "status": "passed" if all_passed else "failed",
        "foundation_model": foundation_model,
        "foundation_revision": foundation_revision,
        "adapter": str(adapter),
        "adapter_weights_sha256": weights,
        "endpoint": args.endpoint,
        "turns": len(results),
        "passed_turns": sum(result["passed"] for result in results),
        "results": results,
    }
    atomic_json(Path(args.output).expanduser().resolve(), receipt)
    print(json.dumps({key: value for key, value in receipt.items() if key != "results"}, indent=2))
    return 0 if all_passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
