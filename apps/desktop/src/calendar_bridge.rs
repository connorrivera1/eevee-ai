//! The EventKit edge for the calendar tools.
//!
//! `eevee_runtime::calendar` owns every decision — which events are still
//! ahead, whether a proposed one collides with something, what the owner is
//! shown before it is written. This module owns only the part that has to talk
//! to macOS, and mirrors the split `media` and `outside_world` use: the
//! judgement is testable, and this is the bit that cannot be.
//!
//! # Why EventKit and not AppleScript
//!
//! `tell application "Calendar"` launches Calendar.app. `media_control` refuses
//! to do that to a music player — "next track must never be the reason Spotify
//! appears on his screen" — and the same rule applies with more force here,
//! because the agenda is read on a schedule rather than only when he asks. An
//! assistant that raises a window every time it checks his day is worse than
//! one that cannot check it.
//!
//! EventKit reads the same store with no application at all. The cost is a TCC
//! grant, which is a one-time prompt he answers — and which this module reports
//! honestly when it is missing, rather than reporting an empty calendar. Those
//! two are the same bytes and completely different facts: "you have nothing on"
//! is the more dangerous of the two to get wrong.
//!
//! # Nothing here decides anything
//!
//! Every bound, every refusal and every ordering rule lives in the runtime
//! crate. What this module adds is a read of the store, a write to it, and the
//! conversion between `NSDate` and unix milliseconds.

use eevee_runtime::calendar::{
    AgendaWindow, CalendarEvent, EventDraft, MAX_AGENDA_EVENTS, build_agenda, conflicts,
};
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_event_kit::{
    EKAuthorizationStatus, EKCalendar, EKEntityType, EKEvent, EKEventStore, EKSpan,
};
use objc2_foundation::{NSDate, NSString};
use std::sync::mpsc;
use std::time::Duration;

/// How long the access prompt may take before this gives up waiting.
///
/// The prompt is modal and he may not be at the machine, so this is not "how
/// long until he decides" — it is how long before Eevee stops holding a tool
/// call open. Reporting "I still don't have calendar access" after thirty
/// seconds is a true answer; hanging forever is not an answer at all.
const ACCESS_PROMPT_TIMEOUT: Duration = Duration::from_secs(30);

/// Why a calendar request could not be served, as opposed to having found
/// nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CalendarAccess {
    /// He has not been asked yet, and the prompt did not come back in time.
    NotDetermined,
    /// He said no, or an administrator did.
    Denied,
    /// Granted for writing only — enough to add an event, not enough to read
    /// his day. Distinct from `Denied` because the remedy is different and
    /// because a write-only grant is a state EventKit really does hand out.
    WriteOnly,
}

impl CalendarAccess {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::NotDetermined => "calendar_access_not_granted",
            Self::Denied => "calendar_access_denied",
            Self::WriteOnly => "calendar_access_write_only",
        }
    }

    /// Facts for the model, never dialogue for the speaker.
    ///
    /// These were written in Eevee's first person — "I don't have access to
    /// your calendar yet" — and a model handed a pre-written first-person
    /// sentence as a tool result tends to repeat it near-verbatim, which is
    /// how a "fact she rephrases" quietly becomes a canned line he hears the
    /// same way every time. Third person leaves her nothing to parrot: she
    /// has to say it herself, which is the entire register.
    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::NotDetermined => {
                "calendar access has not been granted yet; macOS shows the permission prompt on the first read"
            }
            Self::Denied => {
                "calendar access is denied; the owner can change it in System Settings under Privacy & Security"
            }
            Self::WriteOnly => {
                "calendar access is write-only: events can be added but the agenda cannot be read"
            }
        }
    }
}

