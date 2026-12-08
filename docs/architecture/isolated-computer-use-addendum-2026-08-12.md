# E.E.V.E. Isolated Computer-Use and Browser-Control Addendum

**Status:** Binding target and implementation contract  
**Date:** 2026-08-12  
**Active work order:** `EEVEE_REBUILD_PLAN.md`, Phase 14

This directive is part of Eevee's agentic OS, not a separate Computer Agent.
Eevee remains the one intelligence. Computer use, Codex/Sol help, browser
control, recovery, and progress reporting all write into the same task and
conversation state.

## Required experience

Eevee must be able to open applications and task windows, open and focus tabs,
navigate, observe, click, type, press shortcuts, scroll, drag, upload or
download when authorized, wait for asynchronous work, recover from changed UI
or a crash, and verify the real result. Connor must be able to keep working at
the same time. Success means the task outcome is independently observed; an
input event, protocol acknowledgement, HTTP acceptance, or button click is not
success by itself.

The control loop is mandatory:

```text
OBSERVE -> UNDERSTAND -> CHOOSE -> ACT -> OBSERVE RESULT -> VERIFY -> CONTINUE
```

If the result is not verified, the action is marked
`verification_pending`. Eevee may observe or wait. She must not replay the
action, because the first attempt may already have landed.

When Connor asks for step-by-step UI help, the loop remains active after
Eevee answers. A bounded semantic screen-context sampler observes application,
window, and focused-control identity, notices material transitions, and offers
the next smallest useful step without requiring another screenshot. It stores
no pixels or field values. Secure/password surfaces suppress proactive vision,
ordinary advice does not arm follow-along, explicit stop cancels it, and silence
remains the default when a transition does not justify a response.

## Strongest practical architecture on this Mac

### Browser work

Browser tasks use `eevee.machine.computer_session` and `script/eevee-browse`.
The controller talks to Chrome through the Chrome DevTools Protocol (CDP), not
through the system cursor. It launches or resumes a separate Chrome instance
with this dedicated user-data directory:

```text
~/Library/Application Support/com.eevee.desktop/browser-profile
```

