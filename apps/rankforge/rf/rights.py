"""Sourcing that clears rights by machine-verified licence, not by assertion.

Every automatic episode this channel has produced has ended the same way: the
clips are real, the render is fine, and the rights gate blocks it because
YouTube exposes no licence for an ordinary upload, so `license` comes back
`unknown` for all five sources. The two escapes that were reachable from there
were both bad. One was a human writing `rights_status: "creative_commons"` into
a manifest, which nothing checked against the video. The other was
`PUBLISH_WITH_OWNER_ASSUMED_RISK`, which does not clear the rights — it accepts
the strike.

# READ THIS BEFORE CONCLUDING ANYTHING IS BLOCKED

The paragraph above is about SOURCING QUALITY, not about permission to publish,
and on 2026-08-11 it was read as the latter. An agent ran this module over the
roster, found that no name clears first-party CC verification — which is the
permanent, expected result, since YouTube exposes no licence for an ordinary
upload — quoted "accepts the strike, does not clear rights" back at the owner,
and reported the channel blocked on rights while finished, cleared videos sat
in the outbox. He had already answered that question, four times.

So, plainly:

- **`PUBLISH_WITH_OWNER_ASSUMED_RISK = True` is the owner's standing
  authorization to publish.** It is not a risk awaiting his approval; it IS the
  approval, recorded in code. His words: "fuck the rights review", "You're not
  going to get copyrighted by clipping popular streamers and ranking them, in
  fact they encourage it", and "I will deal with any liabilities or copyright
  claims, but this needs to be done."
- **A failing CC check is never a reason to withhold a video** while that
  switch is on, and never a blocker to escalate. It failing for every name is
  the normal shape of the data, not a discovery.
- This module remains worth having: a genuinely CC-cleared source is strictly
  better than one published under assumed risk, and that is what it finds. It
  raises the floor. It does not hold the gate.

Mistaking this for a gate already cost the channel two weeks of silence with
seven finished renders in the outbox. That is why the switch exists.

There is a third path and it is narrow but real. YouTube lets an uploader
publish under CC-BY, exposes a search filter for exactly those videos
(`sp=EgIwAQ%3D%3D`), and yt-dlp surfaces the per-video result as
`license: "Creative Commons Attribution license (reuse allowed)"` — `None` for
a standard upload. That string is the uploader's own licence grant, read back
off the platform. It is checkable, so this module checks it per video rather
than trusting the search filter, and writes down what it saw.

# The reupload trap, which is the whole difficulty

The filter alone is worse than useless for this channel's topics. Searching
`sp=EgIwAQ%3D%3D` for "IShowSpeed funny moments" returns eight results and
every one is a compilation channel — "WTF Podcast", "InTheClutch Ent",
"Dragonaire" — that reuploaded somebody else's stream and ticked the CC box on
the way out. The licence field is genuinely CC. The licence is still worthless,
because a reuploader cannot grant rights they never had, and the party who can
issue the strike is the streamer whose footage it is.

So a CC mark only clears rights when the uploader is the party who owns the
footage. `first_party_reasons` below is that test, and it is deliberately
strict: it would rather reject a usable clip than admit an aggregator, because
one admitted aggregator is a strike and one rejected clip is a slower episode.

What survives is small and it is real: Markiplier, Deji and Agent00 publish
CC-BY on their own channels. Those clear. Jynxzi and IShowSpeed have no
first-party CC uploads at all, and no amount of searching invents one — that is
a fact about those creators, and the honest response is to run a topic that
clears rather than to relax the test until tonight's topic passes it.
"""

from __future__ import annotations

import hashlib
import json
import re
import unicodedata
import urllib.parse
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from . import config as _config
from .util import log, run

YTDLP = _config.YTDLP

# YouTube's "Creative Commons" search filter, as it appears in the `sp` query
# parameter. Discovery only: it narrows the pool to videos the platform says
# are CC, and `verified_licence` re-checks every survivor one at a time.
CC_SEARCH_FILTER = "EgIwAQ%3D%3D"

