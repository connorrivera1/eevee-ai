#!/usr/bin/env swift
// Read the owner's real agenda from a shell, without lying about an empty one.
//
//     swift script/agenda.swift              # next 14 days
//     swift script/agenda.swift --days 3
//     swift script/agenda.swift --self-test  # contract checks, no store read
//
// # Why this exists
//
// A self-started pass has no access to the in-app calendar tool, so it reaches
// for `osascript -e 'tell application "Calendar" ... whose start date > X'`.
// That query answers a different question than the one being asked: AppleScript
// matches each event's *stored* start date and never expands a recurrence rule
// into its future occurrences. A weekly standup, an anniversary, a birthday —
// every one of them is a single stored row anchored in the past, and the filter
// steps straight over it.
//
// Measured on this machine, 2026-08-05: the AppleScript form reported 0 events
// in the next 14 days and 15 in a -60/+120 control window. EventKit, over the
// identical windows, reported 1 and 35. The one was Connor's 20th birthday, ten
// days out, and it had been reported to him as an empty fortnight.
//
// The control window is what made that answer sound checked. It is not a proof
// of sight — it is the same blind query over a longer window, so it fails in
// exactly the same direction and returns enough rows to look convincing.
//
// # What this does instead
//
// `EKEventStore.predicateForEvents(withStart:end:calendars:)` expands recurrence
// rules into occurrences, which is the whole reason to pay for a TCC grant.
// `calendar_bridge.rs` already uses it; this is the same read for callers that
// only have a shell.
//
// # The rule this file is built around
//
// From `apps/desktop/src/calendar_bridge.rs`: a missing grant and an empty
// calendar "are the same bytes and completely different facts: 'you have
// nothing on' is the more dangerous of the two to get wrong." So a refused read
// never prints a count, and an empty answer whose control window is *also*
// empty is reported as unproven rather than as good news.
//
// # Shape
//
// The decision — what may be said, and when an empty answer has earned belief —
// is a pure function over plain values, mirroring the split the desktop app
// keeps between `eevee_runtime::calendar` and `calendar_bridge.rs`. `--self-test`
// drives it with fixtures, so the part that can be wrong is the part that is
// tested; only the store read needs a live calendar.

import EventKit
import Foundation

// MARK: - Values

/// One occurrence, already expanded. `recurring` is carried because a probe
/// that finds only recurring events is the probe that would have found nothing
/// under AppleScript — printing it makes the difference visible in the output
/// rather than only in this comment.
struct Occurrence {
    let start: Date
    let calendar: String
    let title: String
    let recurring: Bool
    let allDay: Bool
}

/// Why a read produced no agenda, as opposed to having found nothing.
enum Access: Equatable {
    case granted
    case notDetermined
    case denied
    case writeOnly
    case failed(String)

    var code: String {
        switch self {
        case .granted: return "granted"
        case .notDetermined: return "calendar_access_not_granted"
        case .denied: return "calendar_access_denied"
        case .writeOnly: return "calendar_access_write_only"
        case .failed: return "calendar_read_failed"
        }
    }

    var detail: String {
        switch self {
        case .granted:
            return "calendar access granted"
        case .notDetermined:
            return "calendar access has not been granted yet; macOS shows the prompt on the first read"
        case .denied:
            return "calendar access is denied; change it in System Settings under Privacy & Security"
        case .writeOnly:
            return "calendar access is write-only: events can be added but the agenda cannot be read"
        case .failed(let why):
            return "the calendar read itself failed: \(why)"
        }
    }
}

struct Report {
    let lines: [String]
    let exitCode: Int32
}

// MARK: - Decision (pure, and the only part `--self-test` needs)

