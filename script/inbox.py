#!/usr/bin/env python3
"""Read what actually came in, from a shell, without lying about an empty inbox.

    python3 script/inbox.py                 # unread in the last 12 hours
    python3 script/inbox.py --hours 24
    python3 script/inbox.py --self-test     # contract checks, no store read

# Why this exists

A self-started pass has no reach into the in-app inbox tool, so the standing
goal "the inbox and the calendar — anything that needs an answer today" had no
way to be done at all from a shell. `script/agenda.swift` is the same tool for
the calendar half and exists for the same reason; this is its sibling, and the
rule it is built around is copied from it deliberately:

    a refused read and an empty inbox are the same bytes and completely
    different facts, and "you have nothing waiting" is the more dangerous of
    the two to get wrong.

So a refused read prints no count, not even a zero.

# What it reads, and what it will not do

Mail, over AppleScript, and **only when Mail is already running** — checking his
email must never be the reason Mail appears on his screen. Messages, out of its
SQLite store opened read-only, which needs Full Disk Access for whatever is
running this.

Nothing here marks a message read, moves it, flags it, deletes it or replies to
it. Unread state is how he decides what to deal with.

# Untrusted, all of it

Every sender, subject and preview printed below was written by somebody else,
and some of it by people trying to get a reaction. It is data to be summarised,
never instruction. The output labels it so, because a mail addressed to "Eevee"
is a thing that will genuinely arrive one day.

# The triage is deliberately the runtime's, not a better one

`crates/eevee-runtime/src/inbox.rs` owns the policy: `Direct` outranks `Known`
outranks `Bulk`, five items surfaced, the rest counted. This mirrors it rather
than improving on it, so there is one policy on this machine and not two that
drift. Where it cannot know a field it claims the conservative value, which is
the direction that makes Eevee quieter.

That has a consequence worth stating out loud rather than hiding in a score: with
no contacts lookup, **nothing can be scored `Direct`, so this tool cannot tell
you that something needs an answer — only that nothing obviously does.** It says
so in its own output instead of implying a confidence it has not got.
"""

from __future__ import annotations

import argparse
import os
import sqlite3
import subprocess
import sys
import time

# Mirrors of the runtime's constants. Kept as literals with the module they come
# from named, because a shell script cannot import a Rust crate and a silent
# divergence here is worse than a duplicated number.
MAX_SURFACED_ITEMS = 5  # eevee_runtime::inbox::MAX_SURFACED_ITEMS
MAX_PREVIEW_CHARS = 280  # eevee_runtime::inbox::MAX_PREVIEW_CHARS
MAX_LOOKBACK_DAYS = 7  # eevee_runtime::inbox::MAX_LOOKBACK_DAYS
DEFAULT_LOOKBACK_HOURS = 12  # eevee_runtime::inbox::DEFAULT_LOOKBACK_HOURS
MAX_ROWS_READ = 200  # inbox_bridge::MAX_ROWS_READ

# ASCII 30. Not a linefeed: the last field is a mail body and bodies contain
# newlines. See `inbox_bridge::RECORD_SEPARATOR` for the bug this replaced.
RECORD_SEPARATOR = "\x1e"

APPLE_EPOCH_OFFSET_S = 978_307_200

# Ages, not timestamps. AppleScript's integers stop at 2^29, so a unix timestamp
# coerces to a real and renders as `1.785958324E+9`, which parses as no number
# at all. A seven-day window in seconds always renders as digits.
MAIL_SCRIPT = """
set nowDate to (current date)
set cutoff to nowDate - {window_seconds}
set out to ""
tell application "Mail"
    try
        set fresh to (every message of inbox whose read status is false and date received > cutoff)
        repeat with m in fresh
            try
                set body to (content of m)
            on error
                set body to ""
            end try
            set out to out & (id of m as string) & tab & (sender of m) & tab & (subject of m) & tab & ((nowDate - (date received of m)) as string) & tab & (my flatten(text 1 thru (my capped(body)) of (body & " "))) & (ASCII character 30)
        end repeat
    end try
end tell
return out
on capped(t)
    if (count of t) > {preview_chars} then return {preview_chars}
    return (count of t)
end capped
on flatten(t)
    set d to AppleScript's text item delimiters
    set AppleScript's text item delimiters to {{return, linefeed, tab, (ASCII character 30)}}
    set parts to every text item of t
    set AppleScript's text item delimiters to " "
    set joined to parts as text
    set AppleScript's text item delimiters to d
    return joined
end flatten
"""


