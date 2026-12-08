"""Claude deciding the things a substring cannot.

# Why this exists

Three questions in this pipeline are judgement, and all three were being
answered with string matching:

  * Is this clip actually ABOUT the creator the episode is about?
  * Is it actually funny, or merely popular?
  * Is this caption worth stopping a scroll for?

The owner watched an episode of "Funniest MrBeast Moments" whose clips had
nothing to do with MrBeast, because the rule was "his name appears somewhere in
the metadata". Tightening that to "his name appears in the title" helps and is
still a substring: "Reacting to MrBeast" is about the reactor, "MrBeast's editor
explains" is about the editor, and neither is what he wants on the channel.

# What this is NOT

It is not in the publishing path, the schedule, or the rotation. Those must stay
deterministic and testable — most of the failures on 2026-08-03 were in exactly
that layer, and an agent there would have made them harder to find rather than
easier. This decides content quality and nothing else.

# Failing open, deliberately

Every entry point returns the heuristic answer when the key is missing, the call
fails, or the reply is unreadable. A judge that cannot be reached must not empty
the channel — the pipeline already starves easily, and a silent outage that
rejects everything looks exactly like a bad day for sourcing.
"""

from __future__ import annotations

import json
import os
import pathlib
import re
import signal
import subprocess
import time
import urllib.error
import urllib.request
from typing import Any, Sequence

from .util import log

ANTHROPIC_URL = "https://api.anthropic.com/v1/messages"
ANTHROPIC_VERSION = "2023-06-01"

# Fast and cheap. This is a screening call made dozens of times per episode
# against short metadata, not a reasoning task — spending a frontier model on
# "is this video about Kai Cenat" would cost more than the clips are worth.
JUDGE_MODEL = os.environ.get("RANKFORGE_JUDGE_MODEL", "claude-haiku-4-5-20251001")

# Writing captions is taste, and worth the better model: it is three calls an
# episode and it is the first thing a viewer reads.
WRITER_MODEL = os.environ.get("RANKFORGE_WRITER_MODEL", "claude-sonnet-5")

JUDGE_TIMEOUT_SECONDS = 30.0

# The CLI gets its own, longer budget.
#
# Thirty seconds is right for the metered API, where a slow call is money
# burning. The CLI is his Max subscription: waiting costs nothing, and it pays
# a process-start penalty the API does not — a trivial question measured at
# 4.9s end to end. The segment picker sends a whole transcript and asks for
# several hundred tokens back, which is exactly the call that overran thirty
# seconds, returned "", and fell through to the unfunded API — so the punch and
# zoom timing was decided by offline heuristics even after the CLI was wired
# in. That is the defect the owner actually saw: "it's doing sound effects and
# zooms at the worst times."
JUDGE_CLI_TIMEOUT_SECONDS = 180.0
# Source preparation is an unattended scheduler lane. Its two decisions are
# deliberately short *total* budgets: creator-format research and source
# rewatch evidence already determine admission, so a slow model can improve a
# cut but may never hold a source-history lock for minutes. Other interactive
# writing tasks retain the longer default.
#
# # These were 12.0 and 20.0, and both were below the cost of the call
#
# Measured on this machine 2026-08-10, against the real prompts, once the
# billing fault above was fixed so the CLI could answer at all:
#
#   clip screen     17.5s, 22.3s, 27.2s   against a 12.0s budget
#   segment pick    11.0s, 18.5s          against 20.0s TOTAL for two attempts
#
# So neither could succeed. Every screen fell through to the metered API, which
# has no credit, and every source was admitted or cut by the offline heuristic
# instead — which is precisely the failure the comment above this one was
# written about: "these clips chosen were just not funny at all [...] it's
# doing sound effects and zooms at the worst times."
#
# The budgets were doing real harm rather than real bounding. These are set to
# roughly twice the measured cost, which keeps the lock held for about three
# minutes on a normal eight-candidate pool and six in the worst case — well
# inside the hour of lead time a slot gets, and the difference between a judged
# episode and a heuristic one.
CLIP_SCREEN_CLI_TIMEOUT_SECONDS = 45.0
SEGMENT_PICK_CLI_TIMEOUT_SECONDS = 75.0
TRANSCRIPT_FETCH_TIMEOUT_SECONDS = 15.0

