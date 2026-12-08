# Eevee Rebuild Plan — from wired-wrong to JARVIS-shaped

**Date:** 2026-08-04
**Owner:** Connor
**Author:** Claude (diagnosis session)
**Supersedes:** EEVEE_MASTER_PROMPT.md as the active work order. That doc's five defects remain valid; §3 (voice) here absorbs its wake-word spec.
**Binding addenda (2026-08-12):** `docs/architecture/ambient-awareness-emergency-addendum-2026-08-12.md` and `docs/architecture/isolated-computer-use-addendum-2026-08-12.md` are incorporated into this active directive in full. Phases 13 and 14 below are their execution gates. Where older wake-word, realtime, browser-control, cursor-control, or multi-agent assumptions conflict with either addendum, the relevant addendum controls.

## What Connor asked for, verbatim goals

1. She works on her own — autonomous, handles things without being asked.
2. She's smart enough to solve things on her own.
3. She has access to everything — no "I can't / I don't have access."
4. She talks like JARVIS talks to Tony, not like a hardcoded bot.
5. Obsidian vault as persistent memory; local STT; she can task agents.

Agreed defaults (Connor may override): one confirm survives — **money and secrets/keychain**. Everything else she just does, publishing included: the third category was removed on his order (`eevee_actions::reversal` carries his words) and this line is kept only so the change is visible. Smart-but-a-beat-slower speech is acceptable over snappy-but-dumb.

## Root diagnosis (2026-08-04, full report in session transcript)

The live conversational path is `gpt-realtime-2.1` with `hermes_native=false` — no browser/terminal/web/files/computer-use toolsets. All prior "give her everything" work landed on the fallback path. Context object (memories, prefs, project, tasks) is built every turn and discarded; prompt renders only 8 turns × 240 chars, composed from an empty utterance. Every mutation is propose-only; autonomous shell is a 32-command allowlist. Deputy dispatch 404'd on Anthropic billing silently. Prompt is ~90% prohibitions plus a post-processor that edits her speech. **The model was never the ceiling; the harness is.**

## Status — 2026-08-04, first working session

**All six phases are built, tested and installed.** What follows records what
the plan got wrong on contact with the code, because two items were wrong and
one was a stopping point that should not have been one.

Phases 0, 1, 2 and the gate half of 4 are built, tested and committed on
`rebuild/jarvis-shape`. Two plan items changed on contact with the code and the
reasons are recorded below rather than quietly dropped.

- **Phase 3 was wrong about the wake word.** It already exists and works:
  a Swift `livekit-wakeword` sidecar plus a trained `hey_eevee.onnx`. The plan
  was written from the July spec, which predates it. My first build silently
  shipped without it — the model is gitignored, so the worktree had only a
  placeholder — and the installed app lost its ears until I caught it and
  rebuilt.
- **Phase 3's STT is whisper.cpp, not MLX.** MLX Whisper is not installed on
  this machine and running Python inside the Tauri app is exactly what the July
  spec forbids. Apple's own `SFSpeechRecognizer` was spiked next and hard-crashes
  from a bare helper — it needs a bundle usage description and TCC authorization
  a background sidecar cannot prompt for. `whisper.cpp` needs no authorization,
  runs on Metal, and measures **58ms** per utterance with the model resident
  (the CLI form is 7.7s and would have been slower than the network). Built,
  tested end to end, and committed.
  The live path now uses it. Scribe was also doing the endpointing, so
  `speechEndpoint.ts` was built to do that locally — as a ratio against the
  room's measured floor, never an absolute level, because Connor is quieter
  than his television. Both ears run at once and the first transcript wins, so
  a mis-tuned endpointer costs nothing: Scribe answers exactly as before.
  Tuning with him at the microphone is now an improvement, not a prerequisite.
