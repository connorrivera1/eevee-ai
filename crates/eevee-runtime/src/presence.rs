//! Noticing that he has come back.
//!
//! # Why this is the timing organ
//!
//! The owner's complaint about Eevee was never that she says the wrong things.
//! It is that she says nothing until spoken to:
//!
//! > "I just don't like how she's nothing without me. Like she can't do a single
//! > thing unprompted."
//!
//! An assistant that speaks on a timer is a notification, and notifications get
//! muted. An assistant that speaks *when you sit back down* is a butler. Same
//! sentence, same information — the difference is entirely in whether the moment
//! was chosen by a clock or by him, and this module is the part that watches for
//! his moment.
//!
//! Everything downstream of this inherits its timing. That is why it is worth a
//! module of its own rather than an `if` in the scheduler tick.
//!
//! # What is deliberately not remarked on
//!
//! Most absences. He gets coffee, he takes a call, he stares out of the window.
//! Announcing a four-minute gap is not attentiveness, it is surveillance read
//! aloud, and it is the fastest way to make him turn the whole thing off.
//!
//! The absence record itself is HID-idle-backed and honest — it already knows
//! the difference between "not typing" and "not here" — so the only judgement
//! left here is how long is worth mentioning, and how soon after is too late to
//! bother.

use serde::{Deserialize, Serialize};

/// One recorded gap in his presence.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Absence {
    pub started_at_unix_ms: i64,
    /// `None` while he is still away.
    pub ended_at_unix_ms: Option<i64>,
}

/// The thresholds that decide whether a return is worth a sentence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReturnThresholds {
    /// Below this, his absence is not remarked on at all.
    pub min_away_ms: i64,
    /// How long after he sits down the remark is still timely.
    pub notice_window_ms: i64,
}

impl Default for ReturnThresholds {
    fn default() -> Self {
        Self {
            // Fifteen minutes. Long enough that he did something else — a
            // meeting, a meal, a walk — rather than refilled a glass. Short
            // enough that the common "gone for lunch" case lands.
            min_away_ms: 15 * 60 * 1_000,
            // Two minutes. The scheduler asks once a minute, so this catches a
            // return on the next tick or the one after, with slack for a busy
            // machine — and refuses to greet him for a return he made twenty
            // minutes ago, which would read as Eevee being confused rather
            // than attentive.
            notice_window_ms: 2 * 60 * 1_000,
        }
    }
}

/// He has just sat back down after being gone a while.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Return {
    /// Identifies the absence, so the same return is never announced twice.
    pub absence_started_at_unix_ms: i64,
    pub away_ms: i64,
}