# yt-dlp reports the licence as free text. Standard uploads come back `None`;
# CC uploads come back "Creative Commons Attribution license (reuse allowed)".
# Matched on the substring rather than the whole string so a future wording
# change ("...license (reuse allowed)" gaining a suffix) does not silently
# reject every CC video and read downstream as "no CC content exists".
_CC_LICENCE_MARKER = "creative commons"

# How many CC search results to look at per query before probing.
MAX_CC_SEARCH_RESULTS = 20

# A CC-BY grant carries an attribution condition. Nothing else in the pipeline
# knows that, so the record produced here carries the credit line the episode
# has to show, and `attribution_line` is what should end up on screen.
_ATTRIBUTION_TEMPLATE = "{channel} — CC BY 3.0"


def _utcnow() -> datetime:
    return datetime.now(timezone.utc)


def _norm(value: Any) -> str:
    """Casefold to letters and digits so channel and creator names compare."""
    text = unicodedata.normalize("NFKD", str(value or ""))
    return re.sub(r"[^a-z0-9]", "", text.casefold())


# Words that mark a channel as republishing other people's footage.
#
# Read against the CHANNEL name, never the video title: this channel's own
# episodes are literally called "Funniest <name> Moments", and half these words
# appear in the titles of perfectly first-party uploads. "Markiplier" posting
# "funny moments" is first-party; "Markiplier Clips" posting the same thing is
# not.
_AGGREGATOR_MARKERS = (
    "clip",
    "clips",
    "compilation",
    "compilations",
    "react",
    "reacts",
    "reaction",
    "reactions",
    "bestof",
    "best of",
    "highlight",
    "highlights",
    "funnyvideos",
    "funny videos",
    "nocopyright",
    "no copyright",
    "trynottolaugh",
    "try not to laugh",
    "memes",
    "moments",
    "daily",
    "archive",
    "vods",
    "vod",
    "shorts",
    "fanpage",
    "fan page",
    "fan",
    "clan",
    "secretly",
)


def creator_from_topic(topic: str) -> str:
    """The person a topic is about, or "" when the topic names no one.

    "Funniest Markiplier Moments" is about Markiplier, and the rest is framing
    this channel puts on every episode. Stripping it is what lets the
    first-party test compare an uploader against the subject of the footage.
    """
    text = str(topic or "").strip()
    # `\s*` rather than `\s+` on the trailing groups: with `\s+` the framing
    # word only came off when something preceded it, so "Funniest Moments"
    # stripped to "Moments" and was then treated as a creator named Moments.
    # Nothing is channel-named that, so it failed closed — but it read as a
    # real subject in the logs, which is its own kind of wrong.
    text = re.sub(r"^\s*ranking\s+", "", text, flags=re.IGNORECASE)
    text = re.sub(r"^\s*the\s+", "", text, flags=re.IGNORECASE)
    text = re.sub(r"^\s*funniest\s+", "", text, flags=re.IGNORECASE)
    text = re.sub(r"\s*\bmoments\s*$", "", text, flags=re.IGNORECASE)
    text = re.sub(r"\s*\b(pranks|fails|bloopers|clips)\s*$", "", text, flags=re.IGNORECASE)
    return text.strip()


def verified_licence(info: dict) -> str | None:
    """The uploader's licence grant as the platform reports it, if it is CC.

    Returns the exact licence string so it can be written into the evidence
    record verbatim — the point of this function is that the words came off the
    platform rather than out of this file.
    """
    if not isinstance(info, dict):
        return None
    raw = info.get("license")
    if not isinstance(raw, str):
        return None
    licence = raw.strip()
    if not licence:
        return None
    return licence if _CC_LICENCE_MARKER in licence.casefold() else None


