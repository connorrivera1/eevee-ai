# EEVEE-BENCH

EEVEE-BENCH is the release gate for E.E.V.E.E. checkpoints. A training log,
falling loss, or usable adapter directory is not a passing receipt.

The benchmark combines deterministic runtime tests, held-out model behavior,
and case-level receipts from stable computer-use, MyMeridian, and RankForge
environments. Missing stable-environment evidence makes the run incomplete; it
is never converted into a zero or silently skipped.

The full manifest currently contains 35 suites and 16 release gates. Ambient
voice and emergency behavior each have two layers: deterministic simulated
control-plane scenarios run on every checkpoint, while real-room voice and
installed emergency-readiness receipts remain mandatory. A perfect simulation
does not substitute for Connor's environment, calibrated speaker/addressee
thresholds, or an audited communication route.

Protocol 2.0 adds exact Codex/Sol lifecycle, channel-invariant messaging, and
authorized multi-alias email-reference suites. It binds every model-behavior evaluator to the candidate dataset's
serving prompt, explicitly disables hidden-thinking output, and evaluates exact
arithmetic through the same `eevee.code.run` route used at runtime. Reasoning,
tool selection, coding/debugging, computer use, and memory/reference resolution
are scored as distinct gates so one strong subsystem cannot hide another. Each
run also fingerprints the manifest, runner, evaluator dependency graph, and
tested Rust control-plane sources; comparisons are rejected if that executable
protocol differs. First-action tool cases follow the current registry's safety
boundaries instead of rewarding stale aliases or irreversible action before
identification. Every model case uses one deterministic argmax generation;
coverage comes from distinct held-out cases rather than repeated sampler noise.
For the canonical tool holdout, candidate prompt binding replaces only the
validated legacy system prefix and preserves each case's trusted runtime-context
suffix.

## Run contract

```sh
python3 bench/eevee-bench/run.py validate

python3 bench/eevee-bench/run.py run \
  --checkpoint adapters-v7-10000 \
  --dataset data/v11-reliability \
  --foundation-model mlx-community/Qwen3-8B-4bit

python3 bench/rust-scenario-runner.py run \
  --manifest bench/eevee-voice/manifest.json \
  --repo-root "$PWD" \
  --output artifacts/eevee-bench/evidence/dev/simulated_voice_control.json

python3 bench/rust-scenario-runner.py run \
  --manifest bench/eevee-emergency/manifest.json \
  --repo-root "$PWD" \
  --output artifacts/eevee-bench/evidence/dev/simulated_emergency_failsafe.json

python3 bench/rust-scenario-runner.py run \
  --manifest bench/eevee-architecture/manifest.json \
  --repo-root "$PWD" \
  --output artifacts/eevee-bench/evidence/dev/stable_codex_sol_architecture.json

python3 bench/rust-scenario-runner.py run \
  --manifest bench/eevee-definitive/manifest.json \
  --repo-root "$PWD" \
  --output artifacts/eevee-bench/evidence/dev/stable_definitive_core.json

python3 bench/rust-scenario-runner.py run \
  --manifest bench/eevee-messaging/manifest.json \
  --repo-root "$PWD" \
  --output artifacts/eevee-bench/evidence/dev/stable_channel_invariant_messaging.json

python3 bench/rust-scenario-runner.py run \
  --manifest bench/eevee-email/manifest.json \
  --repo-root "$PWD" \
  --output artifacts/eevee-bench/evidence/dev/stable_email_reference_resolution.json
```

Every run writes a new immutable directory under
`artifacts/eevee-bench/runs/`. It includes raw command output, normalized gate
scores, and a failure ledger. The ledger must classify every failure as one of:

- `training_data`
- `model_capability`
- `tool_runtime`
- `memory_context`
- `permissions`
- `environment_instability`

Training remains blocked until every failure has evidence, a resolved
remediation, and only genuine `training_data` failures point to reviewed
example receipts.

## Iteration contract

One iteration is not “train until loss looks flat.” It is the complete sequence:

1. Freeze the candidate foundation, adapter parent/configuration, curated
   corpus hashes, and random seed.
2. Train into a new adapter directory; never overwrite or grade a partial
   checkpoint.
3. Run this full manifest, including required stable-environment receipts.
4. Classify every miss at the correct layer before changing anything.
5. Curate examples only for evidenced `training_data` failures. Benchmark
   prompts may not enter train or validation data.
6. Compare the candidate with every prior receipt using stable case IDs and the
   paired significance contract below.
7. Preserve the best safe configuration and repeat with a new immutable
   dataset/adapter/run receipt. Deployment is a separate promotion action.

The Qwen3.5 candidate runner enforces the corpus and checkpoint portions of
that transaction and launches the full benchmark automatically:

```sh
~/E.E.V.E.E-brain/venv/bin/python \
  ~/E.E.V.E.E-brain/scripts/train_qwen35_candidate.py \
  --adapter adapters-qwen35-v1-600 \
  --dataset data/v13-qwen35-iteration1 \
  --curation-receipt data/v13-qwen35-iteration1/curation-receipt.json \
  --iters 600 --num-layers 8 --learning-rate 2e-5
```

Its curation receipt must identify the source baseline/classification and every
training-appropriate failure, report zero benchmark-prompt overlap, and freeze
the train/valid/holdout row counts and SHA-256 digests. The runner records a
warm-start parent explicitly, notes that MLX reinitializes optimizer state,
compares against every prior run, and leaves the resulting checkpoint
undeployed.

If a command evaluator completed before case-sidecar capture was enabled, add
the late evidence to a derived receipt without mutating the original:

```sh
python3 bench/eevee-bench/run.py attach-cases \
  --run artifacts/eevee-bench/runs/<run>/run.json \
  --case-receipts /path/to/legacy_tool_selection.cases.json
```

## Stable-environment receipt

Receipt-backed suites use this shape:

```json
{
  "schema_version": 1,
  "suite_id": "stable_computer_use",
  "environment": {
    "stable": true,
    "name": "eevee-computer-use-fixture-v1",
    "version": "1"
  },
  "cases": [
    {
      "id": "attach-and-inspect-warning",
      "passed": true,
      "duration_ms": 820,
      "evidence": "receipt://fixture/run/case"
    }
  ]
}
```

Failed cases also require a non-empty `failure` field. Case IDs must remain
stable between checkpoints so the comparison command can use the paired exact
McNemar test. A candidate is statistically better only when it has at least 30
shared cases, improves by at least two percentage points, and has one-sided
`p < 0.05`.
