//! Noticing what he does repeatedly, and what he has stopped doing.
//!
//! # Why this exists
//!
//! From his JARVIS list: she should notice patterns in his behaviour — "you
//! start something new most Sundays". She was trained to say things like that
//! and nothing has ever looked across more than a single tick, so the only way
//! she could have produced one was by inventing it.
//!
//! An invented pattern is worse than no pattern. "You always do X on Tuesdays"
//! when he does not is the exact failure that makes someone stop believing the
//! true ones, and every observation she makes after it gets discounted.
//!
//! # The bar for saying anything
//!
//! Three rules, all of them about evidence:
//!
//! 1. **Four occurrences, spanning three weeks.** Twice is a coincidence and
//!    a fortnight is a sprint. Neither is a habit.
//! 2. **Concentrated, not merely present.** Working on something on four
//!    Sundays means nothing if he also worked on it on four of every other
//!    day. The claim is that the day is unusual, so the day has to be unusual.
//! 3. **Said once.** A habit does not become news again next week.
//!
//! # The more useful half is the absence
//!
//! "You start things on Sundays" is a party trick. "You have not opened
//! Meridian in eleven days, and before that it was daily" is the one that
//! actually helps, because it is the shape of something quietly dropped — and
//! the thing he loses work to is not forgetting a task, it is a whole project
//! going quiet without a decision ever being made about it.

/// How many times something has to happen before it is a habit.
pub const ENOUGH_TIMES: usize = 4;

/// How long the evidence has to span. A fortnight is a sprint, not a habit.
pub const ENOUGH_WEEKS: i64 = 3;

/// How much of the activity has to fall on one day for the day to be the point.
///
/// Half. With seven days available, chance puts about one in seven there; half
/// is a real concentration and still reachable by someone with a routine rather
/// than a rule.
pub const CONCENTRATION: f64 = 0.5;

/// A session of his, flattened to the two things a pattern needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sitting {
    /// What he was in — an app, or a project when that is knowable.
    pub subject: String,
    pub started_at_unix_ms: i64,
}

/// Something true about how he works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// He does this mostly on one day of the week.
    OnACertainDay {
        subject: String,
        day: &'static str,
        times: usize,
    },
    /// He used to do this regularly and has not for a while.
    GoneQuiet {
        subject: String,
        days_since: i64,
        was_every_days: i64,
    },
}

impl Pattern {
    /// The observation, as a fact she has to phrase herself.
    ///
    /// Same rule as everywhere else: a sentence written here is a sentence said
    /// identically forever, and this one would be said about his habits, which
    /// is the least forgivable place to sound like a machine.
    pub fn observed(&self) -> String {
        match self {
            Pattern::OnACertainDay {
                subject,
                day,
                times,
            } => format!(
                "he works on {subject} mostly on {day}s — {times} times now, and \
                 hardly ever on other days. Mention it only if it is useful right \
                 now; a habit is not news."
            ),
            Pattern::GoneQuiet {
                subject,
                days_since,
                was_every_days,
            } => format!(
                "{subject} has had nothing for {days_since} days, and before that \
                 he was in it about every {was_every_days} days. Ask whether it is \
                 parked on purpose — do not assume it was forgotten."
            ),
        }
    }

    /// What identifies this pattern, so it is not said twice.
    pub fn key(&self) -> String {
        match self {
            Pattern::OnACertainDay { subject, day, .. } => format!("day:{subject}:{day}"),
            Pattern::GoneQuiet { subject, .. } => format!("quiet:{subject}"),
        }
    }
}

const DAYS: [&str; 7] = [
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
];

/// Which day of the week a moment falls on.
///
/// The epoch was a Thursday, which is why the table starts there. Local time is
/// deliberately not consulted: a pattern is about which day he *feels* he is
/// in, and for anything at this resolution the difference never changes the
/// answer often enough to be worth a timezone dependency.
fn weekday(unix_ms: i64) -> &'static str {
    let days = unix_ms.div_euclid(86_400_000);
    DAYS[days.rem_euclid(7) as usize]
}

