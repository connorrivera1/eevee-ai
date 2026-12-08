# Ranking Shorts Pipeline Specification

Status: Product/workflow specification
Governing document: [Monday Architecture Constitution](./monday-architecture-constitution.md)

## Purpose

This document defines the end-to-end pipeline by which Eevee, acting as chief of
staff, orchestrates a fleet of worker agents (OpenClaw-backed) to produce and
publish "ranking" YouTube Shorts autonomously, subject to human approval gates.

This is a product workflow specification. It does not override the Constitution,
the Permission and Capability Model, or the Agent Specification. All execution
must flow through Kernel-issued capability grants and Eevee's routing/approval
layer.

## Product Format

The target format is the "ranking" Short (e.g. "Ranking the funniest pranks
ever", "Ranking the worst parkour fails").

Format rules (derived from analysis of reference channel "RankZilla", 4 videos):

- Each video ranks 5-7 short clips on a single topic.
- Rank 1 is the strongest example of the theme (funniest / worst / most extreme);
  the last rank is still strong, just less so than the others.
- A PERSISTENT ranked list is displayed on the LEFT side of the screen for the
  entire video. List items UNLOCK one-by-one as each clip plays, so the viewer
  always sees the leaderboard building. This visible unlocking list is the
  signature element and the retention driver.
- Rank 1 is ALWAYS revealed LAST for payoff. (Original "shuffle the middle"
  idea is superseded: the reference channel builds a visible ascending list and
  saves #1 for the end, rather than a hidden shuffled reveal.)
- Each list item is a SHORT punchy label + emoji, not a sentence
  (e.g. "2. R.I.P ankles \U0001F635", "3. Infinite slide \U0001F976", "1. Ronaldo \U0001F929").
- Fixed header title bar at top, 4-color scheme:
  "Ranking" = white, hook word = red, subject = yellow, final word = white
  (e.g. "Ranking [Funniest] [Football] Moments").
- Optional centered pop-up graphics at reveal moments (e.g. "+$3499", value/
  score flourishes). Used on some videos, not all.
- Freeze/pause at the peak moment of each clip is confirmed and expected.
- Target length ~28-30 seconds, vertical (9:16, 1080x1920) for Shorts.
- Meme audio bed + punchy SFX stingers (vine boom, bruh, etc.) on peak moments.
- No clip is AI-generated. Clips are sourced from real creators.

### Reference Assets (build machine)

- Reference videos + frame contact sheets: `~/.openclaw/workspace/reels/`
  (channel RankZilla: football moments, beach treasure, Haaland stickers,
  water blob launches).
- Meme audio pack: `~/.openclaw/workspace/audio/` (vine_boom, bruh,
  emotional_damage, oh_my_god from Myinstants) plus synthetic fallback
  stingers in `audio/generated/`. User may add trending sounds to `audio/`.

## Fair-Use / Transformation Requirements (MANDATORY)

Every clip MUST be transformed before use. These are hard requirements, not
options. Their purpose is to (a) support a transformative-use argument and
(b) reduce automated content-match risk. They do NOT guarantee legal safety.

- Use no more than 5–6 seconds of any single source clip.
- Add funny/meme audio layered over the clip.
- Apply zoom in/out on the funny/peak moment.
- Add a freeze/pause at the peak moment.
- Burn in a rank caption providing commentary.
- The cumulative effect must make the clip a heavily modified derivative, not a
  blatant reupload.

## Source Eligibility (MANDATORY)

Discovery metadata is not evidence that a clip is recent, popular, funny, or
licensed. Before any download, the pipeline must fetch full current metadata
and fail closed when required fields are missing.

- Automatic discovery currently searches YouTube only.
- Reviewed-manifest ingestion has been live-tested with public YouTube and
  Reddit sources. Other sites are not claimed as supported until they pass a
  live metadata-and-media test.
- Accepted records preserve the canonical source webpage URL plus normalized
  platform, source-domain, and extractor attribution.
- Literal localhost, local-domain, credential-bearing, private, loopback,
  link-local, reserved, and non-HTTP(S) URLs are rejected before a metadata
  probe or media download. This literal-address check is not a claim of general
  network isolation.
- Upload date must fall within the rolling previous 365 days. Future, missing,
  malformed, or contradictory dates are rejected.
- YouTube and other non-Reddit sources must have at least 250,000 views or
  10,000 views/day. When like data is available, likes/views must be at least
  0.8%. The creator must have at least 100,000 followers, or the individual
  source must have at least 1 million views.
- Reddit sources, whose yt-dlp metadata does not expose equivalent
  view/follower counts, must instead have at least 10,000 score and 100
  comments. The normalized record persists the score as `reddit_score`.
- A finished episode uses one source per creator/channel.
- "Genuinely funny" requires review of the footage itself. A reviewed manifest
  records the ranked label, humour score (minimum 7/10), curation reason, and
  exact setup/payoff timestamps. Title keywords and audio peaks are not a
  substitute.
- Unknown reuse rights are recorded as `private_review_only`: local render and
  staging are allowed, but approval and upload are blocked.

### Risk Acknowledgment

- Fair use is a legal DEFENSE, not a toggle. Transformation strengthens the
  argument but does not make uploads safe.
- YouTube Content ID matches fingerprints automatically and ignores fair use at
  upload time. Clips may be claimed (revenue diverted) or blocked; repeated
  claims risk strikes and channel termination.
- Meme/popular audio is itself often copyrighted and heavily fingerprinted, and
  may carry MORE risk than the video clips.
- Channels in this niche are treated as somewhat disposable. Expect claims and
  rotation. This is a grind with real termination risk, not risk-free passive
  automation.

## Pipeline Stages

```
Topic (e.g. "worst parkour fails")
   |
   +-- [Scout Agent]     -> find candidates + verify date/popularity/provenance
   +-- [Review/Judge]    -> inspect footage, score humour, pick top 5 timestamps
   +-- [Editor Agent]    -> trim 5-6s, zoom/freeze on peak,
   |                        overlay meme audio + rank caption (ffmpeg)
   +-- [Assembler Agent] -> order (shuffle 2-5, force rank 1 last)
   |                        stitch into ~30s vertical (9:16) video
   +-- [Stager]          -> title, description, tags, thumbnail, SHA-256
   +-- [Publisher Agent] -> exact approval receipt -> one YouTube API upload
   |
   +-- Eevee -> present DRAFT to user -> user approves -> publish
```

### Stage Responsibilities

1. Scout Agent
   - Search YouTube automatically, or ingest reviewed YouTube/Reddit manifest
     entries, for clips matching the topic.
   - Re-probe candidates and enforce the source-eligibility policy.
   - Download only the reviewed 5–6 second excerpt when timestamps are supplied.
   - Output: candidate clip files + source metadata.

2. Judge Agent
   - Sample frames (and audio where relevant) from each candidate.
   - Score the peak/"funniest" moment and its timestamp window.
   - Select the top 5 and assign ranks 1..5.
   - Output: ranked selections with peak-moment timestamps.

3. Editor Agent
   - Trim each clip to a 5-6s window centered on the peak moment.
   - Apply zoom in/out and a freeze/pause at the peak.
   - Overlay meme audio and burn in the rank caption.
   - Output: 5 finished, transformed clips.

4. Assembler Agent
   - Order clips: shuffle ranks 2-5, always place rank 1 last.
   - Concatenate into one ~30s vertical video.
   - Output: draft Short.

5. Publisher Agent
   - Generate title, description, tags, thumbnail.
   - Stage locally without creating upload authority.
   - Refuse unknown/private-review rights.
   - Upload via YouTube Data API v3 only with a single-use receipt bound to the
     exact slug, video SHA-256, YouTube destination, and privacy setting.

## Human Approval Gate (MANDATORY, early phase)

Eevee MUST present every finished draft to the user for approval BEFORE any
publish action. Approval is not a generic boolean: it is a durable, single-use
receipt bound to the exact staged bytes, slug, YouTube destination, and privacy
setting. Rights eligibility is rechecked immediately before upload and cannot
be overridden by the approval receipt.

## Delivery Strategy (agreed approach)

Do NOT build the full autonomous factory first. Prove one clean vertical slice:

1. Take one topic and 5 human-reviewed, creator-diverse clips.
2. Build the edit + assemble pipeline that outputs a finished ~30s ranked Short
   (zooms, captions, meme audio, non-sequential ordering with rank 1 last).
3. If the OUTPUT quality is publish-worthy, automate the upstream (sourcing) and
   downstream (publishing) around it.

Rationale: if the edited video does not look good, no amount of upstream
automation matters. If it looks good, everything upstream is just plumbing.

## Integration Notes

- Workers are OpenClaw-backed subagents governed by Eevee's Kernel permission
  model. Agents may not convert model output into authority (see Agent
  Specification and Permission and Capability Model).
- The existing `EeveeWorker::YoutubeAutomation` router slot in
  `crates/monday-runtime/src/core_router.rs` is the intended integration point
  for the Publisher stage. It is currently a stub (`available: false`).
- Tooling already available on the build machine: `yt-dlp`, `ffmpeg`.
