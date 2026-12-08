"""Getting a staged episode from this Mac onto the channels.

# Why this exists

Everything between "the render is finished" and "Buffer has it" was, until now,
a thing done by hand. The pipeline staged an episode and stopped, and the last
few steps — serve the file somewhere public, hand Buffer the URL, name the
YouTube title and category — lived in a terminal history rather than in code.
That is fine once and useless daily.

# The awkward part, and why it is solved this way

Buffer does not accept an upload. Its entire mutation set is `createPost`,
`editPost`, `deletePost`, `movePostInQueue`, the post templates and
`createIdea` — there is no media endpoint. It *pulls* the video from a URL, and
it gives up after thirty seconds.

So publishing needs somewhere public to serve a file from, and the obvious
answers all want an account: R2, S3, a bucket, a CDN. `cloudflared` quick
tunnels want none — no login, no token, no configuration — which is the only
reason this can run unattended on a laptop without the owner first going and
signing up for object storage.

The tunnel is deliberately short-lived. It exists for the length of one publish
and dies with it, so nothing on this machine stays reachable from the internet
a moment longer than the upload needs. The directory it serves is the outbox
and nothing above it.
"""

from __future__ import annotations

import fcntl
import hashlib
import json
import re
import shutil
import subprocess
import tempfile
import time
import urllib.request
from contextlib import contextmanager
from pathlib import Path
from typing import Iterator, Sequence

from .config import OUTBOX_DIR
from .publish import delivery_path
import os

import pathlib

from datetime import datetime, timezone

from .util import log

BUFFER_MCP_URL = "https://mcp.buffer.com/mcp"

# Buffer abandons a media fetch at thirty seconds. Anything approaching that is
# already a failure in slow motion, so the delivery encode targets a fraction of
# it — see `_write_delivery_encode`.
BUFFER_FETCH_BUDGET_SECONDS = 30

_TUNNEL_URL = re.compile(rb"https://[a-z0-9-]+\.trycloudflare\.com")

# YouTube's "Comedy" category. Buffer wants the numeric id, not the name — it
# rejects `category: "Comedy"` with `expected string ... categoryId`.
YOUTUBE_COMEDY_CATEGORY_ID = "23"


class DeliveryError(RuntimeError):
    """Publishing could not be completed, with a reason worth reading."""


