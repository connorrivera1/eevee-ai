#!/bin/bash
#
# One slot of the channel: produce the episode that is due, publish it, stop.
#
# # Why this is not a queue drain
#
# It was, and that is how seven videos went out in an afternoon when the owner
# had asked for three a day. The old shape ran on a two-hour timer and pushed
# up to two staged episodes per tick, which meant the publishing rate was set
# by how often launchd woke up rather than by his schedule — two mechanisms
# for one decision, and the wrong one winning.
#
# His words: "ONLY 3 videos a day 3 hours apart... 3:30 pm EDT... 6:30 pm...
# 9:30 pm EDT. Then the next day at the exact same times."
#
# So the schedule is the only thing that decides. `autonomy prepare` stages the
# exact slot roughly an hour early without claiming it; `autonomy run-due`
# later consumes that bound artifact and owns the only claim/post transition.
# A tick with no due slot publishes nothing, no matter how much is sitting in
# the outbox.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
STATE_DIR="${RANKFORGE_STATE_DIR:-$HOME/Library/Application Support/com.eevee.desktop/rankforge-autonomy}"
cd "$ROOT" || exit 1

echo "=== $(date '+%Y-%m-%d %H:%M:%S %Z') tick ==="

# The state dir is the channel's memory: the connected Buffer channels, the
# creator rotation, today's claimed slots. `load_config` in the worker writes a
# generic default when the file is absent, which is right for first-time init
# and catastrophic here — on 2026-08-04 the old com.friday.desktop state dir
# went to the Trash and the very next tick re-initialized a default config and
# rendered off-canon topics on a schedule nobody chose. A missing config means
# the state moved or was destroyed; stop and say so rather than invent a channel.
if [ ! -f "$STATE_DIR/config.json" ]; then
  echo "REFUSING TO TICK: no worker configuration at $STATE_DIR"
  echo "the state dir must be restored or RANKFORGE_STATE_DIR corrected; a fresh default would fork the channel"
  exit 1
fi

# Hold sleep off across the slot that is about to fire.
#
# On 2026-08-07 four of eight slots died with `missed_publication_window`: the
# Mac slept between launchd ticks, an interval timer does not wake a sleeping
# machine, and by the time this ran the slot's fixed Buffer dueAt was already
# in the past. Nothing was broken — the schedule simply happened while nobody
# was running.
#
# So when a slot is inside the next hour, take an idle-sleep assertion that
# outlives this tick and covers the slot plus ten minutes, which is sourcing,
# the render and the Buffer call.
#
# What this cannot do, plainly: `caffeinate` prevents sleep, it never wakes
# anything. A Mac already asleep when the arming tick should have run stays
# asleep and the slot is still lost, and with the lid closed on battery macOS
# sleeps regardless of any assertion held here. This narrows the window; it
# does not close it.
#
# The pidfile is what keeps a fifteen-minute timer from stacking four
# `caffeinate` processes across one hour. Nothing is ever killed: only the PID
# this script itself wrote is consulted, a live `caffeinate` there means this
# tick has nothing to do, and anything else means the entry is stale and is
# overwritten. Signalling a recycled PID that now belongs to something else, in
# order to post a video, is not a trade worth making.
KEEP_AWAKE_PIDFILE="$STATE_DIR/caffeinate.pid"
# Resolved the way ./rankforge resolves it, and for the same reason: launchd
# hands this script a minimal PATH where `python3` is the Xcode stub.
KEEP_AWAKE_PYTHON=""
for candidate in /opt/homebrew/bin/python3 /usr/local/bin/python3 python3; do
  if command -v "$candidate" >/dev/null 2>&1; then
    KEEP_AWAKE_PYTHON="$candidate"
    break
  fi
done
NEXT_SLOT_SECONDS=""
if [ -n "$KEEP_AWAKE_PYTHON" ]; then
  NEXT_SLOT_SECONDS="$("$KEEP_AWAKE_PYTHON" -c '
import json, sys
from datetime import datetime, timezone
from pathlib import Path

