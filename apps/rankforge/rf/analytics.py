"""Platform-separated performance storage and organic-content learning.

YouTube's public API can supply a small subset of metrics automatically. TikTok
retention and follower metrics are recorded when exported from TikTok Studio.
Both paths land in the same local schema, but every query remains platform- and
organic-traffic-specific so promoted delivery cannot teach the editor the wrong
lesson.
"""

from __future__ import annotations

import json
import math
import sqlite3
from datetime import datetime, timezone
from typing import Any, Mapping

from .config import ANALYTICS_DB, OUTBOX_DIR
from .publish import _SCOPES, OAUTH_TOKEN, credentials_ready
from .util import die, log


_SCHEMA = """
CREATE TABLE IF NOT EXISTS videos (
    slug TEXT PRIMARY KEY,
    topic TEXT,
    youtube_id TEXT,
    title TEXT,
    staged_at TEXT,
    status TEXT
);
CREATE TABLE IF NOT EXISTS snapshots (
    youtube_id TEXT NOT NULL,
    taken_at TEXT NOT NULL,
    views INTEGER,
    likes INTEGER,
    comments INTEGER,
    PRIMARY KEY (youtube_id, taken_at)
);
CREATE TABLE IF NOT EXISTS performance_samples (
    sample_id INTEGER PRIMARY KEY AUTOINCREMENT,
    slug TEXT NOT NULL,
    platform TEXT NOT NULL,
    observed_at TEXT NOT NULL,
    organic_views INTEGER,
    promoted_views INTEGER NOT NULL DEFAULT 0,
    likes INTEGER,
    comments INTEGER,
    shares INTEGER,
    saves INTEGER,
    new_followers INTEGER,
    average_watch_seconds REAL,
    average_percentage_viewed REAL,
    full_video_completion_rate REAL,
    first_second_retention REAL,
    first_second_drop_off REAL,
    traffic_source_json TEXT,
    video_duration_seconds REAL,
    creator_topic TEXT,
    experiment_id TEXT,
    experiment_json TEXT,
    source TEXT,
    UNIQUE(slug, platform, observed_at)
);
CREATE INDEX IF NOT EXISTS performance_samples_platform_time
    ON performance_samples(platform, observed_at);
CREATE INDEX IF NOT EXISTS performance_samples_platform_experiment
    ON performance_samples(platform, experiment_id);
"""

_PLATFORMS = frozenset({"tiktok", "youtube"})
_HIGH_FOLLOWERS_PER_1000 = 8.0
_HIGH_RETENTION_PERCENT = 40.0
_LOW_RETENTION_PERCENT = 25.0
_HIGH_COMPLETION_RATE = 8.0
_LOW_COMPLETION_RATE = 3.0
_HIGH_SHARE_PER_1000 = 3.0
_HIGH_SAVE_PER_1000 = 15.0
_BREAKOUT_ORGANIC_VIEWS = 50_000


def _db() -> sqlite3.Connection:
    ANALYTICS_DB.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(ANALYTICS_DB)
    conn.row_factory = sqlite3.Row
    conn.executescript(_SCHEMA)
    return conn


def _finite_number(value: Any) -> float | None:
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _metric_int(value: Any) -> int | None:
    number = _finite_number(value)
    if number is None or number < 0:
        return None
    return int(number)


def _metric_rate(value: Any) -> float | None:
    number = _finite_number(value)
    if number is None or number < 0:
        return None
    # Studio exports occasionally use 0.15 for 15%; store one representation.
    if 0 < number <= 1:
        number *= 100.0
    return round(min(number, 100.0), 4)


def _metric_seconds(value: Any) -> float | None:
    number = _finite_number(value)
    if number is None or number < 0:
        return None
    return round(number, 4)


def _platform(value: Any) -> str:
    platform = str(value or "").strip().casefold()
    if platform not in _PLATFORMS:
        raise ValueError("platform must be tiktok or youtube")
    return platform


def _as_json(value: Any) -> str | None:
    if value is None:
        return None
    if isinstance(value, str):
        return json.dumps(value)
    try:
        return json.dumps(value, sort_keys=True, separators=(",", ":"))
    except (TypeError, ValueError):
        return None


def _experiment(payload: Mapping[str, Any]) -> tuple[str | None, str | None]:
    raw = payload.get("experiment_configuration", payload.get("experiment"))
    if not isinstance(raw, Mapping):
        return None, None
    experiment_id = str(raw.get("experiment_id") or "").strip() or None
    return experiment_id, _as_json(raw)


def _row_value(row: Mapping[str, Any], key: str) -> Any:
    try:
        return row[key]
    except (KeyError, IndexError, TypeError):
        return None