@contextmanager
def public_outbox(port: int = 8787, timeout: float = 40.0) -> Iterator[str]:
    """Serve the outbox on a temporary public URL, and tear it down after.

    Yields the base URL. Both processes are killed on the way out even when the
    body raises, because a tunnel that outlives its publish is a directory on
    this laptop left open to the internet.
    """
    # Threaded, not `python -m http.server`.
    #
    # The CLI server handles one request at a time. Buffer opens more than one
    # connection to fetch a video — a HEAD, then ranged GETs — and against a
    # single-threaded server those queue behind each other until it gives up
    # with "Invalid post: Video could not be read from its URL." The file was
    # fine; the server would only talk to one caller at once.
    server = subprocess.Popen(
        [
            "python3", "-c",
            "import functools,http.server,socketserver,sys;"
            "h=functools.partial(http.server.SimpleHTTPRequestHandler,"
            "directory=sys.argv[1]);"
            "socketserver.ThreadingTCPServer.allow_reuse_address=True;"
            "socketserver.ThreadingTCPServer(('127.0.0.1',int(sys.argv[2])),h)"
            ".serve_forever()",
            str(Path(OUTBOX_DIR).resolve()), str(port),
        ],
        cwd=str(Path(OUTBOX_DIR).resolve()),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    tunnel = subprocess.Popen(
        ["cloudflared", "tunnel", "--url", f"http://127.0.0.1:{port}"],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    try:
        deadline = time.monotonic() + timeout
        url = ""
        assert tunnel.stdout is not None
        while time.monotonic() < deadline:
            line = tunnel.stdout.readline()
            if not line:
                break
            found = _TUNNEL_URL.search(line)
            if found:
                url = found.group(0).decode()
                break
        if not url:
            raise DeliveryError(
                "cloudflared did not report a public URL; is it installed?"
            )
        log(f"serving the outbox at {url}")
        yield url
    finally:
        for process in (tunnel, server):
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()


def fetchable_media(stage_dir: Path) -> Path:
    """The copy a scheduler should be pointed at.

    The delivery encode when staging wrote one, otherwise the master. Pointing
    Buffer at a 37 MB master is how the first real publish attempt died.
    """
    master = next(
        (
            path
            for path in sorted(stage_dir.glob("*.mp4"))
            if not path.stem.endswith("_web")
        ),
        None,
    )
    if master is None:
        raise DeliveryError(f"no rendered video in {stage_dir}")
    delivery = delivery_path(master)
    return delivery if delivery.is_file() else master



# Where renders are served from.
#
# Buffer pulls video from a URL and has no upload endpoint, so an episode needs
# a public link before it can be posted. The first attempt used a cloudflared
# quick tunnel: free, no account, and rate-limited into uselessness after a
# handful of publishes — it served a file happily at 11am and refused every
# connection by 2pm, which Buffer reported as "Video could not be read from its
# URL."
#
# A public GitHub repo is the boring answer that holds up: a stable CDN, no new
# account, and the `gh` credentials already on this machine. The videos in it
# are the ones being published to the world anyway, so it carries nothing that
# was not already going public.
# Moved off `projectKAIRA/eevee-media` on 2026-08-11.
#
# The authenticated account (`connorrivera1`) has no write access to the
# projectKAIRA org, so every push returned `403 Permission denied` and
# `host_media` failed — which surfaced only as `hosted_media_missing`, a
# blocker that names the SHA and says nothing about the 403 underneath it.
# Buffer cannot pull a video it has no URL for, so TikTok delivery was dead for
# any episode whose media had not already been hosted, and the reason was two
# layers down.
#
# This repo is under the same account that holds the token, so the permission
# cannot silently lapse again. It only ever holds rendered episodes, which are
# already public on the channels.
MEDIA_REPO = "connorrivera1/eevee-media"
MEDIA_BASE = f"https://raw.githubusercontent.com/{MEDIA_REPO}/main"



# Tags that belong on every ranking Short, whatever it is about.
#
# Short-form discovery leans on these hard, and they were simply absent: the
# daily job called `deliver` without a caption, so every unattended post went
# out with the default "<title> 😭 #shorts" and nothing else. Four videos
# published today carried one hashtag between them.
_ALWAYS_TAGS = ("shorts", "funny", "fails", "viral", "comedy")

# Extra tags per subject, so a soccer video is findable by people searching
# football. Keyed on the same stems `matches_topic` uses.
_TOPIC_TAGS = {
    "soccer": ("soccer", "football", "futbol"),
    "football": ("football", "nfl", "soccer"),
    "basketball": ("basketball", "nba", "hoops"),
    "baseball": ("baseball", "mlb"),
    "hockey": ("hockey", "nhl"),
    "goalkeeper": ("goalkeeper", "soccer", "saves"),
    "parkour": ("parkour", "freerunning", "stunts"),
    "skateboard": ("skateboarding", "skate"),
    "gaming": ("gaming", "gamer", "twitch"),
    "pet": ("pets", "dogs", "cats", "animals"),
    "pets": ("pets", "dogs", "cats", "animals"),
    "wedding": ("wedding", "weddingfails"),
    "prank": ("prank", "pranks"),
    "pranks": ("prank", "pranks"),
    "gym": ("gym", "gymfails", "fitness"),
    "kid": ("kids", "kidsoftiktok"),
    "kids": ("kids", "kidsoftiktok"),
    "car": ("cars", "carfails"),
    "cooking": ("cooking", "kitchenfails"),
    "ski": ("skiing", "snow"),
    "karaoke": ("karaoke", "singing"),
}

# Six. The owner's number, and the right one: TikTok's caption is short, a wall
# of tags reads as spam on every platform, and the specific ones do the work
# anyway. Ordered most-specific-first so the six that survive are the ones that
# actually describe the video.
MAX_HASHTAGS = 6


def hashtags_for(topic: str) -> list[str]:
    """The tags a given episode should carry, most specific first."""
    words = [
        word.strip(".,!?")
        for word in topic.casefold().split()
        if word not in {"ranking", "the", "of", "a", "and", "most"}
    ]
    tags: list[str] = []

    def add(tag: str) -> None:
        tag = "".join(ch for ch in tag if ch.isalnum())
        if tag and tag not in tags and len(tags) < MAX_HASHTAGS:
            tags.append(tag)

    for word in words:
        for extra in _TOPIC_TAGS.get(word, ()):
            add(extra)
    # The subject as ONE tag before its individual words.
    #
    # The niche is now "funniest <creator> moments", and a creator is usually
    # two words. Splitting them gave "#kai #cenat" — a tag nobody searches and
    # a second tag that means nothing — when the whole point of these videos is
    # being findable by the creator's name. "#kaicenat" is the tag that exists.
    subject = [
        word for word in words
        if word not in {"funny", "funniest", "moments", "best", "worst"}
        and len(word) > 1
    ]
    if len(subject) > 1:
        add("".join(subject))
    for word in subject:
        if len(word) > 2:
            add(word)
    for tag in _ALWAYS_TAGS:
        add(tag)
    return tags


# Openers that give somebody a reason to stay past the first second.
#
# "Ranking the funniest soccer moments" is a label, not a hook — it tells a
# scroller exactly what they are about to see and gives them no reason to wait
# for it. These pose a question, set a bet, or dare the viewer, which is what
# the format is actually for: the whole video is a countdown to number one.
#
# `{topic}` is the subject with the framing stripped, so "Ranking Funniest Pet
# Fails" reads as "pet fails".
_HOOKS = (
    "number 1 broke me 💀 {topic}",
    "you will not guess number 1 😭 {topic}",
    "I was NOT ready for number 1 🤣 {topic}",
    "bet you cannot watch this without laughing 😭 {topic}",
    "number 3 had me on the floor 💀 {topic}",
    "the last one is unfair 😭 {topic}",
    "which one got you? 🤣 {topic}",
    "number 1 should be illegal 💀 {topic}",
    "I have watched number 1 forty times 😭 {topic}",
    "tell me number 2 is not the funniest thing you've seen 🤣 {topic}",
    "stay for number 1, trust me 💀 {topic}",
    "ranked worst to best and number 1 is criminal 😭 {topic}",
)


def _subject(topic: str) -> str:
    """The topic without the ranking framing: "funniest pet fails"."""
    words = [
        word for word in topic.split()
        if word.casefold() not in {"ranking", "the", "a"}
    ]
    return " ".join(words).casefold()


def caption_for(topic: str, lead: str | None = None, *, seed: str | None = None) -> str:
    """A publishable caption: a hook, then six hashtags.

    The hook is chosen by a hash of the slug rather than at random, so the same
    episode captions identically on YouTube and TikTok and across a retry —
    a video that posts twice with two different captions looks like a bot.
    """
    if lead is None:
        key = seed or topic
        index = int(hashlib.sha1(key.encode()).hexdigest(), 16) % len(_HOOKS)
        lead = _HOOKS[index].format(topic=_subject(topic))
    return lead.strip() + " " + " ".join(f"#{tag}" for tag in hashtags_for(topic))


def host_media(stage_dir: Path, checkout: Path | None = None) -> tuple[str, str]:
    """Push an episode's video and thumbnail, and return their public URLs.

    Idempotent: pushing a render that is already there is a no-op commit, so a
    retried delivery does not need to care whether the last one got this far.
    """
    media = fetchable_media(stage_dir)
    slug = stage_dir.name
    work = checkout or Path(tempfile.gettempdir()) / "eevee-media"
    if not (work / ".git").is_dir():
        subprocess.run(
            ["git", "clone", "--depth", "1",
             f"https://github.com/{MEDIA_REPO}.git", str(work)],
            check=True, capture_output=True,
        )
    else:
        subprocess.run(["git", "-C", str(work), "pull", "--ff-only", "-q"],
                       check=False, capture_output=True)

    video_name = f"{slug}_web.mp4"
    thumb_name = f"{slug}_thumb.jpg"
    shutil.copy2(media, work / video_name)
    thumb = stage_dir / "thumbnail.jpg"
    if thumb.is_file():
        shutil.copy2(thumb, work / thumb_name)

    subprocess.run(["git", "-C", str(work), "add", "-A"], check=True,
                   capture_output=True)
    # `commit` exits non-zero when there is nothing staged, which is the normal
    # result of re-hosting an unchanged render rather than a failure.
    subprocess.run(["git", "-C", str(work), "commit", "-q", "-m", f"Add {slug}"],
                   check=False, capture_output=True)
    subprocess.run(["git", "-C", str(work), "push", "-q", "origin", "HEAD"],
                   check=True, capture_output=True)
    log(f"hosted {video_name} on {MEDIA_REPO}")
    return f"{MEDIA_BASE}/{video_name}", f"{MEDIA_BASE}/{thumb_name}"


# ── Filling the autonomy worker's `hosted_media` gate ──────────────────────
#
# `autonomy_worker.py` reads `config.hosted_media` as strict, pre-validated
# input by default — a `{sha256: https-url}` map nothing reaches out over the
# network to populate on its own. Nothing ever passed it a way to, so every
# slot staged a render, found no entry for its own SHA-256, and stopped —
# `hosted_media_missing`, every time, even with
# `PUBLISH_WITH_OWNER_ASSUMED_RISK` on.
#
# `host_media` (above) already solves the actual hosting problem — a public
# GitHub repo, pushed with the `gh` credentials already on this machine — for
# the older manual `rankforge deliver` path. `autonomy_worker.run_due` and
# `_run_due_locked` now accept it directly as their optional `media_hoster`
# argument (`Callable[[Path], tuple[str, str]]`, exactly this function's
# signature) and call it themselves, right before raising
# `hosted_media_missing`, merging the result into the saved config through
# `save_config`. `cmd_autonomy_run_due` in `cli.py` — the one entrypoint
# `daily.sh` actually drives — passes `host_media` as that argument; every
# other caller, including the whole test suite, passes none and keeps the
# prior strict-input behavior exactly.


def host_authorized_media(stage_dir: Path, checkout: Path | None = None) -> tuple[str, str]:
    """Push the EXACT bytes the artifact is authorized as, content-addressed.

    # Why this exists next to `host_media`

    `host_media` publishes `fetchable_media`, which prefers the `_web` delivery
    re-encode whenever ffmpeg produced one. That is right for the manual
    `rankforge deliver` path, where the point is a file Buffer can actually
    fetch and nothing downstream re-hashes it.

    It is wrong for the autonomy worker, and silently so. That path keys
    `config.hosted_media` on `artifact.video_sha256` — the MASTER's hash — and
    then calls `publisher.verify_hosted_media`, which fetches the URL and
    re-hashes what it gets. Hosting the `_web` copy under the master's key
    means the fetch returns different bytes than the key promises, every single
    time, so the slot moves from `hosted_media_missing` to
    `hosted_media_not_ready` and still never posts.

    So this hosts the one file whose SHA-256 *is* `video_sha256`, and names it
    after that hash. The URL is then content-addressed: it cannot serve
    anything other than what it claims to, and the verification that follows is
    a real check rather than a formality.

    Returns `(url, sha256)`. Raises `DeliveryError` if no file in `stage_dir`
    hashes to `expected_sha256` — which means the staged render and its
    authorization have diverged, and posting it would publish something nobody
    approved.
    """
    expected = _authorized_sha256(stage_dir)
    video = _file_hashing_to(stage_dir, expected)
    if video is None:
        raise DeliveryError(
            f"no file in {stage_dir} hashes to the authorized {expected[:12]}...; "
            "the render and its authorization have diverged"
        )

    work = checkout or Path(tempfile.gettempdir()) / "eevee-media"
    if not (work / ".git").is_dir():
        subprocess.run(
            ["git", "clone", "--depth", "1",
             f"https://github.com/{MEDIA_REPO}.git", str(work)],
            check=True, capture_output=True,
        )
    else:
        subprocess.run(["git", "-C", str(work), "pull", "--ff-only", "-q"],
                       check=False, capture_output=True)

    # Named for its own hash, so the URL cannot serve anything else and a
    # re-host of the same render is a genuine no-op rather than an overwrite.
    name = f"{expected}{video.suffix or '.mp4'}"
    shutil.copy2(video, work / name)
    subprocess.run(["git", "-C", str(work), "add", "-A"], check=True,
                   capture_output=True)
    # Exits non-zero when nothing is staged, which is the normal result of
    # re-hosting an unchanged render rather than a failure.
    subprocess.run(["git", "-C", str(work), "commit", "-q", "-m", f"Add {name}"],
                   check=False, capture_output=True)
    subprocess.run(["git", "-C", str(work), "push", "-q", "origin", "HEAD"],
                   check=True, capture_output=True)
    log(f"hosted authorized {expected[:12]}... on {MEDIA_REPO}")
    return f"{MEDIA_BASE}/{name}", expected


def _authorized_sha256(stage_dir: Path) -> str:
    """The SHA-256 the staged artifact is authorized as."""
    meta_file = stage_dir / "metadata.json"
    if not meta_file.is_file():
        raise DeliveryError(f"staged metadata missing: {meta_file}")
    try:
        record = json.loads(meta_file.read_text())
    except json.JSONDecodeError as error:
        raise DeliveryError(f"unreadable staged metadata: {error}") from error
    value = record.get("video_sha256") or record.get("sha256")
    if not isinstance(value, str) or not re.fullmatch(r"[a-f0-9]{64}", value):
        raise DeliveryError(f"staged metadata has no usable video_sha256: {meta_file}")
    return value


def _file_hashing_to(stage_dir: Path, expected: str) -> Path | None:
    """The file in `stage_dir` whose contents hash to `expected`, if any."""
    for candidate in sorted(stage_dir.glob("*.mp4")):
        digest = hashlib.sha256()
        with candidate.open("rb") as handle:
            for chunk in iter(lambda: handle.read(1 << 20), b""):
                digest.update(chunk)
        if digest.hexdigest() == expected:
            return candidate
    return None


def buffer_call(api_key: str, tool: str, arguments: dict) -> dict:
    """One Buffer MCP tool call, with its error surfaced rather than swallowed."""
    body = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": tool, "arguments": arguments},
        }
    ).encode()
    request = urllib.request.Request(
        BUFFER_MCP_URL,
        data=body,
        headers={
            "Authorization": f"Bearer {api_key}",
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        },
    )
    with urllib.request.urlopen(request, timeout=120) as response:
        raw = response.read().decode()
    match = re.search(r"\{.*\}", raw, re.S)
    if match is None:
        raise DeliveryError(f"unreadable Buffer response: {raw[:200]}")
    payload = json.loads(match.group(0))
    if "error" in payload:
        raise DeliveryError(str(payload["error"])[:300])
    content = payload.get("result", {}).get("content", [{}])[0].get("text", "")
    try:
        return json.loads(content)
    except json.JSONDecodeError:
        return {"text": content}