now = datetime.now(timezone.utc)
try:
    state = json.loads((Path(sys.argv[1]) / "autonomy.json").read_text())
    plans = state.get("plans", {})
except Exception:
    plans = {}
best = None
for plan in plans.values():
    for slot in plan.get("slots", []):
        if slot.get("status") != "planned":
            continue
        try:
            when = datetime.fromisoformat(slot["scheduled_for"])
        except Exception:
            continue
        if when.tzinfo is None:
            when = when.replace(tzinfo=timezone.utc)
        seconds = int((when - now).total_seconds())
        if seconds >= 0 and (best is None or seconds < best):
            best = seconds
print(best if best is not None else "")
' "$STATE_DIR" 2>/dev/null || true)"
fi
case "${NEXT_SLOT_SECONDS:-}" in
  ''|*[!0-9]*) NEXT_SLOT_SECONDS="" ;;
esac
if [ -n "$NEXT_SLOT_SECONDS" ] && [ "$NEXT_SLOT_SECONDS" -le 3600 ]; then
  KEEP_AWAKE_RUNNING=""
  if [ -s "$KEEP_AWAKE_PIDFILE" ]; then
    KEEP_AWAKE_PID="$(cat "$KEEP_AWAKE_PIDFILE")"
    case "$KEEP_AWAKE_PID" in
      ''|*[!0-9]*) KEEP_AWAKE_PID="" ;;
    esac
    if [ -n "$KEEP_AWAKE_PID" ] && ps -o comm= -p "$KEEP_AWAKE_PID" 2>/dev/null | grep -q 'caffeinate$'; then
      KEEP_AWAKE_RUNNING="$KEEP_AWAKE_PID"
    fi
  fi
  if [ -n "$KEEP_AWAKE_RUNNING" ]; then
    echo "KEEP AWAKE: assertion $KEEP_AWAKE_RUNNING already covers the slot ${NEXT_SLOT_SECONDS}s out"
  else
    # Spawned into its OWN session, not with a plain `&`.
    #
    # `com.eevee.rankforge.daily` does not set `AbandonProcessGroup`, and
    # without it launchd kills whatever is left in the job's process group the
    # moment this script exits — a backgrounded `caffeinate` would be dead
    # seconds after it was started, which looks exactly like a keep-awake that
    # works. `setsid` is not on macOS, so the interpreter already resolved
    # above does it: `start_new_session` is a `setsid()` in the child.
    KEEP_AWAKE_PID="$("$KEEP_AWAKE_PYTHON" -c '
import subprocess, sys

child = subprocess.Popen(
    ["/usr/bin/caffeinate", "-i", "-s", "-t", sys.argv[1]],
    start_new_session=True,
    stdout=subprocess.DEVNULL,
    stderr=subprocess.DEVNULL,
)
print(child.pid)
' "$((NEXT_SLOT_SECONDS + 600))" 2>/dev/null || true)"
    case "$KEEP_AWAKE_PID" in
      ''|*[!0-9]*) KEEP_AWAKE_PID="" ;;
    esac
    if [ -n "$KEEP_AWAKE_PID" ]; then
      echo "$KEEP_AWAKE_PID" > "$KEEP_AWAKE_PIDFILE"
      echo "KEEP AWAKE: holding sleep off for $((NEXT_SLOT_SECONDS + 600))s; the next slot is ${NEXT_SLOT_SECONDS}s out"
    else
      echo "KEEP AWAKE: could not take a sleep assertion; the slot ${NEXT_SLOT_SECONDS}s out is exposed to sleep"
    fi
  fi
fi

