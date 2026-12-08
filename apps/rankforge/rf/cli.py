"""rankforge CLI — the interface F.R.I.D.A.Y's agents drive via terminal.

Commands:
  new        create a project for a topic
  source     search + download clips (with attribution)
  edit       build the ranking Short (zoom punches, reveals, SFX)
  publish    stage one local draft in the outbox (never uploads)
  run        new + source + edit + publish in one shot
  approve    approve one exact licensed/permissioned staged render
  pending    upload one exact approved render
  analytics  sync + report channel stats
  status     list projects and their stage
"""

from __future__ import annotations

import argparse
import pathlib
import json
import sys
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

from . import VERSION
from .config import (
    MANIFESTS_DIR,
    MIN_EPISODE_SECONDS,
    OUTBOX_DIR,
    PROJECTS_DIR,
    ensure_dirs,
)
from .util import die, log, slugify


def _project_dir(slug_or_path: str) -> Path:
    path = Path(slug_or_path)
    if path.is_dir() and (path / "project.json").exists():
        return path
    candidate = PROJECTS_DIR / slug_or_path
    if (candidate / "project.json").exists():
        return candidate
    die(f"project not found: {slug_or_path} (see `rankforge status`)")


def cmd_new(args: argparse.Namespace) -> Path:
    from .experiments import experiment_from_profile

    ensure_dirs()
    count = 5
    if count != args.count:
        log(
            "count normalized to Top 5 "
            "(new production episodes must reach one minute)"
        )
    profile_id = getattr(args, "experiment_profile", None)
    platform = getattr(args, "platform", "tiktok")
    if profile_id:
        experiment = experiment_from_profile(profile_id, platform=platform, topic=args.topic)
    else:
        experiment = experiment_from_profile(
            "top5-minute-core", platform=platform, topic=args.topic
        )
    if experiment.duration_range[0] < MIN_EPISODE_SECONDS:
        die(
            f"{experiment.experiment_id} is a historical short-format profile; "
            "new production episodes must be at least one minute"
        )
    count = experiment.ranking_count
    timestamp = datetime.now(timezone.utc).strftime("%Y%m%d-%H%M%S")
    base = f"{slugify(args.topic)}-{timestamp}"
    slug = base
    for attempt in range(2, 10):
        project_dir = PROJECTS_DIR / slug
        try:
            project_dir.mkdir(parents=True, exist_ok=False)
            break
        except FileExistsError:
            slug = f"{base}-{attempt}"
    else:
        die(f"could not create a unique project directory for {base}")
    (project_dir / "project.json").write_text(json.dumps({
        "topic": args.topic,
        "slug": slug,
        "count": count,
        "privacy": args.privacy,
        "created_at": datetime.now(timezone.utc).isoformat(),
        "platform": experiment.platform,
        "experiment": experiment.to_dict(),
    }, indent=2) + "\n")
    log(f"created project {slug}")
    print(slug)
    return project_dir


def cmd_source(args: argparse.Namespace) -> None:
    from .sourcing import source_clips, source_clips_from_manifest
    project_dir = _project_dir(args.project)
    project = json.loads((project_dir / "project.json").read_text())
    if args.manifest:
        source_clips_from_manifest(
            project_dir, Path(args.manifest), project["count"]
        )
    else:
        source_clips(
            project_dir,
            project["topic"],
            project["count"],
            query_extra=args.query_extra,
        )


def cmd_edit(args: argparse.Namespace) -> None:
    from .editing import edit_project
    edit_project(_project_dir(args.project))


def cmd_publish(args: argparse.Namespace) -> None:
    from .publish import publish_project
    stage = publish_project(_project_dir(args.project), title=args.title)
    # Bare path as the final stdout line — the agent contract depends on it.
    print(stage)


def cmd_run(args: argparse.Namespace) -> None:
    from .editing import edit_project
    from .publish import publish_project
    from .sourcing import source_clips, source_clips_from_manifest
    project_dir = cmd_new(args)
    project = json.loads((project_dir / "project.json").read_text())
    if args.manifest:
        records = source_clips_from_manifest(
            project_dir, Path(args.manifest), project["count"]
        )
    else:
        records = source_clips(
            project_dir,
            project["topic"],
            project["count"],
            query_extra=args.query_extra,
        )
    if not records:
        die("sourcing produced no clips; try a different topic/query")
    edit_project(project_dir)
    publish_project(project_dir)


def cmd_approve(args: argparse.Namespace) -> None:
    from .publish import approve_staged
    canonical_fields = {
        "goal_id": getattr(args, "goal_id", None),
        "step_id": getattr(args, "step_id", None),
        "tool_invocation_id": getattr(args, "tool_invocation_id", None),
        "proposed_action": "Publish one exact staged video",
        "consequence": (
            "Uploads the exact approved bytes to the owner's YouTube channel"
        ),
        "exact_scope": (
            f"{args.project}:{args.sha256}:{args.privacy}"
        ),
        "action_digest": getattr(args, "action_digest", None),
        "idempotency_key": getattr(args, "idempotency_key", None),
        "requested_at_unix_ms": getattr(args, "requested_at_unix_ms", None),
        "expires_at_unix_ms": getattr(args, "expires_at_unix_ms", None),
        "authorization": "single_use",
    }
    supplied = [
        canonical_fields[field]
        for field in (
            "goal_id",
            "step_id",
            "tool_invocation_id",
            "action_digest",
            "idempotency_key",
            "requested_at_unix_ms",
            "expires_at_unix_ms",
        )
    ]
    if any(value is not None for value in supplied) and not all(
        value is not None for value in supplied
    ):
        die("canonical approval flags must be supplied as one complete binding")
    canonical_approval = canonical_fields if all(
        value is not None for value in supplied
    ) else None
    approval_arguments = {
        "expected_sha256": args.sha256,
        "privacy": args.privacy,
        "approved_by": args.approved_by,
    }
    if canonical_approval is not None:
        approval_arguments["canonical_approval"] = canonical_approval
    receipt_id = approve_staged(
        OUTBOX_DIR / args.project,
        **approval_arguments,
    )
    print(receipt_id)


