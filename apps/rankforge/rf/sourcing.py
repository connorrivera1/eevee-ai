"""Clip sourcing via yt-dlp with provenance and eligibility safeguards.

Search results are discovery hints only.  RankForge always fetches a video's
full metadata before downloading it, then enforces recency, popularity, rights
labelling, and creator diversity.  Rejections are written beside ``clips.json``
so an operator can see why a source was not used.
"""

from __future__ import annotations

import fcntl
import json
import math
import os
import re
import stat
import tempfile
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass, field
from datetime import date, datetime, time, timezone
from pathlib import Path
from typing import Any, Sequence
from urllib.parse import parse_qsl, urlencode, urlparse, urlunparse

from . import config as _config
from .creator_research import (
    RESEARCH_MODEL_TIMEOUT_SECONDS,
    matching_formats as research_matching_formats,
    queries_from_brief as research_queries_from_brief,
    research_creator_for_project,
    source_research_provenance,
)
from .experiments import ExperimentConfig
from .judge import decided as judge_decided
from .judge import judge_clip, pick_segment
from .retention import attach_retention_score, score_for_sort
from .util import ffprobe_json, log, run, safe_remote_http_url

# Keep these names at module scope for compatibility with existing callers and
# tests that patch RankForge's tunables.  getattr keeps this module importable
# while an older checkout is being upgraded.
FFMPEG = _config.FFMPEG
MAX_FILESIZE = _config.MAX_FILESIZE
MAX_CURATED_SOURCE_SECONDS = getattr(_config, "MAX_CURATED_SOURCE_SECONDS", 7_200)
MAX_SEGMENT_SECONDS = _config.MAX_SEGMENT_SECONDS
MIN_SEGMENT_SECONDS = _config.MIN_SEGMENT_SECONDS
MAX_SOURCE_SECONDS = _config.MAX_SOURCE_SECONDS
MIN_SOURCE_SECONDS = _config.MIN_SOURCE_SECONDS
SEARCH_MULTIPLIER = _config.SEARCH_MULTIPLIER
MAX_DISCOVERY_QUERIES = getattr(_config, "MAX_DISCOVERY_QUERIES", 10)
MAX_SEARCH_RESULTS_PER_QUERY = getattr(_config, "MAX_SEARCH_RESULTS_PER_QUERY", 12)
MAX_DISCOVERY_CANDIDATES = getattr(_config, "MAX_DISCOVERY_CANDIDATES", 72)
YTDLP = _config.YTDLP
MAX_SOURCE_AGE_DAYS = getattr(_config, "MAX_SOURCE_AGE_DAYS", 365)
SEARCH_COMMAND_TIMEOUT_SECONDS = getattr(
    _config, "SEARCH_COMMAND_TIMEOUT_SECONDS", 15.0
)
METADATA_COMMAND_TIMEOUT_SECONDS = getattr(
    _config, "METADATA_COMMAND_TIMEOUT_SECONDS", 30.0
)
MEDIA_DOWNLOAD_TIMEOUT_SECONDS = getattr(
    _config, "MEDIA_DOWNLOAD_TIMEOUT_SECONDS", 120.0
)
MIN_SOURCE_VIEWS = getattr(_config, "MIN_SOURCE_VIEWS", 250_000)
MIN_SOURCE_DAILY_VIEWS = getattr(_config, "MIN_SOURCE_DAILY_VIEWS", 10_000)
MIN_SOURCE_LIKE_RATIO = getattr(_config, "MIN_SOURCE_LIKE_RATIO", 0.008)
MIN_CREATOR_FOLLOWERS = getattr(_config, "MIN_CREATOR_FOLLOWERS", 100_000)
MIN_BREAKOUT_SOURCE_VIEWS = getattr(_config, "MIN_BREAKOUT_SOURCE_VIEWS", 1_000_000)
MIN_REDDIT_SCORE = getattr(_config, "MIN_REDDIT_SCORE", 10_000)
MIN_REDDIT_COMMENTS = getattr(_config, "MIN_REDDIT_COMMENTS", 100)
ALLOW_CHANNEL_REUSE = getattr(_config, "ALLOW_CHANNEL_REUSE", False)
MAX_CLIPS_PER_CHANNEL = getattr(_config, "MAX_CLIPS_PER_CHANNEL", 2)
PROJECTS_DIR = _config.PROJECTS_DIR
OUTBOX_DIR = _config.OUTBOX_DIR
DATA_DIR = _config.DATA_DIR

# History is intentionally read only from immediate project/outbox children.
# If these generous ceilings are exceeded or a history artifact is malformed,
# sourcing fails closed rather than silently making an old clip eligible again.
MAX_SOURCE_HISTORY_DIR_ENTRIES = 4_096
MAX_SOURCE_HISTORY_ARTIFACTS = 2_048
MAX_SOURCE_HISTORY_JSON_BYTES = 8 * 1024 * 1024
MAX_SOURCE_HISTORY_SOURCES = 100_000

_ALLOWED_RIGHTS_STATUSES = frozenset(
    {
        "private_review_only",
        "licensed",
        "creator_permission",
        "creative_commons",
    }
)


def _utcnow() -> datetime:
    return datetime.now(timezone.utc)


def _safe_text(value: Any, *, limit: int) -> str:
    """Return inert, bounded display text from untrusted remote metadata."""
    if not isinstance(value, str):
        return ""
    return "".join(ch for ch in value if ch >= " " and ch != "\x7f")[:limit].strip()


def _safe_url(value: Any) -> str | None:
    """Accept only public HTTP(S) media URLs, never local or executable URLs."""
    return safe_remote_http_url(value)


def _canonical_source_url(value: Any) -> str | None:
    """Return a stable comparison key for a safe public source URL."""
    safe_url = _safe_url(value)
    if safe_url is None:
        return None
    parsed = urlparse(safe_url)
    hostname = (parsed.hostname or "").casefold().rstrip(".")
    if not hostname:
        return None

    host = hostname
    try:
        port = parsed.port
    except ValueError:
        return None
    if port is not None and not (
        (parsed.scheme.casefold() == "https" and port == 443)
        or (parsed.scheme.casefold() == "http" and port == 80)
    ):
        host = f"{host}:{port}"

    youtube_hosts = {
        "youtube.com",
        "www.youtube.com",
        "m.youtube.com",
        "music.youtube.com",
        "youtu.be",
    }
    if hostname in youtube_hosts:
        video_id = ""
        path_parts = [part for part in parsed.path.split("/") if part]
        if hostname == "youtu.be" and path_parts:
            video_id = path_parts[0]
        elif (
            path_parts[:1] in (["shorts"], ["embed"], ["live"]) and len(path_parts) >= 2
        ):
            video_id = path_parts[1]
        elif parsed.path.rstrip("/") == "/watch":
            video_id = next(
                (
                    item
                    for key, item in parse_qsl(parsed.query, keep_blank_values=False)
                    if key == "v"
                ),
                "",
            )
        video_id = _safe_text(video_id, limit=200)
        if video_id and re.fullmatch(r"[A-Za-z0-9_-]+", video_id):
            return f"https://www.youtube.com/watch?v={video_id}"

    reddit_hosts = {
        "reddit.com",
        "www.reddit.com",
        "old.reddit.com",
        "new.reddit.com",
    }
    if hostname in reddit_hosts:
        path_parts = [part for part in parsed.path.split("/") if part]
        try:
            comments_index = next(
                index
                for index, part in enumerate(path_parts)
                if part.casefold() == "comments"
            )
        except StopIteration:
            comments_index = -1
        if comments_index >= 0 and len(path_parts) > comments_index + 1:
            post_id = path_parts[comments_index + 1]
            if re.fullmatch(r"[A-Za-z0-9_-]+", post_id):
                return f"https://www.reddit.com/comments/{post_id.casefold()}"

    tracking_names = {
        "fbclid",
        "gclid",
        "igshid",
        "si",
        "source",
        "utm_campaign",
        "utm_content",
        "utm_medium",
        "utm_source",
        "utm_term",
    }
    query = urlencode(
        sorted(
            (key, item)
            for key, item in parse_qsl(parsed.query, keep_blank_values=True)
            if key.casefold() not in tracking_names
        ),
        doseq=True,
    )
    path = parsed.path or "/"
    if path != "/":
        path = path.rstrip("/")
    return urlunparse(
        (
            parsed.scheme.casefold(),
            host,
            path,
            "",
            query,
            "",
        )
    )


def _source_id(value: Any) -> str:
    return _safe_text(value, limit=200)


def _source_id_from_url(value: Any) -> str:
    canonical = _canonical_source_url(value)
    if not canonical or not canonical.startswith("https://www.youtube.com/watch?v="):
        return ""
    return _source_id(canonical.split("=", 1)[1])


class SourceHistoryError(RuntimeError):
    """History could not be proven complete, so no new source is safe."""


@dataclass
class _SourceHistory:
    id_origins: dict[str, str] = field(default_factory=dict)
    url_origins: dict[str, str] = field(default_factory=dict)

    def add(self, source: Any, *, origin: str) -> None:
        if not isinstance(source, dict):
            raise SourceHistoryError(f"{origin} contains a non-object source")
        source_id = _source_id(source.get("id"))
        source_id_from_url = _source_id_from_url(source.get("url"))
        canonical_url = _canonical_source_url(source.get("url"))
        if source_id:
            self.id_origins.setdefault(source_id, origin)
        if source_id_from_url:
            self.id_origins.setdefault(source_id_from_url, origin)
        if canonical_url:
            self.url_origins.setdefault(canonical_url, origin)
        if len(self.id_origins) + len(self.url_origins) > MAX_SOURCE_HISTORY_SOURCES:
            raise SourceHistoryError(
                "source history exceeds the bounded source ceiling"
            )

    def duplicate_reasons(self, source: Any) -> list[str]:
        if not isinstance(source, dict):
            return []
        reasons: list[str] = []
        source_id = _source_id(source.get("id")) or _source_id_from_url(
            source.get("url")
        )
        if source_id and source_id in self.id_origins:
            origin = self.id_origins[source_id]
            scope = (
                "selected for the current episode"
                if origin == "current episode"
                else "consumed by a prior episode"
            )
            reasons.append(
                f"source clip id was already {scope} (id={source_id}; origin={origin})"
            )
        canonical_url = _canonical_source_url(source.get("url"))
        if canonical_url and canonical_url in self.url_origins:
            origin = self.url_origins[canonical_url]
            scope = (
                "selected for the current episode"
                if origin == "current episode"
                else "consumed by a prior episode"
            )
            reasons.append(
                f"canonical source URL was already {scope} "
                f"(url={canonical_url}; origin={origin})"
            )
        return reasons


def _history_artifacts(root: Path, filename: str) -> list[Path]:
    """Return bounded immediate-child history artifacts without following links."""
    try:
        root_stat = root.lstat()
    except FileNotFoundError:
        return []
    except OSError as exc:
        raise SourceHistoryError(f"cannot inspect source history root: {exc}") from exc
    if stat.S_ISLNK(root_stat.st_mode) or not stat.S_ISDIR(root_stat.st_mode):
        raise SourceHistoryError(f"source history root is not a real directory: {root}")

    artifacts: list[Path] = []
    entries_seen = 0
    try:
        with os.scandir(root) as entries:
            for entry in entries:
                entries_seen += 1
                if entries_seen > MAX_SOURCE_HISTORY_DIR_ENTRIES:
                    raise SourceHistoryError(
                        f"source history directory entry ceiling exceeded: {root}"
                    )
                try:
                    if entry.is_symlink() or not entry.is_dir(follow_symlinks=False):
                        continue
                    artifact = Path(entry.path) / filename
                    artifact_stat = artifact.lstat()
                except FileNotFoundError:
                    continue
                except OSError as exc:
                    raise SourceHistoryError(
                        f"cannot inspect source history artifact: {exc}"
                    ) from exc
                if stat.S_ISLNK(artifact_stat.st_mode):
                    raise SourceHistoryError(
                        f"source history artifact is a symlink: {artifact}"
                    )
                if not stat.S_ISREG(artifact_stat.st_mode):
                    raise SourceHistoryError(
                        f"source history artifact is not a regular file: {artifact}"
                    )
                if artifact_stat.st_size > MAX_SOURCE_HISTORY_JSON_BYTES:
                    raise SourceHistoryError(
                        f"source history artifact exceeds size ceiling: {artifact}"
                    )
                artifacts.append(artifact)
                if len(artifacts) > MAX_SOURCE_HISTORY_ARTIFACTS:
                    raise SourceHistoryError("source history artifact ceiling exceeded")
    except SourceHistoryError:
        raise
    except OSError as exc:
        raise SourceHistoryError(f"cannot scan source history root: {exc}") from exc
    return artifacts


def _read_history_json(path: Path) -> Any:
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise SourceHistoryError(
            f"cannot read source history artifact: {path}"
        ) from exc
    if len(raw) > MAX_SOURCE_HISTORY_JSON_BYTES:
        raise SourceHistoryError(
            f"source history artifact exceeds size ceiling: {path}"
        )
    try:
        return json.loads(raw)
    except (json.JSONDecodeError, UnicodeDecodeError) as exc:
        raise SourceHistoryError(
            f"source history artifact is invalid JSON: {path}"
        ) from exc


def _load_source_history(project_dir: Path) -> _SourceHistory:
    """Load every prior consumed source from bounded project/outbox artifacts."""
    history = _SourceHistory()
    try:
        current_clips = (Path(project_dir) / "clips.json").resolve(strict=False)
    except OSError:
        current_clips = Path(project_dir) / "clips.json"

    for path in _history_artifacts(Path(PROJECTS_DIR), "clips.json"):
        try:
            is_current = path.resolve(strict=False) == current_clips
        except OSError:
            is_current = path == current_clips
        if is_current:
            continue
        payload = _read_history_json(path)
        if not isinstance(payload, list):
            raise SourceHistoryError(
                f"project source history must be a JSON array: {path}"
            )
        origin = f"project:{path.parent.name}"
        for source in payload:
            history.add(source, origin=origin)

    for path in _history_artifacts(Path(OUTBOX_DIR), "metadata.json"):
        payload = _read_history_json(path)
        if not isinstance(payload, dict):
            raise SourceHistoryError(
                f"outbox source history must be a JSON object: {path}"
            )
        sources = payload.get("source_rights", [])
        if not isinstance(sources, list):
            raise SourceHistoryError(
                f"outbox source_rights must be a JSON array: {path}"
            )
        origin = f"outbox:{path.parent.name}"
        for source in sources:
            history.add(source, origin=origin)
    return history


def _history_failure(project_dir: Path, error: SourceHistoryError) -> list[dict]:
    reason = f"source history unavailable; refusing possible clip reuse: {error}"
    log(f"ERROR: {reason}")
    rejections = [_rejection({}, [reason])]
    _write_results(project_dir, [], rejections)
    return []


@contextmanager
def _exclusive_source_history() -> Iterator[None]:
    """Serialize source selection so concurrent episodes cannot claim one clip."""
    lock_dir = Path(DATA_DIR)
    try:
        lock_dir.mkdir(parents=True, exist_ok=True, mode=0o700)
        lock_path = lock_dir / "source-history.lock"
        flags = os.O_CREAT | os.O_RDWR
        if hasattr(os, "O_NOFOLLOW"):
            flags |= os.O_NOFOLLOW
        descriptor = os.open(lock_path, flags, 0o600)
    except OSError as exc:
        raise SourceHistoryError(
            f"cannot acquire the durable source-history lock: {exc}"
        ) from exc
    try:
        with os.fdopen(descriptor, "r+b", closefd=True) as lock_file:
            try:
                fcntl.flock(lock_file.fileno(), fcntl.LOCK_EX)
            except OSError as exc:
                raise SourceHistoryError(f"cannot lock source history: {exc}") from exc
            yield
    finally:
        # Closing the descriptor releases flock even when discovery fails.
        pass