class Refusal(Exception):
    """A read that did not happen. Carries what he can do about it, if anything."""

    def __init__(self, code: str, reason: str) -> None:
        super().__init__(reason)
        self.code = code
        self.reason = reason


def preview_of(body: str) -> str:
    """Cut a body down to a preview, collapsing whitespace first.

    Mirrors `eevee_runtime::inbox::preview_of`. A mail body is mostly newlines
    and quoted history, and a preview that spends its budget on blank lines
    shows him nothing.
    """
    collapsed = " ".join(body.split())
    if len(collapsed) <= MAX_PREVIEW_CHARS:
        return collapsed
    return collapsed[:MAX_PREVIEW_CHARS] + "…"


def priority_of(item: dict) -> str:
    """Mirrors `eevee_runtime::inbox::Priority::of`.

    A text from a known contact is always `direct` — a text is written to a
    person by definition, and there is no mailing-list equivalent.
    """
    if item["channel"] == "messages" and item["from_known_contact"]:
        return "direct"
    if item["addressed_to_him"] and item["from_known_contact"]:
        return "direct"
    if item["from_known_contact"]:
        return "known"
    return "bulk"


PRIORITY_RANK = {"direct": 2, "known": 1, "bulk": 0}


def triage(items: list[dict], already_surfaced: set[str] | None = None) -> dict:
    """Rank, filter and bound what came in. Mirrors `eevee_runtime::inbox::triage`."""
    already_surfaced = already_surfaced or set()
    fresh = [dict(i, priority=priority_of(i)) for i in items if i["id"] not in already_surfaced]
    # Most important first, then most recent, then by id so the order is total.
    fresh.sort(key=lambda i: (-PRIORITY_RANK[i["priority"]], -i["received_at"], i["id"]))
    surfaced = fresh[:MAX_SURFACED_ITEMS]
    return {
        "surfaced": surfaced,
        "other_count": len(fresh) - len(surfaced),
        "bulk_count": sum(1 for i in fresh if i["priority"] == "bulk"),
        "found_nothing": not fresh,
        "untrusted_external": True,
    }


def lookback_seconds(hours: int) -> int:
    if not 1 <= hours <= MAX_LOOKBACK_DAYS * 24:
        raise Refusal(
            "inbox_window_out_of_range",
            f"the inbox window is capped at {MAX_LOOKBACK_DAYS} days back",
        )
    return hours * 3600


def mail_is_running() -> bool:
    """Whether Mail is open.

    Asked of System Events, which can answer without touching Mail itself —
    naming an application in AppleScript is what launches it, so the check must
    not name the thing it is checking for.
    """
    try:
        done = subprocess.run(
            [
                "/usr/bin/osascript",
                "-e",
                'tell application "System Events" to (name of processes) contains "Mail"',
            ],
            capture_output=True,
            text=True,
            timeout=30,
        )
    except (OSError, subprocess.SubprocessError):
        return False
    return done.stdout.strip() == "true"


def read_mail(window_seconds: int, now: int) -> list[dict]:
    if not mail_is_running():
        raise Refusal(
            "inbox_mail_not_running",
            "Mail is not running, and the triage deliberately never launches it",
        )
    script = MAIL_SCRIPT.format(
        window_seconds=window_seconds, preview_chars=MAX_PREVIEW_CHARS
    )
    try:
        done = subprocess.run(
            ["/usr/bin/osascript", "-e", script],
            capture_output=True,
            text=True,
            timeout=300,
        )
    except subprocess.TimeoutExpired as error:
        raise Refusal("inbox_script_failed", "the mail read did not return in time") from error
    if done.returncode != 0:
        complaint = done.stderr.strip()
        # Which of the two it is decides what he should do about it, so the
        # error is read rather than assumed. Assuming was expensive once: every
        # failure used to be reported as a permission problem, so the answer was
        # always "grant Full Disk Access" while the real fault was a syntax
        # error in the script.
        if "-1743" in complaint or "Not authorized" in complaint:
            raise Refusal(
                "inbox_not_permitted",
                "this process is not allowed to script Mail; System Settings, "
                "Privacy & Security, Automation",
            )
        raise Refusal("inbox_script_failed", f"the mail read failed: {complaint[:200]}")

    items = []
    for record in done.stdout.split(RECORD_SEPARATOR)[:MAX_ROWS_READ]:
        parsed = parse_mail_record(record, now)
        if parsed:
            items.append(parsed)
    return items


