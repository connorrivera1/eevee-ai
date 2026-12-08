//! Reading what came in, and reading only.
//!
//! `eevee_runtime::inbox` owns every judgement — what outranks what, how much
//! is worth saying, what he has already been told. This module owns the two
//! reads that cannot live in a library, and it is arranged so that reading is
//! the only thing it can do.
//!
//! # Two channels, two different reasons for the route taken
//!
//! **Messages** is read straight out of its SQLite store, opened read-only. No
//! application is involved, so nothing appears on his screen and nothing is
//! marked read — the file is opened, queried and closed.
//!
//! **Mail** is asked over AppleScript, and *only when Mail is already running*.
//! `media_control` states the rule this follows: "next track must never be the
//! reason Spotify appears on his screen." Checking his email must never be the
//! reason Mail appears on his either. When it is shut, this says so and stops,
//! which is a worse answer than reading his mail and the correct one.
//!
//! # Nothing here writes
//!
//! No message is marked read, moved, flagged, deleted or replied to. Unread
//! state is how he decides what to deal with; an assistant that quietly
//! consumes it has taken a decision he never delegated. The SQLite handle is
//! opened with `SQLITE_OPEN_READ_ONLY` so this is enforced by the file
//! descriptor rather than by everyone remembering, and the AppleScript asks for
//! properties and never sets one.
//!
//! # Untrusted
//!
//! Every string that leaves this module was written by somebody else. It
//! crosses into the runtime as `InboxItem` fields and reaches the model marked,
//! the way an article does.

use eevee_runtime::inbox::{Channel, InboxItem, InboxRefusal, MAX_PREVIEW_CHARS, preview_of};
use std::path::PathBuf;
use std::process::Command;

/// The most rows either channel will hand back before triage.
///
/// Triage keeps five. This bounds what is *read* rather than what is said: a
/// week of a busy mailbox should not become a query that returns ten thousand
/// rows on its way to a list of three.
const MAX_ROWS_READ: usize = 200;

/// What separates one message from the next in the Mail script's output.
///
/// ASCII 30, RECORD SEPARATOR, and not a linefeed. A linefeed was the original
/// choice and it cannot work: the last field is a mail *body*, and bodies
/// contain newlines. One message became five rows, four of which failed to
/// parse and were dropped as malformed — so a working script would still have
/// under-reported the mailbox, and silently. This byte is one a mail body
/// cannot contain, because the script strips it out of the preview along with
/// the tabs and newlines before the preview is ever emitted.
const RECORD_SEPARATOR: char = '\u{1e}';

/// Where Messages keeps its store.
fn messages_database() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Messages/chat.db"))
}

/// Everything that arrived on Messages since `since_unix_ms`.
///
/// Opened read-only, and read-only is load-bearing twice over: it is his
/// message history, and `chat.db` is a live database another process is writing
/// to. A writable handle here would be a way to corrupt Messages.
pub(crate) fn recent_messages(since_unix_ms: i64) -> Result<Vec<InboxItem>, InboxRefusal> {
    let path = messages_database().ok_or(InboxRefusal::NotPermitted)?;
    if !path.exists() {
        return Err(InboxRefusal::NotPermitted);
    }
    let connection = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    // A refusal rather than an error: on a Mac without Full Disk Access this is
    // exactly what failure looks like, and "I'm not allowed to see your
    // messages" is the true and useful thing to say.
    .map_err(|_| InboxRefusal::NotPermitted)?;

    // Apple's epoch is 2001-01-01 and `date` is nanoseconds since it on any
    // version that matters. Converted here rather than in SQL so the arithmetic
    // is visible.
    const APPLE_EPOCH_OFFSET_MS: i64 = 978_307_200_000;
    let since_apple_ns = (since_unix_ms - APPLE_EPOCH_OFFSET_MS).saturating_mul(1_000_000);

    let mut statement = connection
        .prepare(
            "SELECT message.guid, \
                    COALESCE(handle.id, ''), \
                    COALESCE(message.text, ''), \
                    message.date, \
                    message.is_from_me \
             FROM message \
             LEFT JOIN handle ON message.handle_id = handle.ROWID \
             WHERE message.date >= ?1 AND message.is_from_me = 0 \
             ORDER BY message.date DESC \
             LIMIT ?2",
        )
        .map_err(|_| InboxRefusal::NotPermitted)?;

    let rows = statement
        .query_map(
            rusqlite::params![since_apple_ns, MAX_ROWS_READ as i64],
            |row| {
                let guid: String = row.get(0)?;
                let sender: String = row.get(1)?;
                let text: String = row.get(2)?;
                let date: i64 = row.get(3)?;
                Ok(InboxItem {
                    id: format!("messages:{guid}"),
                    channel: Channel::Messages,
                    sender,
                    // A text has no subject, and inventing one from its first
                    // line would make a preview look like a heading.
                    subject: String::new(),
                    preview: preview_of(&text),
                    received_at_unix_ms: date / 1_000_000 + APPLE_EPOCH_OFFSET_MS,
                    // A text is written to a person; there is no list to be on.
                    addressed_to_him: true,
                    // Anything with a handle came from a real address rather
                    // than an unattributed shortcode. This is a weaker signal
                    // than a contacts lookup and is deliberately not dressed up
                    // as one — triage scores an unknown sender as bulk, which
                    // is the safe direction for a channel that also carries
                    // delivery codes and spam.
                    from_known_contact: !row.get::<_, String>(1)?.is_empty(),
                })
            },
        )
        .map_err(|_| InboxRefusal::NotPermitted)?;

    Ok(rows.filter_map(Result::ok).collect())
}