def _platform_key(extractor: str, source_domain: str) -> str:
    extractor_key = extractor.casefold()
    domain = source_domain.casefold()
    if domain == "reddit.com" or domain.endswith(".reddit.com"):
        return "reddit"
    if domain == "youtu.be" or domain.endswith(".youtube.com"):
        return "youtube"
    if "reddit" in extractor_key:
        return "reddit"
    if "youtube" in extractor_key:
        return "youtube"
    return extractor_key or domain or "unknown"


def _metric_int(value: Any) -> int | None:
    if isinstance(value, bool):
        return None
    try:
        parsed = float(value)
    except (TypeError, ValueError):
        return None
    if not math.isfinite(parsed) or parsed < 0:
        return None
    return int(parsed)


def _metric_float(value: Any) -> float | None:
    if isinstance(value, bool):
        return None
    try:
        parsed = float(value)
    except (TypeError, ValueError):
        return None
    return parsed if math.isfinite(parsed) else None


def _parse_upload_time(info: dict, now: datetime) -> tuple[datetime | None, list[str]]:
    """Resolve yt-dlp's upload date/timestamp and reject contradictions."""
    reasons: list[str] = []
    upload_date_raw = info.get("upload_date")
    timestamp_raw = info.get("timestamp")
    parsed_date: date | None = None
    parsed_timestamp: datetime | None = None

    if upload_date_raw not in (None, ""):
        if not isinstance(upload_date_raw, str):
            upload_date_raw = str(upload_date_raw)
        try:
            if len(upload_date_raw) != 8 or not upload_date_raw.isdigit():
                raise ValueError
            parsed_date = date(
                int(upload_date_raw[:4]),
                int(upload_date_raw[4:6]),
                int(upload_date_raw[6:]),
            )
        except ValueError:
            reasons.append("invalid upload_date (expected YYYYMMDD)")

    if timestamp_raw not in (None, ""):
        timestamp = _metric_float(timestamp_raw)
        if timestamp is None or timestamp <= 0:
            reasons.append("invalid upload timestamp")
        else:
            try:
                parsed_timestamp = datetime.fromtimestamp(timestamp, tz=timezone.utc)
            except (OSError, OverflowError, ValueError):
                reasons.append("invalid upload timestamp")

    if parsed_date is None and parsed_timestamp is None:
        if not reasons:
            reasons.append("missing upload date/timestamp")
        return None, reasons

    if parsed_date is not None and parsed_timestamp is not None:
        date_delta = abs((parsed_date - parsed_timestamp.date()).days)
        if date_delta > 1:
            reasons.append("upload_date conflicts with upload timestamp")

    resolved = parsed_timestamp
    if resolved is None and parsed_date is not None:
        resolved = datetime.combine(parsed_date, time.min, tzinfo=timezone.utc)

    assert resolved is not None
    effective_date = parsed_date or resolved.date()
    age_days = (now.date() - effective_date).days
    if resolved > now or effective_date > now.date():
        reasons.append("upload date/timestamp is in the future")
    elif age_days > MAX_SOURCE_AGE_DAYS:
        reasons.append(
            f"source is {age_days} days old; maximum is {MAX_SOURCE_AGE_DAYS} days"
        )
    return resolved, reasons


# Where the punchline should sit inside the cut: far enough in that there is
# setup before it, far enough from the end that the laugh has somewhere to land.
PUNCH_POSITION = 0.7

# How much clip has to survive AFTER the punch for the laugh to land.
#
# `PUNCH_POSITION` says where the punch is aimed; this says what counts as
# having missed. Without a floor the two disagree: a cut is only rebuilt when
# the punch falls clean outside it, so a punch one frame inside the last second
# is "already inside the cut; nothing to do" — the joke plays and the clip cuts
# to black on top of it, which is the same bad watch as clamping it there.
MIN_LANDING_SECONDS = 3.0


def anchor_cut_on_punch(
    start: float,
    punch: float,
    duration: float | None,
    window: float = MAX_SEGMENT_SECONDS,
) -> tuple[float, float]:
    """Slide the cut so the punchline is inside it. Returns (cut_start, offset).

    # Why this replaced a clamp

    The judge names the punch as an ABSOLUTE timestamp and is free to propose a
    segment of any length, but the downloader takes a fixed `window` from the
    cut start. The previous code reconciled that with

        judged_punch = min(punch - start, MAX_SEGMENT_SECONDS - 1.0)

    which does not move the punch into the clip — it only moves the ZOOM to the
    last frame while the joke itself stays outside the downloaded range. On the
    real corpus that fired constantly: of 70 clips rendered 2026-08-06..09,
    **45 (64%) had punch_offset == exactly 14.0**, the clamp value, against a
    smooth 2-12s spread for the rest. A spike that sharp is not comedy timing,
    it is a saturated bound — and every one of those 45 clips is a cut whose
    punchline was at best in the final second and at worst never downloaded.
    That is the owner's "50/50 hit rate" and "cuts and zooms on the worst parts".

    So move the window, not the punch. The punch is the one timestamp the judge
    actually knows; the start is negotiable.

    # Why "inside the cut" was not a low enough bar

    The first version of this asked only whether the punch survived the
    download — `offset <= window - 1.0` — and that let the saturated value back
    in through the front door. `punch = min(max(punch, start), end)` in
    `rf/judge.py` bounds the judge's answer to its own segment, and the judge
    routinely proposes a start exactly `window - 1.0` before its punch, so the
    offset arrives at 14.0 having never been clamped by anything here.

    Measured on the two episodes rendered after the slide landed (Deji 14:02
    and Druski 17:02 on 2026-08-09): the 64% spike at 14.0 collapsed to 2 of 9
    clips, but 3 of 9 still put the punch in the final three seconds — Druski's
    "Diddy's House" cut at 14.0 with `section=(123, 138)`, which is the judge's
    own start passed straight through, not a duration clamp. So the remaining
    bad cuts are not the old bug surviving; they are this function agreeing
    that a joke in the last second is fine.

    `MIN_LANDING_SECONDS` is what makes it disagree. The slide already existed
    and already aims at `PUNCH_POSITION`; it just was not being asked.
    """
    if punch <= start:
        # Judge put the punch at or before its own start — trust the start and
        # aim just inside the cut rather than at frame zero.
        return start, min(window * PUNCH_POSITION, window - 1.0)

    offset = punch - start
    if offset <= window - MIN_LANDING_SECONDS:
        # Inside the cut AND with room after it. Nothing to do — the judge's
        # start is a deliberate choice of setup and is not overridden for the
        # sake of moving the punch a second or two.
        return start, offset

    # Slide the window forward so the punch lands PUNCH_POSITION of the way in.
    target_offset = min(window * PUNCH_POSITION, window - 1.0)
    desired_start = max(0.0, punch - target_offset)
    cut_start = desired_start
    if duration is not None:
        # Never run off the end of the source.
        cut_start = max(0.0, min(cut_start, duration - window))
    # Preserve the intended offset exactly when the source bounds did not move
    # the window.  Subtracting two decimal floats (146 - 136.2) otherwise
    # creates a value infinitesimally different from the documented 70% target
    # even though the cut is correct.
    if math.isclose(cut_start, desired_start, abs_tol=1e-9):
        return cut_start, target_offset
    return cut_start, min(punch - cut_start, window - 1.0)


def evenly_spaced_marks(info: dict, limit: int = 6) -> list[tuple[float, float]]:
    """Candidate moments for a source with no rewatch data.

    `heatmap_candidates` returns nothing when YouTube publishes no heatmap, and
    the caller then fell through to downloading the entire video. Spreading
    marks across the middle of the runtime gives the judge somewhere to read;
    strength is zero because nothing here is evidence of anything — it is only
    a place to look.
    """
    duration = _metric_float(info.get("duration"))
    if duration is None or duration < 120.0:
        return []
    # Skip the opening and closing tenth: intros and outros are never the joke.
    span = duration * 0.8
    step = span / (limit + 1)
    return [(duration * 0.1 + step * (index + 1), 0.0) for index in range(limit)]


def heatmap_candidates(info: dict, limit: int = 6) -> list[tuple[float, float]]:
    """The strongest rewatched moments, not only the single peak.

    `pick_heatmap_segment` returns the top moment because that is all the
    deterministic path needed. Giving the judge one candidate is not a choice,
    so this returns several for it to read transcripts around.
    """
    marks = []
    for chapter in info.get("heatmap") or []:
        start = _metric_float(chapter.get("start_time"))
        value = _metric_float(chapter.get("value"))
        if start is None or value is None or start < 15.0:
            continue
        marks.append((start, value))
    marks.sort(key=lambda pair: pair[1], reverse=True)
    return marks[:limit]


def pick_heatmap_segment(
    info: dict,
    *,
    window: float = MAX_SEGMENT_SECONDS,
    skip_intro_seconds: float = 15.0,
) -> tuple[float, float] | None:
    """The moment a video's own viewers rewound to most, as (start, strength).

    # Why this exists

    Discovery used to reject any source longer than ``MAX_SOURCE_SECONDS`` —
    fifteen minutes — and that is every video the owner actually wants material
    from. On one real run for the topic "AI tools", 35 of 73 candidates were
    thrown away purely for being long, and the episode starved at one usable
    clip against a floor of three. The creators he named — MrBeast, IShowSpeed,
    KSI — do not publish fifteen-minute videos.

    YouTube ships the answer with the metadata. ``heatmap`` is the "most
    replayed" graph: 100 buckets over the whole runtime, each with a 0..1
    value. The peak is, definitionally, the part millions of people rewound to
    — which is a far better estimate of "the funny bit" than anything that can
    be measured from the audio of a video nobody has watched yet.

    Measured on a real 9,244-second IShowSpeed compilation: 100 buckets, peak
    value 1.000 at 92.4s.

    Returns ``None`` when there is no heatmap — a new upload, a non-YouTube
    source — so the caller can fall back rather than invent a timestamp.
    """
    heatmap = info.get("heatmap")
    if not isinstance(heatmap, list) or not heatmap:
        return None
    duration = _metric_float(info.get("duration"))

    best_start: float | None = None
    best_value = float("-inf")
    for bucket in heatmap:
        if not isinstance(bucket, dict):
            continue
        start = _metric_float(bucket.get("start_time"))
        value = _metric_float(bucket.get("value"))
        if start is None or value is None:
            continue
        # The opening seconds of almost every video are its highest bucket:
        # everyone who presses play is counted there, whether they stayed or
        # not. That is an artefact of how the graph is built, not a funny
        # moment, and taking it would hand back an intro every single time.
        if start < skip_intro_seconds:
            continue
        # Never choose a window that runs off the end of the source.
        if duration is not None and start + MIN_SEGMENT_SECONDS > duration:
            continue
        if value > best_value:
            best_value = value
            best_start = start

    if best_start is None:
        return None
    # Land slightly BEFORE the peak. The bucket marks where the replays
    # concentrate, which is the moment itself; starting there clips the setup
    # off the front and the joke lands with no run-up.
    lead_in = min(window * 0.35, best_start)
    return max(0.0, best_start - lead_in), best_value



# Markers of synthetic video, in a channel name or a title.
#
# The owner watched a "funniest soccer moments" episode and said "these videos
# have nothing to do with the topic". One of its five clips was
# "WORLD CUP 2026 🏆 The AI Football Movie" from a channel called
# "The Blue Horizon AI" — a rendered Messi with a HIGGSFIELD AI watermark burnt
# into the corner. Not a funny moment; not a moment at all.
#
# Synthetic clips are attractive to every other gate here: they are new, they
# get views, they are made by channels with real subscriber counts. Nothing
# upstream can tell them from footage of something that happened, so this says
# so explicitly.
_SYNTHETIC_MARKERS = (
    "higgsfield", "sora", "runway", "veo 3", "veo3", "midjourney", "pika labs",
    "kling ai", "luma ai", "stable diffusion", "deepfake",
    "ai generated", "ai-generated", "generated by ai", "made with ai",
    "ai movie", "ai film", "ai short", "ai animation", "ai edit",
    "ai football", "ai soccer", "ai version", "if ai", "ai imagines",
)


def is_synthetic(info: dict) -> bool:
    """Whether this looks like AI-generated video rather than a real moment."""
    channel = str(info.get("channel") or info.get("uploader") or "").casefold()
    title = str(info.get("title") or "").casefold()
    # A channel whose NAME ends in "AI" is an AI channel; one that merely
    # contains the letters is not ("Daily", "Air", "Chain").
    if channel.endswith(" ai") or channel.startswith("ai ") or " ai " in channel:
        return True
    haystack = f"{channel} {title}"
    return any(marker in haystack for marker in _SYNTHETIC_MARKERS)


# The words that make a clip belong to a "funniest ..." episode.
#
# The same episode included "Thomas Müller RECORD BREAKING MLS All-Star
# Shooting" — real footage, correct sport, and not remotely funny. Popularity
# gates measure whether people watched something, never what it is.
_FUNNY_MARKERS = (
    "funny", "funniest", "fail", "fails", "bloopers", "blooper", "hilarious",
    "laugh", "lol", "comedy", "moments", "worst", "embarrassing", "awkward",
    "rage", "meme", "troll", "prank", "cringe", "wtf", "crazy", "unlucky",
)



# The same thing under another name.
#
# Only where a miss is expensive: a topic and a clip describing one sport with
# two different words is the common case, not an edge case.
# What each creator is actually funny FOR.
#
# Owner instruction, 2026-08-09, after watching a Druski episode go out: "it
# should pertain to the coulda been records clips that people do, then his
# skits and funny moments from that. Not all these irrelevant clips [...] Each
# creator is known for having specific funny niches. I don't know why they all
# source such generic videos."
#
# He is describing the query set exactly. Every discovery query was a template
# with a name dropped into it — "<name> compilation", "funniest <name> moments",
# "<name> bloopers". That finds whatever the algorithm happens to surface for a
# name, which for a streamer with a decade of uploads is mostly not the thing
# they are known for. Druski's audience searches "coulda been records", not
# "druski funny compilation".
#
# The map is DATA, deliberately. Adding a creator is a line in a JSON file, not
# a code change, a rebuild or a retrain — the same reason procedures live in the
# vault. An unknown creator falls through to the generic set, which is exactly
# today's behaviour and no worse.
_NICHE_FILE = Path(__file__).resolve().parent.parent / "data" / "creator-niches.json"

# These describe a delivery medium, not the actual thing a fan wants to see.
# They may stay in a discovery query as a broadening suffix, but they are never
# enough evidence to put a candidate into a creator ranking by themselves.
_GENERIC_NICHE_TOKENS = frozenset(
    {
        "best",
        "clip",
        "clips",
        "compilation",
        "funny",
        "funniest",
        "highlight",
        "highlights",
        "hilarious",
        "irl",
        "moment",
        "moments",
        "reaction",
        "reactions",
        "rage",
        "scared",
        "stream",
        "streams",
        "video",
        "videos",
    }
)


def _metadata_niche_text(info: dict) -> str:
    """Return bounded searchable metadata without treating it as instructions."""

    values: list[str] = []
    for key in ("title", "description", "channel", "uploader", "categories", "tags"):
        value = info.get(key)
        if isinstance(value, (list, tuple, set)):
            values.extend(str(item) for item in list(value)[:40])
        elif value is not None:
            values.append(str(value))
    return " ".join(values).casefold()[:8_000]


def _creator_topic_tokens(topic: str) -> set[str]:
    """Tokens which name the creator, rather than their defining format."""

    return set(re.findall(r"[a-z0-9]+", _core_topic(topic).casefold()))


def _niche_content_tokens(term: str, topic: str) -> list[str]:
    creator_tokens = _creator_topic_tokens(topic)
    return [
        token
        for token in re.findall(r"[a-z0-9]+", str(term).casefold())
        if token not in creator_tokens and token not in _GENERIC_NICHE_TOKENS
    ]


def _enforceable_creator_niches(topic: str, niches: list[str]) -> list[str]:
    """Keep only niches with a concrete series, bit, person or action anchor."""

    return [
        term for term in niches if _niche_content_tokens(term, topic)
    ]