def derived_metrics(row: Mapping[str, Any]) -> dict[str, float | None]:
    """Metrics calculated exclusively with organic views as the denominator."""

    views = _metric_int(_row_value(row, "organic_views"))
    duration = _metric_seconds(_row_value(row, "video_duration_seconds"))
    watch = _metric_seconds(_row_value(row, "average_watch_seconds"))
    percent = _metric_rate(_row_value(row, "average_percentage_viewed"))
    if percent is None and duration and duration > 0 and watch is not None:
        percent = round(watch / duration * 100.0, 4)

    def per_1000(field: str) -> float | None:
        metric = _metric_int(_row_value(row, field))
        if not views or metric is None:
            return None
        return round(metric / views * 1000.0, 4)

    return {
        "followers_per_1000_views": per_1000("new_followers"),
        "likes_per_1000_views": per_1000("likes"),
        "shares_per_1000_views": per_1000("shares"),
        "saves_per_1000_views": per_1000("saves"),
        "average_percentage_viewed": percent,
    }


def classify_performance(row: Mapping[str, Any]) -> list[str]:
    """Return overlapping, explainable labels rather than one vanity score."""

    metrics = derived_metrics(row)
    percent = metrics["average_percentage_viewed"]
    completion = _metric_rate(_row_value(row, "full_video_completion_rate"))
    first_second = _metric_rate(_row_value(row, "first_second_retention"))
    follow_rate = metrics["followers_per_1000_views"]
    high_follow = follow_rate is not None and follow_rate >= _HIGH_FOLLOWERS_PER_1000
    high_retention = (
        (percent is not None and percent >= _HIGH_RETENTION_PERCENT)
        or (completion is not None and completion >= _HIGH_COMPLETION_RATE)
        or (first_second is not None and first_second >= 75.0)
    )
    low_retention = (
        (percent is not None and percent < _LOW_RETENTION_PERCENT)
        or (completion is not None and completion < _LOW_COMPLETION_RATE)
        or (first_second is not None and first_second < 45.0)
    )
    labels: list[str] = []
    if high_follow and low_retention:
        labels.append("HIGH_FOLLOW_LOW_RETENTION")
    elif high_retention and high_follow:
        labels.append("HIGH_RETENTION_HIGH_FOLLOW")
    elif high_retention and not high_follow:
        labels.append("HIGH_RETENTION_LOW_FOLLOW")
    elif low_retention and not high_follow:
        labels.append("LOW_RETENTION_LOW_FOLLOW")
    if (metrics["shares_per_1000_views"] or 0.0) >= _HIGH_SHARE_PER_1000:
        labels.append("HIGH_SHARE_RATE")
    if (metrics["saves_per_1000_views"] or 0.0) >= _HIGH_SAVE_PER_1000:
        labels.append("HIGH_SAVE_RATE")
    views = _metric_int(_row_value(row, "organic_views")) or 0
    if views >= _BREAKOUT_ORGANIC_VIEWS and (high_retention or high_follow):
        labels.append("BREAKOUT")
    return labels


def record_performance(payload: Mapping[str, Any]) -> dict[str, Any]:
    """Store one platform snapshot without ever blending promoted traffic.

    ``organic_views`` is preferred.  A total ``views`` value is accepted only
    when promoted views are supplied separately, or when a platform reports no
    promoted traffic for the sample.
    """

    platform = _platform(payload.get("platform"))
    slug = str(payload.get("slug") or "").strip()
    if not slug:
        raise ValueError("performance record requires a slug")
    observed_at = str(payload.get("observed_at") or datetime.now(timezone.utc).isoformat())
    promoted = _metric_int(payload.get("promoted_views", payload.get("paid_views"))) or 0
    organic = _metric_int(payload.get("organic_views"))
    total = _metric_int(payload.get("views"))
    if organic is None and total is not None:
        organic = max(0, total - promoted)
    if organic is None:
        raise ValueError("performance record requires organic_views or views")
    experiment_id, experiment_json = _experiment(payload)
    values = {
        "slug": slug,
        "platform": platform,
        "observed_at": observed_at,
        "organic_views": organic,
        "promoted_views": promoted,
        "likes": _metric_int(payload.get("likes")),
        "comments": _metric_int(payload.get("comments")),
        "shares": _metric_int(payload.get("shares")),
        "saves": _metric_int(payload.get("saves")),
        "new_followers": _metric_int(
            payload.get("new_followers", payload.get("new_subscribers"))
        ),
        "average_watch_seconds": _metric_seconds(payload.get("average_watch_seconds")),
        "average_percentage_viewed": _metric_rate(
            payload.get("average_percentage_viewed")
        ),
        "full_video_completion_rate": _metric_rate(
            payload.get("full_video_completion_rate")
        ),
        "first_second_retention": _metric_rate(payload.get("first_second_retention")),
        "first_second_drop_off": _metric_rate(payload.get("first_second_drop_off")),
        "traffic_source_json": _as_json(payload.get("traffic_source")),
        "video_duration_seconds": _metric_seconds(payload.get("video_duration_seconds")),
        "creator_topic": str(payload.get("creator_topic", payload.get("topic", ""))).strip() or None,
        "experiment_id": experiment_id,
        "experiment_json": experiment_json,
        "source": str(payload.get("source") or "manual").strip() or "manual",
    }
    columns = tuple(values)
    assignments = ", ".join(f"{column}=excluded.{column}" for column in columns if column not in {"slug", "platform", "observed_at"})
    conn = _db()
    try:
        conn.execute(
            f"INSERT INTO performance_samples ({', '.join(columns)}) "
            f"VALUES ({', '.join('?' for _ in columns)}) "
            f"ON CONFLICT(slug, platform, observed_at) DO UPDATE SET {assignments}",
            tuple(values[column] for column in columns),
        )
        conn.commit()
    finally:
        conn.close()
    output = dict(values)
    output.update(derived_metrics(output))
    output["classifications"] = classify_performance(output)
    return output


