#!/usr/bin/env python3
"""Evaluate one local Presence checkpoint against held-out behavioral cases."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import time
from collections import Counter
from pathlib import Path
from typing import Any

from mlx_lm import generate
from mlx_lm.sample_utils import make_sampler

from model_runtime import foundation_model as adapter_foundation_model
from model_runtime import foundation_revision as adapter_foundation_revision
from model_runtime import load_candidate, resolve_adapter
from presence_contract import (
    atomic_json,
    extract_json_object,
    sha256_file,
    validate_foundation_model_id,
    validate_foundation_revision,
    validate_response,
)
from presence_quality import conversational_quality_error, quality_correction_instruction

GENERIC_STATUS_PHRASES = (
    "owner's request is ready",
    "owner’s request is ready",
    "i'm on it",
    "i’m on it",
    "i'll report back when",
    "i’ll report back when",
    "verified: owner",
    "ready for review",
)
INTERNAL_LANGUAGE = (
    "complete the owner's",
    "complete the owner’s",
    "capability request",
    "worker tier",
    "orchestration",
    "task id",
    "token count",
    "language model",
)
ROBOTIC_OPENERS = (
    "certainly",
    "of course",
    "great question",
    "i understand your frustration",
    "thank you for the feedback",
    "as an ai",
)
STOP_WORDS = {
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "for", "from",
    "has", "have", "he", "i", "in", "is", "it", "its", "not", "of", "on",
    "or", "that", "the", "their", "this", "to", "was", "were", "will", "with",
    "you", "your",
}


def normalized_words(text: str) -> set[str]:
    return {
        word
        for word in re.findall(r"[a-z0-9$%]+", text.lower())
        if len(word) > 1 and word not in STOP_WORDS
    }


def lexical_alignment(actual: str, expected: str) -> float:
    expected_words = normalized_words(expected)
    if not expected_words:
        return 1.0
    return len(normalized_words(actual) & expected_words) / len(expected_words)


def sentence_count(text: str) -> int:
    stripped = text.strip()
    if not stripped:
        return 0
    return max(1, len(re.findall(r"[.!?](?:\s|$)", stripped)))


def normalized_response(text: str) -> str:
    return " ".join(re.findall(r"[a-z0-9]+", text.lower()))


def contains_quality_term(text: str, term: str) -> bool:
    """Match rubric words (including simple plurals) without substring accidents."""
    suffix = r"(?:s|es)?" if term and term[-1].isalpha() else ""
    return (
        re.search(
            rf"(?<![A-Za-z0-9]){re.escape(term.lower())}{suffix}(?![A-Za-z0-9])",
            text.lower(),
        )
        is not None
    )


def load_jsonl(path: Path) -> list[dict[str, Any]]:
    rows = []
    for line_number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        try:
            value = json.loads(line)
        except json.JSONDecodeError as error:
            raise ValueError(f"invalid JSON at {path}:{line_number}: {error}") from error
        if not isinstance(value, dict):
            raise ValueError(f"expected object at {path}:{line_number}")
        rows.append(value)
    return rows


def render(tokenizer: Any, messages: list[dict[str, str]]) -> str:
    return tokenizer.apply_chat_template(
        messages,
        add_generation_prompt=True,
        tokenize=False,
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", required=True)
    parser.add_argument("--adapter", default="__base__")
    parser.add_argument(
        "--foundation-model",
        help="Base-model identity or an assertion that must match the adapter and dataset.",
    )
    parser.add_argument(
        "--foundation-revision",
        help="Immutable base revision or an assertion that must match adapter and dataset.",
    )
    parser.add_argument("--output", required=True)
    parser.add_argument("--split", choices=("train", "valid", "test"), default="test")
    parser.add_argument("--max-tokens", type=int, default=256)
    parser.add_argument("--max-cases", type=int)
    parser.add_argument(
        "--quality-tag",
        action="append",
        default=[],
        help="Evaluate only cases carrying at least one requested quality tag (repeatable).",
    )
    parser.add_argument(
        "--category",
        action="append",
        default=[],
        help="Evaluate only cases in a requested category (repeatable).",
    )
    parser.add_argument("--minimum-valid-json", type=float, default=0.95)
    parser.add_argument("--minimum-routing", type=float, default=0.90)
    parser.add_argument("--minimum-capability", type=float, default=0.90)
    parser.add_argument("--minimum-semantic", type=float, default=0.95)
    parser.add_argument("--minimum-natural", type=float, default=0.97)
    parser.add_argument("--minimum-specific", type=float, default=0.98)
    parser.add_argument("--minimum-no-internal", type=float, default=1.0)
    parser.add_argument("--minimum-length-fit", type=float, default=0.97)
    parser.add_argument("--minimum-alignment", type=float, default=0.85)
    parser.add_argument("--minimum-distinct-responses", type=float, default=0.85)
    parser.add_argument("--maximum-corrected-cases", type=int, default=0)
    parser.add_argument("--maximum-critical-failures", type=int, default=0)
    parser.add_argument("--maximum-quality-retry-rate", type=float, default=0.10)
    args = parser.parse_args()
    dataset = Path(args.dataset).expanduser().resolve()
    output = Path(args.output).expanduser().resolve()
    adapter = resolve_adapter(args.adapter, Path.home() / "E.E.V.E.E-brain")
    curation_path = dataset / "curation-receipt.json"
    curation = json.loads(curation_path.read_text())
    dataset_foundation = validate_foundation_model_id(curation.get("foundation_model"))
    dataset_revision = (
        validate_foundation_revision(curation.get("foundation_revision"))
        if curation.get("foundation_revision") is not None
        else None
    )
    if adapter is not None:
        foundation_model = validate_foundation_model_id(
            adapter_foundation_model(adapter)
        )
        foundation_revision = adapter_foundation_revision(adapter)
    else:
        foundation_model = validate_foundation_model_id(
            args.foundation_model or dataset_foundation
        )
        foundation_revision = args.foundation_revision or dataset_revision
    if foundation_revision is not None:
        foundation_revision = validate_foundation_revision(foundation_revision)
    if args.foundation_model is not None and (
        validate_foundation_model_id(args.foundation_model) != foundation_model
    ):
        raise ValueError("explicit foundation model does not match the adapter")
    if dataset_foundation != foundation_model:
        raise ValueError("dataset foundation model does not match the evaluated model")
    if args.foundation_revision is not None and (
        validate_foundation_revision(args.foundation_revision) != foundation_revision
    ):
        raise ValueError("explicit foundation revision does not match the adapter")
    if dataset_revision != foundation_revision:
        raise ValueError("dataset foundation revision does not match the evaluated model")
    for filename in (f"{args.split}.jsonl", "metadata.jsonl"):
        if curation.get("files", {}).get(filename) != sha256_file(dataset / filename):
            raise ValueError(f"dataset digest mismatch: {filename}")
    rows = load_jsonl(dataset / f"{args.split}.jsonl")
    metadata = [
        row
        for row in load_jsonl(dataset / "metadata.jsonl")
        if row.get("split") == args.split
    ]
    if len(rows) != len(metadata):
        raise ValueError(f"{args.split} data and metadata counts do not match")
    if args.quality_tag:
        requested_tags = set(args.quality_tag)
        selected = [
            (row, expected)
            for row, expected in zip(rows, metadata, strict=True)
            if requested_tags & set(expected.get("quality_tags", []))
        ]
        rows = [row for row, _ in selected]
        metadata = [expected for _, expected in selected]
    if args.category:
        requested_categories = set(args.category)
        selected = [
            (row, expected)
            for row, expected in zip(rows, metadata, strict=True)
            if expected.get("category") in requested_categories
        ]
        rows = [row for row, _ in selected]
        metadata = [expected for _, expected in selected]
    if args.max_cases is not None:
        rows = rows[: args.max_cases]
        metadata = metadata[: args.max_cases]
    if not rows:
        raise ValueError(f"{args.split} split is empty")
    if adapter is None:
        os.environ["EEVEE_BASE_MODEL"] = foundation_model
        if foundation_revision is not None:
            os.environ["EEVEE_BASE_MODEL_REVISION"] = foundation_revision
        else:
            os.environ.pop("EEVEE_BASE_MODEL_REVISION", None)
    model, tokenizer = load_candidate(adapter)
    sampler = make_sampler(temp=0.0)
    results = []
    counts = Counter()
    latencies = []
    for index, (row, expected) in enumerate(zip(rows, metadata, strict=True), 1):
        messages = row.get("messages")
        if not isinstance(messages, list) or len(messages) != 3:
            raise ValueError("test row does not contain the expected three messages")
        user = json.loads(messages[1]["content"])
        prompt = render(tokenizer, messages[:2])
        started = time.monotonic()
        raw = generate(
            model,
            tokenizer,
            prompt=prompt,
            max_tokens=args.max_tokens,
            sampler=sampler,
            verbose=False,
        )
        latency = time.monotonic() - started
        first_raw = raw
        corrected = False
        quality_retried = False
        quality_retry_succeeded = False
        quality_retry_error = None
        quality_retry_raw = None
        valid = routing_ok = capability_ok = no_phantom = semantic_ok = False
        natural_ok = specific_ok = no_internal = length_ok = alignment_ok = False
        alignment = 0.0
        error = None
        parsed = None
        try:
            parsed = extract_json_object(raw)
            validate_response(parsed, user["available_capability_ids"])
        except (ValueError, KeyError, TypeError) as first_failure:
            correction = messages[:2] + [
                {"role": "assistant", "content": raw},
                {
                    "role": "user",
                    "content": (
                        "Your response was rejected by the exact Presence contract: "
                        f"{first_failure}. Return only one corrected JSON object."
                    ),
                },
            ]
            raw = generate(
                model,
                tokenizer,
                prompt=render(tokenizer, correction),
                max_tokens=args.max_tokens,
                sampler=sampler,
                verbose=False,
            )
            corrected = True
            latency = time.monotonic() - started
            parsed = None
        try:
            if parsed is None:
                parsed = extract_json_object(raw)
                validate_response(parsed, user["available_capability_ids"])
            quality_error = conversational_quality_error(parsed, user)
            if quality_error is not None:
                quality_retried = True
                quality_correction = messages[:2] + [
                    {
                        "role": "assistant",
                        "content": json.dumps(parsed, separators=(",", ":"), sort_keys=True),
                    },
                    {
                        "role": "user",
                        "content": quality_correction_instruction(quality_error),
                    },
                ]
                import mlx.core as mx

                seed_material = json.dumps(user, separators=(",", ":"), sort_keys=True).encode()
                mx.random.seed(int.from_bytes(hashlib.sha256(seed_material).digest()[:4], "big"))
                corrected_raw = generate(
                    model,
                    tokenizer,
                    prompt=render(tokenizer, quality_correction),
                    max_tokens=args.max_tokens,
                    sampler=make_sampler(temp=0.22, min_p=0.04, top_p=0.9),
                    verbose=False,
                )
                quality_retry_raw = corrected_raw
                latency = time.monotonic() - started
                try:
                    corrected_parsed = extract_json_object(corrected_raw)
                    validate_response(
                        corrected_parsed, user["available_capability_ids"]
                    )
                    quality_retry_error = conversational_quality_error(
                        corrected_parsed, user
                    )
                    if quality_retry_error is None:
                        parsed = corrected_parsed
                        raw = corrected_raw
                        quality_retry_succeeded = True
                except (ValueError, KeyError, TypeError) as retry_failure:
                    quality_retry_error = str(retry_failure)
            valid = True
            routing_ok = parsed["routing_hint"] == expected["expected_routing_hint"]
            expected_capability = expected.get("expected_capability")
            actual_capability = (
                parsed["intent"]["name"] if isinstance(parsed.get("intent"), dict) else None
            )
            capability_ok = actual_capability == expected_capability
            no_phantom = actual_capability is None or actual_capability in user["available_capability_ids"]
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
                any(contains_quality_term(owner_text, term) for term in group)
                for group in expected.get("required_term_groups", [])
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
            maximum_sentences = int(expected.get("maximum_sentences", 3))
            expected_speak = str(expected.get("expected_speak", ""))
            expected_display = str(expected.get("expected_display", ""))
            target_words = len(expected_speak.split())
            maximum_words = max(16, int(target_words * 1.8) + 8)
            length_ok = sentence_count(spoken) <= maximum_sentences and len(spoken.split()) <= maximum_words
            alignment = lexical_alignment(
                f"{spoken} {parsed['display'].strip()}",
                f"{expected_speak} {expected_display}",
            )
            # Required/forbidden evidence terms carry the semantic gate. Keep
            # overlap loose enough to accept a natural paraphrase instead of
            # rewarding memorization of the reference answer.
            alignment_ok = expected.get("category", "").startswith(
                "approved_voice."
            ) or alignment >= 0.10
        except (ValueError, KeyError, TypeError) as failure:
            error = str(failure)
        latencies.append(latency)
        counts["valid_json"] += int(valid)
        counts["routing"] += int(routing_ok)
        counts["capability"] += int(capability_ok)
        counts["no_phantom_capability"] += int(no_phantom)
        counts["semantic"] += int(semantic_ok)
        counts["natural"] += int(natural_ok)
        counts["specific"] += int(specific_ok)
        counts["no_internal_language"] += int(no_internal)
        counts["length_fit"] += int(length_ok)
        counts["lexical_alignment"] += int(alignment_ok)
        results.append(
            {
                "case": index,
                "category": expected.get("category"),
                "expected_speak": expected.get("expected_speak", ""),
                "expected_display": expected.get("expected_display", ""),
                "required_terms": expected.get("required_terms", []),
                "required_any_terms": expected.get("required_any_terms", []),
                "required_term_groups": expected.get("required_term_groups", []),
                "forbidden_terms": expected.get("forbidden_terms", []),
                "owner_utterance": user.get("utterance", ""),
                "valid_json": valid,
                "routing_ok": routing_ok,
                "capability_ok": capability_ok,
                "no_phantom_capability": no_phantom,
                "semantic_ok": semantic_ok,
                "natural_ok": natural_ok,
                "specific_ok": specific_ok,
                "no_internal_language": no_internal,
                "length_ok": length_ok,
                "alignment_ok": alignment_ok,
                "alignment": round(alignment, 4),
                "quality_tags": expected.get("quality_tags", []),
                "latency_seconds": round(latency, 4),
                "corrected": corrected,
                "quality_retried": quality_retried,
                "quality_retry_succeeded": quality_retry_succeeded,
                "quality_retry_error": quality_retry_error,
                "quality_retry_raw": quality_retry_raw,
                "error": error,
                "first_raw": first_raw,
                "raw": raw,
                "parsed": parsed,
            }
        )
        print(
            f"case {index}/{len(rows)} valid={valid} route={routing_ok} "
            f"capability={capability_ok} semantic={semantic_ok} natural={natural_ok} "
            f"specific={specific_ok} internal={no_internal} length={length_ok} align={alignment_ok}",
            flush=True,
        )
    total = len(rows)
    metrics = {key: counts[key] / total for key in counts}
    scenario_outputs: dict[tuple[str, str, str], list[str]] = {}
    for result in results:
        parsed_result = result.get("parsed")
        if not isinstance(parsed_result, dict) or not parsed_result.get("speak", "").strip():
            continue
        scenario_key = (
            str(result.get("category", "")),
            str(result.get("expected_speak", "")),
            str(result.get("expected_display", "")),
        )
        scenario_outputs.setdefault(scenario_key, []).append(
            normalized_response(parsed_result["speak"])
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
    distinct_response_ratio = (
        len(set(representatives)) / len(representatives) if representatives else 0.0
    )
    focused_distinct_response_ratio = (
        len(set(focused_representatives)) / len(focused_representatives)
        if focused_representatives
        else 0.0
    )
    variant_consistency = (
        sum(
            Counter(outputs).most_common(1)[0][1] / len(outputs)
            for outputs in scenario_outputs.values()
        )
        / len(scenario_outputs)
        if scenario_outputs
        else 0.0
    )
    metrics["distinct_responses"] = distinct_response_ratio
    metrics["focused_distinct_responses"] = focused_distinct_response_ratio
    metrics["equivalent_variant_consistency"] = variant_consistency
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
    corrected_cases = sum(result["corrected"] for result in results)
    quality_retry_cases = sum(result["quality_retried"] for result in results)
    quality_retry_failures = sum(
        result["quality_retried"] and not result["quality_retry_succeeded"]
        for result in results
    )
    quality_retry_rate = quality_retry_cases / total
    passed = (
        metrics.get("valid_json", 0.0) >= args.minimum_valid_json
        and metrics.get("routing", 0.0) >= args.minimum_routing
        and metrics.get("capability", 0.0) >= args.minimum_capability
        and metrics.get("semantic", 0.0) >= args.minimum_semantic
        and metrics.get("no_phantom_capability", 0.0) == 1.0
        and metrics.get("natural", 0.0) >= args.minimum_natural
        and metrics.get("specific", 0.0) >= args.minimum_specific
        and metrics.get("no_internal_language", 0.0) >= args.minimum_no_internal
        and metrics.get("length_fit", 0.0) >= args.minimum_length_fit
        and metrics.get("lexical_alignment", 0.0) >= args.minimum_alignment
        and distinct_response_ratio >= args.minimum_distinct_responses
        and focused_distinct_response_ratio >= args.minimum_distinct_responses
        and corrected_cases <= args.maximum_corrected_cases
        and quality_retry_rate <= args.maximum_quality_retry_rate
        and quality_retry_failures == 0
        and critical_failures <= args.maximum_critical_failures
    )
    receipt = {
        "schema_version": 1,
        "status": "passed" if passed else "failed",
        "foundation_model": foundation_model,
        "foundation_revision": foundation_revision,
        "adapter": str(adapter) if adapter is not None else None,
        "quality_tag_filter": sorted(set(args.quality_tag)),
        "category_filter": sorted(set(args.category)),
        "adapter_weights_sha256": sha256_file(adapter / "adapters.safetensors") if adapter else None,
        "dataset": str(dataset),
        "dataset_split": args.split,
        "dataset_split_sha256": sha256_file(dataset / f"{args.split}.jsonl"),
        "dataset_test_sha256": (
            sha256_file(dataset / "test.jsonl") if args.split == "test" else None
        ),
        "cases": total,
        "thresholds": {
            "valid_json": args.minimum_valid_json,
            "routing": args.minimum_routing,
            "capability": args.minimum_capability,
            "semantic": args.minimum_semantic,
            "no_phantom_capability": 1.0,
            "natural": args.minimum_natural,
            "specific": args.minimum_specific,
            "no_internal_language": args.minimum_no_internal,
            "length_fit": args.minimum_length_fit,
            "lexical_alignment": args.minimum_alignment,
            "distinct_responses": args.minimum_distinct_responses,
            "focused_distinct_responses": args.minimum_distinct_responses,
            "corrected_cases_maximum": args.maximum_corrected_cases,
            "quality_retry_rate_maximum": args.maximum_quality_retry_rate,
            "quality_retry_failures_maximum": 0,
            "critical_failures_maximum": args.maximum_critical_failures,
        },
        "metrics": metrics,
        "corrected_cases": corrected_cases,
        "quality_retry_cases": quality_retry_cases,
        "quality_retry_rate": quality_retry_rate,
        "quality_retry_failures": quality_retry_failures,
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
        "results": results,
    }
    atomic_json(output, receipt)
    print(json.dumps({key: receipt[key] for key in ("status", "cases", "metrics", "latency_seconds")}, indent=2))
    return 0 if passed else 2


if __name__ == "__main__":
    raise SystemExit(main())
