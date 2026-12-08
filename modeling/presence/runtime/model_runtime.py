"""Shared, swappable foundation-model loading for E.E.V.E. evaluations.

The old evaluators embedded Qwen3-8B in every file and required an adapter
directory.  That made a clean foundation-model baseline impossible and made a
foundation migration look like a dozen unrelated code changes.  All evaluators
now accept ``EEVEE_BASE_MODEL`` and the checkpoint sentinel ``__base__``.
"""

from __future__ import annotations

import os
import hashlib
import json
import subprocess
from collections.abc import Mapping
from pathlib import Path

import mlx.core as mx
from mlx_lm import load

from eval_generation import RemoteEvalModel, RemoteEvalTokenizer
from heavy_compute_guard import (
    ResourceSnapshot,
    current_snapshot,
    swap_headroom_is_below,
)


DEFAULT_BASE_MODEL = "mlx-community/Qwen3-8B-4bit"
BASE_CHECKPOINTS = {"__base__", "base", "none", "-"}
GIB = 1024**3
DEFAULT_MLX_MEMORY_LIMIT_BYTES = 7 * GIB
DEFAULT_MLX_CACHE_LIMIT_BYTES = 256 * 1024**2
DEFAULT_MLX_WIRED_LIMIT_BYTES = 0
MAX_MLX_FRACTION_OF_PHYSICAL = 0.30
MIN_EVAL_SWAP_HEADROOM_BYTES = 512 * 1024**2
DEFAULT_MODEL_LOAD_MIN_FREE_PERCENT = 60.0
DEFAULT_MODEL_LOAD_MAX_LOAD_PER_CPU = 0.75
DEFAULT_MODEL_LOAD_MAX_SWAP_USED_BYTES = 2 * GIB
DEFAULT_MODEL_LOAD_MIN_SWAP_FREE_BYTES = MIN_EVAL_SWAP_HEADROOM_BYTES
_CONFIGURED_MLX_LIMITS: tuple[int, int, int] | None = None
_ORIGINAL_SET_WIRED_LIMIT = mx.set_wired_limit


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def model_load_limits(
    environ: Mapping[str, str] | None = None,
) -> tuple[float, float, int, int]:
    """Resolve the direct-load guard, retaining conservative defaults.

    The outer resource controller may deliberately use a different measured
    envelope (for example during Connor-authorized overnight work).  Explicit
    environment bindings let the in-process loader honor that same envelope
    instead of silently re-applying unrelated hard-coded limits.
    """
    values = environ if environ is not None else os.environ
    try:
        minimum_free = float(
            values.get(
                "EEVEE_MODEL_LOAD_MIN_FREE_PERCENT",
                str(DEFAULT_MODEL_LOAD_MIN_FREE_PERCENT),
            )
        )
        maximum_load = float(
            values.get(
                "EEVEE_MODEL_LOAD_MAX_LOAD_PER_CPU",
                str(DEFAULT_MODEL_LOAD_MAX_LOAD_PER_CPU),
            )
        )
        maximum_swap_used = int(
            values.get(
                "EEVEE_MODEL_LOAD_MAX_SWAP_USED_BYTES",
                str(DEFAULT_MODEL_LOAD_MAX_SWAP_USED_BYTES),
            )
        )
        minimum_swap_free = int(
            values.get(
                "EEVEE_MODEL_LOAD_MIN_SWAP_FREE_BYTES",
                str(DEFAULT_MODEL_LOAD_MIN_SWAP_FREE_BYTES),
            )
        )
    except ValueError as error:
        raise ValueError("model-load resource limits must be numeric") from error
    if not 0.0 <= minimum_free <= 100.0:
        raise ValueError("model-load minimum free-memory percentage must be within [0, 100]")
    if maximum_load <= 0.0:
        raise ValueError("model-load maximum load per CPU must be positive")
    if minimum_swap_free < 0 or maximum_swap_used < 0:
        raise ValueError("model-load swap limits must be nonnegative")
    return minimum_free, maximum_load, maximum_swap_used, minimum_swap_free


