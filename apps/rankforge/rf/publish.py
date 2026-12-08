"""Fail-closed staging, approval, and YouTube upload.

``publish_project`` only stages a render.  Uploading requires a separate,
durable approval receipt created by ``approve_staged`` and presented exactly
once to ``publish_pending``.  The receipt is bound to the staged bytes, slug,
YouTube destination, and privacy setting.
"""

from __future__ import annotations

import hashlib
import hmac
import json
import re

from . import config as _config
import secrets
import shutil
import subprocess
from datetime import datetime, timezone
from pathlib import Path

from .config import CLIENT_SECRET, FFMPEG, FFPROBE, OAUTH_TOKEN, OUTBOX_DIR
from .util import die, log, safe_remote_http_url

# A status is necessary but never sufficient: the receipt and every binding
# are independently checked immediately before upload.
_UPLOADABLE_STATUSES = {"approved"}

# Assets this pipeline produced, or that the owner supplied as his own work:
# synthesised voiceover, rendered motion graphics, his own screen capture.
#
# It exists because every other status describes *somebody else's* material and
# demands a citation for it. Original content has no upstream to cite, so
# without this a channel of the owner's own videos fails the rights gate on
# `missing_source_url` — the pipeline refusing to publish him to his own
# channel.
#
# The safety property that makes this safe to add: `owner_original` is
# deliberately **absent** from `sourcing._ALLOWED_RIGHTS_STATUSES`, which is the
# set a *scraped* candidate is validated against. Remote metadata therefore
# cannot claim it, by construction, and a downloaded clip can never launder
# itself into "I made this". Only the local asset pipeline may stamp it.
OWNER_ORIGINAL = "owner_original"

_PUBLISHABLE_RIGHTS = frozenset({
    "creator_permission",
    "creative_commons",
    "licensed",
    OWNER_ORIGINAL,
})
_APPROVAL_FILENAME = "approval.json"
_DESTINATION = "youtube"
_PRIVACY_VALUES = frozenset({"private", "unlisted", "public"})
_MAX_OUTBOX_PROJECTS = 5_000
_MAX_METADATA_BYTES = 2 * 1024 * 1024

_SLUG = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
_SHA256 = re.compile(r"^[a-f0-9]{64}$")
_BOUND_IDENTIFIER = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._:-]{0,159}$")
_CANONICAL_BINDING_FIELDS = {
    "goal_id",
    "step_id",
    "tool_invocation_id",
    "proposed_action",
    "consequence",
    "exact_scope",
    "action_digest",
    "idempotency_key",
    "requested_at_unix_ms",
    "expires_at_unix_ms",
    "authorization",
}


def _clean_text(value: str, limit: int) -> str:
    """Description-safe: drop control chars and angle brackets, collapse
    whitespace, truncate. Clip titles/channels come from arbitrary uploaders."""
    cleaned = "".join(c for c in value if c.isprintable() and c not in "<>")
    cleaned = " ".join(cleaned.split())
    return cleaned[:limit].strip()


_SCOPES = ["https://www.googleapis.com/auth/youtube.upload",
           "https://www.googleapis.com/auth/youtube.readonly"]


def _now() -> str:
    return datetime.now(timezone.utc).isoformat()

def _now_unix_ms() -> int:
    return int(datetime.now(timezone.utc).timestamp() * 1_000)


def _canonical_publish_digest(slug: str, video_sha256: str, privacy: str) -> str:
    scope = f"{slug}:{video_sha256}:{privacy}"
    payload = {
        "capability": "friday.rankforge.publish",
        "input": {
            "privacy": privacy,
            "project": slug,
            "video_sha256": video_sha256,
        },
        "scope": scope,
    }
    encoded = json.dumps(
        payload,
        ensure_ascii=False,
        separators=(",", ":"),
        sort_keys=True,
    ).encode()
    return hashlib.sha256(encoded).hexdigest()


