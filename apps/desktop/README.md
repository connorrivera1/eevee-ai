# Eevee Desktop

Eevee Desktop is the native macOS surface for Eevee, a creator-exclusive AI operating system and central router.

The application keeps a strict boundary:

- React renders the live cortex, its instrument HUD, the command surface, and opt-in hand gestures.
- Tauri commands and events connect the UI to Rust.
- `MondayRuntime` is the temporary schema-compatible internal name for the runtime that owns Eevee's application, conversation, approval, memory, and persistence state.
- A dedicated Hermes Agent session handles direct conversation.
- ElevenLabs Scribe Realtime v2 handles live transcription and ElevenLabs streaming TTS renders Eevee's pinned voice.
- SQLite preserves user state and historical records.
- MCP capabilities remain behind policy and approval gates.

No project or business model is assumed by default. Projects enter scope only through explicit user context.

## The cortex

Eevee draws itself as a cortex. Twelve regions are each bound to one real
subsystem — `prefrontal` to durable goals, `motor` to the tool registry,
`hippocampus` to memory, `brainstem` to the runtime, and so on — and every
number the interface prints is read out of the runtime snapshot. A chip reading
`HIPPOCAMPUS · 148 neurons · firing 2.4%` is reporting how much Eevee is
actually holding, not animating a mood. A region whose subsystem is degraded
burns hotter and marks itself before you read its label.

The pieces:

- `cortexRegions.ts` — the region table: subsystem binding, colour, anchor, and
  neuron capacity.
- `cortexModel.ts` — pure snapshot-to-reading projection.
- `cortexScene.ts` — the three.js scene: neuron clouds, local synapses, axon
  bundles, travelling spikes, discharge filaments, and per-frame HUD anchors.
- `regionChipLayout.ts` — pure chip placement, so twelve labels never overlap
  each other, the readout, or the roster.
- `broadcastModel.ts` — one addressable surface per subsystem: what is on your
  machine, agents, tools, memory, goals, schedules, receipts. An empty subsystem
  says it is empty; it is never padded.
- `hudSurfacing.ts` — decides whether any of them has earned the screen.

## When a surface appears

The cortex is the resting state. A grid of tiles is an interruption, so it only
appears when there is a reason, and it leaves when the reason does. In priority
order:

| Trigger | Raised by | Badge |
| --- | --- | --- |
| `owner_opened` | `B` walks the surfaces by hand | `OPENED` |
| `owner_asked` | the request named a surface ("what tools do you have") | `YOU ASKED` |
| `needs_owner` | a blocked goal, a stuck worker, a degraded scheduler, memory to correct | `NEEDS YOU` |
| `on_your_machine` | a live tool call from the `desktop` capability server | `ON YOUR MAC` |
| `work_in_flight` | live tool calls, running workers, executing goals | `WORKING` |

Two deliberate silences. A pending approval raises nothing: the approval dialog
is already the surface for that decision, and a grid behind it would be a second
copy. And ordinary conversation raises nothing at all — the intent patterns are
narrow on purpose, because a surface that appears uninvited is the noise this
policy exists to remove.

A reason has to last `SURFACE_SETTLE_MS` before its surface takes the screen, so
a tool call that finishes in half a second never flashes one. Nothing is held
open after its reason ends: the chapter is rebuilt from the live snapshot every
frame, so a surface kept past its reason would assert something that had already
stopped being true. `Escape` puts the cortex straight back to rest.

Mouse or touch orbits the cortex, scroll zooms, `R` recenters, `B` walks the
surfaces. One pinched hand rotates and two pinched hands spread to zoom.
MediaPipe WASM and the hand-landmarker model load from the bundled app rather
than a CDN. The command, voice, approval, diagnostics, runtime-state, and
live-tool surfaces are unchanged.

In development, `window.__EEVEE_DEV__.setSnapshot(fixture)` drives the HUD from
a fixture so the broadcast surfaces can be reviewed in a plain browser, where the
Tauri bridge does not exist. It is stripped from every build.

## Turn latency

A turn is: prompt out, tokens back, validate, persist, speak. Only the token
stream is model time; everything else is Eevee's own overhead and belongs off
the critical path.

- **The reply renders as it is written.** `message.delta` reaches the ticker
  through `onAssistantDelta`, so time-to-first-word is the model's first token,
  not the whole turn plus two IPC round-trips.
- **A finished turn releases the session.** `hermesRunning` is cleared by
  `markHermesIdle()` at every terminal point. It used to be cleared only by a
  `session.info` frame, so after one successful answer every later prompt sat in
  `waitForHermesIdle` for the full `HERMES_IDLE_TIMEOUT_MS` before submission.
- **The speech token is warmed during generation.** It is a network round-trip
  that does not depend on the answer, so it is fetched when the prompt goes out.
- **Eevee speaks phrase by phrase.** `speechChunker.ts` releases a phrase only
  once the text proves it is finished — a terminator followed by whitespace, so
  `3.5` and `trykaira.ai` stay whole — and each one is synthesised while Hermes
  writes the rest. The ElevenLabs `stream-input` socket is opened when the
  prompt goes out, so the handshake is not in the gap before the first word.
  A reply that arrives whole, with no deltas, still falls back to one-shot
  speech and the unused socket is discarded rather than closed empty.

Every phrase clears `validate_eevee_response` before it is heard, so the
owner-address policy holds sentence by sentence. The completed text is validated
again before it is persisted. The gate is weaker in one way than it was: Eevee
begins speaking its first sentence before its last one exists, so a violation in
a later sentence cuts speech off mid-answer instead of preventing it. Nothing
unvalidated is ever spoken or stored.

## UI commands

```bash
cd apps/desktop/ui
npm ci
npm run lint
npm run typecheck
npm test
npm run build
```

## Rust and Tauri commands

From the repository root:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
cargo tauri dev --manifest-path apps/desktop/Cargo.toml
cargo tauri build --manifest-path apps/desktop/Cargo.toml
```

Runtime data stays outside the repository in the app support directory. Secrets stay in environment variables or macOS Keychain.

## Hermes voice configuration

Eevee starts `hermes serve` on an authenticated loopback socket and seeds a dedicated Hermes system session with Eevee's complete identity, personality, and bounded Rust runtime context. The backend is process-restricted to live web research, a validated open-app/open-URL bridge, and read-only computer inspection; mutation-capable computer actions and voice approval requests fail closed. Typed and spoken turns use this same conversational engine.

ElevenLabs credentials remain in the macOS Keychain and never reach the WebView. Rust mints a fresh single-use token for each Scribe or TTS WebSocket. Transcription is pinned to `scribe_v2_realtime`; synthesis is pinned to voice `T720RsqorTx4ZZWohrNN` with `eleven_flash_v2_5`.

Press `Option-Space` from anywhere on macOS to reveal Eevee, focus the window, and begin a live voice session. Closing the window hides it without quitting, so the shortcut remains available while Eevee is running.

Microphone audio is captured as mono PCM16, resampled to 16 kHz, and sent in 200 ms chunks. Scribe uses VAD with a 1.5 second silence threshold, 0.4 sensitivity, and 100 ms minimum speech and silence durations. Only an immutable `committed_transcript` can start a Hermes turn. Partial transcripts support barge-in but never invoke the agent. New speech interrupts Hermes, cancels queued TTS audio, and invalidates the prior turn before the committed request is submitted. Hermes final text is persisted through Rust, then streamed as 24 kHz PCM from ElevenLabs; completion fires only after the final audio buffer drains.