def post_to_channel(
    api_key: str,
    *,
    channel_id: str,
    service: str,
    media_url: str,
    thumbnail_url: str,
    title: str,
    caption: str,
) -> dict:
    """Publish one staged episode to one connected channel.

    `metadata` is per-service on purpose: YouTube refuses a post with no title
    and no `categoryId`, and neither field means anything to TikTok.

    The visibility key is `privacy`, not `privacyStatus`. Buffer's create_post
    schema names an enum `privacy` (public/private/unlisted) and drops unknown
    keys silently, so every episode this path has ever published went out at
    YouTube's default visibility rather than at the one asked for here — it
    happened to match, which is why nothing ever surfaced it.
    """
    arguments: dict = {
        "channelId": channel_id,
        "schedulingType": "automatic",
        "mode": "shareNow",
        "text": caption,
        "assets": [{"video": {"url": media_url, "thumbnailUrl": thumbnail_url}}],
    }
    if service == "youtube":
        arguments["metadata"] = {
            "youtube": {
                "title": title[:100],
                "categoryId": YOUTUBE_COMEDY_CATEGORY_ID,
                "privacy": "public",
            }
        }
    result = buffer_call(api_key, "create_post", arguments)
    # Buffer answers HTTP 200 for several distinct failures, in two different
    # shapes, and getting this wrong reports a publish that never happened.
    #
    #   {"status": "error", "error": {"message": "...lost authorization..."}}
    #   {"error": "Invalid post: Video could not be read from its URL.",
    #    "httpCode": 400}
    #
    # The first was the only one checked, so the second — a rejected post —
    # was logged as "published". Both are failures. So is anything that comes
    # back without an id, because a created post always has one.
    error = result.get("error")
    if error:
        reason = error.get("message") if isinstance(error, dict) else str(error)
        raise DeliveryError(f"{service}: {reason}")
    if str(result.get("status")) == "error":
        raise DeliveryError(f"{service}: rejected with no reason given")
    if not result.get("id"):
        raise DeliveryError(f"{service}: no post id returned — {str(result)[:120]}")
    return result


