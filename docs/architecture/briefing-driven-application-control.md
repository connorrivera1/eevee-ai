# Briefing-driven application control

Eevee may present authorized supporting evidence while delivering a
briefing. The canonical path is deliberately narrow: a briefing selects the
strongest material read-only resource, creates a durable registered goal,
executes `eevee.briefing.present`, verifies the intended application state,
and records the result. Opening a resource is never treated as proof that the
resource is visible.

This feature builds on
[persistent goal execution](./persistent-goal-execution.md). Personality and
spoken presentation do not change tool, approval, verification, evidence, or
recovery state.

## Canonical briefing model

`monday-actions::briefing` owns the shared wire model:

- `Briefing` identifies the briefing, title, creation time, and one or more
  items.
- `BriefingItem` is a claim or recommendation and carries exactly one
  strongest `BriefingEvidence`.
- `BriefingEvidence` records its identifier, source, summary, capture time,
  direct/inferred/unverified basis, confidence, and optional supporting
  resource.
- `BriefingSupportingResource` identifies the application, resource and
  locator kinds, exact locator and scope, what the owner should notice,
  materiality, window-reuse preference, and whether the resource is read-only
  or consequential.

All identifiers and text are bounded and validated. Briefing and evidence
identifiers must be unique within a briefing. Materiality and confidence are
expressed as 0-10,000 basis points. A read-only resource cannot carry a
consequential action; a consequential resource must carry a registered tool
ID, exact typed input, scope, consequence, and idempotency key.

The runtime considers a supporting view material at 6,000 basis points or
above. It orders eligible views by materiality, avoids duplicate
application-and-locator pairs, and applies the selected display mode:

- `voice_only` opens no supporting applications.
- `guided` opens at most the single strongest material view.
- `workspace` opens at most four distinct material views.

An item without a resource, below the materiality threshold, outside the
display limit, or duplicating a selected view is explicitly skipped. Failure
of one item is recorded and does not prevent the rest of the briefing from
continuing.

## Owner settings

The versioned owner settings are:

- `show_supporting_apps_automatically`
- `ask_before_opening_apps`
- `briefing_display_mode`

The default is automatic read-only presentation enabled, no prompt before
opening, and `guided` display mode. Settings are part of the existing durable
runtime snapshot and updates are revision-bound so a stale UI cannot overwrite
newer state. Disabling automatic presentation or selecting `voice_only`
prevents the executor from opening applications even if a stale request
reaches it.

## Registered presentation contract

`monday-runtime::ToolRegistry` is authoritative for
`eevee.briefing.present` version `1.0.0`:

| Contract field | Value |
| --- | --- |
| Permission scope | `briefing:navigate_read_only` |
| Risk | read-only |
| Normal approval requirement | never |
| Idempotency | natural |
| Timeout | 30 seconds |
| Attempts | at most 2, with a material change required |
| Audit | metadata only |
| Verification | visible application state |
| Interruption | verify before resume |
| Availability | available on the desktop executor |

Its exact input is `BriefingPresentationRequest`: briefing, item, evidence,
resource and application identifiers; application name; resource and locator
kinds; locator; exact scope; owner notice; reuse preference; and a required
`read_only: true` flag. Unknown fields and non-read-only requests are rejected.

The output is a `BriefingNavigationReceipt` bound back to the same briefing,
item, evidence, resource, application, locator, and notice. It records
`visible` or `failed`, whether an existing window was demonstrably reused,
whether visibility was verified, the visible-state reference or sanitized
failure, any approval ID, and completion time.

The desktop executor currently supports:

- public HTTPS browser resources in an allowlisted browser;
- the exact YouTube Studio engagement/audience-retention URL for one canonical
  11-character video ID;
- authorized local source files, reports, charts, and project paths;
- Finder selection or directory views; and
- application log files opened in Console.