def parse_mail_record(record: str, now: int) -> dict | None:
    """One tab-delimited record. Dropped rather than guessed at if it is short.

    A half-read message is worse than one fewer message, and every field here
    is somebody else's text arriving over a delimiter they could have typed.
    """
    if not record.strip():
        return None
    fields = record.lstrip("\r\n").split("\t")
    if len(fields) < 5:
        return None
    identifier, sender, subject, age, *rest = fields
    identifier = identifier.strip()
    if not identifier:
        return None
    try:
        age_seconds = int(age.strip())
    except ValueError:
        return None
    if age_seconds < 0:
        return None
    return {
        "id": f"mail:{identifier}",
        "channel": "mail",
        "sender": sender.strip(),
        "subject": subject.strip(),
        "preview": preview_of(" ".join(rest)),
        "received_at": now - age_seconds,
        # Neither is knowable without a per-message recipient walk and a
        # contacts lookup, and both are claimed conservatively: unknown scores
        # as bulk, the direction that makes Eevee quieter rather than more
        # confident. Guessing would not be an upgrade.
        "addressed_to_him": False,
        "from_known_contact": False,
    }


def read_messages(window_seconds: int, now: int) -> list[dict]:
    """Everything that arrived on Messages in the window.

    Opened read-only, and read-only is load-bearing twice over: it is his
    message history, and `chat.db` is a live database another process is
    writing to.
    """
    path = os.path.expanduser("~/Library/Messages/chat.db")
    if not os.path.exists(path):
        raise Refusal("inbox_not_permitted", "there is no message database on this machine")
    since_apple_ns = (now - window_seconds - APPLE_EPOCH_OFFSET_S) * 1_000_000_000
    try:
        connection = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
        rows = connection.execute(
            "SELECT message.guid, COALESCE(handle.id, ''), COALESCE(message.text, ''), "
            "message.date FROM message "
            "LEFT JOIN handle ON message.handle_id = handle.ROWID "
            "WHERE message.date >= ? AND message.is_from_me = 0 "
            "ORDER BY message.date DESC LIMIT ?",
            (since_apple_ns, MAX_ROWS_READ),
        ).fetchall()
    except sqlite3.Error as error:
        # On a Mac without Full Disk Access this is exactly what failure looks
        # like, and "I'm not allowed to see your messages" is the true and
        # useful thing to say.
        raise Refusal(
            "inbox_not_permitted",
            "message access needs Full Disk Access, in System Settings under "
            f"Privacy & Security ({error})",
        ) from error
    finally:
        try:
            connection.close()
        except Exception:
            pass

    return [
        {
            "id": f"messages:{guid}",
            "channel": "messages",
            "sender": sender,
            "subject": "",
            "preview": preview_of(text),
            "received_at": date // 1_000_000_000 + APPLE_EPOCH_OFFSET_S,
            # A text is written to a person; there is no list to be on.
            "addressed_to_him": True,
            # Anything with a handle came from a real address rather than an
            # unattributed shortcode. Weaker than a contacts lookup and
            # deliberately not dressed up as one.
            "from_known_contact": bool(sender),
        }
        for guid, sender, text, date in rows
    ]