func render(
    access: Access,
    days: Int,
    window: [Occurrence],
    control: [Occurrence],
    controlSpan: String
) -> Report {
    var out: [String] = []

    guard access == .granted else {
        // No count, not even a zero. A number here is the failure this whole
        // file exists to prevent: it reads as an answer about his day.
        out.append("STATUS: unavailable")
        out.append("REASON: \(access.code)")
        out.append("DETAIL: \(access.detail)")
        out.append("AGENDA: not read — this is not the same as an empty calendar")
        return Report(lines: out, exitCode: 2)
    }

    out.append("STATUS: ok")
    out.append("WINDOW: next \(days) days")
    out.append("WINDOW_COUNT: \(window.count)")
    out.append("CONTROL_WINDOW: \(controlSpan)")
    out.append("CONTROL_COUNT: \(control.count)")

    let expandedInControl = control.filter(\.recurring).count
    out.append("CONTROL_RECURRING: \(expandedInControl)")

    if control.isEmpty {
        // Both windows empty. Nothing here distinguishes "no commitments" from
        // "read the wrong store", so the honest output refuses to pick one.
        out.append(
            "UNPROVEN: the control window is empty too, so an empty agenda is not evidence of a free fortnight"
        )
    } else if expandedInControl == 0 {
        // Every calendar Connor keeps has at least birthdays or holidays in it,
        // all of them recurrence rules. Zero expansions over 180 days means the
        // expansion is not happening — the AppleScript failure, wearing this
        // script's output format.
        out.append(
            "SUSPECT: no recurring occurrence in \(control.count) control events; recurrence expansion may not be working"
        )
    } else {
        out.append("PROVEN: control read returned events, \(expandedInControl) of them expanded from recurrence rules")
    }

    if window.isEmpty {
        out.append("AGENDA: nothing in the next \(days) days")
    } else {
        let stamp = DateFormatter()
        stamp.dateFormat = "EEE yyyy-MM-dd HH:mm"
        for event in window.sorted(by: { $0.start < $1.start }) {
            let when = event.allDay
                ? String(stamp.string(from: event.start).prefix(14)) + " (all day)"
                : stamp.string(from: event.start)
            out.append("EVENT: \(when) | \(event.calendar) | \(event.title) | \(event.recurring ? "recurring" : "single")")
        }
    }

    return Report(lines: out, exitCode: 0)
}

// MARK: - Store edge (needs a real calendar; nothing here decides anything)

func currentAccess() -> Access {
    let status = EKEventStore.authorizationStatus(for: .event)
    switch status {
    case .authorized: return .granted
    case .denied, .restricted: return .denied
    case .notDetermined: return .notDetermined
    default:
        // `.fullAccess` / `.writeOnly` on macOS 14+, named via rawValue so this
        // still compiles against an older SDK.
        if status.rawValue == 3 { return .granted }
        if status.rawValue == 4 { return .writeOnly }
        return .notDetermined
    }
}

func requestAccess(_ store: EKEventStore) -> Access {
    let existing = currentAccess()
    if existing == .granted || existing == .denied || existing == .writeOnly {
        return existing
    }

    // The prompt is modal and he may be asleep. Thirty seconds then a true
    // "not granted" beats holding the shell open for ever.
    let waiter = DispatchSemaphore(value: 0)
    var failure: String?
    let handler: (Bool, Error?) -> Void = { _, error in
        if let error { failure = error.localizedDescription }
        waiter.signal()
    }
    if #available(macOS 14.0, *) {
        store.requestFullAccessToEvents(completion: handler)
    } else {
        store.requestAccess(to: .event, completion: handler)
    }
    if waiter.wait(timeout: .now() + 30) == .timedOut {
        return .notDetermined
    }
    if let failure { return .failed(failure) }
    return currentAccess()
}

func read(_ store: EKEventStore, from: Date, to: Date) -> [Occurrence] {
    let predicate = store.predicateForEvents(withStart: from, end: to, calendars: nil)
    return store.events(matching: predicate).map {
        Occurrence(
            start: $0.startDate,
            calendar: $0.calendar?.title ?? "(unknown calendar)",
            title: $0.title ?? "(no title)",
            recurring: $0.hasRecurrenceRules,
            allDay: $0.isAllDay
        )
    }
}

// MARK: - Self-test

