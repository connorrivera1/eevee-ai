//! Things the owner asked to be told later.
//!
//! # Why this is separate from the scheduler
//!
//! `scheduling` exists and is far more capable than this: schedules, jobs,
//! misfire policies, retries, supervision. It is built to dispatch *registered
//! tools* on a timetable, with an approval path and an action digest, because
//! the thing it fires might change the world.
//!
//! A reminder does not change the world. It is a sentence the owner wanted
//! said back to him at a particular moment, and running it through a machine
//! designed for consequential dispatch would mean inventing a tool whose only
//! job is to speak, giving it a capability and an approval requirement, and
//! then explaining why "remind me to eat" needed an idempotency key.
//!
//! So this is deliberately small: a list, a due check, and the discipline about
//! *when it is acceptable to interrupt* that the rest of the system already
//! holds. Everything consequential still goes through `scheduling`.
//!
//! # What this module will not do
//!
//! It does not parse "quarter past four". Turning what he said into an instant
//! is the model's job, and it has the clock in its runtime facts; a second
//! natural-language time parser here would be a second thing to disagree with
//! the first. This takes an instant and holds it.
//!
//! It also holds no clock. Every function takes `now`, so the awkward cases —
//! a reminder that came due while the app was closed, one that came due during
//! quiet hours, one due four days ago — are ordinary tests rather than
//! something that needs a particular Tuesday to reproduce.

use serde::{Deserialize, Serialize};

/// The longest a reminder may be set for: one year.
///
/// Not a technical limit. A reminder a year out is almost always a misheard
/// number, and the failure is silent — he would never know it had been set
/// wrong until it did not arrive.
pub const MAX_LEAD_MS: u64 = 365 * 24 * 60 * 60 * 1_000;

/// How long after coming due a reminder is still worth saying out loud.
///
/// Past this it is delivered as something he missed rather than as a live
/// reminder, because "time to leave for the airport" said four hours late is
/// not a reminder, it is a taunt.
pub const STALE_AFTER_MS: u64 = 6 * 60 * 60 * 1_000;

/// The most reminders one owner may have outstanding.
///
/// A ceiling rather than a policy: it bounds what a runaway loop or a
/// misunderstood "every" can do to a list he has to read.
pub const MAX_OUTSTANDING: usize = 64;

const MAX_TEXT_CHARS: usize = 300;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: String,
    /// What to say, in his words — never rewritten here.
    pub text: String,
    pub due_at_unix_ms: u64,
    pub created_at_unix_ms: u64,
    /// Set once it has actually been said to him.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at_unix_ms: Option<u64>,
}

impl Reminder {
    pub const fn outstanding(&self) -> bool {
        self.delivered_at_unix_ms.is_none()
    }

    /// Due, and recent enough to still be worth saying as a reminder.
    pub const fn due(&self, now_unix_ms: u64) -> bool {
        self.outstanding() && now_unix_ms >= self.due_at_unix_ms
    }

    /// Came due long enough ago that it should be reported as missed.
    pub const fn stale(&self, now_unix_ms: u64) -> bool {
        self.due(now_unix_ms) && now_unix_ms.saturating_sub(self.due_at_unix_ms) > STALE_AFTER_MS
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReminderError {
    EmptyText,
    TextTooLong,
    InThePast,
    TooFarAhead,
    TooMany,
    NotFound,
}

impl ReminderError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::EmptyText => "reminder_text_missing",
            Self::TextTooLong => "reminder_text_too_long",
            Self::InThePast => "reminder_time_in_the_past",
            Self::TooFarAhead => "reminder_time_too_far_ahead",
            Self::TooMany => "reminder_list_full",
            Self::NotFound => "reminder_not_found",
        }
    }

    /// A sentence the owner can hear, saying what would fix it.
    pub fn message(&self) -> String {
        match self {
            Self::EmptyText => "A reminder needs something to say.".into(),
            Self::TextTooLong => {
                format!("A reminder has to fit in {MAX_TEXT_CHARS} characters.")
            }
            Self::InThePast => "That time has already passed.".into(),
            Self::TooFarAhead => "That is more than a year out — say the date again.".into(),
            Self::TooMany => {
                format!("There are already {MAX_OUTSTANDING} reminders waiting; clear some first.")
            }
            Self::NotFound => "There is no reminder with that id.".into(),
        }
    }
}

/// Every reminder the owner has set, delivered or not.
///
/// Delivered ones are kept rather than dropped so "did you remind me?" has an
/// answer, and so the trail shows the reminder arriving rather than merely
/// vanishing from a list.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Reminders {
    reminders: Vec<Reminder>,
    #[serde(default)]
    next_id: u64,
}

impl Reminders {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn all(&self) -> &[Reminder] {
        &self.reminders
    }

    /// Outstanding reminders, soonest first — the order he would ask for them.
    pub fn outstanding(&self) -> Vec<&Reminder> {
        let mut waiting: Vec<&Reminder> = self
            .reminders
            .iter()
            .filter(|reminder| reminder.outstanding())
            .collect();
        waiting.sort_by_key(|reminder| reminder.due_at_unix_ms);
        waiting
    }

