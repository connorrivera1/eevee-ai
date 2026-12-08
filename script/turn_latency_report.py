#!/usr/bin/env python3
"""Report how long Eevee's spoken turns actually take.

Reads Hermes' own agent log — the only place that records real per-turn
timings — and prints the distribution plus the slowest turns, so a latency
change can be judged against measurements instead of impressions.

Hermes logs one `conversation turn:` line when a prompt arrives and one
`Turn ended:` line when the answer is final. The span between them is the
whole cost the owner waits through: every API round trip, every tool call,
and the generation of every output token. It does not include the microphone
commit delay before it or speech synthesis after it.

    script/turn_latency_report.py
    script/turn_latency_report.py --since 2026-07-27 --slowest 10
"""

from __future__ import annotations

import argparse
import re
import sys
from datetime import datetime
from pathlib import Path

DEFAULT_LOG = Path.home() / ".hermes" / "logs" / "agent.log"

TURN_STARTED = re.compile(
    r"^(?P<at>\S+ \S+) INFO \[(?P<session>\w+)\] agent\.turn_context: conversation turn:"
)
TURN_ENDED = re.compile(
    r"^(?P<at>\S+ \S+) INFO \[(?P<session>\w+)\] agent\.conversation_loop: Turn ended:"
    r".*?response_len=(?P<chars>\d+)"
)
API_CALL = re.compile(
    r"^(?P<at>\S+ \S+) INFO \[(?P<session>\w+)\] agent\.conversation_loop: API call #\d+:"
    r".*?out=(?P<out>\d+).*?latency=(?P<latency>[\d.]+)s"
)
TOOL_CALL = re.compile(
    r"^(?P<at>\S+ \S+) INFO agent\.tool_executor: tool (?P<tool>\w+) completed \((?P<secs>[\d.]+)s"
)


def parse_time(value: str) -> datetime:
    return datetime.strptime(value, "%Y-%m-%d %H:%M:%S,%f")


class Turn:
    """One owner request, from prompt received to answer final."""

    def __init__(self, started_at: datetime) -> None:
        self.started_at = started_at
        self.ended_at: datetime | None = None
        self.chars = 0
        self.api_calls: list[float] = []
        self.output_tokens = 0
        self.tools: list[tuple[str, float]] = []

    @property
    def seconds(self) -> float:
        if self.ended_at is None:
            return 0.0
        return (self.ended_at - self.started_at).total_seconds()

    @property
    def tool_seconds(self) -> float:
        return sum(secs for _tool, secs in self.tools)


def collect_turns(log: Path, since: datetime | None) -> list[Turn]:
    """Pair start and end lines per session, attributing work to the open turn.

    Sessions interleave in a shared log, so lines are keyed by session id.
    Anything logged while a session has no open turn (startup, background
    title generation) belongs to no turn and is dropped.
    """
    open_turns: dict[str, Turn] = {}
    finished: list[Turn] = []

    with log.open(errors="ignore") as handle:
        for line in handle:
            if match := TURN_STARTED.match(line):
                at = parse_time(match["at"])
                # A session that somehow never logged its end would otherwise
                # keep collecting the next turn's work.
                open_turns[match["session"]] = Turn(at)
                continue

            if match := API_CALL.match(line):
                if turn := open_turns.get(match["session"]):
                    turn.api_calls.append(float(match["latency"]))
                    turn.output_tokens += int(match["out"])
                continue

            if match := TOOL_CALL.match(line):
                # Tool lines carry no session id; attribute to the single open
                # turn when there is exactly one, and skip the ambiguous case
                # rather than guessing.
                if len(open_turns) == 1:
                    turn = next(iter(open_turns.values()))
                    turn.tools.append((match["tool"], float(match["secs"])))
                continue

            if match := TURN_ENDED.match(line):
                turn = open_turns.pop(match["session"], None)
                if turn is None:
                    continue
                turn.ended_at = parse_time(match["at"])
                turn.chars = int(match["chars"])
                if since is None or turn.started_at >= since:
                    finished.append(turn)

    finished.sort(key=lambda turn: turn.started_at)
    return finished


def percentile(sorted_values: list[float], fraction: float) -> float:
    if not sorted_values:
        return 0.0
    index = min(len(sorted_values) - 1, int(len(sorted_values) * fraction))
    return sorted_values[index]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, default=DEFAULT_LOG)
    parser.add_argument(
        "--since",
        help="Only turns at or after this time (YYYY-MM-DD or 'YYYY-MM-DD HH:MM')",
    )
    parser.add_argument("--slowest", type=int, default=8)
    arguments = parser.parse_args()

    if not arguments.log.is_file():
        print(f"No Hermes log at {arguments.log}", file=sys.stderr)
        return 1

    since = None
    if arguments.since:
        for layout in ("%Y-%m-%d %H:%M", "%Y-%m-%d"):
            try:
                since = datetime.strptime(arguments.since, layout)
                break
            except ValueError:
                continue
        if since is None:
            print(f"Could not read --since {arguments.since!r}", file=sys.stderr)
            return 1

    turns = collect_turns(arguments.log, since)
    if not turns:
        print("No completed turns in range.")
        return 0

    durations = sorted(turn.seconds for turn in turns)
    searched = [turn for turn in turns if any(t == "web_search" for t, _ in turn.tools)]
    toolless = [turn for turn in turns if not turn.tools]

    print(f"{len(turns)} turns  ({turns[0].started_at:%b %d %H:%M} → {turns[-1].started_at:%b %d %H:%M})")
    print(
        f"  median {percentile(durations, 0.5):.1f}s"
        f"   p90 {percentile(durations, 0.9):.1f}s"
        f"   max {durations[-1]:.1f}s"
    )
    print(f"  mean answer {sum(t.chars for t in turns) / len(turns):.0f} chars"
          f"   mean API calls per turn {sum(len(t.api_calls) for t in turns) / len(turns):.1f}")
    if toolless:
        toolless_durations = sorted(turn.seconds for turn in toolless)
        print(f"  no tools ({len(toolless)}): median {percentile(toolless_durations, 0.5):.1f}s")
    if searched:
        searched_durations = sorted(turn.seconds for turn in searched)
        print(
            f"  web search ({len(searched)}): median {percentile(searched_durations, 0.5):.1f}s"
        )

    print(f"\nSlowest {min(arguments.slowest, len(turns))}:")
    print(f"  {'when':<15}{'total':>7}{'api':>7}{'tools':>7}{'calls':>7}{'out':>7}{'chars':>7}")
    for turn in sorted(turns, key=lambda t: t.seconds, reverse=True)[: arguments.slowest]:
        print(
            f"  {turn.started_at:%m-%d %H:%M:%S}"
            f"{turn.seconds:>7.1f}"
            f"{sum(turn.api_calls):>7.1f}"
            f"{turn.tool_seconds:>7.1f}"
            f"{len(turn.api_calls):>7}"
            f"{turn.output_tokens:>7}"
            f"{turn.chars:>7}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
