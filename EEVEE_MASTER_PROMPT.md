> **HISTORICAL — do not work from this document.** Superseded as the active
> work order by `EEVEE_REBUILD_PLAN.md` (see its header). Every path below is
> wrong: the repository moved to `~/E.E.V.E.E` when six scattered worktrees
> were merged on 2026-08-05, `~/Developer/Eevee` no longer exists, and the
> crate and file names here (`monday-runtime`, `monday-voice`) were renamed.
> Its posture is wrong too — it gates work on Connor confirming each section,
> which is the ask-first behaviour he has since ordered out; only spending
> money and touching credentials wait for him now. Kept because §4's wake-word
> spec and the five original defects are still the record of what was decided
> on 2026-07-27. An agent handed this file will work against phantom paths.

# Eevee Master Prompt
## The Three Engines: Conversation, Intelligence, Presentation
### Five defects, one architecture — HUD parity, always-on wake word, briefing intelligence, map fidelity, and JARVIS-grade conversational presence

**Repository:** `/Users/connorrivera/Developer/Eevee`
**Prepared for:** Connor
**Prepared by:** Claude, working session dated 2026-07-27
**Audience:** the engineer or coding agent (human or AI) who will implement these fixes inside the Eevee codebase
**Status:** specification and implementation mandate — ready to build. Four open design questions were decided by Connor on 2026-07-27 and are recorded in §11.1; the remaining open items in §11.2 do not block starting.

---

## 0. How To Use This Document

This is a working spec, not a wish list. It exists because Connor described five concrete, observed defects in the running app — with screenshots as evidence — and asked for a document precise enough that an engineer (or an AI coding agent operating inside this repo) can pick it up cold and fix all five without re-litigating what "done" means.

Every section below follows the same shape: what is actually happening today (grounded in the real files, functions, and line numbers found in this repository during research), why it is happening, what the target behavior is, and how to know when it is fixed. Where a recommendation goes beyond what currently exists in the codebase — for example, the wake-word engine, which does not exist at all today — that is called out explicitly as new work, not a "fix," so nobody mistakes a build task for a bug fix.

This document assumes familiarity with the project's own conventions, which should be followed rather than reinvented:

- `docs/hermes-profiles/COMMUNICATION.md` — the truthfulness and reporting contract. It applies to human engineers and coding agents exactly as it applies to Hermes specialists: never claim a fix works without evidence, never present a partial fix as complete, keep "observed," "verified," and "attempted" distinct when reporting back to Connor.
- `docs/handoff/HUD-STATE.md` — the project's running decision log for HUD work (entries `H-D1`, `H-D2`, ... `H-D21` at the time of writing). Any HUD-related change made as a result of this document should be logged there in the same format, because the last four entries (`H-D18`–`H-D21`, all dated today) are literally the orb bug this document opens with — the team has already tried to fix this once today and the fix did not fully land in what Connor is seeing. That history matters; skipping it risks repeating the same failed unification pass a third time.
- `docs/architecture/monday-architecture-constitution.md` and `docs/architecture/kernel-charter.md` — Rust owns runtime facts, state, and policy; the model is advisory; nothing here should be read as license to let a model silently decide UI state or claim task completion without verification.
- `research/jarvis-mlx` — a working (if dated) offline voice-assistant prototype checked into this repo purely as a read-only reference for Section 4's wake-word build. It is not a dependency, not something to run inside the Tauri app, and not tracked by Eevee's own git history. §4.3.1 explains exactly what to take from it.

Five defects, five sections, each independently shippable. They touch mostly disjoint files, so they can be worked in parallel or in any order, with one exception: Section 3 (orb chrome parity) and Section 6 (map) both touch `App.tsx`'s `ambientView` switch and should not be developed simultaneously by two people without coordinating on that file.

**Read Section 2 before starting any of them.** It defines the three-engine model — Conversation, Intelligence, Presentation — that every defect below maps onto, states what Eevee already has (which is considerably more than it looks like from the outside, and includes a full orchestration layer that must not be rebuilt), and sets the boundary rules that keep the five fixes from bleeding into each other. Section 12 records what is deliberately *not* being built yet and under what condition to revisit it, so that deferred work stays deferred by decision rather than drifting into scope.

---

## 1. Executive Summary of the Five Defects

1. *(Presentation)* **The sleeping-panel orb and the awake orb don't match.** Connor's screenshots show two visually distinct HUD treatments — a bare ring with a clock when Eevee is idle, and a much richer ring with particle accents, a footer telemetry bar, and status readouts when Eevee is awake. Connor is explicit: the awake one is "the one that's real," and the idle one needs to be brought up to match it, not the other way around.

2. *(Conversation)* **The microphone stops listening after the first message and never comes back.** Today's behavior is push-to-talk-with-a-timer, not always-on. Connor wants Eevee to listen continuously, wake on "Eevee," "Hey Eevee," or the word "Eevee" appearing anywhere in a sentence, then stay actively listening for a follow-up window afterward — the way a name-triggered assistant should behave, not a walkie-talkie.

3. *(Intelligence)* **News-briefing narration is generic and the visuals don't track the topic.** Eevee reads headlines in a flat, non-specific way, and the on-screen visuals (video, maps, charts) don't change in step with what she's actually talking about at that instant.

4. *(Presentation)* **The map looks wrong.** It's rendering as a zoomed-in, photorealistic 3D building view instead of the clean, muted, glowing vector-globe look Connor showed in three reference reels — those reels are the target, pixel for pixel in spirit if not literally.

5. *(Conversation)* **Eevee doesn't talk like JARVIS talks to Tony Stark.** Today's conversational model is turn-by-turn and self-contained; it doesn't carry a topic forward, doesn't proactively riff or joke the way JARVIS does, and doesn't let Connor say something like "pull up a map of where that happened" in the middle of a briefing and have Eevee just do it in context.

Each of these gets its own full section below, including the current implementation as found in the repository, root-cause analysis, the target spec, and acceptance criteria.

---

## 2. The Three Engines — Architecture, Scope, and Non-Negotiables

### 2.1 The model

Eevee is three engines sharing one Rust runtime. Every defect in this document, every capability that exists today, and every feature added later belongs to exactly one of them. This is not a proposed re-architecture — it is a naming of what the codebase already does, adopted here because having stable names for the three halves of the system makes it obvious where new work belongs and, more importantly, where it *doesn't*.

**The Conversation Engine** owns the exchange itself — everything between Connor opening his mouth and Eevee finishing her reply, plus everything she remembers about it afterward. Its scope: wake word, turn-taking, microphone state, transcription, voice delivery, dialogue, memory, context and topic threading, and personality.

*What exists today:* `apps/desktop/ui/src/hermesVoice.ts` (the `HermesVoiceSession` class, `VoicePhase` state machine, ElevenLabs Scribe Realtime v2 streaming transcription, TTS playback), `crates/monday-voice`, `apps/desktop/src/elevenlabs.rs` (voice/model pinning, Keychain credentials), `crates/monday-runtime/src/prompt.rs` (`eevee_core_instructions`, `validate_eevee_response`), `crates/monday-runtime/src/conversation.rs` (`PersonalityDefinition`, `OwnerProfile`, `ConversationContext`, `ConversationTurn`, `ConversationIntent::classify`).

*What's broken or missing, addressed here:* no wake word of any kind (§4), microphone never re-arms after the first exchange (§4), no topical thread continuity (§7), personality that reads terminal rather than conversational (§7).

*Named gap not closed by this document:* **memory is thinner than the architecture implies.** `docs/architecture/memory-specification.md` describes a memory model, but what the conversational path actually receives is a flat recency window — the last 40 turns, each truncated to 1,200 characters, re-derived from scratch every turn with no durable summarization, no entity store, and no retrieval. The `active_topic` work in §7 is the first real step beyond that window, but genuine long-term memory (what Connor told Eevee last week, standing preferences, facts about ongoing projects) remains unbuilt. Treat that as Conversation Engine scope, deliberately deferred to §12 — not as something to improvise inside the §7 work.

**The Intelligence Engine** owns everything Eevee knows or goes and finds out. Its scope: news aggregation, media and video retrieval, maps and geocoding, finance, weather, search, timelines, and the supporting visual assets that accompany any of it.

*What exists today:* `apps/desktop/src/ambient_hud.rs` (news headlines refreshed every 300s and capped at 30, market data from Yahoo quotes and Coinbase candles every 60s, `find_story_video` shelling out to `yt-dlp`, `choose_story_candidate` word-overlap matching, `run_ambient_hud_loop`), `mapSceneModel.ts` geocoding, `crates/monday-mcp` capability integrations behind policy gates, `crates/monday-agents` Hermes specialist dispatch, `core_router.rs` classification and worker-adapter routing.

*What's broken or missing, addressed here:* narration is generic rather than information-dense (§5), `yt-dlp` failures are indistinguishable from "no match found" (§5), no per-segment supporting visuals beyond a single video (§5), no way to surface a map from conversation (§7).

*Named gaps not closed by this document:* weather, general search, and timelines are all in this engine's scope and are currently absent or partial. When they are added, they follow the existing convention visible in `ambient_hud.rs` — external data crosses the wire tagged `trust: "untrusted_external"`, and unavailable adapters are reported honestly rather than presented as working.

**The Presentation Engine** owns everything rendered. Its scope: orb states, HUD chrome, panels, layout, transitions, animation, motion, and map rendering.

*What exists today:* `EeveeRing.tsx` + `eeveeRing.css` (the single shared ring, post-`H-D21` unification), `presenceModel.ts` (`resolvePresence` → semantic/health/attention state classes), `SentinelFace.tsx` (sleep and awake faces), `JarvisHud.tsx` (`HudOrb`, `BroadcastPane`), `MapScene.tsx` + `mapEngine.ts` + `reelMap.style.json` (MapLibre GL), `CortexHud.tsx`, `cortexScene.ts` (WebGL background), `App.tsx`'s five-way `ambientView` switch (sentinel / hub / cortex / news / map).

*What's broken, addressed here:* sleep-state HUD chrome missing relative to awake (§3), map rendering as photoreal 3D street view instead of the reel's vector aesthetic (§6).

### 2.2 Defect-to-engine map

| Section | Defect | Engine |
|---|---|---|
| §3 | Sleep/awake HUD chrome parity | Presentation |
| §4 | Always-on wake word + mic re-arm | Conversation |
| §5 | Briefing narration + real-time visuals | Intelligence (rendering surface in Presentation) |
| §6 | Map fidelity to the reels | Presentation |
| §7 | Topic continuity, personality, `show_map` | Conversation (action target in Intelligence/Presentation) |

Two of the five straddle a boundary, and both do so in the same direction — an engine that *decides* handing to an engine that *renders*. That is the correct direction and the boundary rule below governs it.

### 2.3 The boundary rule

Engines communicate through the Rust runtime. They do not reach into each other.

The Presentation Engine never fetches. The Intelligence Engine never renders. The Conversation Engine never decides UI state on its own authority — it may *request* a view change through an enumerated, runtime-validated capability (that is exactly what `show_map` in §7 is), but the runtime authorizes and the Presentation Engine executes. This is the architecture constitution's "model output is advisory until authorized by the Kernel," restated in the three-engine vocabulary, and it is the single rule most worth holding onto when a fix feels like it would be quicker if one engine just reached across into another.

Concretely, this is why §5's supporting-visual work routes through the same map path as §6 rather than building its own, and why §7's `show_map` does the same. There should be exactly one implementation of "show a map" in this codebase, owned by the Presentation Engine, called by anything that needs it.

### 2.4 What Eevee already is — and what not to rebuild

This section exists because an outside architectural review of this project, conducted without repository access, characterized Eevee as *"basically ChatGPT with a skin"* — a thin UI over a hosted model API, missing an orchestration layer, and in need of a ground-up "core" rebuild centered on a small fine-tuned model doing intent routing. That analysis was explicitly speculative about the codebase, and on the central point it is wrong. Acting on it would be the most expensive mistake available in this project right now, so the correction is recorded here in the spec rather than left to be rediscovered.

Eevee's own README, first paragraph: *"Specialized execution is classified by the **Eevee Core Router** and handed to registered local worker adapters; unavailable adapters are reported explicitly and never presented as completed work."*

The orchestration layer is not missing. It is `core_router.rs`, and around it sit `ConversationIntent::classify()` doing per-turn intent classification, `crates/monday-actions` holding typed tasks/events/tools/policy primitives, `crates/monday-kernel` holding authority, `crates/monday-agents` dispatching constrained Hermes specialists under a schema-validated result contract (`docs/hermes-profiles/COMMUNICATION.md`), `crates/monday-mcp` gating capabilities behind policy, and a documented approvals/evidence/retry/recovery model for durable goal execution. That is a more rigorous orchestration layer than the one the review proposed building, not a missing one.

Two specific instructions follow, and they are non-negotiable:

**Do not replace deterministic Rust dispatch with a small fine-tuned model emitting JSON intents.** The proposal was to have a 3B-class local model emit things like `{"intent": "OPEN_CALENDAR", "action": "show_calendar"}` as the routing layer. Eevee currently has typed Rust that cannot hallucinate an action, invent a tool that doesn't exist, or drift from its schema. Swapping that for a small model's best guess would place a hallucination surface in the exact layer whose entire purpose is being the reliable part, and it directly inverts the constitution's "advisory until authorized" stance — the model would be *deciding* rather than *proposing*. Small models are excellent where the cost of being wrong is low. Dispatch is not that place.

**Do not run a general-purpose LLM for wake-word detection.** The same review listed wake word as a job for the small local Llama/Qwen model. Running a multi-billion-parameter transformer continuously against a live microphone stream is a battery furnace that would still perform worse at keyword spotting than the few-megabyte purpose-built detector specified in §4. This is what `livekit-wakeword` is for.

What the review got right is worth keeping, and it is genuinely useful: the fast-controller / slow-reasoner split is a real and correct pattern (it is the same idea as Thinking Machines Lab's interaction-model plus background-model architecture, and the same thing the original JARVIS-builder was describing with "small, heavily RL'ed, pretty dumb" plus "slow af, but smart af"). It is also correct that training a model from scratch is unnecessary here. That pattern has a real place in Eevee's future — but as a **latency** solution inside the Conversation Engine, not as a replacement for routing. §12.1 records exactly what it would be and when to build it.

### 2.5 Shared principles & non-negotiables

Beyond the boundary rule, a few principles apply across all five fixes, because they come directly from how this codebase already thinks about itself and violating them would make any of these fixes worse than doing nothing:

**Fail closed, never fake it.** `COMMUNICATION.md` says it plainly: never invent progress, evidence, or completion. If the wake-word engine can't get a clean audio frame, Eevee should look and sound like she's not listening — not fake an "armed" indicator while capturing nothing. If a story has no matching video, the app already does this correctly (`choose_story_candidate` returns nothing rather than a mismatched clip) — every new visual-sourcing feature added under Section 5 must preserve that same fail-closed posture rather than defaulting to something generic that looks like it succeeded.

**The Rust runtime owns truth; the UI reflects it.** Per the architecture constitution, state and policy live in Rust; the model and the React layer are consumers. Nothing in this document should be read as "have the LLM decide when the mic is armed" or "have the LLM decide the map's zoom level" — those are deterministic state-machine and rendering decisions that belong in `hermesVoice.ts`/Rust and `MapScene.tsx`, not in a prompt.

**Reference imagery is the spec.** For Sections 3 and 6 in particular, Connor supplied reference material (the awake-orb screenshot, and the three reel screenshots for the map) that is more authoritative than any prose description of "should look nice." Treat `docs/handoff/hud-target-*.png` and the reel screenshots the same way `HUD-VISUAL-SPEC.md` already treats its own reference frames: as the literal acceptance bar, checked by side-by-side comparison, not by eyeballing "close enough."

**No regressions to the other four while fixing one.** `EeveeRing.tsx`, `App.tsx`, and `hermesVoice.ts` are shared dependencies of nearly everything else in this document. Changes to orb chrome (Section 3) must not touch ring geometry that Section 6's `MapScene.tsx` docked ring depends on; changes to the voice state machine (Section 4) must not change the `VoicePhase` values that the personality/topic work in Section 5 reads to decide when Eevee is free to speak.

**Log the decision.** Every substantive change coming out of this document — orb chrome, wake-word architecture, map parameters, prompt rewrites — should get an entry in the relevant decision log (`HUD-STATE.md` for anything visual) the same way `H-D18`–`H-D21` document the orb's history today. Future-you needs to know why the zoom cap is 12 and not 14.

---

## 3. Defect 1 — Orb / HUD Chrome Parity (Sentinel vs. Hub)

> **Engine: Presentation.** Rendering and chrome only — this section touches no data fetching and no conversational state.

### 3.1 What Connor is actually seeing

Screenshot one: Eevee idle. A bare, thin circle, centered, with "EEVEE" in small type at its middle, a large digital clock (`15:02`) below it, the date below that, a thin dashed decorative line near the top of the window, and small bracket marks in the window's corners. No footer bar, no status readouts, no particle accents around the ring.

Screenshot two: Eevee awake. The same general ring shape, but denser — small plus/dot particle accents scattered just outside the ring, "Eevee" in the center instead of "EEVEE," a row of small icon glyphs centered along the bottom of the window (clock, branch/network icon, video/play icon, globe, envelope, grid, music note), and two lines of monospaced telemetry text pinned to the bottom corners — `[ listening ] [ mic:live ] [ link:ok ]` bottom-left, `[ wire:live ] [ rev 2232 ] [ 15:02 ]` bottom-right.

Connor's instruction is unambiguous: the awake treatment is correct, and the idle treatment needs to be brought up to match it — not simplified down, not made "calmer because it's sleeping." The chrome (footer bar, corner telemetry, particle accents) should persist across both states; only the ring's own animation/color state should change between them.

### 3.2 What the codebase actually does today

This is one of the more interesting findings from the research pass, because it means the underlying fix Connor is asking for is *narrower* than "fix the orb" — the ring itself has already been unified today.

`apps/desktop/ui/src/EeveeRing.tsx` (plus `eeveeRing.css`) is now the single, shared orb implementation across the whole app. It's an SVG-based ring — not a filled disc — with two counter-rotating dashed arcs, a breathing radial-gradient bloom behind it, and a centered wordmark that reads either `Eevee` or `EEVEE` depending on context. Every surface that shows an orb imports this same component:

- `apps/desktop/ui/src/SentinelFace.tsx` — both the sleep face and the awake face
- `apps/desktop/ui/src/JarvisHud.tsx` — the "hub" orb wrapper (`HudOrb`) and the news dock orb
- `apps/desktop/ui/src/MapScene.tsx` — the small docked orb shown over the map

State (idle / listening / thinking / speaking / executing / attention / error / offline) is expressed purely through CSS classes applied by an *ancestor* element — `mode-idle`, `mode-active`, `mode-attention`, `mode-offline`, `is-listening`, `is-blocked`, `health-offline`, etc. — computed by `resolvePresence()` in `apps/desktop/ui/src/presenceModel.ts`. The ring component itself never forks per surface; it just renders whatever state class it's told to render.

Critically, `docs/handoff/HUD-STATE.md` shows this unification happened *today*, in three passes (decisions `H-D18` through `H-D21`), specifically because earlier attempts drifted:

- `H-D20`: an earlier unification pass accidentally spread the *docked* orb's dark-disc construction onto the *hub* orb — wrong direction, wrong fix.
- `H-D21` ("third correction"): even after that was reverted, each surface still had its own *copy* of the ring CSS, and because stroke width scaled with the box size rather than staying constant, the 152px docked rings rendered visibly thinner and fainter than the 232px hub ring — a subtle but real visual mismatch that isn't the same bug Connor is describing but comes from the same root cause (chrome/styling duplicated per-surface instead of centralized).

The current `EeveeRing.tsx` extraction — using `vector-effect: non-scaling-stroke` so stroke width is constant regardless of box size — is presented in the decision log as the fix for the ring-thinness problem, verified against the `hud-target-*.png` reference captures from earlier today.

So: **the ring geometry itself is very likely no longer the bug.** What's still visibly different between Connor's two screenshots is the *chrome around the ring* — the footer icon row, the corner telemetry, and the particle accents — which live in `JarvisHud.tsx` (or wherever that footer/telemetry markup actually lives) but are **absent from `SentinelFace.tsx`'s sleep-state render path.** `CortexHud.tsx` is a separate concern — its own comment says it deliberately dropped its orb rendering entirely in favor of a region roster and transcript ticker ("all these visuals in the front got to go"), which is fine and unrelated to this defect, but worth knowing so nobody "fixes" `CortexHud` by mistake while chasing this.

### 3.3 Root cause

The ring unification work done today (`H-D18`–`H-D21`) fixed the *ring itself* — stroke width, geometry, bloom — but did not extend to the surrounding HUD chrome (footer bar, corner status text, particle accents). Those elements are still implemented per-surface rather than shared, so `SentinelFace.tsx`'s idle/sleep render still shows the older, bare treatment while `JarvisHud.tsx`'s awake render shows the fuller one. This is consistent with Connor's framing: it's not that the *orb* animates wrong, it's that *everything around the orb* disappears when Eevee goes to sleep.

### 3.4 Target spec

Extract the chrome that currently only renders in the awake/hub state into a shared component (or shared set of components) that both `SentinelFace.tsx` and `JarvisHud.tsx` render identically, parameterized only by live values (the clock, the telemetry strings) and by state class (so, e.g., `[ mic:live ]` correctly reads `[ mic:idle ]` or similar while asleep) — never by presence/absence of the row itself.

Concretely, the shared chrome should include:

1. **Footer icon row** — the six-to-seven glyph row (clock/history, branch or network, video/play, globe, envelope/mail, grid, music note) centered along the bottom of the window, present in both states. These read as view-switcher affordances in the awake screenshots (they likely map to the `ambientView` states — sentinel/hub/cortex/news/map plus mail and music surfaces if those exist) — confirm against `App.tsx`'s view-switching logic near the `ambientView` state (~line 1685) and wire them to the same handlers already used for view switching, rather than duplicating that logic.

2. **Corner telemetry text** — the two bottom-corner monospaced status lines. Left side reads mic/listening state (`[ listening ]`, `[ mic:live ]`, `[ link:ok ]` or their idle/off equivalents); right side reads connection/build/time state (`[ wire:live ]`, `[ rev <n> ]`, `[ HH:MM ]`). These should be sourced from real state — actual `VoicePhase` from `hermesVoice.ts` for the mic readout, actual connectivity state for `wire:live`, actual build/revision info if available (or omit the `rev` token if there's no real value to put there — do not fabricate a revision number; that would violate the "never invent... progress" rule from `COMMUNICATION.md` even in a cosmetic HUD element).

3. **Particle accents around the ring** — the small plus/dot marks scattered just outside the ring's bloom. These appear to be a lightweight decorative layer (likely a handful of absolutely-positioned dots/pluses with a subtle animation, not part of `EeveeRing.tsx`'s own SVG) — if that's confirmed, it can be extracted into its own small component (`RingParticles.tsx` or similar) and mounted identically wherever `EeveeRing` is mounted, so the two never diverge again.

4. **Wordmark — DECIDED: `Eevee` in both states.** Connor's screenshots currently show `Eevee` (full, dotted) while awake and `EEVEE` (short) while asleep. He has confirmed this should be unified: **use the full dotted `Eevee` form everywhere**, including the sleep face. Since `EeveeRing.tsx` already accepts the wordmark as content, this should be a one-line change at the `SentinelFace.tsx` call site rather than anything structural — but check that the dotted form still fits and kerns correctly at the sleep face's ring size, since that surface renders at a different scale than the hub. The ring's *animation intensity* may still differ by state (that's the presence-state CSS doing its job); only the wordmark text is being unified.

The big clock face and date in the sleep screenshot can stay as sleep-specific content layered *on top of* the shared chrome, rather than *instead of* it — i.e., the target isn't "make sleep look identical to awake," it's "sleep should have everything awake has, plus whatever sleep-specific elements (clock, date) make sense for an idle state."

### 3.5 Implementation notes

- Start by diffing `SentinelFace.tsx` against `JarvisHud.tsx` line by line to find exactly which JSX/markup blocks exist in one but not the other. Given the ring itself is confirmed shared via `EeveeRing.tsx`, everything else in the diff is the actual bug surface.
- If the footer row and telemetry text are currently defined inline inside `JarvisHud.tsx`, extract them into a new component (e.g. `apps/desktop/ui/src/HudChrome.tsx`) before wiring it into `SentinelFace.tsx`, rather than copy-pasting the JSX a second time — copy-pasting is exactly the mistake `H-D21` documents happening with the ring CSS, and it will just create a second version to drift out of sync again in three weeks.
- Respect `presenceModel.ts`'s existing `resolvePresence()` output for driving whichever parts of the new shared chrome need to vary by state (e.g., mic readout text) — don't invent a second, parallel state-resolution path.
- After implementing, capture a fresh screenshot of both the sleep and awake states side by side and compare against Connor's two original screenshots plus the existing `docs/handoff/hud-target-*.png` references. Add the new reference captures to `docs/handoff/` and log the change as a new `H-D` entry in `HUD-STATE.md`, following the existing entry format, explicitly noting this is the fourth pass on orb-family visual parity today and what specifically was still missing after `H-D21`.

### 3.6 Acceptance criteria

- Sleep and awake states render the identical footer icon row and corner telemetry chrome, differing only in the live values those elements display (mic phase, clock, connectivity) and in sleep-specific additive content (big clock, date).
- No regression to the ring geometry fix from `H-D21` — docked rings (map, news dock) and hub ring remain visually consistent in stroke weight.
- A fresh side-by-side screenshot comparison is captured and attached to the `HUD-STATE.md` entry for this fix.
- Connor visually confirms the sleep state now looks like "the same HUD" rather than a stripped-down placeholder.