# The soul of the clip judge.
#
# Written as standards rather than as a task, because the failure it exists to
# stop is a model being agreeable — asked "does this match?", a model says yes.
# Asked "would this embarrass him on his own channel?", it says no far more
# often, which is the answer that protects the channel.
CLIP_JUDGE_SOUL = """\
You screen clips for a ranking-shorts channel. An episode is a countdown of \
funniest moments, and its subject is either ONE named creator ("Funniest Kai \
Cenat Moments") or a topic ("Funniest Soccer Moments"). Read the episode title \
to see which you are judging — the owner runs both, and a topic episode has no \
creator to check for.

Your only job is to answer whether a candidate belongs. You are the last thing \
between a bad clip and the owner's channel, and he has already had to watch a \
"Funniest MrBeast Moments" episode that contained no MrBeast.

ACCEPT only when all of these hold:
- It fits the episode's subject. For a CREATOR episode that means they are the \
  subject, on camera, being funny. Who UPLOADED it is irrelevant: a fan channel \
  or clips account compiling that creator's moments is the normal and expected \
  source, and is never a reason to reject. \
  For a TOPIC episode it means the clip is that topic; no creator is required \
  and their absence is not a reason to reject.
- The humour is the point. Highlights, skills, drama, news and reaction videos \
  do not qualify however popular they are.
- It is real footage of that person.

REJECT when any of these hold, and these are the ones that have actually slipped \
through:
- On a CREATOR episode, they are merely mentioned, tagged, or one of many — \
  "Top 10 Streamer Fails ft MrBeast" is about streamers, not MrBeast. This \
  rule does not apply to topic episodes.
- Somebody else reacting to, explaining, or ranking the creator. The subject is \
  the reactor.
- AI-generated, deepfaked, or animated. Real footage only.
- A different person with a similar name.
- Content that is dramatic, sad, or angry rather than funny — rage is only \
  funny when it plays as comedy.

When you are unsure, REJECT. A thin episode is recoverable; a wrong video on the \
channel is not. Say so plainly in one short sentence.\
"""

CAPTION_WRITER_SOUL = """\
You write captions for ranking-shorts about a creator's funniest moments.

A caption has one job: stop a scroll and make somebody wait for number one. It \
is read in under a second, on a phone, by somebody who has not decided to watch \
yet.

Write ONE line. Rules, in order of importance:
- Give a reason to stay. A promise about number one, a dare, a question. Never \
  a description of what the video is — the video is already on screen.
- Sound like a person who found it funny, not like a channel announcing content.
- Nine words at most. Shorter is better.
- At most one emoji, and only if it earns its place.
- Never invent facts about what happens in the clips. You have not seen them.
- No hashtags — they are added separately.

Bad, because they describe: "Ranking the funniest Kai Cenat moments"; "Check out \
these hilarious clips".
Good, because they make you wait: "number 1 broke me 💀"; "you will not guess \
number 1"; "bet you can't watch this without laughing".\
"""


def _api_key() -> str:
    """The key, from the environment or his Keychain.

    The Keychain fallback matters because this runs from launchd, which does not
    inherit a shell's environment — the same reason the Buffer credential is
    read this way.
    """
    key = os.environ.get("ANTHROPIC_API_KEY", "").strip()
    if key:
        return key
    try:
        found = subprocess.run(
            ["security", "find-generic-password", "-a", "anthropic-api-key", "-w"],
            capture_output=True,
            text=True,
            timeout=10,
        )
    except (OSError, subprocess.SubprocessError):
        return ""
    return found.stdout.strip() if found.returncode == 0 else ""


# Set once the API has told us this key cannot work, for the life of the run.
#
# # Why a latch and not a probe
#
# `available()` used to mean "a key is set", which is not the same thing as
# "the judge answers". On 2026-08-05 the account ran out of credit and the two
# meanings came apart with no symptom: every call returned HTTP 400 "Your credit
# balance is too low", `HTTPError` is a subclass of `URLError` so `_ask`
# swallowed it, and `judge_clip` failed open on every candidate. Meanwhile
# `sourcing` skips its cheap substring gate whenever `available()` is true — so
# a key that could not buy a single token switched BOTH relevance gates off, and
# four episodes were assembled on popularity alone before anyone noticed. A
# gate that is off is loud; a gate that is on and answers "yes" to everything is
# not.
#
# The honest fix is for `available()` to mean reachable. Probing on every run
# costs a call; instead the first terminal answer latches, which costs nothing
# and is self-correcting — the next run starts a fresh process and tries again,
# so topping the balance up needs no restart and no flag.
_terminal_failure = ""

# 429 is a throttle and 408 is a timeout: both mean try later, so neither
# latches. Every other 4xx says this request, as this code builds it, will not
# be accepted — repeating it a hundred more times in one episode only wastes a
# hundred round trips and hides the reason in a log nobody reads.
_RETRYABLE_STATUSES = frozenset({408, 429})


def _note_http_failure(status: int, detail: str) -> None:
    """Latch a 4xx that will not fix itself inside this run."""
    global _terminal_failure
    if status in _RETRYABLE_STATUSES or not 400 <= status < 500:
        return
    if not _terminal_failure:
        _terminal_failure = f"HTTP {status}: {detail}"[:300]
        log(
            f"judge disabled for this run ({_terminal_failure}); "
            "the offline heuristics decide from here"
        )


def reset_availability() -> None:
    """Forget the latch. For tests, which must not leak state between cases."""
    global _terminal_failure
    _terminal_failure = ""