def assert_model_load_safe(
    snapshot: ResourceSnapshot | None = None,
    environ: Mapping[str, str] | None = None,
) -> ResourceSnapshot:
    observed = snapshot or current_snapshot()
    minimum_free, maximum_load, maximum_swap_used, minimum_swap_free = (
        model_load_limits(environ)
    )
    errors = []
    if observed.memory_free_percent < minimum_free:
        errors.append("memory free percentage is below the configured minimum")
    if observed.load_per_cpu > maximum_load:
        errors.append("one-minute load per CPU exceeds the configured maximum")
    if observed.swap_used_bytes > maximum_swap_used:
        errors.append("swap use exceeds the configured maximum")
    # macOS grows and shrinks its reported swap pool dynamically. Requiring a
    # fixed 4 GiB of *reported* free swap can therefore reject an otherwise
    # idle machine whose entire current pool is only 3 GiB. Keep a concrete
    # emergency margin and separately cap swap already in use.
    if swap_headroom_is_below(observed, minimum_swap_free):
        errors.append("swap headroom is below the configured minimum")
    if errors:
        raise RuntimeError("model load blocked: " + "; ".join(errors))
    return observed


def physical_memory_bytes() -> int:
    completed = subprocess.run(
        ["/usr/sbin/sysctl", "-n", "hw.memsize"],
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if completed.returncode != 0:
        return 20 * GIB
    return int(completed.stdout.strip())


def resolved_mlx_limits(
    physical_bytes: int,
    environ: Mapping[str, str] | None = None,
) -> tuple[int, int]:
    values = environ if environ is not None else os.environ
    maximum = int(physical_bytes * MAX_MLX_FRACTION_OF_PHYSICAL)
    memory_limit = int(
        values.get(
            "EEVEE_MLX_MEMORY_LIMIT_BYTES",
            str(min(DEFAULT_MLX_MEMORY_LIMIT_BYTES, maximum)),
        )
    )
    cache_limit = int(
        values.get("EEVEE_MLX_CACHE_LIMIT_BYTES", str(DEFAULT_MLX_CACHE_LIMIT_BYTES))
    )
    if memory_limit <= 0 or memory_limit > maximum:
        raise ValueError(
            "MLX evaluation limit must be positive and no more than 30% of physical memory"
        )
    if cache_limit < 0 or cache_limit > memory_limit:
        raise ValueError("MLX evaluation cache limit must be nonnegative and within its memory limit")
    return memory_limit, cache_limit


def resolved_mlx_wired_limit(
    memory_limit: int,
    environ: Mapping[str, str] | None = None,
) -> int:
    """Keep model memory pageable unless an explicit smaller wired cap is proven.

    A wired limit is resident memory, not an allocator ceiling. Wiring the full
    allocator budget displaced other applications into swap during the guarded
    full benchmark even though the MLX allocation itself remained in bounds.
    The outer watchdog already enforces the allocator, RSS, free-memory, and
    swap ceilings, so evaluation defaults to the MLX pageable behavior.
    """
    values = environ if environ is not None else os.environ
    wired_limit = int(
        values.get(
            "EEVEE_MLX_WIRED_LIMIT_BYTES",
            str(DEFAULT_MLX_WIRED_LIMIT_BYTES),
        )
    )
    if wired_limit < 0 or wired_limit > memory_limit:
        raise ValueError(
            "MLX wired limit must be nonnegative and within the memory limit"
        )
    return wired_limit


def configure_mlx_resource_envelope() -> tuple[int, int, int]:
    global _CONFIGURED_MLX_LIMITS
    memory_limit, cache_limit = resolved_mlx_limits(physical_memory_bytes())
    wired_limit = resolved_mlx_wired_limit(memory_limit)
    configured = (memory_limit, cache_limit, wired_limit)
    if _CONFIGURED_MLX_LIMITS is not None:
        if _CONFIGURED_MLX_LIMITS != configured:
            raise RuntimeError("MLX resource limits cannot change after model loading begins")
        return configured
    mx.set_memory_limit(memory_limit)
    mx.set_cache_limit(cache_limit)
    _ORIGINAL_SET_WIRED_LIMIT(wired_limit)

    def capped_wired_limit(requested: int) -> int:
        return _ORIGINAL_SET_WIRED_LIMIT(
            min(max(int(requested), 0), wired_limit)
        )

    mx.set_wired_limit = capped_wired_limit
    _CONFIGURED_MLX_LIMITS = configured
    return configured


def base_model() -> str:
    return os.environ.get("EEVEE_BASE_MODEL", DEFAULT_BASE_MODEL)


def base_model_revision() -> str | None:
    value = os.environ.get("EEVEE_BASE_MODEL_REVISION")
    return value.strip() if value and value.strip() else None


def foundation_model(adapter: Path | None) -> str:
    """Return the model the adapter was actually trained against.

    Adapter weights are not portable between foundations.  Reading their own
    configuration keeps old Qwen3 adapters usable while allowing Qwen3.5 to be
    promoted without a global hard-coded loader switch.
    """
    if adapter is not None:
        config = adapter / "adapter_config.json"
        if config.is_file():
            import json

            model = json.loads(config.read_text()).get("model")
            if isinstance(model, str) and model.strip():
                return model.strip()
    return base_model()


def foundation_revision(adapter: Path | None) -> str | None:
    if adapter is not None:
        config = adapter / "adapter_config.json"
        if config.is_file():
            import json

            revision = json.loads(config.read_text()).get("foundation_revision")
            if isinstance(revision, str) and revision.strip():
                return revision.strip()
    return base_model_revision() if adapter is None else None


def foundation_load_source(adapter: Path | None) -> str:
    """Resolve a revision-bound model to its exact cached snapshot."""
    model = foundation_model(adapter)
    revision = foundation_revision(adapter)
    if revision is None:
        return model
    from huggingface_hub import snapshot_download

    snapshot = snapshot_download(
        repo_id=model,
        revision=revision,
        local_files_only=True,
    )
    if adapter is not None:
        receipt_path = adapter / "candidate-receipt.json"
        if receipt_path.is_file():
            receipt = json.loads(receipt_path.read_text())
            expected = receipt.get("foundation_weights_sha256")
            if not isinstance(expected, dict) or not expected:
                raise RuntimeError("revision-bound candidate lacks foundation weight evidence")
            snapshot_path = Path(snapshot).resolve()
            for filename, digest in expected.items():
                if (
                    not isinstance(filename, str)
                    or Path(filename).name != filename
                    or not isinstance(digest, str)
                    or len(digest) != 64
                ):
                    raise RuntimeError("candidate foundation weight evidence is invalid")
                path = snapshot_path / filename
                if not path.is_file():
                    raise RuntimeError(f"cached foundation weight is missing: {filename}")
                observed = sha256_file(path)
                if observed != digest:
                    raise RuntimeError(f"cached foundation weight digest mismatch: {filename}")
    return snapshot


def resolve_adapter(value: str, brain: Path) -> Path | None:
    if value.strip().lower() in BASE_CHECKPOINTS:
        return None
    path = Path(value).expanduser()
    if not path.is_absolute():
        path = brain / path
    if not path.is_dir():
        raise FileNotFoundError(f"no such adapter: {path}")
    return path


def candidate_name(adapter: Path | None) -> str:
    return adapter.name if adapter is not None else f"base:{foundation_model(None)}"


def candidate_identity(adapter: Path | None) -> dict[str, str | None]:
    return {
        "foundation_model": foundation_model(adapter),
        "foundation_revision": foundation_revision(adapter),
        "adapter_path": str(adapter.resolve()) if adapter is not None else None,
    }


def load_candidate(adapter: Path | None):
    remote_socket = os.environ.get("EEVEE_EVAL_SOCKET")
    if remote_socket:
        identity = candidate_identity(adapter)
        remote = RemoteEvalModel(remote_socket, identity)
        remote.verify_identity()
        return remote, RemoteEvalTokenizer(remote)
    assert_model_load_safe()
    configure_mlx_resource_envelope()
    model = foundation_load_source(adapter)
    if adapter is None:
        return load(model)
    return load(model, adapter_path=str(adapter))