---

## 4. Defect 2 — Always-On, Wake-Word-Triggered Listening

> **Engine: Conversation.** Wake word and turn-taking. Emits state that the Presentation Engine's telemetry readouts (§3) display — coordinate on `VoicePhase` before changing it.

### 4.1 What Connor wants

Eevee should behave like a name-triggered assistant, not a push-to-talk radio. Concretely:

- The microphone should be listening continuously, not just for a fixed window after the first exchange.
- Eevee should wake specifically on hearing "Eevee," "Hey Eevee," or the word "Eevee" appearing anywhere within a spoken sentence (not only as the first word).
- After waking, Eevee should keep actively listening for a follow-up period, rather than requiring the wake phrase again for every single utterance in a conversation.
- Today, according to Connor, the mic goes dead after the very first message and simply never turns back on — which is worse than the "15 second window" design even suggests it should behave; that specific symptom (never re-arming at all, not just timing out fast) needs to be confirmed and fixed regardless of the larger wake-word build-out below.

### 4.2 What the codebase actually does today

There is **no wake-word detection anywhere in this codebase.** This was checked exhaustively — searches for `wake_word`, `hotword`, "trigger phrase," "hey eevee," and similar across `apps/` and `crates/` turn up nothing except a single comment in `apps/desktop/src/lib.rs` (inside the window-close handler) noting that closing the window would interrupt "continuous wake-word listening" — that comment describes an *intention*, not an implemented mechanism. There is no code anywhere that gates on Eevee's name being spoken.

What actually exists, all inside `apps/desktop/ui/src/hermesVoice.ts` (the `HermesVoiceSession` class):

- A `VoicePhase` state machine: `idle → listening → transcribing → thinking → speaking`.
- Microphone capture is real-time streaming to ElevenLabs' hosted **Scribe Realtime v2** service over a WebSocket (`connectScribeMicrophone()`), using `getUserMedia` mono 16kHz PCM through an `AudioWorkletNode`. Turn-taking (deciding when the user has finished a sentence) is delegated to ElevenLabs' own server-side voice-activity detector (`commit_strategy: "vad"`, `vad_silence_threshold_secs: 0.6`, `vad_threshold: 0.4`) — there is no local VAD.
- The mic is only "hot" for a bounded window: `connect(listenForVoice)` arms it, and `scheduleVoiceArmTimeout()` disarms it (calls `stopScribe()`, returns to `idle`) after `VOICE_ARM_TIMEOUT_MS = 15_000` — fifteen seconds of inactivity. In principle this re-arms per turn; in practice, Connor's report that it never comes back after the first message strongly suggests either the re-arm call isn't actually being made after a completed exchange, or something in the reply/TTS-speaking path is failing to hand control back to the arm scheduler. This needs to be root-caused in code (trace every call site of `scheduleVoiceArmTimeout()` and confirm one fires after every completed turn, not just at initial connect) as a precondition for anything else in this section — it's a plain bug independent of the wake-word feature.
- There is no `push_to_talk` concept anywhere, so today's model isn't literally push-to-talk — it's closer to "open mic for 15 seconds after being explicitly woken (by voice-click or an initial spoken interaction), server-side VAD decides turn boundaries within that window, then it sleeps and currently doesn't reliably wake again."

### 4.3 Conclusion: this is new construction, not a bug fix

To be direct about scope: **wake-word detection needs to be built from nothing.** There is no detector to repair, tune, or re-enable. The existing lever worth keeping is `VOICE_ARM_TIMEOUT_MS` and the general Scribe/ElevenLabs pipeline, which stays as the "hot" transcription path once triggered — what's missing is everything upstream of that: a lightweight, always-on, local listener that decides *when* to open that hot path.

### 4.3.1 Reference implementation now in the repo: `research/jarvis-mlx`

A working (if dated) offline voice-assistant prototype by Huw Prosser — whose public commentary about a more advanced, non-public JARVIS build originally prompted this whole line of work — is checked into this repo at `research/jarvis-mlx` specifically so this section can be concrete rather than theoretical. It was read in full, not just skimmed, and here's exactly what it does and does not offer:

**What it is, precisely.** `research/jarvis-mlx/main.py` runs a single-threaded loop: `stt/VoiceActivityDetection.py` wraps Google's `webrtcvad` library to continuously classify 10ms audio frames as speech/non-speech, buffering voiced frames and firing `onSpeechEnd(data)` once a configurable number of consecutive silent frames follow speech. `main.py`'s `Client` class uses that callback to gate a `listening` boolean — when a full utterance is captured, it transcribes with a vendored copy of Apple's own MLX Whisper example (`stt/whisper/`, `whisper-large-v3-mlx-4bit`), sends the transcript plus a single hardcoded prompt string (the `master` variable — "You are a helpful assistant designed to run offline... Address them as Sir at all times") through one `mlx_lm.generate()` call against a local Llama-3-8B-4bit (or Phi-3-mini-8bit for lower latency) model, speaks the reply through MeloTTS (blocking playback via `sounddevice`), then calls `self.toggleListening()` again — unconditionally, every single time, in the same code path — before returning to listen for the next utterance.

**What it is not.** There is no wake word anywhere in this code — `toggleListening()` is a manual/programmatic gate, not a spoken-name trigger; the assistant is "listening" continuously from process start, but nothing in it distinguishes "Connor said Eevee's name" from "Connor said anything at all." There is no interaction-model/background-model split, no RL, no synthetic training data, no fine-tuning — the README says fine-tuning "your own models" is left to whoever forks it. It is, honestly, a simpler system than what Eevee already has; its entire value here is as a clean, minimal, *working* reference for wiring local MLX STT → local MLX LLM → local TTS end to end, and one small but genuinely useful pattern: **`toggleListening()` fires unconditionally at the end of `speak()`, with no branching** — that is the exact discipline `hermesVoice.ts`'s `scheduleVoiceArmTimeout()` needs and, per Connor's report, currently lacks. When fixing the re-arm bug in §4.5 below, treat `main.py`'s `speak()` → `toggleListening()` sequence as the reference for "this call must not be conditional, must not be skippable, must happen in a `finally`-equivalent position."

Do not attempt to import or run this Python/MLX code from inside the Tauri app — it's a different language, different runtime, different process model, kept in `research/` deliberately as a read-only reference, not a dependency. It is not tracked by Eevee's own git history (added to `.gitignore` below).

### 4.4 Target architecture — decided, not open