def unavailable_reason() -> str:
    """Why the judge is off, or "" when it is not off for this reason."""
    return _terminal_failure


def available() -> bool:
    """Whether the judge can be reached at all.

    `RANKFORGE_JUDGE_OFFLINE` forces it off. The test suite sets it: a judge
    that calls the real API from tests is both non-deterministic and billed to
    him on every run.

    A key that the API has already rejected counts as unavailable — see
    `_terminal_failure`. Callers use this to decide whether to run their own
    heuristics, so answering "yes" for a judge that cannot answer silently
    disarms them.
    """
    if os.environ.get("RANKFORGE_JUDGE_OFFLINE", "").strip():
        return False
    if _terminal_failure:
        # Only terminal for the API path. The CLI is a different credential and
        # a different bill, so a rejected key does not disarm it.
        return _cli_available()
    return bool(_api_key()) or _cli_available()


def _cli_available() -> bool:
    if os.environ.get("RANKFORGE_JUDGE_NO_CLI", "").strip():
        return False
    return os.path.isfile(_CLAUDE_CLI) and os.access(_CLAUDE_CLI, os.X_OK)


# Where his Max-plan CLI lives. Same binary `script/eevee-claude-agent` drives.
_CLAUDE_CLI = os.path.expanduser("~/.local/bin/claude")

# Set any of these and the CLI stops using the claude.ai login and bills an API
# account instead. That is a reasonable default for a terminal and the wrong one
# for this binary, which is here precisely because it runs on the subscription.
_SUBSCRIPTION_OVERRIDING_VARIABLES = frozenset(
    {"ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_BASE_URL"}
)


def _run_cli_with_a_timeout_that_actually_fires(
    argv: list[str], *, timeout: float
) -> subprocess.CompletedProcess[str] | None:
    """Run a CLI, and come back within `timeout` even when it spawns children.

    # Why `subprocess.run(..., timeout=)` was not enough

    On 2026-08-10 an `autonomy prepare` sat wedged for 38 minutes holding the
    execution lock, on 0.96 seconds of CPU, with a 180-second timeout on the
    very call that hung. Every `run-due` behind it was refused `worker_busy`,
    so the 10:20 slot went 135 minutes past its mark and was on its way to
    being lost at day end — the exact "don't skip the freaking time slot"
    failure, caused by the guard that was supposed to prevent it.

    `subprocess.run` with `capture_output=True` kills the direct child when the
    timeout expires and then drains its pipes. `claude -p` starts MCP servers
    as its own children, and they inherit the same stdout. Killing `claude`
    leaves those grandchildren holding the write end open, so the drain never
    finishes and the timeout never gets to return. A sample of the wedged
    process showed every sample inside `poll()` — that drain.

    So the child gets its own process group, and on timeout the whole GROUP is
    killed, grandchildren included, before anything is drained. Then the drain
    has an end.

    # Why the environment is edited on the way in

    On 2026-08-10 every judged call started returning `Credit balance is too
    low`, and two slots were lost to `0/5 eligible fresh clips` because of it.
    Nothing was wrong with the screen: an `ANTHROPIC_API_KEY` in the inherited
    environment silently outranks the claude.ai login, so the CLI billed a
    pay-as-you-go account with an empty balance instead of the Max plan this
    binary was chosen for. The CLI says so on stderr and then exits 1, and
    `_ask_via_cli` turns any non-zero exit into "", so the whole thing reads
    downstream as "the judge had no opinion" rather than "the judge never ran".

    Stripping the key here — and only for this child — restores the intended
    billing without touching his shell or any other tool that wants the API.
    """
    environment = {
        name: value
        for name, value in os.environ.items()
        if name not in _SUBSCRIPTION_OVERRIDING_VARIABLES
    }
    try:
        child = subprocess.Popen(
            argv,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=environment,
            # Its own session, so one signal reaches everything it started.
            start_new_session=True,
        )
    except OSError:
        return None
    try:
        out, err = child.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        _kill_the_whole_group(child)
        try:
            # Nothing is left holding the pipe now, so this terminates.
            child.communicate(timeout=10)
        except (subprocess.TimeoutExpired, OSError, ValueError):
            pass
        return None
    except (OSError, ValueError):
        _kill_the_whole_group(child)
        return None
    return subprocess.CompletedProcess(argv, child.returncode, out, err)


def _kill_the_whole_group(child: "subprocess.Popen[str]") -> None:
    """SIGKILL the child's process group, falling back to the child alone.

    The group is the whole point: the grandchildren are what hold the pipe
    open, and signalling only the process named in the timeout is exactly what
    let this hang for 38 minutes.
    """
    try:
        os.killpg(os.getpgid(child.pid), signal.SIGKILL)
    except (OSError, ProcessLookupError, PermissionError):
        try:
            child.kill()
        except OSError:
            pass