/// What the health panel should say about the grant.
///
/// Three answers rather than two, because "nobody has asked EventKit yet" and
/// "he said no" are different facts, and only one of them is a fault.
///
/// # Why the distinction had to exist
///
/// `NotDetermined` is not a broken calendar. It is the state this app sits in
/// after every single reinstall, because the bundle is ad-hoc signed and TCC
/// pins its grants to the CDHash — a new build is a new app, and the grant he
/// gave the last one is gone. The unified log for 2026-08-06 has him answering
/// the same dialog four times before lunch (11:30, 12:25, 12:39, 13:18), each
/// one a few seconds after `Requesting full access to events`, each one
/// returning `Access request result: 3`. `GATEWAY-DIAGNOSIS.md` and
/// `script/create-signing-identity.sh` are about this and it is not fixable
/// here.
///
/// What IS fixable here is what the health poll did with it. Reporting
/// `NotDetermined` as offline meant a healthy→offline transition, and the
/// self-watch dispatches a repair deputy at those — so every reinstall woke a
/// job whose objective was to fix a permission dialog. A deputy cannot click a
/// permission dialog. It spent the two-hour repair slot and a work notice
/// telling him the calendar had broken, when what had actually happened was
/// that nothing had asked yet.
///
/// So `Unresolved` maps to `Degraded`, the state the self-watch deliberately
/// leaves alone — "usually a grant or a credential mid-flight", which is
/// exactly what this is. The row still reads amber; nobody is woken over it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CalendarHealth {
    /// Full access. Her agenda reads work.
    Granted,
    /// Nothing in this process has asked yet, so the grant is not knowable
    /// without raising a prompt — which a health poll must never do.
    Unresolved(&'static str),
    /// Refused outright, or granted too narrowly to read his day. A real fault
    /// with a real remedy, and the only one worth reporting as offline.
    Refused(&'static str),
}

/// A live connection to the owner's calendar store.
///
/// Holds the `EKEventStore` rather than making one per call: constructing one
/// is cheap but not free, and more importantly the store is what caches the
/// authorization the owner granted.
#[derive(Debug)]
pub(crate) struct CalendarStore {
    store: Retained<EKEventStore>,
}

// SAFETY: `EKEventStore` is documented as safe to use from any thread, and this
// wrapper hands out no interior references to Objective-C objects — every
// method converts what it read into plain Rust values before returning. The
// `Retained` pointer itself is atomically refcounted.
unsafe impl Send for CalendarStore {}
unsafe impl Sync for CalendarStore {}

impl CalendarStore {
    pub(crate) fn new() -> Self {
        Self {
            // SAFETY: `-[EKEventStore init]` takes no arguments and has no
            // preconditions beyond being sent to a fresh allocation.
            store: unsafe { EKEventStore::init(EKEventStore::alloc()) },
        }
    }

    /// Make sure reading is allowed, asking the owner once if he has never been
    /// asked.
    ///
    /// Returns `Ok(())` only for full access. Write-only is reported as its own
    /// refusal rather than being treated as a grant, because an agenda read
    /// under a write-only grant comes back empty — which would have Eevee tell
    /// him his day is clear when she simply cannot see it.
    fn ensure_read_access(&self) -> Result<(), CalendarAccess> {
        match Self::status() {
            EKAuthorizationStatus::FullAccess => return Ok(()),
            EKAuthorizationStatus::Denied | EKAuthorizationStatus::Restricted => {
                return Err(CalendarAccess::Denied);
            }
            EKAuthorizationStatus::WriteOnly => return Err(CalendarAccess::WriteOnly),
            _ => {}
        }

        self.request_full_access();

        match Self::status() {
            EKAuthorizationStatus::FullAccess => Ok(()),
            EKAuthorizationStatus::WriteOnly => Err(CalendarAccess::WriteOnly),
            EKAuthorizationStatus::Denied | EKAuthorizationStatus::Restricted => {
                Err(CalendarAccess::Denied)
            }
            _ => Err(CalendarAccess::NotDetermined),
        }
    }

    /// The grant as the health panel should describe it, without prompting.
    ///
    /// Deliberately read-only: `ensure_read_access` can raise the system
    /// prompt, and a HEALTH CHECK that pops a permission dialog every poll is
    /// how an owner learns to click prompts without reading them. This only
    /// reports; the prompt belongs to the first real agenda read.
    pub(crate) fn health() -> CalendarHealth {
        Self::health_for(Self::status())
    }

    /// The grant as a refusal code, without prompting. `None` is full access.
    ///
    /// The calendar surface's background fetch reads this on every refresh:
    /// it must know whether the grid can be filled without EVER raising the
    /// system prompt from a timer — the prompt is reserved for the owner's own
    /// deliberate opening of the calendar (`ensure_read_access`, below).
    pub(crate) fn current_access() -> Option<CalendarAccess> {
        match Self::status() {
            EKAuthorizationStatus::FullAccess => None,
            EKAuthorizationStatus::WriteOnly => Some(CalendarAccess::WriteOnly),
            EKAuthorizationStatus::Denied | EKAuthorizationStatus::Restricted => {
                Some(CalendarAccess::Denied)
            }
            _ => Some(CalendarAccess::NotDetermined),
        }
    }

    /// Deliberately raise the prompt, as the one legitimate caller's act.
    ///
    /// Thin veneer over `ensure_read_access` so the surface-opening command
    /// can ask on the owner's behalf without also fetching anything.
    pub(crate) fn request_read_access(&self) -> Result<(), CalendarAccess> {
        self.ensure_read_access()
    }

    /// The mapping on its own, so the part with a decision in it is testable
    /// while the part that talks to EventKit is not.
    fn health_for(status: EKAuthorizationStatus) -> CalendarHealth {
        match status {
            EKAuthorizationStatus::FullAccess => CalendarHealth::Granted,
            EKAuthorizationStatus::WriteOnly => {
                CalendarHealth::Refused("Calendar access is write-only, so she cannot see his day")
            }
            EKAuthorizationStatus::Denied | EKAuthorizationStatus::Restricted => {
                CalendarHealth::Refused("Calendar access was denied in System Settings > Privacy")
            }
            _ => CalendarHealth::Unresolved(
                "Calendar access is unresolved until the first agenda read asks for it",
            ),
        }
    }

    fn status() -> EKAuthorizationStatus {
        // SAFETY: a class method over a plain enum argument, with no
        // preconditions.
        unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) }
    }

    /// Raise the system prompt and wait, bounded, for an answer.
    ///
    /// The completion block fires on a queue EventKit owns rather than on the
    /// caller's thread, so this blocks on a channel instead of spinning a run
    /// loop. Timing out is not treated as a denial — the status is re-read
    /// afterwards, so a grant that arrives late is still seen by the next call.
    fn request_full_access(&self) {
        let (sender, receiver) = mpsc::channel::<bool>();
        let completion = block2::RcBlock::new(
            move |granted: objc2::runtime::Bool, _error: *mut objc2_foundation::NSError| {
                // The receiver is gone if this call already timed out. That is a
                // normal outcome here and not an error worth reporting: the
                // authoritative answer is the status re-read, not this block.
                let _ = sender.send(granted.as_bool());
            },
        );
        // SAFETY: the block matches the documented completion signature
        // `(BOOL, NSError *)` and `RcBlock` keeps it alive until EventKit
        // releases it, which outlives this frame.
        unsafe {
            self.store
                .requestFullAccessToEventsWithCompletion(block2::RcBlock::as_ptr(&completion));
        }
        let _ = receiver.recv_timeout(ACCESS_PROMPT_TIMEOUT);
    }

    /// Every event overlapping `window`, converted out of EventKit.
    pub(crate) fn events_in(
        &self,
        window: AgendaWindow,
    ) -> Result<Vec<CalendarEvent>, CalendarAccess> {
        self.ensure_read_access()?;

        let from = ns_date(window.from_unix_ms);
        let to = ns_date(window.to_unix_ms);
        // SAFETY: both dates are live for the call, and `None` calendars means
        // "every calendar", which is what an agenda wants.
        let predicate = unsafe {
            self.store
                .predicateForEventsWithStartDate_endDate_calendars(&from, &to, None)
        };
        // SAFETY: the predicate came from EventKit's own factory above, which
        // is the documented precondition for this call.
        let matched = unsafe { self.store.eventsMatchingPredicate(&predicate) };

        // Bounded here as well as in `build_agenda`. A pathological week should
        // not become a pathological allocation on the way to being truncated,
        // and taking more than the runtime will keep buys nothing.
        Ok(matched
            .iter()
            .take(MAX_AGENDA_EVENTS.saturating_mul(4))
            .map(|event| read_event(&event))
            .collect())
    }

    /// Write one event, refusing a clash unless the owner allowed it.
    ///
    /// The conflict check reads the store again rather than trusting whatever
    /// the planner saw earlier: minutes can pass between an agenda read, an
    /// approval and this call, and the point of the check is that it is true at
    /// the moment of writing.
    pub(crate) fn create(
        &self,
        draft: &EventDraft,
        allow_conflict: bool,
    ) -> Result<CreatedEvent, CalendarWriteFailure> {
        self.ensure_read_access()
            .map_err(CalendarWriteFailure::Access)?;

        let existing = self
            .events_in(AgendaWindow {
                from_unix_ms: draft.starts_at_unix_ms,
                to_unix_ms: draft.ends_at_unix_ms,
            })
            .map_err(CalendarWriteFailure::Access)?;
        let clashes = conflicts(&existing, draft);
        if !clashes.is_empty() && !allow_conflict {
            return Err(CalendarWriteFailure::Conflict(
                clashes.into_iter().cloned().collect(),
            ));
        }
        let wrote_over: Vec<CalendarEvent> = clashes.into_iter().cloned().collect();

        // SAFETY: every call below is a plain accessor on an object this
        // function owns, with arguments that live across the call.
        unsafe {
            let event = EKEvent::eventWithEventStore(&self.store);
            event.setTitle(Some(&NSString::from_str(&draft.title)));
            event.setStartDate(Some(&ns_date(draft.starts_at_unix_ms)));
            event.setEndDate(Some(&ns_date(draft.ends_at_unix_ms)));
            if !draft.location.is_empty() {
                event.setLocation(Some(&NSString::from_str(&draft.location)));
            }

            let calendar = self.calendar_for(&draft.calendar)?;
            event.setCalendar(Some(&calendar));

            self.store
                .saveEvent_span_error(&event, EKSpan::ThisEvent)
                .map_err(|error| {
                    CalendarWriteFailure::Store(error.localizedDescription().to_string())
                })?;

            Ok(CreatedEvent {
                id: event
                    .eventIdentifier()
                    .map(|id| id.to_string())
                    .unwrap_or_default(),
                calendar: calendar.title().to_string(),
                wrote_over,
            })
        }
    }

    /// Remove one event by the identifier the agenda read handed out.
    ///
    /// Exists because the morning of 2026-08-08 proved its absence: a
    /// mis-created event sat on the owner's calendar, Eevee had create and
    /// agenda but no delete, and the honest sentence she was left with was
    /// "I can't remove it" — over a card her own tool had written. By id
    /// only, never by title: a title match is how somebody else's identically
    /// named event disappears.
    ///
    /// An id that resolves to nothing reports `was_present: false` rather
    /// than failing — the caller's goal is "this event does not exist", and
    /// finding it already gone is that goal met, said honestly.
    pub(crate) fn delete(&self, event_id: &str) -> Result<DeletedEvent, CalendarWriteFailure> {
        self.ensure_read_access()
            .map_err(CalendarWriteFailure::Access)?;
        // SAFETY: plain accessors on objects this function owns; the id
        // string lives across the lookup call.
        unsafe {
            let Some(event) = self
                .store
                .eventWithIdentifier(&NSString::from_str(event_id))
            else {
                return Ok(DeletedEvent {
                    id: event_id.to_string(),
                    title: String::new(),
                    was_present: false,
                });
            };
            let title = event.title().to_string();
            self.store
                .removeEvent_span_error(&event, EKSpan::ThisEvent)
                .map_err(|error| {
                    CalendarWriteFailure::Store(error.localizedDescription().to_string())
                })?;
            Ok(DeletedEvent {
                id: event_id.to_string(),
                title,
                was_present: true,
            })
        }
    }

    /// The calendar to write to: the one he named, or the default.
    ///
    /// A named calendar that does not exist is refused rather than silently
    /// falling back to the default. An event in the wrong calendar is an event
    /// he will not find, and "I put it in Work" when it went somewhere else is
    /// the kind of quiet wrongness that costs trust in the whole feature.
    unsafe fn calendar_for(
        &self,
        named: &str,
    ) -> Result<Retained<EKCalendar>, CalendarWriteFailure> {
        // SAFETY: the caller is inside an `unsafe` block for the same reasons;
        // both calls are plain accessors.
        unsafe {
            if named.is_empty() {
                return self
                    .store
                    .defaultCalendarForNewEvents()
                    .ok_or(CalendarWriteFailure::NoDefaultCalendar);
            }
            let writable = self
                .store
                .calendarsForEntityType(EKEntityType::Event)
                .iter()
                .find(|calendar| {
                    calendar.title().to_string().eq_ignore_ascii_case(named)
                        && calendar.allowsContentModifications()
                });
            writable.ok_or_else(|| CalendarWriteFailure::NoSuchCalendar(named.to_string()))
        }
    }
}