**Two-tier listening.** Don't stream raw microphone audio to a hosted STT service continuously just to detect a single word — that's expensive, slow, and a real privacy concern (ElevenLabs would be hearing everything said in the room at all times, including when Eevee isn't being addressed at all). Instead:

- **Tier 1 — always-on local wake-word detector.** A small, local (on-device, no network call) keyword-spotting model running continuously against a rolling audio buffer. This is the piece that doesn't exist today and needs to be added.
- **Tier 2 — the existing Scribe Realtime pipeline**, triggered on wake, used exactly as it works today for actual transcription and conversation.

**Decision: `livekit-wakeword`, running in Rust, not in the webview.** This recommendation went through two earlier wrong versions before landing here. Both errors are documented below rather than quietly deleted, because the reasoning matters for anyone re-evaluating this later:

- **Rejected: Picovoice Porcupine.** An earlier draft called this "decided." It was wrong on two counts. Picovoice **discontinued its free tier on June 30, 2026** — already in the past as of this document's date — with a stated position of "focusing on our core business, enterprise deployments" and "no non-commercial tier planned." Worse, Porcupine was never the zero-network option that draft claimed: Picovoice's own FAQ states "the AccessKey is validated when the engine is initialized," meaning it contacts Picovoice's servers on every engine startup. That contradicts the entire privacy premise of this section. Do not use it.
- **Rejected: openWakeWord via a browser WASM wrapper.** The next draft recommended running openWakeWord in the webview via `openwakeword_wasm` or `web-wake-word`. Checked directly: `openwakeword_wasm` is a **6-star, 8-commit, no-official-release, single-contributor proof of concept** whose own README frames it as an experiment, not a library. Making an always-on core feature depend on that is not a defensible engineering choice. Separately, openWakeWord's own published baseline false-accept rate is **8.5 false positives per hour** — for an assistant that is supposed to sit silently in the room all day, that is roughly one spurious wake every seven minutes, which would be intolerable in daily use.

**What to actually build against: [`livekit-wakeword`](https://github.com/livekit/livekit-wakeword)** (Apache-2.0). It is purpose-built for this exact job, and on the two axes that matter here it is not close:

- **Accuracy.** LiveKit's published benchmark against a 15,000-positive / 45,084-negative validation set reports **0.08 false positives per hour versus openWakeWord's 8.50** — roughly 100× fewer spurious wakes — at 86.1% recall. For an always-on assistant, false-accept rate is the metric that determines whether the feature is livable, and this is the difference between "wakes up wrongly once every twelve hours" and "once every seven minutes."
- **It has a first-class Rust crate.** This matters architecturally, see below.
- **Custom training is a single command**, locally: a YAML config naming the target phrase drives synthetic TTS generation → augmentation → feature extraction → training → ONNX export. System deps are `espeak-ng`, `ffmpeg`, `portaudio`; install via pip with the `[train,eval,export]` extras. No account, no API key, no per-user billing, nothing a vendor can switch off.

**Honest caveat on maturity, and the DECIDED mitigation:** `livekit-wakeword` is young — v0.1.0, first released February 2026, ~169 stars. That is a real risk and should be stated plainly rather than glossed. **Connor's decision: use it, but behind a swap layer.** Define a narrow Rust trait for the detector — something like `WakeWordDetector` with `start`, `stop`, and a wake-event callback, and nothing else — and have the rest of the Conversation Engine depend only on that trait, never on `livekit-wakeword` types directly. Keep the concrete implementation in one module behind it. This costs roughly an hour up front and converts "the dependency stalled and we need a rewrite" into "swap one module," which is the correct trade for a v0.1.0 dependency sitting under a core always-on feature. It also makes the openWakeWord fallback below a contained change rather than a re-plumbing.

Beyond the swap layer, the maturity risk is mitigated by three properties of the project itself: it is Apache-2.0 (so it cannot be pulled out from under this project the way Picovoice's free tier was), it is maintained by LiveKit — an established company whose core business is real-time voice infrastructure, not a weekend project — and its accuracy claims are published with a stated methodology that can be independently checked. If it proves unworkable in practice, **openWakeWord is the fallback** — mature, widely deployed, Apache-2.0, and it ships a pretrained `"hey jarvis"` model that is worth knowing about — but accept its materially worse false-accept characteristics if you go that way.

**Architectural correction: put the always-on listener in Rust, not the webview.** The earlier drafts assumed `wakeWord.ts` in the React layer. That was following the existing code's apparent intent — there is a comment in `apps/desktop/src/lib.rs` noting that closing the window *hides* Eevee rather than destroying "the webview that owns continuous wake-word listening." But that comment describes a workaround for a problem that only exists if the listener lives in the webview at all. A webview-hosted always-on audio loop on macOS is subject to background/occlusion throttling, dies on any webview reload, and forces the window-lifecycle contortion that comment describes. Eevee already has a `crates/monday-voice` crate and a Rust process that outlives the UI — that is the correct home for a listener whose entire job is to run continuously and reliably. `livekit-wakeword`'s Rust crate makes this the straightforward path rather than the harder one. On wake, Rust emits a Tauri event; the webview's existing `hermesVoice.ts` subscribes to that event and opens the Scribe stream exactly as manual click-to-wake does today.

**The one real integration risk to resolve early:** microphone contention. Under this design the Rust side holds a capture stream for wake-word detection while the webview separately calls `getUserMedia` for Scribe. macOS generally permits multiple concurrent input clients within one app, but this must be **verified on Connor's actual machine as an early spike, before the rest of the section is built** — it is the assumption the whole architecture rests on. If concurrent capture turns out to be unreliable, the fallback design is that Rust owns the single capture stream and forwards PCM frames to the webview over a Tauri channel when armed, rather than the webview opening its own. Decide this by testing, not by assuming.

**Step-by-step build sequence** (each step independently checkable):

1. **Spike the microphone-contention question first** (above). Ten minutes of verification that saves rebuilding the audio path later.
2. **Train the keyword models.** Install `livekit-wakeword` with training extras plus `espeak-ng`/`ffmpeg`/`portaudio`; write the YAML config for the target phrase and run the single-command pipeline to produce an exported ONNX model. Train **both** phrases: `"Hey Eevee"` as the primary high-confidence trigger and `"Eevee"` as the secondary — per the decided wake behavior below, both fire a wake event, but they are handled differently downstream. Claude Code can run this locally; no account or browser step is required.
3. **Define the `WakeWordDetector` trait first, then add the dependency behind it.** Per the decided swap-layer mitigation above: the trait (start / stop / wake-event callback) goes in `crates/monday-voice`, and the `livekit-wakeword` crate is used only inside the single module implementing that trait. Nothing else in the codebase imports `livekit-wakeword` types. Bundle the exported ONNX models as build-time assets so detection has genuinely zero network dependency at runtime.
4. **Build the detector module in Rust** behind that trait. One job only: hold the capture stream, run inference, and emit a Tauri event (`eevee://wake`) carrying which phrase matched (`hey_eevee` or `eevee`, since downstream behavior differs). It must not know about `VoicePhase`, Scribe, or TTS — a dumb, reliable signal source, not a second state machine.
5. **Wire the pre-roll buffer.** Keep a ~1.5s rolling PCM ring buffer on the Rust side; on wake, hand it to the webview alongside the event so the beginning of the utterance isn't clipped when Scribe opens.
6. **Extend `VoicePhase` in `hermesVoice.ts`.** Add `"ambient"` as the new resting phase (detector running, Scribe closed); keep `"idle"` only for the pre-initialization instant at startup. **Before renaming or re-scoping any existing phase value, grep every consumer of `VoicePhase`** — the HUD telemetry readouts from Section 3 read these values, and silently changing their meaning would break the mic status display that section is adding. Subscribe to the `eevee://wake` event and call the existing `connect(listenForVoice)` path, additive to the current manual-wake path, not a replacement.
7. **Fix the re-arm bug** (§4.5 — same code region, do together with step 6). The principle to enforce is that the return-to-armed transition happens unconditionally on every completion path *including error and interruption paths*, with no branch where it can be silently skipped. `research/jarvis-mlx` happens to get this right in a trivial synchronous loop (§4.3.1), but that is an illustration of the principle, **not a structure to copy** — Eevee's async, WebSocket-driven state machine needs its own actual trace of every `scheduleVoiceArmTimeout()` call site and every path that can exit `speaking`.
8. **Keep the detector running during `speaking`** for barge-in — confirm the Rust detector is never torn down or paused when the UI enters the `speaking` phase.
9. **Test against §4.6's acceptance criteria**, in order, before calling this done.

**DECIDED — bare "Eevee" wakes her, but the response is gated on intent.** Connor asked for the word "Eevee" anywhere in a sentence to wake her. Taken literally that is a trap: "Eevee" is an ordinary English word that occurs constantly in normal speech ("let's do it Eevee," "the meeting moved to Eevee"), and every one of those would interrupt him. No wake-word engine can fix this — those are *correct* detections of a word that simply wasn't addressed to her. Connor reviewed the tradeoff and chose the gated design. Build it this way from the start; it is not an optimization to add later:

- **`"Hey Eevee"` is the primary trigger.** A distinctive two-word phrase is what wake-word engines are built around and what their published false-accept rates describe. On this trigger, wake and respond normally — no gating.
- **Bare `"Eevee"` also wakes her, but silently until intent is confirmed.** On this trigger, open the Scribe stream and transcribe as normal, then apply a cheap check on the resulting utterance: does it read as addressed to Eevee — a request, a question, a command, a direct address? If yes, proceed exactly as a normal turn. If it's just her name in passing, **return to `ambient` without speaking, without playing any sound, and without a visible state change** — Connor should never know it happened.
- **The silent path must be genuinely silent.** No wake chime, no orb animation, no telemetry flicker in the HUD chrome from §3. A visible-but-unresponsive wake is worse than no wake at all, because it reads as the assistant malfunctioning. This is a specific coordination point with §3's presence-state rendering: the `ambient → armed → ambient` round trip on a rejected bare-"Eevee" wake must not surface in `resolvePresence()` output.
- **Fail toward silence.** This is one of the few places in this document where a model judgment is appropriate rather than a deterministic rule, and the asymmetry should shape it: a missed wake costs Connor one repeat, a false wake costs an interruption mid-sentence. When the check is uncertain, stay quiet.

### 4.5 Implementation notes

- **The Tier 1 detector lives in Rust, in `crates/monday-voice`, behind the `WakeWordDetector` trait** — see §4.4's architectural correction. (An earlier draft of this document placed it in a `wakeWord.ts` webview module; that was superseded, and any leftover reference to a webview-hosted detector should be read as the older plan, not the current one.) It exposes a wake event over a Tauri channel that `HermesVoiceSession` subscribes to, keeping wake-word logic out of the class that already owns the Scribe/TTS state machine.
- Confirm microphone permission handling doesn't change in a way that surprises the user — continuous mic access on macOS shows the orange mic indicator in the menu bar the whole time Eevee is running, which is expected/correct behavior for an always-listening assistant but worth confirming Connor is fine with as a visible tradeoff (he almost certainly is, given the ask, but it's a real, permanent visual change to his menu bar and worth a one-line confirmation rather than assuming).
- Root-cause and fix the "never re-arms after first message" bug as step one, independent of and before the full wake-word build — it's the more urgent, more clearly-a-regression half of this defect, and fixing it gives an immediately testable improvement even before Tier 1 exists.
- Test plan should include: (1) wake via "Hey Eevee" and get a normal response; (2) wake via "Eevee" as the first word of a real request and get a normal response; (3) wake via "Eevee" mid-sentence in a real request and get a normal response; (4) **say a sentence containing "Eevee" that is not addressed to her — "the meeting moved to Eevee" — and confirm she stays completely silent with no audible or visible reaction**; (5) a multi-turn follow-up conversation without repeating the wake word within the grace window; (6) confirm the mic genuinely returns to `ambient`/wake-word-only (not hot) after the grace window elapses; (7) confirm barge-in works while Eevee is speaking; (8) confirm nothing outside the detector module imports `livekit-wakeword` types directly, so the swap layer is real rather than nominal.

### 4.6 Acceptance criteria

- Mic never gets permanently stuck off after the first exchange.
- Eevee wakes and responds on "Hey Eevee," and on "Eevee" as the first word or mid-sentence **when the utterance is actually addressed to her**.
- Eevee stays **completely silent — no sound, no visible state change** — when "Eevee" occurs in a sentence not addressed to her. This is the criterion most likely to be quietly skipped and most damaging to miss; test it explicitly (§4.5).
- After waking, Eevee remains actively listening for follow-ups without requiring the wake word again, for a defined grace window that resets on continued speech.
- No raw audio is transmitted off-device except during an armed/active session.
- Barge-in works while Eevee is speaking.
- The detector sits behind the `WakeWordDetector` trait in `crates/monday-voice`, with `livekit-wakeword` imported in exactly one module.

---

## 5. Defect 3 — Briefing Narration Quality & Real-Time Visual Sourcing

> **Engine: Intelligence**, rendering through Presentation. Content selection, retrieval, and narration text belong here; the panes that display the results belong to Presentation and must be called, not reimplemented (§2.3).

### 5.1 What Connor is actually seeing

Two related complaints: the narration itself reads as generic rather than a genuinely useful summary of what's in a story, and the on-screen visuals don't track the narration in real time as it moves from topic to topic — Connor wants Eevee to actively pull up multiple relevant visuals (video, but also other supporting material) as she talks through each story, not just narrate over one static clip or a blank pane.

### 5.2 What the codebase actually does today

This is the one area of the five where the underlying mechanism is more sophisticated than the symptom suggests — there genuinely is a real, working, topic-synced video-pulling system already, which means the fix here is tuning and extending an existing feature rather than building one from scratch (unlike Section 4).

**Video sourcing.** `apps/desktop/src/ambient_hud.rs` exposes a Tauri command, `find_story_video(query, topic)`, that shells out to a local `yt-dlp` binary (checked at `/opt/homebrew/bin/yt-dlp`, `/usr/local/bin/yt-dlp`, `/usr/bin/yt-dlp` — hardcoded paths, no PATH search, no bundled binary) to run a search (`ytsearch6:{topic} {headline} news`), then scores the six candidates against the headline/topic using word-overlap matching (`choose_story_candidate`, stopword-filtered) and **returns nothing if no candidate's title genuinely overlaps** — a fail-closed design, consistent with the project's honesty rules, that should be preserved rather than loosened even while improving match quality. It then resolves a direct streamable URL (`yt-dlp -f "b[protocol^=m3u8]/b[ext=mp4][height<=720]/b" -g`).

**Narration-synced swapping.** In `apps/desktop/ui/src/App.tsx`, `presentStories()` drives the actual rundown: it sets the first story active and shows its footage immediately, prefetches the rest of the rundown's clips in parallel (so switching is instant rather than waiting on a fresh `yt-dlp` search mid-sentence), then narrates via `narrateBriefing()`. A `segment_audio_started` callback matches the currently-playing narration segment back to its story index and calls `showStoryFootage()` again — so **video genuinely does swap in step with which headline is being spoken**, not just once at the start. This is the mechanism Connor is asking for; if it's visibly not working, the two most likely fault points, in order of likelihood, are: (1) the hardcoded `yt-dlp` path doesn't resolve on Connor's machine (worth an explicit health check — see below), or (2) `choose_story_candidate`'s overlap scoring is too strict for how real headlines are phrased, causing frequent "no match" results that silently degrade to no video rather than a visibly broken state, which would look exactly like "not pulling clips" from the outside even though the mechanism is firing correctly and just coming up empty.

**Playback surface.** `BroadcastPane` (in `JarvisHud.tsx`) prioritizes an owner-requested live channel, then falls back to the active story's footage, then an ambient default live stream (Deutsche Welle), then an honest "NO STREAM ON THE PANE" placeholder if genuinely nothing resolves — again, fail-closed rather than fake. It renders via a plain `<video>` tag rather than an embed because embeds reject the app's non-web origin.

**Non-video content already available.** `ambient_hud.rs` also pulls market data (Yahoo quotes, Coinbase candles, refreshed every 60s) and news headlines (refreshed every 300s, capped at 30 items) — visible in Connor's own screenshot as the ticker and the market chart panel. These are already real, live, non-generic data sources; the gap Connor's describing is specifically about the *narration text* and the *dynamic supporting visuals per topic*, not the base data feed.

**Narration text generation.** Narration itself is produced by `generateUtilityText(buildRundownPrompt(...))` — Eevee summarizes headlines in her own words via a prompt-driven generation step, with a fallback to raw newsroom blurbs only if generation fails. The genericness Connor is hearing almost certainly traces to what `buildRundownPrompt` actually asks the model to do — this needs to be read and rewritten (see 5.4 below); it wasn't captured verbatim in the research pass and should be pulled up directly before touching it.

**Two adjacent systems that are NOT this feature, for clarity:** `docs/architecture/ranking-shorts-pipeline-specification.md` describes a completely separate autonomous YouTube-Shorts production pipeline (Scout/Judge/Editor/Assembler/Publisher agents), explicitly stubbed out (`available: false` in `core_router.rs`) — nothing to do with live briefing narration. `docs/architecture/briefing-driven-application-control.md` covers opening *other desktop apps* as evidence during a briefing, a different (approval-gated) mechanism from visual/media sourcing. Don't conflate either with this defect.

### 5.3 Root cause

Two separate root causes, matching Connor's two complaints:

1. **Generic narration** — most likely an underspecified prompt template in `buildRundownPrompt`, producing safe, low-information summary text rather than genuinely digesting the specifics of each story (names, numbers, direct quotes, what actually changed). This is a prompt-engineering fix, not an architecture fix.
2. **Visuals not tracking topics in real time** — the *video* half of this already works by design (segment-synced `showStoryFootage`); if it's not visibly working, it's a silent-failure problem (dependency path or matching strictness), not a missing feature. The *additional* visuals Connor wants beyond video (maps, charts, images pulled per-topic) genuinely don't exist yet as a general mechanism — today only video and the two persistent side panels (market chart, headline ticker) exist; there's no per-segment "also show a map of X" or "also show a still image of Y" capability.

### 5.4 Target spec

**A. Fix narration quality.** Read the current `buildRundownPrompt` implementation (search `apps/desktop/ui/src` and any Rust-side prompt builders for "rundown" and "buildRundownPrompt") and rewrite it to explicitly require, per story:

- At least one concrete, specific fact per sentence (a number, a name, a location, a direct quote fragment, or a stated cause/effect) — not a restatement of the headline in slightly different words.
- Comparisons/context where the source material supports it (e.g., "third such incident this month," "up from X last quarter") rather than isolated facts with no frame of reference.
- A hard ban on filler transition phrases that add no information ("moving on to our next story," "in other news," "let's take a look at") — Eevee should transition the way a sharp person would in conversation, briefly and specifically ("Meanwhile, in Berlin—"), consistent with the existing `eevee_core_instructions` ban on "canned acknowledgements" and "scripted conversational reactions" — this rundown prompt should inherit that same standard rather than being a separate, laxer voice.
- Explicit instruction to skip a story rather than narrate it thinly if the underlying source material genuinely doesn't have enough substance to summarize specifically — thin narration on a thin story is honest; generic-sounding narration on a substantive story is the actual bug, so the fix target is *information density*, not just *word choice*.

**B. Diagnose and fix the video-sourcing silent failures.**

- Add an explicit health check for the `yt-dlp` dependency — on app startup or on first briefing attempt, verify one of the three hardcoded paths resolves and the binary runs (`yt-dlp --version`), and if none do, surface that honestly in the HUD (a real "video sourcing unavailable" state, per the fail-closed principle) rather than silently degrading to a permanently empty `find_story_video` result that looks identical to "no good match found." These are two different failure modes today (dependency missing vs. no candidate matched) that currently produce the same outward "no video" symptom — they need to be distinguishable in logs and ideally in the UI, since Connor experiencing "it's not pulling clips" could be either one and needs different fixes.
- Revisit `choose_story_candidate`'s word-overlap scoring — consider loosening stopword filtering edge cases, adding partial/fuzzy matching for named entities (a headline about "Bordeaux wildfire" should match a candidate titled "France wildfire near Bordeaux" even without exact phrase overlap), and logging near-miss scores (not just pass/fail) during development so it's possible to see whether the matcher is being too strict versus genuinely finding nothing.

**C. Extend beyond single-video-per-story.** Add a general per-segment "supporting visual" capability alongside the existing video mechanism:

- A story segment can request zero or more additional visual assets beyond its primary video: a still image, a map centered on a location mentioned in the story (this should call the same map-rendering path fixed in Section 6, not a separate implementation), or a chart (reusing the existing market-chart component where the story is financial, e.g. reusing `MarketSection`/`MarketInstrument` rendering for a stock-related headline).
- This should be driven by structured story metadata (does the story mention a location? a company/ticker? at minimum, location extraction is straightforward and highest-value — most news stories are about somewhere), not by a second freeform LLM call per segment, to keep this deterministic and debuggable rather than another place genericness or hallucination can creep in.
- Visually, this likely means `BroadcastPane` gains a secondary content slot (or a brief crossfade/insert) for these supplementary assets, synced to the same `segment_audio_started` callback that already drives video swapping — extend that existing sync point rather than building a second, parallel timing mechanism.

### 5.5 Acceptance criteria

- A fresh run of a multi-story briefing produces narration where each story includes at least one specific, checkable fact, with no filler transition phrases.
- `yt-dlp` dependency health is explicitly checked and surfaced (not silently absorbed into a generic "no video" state).
- At least one location-bearing story in a test rundown triggers a supporting map visual synced to when that story is being narrated.
- Connor confirms, by watching a real briefing, that both the narration and the visuals feel specific and "alive" rather than generic and static.

---

## 6. Defect 4 — Map Fidelity (Reel Parity)

> **Engine: Presentation.** This is the single map implementation for the whole app — §5's supporting visuals and §7's `show_map` both call into what this section fixes, so treat it as shared infrastructure rather than a one-off screen.

### 6.1 What Connor is actually seeing vs. what he wants

Connor's own screenshots show the current map rendering as a dense, photorealistic, street-level 3D scene — extruded buildings, road labels, transit icons, a "CityMD," a police memorial pin — essentially indistinguishable from stock Apple/Google Maps at street zoom. The three reference reels he provided (a JARVIS-style HUD from a different creator's build) show something categorically different: a dark, minimal, vector-style map — muted violet/blue-grey landmass on a near-black void, thin glowing roads, small labeled green location markers, country/city labels in a clean sans-serif, and critically, **zoomed out to a regional or country level**, never to individual streets or buildings. Connor wants Eevee's map to look like the reel, not like the current build.

### 6.2 What the codebase actually does today

Two separate map engines exist in this codebase; only one is active, and it's the one with the bug.

**Active: MapLibre GL JS**, wired through `apps/desktop/ui/src/MapScene.tsx`, `mapEngine.ts` (loader for the `maplibre-gl` 5.24.0 package, with a CDN fallback), and `mapSceneModel.ts` (pure camera-choreography/geocoding logic), rendering a custom style JSON at `apps/desktop/ui/src/assets/reelMap.style.json` — generated from OpenFreeMap/OpenMapTiles by `scripts/makeReelMapStyle.py` and explicitly styled toward the dark/violet "JARVIS" palette described in `docs/handoff/HUD-VISUAL-SPEC.md`. So the *intent* to match the reel look is already documented and partially implemented in the style itself — the bug is specifically in two places:

1. **A `building-3d` layer is present in `reelMap.style.json`** — `type: fill-extrusion`, sourced from the `building` source-layer, active from `minzoom: 14`, extruding real building heights. This is the direct cause of the "photorealistic 3D buildings" look Connor is seeing; nothing in `HUD-VISUAL-SPEC.md`'s described intent calls for building extrusions at all — this reads as leftover scope-creep from whatever stock OpenMapTiles/OSM-Liberty style template `reelMap.style.json` was generated from, not a deliberate design decision.

2. **The camera flight path zooms too far in.** `mapSceneModel.ts`'s `planCameraFlight()` defines four choreographed beats: `globe` (zoom 0.6) → `spin` (zoom 0.6) → `descend` (zoom `APPROACH_ZOOM = 9.5`, pitch 35°) → `arrive` (zoom `STREET_ZOOM = 15.2`, pitch **50°**). That final `arrive` beat — zoom 15.2 at 50° pitch, with the building-extrusion layer active at that zoom — produces exactly the dense street-level 3D scene in Connor's screenshots. It is, in effect, MapLibre configured to behave like a photorealistic navigation app at its final resting zoom, which is the opposite of what a HUD-style situational map should do.

There is also a **dormant, currently-disabled second engine**: `apps/desktop/src/native_map.rs`, a real Apple `MKMapView` composited beneath the transparent Tauri webview, using `cameraLookingAtCenterCoordinate:fromDistance:1600.0 pitch:55.0` when flown to a location — parameters that would produce an even more aggressively zoomed-in, 3D-buildings MapKit look. This is explicitly gated off in `App.tsx` (`NATIVE_MAP_ENABLED = false`), with a comment noting it renders no tiles in the live window when composited this way (documented as `HUD-STATE.md` decision `H-D16`). Since it's disabled, it's very unlikely to be what Connor is seeing — but it's worth explicitly confirming that flag is still `false`, since if someone flipped it on for testing and never flipped it back, that alone could produce a "why does the map look like real Apple Maps" symptom independent of anything in the MapLibre style. Rule this out first, cheaply, before touching the MapLibre config.

### 6.3 Root cause

Confirmed: the MapLibre style ships a building-extrusion layer that was never part of the documented design intent, combined with a final camera zoom/pitch (`STREET_ZOOM = 15.2`, pitch 50°) tuned for a street-level "arrival" moment that's appropriate for, say, a delivery-tracking app, not for a JARVIS-style situational HUD where the whole point is staying at an altitude where the *shape and context of a region* is legible, not individual buildings.

### 6.4 Target spec, matched to the reference reels

Concrete parameter targets, derived directly from what the three reel screenshots show:

- **Remove the `building-3d` fill-extrusion layer entirely** from `reelMap.style.json`. Nothing in the reference material shows building geometry at any zoom level — this isn't a "raise the minzoom" situation, it's a "this layer shouldn't exist in this style" situation, since the whole aesthetic is intentionally non-photoreal.
- **Cap the maximum zoom of the `arrive` beat well below street level — and re-space the whole flight, not just its endpoint.** This is the part of the original spec that needs the most care, and an earlier draft of this document got it wrong in a way worth spelling out so it isn't repeated. That draft proposed capping `arrive` at zoom 10–11.5 while leaving `APPROACH_ZOOM` at its current 9.5. Those two values are less than one zoom level apart, which would make the `descend` → `arrive` beats visually near-identical — the camera would appear to stop moving, turning a four-beat cinematic flight into a two-beat one. Whatever final numbers get chosen, **the beats must stay meaningfully separated.**

  Working from the reel reference: its regional frame shows roughly southern England, spanning on the order of 300–400 km across the viewport. At that latitude (~51°N), ground resolution is `156543 × cos(φ) / 2^zoom` ≈ `98,466 / 2^zoom` m/px, so a ~1600px-wide viewport showing ~350 km lands at **zoom ≈ 8.5–9**. That is the reel's actual resting framing — noticeably wider than the 10–11.5 the earlier draft suggested. A sane re-spacing is therefore something like `globe` 0.6 → `spin` 0.6 → `descend` **~5–6** → `arrive` **~8.5–10**, where the upper end of the arrive range suits a specific city and the lower end suits a country or region. Treat these as a starting point derived from measurable geometry, not as final: the actual spec remains "matches the reel's information density," verified by side-by-side comparison, with the chosen values logged in `HUD-STATE.md` along with why.
- **Reduce arrival pitch.** 50° pitch is an aggressive "looking into the skyline" angle appropriate for a flythrough with buildings; the reel's regional shot reads closer to top-down or gently tilted. Target roughly **20–30° at most** for the arrive beat — and note that once the `building-3d` layer is gone and zoom is capped near 9, pitch matters far less visually than it does at street level, so this is the least critical of the three changes. Tune to match the reel rather than treating the range as exact.
- **Preserve the existing globe/spin beats** (zoom 0.6) — those already match the "world view" reel screenshot's spirit (Connor's own map-globe screenshot from the current build, showing a minimal dark globe with country labels, is actually already close to correct at that zoom stage — worth explicitly confirming that specific frame is fine as-is and the bug is isolated to the later `descend`/`arrive` beats, not the whole flight).
- **Keep the existing palette work** — `#0d101a` land, `#05070d` water void, thin pale-violet glowing major roads, muted labels — this part of `HUD-VISUAL-SPEC.md`'s intent is already correctly captured in the style file per the research pass; nothing here needs to change, only the extrusion layer and the zoom/pitch endpoint.
- **Marker style** — reel screenshots show small, sparse, labeled green dot/pin markers, not the dense icon soup (bus stops, individual venues, medical crosses) visible in Connor's current-build screenshot. Whatever's populating those dense POI markers today is likely a default OpenMapTiles POI layer left enabled in the style; audit `reelMap.style.json` for POI/amenity layers and either remove them or raise their minzoom well above the capped arrival zoom so they simply never render at the zoom levels this app actually uses. Eevee-specific markers (the ones actually relevant to a briefing — an incident location, a travel destination) should remain and should match the reel's clean, sparse marker style, not the OSM default pin/icon set.

