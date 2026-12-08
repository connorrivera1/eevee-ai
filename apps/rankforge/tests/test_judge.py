from __future__ import annotations

import sys
import time
from pathlib import Path

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import judge




def test_the_cli_timeout_fires_even_when_the_child_leaves_grandchildren():
    """A hung CLI must not be able to hold the execution lock.

    On 2026-08-10 an `autonomy prepare` sat wedged for 38 minutes on 0.96s of
    CPU, holding the lock, with a 180-second timeout on the call that hung.
    Every `run-due` behind it was refused `worker_busy` and the 10:20 slot went
    135 minutes late on its way to being lost at day end.

    `subprocess.run(capture_output=True, timeout=N)` kills the direct child and
    then drains its pipes. `claude -p` starts MCP servers that inherit the same
    stdout, so killing `claude` leaves them holding the write end and the drain
    never ends. The shape below reproduces that: a child that backgrounds a
    grandchild inheriting stdout.
    """
    argv = ["/bin/sh", "-c", "sh -c 'sleep 120' & sleep 120"]
    started = time.monotonic()
    result = judge._run_cli_with_a_timeout_that_actually_fires(argv, timeout=2)
    took = time.monotonic() - started

    assert result is None, "a timed-out judge call has no answer to give"
    assert took < 20, (
        f"the timeout has to actually fire; this returned after {took:.1f}s, "
        "which is how one hung call cost a publishing slot"
    )


def test_the_judge_is_billed_to_the_subscription_not_a_stray_api_key(monkeypatch):
    """An inherited `ANTHROPIC_API_KEY` must never reach the judge's child.

    On 2026-08-10 the 13:20 and 16:20 slots both failed `0/5 eligible fresh
    clips` three times over. Nothing was wrong with the screen. An
    `ANTHROPIC_API_KEY` in the environment silently outranks the claude.ai
    login, so every call billed a pay-as-you-go account whose balance was
    empty; the CLI answered `Credit balance is too low` and exited 1, and
    `_ask_via_cli` turns any non-zero exit into "". Downstream that is
    indistinguishable from "the judge had no opinion", so a billing problem
    presented as a sourcing problem and cost two posts.

    This asserts on the child's actual environment, because that is the thing
    that was wrong — a mocked `_ask_via_cli` would have passed throughout.
    """
    monkeypatch.setenv("ANTHROPIC_API_KEY", "sk-ant-should-never-be-inherited")
    monkeypatch.setenv("ANTHROPIC_AUTH_TOKEN", "should-never-be-inherited")
    monkeypatch.setenv("RANKFORGE_KEEP_ME", "a normal variable")

    finished = judge._run_cli_with_a_timeout_that_actually_fires(
        ["/bin/sh", "-c", "env"], timeout=30
    )

    assert finished is not None and finished.returncode == 0
    child_variables = dict(
        line.split("=", 1)
        for line in (finished.stdout or "").splitlines()
        if "=" in line
    )
    for banned in ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_BASE_URL"):
        assert banned not in child_variables, (
            f"{banned} reached the judge's child; the CLI will bill an API "
            "account instead of the Max plan and fail closed on an empty balance"
        )
    assert child_variables.get("RANKFORGE_KEEP_ME") == "a normal variable", (
        "only the billing overrides come out; the rest of the environment stays"
    )


def test_source_preparation_budgets_exceed_the_calls_they_fund():
    """A judge budget below the cost of its own call buys heuristics, not speed.

    Measured on 2026-08-10 against the real prompts: the clip screen takes
    17.5-27.2s and was given 12.0; the segment pick takes 11-18.5s per attempt
    and was given 20.0 total for two. Neither could ever answer, so every
    source was screened and cut by the offline heuristic — which is the exact
    thing the owner complained about ("these clips chosen were just not funny
    at all"). The budgets read as safety and were the cause.
    """
    assert judge.CLIP_SCREEN_CLI_TIMEOUT_SECONDS >= 40.0, (
        "the clip screen takes ~22s; a budget under that silently downgrades "
        "every episode to heuristic selection"
    )
    assert judge.SEGMENT_PICK_CLI_TIMEOUT_SECONDS >= 60.0, (
        "this is one TOTAL budget across two attempts of ~15s each; under 60 "
        "the second attempt cannot run and the cut falls back to audio"
    )


def test_creator_research_is_given_longer_than_the_call_actually_takes():
    """The research budget must exceed the real cost of the call it funds.

    It was 12.0 seconds against a call measured at ~17s on this machine, so it
    could not succeed for anyone. That looked survivable because a concrete-seed
    fallback exists — but a seed only opens a discovery lane when current
    metadata still corroborates it, so for a creator whose seeds have gone stale
    the fallback returns None and the slot is lost outright rather than degraded.
    """
    from rf.creator_research import RESEARCH_MODEL_TIMEOUT_SECONDS

    assert RESEARCH_MODEL_TIMEOUT_SECONDS >= 60.0, (
        "research gates the whole slot and its fallback can return nothing at "
        "all, so this budget may not be trimmed back below the measured cost "
        "of the call"
    )


def test_segment_picker_uses_one_total_budget_across_retries(monkeypatch):
    """A second parse attempt may not double a source slot's wait time."""
    monkeypatch.setattr(judge, "available", lambda: True)
    monkeypatch.setattr(
        judge,
        "_transcript_windows",
        lambda *_args, **_kwargs: {42.0: "[42s] clear self-contained joke"},
    )
    monkeypatch.setattr(judge, "SEGMENT_PICK_CLI_TIMEOUT_SECONDS", 20.0)
    clock = iter((100.0, 100.0, 120.0))
    monkeypatch.setattr(judge.time, "monotonic", lambda: next(clock))
    calls: list[dict] = []

    def no_answer(*_args, **kwargs):
        calls.append(kwargs)
        return ""

    monkeypatch.setattr(judge, "_ask", no_answer)

    assert judge.pick_segment("https://video.test/cory", "Funniest CoryXKenshin", [(42.0, 1.0)]) is None
    assert len(calls) == 1
    assert calls[0]["cli_timeout_seconds"] == 20.0
    assert calls[0]["total_timeout_seconds"] == 20.0