def creator_niche_evidence(
    info: dict,
    topic: str,
    *,
    niches: list[str] | None = None,
) -> list[str]:
    """Return the creator-format evidence visible in candidate metadata.

    This is intentionally a floor alongside the model judge.  A model can say
    that a generic Kai clip is funny; it cannot make a generic Kai clip become
    a Fanum or celebrity-stream moment.  The evidence is written to the source
    record so a later performance review can see what creative promise was
    actually selected.
    """

    terms = _enforceable_creator_niches(
        topic, list(niches) if niches is not None else _creator_niches(topic)
    )
    if not terms:
        return []
    text = _metadata_niche_text(info)
    text_tokens = set(re.findall(r"[a-z0-9]+", text))
    evidence: list[str] = []
    for term in terms:
        content = _niche_content_tokens(term, topic)
        if not content:
            continue
        phrase = r"\b" + r"\s+".join(re.escape(token) for token in content) + r"\b"
        # Prefer an exact series/bit phrase.  A one-word anchor such as
        # "Fanum", "Mafiathon", "barking", or "screaming" is also
        # sufficiently specific once the creator identity floor has passed.
        if re.search(phrase, text) or (
            len(content) == 1 and content[0] in text_tokens
        ):
            evidence.append(term)
    return evidence


def _creator_niche_table() -> dict[str, list[str]]:
    """Load the editable creator-format seeds without making them authority.

    The table still matters: it lets a new production run ask useful research
    questions before a fresh brief exists.  It is only a seed now; the project
    research brief below is what controls an automatic creator episode.
    """

    try:
        raw = json.loads(_NICHE_FILE.read_text()).get("creators") or {}
    except (OSError, ValueError):
        return {}
    if not isinstance(raw, dict):
        return {}
    table: dict[str, list[str]] = {}
    for name, terms in raw.items():
        if not isinstance(name, str) or not isinstance(terms, list):
            continue
        table[name] = [str(term) for term in terms if str(term).strip()][:6]
    return table


def _known_creator_name(topic: str) -> str | None:
    """Return the roster identity embedded in a ranking topic, if any."""

    lowered = str(topic).casefold()
    table = _creator_niche_table()
    for name in sorted(table, key=len, reverse=True):
        if name.casefold() in lowered:
            return name
    return None


def _cached_creator_niches(creator: str) -> list[str]:
    """Return durable seed formats for one identity without broad discovery."""

    wanted = _identity_tokens(creator)
    if not wanted:
        return []
    for name, terms in _creator_niche_table().items():
        if _identity_tokens(name) == wanted:
            return terms
    return []


def _inferred_creator_name(topic: str) -> str | None:
    """Extract an explicit creator identity from the standard ranking title.

    New production projects are creator episodes.  A creator does not need to
    be pre-listed in the local niche cache before we can research them: the
    title itself is the declaration.  This is deliberately conservative and
    only applies after the project declares its creator category below; legacy
    generic-topic callers retain their existing behavior.
    """

    words = re.findall(r"[^\W_]+(?:['-][^\W_]+)*", str(topic), flags=re.UNICODE)
    framing = {
        "a", "an", "best", "clip", "clips", "funniest", "funny", "moments",
        "moment", "of", "ranking", "ranked", "the", "top", "video", "videos",
    }
    while words and words[0].casefold() in framing:
        words.pop(0)
    while words and words[-1].casefold() in framing:
        words.pop()
    if not words or len(words) > 4:
        return None
    return " ".join(words)


def _project_creator_name(project_dir: Path, topic: str) -> str | None:
    """Return the creator identity declared by a production project.

    Cached roster names still work for old projects.  New creator-category
    projects may introduce any named creator; failing research for one of those
    must stop sourcing rather than revive generic ``funny moments`` discovery.
    """

    try:
        project = json.loads((Path(project_dir) / "project.json").read_text())
    except (OSError, ValueError):
        project = {}
    if isinstance(project, dict):
        declared = project.get("creator")
        if isinstance(declared, str) and declared.strip():
            return declared.strip()
    known = _known_creator_name(topic)
    if known:
        return known
    experiment = project.get("experiment") if isinstance(project, dict) else None
    if not isinstance(experiment, dict) or experiment.get("creator_category") != "creator":
        return None
    return _inferred_creator_name(topic)


def _creator_niches(topic: str) -> list[str]:
    """The formats this creator is searched for.

    A hand-written table is the wrong shape on its own. His point, 2026-08-09:
    "that applies to all of the creators. They're all known for SOMETHING. Do
    not source just generic clips." A list of twenty is always missing the
    twenty-first, and the fallback — the generic template set — is precisely
    the behaviour he is objecting to.

    So the file is a cache, not a registry. A creator that is not in it gets
    ASKED about, once, by the same judge that already decides what is funny;
    the answer is written back and every later slot reads it from disk. The
    roster only ever grows, no run pays for the same creator twice, and Connor
    can still hand-edit any entry — it is a JSON file.
    """
    table = _creator_niche_table()
    lowered = topic.casefold()
    # Longest key first so "kai cenat" beats a hypothetical "cenat".
    for name in sorted(table, key=len, reverse=True):
        if name.casefold() in lowered:
            return table[name]

    learned = _learn_creator_niches(topic)
    if learned:
        _remember_creator_niches(topic, learned)
    return learned


def _fresh_creator_research(
    project_dir: Path,
    topic: str,
    *,
    now: datetime,
) -> dict[str, Any] | None:
    """Research the creator currently on deck before automatic discovery.

    This deliberately runs only for real project directories and creators that
    are in the operating roster.  Direct utility calls and legacy generic-topic
    tests retain their old behaviour; every normal CLI/autonomy project gets a
    dated ``creator_research.json`` snapshot before we ask YouTube for clips.
    """

    if not (Path(project_dir) / "project.json").is_file():
        return None
    creator = _project_creator_name(project_dir, topic)
    if not creator:
        return None
    # An unfamiliar creator begins with no static seed.  Current metadata plus
    # the bounded research screen still supplies the admission formats; do not
    # make an old generic niche call the fallback for someone new.
    seeds = _cached_creator_niches(creator)

    def search(query: str, limit: int) -> list[dict]:
        return _search_candidates(query, limit, newest_first=False)

    def ask(system: str, prompt: str) -> str:
        # Keep the existing provider routing intact.  The quality failure was
        # that the agent had no current evidence or enforceable brief, not that
        # the caller happened to be Claude rather than OpenAI.
        from . import judge as _judge

        return _judge._ask_via_cli(
            system,
            prompt,
            model=getattr(_judge, "WRITER_MODEL", "claude-sonnet-5"),
            timeout_seconds=RESEARCH_MODEL_TIMEOUT_SECONDS,
        )

    return research_creator_for_project(
        Path(project_dir),
        topic=topic,
        creator=creator,
        seed_terms=seeds,
        now=now,
        search=search,
        ask=ask,
    )


def _learn_creator_niches(topic: str) -> list[str]:
    """Ask what this creator is actually known for. Never raises."""
    person = _core_topic(topic)
    for filler in ("funniest", "funny", "moments", "ranking", "best", "top"):
        person = re.sub(rf"\b{filler}\b", " ", person, flags=re.I)
    person = " ".join(person.split())
    if not person:
        return []
    try:
        from . import judge as _judge
        answer = _judge._ask(
            "You know internet creators and what their audiences actually search for.",
            f"What is {person} best known for that is FUNNY? Reply with 3-6 search "
            f"phrases, one per line, no numbering and no commentary. Name specific "
            f"series, formats, recurring bits or games — the words a fan would type "
            f"into YouTube. Do not use the words funny, funniest, best, top, "
            f"compilation or moments.",
            model=getattr(_judge, "DEFAULT_MODEL", "claude-sonnet-4-5-20250929"),
            max_tokens=200,
        )
    except Exception:  # noqa: BLE001 - a screening question must never fail a slot
        return []
    banned = {"funny", "funniest", "best", "top", "compilation", "moments",
              "clips", "viral", "hilarious"}
    terms = []
    for line in (answer or "").splitlines():
        term = _clean_search_term(line)
        if term and term.casefold() not in banned and len(term) <= 60:
            terms.append(term)
    return terms[:6]


def _clean_search_term(line: str) -> str:
    line = line.strip().strip("-*•\"'")
    line = re.sub(r"^\s*\d+[.)]\s*", "", line)
    return " ".join(line.split())


def _remember_creator_niches(topic: str, terms: list[str]) -> None:
    """Write what was learned back, so it is asked once and read forever."""
    person = " ".join(
        w for w in _core_topic(topic).split()
        if w.casefold() not in {"funniest", "funny", "moments", "ranking", "best", "top"}
    ).casefold().strip()
    if not person:
        return
    try:
        payload = json.loads(_NICHE_FILE.read_text())
    except (OSError, ValueError):
        payload = {"creators": {}}
    payload.setdefault("creators", {})[person] = terms
    try:
        tmp = _NICHE_FILE.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(payload, indent=2) + "\n")
        tmp.replace(_NICHE_FILE)
        log(f"learned what {person} is known for: {', '.join(terms)}")
    except OSError:
        pass


# The creator's OWN channel, which discovery never once asked for.
#
# Owner instruction, 2026-08-16, after a JiDion slot exhausted its retries on
# "0/5 eligible fresh clips" for the fifth time: "There are so many clips that
# you can get from these popular creators, and yet you choose not to choose
# them. [...] For every single creator, you should always find clips. There
# should not be an excuse."
#
# The rejection ledger for that run says exactly what went wrong, and it is not
# that JiDion has no clips. Of 178 candidates, 105 were rejected as tiny
# accounts — "insufficient reach (views=7/8000)", "insufficient creator
# authority (followers=508/25000)" — and 23 more because the subject of the
# clip was somebody else. Those gates were doing their job. The pool was the
# problem: all 32 discovery queries are KEYWORD searches, so what came back was
# whatever YouTube surfaces for a name, which for a streamer is fan re-uploads
# and drama channels. His own uploads run 2.6M-15M views and are unarguably him
# on camera, and not one query ever requested them.
#
# The rest of this file already believes the creator's own channel is the best
# supply it can get: ``_is_subject_own_channel`` exempts it from the
# per-channel cap precisely because "that single channel IS the rights
# clearance". This lane is that belief finally acted on at discovery time.
#
# Like the niche map, this is DATA. Adding a creator is a line in a JSON file.
_CHANNEL_FILE = Path(__file__).resolve().parent.parent / "data" / "creator-channels.json"

# A creator posts long-form and Shorts to two different tabs, and the funny
# minute is at least as likely to be in the second one.
_CHANNEL_TABS = ("videos", "shorts")


def _creator_channel_table(section: str = "creators") -> dict[str, Any]:
    """Load one section of the editable creator -> own-channel map."""

    try:
        raw = json.loads(_CHANNEL_FILE.read_text()).get(section) or {}
    except (OSError, ValueError):
        return {}
    if not isinstance(raw, dict):
        return {}
    return {name: url for name, url in raw.items() if isinstance(name, str)}


def _cached_creator_channel(creator: str) -> tuple[str | None, bool]:
    """Return (channel URL, verified) for this identity.

    Two sections, because they are not equally trustworthy and only one of them
    may be allowed to lower a bar. ``creators`` is human-verified. ``resolved``
    is whatever the search resolver guessed and MUST NOT be treated as proof of
    identity — see ``_resolve_creator_channel`` for why that cannot be decided
    from a channel name. A verified entry of ``null`` means "this person has no
    first-party channel, stop looking", which is a real answer and stops the
    resolver guessing the same wrong thing every run.
    """

    wanted = _identity_tokens(creator)
    if not wanted:
        return None, False
    for name, url in _creator_channel_table("creators").items():
        if _identity_tokens(name) == wanted:
            return (str(url).strip() or None) if url else None, True
    for name, url in _creator_channel_table("resolved").items():
        if _identity_tokens(name) == wanted:
            return (str(url).strip() or None) if url else None, False
    return None, False


def _remember_creator_channel(creator: str, url: str) -> None:
    """Write a resolved channel back, so it is looked up once and read forever."""

    person = " ".join(str(creator).split()).casefold().strip()
    if not person or not url:
        return
    try:
        payload = json.loads(_CHANNEL_FILE.read_text())
    except (OSError, ValueError):
        payload = {"creators": {}}
    # Written to `resolved`, never to `creators`: a guess must not promote
    # itself to verified. Moving the line up into `creators` by hand is the
    # act of verifying it.
    payload.setdefault("resolved", {})[person] = url
    try:
        tmp = _CHANNEL_FILE.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(payload, indent=2) + "\n")
        tmp.replace(_CHANNEL_FILE)
        log(
            f"resolved (UNVERIFIED) {person}'s channel: {url} — broadens the "
            "pool but grants no gate waiver; confirm it by hand to promote it"
        )
    except OSError:
        pass


def _resolve_creator_channel(creator: str) -> str | None:
    """Find the creator's own channel by search, accepting only their own name.

    The channel name must CONTAIN the creator's, which
    ``_is_subject_own_channel`` is deliberately too strict for here — it
    requires the name to START with the creator, so Sketch's real channel
    ("The Sketch Real") and Duke Dennis's ("DukeDennis LIVE") both read as
    strangers. Of the channels that qualify, the one owning the most results
    wins, since a creator's own channel dominates a search for their own name.

    This CANNOT prove identity, and the result is therefore written as
    unverified. Asked for Stackswopo — who has no first-party YouTube channel
    at all — it returns a clip channel named exactly "Stackswopo", posting
    "Stackswopo Funny Moments #74". No name rule separates that from the real
    thing, strict or loose, because the name IS the real thing's name. So a
    resolved channel is allowed to widen the pool and to be looked at first,
    and is allowed to waive nothing: every clip off it still has to clear the
    same reach floor a stranger's would. Only a human moving the line into
    ``creators`` grants that waiver.

    Returning None is a fine outcome — the keyword lanes still run, which is
    exactly today's behaviour and no worse.
    """

    name = " ".join(str(creator).split())[:80]
    subject = re.sub(r"[^a-z0-9]", "", name.casefold())
    if len(subject) < 3:
        return None
    result = _run_search("ytsearch", 10, name)
    if result.returncode != 0:
        log(f"  -> could not resolve {name}'s own channel{_why(result)}")
        return None
    tally: dict[str, int] = {}
    for line in result.stdout.decode("utf-8", "replace").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            entry = json.loads(line)
        except json.JSONDecodeError:
            continue
        channel_id = _safe_text(
            entry.get("channel_id") or entry.get("uploader_id"), limit=200
        )
        channel = re.sub(
            r"[^a-z0-9]", "", str(entry.get("channel") or entry.get("uploader") or "").casefold()
        )
        if not channel_id or subject not in channel:
            continue
        tally[channel_id] = tally.get(channel_id, 0) + 1
    if not tally:
        log(f"  -> no channel named for {name} in its own search results")
        return None
    best = max(tally, key=lambda key: tally[key])
    url = f"https://www.youtube.com/channel/{best}"
    _remember_creator_channel(name, url)
    return url