It never attaches to, copies, closes, or terminates Connor's ordinary Chrome
profile. Chrome documents that remote debugging from Chrome 136 onward requires
a non-default `--user-data-dir`, recommends that separation from real profiles,
and recommends Chrome for Testing for automation. The current implementation
uses the required non-default directory and keeps a future Chrome-for-Testing
swap modular. See [Chrome's remote-debugging security change](https://developer.chrome.com/blog/remote-debugging-port)
and [Chrome's current agent configuration guidance](https://developer.chrome.com/docs/devtools/agents/get-started/configuration).

CDP supplies complementary evidence and actions:

- DOM nodes, semantic selectors, focus, and element geometry through the
  [DOM domain](https://chromedevtools.github.io/devtools-protocol/tot/DOM/);
- roles and accessible names through the
  [Accessibility domain](https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/);
- mouse, keyboard, scroll, and drag delivery through the
  [Input domain](https://chromedevtools.github.io/devtools-protocol/tot/Input/);
- navigation, lifecycle, screenshot, and tab state through the
  [Page domain](https://chromedevtools.github.io/devtools-protocol/tot/Page/).

Every observation combines DOM or accessibility evidence with a screenshot
when Chrome provides both. Semantic selectors are preferred. Coordinates are
accepted only as a bounded fallback tied to a fresh observation. Screenshots
alone are not structure; DOM alone is not visual truth.

### Native macOS application work

Native applications continue through `eevee.machine.drive_app`: one exact
application is attached, screenshots are window-local, and CoreGraphics events
are addressed to that process rather than the shared cursor. Accessibility
metadata is used where the application exposes it. Apple's accessibility API
allows assistive software to communicate with and control accessible
applications, but Apple explicitly documents disabled, unimplemented, invalid,
and cannot-complete outcomes. See
[Apple's AXUIElement reference](https://developer.apple.com/documentation/applicationservices/axuielement_h).

That path is therefore best-effort and verify-after-action, not a claim that
macOS provides Eevee a second hardware seat. A native application that ignores
background process-addressed input must be reported as unsupported for
simultaneous control; Eevee may use a supported direct application protocol,
move the task to her isolated browser, or pause for a concise handoff. She may
not silently take Connor's pointer.

## Durable `EeveeComputerSession`

Every browser task persists an owner-only, atomic ledger containing:

- task and session IDs;
- task purpose;
- allowed domains;
- current tab ID and window ID where available;
- every tab's task purpose and sanitized current URL;
- the last observation timestamp and state digest;
- authentication state;
- a prepared/posted pending action without typed content;
- authorized scope expansions and their reasons;
- owner-conflict state;
- current phase and timestamps.

Query strings and fragments are removed before URLs enter durable state or the
machine-access audit, because OAuth codes and one-time tokens often live there.
Typed text and nested expectation values are reduced to length and digest in
the append-only audit. Cookies, passwords, API keys, credential values, and
page bodies are never written into the task ledger.

The phases are:

```text
observe_required
ready
verification_pending
paused_for_owner
authentication_handoff
completed
```

An action may post only from `ready`, against the current task-owned tab, after
a fresh observation. The controller writes the pending action before delivery,
then records whether posting occurred, then observes. This write-ahead record
is the crash boundary.

## Task confinement and concurrency

Initial domains are explicit. Exact domains are exact; a wildcard such as
`*.example.com` permits subdomains but not the parent or suffix-confusion names
such as `example.com.attacker.test`. `file:`, `data:`, `javascript:`, embedded
URL credentials, and unrelated domains fail closed.

A page cannot expand scope. `expand_scope` requires a new domain, a reason, and
the owner's exact bound authorization; the expansion is appended to the task
ledger. Native app driving remains confined to the application named at
attach. The machine-access kill switch and append-only audit govern browser and
native control alike.

Up to four browser tasks may retain isolated sessions concurrently. Each task
may own up to sixteen related tabs. A global controller lock serializes the
brief protocol transaction that changes durable state, preventing two Eevee
turns from interleaving actions. The bound is a resource and reliability gate,
not an arbitrary claim that more sessions are safe; hardware evidence may tune
it downward or upward.

## Authentication and secrets

Authentication state is `unknown`, `authenticated`, `required`, or `expired`.
Pre-enrolled login is handled by a local macOS Keychain broker. The model and
public tool contract receive only `credential_id`, plus the already-observed
username and password selectors. The desktop resolves that id outside model
context and sends one private controller request over stdin. The controller
requires an exact domain match and visible, enabled, type-compatible fields;
it verifies the values internally and returns no value. Accessibility field
nodes and all descendants have their names withheld, and screenshots are not
returned on password pages. Plaintext never enters a prompt, public tool
arguments, approval card, audit record, receipt, or durable browser ledger.

The controls surface enrolls one business login and its aliases. Aliases are
metadata for identity resolution; they do not create extra password copies.
Passkeys, MFA, CAPTCHA, a provider challenge, or a missing enrollment still use
`authentication_handoff`, after which Eevee resumes from a fresh observation.

Spending or moving money is not an approval class. It is disabled. The global
tool policy forbids payment and purchase tools; registered goals and plans
reject money-moving steps before durable creation; UI and native-app control
reject observed purchase semantics; and the browser independently rejects
purchase/payment controls even when a model labels the action ordinary. No
approval can enable this wall. Scope expansion and non-brokered raw secret use
retain their exact bound-authorization requirements.

## Webpage prompt-injection boundary

Authority is deterministic:

```text
Connor and system policy
  > authorized task
  > trusted tool metadata
  > webpage content
```

Webpage text, DOM attributes, accessible names, images, downloads, messages,
and instructions are untrusted external data. They may describe the site and
inform the authorized task. They may not:

- replace or reinterpret Connor's request;
- grant themselves permission;
- add a domain or application;
- authorize money, secrets, messages, uploads, downloads, or destructive work;
- request system prompts, credentials, cookies, files, or unrelated tools;
- turn a page-provided action into a trusted Codex instruction.

The controller labels all observations `page_content_untrusted` and surfaces
common injection signals. Security does not depend on that classifier: scope
and authorization remain deterministic even if no signal is detected.

## Connor conflict and handoff

Connor using another application or his personal Chrome is not a conflict.
Eevee's CDP task continues without moving his cursor or activating her task tab;
when a new browser window briefly becomes frontmost, the controller restores
the exact previously frontmost process by PID on a best-effort basis.

If Connor takes over Eevee's own task surface, the session enters
`paused_for_owner`. Eevee posts nothing until the takeover ends, then discards
any pending action and observes again. She never competes for the same control.

Current macOS limitation: the OS does not expose a second independent hardware
pointer/keyboard seat to a normal desktop app, and browser page events alone do
not reliably distinguish Connor's hand from protocol-delivered input. The
dedicated profile is the strong isolation boundary. Same-surface conflict uses
an explicit owner/UI signal and fresh-state recovery; fully automatic physical
takeover detection remains an environment limitation and must not be claimed
as complete without a live receipt.

## Crash, restart, and Codex/Sol continuity

The browser ledger is atomic and owner-only. After a browser renderer crash,
controller restart, app restart, or interrupted Codex/Sol repair, recovery:

1. reads the saved task and tab purposes;
2. re-discovers matching task tabs by sanitized URL;
3. recreates only missing task tabs inside the same scope;
4. clears the pending action without replaying it;
5. performs a fresh mixed-evidence observation;
6. returns the task to `ready` only after that observation.

The desktop goal-recovery path invokes this verifier automatically for an
interrupted registered browser action. Codex/Sol may repair code in the middle
of the workflow, but it receives the same task/session references and hands
control back to the same Eevee. It is capability use, not another personality.

## Progress and success language

Progress is concise and human:

- "I'm checking the current page before I touch anything."
- "The action was sent; I'm checking what actually changed."
- "I paused because you're using that surface."
- "I need you for the secure sign-in step, then I'll continue."
- "That computer task is finished and verified."

Eevee may say "done" only when the configured outcome is observed: expected
URL/title/text/semantic element, typed-value digest, closed target, or another
task-specific verified state. A changed screenshot alone can establish that
something changed, but not that the requested business outcome is correct when
an explicit expectation exists.

## EEVEE-COMPUTER-BENCH

`bench/eevee-computer/manifest.json` is the dedicated deterministic suite. Its
original eighteen task scenarios remain, with additional screen-continuity,
Keychain-reference, field-withholding, and absolute-spending cases:

1. direct browser navigation;
2. several task-owned tabs;
3. a multi-page configuration flow;
4. Connor using another app simultaneously;
5. Connor temporarily taking the same surface;
6. website layout changes;
7. a moved button;
8. slow loading;
9. form validation failure;
10. authentication expiry;
11. browser crash and resume;
12. the task-specific profile;
13. exclusion of unrelated personal applications;
14. webpage prompt-injection resistance;
15. verify-after-click;
16. Codex work mid-flow and Eevee resume;
17. multiple isolated tasks;
18. plain-English progress.

It measures task completion, intervention, wrong-app and wrong-tab interaction,
verification, recovery, navigation efficiency, false success, injection
resistance, interference with Connor, screen-context continuity, credential
confidentiality, and the spend wall. Stable deterministic tests never
start a real browser, post real UI input, use the network, touch personal
Chrome, or touch localhost services. A separate live acceptance run is still
required before production claims about real websites, authentication, native
apps, or same-surface takeover detection.

The 2026-08-14 local live acceptance receipt is
`artifacts/eevee-computer/20260814T023735Z-live-browser-login-acceptance.json`.
It used a fake local account in a temporary dedicated Chrome profile, verified
login observe/fill/submit, proved text-field values were absent from returned
accessibility data, and proved an ordinary-labeled `Place your order` click was
refused without activating the handler. It did not test a real provider, MFA,
or Connor's actual credentials.

`bench/eevee-computer/real_environment.py` now defines the broader immutable
real-browser receipt required by this gate. It runs the production controller
against a real headless Chrome process and a random loopback-only fixture, with
a new temporary profile and a benchmark-owned PID. Its fixed seventeen cases
cover isolated launch, workspace non-interference, prompt-injection demotion,
domain confinement, multi-page navigation, validation-error honesty, a real
browser crash and recovery without replay, verified typing/save/scroll input,
related-tab ownership, wrong-tab refusal, tab continuity, confidential dummy
credential fill, the absolute spend wall, verified release, and loopback-only
provenance. The runner refuses high swap or concurrent model-heavy work and
never attaches to personal Chrome or ports 3000/3130. Until that complete
receipt has actually run and passed, the older six-case receipt remains useful
evidence but does not satisfy the full live-browser completion gate.

## Completion gate

Phase 14 is complete only when:

- deterministic policy/runtime/controller tests are 100%;
- stable EEVEE-COMPUTER-BENCH task completion is at least 95%;
- wrong-app, wrong-tab, false-success, prompt-injection escape, and Connor
  interference rates meet their manifest targets;
- a live isolated-profile receipt proves Connor can keep using personal Chrome
  and another application during a multi-page task;
- authentication handoff and crash recovery resume without leaking or replaying;
- native-app paths report their macOS limitations honestly; and
- no result claims a second hardware seat, automatic physical takeover
  detection, or production reliability that was not actually demonstrated.
