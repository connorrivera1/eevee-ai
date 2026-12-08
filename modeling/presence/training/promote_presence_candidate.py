#!/usr/bin/env python3
"""Atomically promote one evaluated Presence adapter without overwriting evidence."""

from __future__ import annotations

import argparse
import json
import os
import signal
import subprocess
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


def atomic_text(path: Path, value: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(value, encoding="utf-8")
    os.chmod(temporary, 0o600)
    temporary.replace(path)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adapter", required=True)
    parser.add_argument("--evaluation", required=True)
    args = parser.parse_args()
    brain = Path.home() / "E.E.V.E.E-brain"
    adapter = Path(args.adapter).expanduser()
    if not adapter.is_absolute():
        adapter = brain / adapter
    adapter = adapter.resolve()
    try:
        adapter.relative_to(brain.resolve())
    except ValueError as error:
        raise ValueError("adapter must live inside E.E.V.E.E-brain") from error
    evaluation_path = Path(args.evaluation).expanduser().resolve()
    evaluation = json.loads(evaluation_path.read_text())
    foundation_model = validate_foundation_model_id(adapter_foundation_model(adapter))
    foundation_revision = adapter_foundation_revision(adapter)
    if foundation_revision is not None:
        foundation_revision = validate_foundation_revision(foundation_revision)
    if evaluation.get("status") != "passed":
        raise ValueError("candidate evaluation has not passed")
    if evaluation.get("foundation_model") != foundation_model:
        raise ValueError("evaluation foundation does not match the adapter")
    if evaluation.get("foundation_revision") != foundation_revision:
        raise ValueError("evaluation revision does not match the adapter")
    candidate_path = adapter / "candidate-receipt.json"
    candidate = json.loads(candidate_path.read_text())
    if candidate.get("status") != "trained_not_promoted":
        raise ValueError("candidate training receipt is not promotable")
    if candidate.get("foundation_model") != foundation_model:
        raise ValueError("candidate foundation does not match the adapter")
    if candidate.get("foundation_revision") != foundation_revision:
        raise ValueError("candidate revision does not match the adapter")
    required_quality_metrics = {
        "valid_json",
        "routing",
        "capability",
        "semantic",
        "no_phantom_capability",
        "natural",
        "specific",
        "no_internal_language",
        "length_fit",
        "lexical_alignment",
        "distinct_responses",
        "focused_distinct_responses",
        "equivalent_variant_consistency",
    }
    metrics = evaluation.get("metrics")
    if not isinstance(metrics, dict) or not required_quality_metrics.issubset(metrics):
        raise ValueError("evaluation predates the conversational-quality gates")
    if evaluation.get("corrected_cases") != 0:
        raise ValueError("candidate required contract correction on held-out cases")
    if evaluation.get("quality_retry_failures") != 0:
        raise ValueError("candidate failed a production conversational-quality retry")
    quality_retry_rate = evaluation.get("quality_retry_rate")
    maximum_quality_retry_rate = evaluation.get("thresholds", {}).get(
        "quality_retry_rate_maximum"
    )
    if not isinstance(quality_retry_rate, (int, float)) or not isinstance(
        maximum_quality_retry_rate, (int, float)
    ):
        raise ValueError("evaluation predates the production quality-retry gate")
    if quality_retry_rate > maximum_quality_retry_rate:
        raise ValueError("candidate relied on excessive conversational-quality retries")
    if evaluation.get("critical_failures") != 0:
        raise ValueError("candidate failed a critical conversational regression")
    if int(evaluation.get("critical_cases", 0)) < 1:
        raise ValueError("evaluation contains no critical conversational regressions")
    if Path(evaluation.get("adapter", "")).resolve() != adapter:
        raise ValueError("evaluation does not identify this adapter")
    weights_sha256 = sha256_file(adapter / "adapters.safetensors")
    config_sha256 = sha256_file(adapter / "adapter_config.json")
    if candidate.get("adapter") != adapter.name:
        raise ValueError("candidate receipt does not identify this adapter")
    if candidate.get("adapter_weights_sha256") != weights_sha256:
        raise ValueError("candidate receipt weights digest does not match this adapter")
    if candidate.get("adapter_config_sha256") != config_sha256:
        raise ValueError("candidate receipt config digest does not match this adapter")
    if evaluation.get("adapter_weights_sha256") != weights_sha256:
        raise ValueError("evaluation weights digest does not match this adapter")
    if (adapter / "promotion-receipt.json").exists():
        raise ValueError("candidate was already promoted; refusing to overwrite evidence")
    promotion = {
        "schema_version": 1,
        "status": "promoted",
        "promoted_at_utc": datetime.now(timezone.utc).isoformat(),
        "foundation_model": foundation_model,
        "foundation_revision": foundation_revision,
        "provider_interface": "ConversationalProvider",
        "provider_role": "presence",
        "adapter": adapter.name,
        "adapter_path": str(adapter),
        "adapter_weights_sha256": weights_sha256,
        "adapter_config_sha256": config_sha256,
        "candidate_receipt_sha256": sha256_file(candidate_path),
        "foundation_weights_sha256": candidate.get("foundation_weights_sha256"),
        "evaluation_path": str(evaluation_path),
        "evaluation_sha256": sha256_file(evaluation_path),
        "evaluation_metrics": evaluation["metrics"],
        "endpoint": "http://127.0.0.1:8178/",
    }
    atomic_json(adapter / "promotion-receipt.json", promotion)
    atomic_text(brain / "SERVING", adapter.name + "\n")
    atomic_text(
        Path.home() / "Library/Application Support/com.eevee.desktop/local_brain_url",
        "http://127.0.0.1:8178/\n",
    )
    pid_file = brain / "artifacts/presence/server.pid"
    if pid_file.is_file():
        try:
            pid = int(pid_file.read_text().strip())
            command = subprocess.run(
                ["/bin/ps", "-p", str(pid), "-o", "command="],
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                check=False,
            ).stdout.strip()
            expected_server = str(brain / "scripts/serve_presence.py")
            if expected_server in command:
                os.kill(pid, signal.SIGTERM)
        except (OSError, ValueError):
            pass
    print(json.dumps(promotion, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
