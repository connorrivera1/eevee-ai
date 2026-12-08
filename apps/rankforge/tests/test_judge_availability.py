"""The judge must not claim to be available when it cannot answer.

# The failure these pin

On 2026-08-05 the Anthropic balance ran out. The key stayed in the Keychain, so
`judge.available()` — which asked only "is a key set?" — kept saying yes. Every
call came back HTTP 400 "Your credit balance is too low"; `HTTPError` subclasses
`URLError`, so `_ask` swallowed it and `judge_clip` failed open on every single
candidate.

That alone would have been survivable. What made it damaging is that
`rf.sourcing` used `available()` to decide whether to run its own cheap
substring gate: a judge that works is better than a substring, so the substring
was skipped whenever a key was set. A key that could not buy one token
therefore switched BOTH relevance gates off at once, and four episodes were
assembled on popularity alone — a music video, a trailer and a dance clip sat in
a "Funniest Kai Cenat Moments" line-up — with no error anywhere in the logs.

A gate that is off is loud. A gate that is on and says yes to everything is not.
"""

from __future__ import annotations

import importlib
import io
import sys
import urllib.error
from pathlib import Path

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

judge = importlib.import_module("rf.judge")
sourcing = importlib.import_module("rf.sourcing")

CREDIT_BODY = (
    b'{"type":"error","error":{"type":"invalid_request_error","message":'
    b'"Your credit balance is too low to access the Anthropic API."}}'
)


@pytest.fixture(autouse=True)
def online_with_a_key(monkeypatch):
    """Pretend a key is configured and the offline flag is not set.

    `conftest.py` sets `RANKFORGE_JUDGE_OFFLINE` for the whole suite so nothing
    can bill him by accident; these cases are specifically about the state where
    that flag is absent, so they clear it and stub the transport instead. No
    test here reaches the network.
    """
    monkeypatch.delenv("RANKFORGE_JUDGE_OFFLINE", raising=False)
    monkeypatch.setenv("ANTHROPIC_API_KEY", "sk-ant-not-a-real-key")
    judge.reset_availability()
    yield
    judge.reset_availability()


def refuse(status: int, body: bytes = CREDIT_BODY):
    """A urlopen stand-in that always answers with one HTTP error."""

    def opener(request, timeout=None):  # noqa: ARG001 - signature match
        raise urllib.error.HTTPError(
            judge.ANTHROPIC_URL, status, "refused", {}, io.BytesIO(body)
        )

    return opener


def test_an_unfunded_key_reports_itself_unavailable(monkeypatch) -> None:
    """The exact 2026-08-05 failure: key present, account empty."""
    monkeypatch.setattr(judge.urllib.request, "urlopen", refuse(400))

    assert judge.available() is True, "a set key looks fine until it is tried"

    keep, why = judge.judge_clip({"title": "anything"}, "Funniest Kai Cenat Moments")

    # Still fails open for THIS candidate — an outage must not empty the channel.
    assert keep is True
    assert why == judge.UNJUDGED_UNAVAILABLE
    # ...but it no longer lies about being reachable, which is what disarmed the
    # substring gate for every candidate after it.
    assert judge.available() is False
    assert "credit balance" in judge.unavailable_reason()


def test_a_throttle_is_not_a_terminal_failure(monkeypatch) -> None:
    """429 and 408 mean try later, so they must not latch the judge off for
    the rest of a run that may well recover inside it."""
    for status in (408, 429):
        judge.reset_availability()
        monkeypatch.setattr(judge.urllib.request, "urlopen", refuse(status, b"slow down"))
        judge.judge_clip({"title": "anything"}, "Funniest Lacy Moments")
        assert judge.available() is True, f"HTTP {status} should be retryable"


def test_a_server_error_is_not_a_terminal_failure(monkeypatch) -> None:
    """5xx is theirs to fix, not ours; the key is still good."""
    monkeypatch.setattr(judge.urllib.request, "urlopen", refuse(503, b"upstream"))
    judge.judge_clip({"title": "anything"}, "Funniest Druski Moments")
    assert judge.available() is True