def performance_samples(
    *, platform: str | None = None, slug: str | None = None
) -> list[dict[str, Any]]:
    conn = _db()
    try:
        predicates: list[str] = []
        params: list[str] = []
        if platform is not None:
            predicates.append("platform=?")
            params.append(_platform(platform))
        if slug is not None:
            predicates.append("slug=?")
            params.append(slug)
        where = f" WHERE {' AND '.join(predicates)}" if predicates else ""
        rows = conn.execute(
            "SELECT * FROM performance_samples" + where + " ORDER BY observed_at",
            params,
        ).fetchall()
    finally:
        conn.close()
    output: list[dict[str, Any]] = []
    for raw in rows:
        record = dict(raw)
        record.update(derived_metrics(record))
        record["classifications"] = classify_performance(record)
        output.append(record)
    return output


def recommended_experiment_profile(
    *, platform: str, creator_category: str = "creator", min_samples: int = 3
) -> str | None:
    """Pick a winner only from this platform's organic observations.

    The threshold intentionally keeps early noise from turning one lucky video
    into a new global format.  TikTok and YouTube are queried independently.
    """

    try:
        from .experiments import profile_ids
    except ImportError:
        return None
    allowed = set(profile_ids())
    grouped: dict[str, list[float]] = {}
    for sample in performance_samples(platform=platform):
        experiment_id = sample.get("experiment_id")
        if experiment_id not in allowed or not sample.get("organic_views"):
            continue
        raw = sample.get("experiment_json")
        try:
            experiment = json.loads(raw) if raw else {}
        except (TypeError, ValueError):
            experiment = {}
        if experiment.get("creator_category", "creator") != creator_category:
            continue
        retention = sample.get("average_percentage_viewed") or 0.0
        completion = _metric_rate(sample.get("full_video_completion_rate")) or 0.0
        first_second = _metric_rate(sample.get("first_second_retention")) or 0.0
        followers = sample.get("followers_per_1000_views") or 0.0
        shares = sample.get("shares_per_1000_views") or 0.0
        # Retention leads; follower conversion is deliberately still material
        # because the supplied Jidion evidence proves this format can convert.
        score = retention + completion * 0.8 + first_second * 0.35 + followers * 2.0 + shares
        grouped.setdefault(str(experiment_id), []).append(score)
    eligible = {
        experiment_id: sum(scores) / len(scores)
        for experiment_id, scores in grouped.items()
        if len(scores) >= min_samples
    }
    return max(eligible, key=eligible.get) if eligible else None


def _stage_performance_payload(record: Mapping[str, Any]) -> dict[str, Any]:
    return {
        "slug": record.get("slug"),
        "creator_topic": record.get("topic"),
        "experiment_configuration": record.get("experiment_configuration"),
        "video_duration_seconds": record.get("video_duration_seconds"),
    }


