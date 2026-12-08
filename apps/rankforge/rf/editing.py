"""The edit engine: turns sourced clips into a finished ranking Short.

Format per docs/architecture/ranking-shorts-pipeline-specification.md:
- 1080x1920 canvas, 4-color header, ~30s total, COLD OPEN (no title card)
- persistent left-hand list that unlocks one-by-one, countdown to #1 last
- short, retention-led source windows with no dead intro
- freeze-frame + hard-cut 1.4x zoom only at a judged or curator-specified payoff
- whoosh on reveals, boom on punches, music bed, per-clip on-screen credit

Text overlays are pre-rendered PNGs (rf/textimg.py) because this machine's
ffmpeg has no drawtext; they're composited with `overlay`.
"""

from __future__ import annotations

import json
import math
import random
from pathlib import Path

from . import assets
from . import config as _config
from .analyze import (
    find_peak_seconds,
    leading_silence_seconds,
    pre_payoff_silence_cut,
)
from .experiments import ExperimentConfig, materialize_project_experiment
from .judge import rank_clips
from .retention import score_for_sort
from .captions import captions_for
from .config import (
    FFMPEG,
    FINALE_POST_PAYOFF_SECONDS,
    FPS,
    FREEZE_SECONDS,
    HEIGHT,
    MAX_SEGMENT_SECONDS,
    MIN_FINALE_SECONDS,
    MIN_SEGMENT_SECONDS,
    OUTBOX_DIR,
    POST_PEAK_MIN_SECONDS,
    PRE_PEAK_SECONDS,
    PUNCH_HOLD_SECONDS,
    PUNCH_ZOOM,
    TARGET_TOTAL_SECONDS,
    WIDTH,
)
from .textimg import GRAY, WHITE, YELLOW, header_runs, render
from .util import die, has_audio, log, media_duration, run, sanitize_label

_ENCODE = ["-r", str(FPS), "-c:v", "libx264", "-preset", "veryfast",
           "-crf", "20", "-pix_fmt", "yuv420p",
           "-c:a", "aac", "-ar", "44100", "-ac", "2"]

# Reference layout: full-bleed clip, wrapped header up top, and a left-hand
# column of large numbers with smaller labels beside them. No giant rank
# numeral — the list itself carries the countdown.
_LIST_X = 62          # left margin for the row numbers
_LIST_TOP = 980       # first row's top edge
_ROW_PITCH = 116      # vertical distance between rows
_LABEL_GAP = 14       # gap between "3." and its label
_HEADER_Y = 104
_NUM_SIZE = 66
_LABEL_SIZE = 42
_HEADER_SIZE = 74
# Below this the header stops being readable on a phone; a topic that still
# does not fit is logged rather than shrunk into nothing.
_HEADER_MIN_SIZE = 34
FIT_HEIGHT = 1500     # tallest the fitted clip may be inside the canvas
_OPEN_LOOP_Y = 286
_CTA_BOTTOM_MARGIN = 190
_OPEN_LOOP_SECONDS = 1.45
_CTA_SECONDS = 0.85
_OPENING_OVERLAY_DELAY_SECONDS = 0.45
_DEFAULT_SFX = object()

# Audio delivery contract.  The segment limiter catches stacked source/SFX
# transients before AAC encoding.  The final loudness pass then keeps one
# video's perceived level close to the next while preserving a little
# true-peak headroom for lossy encoding.
_SEGMENT_LIMITER = (
    "alimiter=limit=0.891251:attack=5:release=50:level=disabled"
)
_FINAL_LOUDNESS = "loudnorm=I=-15:LRA=7:TP=-1.5"
_FINAL_LIMITER = (
    "alimiter=limit=0.891251:attack=5:release=50:level=disabled"
)


def _source_credit_text(credit: str) -> str:
    """Return an honest source label without implying a CC licence."""
    return f"SOURCE {sanitize_label(credit, 28)}"


def _rank_label(meta: dict, caption: dict, rank: int) -> str:
    """Prefer an explicit editor label, then the reviewed source label."""
    return (
        caption.get("label")
        or meta.get("label")
        # What the judge saw in this exact moment, before any canned line.
        or meta.get("caption")
        or caption.get("caption")
        or sanitize_label(meta.get("title", f"Clip {rank}"))
    )


def _open_loop_text(variant: str) -> str:
    return {
        "wait_for_1": "WAIT FOR #1",
        "number_one_is_insane": "#1 IS INSANE",
    }.get(variant, "")


def _cta_text(variant: str) -> str:
    return "FOLLOW FOR TOMORROW'S RANKING" if variant == "follow" else ""