def _channel_upload_candidates(creator: str, limit: int) -> list[dict]:
    """List the creator's own uploads as discovery candidates.

    These are not trusted any more than a search result is — every one still
    goes through the full metadata probe, the identity check, the judge and the
    duplicate history. This only decides what gets *looked at*, and it is the
    one lane where the answer to "is this actually the creator?" is known before
    we ask.
    """

    channel_url, verified = _cached_creator_channel(creator)
    if channel_url is None and not verified:
        # Unknown, not "known to have none" — worth one resolve attempt.
        channel_url = _resolve_creator_channel(creator)
    if not channel_url:
        log(f"no own-channel known for {creator!r}; keyword lanes only")
        return []
    bounded = max(1, int(limit))
    candidates: list[dict] = []
    for tab in _CHANNEL_TABS:
        tab_url = f"{channel_url.rstrip('/')}/{tab}"
        result = run(
            [
                YTDLP,
                tab_url,
                "--flat-playlist",
                "--dump-json",
                "--no-download",
                "--no-warnings",
                "--playlist-end",
                str(bounded),
            ],
            capture=True,
            check=False,
            timeout=SEARCH_COMMAND_TIMEOUT_SECONDS,
        )
        if result.returncode != 0:
            # A channel with no Shorts tab is normal, not a failure worth
            # shouting about; the other tab still carries the lane.
            log(f"  -> own-channel {tab} unavailable for {creator}{_why(result)}")
            continue
        found = _parse_flat_entries(result.stdout)
        # Provenance, not a guess. Downstream needs to know "this came off the
        # subject's own channel", and re-deriving that from the channel NAME
        # does not work: ``_is_subject_own_channel`` requires the name to start
        # with the creator, so Sketch's real channel ("The Sketch Real") reads
        # as a stranger's. That heuristic is right to stay strict for the
        # per-channel cap, where a wrong yes admits a fan re-upload reel. Here
        # we simply carry the fact we already had.
        for candidate in found:
            candidate["own_channel"] = True
            candidate["own_channel_verified"] = verified
        log(
            f"own channel ({tab}, {'verified' if verified else 'UNVERIFIED'}): "
            f"{len(found)} uploads from {tab_url}"
        )
        candidates.extend(found)
    return candidates


_SUBJECT_SYNONYMS = {
    "soccer": ("football", "fifa", "premier league", "la liga", "world cup"),
    "football": ("soccer", "nfl", "fifa", "gridiron", "world cup"),
    "basketball": ("nba", "hoops", "streetball"),
    "baseball": ("mlb", "little league"),
    "hockey": ("nhl", "ice hockey"),
    "goalkeeper": ("keeper", "goalie", "soccer", "football", "save"),
    "referee": ("ref", "umpire", "official", "var"),
    "penalty": ("penalties", "spot kick", "shootout"),
    "parkour": ("freerunning", "free running", "stunt"),
    "skateboard": ("skating", "skate", "skater"),
    "gaming": ("gamer", "gameplay", "stream", "twitch"),
    "pet": ("dog", "cat", "puppy", "kitten", "animal"),
    "wedding": ("bride", "groom", "marriage"),
}


# Words that describe the FORMAT, not the subject.
_TOPIC_FRAMING = {
    "ranking", "funniest", "funny", "best", "top", "moments", "the", "of", "a",
}


# Channels that carry a creator's identity without spelling their name.
#
# Only needed for the single-token check below, and only where a creator's own
# channel abbreviates. Measured against every episode ever rendered, "Side+"
# was the sole false rejection in 210 clips, so this table earns its keep by
# staying tiny — it is not a general alias system and should not become one.
_CREATOR_CHANNEL_ALIASES: dict[str, tuple[str, ...]] = {
    "sidemen": ("side+", "sidemenshorts", "sidemenreacts"),
}


def _identity_tokens(text: str) -> str:
    return re.sub(r"[^a-z0-9]", "", str(text or "").casefold())


def _is_a_known_creator(word: str) -> bool:
    """Has this one-word subject been established as a person?"""
    try:
        table = json.loads(_NICHE_FILE.read_text()).get("creators") or {}
    except (OSError, ValueError):
        return False
    wanted = _identity_tokens(word)
    return any(_identity_tokens(name) == wanted for name in table)


def subject_is_identifiable(info: dict, topic: str) -> bool:
    """For a one-word creator name, is this clip actually ABOUT them?

    # Why this exists, and why the judge does not get a vote

    `matches_topic` is only consulted when the judge did not decide. That is
    right in general — a creator's own channel does not repeat their name in
    every title, and making the title check mandatory would have thrown away
    55% of every clip ever rendered (Jynxzi's "40 Minutes of R6 Fails...",
    MrBeast's own uploads, Deji's "Try Not To Laugh"). The judge is what
    rescues those, and it should keep rescuing them.

    But the judge reads the topic as a phrase, and a one-word creator name that
    is also a common noun reads as the noun. Asked for "Funniest Sketch
    Moments" it returned SNL, Key & Peele, Netflix bloopers and Gilly and
    Keeves — comedy sketches, not Sketch the streamer — and that episode is
    live on the channel. Asked for "Funniest Marlon Moments" it returned the
    Wayans Brothers and Marlon Jackson. `matches_topic` rejects all of those
    correctly and never got the chance.

    So identity is a floor the judge cannot lower, while relevance stays the
    judge's call. The floor is deliberately the weakest thing that closes the
    hole: the name must appear SOMEWHERE — title, channel or uploader — which
    is a much lower bar than the title-only rule and costs almost nothing.

    Measured over all 210 clips in every rendered episode: 14 rejected, of
    which 13 are genuinely off-subject (7 Sketch, 3 Crowd, Marlon/Wayans,
    JiDion/DeMarcus Cousins) and one — Sidemen's own "Side+" — is covered by
    `_CREATOR_CHANNEL_ALIASES`.

    Multi-word names are left alone. "Duke Dennis" collides with Dennis from
    Always Sunny, but requiring both words rejects "Duke & Kai COMPETE" from
    his own clip channel, and requiring either word admits the sitcom. That
    needs a real answer rather than a lexical one, so this does not pretend to
    give it.
    """

    subject = [
        word
        for word in _core_topic(topic).casefold().split()
        if word not in _TOPIC_FRAMING and len(word) > 2
    ]
    if len(subject) != 1:
        return True

    name = _identity_tokens(subject[0])
    if not name:
        return True

    # A one-word subject is not automatically a person. "funniest pranks ever"
    # reduces to "pranks", and demanding that word appear in every clip title
    # rejected legitimate candidates — two existing tests caught it, correctly.
    #
    # The roster is the discriminator, and it is self-maintaining: any creator
    # a slot names is looked up and cached by `_creator_niches` before sourcing
    # runs, so membership means "we have established this is a person". A word
    # that is not in it is treated as a topic noun and the floor does not apply.
    if not _is_a_known_creator(subject[0]):
        return True
    channel_text = " ".join(
        str(info.get(key) or "") for key in ("channel", "uploader")
    ).casefold()
    if name in _identity_tokens(info.get("title")):
        return True
    if name in _identity_tokens(channel_text):
        return True
    return any(
        alias in channel_text for alias in _CREATOR_CHANNEL_ALIASES.get(name, ())
    )


def matches_topic(info: dict, topic: str) -> bool:
    """Does this clip plausibly belong in an episode about `topic`?

    Two cheap requirements: it should look like the KIND of clip the episode is
    about (funny, fails, bloopers), and it should mention the SUBJECT. Both read
    the title and the description, because a channel like "Major League Soccer"
    carries the subject in its name and nowhere else.
    """
    text = " ".join(
        str(info.get(key) or "")
        for key in ("title", "description", "channel", "uploader")
    ).casefold()[:2000]
    if not any(marker in text for marker in _FUNNY_MARKERS):
        return False

    # For a creator episode, the creator must be named in the TITLE.
    #
    # Searching the description and the channel name too was right for a niche
    # like "soccer" and wrong for a person: it accepted a compilation that
    # merely mentioned MrBeast somewhere in its blurb, and the owner watched an
    # episode of "Funniest MrBeast Moments" that had nothing to do with him.
    # A video that is genuinely ABOUT someone puts their name in the title.
    title = str(info.get("title") or "").casefold()
    subject_words = [
        word
        for word in _core_topic(topic).casefold().split()
        if word not in _TOPIC_FRAMING and len(word) > 2
    ]
    if subject_words:
        # Stems, for the same reason the check below uses them: a topic says
        # "pranks" and the video that belongs in it says "prank".
        def _stem(word: str) -> str:
            for suffix in ("ies", "es", "s"):
                if len(word) > 4 and word.endswith(suffix):
                    return word[: -len(suffix)]
            return word

        # A multi-word subject must appear WHOLE, not one word of it.
        #
        # This was `any(...)` over every subject word and its synonyms, which
        # is the hole that put three Friends — the sitcom — clips into an
        # episode of "Funniest Best Friend Pranks" on 2026-08-05: the subject
        # word "friend" is a substring of "Friends", so a Warner Bros blooper
        # reel scored as on-topic and reached a staged draft.
        #
        # With a roster of people the same hole is worse, because the loose
        # token is a real word. "Funniest Duke Dennis Moments" would take a
        # Duke basketball compilation on "duke"; "Funniest Sketch Moments"
        # would take any video with "sketch" in the title. A person is not
        # half their name.
        #
        # So: every word of the subject must be present, or the name run
        # together as one token — "ishowspeed" and "coryxkenshin" are single
        # tokens in a title even when the roster spells them apart. Synonyms
        # stay available per word, for the niche topics that need them
        # ("soccer" / "football"), but they cannot substitute for the name
        # being there in full.
        joined = "".join(subject_words)
        if len(subject_words) > 1 and _stem(joined) in title:
            pass
        else:
            for word in subject_words:
                wanted = {word, *_SUBJECT_SYNONYMS.get(word, ())}
                if not any(_stem(option) in title for option in wanted):
                    return False
    # The subject words from the topic, minus the framing.
    #
    # Expanded through the synonym table below, because the first version of
    # this threw away "Unforgettable FIFA World Cup funny moments" from FIFA's
    # own channel — the topic said "soccer" and the video said "football", which
    # is the same sport on two continents.
    subject = [
        word
        for word in _core_topic(topic).casefold().split()
        if word not in _TOPIC_FRAMING
        and len(word) > 2
    ]
    wanted: set[str] = set()
    for word in subject:
        wanted.add(word)
        wanted.update(_SUBJECT_SYNONYMS.get(word, ()))
    if not wanted:
        return True
    # Compared as stems, because a topic says "pranks" and the video that
    # belongs in it says "prank". An exact match threw those away.
    def stem(word: str) -> str:
        for suffix in ("ies", "es", "s"):
            if len(word) > 4 and word.endswith(suffix):
                return word[: -len(suffix)]
        return word

    stems = {stem(word) for word in wanted}
    return any(candidate in text for candidate in stems)


def _metadata_record(
    info: dict,
    source_url: str,
    *,
    now: datetime | None = None,
    max_source_seconds: float = MAX_SOURCE_SECONDS,
    from_subject_channel: bool = False,
) -> tuple[dict | None, list[str]]:
    """Validate full yt-dlp metadata and return a normalized source record.

    ``from_subject_channel`` is set when this candidate was listed directly off
    the channel of the person the episode is about, so the reach gate can tell
    the creator's own upload apart from a stranger's re-upload.
    """
    measured_at = (now or _utcnow()).astimezone(timezone.utc)
    reasons: list[str] = []

    canonical_url = _safe_url(info.get("webpage_url")) or _safe_url(source_url)
    if canonical_url is None:
        reasons.append("missing or unsafe HTTP(S) source URL")
    source_domain = (
        (urlparse(canonical_url).hostname or "").casefold()
        if canonical_url is not None
        else _safe_text(info.get("webpage_url_domain"), limit=200).casefold()
    )
    extractor = _safe_text(
        info.get("extractor_key") or info.get("extractor"), limit=100
    )
    platform = _platform_key(extractor, source_domain)

    uploaded_at, date_reasons = _parse_upload_time(info, measured_at)
    reasons.extend(date_reasons)

    duration = _metric_float(info.get("duration"))
    # Synthetic video is refused before anything else is measured. Every other
    # gate here would pass it: it is new, it gets views, and the channels making
    # it have real subscriber counts.
    if is_synthetic(info):
        return None, ["AI-generated rather than a real moment"]

    if duration is None:
        reasons.append("missing or invalid duration")
    elif not (MIN_SOURCE_SECONDS <= duration <= max_source_seconds):
        reasons.append(
            f"duration {duration:g}s is outside "
            f"{MIN_SOURCE_SECONDS}-{max_source_seconds:g}s"
        )

    channel = _safe_text(info.get("channel") or info.get("uploader"), limit=200)
    channel_id = _safe_text(
        info.get("channel_id") or info.get("uploader_id"), limit=200
    )
    if not channel_id:
        reasons.append(
            "missing channel_id/uploader_id; creator diversity is unverifiable"
        )

    views = _metric_int(info.get("view_count"))
    likes = _metric_int(info.get("like_count"))
    comments = _metric_int(info.get("comment_count"))
    followers = _metric_int(
        info.get("channel_follower_count", info.get("uploader_follower_count"))
    )
    age_days = 1
    if uploaded_at is not None:
        age_days = max((measured_at.date() - uploaded_at.date()).days, 1)
    daily_views = (views / age_days) if views is not None else None
    like_ratio = (
        likes / views if likes is not None and views is not None and views > 0 else None
    )

    popularity_signals: list[str] = []
    if platform == "reddit":
        reddit_score_ok = likes is not None and likes >= MIN_REDDIT_SCORE
        reddit_comments_ok = comments is not None and comments >= MIN_REDDIT_COMMENTS
        if reddit_score_ok:
            popularity_signals.append("reddit_score")
        else:
            reasons.append(
                f"insufficient Reddit score (score={likes!r}/{MIN_REDDIT_SCORE})"
            )
        if reddit_comments_ok:
            popularity_signals.append("reddit_comments")
        else:
            reasons.append(
                "insufficient Reddit discussion "
                f"(comments={comments!r}/{MIN_REDDIT_COMMENTS})"
            )
        if reddit_score_ok and reddit_comments_ok:
            popularity_signals.append("reddit_breakout")
    else:
        reach_ok = False
        if views is not None and views >= MIN_SOURCE_VIEWS:
            popularity_signals.append("views")
            reach_ok = True
        if daily_views is not None and daily_views >= MIN_SOURCE_DAILY_VIEWS:
            popularity_signals.append("daily_views")
            reach_ok = True
        # Reach is a proxy for "is this a real clip of a real person, or is it
        # somebody's re-upload landfill". On the subject's OWN channel that
        # question is already answered directly, and answered better than a
        # view count can answer it — the same reasoning that stopped the
        # per-channel cap from capping the subject, and that stopped the like
        # ratio being an independent veto. Sketch's own uploads run 5k-54k
        # views against an 8,000 floor, so without this the own-channel lane
        # would hand the pool clips that this gate then threw straight back.
        #
        # Authority is untouched: a real channel clears the follower floor on
        # its own, and if it does not, it still has to.
        if not reach_ok and from_subject_channel:
            popularity_signals.append("subject_own_channel")
            reach_ok = True
        if not reach_ok:
            reasons.append(
                "insufficient reach "
                f"(views={views!r}/{MIN_SOURCE_VIEWS}, "
                f"daily_views="
                f"{None if daily_views is None else round(daily_views, 2)!r}/"
                f"{MIN_SOURCE_DAILY_VIEWS})"
            )

        # Engagement counts FOR a source, never against it.
        #
        # This was an independent veto: a video with millions of views on a
        # channel with millions of subscribers was still thrown away for a like
        # ratio under 0.008. On a live probe of "funniest soccer moments" it
        # rejected 4 of 4 — every one of them, on this alone.
        #
        # The ratio is not a reliable measure of whether something is funny.
        # YouTube hides like counts on plenty of videos, compilation channels
        # run structurally low, and an old upload's likes are divided by years
        # of views. Reach and creator authority already establish that a source
        # is popular; this now adds confidence when it is high and stays quiet
        # when it is not.
        if like_ratio is not None and like_ratio >= MIN_SOURCE_LIKE_RATIO:
            popularity_signals.append("like_ratio")

        authority_ok = False
        if followers is not None and followers >= MIN_CREATOR_FOLLOWERS:
            popularity_signals.append("creator_followers")
            authority_ok = True
        if views is not None and views >= MIN_BREAKOUT_SOURCE_VIEWS:
            popularity_signals.append("breakout_views")
            authority_ok = True
        if not authority_ok:
            reasons.append(
                "insufficient creator authority "
                f"(followers={followers!r}/{MIN_CREATOR_FOLLOWERS}, "
                f"views={views!r}/{MIN_BREAKOUT_SOURCE_VIEWS})"
            )

    if reasons:
        return None, reasons

    assert canonical_url is not None
    assert uploaded_at is not None
    upload_date = uploaded_at.strftime("%Y%m%d")
    timestamp = int(uploaded_at.timestamp())
    record = {
        "id": _safe_text(info.get("id"), limit=200),
        "title": _safe_text(info.get("title"), limit=500),
        "channel": channel,
        "channel_id": channel_id,
        "url": canonical_url,
        "duration": duration,
        "upload_date": upload_date,
        "timestamp": timestamp,
        "upload_timestamp": timestamp,
        "views": views,
        "likes": likes,
        "reddit_score": likes if platform == "reddit" else None,
        "followers": followers,
        "comments": comments,
        "daily_views": round(daily_views, 2) if daily_views is not None else None,
        "like_ratio": round(like_ratio, 6) if like_ratio is not None else None,
        "popularity_signals": popularity_signals,
        "measured_at": measured_at.isoformat().replace("+00:00", "Z"),
        "license": _safe_text(info.get("license"), limit=200) or "unknown",
        "extractor": extractor or "unknown",
        "source_domain": source_domain,
        "platform": platform,
    }
    return record, []


