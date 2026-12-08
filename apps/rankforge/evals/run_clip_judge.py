#!/usr/bin/env python3
"""Did a change to the clip judge make her better, worse, or neither?

# Why this exists

On 2026-08-05 the owner watched a published video and said: "these clips chosen
were just not funny at all. They don't make people laugh at all and it's doing
sound effects and zooms at the worst times."

Nothing was broken in a way any test could see. `judge_clip` returns
`(keep, why)` and returns `keep=True` when it cannot reach a model, so that an
outage degrades to the older heuristics instead of to silence. The API balance
behind it had run out. Every render for days had been picked by heuristics, the
suite stayed green the whole time, and the first signal was a bad video on his
channel.

That is the defect this scores: not "is the judge right", which is a matter of
taste, but "is the judge ANSWERING" — and, when it answers, "does it still
answer the way it did before the change".

# Why not a correctness score

Labelling these forty clips as funny or not would score the judge against
whoever did the labelling. Worse, the only labels available are the judge's own
past verdicts, which measures consistency and calls it accuracy. So this
measures two things that are actually checkable:

  reached   — `decided(why)` is true: a model answered, no silent fallback.
  drift     — the verdict differs from the recorded baseline.

Neither needs a human to have an opinion about a clip.

# Use

    python3 evals/run_clip_judge.py --baseline      # record today as the baseline
    python3 evals/run_clip_judge.py                 # compare against it

Exit code is 1 when the run is worse than the baseline, so it can gate a build.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

DATASET = HERE / "clip_judge_golden.jsonl"
BASELINE = HERE / "clip_judge_baseline.json"

# The judge must be allowed to reach a model: this is the one thing being
# measured, and the test suite deliberately disables both paths.
os.environ.pop("RANKFORGE_JUDGE_OFFLINE", None)
os.environ.pop("RANKFORGE_JUDGE_NO_CLI", None)


def load_records() -> list[dict]:
    return [json.loads(line) for line in DATASET.read_text().splitlines() if line.strip()]


def run() -> dict:
    from rf import judge

    records = load_records()
    reached = 0
    verdicts: dict[str, bool] = {}
    unreached: list[str] = []

    for record in records:
        keep, why = judge.judge_clip(record["info"], record["topic"])
        if judge.decided(why):
            reached += 1
            verdicts[record["record_id"]] = bool(keep)
        else:
            # `keep` is True here by design and means nothing — record it as
            # unreached rather than as a verdict, or an outage reads as
            # forty unanimous approvals.
            unreached.append(f'{record["record_id"]}: {why}')

    return {
        "total": len(records),
        "reached": reached,
        "reach_rate": round(reached / len(records), 3) if records else 0.0,
        "verdicts": verdicts,
        "unreached": unreached[:10],
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--baseline", action="store_true", help="record this run as the baseline")
    args = parser.parse_args()

    result = run()
    print(f"reached {result['reached']}/{result['total']} ({result['reach_rate']:.0%})")
    for line in result["unreached"]:
        print(f"  unreached: {line}")

    if args.baseline:
        BASELINE.write_text(json.dumps(result, indent=2, sort_keys=True))
        print(f"baseline written to {BASELINE.name}")
        return 0

    if not BASELINE.is_file():
        print("no baseline yet — run with --baseline first")
        return 0

    before = json.loads(BASELINE.read_text())
    print(f"baseline reached {before['reached']}/{before['total']} ({before['reach_rate']:.0%})")

    # Reach is the load-bearing number. A drop means the judge stopped
    # answering — credits, auth, a timeout, a prompt that broke parsing — which
    # is exactly the failure that shipped a bad video with a green suite.
    if result["reached"] < before["reached"]:
        print(f"WORSE: the judge answered {before['reached'] - result['reached']} fewer times")
        return 1

    shared = set(result["verdicts"]) & set(before["verdicts"])
    drift = [rid for rid in sorted(shared) if result["verdicts"][rid] != before["verdicts"][rid]]
    print(f"drift {len(drift)}/{len(shared)} verdicts changed")
    for rid in drift[:10]:
        print(f"  changed: {rid} {before['verdicts'][rid]} -> {result['verdicts'][rid]}")

    # Drift is reported, never failed on. The judge is a model and its taste is
    # allowed to move; what is not allowed is it going quiet. Failing on drift
    # would make every prompt improvement look like a regression.
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