### 6.5 Implementation notes

- First, confirm `NATIVE_MAP_ENABLED` is `false` in `App.tsx` and hasn't been flipped — a cheap, five-second check before touching anything else.
- Edit `reelMap.style.json` directly (or regenerate it via `scripts/makeReelMapStyle.py` if that script is the source of truth and hand-edits would be overwritten — check which is actually authoritative before editing the JSON by hand) to drop the `building-3d` layer and any dense default POI layers.
- Edit `APPROACH_ZOOM`/`STREET_ZOOM` and the `arrive` beat's pitch value in `mapSceneModel.ts`'s `planCameraFlight()`.
- Since `reelDark.style.json` (the CARTO fallback) and the raster fallback are separate style paths in the fallback ladder, audit those too — if the primary style gets fixed but the fallback (which triggers after a 12-second `styledata`/error-count heuristic) still renders photoreal buildings, Connor could still see the bug intermittently depending on network conditions, which would look like a flaky, hard-to-reproduce regression of a fix that "worked" in testing. Fix or at least sanity-check all rungs of the fallback ladder, not just the primary style.
- After changes, capture fresh screenshots of the `globe`, `descend`, and `arrive` beats and place them side-by-side against Connor's three reel reference images in `docs/handoff/`, following the same reference-capture convention already used for `hud-target-*.png`. Log the change in `HUD-STATE.md`.

### 6.6 Acceptance criteria

- No building-extrusion geometry visible at any point in the camera flight.
- Arrival framing shows a regional/metro-level view with labeled cities/countries and a legible-but-not-dense road network, matching the reel screenshots' information density, not individual streets or buildings.
- POI marker density at rest matches the reel's sparse, clean style rather than the current dense icon clutter.
- The fallback style ladder (CARTO, raster) is checked and doesn't reintroduce the bug when triggered.
- Connor visually confirms the map now reads as "the same map as the reels."

---

## 7. Defect 5 — JARVIS-Grade Conversational Continuity & Personality

> **Engine: Conversation**, with an authorized action reaching into Presentation. Context, memory threading, and personality live here; `show_map` is a request the runtime validates and Presentation executes (§2.3).

### 7.1 What Connor wants

The clearest way to state this is by what Connor explicitly contrasted it with: today, Eevee's replies feel "open-ended" — each answer lands and then conversation has to be restarted from scratch, rather than Eevee carrying a topic forward the way JARVIS does with Tony Stark. Concretely, Connor wants to be able to keep talking about something Eevee just briefed him on — ask follow-up questions, say "pull up a map of where that happened" in the middle of the conversation and have it actually happen — and have Eevee respond with personality and humor woven in naturally, not as a separate "joke mode."

