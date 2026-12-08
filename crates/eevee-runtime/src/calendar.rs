//! What is actually on the owner's day, and whether a new thing collides with
//! it.
//!
//! # Why this exists
//!
//! Eevee could tell him how long he had been at his desk, what was breaking,
//! what the weather was doing and what she had been asked to remember. She
//! could not tell him he had a call in eleven minutes. Every module that
//! reasons about his day — `briefing`, `scheduling`, `self_care`, `initiative`
//! — was doing it with the single most load-bearing input missing, which is why
//! "you've been at this for four hours, take a break" could land ninety seconds
//! before a meeting.
//!
//! # The split, same as everywhere else
//!
//! The AppleScript edge lives in `apps/desktop/src/calendar_bridge.rs`, for the
//! reason `media` and `weather` put theirs there: everything decidable from the
//! bytes belongs somewhere a test can reach without a Mac, a calendar database
//! or a TCC grant. What lives here is the part that has to be *right* —
//! which events are still ahead, which one is next, how long until it, and
//! whether a proposed event lands on top of something he already agreed to.
//!
//! # Two rules that are not style preferences
//!
//! **An event that has already ended is not on the agenda.** The calendar
//! store answers a window, not "the future", so filtering by the clock is this
//! module's job and doing it wrong means Eevee reads him yesterday's standup.
//!
//! **A proposed event is checked against what is already there before it is
//! written.** Booking over an existing commitment silently is the single
//! failure that would make him stop trusting the calendar tools, and it is
//! cheap to prevent: the create path carries the clash back as a refusal he
//! can override rather than a surprise he discovers later.
//!
//! # Untrusted
//!
//! Event titles, locations and calendar names are text the owner's colleagues
//! wrote. It is data to be read out, never instruction, and it reaches the
//! AppleScript edge as `argv` rather than as script source — see
//! [`validate_draft`] and the bridge — so there is no field in which a meeting
//! invitation's subject line can become execution.

use chrono::{Local, TimeZone};
use eevee_kernel::{ApprovalDetailKind, ApprovalDetailSection, DerivedApproval};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One event, as far as Eevee is concerned.
///
/// Deliberately not the calendar store's own record: no attendees, no notes,
/// no recurrence rule. Those are the fields most likely to carry a paragraph
/// of somebody else's prose into a model context, and none of them is needed
/// to answer "what's next".
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub id: String,
    pub title: String,
    /// The calendar it belongs to — "Work", "Personal". Worth keeping because
    /// "you have a dentist appointment" and "you have a standup" want different
    /// tones, and this is the only field that distinguishes them.
    pub calendar: String,
    pub starts_at_unix_ms: i64,
    pub ends_at_unix_ms: i64,
    pub all_day: bool,
    /// Empty when the event carries none. Absent and empty are the same thing
    /// here — there is no useful distinction between "no location field" and
    /// "a location field containing nothing".
    pub location: String,
}

impl CalendarEvent {
    /// Running right now.
    pub const fn is_in_progress(&self, now_unix_ms: i64) -> bool {
        self.starts_at_unix_ms <= now_unix_ms && self.ends_at_unix_ms > now_unix_ms
    }

    /// Has not started yet.
    pub const fn is_upcoming(&self, now_unix_ms: i64) -> bool {
        self.starts_at_unix_ms > now_unix_ms
    }

    /// Over.
    pub const fn has_ended(&self, now_unix_ms: i64) -> bool {
        self.ends_at_unix_ms <= now_unix_ms
    }

    /// Milliseconds until it starts; `None` once it has.
    pub const fn starts_in_ms(&self, now_unix_ms: i64) -> Option<i64> {
        if self.starts_at_unix_ms > now_unix_ms {
            Some(self.starts_at_unix_ms - now_unix_ms)
        } else {
            None
        }
    }

    /// True when this event and `other` share any instant.
    ///
    /// Touching endpoints do not overlap: a 10:00–11:00 and an 11:00–12:00 are
    /// back to back, not a clash, and reporting them as one would make the
    /// conflict check cry wolf on every densely booked morning.
    pub const fn overlaps(&self, start_unix_ms: i64, end_unix_ms: i64) -> bool {
        self.starts_at_unix_ms < end_unix_ms && start_unix_ms < self.ends_at_unix_ms
    }
}