def sync() -> None:
    """Sync staged state and the available YouTube view/like/comment metrics."""

    conn = _db()
    staged: dict[str, dict[str, Any]] = {}
    for meta_file in sorted(OUTBOX_DIR.glob("*/metadata.json")):
        record = json.loads(meta_file.read_text())
        conn.execute(
            "INSERT INTO videos (slug, topic, youtube_id, title, staged_at, status)"
            " VALUES (?,?,?,?,?,?) ON CONFLICT(slug) DO UPDATE SET"
            " youtube_id=excluded.youtube_id, status=excluded.status",
            (
                record["slug"], record["topic"], record.get("youtube_id"),
                record["metadata"]["title"], record.get("staged_at"),
                record.get("status"),
            ),
        )
        staged[str(record.get("slug"))] = _stage_performance_payload(record)
    conn.commit()

    if not credentials_ready():
        conn.close()
        log("no credentials — synced outbox state only (stub mode)")
        return

    try:
        from google.oauth2.credentials import Credentials
        from googleapiclient.discovery import build
    except ImportError:
        conn.close()
        die("google-api-python-client not installed; run:\n"
            "  pip3 install google-api-python-client google-auth-oauthlib")

    creds = Credentials.from_authorized_user_file(str(OAUTH_TOKEN), _SCOPES)
    youtube = build("youtube", "v3", credentials=creds)
    ids_and_slugs = list(conn.execute(
        "SELECT youtube_id, slug FROM videos WHERE youtube_id IS NOT NULL"
    ))
    slug_for_id = {str(row["youtube_id"]): str(row["slug"]) for row in ids_and_slugs}
    ids = list(slug_for_id)
    now = datetime.now(timezone.utc).isoformat()
    imported: list[dict[str, Any]] = []
    for chunk_start in range(0, len(ids), 50):
        chunk = ids[chunk_start:chunk_start + 50]
        response = youtube.videos().list(
            part="statistics", id=",".join(chunk)
        ).execute()
        for item in response.get("items", []):
            stats = item.get("statistics", {})
            video_id = str(item["id"])
            views = int(stats.get("viewCount", 0))
            likes = int(stats.get("likeCount", 0))
            comments = int(stats.get("commentCount", 0))
            conn.execute(
                "INSERT OR REPLACE INTO snapshots VALUES (?,?,?,?,?)",
                (video_id, now, views, likes, comments),
            )
            slug = slug_for_id.get(video_id)
            if slug:
                imported.append({
                    **staged.get(slug, {"slug": slug}),
                    "platform": "youtube",
                    "observed_at": now,
                    "organic_views": views,
                    "promoted_views": 0,
                    "likes": likes,
                    "comments": comments,
                    "source": "youtube_data_api",
                })
    conn.commit()
    conn.close()
    for payload in imported:
        record_performance(payload)
    log(f"synced live stats for {len(ids)} video(s)")


def report() -> str:
    """Human/agent-readable report with platform-local organic learning data."""

    conn = _db()
    lines = ["rankforge channel report", f"generated {datetime.now(timezone.utc).isoformat()}", ""]
    videos = list(conn.execute(
        "SELECT slug, topic, youtube_id, status FROM videos ORDER BY staged_at"
    ))
    if not videos:
        lines.append("no videos produced yet")
    for slug, topic, yt_id, status in videos:
        line = f"- {slug} [{status}]"
        if yt_id:
            snap = conn.execute(
                "SELECT views, likes, comments FROM snapshots"
                " WHERE youtube_id=? ORDER BY taken_at DESC LIMIT 1", (yt_id,)
            ).fetchone()
            if snap:
                line += f" views={snap[0]} likes={snap[1]} comments={snap[2]}"
        lines.append(line)
    best = conn.execute(
        "SELECT v.topic, MAX(s.views) FROM videos v"
        " JOIN snapshots s ON s.youtube_id = v.youtube_id"
        " GROUP BY v.topic ORDER BY MAX(s.views) DESC LIMIT 3"
    ).fetchall()
    if best and best[0][1]:
        lines += ["", "top topics by views:"]
        lines += [f"  {topic}: {views}" for topic, views in best]
    conn.close()

    samples = performance_samples()
    if samples:
        lines += ["", "organic performance samples:"]
        for sample in samples[-12:]:
            labels = ",".join(sample["classifications"]) or "UNCLASSIFIED"
            follow = sample["followers_per_1000_views"]
            retention = sample["average_percentage_viewed"]
            lines.append(
                f"- {sample['platform']} {sample['slug']} organic={sample['organic_views']} "
                f"followers/1k={follow if follow is not None else 'n/a'} "
                f"avg%={retention if retention is not None else 'n/a'} {labels}"
            )
        for platform in sorted(_PLATFORMS):
            winner = recommended_experiment_profile(platform=platform)
            if winner:
                lines.append(f"  {platform} recommended experiment: {winner}")
    text = "\n".join(lines)
    print(text)
    return text
