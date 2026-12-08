# Driving one application — scoped computer use

`eevee.machine.drive_app` lets Eevee operate a single macOS application on the
owner's behalf: attach to it, screenshot its window, and click, type, scroll,
and drag inside it. It exists alongside `eevee.machine.ui_action`, and the two
differ in exactly one respect that is worth stating plainly, because that one
difference is the whole reason this tool was built.

## Two ways to deliver an input event

`ui_action` posts CoreGraphics events to `CGEventTapLocation::HIDEventTap` — the
same stream the owner's own mouse and keyboard feed. An event there goes wherever
the system cursor is, moves that cursor, and is received by whatever application
happens to be frontmost. That is powerful and completely general, and it is why
`ui_control.rs` spends most of its length proving the target is frontmost and
re-proving it in the instant before it posts: with a system-wide event, the
frontmost check *is* the proof that the click landed where Eevee intended. It is
also why using it takes the owner's mouse away from him while she works.

`drive_app` posts with `CGEvent::post_to_pid`, which delivers the event to one
process's own event queue. Nothing about the system cursor changes — it does not
move, and the owner can keep using his machine while she drives. And the
addressing is itself the safety property that the frontmost dance stands in for
on the other path: an event built for Safari's pid is received by Safari and by
nothing else, whatever is frontmost and wherever the real pointer is.

## The invariant this widens, and what replaces it

The frontmost-only rule in `ui_control.rs` is a genuine safety invariant: it is
how that module proves a click cannot be misdelivered. `drive_app` deliberately
does not hold it — driving an app the owner is not looking at is a normal thing
to ask for — so it must carry its own proof that an event cannot go astray. It
does, and the proof is stronger rather than weaker:

- **Process addressing.** Every event names the attached pid. macOS routes it to
  that process; it is structurally incapable of reaching another app, so there is
  no misdelivery for a frontmost check to guard against.
- **A named session, not an open grant.** An attach names one application and
  resolves it to a concrete window id and pid. Everything until the matching
  release is addressed to that one process. The session carries bounds —
  `DRIVE_MAX_ACTIONS_PER_SESSION`, `DRIVE_SESSION_MAX_SECONDS`, and a per-event
  floor — so a long possession is a visible sequence of deliberate re-attaches,
  each its own audit row, rather than one unbounded lease.
- **Coordinates the model can actually mean.** Every coordinate is a point offset
  inside the driven window. The executor reads the window's current bounds from
  the window server immediately before each post — never bounds the model
  remembered — and the screenshot it returns is downscaled to the window's point
  dimensions, so one pixel in what the model sees is one point it can name.
- **Consequence classification, unchanged.** Money and secrets route through the
  same bound-approval path as `ui_action`: the explicit `safety` field is
  authoritative and obvious words or token shapes can only make a call stricter.
  See `eevee_runtime::app_drive::DriveRequest::confirmation_reason`.

## The tier, the switch, and the record

`drive_app` is a `eevee.machine.*` tool, so by the rule in
`tool_executors.rs` it is inside `is_machine_access`: the `EEVEE_MACHINE_ACCESS`
kill switch governs it, and every call lands in the append-only
`machine_access_log`. Turning machine access off stops it mid-errand like
everything else in the tier. Quiet hours do not gate it — quiet hours are a rule
about her voice, not her hands (`initiative.rs`) — but the overlays dim at night
with the rest of the UI.

Deputies cannot reach it: the worker shim hands out an empty MCP config and no
tool-bridge socket, so a Seatbelt-confined worktree agent has no path to post
events at the owner's live desktop. This is main-session only, by construction.

## What the owner sees

Driving is never silent. On attach, two always-on-top, click-through windows
raise in Eevee's livery blue (`#2E9BFF`): a full-screen edge hue with her own
gliding cursor and click ripples, and a pill reading "Eevee is using your
computer". The pill takes a click — `drive_emergency_stop` — that tears the
session down and lowers the overlays at once. The hue is the deliberate mirror
of the wash a computer-use agent draws while it works, in her colour instead.

## What a receipt does and does not prove

A drive event's receipt proves the event was delivered to the application. It
does not prove the application accepted it or that the intended result occurred —
the same honesty `ui_action` keeps. The screenshot returned by the next `look`
(or by the action itself) is how that is checked, and it enters Eevee's own
context as a real image block, so she reasons over what she caused rather than a
description of it. That image is other people's content — a page, a document —
and is marked untrusted exactly as `look_at_screen`'s reading is.