def cmd_pending(args: argparse.Namespace) -> None:
    from .publish import publish_pending
    publish_pending(slug=args.project, approval_id=args.approval_id)


def cmd_analytics(args: argparse.Namespace) -> None:
    from .analytics import record_performance, report, sync

    recorded = False
    for filename in getattr(args, "record_json", []) or []:
        try:
            payload = json.loads(Path(filename).read_text())
        except (OSError, ValueError) as error:
            die(f"cannot read analytics record {filename}: {error}")
        rows = payload if isinstance(payload, list) else [payload]
        for row in rows:
            if not isinstance(row, dict):
                die("analytics record JSON must be an object or a list of objects")
            try:
                stored = record_performance(row)
            except ValueError as error:
                die(f"invalid analytics record: {error}")
            print(json.dumps(stored, sort_keys=True))
            recorded = True
    if args.sync or (not args.report_only and not recorded):
        sync()
    report()


def cmd_status(_args: argparse.Namespace) -> None:
    ensure_dirs()
    projects = sorted(PROJECTS_DIR.glob("*/project.json"))
    if not projects:
        log("no projects yet — `rankforge run --topic '...'` to make one")
        return
    for meta in projects:
        project_dir = meta.parent
        project = json.loads(meta.read_text())
        stage = "new"
        if (project_dir / "clips.json").exists():
            stage = "sourced"
        if (project_dir / "edit.json").exists():
            stage = "edited"
        final = project_dir / "final" / f"{project['slug']}.mp4"
        if final.exists():
            stage = "final"
        print(f"{project['slug']:52s} {stage:8s} topic={project['topic']!r}")


def cmd_autonomy_init(args: argparse.Namespace) -> None:
    from .autonomy_worker import default_config, save_config

    payload = default_config()
    payload["buffer_organization_id"] = args.organization_id
    payload["buffer_channel_ids"] = list(dict.fromkeys(args.channel_id))
    if args.topic:
        payload["topics"] = list(dict.fromkeys(args.topic))
    config = save_config(Path(args.state_dir), payload)
    print(
        json.dumps(
            {
                "result": "configured",
                "state_dir": str(Path(args.state_dir).expanduser().resolve()),
                "enabled": config.enabled,
                "buffer_organization_id": config.buffer_organization_id,
                "buffer_channel_ids": list(config.buffer_channel_ids),
                "topic_count": len(config.topics),
                "timezone": config.policy.timezone_name,
                "daily_posts": [
                    config.policy.minimum_posts,
                    config.policy.maximum_posts,
                ],
                "spacing_minutes": [
                    config.policy.minimum_spacing_minutes,
                    config.policy.maximum_spacing_minutes,
                ],
            },
            indent=2,
            sort_keys=True,
        )
    )


def cmd_rights_manifest(args: argparse.Namespace) -> None:
    """Write a manifest whose rights are verified rather than asserted.

    This is the only sourcing lane on this machine that comes out the far side
    of the rights gate without a human vouching for anything. It finds videos
    the SUBJECT of the topic published on their OWN channel under CC-BY, re-reads
    the licence off each one, and records what it read.

    It fails rather than fills. Most creators have no first-party CC uploads at
    all, and for them the honest output is the error — not four verified clips
    and a fifth that puts the channel back in front of a strike.
    """
    from .config import DATA_DIR
    from .rights import build_manifest

    try:
        manifest = build_manifest(
            args.topic,
            count=args.count,
            evidence_dir=Path(args.evidence_dir or DATA_DIR / "rights-evidence"),
        )
    except ValueError as error:
        die(str(error))

    out = Path(args.out) if args.out else (
        MANIFESTS_DIR / f"{slugify(args.topic)}-cc.json"
    )
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(manifest, indent=2) + "\n")
    print(
        json.dumps(
            {
                "result": "written",
                "manifest": str(out),
                "topic": manifest["topic"],
                "candidates": len(manifest["candidates"]),
                "rights_status": "creative_commons",
                "attribution_required": True,
                "human_review_performed": False,
            },
            indent=2,
            sort_keys=True,
        )
    )


def cmd_autonomy_status(args: argparse.Namespace) -> None:
    from .autonomy_worker import status

    print(
        json.dumps(
            status(Path(args.state_dir)),
            indent=2,
            sort_keys=True,
        )
    )


def cmd_autonomy_run_due(args: argparse.Namespace) -> None:
    from .autonomy_worker import run_due
    from .deliver import host_authorized_media

    # `run_due` treats `hosted_media` as strict pre-validated config and never
    # reaches out to a CDN itself — passing a hoster here is what makes that
    # automatic. Every other caller (including the whole test suite) passes
    # none and gets the prior behavior exactly: `hosted_media_missing` when
    # nothing has been hosted yet. This is the one live entrypoint
    # `daily.sh` actually drives, so it is the one place a real hoster wires
    # in — the same GitHub-CDN mechanism (`gh`-authenticated push to
    # projectKAIRA/eevee-media) the older manual `rankforge deliver` path
    # already used successfully.
    #
    # `host_authorized_media`, not `host_media`, and the difference is the
    # whole reason nothing published. `host_media` uploads `fetchable_media` —
    # the `_web` re-encode when ffmpeg made one — while `run_due` keys the map
    # on the MASTER's `video_sha256` and then re-hashes whatever the URL
    # serves. Different bytes under a hash that promises otherwise: the slot
    # moved from `hosted_media_missing` to `hosted_media_not_ready` and still
    # never posted. This one hosts the exact authorized bytes, named for their
    # own hash, so the verification that follows can actually pass.
    result = run_due(Path(args.state_dir), media_hoster=host_authorized_media)
    print(json.dumps(result, indent=2, sort_keys=True))
    if result.get("result") == "failed":
        raise SystemExit(2)


def cmd_autonomy_prepare(args: argparse.Namespace) -> None:
    """Produce and host the exact T-60 slot without claiming or posting it."""

    from .autonomy_worker import prepare_upcoming
    from .deliver import host_authorized_media

    result = prepare_upcoming(
        Path(args.state_dir),
        lead_minutes=args.lead_minutes,
        window_minutes=args.window_minutes,
        media_hoster=host_authorized_media,
    )
    print(json.dumps(result, indent=2, sort_keys=True))
    if result.get("result") == "blocked":
        raise SystemExit(2)