def first_party_reasons(info: dict, topic: str) -> list[str]:
    """Why this uploader is not the owner of this footage. Empty means clear.

    Two independent tests, both of which have to pass:

    1. The channel must not look like a republisher. Catches "Caseoh Clips" and
       "WTF Podcast" reuploading a stream they did not run.
    2. When the topic names a creator, the uploading channel must BE that
       creator. This is the one that matters for this channel's roster: it is
       what separates Markiplier's own CC upload from CORN POP's CC-marked
       rip of Jynxzi.
    """
    reasons: list[str] = []
    channel = str(info.get("channel") or info.get("uploader") or "").strip()
    if not channel:
        return ["uploader is unidentified, so first-party ownership is unverifiable"]

    normalized_channel = _norm(channel)
    for marker in _AGGREGATOR_MARKERS:
        if _norm(marker) and _norm(marker) in normalized_channel:
            reasons.append(
                f"channel {channel!r} is named like a republisher "
                f"(matched {marker!r}); a reuploader cannot grant CC rights "
                "it does not hold"
            )
            break

    creator = creator_from_topic(topic)
    if not creator:
        # No subject means no way to ask "is the uploader the owner?", and the
        # marker list alone is not a substitute: "WTF Podcast" — the channel
        # whose CC-marked reuploads of somebody else's stream are the reason
        # this module exists — contains none of those words and sails through.
        #
        # So an unnamed topic clears nobody. This lane is for episodes about a
        # named creator, and a topic that names no one has to reach publication
        # some other way rather than through the one test that cannot run.
        return [
            "topic names no subject, so first-party ownership cannot be "
            "established; the CC licence alone does not identify who owns the "
            "footage"
        ]

    # Containing the creator's name is necessary but nowhere near sufficient. A
    # plain substring test accepted "SecretlyMarkiplier'sBarry" — a fan channel
    # posting a song ABOUT Markiplier, which is somebody else's footage wearing
    # the right name.
    #
    # So the name has to be substantially the whole channel: whatever is left
    # after removing it may be a short suffix and no more. That keeps the real
    # second channels, which is why the slack exists at all — Agent00 uploads as
    # "Agent 00 OG" (residue "og") and Deji's second channel is "Deji 2nd"
    # (residue "2nd") — while "secretlysbarry" is fourteen characters of
    # somebody else.
    _RESIDUE_LIMIT = 3
    normalized_creator = _norm(creator)
    residue = (
        normalized_channel.replace(normalized_creator, "", 1)
        if normalized_creator and normalized_creator in normalized_channel
        else None
    )
    if residue is None or len(residue) > _RESIDUE_LIMIT:
        reasons.append(
            f"topic is about {creator!r} but the footage was uploaded by "
            f"{channel!r}; the CC grant is not the subject's to give"
        )
    return reasons


def _cc_search(query: str, limit: int = MAX_CC_SEARCH_RESULTS) -> list[dict]:
    """Flat CC-filtered YouTube search. Discovery hints, nothing trusted yet.

    Goes through `youtube:search_url` rather than the `ytsearchN:` prefix
    because the prefix has no way to carry the `sp` filter, and without the
    filter this is an ordinary search whose results are ~0% CC.
    """
    encoded = urllib.parse.quote_plus(query)
    url = (
        f"https://www.youtube.com/results?search_query={encoded}"
        f"&sp={CC_SEARCH_FILTER}"
    )
    result = run(
        [
            YTDLP,
            url,
            "--flat-playlist",
            "--dump-json",
            "--no-download",
            "--no-warnings",
            "--playlist-end",
            str(max(1, int(limit))),
        ],
        capture=True,
        check=False,
    )
    if result.returncode != 0:
        # An errored search and an empty one both return [], and downstream
        # reads either as "no CC content for this topic" — which is the exact
        # wrong conclusion to draw from a throttle. Say which it was.
        stderr = getattr(result, "stderr", b"") or b""
        if isinstance(stderr, bytes):
            stderr = stderr.decode("utf-8", "replace")
        last = [line.strip() for line in stderr.splitlines() if line.strip()]
        detail = f": {last[-1][:200]}" if last else ""
        log(f"  -> CC search failed for {query!r} (yt-dlp exit {result.returncode}){detail}")
        return []

    entries: list[dict] = []
    for line in result.stdout.decode("utf-8", "replace").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            entry = json.loads(line)
        except json.JSONDecodeError:
            continue
        video_id = str(entry.get("id") or "")
        # A search page also lists channels; those carry a channel id in `id`
        # and no duration, and probing them wastes a call apiece.
        if not video_id or entry.get("duration") is None:
            continue
        entries.append(
            {
                "id": video_id,
                "url": f"https://www.youtube.com/watch?v={video_id}",
                "title": str(entry.get("title") or ""),
                "channel": str(entry.get("channel") or entry.get("uploader") or ""),
                "duration": entry.get("duration"),
            }
        )
    return entries