def _why(result) -> str:
    """yt-dlp's own last word on why it failed, folded into the reason string.

    The exit code alone is not a diagnosis. On 2026-08-05 slot `#2` (Deji) was
    recorded `failed: automatic sourcing produced 0/5 eligible fresh clips` —
    172 of its 180 candidates had been rejected with a bare
    `metadata probe failed (yt-dlp exit 1)`. Reading the artifacts could not
    distinguish "this topic has no clips" from "YouTube refused us 172 times in
    a row", and those want opposite responses. It took re-running the same argv
    against the same URLs hours later — all 20 sampled succeeded — to establish
    it had been a transient throttle. stderr was captured the whole time and
    thrown away one line above.

    Two real causes share this exit code: an age-gated video ("Sign in to
    confirm your age"), which is permanent and affects one or two per run, and
    a rate-limit burst, which is transient and takes the whole run down. They
    are trivially distinguishable from stderr and indistinguishable without it.
    """
    raw = getattr(result, "stderr", None)
    if not raw:
        return ""
    if isinstance(raw, bytes):
        raw = raw.decode("utf-8", "replace")
    lines = [line.strip() for line in raw.splitlines() if line.strip()]
    if not lines:
        return ""
    # The last line is yt-dlp's actual ERROR; earlier ones are progress noise.
    return f": {lines[-1][:300]}"


def _probe_metadata(url: str) -> tuple[dict | None, str | None]:
    """Fetch full, non-flat source metadata without downloading media."""
    safe_url = _safe_url(url)
    if safe_url is None:
        return None, "missing or unsafe HTTP(S) source URL"
    result = run(
        [
            YTDLP,
            safe_url,
            "--dump-single-json",
            "--skip-download",
            "--no-playlist",
            "--no-warnings",
        ],
        capture=True,
        check=False,
        timeout=METADATA_COMMAND_TIMEOUT_SECONDS,
    )
    if result.returncode != 0:
        return None, f"metadata probe failed (yt-dlp exit {result.returncode})" + _why(
            result
        )
    try:
        payload = json.loads(result.stdout.decode("utf-8", "replace"))
    except (json.JSONDecodeError, UnicodeDecodeError):
        return None, "metadata probe returned invalid JSON"
    if not isinstance(payload, dict):
        return None, "metadata probe returned a non-object"
    return payload, None


def _parse_flat_entries(stdout: bytes) -> list[dict]:
    """Normalize one yt-dlp `--flat-playlist --dump-json` stream into candidates.

    Shared by the keyword lanes and the own-channel lane so both pools are
    shaped identically and neither can drift into being trusted differently.
    Metadata here is NOT trusted yet; the full probe still runs downstream.
    """

    candidates: list[dict] = []
    for line in stdout.decode("utf-8", "replace").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            entry = json.loads(line)
        except json.JSONDecodeError:
            continue
        url = _safe_url(entry.get("webpage_url")) or _safe_url(entry.get("url"))
        if not url:
            continue
        candidates.append(
            {
                "id": _safe_text(entry.get("id"), limit=200),
                "url": url,
                "title": _safe_text(entry.get("title"), limit=500),
                "channel": _safe_text(
                    entry.get("channel") or entry.get("uploader"), limit=200
                ),
                "duration": _metric_float(entry.get("duration")),
            }
        )
    return candidates


def _run_search(search_kind: str, bounded_limit: int, query: str):
    """One yt-dlp flat search, run but not yet judged."""
    return run(
        [
            YTDLP,
            f"{search_kind}{bounded_limit}:{query}",
            "--flat-playlist",
            "--dump-json",
            "--no-download",
            "--no-warnings",
        ],
        capture=True,
        check=False,
        timeout=SEARCH_COMMAND_TIMEOUT_SECONDS,
    )


# yt-dlp's wording when a search prefix is not an extractor it knows. It then
# treats the whole `ytsearchdate12:...` string as a URL and fails on the scheme.
_UNSUPPORTED_SEARCH_SCHEME = "unsupported url scheme"


def _search_candidates(
    query: str,
    limit: int,
    *,
    newest_first: bool = False,
    failed_queries: list[str] | None = None,
) -> list[dict]:
    """Flat search for discovery candidates; metadata is not trusted yet.

    `failed_queries`, when given, collects the query text of every search that
    ERRORED (as opposed to finding nothing). The caller cannot otherwise tell
    the two apart, and fifteen errors in a row means YouTube stopped talking
    to us — a fact worth stating instead of "this topic is exhausted".
    """
    bounded_limit = max(1, min(int(limit), MAX_SEARCH_RESULTS_PER_QUERY))
    search_kind = "ytsearchdate" if newest_first else "ytsearch"
    result = _run_search(search_kind, bounded_limit, query)
    # yt-dlp 2026.07.04 ships `youtube:search` and `youtube:search_url` and no
    # longer ships `youtube:search_date`, so `ytsearchdateN:` stopped being a
    # search and became an unparseable URL. That killed the one newest-first
    # query of the fifteen — silently, on every run of every topic, since the
    # upgrade: it logged a failure and returned [], which downstream reads as
    # "this lane found nothing."
    #
    # Sorting by upload date is genuinely gone until yt-dlp brings the
    # extractor back (`sp=CAI%3D` via search_url was tried and does not sort —
    # its five results came back at 2023-2025 upload dates, same as
    # relevance). But the lane's query text is unique in the set — nothing else
    # asks for "<subject> recent viral clip" — so running it unsorted restores
    # a whole distinct lane of candidates instead of none. Falling back only on
    # this exact stderr keeps a real network failure honest rather than
    # spending a second doomed call on it.
    if (
        newest_first
        and result.returncode != 0
        and _UNSUPPORTED_SEARCH_SCHEME in _why(result).casefold()
    ):
        log(
            f"  -> {search_kind} is not supported by this yt-dlp; retrying "
            f"{query!r} by relevance (upload-date ordering unavailable)"
        )
        search_kind = "ytsearch"
        result = _run_search(search_kind, bounded_limit, query)
    # A search that ERRORED and a search that found nothing both return [], and
    # the run downstream cannot tell them apart — it reports "0 eligible fresh
    # clips" either way, which reads as "this topic is exhausted" when it may
    # mean "YouTube would not talk to us". Say so where it happens; the empty
    # list still goes back, because one dead query must not stop the other
    # fifteen, but it no longer leaves without explaining itself.
    if result.returncode != 0:
        log(f"  -> search failed for {query!r} (yt-dlp exit "
            f"{result.returncode}){_why(result)}")
        if failed_queries is not None:
            failed_queries.append(query)
    return _parse_flat_entries(result.stdout)


def _probe_media_seconds(path: "str | Path | None") -> float | None:
    """The real duration of a downloaded clip, or None if it cannot be read."""
    if not path or not Path(path).exists():
        return None
    try:
        probed = ffprobe_json(Path(path))
        return round(float(probed["format"]["duration"]), 1)
    except (OSError, KeyError, TypeError, ValueError, RuntimeError):
        return None


def _download(
    url: str,
    dest_dir: Path,
    index: int,
    *,
    metadata: dict | None = None,
    now: datetime | None = None,
    section_start: float | None = None,
    topic: str | None = None,
    allow_heatmap_fallback: bool = False,
) -> dict | None:
    """Download one eligible clip and return its full provenance record.

    ``metadata`` is optional so the historical three-argument API still works.
    Without it, this function performs its own full probe before downloading.
    """
    safe_url = _safe_url(url)
    if safe_url is None:
        return None
    full_metadata = metadata
    if full_metadata is None:
        full_metadata, probe_error = _probe_metadata(safe_url)
        if full_metadata is None:
            if probe_error:
                log(f"  -> rejected: {probe_error}")
            return None

    # A long source is material, not a reject.
    #
    # No caller of the discovery path supplies a timestamp, so before this every
    # video over MAX_SOURCE_SECONDS was thrown away — which is every video the
    # named creators actually publish. Ask the source's own viewers where the
    # moment is and take a window around it. Only when nothing was handed in:
    # a curated manifest's timestamp is a human's choice and outranks the graph.
    judged_moment = ""
    judged_punch = None
    judged_caption = ""
    judged_retention: dict[str, Any] = {}
    # Whether the JUDGE was asked at all. A curated manifest timestamp is a
    # human's choice and outranks the graph, so it arrives with a section start
    # already set and no judge runs — which must not be mistaken below for the
    # judge having failed.
    judge_was_asked = section_start is None
    if section_start is None:
        picked = pick_heatmap_segment(full_metadata)
        if picked is None:
            # No rewatch data at all: previously this fell straight through and
            # yt-dlp fetched the entire source — a 47-minute video arrived as a
            # 1002-second clip with no punch point and a canned caption. Sample
            # across the runtime so the judge still has transcript to read.
            blind = pick_segment(url, topic or "", evenly_spaced_marks(full_metadata))
            if blind is not None:
                judged_moment = blind["why"]
                section_start, judged_punch = anchor_cut_on_punch(
                    blind["start"],
                    blind["punch"],
                    _metric_float(full_metadata.get("duration")),
                )
                judged_caption = blind["caption"]
                judged_retention = dict(blind.get("retention") or {})
                log(
                    f"  -> no heatmap; judge read the transcript and picked "
                    f"{section_start:.0f}s (punch +{judged_punch:.1f}s, "
                    f"\"{judged_caption}\")"
                )
            elif allow_heatmap_fallback:
                # The narrow no-model fallback is justified by a *rewatch*
                # signal, not merely by the creator-format title.  Never let
                # it turn into a full-video download when that evidence is
                # absent: a 30-minute source is not a single ranked moment.
                log(
                    "  -> rejected current-format fallback: source has no "
                    "rewatch signal and no judged cut"
                )
                return None
        if picked is not None:
            section_start, strength = picked
            # The heatmap says WHERE people rewound; it cannot say why. They
            # rewind for reveals, arguments and confusing edits as readily as
            # for jokes, which is why the clips were coming out okay and not
            # great. Read what is actually said around the top moments and let
            # the judge choose between them.
            chosen = pick_segment(
                url, topic or "", heatmap_candidates(full_metadata)
            )
            if chosen is not None:
                section_start = chosen["start"]
                # The punch and the caption travel with the cut.
                #
                # They used to be computed separately — the punch from the
                # heatmap peak, the caption from a bank of twelve canned lines —
                # so the zoom and the sound effect fired on nothing and the
                # caption was never about the clip. The judge read the
                # transcript; it is the only thing here that knows when the
                # joke lands and what it is.
                judged_moment = chosen["why"]
                # Slide the cut onto the punch rather than clamping the punch
                # onto the cut — see anchor_cut_on_punch. The old clamp left the
                # joke outside the downloaded window in 64% of real clips.
                section_start, judged_punch = anchor_cut_on_punch(
                    chosen["start"],
                    chosen["punch"],
                    _metric_float(full_metadata.get("duration")),
                )
                judged_caption = chosen["caption"]
                judged_retention = dict(chosen.get("retention") or {})
                log(
                    f"  -> judge picked {section_start:.0f}s "
                    f"(punch +{judged_punch:.1f}s, \"{judged_caption}\"): "
                    f"{judged_moment}"
                )
            log(
                f"  -> most-replayed moment at {section_start:.1f}s "
                f"(strength {strength:.2f})"
            )

    # No judged moment means we do not know where the joke is.
    #
    # `editing._segment_timing` falls back to an AUDIO PEAK when `punch_offset`
    # is absent — it fires the zoom and the sound effect on whatever happened to
    # be loud, which is the literal mechanism behind his original complaint:
    # "it's doing sound effects and zooms at the worst times." An agent measured
    # it on 2026-08-10: 14% of every clip rendered since 08-09 had no judged
    # moment and shipped on that guess.
    #
    # The cutter fixes landed on clips the judge HAD decided. This is the
    # remainder, and no amount of better anchoring helps when there is nothing
    # to anchor to.
    #
    # A candidate the judge could not read is normally rejected rather than
    # shipped on a guess. The one narrow exception is a candidate that already
    # passed a fresh creator-format brief and carries the source video's own
    # rewatch signal. It may be cut around that signal, but it remains
    # explicitly *unjudged*: no punch timestamp, zoom, or boom is authorised.
    # This gives an unattended run a safe path through a slow model CLI without
    # turning a loud audio onset into a fake joke.
    if judge_was_asked and section_start is not None and judged_punch is None:
        if not allow_heatmap_fallback:
            log("  -> rejected: no judged moment; refusing to guess the punch from audio")
            return None
        judged_moment = (
            "Current-format source selected at its highest rewatch signal; "
            "no model punch was accepted."
        )
        log(
            "  -> current-format heatmap fallback: preserving the rewatch cut "
            "with punch effects disabled"
        )

    record, reasons = _metadata_record(
        full_metadata,
        safe_url,
        now=now,
        max_source_seconds=(
            MAX_CURATED_SOURCE_SECONDS
            if section_start is not None
            else MAX_SOURCE_SECONDS
        ),
    )
    if record is None:
        log(f"  -> rejected: {'; '.join(reasons)}")
        return None

    # A previous failed candidate may have left files under this index
    # (yt-dlp writes info.json before the media download); clear them so the
    # attribution can never pair with the wrong video.
    for stale in dest_dir.glob(f"{index:02d}_*"):
        if stale.is_file() or stale.is_symlink():
            stale.unlink(missing_ok=True)

    template = str(dest_dir / f"{index:02d}_%(id)s.%(ext)s")
    ffmpeg_dir = str(Path(FFMPEG).parent) if "/" in FFMPEG else None
    duration_limit = (
        MAX_CURATED_SOURCE_SECONDS if section_start is not None else MAX_SOURCE_SECONDS
    )
    cmd = [
        YTDLP,
        safe_url,
        "-f",
        # Keep full-source downloads bounded enough for unattended runs.
        # RankForge renders at 1080x1920 after cropping; a 720p source is
        # materially more reliable than fetching a long 1080p file that
        # crosses the fail-closed 120 MiB ceiling before analysis can begin.
        "bv*[height<=720][ext=mp4]+ba[ext=m4a]/b[height<=720]/b",
        "--merge-output-format",
        "mp4",
        "--match-filter",
        f"duration<={duration_limit} & duration>={MIN_SOURCE_SECONDS}",
        "--no-playlist",
        "--no-warnings",
        "--write-info-json",
        "-o",
        template,
    ]
    if section_start is None:
        cmd += ["--max-filesize", MAX_FILESIZE]
    else:
        source_duration = _metric_float(record.get("duration"))
        if source_duration is None or section_start >= source_duration:
            return None
        section_end = min(section_start + MAX_SEGMENT_SECONDS, source_duration)
        if section_end - section_start < MIN_SEGMENT_SECONDS:
            return None
        cmd += [
            "--download-sections",
            f"*{section_start:.3f}-{section_end:.3f}",
            "--force-keyframes-at-cuts",
        ]
    if ffmpeg_dir:
        cmd += ["--ffmpeg-location", ffmpeg_dir]
    result = run(
        cmd,
        capture=True,
        check=False,
        timeout=MEDIA_DOWNLOAD_TIMEOUT_SECONDS,
    )
    if result.returncode != 0:
        return None
    files = sorted(dest_dir.glob(f"{index:02d}_*.mp4"))
    if not files:
        return None
    record["file"] = files[0].name
    if judged_moment:
        record["moment"] = judged_moment
    if judged_punch is not None:
        record["punch_offset"] = round(judged_punch, 2)
    if judged_caption:
        record["caption"] = judged_caption
    if judged_retention:
        record["retention_signals"] = judged_retention
    if allow_heatmap_fallback and judged_punch is None and section_start is not None:
        record["moment_selection"] = "current_format_heatmap_fallback"
        record["punch_effects_authorized"] = False
    return record