/// Whether Mail is open.
///
/// Asked of System Events, which can answer without touching Mail itself —
/// naming an application in AppleScript is what launches it, so the check must
/// not name the thing it is checking for.
pub(crate) fn mail_is_running() -> bool {
    Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(r#"tell application "System Events" to (name of processes) contains "Mail""#)
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim() == "true")
        .unwrap_or(false)
}

/// Unread mail from the last window, if Mail is open to be asked.
///
/// One script and one process, returning tab-delimited rows: asking for each
/// property separately would be a round trip per field per message, which on a
/// busy mailbox is slow enough to be a hang.
pub(crate) fn recent_mail(since_unix_ms: i64) -> Result<Vec<InboxItem>, InboxRefusal> {
    if !mail_is_running() {
        return Err(InboxRefusal::MailNotRunning);
    }
    let now_unix_ms = now_unix_ms();
    let window_seconds = ((now_unix_ms - since_unix_ms) / 1_000).max(0);

    // `inbox`, singular, is the unified inbox and a *property* of the
    // application. `every inbox` — what stood here — is not a class, and Mail's
    // dictionary rejects it before the script runs at all: "Expected class name
    // but found property". Measured on this machine, so this is the line that
    // meant Eevee had never once read his mail.
    //
    // Ages, not timestamps, and that is not a style choice. AppleScript's
    // integers stop at 2^29, so any unix timestamp is a real and coerces to
    // text in scientific notation — `1.785958324E+9`, which parses as no
    // number at all. Every row would have been dropped as malformed and the
    // mailbox reported empty. A seven-day window is at most 604800 seconds,
    // comfortably inside the integer range, so an age always renders as
    // digits. The caller turns it back into a timestamp.
    let script = format!(
        r#"set nowDate to (current date)
        set cutoff to nowDate - {window_seconds}
        set out to ""
        tell application "Mail"
            try
                set fresh to (every message of inbox whose read status is false and date received > cutoff)
                repeat with m in fresh
                    try
                        set body to (content of m)
                    on error
                        set body to ""
                    end try
                    set out to out & (id of m as string) & tab & (sender of m) & tab & (subject of m) & tab & ((nowDate - (date received of m)) as string) & tab & (my flatten(text 1 thru (my capped(body)) of (body & " "))) & (ASCII character 30)
                end repeat
            end try
        end tell
        return out
        on capped(t)
            if (count of t) > {MAX_PREVIEW_CHARS} then return {MAX_PREVIEW_CHARS}
            return (count of t)
        end capped
        on flatten(t)
            set d to AppleScript's text item delimiters
            set AppleScript's text item delimiters to {{return, linefeed, tab, (ASCII character 30)}}
            set parts to every text item of t
            set AppleScript's text item delimiters to " "
            set joined to parts as text
            set AppleScript's text item delimiters to d
            return joined
        end flatten"#
    );

    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(&script)
        .output()
        .map_err(|_| InboxRefusal::ScriptFailed)?;
    if !output.status.success() {
        // Mail was running a moment ago and would not answer. Which of the two
        // reasons it is decides what he is told to do about it, so it is worth
        // reading the error rather than assuming: -1743 and "Not authorized"
        // are the automation refusal, and anything else is this script being
        // wrong — a fault in Eevee that no settings pane fixes.
        //
        // Assuming was expensive. Every failure used to report as the
        // permission refusal, so the standing "check his inbox" goal produced
        // "grant Full Disk Access" for months while the real fault was a
        // syntax error three lines up.
        //
        // Neither is ever an empty inbox: "you have no unread mail" is the one
        // answer that must never be produced by a failure to look.
        let complaint = String::from_utf8_lossy(&output.stderr);
        return Err(
            if complaint.contains("-1743") || complaint.contains("Not authorized") {
                InboxRefusal::NotPermitted
            } else {
                InboxRefusal::ScriptFailed
            },
        );
    }

    Ok(String::from_utf8_lossy(&output.stdout)
        .split(RECORD_SEPARATOR)
        .filter(|record| !record.trim().is_empty())
        .take(MAX_ROWS_READ)
        .filter_map(|record| parse_mail_row(record, now_unix_ms))
        .collect())
}