def _segment_audio_graph(
    clip_audio: str,
    *,
    source_len: float,
    output_len: float,
    punch_ms: int,
    jump_cut: tuple[float, float] | None = None,
    include_reveal: bool = True,
    include_punch: bool = True,
    reveal_delay_ms: int = 0,
) -> list[str]:
    """Build the segment audio graph with transient protection.

    The two SFX inputs always occupy indexes 1 and 2 in ``_build_segment`` so
    a deliberately omitted cue still has stable filter indexes.  What changes
    here is whether that cue is mixed in at all.  This matters when a punch is
    only an audio-onset guess: leaving it out is much better than teaching the
    viewer that a boom means nothing.
    """
    graph: list[str] = []
    if jump_cut is None:
        graph.append(
            f"{clip_audio}aformat=sample_rates=44100:channel_layouts=stereo,"
            f"atrim=0:{output_len:.3f}[ca]"
        )
    else:
        cut_start, cut_end = jump_cut
        graph.extend(
            [
                f"{clip_audio}aformat=sample_rates=44100:channel_layouts=stereo,"
                "asplit=2[ca_before_src][ca_after_src]",
                f"[ca_before_src]atrim=0:{cut_start:.3f},asetpts=PTS-STARTPTS[ca_before]",
                f"[ca_after_src]atrim=start={cut_end:.3f}:end={source_len:.3f},"
                "asetpts=PTS-STARTPTS[ca_after]",
                "[ca_before][ca_after]concat=n=2:v=0:a=1[ca]",
            ]
        )
    mix_inputs = ["[ca]"]
    if include_reveal:
        reveal_delay_ms = max(0, int(reveal_delay_ms))
        graph.append(f"[1:a]adelay={reveal_delay_ms}|{reveal_delay_ms},volume=0.9[fx1]")
        mix_inputs.append("[fx1]")
    if include_punch:
        graph.append(f"[2:a]adelay={punch_ms}|{punch_ms},volume=1.4[fx2]")
        mix_inputs.append("[fx2]")
    if len(mix_inputs) == 1:
        graph.append("[ca]anull[aout]")
    else:
        graph.append(
            "".join(mix_inputs)
            + f"amix=inputs={len(mix_inputs)}:duration=first:normalize=0:"
            f"dropout_transition=0,{_SEGMENT_LIMITER}[aout]"
        )
    return graph


def _final_audio_graph(*, with_music: bool) -> str:
    """Build the delivery mix.

    When music exists, the programme audio drives a side-chain compressor so
    speech and reactions remain intelligible instead of fighting the bed.
    Both paths finish at the same loudness and true-peak targets.
    """
    delivery = f"{_FINAL_LOUDNESS},{_FINAL_LIMITER}[aout]"
    if not with_music:
        return f"[0:a]{delivery}"
    return (
        "[0:a]asplit=2[program][dialogue_key];"
        "[1:a]volume=0.10[music];"
        "[music][dialogue_key]sidechaincompress="
        "threshold=0.03:ratio=8:attack=15:release=300[ducked];"
        "[program][ducked]amix=inputs=2:duration=first:normalize=0:"
        f"dropout_transition=0,{delivery}"
    )


def _require_episode_duration(
    total: float, experiment: ExperimentConfig | None = None
) -> None:
    """Fail closed unless the measured render fits its declared experiment."""
    if experiment is not None:
        minimum, maximum = experiment.duration_range
    else:
        minimum = getattr(_config, "MIN_EPISODE_SECONDS", 60.0)
        maximum = getattr(_config, "MAX_EPISODE_SECONDS", 65.0)
    if total < minimum:
        die(
            f"final video is {total:.3f}s; must be at least {minimum:.0f}s "
            "before it can be staged"
        )
    if total > maximum:
        die(
            f"final video is {total:.3f}s; exceeds the {maximum:.0f}s "
            "episode limit"
        )


def _optional_seconds(meta: dict, key: str) -> float | None:
    """Read a non-negative finite curated timestamp, failing closed."""
    raw = meta.get(key)
    if raw is None:
        return None
    try:
        value = float(raw)
    except (TypeError, ValueError):
        die(f"invalid {key!r} in clip metadata: {raw!r}")
    if not math.isfinite(value) or value < 0:
        die(f"invalid {key!r} in clip metadata: {raw!r}")
    return value