def _download_with_retry(
    url: str,
    dest_dir: Path,
    index: int,
    *,
    metadata: dict,
    now: datetime,
    section_start: float | None = None,
    topic: str | None = None,
    allow_heatmap_fallback: bool = False,
) -> dict | None:
    """Retry one transient media failure without repeating the metadata probe."""
    for attempt in range(2):
        record = _download(
            url,
            dest_dir,
            index,
            metadata=metadata,
            now=now,
            section_start=section_start,
            topic=topic,
            allow_heatmap_fallback=allow_heatmap_fallback,
        )
        if record is not None:
            return record
        if attempt == 0:
            log("  -> eligible media download failed; retrying once")
    return None


# Title words that correlate with a single funny/extreme moment; used only to
# order discovery candidates.  They never override metadata eligibility.
_SIGNAL_WORDS = (
    "funny",
    "fail",
    "fails",
    "insane",
    "crazy",
    "hilarious",
    "gone wrong",
    "caught",
    "unexpected",
    "wait for it",
    "😂",
    "🤣",
    "💀",
    "😱",
)
_COMPILATION_WORDS = (
    "compilation",
    "top 10",
    "top 20",
    "best of",
    "hour",
    "marathon",
    "full episode",
)

# These words describe the output format rather than the subject viewers care
# about. Removing them keeps prompts such as "Harmless Prank Countdown" from
# asking YouTube for other countdown compilations instead of fresh prank clips.
_TOPIC_FILLER_WORDS = frozenset(
    {
        "a",
        "all",
        "an",
        "clip",
        "clips",
        "compilation",
        "compilations",
        "countdown",
        "countdowns",
        "ever",
        "list",
        "lists",
        "moment",
        "moments",
        "of",
        "rank",
        "ranked",
        "ranking",
        "rankings",
        "ranks",
        "short",
        "shorts",
        "the",
        "time",
        "top",
        "video",
        "videos",
    }
)
_RANKING_FORMAT_WORDS = frozenset(
    {"countdown", "countdowns", "rank", "ranked", "ranking", "rankings", "top"}
)


def _core_topic(value: str) -> str:
    """Reduce an episode title to stable, search-oriented subject terms."""
    tokens = re.findall(r"[^\W_]+", str(value).casefold(), flags=re.UNICODE)
    remove_rank_number = any(token in _RANKING_FORMAT_WORDS for token in tokens)
    core: list[str] = []
    seen: set[str] = set()
    for token in tokens:
        if (
            token in _TOPIC_FILLER_WORDS
            or token in seen
            or (remove_rank_number and token.isdecimal())
        ):
            continue
        seen.add(token)
        core.append(token)
    if not core:
        core = [token for token in tokens if token not in seen][:8]
    return (" ".join(core[:10]) or "viral").strip()[:120]