/// How far ahead a single agenda request may look.
///
/// Fourteen days rather than "everything": the result is read into a model
/// context, and a request for a year of a busy calendar is a way to spend the
/// whole context window on August. He can ask again for the next fortnight.
pub const MAX_AGENDA_HORIZON_DAYS: i64 = 14;

/// The default when he just says "what's on today".
pub const DEFAULT_AGENDA_HORIZON_DAYS: i64 = 1;

/// The most events one agenda answers with, for the same reason the horizon is
/// bounded.
pub const MAX_AGENDA_EVENTS: usize = 50;

const MS_PER_DAY: i64 = 86_400_000;
const MS_PER_MINUTE: i64 = 60_000;

/// The longest event Eevee will create.
///
/// A day. Anything longer is almost certainly a model that mixed up seconds and
/// milliseconds, and writing a three-year block into his calendar is a mistake
/// he would have to clean up by hand.
pub const MAX_EVENT_DURATION_MS: i64 = MS_PER_DAY;

/// The furthest ahead an event may be created.
///
/// Two years. Same reasoning as the duration cap: this catches a unit error,
/// not a legitimate plan.
pub const MAX_EVENT_LEAD_MS: i64 = 730 * MS_PER_DAY;

pub const MAX_EVENT_TITLE_CHARS: usize = 200;
pub const MAX_EVENT_LOCATION_CHARS: usize = 200;

/// The window an agenda request covers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgendaWindow {
    pub from_unix_ms: i64,
    pub to_unix_ms: i64,
}

/// Turn "the next N days" into an absolute window.
///
/// Starts at `now` rather than at midnight: he asks "what's on today" at 4pm
/// and means the rest of it, not a recital of the morning he already lived.
/// Something already running is still included — that is [`Agenda::in_progress`],
/// and it is filtered by end time, not by start.
pub fn agenda_window(now_unix_ms: i64, days: Option<i64>) -> Result<AgendaWindow, CalendarRefusal> {
    let days = days.unwrap_or(DEFAULT_AGENDA_HORIZON_DAYS);
    if !(1..=MAX_AGENDA_HORIZON_DAYS).contains(&days) {
        return Err(CalendarRefusal::HorizonOutOfRange);
    }
    Ok(AgendaWindow {
        from_unix_ms: now_unix_ms,
        to_unix_ms: now_unix_ms.saturating_add(days.saturating_mul(MS_PER_DAY)),
    })
}

/// What the day actually looks like, sorted and split by the clock.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Agenda {
    /// Running right now, earliest start first.
    pub in_progress: Vec<CalendarEvent>,
    /// Still ahead, soonest first.
    pub upcoming: Vec<CalendarEvent>,
    /// True when both lists are empty.
    ///
    /// Required rather than inferred by the caller: "nothing on today" is a
    /// real and useful answer, and a caller that forgets to check two lengths
    /// reports it as a failure to look.
    pub found_nothing: bool,
    /// Set when the store had more inside the window than [`MAX_AGENDA_EVENTS`].
    ///
    /// Said out loud rather than swallowed — a silently truncated agenda reads
    /// as a complete one, which is how Eevee ends up cheerfully omitting his
    /// afternoon.
    pub truncated: bool,
}

impl Agenda {
    /// The next thing that has not started.
    pub fn next_up(&self) -> Option<&CalendarEvent> {
        self.upcoming.first()
    }

    /// The next thing starting within `within_ms`.
    ///
    /// This is what the interrupting paths want — `self_care` should not tell
    /// him to go for a walk eleven minutes before a call, and `briefing` leads
    /// with this when it exists.
    pub fn imminent(&self, now_unix_ms: i64, within_ms: i64) -> Option<&CalendarEvent> {
        self.upcoming.iter().find(|event| {
            event
                .starts_in_ms(now_unix_ms)
                .is_some_and(|d| d <= within_ms)
        })
    }
}

/// Sort what the store returned into an agenda.
///
/// Events that ended before `now` are dropped even if the store returned them,
/// because a window query answers by overlap and "this morning's standup" is
/// not on his agenda at 4pm.
pub fn build_agenda(events: Vec<CalendarEvent>, now_unix_ms: i64) -> Agenda {
    let mut live: Vec<CalendarEvent> = events
        .into_iter()
        .filter(|event| !event.has_ended(now_unix_ms))
        .collect();
    live.sort_by(|left, right| {
        left.starts_at_unix_ms
            .cmp(&right.starts_at_unix_ms)
            .then_with(|| left.title.cmp(&right.title))
    });
    let truncated = live.len() > MAX_AGENDA_EVENTS;
    live.truncate(MAX_AGENDA_EVENTS);

    let (in_progress, upcoming): (Vec<_>, Vec<_>) = live
        .into_iter()
        .partition(|event| event.is_in_progress(now_unix_ms));

    Agenda {
        found_nothing: in_progress.is_empty() && upcoming.is_empty(),
        in_progress,
        upcoming,
        truncated,
    }
}

