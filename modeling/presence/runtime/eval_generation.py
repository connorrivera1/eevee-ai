"""Deterministic generation shared by local and persistent EEVEE evaluators.

The full benchmark runs each suite in its own process.  Loading a multi-gigabyte
model in every suite needlessly churns unified memory, so a bounded benchmark
may instead expose one already-loaded model over a local Unix socket.  The
public helpers below keep evaluator code identical in both modes.
"""

from __future__ import annotations

import json
import math
import os
import socket
import uuid
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import Any

from mlx_lm import batch_generate as mlx_batch_generate
from mlx_lm import generate as mlx_generate
from mlx_lm.sample_utils import make_sampler as mlx_make_sampler


RPC_SCHEMA_VERSION = 1
MAX_RPC_BYTES = 16 * 1024**2
DEFAULT_RPC_TIMEOUT_SECONDS = 900.0
SAMPLER_FIELDS = (
    "temp",
    "top_p",
    "min_p",
    "min_tokens_to_keep",
    "top_k",
    "xtc_probability",
    "xtc_threshold",
    "xtc_special_tokens",
)


def make_sampler(
    temp: float = 0.0,
    top_p: float = 0.0,
    min_p: float = 0.0,
    min_tokens_to_keep: int = 1,
    top_k: int = 0,
    xtc_probability: float = 0.0,
    xtc_threshold: float = 0.0,
    xtc_special_tokens: list[int] | None = None,
) -> Callable[[Any], Any]:
    """Create an MLX sampler whose exact configuration can cross the RPC boundary."""
    special_tokens = list(xtc_special_tokens or [])
    config = {
        "temp": float(temp),
        "top_p": float(top_p),
        "min_p": float(min_p),
        "min_tokens_to_keep": int(min_tokens_to_keep),
        "top_k": int(top_k),
        "xtc_probability": float(xtc_probability),
        "xtc_threshold": float(xtc_threshold),
        "xtc_special_tokens": special_tokens,
    }
    sampler = mlx_make_sampler(**config)
    setattr(sampler, "_eevee_sampler_config", config)
    return sampler


def sampler_config(sampler: Callable[[Any], Any] | None) -> dict[str, Any]:
    if sampler is None:
        return {
            "temp": 0.0,
            "top_p": 0.0,
            "min_p": 0.0,
            "min_tokens_to_keep": 1,
            "top_k": 0,
            "xtc_probability": 0.0,
            "xtc_threshold": 0.0,
            "xtc_special_tokens": [],
        }
    config = getattr(sampler, "_eevee_sampler_config", None)
    if not isinstance(config, dict) or set(config) != set(SAMPLER_FIELDS):
        raise ValueError(
            "persistent evaluation requires eval_generation.make_sampler so the "
            "sampling contract is explicit"
        )
    return dict(config)


def validated_sampler_config(value: Any) -> dict[str, Any]:
    if not isinstance(value, dict) or set(value) != set(SAMPLER_FIELDS):
        raise ValueError("invalid sampler configuration")
    config = {
        "temp": float(value["temp"]),
        "top_p": float(value["top_p"]),
        "min_p": float(value["min_p"]),
        "min_tokens_to_keep": int(value["min_tokens_to_keep"]),
        "top_k": int(value["top_k"]),
        "xtc_probability": float(value["xtc_probability"]),
        "xtc_threshold": float(value["xtc_threshold"]),
        "xtc_special_tokens": [int(item) for item in value["xtc_special_tokens"]],
    }
    if config["min_tokens_to_keep"] < 1 or config["top_k"] < 0:
        raise ValueError("invalid sampler bounds")
    numeric = [
        config["temp"],
        config["top_p"],
        config["min_p"],
        config["xtc_probability"],
        config["xtc_threshold"],
    ]
    if not all(math.isfinite(item) and item >= 0 for item in numeric):
        raise ValueError("sampler values must be finite and nonnegative")
    return config


def _read_json_line(stream: socket.socket) -> dict[str, Any]:
    chunks: list[bytes] = []
    size = 0
    while True:
        remaining = MAX_RPC_BYTES - size
        if remaining < 0:
            raise RuntimeError("persistent evaluator response exceeded its size limit")
        block = stream.recv(min(64 * 1024, remaining + 1))
        if not block:
            raise RuntimeError("persistent evaluator closed without a response")
        newline = block.find(b"\n")
        piece = block[:newline] if newline >= 0 else block
        chunks.append(piece)
        size += len(piece)
        if size > MAX_RPC_BYTES:
            raise RuntimeError("persistent evaluator response exceeded its size limit")
        if newline >= 0:
            break
    try:
        value = json.loads(b"".join(chunks))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise RuntimeError("persistent evaluator returned invalid JSON") from error
    if not isinstance(value, dict):
        raise RuntimeError("persistent evaluator response must be an object")
    return value