def _resolve_segment_timing(
    meta: dict,
    *,
    duration: float,
    actual_len: float,
    detected_peak: float,
    rng: random.Random,
    opening_hook: bool = False,
    first_frame_strategy: str = "direct_hook",
) -> tuple[float, float, float, dict]:
    """Resolve safe source timing while preferring reviewed timestamps."""
    curated_start = _optional_seconds(meta, "segment_start")
    curated_peak = _optional_seconds(meta, "peak_seconds")
    peak = curated_peak if curated_peak is not None else detected_peak
    if duration:
        peak = min(peak, duration)

    # ``punch_offset`` is relative to the downloaded source window. It is the
    # strongest timing fact we have, so it must also anchor the cold-open cut.
    # Previously the opener was cut around an unrelated heatmap/audio peak and
    # then the judged punch was pasted back in unchanged. That is how a clip
    # could show arbitrary gameplay at 0:00 while the real joke sat seconds
    # later (and why the effects often felt late or random).
    judged_punch = _optional_seconds(meta, "punch_offset")
    anchor = judged_punch if judged_punch is not None else peak
    if duration:
        anchor = min(anchor, duration)

    if opening_hook:
        # The opening has no grace period: start on the immediate event around
        # the payoff, then let the ranking label explain what viewers are
        # seeing. Candidate selection separately rejects moments that need a
        # long setup, so this is aggressive without making the first clip
        # incomprehensible.
        if first_frame_strategy == "unobscured_direct_payoff":
            lead = 0.15
        else:
            lead = 0.45 if first_frame_strategy == "direct_hook" else 0.20
        start = max(0.0, anchor - lead)
    elif curated_start is not None:
        start = curated_start
    else:
        # Vary the lead-in per segment: a fixed value made every punch land
        # at the identical timestamp, which reads as mechanical.
        lead_in = PRE_PEAK_SECONDS + rng.uniform(-0.8, 0.8)
        # Always leave room after the peak for the reaction to land.
        lead_in = max(1.2, min(lead_in, actual_len - POST_PEAK_MIN_SECONDS))
        start = max(0.0, anchor - lead_in)

    if duration and start + actual_len > duration:
        start = max(0.0, duration - actual_len)
    min_punch = 0.15 if opening_hook else 0.8
    punch = min(
        max(anchor - start, min_punch),
        max(actual_len - 0.8, min_punch),
    )
    provenance = {
        "timing_curated": curated_start is not None or curated_peak is not None,
        "segment_start_source": (
            "curated" if curated_start is not None else "detected"
        ),
        "peak_source": "curated" if curated_peak is not None else "detected",
        # A manually reviewed peak is also a trustworthy punch location.  A
        # raw onset detector is not: it has no way to tell a joke landing from
        # a slammed door, so the editor deliberately withholds the zoom/boom
        # for that case.
        "punch_source": (
            "judged"
            if judged_punch is not None
            else ("curated" if curated_peak is not None else "detected")
        ),
        "opening_hook": opening_hook,
        "first_frame_strategy": first_frame_strategy if opening_hook else None,
    }
    return start, punch, peak, provenance


# The widest the header may be, as a fraction of the frame.
#
# Not the full 1080: a caption that ends exactly at the edge reads as cut off
# even when every pixel is present, and TikTok and Reels both crop a little at
# the sides for their own chrome.
_HEADER_MAX_WIDTH_FRACTION = 0.92


def _render_header_to_fit(topic: str) -> tuple[Path, int, int]:
    """Render the header, shrinking it until it actually fits the frame.

    # Why this is not just `render(..., size=_HEADER_SIZE)`

    It was, and the size was a constant. The owner watched the first real
    episode and the top line read "ANKING FUNNIEST / SHOWSPEED RAGE MOMENT" —
    the R of RANKING and the I and S of ISHOWSPEED had gone off both edges,
    because "funniest IShowSpeed rage moments" is simply a longer topic than
    the constant was chosen against.

    Topics are chosen by Eevee every day and nobody sees them before they
    render, so there is no size that works for all of them. Measure and shrink.
    """
    limit = int(WIDTH * _HEADER_MAX_WIDTH_FRACTION)
    runs = header_runs(topic)
    size = _HEADER_SIZE
    png, width, height = render(runs, size=size, stroke=4.6, spacing=1.15)
    while width > limit and size > _HEADER_MIN_SIZE:
        # Scale by the overshoot rather than stepping down one point at a time:
        # a very long topic would otherwise take dozens of renders to converge.
        size = max(_HEADER_MIN_SIZE, int(size * limit / width))
        png, width, height = render(
            runs, size=size, stroke=4.6 * size / _HEADER_SIZE, spacing=1.15
        )
    if width > limit:
        log(f"header still {width}px at the {_HEADER_MIN_SIZE}pt floor "
            f"(limit {limit}px) — topic is very long")
    return png, width, height


def _list_rows(count: int, labels: dict[int, str], revealed: set[int],
               current: int) -> list[tuple[Path, int, int, Path | None, int, int]]:
    """Per-row assets: (number_png, w, h, label_png|None, w, h).

    Numbers are always visible; a label appears only once its rank has been
    revealed — unrevealed rows stay blank like the reference format."""
    rows = []
    for rank in range(1, count + 1):
        num_png, num_w, num_h = render([(f"{rank}.", WHITE)],
                                       size=_NUM_SIZE, stroke=4.2)
        label_png = None
        label_w = label_h = 0
        if rank in revealed:
            color = YELLOW if rank == current else WHITE
            label_png, label_w, label_h = render(
                [(labels.get(rank, "Clip"), color)],
                size=_LABEL_SIZE, stroke=3.4)
        rows.append((num_png, num_w, num_h, label_png, label_w, label_h))
    return rows