def _ask_via_cli(
    system: str,
    prompt: str,
    *,
    model: str,
    timeout_seconds: float | None = None,
) -> str:
    """The same question, asked through his Max subscription instead of the API.

    Returns "" on any problem at all — a missing binary, a non-zero exit, an
    unreadable envelope, a timeout. Every caller already has a heuristic to run
    when the judge says nothing, so this must never raise and never block an
    episode; it either answers or steps aside.
    """
    if os.environ.get("RANKFORGE_JUDGE_NO_CLI", "").strip():
        return ""
    if not os.path.isfile(_CLAUDE_CLI) or not os.access(_CLAUDE_CLI, os.X_OK):
        return ""
    try:
        finished = _run_cli_with_a_timeout_that_actually_fires(
            [
                _CLAUDE_CLI,
                "-p",
                prompt,
                "--model",
                model,
                "--output-format",
                "json",
                "--append-system-prompt",
                system,
            ],
            timeout=(
                float(timeout_seconds)
                if timeout_seconds is not None
                else JUDGE_CLI_TIMEOUT_SECONDS
            ),
        )
        if finished is None:
            return ""
    except (OSError, subprocess.SubprocessError):
        return ""
    if finished.returncode != 0:
        return ""
    raw = (finished.stdout or "").strip()
    if not raw:
        return ""
    envelope = None
    try:
        envelope = json.loads(raw)
    except ValueError:
        # Tolerate stream noise ahead of the envelope, the same way the agent
        # shim and the Rust worker adapter both do.
        for line in reversed(raw.splitlines()):
            try:
                envelope = json.loads(line)
                break
            except ValueError:
                continue
    if not isinstance(envelope, dict) or envelope.get("is_error"):
        return ""
    return str(envelope.get("result") or "").strip()


def _ask(
    system: str,
    prompt: str,
    *,
    model: str,
    max_tokens: int = 400,
    cli_timeout_seconds: float | None = None,
    total_timeout_seconds: float | None = None,
) -> str:
    """One Claude call, or "" if it cannot be made.

    Never raises. Every caller has a heuristic answer to fall back on, and an
    exception here would take down an episode over a screening question.
    """
    # His Max plan first, the metered API second.
    #
    # # Why this order
    #
    # This judge is what decides which clips are funny and where the zoom and
    # the sound effect land. When it cannot answer, `rankforge` falls back to
    # offline heuristics — and the owner watched an episode published that way:
    # "these clips chosen were just not funny at all [...] it's doing sound
    # effects and zooms at the worst times."
    #
    # The reason it could not answer was billing: `x-api-key` bills
    # pay-as-you-go credits, which were exhausted, and every render since had
    # been heuristic-only. Meanwhile his agents run through the `claude` CLI
    # against his Max subscription and cost nothing per call — the same
    # question, the same model, already paid for. `script/eevee-claude-agent`
    # has used that path all along.
    #
    # So the CLI is tried first and the API is the fallback, not the reverse.
    # An empty credit balance now costs nothing at all rather than silently
    # downgrading the thing that makes the videos worth watching.
    deadline = None
    if total_timeout_seconds is not None:
        deadline = time.monotonic() + max(0.0, float(total_timeout_seconds))

    cli_budget = cli_timeout_seconds
    if deadline is not None:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return ""
        cli_budget = min(
            remaining,
            cli_timeout_seconds
            if cli_timeout_seconds is not None
            else JUDGE_CLI_TIMEOUT_SECONDS,
        )

    from_cli = _ask_via_cli(
        system,
        prompt,
        model=model,
        timeout_seconds=cli_budget,
    )
    if from_cli:
        return from_cli

    key = _api_key()
    if not key:
        return ""
    request_timeout = JUDGE_TIMEOUT_SECONDS
    if deadline is not None:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return ""
        request_timeout = min(request_timeout, remaining)
    body = json.dumps({
        "model": model,
        "max_tokens": max_tokens,
        "system": system,
        "messages": [{"role": "user", "content": prompt}],
    }).encode()
    request = urllib.request.Request(
        ANTHROPIC_URL,
        data=body,
        headers={
            "x-api-key": key,
            "anthropic-version": ANTHROPIC_VERSION,
            "content-type": "application/json",
        },
    )
    try:
        with urllib.request.urlopen(request, timeout=request_timeout) as reply:
            payload = json.loads(reply.read().decode())
    except urllib.error.HTTPError as error:
        # Caught before URLError, which it subclasses — that inheritance is
        # exactly how the unfunded-key 400 went unnoticed for four episodes.
        try:
            detail = error.read().decode("utf-8", "replace")[:300]
        except Exception:  # pragma: no cover - a body that will not read
            detail = str(error.reason)
        log(f"judge unavailable (HTTP {error.code}: {detail}); falling back to the heuristic")
        _note_http_failure(error.code, detail)
        return ""
    except (urllib.error.URLError, TimeoutError, ValueError, OSError) as error:
        log(f"judge unavailable ({error}); falling back to the heuristic")
        return ""
    parts = payload.get("content") or []
    return "".join(
        part.get("text", "") for part in parts if isinstance(part, dict)
    ).strip()