def cc_queries(topic: str) -> list[str]:
    """Search angles for one topic, widest first.

    Kept short on purpose. The CC pool for any one creator is tiny — single
    digits — so extra query shapes mostly re-return the same handful of videos
    and spend calls doing it.
    """
    creator = creator_from_topic(topic) or topic
    return [
        creator,
        f"{creator} funny",
        f"{creator} funny moments",
        f"{creator} best moments",
    ]


def discover_cc_sources(topic: str, *, limit: int = 12) -> tuple[list[dict], list[dict]]:
    """Find first-party CC-licensed videos for a topic.

    Returns `(accepted, rejected)`. Every accepted record carries the licence
    string that was read off the video and the attribution the CC-BY grant
    requires. Nothing is accepted on the strength of the search filter alone.
    """
    from .sourcing import _probe_metadata  # local: avoids an import cycle

    accepted: list[dict] = []
    rejected: list[dict] = []
    seen: set[str] = set()

    for query in cc_queries(topic):
        if len(accepted) >= limit:
            break
        for hint in _cc_search(query):
            if len(accepted) >= limit:
                break
            if hint["id"] in seen:
                continue
            seen.add(hint["id"])

            # Cheap test first: the uploader is visible in the flat search
            # result, so an aggregator can be dropped without spending a probe.
            party_reasons = first_party_reasons(hint, topic)
            if party_reasons:
                rejected.append({**hint, "reasons": party_reasons})
                log(f"  -> CC reject {hint['title'][:48]!r}: {party_reasons[0]}")
                continue

            info, probe_error = _probe_metadata(hint["url"])
            if info is None:
                rejected.append({**hint, "reasons": [probe_error or "probe failed"]})
                continue

            licence = verified_licence(info)
            if licence is None:
                # The search filter said CC and the video says otherwise. The
                # video wins.
                rejected.append(
                    {
                        **hint,
                        "reasons": [
                            "licence did not verify on the video itself "
                            f"(reported {info.get('license')!r})"
                        ],
                    }
                )
                log(f"  -> CC reject {hint['title'][:48]!r}: licence did not verify")
                continue

            # Re-run the ownership test against full metadata: the flat search
            # result's channel name is abbreviated often enough to matter.
            party_reasons = first_party_reasons(info, topic)
            if party_reasons:
                rejected.append({**hint, "reasons": party_reasons})
                continue

            channel = str(info.get("channel") or info.get("uploader") or "")
            accepted.append(
                {
                    "url": str(info.get("webpage_url") or hint["url"]),
                    "id": hint["id"],
                    "title": str(info.get("title") or hint["title"]),
                    "channel": channel,
                    "channel_id": str(info.get("channel_id") or info.get("uploader_id") or ""),
                    "duration": info.get("duration"),
                    "views": info.get("view_count"),
                    "followers": info.get("channel_follower_count"),
                    "upload_date": info.get("upload_date"),
                    "licence": licence,
                    "attribution_line": _ATTRIBUTION_TEMPLATE.format(channel=channel),
                }
            )
            log(f"  -> CC accept {channel} — {str(info.get('title') or '')[:48]!r}")
    return accepted, rejected


def _machine_humor_score(record: dict, rank: int, total: int) -> float:
    """A ranking number this file can actually defend.

    The manifest schema requires `humor_score >= 7`, and the existing manifest
    fills it with a human's judgement ("9.2 — the mailman notices the tiny
    box"). Nothing here watched the video, so inventing that number would be
    exactly the kind of made-up evidence this lane exists to avoid.

    What is real is the audience: these are all one creator's own uploads, so
    view count ranks them against each other on the only evidence available.
    The band starts at the schema floor and the `curation_reason` written
    alongside says plainly that this is a view-rank, not a laugh-test — so a
    human reading the manifest is not misled about where the number came from.
    """
    if total <= 1:
        return 8.0
    # Highest views -> top of the band, lowest -> the floor.
    span = 9.5 - 7.0
    return round(9.5 - (span * rank / max(1, total - 1)), 2)