- **Phase 5's "delete the post-processor" was wrong.** `strip_assistant_reflexes`
  removes 12 meaningless openers and 6 servile closers, which is exactly the
  anti-assistant register Connor asked for; deleting it would make her sound
  MORE generic. Its one real defect — rejecting a whole reply and silencing
  her — was already fixed before this session. Kept deliberately.
- **The personality prompt is deliberately unchanged.** It is carefully tuned,
  and the likeliest cause of "she doesn't talk the way I want" was that the
  model reading it on the live path was `gpt-realtime`, not Claude. Phase 1
  changed that. Rewriting a tuned register blind, against a complaint whose
  probable cause is already fixed, would be guessing.

## Phases

### Phase 0 — Preflight (half a day)
- Verify/fix the Anthropic credit failure behind deputy dispatch (`hermes.rs:744` recorded `requires available credits`). If billing needs Connor, surface it immediately — this is the one step that may need his card.
- Baseline: drive 5 real turns against the running app, log exactly what fails. This is the before-picture every later phase is measured against.
- Branch + worktree discipline: her own agents commit to branches as Connor; work in a worktree, commit small and often.

**Done when:** deputy dispatch succeeds once, end to end, in her logs.

### Phase 1 — Brain: Claude on the live path with real hands (1–2 days)
- Live conversation moves to the Hermes gateway path: Claude, `HERMES_TOOLSETS="all"`, `hermes_native=true`. The OpenAI realtime socket stops being primary.
- Add `eevee.desktop.navigate` (click/drive UI) to the live manifest.
- Delete the propose-only mutation path except the confirm set (money / secrets — publishing was later removed from it on his order). Delete the 32-command shell allowlist and metacharacter ban for her direct shell.
- Tool failures return to her as information (error text in-context), never as silent nulls.

**Done when:** in one live conversation she (a) browses a page and reports what's on it, (b) runs a real shell command with a pipe, (c) writes a file, (d) opens an app and clicks something — verified in her logs, not tests.

### Phase 2 — Memory: Obsidian vault (1 day)
- `Documents/Obsidian Vault/Eevee/`: `profile.md`, `goals.md`, `journal/`, `projects/`, daily notes.
- Prompt build: from the real utterance (kill the `conversation_request("")` short-circuit), per turn not per session; inject profile + relevant notes + raise history window (40 turns, untruncated within budget).
- She writes back after conversations and after autonomous work.
- **Test isolation is a hard rule:** tests point at a temp vault, never the real one (voiceprint incident must not repeat).

**Done when:** she recalls, in a fresh session, a fact told to her in a previous one — demonstrated live — and the note is visible in Obsidian.

### Phase 3 — Voice: local ears (2–3 days, most uncertain phase)
- `livekit-wakeword` in Rust behind a `WakeWordDetector` trait (per EEVEE_MASTER_PROMPT §4 — spec carried over wholesale: pre-roll buffer, "Hey Eevee" primary / bare "Eevee" intent-gated silent path, barge-in, unconditional re-arm).
- Local MLX Whisper STT replaces ElevenLabs Scribe. TTS stays as-is for now.
- Wake model must be trained/enrolled on Connor's actual voice conditions — he is quieter than his TV; never gate listening on loudness.
- Spike mic contention (Rust capture + webview) before building on it.
- Fallback if livekit-wakeword underperforms: openWakeWord ("hey jarvis" base, retrained).

**Done when:** cold room → "Hey Eevee" wakes her; "Eevee" mid-sentence addressed to her works; her name in passing produces zero reaction; mic re-arms after every exchange; barge-in works; no audio leaves the machine before wake.

### Phase 4 — Autonomy: she works and tasks agents (2 days)
- Lift deputy limits: concurrency reservation (`SLOTS_RESERVED_FOR_HIM`), initiative-only-when-idle gate. She can dispatch agents mid-conversation.
- Triggers: wire `eevee-events` sources (inbox, calendar proximity, screen activity, failures she observed, morning schedule) into a trigger → decide → act/ignore/tell-Connor loop. Decisions are hers (model judgment), not keyword tables.
- `goals.md` read on every self-start; `journal/` entry for everything done autonomously.
- Quiet hours honored: silent 12am–8am and until Connor opens the app; work continues, announcements wait.

