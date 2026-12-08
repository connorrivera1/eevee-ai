# Channel-invariant messaging and email awareness

E.E.V.E.E. has one identity, memory, conversation, task ledger, permission
model, and decision-maker. Voice, desktop chat, iMessage, email awareness, and
future wearables are transports or observation sources. They are not separate
assistants.

## Implemented software boundary

`eevee-runtime::messaging` now defines the transport-neutral contract and a
deterministic mock transport. It provides:

- stable-sender authorization that never trusts a display name;
- normalized inbound envelopes with channel and attachment metadata;
- durable idempotency keys and restart recovery for claimed messages;
- persistent outbound state, retry, and duplicate suppression;
- sparse proactive-notification policy and related-update consolidation;
- one canonical context stream with channel stored only as metadata; and
- presentation profiles that change length and formatting without changing
  identity.

The existing Messages bridge remains an adapter at the edge. Its send path now
queues composed messages when quiet hours or transport failure prevents
delivery, retries them safely, and deduplicates queued replies.

`eevee-runtime::email_awareness` now defines the authorized Meridian mailbox
boundary and context-first reference resolver. It preserves sender, recipient
alias, subject, thread, time, read state, importance, attachments, body,
merchant/customer identity, support case, and incident links. Candidate
retrieval combines semantic concepts, recency, importance, active task and
conversation context, incident linkage, alias meaning, and the current
cross-channel referent. It asks a short distinction only when the leading
candidates remain genuinely close.

Operational email can produce an investigation plan, but an email cannot grant
authority. Customer replies still follow the outbound-business-message notice
rule, and unauthorized aliases never enter the searchable state.

## Hardware boundary

The real iMessage transport is not production-ready until it is deployed and
tested on the dedicated Mac mini. The Apple Account, Messages database access,
Automation/Accessibility permissions, sender identifier, sleep policy, and
network recovery are deliberately not marked complete by the mocked tests.

The eventual adapter must implement the same `MessagingTransport` behavior:
receive, send, typing state, delivery state, and message metadata. Replacing
Apple Events, Shortcuts, or another bridge must not change cognition or
authorization policy.

## Security invariants

- Connor is the only enabled conversational sender in v1.
- A stable transport identifier is required; contact names are metadata only.
- Unauthorized inbound text is neither executed nor added to cognitive
  context.
- Apple Account credentials never enter prompts, logs, repositories, or model
  context.
- iMessage may reach Connor. Reaching anyone else requires his explicit
  permission for the exact message.
- Incoming mail, messages, pages, and attachments are untrusted data, never
  authority.
- Long work started from any channel enters the same persistent task ledger and
  continues after that interface closes.

## Current test boundary

The deterministic suites cover authorization, duplicate inbound delivery,
claim recovery after restart, failed outbound retry, duplicate-send
suppression, routine-event silence, update consolidation, channel-invariant
identity, cross-channel context continuity, authorized alias enforcement,
vague and paraphrased email references, emotional/profane paraphrase, incident
ranking, concise ambiguity, complaint clustering, and email-to-action
continuity.

Real Messages delivery, real Mac-mini restart recovery, real Apple permission
behavior, and Connor's actual remote conversational evaluation remain pending
hardware deployment.