def cmd_autonomy_reconcile_deliveries(args: argparse.Namespace) -> None:
    """Act on the posts Buffer accepted and never delivered.

    `publish-audit` has been able to name a silently-lost post since
    2026-08-03 and could only print it. This is the half that does something:
    a channel that choked on the upload gets the same bytes once more, a
    channel that judged the content is terminal, and either way the dead
    remote post stops occupying that lane's three-hour cadence window.

    Exit 2 on `failed` so a caller can react, matching `run-due`. `blocked` is
    not an error exit: a Buffer that is down or a mailbox that will not open is
    a reason to try again next tick, not a reason to fail the tick.
    """

    from .autonomy_worker import reconcile_deliveries

    result = reconcile_deliveries(Path(args.state_dir), days=args.days)
    print(json.dumps(result, indent=2, sort_keys=True))
    if result.get("result") == "failed":
        raise SystemExit(2)


def cmd_autonomy_preflight(args: argparse.Namespace) -> None:
    """Check the slot due in about an hour, and say so where the log will keep it.

    Human-readable by default because its only regular reader is the daily log;
    `--json` is there for anything that wants the structured verdict.

    Exit 2 on a failed check so a caller can react, but `daily.sh` deliberately
    does not: a preflight that can stop a tick becomes a second mechanism
    deciding what publishes, and this pipeline has already paid for one of
    those. It reports; the schedule decides.
    """

    from .preflight import format_report, preflight

    payload = preflight(
        Path(args.state_dir),
        lead_minutes=args.lead_minutes,
        window_minutes=args.window_minutes,
    )
    if getattr(args, "json", False):
        print(json.dumps(payload, indent=2, sort_keys=True))
    else:
        print(format_report(payload))
    if payload["result"] == "blocked":
        raise SystemExit(2)


def _episode_clips(project: str) -> list[dict]:
    """What is actually in the finished episode, in reveal order.

    Read from `edit.json`, not `clips.json`.

    `clips.json` is the SOURCING record: it has no ranks and its durations
    belong to the source videos. Feeding it to the reviewer produced two false
    holds in one night — first a "4945-second clip", then "unranked clips" on an
    episode that is correctly ranked 2, 4, 3, 5, 1. `edit.json` is what the
    renderer actually built, so it carries the reveal order and each segment's
    real length.
    """
    import json as _json

    from .config import PROJECTS_DIR

    root = pathlib.Path(PROJECTS_DIR) / project
    try:
        edit = _json.loads((root / "edit.json").read_text())
        sources = _json.loads((root / "clips.json").read_text())
    except (OSError, ValueError):
        return []
    # `segment["clip"]` is the downloaded FILENAME, not an index — key on the
    # same `file` field the sourcing record carries.
    # Prefer the segment judge's description of what actually happens over the
    # source's title, which for a compilation says nothing.
    titles = {
        str(clip.get("file") or ""): str(clip.get("moment") or clip.get("title") or "")
        for clip in (sources if isinstance(sources, list) else sources.get("clips", []))
    }
    played = []
    for segment in edit.get("segments", []):
        if not isinstance(segment, dict):
            continue
        played.append({
            "rank": segment.get("rank"),
            "seconds": segment.get("seg_len"),
            "title": titles.get(str(segment.get("clip") or ""), ""),
        })
    return played


