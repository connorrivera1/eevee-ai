#!/usr/bin/env python3
"""Derive and explicitly install reviewed microphone-source calibration.

The tool never opens a microphone. ``derive`` writes an immutable owner-only
draft plus compact derivation evidence. ``review`` recomputes both artifacts
from the same hash-bound recordings and only emits a reviewed receipt after
Connor supplies the exact review confirmation. ``install`` separately
recomputes that evidence, requires an exact installation confirmation, and
atomically rotates only the fixed runtime receipt; it never restarts the app.
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import io
import json
import math
import os
import stat
import struct
import sys
import time
import wave
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Iterable


SOURCE_FEATURE_EXTRACTOR = "eevee-spectral-temporal-v1-16khz"
SOURCE_FEATURE_DIMENSIONS = 24
SOURCE_SAMPLE_RATE = 16_000
SOURCE_FRAME_MS = 20
MAX_ANALYSIS_MS = 8_000
MAX_AUDIO_BYTES = 64 * 1024 * 1024
MAX_JSON_BYTES = 2 * 1024 * 1024
F32_EPSILON = 1.1920928955078125e-07
REQUIRED_SOURCES = ("live_room", "television", "video_playback", "music")
FREQUENCIES_HZ = (
    125.0,
    250.0,
    375.0,
    500.0,
    750.0,
    1_000.0,
    1_500.0,
    2_000.0,
    2_500.0,
    3_000.0,
    3_500.0,
    4_000.0,
    4_750.0,
    5_500.0,
    6_250.0,
    7_000.0,
)
# Every duration is evaluated; the selected operating point is the shortest
# member of a fully passing suffix. These are measurement windows, not guessed
# acceptance thresholds, and all align to the extractor's 20 ms frame.
CANDIDATE_WINDOWS_MS = (200, 400, 800, 1_600, 3_200, 6_400, 8_000)
OWNER_REVIEW_CONFIRMATION = "REVIEWED_BY_CONNOR"
OWNER_INSTALL_CONFIRMATION = "INSTALL_REVIEWED_SOURCE_CALIBRATION"
REPOSITORY_ROOT = Path(__file__).resolve().parents[2]

_REAL_ENVIRONMENT_PATH = Path(__file__).resolve().with_name("real_environment.py")
_REAL_ENVIRONMENT_SPEC = importlib.util.spec_from_file_location(
    "eevee_voice_source_calibration_real_environment",
    _REAL_ENVIRONMENT_PATH,
)
if _REAL_ENVIRONMENT_SPEC is None or _REAL_ENVIRONMENT_SPEC.loader is None:
    raise RuntimeError(f"unable to load real-room contract: {_REAL_ENVIRONMENT_PATH}")
REAL_ENVIRONMENT = importlib.util.module_from_spec(_REAL_ENVIRONMENT_SPEC)
_REAL_ENVIRONMENT_SPEC.loader.exec_module(REAL_ENVIRONMENT)


@dataclass(frozen=True)
class PcmSample:
    case_id: str
    source: str
    pcm: tuple[int, ...]


@dataclass(frozen=True)
class FeatureSample:
    case_id: str
    source: str
    features: tuple[float, ...]


def _absolute_without_following(path: Path) -> Path:
    return Path(os.path.abspath(os.fspath(path.expanduser())))


def _open_regular_owner_file(
    path: Path,
    *,
    maximum_bytes: int,
    private: bool,
) -> bytes:
    path = _absolute_without_following(path)
    before = os.lstat(path)
    mode = stat.S_IMODE(before.st_mode)
    if (
        not stat.S_ISREG(before.st_mode)
        or before.st_uid != os.geteuid()
        or before.st_nlink != 1
        or before.st_size <= 0
        or before.st_size > maximum_bytes
        or mode & (0o077 if private else 0o022)
    ):
        raise ValueError(f"owner-safe regular file required: {path}")
    flags = os.O_RDONLY | getattr(os, "O_CLOEXEC", 0) | getattr(os, "O_NOFOLLOW", 0)
    flags |= getattr(os, "O_NONBLOCK", 0)
    descriptor = os.open(path, flags)
    try:
        opened = os.fstat(descriptor)
        if (
            opened.st_dev != before.st_dev
            or opened.st_ino != before.st_ino
            or opened.st_uid != before.st_uid
            or opened.st_nlink != 1
            or opened.st_mode != before.st_mode
            or opened.st_size != before.st_size
        ):
            raise ValueError(f"file changed while opening: {path}")
        chunks: list[bytes] = []
        total = 0
        while True:
            block = os.read(descriptor, min(1024 * 1024, maximum_bytes + 1 - total))
            if not block:
                break
            chunks.append(block)
            total += len(block)
            if total > maximum_bytes:
                raise ValueError(f"file exceeds size bound: {path}")
        return b"".join(chunks)
    finally:
        os.close(descriptor)


def _read_json_owner(path: Path) -> tuple[dict[str, Any], bytes]:
    encoded = _open_regular_owner_file(path, maximum_bytes=MAX_JSON_BYTES, private=False)
    value = json.loads(encoded)
    if not isinstance(value, dict):
        raise ValueError(f"{path} must contain one JSON object")
    return value, encoded


def _canonical_json(value: Any) -> bytes:
    return json.dumps(
        value,
        ensure_ascii=False,
        sort_keys=True,
        separators=(",", ":"),
    ).encode("utf-8")


def _sha256_bytes(value: bytes) -> str:
    return hashlib.sha256(value).hexdigest()


def _write_json_immutable(path: Path, value: Any) -> None:
    path = _absolute_without_following(path)
    if os.path.lexists(path):
        raise ValueError(f"refusing to reuse calibration artifact path: {path}")
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.{os.getpid()}.partial")
    if os.path.lexists(temporary):
        raise ValueError(f"calibration temporary path already exists: {temporary}")
    descriptor = os.open(
        temporary,
        os.O_WRONLY
        | os.O_CREAT
        | os.O_EXCL
        | getattr(os, "O_CLOEXEC", 0)
        | getattr(os, "O_NOFOLLOW", 0),
        0o600,
    )
    try:
        encoded = json.dumps(value, indent=2, sort_keys=True, ensure_ascii=False).encode(
            "utf-8"
        ) + b"\n"
        offset = 0
        while offset < len(encoded):
            offset += os.write(descriptor, encoded[offset:])
        os.fsync(descriptor)
        os.close(descriptor)
        descriptor = -1
        os.replace(temporary, path)
        directory = os.open(path.parent, os.O_RDONLY | getattr(os, "O_CLOEXEC", 0))
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        try:
            temporary.unlink()
        except FileNotFoundError:
            pass


def _write_json_runtime_receipt(path: Path, value: Any) -> None:
    """Atomically install or rotate the fixed owner-only runtime receipt."""

    path = _absolute_without_following(path)
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    directory_flags = (
        os.O_RDONLY
        | getattr(os, "O_CLOEXEC", 0)
        | getattr(os, "O_DIRECTORY", 0)
        | getattr(os, "O_NOFOLLOW", 0)
    )
    directory = os.open(path.parent, directory_flags)
    temporary_name = f".{path.name}.{os.getpid()}.{time.time_ns()}.partial"
    descriptor = -1
    try:
        parent = os.fstat(directory)
        if (
            not stat.S_ISDIR(parent.st_mode)
            or parent.st_uid != os.geteuid()
            or stat.S_IMODE(parent.st_mode) & 0o022
        ):
            raise ValueError(
                f"owner-controlled calibration directory required: {path.parent}"
            )
        try:
            existing = os.stat(path.name, dir_fd=directory, follow_symlinks=False)
        except FileNotFoundError:
            existing = None
        if existing is not None and (
            not stat.S_ISREG(existing.st_mode)
            or existing.st_uid != os.geteuid()
            or existing.st_nlink != 1
            or stat.S_IMODE(existing.st_mode) & 0o077
        ):
            raise ValueError(f"owner-safe runtime receipt required: {path}")

        descriptor = os.open(
            temporary_name,
            os.O_WRONLY
            | os.O_CREAT
            | os.O_EXCL
            | getattr(os, "O_CLOEXEC", 0)
            | getattr(os, "O_NOFOLLOW", 0),
            0o600,
            dir_fd=directory,
        )
        encoded = json.dumps(
            value,
            indent=2,
            sort_keys=True,
            ensure_ascii=False,
        ).encode("utf-8") + b"\n"
        offset = 0
        while offset < len(encoded):
            offset += os.write(descriptor, encoded[offset:])
        os.fsync(descriptor)
        os.close(descriptor)
        descriptor = -1
        os.replace(
            temporary_name,
            path.name,
            src_dir_fd=directory,
            dst_dir_fd=directory,
        )
        os.fsync(directory)
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        try:
            os.unlink(temporary_name, dir_fd=directory)
        except FileNotFoundError:
            pass
        os.close(directory)


def _f32(value: float) -> float:
    return struct.unpack(">f", struct.pack(">f", float(value)))[0]


def _next_down_f32(value: float) -> float:
    value = _f32(value)
    if math.isnan(value) or value == -math.inf:
        return value
    if value == 0.0:
        return -struct.unpack(">f", struct.pack(">I", 1))[0]
    bits = struct.unpack(">I", struct.pack(">f", value))[0]
    bits = bits - 1 if value > 0.0 else bits + 1
    return struct.unpack(">f", struct.pack(">I", bits))[0]


def _inclusive_lower_f32(value: float, *, floor: float) -> float:
    quantized = _f32(value)
    if quantized > value:
        quantized = _next_down_f32(quantized)
    return max(floor, _next_down_f32(quantized))


def _normalise(values: Iterable[float]) -> tuple[float, ...] | None:
    vector = tuple(_f32(value) for value in values)
    norm = math.sqrt(sum(float(value) ** 2 for value in vector))
    if not math.isfinite(norm) or norm <= sys.float_info.epsilon:
        return None
    return tuple(_f32(float(value) / norm) for value in vector)


def _cosine(left: Iterable[float], right: Iterable[float]) -> float:
    total = _f32(0.0)
    for left_value, right_value in zip(left, right, strict=True):
        product = _f32(_f32(left_value) * _f32(right_value))
        total = _f32(total + product)
    return min(1.0, max(-1.0, total))


def extract_source_features(pcm: Iterable[int]) -> tuple[float, ...] | None:
    """Mirror ``eevee_voice::source::extract_source_features`` at 16 kHz."""

    integer_samples = tuple(pcm)
    if len(integer_samples) < 2:
        return None
    samples = tuple(float(sample) / 32_768.0 for sample in integer_samples)
    rms = math.sqrt(sum(value * value for value in samples) / len(samples))
    if not math.isfinite(rms) or rms <= 1e-7:
        return None
    peak = max(abs(value) for value in samples)
    dc = sum(samples) / len(samples)
    zero_crossings = sum(
        (left >= 0.0) != (right >= 0.0)
        for left, right in zip(samples[:-1], samples[1:], strict=True)
    ) / (len(samples) - 1)
    clipping = sum(abs(value) >= 0.99 for value in samples) / len(samples)

    frame_size = SOURCE_SAMPLE_RATE * SOURCE_FRAME_MS // 1_000
    frame_rms = [
        math.sqrt(sum(value * value for value in frame) / len(frame))
        for offset in range(0, len(samples), frame_size)
        if len(frame := samples[offset : offset + frame_size]) == frame_size
    ]
    if not frame_rms:
        frame_rms.append(rms)
    frame_rms.sort()
    frame_mean = sum(frame_rms) / len(frame_rms)
    frame_std = math.sqrt(
        sum((value - frame_mean) ** 2 for value in frame_rms) / len(frame_rms)
    )

    def percentile(fraction: float) -> float:
        index = math.floor((len(frame_rms) - 1) * fraction + 0.5)
        return frame_rms[index]

    features = [
        math.log(rms + 1e-9),
        peak / rms,
        zero_crossings,
        clipping,
        abs(dc),
        math.log(frame_mean + 1e-9),
        frame_std / (frame_mean + 1e-9),
        math.log(percentile(0.9) + 1e-9) - math.log(percentile(0.1) + 1e-9),
    ]
    denominator = len(samples) - 1
    windowed = tuple(
        sample
        * (0.5 - 0.5 * math.cos(2.0 * math.pi * index / denominator))
        for index, sample in enumerate(samples)
    )
    for frequency in FREQUENCIES_HZ:
        omega = 2.0 * math.pi * frequency / SOURCE_SAMPLE_RATE
        coefficient = 2.0 * math.cos(omega)
        previous = 0.0
        before_previous = 0.0
        for sample in windowed:
            current = sample + coefficient * previous - before_previous
            before_previous = previous
            previous = current
        power = (
            previous * previous
            + before_previous * before_previous
            - coefficient * previous * before_previous
        )
        features.append(math.log(max(0.0, power) / len(samples) + 1e-12))
    quantized = tuple(_f32(value) for value in features)
    if len(quantized) != SOURCE_FEATURE_DIMENSIONS or not all(
        math.isfinite(value) for value in quantized
    ):
        return None
    return quantized


def _read_pcm_sample(case: dict[str, Any], base: Path) -> PcmSample:
    path = Path(case["recording_path"]).expanduser()
    if not path.is_absolute():
        path = base / path
    path = _absolute_without_following(path)
    resolved = path.resolve(strict=True)
    if resolved == REPOSITORY_ROOT or REPOSITORY_ROOT in resolved.parents:
        raise ValueError(f"{case['id']}: raw calibration audio cannot be in the repository")
    encoded = _open_regular_owner_file(path, maximum_bytes=MAX_AUDIO_BYTES, private=True)
    if _sha256_bytes(encoded) != case["recording_sha256"]:
        raise ValueError(f"{case['id']}: recording hash changed before calibration")
    with wave.open(io.BytesIO(encoded), "rb") as recording:
        if (
            recording.getnchannels() != 1
            or recording.getsampwidth() != 2
            or recording.getframerate() != SOURCE_SAMPLE_RATE
            or recording.getcomptype() != "NONE"
            or recording.getnframes() <= 0
        ):
            raise ValueError(
                f"{case['id']}: calibration requires nonempty 16 kHz mono PCM16 WAV"
            )
        frames = recording.readframes(recording.getnframes())
    if len(frames) % 2:
        raise ValueError(f"{case['id']}: PCM byte count is invalid")
    pcm = struct.unpack(f"<{len(frames) // 2}h", frames)
    source = case["expected"]["source"]
    if source not in REQUIRED_SOURCES:
        raise ValueError(f"{case['id']}: unsupported calibration source {source!r}")
    return PcmSample(case_id=case["id"], source=source, pcm=tuple(pcm))


def _preprocessor(samples: list[FeatureSample]) -> tuple[tuple[float, ...], tuple[float, ...]]:
    if not samples:
        raise ValueError("source calibration sample set is empty")
    means = tuple(
        _f32(sum(sample.features[index] for sample in samples) / len(samples))
        for index in range(SOURCE_FEATURE_DIMENSIONS)
    )
    scales = tuple(
        _f32(
            math.sqrt(
                sum(
                    (float(sample.features[index]) - float(means[index])) ** 2
                    for sample in samples
                )
                / len(samples)
            )
        )
        for index in range(SOURCE_FEATURE_DIMENSIONS)
    )
    return means, scales


def _standardise(
    features: Iterable[float],
    means: Iterable[float],
    scales: Iterable[float],
) -> tuple[float, ...] | None:
    standardized = []
    for value, mean, scale in zip(features, means, scales, strict=True):
        scale = _f32(scale)
        if scale <= F32_EPSILON:
            standardized.append(0.0)
        else:
            difference = _f32(_f32(value) - _f32(mean))
            standardized.append(_f32(difference / scale))
    return _normalise(standardized)


def _fit_vectors(
    samples: list[FeatureSample],
) -> tuple[tuple[float, ...], tuple[float, ...], dict[str, tuple[float, ...]]]:
    means, scales = _preprocessor(samples)
    grouped: dict[str, list[tuple[float, ...]]] = {source: [] for source in REQUIRED_SOURCES}
    for sample in samples:
        unit = _standardise(sample.features, means, scales)
        if unit is None:
            raise ValueError(f"{sample.case_id}: standardized source features collapsed")
        grouped[sample.source].append(unit)
    if any(not grouped[source] for source in REQUIRED_SOURCES):
        raise ValueError("source calibration classes are incomplete")
    centroids: dict[str, tuple[float, ...]] = {}
    for source in REQUIRED_SOURCES:
        centroid = _normalise(
            sum(vector[index] for vector in grouped[source]) / len(grouped[source])
            for index in range(SOURCE_FEATURE_DIMENSIONS)
        )
        if centroid is None:
            raise ValueError(f"{source}: calibration centroid collapsed")
        centroids[source] = centroid
    return means, scales, centroids


def _scores(
    sample: FeatureSample,
    means: tuple[float, ...],
    scales: tuple[float, ...],
    centroids: dict[str, tuple[float, ...]],
) -> dict[str, float]:
    unit = _standardise(sample.features, means, scales)
    if unit is None:
        raise ValueError(f"{sample.case_id}: standardized source features collapsed")
    return {source: _cosine(unit, centroids[source]) for source in REQUIRED_SOURCES}


def fit_operating_point(samples: list[FeatureSample], minimum_audio_ms: int) -> dict[str, Any]:
    """Fit and leave-one-recording-out test one candidate operating point."""

    counts = {source: sum(sample.source == source for sample in samples) for source in REQUIRED_SOURCES}
    if any(counts[source] < 2 for source in REQUIRED_SOURCES):
        raise ValueError("at least two independent recordings per source are required")
    held_out: list[dict[str, Any]] = []
    true_scores: dict[str, list[float]] = {source: [] for source in REQUIRED_SOURCES}
    margins: list[float] = []
    for index, sample in enumerate(samples):
        training = samples[:index] + samples[index + 1 :]
        means, scales, centroids = _fit_vectors(training)
        scores = _scores(sample, means, scales, centroids)
        true_score = scores[sample.source]
        runner_up = max(score for source, score in scores.items() if source != sample.source)
        margin = _f32(true_score - runner_up)
        predicted = max(REQUIRED_SOURCES, key=lambda source: scores[source])
        passed = predicted == sample.source and margin > 0.0
        held_out.append(
            {
                "id": sample.case_id,
                "source": sample.source,
                "predicted": predicted,
                "true_similarity": true_score,
                "margin": margin,
                "passed": passed,
            }
        )
        if not passed:
            raise ValueError(
                f"{sample.case_id}: held-out source predicted {predicted} with margin {margin}"
            )
        true_scores[sample.source].append(true_score)
        margins.append(margin)

    means, scales, centroids = _fit_vectors(samples)
    full_fit: list[dict[str, Any]] = []
    for sample in samples:
        scores = _scores(sample, means, scales, centroids)
        true_score = scores[sample.source]
        runner_up = max(score for source, score in scores.items() if source != sample.source)
        margin = _f32(true_score - runner_up)
        predicted = max(REQUIRED_SOURCES, key=lambda source: scores[source])
        if predicted != sample.source or margin <= 0.0:
            raise ValueError(f"{sample.case_id}: full-fit source operating point is not separated")
        true_scores[sample.source].append(true_score)
        margins.append(margin)
        full_fit.append(
            {
                "id": sample.case_id,
                "source": sample.source,
                "predicted": predicted,
                "true_similarity": true_score,
                "margin": margin,
                "passed": True,
            }
        )

    class_thresholds = {
        source: _inclusive_lower_f32(min(true_scores[source]), floor=-1.0)
        for source in REQUIRED_SOURCES
    }
    minimum_margin = _inclusive_lower_f32(min(margins), floor=0.0)
    classes = [
        {
            "source": source,
            "centroid": list(centroids[source]),
            "minimum_similarity": class_thresholds[source],
        }
        for source in REQUIRED_SOURCES
    ]
    for sample in samples:
        scores = _scores(sample, means, scales, centroids)
        ordered = sorted(scores.items(), key=lambda entry: entry[1], reverse=True)
        best_source, best_similarity = ordered[0]
        if (
            best_source != sample.source
            or best_similarity < class_thresholds[best_source]
            or _f32(best_similarity - ordered[1][1]) < minimum_margin
        ):
            raise ValueError(f"{sample.case_id}: derived threshold rejects its training evidence")

    return {
        "minimum_audio_ms": minimum_audio_ms,
        "feature_mean": list(means),
        "feature_scale": list(scales),
        "classes": classes,
        "minimum_margin": minimum_margin,
        "case_count": len(samples),
        "source_counts": counts,
        "leave_one_recording_out": held_out,
        "full_fit": full_fit,
        "minimum_held_out_margin": min(item["margin"] for item in held_out),
        "minimum_full_fit_margin": min(item["margin"] for item in full_fit),
    }


def _evaluate_window(samples: list[PcmSample], duration_ms: int) -> dict[str, Any]:
    sample_count = SOURCE_SAMPLE_RATE * duration_ms // 1_000
    featured: list[FeatureSample] = []
    for sample in samples:
        if len(sample.pcm) < sample_count:
            return {
                "minimum_audio_ms": duration_ms,
                "passed": False,
                "failure": f"{sample.case_id}: recording is shorter than the candidate window",
            }
        features = extract_source_features(sample.pcm[-sample_count:])
        if features is None:
            return {
                "minimum_audio_ms": duration_ms,
                "passed": False,
                "failure": f"{sample.case_id}: source features are unavailable",
            }
        featured.append(FeatureSample(sample.case_id, sample.source, features))
    try:
        fitted = fit_operating_point(featured, duration_ms)
    except ValueError as error:
        return {
            "minimum_audio_ms": duration_ms,
            "passed": False,
            "failure": str(error),
        }
    return {
        "minimum_audio_ms": duration_ms,
        "passed": True,
        "case_count": fitted["case_count"],
        "source_counts": fitted["source_counts"],
        "minimum_held_out_margin": fitted["minimum_held_out_margin"],
        "minimum_full_fit_margin": fitted["minimum_full_fit_margin"],
        "operating_point": fitted,
    }


def _validate_reviewed_acceptance(
    acceptance: dict[str, Any],
    digest: str,
) -> None:
    if not REAL_ENVIRONMENT.valid_acceptance(acceptance, digest):
        raise ValueError("a reviewed owner acceptance bound to this recording set is required")


def derive_artifacts(
    results: dict[str, Any],
    results_base: Path,
    acceptance: dict[str, Any],
    acceptance_encoded: bytes,
) -> tuple[dict[str, Any] | None, dict[str, Any]]:
    errors = REAL_ENVIRONMENT.validate(results, results_base)
    if errors:
        raise ValueError("real-room results are not review-complete: " + "; ".join(errors))
    recording_set_sha256 = REAL_ENVIRONMENT.canonical_recording_set(results)
    _validate_reviewed_acceptance(acceptance, recording_set_sha256)
    samples = [_read_pcm_sample(case, results_base) for case in results["cases"]]
    source_counts = {
        source: sum(sample.source == source for sample in samples)
        for source in REQUIRED_SOURCES
    }
    if any(source_counts[source] < 2 for source in REQUIRED_SOURCES):
        raise ValueError("at least two reviewed recordings per required source are required")
    shortest_ms = min(len(sample.pcm) * 1_000 // SOURCE_SAMPLE_RATE for sample in samples)
    candidate_windows = [
        duration
        for duration in CANDIDATE_WINDOWS_MS
        if duration <= min(shortest_ms, MAX_ANALYSIS_MS)
    ]
    if len(candidate_windows) < 2:
        raise ValueError("recordings must support at least two calibrated analysis windows")
    evaluations = [_evaluate_window(samples, duration) for duration in candidate_windows]

    selected: dict[str, Any] | None = None
    passing_suffix = True
    for evaluation in reversed(evaluations):
        passing_suffix = passing_suffix and evaluation["passed"] is True
        if passing_suffix:
            selected = evaluation

    acceptance_sha256 = _sha256_bytes(acceptance_encoded)
    evidence: dict[str, Any] = {
        "schema_version": 1,
        "suite_id": "eevee_voice_source_calibration_derivation",
        "status": "separable_unreviewed" if selected else "not_separable",
        "feature_extractor": SOURCE_FEATURE_EXTRACTOR,
        "recording_set_sha256": recording_set_sha256,
        "acceptance_sha256": acceptance_sha256,
        "case_count": len(samples),
        "required_sources": list(REQUIRED_SOURCES),
        "source_counts": source_counts,
        "candidate_windows": [
            {key: value for key, value in evaluation.items() if key != "operating_point"}
            for evaluation in evaluations
        ],
        "selected_minimum_audio_ms": (
            selected["minimum_audio_ms"] if selected is not None else None
        ),
        "raw_audio_embedded": False,
        "runtime_install_performed": False,
    }
    if selected is None:
        return None, evidence

    operating_point = selected["operating_point"]
    evidence["selected_operating_point"] = {
        "minimum_margin": operating_point["minimum_margin"],
        "classes": [
            {
                "source": entry["source"],
                "minimum_similarity": entry["minimum_similarity"],
            }
            for entry in operating_point["classes"]
        ],
        "leave_one_recording_out": operating_point["leave_one_recording_out"],
        "full_fit": operating_point["full_fit"],
    }
    derivation_sha256 = _sha256_bytes(_canonical_json(evidence))
    draft = {
        "schema_version": 1,
        "suite_id": "eevee_voice_source_calibration",
        "status": "unreviewed",
        "environment": results["environment"],
        "recording_set_sha256": recording_set_sha256,
        "acceptance_sha256": acceptance_sha256,
        "derivation_sha256": derivation_sha256,
        "reviewed_at_unix_ms": 0,
        "reviewed_by_owner": False,
        "case_count": len(samples),
        "required_sources": list(REQUIRED_SOURCES),
        "calibration": {
            "benchmark_receipt": f"sha256:{acceptance_sha256}",
            "feature_extractor": SOURCE_FEATURE_EXTRACTOR,
            "feature_mean": operating_point["feature_mean"],
            "feature_scale": operating_point["feature_scale"],
            "classes": operating_point["classes"],
            "minimum_margin": operating_point["minimum_margin"],
            "minimum_audio_ms": operating_point["minimum_audio_ms"],
        },
    }
    return draft, evidence


def _runtime_calibration_path() -> Path:
    return Path.home() / (
        "Library/Application Support/com.eevee.desktop/"
        "voice-source-calibration.reviewed.json"
    )


def _refuse_runtime_install(output: Path) -> None:
    if _absolute_without_following(output) == _absolute_without_following(
        _runtime_calibration_path()
    ):
        raise ValueError("this tool never installs a runtime calibration")


def run_derive(args: argparse.Namespace) -> int:
    results_path = _absolute_without_following(Path(args.results))
    acceptance_path = _absolute_without_following(Path(args.acceptance))
    output = _absolute_without_following(Path(args.output))
    evidence_output = _absolute_without_following(Path(args.evidence_output))
    _refuse_runtime_install(output)
    results, _ = _read_json_owner(results_path)
    acceptance, acceptance_encoded = _read_json_owner(acceptance_path)
    draft, evidence = derive_artifacts(
        results,
        results_path.parent,
        acceptance,
        acceptance_encoded,
    )
    _write_json_immutable(evidence_output, evidence)
    if draft is None:
        print("SOURCE CALIBRATION NOT SEPARABLE; evidence written, no draft emitted")
        print(f"evidence: {evidence_output}")
        return 1
    _write_json_immutable(output, draft)
    print(
        "SOURCE CALIBRATION DRAFTED; owner review still required; "
        "runtime installation not performed"
    )
    print(f"draft: {output}")
    print(f"evidence: {evidence_output}")
    return 0


def run_review(args: argparse.Namespace) -> int:
    if args.owner_confirmation != OWNER_REVIEW_CONFIRMATION:
        raise ValueError("exact Connor calibration-review confirmation is required")
    results_path = _absolute_without_following(Path(args.results))
    acceptance_path = _absolute_without_following(Path(args.acceptance))
    draft_path = _absolute_without_following(Path(args.draft))
    evidence_path = _absolute_without_following(Path(args.evidence))
    output = _absolute_without_following(Path(args.output))
    _refuse_runtime_install(output)
    results, _ = _read_json_owner(results_path)
    acceptance, acceptance_encoded = _read_json_owner(acceptance_path)
    supplied_draft, _ = _read_json_owner(draft_path)
    supplied_evidence, _ = _read_json_owner(evidence_path)
    expected_draft, expected_evidence = derive_artifacts(
        results,
        results_path.parent,
        acceptance,
        acceptance_encoded,
    )
    if expected_draft is None:
        raise ValueError("non-separable source evidence cannot be reviewed into activation")
    if supplied_evidence != expected_evidence:
        raise ValueError("source calibration derivation evidence changed before review")
    if supplied_draft != expected_draft:
        raise ValueError("source calibration draft changed before review")
    if supplied_draft["derivation_sha256"] != _sha256_bytes(
        _canonical_json(supplied_evidence)
    ):
        raise ValueError("source calibration evidence hash is invalid")
    reviewed = dict(supplied_draft)
    reviewed["status"] = "reviewed"
    reviewed["reviewed_at_unix_ms"] = int(time.time() * 1_000)
    reviewed["reviewed_by_owner"] = True
    _write_json_immutable(output, reviewed)
    print("SOURCE CALIBRATION REVIEWED; runtime installation not performed")
    print(f"reviewed receipt: {output}")
    return 0


def install_reviewed_receipt(
    *,
    results: dict[str, Any],
    results_base: Path,
    acceptance: dict[str, Any],
    acceptance_encoded: bytes,
    supplied_reviewed: dict[str, Any],
    supplied_evidence: dict[str, Any],
    destination: Path,
) -> None:
    expected_draft, expected_evidence = derive_artifacts(
        results,
        results_base,
        acceptance,
        acceptance_encoded,
    )
    if expected_draft is None:
        raise ValueError("non-separable source evidence cannot be installed")
    if supplied_evidence != expected_evidence:
        raise ValueError("source calibration derivation evidence changed before installation")
    if supplied_reviewed.get("status") != "reviewed":
        raise ValueError("only a reviewed source calibration receipt may be installed")
    if supplied_reviewed.get("reviewed_by_owner") is not True:
        raise ValueError("source calibration owner review is missing")
    reviewed_at = supplied_reviewed.get("reviewed_at_unix_ms")
    if (
        not isinstance(reviewed_at, int)
        or isinstance(reviewed_at, bool)
        or not 0 < reviewed_at <= 2**64 - 1
    ):
        raise ValueError("source calibration review timestamp is invalid")
    expected_reviewed = dict(expected_draft)
    expected_reviewed["status"] = "reviewed"
    expected_reviewed["reviewed_by_owner"] = True
    expected_reviewed["reviewed_at_unix_ms"] = reviewed_at
    if supplied_reviewed != expected_reviewed:
        raise ValueError("reviewed source calibration changed after derivation")
    _write_json_runtime_receipt(destination, supplied_reviewed)
    installed, installed_encoded = _read_json_owner(destination)
    installed_metadata = os.lstat(destination)
    if (
        installed != supplied_reviewed
        or not stat.S_ISREG(installed_metadata.st_mode)
        or installed_metadata.st_uid != os.geteuid()
        or installed_metadata.st_nlink != 1
        or stat.S_IMODE(installed_metadata.st_mode) != 0o600
        or _sha256_bytes(installed_encoded)
        != _sha256_bytes(
            json.dumps(
                supplied_reviewed,
                indent=2,
                sort_keys=True,
                ensure_ascii=False,
            ).encode("utf-8")
            + b"\n"
        )
    ):
        raise ValueError("installed source calibration verification failed")


def run_install(args: argparse.Namespace) -> int:
    if args.owner_confirmation != OWNER_INSTALL_CONFIRMATION:
        raise ValueError("exact Connor calibration-install confirmation is required")
    results_path = _absolute_without_following(Path(args.results))
    acceptance_path = _absolute_without_following(Path(args.acceptance))
    reviewed_path = _absolute_without_following(Path(args.reviewed))
    evidence_path = _absolute_without_following(Path(args.evidence))
    results, _ = _read_json_owner(results_path)
    acceptance, acceptance_encoded = _read_json_owner(acceptance_path)
    reviewed, _ = _read_json_owner(reviewed_path)
    evidence, _ = _read_json_owner(evidence_path)
    destination = _runtime_calibration_path()
    install_reviewed_receipt(
        results=results,
        results_base=results_path.parent,
        acceptance=acceptance,
        acceptance_encoded=acceptance_encoded,
        supplied_reviewed=reviewed,
        supplied_evidence=evidence,
        destination=destination,
    )
    print("SOURCE CALIBRATION INSTALLED; desktop restart still required and was not performed")
    print(f"installed receipt: {destination}")
    return 0


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    commands = root.add_subparsers(dest="command", required=True)
    derive = commands.add_parser("derive", help="derive an invalid-until-reviewed draft")
    derive.add_argument("--results", required=True)
    derive.add_argument("--acceptance", required=True)
    derive.add_argument("--output", required=True)
    derive.add_argument("--evidence-output", required=True)
    review = commands.add_parser("review", help="recompute and explicitly review a draft")
    review.add_argument("--results", required=True)
    review.add_argument("--acceptance", required=True)
    review.add_argument("--draft", required=True)
    review.add_argument("--evidence", required=True)
    review.add_argument("--owner-confirmation", required=True)
    review.add_argument("--output", required=True)
    install = commands.add_parser(
        "install",
        help="explicitly install one recomputed reviewed receipt without restarting the app",
    )
    install.add_argument("--results", required=True)
    install.add_argument("--acceptance", required=True)
    install.add_argument("--reviewed", required=True)
    install.add_argument("--evidence", required=True)
    install.add_argument("--owner-confirmation", required=True)
    return root


def main(argv: list[str] | None = None) -> int:
    args = parser().parse_args(argv)
    try:
        if args.command == "derive":
            return run_derive(args)
        if args.command == "review":
            return run_review(args)
        return run_install(args)
    except (OSError, ValueError, json.JSONDecodeError, wave.Error) as error:
        print(f"source calibration refused: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
