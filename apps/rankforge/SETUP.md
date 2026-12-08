# rankforge — Eevee's ranking-Shorts pipeline

Countdown-format YouTube Shorts ("Ranking FUNNIEST Pranks Ever"), produced by
Eevee's named crew driving this deterministic CLI:

| Name  | Agent id                 | Role                                             |
|-------|--------------------------|--------------------------------------------------|
| Scout | `eevee-clip-scout`      | validates recent, popular sources + provenance    |
| Remy  | `eevee-video-editor`    | builds the Short (ffmpeg) and stages private drafts |
| Ada   | `eevee-channel-analyst` | channel analytics + reports                      |

Ask Eevee "how are the agents doing?" (or ask about Scout/Remy/Ada by name)
and it reports each worker's readiness.

Format (per `docs/architecture/ranking-shorts-pipeline-specification.md`):
~30s vertical 1080x1920, 4-color title header, persistent left list that
unlocks one rank per clip counting down to #1, freeze-frame + 1.4x zoom punch
at each reviewed peak moment, whoosh/boom SFX, a ducked music bed, per-clip
on-screen source credit and full attribution in the description. Max ~5.8s of
any source clip (enforced in `rf/config.py`), with final audio normalized near
-15 LUFS and -1.5 dBTP.

Automatic discovery currently searches YouTube only and is a convenience, not
a humour judge. It strips ranking-format filler from episode titles, mixes
current-year relevance with viral/creator/vlog/challenge and newest-first
queries, deduplicates the results, and caps full metadata probes at 72 per
episode. Reviewed-manifest ingestion has been live-tested with public YouTube
and Reddit sources. It preserves each accepted source's canonical webpage URL,
platform, domain, and extractor attribution in `clips.json`.
Literal localhost, local-domain, credential-bearing, private, loopback,
link-local, reserved, and non-HTTP(S) source URLs are rejected before yt-dlp is
invoked. No other site is claimed as supported until it has passed a live
metadata-and-media test.

Every new episode also checks bounded project and outbox history by source ID
and canonical URL. A consumed clip is rejected before download, concurrent
episodes serialize source selection, and an exact video hash already present
in the outbox cannot be staged under a new slug.

For an episode that claims the clips are genuinely funny, use a reviewed
manifest containing the rank, reason, humour score, and exact setup/payoff
timestamps. Every source is then re-probed live and rejected unless it:

- was uploaded within the rolling last 365 days;
- is from a creator/channel not already used in the same episode.

YouTube and other non-Reddit sources must also:

- have at least 250,000 views or 10,000 views/day;
- have at least 0.8% likes/views when likes are available;
- come from a creator with at least 100,000 followers or have 1 million views.

Reddit does not expose equivalent view/follower metadata through yt-dlp. A
Reddit source must instead have at least 10,000 score and 100 comments; the
normalized record preserves the score explicitly as `reddit_score`.

## Ask Eevee (voice or typed)

- "Make a ranking short about the worst parkour fails" → scout + editor run,
  draft lands in `outbox/<slug>/` (private, never uploaded automatically)
- "How's the channel doing?" → analyst runs the report
- "Publish the staged short" → requires verified source rights, an exact
  SHA-256-bound approval receipt, and configured credentials

## CLI (what the agents run; you can too)

```bash
cd ~/Developer/Eevee/apps/rankforge
./rankforge new --topic "Funniest Pranks Ever" --count 5 --privacy private
./rankforge source --project <slug> --manifest manifests/funniest-pranks-ever-20260725.json
./rankforge edit --project <slug>
./rankforge publish --project <slug>                            # stage only
./rankforge approve --project <slug> --sha256 <reviewed-sha256> --privacy private
./rankforge pending --project <slug> --approval-id <receipt-id> # one exact upload
./rankforge status
./rankforge analytics
```

## Autonomous background worker

The user LaunchAgent runs independently of the Eevee window, checks every five
minutes, chooses one topic per local day, and creates two or three slots with
three-to-four elapsed hours between them. Configure exact Buffer destinations
without putting the API key in a plist or JSON file:

```bash
cd ~/Developer/Eevee
./apps/rankforge/rankforge autonomy init \
  --state-dir "$HOME/Library/Application Support/com.eevee.desktop/rankforge-autonomy" \
  --organization-id <exact-buffer-organization-id> \
  --channel-id <exact-connected-buffer-channel-id>
./script/install_eevee_autonomy.sh install
./apps/rankforge/rankforge autonomy status \
  --state-dir "$HOME/Library/Application Support/com.eevee.desktop/rankforge-autonomy"
```

The Buffer bearer credential is read from Eevee's macOS Keychain item at run
time. The client pins `https://mcp.buffer.com/mcp`, rejects redirects, and only
uses channel IDs that the live account returns.

Actual unattended posting remains fail-closed until all of the following are
present for the exact staged render:

- per-source evidence for `licensed`, `creator_permission`, or
  `creative_commons` rights, bound to the reviewed source URL;
- a stable public HTTPS media URL whose downloaded bytes match the local
  SHA-256 exactly;
- a live connected Buffer channel in the explicit allow-list.

Missing prerequisites leave an auditable blocker and make no Buffer mutation.
Once any Buffer mutation may have happened, a durable per-channel intent and
receipt journal prevents automatic retries of uncertain calls.

## What to connect when you're home

1. **YouTube upload + analytics** — follow `credentials/README.md`
   (Google Cloud OAuth client + one-time token). Credentials never bypass
   source-rights review or the exact-render approval receipt.
2. **Meme SFX** (optional) — the pipeline already uses the pack at
   `~/.openclaw/workspace/audio/` (vine boom etc.). Drop overrides in
   `assets/sfx/` as `boom.*`, `whoosh.*`, `reveal.*`.
3. **Music** (optional) — first file in `assets/music/` becomes the bed
   (currently uses the pack's `generated/music_bed.wav`). Licensed audio only.
4. **Hermes worker check** — in the Eevee app, run the Hermes
   connectivity probe; the pipeline agents use the same worker runtime with
   `terminal,file` toolsets.

## Copyright reality check (from the spec, worth rereading)

Transformation (zoom, freeze, captions, SFX, ≤6s per source) can support a fair
use argument — it does not grant permission or guarantee safety. Sources marked
`private_review_only` can render and stage locally but cannot be approved or
uploaded. Record a verified licence or creator permission before publishing;
every source remains traceable in `clips.json` and staged metadata.