/// What a successful write produced.
#[derive(Clone, Debug)]
pub(crate) struct CreatedEvent {
    pub id: String,
    pub calendar: String,
    /// What it landed on top of, when the owner allowed the overlap. Empty
    /// otherwise, and reported either way — an approved clash is still a clash
    /// he should hear about.
    pub wrote_over: Vec<CalendarEvent>,
}

/// What a removal found and did.
#[derive(Clone, Debug)]
pub(crate) struct DeletedEvent {
    pub id: String,
    /// The title it had, for the receipt; empty when it was already gone.
    pub title: String,
    /// False when the id resolved to nothing — already gone counts as done.
    pub was_present: bool,
}

/// Why an event was not written.
#[derive(Clone, Debug)]
pub(crate) enum CalendarWriteFailure {
    Access(CalendarAccess),
    /// It would land on these, and nobody said that was alright.
    Conflict(Vec<CalendarEvent>),
    NoSuchCalendar(String),
    NoDefaultCalendar,
    /// EventKit refused the save, in its own words.
    Store(String),
}

impl CalendarWriteFailure {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Access(access) => access.code(),
            Self::Conflict(_) => "calendar_conflict",
            Self::NoSuchCalendar(_) => "calendar_no_such_calendar",
            Self::NoDefaultCalendar => "calendar_no_default_calendar",
            Self::Store(_) => "calendar_store_refused",
        }
    }

    pub(crate) fn message(&self) -> String {
        match self {
            Self::Access(access) => access.message().to_string(),
            Self::Conflict(clashes) => {
                let names: Vec<&str> = clashes
                    .iter()
                    .map(|event| event.title.as_str())
                    .take(3)
                    .collect();
                format!(
                    "That lands on top of {}. Say so explicitly if you want it booked anyway.",
                    names.join(", ")
                )
            }
            Self::NoSuchCalendar(named) => {
                format!("You have no calendar called '{named}' that I can write to.")
            }
            Self::NoDefaultCalendar => {
                "There's no default calendar set for new events on this Mac.".into()
            }
            Self::Store(detail) => format!("The calendar wouldn't take that event: {detail}"),
        }
    }
}

