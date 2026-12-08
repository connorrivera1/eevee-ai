#!/bin/bash
# Measure what the wake model actually scores, on this machine.
#
# # Why this exists
#
# The threshold shipped in `wake_sidecar.rs` is 0.66, chosen from the training
# run's own false-wakes-per-hour curve — evidence, but evidence from someone
# else's audio. Nothing had ever been scored on THIS machine, because the
# only way to get it — `eevee-wake --wav` — silently exited 0 whenever it was
# run from anything but an interactive terminal: the stdin liveness watch, which
# the app relies on to release the microphone when it goes away, fires
# immediately on a closed or empty stdin. Every script that tried to measure the
# model got no output and no error. See the note on `isOfflineRun` in main.swift.
#
# # What it measures
#
# `say` produces the clips, so this is a floor rather than a portrait of his
# voice: synthetic speech is cleaner and more uniform than a person in a room.
# It is enough to find a confusion class, which is what it found — see
# `wake_sidecar.rs` for the numbers from the run on 2026-08-02.
#
# To measure HIS voice, record real clips at 16 kHz mono and drop them in a
# directory as pos_*.wav / neg_*.wav, then run with that directory as $1.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
HELPER="${HELPER:-$HERE/.build/release/eevee-wake}"
MODEL="${MODEL:-/Applications/E.E.V.E.E.app/Contents/Resources/resources/wake/hey_eevee.onnx}"
WORK="${1:-$(mktemp -d)}"

if [ ! -x "$HELPER" ]; then
  echo "no helper at $HELPER — run: swift build -c release" >&2
  exit 1
fi
if [ ! -f "$MODEL" ]; then
  echo "no model at $MODEL" >&2
  exit 1
fi

# Generate the corpus only when the directory does not already hold one, so a
# directory of his own recordings is scored rather than overwritten.
if ! ls "$WORK"/pos_*.wav >/dev/null 2>&1; then
  echo "generating a synthetic corpus in $WORK"
  i=0
  for voice in Samantha Alex Daniel Karen Fred Tom; do
    for phrase in "Hey Eevee" "hey Eevee, what's the weather" "hey, Eevee"; do
      i=$((i + 1))
      say -v "$voice" -o "$WORK/pos_$i.aiff" "$phrase"
    done
  done
  # The negatives are chosen to be HARD, not to be easy to reject. "they tried
  # it" is /ðeɪ traɪd ɪt/ against /heɪ ˈfraɪdeɪ/ — the diphthongs line up, and
  # that is exactly the shape a keyword spotter confuses.
  j=0
  for voice in Samantha Alex Daniel Karen Fred Tom; do
    for phrase in "Hey buddy" "Eevee afternoon is fine" "they tried it" \
                  "hey there, how are you" "play the radio"; do
      j=$((j + 1))
      say -v "$voice" -o "$WORK/neg_$j.aiff" "$phrase"
    done
  done
  for f in "$WORK"/*.aiff; do
    afconvert -f WAVE -d LEI16@16000 -c 1 "$f" "${f%.aiff}.wav"
  done
fi

score() {
  "$HELPER" --model "hey_eevee=$MODEL" --wav "$1" \
    | python3 -c "import sys,json;print(json.load(sys.stdin)['peak_scores']['hey_eevee'])"
}

: > "$WORK/scores.tsv"
for f in "$WORK"/pos_*.wav; do printf 'pos\t%s\t%s\n' "$(basename "$f")" "$(score "$f")" >> "$WORK/scores.tsv"; done
for f in "$WORK"/neg_*.wav; do printf 'neg\t%s\t%s\n' "$(basename "$f")" "$(score "$f")" >> "$WORK/scores.tsv"; done

python3 - "$WORK/scores.tsv" <<'PY'
import sys, pathlib
rows = [l.split("\t") for l in pathlib.Path(sys.argv[1]).read_text().strip().split("\n")]
pos = sorted(float(r[2]) for r in rows if r[0] == "pos")
neg = sorted(float(r[2]) for r in rows if r[0] == "neg")
print(f"\npositives n={len(pos)}  min={min(pos):.4f}  median={pos[len(pos)//2]:.4f}  max={max(pos):.4f}")
print(f"negatives n={len(neg)}  min={min(neg):.4f}  median={neg[len(neg)//2]:.4f}  max={max(neg):.4f}")
print(f"\nworst negative {max(neg):.4f}   worst positive {min(pos):.4f}")
if max(neg) < min(pos):
    print(f"clean separation: anything in ({max(neg):.4f}, {min(pos):.4f}) holds")
else:
    kept = sum(1 for s in pos if s > max(neg))
    print(f"OVERLAP. Rejecting every negative needs > {max(neg):.4f}, which keeps {kept}/{len(pos)} positives.")
for t in (0.5, 0.66, 0.8, 0.9, 0.95):
    print(f"  {t}: misses {sum(1 for s in pos if s < t)}/{len(pos)} wakes, "
          f"fires on {sum(1 for s in neg if s >= t)}/{len(neg)} non-wakes")
print("\nloudest false accepts:")
for r in sorted((r for r in rows if r[0] == "neg"), key=lambda r: -float(r[2]))[:5]:
    print(f"   {float(r[2]):.4f}  {r[1]}")
PY

echo
echo "clips and scores: $WORK"