/// Everything worth saying about how he has been working.
///
/// Takes the whole history at once rather than a tick: that is the entire point
/// of the module, and the reason nothing like it could exist inside the
/// initiative loop's per-pass view.
pub fn found_in(sittings: &[Sitting], now_unix_ms: i64) -> Vec<Pattern> {
    let mut patterns = Vec::new();
    let mut subjects: Vec<&str> = sittings.iter().map(|s| s.subject.as_str()).collect();
    subjects.sort_unstable();
    subjects.dedup();

    for subject in subjects {
        let mut his: Vec<&Sitting> = sittings
            .iter()
            .filter(|sitting| sitting.subject == subject)
            .collect();
        his.sort_by_key(|sitting| sitting.started_at_unix_ms);
        if his.len() < ENOUGH_TIMES {
            continue;
        }
        let first = his[0].started_at_unix_ms;
        let last = his[his.len() - 1].started_at_unix_ms;
        if last - first < ENOUGH_WEEKS * 7 * 86_400_000 {
            continue;
        }

        // Concentrated on one weekday?
        let mut tally: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for sitting in &his {
            *tally
                .entry(weekday(sitting.started_at_unix_ms))
                .or_default() += 1;
        }
        if let Some((day, times)) = tally.iter().max_by_key(|(_, times)| **times)
            && *times >= ENOUGH_TIMES
            && (*times as f64) / (his.len() as f64) >= CONCENTRATION
        {
            {
                patterns.push(Pattern::OnACertainDay {
                    subject: subject.to_string(),
                    day: DAYS
                        .iter()
                        .find(|known| *known == day)
                        .copied()
                        .unwrap_or(day),
                    times: *times,
                });
            }
        }

        // Was regular, then stopped.
        //
        // Measured against HIS OWN rhythm rather than a fixed number of days:
        // something he touched daily going quiet for a week is a real change,
        // and something he touched monthly doing the same is a Tuesday.
        let span_days = (last - first) / 86_400_000;
        let every = (span_days / (his.len() as i64 - 1).max(1)).max(1);
        let silent_days = (now_unix_ms - last) / 86_400_000;
        if silent_days >= every * 4 && silent_days >= 7 {
            patterns.push(Pattern::GoneQuiet {
                subject: subject.to_string(),
                days_since: silent_days,
                was_every_days: every,
            });
        }
    }
    patterns
}

/// What she has already pointed out, so a habit is not news twice.
#[derive(Clone, Debug, Default)]
pub struct AlreadySaid {
    pub keys: Vec<String>,
}