/// One EventKit event, as the runtime's own record.
fn read_event(event: &EKEvent) -> CalendarEvent {
    // SAFETY: every call is a plain accessor on a live event.
    unsafe {
        CalendarEvent {
            id: event
                .eventIdentifier()
                .map(|id| id.to_string())
                .unwrap_or_default(),
            title: event.title().to_string(),
            calendar: event
                .calendar()
                .map(|calendar| calendar.title().to_string())
                .unwrap_or_default(),
            starts_at_unix_ms: unix_ms(&event.startDate()),
            ends_at_unix_ms: unix_ms(&event.endDate()),
            all_day: event.isAllDay(),
            location: event
                .location()
                .map(|location| location.to_string())
                .unwrap_or_default(),
        }
    }
}

fn ns_date(unix_ms: i64) -> Retained<NSDate> {
    NSDate::dateWithTimeIntervalSince1970(unix_ms as f64 / 1_000.0)
}

fn unix_ms(date: &NSDate) -> i64 {
    (date.timeIntervalSince1970() * 1_000.0).round() as i64
}

/// The agenda, ready for the tool receipt.
pub(crate) fn agenda(
    store: &CalendarStore,
    window: AgendaWindow,
    now_unix_ms: i64,
) -> Result<eevee_runtime::calendar::Agenda, CalendarAccess> {
    Ok(build_agenda(store.events_in(window)?, now_unix_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The regression this file was opened for.
    ///
    /// "Not determined" means nobody has asked yet — the state every ad-hoc
    /// reinstall puts this app back into. Calling it a fault sent a repair
    /// deputy after a permission dialog, which no deputy can answer.
    #[test]
    fn a_grant_nobody_has_asked_for_yet_is_not_a_fault() {
        assert_eq!(
            CalendarStore::health_for(EKAuthorizationStatus::NotDetermined),
            CalendarHealth::Unresolved(
                "Calendar access is unresolved until the first agenda read asks for it"
            )
        );
    }

    #[test]
    fn full_access_is_the_only_healthy_answer() {
        assert_eq!(
            CalendarStore::health_for(EKAuthorizationStatus::FullAccess),
            CalendarHealth::Granted
        );
    }

    /// The three that are real faults, kept apart because the remedies differ:
    /// a write-only grant is widened, a denial is reversed in System Settings,
    /// and a restriction is somebody else's policy.
    #[test]
    fn a_refusal_is_still_reported_as_a_refusal() {
        for status in [
            EKAuthorizationStatus::Denied,
            EKAuthorizationStatus::Restricted,
            EKAuthorizationStatus::WriteOnly,
        ] {
            assert!(
                matches!(
                    CalendarStore::health_for(status),
                    CalendarHealth::Refused(_)
                ),
                "{status:?} should still read as a refusal"
            );
        }
    }

    /// Write-only says why, rather than sharing the denial's wording: he can
    /// see the row without opening anything, and the two need different fixes.
    #[test]
    fn write_only_says_she_cannot_see_his_day() {
        assert_eq!(
            CalendarStore::health_for(EKAuthorizationStatus::WriteOnly),
            CalendarHealth::Refused("Calendar access is write-only, so she cannot see his day")
        );
    }
}