def _discovery_queries(
    topic: str,
    query_extra: str = "",
    *,
    now: datetime | None = None,
    creator_format_terms: Sequence[str] | None = None,
    creator_name: str = "",
) -> list[tuple[str, bool]]:
    """Build a bounded mix of relevance and newest-first YouTube searches.

    ``creator_format_terms`` is supplied only after the fresh creator-research
    stage.  That lane leads with the researched formats, then spends a reserved
    part of the budget on name-anchored searches for the same creator.

    The formats used to take the ENTIRE budget, and that is what starved the
    pool: a brief naming three current series turned into nine queries about
    three series, so a creator with hundreds of uploads was searched as though
    they had three.  On 2026-08-14 that returned zero candidates for
    CoryxKenshin — not zero *eligible* candidates, zero results at all.

    Name-anchored queries were originally banned here because they once let
    off-brand footage reach a render.  The floor that actually prevents that
    now exists downstream and did not then: ``subject_is_identifiable`` rejects
    any clip whose subject is not this creator, and the judge still makes the
    creative call.  Breadth at the search stage is no longer what decides what
    gets published; it only decides what gets looked at.
    """
    measured_at = (now or _utcnow()).astimezone(timezone.utc)
    year = measured_at.year
    prior_year = year - 1
    core = _core_topic(topic)
    core_tokens = core.split()
    relaxed = core
    if len(core_tokens) == 2:
        relaxed = core_tokens[-1]
    elif len(core_tokens) > 2:
        relaxed = " ".join(core_tokens[-2:])
    extra = _core_topic(query_extra) if query_extra.strip() else ""

    if creator_format_terms is not None:
        variants: list[tuple[str, bool]] = []
        for raw_term in creator_format_terms:
            term = " ".join(str(raw_term).split())[:140]
            if not term:
                continue
            # The exact phrase is the primary search.  The suffixes widen the
            # result set around that same series/bit.
            variants.extend(
                [
                    (term, False),
                    (f"{term} clips", False),
                    (f"{term} {year}", True),
                ]
            )
            if extra:
                variants.append((f"{term} {extra}", False))

        # Name-anchored breadth, on a reserved slice of the budget so a narrow
        # or stale brief can never consume every query.  These are what a fan
        # actually types, and they are how the pool reaches five clips for a
        # creator whose current series happen to be poorly indexed.
        name = " ".join(str(creator_name or "").split())[:80]
        breadth: list[tuple[str, bool]] = []
        if name:
            breadth = [
                (f"{name} funny moments", False),
                (f"{name} funniest moments", False),
                (f"{name} funniest moments compilation", False),
                (f"{name} funny moments compilation", False),
                (f"{name} best moments", False),
                (f"{name} funny clips", False),
                (f"{name} funny highlights", False),
                (f"{name} rage moments", False),
                (f"{name} funny reactions", False),
                (f"{name} try not to laugh", False),
                (f"{name} stream highlights", False),
                (f"{name} funniest moments {year}", True),
                (f"{name} funny moments {prior_year}", False),
                (f"{name} shorts funny", False),
            ]

        # The budget is 32 and the formats were spending nine of it.  Give the
        # name-anchored angles a real share rather than a token one.
        reserved = min(len(breadth), (MAX_DISCOVERY_QUERIES * 2) // 3) if breadth else 0
        format_budget = max(MAX_DISCOVERY_QUERIES - reserved, 1)

        queries: list[tuple[str, bool]] = []
        seen: set[str] = set()

        def _append(pairs: Sequence[tuple[str, bool]], budget: int) -> None:
            for query, newest_first in pairs:
                if len(queries) >= budget or len(queries) >= MAX_DISCOVERY_QUERIES:
                    return
                normalized = " ".join(query.split())
                key = normalized.casefold()
                if not normalized or key in seen:
                    continue
                seen.add(key)
                queries.append((normalized, newest_first))

        _append(variants, format_budget)
        _append(breadth, MAX_DISCOVERY_QUERIES)
        # Formats did not use their whole slice; give the remainder back.
        _append(variants, MAX_DISCOVERY_QUERIES)
        return queries

    # Deliberately wide, and wider than it was.
    #
    # This used to ask five questions, all of them shaped "<topic> <year>
    # shorts/viral". A "funniest soccer moments" episode starved at three clips
    # of five because the pool ran out — the owner's instruction is "do not
    # limit its searching capabilities", and the honest way to widen a pool is
    # more angles on the search rather than a lower bar on what gets in. The
    # relevance and synthetic gates decide what survives; this only decides what
    # gets looked at.
    #
    # The subject synonyms matter most: "soccer" and "football" are the same
    # sport and returned almost disjoint result sets.
    subject_terms = [core, relaxed]
    for word in _core_topic(topic).casefold().split():
        subject_terms.extend(_SUBJECT_SYNONYMS.get(word, ()))
    seen_terms: set[str] = set()
    subjects = [
        term
        for term in subject_terms
        if term and not (term.casefold() in seen_terms or seen_terms.add(term.casefold()))
    ]

    # The creator's own niches lead. These are the searches an actual fan would
    # type, and a query budget spent here beats the same budget spent on
    # "<name> viral shorts" — that is the difference between a Coulda Been
    # Records clip and whatever the algorithm returns for a name.
    variants: list[tuple[str, bool]] = [(term, False) for term in _creator_niches(core)]
    variants += [
        (f"{core} compilation", False),
        (f"{relaxed} funniest moments", False),
        (f"{core} {year} shorts", False),
        (f"{core} viral {year} short", False),
        (f"{relaxed} {year} viral shorts", False),
        (f"new {relaxed} creator {year}", False),
        (f"{relaxed} popular creator {year}", False),
        # Compilations are where the funny moments actually live, and the
        # heatmap is what finds the moment inside them.
        (f"{core} compilation", False),
        (f"{core} funny compilation {year}", False),
        (f"best {relaxed} fails compilation", False),
        (f"{relaxed} funniest moments", False),
        (f"{relaxed} bloopers", False),
        (f"try not to laugh {relaxed}", False),
    ]
    for term in subjects[2:6]:
        variants.append((f"funniest {term} moments", False))
        variants.append((f"{term} funny fails compilation", False))
    if extra and extra not in {core, relaxed}:
        variants.append((f"{relaxed} {extra} {year}", False))
    variants.extend(
        [
            (f"{relaxed} vlog {year}", False),
            (f"{relaxed} challenge {year}", False),
            (f"{relaxed} {prior_year} viral shorts", False),
            (f"{relaxed} recent viral clip", True),
        ]
    )
    # Evergreen angles, because the year-anchored ones return the junk.
    #
    # Ten of the sixteen queries this built were pinned to a hardcoded
    # `now.year`. On the two slots that failed 2026-08-09 that is exactly what
    # filled the pool with spam: of 188 candidates rejected purely on the
    # popularity gates, 175 had under 10,000 followers and 122 had under 1,000
    # views — chaff from tiny channels chasing a current-year keyword. Only 13
    # were anywhere near the follower bar, so the gates were right and the
    # QUERIES were wrong.
    #
    # Meanwhile the evergreen shapes — "<name> funniest moments", "<name>
    # compilation", "try not to laugh <name>" — are the ones that surface the
    # real archives, and they were a minority. MAX_DISCOVERY_QUERIES is 26 and
    # only 16 slots were being used, so this widens the pool with better
    # candidates rather than lowering any bar. As the note above says: this
    # only decides what gets looked at; the gates still decide what survives.
    variants.extend(
        [
            (f"{core}", False),
            (f"{relaxed} funny moments compilation", False),
            (f"{relaxed} best moments", False),
            (f"{relaxed} funniest clips", False),
            (f"{relaxed} hilarious moments", False),
            (f"{relaxed} funny stream highlights", False),
            (f"{relaxed} {prior_year} funniest moments", False),
            (f"{relaxed} {prior_year - 1} funny compilation", False),
            (f"{relaxed} try not to laugh compilation", False),
            (f"{relaxed} funny reaction compilation", False),
        ]
    )

    queries: list[tuple[str, bool]] = []
    seen: set[str] = set()
    for query, newest_first in variants:
        normalized = " ".join(query.split())
        key = normalized.casefold()
        if key in seen:
            continue
        seen.add(key)
        queries.append((normalized, newest_first))
        if len(queries) >= MAX_DISCOVERY_QUERIES:
            break
    return queries


def _merge_candidate_batches(
    batches: list[list[dict]],
    limit: int,
    *,
    lead: Sequence[dict] = (),
    lead_share: int = 0,
) -> list[dict]:
    """Round-robin unique search results so one query cannot consume the cap.

    ``lead`` is the creator's own-channel supply, and it gets ``lead_share``
    slots off the top rather than a place in the rotation. As one batch among
    thirty-three it would have contributed two candidates to a pool of
    seventy-two — the arithmetic of the rotation, not a decision anyone made,
    and it would have left the pool as keyword-search re-uploads all over
    again. Whatever the lead does not use is handed straight back to the
    rotation below, so a creator with a thin or missing channel loses nothing.
    """
    bounded_limit = max(0, min(int(limit), MAX_DISCOVERY_CANDIDATES))
    candidates: list[dict] = []
    seen_ids: set[str] = set()
    seen_urls: set[str] = set()

    def _take(candidate: dict) -> bool:
        """Accept one candidate unless it is already in the pool."""
        candidate_id = str(candidate.get("id") or "")
        url = str(candidate.get("url") or "")
        if not url:
            return False
        if (candidate_id and candidate_id in seen_ids) or url in seen_urls:
            return False
        if candidate_id:
            seen_ids.add(candidate_id)
        seen_urls.add(url)
        candidates.append(candidate)
        return True

    reserved = max(0, min(int(lead_share), bounded_limit))
    for candidate in lead:
        if len(candidates) >= reserved:
            break
        _take(candidate)

    max_batch = max((len(batch) for batch in batches), default=0)
    for position in range(max_batch):
        for batch in batches:
            if position >= len(batch):
                continue
            _take(batch[position])
            if len(candidates) >= bounded_limit:
                return candidates
    return candidates


def _score(candidate: dict) -> int:
    score = 0
    # The creator's own upload outranks anything a keyword search returned, and
    # it has to be said here or the sort below quietly undoes the lane that
    # fetched it: a creator posts 20-40 minute videos, the length penalty costs
    # them 3, and a 45-second re-upload gains 4 — so the best candidates in the
    # pool would be probed last, or not at all once the pool fills. Length is
    # not a real objection to them either; the editor cuts its own segment out
    # of a long source and does that on every episode already.
    own_channel = bool(candidate.get("own_channel"))
    if own_channel:
        # Decisive on purpose: the best a keyword candidate can score is 6, so
        # anything less than 7 here leaves the creator's own uploads behind a
        # stranger's Short and the lane above buys nothing.
        score += 8
    duration = candidate.get("duration")
    # Length is only an objection to a candidate we cannot cut down, and the
    # editor already cuts its own segment out of a long source. Applying it to
    # the subject's own channel penalizes exactly the videos we came for.
    if duration is not None and not own_channel:
        if duration <= 60:
            score += 4
        elif duration <= 180:
            score += 2
        elif duration > 420:
            score -= 3
    title = (candidate.get("title") or "").lower()
    score += min(2, sum(1 for word in _SIGNAL_WORDS if word in title))
    if any(word in title for word in _COMPILATION_WORDS):
        score -= 2
    return score


def _rejection(
    candidate: dict, reasons: list[str], *, position: int | None = None
) -> dict:
    rejection = {
        "url": _safe_url(candidate.get("url")) or "",
        "title": _safe_text(candidate.get("title"), limit=500),
        "reasons": reasons,
    }
    if position is not None:
        rejection["manifest_position"] = position
    return rejection


def _write_results(
    project_dir: Path, records: list[dict], rejections: list[dict]
) -> None:
    _atomic_write_json(project_dir / "clips.json", records)
    _atomic_write_json(project_dir / "source_rejections.json", rejections)
    log(
        f"wrote clips.json with {len(records)} clip(s) and "
        f"source_rejections.json with {len(rejections)} rejection(s)"
    )


def _atomic_write_json(path: Path, payload: Any) -> None:
    """Commit one JSON artifact atomically and durably within its directory."""
    path.parent.mkdir(parents=True, exist_ok=True)
    descriptor = -1
    temporary: Path | None = None
    try:
        descriptor, temporary_name = tempfile.mkstemp(
            prefix=f".{path.name}.",
            suffix=".tmp",
            dir=path.parent,
        )
        temporary = Path(temporary_name)
        with os.fdopen(descriptor, "w", encoding="utf-8", closefd=True) as stream:
            descriptor = -1
            json.dump(payload, stream, indent=2)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
        temporary = None
        directory_descriptor = os.open(path.parent, os.O_RDONLY)
        try:
            os.fsync(directory_descriptor)
        finally:
            os.close(directory_descriptor)
    except (OSError, TypeError, ValueError) as exc:
        raise SourceHistoryError(
            f"cannot atomically persist source history: {path}"
        ) from exc
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def _reserve_source(
    project_dir: Path,
    records: list[dict],
    rejections: list[dict],
    normalized: dict,
) -> None:
    """Persist eligibility before media I/O so a crash cannot enable reuse."""
    reservation = {
        "id": normalized.get("id"),
        "url": normalized.get("url"),
        "title": normalized.get("title"),
        "channel": normalized.get("channel"),
        "channel_id": normalized.get("channel_id"),
        "source_state": "reserved",
    }
    _atomic_write_json(project_dir / "clips.json", [*records, reservation])
    _atomic_write_json(project_dir / "source_rejections.json", rejections)


def _channel_key(record: dict) -> str:
    return str(record.get("channel_id") or record.get("channel") or "").casefold()


# Second channels a creator actually runs themselves. "Kai Cenat Live" is Kai;
# "CoryxKenshin Clips" is somebody else reuploading Cory, which is exactly the
# reupload reel MAX_CLIPS_PER_CHANNEL exists to refuse.
_FIRST_PARTY_CHANNEL_SUFFIXES = frozenset(
    {"", "live", "official", "tv", "vods", "shorts", "gaming", "plays", "2"}
)


def _is_subject_own_channel(record: dict, creator: str | None) -> bool:
    """Is this candidate posted by the creator the episode is *about*?

    ``Funniest CoryxKenshin Moments`` is one person, and the richest legal-ish
    supply of that person is their own channel — so the per-channel cap, written
    to stop an episode becoming one fan channel's reupload reel, was capping the
    subject themselves at two clips. On 2026-08-10 slot #5 sourced 2/5 with
    eleven further CoryxKenshin uploads rejected on that rule alone and staged
    nothing; the slot was four hours late by the time anyone read the log.

    Narrow on purpose, and it mirrors the ``licensed_single_source`` carve-out
    the manifest path already has: the channel's own name must *be* the
    creator's, optionally plus a first-party suffix. A fan compilation channel
    ("… Clips", "… Fan Edits", "Best of …") does not match and stays capped.
    """

    if not creator:
        return False
    subject = re.sub(r"[^a-z0-9]", "", str(creator).casefold())
    if len(subject) < 3:
        return False
    channel = re.sub(r"[^a-z0-9 ]", "", str(record.get("channel") or "").casefold())
    channel = re.sub(r"\s+", " ", channel).strip()
    if not channel:
        return False
    flattened = channel.replace(" ", "")
    if not flattened.startswith(subject):
        return False
    remainder = flattened[len(subject) :]
    return remainder in _FIRST_PARTY_CHANNEL_SUFFIXES


def _retention_pool_size(project_dir: Path, count: int) -> int:
    """Return the candidate pool for a new experiment, old projects unchanged."""

    try:
        project = json.loads((project_dir / "project.json").read_text())
        raw = project.get("experiment") if isinstance(project, dict) else None
        experiment = ExperimentConfig.from_mapping(raw) if isinstance(raw, dict) else None
    except (OSError, ValueError, TypeError):
        experiment = None
    if experiment is None:
        return count
    return max(count, experiment.selection_pool_size)


def _select_retention_candidates(records: list[dict], count: int) -> list[dict]:
    """Keep the clips most likely to stop a swipe before ranks are assigned."""

    return sorted(records, key=score_for_sort, reverse=True)[:count]


def _write_retention_candidates(project_dir: Path, records: list[dict]) -> None:
    """Retain the auditable pool without making unused clips publish sources."""

    _atomic_write_json(project_dir / "retention_candidates.json", records)


def source_clips(
    project_dir: Path, topic: str, count: int, query_extra: str = ""
) -> list[dict]:
    """Search and download eligible, creator-diverse clips. Writes clips.json."""
    try:
        with _exclusive_source_history():
            return _source_clips_locked(project_dir, topic, count, query_extra)
    except SourceHistoryError as exc:
        return _history_failure(project_dir, exc)


def _source_clips_locked(
    project_dir: Path,
    topic: str,
    count: int,
    query_extra: str = "",
) -> list[dict]:
    """Source clips while the cross-process history lock is held."""
    clips_dir = project_dir / "clips"
    clips_dir.mkdir(parents=True, exist_ok=True)
    measured_at = _utcnow()
    try:
        source_history = _load_source_history(project_dir)
    except SourceHistoryError as exc:
        return _history_failure(project_dir, exc)
    pool_count = _retention_pool_size(project_dir, count)
    if pool_count > count:
        log(
            f"retention experiment will source a {pool_count}-clip candidate pool "
            f"for its Top {count} ranking"
        )

    # A roster creator is researched before automatic discovery.  The brief is
    # written beside this project, so a later performance review can see *which
    # current format* an episode actually tried — not just the creator's name.
    # Do not silently fall back to broad ``<creator> funny moments`` queries:
    # that exact escape hatch is how off-brand Jynxzi footage reached a render.
    research_brief = _fresh_creator_research(
        project_dir, topic, now=measured_at
    )
    project_creator = _project_creator_name(project_dir, topic)
    if project_creator and (project_dir / "project.json").is_file() and research_brief is None:
        reason = (
            f"current creator research unavailable for {project_creator}; "
            "generic creator discovery is disabled"
        )
        log(reason)
        _write_results(project_dir, [], [_rejection({}, [reason])])
        return []

    # Queries lead with these formats, and this same list becomes an admission
    # floor below. Search ranking is a hint; a candidate must still prove it is
    # about the thing this creator's audience recognizes them for now.
    niche_terms = (
        research_queries_from_brief(research_brief)
        if research_brief is not None
        else (_cached_creator_niches(project_creator) if project_creator else _creator_niches(topic))
    )
    niche_requirements = _enforceable_creator_niches(topic, niche_terms)
    queries = _discovery_queries(
        topic,
        query_extra,
        now=measured_at,
        creator_format_terms=niche_terms if research_brief is not None else None,
        creator_name=project_creator or "",
    )
    if research_brief is not None and not queries:
        reason = "current creator research contains no usable format searches"
        _write_results(project_dir, [], [_rejection({}, [reason])])
        return []
    # Take every result each query will give.
    #
    # The accept rate after correct filtering is around one in twenty — a KSI
    # run evaluated 75 candidates and kept 4 — so asking each query for ten
    # results cannot reliably reach five clips, and the floor then refuses the
    # whole episode. Widening in ONE pass rather than retrying keeps the
    # invariant that no URL is ever probed (and judged) twice.
    per_query = MAX_SEARCH_RESULTS_PER_QUERY
    candidate_limit = min(
        MAX_DISCOVERY_CANDIDATES,
        max(count, count * SEARCH_MULTIPLIER),
    )
    # The creator's own uploads lead the pool, before a single keyword is
    # searched. This is the lane that was missing entirely: it is the only one
    # where the clip is guaranteed to be the actual creator on camera rather
    # than a re-upload account or somebody reacting to them.
    own_uploads: list[dict] = []
    if project_creator:
        own_uploads = _channel_upload_candidates(
            project_creator, MAX_DISCOVERY_CANDIDATES
        )

    batches: list[list[dict]] = []
    failed_searches: list[str] = []
    for query, newest_first in queries:
        search_label = "newest" if newest_first else "relevance"
        log(f"searching ({search_label}): {query!r}")
        batches.append(
            _search_candidates(
                query,
                per_query,
                newest_first=newest_first,
                failed_queries=failed_searches,
            )
        )
    candidates = _merge_candidate_batches(
        batches,
        candidate_limit,
        lead=own_uploads,
        lead_share=(candidate_limit * 2) // 3,
    )
    candidates.sort(key=lambda item: (-_score(item), item.get("duration") or 9999))
    log(
        f"{len(candidates)} unique discovery candidates selected from "
        f"{len(own_uploads)} own-channel uploads and {len(queries)} bounded "
        "searches (best first)"
    )
    if not candidates and failed_searches and len(failed_searches) == len(queries):
        # Every search errored and none found anything. That is not "this
        # topic has no clips" — it is YouTube refusing to answer, usually
        # because rapid slot retries (each one 15+ searches and dozens of
        # probes) tripped its rate limiting: on 2026-08-14 six consecutive
        # Kai Cenat attempts died here in under 6 seconds each, and each
        # retry deepened the throttle. Kai Cenat does not have zero clips.
        # Write the real reason where the operator will read it, instead of
        # an empty rejection file that looks like an exhausted topic.
        reason = (
            "discovery unavailable: all "
            f"{len(queries)} searches errored (YouTube throttled or "
            "unreachable); this is infrastructure failure, not an exhausted "
            "topic — retrying immediately will make the throttling worse"
        )
        log(f"ERROR: {reason}")
        _write_results(project_dir, [], [_rejection({}, [reason])])
        return []

    records: list[dict] = []
    rejections: list[dict] = []
    seen_channels: list[str] = []
    # Candidates that are provably this creator but sit outside the researched
    # formats.  They are held, not discarded — see the second pass below.
    deferred: list[tuple[dict, dict, dict]] = []

    def _admit(
        candidate: dict,
        metadata: dict,
        normalized: dict,
        research_matches: list,
        niche_evidence: list,
    ) -> None:
        """Judge one identity-verified candidate, then download and record it."""

        # Is this actually the kind of clip the episode is about? Every gate
        # above measures whether people watched something, never whether the
        # moment itself is funny. The judge still makes that creative call, and
        # the offline topic check below remains the fallback if it cannot.
        #
        # The judge is deliberately NOT told the researched formats. Passing
        # them re-erects the admission floor this file just demolished, one
        # layer down: the held-clip second pass exists so a provably-real,
        # provably-funny clip outside the brief can still fill the pool, but a
        # judge instructed to "reject a generic clip that does not clearly
        # match" those formats rejects every held clip on arrival — 299
        # "judged off-brief" kills across four Kai Cenat runs on 2026-08-14,
        # whose brief named exactly one format. Format preference is already
        # enforced where it belongs: format-matching clips are admitted first,
        # off-format clips are held, and identity has its own floor
        # (subject_is_identifiable). The judge's job is subject + humour +
        # real footage, which its soul already states.
        keep, why = judge_clip(metadata, topic)
        if not keep:
            reason = f"judged off-brief: {why}"
            rejections.append(_rejection(candidate, [reason]))
            log(f"rejected {candidate['url']}: {reason}")
            return
        if not judge_decided(why) and not matches_topic(metadata, topic):
            # A fresh, evidence-backed creator format has already admitted
            # this exact title.  During a bounded judge outage, that is more
            # specific than the old generic ``funny`` keyword heuristic.  The
            # downstream fallback is still restricted to the source's own
            # rewatch peak and disables punch effects, so this cannot turn a
            # broad reaction or random loud moment into a ranked joke.
            if research_brief is None or not research_matches:
                reason = "off topic: not a funny moment about this subject"
                rejections.append(_rejection(candidate, [reason]))
                log(f"rejected {candidate['url']}: {reason}")
                return
            log(
                "judge unavailable; accepting current creator-format evidence "
                "for a rewatch-only fallback"
            )

        channel_key = _channel_key(normalized)
        subject_own_channel = _is_subject_own_channel(normalized, project_creator)
        if (
            not ALLOW_CHANNEL_REUSE
            and not subject_own_channel
            and seen_channels.count(channel_key) >= MAX_CLIPS_PER_CHANNEL
        ):
            reason = f"creator/channel already selected: {normalized['channel_id']}"
            rejections.append(_rejection(candidate, [reason]))
            log(f"rejected {candidate['url']}: {reason}")
            return

        source_history.add(normalized, origin="current episode")
        _reserve_source(project_dir, records, rejections, normalized)
        log(
            f"downloading [{len(records) + 1}/{pool_count}]: "
            f"{normalized['title'][:60]!r}"
        )
        record = _download_with_retry(
            candidate["url"],
            clips_dir,
            len(records) + 1,
            metadata=metadata,
            now=measured_at,
            topic=topic,
            allow_heatmap_fallback=bool(
                research_brief is not None and research_matches
            ),
        )
        if record is None:
            reason = "download failed after metadata eligibility passed"
            rejections.append(_rejection(candidate, [reason]))
            log(f"  -> skipped: {reason}")
            _write_results(project_dir, records, rejections)
            return
        # The CUT's length, not its source's. `duration` is the source
        # video, so a 15s clip from an 82-minute compilation recorded
        # 4945 — and the engagement reviewer held a good episode over it.
        clipped = _probe_media_seconds(clips_dir / str(record.get("file") or ""))
        if clipped is not None:
            record["clip_seconds"] = clipped
        if niche_evidence:
            record["creator_niche_evidence"] = niche_evidence
        if research_brief is not None:
            record["creator_research"] = {
                **source_research_provenance(research_brief),
                "matched_formats": research_matches,
            }
        attach_retention_score(record, topic)
        records.append(record)
        _write_results(project_dir, records, rejections)
        seen_channels.append(channel_key)

    for candidate in candidates:
        if len(records) >= pool_count:
            break
        duplicate_reasons = source_history.duplicate_reasons(candidate)
        if duplicate_reasons:
            rejections.append(_rejection(candidate, duplicate_reasons))
            log(f"rejected {candidate['url']}: {'; '.join(duplicate_reasons)}")
            continue
        metadata, probe_error = _probe_metadata(candidate["url"])
        if metadata is None:
            rejections.append(
                _rejection(candidate, [probe_error or "metadata probe failed"])
            )
            log(
                f"rejected {candidate['url']}: {probe_error or 'metadata probe failed'}"
            )
            continue
        normalized, reasons = _metadata_record(
            metadata,
            candidate["url"],
            now=measured_at,
            max_source_seconds=(
                MAX_CURATED_SOURCE_SECONDS
                if "segment_start" in candidate
                else MAX_SOURCE_SECONDS
            ),
            from_subject_channel=bool(candidate.get("own_channel_verified")),
        )
        if normalized is None:
            rejections.append(_rejection(candidate, reasons))
            log(f"rejected {candidate['url']}: {'; '.join(reasons)}")
            continue
        duplicate_reasons = source_history.duplicate_reasons(normalized)
        if duplicate_reasons:
            rejections.append(_rejection(candidate, duplicate_reasons))
            log(f"rejected {candidate['url']}: {'; '.join(duplicate_reasons)}")
            continue
        # Identity is a floor, relevance is the judge's call. A one-word
        # creator name that is also a common noun reads to the judge as the
        # noun — "Funniest Sketch Moments" came back as SNL and Key & Peele —
        # so the name has to appear somewhere, whatever the judge concluded.
        if not subject_is_identifiable(metadata, topic):
            reason = "off topic: the subject of this clip is not the creator"
            rejections.append(_rejection(candidate, [reason]))
            log(f"rejected {candidate['url']}: {reason}")
            continue
        research_matches = (
            research_matching_formats(metadata, research_brief)
            if research_brief is not None
            else []
        )
        niche_evidence = (
            [str(item.get("query") or item.get("name") or "") for item in research_matches]
            if research_brief is not None
            else creator_niche_evidence(metadata, topic, niches=niche_requirements)
        )
        if research_brief is not None and not research_matches:
            # HELD, not rejected.
            #
            # This was a hard admission floor, and it is what starved the
            # channel: identity has already been proven directly above, so the
            # only claim left is "this clip is not one of the three or four
            # series the brief happened to name".  For a creator with hundreds
            # of uploads that rejects almost everything real — a Sketch run on
            # 2026-08-13 probed 101 candidates and admitted zero, 17 of them
            # killed by this line alone while being genuinely Sketch.
            #
            # The brief is a good PREFERENCE and a bad floor.  Format-matching
            # clips still go first and still get the heatmap fallback; these
            # only get looked at if the pool cannot be filled without them, so
            # the judge-cost bound that motivated the floor is preserved.
            deferred.append((candidate, metadata, normalized))
            log(
                f"held {candidate['url']}: outside the researched formats; "
                "reconsidered only if the pool cannot be filled from them"
            )
            continue
        if research_brief is None and niche_requirements and not niche_evidence:
            reason = (
                "off creator niche: metadata does not show one of "
                + ", ".join(niche_requirements)
            )
            rejections.append(_rejection(candidate, [reason]))
            log(f"rejected {candidate['url']}: {reason}")
            continue

        _admit(candidate, metadata, normalized, research_matches, niche_evidence)

    # Second pass: the researched formats did not fill the pool, so fall back
    # to clips that are provably this creator but outside those formats. An
    # episode of real clips beats a slot that publishes nothing at all.
    if deferred and len(records) < pool_count:
        log(
            f"{len(records)}/{pool_count} from researched formats; "
            f"reconsidering {len(deferred)} held clips by the same creator"
        )
        for index, (candidate, metadata, normalized) in enumerate(deferred):
            if len(records) >= pool_count:
                # Keep the diagnostics honest about what was never looked at.
                for spare, _, _ in deferred[index:]:
                    rejections.append(
                        _rejection(
                            spare,
                            [
                                "held outside the researched formats; "
                                "pool filled before it was needed"
                            ],
                        )
                    )
                break
            _admit(candidate, metadata, normalized, [], [])
    elif deferred:
        for spare, _, _ in deferred:
            rejections.append(
                _rejection(
                    spare,
                    [
                        "held outside the researched formats; "
                        "pool filled before it was needed"
                    ],
                )
            )

    if len(records) < count:
        log(
            f"only sourced {len(records)}/{count} usable clips; an episode needs "
            f"all {count}, so nothing is staged"
        )
        _write_results(project_dir, [], rejections)
        return []
    selected = _select_retention_candidates(records, count) if pool_count > count else records
    if pool_count > count and len(records) > count:
        _write_retention_candidates(project_dir, records)
        log(
            "retention selection kept: "
            + ", ".join(
                f"{record.get('file', 'clip')}={score_for_sort(record)[0]:.1f}"
                for record in selected
            )
        )
    _write_results(project_dir, selected, rejections)
    return selected


def _load_manifest(path: Path) -> list[dict]:
    try:
        payload = json.loads(path.read_text())
    except OSError as exc:
        raise ValueError(f"cannot read source manifest: {exc}") from exc
    except json.JSONDecodeError as exc:
        raise ValueError(f"source manifest is not valid JSON: {exc}") from exc
    if isinstance(payload, dict):
        payload = payload.get("candidates")
    if not isinstance(payload, list):
        raise TypeError(
            "source manifest must be a JSON list or an object with candidates"
        )
    return payload


def _manifest_candidate(value: Any, position: int) -> tuple[dict | None, list[str]]:
    """Allowlist and validate manifest fields; never interpret free-form text."""
    if not isinstance(value, dict):
        return None, ["candidate must be a JSON object"]
    candidate = {
        "url": _safe_url(value.get("url")) or "",
        "label": _safe_text(value.get("label"), limit=120),
        "curation_reason": _safe_text(value.get("curation_reason"), limit=1000),
    }
    reasons: list[str] = []
    if not candidate["url"]:
        reasons.append("missing or unsafe HTTP(S) source URL")
    if not candidate["label"]:
        reasons.append("missing label")
    if not candidate["curation_reason"]:
        reasons.append("missing curation_reason")

    humor_score = _metric_float(value.get("humor_score"))
    if humor_score is None:
        reasons.append("missing or invalid humor_score")
    elif humor_score < 7:
        reasons.append(f"humor_score {humor_score:g} is below 7")
    candidate["humor_score"] = humor_score

    rights_status = value.get("rights_status")
    if rights_status not in _ALLOWED_RIGHTS_STATUSES:
        reasons.append(
            "rights_status must be one of "
            + ", ".join(sorted(_ALLOWED_RIGHTS_STATUSES))
        )
    candidate["rights_status"] = rights_status if isinstance(rights_status, str) else ""

    for key in ("segment_start", "peak_seconds"):
        if key not in value:
            continue
        timing = _metric_float(value.get(key))
        if timing is None or timing < 0:
            reasons.append(f"{key} must be a non-negative number")
        else:
            candidate[key] = timing

    segment_start = candidate.get("segment_start")
    peak_seconds = candidate.get("peak_seconds")
    if (
        segment_start is not None
        and peak_seconds is not None
        and not (segment_start <= peak_seconds <= segment_start + MAX_SEGMENT_SECONDS)
    ):
        reasons.append("peak_seconds must fall within the curated segment window")

    candidate["manifest_position"] = position
    # Extra keys (including anything posing as a prompt or instruction) are
    # deliberately ignored.  Curation text is retained as untrusted provenance,
    # never executed or forwarded as model instructions.
    return (None, reasons) if reasons else (candidate, [])


def _rights_claim_reasons(rights_status: str, normalized: dict) -> list[str]:
    """Reject a manifest's rights claim that the source metadata contradicts.

    Returns an empty list for every claim this function cannot check, so a
    manifest resting on a signed licence or a DM from the creator is unaffected
    — the point is narrow: a "creative_commons" claim is verifiable, therefore
    it gets verified.
    """
    if rights_status != "creative_commons":
        return []
    from .rights import verified_licence

    licence = verified_licence({"license": normalized.get("license")})
    if licence is None:
        reported = normalized.get("license") or "unknown"
        return [
            "manifest claims creative_commons but the platform reports "
            f"licence {reported!r}; a CC claim must be readable off the source"
        ]
    return []


def source_clips_from_manifest(
    project_dir: Path, manifest_path: Path, count: int
) -> list[dict]:
    """Download ordered, human-curated manifest candidates after safeguards."""
    try:
        with _exclusive_source_history():
            return _source_clips_from_manifest_locked(project_dir, manifest_path, count)
    except SourceHistoryError as exc:
        return _history_failure(project_dir, exc)


def _source_clips_from_manifest_locked(
    project_dir: Path, manifest_path: Path, count: int
) -> list[dict]:
    """Source reviewed clips while the cross-process history lock is held."""
    clips_dir = project_dir / "clips"
    clips_dir.mkdir(parents=True, exist_ok=True)
    measured_at = _utcnow()
    raw_candidates = _load_manifest(Path(manifest_path))
    try:
        project_payload = json.loads((project_dir / "project.json").read_text())
    except (OSError, ValueError):
        project_payload = {}
    topic = str(project_payload.get("topic") or "") if isinstance(project_payload, dict) else ""
    # A reviewed manifest remains a manual override lane, so a temporary
    # research outage does not invalidate human curation. When fresh research
    # exists, however, its current-format evidence is still recorded and used
    # as the strongest matching signal.
    research_brief = (
        _fresh_creator_research(project_dir, topic, now=measured_at)
        if topic
        else None
    )
    project_creator = _project_creator_name(project_dir, topic) if topic else None
    niche_terms = (
        research_queries_from_brief(research_brief)
        if research_brief is not None
        else (_cached_creator_niches(project_creator) if project_creator else (_creator_niches(topic) if topic else []))
    )
    niche_requirements = _enforceable_creator_niches(topic, niche_terms)
    pool_count = _retention_pool_size(project_dir, count)
    try:
        source_history = _load_source_history(project_dir)
    except SourceHistoryError as exc:
        return _history_failure(project_dir, exc)

    records: list[dict] = []
    rejections: list[dict] = []
    seen_channels: list[str] = []
    for position, raw_candidate in enumerate(raw_candidates, start=1):
        if len(records) >= pool_count:
            break
        candidate, manifest_reasons = _manifest_candidate(raw_candidate, position)
        if candidate is None:
            rejection_candidate = (
                raw_candidate if isinstance(raw_candidate, dict) else {}
            )
            rejections.append(
                _rejection(rejection_candidate, manifest_reasons, position=position)
            )
            log(
                f"manifest candidate {position} rejected: {'; '.join(manifest_reasons)}"
            )
            continue

        duplicate_reasons = source_history.duplicate_reasons(candidate)
        if duplicate_reasons:
            rejections.append(
                _rejection(candidate, duplicate_reasons, position=position)
            )
            log(
                f"manifest candidate {position} rejected: "
                f"{'; '.join(duplicate_reasons)}"
            )
            continue
        metadata, probe_error = _probe_metadata(candidate["url"])
        if metadata is None:
            reasons = [probe_error or "metadata probe failed"]
            rejections.append(_rejection(candidate, reasons, position=position))
            log(f"manifest candidate {position} rejected: {reasons[0]}")
            continue
        normalized, reasons = _metadata_record(
            metadata,
            candidate["url"],
            now=measured_at,
            max_source_seconds=(
                MAX_CURATED_SOURCE_SECONDS
                if "segment_start" in candidate
                else MAX_SOURCE_SECONDS
            ),
        )
        if normalized is None:
            rejections.append(_rejection(candidate, reasons, position=position))
            log(f"manifest candidate {position} rejected: {'; '.join(reasons)}")
            continue

        # A reviewed manifest may name the specific bit in its label or
        # curation reason even where a platform title is opaque.  Include that
        # human-authored provenance as searchable evidence rather than breaking
        # the manual lane or treating it as executable instruction.
        niche_metadata = dict(metadata)
        niche_metadata["description"] = " ".join(
            str(part or "")
            for part in (
                metadata.get("description"),
                candidate.get("label"),
                candidate.get("curation_reason"),
            )
        )
        research_matches = (
            research_matching_formats(niche_metadata, research_brief)
            if research_brief is not None
            else []
        )
        niche_evidence = (
            [str(item.get("query") or item.get("name") or "") for item in research_matches]
            if research_brief is not None
            else creator_niche_evidence(
                niche_metadata, topic, niches=niche_requirements
            )
        )
        if research_brief is not None and not research_matches:
            reason = (
                "off current creator research: reviewed metadata does not show one of "
                + ", ".join(research_queries_from_brief(research_brief))
            )
            rejections.append(_rejection(candidate, [reason], position=position))
            log(f"manifest candidate {position} rejected: {reason}")
            continue
        if research_brief is None and niche_requirements and not niche_evidence:
            reason = (
                "off creator niche: metadata does not show one of "
                + ", ".join(niche_requirements)
            )
            rejections.append(_rejection(candidate, [reason], position=position))
            log(f"manifest candidate {position} rejected: {reason}")
            continue

        # A rights claim in a manifest is checked against the video, not taken.
        #
        # Until now `rights_status` was whatever the file said. `_manifest_
        # candidate` validated that the word was spelled like one of the four
        # allowed ones and nothing compared it to reality, so "creative_commons"
        # beside an all-rights-reserved rip was accepted and became a publish.
        # That is the single cheapest way for this pipeline to earn a strike,
        # and it does not require anyone to act in bad faith — a stale manifest
        # whose source changed its licence does it by itself.
        #
        # Only the machine-checkable claim is checked here. "licensed" and
        # "creator_permission" rest on paperwork this process cannot see and are
        # left to the human who wrote them down; "creative_commons" is readable
        # off the platform, so it is read.
        rights_reasons = _rights_claim_reasons(candidate["rights_status"], normalized)
        if rights_reasons:
            rejections.append(_rejection(candidate, rights_reasons, position=position))
            log(f"manifest candidate {position} rejected: {'; '.join(rights_reasons)}")
            continue

        duplicate_reasons = source_history.duplicate_reasons(normalized)
        if duplicate_reasons:
            rejections.append(
                _rejection(candidate, duplicate_reasons, position=position)
            )
            log(
                f"manifest candidate {position} rejected: "
                f"{'; '.join(duplicate_reasons)}"
            )
            continue
        channel_key = _channel_key(normalized)
        # The per-channel cap exists to stop an episode becoming "one channel's
        # reupload reel" (see MAX_CLIPS_PER_CHANNEL in config). A licensed
        # first-party episode is the opposite of the thing it was written to
        # catch: when the clips are CC-BY straight off the subject's own
        # channel, that single channel IS the rights clearance, and capping it
        # at two would mean the only sourcing lane that actually clears rights
        # can never fill a five-clip episode.
        #
        # Narrow on purpose. It rides on `_rights_claim_reasons` above having
        # already re-read the licence off the video, so an unlicensed reupload
        # reel cannot reach this branch by simply claiming to be one.
        licensed_single_source = candidate["rights_status"] == "creative_commons"
        if (
            not ALLOW_CHANNEL_REUSE
            and not licensed_single_source
            and seen_channels.count(channel_key) >= MAX_CLIPS_PER_CHANNEL
        ):
            reason = f"creator/channel already selected: {normalized['channel_id']}"
            rejections.append(_rejection(candidate, [reason], position=position))
            log(f"manifest candidate {position} rejected: {reason}")
            continue

        source_history.add(normalized, origin="current episode")
        _reserve_source(project_dir, records, rejections, normalized)
        record = _download_with_retry(
            candidate["url"],
            clips_dir,
            len(records) + 1,
            metadata=metadata,
            now=measured_at,
            # No topic, deliberately: a manifest's segment_start is a human's
            # choice and outranks the judge, same as it outranks the heatmap.
            section_start=candidate.get("segment_start"),
        )
        if record is None:
            reason = "download failed after metadata eligibility passed"
            rejections.append(_rejection(candidate, [reason], position=position))
            log(f"manifest candidate {position} skipped: {reason}")
            _write_results(project_dir, records, rejections)
            continue

        record.update(
            {
                "label": candidate["label"],
                "humor_score": candidate["humor_score"],
                "curation_reason": candidate["curation_reason"],
                "rights_status": candidate["rights_status"],
                "private_review_only": candidate["rights_status"]
                == "private_review_only",
                "publishable": candidate["rights_status"] != "private_review_only",
                "manifest_position": position,
                "manifest_text_trusted": False,
            }
        )
        if "segment_start" in candidate:
            original_start = candidate["segment_start"]
            record["source_segment_start"] = original_start
            record["segment_start"] = 0.0
            record["excerpt_duration"] = MAX_SEGMENT_SECONDS
            if "peak_seconds" in candidate:
                record["source_peak_seconds"] = candidate["peak_seconds"]
                record["peak_seconds"] = candidate["peak_seconds"] - original_start
        elif "peak_seconds" in candidate:
            record["peak_seconds"] = candidate["peak_seconds"]
        # How long the CUT is, not how long its source was.
        #
        # `duration` is the source video's length, so a 15-second clip taken
        # from an hour-long compilation recorded 4137. The engagement reviewer
        # reads these numbers and held a perfectly reasonable 45-second episode
        # for having a "4137-second clip". Probe the file that actually exists.
        clipped = _probe_media_seconds(clips_dir / str(record.get("file") or ""))
        if clipped is not None:
            record["clip_seconds"] = clipped
        if niche_evidence:
            record["creator_niche_evidence"] = niche_evidence
        if research_brief is not None:
            record["creator_research"] = {
                **source_research_provenance(research_brief),
                "matched_formats": research_matches,
            }
        attach_retention_score(record, topic)
        records.append(record)
        _write_results(project_dir, records, rejections)
        seen_channels.append(channel_key)

    if len(records) < count:
        log(f"WARNING: only sourced {len(records)}/{count} manifest clips")
        _write_results(project_dir, records, rejections)
        return records
    selected = _select_retention_candidates(records, count) if pool_count > count else records
    if pool_count > count and len(records) > count:
        _write_retention_candidates(project_dir, records)
        log(
            "retention-selected reviewed candidates: "
            + ", ".join(
                f"{record.get('file', 'clip')}={score_for_sort(record)[0]:.1f}"
                for record in selected
            )
        )
    _write_results(project_dir, selected, rejections)
    return selected