# The T-60 preflight. Read-only, never fatal, and not a gate.
#
# Every failure that has cost a slot was knowable an hour earlier and nothing
# looked: the missing YouTube title and category that killed every automatic
# slot on 2026-08-05, a Buffer credential `status` never even opens on the
# owner-assumed-risk lane, a reviewed manifest that is present but ambiguous.
# `autonomy status` answers "is anything due", which is a different question
# from "will the thing that is due survive", and it is the only question this
# tick has ever asked.
#
# So each tick also checks the slot roughly sixty minutes out. The band is one
# tick wide, so every slot gets checked at least once; a tick with no slot in
# the band prints one line and moves on.
#
# `|| true`, and deliberately. The subcommand exits 2 on a failed check, and
# honouring that here would make the preflight a second mechanism deciding what
# publishes — the exact shape this file's header exists to warn about. It
# reports; the schedule decides. `set -uo pipefail` has no `-e`, so this could
# not abort the tick anyway, but the intent should not rest on that.
PREFLIGHT_OUT="$(./rankforge autonomy preflight --state-dir "$STATE_DIR" 2>&1 || true)"
echo "$PREFLIGHT_OUT"

# Publish audit. Read-only, and not a gate, for the same reason the preflight
# above is not: it reports, the schedule still decides.
#
# It exists because Buffer's `create_post` accepting a video is not the same
# as the channel receiving it. TikTok in particular has silently swallowed
# posts this pipeline logged as delivered — "The media for this post hit some
# delays while processing" arrives by email only, well after `run-due` already
# marked the slot posted and moved on, and nothing before this line ever read
# that mailbox back against the log. On 2026-08-03 and 2026-08-04 that gap let
# two TikTok drops sit in `uploads.log` as published with no error anywhere he
# would see it.
#
# So every tick checks recent history, not just today's slot, because the
# failure notice can arrive hours after the post it contradicts. `|| true`
# because a Mail.app hiccup must not stop the tick; the exit code is read
# straight after instead, the same shape `PREP_OUT`/`RUN_OUT` already use.
AUDIT_OUT="$(./rankforge publish-audit --days 3 2>&1 || true)"
AUDIT_STATUS=$?
if echo "$AUDIT_OUT" | grep -q '^NOT DELIVERED'; then
  echo "$AUDIT_OUT"
  echo "PUBLISH AUDIT: Buffer silently failed to deliver a post logged as published — reconnect/check the channel above"
  # One notification per failure, ever — not one per tick. The audit reads
  # three days of history on a fifteen-minute timer, so without a ledger the
  # same two dead posts rang his phone ~96 times a day, through the night,
  # until he asked for it to stop. The log lines above still print every tick;
  # it is only the ringing that is once-per-failure.
  #
  # Quiet hours are his too (silent 00:00-08:00): a stale delivery is not
  # life-safety, so a failure first seen at night stays out of the ledger and
  # rings once on the first tick after eight.
  NOTIFIED_LEDGER="$STATE_DIR/delivery-failures-notified.txt"
  CURRENT_FAILURES="$(echo "$AUDIT_OUT" | awk '/^NOT DELIVERED/ {print $3}' | sort -u)"
  NEW_FAILURES="$CURRENT_FAILURES"
  if [ -s "$NOTIFIED_LEDGER" ]; then
    NEW_FAILURES="$(echo "$CURRENT_FAILURES" | grep -vxF -f "$NOTIFIED_LEDGER" || true)"
  fi
  if [ -n "$NEW_FAILURES" ]; then
    if [ "$(date +%H)" -ge 8 ]; then
      osascript -e "display notification \"A post Buffer accepted never reached the channel.\" with title \"Eevee\" subtitle \"RankForge: silent delivery failure\"" >/dev/null 2>&1 || true
      echo "$NEW_FAILURES" >>"$NOTIFIED_LEDGER"
      sort -u "$NOTIFIED_LEDGER" -o "$NOTIFIED_LEDGER"
    else
      echo "PUBLISH AUDIT: new delivery failure noticed during quiet hours; the notification waits for morning"
    fi
  fi
elif [ "$AUDIT_STATUS" -gt 1 ]; then
  echo "PUBLISH AUDIT: could not check Buffer's mailbox for delivery failures ($AUDIT_STATUS); see output above"
  echo "$AUDIT_OUT"
fi