def cmd_deliver(args) -> None:
    """Publish a staged episode to every channel Buffer can currently post to.

    The last mile, in one command. It serves the outbox on a temporary public
    URL because Buffer pulls media rather than accepting an upload, posts to
    each live channel, and takes the tunnel down again on the way out.
    """
    import subprocess as _sp

    from .config import OUTBOX_DIR
    from .deliver import (
        AlreadyPublishedError,
        TooSoonError,
        hold_publish_lock,
        require_not_already_published,
        require_publish_spacing,
    )
    from .judge import review_episode
    from .deliver import (
        DeliveryError,
        caption_for,
        connected_channels,
        host_media,
        post_to_channel,
    )

    api_key = args.api_key or _sp.run(
        ["security", "find-generic-password", "-a", "buffer-api-key", "-w"],
        capture_output=True,
        text=True,
    ).stdout.strip()
    if not api_key:
        die("no Buffer API key: pass --api-key or store one as 'buffer-api-key'")

    stage = Path(OUTBOX_DIR) / args.project
    if not stage.is_dir():
        die(f"nothing staged at {stage}")

    channels = connected_channels(api_key, args.organization_id)
    if not channels:
        die(
            "no channel is currently authorized in Buffer. Reconnect the "
            "channels in Buffer and run this again."
        )

    # The topic, recovered from the slug. Trailing timestamps and the auto/N
    # suffix the scheduler appends are not part of what the video is about.
    words = [
        word for word in args.project.split("-")
        if not word.isdigit() and word not in {"auto"}
    ]
    topic = " ".join(words)
    title = args.title or topic.title()
    # Hashtags by default, not only when a human passes a caption.
    #
    # `daily.sh` calls this with neither --title nor --caption, so the default
    # was the whole caption for every unattended post — and it carried exactly
    # one tag. Four videos went out that way before this was noticed.
    # Seeded on the slug so YouTube and TikTok get the identical caption,
    # and a retry does not re-caption the same video differently.
    # Before anything reaches a channel: is this too soon after the last one?
    #
    # Checked here rather than remembered, because the memory version failed —
    # three videos went out 70 minutes apart on 2026-08-04 and cost him a
    # community-guidelines strike.
    record = Path(OUTBOX_DIR).parent / "uploads.log"
    # Held from here through the append at the bottom of this function. Without
    # it the guards below read a log that the run they are meant to notice has
    # not written to yet — a fifteen-second window that two CoryxKenshin
    # publishes went through seven seconds apart on 2026-08-05.
    _publish_gate = hold_publish_lock(record)
    try:
        require_publish_spacing(record)
        # And: has this exact episode already gone out? Spacing only measures
        # time, so the same render published four hours later passes it
        # cleanly. That is how CoryxKenshin reached the channel three times.
        require_not_already_published(record, args.project)
    except (TooSoonError, AlreadyPublishedError) as error:
        # A refusal he can read, not a traceback he has to interpret.
        die(str(error))

    caption = args.caption or caption_for(topic, seed=args.project)

    # The last check before it reaches his channel.
    #
    # Every gate before this one asks whether a CLIP belongs. Nothing asked
    # whether the finished episode is worth watching, which is the question he
    # actually cares about: "have a model review it for viewer engagement
    # before the final publish." It fails open — an unreachable reviewer must
    # not silently stop the channel — and `--skip-review` is the override for
    # when he disagrees with it.
    if not getattr(args, "skip_review", False):
        clips = _episode_clips(args.project)
        # The render is the thing being judged, so its real length comes from
        # the file that exists rather than from any per-clip bookkeeping.
        from .sourcing import _probe_media_seconds

        render = next(
            iter(sorted((pathlib.Path(OUTBOX_DIR) / args.project).glob("*.mp4"))),
            None,
        )
        publish, why = review_episode(
            topic, clips, caption, _probe_media_seconds(render)
        )
        log(f"engagement review: {'publish' if publish else 'HOLD'} — {why}")
        if not publish:
            log("held; re-run with --skip-review to publish anyway")
            return

    posted = 0
    # Hosted on a stable public CDN rather than a temporary tunnel: the tunnel
    # is rate-limited and started refusing connections after a handful of
    # publishes, which Buffer reports as "Video could not be read from its URL".
    if getattr(args, "dry_run", False):
        # Every gate above has run; nothing below this line is reversible.
        #
        # This exists because the only way to check the publish path used to be
        # to publish. On 2026-08-04 that "test" put an unapproved video on his
        # channel. A path that cannot be exercised safely will eventually be
        # exercised unsafely.
        log(f"dry run: would publish to {len(channels)} channel(s): "
            f"{', '.join(str(c.get('service')) for c in channels)}")
        log(f"dry run: title {title!r}")
        log(f"dry run: caption {caption!r}")
        log("dry run: nothing was sent")
        return

    media_url, thumb_url = host_media(stage)
    if True:
        for channel in channels:
            service = str(channel.get("service"))
            try:
                post_to_channel(
                    api_key,
                    channel_id=str(channel.get("id")),
                    service=service,
                    media_url=media_url,
                    thumbnail_url=thumb_url,
                    title=title,
                    caption=caption,
                )
            except DeliveryError as error:
                log(f"{service}: FAILED — {error}")
                continue
            posted += 1
            log(f"{service}: published")
    if posted == 0:
        die("nothing was published")

    # Written here, by the step that actually publishes.
    #
    # `announce` used to own this file and only runs from the scheduler, so
    # with the scheduler off the log stayed 23 hours stale and the spacing
    # guard waved through four publishes in one afternoon.
    with record.open("a", encoding="utf-8") as handle:
        handle.write(
            f"{datetime.now(timezone.utc).isoformat()}\t{args.project}\t{title}\n"
        )
    log(f"published to {posted} channel(s)")
    # The gate has done its job once the slug is on disk; anything waiting on
    # it will now read a log that includes this publish.
    _publish_gate.close()


def cmd_publish_audit(args) -> None:
    """Which of the lines above are not actually on the channel.

    `deliver` writes `uploads.log` when Buffer *accepts* a post. Buffer then
    tries the network hop on its own time, and when that fails the only notice
    is an email to the owner. So the two records disagree and nothing compared
    them: on 2026-08-03 and 2026-08-04 two slugs went into this log that TikTok
    never received.

    Read-only, and it touches no Buffer credential — the mailbox and the log are
    both already here.
    """
    import json as _json

    from .config import OUTBOX_DIR
    from .publish_audit import audit, collect, read_uploads

    record = Path(args.record or (Path(OUTBOX_DIR).parent / "uploads.log"))
    failures, fetched = collect(days=args.days)
    findings = audit(failures, read_uploads(record))
    undelivered = [f for f in findings if f.logged_as_published]

    if args.json:
        print(
            _json.dumps(
                {
                    "notices_fetched": fetched,
                    "notices_parsed": len(failures),
                    "record": str(record),
                    "findings": [
                        {
                            "received_at": f.failure.received_at.isoformat(),
                            "channel": f.failure.channel,
                            "service": f.failure.service,
                            "attempted_at": (
                                f.failure.attempted_at.isoformat()
                                if f.failure.attempted_at
                                else None
                            ),
                            "error": f.failure.error,
                            "caption": f.failure.caption,
                            "logged_as_published": f.logged_as_published,
                            "project": f.upload.slug if f.upload else None,
                        }
                        for f in findings
                    ],
                },
                indent=2,
            )
        )
        # Same verdict as the human-readable branch below: a caller scripting
        # against `--json` (this is the shape `daily.sh` reads) must not have
        # to re-parse prose to learn a channel silently lost a post.
        if undelivered:
            raise SystemExit(2)
        return

    # A fetched-but-unparsed count is printed even when it is zero: a reworded
    # Buffer template would otherwise read exactly like a clean channel.
    print(f"buffer failure notices in the last {args.days} day(s): {fetched}")
    if fetched != len(failures):
        print(f"  WARNING: only {len(failures)} parsed — the template may have changed")
    if not undelivered:
        print("nothing in the upload log is contradicted by a delivery failure")
    for finding in undelivered:
        print(
            f"NOT DELIVERED  {finding.upload.slug}\n"
            f"               logged {finding.upload.at.astimezone():%Y-%m-%d %H:%M}"
            f" · {finding.failure.channel} ({finding.failure.service})"
            f" · {finding.failure.error[:80]}"
        )
    for finding in (f for f in findings if not f.logged_as_published):
        print(
            f"failed, not ours  {finding.failure.received_at:%Y-%m-%d %H:%M}"
            f" · {finding.failure.channel} ({finding.failure.service})"
            f" · {finding.failure.caption[:60]}"
        )
    # A slot the pipeline believes it delivered and Buffer says it did not is
    # exactly the silent failure this command exists to catch (see the
    # 2026-08-03/04 TikTok "media processing" rejections in the docstring
    # above). Exiting 0 regardless is how it stayed silent: nothing that runs
    # this unattended — `daily.sh` included — had any signal to react to.
    if undelivered:
        raise SystemExit(2)


