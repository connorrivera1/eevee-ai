# Dedicated Mac mini iMessage deployment checklist

Status: **pending hardware deployment**. None of the physical-device items
below are complete merely because the transport mock and deterministic tests
pass.

## Account and machine

- [ ] Prepare the dedicated always-on Mac mini.
- [ ] Create or sign in to the dedicated E.E.V.E.E. Apple Account.
- [ ] Confirm Connor's personal Apple Account and unrelated iCloud data are not
  exposed to the E.E.V.E.E. account.
- [ ] Give the Messages identity a clear E.E.V.E.E. contact entry on Connor's
  devices.
- [ ] Disable automatic sleep that would make the runtime unreachable.
- [ ] Configure automatic login/startup only to the minimum degree required by
  the approved security model.

## Messages transport

- [ ] Enable iMessage and verify ordinary delivery using a non-emergency test
  conversation with Connor.
- [ ] Record Connor's strongest stable Messages identifier in the owner-only
  allowlist; do not use a display name as authority.
- [ ] Install the isolated Messages bridge service.
- [ ] Grant only the specific Full Disk Access, Apple Events, Automation, or
  Accessibility permissions the selected bridge actually requires.
- [ ] Verify inbound normalization, ordering, timestamps, attachments, and
  conversation identity.
- [ ] Verify outbound delivery state, retry, deduplication, and quiet-hour
  behavior.
- [ ] Verify an unauthorized sender cannot create a conversation turn or task.
- [ ] Verify messages to anyone other than Connor remain impossible without a
  separately represented exact permission.

## Runtime continuity

- [ ] Configure launch-at-login or the approved system service.
- [ ] Verify restart recovery with one claimed inbound message and one queued
  outbound message.
- [ ] Verify a duplicate database event produces neither a duplicate reply nor
  a duplicate business action.
- [ ] Verify a long task started over iMessage continues after Connor closes
  Messages and reports its result naturally later.
- [ ] Verify iMessage, voice, and desktop all read the same recent conversation,
  memory, referent, and task state.
- [ ] Verify remote wording remains E.E.V.E.E.'s normal personality with only
  medium-appropriate formatting changes.
- [ ] Verify internal task ids, provider names, model names, and orchestration
  jargon stay hidden unless Connor explicitly asks.

## Health and failure recovery

- [ ] Verify network loss preserves inbound claims, queued outbound messages,
  and tasks.
- [ ] Verify Messages logout, database denial, and Automation denial surface as
  local readiness faults without losing messages or spamming Connor.
- [ ] Verify transport health monitoring and a non-urgent readiness notice when
  the bridge becomes unavailable.
- [ ] Verify multiple related proactive updates consolidate into one useful
  message.
- [ ] Run EEVEE-MESSAGING-BENCH against the real Mac mini and Connor's actual
  devices before declaring the integration production-ready.

## Explicitly outside this checklist

- Never test any emergency workflow against a real emergency-service endpoint.
- Do not expose Apple Account credentials to E.E.V.E.E.'s prompts or model
  context.
- Do not mark this checklist complete from local mocks, HTTP success, process
  existence, or an AppleScript exit code alone; verify the visible end-to-end
  conversation and durable restart behavior.