# Do something about what the audit just printed.
#
# Naming a lost post has been possible since 2026-08-03 and acting on one has
# not: the audit above reports, rings once, and leaves the episode missing from
# the channel and the dead post still holding that lane's three-hour cadence
# window. `reconcile-deliveries` is the half that acts. It reads Buffer's own
# wording for each failure and spends, at most once ever, one automatic repost
# on a channel that choked on the upload; a channel that judged the CONTENT
# ("flagged as potential spam", TikTok, 2026-08-07) is terminal and the same
# bytes never go out again.
#
# Only when the audit actually found something. The reconciler reads the same
# mailbox through the same AppleScript, and a clean tick — which is nearly all
# of them — has no reason to pay for a second pass over his inbox.
#
# Same discipline as the two steps above: `|| true`, and the printed result is
# the signal rather than the exit status. It publishes nothing on its own that
# the schedule did not already authorize — it can only re-send bytes that were
# claimed, journaled and posted once — so it is not a second mechanism deciding
# what goes out, and an unrecognized result is reported rather than assumed.
if echo "$AUDIT_OUT" | grep -q '^NOT DELIVERED'; then
  RECONCILE_OUT="$(./rankforge autonomy reconcile-deliveries --state-dir "$STATE_DIR" --days 3 2>&1 || true)"
  echo "$RECONCILE_OUT" | tail -20
  if ! echo "$RECONCILE_OUT" | grep -qE '"result": *"(idle|reconciled|blocked|failed)"'; then
    echo "RECONCILE ERROR: no recognized result; nothing was reposted"
  elif echo "$RECONCILE_OUT" | grep -q '"result": *"failed"'; then
    echo "RECONCILE: the one authorized repost did not land; it is spent and will not be tried again"
  elif echo "$RECONCILE_OUT" | grep -q '"result": *"blocked"'; then
    echo "RECONCILE BLOCKED: nothing was decided or reposted; the next tick tries again"
  elif echo "$RECONCILE_OUT" | grep -q '"result": *"reconciled"'; then
    echo "RECONCILE: the failure above is recorded and will never be judged a second time"
  else
    echo "RECONCILE: every delivery failure in the window was already reconciled"
  fi
fi

# Produce the due slot's episode. "idle" is the normal answer: this runs far
# more often than it publishes, because launchd cannot be trusted to fire at
# exactly 15:30.
# A rehearsal must not claim a slot.
#
# `autonomy run-due` mutates state before delivery is ever reached, so the
# first dry run marked a real slot failed. Read-only status answers the same
# question — is anything due — without spending the slot to find out.
if [ -n "${RANKFORGE_DRY_RUN:-}" ]; then
  echo "DRY RUN: reading the schedule; no slot will be claimed"
  RUN_OUT="$(./rankforge autonomy status --state-dir "$STATE_DIR" 2>&1)"
  if ! echo "$RUN_OUT" | grep -q '"due": *true'; then
    echo "DRY RUN: nothing is due right now"
    exit 0
  fi
  echo "DRY RUN: a slot is due; the real run would source, render and publish it"
  exit 0
fi

# Produce the T-60 slot now, while a render still has time to finish. This
# command can write only the plan, prepared/private registry, staged media, and
# exact-byte host mapping. It has no Buffer publisher and never claims a slot.
#
# Its answer is deliberately informational to this shell. `idle` and `blocked`
# are both reported, but neither is permission to deliver anything; the only
# publication decision below still comes from an independently recognized
# `run-due` result for a slot that is actually due.
PREP_OUT="$(./rankforge autonomy prepare --state-dir "$STATE_DIR" 2>&1)"
PREP_STATUS=$?
echo "$PREP_OUT" | tail -20
if ! echo "$PREP_OUT" | grep -qE '"result": *"(idle|blocked|prepared)"'; then
  echo "T-60 PREPARE ERROR: no recognized result (exit $PREP_STATUS); nothing was published by preparation"
