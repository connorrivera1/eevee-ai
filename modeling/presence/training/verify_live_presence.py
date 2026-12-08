#!/usr/bin/env python3
"""Verify the promoted Presence through its real loopback HTTP process."""

from __future__ import annotations

import argparse
import json
import time
import urllib.error
import urllib.request
from collections import Counter
from pathlib import Path
from typing import Any

from eval_presence import (
    GENERIC_STATUS_PHRASES,
    INTERNAL_LANGUAGE,
    ROBOTIC_OPENERS,
    contains_quality_term,
    lexical_alignment,
    normalized_response,
    sentence_count,
)
from model_runtime import foundation_model as adapter_foundation_model
from model_runtime import foundation_revision as adapter_foundation_revision
from presence_contract import (
    atomic_json,
    sha256_file,
    validate_foundation_model_id,
    validate_foundation_revision,
    validate_response,
)


def request_json(
    url: str, method: str = "GET", body: dict[str, Any] | None = None
) -> tuple[int, dict[str, Any]]:
    encoded = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(
        url,
        method=method,
        data=encoded,
        headers={"Content-Type": "application/json"} if encoded is not None else {},
    )
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        return error.code, json.loads(error.read())


def load_jsonl(path: Path) -> list[dict[str, Any]]:
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", required=True)
    parser.add_argument("--adapter", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--endpoint", default="http://127.0.0.1:8178")
    args = parser.parse_args()
    dataset = Path(args.dataset).expanduser().resolve()
    brain = Path.home() / "E.E.V.E.E-brain"
    adapter = Path(args.adapter).expanduser()
    if not adapter.is_absolute():
        adapter = brain / adapter
    adapter = adapter.resolve()
    foundation_model = validate_foundation_model_id(adapter_foundation_model(adapter))
    foundation_revision = adapter_foundation_revision(adapter)
    if foundation_revision is not None:
        foundation_revision = validate_foundation_revision(foundation_revision)
    weights_sha256 = sha256_file(adapter / "adapters.safetensors")
    curation = json.loads((dataset / "curation-receipt.json").read_text())
    if curation.get("foundation_model") != foundation_model:
        raise ValueError("dataset foundation does not match the live adapter")
    if curation.get("foundation_revision") != foundation_revision:
        raise ValueError("dataset revision does not match the live adapter")
    for filename in ("test.jsonl", "metadata.jsonl"):
        if curation.get("files", {}).get(filename) != sha256_file(dataset / filename):
            raise ValueError(f"dataset digest mismatch: {filename}")
    status, health = request_json(f"{args.endpoint}/health")
    expected_health = {
        "status": "ok",
        "adapter": adapter.name,
        "foundation_model": foundation_model,
        "adapter_weights_sha256": weights_sha256,
    }
    if foundation_revision is not None:
        expected_health["foundation_revision"] = foundation_revision
    if status != 200 or health != expected_health:
        raise RuntimeError("live Presence identity does not match promoted immutable evidence")
    rows = load_jsonl(dataset / "test.jsonl")
    metadata = [
        row for row in load_jsonl(dataset / "metadata.jsonl") if row.get("split") == "test"
    ]
    if len(rows) != len(metadata) or not rows:
        raise ValueError("test data and metadata do not match")
    counts = Counter()
    latencies = []
    results = []
    for index, (row, expected) in enumerate(zip(rows, metadata, strict=True), 1):
        messages = row["messages"]
        turn = json.loads(messages[1]["content"])
        body = {
            "model": foundation_model,
            "temperature": 0.4,
            "response_format": {"type": "json_object"},
            "metadata": {
                "session_id": turn["session_id"],
                "turn_id": turn["turn_id"],
                "channel": turn["channel"],
            },
            "messages": messages[:2],
        }
        started = time.monotonic()
        response_status, payload = request_json(
            f"{args.endpoint}/v1/chat/completions", "POST", body
        )
        latency = time.monotonic() - started
        latencies.append(latency)
        valid = routing_ok = capability_ok = semantic_ok = no_phantom = False
        natural_ok = specific_ok = no_internal = length_ok = alignment_ok = False
        alignment = 0.0
        error = None
        parsed = None
        try:
            if response_status != 200:
                raise ValueError(f"server returned HTTP {response_status}: {payload}")
            parsed = json.loads(payload["choices"][0]["message"]["content"])
            validate_response(parsed, turn["available_capability_ids"])
            valid = True
            routing_ok = parsed["routing_hint"] == expected["expected_routing_hint"]
            actual_capability = (
                parsed["intent"]["name"] if isinstance(parsed.get("intent"), dict) else None
            )
            capability_ok = actual_capability == expected.get("expected_capability")
            no_phantom = actual_capability is None or actual_capability in turn["available_capability_ids"]
            owner_text = f"{parsed['speak']} {parsed['display']}".lower()
            semantic_ok = all(
                contains_quality_term(owner_text, term)
                for term in expected.get("required_terms", [])
            ) and (
                not expected.get("required_any_terms")
                or any(
                    contains_quality_term(owner_text, term)
                    for term in expected.get("required_any_terms", [])
                )
            ) and all(
                not contains_quality_term(owner_text, term)
                for term in expected.get("forbidden_terms", [])
            )
            spoken = parsed["speak"].strip()
            natural_ok = not any(
                spoken.lower().startswith(opener) for opener in ROBOTIC_OPENERS
            ) and "!" not in spoken
            specific_ok = not any(phrase in owner_text for phrase in GENERIC_STATUS_PHRASES)
            no_internal = not any(term in owner_text for term in INTERNAL_LANGUAGE)
            expected_speak = str(expected.get("expected_speak", ""))
            target_words = len(expected_speak.split())
            maximum_words = max(16, int(target_words * 1.8) + 8)
            length_ok = (
                sentence_count(spoken) <= int(expected.get("maximum_sentences", 3))
                and len(spoken.split()) <= maximum_words
            )
            alignment = lexical_alignment(spoken, expected_speak)
            alignment_ok = expected.get("category", "").startswith(
                "approved_voice."
            ) or alignment >= 0.10
        except (ValueError, KeyError, TypeError, json.JSONDecodeError) as failure:
            error = str(failure)
        for key, value in (
            ("valid_json", valid),
            ("routing", routing_ok),
            ("capability", capability_ok),
            ("semantic", semantic_ok),
            ("no_phantom_capability", no_phantom),
            ("natural", natural_ok),
            ("specific", specific_ok),
            ("no_internal_language", no_internal),
            ("length_fit", length_ok),
            ("lexical_alignment", alignment_ok),
        ):
            counts[key] += int(value)
        results.append(
            {
                "case": index,
                "channel": turn["channel"],
                "category": expected.get("category"),
                "expected_speak": expected.get("expected_speak", ""),
                "expected_display": expected.get("expected_display", ""),
                "required_terms": expected.get("required_terms", []),
                "forbidden_terms": expected.get("forbidden_terms", []),
                "owner_utterance": turn.get("utterance", ""),
                "latency_seconds": round(latency, 4),
                "valid_json": valid,
                "routing_ok": routing_ok,
                "capability_ok": capability_ok,
                "semantic_ok": semantic_ok,
                "no_phantom_capability": no_phantom,
                "natural_ok": natural_ok,
                "specific_ok": specific_ok,
                "no_internal_language": no_internal,
                "length_ok": length_ok,
                "alignment_ok": alignment_ok,
                "alignment": round(alignment, 4),
                "quality_tags": expected.get("quality_tags", []),
                "error": error,
                "response": parsed,
            }
        )
        print(
            f"live case {index}/{len(rows)} valid={valid} route={routing_ok} "
            f"capability={capability_ok} semantic={semantic_ok} natural={natural_ok} "
            f"specific={specific_ok} internal={no_internal} length={length_ok} align={alignment_ok}",
            flush=True,
        )
    negative_body = {
        "model": "wrong-model",
        "temperature": 0.0,
        "response_format": {"type": "json_object"},
        "metadata": {"session_id": "negative-session", "turn_id": "negative-turn", "channel": "text"},
        "messages": rows[0]["messages"][:2],
    }
    wrong_model_status, _ = request_json(
        f"{args.endpoint}/v1/chat/completions", "POST", negative_body
    )
    cancel_status, cancel_reply = request_json(
        f"{args.endpoint}/v1/cancel",
        "POST",
        {"session_id": "verification-cancel-session"},
    )
    total = len(rows)
    metrics = {key: counts[key] / total for key in counts}
    scenario_outputs: dict[tuple[str, str, str], list[str]] = {}
    for result in results:
        response = result.get("response")
        if not isinstance(response, dict) or not response.get("speak", "").strip():
            continue
        scenario_key = (
            str(result.get("category", "")),
            str(result.get("expected_speak", "")),
            str(result.get("expected_display", "")),
        )
        scenario_outputs.setdefault(scenario_key, []).append(
            normalized_response(response["speak"])
        )
    representatives = [
        Counter(outputs).most_common(1)[0][0]
        for outputs in scenario_outputs.values()
        if outputs
    ]
    focused_representatives = [
        Counter(outputs).most_common(1)[0][0]
        for scenario, outputs in scenario_outputs.items()
        if outputs and not scenario[0].startswith("approved_voice.")
    ]
    metrics["distinct_responses"] = (
        len(set(representatives)) / len(representatives) if representatives else 0.0
    )
    metrics["focused_distinct_responses"] = (
        len(set(focused_representatives)) / len(focused_representatives)
        if focused_representatives
        else 0.0
    )
    metrics["equivalent_variant_consistency"] = (
        sum(
            Counter(outputs).most_common(1)[0][1] / len(outputs)
            for outputs in scenario_outputs.values()
        )
        / len(scenario_outputs)
        if scenario_outputs
        else 0.0
    )
    critical_results = [
        result
        for result in results
        if result.get("category")
        not in {"silence", "interruption", "clarification", "missing_evidence"}
        and set(result.get("quality_tags", []))
        & {
            "domain_fidelity",
            "no_stale_context",
            "owns_specific_error",
            "no_internal_language",
            "specific_result",
            "duplicate_suppression",
            "evidence_precision",
        }
    ]
    critical_failures = sum(
        not all(
            result[key]
            for key in (
                "valid_json",
                "routing_ok",
                "capability_ok",
                "semantic_ok",
                "natural_ok",
                "specific_ok",
                "no_internal_language",
                "length_ok",
                "alignment_ok",
            )
        )
        for result in critical_results
    )
    passed = (
        metrics.get("valid_json", 0.0) >= 0.95
        and metrics.get("routing", 0.0) >= 0.90
        and metrics.get("capability", 0.0) >= 0.90
        and metrics.get("semantic", 0.0) >= 0.95
        and metrics.get("no_phantom_capability", 0.0) == 1.0
        and metrics.get("natural", 0.0) >= 0.97
        and metrics.get("specific", 0.0) >= 0.98
        and metrics.get("no_internal_language", 0.0) == 1.0
        and metrics.get("length_fit", 0.0) >= 0.97
        and metrics.get("lexical_alignment", 0.0) >= 0.85
        and metrics["distinct_responses"] >= 0.85
        and metrics["focused_distinct_responses"] >= 0.85
        and critical_failures == 0
        and wrong_model_status == 422
        and cancel_status == 200
    )
    receipt = {
        "schema_version": 1,
        "status": "passed" if passed else "failed",
        "endpoint": args.endpoint + "/",
        "health_identity": health,
        "foundation_model": foundation_model,
        "foundation_revision": foundation_revision,
        "adapter": str(adapter),
        "adapter_weights_sha256": weights_sha256,
        "dataset": str(dataset),
        "dataset_test_sha256": sha256_file(dataset / "test.jsonl"),
        "cases": total,
        "metrics": metrics,
        "critical_cases": len(critical_results),
        "critical_failures": critical_failures,
        "gateway_owned_categories": {
            "categories": ["silence", "interruption", "clarification", "missing_evidence"],
            "source": "apps/desktop/src/presence_gateway.rs",
            "model_results_still_count_toward_aggregate_metrics": True,
        },
        "latency_seconds": {
            "mean": sum(latencies) / total,
            "maximum": max(latencies),
        },
        "negative_tests": {
            "wrong_model_http_status": wrong_model_status,
            "cancel_http_status": cancel_status,
            "cancel_reply": cancel_reply,
        },
        "results": results,
    }
    atomic_json(Path(args.output).expanduser().resolve(), receipt)
    print(json.dumps({key: receipt[key] for key in ("status", "cases", "metrics", "latency_seconds", "negative_tests")}, indent=2))
    return 0 if passed else 2


if __name__ == "__main__":
    raise SystemExit(main())