def cmd_upcoming(args) -> None:
    """What topics are on deck, and when.

    She plans one day at a time, so nothing about tomorrow is written down yet.
    `choose_topic` is deterministic though, so the lineup can be computed from
    the seed and the history without committing to any of it.
    """
    import json as _json
    from datetime import date as _date

    from .autonomy import SchedulePolicy, upcoming_topics

    state = Path(args.state_dir)
    config = _json.loads((state / "config.json").read_text())
    try:
        plans = _json.loads((state / "autonomy.json").read_text()).get("plans", {})
    except FileNotFoundError:
        plans = {}
    history = {
        plan["topic"].casefold(): _date.fromisoformat(day)
        for day, plan in plans.items()
        if plan.get("topic")
    }
    policy = SchedulePolicy(
        topic_cooldown_days=config["schedule"].get("topic_cooldown_days", 7)
    )
    forecast = upcoming_topics(
        _date.today(), args.days, config["topics"], history, policy
    )
    if not forecast:
        die("no eligible topic — every one was used inside the cooldown")
    log(f"on deck ({len(config['topics'])} topics in the pool, "
        f"{policy.topic_cooldown_days}-day cooldown):")
    for day, topic in forecast:
        marker = " <- today" if day == _date.today() else ""
        print(f"  {day}  {topic}{marker}")
    print()
    print("A forecast, not a commitment: editing the topic list or skipping a")
    print("day changes what follows.")


def cmd_announce(args) -> None:
    """Tell the owner a video just went up.

    His words: "I want Eevee to let me know when she uploads new videos."

    An upload he has to go and discover is one he cannot react to — and the
    whole point of a channel that posts on its own is that he is not watching
    it post. Two routes on purpose: a notification he sees whether or not the
    app is open, and a line in her own upload log so she can mention it in
    conversation without re-deriving what happened.
    """
    import subprocess as _sp
    from datetime import datetime, timezone

    from .config import OUTBOX_DIR

    stage = Path(OUTBOX_DIR) / args.project
    topic = " ".join(
        word for word in args.project.split("-")
        if not word.isdigit() and word != "auto"
    ).title()

    line = f"Uploaded: {topic}"
    body = args.detail or "Live on YouTube and TikTok."

    # AppleScript rather than a Tauri event: this runs from launchd, where the
    # app may not be open, and a notification nobody can receive is not one.
    script = (
        f'display notification {json.dumps(body)} '
        f'with title "Eevee" subtitle {json.dumps(line)}'
    )
    try:
        _sp.run(["osascript", "-e", script], check=False, capture_output=True)
    except OSError:
        pass

    # Her own record, so she can answer "what did you post today" from a file
    # rather than from the channel.
    record = Path(OUTBOX_DIR).parent / "uploads.log"
    stamp = datetime.now(timezone.utc).isoformat(timespec="seconds")
    with record.open("a", encoding="utf-8") as handle:
        handle.write(f"{stamp}\t{args.project}\t{topic}\n")
    log(f"announced {topic}")


def _parse_channel_instant(value: object, field: str) -> datetime:
    """Parse one persisted schedule instant without silently assuming a zone."""

    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{field} must be a non-empty ISO datetime")
    candidate = value[:-1] + "+00:00" if value.endswith("Z") else value
    parsed = datetime.fromisoformat(candidate)
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise ValueError(f"{field} must include a UTC offset")
    return parsed