def connected_channels(api_key: str, organization_id: str) -> list[dict]:
    """Channels Buffer can actually post to right now.

    A disconnected channel is filtered out rather than attempted: its failure
    arrives as a created-then-errored post, which pollutes the queue and reads
    like a bug in this pipeline rather than an expired token.
    """
    listed = buffer_call(
        api_key, "list_channels", {"organizationId": organization_id}
    )
    items = listed if isinstance(listed, list) else listed.get("channels", [])
    live, dead = [], []
    for channel in items:
        (dead if channel.get("isDisconnected") else live).append(channel)
    for channel in dead:
        log(
            f"skipping {channel.get('service')} '{channel.get('name')}': "
            "Buffer has lost authorization — reconnect it in Buffer"
        )
    return live


# ── The spacing the owner asked for, held by the code ─────────────────────────

MIN_PUBLISH_GAP_SECONDS = 3 * 60 * 60


class TooSoonError(DeliveryError):
    """A publish came too close behind the last one."""


def _upload_channels(parts: list[str]) -> frozenset[str] | None:
    """The channels a log line says it reached, or None when it does not say.

    Column four is the channel column and it is new, so every line written
    before this existed — and any future writer that does not fill it in —
    parses as None. None means "unknown", and unknown deliberately gates every
    channel: a line that cannot prove it was TikTok-only must not be read as
    proof that YouTube is clear.
    """
    if len(parts) < 4:
        return None
    tokens = {token.strip() for token in parts[3].split(",")}
    tokens.discard("")
    return frozenset(tokens) or None