# The two `why` strings that mean "nobody judged this", as opposed to a real
# verdict of keep. Named so callers can tell a yes from a shrug: every one of
# them has a heuristic to run instead, and they can only know to run it if the
# shrug is distinguishable. `decided()` is the supported way to ask.
UNJUDGED_UNAVAILABLE = "judge unavailable"
UNJUDGED_UNREADABLE = "judge reply unreadable"
_UNJUDGED = frozenset({UNJUDGED_UNAVAILABLE, UNJUDGED_UNREADABLE})


def decided(why: str) -> bool:
    """Did the judge actually answer, or is this the fail-open placeholder?"""
    return why not in _UNJUDGED


def judge_clip(
    info: dict,
    topic: str,
    *,
    creator_niches: Sequence[str] = (),
) -> tuple[bool, str]:
    """Does this candidate belong in this episode?

    Returns (keep, why). `keep` is True when the judge cannot be reached, so an
    outage degrades to the heuristics that ran before it rather than to silence.
    Callers that have their own gate must check `decided(why)` — a kept clip and
    an unjudged one look identical otherwise.
    """
    if not available():
        return True, UNJUDGED_UNAVAILABLE
    niche_requirement = ""
    if creator_niches:
        niche_requirement = (
            "\nCreator-format requirement: this creator is specifically loved for "
            + "; ".join(str(term)[:80] for term in creator_niches[:6])
            + ". Reject a generic clip that does not clearly match at least one "
            "of those formats, even if the creator is named.\n"
        )
    prompt = (
        f"Episode: {topic}\n"
        f"Title: {str(info.get('title') or '')[:300]}\n"
        f"Channel: {str(info.get('channel') or info.get('uploader') or '')[:120]}\n"
        f"Duration: {info.get('duration')}s\n"
        f"Views: {info.get('view_count')}\n"
        f"Description: {str(info.get('description') or '')[:600]}\n"
        f"{niche_requirement}\n"
        'Reply with JSON only: {"keep": true|false, "why": "<one short sentence>"}'
    )
    answer = _ask(
        CLIP_JUDGE_SOUL,
        prompt,
        model=JUDGE_MODEL,
        max_tokens=200,
        cli_timeout_seconds=CLIP_SCREEN_CLI_TIMEOUT_SECONDS,
    )
    if not answer:
        return True, UNJUDGED_UNAVAILABLE
    match = re.search(r"\{.*\}", answer, re.S)
    if not match:
        return True, UNJUDGED_UNREADABLE
    try:
        verdict = json.loads(match.group(0))
    except json.JSONDecodeError:
        return True, UNJUDGED_UNREADABLE
    keep = bool(verdict.get("keep"))
    why = str(verdict.get("why") or "")[:200]
    return keep, why


def write_caption(topic: str, clip_titles: Sequence[str] = ()) -> str:
    """A caption for one episode, or "" to use the built-in bank.

    The clip titles are passed so the line can be about what is actually in the
    video, but the soul forbids inventing specifics from them — a title is not
    a description of what happens.
    """
    if not available():
        return ""
    listing = "\n".join(f"- {title[:120]}" for title in list(clip_titles)[:5])
    prompt = (
        f"Episode: {topic}\n"
        f"Clips in it:\n{listing or '- (unknown)'}\n\n"
        "Write the caption. One line, nothing else, no quotes around it."
    )
    line = _ask(CAPTION_WRITER_SOUL, prompt, model=WRITER_MODEL, max_tokens=100)
    # A model that ignores "one line" is more likely to have written a preamble
    # than a long caption, so take the last non-empty line rather than the first.
    lines = [part.strip().strip('"') for part in line.split("\n") if part.strip()]
    caption = lines[-1] if lines else ""
    return caption if 0 < len(caption) <= 120 else ""


# ── Choosing the moment, not just the video ───────────────────────────────────

SEGMENT_PICKER_SOUL = """\
You choose which moment of a long video becomes a clip in a ranking short.

You are given candidate moments. Each one is a timestamp the video's own viewers
rewound to most, plus the words spoken around it. The rewatch count tells you
people came back; it does not tell you why. They rewind for reveals, arguments,
and confusing edits as readily as for jokes. Your job is to tell those apart.

Pick the candidate whose TRANSCRIPT reads funny — a punchline, a scream, a
reaction, a line that lands. Prefer a moment that is funny on its own to one
that needs the previous ten minutes explained. A ranking short opens on a real
event at 0:00, so heavily penalize a clip that needs a slow setup before a
viewer can understand why it matters.

Then set the boundaries. Start on the line that sets it up, not mid-sentence,
and end after the reaction rather than on the last word. A clip that begins
mid-word or cuts the laugh reads as broken however good the moment was.

You also mark the PUNCH — the second the joke actually lands — because the zoom
and the sound effect fire there. Put it on the reaction or the punchline, never
on the setup, and never at the very start.

Finally you write the on-screen caption for this clip: three to five words about
what happens in THIS moment. It sits next to the rank in a countdown, so it
teases without explaining. "HE ACTUALLY SAID THAT" beats "PHYSICS SAID NO",
which describes nothing and is what the channel had before.

Also score the selected moment from 0 to 10 on: immediate visual hook, quick
comprehension without the original, payoff speed, emotional intensity, surprise,
creator recognizability, context required, and dead time. High context-required
and dead-time scores are bad. These are a selection aid for the editor, not
permission to invent what the transcript does not show.

You must choose one. This clip is going into the episode either way — the only
question is whether it gets cut at a moment you picked or at whatever the crowd
rewatched most. Declining does not remove it; it just hands the decision back to
a number that cannot tell a joke from an argument. So if nothing is outstanding,
name the least weak candidate and say plainly that it is thin.\
"""

