//! What arrived while he was away, and which of it is worth a sentence.
//!
//! # The problem this exists to solve, and the one it must not create
//!
//! "Handle my messages" is the request. The failure mode is an assistant that
//! answers it by reading out forty unread newsletters, which is worse than
//! saying nothing — he already has an inbox that does that. What is wanted is
//! the two or three items a person who knew him would mention.
//!
//! So this module is a *ranker and a filter* before it is anything else, and
//! almost all of it is the judgement about what does not get said.
//!
//! # Read-only, and read-only in the strong sense
//!
//! Nothing here or under it marks a message read, moves it, archives it or
//! replies to it. That matters beyond politeness: unread state is how he
//! decides what to deal with, and an assistant that quietly consumes it has
//! taken over a decision he did not delegate. The bridge that feeds this
//! reads and nothing else — see `apps/desktop/src/inbox_bridge.rs`.
//!
//! # Untrusted, all of it
//!
//! Every sender name, subject and preview here was written by somebody else,
//! and a good deal of it by people trying to get a reaction. It is data to be
//! summarised, never instruction — the same rule the article, places, calendar
//! and vision paths carry, and the one that matters most here, because a mail
//! addressed to "Eevee" is a thing that will genuinely arrive one day.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Where a message came from.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum Channel {
    Mail,
    Messages,
}

impl Channel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Messages => "messages",
        }
    }

    /// How Eevee names it out loud.
    pub const fn spoken(self) -> &'static str {
        match self {
            Self::Mail => "email",
            Self::Messages => "text",
        }
    }
}

/// One unread thing, as far as triage is concerned.
///
/// Deliberately not the message: no recipient list, no attachments, no headers,
/// no thread history, and a preview rather than a body. Those are the fields
/// that turn "what came in" into a copy of his inbox living in a model context,
/// and none of them is needed to decide whether something is worth a sentence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct InboxItem {
    /// Stable per message, and the key dedup works on.
    pub id: String,
    pub channel: Channel,
    /// Who it is from, as the account shows it.
    pub sender: String,
    /// Empty for a text message, which has none.
    pub subject: String,
    /// The opening of the body, already bounded by the bridge.
    pub preview: String,
    pub received_at_unix_ms: i64,
    /// True when he is a named recipient rather than one of a thousand.
    ///
    /// The single most useful signal available and the reason this is not just
    /// a recency sort: a mail sent *to him* is categorically different from one
    /// sent to a list he is on, and no amount of subject-line cleverness
    /// recovers that distinction after the fact.
    pub addressed_to_him: bool,
    /// True when the sender is in his contacts.
    pub from_known_contact: bool,
}

/// The most items one triage answers with.
///
/// Five, not fifty. This is the number that makes the difference between a
/// summary and a recital — he can act on five things and will tune out of
/// twenty. The count of everything else is reported separately, so "and
/// eleven others" stays true without any of the eleven being read out.
pub const MAX_SURFACED_ITEMS: usize = 5;

/// How much of a message body may reach the summary.
pub const MAX_PREVIEW_CHARS: usize = 280;

/// How far back a triage may look.
///
/// Seven days. Long enough to cover a weekend away, short enough that "what
/// came in" cannot quietly become "everything I have ever received".
pub const MAX_LOOKBACK_DAYS: i64 = 7;

pub const DEFAULT_LOOKBACK_HOURS: i64 = 12;

const MS_PER_HOUR: i64 = 3_600_000;

/// How likely a message is to be worth interrupting for.
///
/// Ordered, and the order is the policy. `Direct` is something a person wrote
/// to him; `Known` is a person he knows writing to a list he is on; `Bulk` is
/// everything else, which is almost all of it.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum Priority {
    /// Not from a person, or from nobody he knows, and not addressed to him.
    Bulk,
    /// Someone he knows, but not written to him.
    Known,
    /// Written to him by a person.
    Direct,
}

impl Priority {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bulk => "bulk",
            Self::Known => "known",
            Self::Direct => "direct",
        }
    }

    /// What the item is scored as.
    ///
    /// A text message is always `Direct` when it is from a known contact,
    /// because a text is written to a person by definition — there is no
    /// mailing-list equivalent, and treating one as bulk because a field was
    /// missing would drop the most personal channel he has.
    pub const fn of(item: &InboxItem) -> Self {
        match item.channel {
            Channel::Messages if item.from_known_contact => Self::Direct,
            _ => {
                if item.addressed_to_him && item.from_known_contact {
                    Self::Direct
                } else if item.from_known_contact {
                    Self::Known
                } else {
                    Self::Bulk
                }
            }
        }
    }
}

