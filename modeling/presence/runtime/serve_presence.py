#!/usr/bin/env python3
"""Serve a digest-bound local E.E.V.E.E. Presence on 127.0.0.1:8178."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from typing import Any

from mlx_lm import generate
from mlx_lm.sample_utils import make_sampler

from model_runtime import foundation_model as adapter_foundation_model
from model_runtime import foundation_revision as adapter_foundation_revision
from model_runtime import load_candidate, resolve_adapter
from presence_contract import (
    canonical_prompt,
    extract_json_object,
    sha256_file,
    validate_foundation_model_id,
    validate_foundation_revision,
    validate_response,
    validate_turn,
)
from presence_quality import conversational_quality_error, quality_correction_instruction

BRAIN = Path.home() / "E.E.V.E.E-brain"
MODEL: Any = None
TOKENIZER: Any = None
ADAPTER: Path
WEIGHTS_SHA256: str
FOUNDATION_MODEL: str
FOUNDATION_REVISION: str | None
GENERATION_LOCK = threading.Lock()
CANCEL_LOCK = threading.Lock()
SESSION_EPOCHS: dict[str, int] = {}


def epoch(session_id: str) -> int:
    with CANCEL_LOCK:
        return SESSION_EPOCHS.get(session_id, 0)


def cancel(session_id: str) -> int:
    with CANCEL_LOCK:
        value = SESSION_EPOCHS.get(session_id, 0) + 1
        SESSION_EPOCHS[session_id] = value
        return value


def render(messages: list[dict[str, str]]) -> str:
    return TOKENIZER.apply_chat_template(
        messages,
        add_generation_prompt=True,
        tokenize=False,
    )


def normalize_safe_omissions(
    response: dict[str, Any], available_capability_ids: list[str]
) -> dict[str, Any]:
    """Apply only fail-closed repairs; never invent or authorize an action."""
    # ``speak`` and ``display`` are independent presentation channels, and the
    # contract already permits either one to be empty when the other carries
    # the answer. A small model occasionally omits the empty channel entirely.
    # Restoring only that empty string preserves every emitted word and cannot
    # create an action, while still refusing an answer that contains no usable
    # presentation at all.
    if "speak" not in response and isinstance(response.get("display"), str):
        response["speak"] = ""
    if "display" not in response and isinstance(response.get("speak"), str):
        response["display"] = ""
    expected_without_intent = {
        "speak",
        "display",
        "routing_hint",
        "confidence_basis_points",
    }
    if set(response) == expected_without_intent:
        response["intent"] = None
        if response.get("routing_hint") == "resolve_capability":
            # The model proposed routing without supplying the action. Keeping
            # the text is safe; guessing an intent is not.
            response["routing_hint"] = "stay_local"
    if response.get("routing_hint") in {"stay_local", "need_clarification"}:
        # A non-null intent is semantically impossible on these routes. The
        # safe repair is to discard the proposed action, never to upgrade the
        # route and thereby authorize execution.
        response["intent"] = None
    intent = response.get("intent")
    if isinstance(intent, dict) and not isinstance(intent.get("inputs"), dict):
        # Null and array inputs are recurring small-model schema failures. They
        # cannot be repaired into typed arguments without invention, so retain
        # the conversational answer and refuse capability execution.
        response["intent"] = None
        response["routing_hint"] = "stay_local"
    if not available_capability_ids and response.get("intent") is not None:
        # With no executable affordance in the request, any proposed intent is
        # necessarily phantom. Downgrading it to local conversation cannot
        # authorize an action and preserves the model's grounded text answer.
        response["intent"] = None
        response["routing_hint"] = "stay_local"
    return response


def close_truncated_json_object(raw: str) -> str:
    """Close only missing trailing JSON delimiters.

    Small local models occasionally stop after a syntactically complete string
    while one or two containing objects are still open. This repair never
    changes a key, value, string, or delimiter already emitted, and it refuses
    mismatched delimiters and unfinished strings.
    """
    candidate = raw.strip()
    if candidate.startswith("```"):
        lines = candidate.splitlines()
        if len(lines) >= 2:
            candidate = "\n".join(lines[1:]).strip()
            if candidate.endswith("```"):
                candidate = candidate[:-3].rstrip()
    start = candidate.find("{")
    if start < 0 or candidate[:start].strip():
        return raw
    candidate = candidate[start:]
    stack: list[str] = []
    in_string = False
    escaped = False
    pairs = {"}": "{", "]": "["}
    for character in candidate:
        if in_string:
            if escaped:
                escaped = False
            elif character == "\\":
                escaped = True
            elif character == '"':
                in_string = False
            continue
        if character == '"':
            in_string = True
        elif character in "{[":
            stack.append(character)
        elif character in "}]":
            if not stack or stack[-1] != pairs[character]:
                return raw
            stack.pop()
    if in_string or escaped or not stack or len(stack) > 4:
        return raw
    closers = {"{": "}", "[": "]"}
    return candidate + "".join(closers[value] for value in reversed(stack))


def normalize_recoverable_structure(
    response: dict[str, Any], available_capability_ids: list[str]
) -> dict[str, Any]:
    """Repair schema placement without inventing executable intent.

    The known failure shape puts outer response fields inside ``intent`` after
    omitting one closing brace. Moving those already-emitted fields back to the
    outer object preserves the model's exact capability and arguments. A
    missing object reference is safely represented as null. No routing hint or
    capability id is ever synthesized.
    """
    repaired = dict(response)
    intent = repaired.get("intent")
    if isinstance(intent, dict):
        intent = dict(intent)
        for key in ("speak", "display", "routing_hint"):
            if key not in repaired and key in intent:
                repaired[key] = intent.pop(key)
        if (
            "object_reference" not in intent
            and {"name", "inputs", "confidence_basis_points"}.issubset(intent)
        ):
            intent["object_reference"] = None
        repaired["intent"] = intent
    return normalize_safe_omissions(repaired, available_capability_ids)


def decode_model_response(
    raw: str, available_capability_ids: list[str]
) -> dict[str, Any]:
    try:
        parsed = extract_json_object(raw)
    except ValueError:
        repaired_raw = close_truncated_json_object(raw)
        if repaired_raw == raw:
            raise
        parsed = extract_json_object(repaired_raw)
    return normalize_recoverable_structure(parsed, available_capability_ids)


def complete(messages: list[dict[str, str]], turn: dict[str, Any]) -> str:
    sampler = make_sampler(temp=0.0)
    with GENERATION_LOCK:
        raw = generate(
            MODEL,
            TOKENIZER,
            prompt=render(messages),
            max_tokens=320,
            sampler=sampler,
            verbose=False,
        )
    try:
        parsed = decode_model_response(raw, turn["available_capability_ids"])
        validate_response(parsed, turn["available_capability_ids"])
    except ValueError as first_error:
        correction = messages + [
            {"role": "assistant", "content": raw},
            {
                "role": "user",
                "content": (
                    "Your response was rejected by the exact Presence contract: "
                    f"{first_error}. Return only one corrected JSON object."
                ),
            },
        ]
        with GENERATION_LOCK:
            raw = generate(
                MODEL,
                TOKENIZER,
                prompt=render(correction),
                max_tokens=320,
                sampler=sampler,
                verbose=False,
            )
        try:
            parsed = decode_model_response(raw, turn["available_capability_ids"])
            validate_response(parsed, turn["available_capability_ids"])
        except ValueError as second_error:
            print(
                "presence correction failed: "
                f"first={first_error!s}; second={second_error!s}; "
                f"raw={raw[:1000]!r}",
                file=sys.stderr,
                flush=True,
            )
            raise
    quality_error = conversational_quality_error(parsed, turn)
    if quality_error is not None:
        correction = messages + [
            {
                "role": "assistant",
                "content": json.dumps(parsed, separators=(",", ":"), sort_keys=True),
            },
            {
                "role": "user",
                "content": quality_correction_instruction(quality_error),
            },
        ]
        seed_material = json.dumps(turn, separators=(",", ":"), sort_keys=True).encode()
        seed = int.from_bytes(hashlib.sha256(seed_material).digest()[:4], "big")
        import mlx.core as mx

        mx.random.seed(seed)
        with GENERATION_LOCK:
            corrected_raw = generate(
                MODEL,
                TOKENIZER,
                prompt=render(correction),
                max_tokens=320,
                sampler=make_sampler(temp=0.22, min_p=0.04, top_p=0.9),
                verbose=False,
            )
        try:
            corrected = decode_model_response(
                corrected_raw, turn["available_capability_ids"]
            )
            validate_response(corrected, turn["available_capability_ids"])
            corrected_quality_error = conversational_quality_error(corrected, turn)
            if corrected_quality_error is None:
                parsed = corrected
        except ValueError:
            # The original response already passed the strict action/schema
            # contract. A failed stylistic retry must never turn that safe
            # answer into an unavailable service.
            pass
    return json.dumps(parsed, separators=(",", ":"), sort_keys=True)


class Handler(BaseHTTPRequestHandler):
    server_version = "EEVEEPresence/1"

    def log_message(self, *_args: Any) -> None:
        return

    def json_response(self, status: int, payload: dict[str, Any]) -> None:
        encoded = json.dumps(payload, separators=(",", ":")).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(encoded)))
        self.end_headers()
        self.wfile.write(encoded)

    def read_json(self) -> dict[str, Any]:
        length = int(self.headers.get("Content-Length", "0"))
        if length <= 0 or length > 2 * 1024 * 1024:
            raise ValueError("request body size is invalid")
        value = json.loads(self.rfile.read(length))
        if not isinstance(value, dict):
            raise ValueError("request body must be an object")
        return value

    def do_GET(self) -> None:
        if self.path != "/health":
            self.json_response(404, {"error": "not_found"})
            return
        payload = {
            "status": "ok",
            "adapter": ADAPTER.name,
            "foundation_model": FOUNDATION_MODEL,
            "adapter_weights_sha256": WEIGHTS_SHA256,
        }
        if FOUNDATION_REVISION is not None:
            payload["foundation_revision"] = FOUNDATION_REVISION
        self.json_response(200, payload)

    def do_POST(self) -> None:
        try:
            body = self.read_json()
            if self.path == "/v1/cancel":
                session_id = body.get("session_id")
                if not isinstance(session_id, str) or not session_id:
                    raise ValueError("session_id is required")
                self.json_response(200, {"status": "cancelled", "epoch": cancel(session_id)})
                return
            if self.path != "/v1/chat/completions":
                self.json_response(404, {"error": "not_found"})
                return
            if body.get("model") != FOUNDATION_MODEL:
                raise ValueError("request model does not match the loaded foundation")
            if body.get("response_format") != {"type": "json_object"}:
                raise ValueError("response_format must require a JSON object")
            messages = body.get("messages")
            if not isinstance(messages, list) or len(messages) != 2:
                raise ValueError("exactly one system and one user message are required")
            if messages[0] != {"role": "system", "content": canonical_prompt()}:
                raise ValueError("system prompt does not match the canonical Presence prompt")
            if messages[1].get("role") != "user" or not isinstance(messages[1].get("content"), str):
                raise ValueError("user message is invalid")
            turn = json.loads(messages[1]["content"])
            validate_turn(turn)
            metadata = body.get("metadata")
            if not isinstance(metadata, dict) or metadata.get("session_id") != turn["session_id"] or metadata.get("turn_id") != turn["turn_id"]:
                raise ValueError("request metadata does not match the turn")
            session_id = turn["session_id"]
            request_epoch = epoch(session_id)
            content = complete(messages, turn)
            if epoch(session_id) != request_epoch:
                self.json_response(409, {"error": "interrupted"})
                return
            self.json_response(
                200,
                {
                    "id": f"eevee-local-{int(time.time() * 1000)}",
                    "object": "chat.completion",
                    "model": FOUNDATION_MODEL,
                    "choices": [
                        {
                            "index": 0,
                            "message": {"role": "assistant", "content": content},
                            "finish_reason": "stop",
                        }
                    ],
                },
            )
        except (ValueError, KeyError, TypeError, json.JSONDecodeError) as error:
            self.json_response(422, {"error": "invalid_request_or_response", "detail": str(error)})
        except Exception as error:
            self.json_response(503, {"error": "presence_unavailable", "detail": str(error)})


def main() -> int:
    global MODEL, TOKENIZER, ADAPTER, WEIGHTS_SHA256, FOUNDATION_MODEL, FOUNDATION_REVISION
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8178)
    parser.add_argument("--adapter", default=(BRAIN / "SERVING").read_text().strip())
    parser.add_argument(
        "--evaluation-mode",
        action="store_true",
        help="Serve a receipt-bound unpromoted candidate on a non-production port.",
    )
    parser.add_argument(
        "--pid-file", default=str(BRAIN / "artifacts/presence/server.pid")
    )
    args = parser.parse_args()
    if args.evaluation_mode:
        if args.port == 8178 or not 1024 <= args.port <= 65535:
            parser.error("evaluation mode requires a non-production user port")
    elif args.port != 8178:
        parser.error("the production Presence contract requires port 8178")
    adapter = resolve_adapter(args.adapter, BRAIN)
    if adapter is None:
        parser.error("Presence serving requires a promoted adapter")
    config = json.loads((adapter / "adapter_config.json").read_text())
    foundation_model = validate_foundation_model_id(adapter_foundation_model(adapter))
    foundation_revision = adapter_foundation_revision(adapter)
    if foundation_revision is not None:
        foundation_revision = validate_foundation_revision(foundation_revision)
    weights = sha256_file(adapter / "adapters.safetensors")
    config_sha256 = sha256_file(adapter / "adapter_config.json")
    if args.evaluation_mode:
        receipt_path = adapter / "candidate-receipt.json"
        if not receipt_path.is_file():
            parser.error("evaluation candidate has no immutable training receipt")
        candidate = json.loads(receipt_path.read_text())
        if candidate.get("status") != "trained_not_promoted":
            parser.error("evaluation candidate is not in trained-not-promoted state")
        if candidate.get("foundation_model") != foundation_model:
            parser.error("evaluation candidate foundation does not match its adapter")
        if candidate.get("foundation_revision") != foundation_revision:
            parser.error("evaluation candidate revision does not match its adapter")
        if candidate.get("adapter_weights_sha256") != weights:
            parser.error("evaluation candidate weights digest does not match")
        if candidate.get("adapter_config_sha256") != config_sha256:
            parser.error("evaluation candidate config digest does not match")
    else:
        receipt_path = adapter / "promotion-receipt.json"
        if not receipt_path.is_file():
            parser.error("adapter has not passed immutable promotion")
        promotion = json.loads(receipt_path.read_text())
        if promotion.get("foundation_model") != foundation_model:
            parser.error("promotion foundation does not match its adapter")
        if promotion.get("foundation_revision") != foundation_revision:
            parser.error("promotion revision does not match its adapter")
        if promotion.get("adapter_weights_sha256") != weights:
            parser.error("promoted adapter weights digest does not match")
        if promotion.get("adapter_config_sha256") != config_sha256:
            parser.error("promoted adapter config digest does not match")
        candidate_path = adapter / "candidate-receipt.json"
        if not candidate_path.is_file() or promotion.get(
            "candidate_receipt_sha256"
        ) != sha256_file(candidate_path):
            parser.error("promoted candidate receipt digest does not match")
    ADAPTER = adapter
    WEIGHTS_SHA256 = weights
    FOUNDATION_MODEL = foundation_model
    FOUNDATION_REVISION = foundation_revision
    MODEL, TOKENIZER = load_candidate(adapter)
    pid_file = Path(args.pid_file).expanduser().resolve()
    pid_file.parent.mkdir(parents=True, exist_ok=True)
    temporary_pid = pid_file.with_suffix(pid_file.suffix + ".partial")
    temporary_pid.write_text(f"{os.getpid()}\n", encoding="utf-8")
    os.chmod(temporary_pid, 0o600)
    temporary_pid.replace(pid_file)
    print(
        f"E.E.V.E.E. Presence ready on http://127.0.0.1:{args.port} "
        f"adapter={adapter.name} weights={weights}",
        flush=True,
    )
    # MLX binds its default stream to the loading thread. A threaded HTTP
    # server moves generation to another thread and fails at runtime, so one
    # local owner is served serially. The desktop rejects an interrupted reply
    # by session epoch even if the queued cancel reaches this process later.
    try:
        HTTPServer(("127.0.0.1", args.port), Handler).serve_forever()
    finally:
        try:
            if pid_file.read_text().strip() == str(os.getpid()):
                pid_file.unlink()
        except FileNotFoundError:
            pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
