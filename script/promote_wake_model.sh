#!/usr/bin/env bash
#
# Export a freshly trained wake word, evaluate it, and refuse to promote it
# unless it is actually good enough to live in a room with.
#
# # Why this is a gate and not a convenience
#
# The model that sat on disk from 2026-07-27 until this was written had, by its
# own evaluation, a recall of 0.0 at its shipped threshold — it could never
# fire — and at the threshold its report called "optimal" it produced 97.8
# false wakes per hour. Roughly one spurious interruption every thirty-seven
# seconds. It was trained on 60 positive samples, and nothing stopped it from
# being the file the app would have loaded.
#
# The number an evaluation calls optimal is chosen to maximise recall against a
# fixed test set. It is not a promise about how often she interrupts him. This
# script judges the model at the threshold the app actually runs at, which is
# the only number that describes what he will experience.
#
# Usage: script/promote_wake_model.sh [config] [phrase]
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WAKE_DIR="$ROOT_DIR/research/livekit-wakeword"
CONFIG="${1:-configs/eevee_hey_eevee.yaml}"
PHRASE="${2:-hey_eevee}"
OUTPUT="$WAKE_DIR/output/$PHRASE"

# The bar, at the threshold the app runs at (0.5, `DEFAULT_THRESHOLD` in
# wake_sidecar.rs).
#
# One false wake an hour is already generous — the engine's published figure is
# 0.08 and the 2026-07-28 run measured 0.077 — but it is set here as the line
# between "worth shipping" and "would drive him to switch it off", not as a
# target. Recall is the softer of the two on purpose: a missed wake costs him
# one repeat, a false wake interrupts him.
MAX_FPPH="${MAX_FPPH:-1.0}"
MIN_RECALL="${MIN_RECALL:-0.70}"

cd "$WAKE_DIR"

if [ ! -f "$OUTPUT/$PHRASE.pt" ]; then
  printf 'No trained checkpoint at %s/%s.pt — has training finished?\n' "$OUTPUT" "$PHRASE" >&2
  exit 1
fi

printf '== exporting ==\n'
uv run livekit-wakeword export "$CONFIG"

printf '== evaluating ==\n'
uv run livekit-wakeword eval "$CONFIG"

EVAL="$OUTPUT/${PHRASE}_eval.json"
if [ ! -f "$EVAL" ]; then
  printf 'No evaluation at %s; refusing to promote a model nobody measured.\n' "$EVAL" >&2
  exit 1
fi

printf '== verdict ==\n'
# Judged in python rather than jq so this has no dependency the training
# environment does not already have.
python3 - "$EVAL" "$MAX_FPPH" "$MIN_RECALL" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1]))
max_fpph = float(sys.argv[2])
min_recall = float(sys.argv[3])

fpph = report.get("fpph")
recall = report.get("recall")
threshold = report.get("threshold")

print(f"  threshold      {threshold}")
print(f"  false wakes/hr {fpph}")
print(f"  recall         {recall}")
print(f"  positives      {report.get('n_positive')}")
print(f"  validation hrs {report.get('validation_hours')}")

# Reported for context and deliberately not used as the decision. An optimal
# threshold is a property of a test set; what he lives with is the threshold
# the app runs at.
if "optimal_threshold" in report:
    print(
        f"  (report's optimum: {report['optimal_threshold']} -> "
        f"{report.get('optimal_fpph')} fp/hr, recall {report.get('optimal_recall')})"
    )

problems = []
if fpph is None or recall is None:
    problems.append("the evaluation did not report fpph and recall")
else:
    if fpph > max_fpph:
        problems.append(f"{fpph} false wakes/hour is above the {max_fpph} bar")
    if recall < min_recall:
        problems.append(f"recall {recall} is below the {min_recall} bar")

if problems:
    print("\nNOT PROMOTED:")
    for problem in problems:
        print(f"  - {problem}")
    print("\nThe old model stays. Nothing has been shipped.")
    sys.exit(2)

print("\nPROMOTED: this model is worth shipping.")
print("Run script/build_and_run.sh to stage it into the bundle.")
PY