def _build_segment(clip: Path, out: Path, *, seg_start: float, seg_len: float,
                   punch_at: float, rank: int, count: int, topic: str,
                   labels: dict[int, str], revealed: set[int],
                   credit: str, title_placement: str = "top_overlay",
                   open_loop_text: str = "", cta_text: str = "",
                   overlay_delay_seconds: float = 0.0,
                   jump_cut: tuple[float, float] | None = None,
                   enable_punch: bool = True,
                   whoosh_sfx: Path | None | object = _DEFAULT_SFX,
                   boom_sfx: Path | None | object = _DEFAULT_SFX) -> None:
    source_len = seg_len
    if jump_cut is not None:
        cut_start, cut_end = jump_cut
        if not (0.05 < cut_start < cut_end < source_len - 0.05):
            jump_cut = None
    if jump_cut is not None:
        cut_start, cut_end = jump_cut
        output_len = source_len - (cut_end - cut_start)
    else:
        output_len = source_len
    freeze_end = min(punch_at + FREEZE_SECONDS, output_len - 0.05)
    punch_end = min(punch_at + PUNCH_HOLD_SECONDS, output_len)
    audio_ok = has_audio(clip)
    # Frame fill: a blurred, darkened cover-crop behind the WHOLE clip fitted
    # in front. A plain cover-crop threw away ~70% of a 16:9 frame, so the
    # action was cropped out; this keeps every pixel visible with no bars.
    fill = (f"split=2[bgsrc][fgsrc];"
            f"[bgsrc]scale={WIDTH}:{HEIGHT}:force_original_aspect_ratio=increase,"
            f"crop={WIDTH}:{HEIGHT},boxblur=42:2,eq=brightness=-0.14:saturation=0.85"
            f"[bgblur];"
            f"[fgsrc]scale={WIDTH}:{FIT_HEIGHT}:force_original_aspect_ratio=decrease,"
            f"setsar=1[fgfit];"
            f"[bgblur][fgfit]overlay=(W-w)/2:(H-h)/2,setsar=1")
    zoom = (f"crop=iw/{PUNCH_ZOOM}:ih/{PUNCH_ZOOM},"
            f"scale={WIDTH}:{HEIGHT},setsar=1")

    # Text overlays (pre-rendered PNGs).
    hdr_png, hdr_w, _ = _render_header_to_fit(topic)
    header_x = (WIDTH - hdr_w) // 2 if title_placement == "top_overlay" else 48
    header_y = _HEADER_Y if title_placement == "top_overlay" else 74
    overlay_delay_seconds = max(0.0, min(float(overlay_delay_seconds), output_len))

    def overlay_enable(delay: float = overlay_delay_seconds) -> str:
        return f":enable='gte(t,{delay:.3f})'" if delay > 0 else ""
    rows = _list_rows(count, labels, revealed, rank)
    credit_png = None
    if credit:
        credit_png, _, _ = render(
            [(_source_credit_text(credit), GRAY)], size=28, stroke=2.5)
    open_loop_png = None
    open_loop_w = 0
    if open_loop_text:
        open_loop_png, open_loop_w, _ = render(
            [(open_loop_text, YELLOW)], size=38, stroke=3.2
        )
    cta_png = None
    cta_w = cta_h = 0
    if cta_text:
        cta_png, cta_w, cta_h = render(
            [(cta_text, WHITE)], size=30, stroke=2.8
        )

    # Keep fixed inputs for both effect lanes.  A missing cue is a silent
    # source, not a duplicate of the same sound effect on every rank.  The
    # sentinel preserves the historical direct-call behaviour: callers that do
    # not specify a cue still get the default asset, while the edit loop can
    # explicitly pass ``None`` after all variants have been used.
    if whoosh_sfx is _DEFAULT_SFX:
        whoosh_sfx = assets.sfx("whoosh")
    if boom_sfx is _DEFAULT_SFX:
        boom_sfx = assets.sfx("boom")
    whoosh_enabled = isinstance(whoosh_sfx, Path)
    boom_enabled = isinstance(boom_sfx, Path)
    inputs = ["-ss", f"{seg_start:.3f}", "-t", f"{source_len:.3f}", "-i", str(clip)]
    if whoosh_enabled:
        inputs += ["-i", str(whoosh_sfx)]
    else:
        inputs += ["-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"]
    if boom_enabled:
        inputs += ["-i", str(boom_sfx)]
    else:
        inputs += ["-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"]
    inputs += ["-i", str(hdr_png)]
    idx_hdr = 3
    next_idx = 4
    row_inputs: list[tuple[int, int, int, int | None, int, int]] = []
    for num_png, num_w, num_h, label_png, label_w, label_h in rows:
        inputs += ["-i", str(num_png)]
        num_idx = next_idx
        next_idx += 1
        label_idx = None
        if label_png is not None:
            inputs += ["-i", str(label_png)]
            label_idx = next_idx
            next_idx += 1
        row_inputs.append((num_idx, num_w, num_h, label_idx, label_w, label_h))
    idx_credit = None
    if credit_png is not None:
        inputs += ["-i", str(credit_png)]
        idx_credit = next_idx
        next_idx += 1
    idx_open_loop = None
    if open_loop_png is not None:
        inputs += ["-i", str(open_loop_png)]
        idx_open_loop = next_idx
        next_idx += 1
    idx_cta = None
    if cta_png is not None:
        inputs += ["-i", str(cta_png)]
        idx_cta = next_idx
        next_idx += 1
    idx_silence = None
    if not audio_ok:
        inputs += ["-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"]
        idx_silence = next_idx

    graph = [f"[0:v]fps={FPS},{fill}[v0]"]
    source_video = "v0"
    if jump_cut is not None:
        cut_start, cut_end = jump_cut
        graph += [
            "[v0]split=2[cut_before_src][cut_after_src]",
            f"[cut_before_src]trim=start=0:end={cut_start:.3f},setpts=PTS-STARTPTS[cut_before]",
            f"[cut_after_src]trim=start={cut_end:.3f}:end={source_len:.3f},"
            "setpts=PTS-STARTPTS[cut_after]",
            "[cut_before][cut_after]concat=n=2:v=1:a=0[vcut]",
        ]
        source_video = "vcut"
    if enable_punch:
        # Video parts: normal -> freeze (zoomed still) -> zoomed motion ->
        # normal.  The freeze replaces source [punch_at, freeze_end] so audio
        # remains synced to a judged or curator-specified payoff.
        parts = ["pre", "frz"]
        if punch_end - freeze_end > 0.12:
            parts.append("pz")
        if output_len - punch_end > 0.15:
            parts.append("post")
        graph += [
            f"[{source_video}]split={len(parts)}"
            + "".join(f"[s{i}]" for i in range(len(parts))),
            f"[s0]trim=start=0:end={punch_at:.3f},setpts=PTS-STARTPTS[pre]",
            (f"[s1]trim=start={punch_at:.3f}:end={punch_at + 0.05:.3f},"
             f"setpts=PTS-STARTPTS,{zoom},"
             f"tpad=stop_mode=clone:stop_duration={FREEZE_SECONDS + 0.1:.3f},"
             f"trim=end={freeze_end - punch_at:.3f},setpts=PTS-STARTPTS[frz]"),
        ]
        part_idx = 2
        if "pz" in parts:
            graph.append(f"[s{part_idx}]trim=start={freeze_end:.3f}:end={punch_end:.3f},"
                         f"setpts=PTS-STARTPTS,{zoom}[pz]")
            part_idx += 1
        if "post" in parts:
            graph.append(f"[s{part_idx}]trim=start={punch_end:.3f},"
                         f"setpts=PTS-STARTPTS[post]")
        graph.append("".join(f"[{part}]" for part in parts) +
                     f"concat=n={len(parts)}:v=1:a=0[c0]")
    else:
        # Detected audio onsets do still help the cutter find a short source
        # window, but they do not authorise a visual punch or a boom.
        graph.append(
            f"[{source_video}]trim=start=0:end={output_len:.3f},"
            "setpts=PTS-STARTPTS[c0]"
        )

    # Header, then each list row (number always, label once revealed).  The
    # opening's source footage is unoccluded at t=0 — a delayed overlay adds
    # ranking context after the swipe-stopping action has already begun.
    graph.append(
        f"[c0][{idx_hdr}:v]overlay={header_x}:{header_y}{overlay_enable()}[h0]"
    )
    last = "h0"
    for row, (num_idx, num_w, num_h, label_idx, _, label_h) in enumerate(row_inputs):
        row_y = _LIST_TOP + row * _ROW_PITCH
        stage = f"r{row}n"
        graph.append(
            f"[{last}][{num_idx}:v]overlay={_LIST_X}:{row_y}{overlay_enable()}[{stage}]"
        )
        last = stage
        if label_idx is not None:
            # Vertically centre the smaller label against the big number.
            label_y = row_y + max((num_h - label_h) // 2, 0)
            label_x = _LIST_X + num_w + _LABEL_GAP
            stage = f"r{row}l"
            graph.append(
                f"[{last}][{label_idx}:v]overlay={label_x}:{label_y}{overlay_enable()}[{stage}]"
            )
            last = stage
    if idx_credit is not None:
        graph.append(
            f"[{last}][{idx_credit}:v]overlay={_LIST_X}:{HEIGHT - 96}{overlay_enable()}[cc]"
        )
        last = "cc"
    if idx_open_loop is not None:
        loop_start = overlay_delay_seconds
        loop_end = min(output_len, loop_start + _OPEN_LOOP_SECONDS)
        graph.append(
            f"[{last}][{idx_open_loop}:v]overlay={(WIDTH - open_loop_w) // 2}:"
            f"{_OPEN_LOOP_Y}:enable='between(t,{loop_start:.3f},{loop_end:.3f})'[ol]"
        )
        last = "ol"
    if idx_cta is not None:
        cta_start = max(0.0, output_len - _CTA_SECONDS)
        graph.append(
            f"[{last}][{idx_cta}:v]overlay={(WIDTH - cta_w) // 2}:"
            f"{HEIGHT - _CTA_BOTTOM_MARGIN - cta_h}:enable='gte(t,{cta_start:.3f})'[cta]"
        )
        last = "cta"
    graph.append(f"[{last}]null[vout]")

    # Audio: clip bed + whoosh at reveal + boom at the punch.
    clip_audio = "[0:a]" if audio_ok else f"[{idx_silence}:a]"
    punch_ms = int(punch_at * 1000)
    graph += _segment_audio_graph(
        clip_audio,
        source_len=source_len,
        output_len=output_len,
        punch_ms=punch_ms,
        jump_cut=jump_cut,
        include_reveal=whoosh_enabled,
        include_punch=enable_punch and boom_enabled,
        reveal_delay_ms=int(overlay_delay_seconds * 1000),
    )

    run([FFMPEG, "-y", "-v", "error", *inputs,
         "-filter_complex", ";".join(graph),
         "-map", "[vout]", "-map", "[aout]",
         "-t", f"{output_len:.3f}", *_ENCODE, str(out)])


def _ranked_retention_pool(
    topic: str, clips: list[dict], ranking_count: int
) -> list[dict]:
    """Keep the strongest retention candidates, then assign the true ranks.

    A lower rank is still the first swipe-stopping clip, not disposable setup.
    Selecting the top pool before ranking is what prevents a merely adequate
    fifth discovery result from becoming the opening of a Top 3 experiment.
    """

    if len(clips) < ranking_count:
        die(
            f"only {len(clips)} sourced clips; this experiment needs "
            f"{ranking_count}"
        )
    selected = sorted(clips, key=score_for_sort, reverse=True)[:ranking_count]
    if len(clips) > ranking_count:
        log(
            f"retention-selected {ranking_count}/{len(clips)} source candidates "
            "before assigning ranks"
        )
    climbing = rank_clips(topic, selected)
    if climbing is not None:
        selected = [selected[index] for index in reversed(climbing)]
        log("ranked retention-selected clips strongest first: #1 is the finale")
    return selected


def edit_project(project_dir: Path) -> Path:
    project_path = project_dir / "project.json"
    project = json.loads(project_path.read_text())
    clips_meta = json.loads((project_dir / "clips.json").read_text())

    if not isinstance(clips_meta, list) or not clips_meta:
        die("no clips sourced; run `rankforge source` first")

    experiment = materialize_project_experiment(project)
    project_path.write_text(json.dumps(project, indent=2) + "\n")
    topic = project["topic"]
    clips_meta = _ranked_retention_pool(
        topic, clips_meta, experiment.ranking_count
    )
    count = len(clips_meta)
    work = project_dir / "work"
    work.mkdir(exist_ok=True)

    # Play ranks in descending order.  This gives #3 the opening job, #2 a
    # stronger follow-up, and #1 the best payoff — never the old shuffled
    # progression that could open on the weakest clip in a five-item list.
    order = list(range(count, 0, -1))

    rng = random.Random(f"{project['slug']}-timing")
    captions = captions_for(project, project_dir, count)
    labels = {
        rank: _rank_label(clips_meta[rank - 1], captions[rank], rank)
        for rank in range(1, count + 1)
    }

    minimum_episode, max_episode = experiment.duration_range
    # A declared target is an editing goal, not permission to cross the
    # experiment's measured delivery band.
    target_total = min(
        max_episode,
        experiment.target_duration_seconds or TARGET_TOTAL_SECONDS,
    )
    # Rank #1 ends right after its payoff, so it should not be allocated an
    # ordinary full-length slot.  Give the earlier clips the duration budget
    # instead; that lets a 30-second episode remain inside its experiment band
    # even after its finale cuts hard and even after one safe silence jump cut.
    finale_reserve = MIN_FINALE_SECONDS
    if count > 1:
        regular_seg_len = (target_total - finale_reserve) / (count - 1)
    else:
        regular_seg_len = target_total
    regular_seg_len = max(
        MIN_SEGMENT_SECONDS,
        min(MAX_SEGMENT_SECONDS, regular_seg_len),
    )
    # Source files are frequently shorter than their planned slot.  Allocate
    # any unused budget to the other regular clips *before* rendering so a
    # 60-second experiment cannot spend minutes encoding a 59-second output.
    source_durations = {
        rank: media_duration(project_dir / "clips" / clips_meta[rank - 1]["file"])
        for rank in order
    }
    regular_lengths: dict[int, float] = {}
    regular_capacity: dict[int, float] = {}
    for rank in order:
        if rank == 1:
            continue
        duration = source_durations[rank]
        capacity = (
            min(MAX_SEGMENT_SECONDS, duration)
            if duration
            else MAX_SEGMENT_SECONDS
        )
        regular_capacity[rank] = capacity
        regular_lengths[rank] = min(regular_seg_len, capacity)

    planned_total = sum(regular_lengths.values()) + finale_reserve
    desired_total = max(minimum_episode, target_total)
    remaining = max(0.0, desired_total - planned_total)
    for rank in order:
        if rank == 1 or remaining <= 0:
            continue
        extension = min(
            remaining,
            max(0.0, regular_capacity[rank] - regular_lengths[rank]),
        )
        regular_lengths[rank] += extension
        remaining -= extension
    planned_total = sum(regular_lengths.values()) + finale_reserve
    if planned_total + 1e-6 < minimum_episode:
        die(
            "selected source clips can only yield "
            f"{planned_total:.3f}s; need at least {minimum_episode:.0f}s "
            "before rendering"
        )
    # Never let internal cuts turn a compliant plan into a too-short episode.
    # Source clips can still be shorter than planned; the measured final check
    # below remains the final guard for that genuinely unsourceable case.
    jump_cut_budget = max(0.0, planned_total - minimum_episode)
    jump_cut_removed = 0.0

    # Cold-open contract: source footage is already the first video layer at
    # timestamp 0.00; overlays add context but never precede meaningful action.
    segment_paths: list[Path] = []
    revealed: set[int] = set()
    used_sfx: dict[str, list[Path]] = {"whoosh": [], "boom": []}
    edit_manifest: dict[str, object] = {
        "schema_version": 2,
        "experiment_configuration": experiment.to_dict(),
        "reveal_order": order,
        "selected_clip_files": [meta["file"] for meta in clips_meta],
        "first_frame": {
            "content_starts_at_seconds": 0.0,
            "strategy": experiment.first_frame_strategy,
            "intro": "none",
            "overlay_delay_seconds": (
                _OPENING_OVERLAY_DELAY_SECONDS
                if experiment.first_frame_strategy == "unobscured_direct_payoff"
                else 0.0
            ),
            "opening_rank": order[0],
        },
        "pacing_contract": {
            "max_event_gap_seconds": experiment.max_event_gap_seconds,
            "hard_cuts_between_ranks": True,
            "dead_intro": False,
        },
        "segments": [],
    }

    for position, rank in enumerate(order, start=1):
        meta = clips_meta[rank - 1]
        clip = project_dir / "clips" / meta["file"]
        duration = source_durations[rank]
        opening = position == 1
        overlay_delay_seconds = (
            _OPENING_OVERLAY_DELAY_SECONDS
            if opening
            and experiment.first_frame_strategy == "unobscured_direct_payoff"
            else 0.0
        )

        nominal_len = finale_reserve if rank == 1 else regular_lengths[rank]
        actual_len = min(nominal_len, duration) if duration else nominal_len
        curated_peak = _optional_seconds(meta, "peak_seconds")
        detected_peak = curated_peak if curated_peak is not None else find_peak_seconds(clip)
        start, punch, peak, timing = _resolve_segment_timing(
            meta,
            duration=duration,
            actual_len=actual_len,
            detected_peak=detected_peak,
            rng=rng,
            opening_hook=opening,
            first_frame_strategy=experiment.first_frame_strategy,
        )
        # Remove a true audio pause at the selected cut-in.  This runs after
        # the judge/peak decision, so it cannot move the punch onto a random
        # loud sound; it simply shortens known dead air before that moment.
        segment_floor = MIN_FINALE_SECONDS if rank == 1 else MIN_SEGMENT_SECONDS
        silence_trim = leading_silence_seconds(
            clip,
            start=start,
            duration=actual_len,
            maximum=min(1.2, max(0.0, punch - 0.18)),
        )
        # Dead air comes out of the same budget as a jump cut.
        #
        # It did not, and that asymmetry is what actually sank the episode. A
        # jump cut checks `jump_cut_budget` before removing anything; the
        # silence trim removed up to 1.2 seconds per segment unconditionally.
        # Across three segments that is 3.6 seconds off a plan with no slack in
        # it, so a 35.5s plan rendered at 33.12s and died at the staging gate —
        # after every clip had been sourced, judged and rendered.
        #
        # Both operations shorten the episode, so both answer to one budget.
        # Trimming dead air is worth doing right up until it costs the slot.
        allowance = max(0.0, jump_cut_budget - jump_cut_removed)
        silence_trim = min(silence_trim, allowance)
        if silence_trim:
            start += silence_trim
            punch = max(0.15, punch - silence_trim)
            actual_len = max(segment_floor, actual_len - silence_trim)
            jump_cut_removed += silence_trim
        timing["leading_silence_trim_seconds"] = silence_trim
        timing["overlay_delay_seconds"] = overlay_delay_seconds

        jump_cut: tuple[float, float] | None = None
        # A silent gap immediately before a known payoff is the one safe place
        # to compress a source internally.  Do not cut the cold open or #1:
        # the first needs visual continuity to establish the format and the
        # last ends immediately after its earned reaction.
        if not opening and rank != 1 and jump_cut_removed < jump_cut_budget:
            detected_cut = pre_payoff_silence_cut(
                clip,
                start=start,
                duration=actual_len,
                punch_at=punch,
            )
            if detected_cut is not None:
                cut_start, cut_end = detected_cut
                available = max(0.0, jump_cut_budget - jump_cut_removed)
                cut_end = min(cut_end, cut_start + available)
                removed = cut_end - cut_start
                if (
                    removed >= 0.22
                    and actual_len - removed >= MIN_SEGMENT_SECONDS
                    and cut_end <= punch - 0.18
                ):
                    jump_cut = (cut_start, cut_end)
                    jump_cut_removed += removed
                    punch = max(0.15, punch - removed)
                    timing["pre_payoff_jump_cut"] = {
                        "start": round(cut_start, 3),
                        "end": round(cut_end, 3),
                        "removed_seconds": round(removed, 3),
                    }
        if rank == 1:
            # The final rank has earned its reaction, not an outro.  Retain a
            # 0.5–1.0 second reaction beat after the payoff, then cut directly
            # to the end/CTA.  It intentionally does not inherit the ordinary
            # five-second segment floor.
            actual_len = max(
                MIN_FINALE_SECONDS,
                min(actual_len, punch + FINALE_POST_PAYOFF_SECONDS),
            )
            punch = min(punch, max(actual_len - 0.15, 0.15))

        rendered_len = actual_len
        if jump_cut is not None:
            rendered_len -= jump_cut[1] - jump_cut[0]
        punch_effect = timing["punch_source"] in {"judged", "curated"}
        # Rotate actual source files rather than applying a random pitch to a
        # stock effect.  Once a pack runs out of distinct cues, the later cue
        # is intentionally silent.
        whoosh_sfx = assets.sfx_variant(
            "whoosh",
            seed=project["slug"],
            position=position,
            used=used_sfx["whoosh"],
        )
        if whoosh_sfx is not None:
            used_sfx["whoosh"].append(whoosh_sfx)
        boom_sfx = None
        if punch_effect:
            boom_sfx = assets.sfx_variant(
                "boom",
                seed=project["slug"],
                position=position,
                used=used_sfx["boom"],
            )
            if boom_sfx is not None:
                used_sfx["boom"].append(boom_sfx)
        timing["punch_effect"] = punch_effect
        timing["sfx"] = {
            "reveal": whoosh_sfx.name if whoosh_sfx is not None else None,
            "punch": boom_sfx.name if boom_sfx is not None else None,
        }

        revealed.add(rank)
        out = work / f"seg_{position:02d}_rank{rank}.mp4"
        log(
            f"segment {position}/{count}: rank #{rank} "
            f"(retention {score_for_sort(meta)[0]:.1f}, peak {peak:.1f}s, "
            f"punch {punch:.1f}s into segment, "
            f"effect={'on' if punch_effect else 'off'})"
        )
        _build_segment(
            clip,
            out,
            seg_start=start,
            seg_len=actual_len,
            punch_at=punch,
            rank=rank,
            count=count,
            topic=topic,
            labels=labels,
            revealed=set(revealed),
            credit=meta.get("channel", ""),
            title_placement=experiment.title_placement,
            open_loop_text=_open_loop_text(experiment.open_loop_variant) if opening else "",
            cta_text=_cta_text(experiment.cta_variant) if rank == 1 else "",
            overlay_delay_seconds=overlay_delay_seconds,
            jump_cut=jump_cut,
            enable_punch=punch_effect,
            whoosh_sfx=whoosh_sfx,
            boom_sfx=boom_sfx,
        )
        segment_paths.append(out)
        edit_manifest["segments"].append({
            "rank": rank,
            "clip": meta["file"],
            "seg_start": round(start, 3),
            "seg_len": round(rendered_len, 3),
            "source_window_seconds": round(actual_len, 3),
            "punch_at": round(punch, 3),
            "peak_seconds": round(peak, 3),
            "retention_score": score_for_sort(meta)[0],
            "opening_hook": opening,
            "open_loop": _open_loop_text(experiment.open_loop_variant) if opening else "",
            "cta": _cta_text(experiment.cta_variant) if rank == 1 else "",
            **timing,
        })

    concat_list = work / "concat.txt"
    concat_list.write_text("".join(f"file '{p.resolve()}'\n" for p in segment_paths))

    final_dir = project_dir / "final"
    final_dir.mkdir(exist_ok=True)
    final = final_dir / f"{project['slug']}.mp4"

    music = assets.music_track()
    cmd = [FFMPEG, "-y", "-v", "error", "-f", "concat", "-safe", "0", "-i", str(concat_list)]
    if music is not None:
        log(f"mixing music bed: {music.name}")
        cmd += ["-stream_loop", "-1", "-i", str(music), "-filter_complex", _final_audio_graph(with_music=True), "-map", "0:v", "-map", "[aout]"]
    else:
        cmd += ["-filter_complex", _final_audio_graph(with_music=False), "-map", "0:v", "-map", "[aout]"]
    cmd += [*_ENCODE, str(final)]
    run(cmd)

    total = media_duration(final)
    _require_episode_duration(total, experiment)
    edit_manifest["video_duration_seconds"] = round(total, 3)

    # Thumbnail from the opening hook, which is now the actual first-second
    # retention strategy rather than a separate title frame.
    first_punch = edit_manifest["segments"][0]["punch_at"] + FREEZE_SECONDS / 2
    run([FFMPEG, "-y", "-v", "error", "-ss", f"{first_punch:.2f}", "-i", str(final), "-frames:v", "1", str(final_dir / "thumbnail.jpg")])

    (project_dir / "edit.json").write_text(json.dumps(edit_manifest, indent=2) + "\n")
    log(f"final video: {final} ({total:.1f}s, {experiment.experiment_id})")
    if (OUTBOX_DIR / project["slug"] / final.name).exists():
        log("NOTE: the staged outbox copy is now OUT OF DATE — "
            f"run `./rankforge publish --project {project['slug']}` to refresh it")
    return final