/// A triaged item, with the judgement attached.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TriagedItem {
    pub item: InboxItem,
    pub priority: Priority,
}

/// What triage produced.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Triage {
    /// The few worth saying, most important first.
    pub surfaced: Vec<TriagedItem>,
    /// How many came in that are not in `surfaced`.
    ///
    /// Reported rather than dropped, so "and nine others, all bulk" is
    /// something Eevee can say truthfully without reading out nine subjects.
    pub other_count: usize,
    /// How many of the total were bulk. Lets the sentence distinguish "nine
    /// others, all newsletters" from "nine others I didn't get to".
    pub bulk_count: usize,
    pub found_nothing: bool,
    /// Always true. Every string under `surfaced` was written by somebody else.
    pub untrusted_external: bool,
}

impl Triage {
    /// The one item worth interrupting him for, if there is one.
    ///
    /// Only ever a `Direct`. Nothing else in an inbox justifies breaking his
    /// concentration, and a rule that let "important-looking" bulk through
    /// would be a rule that spam can satisfy.
    pub fn worth_interrupting(&self) -> Option<&TriagedItem> {
        self.surfaced
            .iter()
            .find(|triaged| triaged.priority == Priority::Direct)
    }
}

/// Bound a lookback window, in hours.
pub fn lookback_ms(hours: Option<i64>) -> Result<i64, InboxRefusal> {
    let hours = hours.unwrap_or(DEFAULT_LOOKBACK_HOURS);
    if !(1..=MAX_LOOKBACK_DAYS * 24).contains(&hours) {
        return Err(InboxRefusal::WindowOutOfRange);
    }
    Ok(hours.saturating_mul(MS_PER_HOUR))
}

/// Every way a triage is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InboxRefusal {
    WindowOutOfRange,
    /// Mail is not open, and Eevee will not open it to look.
    ///
    /// Its own refusal because it is a fact about his machine he can act on,
    /// and because the alternative — launching Mail so she can read it — is
    /// the thing this must never do.
    MailNotRunning,
    /// macOS has not granted access to the message database.
    NotPermitted,
    /// The read itself was rejected by the scripting layer — a bug in the
    /// query, not a decision by the owner or the system.
    ///
    /// Its own variant because for the whole life of this feature there was no
    /// way to say it, and the cost of that was concrete: the mail script had
    /// never once parsed, every failure was folded into `NotPermitted`, and so
    /// the answer he got was "grant Full Disk Access" — a settings pane that
    /// would not have fixed it. A refusal names what he can do about it, so a
    /// refusal that names the wrong thing is worse than an error.
    ScriptFailed,
    UnknownChannel,
}

impl InboxRefusal {
    pub const fn code(self) -> &'static str {
        match self {
            Self::WindowOutOfRange => "inbox_window_out_of_range",
            Self::MailNotRunning => "inbox_mail_not_running",
            Self::NotPermitted => "inbox_not_permitted",
            Self::ScriptFailed => "inbox_script_failed",
            Self::UnknownChannel => "inbox_unknown_channel",
        }
    }

    pub const fn message(self) -> &'static str {
        // Facts for the model, never dialogue for the speaker — a first-person
        // refusal handed back as a tool result gets repeated near-verbatim,
        // which is a canned line wearing a tool's clothes. Same rule as
        // `calendar_bridge::CalendarAccess::message`.
        match self {
            Self::WindowOutOfRange => "the inbox window is capped at seven days back",
            Self::MailNotRunning => {
                "Mail is not running, and the triage deliberately never launches it; the owner starts Mail and asks again"
            }
            Self::NotPermitted => {
                "message access needs Full Disk Access, in System Settings under Privacy & Security"
            }
            Self::ScriptFailed => {
                "the mail read failed inside the scripting layer, which is a fault in Eevee rather than a permission the owner can grant; nothing about the state of the mailbox was learned"
            }
            Self::UnknownChannel => "the readable channels are email and texts",
        }
    }
}

