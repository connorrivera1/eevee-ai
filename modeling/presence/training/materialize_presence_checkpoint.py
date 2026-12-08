#!/usr/bin/env python3
"""Materialize the best checkpoint from a completed Presence training run."""

from __future__ import annotations

import argparse
import json
import re
import shutil
from datetime import datetime, timezone
from pathlib import Path

from model_runtime import foundation_model as adapter_foundation_model
from model_runtime import foundation_revision as adapter_foundation_revision
from presence_contract import (
    atomic_json,
    sha256_file,
    validate_foundation_model_id,
    validate_foundation_revision,
)


def within_brain(path: Path, brain: Path) -> Path:
    resolved = path.expanduser()
    if not resolved.is_absolute():
        resolved = brain / resolved
    resolved = resolved.resolve()
    try:
        resolved.relative_to(brain.resolve())
    except ValueError as error:
        raise ValueError("adapter paths must live inside E.E.V.E.E-brain") from error
    return resolved


def validation_losses(training_log: Path) -> dict[int, float]:
    losses: dict[int, float] = {}
    pattern = re.compile(r"Iter (\d+): Val loss ([0-9]+(?:\.[0-9]+)?)")
    for match in pattern.finditer(training_log.read_text(encoding="utf-8")):
        losses[int(match.group(1))] = float(match.group(2))
    if not losses:
        raise ValueError("completed training log contains no validation checkpoints")
    return losses


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--training-adapter", required=True)
    parser.add_argument("--step", type=int, required=True)
    parser.add_argument("--candidate", required=True)
    args = parser.parse_args()
    brain = Path.home() / "E.E.V.E.E-brain"
    source = within_brain(Path(args.training_adapter), brain)
    candidate = within_brain(Path(args.candidate), brain)
    if candidate.exists():
        raise ValueError(f"refusing to overwrite candidate: {candidate}")
    run_receipt_path = source / "candidate-receipt.json"
    run_receipt = json.loads(run_receipt_path.read_text(encoding="utf-8"))
    if run_receipt.get("status") != "trained_not_promoted":
        raise ValueError("source training run is not complete")
    foundation_model = validate_foundation_model_id(
        run_receipt.get("foundation_model")
    )
    foundation_revision = (
        validate_foundation_revision(run_receipt.get("foundation_revision"))
        if run_receipt.get("foundation_revision") is not None
        else None
    )
    if validate_foundation_model_id(adapter_foundation_model(source)) != foundation_model:
        raise ValueError("source adapter and training receipt foundations differ")
    if adapter_foundation_revision(source) != foundation_revision:
        raise ValueError("source adapter and training receipt revisions differ")
    if args.step <= 0 or args.step % 100:
        raise ValueError("checkpoint step must be a positive multiple of 100")
    checkpoint = source / f"{args.step:07d}_adapters.safetensors"
    if not checkpoint.is_file():
        raise FileNotFoundError(f"checkpoint does not exist: {checkpoint}")
    log_path = Path(run_receipt["training_log"]).expanduser().resolve()
    losses = validation_losses(log_path)
    if args.step not in losses:
        raise ValueError("selected checkpoint has no validation loss")
    saved_losses = {
        step: loss
        for step, loss in losses.items()
        if (source / f"{step:07d}_adapters.safetensors").is_file()
    }
    if not saved_losses:
        raise ValueError("completed training run contains no saved validation checkpoint")
    best_loss = min(saved_losses.values())
    if losses[args.step] != best_loss:
        raise ValueError(
            f"selected checkpoint is not the validation leader: "
            f"step {args.step}={losses[args.step]}, best={best_loss}"
        )
    candidate.mkdir(parents=True)
    shutil.copy2(source / "adapter_config.json", candidate / "adapter_config.json")
    shutil.copy2(checkpoint, candidate / "adapters.safetensors")
    receipt = {
        "schema_version": 1,
        "status": "trained_not_promoted",
        "materialized_at_utc": datetime.now(timezone.utc).isoformat(),
        "foundation_model": foundation_model,
        "foundation_revision": foundation_revision,
        "foundation_snapshot": run_receipt.get("foundation_snapshot"),
        "foundation_weights_sha256": run_receipt.get(
            "foundation_weights_sha256"
        ),
        "adapter": candidate.name,
        "adapter_weights_sha256": sha256_file(candidate / "adapters.safetensors"),
        "adapter_config_sha256": sha256_file(candidate / "adapter_config.json"),
        "selected_from_training_adapter": source.name,
        "selected_checkpoint_step": args.step,
        "selected_validation_loss": losses[args.step],
        "validation_losses": {str(step): loss for step, loss in sorted(losses.items())},
        "selection_basis": "minimum validation loss among saved checkpoints in the completed auditable run",
        "source_training_receipt": str(run_receipt_path),
        "source_training_receipt_sha256": sha256_file(run_receipt_path),
        "dataset": run_receipt["dataset"],
        "dataset_receipt_sha256": run_receipt["dataset_receipt_sha256"],
        "prompt_path": run_receipt["prompt_path"],
        "prompt_sha256": run_receipt["prompt_sha256"],
        "iterations_in_source_run": run_receipt["iterations"],
        "num_layers": run_receipt["num_layers"],
        "learning_rate": run_receipt["learning_rate"],
        "max_seq_length": run_receipt["max_seq_length"],
        "maximum_observed_supervised_sequence_tokens": run_receipt[
            "maximum_observed_supervised_sequence_tokens"
        ],
        "resource_receipt": run_receipt["resource_receipt"],
        "resource_receipt_sha256": run_receipt["resource_receipt_sha256"],
        "training_log": str(log_path),
        "training_log_sha256": sha256_file(log_path),
    }
    atomic_json(candidate / "candidate-receipt.json", receipt)
    print(json.dumps(receipt, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