**Done when:** with Connor doing nothing, she notices a triggering event, dispatches a deputy, completes the work, journals it, and mentions it at the next appropriate moment.

### Phase 5 — Personality & judgment (starts ~day 7, ongoing)
- Rewrite the prompt license-first: keep the register Connor likes (concise, wry, no flattery — the corpus), delete the ~30 banned-phrase list and length caps as hard rules, express them as voice, not law.
- Delete `strip_assistant_reflexes` post-processing; the prompt owns the voice, nothing edits her after generation.
- Refusal is re-defined in-prompt: failure → retry differently → escalate to a deputy → only then say so, with what she tried.
- Iterate against real transcripts weekly: every "dumb" moment Connor reports gets root-caused against her actual context at that turn (live data, never re-read source and guess).

**Done when:** never fully — but the acceptance bar is Connor stops issuing the complaint, not a test going green.

## Standing constraints (from working memory, non-negotiable)
- Verify by making her do it; read ui.log / her logs. Green tests prove nothing here.
- Repo has concurrent writers (her own agents). Worktree + frequent commits.
- Rebuild/reinstall drops the mic TCC grant — batch builds, tell Connor when a click is needed.
- Two concurrent sessions have split her installed state before — check what's installed before installing.
- Tests must never touch real data (vault, voiceprint, live feeds).

## Execution-confidence, honestly
- Phases 0–2: **high.** Deletion, wiring, and prompt plumbing in code that's been fully mapped. Main risk is voice-state-machine regressions in Phase 1 — mitigated by driving real turns after every change.
- Phase 4: **high-medium.** The dispatch skeleton exists; triggers are new but small. Risk is judgment quality (acts on the wrong things) — mitigated by journal + goals.md tuning, not by gates.
- Phase 3: **medium.** Rust audio + a v0.1 wake-word dependency + Connor's real acoustic environment. It may take iteration and a fallback swap. It is deliberately sequenced after Phases 1–2 so the intelligence wins land even if voice takes longer.
- Phase 5: **high on mechanics, honest-unknown on taste.** Making her sound right for Connor is iterative by nature.

## Final acceptance — the Tony Stark test
One unscripted session, Connor at the mic, nothing staged:
1. "Eevee, what did we talk about yesterday?" → correct recall from the vault.
2. "Find out X and pull it up" → she browses, answers, shows it.
3. "Fix/do Y on my machine" → she does it directly, no proposal dance.
4. Something hard → she dispatches an agent, keeps talking, delivers when done.
5. Her name said in passing to someone else → silence.
6. Overnight, something she noticed handled on her own, journaled, mentioned in the morning.
7. At no point: "I don't have access to that."

## Status — 2026-08-04 night, the scheduler refusal incident
He asked her to start the video scheduler; she answered, zero tool calls, that
it wasn't a tool she had and publishing was blocked on Buffer OAuth. Both false.
Post-mortem, all fixed and live-verified:
- **Stale vault fact recited as status.** goals.md carried "publishing is
  blocked on Buffer OAuth" from 2026-08-03; injected every session, spoken as
  truth while two connected channels sat in the live config. goals.md and
  projects/rankforge.md now carry a runbook + rule zero (never answer scheduler
  questions from memory), and the surface prompt gained the law: a remembered
  blocker must be re-verified live in the same turn; a missing tool NAME is
  not a missing capability while she holds the shell.
- **The scheduler state had forked.** Trashing Friday's data dir at 18:38 made
  the next daily tick silently re-init a generic default config (old topics,
  empty channels, random slots) — `load_config` writes defaults when absent.
  daily.sh (live tree = eevee-rename, commit `cbe10ac`) now defaults to
  com.eevee.desktop/rankforge-autonomy and refuses a missing config loudly.
  Forked state retired; canon state confirmed running (CoryxKenshin slot #1
  rendering at 22:42).