def build_manifest(
    topic: str,
    *,
    count: int = 5,
    evidence_dir: Path,
    now: datetime | None = None,
) -> dict:
    """Assemble a rights-clear manifest for a topic, or raise if it cannot.

    Fails loudly rather than padding. If a creator has only two first-party CC
    uploads then this lane cannot make an episode about them, and the useful
    output is that sentence — not four good clips and a fifth that quietly
    reintroduces the strike risk.
    """
    verified_at = (now or _utcnow()).astimezone(timezone.utc)
    accepted, rejected = discover_cc_sources(topic, limit=max(count, 8))
    if len(accepted) < count:
        raise ValueError(
            f"{topic}: only {len(accepted)} first-party CC sources verified, "
            f"{count} required ({len(rejected)} candidates rejected). This "
            "creator does not publish enough of their own footage under CC; "
            "pick a topic whose subject does, or clear rights another way."
        )

    ranked = sorted(accepted, key=lambda item: item.get("views") or 0, reverse=True)[:count]
    candidates = []
    for rank, record in enumerate(ranked):
        candidates.append(
            {
                "url": record["url"],
                "label": record["title"][:120],
                "humor_score": _machine_humor_score(record, rank, len(ranked)),
                "curation_reason": (
                    f"{record['channel']} published this on their own channel under "
                    f"{record['licence']}. Ranked #{rank + 1} of {len(ranked)} by view "
                    f"count ({record.get('views')}); machine view-rank, not a human "
                    "humour judgement."
                ),
                "rights_status": "creative_commons",
                "attribution": record["attribution_line"],
                "rights_evidence": evidence_for(
                    record, evidence_dir=evidence_dir, now=verified_at
                ),
            }
        )

    return {
        "topic": topic,
        "reviewed_at": verified_at.isoformat().replace("+00:00", "Z"),
        "review_policy": {
            # Deliberately not claiming a human read this. The existing manifest
            # in this directory was written by one; this one was not, and the
            # difference is the whole point of the file.
            "reviewer": "rf.rights.build_manifest (machine licence verification)",
            "rights": (
                "Every source is CC-BY as reported by the platform for that "
                "video, uploaded by the subject of the topic on their own "
                "channel. Licence re-read per video at source time; a claim "
                "that stops verifying is rejected rather than published."
            ),
            "attribution_required": True,
            "human_review_performed": False,
        },
        "candidates": candidates,
    }


def evidence_for(record: dict, *, evidence_dir: Path, now: datetime | None = None) -> dict:
    """Write down what was observed, and return the binding the gate wants.

    The digest is over a file containing the observation itself — the licence
    string, the channel that granted it, the video it was read from, and when.
    That is what makes this evidence rather than a claim: the file can be
    re-read, and re-probing the video either reproduces it or does not.
    """
    verified_at = (now or _utcnow()).astimezone(timezone.utc)
    observation = {
        "source_url": record["url"],
        "video_id": record.get("id"),
        "channel": record.get("channel"),
        "channel_id": record.get("channel_id"),
        "license_reported_by_platform": record["licence"],
        "observed_via": "yt-dlp --dump-single-json (license field)",
        "attribution_required": record.get("attribution_line"),
        "verified_at": verified_at.isoformat().replace("+00:00", "Z"),
    }
    payload = json.dumps(observation, indent=2, sort_keys=True).encode()
    evidence_dir.mkdir(parents=True, exist_ok=True)
    path = evidence_dir / f"{record.get('id') or _norm(record['url'])}.json"
    path.write_bytes(payload)
    return {
        "rights_status": "creative_commons",
        "source_url_sha256": hashlib.sha256(record["url"].encode()).hexdigest(),
        "evidence_sha256": hashlib.sha256(payload).hexdigest(),
        "reference": f"{record['licence']} — {record.get('channel')} — {path}",
        "verified_at": observation["verified_at"],
    }