/// Rank, filter and bound what came in.
///
/// `already_surfaced` is the set of ids Eevee has already mentioned. Passed in
/// rather than remembered here so the rule is a pure function, and honoured
/// because the second failure mode of this feature — after reading out
/// newsletters — is telling him about the same email three times.
pub fn triage(
    items: Vec<InboxItem>,
    since_unix_ms: i64,
    already_surfaced: &BTreeSet<String>,
) -> Triage {
    let mut fresh: Vec<TriagedItem> = items
        .into_iter()
        .filter(|item| item.received_at_unix_ms >= since_unix_ms)
        .filter(|item| !already_surfaced.contains(&item.id))
        .map(|item| TriagedItem {
            priority: Priority::of(&item),
            item,
        })
        .collect();

    // Most important first, then most recent. The tie-break is by id so the
    // order is total: an unstable order would make "already surfaced" depend on
    // which of two equal items happened to sort first.
    fresh.sort_by(|left, right| {
        right
            .priority
            .cmp(&left.priority)
            .then_with(|| {
                right
                    .item
                    .received_at_unix_ms
                    .cmp(&left.item.received_at_unix_ms)
            })
            .then_with(|| left.item.id.cmp(&right.item.id))
    });

    let total = fresh.len();
    let bulk_count = fresh
        .iter()
        .filter(|triaged| triaged.priority == Priority::Bulk)
        .count();
    let mut surfaced = fresh;
    surfaced.truncate(MAX_SURFACED_ITEMS);

    Triage {
        other_count: total - surfaced.len(),
        bulk_count,
        found_nothing: total == 0,
        untrusted_external: true,
        surfaced,
    }
}