URLs with embedded credentials, non-public hosts, unsupported browsers, and
paths outside the authorized roots fail closed. The executor uses normal macOS
open/focus behavior so an existing application can be reused. Window reuse is
reported only when pre- and post-navigation window identity establishes it;
merely finding a running process is not enough.

## Approval boundaries

Read-only presentation normally runs automatically. If
`ask_before_opening_apps` is enabled, the runtime creates a canonical
single-use approval bound to:

- goal, item, and invocation identifiers;
- `eevee.briefing.present`;
- the complete typed presentation input and its digest;
- the exact resource scope and human-readable consequence; and
- the idempotency key
  `<briefing_id>:<item_id>:<resource_id>`.

Approval, rejection, expiry, or revocation is handled by the shared Kernel
approval system. Authorization for different parameters, a different
resource, or a later unrelated presentation does not match. An approved
presentation is consumed only by its exact verified or failed execution
receipt, and replays are rejected.

Consequential actions never pass through the read-only presentation tool.
They must name an available registered non-read-only tool whose schema accepts
the typed input and whose policy requires approval. The runtime then requests
an exact approval for that separate action. Opening a supporting view cannot
implicitly authorize publishing, sending, deleting, purchasing, changing
settings, or production mutation.

## Visibility verification and evidence

A launch request is successful only after direct application-state
verification:

- browser views require a frontmost supported browser, the exact expected URL
  (including required query values), and a nonempty compatible title;
- Finder views require the exact selected item or directory in the front
  window;
- Console and document views require the target file to be open and the
  relevant application window to be frontmost.

The registered verifier requires `status: visible`,
`visibility_verified: true`, an application identifier, and a nonempty visible
state reference. A failure cannot contain visible-state evidence, and a
visible result cannot contain a failure.

The runtime accepts a receipt only when it exactly matches a persisted pending
presentation. A verified receipt produces
`BriefingOpenedResourceEvidence`, associated with the briefing item and its
source evidence, and the registered goal also records its tool and verifier
evidence. Failed navigation remains a failed or blocked item; it is never
reported as visible.

## Persistence, retry, and recovery

Owner settings, pending exact presentations, pending approvals, navigation
receipts, and opened-resource evidence live inside the existing serialized
runtime state and SQLite snapshot. The feature does not introduce a parallel
database.

The registry permits retries only for:

- `briefing_navigation_failed`
- `briefing_navigation_rejected`
- `briefing_visibility_unverified`
- `tool_timeout`

The goal coordinator still requires a material context or action change before
another attempt and enforces the two-attempt limit. Timeouts are recorded as
timeouts with visibility unverified.

After interruption, recovery is verifier-only. Eevee checks whether the
exact resource is already visible and records that observation; it does not
reopen the resource as part of verification. An absent, stale, or unsafe view
therefore remains incomplete and must be retried with a valid material change
or escalated through normal goal recovery. Forged, tampered, duplicate, and
replayed receipts are rejected.

## Compatibility and current limits

The Tauri `present_briefing` command is the canonical vertical entry point. It
orchestrates the briefing, creates registered goals for selected resources,
executes through the registry, persists receipts and evidence, and returns an
item-by-item status plus the current mission-control snapshot. Existing project
status presentation remains a read-only UI compatibility surface while its
supporting-resource navigation migrates to the canonical command.

The model intentionally includes future locator and resource kinds, but the
desktop executor does not yet claim all of them:

- generic `application_view` navigation is unavailable without a stable deep
  link or file locator;
- native schemes are not yet executed as arbitrary deep links; current web
  navigation requires public HTTPS;
- Calendar, approval-queue, deployment, billing, service-status, arbitrary
  analytics-dashboard, and RankForge-job screens require a stable authorized
  locator plus a verifier before becoming available;
- the registered RankForge, live-web, and legacy Hermes navigation tools
  remain unavailable to the Phase 3 executor until their transports are fully
  migrated.

Unavailable integrations are skipped or blocked with their exact reason.
Eevee continues the spoken or visual briefing and provides the known
resource identifier or path without claiming that unsupported content is
visible.
