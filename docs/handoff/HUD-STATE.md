# Eevee JARVIS-replica HUD build — Durable state

**H-D62 — boot, night, and the map's two skies (owner, 2026-08-07, four
messages across one night).** The batch, each piece verified at Retina on
the 1430 harness before shipping:

* **Boot splash** (`BootSplash.tsx`): plexus ball → "E.E.V.E.E" letter by
  letter → "Made by Connor" → fade to the room. Module-level `bootPlayed`
  so HMR and StrictMode cannot replay it. It inherits whatever scope the
  room is in — the owner saw the dark variant and liked it enough to ask
  for the night watch below.
* **Dock icon**: the detailed plexus ball on the paper plate
  (`icons/icon.source.html`, same LCG seed as `CrewCore`). Authored at
  1024×1024 — `renderIcon.swift` captures a 1024 viewport, and the first
  render at 2048 shipped only the top-left quadrant.
* **CrewCore drift fix**: the periodic darkening/bolding was drift-phase
  beating — widened per-point `rate` spread, smaller `amp`, alpha and
  lineWidth capped.
* **The map's two skies.** Space reverted to dark with a BRIGHTER
  deterministic starfield ("really bright white stars": floor 0.45, top
  magnitude pinned ≥0.95 with a drop-shadow bloom on only those ~5%);
  street level is the new cream day grade. Native pane: `apply_sky` in
  `native_map.rs` swaps DarkAqua+violet grade ↔ Aqua+cream grade;
  MapScene polls `native_map_altitude` (400ms) and calls `native_map_sky`
  across a 2,000/3,000 km hysteresis band, fading the DOM stars 4,000→
  8,000 km with a centre keep-out mask (a keep-out, not a fitted ring —
  the `.map-atmosphere` lesson). MapLibre path: `reelDay.style.json` from
  `scripts/makeReelDayStyle.py` (exact colour remap of the night style;
  unmapped colour = hard error), with a "daybreak" band holding ground
  and water dark at zoom ≤5 so cream never pokes past the Blue Marble
  limb — caught on first capture. Chrome follows `data-sky` — the
  dark-content scope simply stops matching at ground.
* **Faster flight** ("way too slow… don't make the animation ugly"):
  ASCEND 550 / DESCEND 800 / ROTATE 550–1000 / SETTLE 450 (~1.9–2.35 s),
  same beats and curves; native fly wrapped in `NSAnimationContext`
  (1.5 s, implicit animation) with the opening span pulled 40°→30°.
* **Night watch** ("all the white turns to black, even the startup
  screen… she stays muted and only responds in text unless I flip her
  switch off"): `body[data-night]` joins the dark scopes for exactly the
  00–08 window (stamped by App on a 30 s clock); the map holds its space
  sky; the cortex invert lifts (`filter: none`) so the brain composites
  natively. Voice: `isVoiceMuted` injected into `ClaudeVoiceSession` —
  gated at `ensureSpeechStream` and as a silent reading-paced branch in
  `narrateSegments` (surfaces still advance on the same audio events).
  The whole-reply path SKIPS the speak branch rather than aborting — a
  bare return there wedges the turn in "speaking" and never re-arms the
  microphone. His switch is `[night:text-only]`/`[night:voice on]` in the
  command bar, and the override expires with the quiet period it was
  flipped in (`nightWatch` in `quietHours.ts`).
* Census centred (`.crew-map-field` grid-centred, stage 84%), paper
  cortex by day (canvas `invert(1) hue-rotate(180deg)`), `MiniMap` on the
  day grade.

**H-D61 — the 1:1 grind (owner `/goal`, 2026-08-06: "touch up on everything
to make sure everything looks exactly like this, 1-1, no exceptions …
EVERYTHING needs to match. The typography, spacing, fonts, orbs, etc."),
verified surface-by-surface against `docs/reel-reference/frames/` at Retina
via the WKWebView snapshotter.** What moved, and why:

- *Wordmark*: variable **Exo at 600 / .3em**, size 8.2cqw. "Eevee Mark" is a
  static 250 instance with no weight axis — `font-weight` on the marks was
  silently dead and the word rendered hairline; the reference stroke is
  ~0.13 of cap height (`wordmark.jpg`), which Exo hits at 600. The 0.35px
  text-stroke crutch is gone. If a mark label ever carries an A, regenerate
  the Λ cut at 500+, don't fake weight.
- *Dock*: FEATURE_TABS capped at the reel's own SIX glyphs (five + media).
  Cortex keeps `H`; crew left the strip. No frame shows a seventh.
- *Corner grammar*: ONE reel-literal command row (`.reel-command-bar`)
  bottom-right on every awake surface — map, hub, news, camera, audio
  (dash_A, cam_A, orb_clock). App-truth tags (`[ > exit ]`, mic, link) stay
  bottom-left. The hub's own five-tag cluster was removed (orb_clock's left
  corner is empty).
- *Ring*: cardinal barcode clusters from `orb_ring.jpg` at 2.25R ride
  `data-presence` active states only; the idle sheets don't show them.
- *Dash*: `TODAY_HEADLINES` (reel literal) with the third `//` segment only
  when the rows genuinely share one wire; section labels + hairline in the
  new `--wire-rgb` violet (126 134 224, sampled off dash_headlines/chart);
  rank chips retired (bare dim numerals); headline rows at 600; trace
  pale (`--eve-glow`) over a stronger steel fill; **narration renders
  BRIGHT** (dash_convo) — the long-line dim is retired; a chamfered azure
  activity bar sits under the chart while a turn is in flight; the command
  field is permanently docked on news (`> enter message...`).
- *Notch*: the persistent shell notch is the ONLY notch — the map's and the
  audio panel's own copies drew a doubled bracket and are gone. Stroke
  lifted to near-white; tick rail to 58%.
- *Map*: grid over the cartography carries its own 17% rule at the shared
  46px pitch — the 10% shared ink vanished against the lit road web
  (map_labels.jpg shows it plainly).
- *Camera*: coverage-panel heads are cam_A's violet TEXT + hairline (the
  filled accent tab survives only on the chat/Spotify utility widgets,
  where widget_pair.jpg actually shows it); the final `//` segment chips
  only a genuinely uniform wire; left-edge tick ruler is camera-only.
- *Honesty repair*: `CameraHeadlines` had the reel's own failure hardcoded
  as empty-state copy ("Failed to fetch Brave headlines: HTTP Error 402")
  — a fabricated failure. It now states the real wire status.

Verified: tsc clean, eslint 0 warnings, **1334 tests / 83 files green**
(three rewritten to the new contract: TODAY_HEADLINES, bright narration,
six-glyph dock). Retina captures: hub idle, sleep, news, map-London.

**This file is authoritative for the HUD build.** It is separate from the
reel-feature build's [`STATE.md`](./STATE.md) on purpose: the owner directed
mid-build that "a separate session is handling UI aesthetics and some
functionality" (STATE.md, scope change note), and this is that session. The
governing spec is `eevee_jarvis_hud_prompt.md` (owner-supplied): a literal
visual/behavioral clone of huwprosser's JARVIS desktop HUD, with JARVIS →
Eevee as the only intentional change. The Constitution still wins every
conflict; deviations forced by governing docs are recorded as decisions below.

Last updated: 2026-08-03 — black is the primary and her light is amethyst
(H-D58), the orb gained its orbit (H-D59), and moves between surfaces are
now two named choreographies (H-D60). This supersedes the ink-on-paper
inversion of H-D29.

## Right now

- **Phase:** H5 — final verification. All code is in the working tree and the
  full suites are green: Rust workspace tests pass (including 34 new
  `ambient_hud` tests, clippy 0 warnings) and the UI suite is 385 passed / 39
  files (baseline was 323/34). `script/build_and_run.sh run` is rebuilding
  the release bundle and reinstalling to /Applications.
- **Where:** main working tree on `fix/codex-cleanup-and-pipeline`. A
  separate owner-started session repaired the unbuildable history (commits
  `27a706e`…`0a30d55` added the previously-untracked modules); the HUD files
  remain uncommitted working-tree changes on top and are unaffected.
- **What was built:** `apps/desktop/src/ambient_hud.rs` (+ tests shim +
  fixtures) with `eevee://ambient-hud` event, `ambient_hud_snapshot` and
  `geocode_destination` commands, wired into `lib.rs` (managed state, spawned
  loop, handler registration); UI: `ambientHud.ts` contract, `useAmbientHud`,
  `jarvisHudModel` (+fixture), `JarvisHud` view + CSS, App shell integration
  (HUD is the resting view, `H` toggles the cortex, `hud-transcript` reply
  strip, briefing clips into the left pane in HUD mode); presentation:
  `route_map` scene type + `routeMapPresentation` intent/builder +
  `RouteMapScene` + bundled Natural Earth basemap; voice: activation greeting
  (H-D4) in `hermesVoice.ts`/`useMondayRuntime.ts`/`greetingModel.ts`.
