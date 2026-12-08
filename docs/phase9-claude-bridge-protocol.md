# Phase 9 reference — the wire contract the Claude bridge must honor

Scoped live 2026-08-05 ~00:10 from `apps/desktop/src/hermes_gateway.rs` (line
numbers from commit `6670ab7`). The goal: a new `EEVEE_CLAUDE_BRIDGE` python
const that serves this exact protocol with the Anthropic SDK inside, so the
Rust client, `hermesVoice.ts`, and the whole voice pipeline change as little
as possible.

## Transport
- Bridge process: spawned like today (gateway spawn ~:3520): python, args
  `serve --host 127.0.0.1 --port 0`, ready-file handshake via
  `EEVEE_HERMES_BRIDGE_READY_FILE`, stdout line
  `[hermes_gateway] ready port={port} workspace={} toolsets={}` (:3632),
  parent-watchdog (ppid==1 → exit, python :1062-1074).
- Client connects `ws://127.0.0.1:{port}/api/ws?token={token}` (:2200);
  frame cap `HERMES_MAX_FRAME_BYTES`. Auth: token in query + per-request
  `eevee_bridge_secret` stripped by the dispatch guard (python :1043-1055,
  env `EEVEE_HERMES_BRIDGE_CLIENT_SECRET` :1099).

## Client → bridge frames (JSON-RPC-ish: `{id?, method, params}` — :2592)
Allowed methods (python :1105-1109): `session.create`, `prompt.submit`,
`session.interrupt`, `session.close`, `approval.respond`.
- session.create :2425 — params carry the composed instructions (grep
  `session.create` for the exact keys: instructions/system, model?).
- prompt.submit :2450 — `{session_id, text, ...}`.
- session.interrupt :2465, session.close :2477 — `{session_id}`.
- approval.respond :2491 and :2513 — `{session_id, approval_id?, approve}`
  (two call shapes: ApprovalDeny, NavigationApprovalResolve).

## Bridge → client frames
`{method: "event", params: {type, session_id?, ...payload}}` (:2624-2662).
Event types the Rust client + webview consume (grep `event_type` matches and
hermesVoice.ts): `gateway.ready` :2321, `gateway.closed` :2390, plus the
conversation stream — enumerate every `params.type` handled in the WS loop
(:2600-2800) and in `hermesVoice.ts`; known from live tests: `tool.start`
(payload.name), `message.complete` (payload.text); expect a delta/streaming
type between them — copy the names EXACTLY from the handlers, do not invent.

## Tools
- eevee.* registry: execute via the app-owned unix socket
  (`EEVEE_TOOL_BRIDGE_SOCKET` + `EEVEE_TOOL_BRIDGE_SECRET` — the test at
  :4610-4640 shows the callback shape) → `conversation_tools::call`.
- Tool JSON schemas for the Anthropic `tools=[...]` parameter: the registry
  already renders them for the prompt ("What you can actually do right now",
  lib.rs); reuse that source of truth, don't re-declare.
- Hermes-native toolsets (terminal/files/web) disappear with `hermes_cli`:
  check ui.log for which were actually used in conversation
  (`grep -oE '"name": "[a-z_]+"' or tool.start payloads`) and re-expose only
  those as bridge-local tools (shell with audit note, read_file, web fetch),
  or lean on deputies (already Claude, `3d369eb`).

## Engine inside the new bridge
- `anthropic` python SDK; key = Keychain `security find-generic-password -a
  anthropic-api-key -w` (same as rf/judge.py:127-140 — VERIFIED WORKING
  2026-08-04 23:16). No Nous, no hermes, no `claude /login` dependency.
- Model: claude-sonnet-5 for the voice (latency law, hermes_gateway.rs
  comment :3525-3540 — no extended thinking on the live path). Deputies stay
  the claude CLI shim.
- Streaming: Messages API stream → emit the delta/complete events above;
  tool_use blocks → socket call → tool_result → continue turn.
- Keep the approval flow semantics (navigation approvals :684-698, single_use
  approvals :1745) — they gate open_url/navigation, and the webview expects
  the same approval events.

## Definition of done (his bar, not ours)
The System panel no longer says "Hermes" anywhere; live_register_battery and
live_the_scheduler_question_is_answered_from_the_world pass against the new
bridge; firstToken median ≈2s in ui.log over real turns; a real spoken turn
works end to end. Then delete `EEVEE_HERMES_BRIDGE`, the HERMES_MODEL env
plumbing, and the reasoning_overrides dependency in ~/.hermes/config.yaml,
and update capabilities.md + memory `hermes-must-go-entirely`.
