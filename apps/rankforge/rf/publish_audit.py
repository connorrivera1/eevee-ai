"""Reconcile what this pipeline says it published against what Buffer delivered.

# Why this exists

`uploads.log` is written the moment Buffer accepts a post. Acceptance is not
delivery: `create_post` returns an id for a *queued* update, and Buffer only
tries the network hop afterwards. When that hop fails — an expired channel
token, a video Buffer could not finish processing — nothing comes back down the
wire to this pipeline. The slot is marked done, the log gains a line, and the
video is not on the channel.

It has already happened. On 2026-08-03 and 2026-08-04 three updates to
`eeveesshorts` (TikTok) failed with "The media for this post hit some delays
while processing", and two of the three are sitting in `uploads.log` as
published. The owner's standing watch is for "slots that pass without posting",
and until now the only place that fact existed was an email nobody read.

# Why the mailbox is the source

The failure notice is the only signal Buffer volunteers, and it arrives as mail.
So this reads the notices out of Mail.app, parses what actually failed, and
matches each one back to the `uploads.log` line that claims it went out. No
Buffer credential is touched: this is a read of his own mailbox against a file
on disk, which means it also works when the API key does not.

A failure with no matching upload line is reported too, rather than dropped —
it means something published outside this pipeline, or before the log existed,
and that is worth seeing.
"""

from __future__ import annotations

import re
import subprocess
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

# Buffer's own wording. Both halves have varied in case ("TikTok" vs "Tiktok",
# "4:30 PM" vs "3:58 pm") across the five real notices on this machine, and the
# caption is separated from its label by U+2028, not a newline — matching on a
# plain `\s` would have worked by luck rather than by intent.
_ATTEMPT = re.compile(
    r"We tried to publish your post for\s+(?P<channel>.+?)\s*"
    r"\((?P<service>[^)]+)\)\s*at\s+(?P<clock>\d{1,2}:\d{2}\s*[APap][Mm])",
)
_ERROR = re.compile(
    r"following error:[\s\u2028\u2029\xa0]*[\"“](?P<error>.+?)[\"”]",
    re.S,
)
_CAPTION = re.compile(
    r"content that failed to post:[\s\u2028\u2029\xa0]*[\"“](?P<caption>.+?)[\"”]",
    re.S,
)

FAILURE_SUBJECT = "failed to post"

# What a failure's error text says about reposting the same bytes.
#
# Two kinds of notice have actually arrived on this machine. "The media for
# this post hit some delays while processing" (2026-08-03/04, and again on
# 08-04/08-06) is the channel choking on the upload, and the identical bytes
# went through by hand later — worth exactly one automatic retry. "…flagged as
# potential spam" (TikTok, 2026-08-07) is the channel judging the CONTENT, and
# reposting it verbatim invites the strike the rights gates exist to avoid.
#
# Policy wins any overlap, and an unrecognized wording is "unknown", which the
# reconciler treats like policy: never repost on a sentence nobody has read.
_TRANSIENT_ERROR = re.compile(
    r"media.{0,40}(processing|delays?)|process.{0,20}media"
    r"|time[d\s-]*out|timeout|temporar|try again",
    re.I,
)
_POLICY_ERROR = re.compile(
    r"spam|block(ed)?|reject|violat|guideline|polic(y|ies)"
    r"|copyright|not (be )?allowed|restrict",
    re.I,
)


def classify_failure(error: str) -> str:
    """One of "transient", "policy", or "unknown" for a delivery failure."""
    text = " ".join(str(error or "").split())
    if not text:
        return "unknown"
    if _POLICY_ERROR.search(text):
        return "policy"
    if _TRANSIENT_ERROR.search(text):
        return "transient"
    return "unknown"


@dataclass(frozen=True)
class BufferFailure:
    """One update Buffer accepted and then could not deliver."""

    received_at: datetime
    channel: str
    service: str
    attempted_at: datetime | None
    error: str
    caption: str


@dataclass(frozen=True)
class UploadRecord:
    """One line of `uploads.log` — this pipeline's claim that a video went out."""

    at: datetime
    slug: str
    title: str


@dataclass(frozen=True)
class Finding:
    """A delivery failure, and the upload line that claims otherwise."""

    failure: BufferFailure
    upload: UploadRecord | None

    @property
    def logged_as_published(self) -> bool:
        return self.upload is not None


def topic_phrase(slug: str) -> str:
    """The human topic buried in a project slug.

    `funniest-deji-moments-20260804-200636` and
    `funniest-coryxkenshin-moments-auto-20260805-023838-1` both name their topic
    in the leading words and then bookkeeping. The bookkeeping starts at the
    first `auto` or the first all-digit run, so the topic is everything before
    that — which is also, verbatim, what the posting caption says.
    """
    words: list[str] = []
    for token in slug.split("-"):
        if not token or token == "auto" or token.isdigit():
            break
        words.append(token)
    return " ".join(words).casefold()


def parse_failure_email(received_at: datetime, body: str) -> BufferFailure | None:
    """One Buffer failure notice, or None if this is not one.

    Returning None rather than raising is deliberate: the mailbox is not under
    our control and a template change must degrade to "found nothing" rather
    than take the audit down. The caller counts what it parsed against what it
    fetched so a silent template drift still shows up as a number.
    """
    attempt = _ATTEMPT.search(body)
    caption = _CAPTION.search(body)
    if attempt is None or caption is None:
        return None
    error = _ERROR.search(body)
    return BufferFailure(
        received_at=received_at,
        channel=attempt.group("channel").strip(),
        service=attempt.group("service").strip(),
        attempted_at=_clock_on_day(attempt.group("clock"), received_at),
        error=(error.group("error").strip() if error else "").replace("\u2028", " ").replace("\xa0", " "),
        caption=caption.group("caption").strip().replace("\u2028", " ").replace("\xa0", " "),
    )