# The finished-video reviewer. This one can stop a publish.
ENGAGEMENT_REVIEW_SOUL = """\
You are the last check before a video goes on the owner's channel.

Judge one thing: would somebody scrolling stop, stay, and reach number one? You
are looking at the plan of the finished short — its hook caption, the order of
its clips, what is said in each, and how long they run.

Say PUBLISH only if you would bet on it holding attention. Say HOLD when
something in it will lose the viewer, and name the specific thing: an opening
clip that takes too long to land, a hook that describes rather than teases, a
run of clips with no payoff, a number one that is weaker than number four.

The reveal order is deliberately STRONG -> STRONGER -> BEST. The opening rank
has the dual job of explaining the format and stopping the swipe, so do not
accept a disposable #3 just because #1 plays last. Number one still has to be
the strongest overall payoff and the video must end immediately after it. Hold
only when the opening is too weak to hook, the progression fails to climb, or
the finale is not the best moment.

Judge only what the plan can actually show you: whether the hook teases or
merely describes, whether the clips are short and varied, whether the moments
read as distinct beats rather than more of the same, and whether number one
sounds like the strongest of them.

You have NOT watched the footage, and that is normal. Do not hold a video for
something the plan structurally cannot prove — you will never be able to confirm
that a laugh lands, and treating that as a defect means holding everything,
which empties the channel just as surely as publishing badly fills it. Assume
the footage delivers what its description says unless the plan itself contains
the problem.

HOLD for defects you can point at in the plan: a hook that describes instead of
teasing, an average clip length far above about twenty seconds, clips that are all
the same beat,
a number one that reads weaker than the clips before it, or fewer than three
distinct moments. Otherwise PUBLISH.\
"""


def _transcript_windows(url: str, marks: Sequence[float], span: float = 25.0) -> dict:
    """Timestamped words around each candidate moment, or {} if there are none.

    Uses yt-dlp's auto-captions, which 6 of 7 of his real sources carry. A
    source without them simply yields nothing and the caller falls back to the
    heatmap alone.
    """
    import tempfile

    with tempfile.TemporaryDirectory() as work:
        try:
            subprocess.run(
                ["yt-dlp", "--skip-download", "--write-auto-sub", "--sub-lang", "en",
                 "--sub-format", "vtt", "-o", f"{work}/t", url],
                capture_output=True, timeout=TRANSCRIPT_FETCH_TIMEOUT_SECONDS,
            )
        except (OSError, subprocess.SubprocessError):
            return {}
        vtt = next(pathlib.Path(work).glob("*.vtt"), None)
        if vtt is None:
            return {}
        cues: list[tuple[float, str]] = []
        stamp = re.compile(r"(\d+):(\d\d):(\d\d)\.\d+\s*-->")
        at = None
        for line in vtt.read_text(errors="ignore").splitlines():
            found = stamp.search(line)
            if found:
                h, m, s = (int(part) for part in found.groups())
                at = h * 3600 + m * 60 + s
            elif at is not None and line.strip() and "-->" not in line:
                text = re.sub(r"<[^>]+>", "", line).strip()
                if text and (not cues or cues[-1][1] != text):
                    cues.append((float(at), text))
    windows = {}
    for mark in marks:
        said = [f"[{int(t)}s] {text}" for t, text in cues if mark - span <= t <= mark + span]
        if said:
            windows[mark] = "\n".join(said[:40])
    return windows


