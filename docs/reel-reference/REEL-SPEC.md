# Reel reference — the 1:1 target

Source: five Instagram reels by **@huwprosser** (`#jarvis #ai #vr`), his JARVIS desktop HUD.
Connor's instruction (2026-08-06): *Eevee's UI is to be identical — same fonts, same features, same
widgets, same per-screen animation, same map, same view.* This file is the reference of record.

> **Owner clarification, 2026-08-06 (IMG_1996/1984/1985/1988/1989/1997/1998/1999/2001/2040/2041/2042):**
> the screenshots are an inventory of **exclusive scenes**, not a list of chrome to weld onto every
> scene. The awake idle, sleep, map/globe, and camera/data compositions below supersede any older
> wording that describes a permanent widget wall, narration feed, side rulers, corner ornaments,
> runtime banner, status labels, or command surface.
>
> **Navigation clarification (latest owner direction):** minimal resting composition does not remove
> destinations. The persistent tab bar contains exactly seven full-screen features: Core/Home, Chat,
> Map, Music, News/Media, Cortex, and Crew/Agents. Camera is the exception: it has no tab and opens
> only when Eevee is explicitly asked to open it. A widget is an on-demand miniature of its
> corresponding full-screen feature; selecting a feature tab must never substitute the mini widget
> or cause it to appear at idle.

All observations below are read from the downloaded videos and extracted frames. Curated frames live
in `./frames/`. Everything is filmed off a Samsung ultrawide (and a Dell in one reel) with a phone,
so **colour is camera-shifted warm and bloomed**. Treat hue as approximate; treat structure and
relative choreography as high-confidence evidence, and timing as accurate to roughly ±0.2s where a
timestamp is stated.

| Reel | Length | What it shows | Frames |
|---|---|---|---|
| `DXu9zHeiCNi` | 75s | Boot → clock → full-bleed live map (US north-east) | `map_A`, `map_B`, `map_enter`, `map_orb`, `map_labels` |
| `DYcGx6Do4rv` | 35s | Orb idle → camera/gesture view → content panels | `cam_A`, `cam_panel` |
| `DYBC0wFoEUh` | 52s | Boot+clock → news/markets dashboard building in | `dash_A/B/C`, `dash_*`, `boot_to_dash` |
| `DYEhKXXIW5Q` | 26s | Long hold on the orb; clock `22:03` | `orb_A`, `orb_ring`, `orb_dock`, `orb_clock`, `wordmark`, `boot_orb` |
| `DXqzCjUiA-B` | 56s | **Widgets**: chat + Spotify, then desk camera, then orb reassembly | `widget_*` |

All five videos were fetched on 2026-08-06. The fifth Reel is no longer an evidence gap: its widget,
camera, and orb-return choreography was measured from a fresh 8fps/10fps extraction.

---

## 1. The architecture, in one sentence

**A full-bleed scene compositor in which each state owns only the chrome visible in its reference
frame. Features can coexist in the product, but they do not coexist on the resting canvas.**

| Scene | Exact resting composition |
|---|---|
| Awake | navy grid, static top notch/tick band, one centred ring, five-icon dock, page indicator, cyan edge rails |
| Sleep | smooth navy, point sphere, clock/date, page indicator |
| Map/globe | full-bleed real map or globe, top notch/ticks, five-icon dock, one lower-right ring |
| Camera/data | full-bleed camera, measured data panels, five-icon dock, one centre-right ring |

Chat, News/Media, Cortex, Crew, map, music, and core remain explicit tabbed surfaces. Camera is
voice/presentation-raised only. Mini widgets are separately summoned on demand. Neither full-screen
content nor mini widgets are permanent ambient overlays.

---

## 2. The orb — the single most important object

Read from `orb_ring.jpg` (4× upscale) and `map_orb.jpg`.

Concentric, outside → in:

1. **Cardinal tick clusters** at N / E / S / W, ~1.9× the ring radius. Each is a stack of ~5 short
   bars of *varying* length (a mini barcode). N/S are rows of vertical bars; E/W are columns of
   horizontal bars — the same motif rotated 90°. White, ~60% opacity.