/// Whether he has just returned from an absence worth mentioning.
///
/// `last_announced_start` is the absence already spoken about, and comparing on
/// the absence's *start* rather than on a timestamp is what makes this idempotent
/// across restarts and across two ticks landing inside the same window: an
/// absence has exactly one start, so it can be greeted exactly once.
pub fn just_returned(
    absences: &[Absence],
    now_unix_ms: i64,
    last_announced_start: Option<i64>,
    thresholds: ReturnThresholds,
) -> Option<Return> {
    absences
        .iter()
        .filter_map(|absence| {
            let ended = absence.ended_at_unix_ms?;
            let away = ended.saturating_sub(absence.started_at_unix_ms);
            Some((absence.started_at_unix_ms, ended, away))
        })
        // Still away is not back. An open absence has no end and is skipped
        // above; this drops anything that ended in the future, which a clock
        // adjustment can produce and which would otherwise look infinitely
        // recent.
        .filter(|&(_, ended, _)| ended <= now_unix_ms)
        .filter(|&(_, _, away)| away >= thresholds.min_away_ms)
        .filter(|&(_, ended, _)| now_unix_ms - ended <= thresholds.notice_window_ms)
        .filter(|&(started, _, _)| Some(started) != last_announced_start)
        // The most recent qualifying return, in case a backlog of them exists
        // after the app was asleep.
        .max_by_key(|&(started, _, _)| started)
        .map(|(started, _, away)| Return {
            absence_started_at_unix_ms: started,
            away_ms: away,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60 * 1_000;
    const NOW: i64 = 1_700_000_000_000;

    fn absence(started_minutes_ago: i64, ended_minutes_ago: i64) -> Absence {
        Absence {
            started_at_unix_ms: NOW - started_minutes_ago * MINUTE,
            ended_at_unix_ms: Some(NOW - ended_minutes_ago * MINUTE),
        }
    }

    #[test]
    fn he_went_to_lunch_and_came_back() {
        // The moment the whole feature exists for. He sits down, and roughly as
        // his hands land she says how long he was gone.
        let found = just_returned(&[absence(45, 1)], NOW, None, ReturnThresholds::default())
            .expect("a 44-minute absence ending a minute ago");
        assert_eq!(found.away_ms, 44 * MINUTE);
    }

    #[test]
    fn a_trip_to_the_kitchen_is_not_an_event() {
        // Announcing this is not attentiveness, it is surveillance read aloud,
        // and it is how a proactive assistant gets muted on day two.
        assert_eq!(
            just_returned(&[absence(5, 1)], NOW, None, ReturnThresholds::default()),
            None
        );
    }

    #[test]
    fn a_return_he_made_ages_ago_is_not_news() {
        // Twenty minutes late, this reads as Eevee being confused rather than
        // attentive — she is remarking on something he has long since forgotten.
        assert_eq!(
            just_returned(&[absence(60, 20)], NOW, None, ReturnThresholds::default()),
            None
        );
    }

    #[test]
    fn still_away_is_not_back() {
        let open = Absence {
            started_at_unix_ms: NOW - 60 * MINUTE,
            ended_at_unix_ms: None,
        };
        assert_eq!(
            just_returned(&[open], NOW, None, ReturnThresholds::default()),
            None
        );
    }

    #[test]
    fn the_same_return_is_never_greeted_twice() {
        // The tick runs every minute and the notice window is two, so without
        // this he is welcomed back twice for one lunch.
        let absences = [absence(45, 1)];
        let first = just_returned(&absences, NOW, None, ReturnThresholds::default()).unwrap();
        assert_eq!(
            just_returned(
                &absences,
                NOW,
                Some(first.absence_started_at_unix_ms),
                ReturnThresholds::default()
            ),
            None
        );
    }

    #[test]
    fn a_new_absence_is_greeted_even_after_an_earlier_one_was() {
        // Idempotence must not become amnesia: keyed on the absence, so the
        // next real return still counts.
        let earlier = absence(300, 240);
        let recent = absence(45, 1);
        let found = just_returned(
            &[earlier, recent],
            NOW,
            Some(earlier.started_at_unix_ms),
            ReturnThresholds::default(),
        )
        .expect("the recent return is a different absence");
        assert_eq!(found.absence_started_at_unix_ms, recent.started_at_unix_ms);
    }

    #[test]
    fn a_backlog_reports_the_most_recent_return_only() {
        // After the machine sleeps, several absences can land at once. He does
        // not want a history lesson; he wants the one that just happened.
        let found = just_returned(
            &[absence(400, 350), absence(50, 1), absence(200, 150)],
            NOW,
            None,
            ReturnThresholds::default(),
        )
        .expect("one qualifying return");
        assert_eq!(found.away_ms, 49 * MINUTE);
    }

    #[test]
    fn a_clock_adjustment_cannot_manufacture_a_return() {
        // An end stamped in the future would otherwise look infinitely recent
        // and greet him on every tick forever.
        let future = Absence {
            started_at_unix_ms: NOW - 60 * MINUTE,
            ended_at_unix_ms: Some(NOW + 10 * MINUTE),
        };
        assert_eq!(
            just_returned(&[future], NOW, None, ReturnThresholds::default()),
            None
        );
    }

    #[test]
    fn no_record_at_all_says_nothing() {
        assert_eq!(
            just_returned(&[], NOW, None, ReturnThresholds::default()),
            None
        );
    }
}