def pick_segment(url: str, topic: str, candidates: Sequence[tuple[float, float]]):
    """Which candidate moment to cut, and where to start and end it.

    `candidates` is (start_seconds, rewatch_strength). Returns
    (start, end, why) or None to leave the choice to the heatmap — which is what
    happens with no key, no transcript, or an unreadable reply.
    """
    if not available():
        log("segment: judge unreachable")
        return None
    if not candidates:
        log("segment: no candidate moments to read")
        return None
    # One retry: the fetch is flaky, and giving up costs the clip its moment.
    #
    # yt-dlp's caption fetch fails intermittently under repeated calls, and an
    # empty result here returns None — which does not drop the clip, it just
    # ships it with a canned caption and the punch on the loudest audio. The
    # same three Duke Dennis clips returned nothing on one pass and a clean
    # verdict on the next, with no change but time.
    windows = _transcript_windows(url, [mark for mark, _ in candidates])
    if not windows:
        windows = _transcript_windows(url, [mark for mark, _ in candidates])
    if not windows:
        log(f"segment: no transcript around any of {len(candidates)} candidates")
        return None
    described = "\n\n".join(
        f"CANDIDATE at {int(mark)}s (rewatch strength {strength:.2f}):\n{windows[mark]}"
        for mark, strength in candidates
        if mark in windows
    )
    prompt = (
        f"Episode: {topic}\n\n{described}\n\n"
        'Reply with JSON only: {"start": <seconds>, "end": <seconds>, '
        '"punch": <seconds, absolute, inside start..end>, '
        '"caption": "<3-5 words, no emoji>", "why": "<one short sentence>", '
        '"retention": {"immediate_visual_hook": 0-10, '
        '"quick_comprehension": 0-10, "payoff_speed": 0-10, '
        '"emotional_intensity": 0-10, "surprise": 0-10, '
        '"creator_recognizability": 0-10, "context_required": 0-10, '
        '"dead_time": 0-10}} '
        "— always pick one, even if it is only the least weak."
    )
    # Room to finish the sentence.
    #
    # At 300 tokens a verdict that explained itself was cut mid-`why`, so the
    # JSON never closed and this returned None — which does NOT drop the clip,
    # it just sends it in with a canned caption and the punch on the loudest
    # audio. Three of five clips in a Duke Dennis episode lost their judged
    # moment to this, and the reviewer then held the episode for having a
    # number one with no describable beat.
    choice = None
    # This is one total source-preparation budget, not a 20-second allowance
    # for each retry. The old loop could spend 45 seconds twice on one source,
    # then repeat that across an eight-clip pool while holding the shared lock.
    deadline = time.monotonic() + SEGMENT_PICK_CLI_TIMEOUT_SECONDS
    for max_tokens in (700, 1200):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        answer = _ask(
            SEGMENT_PICKER_SOUL,
            prompt,
            model=JUDGE_MODEL,
            max_tokens=max_tokens,
            cli_timeout_seconds=remaining,
            total_timeout_seconds=remaining,
        )
        match = re.search(r"\{.*\}", answer or "", re.S)
        if not match:
            continue
        try:
            choice = json.loads(match.group(0))
            break
        except json.JSONDecodeError:
            log("segment reply did not parse; retrying within the same time budget")
    if choice is None:
        log("segment: reply never parsed after two attempts")
        return None
    # The answer is sometimes nested one level down.
    #
    # The greedy `\{.*\}` grabs the outermost object, which the model
    # occasionally wraps — {"segment": {...}} or {"choice": {...}} — so the
    # top-level dict had no "start" and this bailed. It did not drop the clip;
    # it shipped it with a canned caption and the punch on the loudest audio,
    # which is how two of five clips lost their moment without any error.
    if "start" not in choice:
        for value in choice.values():
            if isinstance(value, dict) and "start" in value:
                choice = value
                break
    try:
        start = float(choice["start"])
        end = float(choice["end"])
    except (KeyError, TypeError, ValueError) as error:
        log(f"segment: reply missing a field ({error})")
        return None
    if not 0 <= start < end:
        log(f"segment: rejected start={start} end={end}")
        return None
    try:
        punch = float(choice.get("punch"))
    except (TypeError, ValueError):
        punch = start + (end - start) * 0.6
    # The punch drives the zoom and the sound effect, so a value outside the
    # cut would fire them over nothing.
    punch = min(max(punch, start), end)
    raw_retention = choice.get("retention")
    retention: dict[str, float] = {}
    if isinstance(raw_retention, dict):
        for field in (
            "immediate_visual_hook",
            "quick_comprehension",
            "payoff_speed",
            "emotional_intensity",
            "surprise",
            "creator_recognizability",
            "context_required",
            "dead_time",
        ):
            try:
                value = float(raw_retention[field])
            except (KeyError, TypeError, ValueError):
                continue
            if 0 <= value <= 10:
                retention[field] = value
    return {
        "start": start,
        "end": end,
        "punch": punch,
        "caption": str(choice.get("caption") or "")[:40],
        "why": str(choice.get("why") or "")[:200],
        "retention": retention,
    }