def _line_gates_channel(recorded: frozenset[str] | None, channel_id: str) -> bool:
    """Does this log line hold `channel_id` shut?

    Tokens are written `service:id` by `deliver` and bare `id` by the autonomy
    worker — both identify the same destination, so either form matches. The
    id is the authority; the service prefix is there so the log stays readable
    by the person who has to audit it at two in the morning.
    """
    if recorded is None:
        return True
    target = channel_id.strip()
    if not target:
        return False
    return any(
        token == target or token.rsplit(":", 1)[-1] == target for token in recorded
    )


def _upload_rows(
    record: "pathlib.Path",
) -> list[tuple[datetime, frozenset[str] | None]]:
    """Every readable line as (when it posted, which channels it reached)."""
    if not record.exists():
        return []
    rows: list[tuple[datetime, frozenset[str] | None]] = []
    for line in record.read_text(errors="ignore").splitlines():
        parts = line.split("\t")
        head = parts[0].strip()
        if not head:
            continue
        try:
            stamp = datetime.fromisoformat(head.replace("Z", "+00:00"))
        except ValueError:
            continue
        if stamp.tzinfo is None:
            stamp = stamp.replace(tzinfo=timezone.utc)
        rows.append((stamp, _upload_channels(parts)))
    return rows


def seconds_since_last_publish(record: "pathlib.Path") -> float | None:
    """How long since the previous upload, or None if there is no record."""
    rows = _upload_rows(record)
    if not rows:
        return None
    latest = max(stamp for stamp, _ in rows)
    return (datetime.now(timezone.utc) - latest).total_seconds()