impl AlreadySaid {
    /// The one pattern worth raising now, if any.
    ///
    /// One at a time. A list of four observations about his habits is a
    /// character assessment, not a colleague noticing something.
    pub fn next_worth_saying(&mut self, patterns: Vec<Pattern>) -> Option<Pattern> {
        // Absences first: something dropped without a decision is worth more
        // than an observation about which day he likes working.
        let (quiet, habits): (Vec<Pattern>, Vec<Pattern>) = patterns
            .into_iter()
            .partition(|pattern| matches!(pattern, Pattern::GoneQuiet { .. }));
        for pattern in quiet.into_iter().chain(habits) {
            let key = pattern.key();
            if !self.keys.contains(&key) {
                self.keys.push(key);
                return Some(pattern);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;
    const WEEK: i64 = 7 * DAY;

    fn sat(subject: &str, at: i64) -> Sitting {
        Sitting {
            subject: subject.into(),
            started_at_unix_ms: at,
        }
    }

    /// A Sunday in epoch terms — the epoch itself was a Thursday.
    const A_SUNDAY: i64 = 3 * DAY;

    #[test]
    fn four_sundays_across_a_month_is_a_habit() {
        let sittings: Vec<Sitting> = (0..5)
            .map(|week| sat("a new project", A_SUNDAY + week * WEEK))
            .collect();
        let found = found_in(&sittings, A_SUNDAY + 5 * WEEK);
        assert!(
            found.iter().any(|pattern| matches!(
                pattern,
                Pattern::OnACertainDay { day, .. } if *day == "Sunday"
            )),
            "{found:?}"
        );
    }

    #[test]
    fn twice_is_a_coincidence() {
        let sittings = vec![
            sat("a new project", A_SUNDAY),
            sat("a new project", A_SUNDAY + WEEK),
        ];
        assert!(found_in(&sittings, A_SUNDAY + 2 * WEEK).is_empty());
    }

    #[test]
    fn a_fortnight_of_evidence_is_a_sprint_not_a_habit() {
        // Four Sundays, but only two weeks apart end to end — he was simply
        // busy that fortnight.
        let sittings: Vec<Sitting> = (0..4)
            .map(|n| sat("a new project", A_SUNDAY + n * 4 * DAY))
            .collect();
        let found = found_in(&sittings, A_SUNDAY + 3 * WEEK);
        assert!(
            !found
                .iter()
                .any(|pattern| matches!(pattern, Pattern::OnACertainDay { .. })),
            "{found:?}"
        );
    }

    #[test]
    fn working_on_it_every_day_is_not_a_sunday_habit() {
        // The claim is that the DAY is unusual. If he does it constantly, it
        // is not — and "you always do this on Sundays" would be the kind of
        // confident wrongness that discredits every true observation after it.
        let sittings: Vec<Sitting> = (0..28).map(|n| sat("Meridian", n * DAY)).collect();
        let found = found_in(&sittings, 28 * DAY);
        assert!(
            !found
                .iter()
                .any(|pattern| matches!(pattern, Pattern::OnACertainDay { .. })),
            "{found:?}"
        );
    }

    #[test]
    fn something_daily_going_quiet_for_a_fortnight_is_noticed() {
        let sittings: Vec<Sitting> = (0..25).map(|n| sat("Meridian", n * DAY)).collect();
        let found = found_in(&sittings, 24 * DAY + 14 * DAY);
        let quiet = found
            .iter()
            .find(|pattern| matches!(pattern, Pattern::GoneQuiet { .. }))
            .expect("{found:?}");
        assert!(quiet.observed().contains("14 days"), "{}", quiet.observed());
        assert!(
            quiet.observed().contains("parked on purpose"),
            "it must not assume he forgot"
        );
    }

    #[test]
    fn something_he_only_ever_touches_monthly_is_not_overdue_after_a_week() {
        // Measured against his own rhythm. A fixed threshold would report
        // every occasional project as abandoned, every week, forever.
        let sittings: Vec<Sitting> = (0..5).map(|n| sat("the taxes", n * 30 * DAY)).collect();
        let found = found_in(&sittings, 4 * 30 * DAY + 8 * DAY);
        assert!(
            !found
                .iter()
                .any(|pattern| matches!(pattern, Pattern::GoneQuiet { .. })),
            "{found:?}"
        );
    }

    #[test]
    fn a_habit_is_not_news_twice() {
        let sittings: Vec<Sitting> = (0..5)
            .map(|week| sat("a new project", A_SUNDAY + week * WEEK))
            .collect();
        let mut said = AlreadySaid::default();
        let found = || found_in(&sittings, A_SUNDAY + 5 * WEEK);
        assert!(said.next_worth_saying(found()).is_some());
        assert!(
            said.next_worth_saying(found()).is_none(),
            "she said it once; it is not news again next week"
        );
    }

    #[test]
    fn a_dropped_project_outranks_an_observation_about_his_weekends() {
        let mut sittings: Vec<Sitting> = (0..5)
            .map(|week| sat("a new project", A_SUNDAY + week * WEEK))
            .collect();
        sittings.extend((0..25).map(|n| sat("Meridian", n * DAY)));
        let mut said = AlreadySaid::default();
        let first = said
            .next_worth_saying(found_in(&sittings, 40 * DAY))
            .unwrap();
        assert!(
            matches!(first, Pattern::GoneQuiet { .. }),
            "something quietly dropped matters more than which day he likes: {first:?}"
        );
    }

    #[test]
    fn the_epoch_was_a_thursday() {
        assert_eq!(weekday(0), "Thursday");
        assert_eq!(weekday(3 * DAY), "Sunday");
        assert_eq!(weekday(-DAY), "Wednesday");
    }
}