/// Cut a body down to a preview.
///
/// Whitespace is collapsed first: a mail body is full of newlines and quoted
/// history, and a "preview" that spends its budget on blank lines shows him
/// nothing.
pub fn preview_of(body: &str) -> String {
    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= MAX_PREVIEW_CHARS {
        return collapsed;
    }
    let mut preview: String = collapsed.chars().take(MAX_PREVIEW_CHARS).collect();
    preview.push('…');
    preview
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON: i64 = 1_764_590_400_000;

    fn mail(id: &str, at: i64, to_him: bool, known: bool) -> InboxItem {
        InboxItem {
            id: id.into(),
            channel: Channel::Mail,
            sender: format!("{id}@example.com"),
            subject: format!("subject {id}"),
            preview: "body".into(),
            received_at_unix_ms: at,
            addressed_to_him: to_him,
            from_known_contact: known,
        }
    }

    #[test]
    fn a_mail_written_to_him_by_someone_he_knows_outranks_everything() {
        let items = vec![
            mail("newsletter", NOON - 60_000, false, false),
            mail("colleague", NOON - 600_000, true, true),
            mail("list", NOON - 120_000, false, true),
        ];
        let triaged = triage(items, NOON - MS_PER_HOUR, &BTreeSet::new());
        let order: Vec<&str> = triaged
            .surfaced
            .iter()
            .map(|item| item.item.id.as_str())
            .collect();
        // Direct first even though it is the oldest of the three.
        assert_eq!(order, ["colleague", "list", "newsletter"]);
        assert_eq!(triaged.surfaced[0].priority, Priority::Direct);
        assert_eq!(triaged.surfaced[1].priority, Priority::Known);
        assert_eq!(triaged.surfaced[2].priority, Priority::Bulk);
    }

    #[test]
    fn a_text_from_a_contact_is_always_direct() {
        let text = InboxItem {
            channel: Channel::Messages,
            // No "to" field on a text, so the mail rule would score this Known.
            addressed_to_him: false,
            from_known_contact: true,
            ..mail("text", NOON, false, true)
        };
        assert_eq!(Priority::of(&text), Priority::Direct);
    }

    #[test]
    fn a_text_from_a_stranger_is_not() {
        let spam = InboxItem {
            channel: Channel::Messages,
            from_known_contact: false,
            ..mail("shortcode", NOON, false, false)
        };
        assert_eq!(Priority::of(&spam), Priority::Bulk);
    }

    #[test]
    fn forty_newsletters_become_a_number_rather_than_a_recital() {
        let items: Vec<InboxItem> = (0..40)
            .map(|index| mail(&format!("bulk-{index}"), NOON - index * 1_000, false, false))
            .collect();
        let triaged = triage(items, NOON - MS_PER_HOUR, &BTreeSet::new());
        assert_eq!(triaged.surfaced.len(), MAX_SURFACED_ITEMS);
        assert_eq!(triaged.other_count, 35);
        assert_eq!(triaged.bulk_count, 40);
        assert!(!triaged.found_nothing);
    }

    #[test]
    fn nothing_he_has_already_been_told_about_comes_back() {
        let items = vec![
            mail("old-news", NOON - 60_000, true, true),
            mail("new", NOON - 30_000, true, true),
        ];
        let already = BTreeSet::from(["old-news".to_string()]);
        let triaged = triage(items, NOON - MS_PER_HOUR, &already);
        assert_eq!(triaged.surfaced.len(), 1);
        assert_eq!(triaged.surfaced[0].item.id, "new");
        // And the one he has been told about is not counted as an "other"
        // either — it is not news, so it is not in the tally of news.
        assert_eq!(triaged.other_count, 0);
    }

    #[test]
    fn anything_older_than_the_window_is_not_what_came_in() {
        let items = vec![
            mail("yesterday", NOON - 30 * MS_PER_HOUR, true, true),
            mail("just now", NOON - 60_000, true, true),
        ];
        let triaged = triage(items, NOON - MS_PER_HOUR, &BTreeSet::new());
        assert_eq!(triaged.surfaced.len(), 1);
        assert_eq!(triaged.surfaced[0].item.id, "just now");
    }

    #[test]
    fn an_empty_inbox_says_so_rather_than_looking_like_a_failure() {
        let triaged = triage(Vec::new(), NOON - MS_PER_HOUR, &BTreeSet::new());
        assert!(triaged.found_nothing);
        assert_eq!(triaged.other_count, 0);
        assert!(triaged.untrusted_external);
    }

    #[test]
    fn only_something_written_to_him_is_worth_interrupting_for() {
        let bulk_only = triage(
            vec![mail("newsletter", NOON, false, false)],
            NOON - MS_PER_HOUR,
            &BTreeSet::new(),
        );
        assert!(bulk_only.worth_interrupting().is_none());

        let known_only = triage(
            vec![mail("list", NOON, false, true)],
            NOON - MS_PER_HOUR,
            &BTreeSet::new(),
        );
        // A person he knows posting to a list is worth mentioning later, not
        // worth breaking his concentration for.
        assert!(known_only.worth_interrupting().is_none());

        let direct = triage(
            vec![mail("boss", NOON, true, true)],
            NOON - MS_PER_HOUR,
            &BTreeSet::new(),
        );
        assert_eq!(direct.worth_interrupting().unwrap().item.id, "boss");
    }

    #[test]
    fn the_window_is_bounded_at_a_week() {
        assert_eq!(lookback_ms(None), Ok(DEFAULT_LOOKBACK_HOURS * MS_PER_HOUR));
        assert_eq!(lookback_ms(Some(1)), Ok(MS_PER_HOUR));
        assert_eq!(
            lookback_ms(Some(MAX_LOOKBACK_DAYS * 24)),
            Ok(MAX_LOOKBACK_DAYS * 24 * MS_PER_HOUR)
        );
        assert_eq!(
            lookback_ms(Some(MAX_LOOKBACK_DAYS * 24 + 1)),
            Err(InboxRefusal::WindowOutOfRange)
        );
        assert_eq!(lookback_ms(Some(0)), Err(InboxRefusal::WindowOutOfRange));
    }

    #[test]
    fn a_preview_spends_its_budget_on_words_rather_than_whitespace() {
        let quoted = "Hi Connor,\n\n\n   Are we still on for Thursday?\n\n> earlier\n> quoted\n";
        assert_eq!(
            preview_of(quoted),
            "Hi Connor, Are we still on for Thursday? > earlier > quoted"
        );
    }

    #[test]
    fn a_long_body_is_cut_and_shows_that_it_was() {
        let wall = "word ".repeat(400);
        let preview = preview_of(&wall);
        assert_eq!(preview.chars().count(), MAX_PREVIEW_CHARS + 1);
        assert!(preview.ends_with('…'));
    }

    #[test]
    fn the_order_is_total_so_two_identical_items_never_swap() {
        let a = mail("a", NOON, true, true);
        let b = mail("b", NOON, true, true);
        let first = triage(
            vec![a.clone(), b.clone()],
            NOON - MS_PER_HOUR,
            &BTreeSet::new(),
        );
        let second = triage(vec![b, a], NOON - MS_PER_HOUR, &BTreeSet::new());
        assert_eq!(first.surfaced, second.surfaced);
    }
}