def channel_spacing_blockers(
    record: "pathlib.Path",
    *,
    channels: "Sequence[str]",
    minimum: float | None = None,
    now: datetime | None = None,
) -> dict[str, float]:
    """Which of these channels a recent publish still holds shut, and by how long.

    # Why this is per-channel

    The guard below measures the whole log against one clock, so any publish
    gated every destination for three hours. The owner watched that cost him
    real videos on 2026-08-06: a TikTok catch-up posted Kai Cenat, and the
    YouTube slot three hours later — a channel that had received nothing —
    was refused because of it. Two channels, two audiences, two algorithms;
    they were never competing for the same budget except in this file.

    So the 180-minute rule is unchanged and still absolute. It is simply asked
    once per channel, against only the publishes that reached that channel.

    A line that does not record its channels counts against all of them. That
    is the honest reading of a log that predates the column, and it means this
    can only ever be as permissive as the evidence allows.
    """
    if os.environ.get("RANKFORGE_ALLOW_CLOSE_PUBLISH", "").strip():
        return {}
    gap = minimum if minimum is not None else MIN_PUBLISH_GAP_SECONDS
    if gap <= 0:
        return {}
    instant = now or datetime.now(timezone.utc)
    rows = _upload_rows(record)
    blocked: dict[str, float] = {}
    for channel_id in channels:
        relevant = [
            stamp
            for stamp, recorded in rows
            if _line_gates_channel(recorded, channel_id)
        ]
        if not relevant:
            continue
        elapsed = (instant - max(relevant)).total_seconds()
        # A stamp in the future is a clock disagreeing, not a recent publish.
        if 0 <= elapsed < gap:
            blocked[channel_id] = elapsed
    return blocked