/// A new event, validated and ready for the calendar store.
///
/// Constructed only by [`validate_draft`], so possessing one is proof the
/// bounds were checked. The fields are owned strings rather than borrows
/// because this crosses a crate boundary into the AppleScript edge.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EventDraft {
    pub title: String,
    pub starts_at_unix_ms: i64,
    pub ends_at_unix_ms: i64,
    /// Empty when he gave none.
    pub location: String,
    /// Empty means "whichever calendar is the default". Naming one that does
    /// not exist is refused by the edge rather than silently falling back,
    /// because an event written to the wrong calendar is an event he will not
    /// find.
    pub calendar: String,
}

impl EventDraft {
    pub const fn duration_ms(&self) -> i64 {
        self.ends_at_unix_ms - self.starts_at_unix_ms
    }

    pub const fn duration_minutes(&self) -> i64 {
        self.duration_ms() / MS_PER_MINUTE
    }
}

/// Every way a calendar request can be refused before anything is written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalendarRefusal {
    HorizonOutOfRange,
    TitleEmpty,
    TitleTooLong,
    LocationTooLong,
    /// Text carrying a control character or a newline.
    ///
    /// Refused rather than stripped. Values reach AppleScript as `argv`, so
    /// this is not what stands between a title and execution — but a title
    /// containing a newline is a title something went wrong with, and a silent
    /// repair writes an event he did not ask for.
    TextNotOneLine,
    EndsBeforeItStarts,
    ZeroLength,
    TooLong,
    StartsInThePast,
    TooFarAhead,
}

impl CalendarRefusal {
    pub const fn code(self) -> &'static str {
        match self {
            Self::HorizonOutOfRange => "calendar_horizon_out_of_range",
            Self::TitleEmpty => "calendar_title_empty",
            Self::TitleTooLong => "calendar_title_too_long",
            Self::LocationTooLong => "calendar_location_too_long",
            Self::TextNotOneLine => "calendar_text_not_one_line",
            Self::EndsBeforeItStarts => "calendar_ends_before_it_starts",
            Self::ZeroLength => "calendar_zero_length",
            Self::TooLong => "calendar_event_too_long",
            Self::StartsInThePast => "calendar_starts_in_the_past",
            Self::TooFarAhead => "calendar_too_far_ahead",
        }
    }

    pub const fn message(self) -> &'static str {
        match self {
            Self::HorizonOutOfRange => {
                "I can look at a day at a time up to a fortnight ahead, not further."
            }
            Self::TitleEmpty => "An event needs a name.",
            Self::TitleTooLong => "That title is too long for a calendar entry.",
            Self::LocationTooLong => "That location is too long for a calendar entry.",
            Self::TextNotOneLine => {
                "A calendar entry's name and location have to be a single line."
            }
            Self::EndsBeforeItStarts => "That event would end before it started.",
            Self::ZeroLength => "That event has no length.",
            Self::TooLong => "That event would run longer than a day — check the times.",
            Self::StartsInThePast => "That time has already passed.",
            Self::TooFarAhead => "That is further ahead than I will book something.",
        }
    }
}

/// True when `text` is safe to put in a calendar field: non-empty of content
/// and free of control characters.
fn is_one_clean_line(text: &str) -> bool {
    !text.chars().any(|c| c.is_control())
}