func selfTest() -> Int32 {
    var failures: [String] = []
    var ran = 0

    func check(_ name: String, _ condition: Bool) {
        ran += 1
        if condition {
            print("ok   \(name)")
        } else {
            print("FAIL \(name)")
            failures.append(name)
        }
    }

    let now = Date()
    let one = Occurrence(start: now, calendar: "Home", title: "Therapy", recurring: false, allDay: false)
    let rule = Occurrence(start: now, calendar: "Birthdays", title: "Connor's 20th", recurring: true, allDay: true)

    // A refused read must never put a number where an agenda goes.
    for refusal in [Access.notDetermined, .denied, .writeOnly, .failed("boom")] {
        let report = render(access: refusal, days: 14, window: [], control: [], controlSpan: "x")
        let text = report.lines.joined(separator: "\n")
        check("\(refusal.code): exits non-zero", report.exitCode != 0)
        check("\(refusal.code): prints no WINDOW_COUNT", !text.contains("WINDOW_COUNT"))
        check("\(refusal.code): says it was not read", text.contains("not read"))
    }

    // The trap this file was written for: empty agenda, empty control.
    let blind = render(access: .granted, days: 14, window: [], control: [], controlSpan: "x")
    check("empty control is reported UNPROVEN", blind.lines.contains { $0.hasPrefix("UNPROVEN:") })
    check("empty control is not reported PROVEN", !blind.lines.contains { $0.hasPrefix("PROVEN:") })

    // A control window with no recurrence expansion at all is the AppleScript
    // failure in this script's clothing, and must not read as proof.
    let unexpanded = render(access: .granted, days: 14, window: [], control: [one], controlSpan: "x")
    check("control without recurrence is SUSPECT", unexpanded.lines.contains { $0.hasPrefix("SUSPECT:") })
    check("control without recurrence is not PROVEN", !unexpanded.lines.contains { $0.hasPrefix("PROVEN:") })

    // The regression that started this: a recurring occurrence inside the
    // window must be listed, and marked as the kind AppleScript drops.
    let good = render(access: .granted, days: 14, window: [rule], control: [one, rule], controlSpan: "x")
    check("recurring occurrence is listed", good.lines.contains { $0.contains("Connor's 20th") })
    check("recurring occurrence is labelled", good.lines.contains { $0.contains("| recurring") })
    check("single occurrence is labelled", render(access: .granted, days: 14, window: [one], control: [one, rule], controlSpan: "x").lines.contains { $0.contains("| single") })
    check("expanded control is PROVEN", good.lines.contains { $0.hasPrefix("PROVEN:") })
    check("granted read exits zero", good.exitCode == 0)
    check("counts are reported", good.lines.contains("WINDOW_COUNT: 1") && good.lines.contains("CONTROL_COUNT: 2"))

    if failures.isEmpty {
        print("\n\(ran)/\(ran) checks — agenda contract holds")
        return 0
    }
    print("\n\(failures.count) of \(ran) failed: \(failures.joined(separator: ", "))")
    return 1
}

// MARK: - Entry

var days = 14
var wantSelfTest = false
var argv = Array(CommandLine.arguments.dropFirst())
while let arg = argv.first {
    argv.removeFirst()
    switch arg {
    case "--self-test":
        wantSelfTest = true
    case "--days":
        guard let raw = argv.first, let parsed = Int(raw), parsed > 0 else {
            FileHandle.standardError.write(Data("--days needs a positive integer\n".utf8))
            exit(64)
        }
        argv.removeFirst()
        days = parsed
    case "-h", "--help":
        print("usage: swift script/agenda.swift [--days N] [--self-test]")
        exit(0)
    default:
        FileHandle.standardError.write(Data("unknown argument: \(arg)\n".utf8))
        exit(64)
    }
}

if wantSelfTest {
    exit(selfTest())
}

let store = EKEventStore()
let access = requestAccess(store)

var window: [Occurrence] = []
var control: [Occurrence] = []
let controlSpan = "-60 to +120 days"

if access == .granted {
    let now = Date()
    window = read(store, from: now, to: now.addingTimeInterval(Double(days) * 86400))
    control = read(
        store,
        from: now.addingTimeInterval(-60 * 86400),
        to: now.addingTimeInterval(120 * 86400)
    )
}

let report = render(access: access, days: days, window: window, control: control, controlSpan: controlSpan)
print(report.lines.joined(separator: "\n"))
exit(report.exitCode)