/// Now, in unix milliseconds.
fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// One tab-delimited record from the Mail script.
///
/// A record that does not parse is dropped rather than guessed at: a half-read
/// message is worse than one fewer message, and every field here is somebody
/// else's text arriving over a delimiter they could have typed.
///
/// The fourth field is the message's age in seconds at the moment the script
/// ran, which `now_unix_ms` turns back into a timestamp. See `recent_mail` for
/// why it cannot be the timestamp itself.
fn parse_mail_row(record: &str, now_unix_ms: i64) -> Option<InboxItem> {
    let mut fields = record.trim_start_matches(['\r', '\n']).split('\t');
    let id = fields.next()?.trim();
    let sender = fields.next()?.trim();
    let subject = fields.next()?.trim();
    let age_seconds: i64 = fields.next()?.trim().parse().ok()?;
    // A negative age is a message from the future — a clock skew or a mailbox
    // with a bad header, and either way not something to date-stamp confidently.
    if age_seconds < 0 {
        return None;
    }
    // Everything left is the preview. Joined back with spaces rather than tabs
    // because a body containing a tab is a body, not five fields.
    let preview: String = fields.collect::<Vec<_>>().join(" ");
    if id.is_empty() {
        return None;
    }
    Some(InboxItem {
        id: format!("mail:{id}"),
        sender: sender.to_string(),
        channel: Channel::Mail,
        subject: subject.to_string(),
        preview: preview_of(&preview),
        received_at_unix_ms: now_unix_ms - age_seconds.saturating_mul(1_000),
        // Neither is knowable from this script without a per-message recipient
        // walk and a contacts lookup, and both are claimed conservatively:
        // unknown scores as bulk, which is the direction that makes Eevee
        // quieter rather than more confident. Wiring a real contacts check
        // would upgrade these; guessing would not.
        addressed_to_him: false,
        from_known_contact: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_764_590_400_000;

    #[test]
    fn a_well_formed_row_becomes_an_item() {
        let item = parse_mail_row(
            "42\tAda <ada@example.com>\tRe: Thursday\t600\tAre we on?",
            NOW,
        )
        .expect("parses");
        assert_eq!(item.id, "mail:42");
        assert_eq!(item.sender, "Ada <ada@example.com>");
        assert_eq!(item.subject, "Re: Thursday");
        // Ten minutes old, counted back from when the script ran.
        assert_eq!(item.received_at_unix_ms, NOW - 600_000);
        assert_eq!(item.preview, "Are we on?");
        assert_eq!(item.channel, Channel::Mail);
    }

    #[test]
    fn a_body_containing_tabs_stays_one_body() {
        let item =
            parse_mail_row("7\tAda\tSubject\t60\tcolumn\tcolumn\tcolumn", NOW).expect("parses");
        assert_eq!(item.preview, "column column column");
    }

    #[test]
    fn a_malformed_row_is_dropped_rather_than_half_read() {
        // Too few fields, an unparseable age, an empty id, and a message dated
        // in the future.
        assert!(parse_mail_row("42\tAda\tSubject", NOW).is_none());
        assert!(parse_mail_row("42\tAda\tSubject\tnot-a-date\tbody", NOW).is_none());
        assert!(parse_mail_row("\tAda\tSubject\t600\tbody", NOW).is_none());
        assert!(parse_mail_row("42\tAda\tSubject\t-600\tbody", NOW).is_none());
    }

    /// The bug that made every row unparseable, pinned as a value.
    ///
    /// AppleScript coerces anything past 2^29 to a real and renders it in
    /// scientific notation, so emitting a unix timestamp produced
    /// `1.785958324E+9` in the age field. It parses as no number, so every
    /// message was dropped and the mailbox read as empty. Ages stay small
    /// enough to render as digits; this asserts the parser is not quietly
    /// tolerant of the broken form, because a parser that accepted it would
    /// hide a regression in the script.
    #[test]
    fn a_scientific_notation_age_is_refused_rather_than_guessed_at() {
        assert!(parse_mail_row("42\tAda\tSubject\t1.785958324E+9\tbody", NOW).is_none());
    }

    /// The framing bug: a body with newlines used to become several rows.
    #[test]
    fn a_body_containing_newlines_stays_one_record() {
        let output = "1\tAda\tHello\t60\tfirst line\nsecond line\u{1e}2\tBo\tBye\t120\tbody\u{1e}";
        let items: Vec<_> = output
            .split(RECORD_SEPARATOR)
            .filter(|record| !record.trim().is_empty())
            .filter_map(|record| parse_mail_row(record, NOW))
            .collect();
        // Two messages, not three — and the runaway line stays inside the first
        // one's preview instead of becoming a malformed row that gets dropped.
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].preview, "first line second line");
        assert_eq!(items[1].id, "mail:2");
    }

    #[test]
    fn an_unknown_sender_is_claimed_conservatively() {
        let item = parse_mail_row("42\tnewsletter@example.com\tSale\t600\tbuy things", NOW)
            .expect("parses");
        // Neither flag is asserted from a script that cannot know them, so
        // triage scores this bulk — the direction that makes Eevee quieter.
        assert!(!item.addressed_to_him);
        assert!(!item.from_known_contact);
    }

    /// The property the whole feature rests on, asserted against the source.
    ///
    /// Same shape and same reason as the vision bridge's: what matters is not
    /// the behaviour of one function but the absence of a category of code. If
    /// someone adds a write here — marking read, moving, deleting, replying —
    /// this fails, and it should.
    #[test]
    fn nothing_in_this_module_writes_to_either_channel() {
        let source = include_str!("inbox_bridge.rs");
        let body = source
            .split("mod tests {")
            .next()
            .expect("the module has a body before its tests");
        for forbidden in [
            "read status of",
            "set read status",
            "delete message",
            "move message",
            "mailbox of",
            "send ",
            "make new outgoing",
            "SQLITE_OPEN_READ_WRITE",
            "SQLITE_OPEN_CREATE",
            "execute(",
        ] {
            assert!(
                !body.contains(forbidden),
                "'{forbidden}' appears in inbox_bridge; this module reads and nothing else"
            );
        }
        // The one flag combination that may open the store.
        assert!(body.contains("SQLITE_OPEN_READ_ONLY"));
    }

    /// The three forms that made the mail read fail before it ever ran.
    ///
    /// Asserted against the source rather than the behaviour, for the same
    /// reason as the no-writes test below: what matters is the absence of a
    /// form, and each of these is a single token that silently costs the whole
    /// feature. All three shipped at once and none of them could be caught by
    /// a unit test of the parser, because the script never reached the parser.
    #[test]
    fn the_mail_script_avoids_every_form_that_has_already_broken_it() {
        let source = include_str!("inbox_bridge.rs");
        // The script itself, not the module — the comments above it have to be
        // free to name the broken forms in order to explain them.
        let body = source
            .split("let script = format!(")
            .nth(1)
            .expect("the script literal exists")
            .split("\"#\n    );")
            .next()
            .expect("the script literal is terminated");

        // `every inbox` is not a class. Mail rejects the script outright:
        // "Expected class name but found property."
        assert!(
            !body.contains("every inbox"),
            "`every inbox` is a syntax error in Mail's dictionary; the unified inbox is `inbox`"
        );
        // A date literal is parsed in the machine's locale and format, and the
        // one that stood here — `date \"Thursday, 1 January 1970 at 00:00:00\"`
        // — is rejected on this Mac: "Invalid date and time".
        assert!(
            !body.contains("(date \""),
            "an AppleScript date literal is locale-dependent and fails on machines whose format differs"
        );
        // Records are separated by a byte a mail body cannot contain.
        assert!(
            body.contains("(ASCII character 30)"),
            "records must be terminated by ASCII 30; a linefeed is a character bodies contain"
        );
        assert!(
            !body.contains("& linefeed"),
            "a linefeed terminator splits any multi-line body into bogus rows"
        );
    }

    /// A broken script must never be reported as a permission he can grant.
    ///
    /// This is the failure that hid the other three for the life of the
    /// feature: every non-zero exit became `NotPermitted`, so the answer was
    /// always "grant Full Disk Access" and the actual fault was never visible.
    #[test]
    fn a_script_fault_is_not_reported_as_a_permission_problem() {
        let source = include_str!("inbox_bridge.rs");
        let body = source.split("mod tests {").next().expect("a body");
        let failure_branch = body
            .split("if !output.status.success() {")
            .nth(1)
            .expect("the failure branch exists");
        assert!(
            failure_branch.contains("ScriptFailed"),
            "a failing mail script must be able to report itself as a fault in Eevee"
        );
        assert!(
            failure_branch.contains("-1743"),
            "the automation refusal is identified by its error number, not assumed"
        );
    }

    /// Mail must never be launched in order to be read.
    #[test]
    fn mail_is_only_ever_asked_when_it_is_already_open() {
        let source = include_str!("inbox_bridge.rs");
        let body = source.split("mod tests {").next().expect("a body");
        let guard = body
            .find("if !mail_is_running()")
            .expect("the running check exists");
        let ask = body
            .find(r#"tell application "Mail""#)
            .expect("the script exists");
        assert!(
            guard < ask,
            "Mail is named before the running check; that launches it"
        );
    }
}
