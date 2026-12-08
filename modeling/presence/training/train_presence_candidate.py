#!/usr/bin/env python3
"""Run one resource-guarded, receipt-bound LFM2.5 Presence LoRA iteration."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

from presence_contract import (
    PROMPT_PATH,
    atomic_json,
    canonical_prompt,
    sha256_file,
    validate_foundation_model_id,
    validate_foundation_revision,
)

GIB = 1024**3


def maximum_training_sequence_tokens(dataset: Path, foundation_source: str) -> int:
    """Measure complete supervised rows before MLX is allowed to truncate them."""
    from transformers import AutoTokenizer

    tokenizer = AutoTokenizer.from_pretrained(foundation_source, local_files_only=True)
    maximum = 0
    for filename in ("train.jsonl", "valid.jsonl"):
        for line_number, line in enumerate(
            (dataset / filename).read_text(encoding="utf-8").splitlines(), 1
        ):
            if not line.strip():
                continue
            row = json.loads(line)
            messages = row.get("messages")
            if not isinstance(messages, list) or len(messages) != 3:
                raise ValueError(f"invalid supervised row at {filename}:{line_number}")
            token_ids = tokenizer.apply_chat_template(
                messages,
                add_generation_prompt=False,
                tokenize=True,
            )
            if hasattr(token_ids, "get"):
                token_ids = token_ids.get("input_ids", [])
            maximum = max(maximum, len(token_ids))
    if maximum <= 0:
        raise ValueError("training and validation splits are empty")
    return maximum


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", required=True)
    parser.add_argument("--adapter", required=True)
    parser.add_argument("--parent-adapter")
    parser.add_argument(
        "--foundation-model",
        help="Optional explicit identity; must exactly match the dataset receipt.",
    )
    parser.add_argument(
        "--foundation-revision",
        help="Optional immutable revision; must exactly match the dataset receipt.",
    )
    parser.add_argument("--iters", type=int, default=100)
    parser.add_argument("--num-layers", type=int, default=8)
    parser.add_argument("--learning-rate", type=float, default=2e-5)
    parser.add_argument("--max-seq-length", type=int, default=1024)
    parser.add_argument("--val-batches", type=int, default=64)
    parser.add_argument("--steps-per-eval", type=int, default=100)
    parser.add_argument("--min-free-memory-percent", type=float, default=35.0)
    parser.add_argument("--max-swap-used-gib", type=float, default=4.0)
    parser.add_argument("--min-swap-free-gib", type=float, default=0.5)
    parser.add_argument("--max-swap-growth-gib", type=float, default=1.0)
    parser.add_argument("--mlx-memory-limit-gib", type=float, default=5.5)
    args = parser.parse_args()
    if args.iters <= 0 or args.iters % 100:
        raise ValueError("auditable training iterations must be a positive multiple of 100")
    if (
        args.num_layers <= 0
        or args.max_seq_length <= 0
        or args.val_batches <= 0
        or args.steps_per_eval <= 0
    ):
        raise ValueError("layer, sequence, validation, and evaluation values must be positive")
    brain = Path.home() / "E.E.V.E.E-brain"
    dataset = Path(args.dataset).expanduser().resolve()
    adapter = Path(args.adapter).expanduser()
    if not adapter.is_absolute():
        adapter = brain / adapter
    adapter = adapter.resolve()
    try:
        adapter.relative_to(brain.resolve())
    except ValueError as error:
        raise ValueError("adapter must live inside E.E.V.E.E-brain") from error
    if adapter.exists():
        raise ValueError(f"refusing to overwrite existing adapter: {adapter}")
    parent = None
    if args.parent_adapter:
        parent = Path(args.parent_adapter).expanduser()
        if not parent.is_absolute():
            parent = brain / parent
        parent = parent.resolve()
        try:
            parent.relative_to(brain.resolve())
        except ValueError as error:
            raise ValueError("parent adapter must live inside E.E.V.E.E-brain") from error
        parent_config = json.loads((parent / "adapter_config.json").read_text())
    receipt_path = dataset / "curation-receipt.json"
    receipt = json.loads(receipt_path.read_text())
    foundation_model = validate_foundation_model_id(receipt.get("foundation_model"))
    foundation_revision = (
        validate_foundation_revision(receipt.get("foundation_revision"))
        if receipt.get("foundation_revision") is not None
        else None
    )
    if args.foundation_model is not None:
        requested_foundation = validate_foundation_model_id(args.foundation_model)
        if requested_foundation != foundation_model:
            raise ValueError("explicit foundation does not match the dataset receipt")
    if args.foundation_revision is not None:
        requested_revision = validate_foundation_revision(args.foundation_revision)
        if requested_revision != foundation_revision:
            raise ValueError("explicit revision does not match the dataset receipt")
    if parent is not None and (
        parent_config.get("model") != foundation_model
        or parent_config.get("foundation_revision") != foundation_revision
    ):
        raise ValueError("parent adapter foundation does not match the dataset receipt")
    if foundation_revision is not None:
        from huggingface_hub import snapshot_download

        foundation_source = snapshot_download(
            repo_id=foundation_model,
            revision=foundation_revision,
            local_files_only=True,
        )
        if Path(foundation_source).name != foundation_revision:
            raise RuntimeError("cached foundation snapshot does not match its receipt")
    else:
        foundation_source = foundation_model
    prompt = canonical_prompt()
    if receipt.get("prompt_sha256") != __import__("hashlib").sha256((prompt + "\n").encode()).hexdigest():
        raise ValueError("dataset prompt digest does not match the production Presence prompt")
    for filename in ("train.jsonl", "valid.jsonl", "test.jsonl", "metadata.jsonl"):
        if receipt.get("files", {}).get(filename) != sha256_file(dataset / filename):
            raise ValueError(f"dataset digest mismatch: {filename}")
    if receipt.get("leakage_check") != "passed":
        raise ValueError("dataset lacks a passing leakage check")
    maximum_sequence_tokens = maximum_training_sequence_tokens(dataset, foundation_source)
    if args.max_seq_length < maximum_sequence_tokens:
        raise ValueError(
            "max sequence length would truncate supervised answers: "
            f"configured {args.max_seq_length}, observed {maximum_sequence_tokens}"
        )
    processes = subprocess.run(
        ["/usr/bin/pgrep", "-fal", "run_mlx_lora_guarded.py|mlx_lm.*lora"],
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        check=False,
    ).stdout
    active = [line for line in processes.splitlines() if str(os.getpid()) not in line]
    if active:
        raise RuntimeError("another MLX LoRA trainer is already active")
    artifacts = brain / "artifacts/presence"
    artifacts.mkdir(parents=True, exist_ok=True)
    telemetry = artifacts / f"{adapter.name}-resource.json"
    log = artifacts / f"{adapter.name}-training.log"
    command = [
        "/usr/bin/nice", "-n", "10",
        sys.executable,
        str(brain / "scripts/run_mlx_lora_guarded.py"),
        "--memory-limit-bytes", str(int(args.mlx_memory_limit_gib * GIB)),
        "--cache-limit-bytes", str(256 * 1024**2),
        "--min-free-memory-percent", str(args.min_free_memory_percent),
        "--max-swap-used-bytes", str(int(args.max_swap_used_gib * GIB)),
        "--min-swap-free-bytes", str(int(args.min_swap_free_gib * GIB)),
        "--max-swap-growth-bytes", str(int(args.max_swap_growth_gib * GIB)),
        "--check-interval-seconds", "1",
        "--telemetry-path", str(telemetry),
        "--disable-compile",
        "--",
        "--model", foundation_source,
        "--train",
        "--data", str(dataset),
        "--adapter-path", str(adapter),
        "--batch-size", "1",
        "--num-layers", str(args.num_layers),
        "--iters", str(args.iters),
        "--val-batches", str(args.val_batches),
        "--learning-rate", str(args.learning_rate),
        "--steps-per-report", "10",
        "--steps-per-eval", str(args.steps_per_eval),
        "--save-every", "100",
        "--max-seq-length", str(args.max_seq_length),
        "--seed", "42",
        "--mask-prompt",
        "--grad-checkpoint",
        "--clear-cache-threshold", str(256 * 1024**2),
    ]
    if parent is not None:
        command.extend(["--resume-adapter-file", str(parent / "adapters.safetensors")])
    started = datetime.now(timezone.utc).isoformat()
    with log.open("w", encoding="utf-8") as output:
        completed = subprocess.run(
            command,
            cwd=brain,
            text=True,
            stdout=output,
            stderr=subprocess.STDOUT,
            check=False,
        )
    if completed.returncode != 0:
        raise RuntimeError(f"guarded training failed; inspect {log}")
    if not (adapter / "adapters.safetensors").is_file():
        raise RuntimeError("training completed without adapter weights")
    config_path = adapter / "adapter_config.json"
    config = json.loads(config_path.read_text())
    if config.get("model") not in {foundation_model, foundation_source}:
        raise RuntimeError("trained adapter recorded the wrong foundation model")
    # MLX records the exact load path. Preserve the portable provider identity
    # and its immutable revision; model_runtime resolves that commit locally.
    config["model"] = foundation_model
    if foundation_revision is not None:
        config["foundation_revision"] = foundation_revision
    else:
        config.pop("foundation_revision", None)
    atomic_json(config_path, config)
    resource = json.loads(telemetry.read_text())
    if resource.get("status") != "completed":
        raise RuntimeError("resource watchdog did not record completed training")
    candidate = {
        "schema_version": 1,
        "status": "trained_not_promoted",
        "started_at_utc": started,
        "completed_at_utc": datetime.now(timezone.utc).isoformat(),
        "foundation_model": foundation_model,
        "foundation_revision": foundation_revision,
        "foundation_snapshot": (
            str(foundation_source) if foundation_revision is not None else None
        ),
        "foundation_weights_sha256": {
            path.name: sha256_file(path)
            for path in sorted(Path(foundation_source).glob("model*.safetensors"))
        } if foundation_revision is not None else None,
        "adapter": adapter.name,
        "adapter_weights_sha256": sha256_file(adapter / "adapters.safetensors"),
        "adapter_config_sha256": sha256_file(config_path),
        "dataset": str(dataset),
        "dataset_receipt_sha256": sha256_file(receipt_path),
        "prompt_path": str(PROMPT_PATH),
        "prompt_sha256": receipt["prompt_sha256"],
        "iterations": args.iters,
        "num_layers": args.num_layers,
        "parent_adapter": parent.name if parent is not None else None,
        "parent_adapter_weights_sha256": sha256_file(parent / "adapters.safetensors") if parent is not None else None,
        "learning_rate": args.learning_rate,
        "max_seq_length": args.max_seq_length,
        "maximum_observed_supervised_sequence_tokens": maximum_sequence_tokens,
        "validation_batches": args.val_batches,
        "steps_per_evaluation": args.steps_per_eval,
        "resource_receipt": str(telemetry),
        "resource_receipt_sha256": sha256_file(telemetry),
        "training_log": str(log),
        "training_log_sha256": sha256_file(log),
    }
    atomic_json(adapter / "candidate-receipt.json", candidate)
    print(json.dumps(candidate, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