def spacing_refusal(channel_id: str, elapsed: float, gap: float) -> str:
    """The sentence a cadence-blocked channel gets, in his words not a trace."""
    return (
        f"{channel_id}: last upload to this channel was {elapsed / 60:.0f} "
        f"minutes ago; the schedule is {gap / 3600:.0f} hours apart per channel. "
        f"Set RANKFORGE_ALLOW_CLOSE_PUBLISH=1 to override deliberately."
    )


def require_publish_spacing(record: "pathlib.Path", *, minimum: float | None = None) -> None:
    """Refuse a publish that is too close behind the last one.

    The owner said it twice — "3 videos a day, three hours apart" and then
    "STICK to the schedule I said" — and both times the rule lived only in my
    attention, so on 2026-08-04 three videos went out at 15:29, 16:31 and 16:40
    and the channel took a community-guidelines strike. Every rule of his that
    was written into this codebase held all day; this one was not, so it did
    not. It belongs here, where wanting to finish cannot outvote it.

    `RANKFORGE_ALLOW_CLOSE_PUBLISH` is the deliberate override for a case he
    actually wants — it has to be set on purpose, which is the whole point.
    """
    if os.environ.get("RANKFORGE_ALLOW_CLOSE_PUBLISH", "").strip():
        return
    gap = minimum if minimum is not None else MIN_PUBLISH_GAP_SECONDS
    elapsed = seconds_since_last_publish(record)
    if elapsed is not None and elapsed < gap:
        raise TooSoonError(
            f"last upload was {elapsed / 60:.0f} minutes ago; the schedule is "
            f"{gap / 3600:.0f} hours apart. Set RANKFORGE_ALLOW_CLOSE_PUBLISH=1 "
            f"to override deliberately."
        )


class AlreadyPublishedError(DeliveryError):
    """This exact episode has already gone out."""


def slugs_already_published(record: "pathlib.Path") -> set[str]:
    """Every episode slug the log says has already reached a channel."""
    if not record.exists():
        return set()
    slugs = set()
    for line in record.read_text(errors="ignore").splitlines():
        parts = line.split("\t")
        if len(parts) >= 2 and parts[1].strip():
            slugs.add(parts[1].strip())
    return slugs


def require_not_already_published(record: "pathlib.Path", slug: str) -> None:
    """Refuse to send the same episode to the channel a second time.

    The spacing guard above only knows about *time*. On 2026-08-05 that gap was
    exactly wide enough to drive a duplicate through: the CoryxKenshin episode
    `...auto-20260805-023838-1` went to YouTube and TikTok at 06:43:59Z, again
    seven seconds later at 06:44:06Z, and a third time at 10:55:53Z — four hours
    after the first pair, so the three-hour rule waved it through without ever
    noticing it was the identical render. The channel had already taken a
    community-guidelines strike the day before; reposting one video three times
    is the other way to earn one.

    The log has carried the slug in its second column all along. Nothing read it.

    `RANKFORGE_ALLOW_REPUBLISH` is the deliberate override, same shape as the
    spacing one — a re-upload after a takedown is a real case, and it should
    cost a decision.
    """
    if os.environ.get("RANKFORGE_ALLOW_REPUBLISH", "").strip():
        return
    if slug.strip() and slug.strip() in slugs_already_published(record):
        raise AlreadyPublishedError(
            f"{slug} has already been published — {record} records it. "
            f"Publishing it again puts a duplicate on the channel. Set "
            f"RANKFORGE_ALLOW_REPUBLISH=1 to override deliberately."
        )


def hold_publish_lock(record: "pathlib.Path"):
    """Take the publish lock and keep it for the rest of the process.

    Both guards above read `uploads.log`, but the line that would stop the next
    run is not appended until after the render is hosted and every channel has
    answered — about fifteen seconds later. Two runs started inside that window
    both read the same stale log and both publish. That is not hypothetical:
    the 06:43:59Z and 06:44:06Z CoryxKenshin posts are seven seconds apart, and
    the second one read a log the first had not written to yet.

    A check that can be overtaken by the thing it is checking is not a check.

    The caller keeps the returned handle alive; the kernel drops the lock when
    the process exits, however it exits. Same arrangement as `worker.lock`.
    """
    lock_path = record.with_name(record.name + ".lock")
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    lock_file = open(lock_path, "a+")
    fcntl.flock(lock_file.fileno(), fcntl.LOCK_EX)
    return lock_file