def test_a_rejected_key_is_terminal(monkeypatch) -> None:
    """401 will answer the same way a hundred more times in one episode."""
    monkeypatch.setattr(judge.urllib.request, "urlopen", refuse(401, b"bad key"))
    judge.judge_clip({"title": "anything"}, "Funniest Jidion Moments")
    assert judge.available() is False


def test_a_kept_clip_is_distinguishable_from_an_unjudged_one() -> None:
    """`keep=True` alone cannot tell a verdict from a shrug.

    Every caller that has its own heuristic needs to know which it got, and
    that is the whole content of the bug: sourcing could not tell.
    """
    assert judge.decided("genuinely funny and about him") is True
    assert judge.decided(judge.UNJUDGED_UNAVAILABLE) is False
    assert judge.decided(judge.UNJUDGED_UNREADABLE) is False


def test_the_substring_gate_still_runs_when_the_judge_cannot_answer(monkeypatch) -> None:
    """The end-to-end invariant, stated at the level the damage happened.

    A trailer is not a funny moment about Kai Cenat. With the judge dead but a
    key set, the old code let it through ungated; it must now be caught by the
    substring fallback the judge was standing in for.
    """
    monkeypatch.setattr(judge.urllib.request, "urlopen", refuse(400))
    topic = "Funniest Kai Cenat Moments"
    trailer = {"title": "The Kai N' Speed Show - Official Trailer", "channel": "Clips"}
    off_topic = {"title": "Chris Brown dance battle", "channel": "Clips"}

    keep, why = judge.judge_clip(trailer, topic)
    assert (keep, judge.decided(why)) == (True, False)

    # This is the composition sourcing performs: judge first, substring only
    # when the judge did not decide.
    def survives(info: dict) -> bool:
        kept, reason = judge.judge_clip(info, topic)
        if not kept:
            return False
        return judge.decided(reason) or sourcing.matches_topic(info, topic)

    assert survives(off_topic) is False
    assert survives({"title": "Kai Cenat funniest moments", "channel": "Clips"}) is True


def test_the_max_plan_cli_answers_when_the_api_key_is_unfunded(monkeypatch, tmp_path):
    """His subscription, not his credits.

    The judge decides which clips are funny and where the zoom and the sound
    effect land. It was asking `api.anthropic.com` with a pay-as-you-go key,
    that balance ran out, and every render since fell back to offline
    heuristics — which the owner saw in the finished video: "these clips chosen
    were just not funny at all [...] it's doing sound effects and zooms at the
    worst times."

    His agents had been running on his Max plan through the `claude` CLI the
    whole time, for the same model at no extra cost. This pins that the judge
    now tries that first and never touches the metered API when it works.
    """
    from rf import judge

    fake_cli = tmp_path / "claude"
    fake_cli.write_text(
        "#!/bin/sh\n"
        'printf \'{"is_error": false, "result": "keep: genuinely funny"}\\n\'\n'
    )
    fake_cli.chmod(0o755)

    monkeypatch.setattr(judge, "_CLAUDE_CLI", str(fake_cli))
    monkeypatch.delenv("RANKFORGE_JUDGE_NO_CLI", raising=False)
    # No key at all, and the API path made to explode if anything reaches it.
    monkeypatch.setattr(judge, "_api_key", lambda: "")

    def explode(*_args, **_kwargs):
        raise AssertionError("the metered API must not be called when the CLI answers")

    monkeypatch.setattr(judge.urllib.request, "urlopen", explode)

    answer = judge._ask("you are a judge", "is this funny?", model="claude-sonnet-5")
    assert answer == "keep: genuinely funny"
    # And it reports itself usable, so callers do not pre-emptively run their
    # heuristics instead of asking.
    assert judge.available()