### 7.2 What the codebase actually does today

`crates/monday-runtime/src/prompt.rs`'s `eevee_core_instructions(request: &ConversationRequest)` (311 lines) builds the single system prompt used across every conversational surface, assembled from a few real, structured inputs:

- **`OwnerProfile`** (`conversation.rs` line 229): `forms_of_address: Vec<String>` (default `["Sir", "Boss"]`), `allow_personal_name: bool` (default `false`), `personal_names: Vec<String>` (default `["Connor"]`, deliberately never serialized back out). Overridable via `EEVEE_OWNER_PROFILE_JSON`.
- **`PersonalityDefinition`** (`conversation.rs` line 126): `name`, `role`, `traits: Vec<String>`, `communication_style: Vec<String>`, `humor_policy: String`, `laughter_policy: String`, `emotional_awareness: String`, `boundaries: Vec<String>`. Default traits: calm, highly intelligent, trustworthy, confident, observant, quick-witted, honest, deeply loyal. Communication style includes a specific accent/pacing instruction (natural contemporary Irish-English accent, relaxed pacing, restrained British-style polish). Overridable via `EEVEE_PERSONALITY_JSON`.
- The prompt explicitly forbids "fixed greetings, canned acknowledgements, stock phrases, joke lists, keyword-to-reply mappings, random catchphrases, or scripted conversational reactions" — everything must be generated live, in-context. Humor is suppressed entirely when the classified intent is `Support`. Replies are constrained to roughly one-to-three sentences (correct for a spoken interface) and checked post-hoc by `validate_eevee_response()`.

**Multi-turn context is a flat recency window, with no topic model.** `ConversationContext` (`conversation.rs` line 441) holds `conversation_history: Vec<ConversationTurn>` where each turn is just `{ id, role, content, occurred_at_unix_ms }` — no topic tag, no entity tag, no story reference. It's populated in `MondayRuntime`'s context-builder (`lib.rs`, ~line 1648): the last **40** entries, each truncated to **1,200 characters**, most-recent-first then re-chronologized. `ConversationIntent::classify()` (`conversation.rs` line 19) does coarse, keyword-based per-turn intent classification (Support/TaskAssignment/StatusRequest/Teaching/Brainstorming/Discussion/Question/GeneralConversation) — useful as a routing signal, but re-derived fresh every turn with no persistence, so it can't answer "what is the user still talking about" across turns, only "what kind of turn is this one."

**There is no mechanism today for the model to trigger an action mid-conversation** (like "pull up a map of X") as a natural extension of dialogue — the boundary between conversational reply and tool/action execution is handled by the deterministic Rust router (`core_router.rs`) described elsewhere in the architecture docs, which classifies and dispatches, but the research pass found no existing "the conversational engine itself asks for a supporting visual as a side effect of answering" pattern. This is the same category of gap as the map-during-briefing capability discussed in Section 5 — it needs an explicit hook, not just a prompt instruction, because per the architecture constitution the model's output is advisory and the Rust runtime has to actually authorize and execute anything with a real side effect (opening the map view is a real UI action, not just words).

### 7.3 Root cause

Two independent gaps, matching Connor's two complaints:

1. **No topical thread state.** Because `ConversationContext` only carries raw, untagged turn history, "the user is still talking about the Iran story" is something the model has to *re-infer from scratch* out of up to 40 turns of raw text on every single call, with no explicit signal telling it "yes, this is a continuation." That's a much weaker signal than an explicit `active_topic` field, and weak signals produce exactly the kind of "conversation has to restart" feel Connor is describing, even though the raw history is technically present in context.
2. **No action-from-conversation hook.** Even if the model correctly inferred "Connor wants to see a map of where this happened," there's no defined mechanism for that inference to become an actual map-opening action — today's architecture treats "talk" and "do" as separate paths (conversational reply vs. router-dispatched task), with no documented bridge for a conversational aside to trigger a lightweight UI action.

### 7.4 Target spec

**A. Add explicit topic/thread tracking to `ConversationContext`.**

Add a field — something like `active_topic: Option<TopicRef>`, where `TopicRef` carries at minimum a short topic label, the story/entity it's about (reusing whatever story identifiers already exist from the briefing pipeline in Section 5, so "the Iran story Eevee just briefed" and "the Iran story Connor is now asking follow-ups about" are literally the same referenced object, not two independently-inferred concepts) and a timestamp of last reference. Populate and update this in the same `lib.rs` context-builder that currently assembles the last-40-turns window, using a lightweight, deterministic signal rather than another LLM call: e.g., set `active_topic` whenever a briefing segment is narrated (Section 5's `presentStories`/`showStoryFootage` already knows exactly which story is active at any instant — that's a free, already-available signal to latch onto), and keep it "sticky" across the next several conversational turns unless the user's utterance clearly pivots to something else (a coarse heuristic is fine here — better to keep the topic a beat too long, which the model itself can gracefully drop with its own judgment, than to keep re-deriving it from nothing every turn).

Feed `active_topic` into `eevee_core_instructions` as a distinct, clearly-labeled section of the prompt (not just folded into the raw history dump) — something like an explicit "Current topic in play: <label>, last referenced <n> turns ago" line, so the model has a strong, structured signal to reason from instead of having to reconstruct topic continuity purely from surrounding prose.

**B. Add a lightweight "conversational side-action" hook.**

Define a small, explicit, **closed** set of non-destructive actions the conversational model may request as a side effect of a reply. This is emitted as a structured field alongside the natural-language reply — never parsed out of prose — and the Rust runtime validates it before the UI executes anything. This is not "let the model call arbitrary tools mid-chat"; the vocabulary is enumerated in Rust and anything outside it is rejected rather than passed through.

**DECIDED: three actions, built together.** Connor chose to build the full initial vocabulary in one pass rather than shipping `show_map` alone first, on the reasoning that all three share the same plumbing:

| Action | Argument | Executes via | Risk class |
|---|---|---|---|
| `show_map` | location reference | the Section 6 map path | pure view change |
| `show_chart` | instrument/ticker reference | existing `MarketSection`/`MarketInstrument` rendering | pure view change |
| `open_article` | **story ID from the current rundown** | `BroadcastPane` / article surface | opens external content — see below |

Because all three ship at once, the dispatch layer matters more than it would for a single action: build **one** validated dispatch path that all three flow through, not three parallel ones. Each action executes by calling the existing implementation of that surface (§2.3's boundary rule) — there must not end up being a second map renderer, a second chart component, or a second article view created just for this feature.

**Critical: arguments must be references, not free-form values — this is a prompt-injection boundary, not just a validation nicety.** Briefing content enters the model's context tagged `trust: "untrusted_external"` (per `ambient_hud.rs`). If the model could emit an arbitrary URL for `open_article`, then text inside a news headline or article blurb could steer Eevee into opening an attacker-chosen destination — a real injection path, since that content is fetched from the open web and flows straight into the same context window that produces these actions. Close it structurally rather than by instructing the model to behave:

- `open_article` takes a **story identifier from the current rundown**, and the Rust runtime resolves that ID to the URL it already holds from its own fetch. The model never supplies a URL and cannot cause navigation to anything not already in Eevee's own trusted rundown state. An ID that doesn't resolve is rejected, not guessed at.
- `show_chart` likewise takes an instrument reference that must resolve against the instruments `ambient_hud.rs` already tracks, not an arbitrary symbol string to be looked up on demand.
- `show_map` takes a location string (it has to — locations come from story text), so this one *is* geocoded from model output. That's acceptable because the consequence is bounded: the worst case is the map flies somewhere irrelevant. Sanitize length and character set, and fail closed if geocoding returns nothing rather than falling back to a default location.

Keep the vocabulary closed at these three. Adding a fourth later should be a deliberate decision that goes through the same validation and risk-class review, not an incremental drift toward an open-ended tool-calling framework — that would be a much larger architectural change and belongs to the constitution docs, not a prompt tweak.

**C. Rewrite `humor_policy` and relevant `communication_style`/`traits` fields toward proactive JARVIS-style wit.**

The current default personality already has "quick-witted" in `traits` and a `humor_policy` field exists — the gap Connor is describing is less "there's no humor" and more "replies feel closed rather than inviting continuation." Concretely, revise the personality defaults (in `conversation.rs`, and update the `EEVEE_PERSONALITY_JSON` documentation/examples to match) to explicitly favor:

- Replies that acknowledge there's more to discuss rather than reading as a terminal, complete-and-done statement — not by literally appending "let me know if you have questions" (which the prompt already correctly bans as a canned phrase), but by naturally leaving a thread open the way a person mid-conversation does, e.g. landing on a specific detail or implication of what was just said rather than a flat summary sentence.
- Humor that's observational and situational (reacting to the actual content of what's being discussed) rather than the currently-correct-but-narrow policy of mainly gating humor on/off by intent category (`Support` = off). JARVIS's wit comes from dry, specific commentary on what's actually happening, not from a general "sprinkle in jokes" instruction — so the rewritten `humor_policy` should point toward specificity and restraint (a single sharp line, not a bit), which is also more consistent with the existing one-to-three-sentence spoken-length constraint than a longer comedic aside would be.
- This is prompt text, not code logic, and per the existing rule against "scripted conversational reactions," it must be written as *behavioral guidance* the model applies live, not as example lines the model might reproduce verbatim. The illustrative dialogues in 7.5 below exist to communicate the *shape* of the desired behavior to whoever implements this (and to Connor, for sign-off) — they are not meant to be pasted into the prompt as literal few-shot examples, which would violate the existing ban on canned phrases the moment the model started echoing them.

### 7.5 Illustrative target behavior (shape, not script)

These are meant to communicate what "fixed" should feel like end-to-end — they are not literal strings to embed in the prompt.