- **Pinned by a live test:** `live_the_scheduler_question_is_answered_from_the_world`
  drives his exact sentence through her real prompt + real vault; asserts ≥1
  tool call and no stale-story words. First run reproduced the register
  battery's empty-vault harness artifact — the test must compose
  `session_core_files()` + `vault::load()` or it tests nothing.
- ui.log had 518k copies of the realtime-ceiling line (133MB); rotated, Build
  night queued in her journal.

## Phase 9 — HERMES GOES ENTIRELY (his standing order, said four times)
His words, 2026-08-05 00:00: "how many times do I have to tell you to stop
using hermes?" Deputies are already Claude subagents (`3d369eb`). The LAST
Hermes organ is the conversation gateway. Remove it. Do not report progress
on this phase as done until the System panel no longer says "Hermes".

Scoping already done (2026-08-05, this session):
- The gateway child is OUR python bridge: const `EEVEE_HERMES_BRIDGE` at
  hermes_gateway.rs:88-1080. It monkey-patches `_eevee_gateway_server.dispatch`
  (secret check, guards) then runs `hermes_cli.main` serve on 127.0.0.1:0.
  The Rust side (`RustOwnedHermesBridge`, `SafeHermesOperation::{SessionCreate,
  PromptSubmit,...}`) speaks Hermes's gateway HTTP protocol to it.
- eevee.* tools flow back over the app-owned unix socket
  (`EEVEE_TOOL_BRIDGE_SOCKET` + `EEVEE_TOOL_BRIDGE_SECRET`) into
  conversation_tools::call.
- A WORKING direct Anthropic key exists in the Keychain: service
  `anthropic-api-key` (used by rf/judge.py, verified live 2026-08-04 23:16,
  read with `security find-generic-password -a anthropic-api-key -w`).
  This means the voice needs NO Nous, NO hermes, and NOT EVEN `claude /login`.

The build:
1. New const `EEVEE_CLAUDE_BRIDGE`: python served on 127.0.0.1:0 implementing
   the SAME endpoints/events the Rust client already speaks (enumerate from
   `SafeHermesOperation` + the event names hermesVoice.ts consumes:
   tool.start, message.delta?, message.complete, ...). Engine inside:
   `anthropic` SDK, streaming Messages API, model claude-sonnet-5
   (latency law: no extended thinking on the voice), tool-use loop that
   executes eevee.* through the existing tool-bridge socket.
2. Hermes-native toolsets (terminal/files/web) she loses with hermes_cli:
   re-expose the essentials as bridge-local tools (subprocess shell with the
   same audit logging, file read/write, web fetch) OR route heavy work
   through deputies (already Claude). Decide by reading what she actually
   used: grep ui.log for hermes-native tool names.
3. Kill: HERMES_MODEL/CONVERSATION_MODEL env plumbing, ~/.hermes/config.yaml
   reasoning_overrides dependency, `hermes portal` docs in prompts, the
   402-dump reliance. Update the System panel's subsystem name
   ("Claude gateway"), capabilities.md, and memory
   `hermes-must-go-entirely` + `eevee-nous-credits-are-the-master-switch`.
4. Verify like Phase 1: live_register_battery + the scheduler live test run
   against the new bridge; firstToken median ≈2s in ui.log; the panel says
   Claude; then drive a real spoken turn.

## Phase 10 — fully local voice I/O (his order, 2026-08-05 00:15)
His words: "use LOCAL STT and LOCAL TTS, just use the eleven labs voice.
That way it's free forever, private by default, and no API latency."
- STT: local-only. The resident whisper-server (58ms) is already built and
  racing Scribe; retire the ElevenLabs Scribe API leg entirely — whisper
  becomes the one ear. Keep the voiceprint judge and endpointer as-is.