class RemoteEvalModel:
    """Small model handle that forwards generation to one local worker."""

    def __init__(
        self,
        socket_path: str | Path,
        expected_identity: dict[str, Any],
        timeout_seconds: float | None = None,
    ) -> None:
        self.socket_path = Path(socket_path)
        self.expected_identity = expected_identity
        configured_timeout = os.environ.get("EEVEE_EVAL_RPC_TIMEOUT_SECONDS")
        self.timeout_seconds = (
            float(configured_timeout)
            if timeout_seconds is None and configured_timeout
            else timeout_seconds or DEFAULT_RPC_TIMEOUT_SECONDS
        )
        if self.timeout_seconds <= 0:
            raise ValueError("persistent evaluator timeout must be positive")

    def request(self, operation: str, **payload: Any) -> dict[str, Any]:
        request_id = uuid.uuid4().hex
        request = {
            "schema_version": RPC_SCHEMA_VERSION,
            "request_id": request_id,
            "operation": operation,
            **payload,
        }
        encoded = json.dumps(request, ensure_ascii=False, separators=(",", ":")).encode()
        if len(encoded) + 1 > MAX_RPC_BYTES:
            raise ValueError("persistent evaluator request exceeded its size limit")
        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stream:
                stream.settimeout(self.timeout_seconds)
                stream.connect(str(self.socket_path))
                stream.sendall(encoded + b"\n")
                response = _read_json_line(stream)
        except (OSError, TimeoutError) as error:
            raise RuntimeError(f"persistent evaluator is unavailable: {error}") from error
        if response.get("request_id") != request_id:
            raise RuntimeError("persistent evaluator response id did not match")
        if response.get("schema_version") != RPC_SCHEMA_VERSION:
            raise RuntimeError("persistent evaluator response schema did not match")
        if response.get("ok") is not True:
            detail = response.get("error") or "unknown worker error"
            raise RuntimeError(f"persistent evaluator failed: {detail}")
        return response

    def verify_identity(self) -> dict[str, Any]:
        response = self.request("health")
        observed = response.get("candidate")
        if observed != self.expected_identity:
            raise RuntimeError(
                "persistent evaluator candidate mismatch: "
                f"expected {self.expected_identity!r}, observed {observed!r}"
            )
        return response


class RemoteEvalTokenizer:
    """Proxy chat rendering to the worker's already-loaded tokenizer."""

    def __init__(self, model: RemoteEvalModel) -> None:
        self.model = model

    def apply_chat_template(
        self,
        messages: list[dict[str, Any]],
        *,
        add_generation_prompt: bool = False,
        tokenize: bool = True,
        enable_thinking: bool = False,
        **kwargs: Any,
    ) -> str:
        if kwargs:
            raise ValueError(
                "persistent evaluator does not support chat-template options: "
                + ", ".join(sorted(kwargs))
            )
        if tokenize is not False:
            raise ValueError("persistent evaluator chat templates must return text")
        response = self.model.request(
            "render_chat",
            messages=messages,
            add_generation_prompt=bool(add_generation_prompt),
            tokenize=False,
            enable_thinking=bool(enable_thinking),
        )
        text = response.get("text")
        if not isinstance(text, str):
            raise RuntimeError("persistent evaluator returned no rendered prompt")
        return text


def generate(
    model: Any,
    tokenizer: Any,
    prompt: str,
    max_tokens: int = 256,
    sampler: Callable[[Any], Any] | None = None,
    verbose: bool = False,
    **kwargs: Any,
) -> str:
    if isinstance(model, RemoteEvalModel):
        if kwargs:
            raise ValueError(
                "persistent evaluator does not support generation options: "
                + ", ".join(sorted(kwargs))
            )
        response = model.request(
            "generate",
            prompt=prompt,
            max_tokens=int(max_tokens),
            sampler=sampler_config(sampler),
        )
        text = response.get("text")
        if not isinstance(text, str):
            raise RuntimeError("persistent evaluator returned no generated text")
        return text
    return mlx_generate(
        model,
        tokenizer,
        prompt=prompt,
        max_tokens=max_tokens,
        sampler=sampler,
        verbose=verbose,
        **kwargs,
    )


def generate_batch(
    model: Any,
    tokenizer: Any,
    prompts: Sequence[str],
    max_tokens: int = 256,
    sampler: Callable[[Any], Any] | None = None,
    verbose: bool = False,
) -> list[str]:
    prompt_list = list(prompts)
    if not all(isinstance(prompt, str) for prompt in prompt_list):
        raise TypeError("batch prompts must be strings")
    if not prompt_list:
        return []
    if isinstance(model, RemoteEvalModel):
        response = model.request(
            "generate_batch",
            prompts=prompt_list,
            max_tokens=int(max_tokens),
            sampler=sampler_config(sampler),
        )
        texts = response.get("texts")
        if not isinstance(texts, list) or not all(isinstance(text, str) for text in texts):
            raise RuntimeError("persistent evaluator returned an invalid text batch")
        if len(texts) != len(prompt_list):
            raise RuntimeError("persistent evaluator returned the wrong batch length")
        return texts
    encoded = [tokenizer.encode(prompt) for prompt in prompt_list]
    return list(
        mlx_batch_generate(
            model,
            tokenizer,
            encoded,
            max_tokens=max_tokens,
            sampler=sampler,
            verbose=verbose,
        ).texts
    )