elif echo "$PREP_OUT" | grep -q '"result": *"idle"'; then
  echo "T-60 PREPARE: no slot inside the production window"
elif echo "$PREP_OUT" | grep -q '"result": *"blocked"'; then
  echo "T-60 PREPARE BLOCKED: the upcoming slot remains unclaimed and unposted"
else
  echo "T-60 PREPARE: exact upcoming artifact staged; due worker will consume it"
fi

RUN_OUT="$(./rankforge autonomy run-due --state-dir "$STATE_DIR" 2>&1)"
RUN_STATUS=$?
echo "$RUN_OUT" | tail -20

# The pretty-printed status grows with the number of slots in today's plan.
# Once it crossed twenty lines, the tail above kept only the slot list and hid
# the top-level result plus the reason/blockers that explain what the worker
# actually did. Keep the bounded tail for context, then print one compact,
# machine-parsed summary from the complete response. A traceback or malformed
# response produces no summary and still reaches the fail-closed guard below.
RUN_SUMMARY=""
if [ -n "$KEEP_AWAKE_PYTHON" ]; then
  RUN_SUMMARY="$(printf '%s' "$RUN_OUT" | "$KEEP_AWAKE_PYTHON" -c '
import json, sys

try:
    payload = json.load(sys.stdin)
except Exception:
    raise SystemExit(0)
fields = (
    "result",
    "slot_id",
    "slot_status",
    "reason",
    "post_calls",
    # A retrying slot is not a stalled one, and the tick log is where that
    # difference has to be visible. Without these three, five consecutive
    # attempts on one slot read as five identical failures.
    "attempt",
    "attempts_remaining",
    "next_attempt_at",
    "escalated",
    "continuation_only",
    "blockers",
    "cadence_blocked_channels",
    "continuation_blockers",
    "completed_pending_slots",
    "resumed_remote_posts",
)
print(json.dumps({key: payload[key] for key in fields if key in payload}, sort_keys=True))
' 2>/dev/null || true)"
fi
if [ -n "$RUN_SUMMARY" ]; then
  echo "RUN-DUE SUMMARY: $RUN_SUMMARY"
fi

# The worker has to SAY something before anything is published.
#
# Every guard below this used to be "stop if you see X", and the publish at the
# bottom was what happened when none of them matched. That is fail-open: a
# `run-due` that crashed, was killed, or died in a traceback printed no result
# at all, matched no guard, and fell straight through to `deliver` on
# `ls -t outbox | head -1` — an arbitrary render that has nothing to do with
# this tick.
#
# It has never once fired for a good reason. `run-due` returns exactly five
# results — idle, failed, blocked, retrying, posted — and all five are handled
# below, so the fall-through is unreachable except by anomaly. Both times it has been
# reached it put a video on the channel nobody scheduled: the second IShowSpeed
# post on 2026-08-03, and a stale Jidion render at 00:21 on 2026-08-06, when a
# stuck `run-due` was killed mid-sourcing and this script read its silence as a
# green light. The second one consumed the three-hour spacing window and cost
# the 01:51 slot.
#
# So: an unrecognized result is a failure, not permission. Fail closed.
#
# The printed result is the signal, not the exit status: `cmd_autonomy_run_due`
# deliberately exits 2 on a `failed` slot, so refusing on non-zero alone would
# report every honestly-failed slot as a broken script. The status is carried
# into the message because when there is no result to read, it is the only
# clue left about how the worker died.
if ! echo "$RUN_OUT" | grep -qE '"result": *"(idle|failed|blocked|retrying|posted)"'; then
  echo "REFUSING TO PUBLISH: run-due reported no recognized result (exit $RUN_STATUS)"
  echo "a tick that cannot say what it did does not get to publish the outbox"
  exit 1
fi

if echo "$RUN_OUT" | grep -q '"result": *"idle"'; then
  echo "no slot due; nothing to publish"
  exit 0
fi