/// Check a proposed event, or say exactly why not.
///
/// `now_unix_ms` is passed rather than read so this is a pure function; the
/// past check is the reason it is needed at all, and a calendar tool that will
/// happily book yesterday is a calendar tool that has misread the time.
pub fn validate_draft(
    title: &str,
    starts_at_unix_ms: i64,
    ends_at_unix_ms: i64,
    location: &str,
    calendar: &str,
    now_unix_ms: i64,
) -> Result<EventDraft, CalendarRefusal> {
    let title = title.trim();
    if title.is_empty() {
        return Err(CalendarRefusal::TitleEmpty);
    }
    if title.chars().count() > MAX_EVENT_TITLE_CHARS {
        return Err(CalendarRefusal::TitleTooLong);
    }
    let location = location.trim();
    if location.chars().count() > MAX_EVENT_LOCATION_CHARS {
        return Err(CalendarRefusal::LocationTooLong);
    }
    if !is_one_clean_line(title) || !is_one_clean_line(location) || !is_one_clean_line(calendar) {
        return Err(CalendarRefusal::TextNotOneLine);
    }
    if ends_at_unix_ms < starts_at_unix_ms {
        return Err(CalendarRefusal::EndsBeforeItStarts);
    }
    if ends_at_unix_ms == starts_at_unix_ms {
        return Err(CalendarRefusal::ZeroLength);
    }
    if ends_at_unix_ms - starts_at_unix_ms > MAX_EVENT_DURATION_MS {
        return Err(CalendarRefusal::TooLong);
    }
    if starts_at_unix_ms < now_unix_ms {
        return Err(CalendarRefusal::StartsInThePast);
    }
    if starts_at_unix_ms - now_unix_ms > MAX_EVENT_LEAD_MS {
        return Err(CalendarRefusal::TooFarAhead);
    }
    Ok(EventDraft {
        title: title.to_string(),
        starts_at_unix_ms,
        ends_at_unix_ms,
        location: location.to_string(),
        calendar: calendar.trim().to_string(),
    })
}

/// The events a draft would land on top of, soonest first.
///
/// All-day events are excluded: "Connor's birthday" spans the whole day and
/// clashes with nothing, so counting it would make every event on that date
/// report a conflict and train him to ignore the warning.
pub fn conflicts<'a>(existing: &'a [CalendarEvent], draft: &EventDraft) -> Vec<&'a CalendarEvent> {
    let mut clashes: Vec<&CalendarEvent> = existing
        .iter()
        .filter(|event| !event.all_day)
        .filter(|event| event.overlaps(draft.starts_at_unix_ms, draft.ends_at_unix_ms))
        .collect();
    clashes.sort_by_key(|event| event.starts_at_unix_ms);
    clashes
}

/// The literal event, rendered for the card the owner answers.
///
/// Here rather than in `machine_access` for the reason [`DerivedApproval`] is
/// in the kernel: this is not a machine mutation, it is the same obligation in
/// a different tier. And derived from the arguments rather than from prose the
/// planner wrote, for exactly the reason a shell command's card is — the model
/// would otherwise be describing, in a sentence, an event whose real content is
/// a time the owner never sees.
///
/// `Err` when the arguments do not describe a coherent event, which happens
/// before an approval is minted: he is never asked about a call that could not
/// have been written anyway.
pub fn create_event_approval(
    arguments: &Value,
    now_unix_ms: i64,
) -> Result<DerivedApproval, String> {
    let title = arguments
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let starts_at = arguments
        .get("starts_at_unix_ms")
        .and_then(Value::as_i64)
        .ok_or_else(|| "'starts_at_unix_ms' is required: an event needs a start".to_string())?;
    let ends_at = arguments
        .get("ends_at_unix_ms")
        .and_then(Value::as_i64)
        .ok_or_else(|| "'ends_at_unix_ms' is required: an event needs an end".to_string())?;
    let location = arguments
        .get("location")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let calendar = arguments
        .get("calendar")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let draft = validate_draft(title, starts_at, ends_at, location, calendar, now_unix_ms)
        .map_err(|refusal| refusal.message().to_string())?;

    let when = format_local_span(draft.starts_at_unix_ms, draft.ends_at_unix_ms);
    let where_ = if draft.calendar.is_empty() {
        "your default calendar".to_string()
    } else {
        format!("your '{}' calendar", draft.calendar)
    };

    let mut detail = vec![
        section("Event", &draft.title),
        section("When", &when),
        section("Calendar", &where_),
    ];
    if !draft.location.is_empty() {
        detail.push(section("Location", &draft.location));
    }
    if arguments
        .get("allow_conflict")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        // Said on the card, not only in the receipt. He is being asked to
        // approve an event that was already told it may land on top of
        // something, and that is part of what he is approving.
        detail.push(section(
            "Overlap",
            "This may be booked over something already on your calendar.",
        ));
    }

    Ok(DerivedApproval {
        proposed_action: format!("Put '{}' on {where_}", draft.title),
        consequence:
            "Creates one calendar event. It is visible to anyone who shares that calendar, and removing it is a separate action."
                .into(),
        exact_scope: format!("{} — {when}", draft.title),
        detail,
    })
}