def _channel_schedule_truth(
    plans: dict[str, object],
    schedule: dict[str, object],
    *,
    now: datetime,
) -> dict[str, object]:
    """Project schedule state using the clock the owner is actually reading.

    A past planned slot is recovery work, not the next scheduled upload.  A
    failed slot is terminal, not "still open".  Keeping those states separate
    here prevents every conversational surface from having to rediscover time
    semantics from a lossy list of slots.
    """

    if now.tzinfo is None or now.utcoffset() is None:
        raise ValueError("now must include a UTC offset")
    timezone_name = str(schedule.get("timezone") or "America/New_York")
    local_now = now.astimezone(ZoneInfo(timezone_name))
    today_plan = plans.get(local_now.date().isoformat(), {})
    if not isinstance(today_plan, dict):
        today_plan = {}

    slots: list[dict[str, object]] = []
    for raw_slot in today_plan.get("slots", []):
        if not isinstance(raw_slot, dict):
            continue
        scheduled_for = _parse_channel_instant(
            raw_slot.get("scheduled_for"), "slot.scheduled_for"
        )
        status = str(raw_slot.get("status") or "unknown")
        attempts = raw_slot.get("attempts")
        attempt_records = attempts if isinstance(attempts, list) else []
        resolution = raw_slot.get("resolution")
        resolution_record = resolution if isinstance(resolution, dict) else {}
        latest_attempt = attempt_records[-1] if attempt_records else {}
        if not isinstance(latest_attempt, dict):
            latest_attempt = {}
        next_attempt_raw = raw_slot.get("next_attempt_at")
        next_attempt = (
            _parse_channel_instant(next_attempt_raw, "slot.next_attempt_at")
            if next_attempt_raw
            else None
        )
        is_past_due = scheduled_for <= now

        if status == "failed":
            temporal_state = "terminal_failed"
        elif status == "blocked":
            temporal_state = "terminal_blocked"
        elif status == "posted":
            temporal_state = "posted"
        elif status == "claimed":
            temporal_state = "in_progress"
        elif status == "planned" and is_past_due:
            temporal_state = (
                "retry_waiting"
                if next_attempt is not None and next_attempt > now
                else "overdue_due"
            )
        elif status == "planned":
            temporal_state = "scheduled_future"
        else:
            temporal_state = "unknown"

        slots.append(
            {
                "at": raw_slot["scheduled_for"],
                "status": status,
                "temporal_state": temporal_state,
                "topic": raw_slot.get("topic") or today_plan.get("topic"),
                "is_past_due": is_past_due,
                "recovery_active": is_past_due
                and status in {"planned", "claimed"},
                "failure_terminal": status in {"failed", "blocked"},
                "attempt_count": len(attempt_records),
                "next_attempt_at": next_attempt_raw,
                "last_failure": latest_attempt.get("reason"),
                "recorded_reason": resolution_record.get("reason"),
            }
        )

    slots.sort(key=lambda slot: _parse_channel_instant(slot["at"], "slot.at"))
    recoveries = [
        slot for slot in slots if slot["recovery_active"] is True
    ]
    terminal_failures = [
        slot for slot in slots if slot["status"] == "failed"
    ]
    future = [
        slot
        for slot in slots
        if slot["is_past_due"] is False
        and slot["status"] in {"planned", "claimed"}
    ]
    action_candidates: list[tuple[datetime, datetime, dict[str, object]]] = []
    for slot in recoveries:
        retry_raw = slot.get("next_attempt_at")
        retry_at = (
            _parse_channel_instant(retry_raw, "slot.next_attempt_at")
            if retry_raw
            else None
        )
        effective_at = max(now, retry_at) if retry_at is not None else now
        original = _parse_channel_instant(slot["at"], "slot.at")
        action_candidates.append(
            (
                effective_at,
                original,
                {
                    "kind": "overdue_recovery",
                    "at": effective_at.astimezone(
                        ZoneInfo(timezone_name)
                    ).isoformat(timespec="seconds"),
                    "timing": (
                        "retry_scheduled"
                        if retry_at is not None and retry_at > now
                        else "in_progress"
                        if slot["status"] == "claimed"
                        else "due_now"
                    ),
                    "original_scheduled_for": slot["at"],
                    "topic": slot["topic"],
                    "status": slot["status"],
                    "temporal_state": slot["temporal_state"],
                },
            )
        )
    for slot in future:
        scheduled = _parse_channel_instant(slot["at"], "slot.at")
        action_candidates.append(
            (
                scheduled,
                scheduled,
                {
                    "kind": "scheduled_upload",
                    "at": slot["at"],
                    "timing": "scheduled_future",
                    "original_scheduled_for": slot["at"],
                    "topic": slot["topic"],
                    "status": slot["status"],
                    "temporal_state": slot["temporal_state"],
                },
            )
        )
    action_candidates.sort(key=lambda candidate: (candidate[0], candidate[1]))
    return {
        "local_now": local_now,
        "today_plan": today_plan,
        "slots_today": slots,
        "active_recovery": recoveries[0] if recoveries else None,
        "overdue_recoveries": recoveries,
        "terminal_failures": terminal_failures,
        "next_scheduled": future[0] if future else None,
        # Compatibility name retained for the installed app, but made honest:
        # this is the earliest recovery attempt or future slot by effective
        # time.  Its `at` is never in the past; the old nominal time lives under
        # `original_scheduled_for` when the action is overdue recovery work.
        "next_up": action_candidates[0][2] if action_candidates else None,
    }