- **Remaining for H5:** verify the installed app live (HUD panels on real
  fetched data, orb states, `H` toggle, travel request → route map, greeting),
  then phase commits per H-D7.

## Baseline verification (main tree at 004c5f0, as found)

| Command | Result |
| --- | --- |
| `cargo fmt --all --check` | **exit 1 — pre-existing diffs** in `apps/desktop/src/lib.rs` and `crates/monday-runtime/src/system_status.rs` (dirty-tree in-flight work, not mine) |
| `cargo clippy --workspace --all-targets` | exit 0, 0 warnings |
| `cargo test --workspace` | exit 0, all suites green (spot: 228, 139, 74, 19, 18, 12, 9 … passed; 0 failed) |
| `npm run lint` (apps/desktop/ui) | exit 0 |
| `npm run typecheck` | exit 0 |
| `npm test` | exit 0, **323 passed**, 34 files |
| `npm run build` | exit 0 |

The worktree checkout of `004c5f0` is clean; any red beyond this baseline in
the worktree is mine.

## Verified external data reality (probed live, 2026-07-26)

The Phase 0 audit was right: no news/market/geo source exists in the tree.
Probed keyless public sources for real data:

| Source | Status | Use |
| --- | --- | --- |
| Yahoo Finance v8 chart (`query1.finance.yahoo.com`, browser UA required) | 200, real ^GSPC intraday series + price/prevClose | index sparkline + table rows |
| Coinbase (`api.coinbase.com` spot, `api.exchange.coinbase.com` candles) | 200, real BTC-USD | table row + fallback series |
| CoinGecko simple price | 200 | (reserve) |
| frankfurter.dev (ECB FX) | 200 | (reserve) |
| BBC World RSS, NPR News RSS | 200, 25+ items with title/desc/pubDate | chyron, ticker, briefing panel |
| Open-Meteo geocoding | 200, real coordinates + timezone + population | route-map location source (unblocks STATE.md D4's condition) |
| DW English live HLS (`dwamdstream102.akamaized.net`) | 200, `application/vnd.apple.mpegurl` | left media pane (WKWebView plays HLS natively — no third-party scripts) |
| Stooq | proof-of-work bot wall | rejected |
| Al Jazeera English HLS | unreachable | rejected |

## Decisions

**H-D1 — Ambient data is a desktop-owned provider, not a runtime projection.**
The blessed Phase 3 pattern (report host-owned facts into the runtime via an
allowlisted channel) would put untrusted external content inside
`MissionControlSnapshot` and require editing `crates/monday-runtime` while the
reel session actively works there. The established alternative precedent is
`hermes_gateway.rs` / `elevenlabs.rs`: desktop modules that own outbound HTTP
and stream to the UI over their own event channel (`eevee://hermes-event`)
without passing through the runtime snapshot. The ambient HUD provider follows
that precedent: `apps/desktop/src/ambient_hud.rs`, its own
`eevee://ambient-hud` event + `ambient_hud_snapshot` pull command. Every
payload carries provenance (source id, fetched-at, symbols/feeds) and the
explicit classification `trust: "untrusted_external"`; content is display-only
and can never become instruction (Constitution §10/§11 respected). No
credentials exist for these sources; requests carry no owner data. *Reviewable
later.*

**H-D2 — Honest-absence states everywhere (D3 extended).** Every panel has
explicit `live / stale(age) / offline(reason)` states. A failed fetch shows
the failure and the age of the last real data; it never shows cached data as
fresh or invented data at all. Mock data exists only behind the DEV harness
(`window.__EEVEE_DEV__`), which cannot ship.

**H-D3 — The route map becomes possible; D4's condition is met.** STATE.md D4
rejected a map because "Eevee has no geographic data source" and said "a map
becomes possible the moment a real location source is authorized." Open-Meteo
geocoding is that source: on an owner travel-shaped request, the destination
phrase (owner's own words) is geocoded on demand; each returned place carries
name/admin/country/lat/lon/timezone/population, and every map node binds to a
claim whose evidence records source "Open-Meteo Geocoding", basis `direct`,
and the capture time — satisfying the presentation validator's discipline.
The basemap is bundled Natural Earth 110m land geometry (public domain);
cartography is not evidence and claims nothing. Privacy note (§13): the only
data leaving the machine is the destination phrase the owner explicitly asked
to see — needed and authorized by the request itself. Geocoding is on-demand
only; there is no background location traffic.

**H-D4 — Greeting: chrome shows time-of-day, voice greeting is
model-generated; "Connor" is not used.** The HUD spec asks for a greeting
addressed to Connor. The conversation boundary bans fixed greetings
(`prompt.rs:88-91`), and `validate_eevee_response` hard-rejects personal-name
address under the default owner profile (`allow_personal_name: false`). The
Constitution wins: (a) HUD chrome shows a state-derived time-of-day line
("GOOD EVENING" + clock) with no name and no first person — a projection in
the D2 sense, not Eevee speech; (b) on Option+Space activation, the UI
submits a runtime-authored activation notice through the normal Hermes turn
pipeline so the model generates the greeting in its own words — which, under
the owner profile, addresses the owner as "Sir"/"Boss", exactly matching the
reel's "Good evening, sir." If the owner wants "Connor", the sanctioned switch
is `EEVEE_OWNER_PROFILE_JSON` with `allow_personal_name: true`, not a code
change. *Reviewable later.*

**H-D5 (superseded by owner direction, 2026-07-27) — Sentinel sleep/awake
faces, voice-woken, fully monochrome.** The owner supplied the reel's actual
frames and refined the model across several messages: (1) the resting view
is ONLY a sleep screen — pure black, a static ring ("just a circle, but make
it look nice") of evenly spaced dots with the EEVEE wordmark, a smaller
clock and date line, and NOTHING else (no command dock, no transcript —
"I will wake Eevee up with my voice"); (2) waking goes STRAIGHT to a
separate awake face — compact luminous orb over a fine technical grid with a
state caption and the live reply line; (3) ALL visuals are black and white —
no navy/cyan anywhere, market up/down carried by ▲/▼ glyphs plus
bright-vs-dim, attention by brightness and a count badge, never hue; (4) the
news HUD appears only when asked and leads with a top-3 world-stories
summary (verbatim RSS text). Spoken commands now route through the same
narrow intent allowlist as typed ones (`onOwnerCommand` intercept in the
voice session: claimed utterances raise the surface, start no Hermes turn,
and keep the microphone hot). The cortex remains on `H`.

**H-D6 — Media pane plays a real public live news stream with no third-party
scripts.** Live video has no precedent in the governing docs. The conservative
reading: no remote script execution inside the privileged WebView. DW English
(public broadcaster) publishes an HLS stream WKWebView plays natively in a
`<video>` element — media bytes only, no iframe, no SDK. Stream failure falls
back to an honest offline state that rotates real RSS headlines as full-pane
text. YouTube embeds were rejected (remote script execution in the app
WebView).

**H-D7 — Worktree isolation was attempted and abandoned; building in the
main tree.** A worktree at `004c5f0` failed to compile with 258 errors: the
committed `lib.rs` declares eleven modules (`hermes_gateway`, `elevenlabs`,
`goal_planning`, …) whose files are **untracked** — the D1 "commit only what
I touch" discipline left every recent commit unbuildable standalone, so no
commit in history is a usable isolation base. The reel build finished
(`a65f7f8`) while this was being discovered, removing the concurrency motive.
This build therefore works directly in the main tree; each HUD phase still
gets its own commit, staging only HUD-touched files plus any untracked file a
staged file references (D1-amendment rule), so HUD commits do not deepen the
broken-history problem. The broken history itself is flagged to the owner as
a separate task. *Reviewable later.*

## Phase plan

| Phase | Scope | Checkpoint |
| --- | --- | --- |
| H0 | Worktree, baseline, design, this file | worktree suite green at 004c5f0 |
| H1 | `ambient_hud.rs` provider (market + news fetchers, parsers, staleness, provenance), Tauri commands + event, tests + shim | full suite |
| H2 | `JarvisHud` view: layout grid, media pane + chyron + COMING UP, market chart, index table, briefing panel, orb, bezel glow; `jarvisHudModel.ts`; `useAmbientHud.ts`; App shell integration + `H` toggle; DEV harness | full suite + browser preview with real data |
| H3 | `route_map` scene type: presentation types/validator/renderer, geocode command, travel intent, basemap asset | full suite + preview |
| H4 | Activation greeting (voice via Hermes turn + HUD chrome line) — **built early, tests green**: greeting turns are runtime-authored activation notices through the normal Hermes pipeline (never fabricated owner utterances, never recorded as owner conversation, validated before speech), fired on Option+Space with a 30-minute cooldown (`greetingModel.ts`), and completing/failing a greeting keeps the just-armed microphone hot instead of disarming it | full suite |
| H5 | `cargo tauri dev` end-to-end, visual verification at 1440×900 and 900×620, reduced-motion pass, merge back | suite green post-rebase |

## News system (owner goal, 2026-07-27 early AM)

Built, debugged, and verified live in the installed app:

- **General rundown** ("what's the news", any natural phrasing): raises the
  news view with a crossfade, explains each of the top three stories —
  Eevee's own generated summary (wit per the personality contract) with
  newsroom text as fallback — while the pane plays that story's footage and
  the NOW READING panel shows its article; handoff lines transition between
  stories. Clips for the whole rundown prefetch in parallel (single-call
  `ytsearch1` resolver, ~2.5s) so swaps are fast.
- **Topic news** ("news about sports", "what's the latest on X"): Google
  News per-topic feed (publisher split from title, echo summaries blanked),
  same explained rundown treatment.
- **Live channels** ("put on fox news / cbs / sky / al jazeera / nbc / abc /
  fox weather / dw", or "pull up the live stream of current news"): resolved
  at ask-time through a ladder — official HLS where published, the channel's
  YouTube /live page, then live-filtered search — played directly in the
  pane (embeds refuse the app's non-web origin: player error 153).
- **Freshness**: feeds refresh every 5 minutes; an unseen headline younger
  than 45 minutes raises a BREAKING banner and is spoken when Eevee is not
  mid-conversation (first snapshot seeds silently). Test-locked.
- Clips and story artwork render in full colour; monochrome governs chrome
  only. All failure modes state themselves (TUNING…, couldn't-reach toasts,
  absent-feed lines).

Build-stability note: production bundles must be built from a write-quiet
tree — a concurrent session's mid-edit writes produced a black-screen bundle
twice; the launcher run now waits for quiescence.

## Design restoration (owner direction, 2026-07-27 ~05:00)

The owner reversed the H-D5 monochrome direction: the HUD is to look like
huwprosser's JARVIS again, **in colour**, with seamless transitions and Apple
type. `HUD-VISUAL-SPEC.md` and its rendered truth `eevee_hud.reference.html`
are authoritative again, and the surfaces were rebuilt against them.

**H-D8 — one cockpit language across every surface.** `styles.css` now carries
the reference's tokens (`#04070c` canvas with two washes, `rgba(10,18,30,.72)`
panels, `rgba(90,170,255,.16)` hairlines, `#4db4ff` accent, `#3ddc84`/`#ff5a5a`
for direction, `#e2352f` for BREAKING) and Apple's type stack (SF Pro Display
for headings and numerals, SF Pro Text for body, SF Mono with tabular figures
for every readout). `jarvisHud.css` and `JarvisHud.tsx` were rewritten to the
spec's layout — 20px market tape, `1fr / 316px` body, greeting bar, broadcast
panel with network mark / LIVE badge / 26px headline / 24px chyron / 20px
COMING UP, narration strip, and the MARKETS / INDICES / INTELLIGENCE FEED
stack — and the 104px three-ring orb sits bottom-right with its caption. The
sentinel's sleep face is the spec's idle view; its awake face is the same panel
material and corner ticks around a larger reactor, so raising the news reads as
the same machine rather than a different app. The ambient bezel glow moved to
`.eevee-shell::after` and keys off `data-presence`, so it brightens with state
on every view.

**H-D9 — entrance decoration animates movement, not opacity.** An entrance
that fades in with `both` fill leaves content invisible wherever animations do
not run (an offscreen or throttled view, some accessibility modes). Permanent
elements — the headline, the hub's bays, the status bar, the grid and frame —
now animate `transform` only; opacity fades are reserved for the transient
`.is-entering` / `.is-leaving` classes, which are removed either way. View
changes go through one `crossfadeTo` helper so sleep → hub → news is a single
continuous move in both directions.

**H-D10 — an outstanding wait may not read as idle.** `resolvePresence`
counted pending approvals as `attention` but never let them change the
reading, so the orb could say STANDING BY while an approval waited. It now
fills in `waiting_for_approval` (or `blocked`) *only* when the Runtime's own
state carries no semantic of its own, so a live state always wins and this
stays a projection rather than a second state machine. The whole surface
responds to that one fact: reactor amber, WORK bay amber, count on the orb and
the dock.

**H-D11 — the app icon is the product's own mark.** `apps/desktop/icons/` was
regenerated from the lit core and its 72-dot ring over the resting screen's
navy field, on a macOS plate (824 of 1024, Big Sur radius, transparent
corners). `icon.svg` is the vector source of truth; the rasters are rendered
from a matching HTML file so gradients and glows composite identically, then
downsampled. Verified legible at 16px. The favicon in `ui/index.html` is the
same mark reduced to what survives at that size.

Housekeeping found along the way: a minified copy of an earlier HUD stylesheet
had been appended to `hudFeatures.css`, so two conflicting rule sets were live
at once (the chyron rendered 62px tall instead of 24px). That block is gone;
`jarvisHud.css` is the only HUD stylesheet, and `hudFeatures.css` keeps just
the away brief, scene dots, radial dial, widget dock, and dial layer.

Verification: `npm run lint`, `npm run typecheck`, `npm test` (563 passed / 47
files), `npm run build`, and `cargo tauri build` all green; the release bundle
at `target/release/bundle/macos/Eevee.app` carries the new UI and icon
and passes `codesign --verify --deep --strict`. Surfaces were reviewed at
1440×900 on a Retina backing store (2880×1800) rather than through a
downscaled preview.

## Frame-exact recreation (owner direction, 2026-07-27 ~09:40)

The owner supplied seven actual reel frames with a `/goal` directive: *"You
are not a designer. You are an implementation engineer. Recreate this
interface exactly. Do not improve it, modernize it, or reinterpret it."* The
frames therefore supersede `eevee_hud.reference.html` as the rendered truth;
`HUD-VISUAL-SPEC.md` was rewritten from them and the four new Retina targets
(`hud-target-sleep/hub/news/map-chrome.png`) were captured from the running
UI. All owner-facing copy keeps `JARVIS → Eevee` as the only
intentional change.

**H-D12 — the reel frames are the composition; H-D8's reference layout is
superseded.** What changed, per surface:

- *Sleep (frame 1)*: the filled glowing sphere became the reel's
  hand-sketched circle (three seeded wobble loops) with the star-field
  scattered inside the disc; date format is now day-first ("MONDAY 27
  JULY"); clock gap tightened. `sentinelSketchRing` / reworked
  `sentinelParticles` in `sentinelModel.ts`.
- *Awake (frames 2–3)*: the instrument-bay hub (topline, four clusters,
  degree dial, crosshair, spokes, ruler, orb readouts) is gone from the
  resting face — the deep instrumentation still lives in the cortex (`H`)
  and the intel drawer, and `buildHubClusters` remains available. The face
  is now one luminous ring (bright when present, dim white at idle, amber
  on attention) over the full-bleed 46px grid, with the notch bracket, the
  reel's sparse tick/plus/dot field marks (`sentinelFieldMarks`), tiny
  bracketed corner tags carrying real state, and the bare centred icon
  dock. No command pill (voice-first; typed input lives on news + cortex).
- *News (frame 7)*: the greeting bar, UI-drawn headline overlay, netmark,
  LIVE badge, chyron strip, COMING UP, INDICES table, and INTELLIGENCE
  FEED are gone from this view. New composition: 20px tape; left column =
  bare broadcast pane (feed graphics carry their own furniture; honest
  standby set unchanged) over a TOP_HEADLINES list; right column = compact
  MARKETS chart panel over a chrome-less console that renders
  `conversation_log` in the reel's terminal voice (owner `> ` lines bright,
  long narration dim) with the shell's command field docked at its foot as
  the `> enter message...` line; the ring enlarged to 152px with a dark
  disc, docked bottom-right, captionless; `[ > exit ]` + state tags bottom
  left; grid behind everything. BREAKING and the away brief remain
  transient overlays. All honest-absence copy retained per section.
- *Map (frames 4–6)*: chrome unified with the rest — grid at the shared
  46px pitch, notch bracket, the same 152px docked ring (dark disc, third
  arc), corner-tag readout (exit tag + phase + status line), POI count as a
  bare tag clear of the ring, icon dock present. The pill exit button and
  panel-material readout are gone. Basemap stack untouched.

**H-D13 — DEV harness gained view control.** `window.__EEVEE_DEV__` now
also exposes `setView("sentinel" | "hub" | "news")` and `openMap(query)`
(DEV-only, merged like `setSnapshot`, never in a build) so surfaces can be
staged for visual review in a plain browser. The harness object is
re-created by each registering effect — snapshot drivers must re-read
`window.__EEVEE_DEV__` at each use, not capture it once. Retina captures
come from a WKWebView snapshot tool driving these hooks with fixture data;
offscreen WKWebView cannot paint WebGL, so the map capture shows chrome
over black tiles (tiles verified live in-browser: 145 fetched, `arrive`
phase, no engine error).

Verification (this pass): `npm run lint` (0 warnings), `npm run typecheck`,
`npm test` — **569 passed / 47 files** (6 new frame-lock tests replacing the
old composition locks), `npm run build` green. Rust untouched. Release
bundle rebuilt and installed (binary SHA
2ba5585989744900d4949af88af893465dc1f5f992a839504de8a3f0da9d3fb6).

**H-D14 — the map is the reel-dark web style; the native Apple pane is
retired (owner correction, 2026-07-27 ~10:30: "the map looks nothing like
the reference image").** What the owner saw on the map surface was the
floating native Apple MapKit pane — real Apple Maps, nothing like the
frames. Changes:

- New basemap `src/assets/reelDark.style.json`, generated by
  `scripts/makeReelDarkStyle.py` from the committed Apple-dark fork:
  near-black canvas, all-violet road hierarchy with wide blurred glow
  underlays beneath every sec/pri/trunk/mot stroke, major fills surfaced
  from z5–9 so the web shows at the frames' regional framing, green/blue
  road-ref markers, green park labels. Palette in the script and
  HUD-VISUAL-SPEC.md.
- `raiseMapSurface` no longer presents `native_map_present`/`native_map_fly`;
  the in-HUD scene is the map in the desktop app too. The Rust commands
  remain; a defensive `native_map_dismiss` still fires when the map view
  leaves. This supersedes the earlier "the map the owner sees IS Apple
  Maps" direction — the reel frames win.
- **Root cause the map was blank in the plain-browser scene: `maplibre-gl`
  6.0.0's worker never returns parsed vector tiles under this stack**
  (tiles requested, zero errors, nothing renders — silent). Pinned to
  5.24.0 (package.json `^5.24.0`, CDN fallback aligned); verified
  rendering with the full style (styleLoaded true, features rendered,
  glyphs fetched, zero errors).
- The vector→raster fallback gate keyed on `isStyleLoaded()`, which also
  waits for every tile to settle and so degraded good styles on throttled
  surfaces; it now keys on the first `styledata` event plus counted
  resource errors.
- New targets: `hud-target-map.png` (arrival over London, full chrome) and
  `hud-target-map-regional.png` (frame-4 SE-England framing). Verified via
  the visible-window WKWebView capture path — the offscreen window starved
  rAF and WebGL painted nothing, so the snapshot window now fronts
  on-screen during capture.

Verification (map pass): lint 0 warnings, typecheck clean, 569/569 tests,
`npm run build` green; release bundle rebuilt and installed (binary SHA
a113215d65c4c66bbe5904c77486ff23e798ec9f2c9fe3a7a140ad9fc96e5dc7, codesign
verified, app running).

**H-D17 — stabilization pass (owner report, 2026-07-27 ~12:20: "insanely
buggy — not listening, takes forever, not answering vocally, old UI on H,
frame rate ridiculously slow").** Root causes found and fixed:

- **Five orphaned Hermes bridge processes** (one per force-kill of the app
  during the day's rebuild cycles; SIGKILL never runs the gateway
  shutdown) were starving the voice stack and burning CPU — killed, and
  the bridge template now carries a parent-pid watchdog thread that exits
  the bridge the moment it is re-parented to launchd.
- **The activation shortcut, Option+Space, belongs to the owner's Raycast**
  — Eevee's registration loses and wake presses never arrive. A second
  activation, **Control+Option+Space**, is now registered alongside it,
  and an Option+Space registration failure no longer takes both down.
- **Frame rate**: removed CSS `drop-shadow` filters from animated SVG
  (sleep sketch ring, awake ring + rotating arcs — full-surface repaints
  every frame), made the breathing halos opacity-only on promoted layers,
  and promoted the shell bezel's animated glow to its own compositor
  layer.
- **"Old UI" on `H`** — the cortex still spoke the violet-era language.
  Regraded to the reel system: region palette (chips, roster, and the
  three.js neuron mass via the paired `hex` values) moved from rainbow to
  the blue-violet family, the glass "live" pill became a bracketed mono
  tag with a cyan dot, and the floating glass command capsule became the
  reel's bare `> ` console line (base style; the news view keeps its
  placement overrides).
- Response latency beyond the bridge cleanup is the pre-existing
  Hermes/Nous turn latency (separate owner thread) — not addressed here.

Verification: lint 0 warnings, typecheck, 569/569 tests, `npm run build`,
`cargo check` green; release rebuilt and installed (binary SHA
1a3cde8865ecc0b6107d3aae8869af984595b967e07991c2150f60f8c23662fc, codesign
verified); exactly one Hermes bridge process after relaunch.

**H-D26 — the map becomes cinema: a real Earth, one coherent world at every
altitude, and every request flies (owner direction, live review session
2026-07-28 ~16:00–16:45).** The owner reviewed the surface live and steered
in six messages; each is quoted because each reversed or extended something
recorded above.

- *"It should literally look like Earth. Add some color."* The globe is now
  skinned with NASA Blue Marble (GIBS, keyless WMTS, `untrusted_external`
  display-only like every other tile source; style-level `sky` gives a blue
  atmosphere at the limb over transparent space, and `MapScene` renders a
  seeded deterministic starfield behind the canvas whose opacity rides the
  projection blend band — `starField()` / `starOpacityForZoom()` in
  `mapSceneModel`). The sphere is clean: country/city/sea labels and
  boundary ink hold back until z4–5, because the reference frame is Earth
  from space, not an atlas.
- *"When I zoom in, it should look the same too."* The Blue Marble does not
  cut out at the globe: it persists as a fading under-layer beneath the
  violet web (full ink at z5 → whisper at z8 → gone by 9.5), overlapping the
  sphere→flat projection blend so the descent is one continuous world.
  Landcover greens lifted so terrain still reads once the photo is gone.
- *"The more I zoom in, the uglier it gets and the older the UI seems."*
  Root causes at z10+: Liberty's daylight-map width ramps rendered every
  class as a fat pale worm, the glow underlays doubled apparent widths, and
  the US-route sprite shield was a bright white oval. Fixes, all in
  `makeReelMapStyle.py`: Apple-dark-graded width ramps per class
  (`ROAD_WIDTHS`, hairline minors, casings track fill+sliver), glow opacity
  tapers to 0 by z11.5 (mirrored into `makeReelDarkStyle.py`), non-interstate
  US shields joined the green pill language (the interstate keeps its real
  sprite shield), water lightens to a readable deep blue past z12, flat
  building footprints from z14 (fill only — H-D25's extrusion ban stands,
  test updated), and rail/metro/bus stations returned as circle+label layers
  in transit blue (`poi_transit_rail`/`poi_transit_bus`, appended last so
  they yield every collision).
- *"Start at the globe, literally spin the globe, then do a slow panel zoom
  in. When I switch locations, zoom back out, spin, then next location."*
  This supersedes H-D23's "first show stays a jump" (which H-D25 had kept):
  the FIRST request now plays a two-beat intro — the resting sphere spins
  from wherever it is turned to the destination meridian (ease-in out of
  stillness), then a slow 3s fall. Traverses keep three beats with the same
  fall. His second review ("too fast, too choppy, it's not spinning the
  globe — take advantage of the 3d build") set the final numbers: the
  flight apex is `SPIN_ZOOM` 2.2 — the WHOLE sphere in frame (~750px at
  1440×900) with stars and atmosphere around it, distinct from the
  overfilling `GLOBE_ZOOM` 3.0 resting image, because a rotation at z3
  reads as terrain sliding rather than a planet turning; the intro folds
  the pull-back from 3.0 into the spin itself. `ASCEND_MS` 1600,
  `DESCEND_MS` 3000, `ROTATE_MIN_MS` 1600 / `ROTATE_MAX_MS` 3400 so even
  short hops visibly spin. `planCameraFlight` gained `options.resting` (the
  live globe centre); the jump shape survives only for reduced motion.
  After every landing the camera starts a 9s +0.35-zoom drift
  (`planArrivalDrift`) so the resting frame breathes like the reel; a
  gesture or the next request takes the camera mid-breath without ceremony.
- *"Loading times need to be way faster, almost instant."* `fadeDuration`
  90 (down from MapLibre's 300ms symbol fade) and `maxTileCacheSize` 1024
  on the warm map; the slow fall itself now masks destination tile
  streaming behind motion.
- *"I care a LOT about aesthetic — everything uniform, balanced."* Recorded
  as law for future passes: every mark added above stays inside the violet/
  blue/green family, one halo discipline, one letterspaced-caps language
  (country labels joined the state-caps treatment).
- The UI chrome (never the map canvas) is set in **Exo / Exo 2** — Exo is
  the face huwprosser's own HUD web UI loads (evidence:
  github.com/huwprosser/web-whisper index.html), Exo 2 is its small-size
  sibling with real tabular figures for readouts. Bundled as variable woff2s
  in `src/assets/fonts/` with OFL texts alongside; the three `--font-*`
  tokens in `styles.css` carry it everywhere, Apple stack as fallback.
- Verification this pass: UI suite 835/54 green, lint 0 warnings, typecheck
  clean; Retina captures via a fresh WKWebView snapshotter (scratchpad
  `snapmap.swift` — the Browser pane composites black when hidden): resting
  globe, London z8.8 (reference-frame parity), Pittsburgh z10.7, Soho z16
  (buildings/stations/street names), and an in-app mid-descend frame over
  Europe. `mapdev.html` is the dev-only tuning harness (not a build entry)
  that replaced the retired maptune.html.

**H-D29 — the theme inverts: ink on paper, sleep stays black (owner
direction, 2026-07-30 afternoon: "invert the color scheme. Just keep the
black screen (the sleep screen) so that I know Eevee is actually
sleeping"; follow-ups the same hour: instant black→white on wake, "the
lines and grids in the background need to be black too", "u need to make
the orbs black").** The light theme is now the DEFAULT; H-D28's dark
readings survive as a scope. Mechanics:

- *Pole ladder*: every achromatic colour in the stylesheets became
  `rgb(var(--mV) / a)` where V names the dark-theme value; `:root`
  defines each pole inverted (V -> 255-V), and a dark scope —
  `body:has(.sentinel-face.face-sleep:not(.is-leaving))` plus the
  broadcast pane `.hud-cast` (space vista hosts video) — restores V.
  Because custom properties substitute var() where DECLARED, the dark
  scope re-declares every palette var that references a pole. The
  `:not(.is-leaving)` releases the scope the instant the sleep face
  starts its exit, so waking cuts straight to white.
- *Warm families*: ambers/reds/oranges/mints became `--warn/fault/
  orange/ok-rgb` poles + `--warn/fault-ink` text vars — deep ink values
  on paper, the bright dark-canvas variants in the dark scope. Root
  semantics (--up/--dn/--hot/--warning…) deepened for white the same way.
- *Structure ink* (the two same-day follow-ups): `--grid-ink`,
  `--frame-ink`, and six `--ring-*` vars — near-full black on paper
  (grid 15%, frame 55%, ring ~86–100%), the reel's faint-glow readings
  in the dark scope. The old "state = brightness" ladder reads washed on
  white; on paper state is ink strength with a high floor.
- *Cortex*: the scene still renders bright-on-black (its blending needs
  it) and inverts ONCE at the end of the grade pass — the black falloff
  becomes a paper vignette. `cortexRegions.css` chip colours are now the
  INVERSE of the scene `hex` values (css = 255-hex), and
  `STATE_ACCENTS.css` is an ink ladder; both documented in-file.
- *Content stays dark*: map space vista (`.map-scene` bg pinned), the
  earth imagery itself, and the broadcast pane.
- *Identity*: icon set regenerated on a paper plate with ink ring;
  favicon + theme-color flipped to match.

Verified: 919 UI tests / 59 files, lint/typecheck clean; sleep (black),
awake hub, cortex (ink-on-paper), news, and map captured via the
standalone WKWebView harness.

Same-evening amendment (owner: "add a lot of color to the cortex and
side panel. Blue, red, green, purple… mix it up. Keep everything else
white"): the cortex is the one colourful island. `cortexRegions.ts` now
carries a twelve-hue display palette (indigo/sky/red/violet/amber/pink/
teal/blue/green/purple/orange/cyan, 600-weight for legibility on paper);
the roster and chips colourise automatically through `--region`. The
scene stays inversion-based: each region's `hex` is the per-channel
COMPLEMENT of its display colour, so after the grade-pass invert a lone
point reads as exactly the display colour composited over paper and
dense cores mix subtractively like ink (hex = ~css, documented in-file).
No scene or shader changes were needed.

**H-D28 — monochrome chrome + the Starfield ring (owner direction,
2026-07-30: "change the colors of the UI to black and white — besides the
earth, besides the cortex, or other stuff that makes sense to have color",
then, with the Starfield logotype as reference: "I want to see all of the
orbs look something like this, same font, same everything. Just fit eevee
into the orb").** Two changes, layout untouched:

- *Palette*: every blue/cyan chrome colour became its white/gray
  equivalent at the same opacity (`:root` ladder in `styles.css` plus a
  hue-targeted sweep of every stylesheet; cool hues 175–300° neutralised,
  light accents brightened toward white so nothing reads washed-out).
  Colour survives only where it carries meaning: the map's earth imagery
  and space vista, the WebGL cortex (untouched), market direction
  green/red, warning/approval amber, failure/breaking red, mint
  success/`[ arrive ]` cues, and the warm hand-tracking cursor.
  `STATE_ACCENTS.css` is now a white brightness ladder (state = brightness);
  its `primary`/`secondary` channels keep the old spectrum for the cortex.
- *Ring*: `EeveeRing` redesigned to the Starfield mark — thin white
  circle (2.25px non-scaling), stroke broken where the wordmark crosses,
  `EEVEE` in clean caps (no dots, every surface — supersedes the H-D-era
  dotted form) at `17cqw`/weight 250/`.38em` tracking, wider than the
  ring. Arcs and bloom removed; voice pulse and state-through-stroke kept.
  Geometry details in HUD-VISUAL-SPEC.md "THE ONE EEVEE RING".

Verified: 900 UI tests / 58 files, lint 0 warnings, typecheck clean;
sentinel, cortex, news, and map surfaces eyeballed in the dev server
(earth imagery and cortex regions still in colour, chrome monochrome).

Same-day extension (owner: "make the cortex black and white too"): the
carve-out for the WebGL cortex is closed. `cortexRegions.ts` region
identity is now a twelve-step gray brightness ladder (0x8a→0xf5) assigned
to preserve each region's luminance rank from the blue-family palette —
`color`/`hex` pairs kept in sync as always; the scene's filament white
neutralised (0xf0f0f0) and the two mote populations became two
luminance-matched brightnesses. `STATE_ACCENTS` primary/secondary joined
the monochrome ladder (their cortex carve-out was the only reason they
stayed blue). Attention still reads red on the roster chips and burns
brighter in the mass — semantics keep colour. Verified: 902 UI tests,
lint/typecheck clean, plus a standalone WKWebView capture of the live
cortex (the Browser pane rAF-starves hidden WebGL — never diagnose from
its black screenshots): mass fully monochrome, residual chroma 0.088% of
sampled pixels, all of it the semantic red/amber chrome.

Same-day refinement (owner, pointing at the reference's crossbar-less A:
"can Eevee have that too for all her orbs?"): the wordmark face is now
**Eevee Mark** — Exo instanced at wght=250 via fonttools, the capital
A's glyph rebuilt as the one-contour Λ (outer silhouette kept verbatim,
notch raised to the old counter apex (335,688) so angles/weight are the
original's), family renamed per the OFL Reserved-Font-Name rule, saved
as `ui/src/assets/fonts/EeveeMark.woff2` (12KB; copy in icons/). Only
`.eevee-ring-mark` and the icon use it; the rest of the HUD stays Exo.
Verified by rendered comparison, a live sleep-face capture, and the
regenerated icon set.

Same-day follow-up: the app icon set was regenerated to the new mark via
the H-D22 pipeline (icon.source.html rewritten — monochrome plate/grid,
broken-ring paths identical to EeveeRing.tsx, wordmark in the app's own
Exo at weight 250/`.38em`, font copied beside the source with its OFL;
small variant abstracts the word to a bar inside the stroke break, same
glyph as the ui/index.html favicon). Verified numerically per H-D22's
rule: ring diameter 950px on the 2048 master (spec-exact), stroke 12px,
word extends past the circle both sides, stroke genuinely broken at the
band, max RGB channel deviation ≤5 across sampled renditions (neutral),
corners transparent.

**H-D27 — the HUD is alive everywhere (owner direction, 2026-07-28 ~17:00:
"run through the UI and make everything more lively. Way more lively, go
all out. Just keep the same feel and color scheme and don't touch the
orb").** A motion pass across every surface, all of it transform/opacity on
promoted layers (H-D17 rules), every animation killed under
`prefers-reduced-motion`, zero palette changes, `eeveeRing.css` geometry
untouched (the one earlier addition it keeps is the voice pulse + the
container-scaled wordmark, both owner-directed the same day — see below):

- *Shell*: scanlines roll like a real tube (layer drawn 8px tall of the
  viewport so the loop never shows a seam); film grain jumps between
  offsets in `steps(1)` like stock; the console `>` prompt breathes; the
  dock's active underline glows in a slow cycle and a waiting badge pulses.
- *Sentinel*: the field-mark constellation revolves once per seven minutes
  with marks breathing by SIZE (their seeded per-mark opacities are
  inline styles the twinkle must not flatten — `transform-box: fill-box`);
  the sleep clock's colon blinks (the clock string is split in the TSX);
  corner tags blink once per 14s, staggered, like instruments refreshing;
  a light packet travels the notch bracket (second `.notch-glint` path,
  dashoffset sweep — shared rule also covers the map's bracket).
- *Map*: stars twinkle in three staggered families and the whole field
  drifts; the place card slides in on mount (`backwards` fill per H-D9);
  venue dots breathe; the graticule rulers crawl one tick period per
  minute (rulers drawn one period long so the loop is seamless).
- *News*: the markets sparkline draws itself on mount (`pathLength=1`
  normalisation, no measurement) with the area fill arriving after;
  headline rows land staggered — and because entrance re-runs only on
  React re-mount, a NEW headline arriving on the wire lands with the same
  motion while existing rows hold still.

Same-day owner increments folded in: orbs grew ~15% on every surface
together (sleep/hub 266px, docked 174px, map corner tags moved to
`right: 212px`); every ring pulses with the owner's live voice
(`data-hearing` on the shell + `--voice-level` written at the mic meter's
30Hz, ring swells ≤6%, wordmark stays still); the ring wordmark scales
with its ring (`container-type: size`, `5cqw`, px fallback); the sleep
clock and map place-name moved to display Exo. Verified: 853 UI tests /
56 files, lint 0 warnings, typecheck clean; concurrent-session note — a
parallel session was editing `useEeveeRuntime.ts` during this pass, so
builds waited for write-quiescence rather than racing it.

**H-D25 — the map reverses direction: Apple-Maps-adjacent density, and it
must be reachable (owner direction with new reference images, 2026-07-27
~22:15).** `H-D23` and `EEVEE_MASTER_PROMPT.md` §6 read the earlier reels as
calling for a *sparse* map — POI layers stripped, zoom capped near 8.5–10, "the
whole point is staying at an altitude where the shape of a region is legible,
not individual buildings." The owner has now supplied different references —
photographs of a JARVIS-style HUD showing the NJ/Philadelphia/NYC corridor with
US interstate shields, township labels (Mount Olive, Raritan), and a dense
pale-violet road network — and asked for "apple maps-adjacent… I should see
street names if I zoom in enough."

This is a genuine reversal on **density and reach**, and it is recorded as one
rather than quietly folded in. What does NOT change: the dark navy/violet
palette, the flat-vector aesthetic, and the ban on `fill-extrusion` building
geometry. The new references are still flat and still dark; they are simply not
sparse.

**The bug turned out to be one line, and it was not the style.**
`MapScene.tsx:155` set `interactive: false` — the map accepted no input at all,
so "zoom in enough" was not a thing the owner could physically do. The style
already ships the density he asked for: 110 layers, 22 symbol layers, including
`highway-shield-us-interstate` (minzoom 7), `road_shield_us` (9),
`highway-name-major` (12.2), `highway-name-minor` (15), `highway-name-path`
(15.5), `label_town` (6), `label_village` (9). Street names have been rendering
from zoom ~15 the whole time, behind a locked camera.

`ARRIVE_ZOOM = 8.8` is **kept**. His own reference frame (Trenton–Philadelphia–
New York, ~150 km across the viewport) computes to zoom ≈8–9 at that latitude
on 512px tiles, so the resting altitude was already correct. The defect was
never where the camera stopped; it was that the owner could not go past it.

Also decided in the same direction, and logged here because each is a behaviour
change a future session would otherwise treat as a regression:
* **First show stays a jump.** "When I ask to show me a map of London, it's just
  there and ready to go." `H-D23` holds for arrivals.
* **Traverses become cinematic.** Location-to-location now pulls out to globe
  altitude, rotates, and descends — the three-beat flight `H-D23` deliberately
  removed — because the owner asked for exactly that, *only* on transitions.
  Duration scales with separation so Boston→New York is not Boston→Tokyo.
* **The map, not the media pane, is the briefing surface.** A news briefing
  raises the map, flies per narrated segment, and spawns supporting widgets from
  the story's projected screen point. The big broadcast screen now requires an
  explicit request.

**H-D24 — the sleep face IS the HUD, resting (owner `/goal`, 2026-07-27:
the idle screen is "a stripped-down placeholder" next to the awake one; the
awake treatment "is the one that's real").** `H-D18`–`H-D21` unified the
*ring* across every surface and stopped there. Everything around the ring
was still gated on `face === "awake"`, so going to sleep shed the
instrumentation and left a bare circle over a clock — a different, lesser
product rather than the same one at rest.

Corrections to how this was expected to look, found by reading the code
rather than the brief:

- It is **not** SentinelFace vs JarvisHud. Both faces are the *same*
  component, `SentinelFace`, differing only by a `face` prop; `JarvisHud` is
  the separate news view. So there was nothing to extract into a shared
  component — the shared component already existed and was forking inside
  itself. Three `face === "awake"` gates came out; no new component was
  created, which is the smaller and more durable fix.
- The footer icon row is **not** inline markup either: it is the existing
  `HudDock`, already rendered for hub/map/cortex. Sentinel was simply
  missing from the gate in `App.tsx`.
- `resolvePresence()` returns **data**, not class strings; the class
  vocabularies are composed per-surface by its callers. Nothing here needed
  a second state-resolution path, and none was added.

What now rides both faces: the ring field marks (`sentinel-constellation`,
22 deterministic tick/plus/dot marks from `sentinelFieldMarks()`), the
bottom-corner status tags, and the widget dock. What stays sleep-only, as
additive content layered on top: the large clock, the date, and the offline
note. The wordmark is the full dotted `Eevee` on both — `EeveeRing`
already defaulted to it, so the fix was deleting an override, not adding a
prop.

**The z-order trap, recorded because it is invisible when you hit it.**
`.hud-dock` has base `z-index: 9` and `.sentinel-face` has `z-index: 12`.
Adding `sentinel` to the App gate alone renders the dock *under* the sleep
face, where it does not appear at all and looks like the change did nothing.
`sentinel` also has to join three more selector groups in `styles.css` — the
`z-index: 14` lift, the centred bottom placement, the bare-capsule strip and
the item sizing — or the dock renders bottom-left in a bordered pill instead
of bare and centred.

Every tag value is real: mic from the live capture flag, link from the
runtime connection, wire from the ambient provider's own status, clock from
the same source the big clock uses. The revision tag renders an em dash when
there is no snapshot to read one from rather than inventing a number — a
cosmetic readout is no more entitled to fabricate than any other part of the
product (`COMMUNICATION.md`), and there is a test asserting exactly that.

References `hud-chrome-parity-{sleep,awake}.png` here, captured through the
real shell at 1440×900; side by side the two differ only in the clock/date
block and the ring's own animation state. UI suite 493 passed / 43 files.
The two tests that encoded the old contract ("sleep still carries no
instrumentation of its own") were rewritten rather than deleted, so the new
contract is the one under test.

**H-D23 — the map is not a cinematic; the place is just there (owner
`/goal` 2026-07-27 ~16:20 with four reel frames, corrected ~16:50 after
review with three more: "it doesn't just start at the globe and then sort
of spin around and then go in there. It just appears like London is right
there … look at how zoomed in and how detailed it is").** H-D15 got the
cartography right and the camera wrong twice over — first in what it did,
then in how far out it stopped. Both are now fixed, and the *first* fix was
itself wrong in an instructive way, so it is recorded rather than quietly
replaced.

**What was broken.** `planCameraFlight()` ended at `STREET_ZOOM = 15.2`,
50° pitch, over a `building-3d` fill-extrusion layer: every map request
finished as a photoreal street-level 3D scene. The first correction capped
that at a regional z 7.5 and re-spaced a four-beat globe → spin → descend →
arrive flight around it. The owner's review killed both halves: the
reference never plays that flight, and z 7.5 was much too far out.

**The choreography, as the reference actually behaves.** Two moves, not
four beats:

- **First request — direct.** `duration_ms: 0`, a `jumpTo`. The destination
  is already there when the surface finishes crossfading in. No globe, no
  spin, no descent to sit through.
- **Every request after — one arc.** MapLibre's own `flyTo`, which derives
  its pull-back from the distance, so a hop to the next county barely rises
  and a hop across the planet climbs most of the way out. `TRAVERSE_CURVE =
  1.15`, flatter than the engine default 1.42, because the owner was
  specific that it "quickly zooms out — it's not that far out". Duration
  scales √distance between 1.4s and 3.4s. One native animation means there
  is no beat boundary for a seam to show through, which is why the
  hand-rolled `moveend`-chained ease it replaced is gone.

The globe survives as the surface's **resting image** — what the map shows
before anything has been asked for — at `GLOBE_ZOOM = 3.0`, which overfills
the frame the way the reference does. It was 0.6: a 250px bead in a lot of
black (MapLibre draws the globe ~512·2^z/π px across).

**The altitude, set by detail rather than by area.** `ARRIVE_ZOOM = 8.8`.
The reference frames name townships and small towns — Sparta Township, Old
Bridge Township, Biggleswade, Haywards Heath — and that label tier only
surfaces from z8 up in this schema. Two traps, both hit on the way here:

1. MapLibre sizes zoom against 512px tiles, so ground resolution is
   `78271.5·cos(lat)/2^z` m/px — *half* the commonly quoted 256px-tile
   figure, i.e. a whole zoom level of error. The spec this work came from
   proposed 8.5–10 off the 256px arithmetic.
2. The reference was filmed on an ultrawide monitor, so it shows more
   ground at the same zoom than this 1440×900 window will. Matching its
   *span* means zooming out and losing the very label tier that makes it
   look the way it looks. Zoom is what to match; span follows the window.
   Measured by capture: z 8.6 → 181 km across, z 7.4 → 415 km, z 8.8 →
   ~190 km, against the reference's ~200 km US frame.

Pitch is **0** everywhere. The frames read flat — no perspective
convergence in the road web, labels upright — and the tilt was a navigation
app's habit inherited from the forked style.

**Consequence that needed its own fix.** A jump has no intermediate zooms,
so there are no parent tiles to scale up while the real ones arrive; the
canvas sat as an empty grid for a second or two and then popped. The old
descent hid that behind its own motion. `.map-canvas` is now held at
opacity 0 until the engine emits `idle`, then fades in over 280ms — capped
at 4s so a slow fetch shows the map it does have rather than holding the
owner at bare chrome forever.

**Layers deleted, not min-zoomed.** `building`, `building-3d` and the
`poi_r1/r7/r20/poi_transit` amenity ladder dropped in
`makeReelMapStyle.py`; `building`, `building-top`, `building-extrude`,
`poi_stadium`, `poi_park` likewise in `makeReelDarkStyle.py`. A minzoom is
a promise about the camera and the camera is not the only thing that can
move — and at z 8.8 the resting altitude is much closer to those thresholds
than it was. Fixing only the primary style would leave the fallback rung
rendering the old look whenever the network had a bad day. The raster rung
is CARTO dark tiles and cannot show 3D. Both generators assert the expected
drop count, so a base-style rename fails loudly instead of silently
restoring the bug. Related latent bug: `setProjection` was called before
the style parsed, where MapLibre silently drops it.

**Green park labels widened to `protected_area`.** The frames' green labels
over southern England read "The Cotswolds National Landscape" and
"Chilterns National Landscape" — AONBs, which OpenMapTiles files as
`protected_area`, not `national_park`. Rank ≤ 1 holds the count to the
handful the frames show.

Verified by capture against the owner's frames, not by eye:
`hud-map-parity-{resting-globe,london,new-york,crossing}.png` here, taken
through the real shell at 1440×900 via the WKWebView snapshotter, each with
engine state (phase, canvas size, `degraded`) drawn into the frame. UI suite
492 passed / 43 files; `tsc --noEmit` and `eslint --max-warnings 0` clean.
`NATIVE_MAP_ENABLED` confirmed still `false` (App.tsx:1217).

Open for tuning: `ARRIVE_ZOOM` (8.8) and `TRAVERSE_CURVE` (1.15) are the two
numbers most likely to want a nudge. `apps/desktop/ui/maptune.html` is a
dev-only harness (not a build entry — Vite's only input is `index.html`)
that renders the real style at an exact camera with a live km-across
readout, so re-checking a proposed number against the frames is one capture,
not a rebuild. Unchanged honest gap from H-D15: GB constituent-country
labels ("ENGLAND") do not exist in the OpenMapTiles schema, so the frames'
"ENGLAND" cap cannot be reproduced from this data.

**H-D22 — the app icon is the hub screen (owner direction, 2026-07-27
~13:35).** `icons/icon.source.html` renders the product's resting face as
the mark: the app's own near-black canvas with its fine grid on a macOS
plate (824 of 1024, Big Sur radius, transparent corners), and THE ONE
EEVEE RING glowing at its centre with the arcs frozen at rest and the
wordmark inside. `icons/renderIcon.swift` snapshots it through WKWebView —
the same engine the app draws in, so the icon cannot drift from the
product — and `icons/generateIconSet.sh` fans it out to every bundled size
plus `icon.icns` and a multi-size `icon.ico`. A `?small` variant (wordmark
dropped, stroke a touch heavier) supplies the 16–32px renditions, where
the mark would otherwise render as a smudge; the browser-tab favicon in
`ui/index.html` is the same ring reduced to what survives at that size.
Regenerate with `swift renderIcon.swift && swift renderIcon.swift --small
&& ./generateIconSet.sh` from `apps/desktop/icons`.

**H-D21 — the ring is ONE component, not five copies (owner direction,
2026-07-27 ~13:20, third correction).** Even after H-D20 the orbs still
did not match: each surface had its own copy of the ring CSS, and because
the stroke scaled with the box, the 152px docked rings rendered visibly
thinner and fainter than the 232px hub ring. Fixed by extracting
`EeveeRing.tsx` + `eeveeRing.css` — a single component every surface
renders (sleep, hub, news dock, map dock, dial centre) with
`vector-effect: non-scaling-stroke` so the hairline weight is identical at
any size. All per-surface ring CSS was deleted so it cannot drift again;
state colouring is driven from ancestor `mode-*` / `is-*` / `health-*`
classes inside the shared stylesheet. (Cleanup caught two selectors my
regex sweep had mangled — the sleep clock and the news orb state block —
both repaired, and all five stylesheets were structurally validated.)
Then verified numerically rather than by eye: the ring's exact reference
values (stroke `rgb(150 215 255 / 86%)` at 1.392px, arcs 2.552/1.856px,
bloom `inset: -6%`, wordmark 8px `.24em`) were restored from the build
Connor approved, the component was changed to fill its container so each
surface keeps its own sizing, and the sleep orb was resized to the hub's
`min(232px, 25vh)`. Measured from Retina captures: hub and sleep rings are
**327 device px in diameter — zero delta**, and the hub matches the
approved build's 326px within antialiasing at identical peak brightness.
570 tests, lint, typecheck and build green.

**H-D20 — ONE Eevee ring, everywhere (owner direction, 2026-07-27
~12:55–13:10, twice corrected and now law).** The owner's reference is the
awake face's thin luminous ring. A first unification pass went the wrong
way (spreading the docked orb's dark-disc construction onto the hub) and
was rejected in the strongest terms; the settled rule is the reverse and
is recorded in HUD-VISUAL-SPEC.md ("THE ONE EEVEE RING"): thin circle +
two turning arcs + open interior + wordmark, on every surface — sleep
(softened; supersedes the frame-1 sketch, `sentinelSketchRing`/
`sentinelParticles` remain in the model file unused by the face), awake,
news dock, map dock (halo restored), and the radial dial centre. Never a
filled core, glowing ball, or opaque disc. Verified per-surface via
Retina crops of all five orbs; 570 tests, lint/typecheck/build green.

**H-D19 — the cortex is the mass alone (owner direction, 2026-07-27
~12:40: "Get rid of all the front stuff when viewing the cortex — I just
want to see the cortex and the stuff to the right").** CortexHud now
renders only the region roster (right) and the conversation ticker; the
status pill, neuron/firing counters, floating region chips, edge captions,
and the entire broadcast chapter stage (the goal-card grids) are gone from
the view, along with the shell's PresenceIndicator and NarrationFeed on
this view. The chapter-surfacing plumbing that fed only those overlays
(openedChapterId/askedSurface state, cycleSurface, the `B` key,
buildBroadcast wiring) was removed from App; the models and their tests
remain (`broadcastModel`, `hudSurfacing`) for the intel drawer's future
use, and goals/system state stay fully visible in the intel drawer (`I`).

**H-D18 — the cortex is a dock tab (owner direction, 2026-07-27 ~12:45:
"I don't want to press H and be delivered to that separate UI screen —
I want it on a tab at the bottom with its own icon").** The dock gained a
`cortex` widget (second slot, neuron-web icon, always enabled — it is a
local scene with no external dependency), `selectWidget` routes it to the
cortex view, the strip now rides the cortex view too (so it reads as a tab
bar: the active tab highlights, and any view is one click away), and the
console line sits above the strip there. `H` remains as a keyboard
accelerator for the same tab. Dock model/tests updated (570 tests).

**H-D16 — Apple-native map pane: built, graded, parked (owner direction
"replica of Apple Maps' information and cartography and fonts. Only...
darker", then "map still isn't working — please fix", 2026-07-27 ~12:00).**
The owner's target is MapKit itself, darker. What was built and what is
true:

- `native_map.rs` now creates the pane with **dark appearance** and a
  **Core Image reel grade** (CIColorMatrix R×1.12/G×0.72/B×1.05 →
  CIGammaAdjust 1.22 → CIColorControls sat .75/bright .01/contrast 1.16 →
  CIWhitePointAdjust (0.80,0.78,1.0)). The grade was tuned against the
  owner's frames via an MKMapSnapshotter harness and **proven correct**:
  graded Apple dark cartography at the frames' framings is a match
  (scratch `snapmap.swift`; captures `proof_apple_{uk,us,london}.png`).
- The pane is added topmost-then-`zPosition:-1` (MapKit pauses tiles for
  views it thinks occluded; zPosition reorders compositing only), with the
  window `transparent: true` and the map-view DOM made transparent, so
  Eevee's chrome draws over Apple's map.
- **Blocked**: in the live Tauri window the composited pane still renders
  no tiles (backdrop only), with zero geod/MapKit errors logged —
  including when visible on the active Space (owner-confirmed). The
  transparent-webview + under-compositing interaction with wry/WKWebView
  is the unresolved piece. `transparent: true` was reverted for the
  shipped build.
- **Shipped state**: `NATIVE_MAP_ENABLED = false` in App.tsx — the map
  everywhere is the H-D15 reel web basemap (OpenFreeMap/Liberty regrade),
  which is proven rendering in this exact WKWebView engine. The native
  path stays in the tree for a future session.
- Diagnostics added, all env-gated, never active in normal runs:
  `EEVEE_DEVTOOLS=1` (Web Inspector on boot; `devtools` cargo feature is
  now on), `EEVEE_MAP_TEST=1` (present the pane at boot + join-all-Spaces
  for harness visibility), `EEVEE_MAP_NO_GRADE=1` (skip the CI grade).
- Verification-method note for future sessions: `screencapture -l` of this
  window on an inactive Space returns white/stale for WKWebView and black
  for WebGL/Metal content — it is NOT evidence the app is broken; confirm
  on the active Space.

**H-D15 — identical-to-the-frames map via OpenFreeMap/Liberty (owner
`/goal`, 2026-07-27 ~10:50: "Make the map look IDENTICAL … same detail,
same visuals, same fonts, same cartography … don't claim victory until
proven").** The CARTO schema could not carry the frames' cartography (no
shields, thin labels, no park names at region zoom). New primary basemap
`src/assets/reelMap.style.json` — OSM Liberty (vendored base
`scripts/liberty.base.json`, keyless OpenMapTiles vector tiles from
openfreemap.org; same untrusted-external, no-owner-data class as CARTO)
regraded by `scripts/makeReelMapStyle.py` to the frames. What it adds over
H-D14: real sprite route shields (US interstates/routes), green/blue
text-pill route markers elsewhere, green national-park names from z7, the
full place-label ladder with upright letterspaced state caps, urban-haze
residential tint, NE2 shaded relief under the globe beat. Fallback ladder
is now three rungs (reelMap → reelDark → raster), each announced in the
status tag. Proven against the frames at their own framings: targets
`hud-target-map{,-regional,-us}.png`. Honest gaps recorded in the spec:
GB constituent-country labels ("ENGLAND") do not exist in the OpenMapTiles
schema; A-road pills surface from z8 (tile schema); fonts are Noto Sans,
the nearest keyless equivalent of the reference's DIN-class face.

**H-D58 — black is the primary; her light is amethyst (owner `/goal`,
2026-08-03: "make the Eevee UI 10x better … make black the primary
color").** This supersedes H-D29's ink-on-paper inversion outright. The
monochrome pole ladder now reads literally — `--mV` IS the value V — so
there is one theme, no inverted scope, and no palette var that has to be
re-declared anywhere. The cost of H-D29 had been quietly accumulating:
the 3D cortex was invisible on white, because the scene renders additive
bright-on-black and a grade pass inverted the whole frame at the end
(with every region's three.js hex stored as its CSS colour's per-channel
complement to survive that flip). Both are gone; hex and colour are the
same number again.

The sleep face kept its meaning by a different carrier. "Black screen =
asleep" cannot work when black is the theme, so the sleep scope sets
`--lift: 0` and the seven derived ambient vars go out by hand — the screen
is black because it is UNLIT, not because black is the exception. The
seven are spelled out in both scopes deliberately: a custom property
substitutes its `var()`s where it is DECLARED, so a `--lift` written into
`:root` can never see the sleep scope's value. Verified in a browser
before relying on it, not assumed.

Her light is `--eve-*`: four RGB triples at the top of `styles.css` that
nothing downstream duplicates. Named for what they are rather than for a
hue, because the same day's detour through gold and back proved the
point — hue-named vars (`--au-*`) made a change of mind a sweep of every
stylesheet. Attention and fault are kept clear of the ramp, so a warning
is never mistaken for chrome.

**H-D59 — the orb gained an orbit (owner, 2026-08-03), superseding the
"no arcs" clause of H-D28 outside the mark only.** The Starfield mark is
untouched: it is the logo, and the silhouette is the whole point of it.
Around it turn thin amethyst arcs on a fixed tick collar. Rate is the
primary state signal and colour only confirms it, so the orbit still reads
for anyone who cannot separate amethyst from red; offline freezes the arcs
rather than dimming them, because a dead instrument does not drift. The
orb remains strictly 2D per the same direction.

Also rendered at last: `buildHubClusters`, which had been building four
honest readouts — and being tested — since the hub existed, with nothing
ever mounting it. That is why the awake face was an orb alone on a black
field.

**H-D60 — two named choreographies, not one crossfade (owner, 2026-08-03:
"both, per surface").** `transitFor(from, to)` classifies every move and
the shell publishes it as `data-transit`, so each surface animates to the
same gesture instead of inferring one from its own enter/leave flag.
*dolly* is about distance — waking and going to rest; the face being left
comes past the viewer while the arriving one rises out of an unlit depth,
which is the visual half of the sleep scope releasing. *assembly* is the
cockpit building itself when an instrument surface is raised: rules sweep
out from the centre line, a struck edge opens from each panel's middle to
its full frame, and the readouts land behind them. `crossfadeTo` now
accepts every surface — the cortex and map were already being passed to
it — and its view ref is typed and seeded from the same literal as the
state, so the first move of a session (the wake) is classified correctly
rather than from a stale default.