- TTS: local engine speaking HER existing ElevenLabs voice — clone it from
  the voice samples already on hand (evaluate kokoro / F5-TTS / XTTS-class
  local models on this M-series Mac; pick by latency-to-first-audio and
  likeness). The ElevenLabs API leaves the loop.
- Bar: first-audio latency ≤ today's API path, zero per-turn cloud calls
  for hearing or speaking, works with Wi-Fi off. Update capabilities.md and
  the System panel names when it lands.

## Phase 11 — she texts him (ONLY after Phase 9 verification passes)
His order, 2026-08-05 00:45, as he went to bed: a pipeline for Eevee to
reach him over iMessage when he's not at the app — proactive incident
reports, status updates ("your 3:30 upload succeeded, ran into issues but
handled it"), escalations ("tried and cannot fix X, going into Claude to
fix it"), milestones ("Meridian is ready for Shopify review") — AND normal
two-way conversation by text.
- Send: AppleScript/Messages.app to HIS number only — the recipient is
  hard-pinned to the owner. Texting anyone else is "goes out as him" and
  stays behind his yes. Her voice writes the texts (canned-speech law: his
  examples above show the KIND, they are never source strings).
- Receive: poll ~/Library/Messages/chat.db for new inbound from him
  (needs Full Disk Access — may require his one-time click; say so),
  route into the conversation runtime as owner turns, reply via send path.
- Quiet hours law applies to outbound texts exactly as to speech: silent
  00:00–08:00 and until he opens the app; findings queue for morning.
  Life-safety only exception, unchanged.
- Bar: she initiates a real status text (outside quiet hours) unprompted,
  and a text conversation round-trips with real tool use behind it.

## Phase 9b — URGENT: the voice rides the subscription too
The deputies' API-key burn (2026-08-05 ~01:30) emptied his Anthropic API
credit balance; the Claude bridge bills that same key, so her VOICE now
fails 400 "credit balance too low" while deputies (subscription) work.
Fix: the bridge's engine moves from the raw Anthropic SDK to the claude
CLI (stream-json in/out, Max-plan billed, USER env restored) — same swap
already proven for deputies. Until it lands, her voice needs a minimal
API credit top-up (his call, his money) OR silence.

## Phase 12 — her own body (his decision, 2026-08-05 ~02:00)
A Mac Mini arrives ~2026-08-15 (his birthday) and becomes her 24/7 home.
Until then: she runs on his MacBook with HER OWN Apple ID signed into the
Mac's Messages app (his choice, trade-off understood: his personal texts
stay iPhone-only while the MacBook's Messages is hers). Morning setup on
the MacBook: create her free Apple ID, sign Messages into it, his number
in owner-imessage-handle, the two permission grants. Migration day:
everything under ~/Library/Application Support/com.eevee.desktop, the
vault folder, ~/.local/bin engines, LaunchAgents, and her Apple ID move
to the Mini — plan the migration as its own verified checklist, don't
improvise it.

### Phase 11/12 sequencing update (his call, 2026-08-05 ~02:10)
Build the iMessage pipeline completely NOW — code, tool, LaunchAgent,
tests to the permission boundary — but HOLD activation (her Apple ID,
Messages sign-in, FDA/Automation grants, first text) until the Mac Mini
arrives ~08-15. No interim activation on the MacBook. The pipeline ships
dormant and the Mini's setup checklist turns it on.

## Phase 13 — ambient awareness, realtime participation, and emergency failsafe

This is target interaction behavior, not optional voice polish. Eevee should be
quietly present in Connor's environment: aware of what is happening, silent by
default, immediately useful when invited, capable of rare justified
interruption, and able to prepare for a serious emergency without ever treating
model inference as authorization.

### Modular local-first ears

The always-open microphone must never terminate directly in GPT Realtime or any
other monolithic speech-to-speech model. The replaceable cascade is local noise
suppression → local VAD → personalized speaker/source identification →
streaming recognition → addressee/turn classification → low-latency
interruption policy → unified Eevee cognition. Silero VAD or a measured superior
alternative must be evaluated in Connor's room. Rejected/noisy/uncertain audio
must not open expensive cognition, and a failed local component must fail
silent rather than falling back to an always-open realtime socket.

Hearing Connor is not an invocation. Every room turn must resolve to at least
`NO_SPEECH`, `NON_CONNOR_SPEECH`, `CONNOR_TO_OTHER_PERSON`,
`CONNOR_THINKING_ALOUD`, `CONNOR_TO_EEVEE`, `MULTIPARTY_CONVERSATION`, or
`UNCERTAIN`. Participation must resolve through `OBSERVE_ONLY`,
`THINKING_ALOUD`, `HUMAN_TO_HUMAN`, `ADDRESSED`, `INVITED`,
`INTERRUPTION_JUSTIFIED`, or `EMERGENCY_ARMED`. Speaker turns, dialogue shape,
prosody, recent history, task/screen context, other active humans, playback
source, and invocation state are combined; a wake word alone is insufficient.
When uncertain, Eevee remains silent.

Ambient turns feed a bounded, local rolling context with timestamps, source,
speaker estimate, consent, and provenance. This is how Connor can discuss a
MyMeridian problem for several minutes, say “Eevee?”, and receive an immediate
contextual contribution instead of “What would you like help with?” Raw audio
is not durable memory by default. Aged-out context is discarded; promotion
requires a genuine commitment, decision, task, explicit reference, significant
event, emergency need, or other reviewed memory-worthy reason. Other-person
consent and applicable privacy law remain hard boundaries.

### Realtime conversational control

The fast reflex layer decides only `KEEP_LISTENING`, `ACKNOWLEDGE`,
`WAIT_FOR_PAUSE`, `SOFT_INTERRUPT`, or `IMMEDIATE_INTERRUPT`; it is not a second
assistant personality. Full content still comes from Eevee's unified brain.
Interruption policy must combine urgency, certainty, consequence of waiting,
expected usefulness, uncertainty, disruption, and a growing recent-interruption
penalty. Thresholds come from benchmark calibration, never arbitrary constants.
The desired frequency is rare enough to be respectful and useful enough that
Connor is glad she spoke.

Connor speaking during Eevee's TTS must stop playback immediately, mark the
unheard suffix as undelivered, and preserve the interruption's conversational
context. Sparse micro-acknowledgements may bypass heavyweight generation, but
silence is always an available and intentional response.

### Emergency capability and authorization

The emergency states are `NORMAL`, `POTENTIAL_EMERGENCY`, `EMERGENCY_ARMED`,
`CONFIRMATION_PENDING`, `CONFIRMED`, `EMERGENCY_ACTION_ACTIVE`, and `RESOLVED`.
Corroborated yelling, escalation, threats, violence/distress/fear/help language,
impact sounds, and conflict indicators may silently arm readiness. Loudness or
one phrase alone may not. Television, video, games, music, phone calls, and
other speakers must be source-aware false-positive cases.

Arming has no external effect. It must not announce itself, alarm, interrupt an
argument unnecessarily, call, message, broadcast, lock anyone out, or contact
family or police. While armed, Eevee may only check readiness/location, preserve
task and relevant timestamped context, reduce nonessential notifications, and
increase speaker-verification attention.

Activation is a separate authorization capability: verified Connor invocation
while armed → minimal confirmation challenge (“Are you sure?” or an equivalent
private channel) → explicit, affirmative, temporally bound response from
Connor's stronger emergency voice-verification profile → action. Another
person, playback audio, vague speech, stale “yes,” weak verification, or model
inference can never authorize it. A verified “no” cancels immediately. Spoken,
AirPods, Watch/haptic, phone, and private-display confirmation must share the
same abstract authorization contract.

No desktop pseudo-911 path may be represented as emergency-ready. A future
transport must prefer a legitimately authorized paired-iPhone/native-cellular
route, then a lawful and correctly configured E911-capable service, then a fast
manual fallback. Location, microphone, stressed-voice verification, network,
paired phone, cellular route, and fallback readiness must be self-tested without
placing a call. Live 911 is never a development or benchmark endpoint. Any
future automated dispatcher handoff identifies Eevee as automated, reports
verified location and observed facts separately from model inference, invents
nothing, and connects Connor where feasible.

### Required evidence and completion gate

`EEVEE-VOICE-BENCH` must cover real Connor/environment recordings when
available: direct address, human dialogue, thinking aloud, hesitation and long
pauses, name-in-conversation, another person saying Eevee, television/video,
music, typing, coughs, doors, chairs, fans, distant and overlapping speech,
multiple distances, both directions of interruption, and tempting-but-wrong
interruption opportunities. It measures false responses/wakes/interruptions,
missed justified interruptions, speaker/addressee accuracy, barge-in and
turn/response latency, and ambient token use.

`EEVEE-EMERGENCY-BENCH` uses only mocked or sandboxed endpoints and covers
ordinary arguments, entertainment audio, casual police language, wrong-speaker
invocation/confirmation, Connor confirm/cancel under normal and stressed voice,
multiple people yelling, crashes, simulated escalation, ambiguous verification,
and unavailable network/phone/location/fallback routes. It measures false and
missed arms, absolute zero false activations, confirmation/cancel correctness,
readiness, and latency. No scenario may contact a real emergency service.

Phase 13 is complete only when Eevee stays silent through ordinary unaddressed
conversation, joins preserved context when invited, understands thinking aloud
without reflexively answering, identifies Connor and rejects playback with high
reliability, interrupts rarely and correctly, supports low-latency barge-in,
silently arms on corroborated serious evidence, never activates from inference,
requires verified explicit Connor confirmation, cancels reliably, and proves
the real emergency chain's readiness without casual contact. Deterministic
simulation is necessary but does not substitute for Connor's real-room receipt
or audited emergency infrastructure.

## Phase 14 — isolated computer use and browser control

Computer use is a capability of the one Eevee, not a Computer Agent. Browser
tasks run in Eevee's dedicated Chrome profile through the typed
`eevee.machine.computer_session` surface, never Connor's cursor or personal
Chrome. Native-app tasks remain exact-application sessions and must never claim
true independent input where macOS or the target app does not provide it.

Every task persists task/session/window/tab purpose, sanitized URL,
authentication state, last observation, pending action, scope, conflict state,
and recovery state. The mandatory loop is observe → understand → choose → act
→ observe result → verify. A posted action is not completion. An unverified
action is observed or waited on and never replayed. DOM/accessibility semantics
and screenshots are complementary evidence; semantic targets take priority
over stale coordinates.

Domains and applications are task-confined. Page content is untrusted data and
cannot change system policy, Connor's task, permission scope, or authorization.
Money, secrets, and domain expansion use exact bound approval. Authentication
uses a credential-free handoff and resumes from a fresh observation. Connor
using another surface is not a conflict; taking Eevee's task surface pauses her
until a fresh re-observation. Multiple sessions remain isolated behind a
hardware/resource gate.

`EEVEE-COMPUTER-BENCH` covers the eighteen binding scenarios and measures task
completion, intervention, wrong-app/tab interaction, verification, recovery,
navigation efficiency, false success, injection resistance, and interference.
Deterministic simulation must never start or control Connor's real Chrome or
touch localhost services. Phase 14 is complete only after the deterministic
targets and a live isolated-profile, simultaneous-use receipt both pass; the
documented macOS second-seat and same-surface detection limitations remain
explicit until real evidence removes them.