2. **Particle field** — small white dots and short dashes scattered in an annulus around the orb, at
   random rotations. Some are single dots, some are `//` double-dashes. They **drift slowly**; they
   do not orbit rigidly.
3. **Outer bloom** — a wide, soft, blurred blue halo. This is the dominant visual mass. Bright
   azure, roughly `#2E9BFF` core falling to transparent over ~0.6r.
4. **Sweep arcs** — two to three *separate* arc strokes sitting outside the main ring, at different
   radii and different lengths:
   - a thin blue arc, roughly 9 o'clock → 5 o'clock,
   - a **thick bright white arc** with rounded caps at the bottom (~5–7 o'clock),
   - a second thinner white arc offset further out (~7–8 o'clock).
   These rotate at *different* rates — that is what makes it read as mechanical rather than as a
   spinner. Full revolution is slow: on the order of **8–12s** for the bright arc.
5. **Ring stroke** — one crisp thin ring, near-white with a faint cyan-green cast
   (`#CFFFF5`-ish), ~2px at a ~110px orb. This is the hard edge inside the soft bloom.
6. **Inner disc** — *not opaque*. On the map view the map is faintly visible through it. Very dark,
   slight radial gradient, ~85% black.
7. **Wordmark** — centred, white, **light weight**, wide tracking (~0.18em). See §3.

**Idle behaviour:** the bloom breathes (subtle brightness oscillation, ~4s), the arcs rotate, the
particles drift. It never sits still, and it never spins fast.

**Placement:** dead centre on awake; bottom-right on map/dashboard; centre-right on gesture camera.
The shell owns one moving ring across those states. Sleep is deliberately different: IMG_2042 uses
the point sphere, not the ring. Desk camera also hides the ring for its measured crossfade/reassembly.

**Sizes observed:** `0.20–0.23H` awake, `0.18–0.21H` map, and `0.13–0.16H` camera.

---

## 3. Typography

**Display / wordmark** — `wordmark.jpg` at 12×.
A geometric sans, **light weight**, wide tracked. Diagnostic letterforms: `J` has no top bar and a
shallow hook; `A` has a pointed apex with a low crossbar; `R` has a rounded bowl and a straight
diagonal leg; `S` has flat horizontal terminals; stroke weight is optically uniform.

→ Closest available match: **Exo 2, weight 300, `letter-spacing: 0.18em`, uppercase.**
This is a judgement call, and a defensible one: `apps/desktop/icons/OFL-Exo.txt` is already in this
repo, so Exo is already licensed and vendored here. If it reads wrong at size, the next candidates
are Titillium Web Light and Jura. It is **not** Orbitron (too squared) and **not** Michroma (too wide).

**Everything else is monospace.** Ticker, headlines, transcript, panel headers, status bar,
command bar — all mono, all small (roughly 10–13px on a 1440p screen). Panel headers are
**uppercase mono with `//` separators**: `COMMODITIES // 1M`, `TODAY_HEADLINES // WORLD // BRIEF`.
Body/transcript text is sentence case mono.

There is **no proportional text anywhere except the wordmark.** That is a large part of why it reads
as an instrument rather than a website.

---

## 4. Colour and material

| Role | Value (approx, camera-corrected) |
|---|---|
| Background void | `#080D18` → `#0D1B33` (very dark navy, slight vertical gradient) |
| Grid lines | `rgba(140,180,255,0.05)` — barely there, ~64–80px cells |
| Primary accent | `#2E9BFF` azure |
| Ring highlight | `#CFFFF5` near-white cyan |
| Text primary | `#FFFFFF` |
| Text dim | `rgba(255,255,255,0.55)` |
| Positive delta | `#3FD97F` green |
| Negative delta | `#FF4D5E` red |
| Alert / stop | `#FF3B30` (the `[stop]` control is red) |
| Panel fill | `rgba(16,28,48,0.55)` with backdrop blur |

Panels are **translucent dark glass with a 1px cool border** and a soft outer glow. The chart card
sits inset inside its panel with its own darker fill and its own border.

---

## 5. Widgets and panels

Observed widget types, with their exact chrome:

**Header tab.** Every floating/instrument widget has a small **chamfered tab** at its top-left — a
parallelogram with an angled right edge, filled solid cyan, with the widget name in *dark* text on
it. This is the single most distinctive chrome element. It is not a rounded pill or plain bar. The
dashboard's large video tile is the exception and remains a plain bordered rectangle.

1. **Chat / terminal widget** (`DXqzCjUiA-B` poster)
   - Transcript with `$` prefix for the user, `>` prefix for the assistant, one blank line between turns.
   - Assistant lines are **bold**; user lines are regular and dimmer.
   - A thin horizontal progress/underline rule beneath the log.
   - Input row: `> enter message...` placeholder.
   - Footer row: `[+ img]` at left, `[send ↵]` at right, and **`[stop]` in red only while a turn is
     active**.

2. **Commodities / chart widget** (`dash_chart.jpg`)
   - Header `COMMODITIES // 1M`, and a **`+7.27%` delta at the panel's top-right**.
   - Inset card, near-black, 1px cyan border, soft glow.
   - Series label top-left inside the card (`SILVER`), timeframe bottom-right (`1M`), latest value
     bottom-left (`77.94`) in bold white.
   - The line is a **hard polyline — no smoothing, sharp vertices** — ~2px cyan, with a filled area
     beneath fading cyan→transparent.

3. **Headlines widget** (`dash_headlines.jpg`)
   - Header `TODAY_HEADLINES // WORLD // BRIEF`.
   - Rows: a dim 2-digit index (`04`, `05`, `06`…), then the headline in **bold white mono**, then a
     second line `source.com · 15 hours ago` in dim smaller mono. Faint rule between rows.
   - When it fails it says so in-place, in the panel, in plain text:
     `Failed to fetch Brave headlines: HTTP Error 402: Payment Required` (`cam_A.jpg`). **Errors are
     rendered as content, not swallowed.** Same for `Market data unavailable.` top-left.

4. **Music / Spotify widget** (`DXqzCjUiA-B` poster)
   - Album art thumb at left with an `IDLE` badge.
   - Track title bold white (`Still into You`), artist dim beneath (`Paramore`).
   - Scrub bar with elapsed at left and total (`3:36`) at right.
   - Transport row: previous / play / next / repeat as small square icon buttons.

5. **Video tile** — a live stream (Sky News, Bloomberg) in a plain rectangle, chyron and all, with no
   decoration beyond a thin border. On the dashboard it is the dominant left-hand mass (~65% width).

---

## 6. Persistent chrome

- **Ticker** — full-bleed across the very top on dashboard and gesture-camera views. It is absent on
  the map and centred idle views. Items: `LABEL  VALUE  ±X.XX%`, label and value white, delta
  green/red. Wide gaps between items. Scrolls right→left, slow and linear, seamless loop.
- **Frame notch** — a small bracket/step shape centred on the top edge, like a HUD frame joint.
- **Edge ruler ticks** — short dashes running down the left and right edges (and along the top),
  evenly pitched. Very dim.
- **Corner brackets** — L-shaped accents at the screen corners.
- **Dock** — bottom centre, stroke icons separated by thin `│` dividers. The map/gesture-camera
  references carry five slots: core/home, chat, video camera, folded map, music. The later widget
  and desk-camera Reel carries the same strip with the map slot omitted. Lucide/Feather weight,
  white, ~20px. Below either variant: a **row of small dots** — a page/widget indicator.
- **Command bar** — bottom right, bracketed mono controls, dim white:
  `[reasoning:off]  [voiceover]  [new chat]  [sleep]`. Readable verbatim in `map_orb.jpg`.
- **Clock** — large mono, centred under the orb on the boot/idle screen (`23:59`, `22:03`, `00:17`).
  Present whenever the orb is centred.
- **Status** — `connected` bottom-left with an indicator dot (`cam_A.jpg`).

---

## 7. Motion — the part that matters most

Measured from 8fps extractions (`boot_orb.jpg`, `boot_to_dash.jpg`, `map_enter.jpg`).

**Boot.** Orb resolves at centre with the clock beneath it, and then *holds* for a long time — several
seconds of nothing but the orb breathing and its arcs turning. The reels are patient. There is no
rush to content.

**Dashboard panel entrance — the signature dashboard move.** From `boot_to_dash.jpg`, unambiguous
across 40 frames:

1. The panel's **outline draws in first** — thin empty wireframe boxes, no fill, no content.
2. The fill/glass arrives.
3. **Content streams in** — article text appears progressively line by line, the video panel goes
   black (loading) then the stream starts, the chart draws.
4. Panels are **staggered**, not simultaneous — left panel leads, right follows.

This is the dashboard's assembly language: *structure first, then substance.*

**Floating widget entrance.** The fifth Reel does **not** draw empty outlines first. The Spotify
panel slides/pops/fades in already filled at roughly 5.5–5.8s; chat follows around 6.2–6.5s. Music
closes around 13.5s while chat remains. These are overlapping, filled glass panels, and the music
panel visibly occludes the orb.

**Camera transition.** Orb and remaining chat fade around 21.5–22.0s, the desk camera crossfades in
around 22.5–23.5s, and the camera closes around 27.8s. The orb then reassembles tiny→full around
28.0–28.8s. The camera opens again around 33s and closes around 43.5s.

**View changes.** The background swaps beneath stationary frame chrome. The orb translates to its
new position for ordinary surface changes; desk camera alone hides it and triggers the measured
reassembly on return. The dock/notch remain anchored. The ticker appears only on the dashboard and
gesture-camera surfaces.

**Idle.** Constant low-amplitude life: arc rotation, bloom breathing, particle drift, ticker crawl.
Nothing static, nothing fast.

---

## 8. The map

`map_A.jpg`, `map_labels.jpg`. The settled destination is a **real slippy map**, not a decorative
flat illustration. During the long flyover the Reel briefly uses a 3D Earth/globe projection before
settling into the north-east US slippy-map view.

- Legible: `New York`, `Philadelphia`, `Hartford`, `Boston`, `Providence`, `CONNECTICUT`,
  `RHODE ISLAND`, `MASSACHUSETTS`, `NEW JERSEY`, plus **interstate shield markers** (I-95 etc.).
- Dark theme: land near-black navy, **water pure black**, road network glowing faint blue/violet,
  city labels white, region labels letterspaced grey.
- Full-bleed — it is the *background layer*, with the HUD floating over it. No panel frame, no inset.
- Earlier in the same reel it is zoomed out over Britain, crosses the Atlantic through the brief
  globe projection, and then reaches the US east coast, so it **flies** between locations.
- The label typography and the shield glyphs read as Google/Roboto-family. Our MapLibre style
  (`reelMap.style.json`) is the closest thing we control.

---

## 9. Naming

The reference says `JARVIS` in the ring. Ours says **`EEVEE`** — that is the one deliberate
difference, and it is not up for debate. Everything else tracks the reference.

---

## 10. Gap list — reference vs. current Eevee working tree

Re-audited against the current source and installed app on 2026-08-06. Closed gaps are removed so
this list cannot send a later pass back toward already-rejected UI. Ordered by visual impact. The
owner's style freeze remains in force: these are evidence items, not authorization to restyle.

| # | Gap | Where |
|---|---|---|
| 1 | **Cold boot is still abbreviated** — the awake ring assembles, but the clock-under-ring and measured long hold are not a dedicated boot phase | `App.tsx`, `SentinelFace.tsx` |
| 2 | **Floating-widget lead order is reversed** — the Reel brings Music in before Chat; current stagger brings Chat first | `reelWidgetLayer.css` |
| 3 | **Dashboard entrance needs timeline proof** — outline/fill/content staging exists, but the shell entrance mask ends before the longest child sequence | `styles.css`, `jarvisHud.css` |
| 4 | **Shared command-bar/page-marker coverage is incomplete** on Chat, Cortex, and Crew | `App.tsx`, `styles.css` |
| 5 | **Gesture-camera market parity is partial** — status and chart panels exist, but the measured ticker is absent | `CameraSurface.tsx` |
| 6 | **Reference commodities cannot be guaranteed by current market data**; the card falls back to whatever live instrument is available | ambient market provider / `JarvisHud.tsx` |
| 7 | **Headline age is rendered as a clock time**, not the measured relative-age label | `JarvisHud.tsx` |
| 8 | **Chat image attachment is still disabled** because no transport contract is connected | `ChatSurface.tsx`, `ReelWidgetLayer.tsx` |
| 9 | **Crew shows Eevee→agent dispatch, progress, and reports, not agent↔agent handoffs** | `crewModel.ts`, `CrewSection.tsx`, runtime roster contract |
| 10 | **Native pixel/timeline capture is pending while the Mac is locked**. The release is signed, byte-matched, running from `/Applications`, and the browser production surface has been visually audited | installed app / browser verification receipt |

The current ring component contains the measured crisp inner stroke, independent white/blue arcs,
cardinal barcode clusters, particles, bloom, and light wordmark, and the shared shell owns its one
runtime instance. Preserve that geometry and ownership.

> **Browser-preview note.** Outside the Tauri shell the bridge can be offline and drive the live
> luminosity token low. Visual tests must force a representative live presence or run the installed
> app; a dim offline screenshot is not evidence that the ring geometry is missing.

---

## 11. Feature parity — what his build does that ours must

The instruction is features, not just finish. Observed capabilities, in reel order:

| Feature | Seen in | Ours |
|---|---|---|
| Boot sequence: orb assembles, clock beneath, long hold | all 5 | **partial** (#1) |
| Persistent orb across every screen | all | present; one shell-owned ring |
| Full-bleed live slippy map that **flies** between cities | `DXu9zHeiCNi` | present and route-tested |
| Live TV stream as a first-class panel | `DYBC0wFoEUh` | exists (`BroadcastPane`) |
| Markets ticker across the top edge | `DYBC0wFoEUh` | dashboard present; gesture camera partial (#5) |
| Commodities chart card w/ hard polyline + % delta | `DYBC0wFoEUh` | mechanics present; live instrument parity partial (#6) |
| Headline list w/ index, source, age | `DYBC0wFoEUh`, `cam_A` | index/source present; relative age partial (#7) |
| Terminal transcript `$`/`>` w/ `[+ img]`, `[send ↵]`, active red `[stop]` | `DXqzCjUiA-B` | present; image attachment partial (#8) |
| Full-bleed desk camera plus gesture camera/reticle mode | `DXqzCjUiA-B`, `DYcGx6Do4rv` | present; desk entry/exit is sequenced |
| Music widget: art, IDLE badge, title, artist, scrub, prev/play/next/repeat | `DXqzCjUiA-B` | present |
| **Multi-intent** — open chat and Spotify together | `DXqzCjUiA-B` | present and request-scoped |
| Errors rendered as content, in-panel | `cam_A` | partial |
| Command bar `[reasoning:off] [voiceover] [new chat] [sleep]` | `map_orb` | present on measured surfaces; cross-tab coverage partial (#4) |
| Widget page-dots under the dock | `DXqzCjUiA-B` | present; cross-tab coverage partial (#4) |

Live bugs found in passing (not reel-related, worth fixing anyway): `styles.css:3891` references
undeclared `var(--font-ui)`; five red-era colours survive in an azure palette including
`rgb(255 214 208 / 90%)` at `:4600`, a pale pink the palette header explicitly bans by name;
`index.html` still ships `theme-color="#fafafa"`; `ensure_local_tts` is the one `#[tauri::command]`
never registered; `eevee://consent-requested` is emitted with no UI listener.