def _clock_on_day(clock: str, day: datetime) -> datetime | None:
    """Buffer prints a wall clock with no date; the notice's own day supplies it.

    A notice has always arrived within an hour or two of the attempt, so the
    received date is the attempt date. If that ever stops being true the
    matching below still holds, because it keys on the topic and not the clock.
    """
    text = re.sub(r"\s+", " ", clock).strip().upper()
    try:
        parsed = datetime.strptime(text, "%I:%M %p")
    except ValueError:
        return None
    return day.replace(
        hour=parsed.hour, minute=parsed.minute, second=0, microsecond=0
    )


def read_uploads(record: Path) -> list[UploadRecord]:
    """Every line of `uploads.log`, skipping anything unparseable."""
    if not record.is_file():
        return []
    rows: list[UploadRecord] = []
    for line in record.read_text(encoding="utf-8", errors="ignore").splitlines():
        parts = line.split("\t")
        if len(parts) < 3:
            continue
        try:
            stamp = datetime.fromisoformat(parts[0].strip().replace("Z", "+00:00"))
        except ValueError:
            continue
        if stamp.tzinfo is None:
            stamp = stamp.replace(tzinfo=timezone.utc)
        rows.append(UploadRecord(at=stamp, slug=parts[1].strip(), title=parts[2].strip()))
    return rows


def match_upload(
    failure: BufferFailure, uploads: list[UploadRecord]
) -> UploadRecord | None:
    """The `uploads.log` line this failure contradicts, if there is one.

    Two conditions, both required. The slug's topic phrase must appear in the
    caption Buffer quoted back — that is an exact string the caption builder put
    there, not a fuzzy score. And the upload must have been logged on the same
    local day as the failure, because the rotation repeats a topic every seven
    days and the phrase alone would eventually match the wrong week.
    """
    day = (failure.attempted_at or failure.received_at).date()
    caption = failure.caption.casefold()
    candidates = [
        upload
        for upload in uploads
        if topic_phrase(upload.slug)
        and topic_phrase(upload.slug) in caption
        and upload.at.astimezone().date() == day
    ]
    if not candidates:
        return None
    # Nearest in time, so a topic posted twice in one day resolves to the
    # attempt it actually belongs to rather than to whichever came first.
    reference = failure.attempted_at or failure.received_at
    return min(candidates, key=lambda u: abs(u.at.astimezone() - reference))


def audit(failures: list[BufferFailure], uploads: list[UploadRecord]) -> list[Finding]:
    """Every delivery failure, newest first, paired with the line it contradicts."""
    findings = [Finding(failure=f, upload=match_upload(f, uploads)) for f in failures]
    findings.sort(key=lambda f: f.failure.received_at, reverse=True)
    return findings


# ── Reading the notices out of Mail.app ───────────────────────────────────────

# The received date is assembled field by field rather than coerced. AppleScript
# will hand back `«class isot»` as raw data that refuses to become text, and its
# plain string form is the localized "Tuesday, August 4, 2026 at 5:52:56 PM"
# with a narrow no-break space in it — a format that changes with his region
# settings. Six integers do not.
_SCRIPT = """
on pad(n)
  set t to (n as string)
  if length of t < 2 then set t to "0" & t
  return t
end pad

set out to ""
set cutoff to (current date) - ({days} * days)
tell application "Mail"
  set msgs to (messages of inbox whose date received > cutoff)
  repeat with m in msgs
    if (subject of m) contains "{subject}" then
      set d to date received of m
      set stamp to (year of d as string) & "-" & my pad(month of d as integer) ¬
        & "-" & my pad(day of d) & "T" & my pad(hours of d) & ":" ¬
        & my pad(minutes of d) & ":" & my pad((time of d) mod 60)
      set out to out & "<<<RF-MSG>>>" & linefeed & stamp & linefeed ¬
        & (content of m) & linefeed
    end if
  end repeat
end tell
return out
"""


def fetch_failure_emails(days: int = 7, runner=None) -> list[tuple[datetime, str]]:
    """(received_at, body) for every Buffer failure notice in the last `days`.

    Mail.app is asked rather than `~/Library/Mail` read directly: the maildir is
    behind Full Disk Access, which this process does not have and which is the
    owner's grant to give, while Automation for Mail is already granted. The
    same answer through the door that is open.
    """
    run = runner or _osascript
    raw = run(_SCRIPT.format(days=int(days), subject=FAILURE_SUBJECT))
    out: list[tuple[datetime, str]] = []
    for block in raw.split("<<<RF-MSG>>>")[1:]:
        head, _, body = block.lstrip("\n").partition("\n")
        try:
            stamp = datetime.strptime(head.strip(), "%Y-%m-%dT%H:%M:%S")
        except ValueError:
            continue
        out.append((stamp.astimezone(), body))
    return out


def _osascript(script: str) -> str:
    finished = subprocess.run(
        ["osascript", "-"],
        input=script,
        capture_output=True,
        text=True,
        timeout=300,
        check=False,
    )
    if finished.returncode != 0:
        raise RuntimeError(
            f"could not read Mail: {finished.stderr.strip()[:300]}"
        )
    return finished.stdout


def collect(days: int = 7, runner=None) -> tuple[list[BufferFailure], int]:
    """Parsed failures plus how many notices were fetched, so drift is visible."""
    messages = fetch_failure_emails(days=days, runner=runner)
    parsed = [
        failure
        for received_at, body in messages
        if (failure := parse_failure_email(received_at, body)) is not None
    ]
    return parsed, len(messages)