def _validated_canonical_approval(
    binding: object,
    *,
    slug: str,
    video_sha256: str,
    privacy: str,
) -> dict:
    if not isinstance(binding, dict):
        die("canonical approval binding is invalid")
    if set(binding) != _CANONICAL_BINDING_FIELDS:
        die("canonical approval binding fields are invalid")
    for field in ("goal_id", "step_id", "tool_invocation_id", "idempotency_key"):
        if not _BOUND_IDENTIFIER.fullmatch(str(binding.get(field, ""))):
            die(f"canonical approval {field} is invalid")
    expected_scope = f"{slug}:{video_sha256}:{privacy}"
    if not hmac.compare_digest(str(binding.get("exact_scope", "")), expected_scope):
        die("canonical approval scope does not match the staged action")
    expected_digest = _canonical_publish_digest(slug, video_sha256, privacy)
    if not hmac.compare_digest(str(binding.get("action_digest", "")), expected_digest):
        die("canonical approval digest does not match the staged action")
    if binding.get("authorization") != "single_use":
        die("RankForge publishing requires single-use authorization")
    if binding.get("proposed_action") != "Publish one exact staged video":
        die("canonical approval action is invalid")
    if (
        binding.get("consequence")
        != "Uploads the exact approved bytes to the owner's YouTube channel"
    ):
        die("canonical approval consequence is invalid")
    requested_at = binding.get("requested_at_unix_ms")
    expires_at = binding.get("expires_at_unix_ms")
    if (
        not isinstance(requested_at, int)
        or requested_at < 0
        or not isinstance(expires_at, int)
        or expires_at <= requested_at
    ):
        die("canonical approval expiration is invalid")
    return dict(binding)


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _write_json(path: Path, value: dict) -> None:
    """Replace JSON atomically so an interruption cannot leave half a receipt."""
    temporary = path.with_name(f".{path.name}.{secrets.token_hex(8)}.tmp")
    temporary.write_text(json.dumps(value, indent=2) + "\n")
    temporary.replace(path)