*Scenario: mid-briefing follow-up.*
Eevee has just narrated a segment about flooding in France. Connor says, "how bad is that flooding, actually?" Today's likely behavior: a generic, self-contained restatement, because there's no strong topic signal beyond raw recent history. Target behavior: Eevee responds with the specific figures already in the briefing content (the "over 100 people killed in the past month" detail visible in Connor's own screenshot) rather than a vague gloss, because `active_topic` correctly ties this follow-up back to that exact segment rather than requiring her to reconstruct which story "that" refers to from scratch.

*Scenario: requesting a map mid-conversation.*
Continuing the above, Connor says, "pull up a map of where that's happening." Target behavior: Eevee's reply is short and conversational ("Here you go — Bordeaux's the nearest city, fire's about nine miles out.") while, as a structured side effect of that same turn, the map view actually opens centered on the relevant location, using the Section 6 map path. Today, there's no mechanism for this at all — it would require a separate, explicit request routed through the deterministic task path, breaking the conversational flow.

*Scenario: proactive wit without prompting.*
Connor asks Eevee for a systems status check and everything is genuinely fine. Today's likely output, per the existing prompt's own description, is close to correct already ("Everything's quiet on my end, Boss — no active tasks, no pending approvals, nothing flagged in memory. Clean slate. What do you want to put on it?" — visible in Connor's own screenshot, and honestly already a reasonable example of the target tone). The gap isn't this kind of single reply — it's what happens *next*: if Connor follows up conversationally rather than issuing a new discrete command, Eevee should keep threading the same exchange rather than resetting to a blank conversational posture, per 7.4.A.

### 7.6 Implementation notes

- `active_topic` population is the more architecturally significant change here and should be built and tested independent of the humor/tone prompt rewrite, since one is a data-model/context change (Rust) and the other is prompt copy — don't bundle them into one review, they have very different risk profiles.
- **On gating these actions: register them in the capability model, but do not put an interactive approval prompt in front of the view changes.** An earlier draft of this document said `show_map` should ship "behind the same approval/policy gating pattern used for consequential actions." That would defeat the entire feature. The behavior Connor is asking for is saying "pull up a map of where that happened" and having the map appear mid-sentence; interposing an "approve this action?" dialog turns a fluid conversational moment into exactly the kind of friction this section exists to remove — and trains him to reflexively dismiss approval prompts, which degrades the value of that mechanism everywhere it genuinely matters. The correct reading of `docs/architecture/permission-capability-model.md` and the constitution's "advisory until authorized" principle is that the Rust runtime must still **validate** the action — it is a known, enumerated capability, the location argument is sanitized, an unrecognized action name is rejected rather than passed through — but authorization for a read-only, non-destructive, trivially-reversible view change should be **standing and automatic**, declared once in the capability model, not requested per invocation. Reserve interactive approval for actions with real consequences. Applied to the three decided actions: `show_map` and `show_chart` are pure, reversible view changes and get **standing automatic authorization** — validated, never prompted. `open_article` sits in a different risk class because it surfaces external content, but the ID-resolution design above (§7.4.B) already contains it — the runtime resolves a rundown story ID to a URL it fetched itself, so the model cannot direct navigation anywhere Eevee wasn't already holding. That structural containment is the right control here, **not** an interactive prompt; prompting on every article open would reintroduce exactly the friction this section removes. If a future action does have real consequences (sending something, spending something, mutating external state), that one gets a prompt — none of these three do.
- After the personality/prompt rewrite, this needs human judgment review, not just automated testing — read (or better, listen to, given this is a voice interface) a handful of real multi-turn conversations and confirm they land somewhere between "engaging, JARVIS-like continuity" and "trying too hard to be funny," since prompt tone work is inherently a matter of taste that needs Connor's direct sign-off, not just a checklist pass.

### 7.7 Acceptance criteria

- A follow-up question about a just-narrated briefing story correctly references the specific content of that story without Connor having to re-explain what he's asking about.
- Saying "pull up a map of X" mid-conversation results in the map view actually opening to the right location, using the same map implementation fixed in Section 6, with **no interactive approval prompt** interrupting the exchange — validated by the Rust runtime as an enumerated capability, but auto-authorized (see §7.6).
- All three actions (`show_map`, `show_chart`, `open_article`) flow through a single validated dispatch path, and each renders via the existing surface rather than a newly-created duplicate one.
- `open_article` cannot be induced to open a URL that did not come from Eevee's own fetched rundown — verified by confirming the model emits a story ID, not a URL, and that an unresolvable ID is rejected rather than guessed. Test this explicitly, since it is the one place in this section where untrusted external text and an action-emitting model meet.
- Multi-turn conversations feel, on direct listening, like they're building on each other rather than resetting each turn.
- Humor appears situationally and specifically, respecting the existing suppression rule during `Support`-classified turns, without becoming a generic "add jokes" pattern that risks tripping the existing canned-phrase ban.
- Connor confirms, by actually talking to Eevee through a real multi-turn exchange, that this reads as closer to JARVIS-and-Tony than to a single-shot Q&A bot.

---

## 8. Cross-Cutting Engineering Practices

A few practices apply across all five sections and are worth stating once rather than repeating five times:

**Decision logging.** Any HUD-visual change (Sections 3, 6, and the visual half of Section 5) gets an entry in `docs/handoff/HUD-STATE.md` in the existing `H-D<n>` format, including what was tried, what reference imagery it was checked against, and what's still open. Any conversational/prompt change (Section 7, the narration half of Section 5) should be similarly logged somewhere durable — if there isn't already a decision log for runtime/prompt changes parallel to `HUD-STATE.md`, consider starting one, since `prompt.rs` and `conversation.rs` are exactly the kind of files where "why is `humor_policy` worded this way" will be a mystery to someone in three months without a paper trail, the same way HUD-STATE.md already exists to prevent that for the visual layer.

**Shared-file coordination.** `App.tsx`, `EeveeRing.tsx`, and `hermesVoice.ts` are touched by more than one section of this document. If more than one person or agent is working from this spec simultaneously, coordinate explicitly on these three files rather than assuming disjoint diffs — Section 3's chrome work and Section 6's map work both touch `App.tsx`'s view-switching logic; Section 4's wake-word work and Section 7's conversational work both touch the voice pipeline's state machine.

**Verification over completion claims.** Consistent with `COMMUNICATION.md`'s standard applied to this engineering work itself: a completion claim for any of these five fixes is not proof. Each acceptance-criteria list above specifies what Connor should be shown or asked to confirm directly (a screenshot comparison, a live multi-turn conversation, an actual wake-word test) — treat those as required, not optional, before reporting any of these five as done.

**Scope discipline.** Several sections above note places where the temptation exists to over-build (a full tool-calling framework instead of the narrow `show_map` action; a general LLM-driven visual-selection system instead of deterministic location/entity extraction). Resist that temptation. Every recommendation in this document is scoped as narrowly as it can be while still solving what Connor actually described, on purpose — matching the project's own stated preference (visible throughout the docs, e.g. `CortexHud.tsx`'s "all these visuals in the front got to go" comment) for cutting scope rather than accumulating it.

---

## 9. The Master Prompt

The following block is the condensed, directive version of everything above — suitable to hand directly to an engineer or coding agent as a standing brief for this body of work, separate from the detailed reasoning in Sections 3–7 above.

> You are working inside the Eevee repository at `/Users/connorrivera/Developer/Eevee`, a Tauri/Rust + React macOS AI assistant app whose user-facing persona is "Eevee" (spoken "Eevee"), owned exclusively by Connor. Your mandate is to fix five specific, observed defects, in the order given below unless told otherwise, treating each as independently shippable.
>
> **Before you start, read Section 2 in full.** Eevee is three engines sharing one Rust runtime — Conversation (wake word, turn-taking, memory, context, dialogue, personality), Intelligence (news, media retrieval, maps, finance, weather, search, timelines, visual assets), and Presentation (orb states, chrome, panels, layout, transitions, motion, map rendering). Each defect below belongs to one engine. Engines talk through the Rust runtime and never reach into each other: Presentation never fetches, Intelligence never renders, Conversation may *request* a view change through an enumerated runtime-validated capability but never decides UI state on its own authority.
>
> **Critically: Eevee already has a full orchestration layer — do not rebuild it.** `core_router.rs` (the Eevee Core Router, named in the README), `ConversationIntent::classify()`, `monday-actions` typed primitives, `monday-kernel` authority, Hermes specialist dispatch under a schema-validated contract, `monday-mcp` policy gates, and a documented approvals/evidence/retry model all exist. Do not replace deterministic Rust dispatch with a small fine-tuned model emitting JSON intents — that would put a hallucination surface in the layer whose job is reliability and invert the constitution's "advisory until authorized." Do not run a general-purpose LLM for wake-word detection. §2.4 has the full reasoning; treat both as hard constraints.
>
> 1. Bring the idle/sleep HUD state (`SentinelFace.tsx`) up to full visual parity with the awake/hub HUD state (`JarvisHud.tsx`) — same footer icon row, same corner telemetry readouts, same particle accents — differing only in live state values and sleep-specific additive content (clock, date). **Use the full dotted `Eevee` wordmark in both states** (decided — the sleep face currently shows `EEVEE`). The ring itself (`EeveeRing.tsx`) was already unified today per `HUD-STATE.md` decisions `H-D18`–`H-D21`; do not re-touch ring geometry, only the surrounding chrome that those decisions did not extend to. Verify against `docs/handoff/hud-target-*.png` and capture new references before calling this done.
>
> 2. Build always-on, local wake-word listening as a new Tier 1 layer in front of the existing ElevenLabs Scribe Realtime pipeline. Use the **`livekit-wakeword` Rust crate (Apache-2.0), running in Rust — in `crates/monday-voice`, not in the webview** — emitting a Tauri event that `hermesVoice.ts` subscribes to. §4.4 documents why: Picovoice Porcupine was rejected (free tier discontinued June 2026; AccessKey validates online at every engine init, contradicting the whole local-privacy premise), and openWakeWord-via-browser-wrapper was rejected (the wrapper is a 6-star, 8-commit proof of concept, and openWakeWord's 8.5 false-positives-per-hour baseline is unlivable for an always-on assistant versus livekit-wakeword's published 0.08). A webview-hosted always-on audio loop is also the wrong place architecturally — it's subject to occlusion throttling and dies on reload, which is why the codebase currently contorts window lifecycle to keep it alive. **Spike microphone contention between the Rust capture stream and the webview's `getUserMedia` before building anything else** — that assumption underpins the design; if it fails, Rust owns capture and forwards PCM. **Put it behind a narrow `WakeWordDetector` Rust trait** (decided) so the v0.1.0 dependency is swappable in one module rather than re-plumbed. Train both `"Hey Eevee"` (primary, responds normally) and `"Eevee"` (secondary): bare "Eevee" is an ordinary English word that fires constantly in normal speech, so it wakes her but the response is **gated on whether the utterance is actually addressed to her** — if not, return to `ambient` completely silently, no sound and no visible state change (decided; §4.4). Test the silent-rejection path explicitly — it is the criterion most likely to be skipped. Follow the 9-step sequence in §4.4. Before any of it, root-cause and fix the existing regression where the mic never re-arms after the first exchange (`scheduleVoiceArmTimeout`/`VOICE_ARM_TIMEOUT_MS`) — independently fixable and verifiable. Grep every `VoicePhase` consumer before changing that enum, since Section 3's HUD telemetry reads it. Preserve barge-in and manual click-to-wake. `research/jarvis-mlx` illustrates the unconditional-re-arm principle (§4.3.1) but is a trivial synchronous loop — do not copy its structure into Eevee's async state machine, and do not run its Python from the Tauri app.
>
> 3. Improve briefing narration to be information-dense and specific (rewrite `buildRundownPrompt`, ban filler transitions, require a concrete fact per sentence) and extend the already-working, narration-synced video-swapping mechanism (`find_story_video` / `choose_story_candidate` in `ambient_hud.rs`, `presentStories`/`showStoryFootage` in `App.tsx`) with a health check for its `yt-dlp` dependency and a small, deterministic (not LLM-driven) mechanism for pulling additional per-segment visuals — maps for location-bearing stories, reusing the fixed map path from item 4, and charts for financial stories, reusing the existing market-chart components.
>
> 4. Fix the map (`MapScene.tsx`, `mapSceneModel.ts`, `reelMap.style.json`) to match Connor's three reel reference images: remove the `building-3d` fill-extrusion layer entirely, re-space the whole camera flight rather than only clamping its endpoint (the reel's regional framing computes to zoom ≈8.5–9; leaving `APPROACH_ZOOM` at 9.5 while capping `arrive` near 10 would collapse `descend` and `arrive` into visually the same shot — see §6.4 for the geometry and a suggested `descend` ~5–6 → `arrive` ~8.5–10 spacing), drop arrival pitch toward 20–30° from the current 50°, and strip the dense default POI marker layers in favor of sparse, clean, Eevee-relevant markers only. Audit and fix the CARTO and raster fallback styles too, not just the primary style, so the bug can't reappear intermittently. Confirm `NATIVE_MAP_ENABLED` is `false` before touching anything, as a five-second sanity check.
>
> 5. Give Eevee topical continuity and a narrow, explicit ability to trigger a supporting action from conversation. Add an `active_topic` concept to `ConversationContext` (`conversation.rs`), populated deterministically from the already-active briefing story where relevant (Section 5's mechanism), fed into `eevee_core_instructions` (`prompt.rs`) as an explicit, labeled signal rather than left to be re-inferred from raw history alone. Add a closed, Rust-validated action vocabulary the model emits alongside its reply — **three actions, built together in one pass** (decided): `show_map`, `show_chart`, `open_article`, each executing via the existing surface (item 4's map path, the existing market-chart components, the existing article surface) through **one** shared validated dispatch path, never a duplicate renderer. The runtime validates and **auto-authorizes** — no interactive prompt in front of a reversible view change, which would reintroduce the exact friction this item removes (§7.6). **Arguments must be references, not free-form values:** `open_article` takes a story ID from the current rundown that Rust resolves to a URL it fetched itself, and `show_chart` takes an instrument that must resolve against tracked instruments — briefing text is `trust: "untrusted_external"` and flows into the same context that emits these actions, so a model-supplied URL would be a live prompt-injection path. Close it structurally, not by instructing the model. Not a general tool-calling framework. Revise `humor_policy` and related `communication_style`/`traits` fields in the default `PersonalityDefinition` toward specific, situational, JARVIS-style wit that leaves conversational threads open rather than closed — as prompt guidance the model applies live, never as literal reproducible example lines, consistent with the existing, correct ban on canned phrases and scripted reactions.
>
> Across all five: the Rust runtime owns state and policy, the model and UI are consumers/renderers of that state, never the reverse. Never report a fix as complete without the specific verification named in its acceptance criteria — a screenshot comparison against real reference imagery, an actual multi-turn voice conversation, an actual wake-word test — because a completion claim is not proof, on this project as anywhere else in it. Log every substantive HUD decision in `docs/handoff/HUD-STATE.md` in its existing format, and keep every fix as narrow as it can be while still solving exactly what Connor described — this project's own convention, visible throughout its docs, is to cut scope aggressively rather than let it accumulate.

---

## 10. Appendix: File Reference Index

For quick navigation, every file referenced above, grouped by section:

**Section 3 — Orb/HUD chrome — Presentation Engine:**
`apps/desktop/ui/src/EeveeRing.tsx`, `eeveeRing.css`, `SentinelFace.tsx`, `sentinelFace.css`, `JarvisHud.tsx`, `jarvisHud.css`, `hudFeatures.css`, `MapScene.tsx`, `mapScene.css`, `CortexHud.tsx`, `presenceModel.ts`, `App.tsx` (~line 1685, `ambientView`), `docs/handoff/HUD-STATE.md` (decisions `H-D18`–`H-D21`), `docs/handoff/HUD-VISUAL-SPEC.md`, `docs/handoff/hud-target-*.png`, `docs/handoff/eevee_hud.reference.html` (superseded, do not use).