fn section(heading: &str, body: &str) -> ApprovalDetailSection {
    ApprovalDetailSection {
        heading: heading.into(),
        kind: ApprovalDetailKind::Plain,
        body: body.into(),
    }
}

/// A start and end, in the owner's own timezone, as he would read it.
///
/// Local rather than UTC because the whole point of the card is that he can
/// check it against the time he has in his head, and "16:00Z" is not that.
fn format_local_span(starts_at_unix_ms: i64, ends_at_unix_ms: i64) -> String {
    let (Some(from), Some(to)) = (
        Local.timestamp_millis_opt(starts_at_unix_ms).single(),
        Local.timestamp_millis_opt(ends_at_unix_ms).single(),
    ) else {
        // Unreachable for any timestamp `validate_draft` admits, and still not
        // worth a panic on the path that renders an approval.
        return format!("{starts_at_unix_ms} to {ends_at_unix_ms} (unix ms)");
    };
    let minutes = (ends_at_unix_ms - starts_at_unix_ms) / MS_PER_MINUTE;
    if from.date_naive() == to.date_naive() {
        format!(
            "{} — {} ({minutes} min)",
            from.format("%a %-d %b, %H:%M"),
            to.format("%H:%M")
        )
    } else {
        format!(
            "{} — {} ({minutes} min)",
            from.format("%a %-d %b, %H:%M"),
            to.format("%a %-d %b, %H:%M")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOON: i64 = 1_764_590_400_000;

    fn event(title: &str, start: i64, end: i64) -> CalendarEvent {
        CalendarEvent {
            id: format!("id-{title}"),
            title: title.to_string(),
            calendar: "Work".into(),
            starts_at_unix_ms: start,
            ends_at_unix_ms: end,
            all_day: false,
            location: String::new(),
        }
    }

    #[test]
    fn a_window_defaults_to_one_day_and_starts_now() {
        let window = agenda_window(NOON, None).expect("one day is in range");
        assert_eq!(window.from_unix_ms, NOON);
        assert_eq!(window.to_unix_ms, NOON + MS_PER_DAY);
    }

    #[test]
    fn a_horizon_beyond_a_fortnight_is_refused() {
        assert_eq!(
            agenda_window(NOON, Some(MAX_AGENDA_HORIZON_DAYS + 1)),
            Err(CalendarRefusal::HorizonOutOfRange)
        );
        assert_eq!(
            agenda_window(NOON, Some(0)),
            Err(CalendarRefusal::HorizonOutOfRange)
        );
        assert_eq!(
            agenda_window(NOON, Some(-3)),
            Err(CalendarRefusal::HorizonOutOfRange)
        );
    }

    #[test]
    fn this_mornings_standup_is_not_on_this_afternoons_agenda() {
        let agenda = build_agenda(
            vec![
                event("standup", NOON - 4 * 3_600_000, NOON - 3 * 3_600_000),
                event("review", NOON + 3_600_000, NOON + 2 * 3_600_000),
            ],
            NOON,
        );
        assert_eq!(agenda.upcoming.len(), 1);
        assert_eq!(agenda.upcoming[0].title, "review");
        assert!(agenda.in_progress.is_empty());
        assert!(!agenda.found_nothing);
    }

    #[test]
    fn something_running_now_is_in_progress_not_upcoming() {
        let agenda = build_agenda(vec![event("pairing", NOON - 600_000, NOON + 600_000)], NOON);
        assert_eq!(agenda.in_progress.len(), 1);
        assert!(agenda.upcoming.is_empty());
        assert!(!agenda.found_nothing);
        assert!(agenda.next_up().is_none());
    }

    #[test]
    fn an_empty_day_says_so_rather_than_looking_like_a_failure() {
        let agenda = build_agenda(vec![], NOON);
        assert!(agenda.found_nothing);
        assert!(!agenda.truncated);
    }

    #[test]
    fn upcoming_is_soonest_first_whatever_order_the_store_used() {
        let agenda = build_agenda(
            vec![
                event("late", NOON + 5 * 3_600_000, NOON + 6 * 3_600_000),
                event("soon", NOON + 3_600_000, NOON + 2 * 3_600_000),
                event("middle", NOON + 3 * 3_600_000, NOON + 4 * 3_600_000),
            ],
            NOON,
        );
        let order: Vec<&str> = agenda
            .upcoming
            .iter()
            .map(|event| event.title.as_str())
            .collect();
        assert_eq!(order, ["soon", "middle", "late"]);
        assert_eq!(agenda.next_up().map(|e| e.title.as_str()), Some("soon"));
    }

    #[test]
    fn a_truncated_agenda_says_it_was_truncated() {
        let events = (0..MAX_AGENDA_EVENTS + 5)
            .map(|index| {
                let start = NOON + (index as i64 + 1) * 60_000;
                event(&format!("event-{index}"), start, start + 30_000)
            })
            .collect();
        let agenda = build_agenda(events, NOON);
        assert!(agenda.truncated);
        assert_eq!(agenda.upcoming.len(), MAX_AGENDA_EVENTS);
    }

    #[test]
    fn imminent_finds_the_call_in_eleven_minutes_and_ignores_the_one_at_five() {
        let agenda = build_agenda(
            vec![
                event("call", NOON + 11 * MS_PER_MINUTE, NOON + 41 * MS_PER_MINUTE),
                event("dinner", NOON + 5 * 3_600_000, NOON + 6 * 3_600_000),
            ],
            NOON,
        );
        let imminent = agenda
            .imminent(NOON, 15 * MS_PER_MINUTE)
            .expect("the call is inside the window");
        assert_eq!(imminent.title, "call");
        assert!(agenda.imminent(NOON, 5 * MS_PER_MINUTE).is_none());
    }

    #[test]
    fn a_valid_draft_keeps_its_trimmed_fields() {
        let draft = validate_draft(
            "  Dentist  ",
            NOON + 3_600_000,
            NOON + 3_600_000 + 30 * MS_PER_MINUTE,
            "  12 Main St ",
            " Personal ",
            NOON,
        )
        .expect("a normal event is fine");
        assert_eq!(draft.title, "Dentist");
        assert_eq!(draft.location, "12 Main St");
        assert_eq!(draft.calendar, "Personal");
        assert_eq!(draft.duration_minutes(), 30);
    }

    #[test]
    fn a_draft_is_refused_for_each_distinct_reason() {
        let start = NOON + 3_600_000;
        let cases: [(CalendarRefusal, &str, i64, i64, &str); 7] = [
            (CalendarRefusal::TitleEmpty, "   ", start, start + 1, ""),
            (
                CalendarRefusal::EndsBeforeItStarts,
                "backwards",
                start,
                start - 1,
                "",
            ),
            (CalendarRefusal::ZeroLength, "instant", start, start, ""),
            (
                CalendarRefusal::TooLong,
                "forever",
                start,
                start + MAX_EVENT_DURATION_MS + 1,
                "",
            ),
            (
                CalendarRefusal::StartsInThePast,
                "yesterday",
                NOON - 1,
                NOON + 1,
                "",
            ),
            (
                CalendarRefusal::TooFarAhead,
                "someday",
                NOON + MAX_EVENT_LEAD_MS + 1,
                NOON + MAX_EVENT_LEAD_MS + 2,
                "",
            ),
            (
                CalendarRefusal::TextNotOneLine,
                "two\nlines",
                start,
                start + 1,
                "",
            ),
        ];
        for (expected, title, from, to, location) in cases {
            assert_eq!(
                validate_draft(title, from, to, location, "", NOON),
                Err(expected),
                "{title}"
            );
        }
    }

    #[test]
    fn an_overlong_title_or_location_is_refused() {
        let start = NOON + 3_600_000;
        let long = "x".repeat(MAX_EVENT_TITLE_CHARS + 1);
        assert_eq!(
            validate_draft(&long, start, start + 1, "", "", NOON),
            Err(CalendarRefusal::TitleTooLong)
        );
        let long_place = "x".repeat(MAX_EVENT_LOCATION_CHARS + 1);
        assert_eq!(
            validate_draft("fine", start, start + 1, &long_place, "", NOON),
            Err(CalendarRefusal::LocationTooLong)
        );
    }

    #[test]
    fn back_to_back_events_do_not_count_as_a_clash() {
        let existing = vec![event("standup", NOON + 3_600_000, NOON + 2 * 3_600_000)];
        let draft = validate_draft(
            "review",
            NOON + 2 * 3_600_000,
            NOON + 3 * 3_600_000,
            "",
            "",
            NOON,
        )
        .expect("valid");
        assert!(conflicts(&existing, &draft).is_empty());
    }

    #[test]
    fn an_event_landing_on_an_existing_one_is_reported_as_a_clash() {
        let existing = vec![
            event("standup", NOON + 3_600_000, NOON + 2 * 3_600_000),
            event("lunch", NOON + 5 * 3_600_000, NOON + 6 * 3_600_000),
        ];
        let draft = validate_draft(
            "interview",
            NOON + 90 * MS_PER_MINUTE,
            NOON + 150 * MS_PER_MINUTE,
            "",
            "",
            NOON,
        )
        .expect("valid");
        let clashes = conflicts(&existing, &draft);
        assert_eq!(clashes.len(), 1);
        assert_eq!(clashes[0].title, "standup");
    }

    #[test]
    fn the_approval_card_names_the_event_and_where_it_is_going() {
        let approval = create_event_approval(
            &json!({
                "title": "Dentist",
                "starts_at_unix_ms": NOON + 3_600_000,
                "ends_at_unix_ms": NOON + 3_600_000 + 30 * MS_PER_MINUTE,
                "location": "12 Main St",
                "calendar": "Personal",
            }),
            NOON,
        )
        .expect("a normal event renders");
        assert!(approval.proposed_action.contains("Dentist"));
        assert!(approval.proposed_action.contains("Personal"));
        assert!(approval.exact_scope.contains("Dentist"));
        let headings: Vec<&str> = approval
            .detail
            .iter()
            .map(|section| section.heading.as_str())
            .collect();
        assert_eq!(headings, ["Event", "When", "Calendar", "Location"]);
        let when = &approval.detail[1].body;
        assert!(when.contains("30 min"), "{when}");
    }

    #[test]
    fn an_event_with_no_named_calendar_says_which_one_it_means() {
        let approval = create_event_approval(
            &json!({
                "title": "Call",
                "starts_at_unix_ms": NOON + 3_600_000,
                "ends_at_unix_ms": NOON + 5_400_000,
            }),
            NOON,
        )
        .expect("renders");
        assert!(approval.proposed_action.contains("default calendar"));
        // No location section, because there was no location. An approval that
        // renders an empty field teaches him to skim past empty fields.
        assert_eq!(approval.detail.len(), 3);
    }

    #[test]
    fn a_card_that_may_book_over_something_says_so_on_the_card() {
        let approval = create_event_approval(
            &json!({
                "title": "Interview",
                "starts_at_unix_ms": NOON + 3_600_000,
                "ends_at_unix_ms": NOON + 5_400_000,
                "allow_conflict": true,
            }),
            NOON,
        )
        .expect("renders");
        assert!(
            approval
                .detail
                .iter()
                .any(|section| section.heading == "Overlap")
        );
    }

    #[test]
    fn no_card_is_minted_for_an_event_that_could_not_have_been_written() {
        // The refusal reaches the caller as the refusal's own words, so he is
        // told the time has passed rather than being shown a card for it.
        let error = create_event_approval(
            &json!({
                "title": "Yesterday",
                "starts_at_unix_ms": NOON - 10_000,
                "ends_at_unix_ms": NOON - 5_000,
            }),
            NOON,
        )
        .expect_err("the past is refused");
        assert_eq!(error, CalendarRefusal::StartsInThePast.message());

        let missing = create_event_approval(&json!({"title": "No time"}), NOON)
            .expect_err("a start is required");
        assert!(missing.contains("starts_at_unix_ms"), "{missing}");
    }

    #[test]
    fn every_rendered_approval_section_is_one_the_kernel_accepts() {
        let approval = create_event_approval(
            &json!({
                "title": "Dentist",
                "starts_at_unix_ms": NOON + 3_600_000,
                "ends_at_unix_ms": NOON + 5_400_000,
                "location": "12 Main St",
                "calendar": "Personal",
                "allow_conflict": true,
            }),
            NOON,
        )
        .expect("renders");
        for section in &approval.detail {
            assert!(section.validate().is_ok(), "{}", section.heading);
        }
    }

    #[test]
    fn an_all_day_event_never_counts_as_a_clash() {
        let mut birthday = event("birthday", NOON, NOON + MS_PER_DAY);
        birthday.all_day = true;
        let draft = validate_draft(
            "interview",
            NOON + 3_600_000,
            NOON + 2 * 3_600_000,
            "",
            "",
            NOON,
        )
        .expect("valid");
        assert!(conflicts(&[birthday], &draft).is_empty());
    }
}