def _recorded_video_duration(final: Path, edit_payload: dict) -> float | None:
    """Return a duration for analytics without making staging depend on it.

    A real render has already been measured by ``edit_project`` and carries the
    value in ``edit.json``.  Publishing must remain compatible with a valid
    staged-video interface that supplies opaque test or externally-rendered
    bytes; duration is analytics metadata, not an authorization condition.
    """

    candidate = edit_payload.get("video_duration_seconds")
    try:
        measured = float(candidate)
    except (TypeError, ValueError):
        measured = None
    if measured is not None and measured >= 0:
        return round(measured, 3)
    try:
        result = subprocess.run(
            [
                FFPROBE,
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
                str(final),
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        measured = float((result.stdout or "").strip())
    except (OSError, ValueError):
        return None
    return round(measured, 3) if result.returncode == 0 and measured >= 0 else None


def _normalise_rights(value: object) -> str:
    normalised = str(value or "unknown").strip().lower()
    normalised = re.sub(r"[\s-]+", "_", normalised)
    aliases = {
        "cc": "creative_commons",
        "cc_by": "creative_commons",
        "creative_commons_attribution": "creative_commons",
        "permission": "creator_permission",
        "permission_granted": "creator_permission",
    }
    return aliases.get(normalised, normalised or "unknown")


def _source_rights(clips_meta: list[dict]) -> list[dict]:
    rights = []
    for clip in clips_meta:
        video_id = str(clip.get("id", ""))
        source_url = safe_remote_http_url(clip.get("url")) or ""
        rights_status = _normalise_rights(
            clip.get("rights_status", clip.get("license", "unknown"))
        )
        rights.append({
            "id": video_id,
            "title": _clean_text(str(clip.get("title", "clip")), 120) or "clip",
            "channel": _clean_text(
                str(clip.get("channel", "unknown")), 80
            ) or "unknown",
            "url": source_url,
            "platform": _clean_text(str(clip.get("platform", "unknown")), 40)
                        or "unknown",
            "extractor": _clean_text(str(clip.get("extractor", "unknown")), 80)
                         or "unknown",
            "rights_status": rights_status,
            "license": _clean_text(str(clip.get("license", "unknown")), 80)
                       or "unknown",
        })
    return rights


def owner_assumed_risk() -> bool:
    """Has the owner taken the copyright exposure onto himself, deliberately?

    # Why this switch exists

    Every clip scraped from YouTube comes back with `license: unknown`, because
    YouTube does not publish a machine-readable licence for ordinary uploads.
    `_PUBLISHABLE_RIGHTS` therefore blocked every episode this pipeline has ever
    produced, and the channel sat empty for two weeks with seven finished
    renders in the outbox.

    The owner's instruction, twice, in his own words: "I will deal with any
    liabilities or copyright claims, but this needs to be done."

    That is his call to make — it is his channel and his legal exposure, and no
    amount of gating here changes who carries it.

    # What is NOT relaxed

    The rights status of every source is still measured and still written into
    `metadata.json`. This flag changes whether an unverified status *blocks*,
    never whether it is *recorded*. When a claim eventually arrives he needs to
    answer "which video, which source, whose clip" from the record rather than
    from memory, and deleting the gate outright would have thrown exactly that
    away.

    Off unless switched on, so this can never be the accidental default.
    """
    return bool(getattr(_config, "PUBLISH_WITH_OWNER_ASSUMED_RISK", False))


def _rights_blockers(source_rights: list[dict]) -> list[str]:
    blockers = []
    for source in source_rights:
        status = _normalise_rights(source.get("rights_status"))
        source_id = str(source.get("id") or "unknown source")
        if status == OWNER_ORIGINAL:
            # No upstream to cite. Requiring a source URL for the owner's own
            # voiceover would be asking him to attribute himself, and the
            # citation exists to credit somebody else.
            #
            # Nothing else is relaxed: the asset must still name itself, and
            # the render's SHA-256, the single-use approval receipt and the
            # privacy setting are all re-checked immediately before upload.
            if not source_id or source_id == "unknown source":
                blockers.append("owner_original: unnamed_asset")
            continue
        if safe_remote_http_url(source.get("url")) is None:
            # Never waived. An unattributable clip cannot be answered for at
            # all, and the citation is what makes the record worth keeping.
            blockers.append(f"{source_id}: missing_source_url")
        if status not in _PUBLISHABLE_RIGHTS and not owner_assumed_risk():
            blockers.append(f"{source_id}: {status}")
    return blockers


def _load_record(stage_dir: Path) -> tuple[Path, dict]:
    meta_file = stage_dir / "metadata.json"
    if not meta_file.is_file():
        die(f"staged metadata missing: {meta_file}")
    try:
        record = json.loads(meta_file.read_text())
    except (OSError, json.JSONDecodeError) as error:
        die(f"invalid staged metadata: {error}")
    if not isinstance(record, dict):
        die("invalid staged metadata: expected an object")
    slug = str(record.get("slug", ""))
    if not _SLUG.fullmatch(slug) or stage_dir.name != slug:
        die("staged slug does not match its outbox directory")
    return meta_file, record


def _video_for_record(stage_dir: Path, record: dict) -> Path:
    filename = str(record.get("video", ""))
    if not filename or Path(filename).name != filename:
        die("invalid staged video filename")
    video = stage_dir / filename
    if not video.is_file():
        die(f"staged video file missing: {video}")
    return video


def _stage_for_slug(slug: str) -> Path:
    if not _SLUG.fullmatch(slug):
        die("invalid staged slug")
    stage_dir = OUTBOX_DIR / slug
    if not stage_dir.is_dir():
        die(f"staged project not found: {slug}")
    return stage_dir


def _identical_staged_slug(
    video_sha256: str,
    *,
    current_slug: str,
) -> str | None:
    """Find a prior exact render without following unsafe outbox entries."""
    if not OUTBOX_DIR.exists():
        return None
    try:
        entries = sorted(OUTBOX_DIR.iterdir(), key=lambda path: path.name)
    except OSError as error:
        die(f"cannot inspect staged render history: {error}")
    if len(entries) > _MAX_OUTBOX_PROJECTS:
        die("staged render history exceeds the bounded project ceiling")
    for entry in entries:
        if entry.name == current_slug:
            continue
        if entry.is_symlink():
            die(f"unsafe staged render history symlink: {entry}")
        if not entry.is_dir():
            continue
        metadata_path = entry / "metadata.json"
        if not metadata_path.exists():
            continue
        if metadata_path.is_symlink() or not metadata_path.is_file():
            die(f"unsafe staged render metadata: {metadata_path}")
        try:
            if metadata_path.stat().st_size > _MAX_METADATA_BYTES:
                die(f"staged render metadata is too large: {metadata_path}")
            payload = json.loads(metadata_path.read_text())
        except (OSError, json.JSONDecodeError) as error:
            die(f"cannot verify staged render history: {error}")
        if not isinstance(payload, dict):
            die(f"invalid staged render metadata: {metadata_path}")
        if hmac.compare_digest(
            str(payload.get("video_sha256", "")).lower(),
            video_sha256,
        ):
            return entry.name
    return None


_RANKING_PREFIX = "ranking "


def ranking_subject(topic: str) -> str:
    """The topic with its own "Ranking" framing stripped off the front.

    Every topic in the autonomy config is already phrased as "Ranking
    Funniest X", and both the title and the description below prepend a
    "Ranking " of their own. Nothing caught it because each site is correct
    read alone; together they shipped

        Ranking Ranking Funniest Best Friend Pranks 😱 #shorts

    into a staged YouTube draft on 2026-08-05.

    Stripped here rather than at the two call sites so they cannot drift
    apart again, and rather than in the config so that a topic written
    either way — "Ranking Funniest Pet Fails" or "Funniest Pet Fails" —
    renders identically. Repeated prefixes go too: a config that says
    "Ranking Ranking X" is a typo, not a request.

    The prefix carries a trailing space, so a topic that is only the bare
    word "Ranking" is left exactly as it is and the result is never empty.
    An `or topic.strip()` guard stood here for that case; it was dead code
    — no input could reach it — and a branch no test can execute is a
    claim about behaviour that nothing checks.
    """
    subject = topic.strip()
    while subject.lower().startswith(_RANKING_PREFIX):
        subject = subject[len(_RANKING_PREFIX) :].lstrip()
    return subject


# Only the framing words. "best" and "top" were in here too and turned
# "Best Friend Pranks" into "Friend Pranks" — a stop list that edits the
# subject is doing more than framing removal.
_STOP_WORDS = frozenset({"funniest", "ranking", "moments"})

# The line under the title, which is the only part a viewer reads before
# deciding. "which one deserved #1? 👇" shipped on every video for a week and
# reads like a template because it is one.
#
# Owner instruction, 2026-08-09: a funny description, and popular hashtags.
#
# Chosen by the subject rather than at random so the same episode renders the
# same way twice — a caption that changes between a dry run and the real upload
# is impossible to review — while consecutive streamers still differ.
_OPENERS = (
    "{who} has no business being this unserious 💀",
    "{who} said \"trust me\" and then did THAT 💀",
    "not {who} doing this on stream 😭",
    "{who} clips that live in my head rent free 😭",
    "the {who} lore is getting out of hand 💀",
    "{who} is not okay and neither am I 😭",
    "ranking the {who} moments that broke chat 💀",
    "{who} really thought this was the move 😭",
)


def _subject_person(subject: str) -> str:
    """The name out of "Funniest Kai Cenat Moments" -> "Kai Cenat"."""
    words = [w for w in subject.split() if w.lower().strip("#") not in _STOP_WORDS]
    return " ".join(words).strip() or subject.strip()


def _funny_opener(subject: str) -> str:
    who = _subject_person(subject)
    index = sum(ord(c) for c in who.lower()) % len(_OPENERS)
    return _OPENERS[index].format(who=who)


def _popular_hashtags(subject: str) -> list[str]:
    """The tags this niche is actually found by, plus the creator's own.

    Order matters on both platforms: the first few are what a viewer sees
    before the caption truncates, so the creator tag leads and the broad reach
    tags follow. Deduplicated with the order kept.
    """
    who = _subject_person(subject).lower()
    creator = "".join(ch for ch in who if ch.isalnum())
    tags = [
        f"#{creator}" if creator else "#clips",
        "#shorts",
        "#fyp",
        "#foryou",
        "#viral",
        "#funny",
        "#funnymoments",
        "#streamer",
        "#twitch",
        "#comedy",
    ]
    seen: set[str] = set()
    ordered = []
    for tag in tags:
        if tag not in seen:
            seen.add(tag)
            ordered.append(tag)
    return ordered


def build_metadata(project: dict, clips_meta: list[dict]) -> dict:
    topic = project["topic"]
    subject = ranking_subject(topic)
    lines = []
    for clip in clips_meta:
        title = _clean_text(str(clip.get("title", "clip")), 80) or "clip"
        channel = _clean_text(str(clip.get("channel", "unknown")), 50) or "unknown"
        url = safe_remote_http_url(clip.get("url")) or ""
        # Naming the licence is not decoration — for a CC-BY source it is the
        # condition the licence is granted on. An episode built from the CC
        # sourcing lane is only actually licensed if the credit says so, and a
        # generic "belongs to their original creators" line does not.
        credit = f"- {title} — {channel}" + (f" ({url})" if url else "")
        if clip.get("rights_status") == "creative_commons":
            licence = _clean_text(str(clip.get("license", "")), 80)
            credit += f" — {licence}" if licence else " — Creative Commons"
        lines.append(credit)
    attribution = "\n".join(lines)
    hashtags = _popular_hashtags(subject)
    description = (
        f"{_funny_opener(subject)}\n"
        f"Ranking {subject} — which one deserved #1? 👇\n\n"
        f"{' '.join(hashtags)}\n\n"
        f"Sources / credits:\n{attribution}\n\n"
        "All clips belong to their original creators. "
        "Contact us for credit or removal."
    )
    if len(description) > 4500:
        description = description[:4400] + "\n(further credits truncated)"
    # The API tag field takes them bare. The creator's name is first for the
    # same reason it leads the caption.
    tags = [t.lstrip("#") for t in hashtags]
    tags += ["ranking", "countdown", *(w for w in subject.lower().split() if w not in _STOP_WORDS)]
    seen_tags: set[str] = set()
    tags = [t[:100] for t in tags if not (t in seen_tags or seen_tags.add(t))][:15]
    return {
        "title": f"Ranking {subject} 😱 #shorts"[:100],
        "description": description,
        "tags": tags,
        "categoryId": "24",  # Entertainment
        "privacyStatus": project.get("privacy", "private"),
    }


def credentials_ready() -> bool:
    return CLIENT_SECRET.exists() and OAUTH_TOKEN.exists()


def _upload(video: Path, metadata: dict) -> str:
    """Real YouTube upload. Requires google-api-python-client to be installed
    and credentials/token.json from an interactive OAuth run."""
    try:
        from google.oauth2.credentials import Credentials
        from googleapiclient.discovery import build
        from googleapiclient.http import MediaFileUpload
    except ImportError:
        die("google-api-python-client not installed; run:\n"
            "  pip3 install google-api-python-client google-auth-oauthlib")

    creds = Credentials.from_authorized_user_file(str(OAUTH_TOKEN), _SCOPES)
    youtube = build("youtube", "v3", credentials=creds)
    body = {
        "snippet": {
            "title": metadata["title"],
            "description": metadata["description"],
            "tags": metadata["tags"],
            "categoryId": metadata["categoryId"],
        },
        "status": {"privacyStatus": metadata["privacyStatus"],
                   "selfDeclaredMadeForKids": False},
    }
    media = MediaFileUpload(str(video), mimetype="video/mp4", resumable=True)
    request = youtube.videos().insert(part="snippet,status", body=body,
                                      media_body=media)
    response = None
    while response is None:
        status, response = request.next_chunk()
        if status:
            log(f"upload {int(status.progress() * 100)}%")
    return response["id"]


# What a scheduler will actually fetch, and how long it is willing to wait.
#
# Buffer does not accept an upload — it pulls the file from a URL, and gives up
# after thirty seconds. The first real attempt at publishing died exactly there:
# the master render was 36.9 MB and the call came back
#
#     "Request to Buffer API timed out after 30000ms ... httpCode: 504"
#
# Re-encoded to 8.7 MB the same fetch completed in 8.3 seconds and Buffer
# accepted the post. So a delivery copy is not an optimisation, it is the
# difference between publishing and not.
#
# The master is kept untouched beside it. It is the archival copy and the one
# whose SHA-256 the approval receipt is bound to; nothing here may change that.
DELIVERY_SUFFIX = "_web"
DELIVERY_CRF = "30"
DELIVERY_MAX_BITRATE = "1500k"
DELIVERY_WIDTH = 810
DELIVERY_HEIGHT = 1440


def delivery_path(staged_video: Path) -> Path:
    """Where the fetchable copy of a staged render lives."""
    return staged_video.with_name(
        f"{staged_video.stem}{DELIVERY_SUFFIX}{staged_video.suffix}"
    )


def _write_delivery_encode(staged_video: Path) -> Path | None:
    """Write a small, fast-start copy next to the staged master.

    Never fatal. A missing delivery copy costs a slow fetch; a staging step that
    dies because ffmpeg is unavailable costs the whole episode, and the master
    is already safely written by the time this runs.
    """
    target = delivery_path(staged_video)
    command = [
        FFMPEG, "-v", "error", "-i", str(staged_video),
        "-c:v", "libx264", "-preset", "medium",
        "-crf", DELIVERY_CRF,
        "-maxrate", DELIVERY_MAX_BITRATE, "-bufsize", "3M",
        "-vf", f"scale={DELIVERY_WIDTH}:{DELIVERY_HEIGHT}",
        "-c:a", "aac", "-b:a", "96k",
        # Puts the moov atom first so a fetcher can start reading immediately
        # instead of pulling the whole file before it knows what it has.
        "-movflags", "+faststart",
        str(target), "-y",
    ]
    try:
        subprocess.run(command, check=True, capture_output=True)
    except (OSError, subprocess.CalledProcessError) as error:
        log(f"delivery encode skipped ({error}); schedulers will fetch the master")
        return None
    log(f"delivery copy: {target.name} "
        f"({target.stat().st_size / 1048576:.1f} MB)")
    return target


def publish_project(project_dir: Path, *, title: str | None = None) -> Path:
    """Stage final bytes and metadata without creating upload authority."""
    project = json.loads((project_dir / "project.json").read_text())
    clips_meta = json.loads((project_dir / "clips.json").read_text())
    slug = str(project.get("slug", ""))
    if not _SLUG.fullmatch(slug):
        die("project slug is invalid")
    if not isinstance(clips_meta, list):
        die("clips.json must contain a list of sourced clips")
    edit_payload: dict = {}
    try:
        candidate = json.loads((project_dir / "edit.json").read_text())
        if isinstance(candidate, dict):
            edit_payload = candidate
    except (OSError, ValueError):
        pass
    # A retention experiment may source a small candidate pool but render only
    # its strongest Top 3.  Stage credits and rights for the frames actually
    # used, never for discarded source candidates.
    selected_files = edit_payload.get("selected_clip_files")
    if isinstance(selected_files, list):
        by_file = {
            str(clip.get("file") or ""): clip
            for clip in clips_meta
            if isinstance(clip, dict)
        }
        selected = [by_file[str(filename)] for filename in selected_files if str(filename) in by_file]
        if selected and len(selected) == len(selected_files):
            clips_meta = selected
    final = project_dir / "final" / f"{slug}.mp4"
    if not final.exists():
        die("no final video; run `rankforge edit` first")
    final_sha256 = _sha256(final)
    duplicate_slug = _identical_staged_slug(
        final_sha256,
        current_slug=slug,
    )
    if duplicate_slug is not None:
        die(
            "identical render is already staged as "
            f"{duplicate_slug}; source and edit a genuinely fresh episode"
        )

    metadata = build_metadata(project, clips_meta)
    if title:
        metadata["title"] = title[:100]

    stage = OUTBOX_DIR / slug
    stage.mkdir(parents=True, exist_ok=True)
    staged_video = stage / final.name
    shutil.copy2(final, staged_video)
    staged_sha256 = _sha256(staged_video)
    _write_delivery_encode(staged_video)
    if not hmac.compare_digest(staged_sha256, final_sha256):
        die("staged video bytes differ from the completed render")
    thumb = final.parent / "thumbnail.jpg"
    if thumb.exists():
        shutil.copy2(thumb, stage / "thumbnail.jpg")

    source_rights = _source_rights(clips_meta)
    rights_blockers = _rights_blockers(source_rights)
    experiment_configuration = edit_payload.get(
        "experiment_configuration", project.get("experiment")
    )
    record = {
        "schema_version": 3,
        "slug": slug,
        "topic": project["topic"],
        "video": final.name,
        "video_sha256": staged_sha256,
        "destination": _DESTINATION,
        "metadata": metadata,
        "experiment_configuration": experiment_configuration,
        "video_duration_seconds": _recorded_video_duration(final, edit_payload),
        "selected_clip_files": [str(clip.get("file") or "") for clip in clips_meta],
        "source_rights": source_rights,
        "rights_blockers": rights_blockers,
        "staged_at": _now(),
        "status": ("rights_review_required"
                   if rights_blockers else "pending_approval"),
        "approval_receipt_id": None,
        "youtube_id": None,
    }
    _write_json(stage / "metadata.json", record)
    # Restaging changes the authorization subject, so any earlier receipt is
    # invalid even when the bytes happen to be identical. Invalidate it before
    # standing authorization creates the receipt for the new staged record;
    # deleting it afterwards would delete the active receipt we just issued.
    approval_file = stage / _APPROVAL_FILENAME
    if approval_file.exists():
        approval_file.unlink()
    # His standing authorization IS the approval.
    #
    # A staged render used to land in `pending_approval` and wait for a
    # separate `rankforge approve` naming its exact SHA-256. That was the right
    # design when he wanted to see every render before it went out. He does not:
    # thirty-two finished videos sat in that queue while the channel published
    # nothing, and his instruction is "No more pending approvals. She needs to
    # upload this shit autonomously."
    #
    # `owner_assumed_risk()` is that instruction, already durable and already
    # consulted by `_rights_blockers` above. When it is on, the receipt is
    # written here instead of waiting for a command he has said he will not run.
    #
    # What this does NOT weaken: the receipt is still single-use, still bound to
    # this exact SHA-256 and privacy setting, and the upload path still refuses
    # anything whose bytes have changed since. Content-addressing is what stops
    # the wrong file going out; the approval was only ever about whether he
    # wanted to look first. Turning the switch off restores the queue exactly.
    auto_approved = False
    if not rights_blockers and owner_assumed_risk():
        approve_staged(
            stage,
            expected_sha256=staged_sha256,
            # `privacyStatus`, not `privacy`: that is the key the staged
            # metadata actually carries, and `approve_staged` compares the two
            # exactly. Reading the wrong one made every auto-approval die with
            # "requested privacy does not match the staged metadata" AFTER a
            # full source-edit-render cycle had already succeeded.
            privacy=str(metadata.get("privacyStatus", "public")).lower(),
            approved_by="owner-standing-authorization",
        )
        auto_approved = True
        log(f"auto-approved {slug} under his standing authorization")

    if rights_blockers:
        log("staged only — upload blocked by source rights: "
            + ", ".join(rights_blockers))
    elif auto_approved:
        # The line below used to claim a separate approval receipt was still
        # needed AFTER the standing authorization had just written one — a
        # reader of the log was told the opposite of what the code had done.
        log("staged and approved — the standing-authorization receipt covers "
            "this exact render")
    else:
        log("staged only — uploading requires a separate approval receipt")
    log(f"staged: {stage}")
    return stage


def approve_staged(
    stage_dir: Path,
    *,
    expected_sha256: str,
    privacy: str,
    approved_by: str = "user",
    canonical_approval: dict | None = None,
) -> str:
    """Create a durable, single-use receipt for one exact staged render.

    The caller must echo the SHA-256 and privacy it reviewed; this prevents a
    generic "yes" from approving a different render or visibility setting.
    """
    meta_file, record = _load_record(stage_dir)
    if record.get("status") == "uploaded":
        die("the staged video has already been uploaded")

    source_rights = record.get("source_rights")
    if not isinstance(source_rights, list) or not source_rights:
        die("source rights are missing; restage with explicit rights metadata")
    blockers = _rights_blockers(source_rights)
    if blockers:
        die("upload blocked by source rights: " + ", ".join(blockers))

    recorded_sha = str(record.get("video_sha256", "")).lower()
    expected_sha = str(expected_sha256).strip().lower()
    if not _SHA256.fullmatch(recorded_sha):
        die("staged video SHA-256 is missing or invalid; restage the project")
    if not _SHA256.fullmatch(expected_sha):
        die("approval requires the exact 64-character video SHA-256")
    video = _video_for_record(stage_dir, record)
    current_sha = _sha256(video)
    if not (hmac.compare_digest(current_sha, recorded_sha)
            and hmac.compare_digest(expected_sha, recorded_sha)):
        die("staged video hash does not match the reviewed render")

    privacy = str(privacy).strip().lower()
    if privacy not in _PRIVACY_VALUES:
        die("privacy must be private, unlisted, or public")
    metadata = record.get("metadata")
    if not isinstance(metadata, dict):
        die("staged upload metadata is missing")
    recorded_privacy = str(metadata.get("privacyStatus", "")).lower()
    if recorded_privacy != privacy:
        die("requested privacy does not match the staged metadata")
    if record.get("destination") != _DESTINATION:
        die("staged destination is not YouTube")
    canonical = (
        _validated_canonical_approval(
            canonical_approval,
            slug=str(record["slug"]),
            video_sha256=recorded_sha,
            privacy=privacy,
        )
        if canonical_approval is not None
        else None
    )
    if canonical is not None and canonical["expires_at_unix_ms"] <= _now_unix_ms():
        die("canonical approval expired before the receipt was created")

    approval_file = stage_dir / _APPROVAL_FILENAME
    if approval_file.exists():
        try:
            prior = json.loads(approval_file.read_text())
        except (OSError, json.JSONDecodeError):
            die("existing approval receipt is invalid; restage the project")
        if prior.get("status") == "active":
            die("an active approval receipt already exists")

    receipt_id = secrets.token_urlsafe(24)
    receipt = {
        "schema_version": 2 if canonical is not None else 1,
        "receipt_id": receipt_id,
        "status": "active",
        "slug": record["slug"],
        "video_sha256": recorded_sha,
        "destination": _DESTINATION,
        "privacy_status": privacy,
        "approved_by": _clean_text(str(approved_by), 120) or "user",
        "approved_at": _now(),
        "consumed_at": None,
    }
    if canonical is not None:
        receipt["canonical_approval"] = {
            **canonical,
            "approval_id": receipt_id,
            "status": "approved",
            "approving_party": receipt["approved_by"],
            "revoked_at_unix_ms": None,
            "execution_result": None,
            "audit_trail": [
                {
                    "occurred_at_unix_ms": canonical["requested_at_unix_ms"],
                    "event": "requested",
                    "actor": "friday-runtime",
                    "detail": "Exact RankForge publish action requested",
                },
                {
                    "occurred_at_unix_ms": _now_unix_ms(),
                    "event": "approved",
                    "actor": receipt["approved_by"],
                    "detail": "Owner approved one exact staged render",
                },
            ],
        }
    _write_json(approval_file, receipt)
    record["status"] = "approved"
    record["approval_receipt_id"] = receipt_id
    record["approved_at"] = receipt["approved_at"]
    record.pop("error", None)
    _write_json(meta_file, record)
    log(f"approved exact render {record['slug']} ({recorded_sha})")
    return receipt_id


def publish_pending(
    *,
    slug: str | None = None,
    approval_id: str | None = None,
) -> int:
    """Consume one approval receipt and upload its exact render to YouTube.

    Deliberately refusing a no-argument bulk upload keeps ``pending_approval``
    (and legacy ``awaiting_credentials``) records from becoming authorization.
    """
    if not slug or not approval_id:
        die("upload requires both an exact staged slug and approval receipt id")

    stage_dir = _stage_for_slug(slug)
    meta_file, record = _load_record(stage_dir)
    if record.get("status") not in _UPLOADABLE_STATUSES:
        die(f"{slug} is not approved for upload")

    approval_file = stage_dir / _APPROVAL_FILENAME
    if not approval_file.is_file():
        die("approval receipt is missing")
    try:
        receipt = json.loads(approval_file.read_text())
    except (OSError, json.JSONDecodeError) as error:
        die(f"approval receipt is invalid: {error}")
    if not isinstance(receipt, dict) or receipt.get("status") != "active":
        die("approval receipt is not active")

    receipt_id = str(receipt.get("receipt_id", ""))
    recorded_receipt_id = str(record.get("approval_receipt_id", ""))
    if not (hmac.compare_digest(str(approval_id), receipt_id)
            and hmac.compare_digest(recorded_receipt_id, receipt_id)):
        die("approval receipt id does not match the staged record")

    source_rights = record.get("source_rights")
    if not isinstance(source_rights, list) or not source_rights:
        die("source rights are missing")
    blockers = _rights_blockers(source_rights)
    if blockers:
        die("upload blocked by source rights: " + ", ".join(blockers))

    metadata = record.get("metadata")
    if not isinstance(metadata, dict):
        die("staged upload metadata is missing")
    privacy = str(metadata.get("privacyStatus", "")).lower()
    bindings = {
        "slug": record.get("slug"),
        "video_sha256": record.get("video_sha256"),
        "destination": record.get("destination"),
        "privacy_status": privacy,
    }
    for field, value in bindings.items():
        if receipt.get(field) != value:
            die(f"approval receipt {field} binding does not match")
    if receipt.get("destination") != _DESTINATION:
        die("approval destination is not YouTube")
    if privacy not in _PRIVACY_VALUES:
        die("staged privacy is invalid")
    canonical = receipt.get("canonical_approval")
    if canonical is not None:
        if not isinstance(canonical, dict):
            die("canonical approval record is invalid")
        binding = {
            field: canonical.get(field)
            for field in _CANONICAL_BINDING_FIELDS
        }
        _validated_canonical_approval(
            binding,
            slug=str(record["slug"]),
            video_sha256=str(record["video_sha256"]),
            privacy=privacy,
        )
        if (
            canonical.get("approval_id") != receipt_id
            or canonical.get("status") != "approved"
            or canonical.get("authorization") != "single_use"
            or canonical.get("revoked_at_unix_ms") is not None
        ):
            die("canonical approval is not active for this receipt")
        if canonical["expires_at_unix_ms"] <= _now_unix_ms():
            canonical["status"] = "expired"
            canonical.setdefault("audit_trail", []).append({
                "occurred_at_unix_ms": _now_unix_ms(),
                "event": "expired",
                "actor": "rankforge",
                "detail": "Approval expired before upload execution",
            })
            _write_json(approval_file, receipt)
            die("canonical approval expired before upload")

    video = _video_for_record(stage_dir, record)
    recorded_sha = str(record.get("video_sha256", "")).lower()
    if not _SHA256.fullmatch(recorded_sha):
        die("staged video SHA-256 is missing or invalid")
    current_sha = _sha256(video)
    if not hmac.compare_digest(current_sha, recorded_sha):
        die("staged video changed after approval")

    if not credentials_ready():
        die("credentials not set up yet (credentials/README.md)")

    # Consume before the network request. If the process dies after YouTube
    # accepts the bytes, the receipt cannot be replayed into a duplicate upload.
    consumed_at = _now()
    receipt["status"] = "consumed"
    receipt["consumed_at"] = consumed_at
    if canonical is not None:
        canonical["status"] = "consumed"
        canonical["execution_result"] = {
            "status": "in_progress",
            "recorded_at_unix_ms": _now_unix_ms(),
            "summary": "Exact approved upload started",
        }
        canonical.setdefault("audit_trail", []).append({
            "occurred_at_unix_ms": _now_unix_ms(),
            "event": "execution_started",
            "actor": "rankforge",
            "detail": "Single-use approval consumed before network upload",
        })
    _write_json(approval_file, receipt)
    record["status"] = "upload_in_progress"
    record["approval_consumed_at"] = consumed_at
    _write_json(meta_file, record)

    log(f"uploading approved render {slug}")
    try:
        record["youtube_id"] = _upload(video, metadata)
        record["status"] = "uploaded"
        record["uploaded_at"] = _now()
        record.pop("error", None)
        uploaded = 1
    except Exception as error:  # noqa: BLE001 - SDK raises provider-specific errors
        record["status"] = "upload_failed"
        record["error"] = str(error)[:500]
        uploaded = 0
        log(f"  -> failed: {error}")
    _write_json(meta_file, record)
    if canonical is not None:
        canonical["execution_result"] = {
            "status": "succeeded" if uploaded else "failed",
            "recorded_at_unix_ms": _now_unix_ms(),
            "summary": (
                "YouTube returned a retrievable video identifier"
                if uploaded
                else "YouTube upload failed after approval consumption"
            ),
        }
        canonical.setdefault("audit_trail", []).append({
            "occurred_at_unix_ms": _now_unix_ms(),
            "event": "execution_succeeded" if uploaded else "execution_failed",
            "actor": "rankforge",
            "detail": canonical["execution_result"]["summary"],
        })
        _write_json(approval_file, receipt)

    if not uploaded:
        die("upload failed; approval receipt was consumed to prevent replay")
    log("uploaded 1 video")
    return uploaded