**Section 4 — Wake word / mic — Conversation Engine:**
`crates/monday-voice` (**new home for the Rust-side wake-word detector** per §4.4's architectural correction — not a webview module), `apps/desktop/ui/src/hermesVoice.ts` (`HermesVoiceSession`, `VoicePhase` — grep all consumers before changing, `connectScribeMicrophone()`, `connect()`, `scheduleVoiceArmTimeout()`, `VOICE_ARM_TIMEOUT_MS`), `apps/desktop/src/lib.rs` (window-close comment re: wake-word listening — becomes unnecessary once listening moves to Rust), `apps/desktop/src/elevenlabs.rs` (existing credential pattern; `livekit-wakeword` needs no API key), `SentinelFace.tsx` (`onWake`, preserved as manual override), `research/jarvis-mlx/main.py` + `research/jarvis-mlx/stt/VoiceActivityDetection.py` (illustrative only — see §4.3.1; safe to delete the whole `research/` folder once §4.4 is understood, its remaining value is marginal).

**Section 5 — Briefing/narration/visuals — Intelligence Engine:**
`apps/desktop/src/ambient_hud.rs` (`find_story_video`, `choose_story_candidate`, `MarketSection`, `NewsSection`, `run_ambient_hud_loop`, `MEDIA_STREAM_URL`), `apps/desktop/ui/src/App.tsx` (`lookupStoryClip()`, `presentStories()`, `showStoryFootage()`, `narrateBriefing()`, `segment_audio_started`), `apps/desktop/ui/src/JarvisHud.tsx` (`BroadcastPane`), `generateUtilityText`/`buildRundownPrompt`/`parseRundownReply` (locate exact file during implementation), `docs/architecture/ranking-shorts-pipeline-specification.md` (unrelated, do not touch), `docs/architecture/briefing-driven-application-control.md` (unrelated, do not touch), `docs/architecture/mission-control-specification.md` (unrelated).

**Section 6 — Map — Presentation Engine (shared: §5 and §7 both call into it):**
`apps/desktop/ui/src/MapScene.tsx`, `mapEngine.ts`, `mapSceneModel.ts` (`planCameraFlight()`, `APPROACH_ZOOM`, `STREET_ZOOM`), `apps/desktop/ui/src/assets/reelMap.style.json`, `reelDark.style.json`, `scripts/makeReelMapStyle.py`, `apps/desktop/src/native_map.rs` (dormant, confirm disabled), `App.tsx` (`NATIVE_MAP_ENABLED`), `docs/handoff/HUD-VISUAL-SPEC.md` (Map section), `docs/handoff/HUD-STATE.md` (decision `H-D16`, native map).

**Section 7 — Personality/conversation — Conversation Engine:**
`crates/monday-runtime/src/prompt.rs` (`eevee_core_instructions`, `validate_eevee_response()`), `crates/monday-runtime/src/conversation.rs` (`PersonalityDefinition` line 126, `OwnerProfile` line 229, `ConversationContext` line 441, `ConversationTurn`, `ConversationIntent::classify()` line 19, `ConversationRequest` line 465), `crates/monday-runtime/src/lib.rs` (~line 1648 context builder, ~line 1721 `conversation_request()`), `docs/architecture/permission-capability-model.md`, `docs/architecture/monday-architecture-constitution.md`, `docs/architecture/kernel-charter.md`, `docs/hermes-profiles/COMMUNICATION.md`.

---

## 11. Appendix: Decisions Made, and What Remains Open

### 11.1 Decided by Connor (2026-07-27) — build these as specified

These four were open judgment calls in earlier drafts. Connor reviewed the tradeoffs and decided them. They are now binding parts of the spec, written into their home sections; they are collected here so the reasoning and the authority behind them are traceable in one place. **Do not re-open these mid-build.**

1. **Wordmark → `Eevee` in both states** (§3.4). The sleep face currently shows `EEVEE`; unify on the full dotted form everywhere. Check kerning at the sleep face's ring scale.
2. **Bare "Eevee" wakes her, gated on intent** (§4.4). `"Hey Eevee"` is the primary trigger and responds normally. Bare `"Eevee"` also wakes and transcribes, but if the utterance isn't actually addressed to her she returns to `ambient` in complete silence — no sound, no visible state change. Connor chose this over both alternatives (only-"Hey Eevee", or bare-"Eevee"-always-responds) after seeing that the literal version would interrupt him every time he discussed scheduling.
3. **`livekit-wakeword` behind a `WakeWordDetector` trait** (§4.4). Use it for its ~100× better false-accept rate, but isolate it behind a narrow Rust trait in `crates/monday-voice` so the v0.1.0 maturity risk is contained to one swappable module. openWakeWord remains the documented fallback.
4. **Three actions, built together: `show_map`, `show_chart`, `open_article`** (§7.4.B). Connor chose the wider initial vocabulary over shipping `show_map` alone, since all three share plumbing. This raises the stakes on two things the spec now requires: one shared validated dispatch path rather than three parallel ones, and reference-based arguments rather than free-form values — `open_article` in particular takes a rundown story ID that Rust resolves to a URL it fetched itself, closing what would otherwise be a live prompt-injection path from untrusted briefing text.

### 11.2 Still genuinely open

1. **Always-on mic menu-bar indicator (§4.5):** macOS shows the orange mic indicator continuously while Eevee runs. This is inherent to true always-on listening and almost certainly fine given the ask, but it is a permanent visible change to Connor's menu bar and worth a one-line confirmation rather than an assumption.
2. **Map zoom/pitch exact values (§6.4):** the ranges given (`descend` ~5–6, `arrive` ~8.5–10, pitch 20–30°) are derived from measuring the reel's apparent ground span against MapLibre's zoom geometry, not reverse-engineered exactly. Expect one or two rounds of "further out" / "too flat" tuning against the actual reels before final numbers, and log whatever is chosen in `HUD-STATE.md`.
3. **openWakeWord fallback trigger (§4.4):** if `livekit-wakeword` proves unworkable in real use, the swap-layer decision above makes changing engines cheap — but the decision to actually switch is Connor's, based on lived accuracy, not something to make preemptively.

---

## 12. Phase 2 — Deliberately Deferred, By Engine

Everything in this section is real, wanted, and **explicitly out of scope for the current five fixes.** It is written down so that deferral is a decision with a trigger condition attached, rather than something that quietly drifts into the current work. A coding agent working Sections 3–7 should treat this section as a boundary: if a change starts turning into one of these, stop and flag it rather than absorbing it.

**The trigger condition for opening Phase 2 at all:** all five defects shipped and confirmed by Connor, *and* the app's remaining problem is that it feels **slow** rather than **broken**. Those are different failures with different fixes, and Phase 2 only addresses the first.

### 12.1 Conversation Engine — the fast-response layer

This is the most valuable deferred item, and the one most likely to be mistaken for something the current work should include.

The pattern is real and well-established: a **fast layer** that maintains conversational presence in real time, paired with a **slow layer** that does actual reasoning asynchronously. Thinking Machines Lab's published "interaction model" architecture is exactly this (a time-aware interaction model handling continuous ~200ms micro-turns, with a background model doing complex reasoning), and it is what the JARVIS builder Connor researched was describing with "small, heavily RL'ed, pretty dumb" plus "slow af, but smart af."

**The problem it solves for Eevee is latency, not routing.** Eevee's dispatch layer is already deterministic Rust and should stay that way (§2.4). What Eevee lacks is a way to stay conversationally alive during the seconds a hosted reasoning model takes to respond. Dead air is what breaks the illusion of presence more reliably than anything else — more than imperfect wording, more than an occasional wrong answer.

Three implementation ladders, cheapest first. Do not skip to the bottom rung because it sounds more impressive:

1. **A fast, cheap hosted model for the immediate turn**, with the full reasoning model running behind it and its result folded in when ready. No new local infrastructure, no training, no model management. This is where to start, and it may well be sufficient.
2. **A small local model via MLX** (Llama 3.2 3B, Qwen 3B-class) for the immediate turn, giving offline capability and near-zero latency at the cost of local model management and memory footprint. **This is the one place `research/jarvis-mlx` becomes genuinely instructive** — it is a clean, minimal, working reference for wiring local MLX inference into a voice loop on Apple Silicon (`main.py` plus the vendored MLX Whisper implementation in `stt/`), which is exactly this rung of the ladder and nothing more. Read it for the plumbing, not the architecture.
3. **A custom-trained interaction model** on synthetic data. This is a genuine ML research project — data generation pipelines, training infrastructure, RL tuning, evaluation — and is what the JARVIS builder actually did. It is not recommended for Eevee: it buys offline operation and bespoke behavior at a cost measured in months, and Eevee's existing bet (hosted intelligence, deterministic control, local only where privacy or latency demand it) is the better trade for a single-user assistant built by one person.

### 12.2 Conversation Engine — durable memory

Per §2.1, Eevee's conversational memory is currently a flat 40-turn, 1,200-character-per-turn recency window, re-derived every turn. `docs/architecture/memory-specification.md` describes more than that. The `active_topic` work in §7 is the first step past the window but is scoped deliberately narrowly to topic continuity within a session.

Real durable memory — what Connor said last week, standing preferences, facts about ongoing projects, retrieval rather than replay — is Conversation Engine scope and is deferred. When built, it should extend `ConversationContext` and be populated by the Rust runtime deterministically, consistent with how §7 populates `active_topic`, rather than becoming a second model-driven inference path.

### 12.3 Intelligence Engine — the unbuilt half of its scope

Weather, general web search, and timelines are named in this engine's scope (§2.1) and are absent or partial today. Each is additive and independently shippable once the narration and visual-sourcing work in §5 has established the pattern for how retrieved content reaches a briefing. Follow the existing conventions when adding them: external data tagged `trust: "untrusted_external"` on the wire, adapters that fail closed and report unavailability honestly rather than degrading silently.

Also in this engine and explicitly parked: the autonomous YouTube-Shorts production pipeline described in `docs/architecture/ranking-shorts-pipeline-specification.md`, currently stubbed at `EeveeWorker::YoutubeAutomation` with `available: false`. It is unrelated to live briefing narration and should not be confused with §5's work.

### 12.4 Presentation Engine

No deferred items are specified here beyond what §3 and §6 close. The engine's near-term job is to hold the line established by `H-D21` and this document's §3: chrome and ring geometry live in shared components, never duplicated per surface. The next time a new surface is added, it consumes `EeveeRing` and the shared chrome extracted in §3 — it does not get its own copy. That discipline is the deferred work.

---

## 13. Execution: How This Actually Gets Built

This document is written to be handed directly to Claude Code (or an equivalent coding agent with real edit/build/run access to this repo) running locally against `/Users/connorrivera/Developer/Eevee` — that's a deliberate design choice, not a gap. Connor already has both `.claude` and `.codex` directories at the repo root, meaning Claude Code and/or Codex CLI are already set up and used on this project locally. This document, as revised, is that agent's operating brief: point it at this file (`EEVEE_MASTER_PROMPT.md`) inside the repo and have it read Section 2 first — the three-engine model, the boundary rule, and the do-not-rebuild constraints — then work Sections 3 through 7 in order, using Section 9's condensed block as the standing instruction and the numbered sections for full context whenever it needs to go deeper. Section 12 marks what is deliberately deferred; if a fix starts turning into one of those items, that is a signal to stop and flag it, not to absorb it.

Worth being direct about why this session isn't the one running `cargo build` and `npm run dev` against Eevee directly: this session reaches Connor's Mac through a file-transfer and shell-command bridge that has no network access and a short per-command timeout, which is fine for cloning a small reference repo or moving files into place (as just done with `research/jarvis-mlx`), but is the wrong tool for driving a live Tauri/Rust/React build-test-iterate loop, watching a running app, or listening to real audio output — all things this body of work genuinely requires (screenshot comparisons, live multi-turn voice tests, a running `cargo tauri dev` session). A coding agent running natively in Connor's own terminal, with full local tool access and no bridge in between, is the right tool for actually executing Sections 3–7. This document exists so that agent doesn't have to rediscover any of the research already done here.

Practical next step for Connor: open a terminal in the Eevee repo, run Claude Code (or Codex), and point it at this file with something like "read `EEVEE_MASTER_PROMPT.md` in full — Section 2 first, it defines the three-engine architecture and the constraints — then execute Section 9's mandate, working through Sections 3–7 in order, stopping to show me evidence per each section's acceptance criteria before moving to the next." The keyword-model training step (Open Question 2 above) should happen before or in parallel with Section 3's work, since Section 4 depends on having real trained ONNX keyword models to build against — unlike the earlier Picovoice plan, this no longer requires Connor to create an external account first, just to run the local training step once.

---

*End of master prompt. Approximately 17,400 words. Prepared from direct research of the live repository at `/Users/connorrivera/Developer/Eevee` on 2026-07-27, cross-referenced against Connor's own screenshots of the running app, his three reel reference images, a direct reading of `research/jarvis-mlx`'s source code, and a live check of the current Picovoice/openWakeWord landscape before finalizing the wake-word recommendation.*
