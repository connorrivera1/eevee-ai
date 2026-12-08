# Eevee HUD — Visual Spec (authoritative)

**The truth is the owner-supplied reel frames** (huwprosser's JARVIS desktop
HUD, seven phone captures supplied 2026-07-27 with the exact-recreation
directive: *"Recreate this interface exactly. Do not improve it, modernize
it, or reinterpret it."*). `JARVIS → Eevee` remains the only
intentional change. Where this document and the frames disagree, the frames
win.

## SUPERSESSION — 2026-08-05 (owner, two fresh reference sheets)

*"Make an exact replica of this UI and embed it into Eevee… Exact same colour
scheme, orbs, grid, fonts, all of it. No exceptions."* Then, with a second
sheet: *"Make the orb look exactly like that and change the sleep screen to
something like that too. The blue hue you see in the third image that
surrounds the background only lights up when it hears you talking."*

**This section wins over everything below it.** The 2026-07-30 monochrome
"ink on paper" pass and the 2026-07-30 "every surface renders the ring" rule
are both retired by it.

| What | Now | Was |
| --- | --- | --- |
| Palette | The reference's own: near-black navy ground, one saturated azure (`--eve-core` `#2E9BFF`), white structure | Monochrome ink on a white canvas |
| Ground grid | **One** uniform 46px rule (`--grid-mesh`), one weight, on every surface | Two — `.scene-wash` also painted `--lattice` at `84×150` over it, which beat against the mesh and broke the field into ~4-cell blocks |
| Top edge | Full-width **tick rail** (`.frame-ticks`) at `--grid-cell` pitch, offset a half cell so the marks stand between the grid's rules, z 15 | Notch bracket only; no rail |
| Orb | A **torus outside the stroke**: black core → white hairline → saturated blue band peaking a half ring-radius clear of the circle, spent by ~1.8 ring-radii | A pale, wide bloom centred on the stroke, with the white ring buried in it |
| Widget strip | Bare glyphs, hairline dividers, **no capsule** on the selected item, dot—bar—dot registration mark below | A filled 6px-radius pill behind the active icon |
| Hearing | `.voice-room` — the whole canvas lifts to a deep navy, driven by `[data-hearing]` + `--voice-level` (the real mic meter). Silence leaves it black. | Nothing; the room never answered the microphone |
| Sleep | The **point-sphere** (`SleepSphere.tsx`), wordmark across its middle, over a navy ground; no grid, no notch, dock reduced to its mark | The ring, dimmed, over the grid and notch |

Two mechanical notes that cost a pass each and should not be relearned:

- **Judge the orb only in a lit state.** `mode-offline` / `health-offline`
  multiplies `--orb-lum` to 0, so an offline screenshot argues for glow levels
  that flood the canvas the moment she wakes.
- **A surface that repaints the canvas buries the shell.** `.face-sleep` /
  `.face-awake` used to close their gradient stack with an opaque
  `rgb(var(--m-navy))` — a duplicate of the shell's own canvas — and that hid
  `.voice-room` completely, at full strength, with no symptom other than
  "nothing happens". The opaque floor is gone; the gradients stay.

**Palette supersession (owner, 2026-07-30, superseded above):** the chrome is monochrome —
layout unchanged — and, since the same-day inversion (H-D29), **ink on
paper by default**: black structure and type on a white canvas, with the
grid, frame lines, and orbs at near-full ink. The dark readings survive
in exactly two scopes: the SLEEP face (a black screen now MEANS
Eevee is asleep) and dark content panes (broadcast space vista).
Colour survives only where it carries meaning: the earth (map
imagery/space vista), market direction green/red, warning/approval
amber, failure red, and the warm hand-tracking cursor — all deepened for
the white canvas. The WebGL cortex renders bright-on-black and inverts
in its grade pass, reading as an ink etching. Every blue/cyan literal in
this spec's body text is historical; read it as monochrome ink at
theme-appropriate strength. The reel frames still govern geometry and
layout, not hue. The Eevee ring was redesigned the same day (see THE
ONE EEVEE RING).

Rendered verification targets (Retina, 2880×1800, captured from the running
UI with real layout code and DEV fixtures):

| Surface | Frame(s) | Capture |
| --- | --- | --- |
| Sleep | 1 | `hud-target-sleep.png` |
| Awake ring | 2–3 | `hud-target-hub.png` |
| Map | 4–6 | `hud-target-map.png` (arrival over London) + `hud-target-map-regional.png` (frame-4 framing) + `hud-target-map-us.png` (frame-6 framing, interstate shields) |
| News dashboard | 7 | `hud-target-news.png` |

`eevee_hud.reference.html` is the
**superseded** pre-frame approximation (greeting bar, chyron, COMING UP,
INDICES, INTELLIGENCE FEED). Kept for history; do not match them.

This spec governs *appearance only*. The approval gate, narration rules, and
honest-absence rules in `HUD-STATE.md` still apply: the chrome renders at
full fidelity when every data slot is empty, and each section states its own
absence in its body copy.

## Tokens (unchanged)

| Token | Value |
| --- | --- |
| Canvas | `#04070c`, with two radial washes: `rgba(28,66,120,.34)` top-centre, `rgba(20,54,102,.26)` bottom-right |
| Sleep canvas | `radial-gradient(75% 60% at 50% 42%, #2c3f5e, #1c2b45 42%, #111d31)` |
| Hairline | `rgba(90,170,255,.16)` |
| Accent (cyan) | `#4db4ff` |
| Up / Down | `#3ddc84` / `#ff5a5a` |
| Breaking red | `#e2352f` |
| Mono | SF Mono stack — all numerics `tabular-nums` |
| Sans | SF Pro stack — labels, headlines, console |

## Shared chrome (frames 2–7)

- **Fine grid** — 46px pitch, `rgba(90,170,255,.05–.06)` 1px lines,
  full-bleed with only a soft corner falloff. On every surface but sleep.
- **Notch bracket** — a 1px hairline `rgba(120,200,255,.30)` at `top: 26px`,
  centred, `min(460px, 36vw)` wide, dipping into a flat-bottomed trapezoid
  (SVG path `M0 1H150L170 12H290L310 1H460`). Awake + map.
- **Corner tags** — tiny bracketed mono flags at the bottom corners:
  8px, `letter-spacing .14em`, lowercase, `rgba(150,200,245,.45)`, 12px gap,
  16px inset. Left: `[ <state> ] [ mic:… ] [ link:… ]` (news/map lead with
  the live `[ > exit ]` tag button). Right (awake): `[ wire:… ] [ rev … ]
  [ HH:MM ]`. Every value is real; nothing decorative pretends to be data.
- **Icon dock** — the six 16px line icons, bare (no capsule), centred along
  the bottom edge at 12px. Awake, map, and news.
- **THE ONE EEVEE RING** — `EeveeRing.tsx` + `eeveeRing.css`. There is
  exactly **one** implementation and every surface renders it: sleep, the
  awake hub, the news dock, the map dock, and the radial dial's centre.
  Never fork it per surface; that is precisely what let the orbs drift
  apart twice.
  **Redesigned 2026-07-30 (owner direction, Starfield-logotype reference):
  a thin white circle with `EEVEE` crossing it — the stroke breaks where
  the letters pass through and the word runs wider than the ring. No arcs,
  no bloom, no glow, no fill. This supersedes the 2026-07-27 blue ring
  with turning arc segments.**
  - Geometry: two arc paths on the r=36 circle in the 0..100 box, minus
    the horizontal band `|y-50| < 9.5` the wordmark occupies (break points
    at x = ±34.72). `stroke-width: 2.25` with
    **`vector-effect: non-scaling-stroke`** — the line must not scale with
    the box, or a 152px docked ring reads thinner and fainter than a 232px
    hub ring (the exact bug the owner kept catching). Drawn as two paths,
    not a masked circle, so multiple rings never collide on SVG ids.
  - Open dark interior — no fill, no disc, no glowing ball, ever.
  - Wordmark centred: `EEVEE` (clean caps, no dots, every surface),
    `17cqw` at weight 250, `.38em` tracking, white — the word crosses the
    ring through the stroke break, Starfield-style.
  - Wordmark face: **Eevee Mark** (`assets/fonts/EeveeMark.woff2`) —
    Exo instanced at weight 250 with the capital A's crossbar removed
    (owner direction, 2026-07-30, matching the reference logotype's Λ).
    OFL derivative, renamed per the Reserved-Font-Name rule; used only by
    `.eevee-ring-mark` and the app icon. Every other surface keeps Exo.
  - State reads through stroke colour only, driven by an ancestor's
    `mode-*` / `is-*` / `health-*` class. In the monochrome scheme state is
    brightness (idle 55% → active 98% white); only attention (amber) and
    fault (red) keep colour, dim offline.
  - Sizes: 232px on sleep/hub, 152px docked bottom-right on news and map
    (`right: 20px; bottom: 24px`), dial centre at its hub radius.
  - Voice pulse survives: `[data-hearing]` swells the SVG a few percent
    with `--voice-level`; the wordmark deliberately does not scale.

## Sleep

The one Eevee ring, softened, over the sleep gradient. Nothing else.
(This supersedes frame 1's hand-sketched circle — the owner's later
direction, 2026-07-27 ~13:00, unified every orb on the ring.)

- Orb `min(236px, 27vh)`; the family ring with stroke softened to
  `rgba(196,226,255,.66)` and arcs at .55 opacity; faint breathing halo.
- Wordmark `EEVEE` centred in the ring: 9.5px, `.3em`, glow.
- Clock `clamp(42px, 6.4vh, 60px)`, weight 200, mono, `.16em`, at
  `clamp(28px, 4.6vh, 44px)` below the orb.
- Date `WEDNESDAY 30 APRIL` form (day before month, no separator): 8px,
  `.44em`, `rgba(196,224,255,.55)`, 16px below the clock.
- The whole face is one silent wake-click target; voice is the real wake.

## Awake ring (frames 2–3)

One luminous ring over the grid. No instrument bays, no topline, no degree
dial, no readouts, no command pill — the cortex (`H`) carries the deep
instrumentation.

- Orb `min(232px, 25vh)`; circle r=36, stroke .6 `rgba(140,210,255,.80)`
  with drop-shadow glow; two brighter arc segments hugging the same radius
  (dasharray 62/164 at 11s, 30/196 reverse at 17s, `rgba(210,238,255,.92)`).
  Halo ring-shaped (transparent centre). Interior black; wordmark
  `Eevee` 8px `.24em`.
- **State through brightness, never a layout change**: idle → whiter, dimmer
  (frame 3); listening/thinking/speaking/working → brighter blue + stronger
  halo (frame 2); attention → amber ring + count badge; offline → dimmed
  with the absence stated.
- Sparse field marks around the ring (`sentinelFieldMarks`): 8 short radial
  ticks on the intercardinals at ~1.5r, 5 “+” glyphs and 9 dots scattered
  to ~2.4r. All outside the ring; the interior stays clean.
- Live reply line (while Eevee writes) centred beneath the ring:
  15px, weight 350, 2-line clamp.

## Map (frames 4–6)

**The reel map** (`assets/reelMap.style.json`, generated by
`scripts/makeReelMapStyle.py` from the vendored OSM Liberty base
`scripts/liberty.base.json`): keyless OpenMapTiles vector tiles from
OpenFreeMap carrying the full cartography the frames show — identical in
detail, visuals and cartography, verified against the frames at their own
framings (see targets above).

- **Canvas**: land `#0d101a`, water a void `#05070d`, urban masses a faint
  violet haze (residential `#181c30` at .5), woods/grass dark green
  `#0e1913`/`#0e1712`, parks `#132318` with green `#3fbf78` names
  (national parks only, rank 1, from z7 — the frames show a handful, not
  every reserve).
- **Roads**: thin pale-violet web up the hierarchy — service `#4f5288` →
  minor `#6265a8` → secondary `#7679c2` → trunk/primary `#9a9de2` →
  motorway `#b9bcf5`; all casings `#1e1f3d`; subtle wide-blur glow
  underlays beneath motorway + trunk/primary (opacity .22–.26).
- **Route markers**: US interstates/routes keep Liberty's real sprite
  shields (frame 6); everywhere else the generic shield becomes the
  frames' pills — white 9px text in a 2.2px rounded halo, M-class blue
  `#3f6fd8`, the rest green `#2f9e63` (frame 4's A-road pills; they
  surface from z8 with the tile schema).
- **Labels**: full Liberty ladder — cities `#dfe3ee` (capitals bold),
  towns `#b9bfd2`, villages `#8d94ab`, states upright letterspaced caps
  `#7e879e`, countries `#9aa2b8`, road names `#7d84a8`, water names
  barely-there `#33506e`, halo `#05070d`. Fonts: Noto Sans (OpenFreeMap's
  hosted glyphs — nearest keyless equivalent of the reference's DIN-class
  face). NE2 shaded relief at 8% under the low-zoom globe beat.
- **Fallback ladder**: reelMap (OpenFreeMap) → reelDark (CARTO, same
  palette) → plain raster; each rung announced in the status tag. The gate
  keys on the first `styledata` plus counted resource errors, never on
  `isStyleLoaded()` (which waits on tile settling and lies on a throttled
  surface).
- The native Apple MapKit pane is **retired**. Engine pinned to
  `maplibre-gl` **5.24.0** — 6.0.0's worker never returns parsed vector
  tiles under this stack (silent, no error events).
- Known data-schema gap, recorded honestly: OpenMapTiles carries no
  state-class label for GB constituent countries, so frame 4's "ENGLAND"
  has no equivalent feature; US state names render (frame 6).

**2026-07-28 owner pass (HUD-STATE H-D26) — the layer on top of all of the
above; where the two conflict, this wins:**

- **The globe is Earth**: NASA Blue Marble (keyless GIBS WMTS) skins the
  planet — full ink through z5, whisper by z8, gone by z9.5 — over
  style-level `sky` (transparent space, blue atmosphere at the limb,
  fading out by z6.5). The scene draws a seeded starfield behind the
  canvas whose opacity rides the projection blend band (5 → 6.5). The
  sphere is clean: countries/cities/sea names and boundary ink hold to
  z4–5.
- **Flight grammar**: first request = spin (resting sphere → destination
  meridian, apex `SPIN_ZOOM` 2.2 — the whole planet in frame) + slow 3s
  fall; every later request = climb (1.6s) + spin (1.6–3.4s by distance)
  + the same fall; after every landing a 9s +0.35-zoom breathing drift.
  Resting image stays `GLOBE_ZOOM` 3.0 (overfilled limb).
- **Mid/deep zoom regrade**: Apple-dark-graded road width ramps (hairline
  minors, crisp majors — `ROAD_WIDTHS` in the generator), glow underlays
  taper to 0 by z11.5 (both styles), non-interstate US shields join the
  green pill language, water lightens to `#0a1424` past z12, flat
  building footprints from z14 (`building_flat`; extrusion ban stands),
  rail/metro stations from z12 and bus stations from z14.5 as
  transit-blue circle+label layers, landcover greens lifted
  (`#12241a`/`#101f15`), country labels take the state-caps letterspaced
  treatment.
- **UI type is Exo / Exo 2** (variable woff2s in `src/assets/fonts/`,
  OFL): Exo on `--font-display`, Exo 2 on `--font-text`/`--font-mono`
  with tabular numerals; Apple stack as fallback. The map canvas keeps
  Noto Sans — cartography is not chrome.

Shared chrome over it, unchanged: grid, notch, docked ring, icon dock,
corner tags (`[ > exit ]` + `[ <phase> ]` + status line bottom-left, POI
count bottom-right at `right: 190px`), place card top-left. No command
pill.

## News dashboard (frame 7)

- **20px market tape** — unchanged: full-bleed, 8.5px mono items scrolling
  46s, `SYMBOL price ±%`, semantic colour on the delta only.
- **Stage** — `grid-template-columns: minmax(0,1.76fr) minmax(0,1fr)`,
  13px gap, `padding: 12px 14px`, over the fine grid.
- **Left column** — rows `minmax(0,2.35fr) minmax(0,1fr)`:
  1. *Broadcast pane*: bare — media edge-to-edge over the dressed set
     (starfield + planet), 1px `rgba(90,170,255,.10)` hairline border. The
     feed's own graphics carry network marks and chyrons; the chrome draws
     **no** panel head, netmark, LIVE badge, headline overlay, chyron, or
     COMING UP strip. Stream priority and honest standby copy unchanged.
  2. *Headlines*: `TOP_HEADLINES // {TOPIC|WORLD}` mono label (8px,
     `.22em`), then up to 4 rows: two-digit rank (8px, dim cyan) +
     headline (12.5px, `rgba(226,242,255,.90)`, 1-line clamp) + source ·
     time subline (7.5px mono). Hairline separators. The story being
     explained reads brighter.
- **Right column** — rows `minmax(0,1fr) minmax(0,2.6fr)`:
  1. *Chart*: hairline panel, `rgba(8,15,26,.55)` fill. Label
     `MARKETS // {LABEL}` left, `▲/▼ ±%` right (semantic colour). Area
     chart fills the middle: 1.6px `non-scaling-stroke` cyan line with soft
     glow, gradient fill to transparent. Bottom-left readout: source (7.5px
     dim) over price (20px mono, weight 300, glow).
  2. *Console*: no panel chrome — text on the canvas, filling from the
     chart downward. Owner turns `> …` at `rgba(240,250,255,.96)`; short
     Eevee turns `rgba(215,235,255,.88)`; long narration (>180
     chars) settles to the dim tone `rgba(160,195,235,.55)`. 11.5px,
     line-height 1.55, 9px gaps. The shell's command field docks at the
     panel foot as the reel's `> enter message...` line (prompt caret,
     lowercase placeholder, ghosted voice/system buttons), stopping
     `188px` short of the right edge to clear the ring.
- **BREAKING** stays a transient centred interrupt banner; the away brief
  stays an overlay. Neither is part of the resting composition.

## Do not

- Do not reintroduce the greeting bar, chyron strip, COMING UP, INDICES
  table, or INTELLIGENCE FEED to the news view — the frames do not have
  them.
- Do not swap the cyan accent; green/red carry market direction only;
  broadcast red belongs to the feed and the BREAKING interrupt.
- Do not put a caption under the docked ring; state lives in corner tags.
- Do not invent data to fill any slot. Render the chrome and state the
  absence in the section's own body copy.