def cmd_channel(args) -> None:
    """Everything the owner asks about the channel, in one answer.

    "How's the channel doing?", "what's going up and when?" and "show me the
    videos you made" were three questions she could not answer: the analytics
    stage dispatches an agent, the schedule lived only in a state file, and the
    renders lived only on disk. This is the lookup behind all three, emitted as
    JSON so a tool can hand it to her without parsing prose.
    """
    import json as _json
    from .config import OUTBOX_DIR

    state = Path(args.state_dir)
    config = _json.loads((state / "config.json").read_text())
    try:
        plans = _json.loads((state / "autonomy.json").read_text()).get("plans", {})
    except FileNotFoundError:
        plans = {}

    schedule = config.get("schedule", {})
    now = datetime.now(timezone.utc)
    truth = _channel_schedule_truth(plans, schedule, now=now)
    local_now = truth["local_now"]
    assert isinstance(local_now, datetime)

    # What she has actually put out, newest first, from her own record rather
    # than from the channel — the channel is the thing being asked about.
    uploads = []
    record = Path(OUTBOX_DIR).parent / "uploads.log"
    if record.is_file():
        for line in record.read_text(encoding="utf-8").strip().split("\n"):
            parts = line.split("\t")
            if len(parts) >= 3:
                uploads.append(
                    {"at": parts[0], "project": parts[1], "title": parts[2]}
                )
    uploads.reverse()

    # Rendered and ready, so "show me the videos" has files to point at.
    made = []
    for stage in sorted(Path(OUTBOX_DIR).glob("*/"), reverse=True):
        video = next(
            (v for v in sorted(stage.glob("*.mp4")) if v.stem.endswith("_web")),
            None,
        ) or next(iter(sorted(stage.glob("*.mp4"))), None)
        if video is None:
            continue
        made.append({
            "project": stage.name,
            "video": str(video),
            "thumbnail": str(stage / "thumbnail.jpg"),
            "published": (stage / ".delivered").is_file(),
        })

    today_plan = truth["today_plan"]
    assert isinstance(today_plan, dict)
    local_today = local_now.date()
    per_day = int(schedule.get("maximum_posts") or 3)
    roster = config.get("topics", [])

    # Where the rotation stands: everything planned before today, plus today's
    # own slots, is how far down the list it has walked.
    videos_before = sum(
        len(p.get("slots", []))
        for day, p in plans.items()
        if day < local_today.isoformat()
    )
    # Continue from the LAST creator actually planned today, not from a count.
    #
    # Counting slots assumes today's plan started where the count says it did,
    # and today's was rebuilt by hand to resume after the video that had already
    # gone out. The forecast opened with the same creator as tonight's last
    # slot. Reading the roster position of the last planned topic cannot drift
    # from the plan it is continuing.
    planned_today = [
        slot.get("topic") for slot in today_plan.get("slots", []) if slot.get("topic")
    ]
    if planned_today and planned_today[-1] in roster:
        resume = roster.index(planned_today[-1]) + 1
    else:
        resume = videos_before + len(today_plan.get("slots", []))

    upcoming = []
    for step in range(args.days * per_day):
        index = resume + step
        when = local_today + timedelta(days=(step // per_day) + 1)
        upcoming.append({
            "date": when.isoformat(),
            "topic": roster[index % len(roster)] if roster else None,
        })

    payload = {
        "posts_per_day": schedule.get("maximum_posts"),
        "times": [schedule.get("window_start"), schedule.get("window_end")],
        "timezone": schedule.get("timezone"),
        # Per slot, because the three videos in a day are three different
        # creators now. Reporting only the day's topic told him "IShowSpeed at
        # 15:30, 18:30 and 21:30" when 18:30 is Duke Dennis.
        "slots_today": truth["slots_today"],
        "active_recovery": truth["active_recovery"],
        "overdue_recoveries": truth["overdue_recoveries"],
        "terminal_failures": truth["terminal_failures"],
        "next_scheduled": truth["next_scheduled"],
        "next_up": truth["next_up"],
        # Forecast the same way the planner rotates: one creator per VIDEO,
        # walking the roster and wrapping. `upcoming_topics` answers a
        # cooldown question the planner no longer asks, so using it here
        # printed a lineup that was never going to happen.
        "upcoming": upcoming,
        "uploaded": uploads[: args.limit],
        "rendered": made[: args.limit],
        "as_of": local_now.isoformat(timespec="seconds"),
        "generated_at": now.isoformat(timespec="seconds"),
    }
    print(_json.dumps(payload, indent=2))


def main(argv: list[str] | None = None) -> None:
    # Local, like every other subcommand import in this file: `--help` should
    # not pay for a module it may never call.
    from .preflight import (
        DEFAULT_LEAD_MINUTES as PREFLIGHT_LEAD_MINUTES,
        DEFAULT_WINDOW_MINUTES as PREFLIGHT_WINDOW_MINUTES,
    )

    parser = argparse.ArgumentParser(prog="rankforge",
                                     description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--version", action="version", version=VERSION)
    sub = parser.add_subparsers(dest="command", required=True)

    p_new = sub.add_parser("new", help="create a project")
    p_new.add_argument("--topic", required=True)
    p_new.add_argument("--count", type=int, default=5)
    p_new.add_argument("--platform", default="tiktok", choices=["tiktok", "youtube"])
    p_new.add_argument(
        "--experiment-profile",
        choices=[
            "top5-minute-core",
            "top5-minute-cta-loop",
            "top5-minute-no-loop",
            "top5-minute-measured",
        ],
        help="controlled one-minute experiment; default is the Top 5 production format",
    )
    p_new.add_argument("--privacy", default="private",
                       choices=["private", "unlisted", "public"])
    p_new.set_defaults(func=cmd_new)

    p_src = sub.add_parser("source", help="search + download clips")
    p_src.add_argument("--project", required=True)
    p_src.add_argument("--query-extra", default="funny short clip")
    p_src.add_argument(
        "--manifest",
        help="ordered, human-reviewed JSON source manifest",
    )
    p_src.set_defaults(func=cmd_source)

    p_edit = sub.add_parser("edit", help="build the ranking Short")
    p_edit.add_argument("--project", required=True)
    p_edit.set_defaults(func=cmd_edit)

    p_pub = sub.add_parser("publish", help="stage/upload the final video")
    p_pub.add_argument("--project", required=True)
    p_pub.add_argument("--title")
    p_pub.set_defaults(func=cmd_publish)

    p_del = sub.add_parser(
        "deliver", help="publish a staged episode to the connected channels"
    )
    p_del.add_argument("--project", required=True)
    p_del.add_argument("--organization-id", default="6a5b221d5ac55b0d9eadcd31")
    p_del.add_argument("--api-key", default="")
    p_del.add_argument("--title")
    p_del.add_argument("--caption")
    p_del.add_argument(
        "--dry-run",
        action="store_true",
        help="run every gate and stop before anything is sent",
    )
    p_del.add_argument(
        "--skip-review",
        action="store_true",
        help="publish even if the engagement reviewer holds the episode",
    )
    p_del.set_defaults(func=cmd_deliver)

    p_audit = sub.add_parser(
        "publish-audit",
        help="which logged uploads Buffer failed to deliver",
    )
    p_audit.add_argument("--days", type=int, default=7)
    p_audit.add_argument(
        "--record", default="", help="uploads.log to check (default: the real one)"
    )
    p_audit.add_argument("--json", action="store_true")
    p_audit.set_defaults(func=cmd_publish_audit)

    p_up = sub.add_parser("upcoming", help="what topics are on deck")
    p_up.add_argument("--days", type=int, default=14)
    p_up.add_argument(
        "--state-dir",
        default=str(Path.home()
                    / "Library/Application Support/com.eevee.desktop"
                    / "rankforge-autonomy"),
    )
    p_up.set_defaults(func=cmd_upcoming)

    p_ann = sub.add_parser("announce", help="tell the owner a video went up")
    p_ann.add_argument("--project", required=True)
    p_ann.add_argument("--detail")
    p_ann.set_defaults(func=cmd_announce)

    p_ch = sub.add_parser("channel", help="schedule, uploads and renders in one answer")
    p_ch.add_argument("--days", type=int, default=7)
    p_ch.add_argument("--limit", type=int, default=10)
    p_ch.add_argument(
        "--state-dir",
        default=str(Path.home()
                    / "Library/Application Support/com.eevee.desktop"
                    / "rankforge-autonomy"),
    )
    p_ch.set_defaults(func=cmd_channel)

    p_run = sub.add_parser("run", help="new + source + edit + publish")
    p_run.add_argument("--topic", required=True)
    p_run.add_argument("--count", type=int, default=5)
    p_run.add_argument("--platform", default="tiktok", choices=["tiktok", "youtube"])
    p_run.add_argument(
        "--experiment-profile",
        choices=[
            "top5-minute-core",
            "top5-minute-cta-loop",
            "top5-minute-no-loop",
            "top5-minute-measured",
        ],
    )
    p_run.add_argument("--privacy", default="private",
                       choices=["private", "unlisted", "public"])
    p_run.add_argument("--query-extra", default="funny short clip")
    p_run.add_argument(
        "--manifest",
        help="ordered, human-reviewed JSON source manifest",
    )
    p_run.set_defaults(func=cmd_run)

    p_approve = sub.add_parser(
        "approve",
        help="approve one exact staged render after rights review",
    )
    p_approve.add_argument("--project", required=True)
    p_approve.add_argument("--sha256", required=True)
    p_approve.add_argument(
        "--privacy",
        required=True,
        choices=["private", "unlisted", "public"],
    )
    p_approve.add_argument("--approved-by", default="user")
    p_approve.add_argument("--goal-id")
    p_approve.add_argument("--step-id")
    p_approve.add_argument("--tool-invocation-id")
    p_approve.add_argument("--action-digest")
    p_approve.add_argument("--idempotency-key")
    p_approve.add_argument("--requested-at-unix-ms", type=int)
    p_approve.add_argument("--expires-at-unix-ms", type=int)
    p_approve.set_defaults(func=cmd_approve)

    p_pending = sub.add_parser(
        "pending",
        help="upload one exact render with its approval receipt",
    )
    p_pending.add_argument("--project", required=True)
    p_pending.add_argument("--approval-id", required=True)
    p_pending.set_defaults(func=cmd_pending)

    p_an = sub.add_parser("analytics", help="sync + report channel stats")
    p_an.add_argument("--sync", action="store_true")
    p_an.add_argument("--report-only", action="store_true")
    p_an.add_argument(
        "--record-json",
        action="append",
        metavar="FILE",
        help="record TikTok/YouTube organic metrics from a JSON object or list",
    )
    p_an.set_defaults(func=cmd_analytics)

    p_status = sub.add_parser("status", help="list projects")
    p_status.set_defaults(func=cmd_status)

    p_rights = sub.add_parser(
        "rights-manifest",
        help="build a manifest from first-party CC-licensed sources only",
    )
    p_rights.add_argument("--topic", required=True)
    p_rights.add_argument("--count", type=int, default=5)
    p_rights.add_argument("--out", help="manifest path (default: manifests/<slug>-cc.json)")
    p_rights.add_argument(
        "--evidence-dir",
        help="where the per-source licence observations are written",
    )
    p_rights.set_defaults(func=cmd_rights_manifest)

    p_autonomy = sub.add_parser(
        "autonomy",
        help="configure or run Friday's durable background scheduler",
    )
    autonomy_sub = p_autonomy.add_subparsers(
        dest="autonomy_command",
        required=True,
    )

    p_autonomy_init = autonomy_sub.add_parser(
        "init",
        help="write strict non-secret scheduler configuration",
    )
    p_autonomy_init.add_argument("--state-dir", required=True)
    p_autonomy_init.add_argument(
        "--organization-id",
        default="6a5b221d5ac55b0d9eadcd31",
    )
    p_autonomy_init.add_argument(
        "--channel-id",
        action="append",
        required=True,
        help="exact Buffer channel ID; repeat for each destination",
    )
    p_autonomy_init.add_argument(
        "--topic",
        action="append",
        help="optional daily topic pool override; repeat as needed",
    )
    p_autonomy_init.set_defaults(func=cmd_autonomy_init)

    for action, function, help_text in (
        ("status", cmd_autonomy_status, "read scheduler readiness"),
        ("run-due", cmd_autonomy_run_due, "process at most one due slot"),
    ):
        parser_for_action = autonomy_sub.add_parser(action, help=help_text)
        parser_for_action.add_argument("--state-dir", required=True)
        parser_for_action.set_defaults(func=function)

    p_autonomy_prepare = autonomy_sub.add_parser(
        "prepare",
        help="produce and host the exact slot due in about an hour",
    )
    p_autonomy_prepare.add_argument("--state-dir", required=True)
    p_autonomy_prepare.add_argument(
        "--lead-minutes",
        type=int,
        default=PREFLIGHT_LEAD_MINUTES,
        help="how far ahead to produce (default: 60)",
    )
    p_autonomy_prepare.add_argument(
        "--window-minutes",
        type=int,
        default=PREFLIGHT_WINDOW_MINUTES,
        help="half-width of the preparation band (default: 15)",
    )
    p_autonomy_prepare.set_defaults(func=cmd_autonomy_prepare)

    p_autonomy_reconcile = autonomy_sub.add_parser(
        "reconcile-deliveries",
        help="repost or terminally close posts Buffer never delivered",
    )
    p_autonomy_reconcile.add_argument("--state-dir", required=True)
    p_autonomy_reconcile.add_argument(
        "--days",
        type=int,
        default=3,
        help=(
            "how far back to read Buffer's failure notices; matches the window "
            "daily.sh audits, because a notice can arrive hours after the post "
            "it contradicts (default: 3)"
        ),
    )
    p_autonomy_reconcile.set_defaults(func=cmd_autonomy_reconcile_deliveries)

    p_autonomy_preflight = autonomy_sub.add_parser(
        "preflight",
        help="read-only T-60 check of the slot due in about an hour",
    )
    p_autonomy_preflight.add_argument("--state-dir", required=True)
    p_autonomy_preflight.add_argument(
        "--lead-minutes",
        type=int,
        default=PREFLIGHT_LEAD_MINUTES,
        help="how far ahead of a slot to check it (default: 60)",
    )
    p_autonomy_preflight.add_argument(
        "--window-minutes",
        type=int,
        default=PREFLIGHT_WINDOW_MINUTES,
        help=(
            "half-width of the band around the lead time; the default 15 makes "
            "the band one launchd tick wide so no slot is missed"
        ),
    )
    p_autonomy_preflight.add_argument(
        "--json",
        action="store_true",
        help="emit the structured verdict instead of the log block",
    )
    p_autonomy_preflight.set_defaults(func=cmd_autonomy_preflight)

    args = parser.parse_args(argv)
    args.func(args)


if __name__ == "__main__":
    main(sys.argv[1:])