    pub fn set(
        &mut self,
        text: &str,
        due_at_unix_ms: u64,
        now_unix_ms: u64,
    ) -> Result<Reminder, ReminderError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(ReminderError::EmptyText);
        }
        if text.chars().count() > MAX_TEXT_CHARS {
            return Err(ReminderError::TextTooLong);
        }
        // Equal is allowed: "remind me now" is odd but it is not wrong, and
        // rounding across a millisecond boundary should not be a refusal.
        if due_at_unix_ms < now_unix_ms {
            return Err(ReminderError::InThePast);
        }
        if due_at_unix_ms.saturating_sub(now_unix_ms) > MAX_LEAD_MS {
            return Err(ReminderError::TooFarAhead);
        }
        if self.outstanding().len() >= MAX_OUTSTANDING {
            return Err(ReminderError::TooMany);
        }

        self.next_id += 1;
        let reminder = Reminder {
            id: format!("reminder-{}", self.next_id),
            text: text.to_string(),
            due_at_unix_ms,
            created_at_unix_ms: now_unix_ms,
            delivered_at_unix_ms: None,
        };
        self.reminders.push(reminder.clone());
        Ok(reminder)
    }

    pub fn cancel(&mut self, id: &str) -> Result<Reminder, ReminderError> {
        let index = self
            .reminders
            .iter()
            .position(|reminder| reminder.id == id && reminder.outstanding())
            .ok_or(ReminderError::NotFound)?;
        Ok(self.reminders.remove(index))
    }

    /// The single reminder to say next, if any is due.
    ///
    /// One at a time on purpose. Three reminders coming due together should
    /// arrive as three moments he can respond to, not as one paragraph — and
    /// the speech floor upstream would drop the other two anyway.
    ///
    /// Oldest due first, so a backlog drains in the order he set it.
    pub fn next_due(&self, now_unix_ms: u64) -> Option<&Reminder> {
        self.reminders
            .iter()
            .filter(|reminder| reminder.due(now_unix_ms))
            .min_by_key(|reminder| reminder.due_at_unix_ms)
    }

    /// Mark one as said. Idempotent: delivering twice is not an error, because
    /// the caller that speaks and the caller that records are not the same.
    pub fn mark_delivered(&mut self, id: &str, now_unix_ms: u64) -> Result<(), ReminderError> {
        let reminder = self
            .reminders
            .iter_mut()
            .find(|reminder| reminder.id == id)
            .ok_or(ReminderError::NotFound)?;
        if reminder.delivered_at_unix_ms.is_none() {
            reminder.delivered_at_unix_ms = Some(now_unix_ms);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;
    const MINUTE: u64 = 60_000;

    #[test]
    fn a_reminder_is_due_at_its_time_and_not_before() {
        let mut reminders = Reminders::new();
        reminders
            .set("call the dentist", NOW + 10 * MINUTE, NOW)
            .unwrap();

        assert!(reminders.next_due(NOW).is_none());
        assert!(reminders.next_due(NOW + 9 * MINUTE).is_none());
        assert_eq!(
            reminders
                .next_due(NOW + 10 * MINUTE)
                .map(|r| r.text.as_str()),
            Some("call the dentist")
        );
    }

    #[test]
    fn a_backlog_drains_oldest_first() {
        // He closed the laptop for a day. Three reminders came due while it was
        // shut, and they should arrive in the order he set them rather than in
        // whatever order the list happens to hold.
        let mut reminders = Reminders::new();
        reminders.set("second", NOW + 2 * MINUTE, NOW).unwrap();
        reminders.set("first", NOW + MINUTE, NOW).unwrap();
        reminders.set("third", NOW + 3 * MINUTE, NOW).unwrap();

        let later = NOW + 10 * MINUTE;
        assert_eq!(reminders.next_due(later).unwrap().text, "first");
    }

    #[test]
    fn delivering_one_lets_the_next_through() {
        let mut reminders = Reminders::new();
        let first = reminders.set("first", NOW + MINUTE, NOW).unwrap();
        reminders.set("second", NOW + 2 * MINUTE, NOW).unwrap();

        let later = NOW + 5 * MINUTE;
        reminders.mark_delivered(&first.id, later).unwrap();

        assert_eq!(reminders.next_due(later).unwrap().text, "second");
    }

    #[test]
    fn delivering_twice_is_not_an_error() {
        // The path that speaks and the path that records are not the same, and
        // a retry must not turn into a failure he hears about.
        let mut reminders = Reminders::new();
        let reminder = reminders.set("eat something", NOW + MINUTE, NOW).unwrap();

        reminders
            .mark_delivered(&reminder.id, NOW + MINUTE)
            .unwrap();
        reminders
            .mark_delivered(&reminder.id, NOW + 2 * MINUTE)
            .unwrap();

        // And the first delivery time is the one kept.
        let stored = &reminders.all()[0];
        assert_eq!(stored.delivered_at_unix_ms, Some(NOW + MINUTE));
    }

    #[test]
    fn one_that_came_due_hours_ago_is_marked_stale() {
        // "Time to leave for the airport", said four hours late, is not a
        // reminder. The caller needs to be able to phrase it as something he
        // missed, so the distinction lives here rather than in a sentence.
        let mut reminders = Reminders::new();
        reminders
            .set("leave for the airport", NOW + MINUTE, NOW)
            .unwrap();

        let just_late = NOW + MINUTE + STALE_AFTER_MS;
        assert!(!reminders.all()[0].stale(just_late));

        let very_late = NOW + MINUTE + STALE_AFTER_MS + 1;
        assert!(reminders.all()[0].stale(very_late));
        // Still due — stale reminders are reported, never silently dropped.
        assert!(reminders.next_due(very_late).is_some());
    }

    #[test]
    fn a_time_that_has_passed_is_refused_rather_than_fired_immediately() {
        let mut reminders = Reminders::new();
        let refusal = reminders.set("too late", NOW - 1, NOW).unwrap_err();
        assert_eq!(refusal, ReminderError::InThePast);
        assert!(reminders.all().is_empty());
    }

    #[test]
    fn a_year_out_is_refused_because_it_is_almost_always_a_misheard_number() {
        let mut reminders = Reminders::new();
        assert!(reminders.set("ok", NOW + MAX_LEAD_MS, NOW).is_ok());
        assert_eq!(
            reminders.set("no", NOW + MAX_LEAD_MS + 1, NOW).unwrap_err(),
            ReminderError::TooFarAhead
        );
    }

    #[test]
    fn empty_and_oversized_text_are_both_refused() {
        let mut reminders = Reminders::new();
        assert_eq!(
            reminders.set("   ", NOW + MINUTE, NOW).unwrap_err(),
            ReminderError::EmptyText
        );
        let long = "x".repeat(MAX_TEXT_CHARS + 1);
        assert_eq!(
            reminders.set(&long, NOW + MINUTE, NOW).unwrap_err(),
            ReminderError::TextTooLong
        );
    }

    #[test]
    fn the_list_has_a_ceiling_a_runaway_loop_cannot_pass() {
        let mut reminders = Reminders::new();
        for index in 0..MAX_OUTSTANDING {
            reminders
                .set(&format!("reminder {index}"), NOW + MINUTE, NOW)
                .unwrap();
        }
        assert_eq!(
            reminders
                .set("one too many", NOW + MINUTE, NOW)
                .unwrap_err(),
            ReminderError::TooMany
        );

        // Cancelling one makes room again — the ceiling counts what is
        // outstanding, not what has ever existed.
        let id = reminders.outstanding()[0].id.clone();
        reminders.cancel(&id).unwrap();
        assert!(reminders.set("room now", NOW + MINUTE, NOW).is_ok());
    }

    #[test]
    fn cancelling_removes_it_and_cancelling_again_says_so() {
        let mut reminders = Reminders::new();
        let reminder = reminders.set("never mind", NOW + MINUTE, NOW).unwrap();

        assert_eq!(reminders.cancel(&reminder.id).unwrap().text, "never mind");
        assert_eq!(
            reminders.cancel(&reminder.id).unwrap_err(),
            ReminderError::NotFound
        );
        assert!(reminders.next_due(NOW + MINUTE).is_none());
    }

    #[test]
    fn outstanding_is_ordered_by_when_it_is_due() {
        let mut reminders = Reminders::new();
        reminders.set("last", NOW + 30 * MINUTE, NOW).unwrap();
        reminders.set("first", NOW + MINUTE, NOW).unwrap();
        reminders.set("middle", NOW + 10 * MINUTE, NOW).unwrap();

        let order: Vec<&str> = reminders
            .outstanding()
            .iter()
            .map(|reminder| reminder.text.as_str())
            .collect();
        assert_eq!(order, ["first", "middle", "last"]);
    }

    #[test]
    fn a_delivered_reminder_is_kept_so_did_you_remind_me_has_an_answer() {
        let mut reminders = Reminders::new();
        let reminder = reminders.set("stand up", NOW + MINUTE, NOW).unwrap();
        reminders
            .mark_delivered(&reminder.id, NOW + MINUTE)
            .unwrap();

        assert_eq!(reminders.outstanding().len(), 0);
        assert_eq!(reminders.all().len(), 1, "delivered is not deleted");
    }

    #[test]
    fn ids_are_never_reused_after_a_cancellation() {
        // Reusing an id would let a cancelled reminder's id cancel its
        // replacement — the kind of bug that only shows up as a reminder that
        // silently never arrived.
        let mut reminders = Reminders::new();
        let first = reminders.set("first", NOW + MINUTE, NOW).unwrap();
        reminders.cancel(&first.id).unwrap();
        let second = reminders.set("second", NOW + MINUTE, NOW).unwrap();

        assert_ne!(first.id, second.id);
    }
}