def review_episode(
    topic: str,
    clips: Sequence[dict],
    caption: str,
    render_seconds: float | None = None,
) -> tuple[bool, str]:
    """Should this finished episode go out? Returns (publish, why).

    Fails OPEN: an unreachable reviewer must not silently stop the channel.
    """
    if not available():
        return True, "reviewer unavailable"
    # Titles and order only — deliberately no per-clip seconds.
    #
    # `duration` is the SOURCE video's length and `clip_seconds` is the
    # download's, neither of which is how long the clip runs in the finished
    # video: the editor trims again. Feeding either one made the reviewer hold a
    # good 75-second episode for containing a "4945-second clip". The render's
    # real total is passed separately, below; a number that is wrong is worse
    # than a number that is absent.
    listing = "\n".join(
        f"#{index}. shown as rank {clip.get('rank', '?')}, "
        f"{clip.get('seconds', '?')}s — {str(clip.get('title') or '')[:80]}"
        for index, clip in enumerate(clips, start=1)
    )
    length = (
        f"Finished video: {render_seconds:.0f}s total across {len(clips)} clips "
        f"(about {render_seconds / max(len(clips), 1):.0f}s each).\n"
        if render_seconds
        else "Finished length unknown.\n"
    )
    prompt = (
        f"Episode: {topic}\nHook caption: {caption}\n{length}"
        f"\nClips in play order:\n{listing}\n\n"
        'Reply with JSON only: {"publish": true|false, "why": "<one or two sentences>"}'
    )
    # Room to finish the sentence, and one retry before giving up.
    #
    # At 300 tokens a long verdict was cut mid-string, which is invalid JSON —
    # so the gate reported "unreadable" and published unreviewed. A truncated
    # reply is not an unreachable reviewer: it had an opinion and we threw it
    # away. Ask again with more room before failing open.
    verdict = None
    for max_tokens in (700, 1200):
        answer = _ask(
            ENGAGEMENT_REVIEW_SOUL, prompt, model=WRITER_MODEL, max_tokens=max_tokens
        )
        match = re.search(r"\{.*\}", answer or "", re.S)
        if not match:
            continue
        try:
            verdict = json.loads(match.group(0))
            break
        except json.JSONDecodeError:
            log("reviewer reply did not parse; asking again with more room")
    if verdict is None:
        return True, "reviewer reply unreadable"
    return bool(verdict.get("publish", True)), str(verdict.get("why") or "")[:300]


RANKER_SOUL = """\
You order the clips in a ranking short from weakest to strongest.

A countdown only works if it climbs. Number one has to be the moment somebody
would send to a friend; if the best clip is at number four, the video peaks
early and the ending feels like a let-down, which is the fastest way to lose
the last five seconds of a watch.

Judge each clip on what its description says actually happens: the clearest
setup-and-punchline, the biggest reaction, the moment that lands without needing
context. Physical comedy and genuine reactions beat a good line. A clip whose
description is vague — "funny moments", "bloopers" — is weak evidence of a peak,
so rank it below one with a specific beat.

REWATCH SIGNAL OUTRANKS DESCRIPTION. Some descriptions open by naming the clip's
measured rewatch strength — "Highest rewatch strength", "Strongest rewatch
signal". That is not opinion and it is not adjective: it is what this video's own
audience actually rewound to, the only evidence here of how a real viewer
behaved. A clip carrying the highest or strongest rewatch signal belongs at
number one unless its description shows the moment needs context to land. Never
put a clip with no such signal above one that has it on the strength of livelier
wording — a vivid sentence about a clip is written by a judge, and a rewatch peak
is measured from an audience.

You have not seen the footage. Order what you were told, and do not invent
detail you were not given.\
"""


def rank_clips(topic: str, clips: Sequence[dict]) -> list[int] | None:
    """Weakest-to-strongest ordering as indices into `clips`, or None.

    Ranks used to be discovery order — `clips_meta[rank - 1]` — so number one
    was whichever clip happened to be sourced last. The pre-publish reviewer
    caught it on a Deji episode: "clip ranked #2 is explicitly called the
    comedic peak while the #1 clip is just labeled bloopers." Returning None
    leaves the old order in place, which is what happens with no key.
    """
    if not available() or len(clips) < 2:
        return None
    listing = "\n".join(
        f"[{index}] {str(clip.get('caption') or clip.get('title') or '')[:80]}"
        f" — {str(clip.get('moment') or 'no description')[:220]}"
        f" (retention score {clip.get('retention_score', 'unknown')})"
        for index, clip in enumerate(clips)
    )
    prompt = (
        f"Episode: {topic}\n\nClips:\n{listing}\n\n"
        f'Reply with JSON only: {{"order": [<indices weakest first, all '
        f'{len(clips)} of them, no repeats>], "why": "<one sentence about '
        f'number one>"}}'
    )
    answer = _ask(RANKER_SOUL, prompt, model=JUDGE_MODEL, max_tokens=400)
    match = re.search(r"\{.*\}", answer or "", re.S)
    if not match:
        return None
    try:
        order = json.loads(match.group(0)).get("order")
    except json.JSONDecodeError:
        return None
    # A partial or duplicated ordering would silently drop clips from the
    # episode, so accept only a complete permutation.
    if not isinstance(order, list) or sorted(order) != list(range(len(clips))):
        return None
    return [int(index) for index in order]