# Only publish a slot that actually succeeded.
#
# This checked for "idle" and treated everything else as a green light, so a
# slot that came back "failed" still had its render pushed to both channels —
# on 2026-08-03 that put a second IShowSpeed video out on a slot the worker had
# already marked failed. A failed slot is a slot whose output nobody vouched
# for; publishing it is exactly the thing the status is there to prevent.
if echo "$RUN_OUT" | grep -qE '"(result|slot_status)": *"(failed|blocked)"'; then
  echo "the due slot did not succeed; not publishing its render"
  exit 0
fi

# "retrying" is a failed attempt that did NOT retire the slot.
#
# The owner, 2026-08-09: "If something fails, DON'T SKIP THE FREAKING TIME SLOT
# TO POST A VIDEO... you diagnose, fix, and you try again until that video is
# posted." The worker now parks the slot behind a backoff instead of marking it
# terminally failed, so this tick has nothing to show and the next one will try
# again by itself.
#
# It must reach the same place `failed` does — no publish. A retrying slot is a
# slot whose output nobody vouched for, and its half-finished render is exactly
# what `ls -t outbox | head -1` would pick up at the bottom of this script.
if echo "$RUN_OUT" | grep -q '"result": *"retrying"'; then
  echo "the due slot failed an attempt and will be retried; not publishing anything"
  echo "$RUN_OUT" | grep -E '"(attempt|attempts_remaining|next_attempt_at)"' || true
  exit 0
fi

# "posted" means the WORKER already published it. Stop.
#
# `run-due` does its own Buffer publish on the owner-assumed-risk path, then
# returns "posted". This guard only listed idle/failed/blocked, so a slot the
# worker had just published fell straight through to `deliver` below and went
# out a second time — the same shape as the 2026-08-03 double IShowSpeed post,
# which is what this block was added to stop.
#
# It had never fired, because no slot had ever reached "posted": the claim/slot
# topic drift failed every slot after #1 before it could publish. Fixing that
# drift is what made this reachable, so the two changes belong together.
if echo "$RUN_OUT" | grep -qE '"(result|slot_status)": *"posted"'; then
  echo "the worker published this slot itself; not delivering it again"
  # And say which video, here, where the tick log keeps it. The worker has
  # already rung him; this is the written copy, and it is the only one on a
  # night the notification is held for quiet hours. `tail -20` above can cut
  # the line out of the middle of a long payload, so it is echoed again.
  echo "$RUN_OUT" | grep '"announcement"' || true
  exit 0
fi

# A slot ran, so exactly one episode is newly staged. Publish that one — never
# the backlog, which is held deliberately and is not this tick's business.
NEWEST="$(ls -t outbox 2>/dev/null | head -1)"
if [ -z "$NEWEST" ] || [ -f "outbox/$NEWEST/.delivered" ]; then
  echo "the due slot produced nothing new to publish"
  exit 0
fi

echo "publishing $NEWEST"
# RANKFORGE_DRY_RUN rehearses the whole autonomous run without publishing.
#
# Until now the only way to find out whether the scheduled path worked was to
# let it publish — which is how an unapproved video reached his channel on
# 2026-08-04. A path that cannot be rehearsed safely gets rehearsed unsafely.
DELIVER_ARGS=""
if [ -n "${RANKFORGE_DRY_RUN:-}" ]; then
  DELIVER_ARGS="--dry-run"
  echo "DRY RUN: no video will be published"
fi

if ./rankforge deliver --project "$NEWEST" $DELIVER_ARGS; then
  # A rehearsal must not mark the episode as delivered, or the real run would
  # skip it as already done.
  if [ -z "${RANKFORGE_DRY_RUN:-}" ]; then
    date -u +%Y-%m-%dT%H:%M:%SZ > "outbox/$NEWEST/.delivered"
  fi
  echo "published $NEWEST"
  # Tell him. An upload he has to go and discover is one he cannot react to.
  ./rankforge announce --project "$NEWEST" 2>/dev/null || true
else
  # Unmarked, so the next tick retries — but still only one per due slot.
  echo "publish failed; the next due slot will retry"
  exit 1
fi