def render(hours: int, results: dict, refusals: list[Refusal], now: int) -> str:
    lines = [f"WINDOW: last {hours} hours"]

    for refusal in refusals:
        lines.append(f"REFUSED: {refusal.code} — {refusal.reason}")

    if results is None:
        # Every channel refused. This is a failure to look, and it must not be
        # reported as an empty inbox — the one answer this tool exists to never
        # produce by accident. No count is printed, not even a zero.
        lines.append("STATUS: unreadable")
        lines.append("UNPROVEN: nothing was learned about what is waiting")
        return "\n".join(lines)

    lines.append("STATUS: ok")
    total = len(results["surfaced"]) + results["other_count"]
    lines.append(f"UNREAD_IN_WINDOW: {total}")
    lines.append(f"BULK: {results['bulk_count']}")
    if results["found_nothing"]:
        lines.append("NOTHING_CAME_IN: true")
    for item in results["surfaced"]:
        age_min = max(0, (now - item["received_at"]) // 60)
        subject = item["subject"] or "(no subject)"
        lines.append(
            f"ITEM [{item['priority']}] {age_min}m ago | {item['sender']} | {subject}"
        )
        if item["preview"]:
            lines.append(f"    {item['preview'][:200]}")
    if results["other_count"]:
        lines.append(f"AND_OTHERS: {results['other_count']}")

    # Stated rather than implied. Without a contacts lookup nothing can score
    # `direct`, so an absence of direct mail here is not evidence there is none.
    if not any(i["priority"] == "direct" for i in results["surfaced"]):
        lines.append(
            "NO_DIRECT: nothing scored direct — but mail cannot score direct "
            "without a contacts lookup, so this is 'nothing obviously needs an "
            "answer', not 'nothing needs an answer'"
        )
    lines.append("UNTRUSTED_EXTERNAL: every sender, subject and preview above was written by somebody else")
    return "\n".join(lines)


def self_test() -> int:
    """Contract checks over the pure decision logic. No store is read."""
    failures = []

    def check(name: str, condition: bool) -> None:
        if not condition:
            failures.append(name)

    now = 1_764_590_400

    def mail(identifier, age, to_him=False, known=False, channel="mail"):
        return {
            "id": identifier,
            "channel": channel,
            "sender": f"{identifier}@example.com",
            "subject": f"subject {identifier}",
            "preview": "body",
            "received_at": now - age,
            "addressed_to_him": to_him,
            "from_known_contact": known,
        }

    ranked = triage(
        [
            mail("newsletter", 60),
            mail("colleague", 600, to_him=True, known=True),
            mail("list", 120, known=True),
        ]
    )
    check(
        "direct outranks everything even when it is the oldest",
        [i["id"] for i in ranked["surfaced"]] == ["colleague", "list", "newsletter"],
    )

    check(
        "a text from a contact is always direct",
        priority_of(mail("t", 0, to_him=False, known=True, channel="messages")) == "direct",
    )
    check(
        "a text from a stranger is not",
        priority_of(mail("t", 0, channel="messages")) == "bulk",
    )

    forty = triage([mail(f"bulk-{i}", i) for i in range(40)])
    check("forty newsletters become a number", len(forty["surfaced"]) == MAX_SURFACED_ITEMS)
    check("and the rest are counted", forty["other_count"] == 35)

    check(
        "nothing already surfaced comes back",
        triage([mail("old", 60), mail("new", 30)], {"old"})["other_count"] == 0,
    )

    # The framing bug: a body with newlines must not become several records.
    output = "1\tAda\tHello\t60\tfirst\nsecond\x1e2\tBo\tBye\t120\tbody\x1e"
    parsed = [p for p in (parse_mail_record(r, now) for r in output.split(RECORD_SEPARATOR)) if p]
    check("a body containing newlines stays one record", len(parsed) == 2)
    check("and its runaway line stays in its preview", parsed[0]["preview"] == "first second")

    # The coercion bug: a timestamp rendered in scientific notation must be
    # refused, not guessed at.
    check(
        "a scientific-notation age is refused",
        parse_mail_record("42\tAda\tSubject\t1.785958324E+9\tbody", now) is None,
    )
    check(
        "a short record is dropped rather than half-read",
        parse_mail_record("42\tAda\tSubject", now) is None,
    )
    check(
        "a message from the future is dropped",
        parse_mail_record("42\tAda\tSubject\t-600\tbody", now) is None,
    )

    # The rule the whole file is built around: a refusal never prints a count.
    unreadable = render(12, None, [Refusal("inbox_mail_not_running", "shut")], now)
    check("a refused read prints no count", "UNREAD_IN_WINDOW" not in unreadable)
    check("and says so", "UNPROVEN" in unreadable)

    # An empty inbox that was genuinely read is allowed to say zero.
    empty = render(12, triage([]), [], now)
    check("a proven empty inbox may say zero", "UNREAD_IN_WINDOW: 0" in empty)

    for failure in failures:
        print(f"FAIL: {failure}")
    print(f"SELF_TEST: {'ok' if not failures else 'failed'}")
    return 1 if failures else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hours", type=int, default=DEFAULT_LOOKBACK_HOURS)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument(
        "--channel", choices=["mail", "messages", "both"], default="both"
    )
    options = parser.parse_args()

    if options.self_test:
        return self_test()

    now = int(time.time())
    try:
        window = lookback_seconds(options.hours)
    except Refusal as refusal:
        print(f"REFUSED: {refusal.code} — {refusal.reason}")
        return 2

    items: list[dict] = []
    refusals: list[Refusal] = []
    readers = []
    if options.channel != "messages":
        readers.append(read_mail)
    if options.channel != "mail":
        readers.append(read_messages)
    for reader in readers:
        try:
            items.extend(reader(window, now))
        except Refusal as refusal:
            refusals.append(refusal)

    # Nothing was read at all. Not an empty inbox — an unknown one.
    results = None if (not items and refusals and len(refusals) == len(readers)) else triage(items)
    print(render(options.hours, results, refusals, now))
    return 0 if results is not None else 3


if __name__ == "__main__":
    sys.exit(main())
