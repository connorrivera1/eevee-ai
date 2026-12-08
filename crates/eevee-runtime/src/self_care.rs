//! What the activity record implies about the person in front of it, and the
//! policy that decides whether any of it is worth saying out loud.
//!
//! # The lines this exists to make true
//!
//! "Thirteen hours since you last ate. That was lunch." / "That's your fifth
//! since noon." / "You've been staring at this file for an hour."
//!
//! Every one of those is a *number* attached to a *fact*, and that is the whole
//! design. A self-care feature that says "you should take a break" is a feature
//! the owner switches off within a week, because there is nothing in it he can
//! check. So the unit of output here is not a sentence, it is a
//! [`Measurement`] — and a [`Nudge`] cannot be constructed without one. See
//! that type for how the compiler is made to enforce it.
//!
//! # What can be sensed and what cannot
//!
//! The screen sampler in [`crate::screen_activity`] measures attention and
//! presence. From it this module derives continuous focus, time since the last
//! break, and how long the owner has been up. All three are observations.
//!
//! **Meals are not observable.** Nothing on a Mac can tell whether a person
//! ate, and inferring one from an absence — "he was away at one o'clock, that
//! was lunch" — would be Eevee inventing a fact about his body. So intake is
//! *logged*: he tells her, or she asks once and writes it down, and
//! [`IntakeEntry::stated_at_unix_ms`] keeps the record of when he said so
//! separate from when it happened. When nothing has been logged, the honest
//! output is "nothing logged as eaten in the thirteen hours I have been
//! watching" — a statement about Eevee's record, never about his stomach.
//!
//! # The nudge policy, and why it is this strict
//!
//! Four rules, in the order they are applied:
//!
//! 1. **Quiet hours, absolutely.** [`decide_nudge`] refuses inside the window
//!    before it looks at anything else, and there is no severity that escapes
//!    it. The break-glass path in `quietHours.ts` is for smoke and carbon
//!    monoxide; a meal gap is not an emergency and must never be able to claim
//!    it is. The hold that follows the window is honoured the same way, and an
//!    unresolved hold refuses — see [`quiet_phase`].
//! 2. **Once, then never.** Every nudge carries an occasion key derived from
//!    the fact underneath it, and a key that has been stated is never stated
//!    again. Not "not for an hour" — never. The occasion changes when the
//!    underlying fact does: eat, and a new meal gap can eventually exist; take
//!    a break, and a new run of focus can.
//! 3. **No moralising about rest.** There is no nudge kind that comments on
//!    sleep, and [`validate_nudge_speech`] rejects the phrasings that get there
//!    anyway. `hermesVoice.ts` already forbids telling him to go to bed in the
//!    small hours; this makes the same rule structural rather than advisory.
//! 4. **A real number or nothing.** Enforced twice: at construction, because
//!    [`Measurement`] has no infallible constructor and [`Nudge`]'s fields are
//!    private; and at delivery, because [`validate_nudge_speech`] rejects any
//!    rendering that dropped the figure.
//!
//! # Purity
//!
//! Nothing here reads a clock, a database or the filesystem. The local hour,
//! the quiet-period boundary, the spans and the log all arrive as arguments,
//! which is what lets the policy be tested across a week of edge cases in a
//! millisecond.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::screen_activity::{
    ACTIVITY_AWAKE_DEFAULT_GAP_MINUTES, ACTIVITY_AWAY_THRESHOLD_MS, ACTIVITY_MAX_SAMPLE_GAP_MS,
    ActivityAbsenceSpan, ActivityDetailLevel, ActivitySessionSpan,
};

// ---------------------------------------------------------------------------
// The quiet-hours mirror
// ---------------------------------------------------------------------------

/// Local-clock hour when silence begins.
///
/// A mirror of `QUIET_START_HOUR` in `apps/desktop/ui/src/quietHours.ts`, kept
/// identical for the same reason [`crate::night_log`]'s cap is — except that
/// there is no `night_log` here to fall back on, so the test at the bottom of
/// this file reads the TypeScript source and fails if the two ever disagree.
/// A nudge policy that thought silence ended at seven would be exactly the
/// regression the owner built quiet hours to prevent.
pub const QUIET_START_HOUR: u32 = 0;
/// Local-clock hour when the hard timer releases — NOT when speech resumes.
pub const QUIET_END_HOUR: u32 = 8;

/// Where the clock and the owner's consent leave unprompted speech.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuietPhase {
    /// Inside the hard window. Nothing unprompted, at all.
    Silent,
    /// Past the window, but the owner has not shown up since it released.
    Holding,
    /// Normal operation.
    Off,
}

/// True while the local wall clock sits inside the window.
///
/// Takes the hour rather than a timestamp, because "the owner's midnight" is
/// the one on his wall and only the caller knows which wall that is. It also
/// makes the daylight-saving question moot in the same way `quietHours.ts`
/// makes it moot: this asks what the clock says rather than counting elapsed
/// milliseconds, so the night that has 23 hours in it behaves the way a person
/// expects.
pub const fn is_within_quiet_window(local_hour: u32) -> bool {
    // A plain comparison rather than the union `quietHours.ts` computes,
    // because silence begins at midnight and so this window cannot wrap. The
    // lower bound is therefore not a check but a tautology, and writing one
    // would be pretending to a generality this does not have. If the start hour
    // ever moves off midnight, the mirror test below fails first — which is the
    // point of reading the TypeScript rather than trusting a comment.
    const _: () = assert!(QUIET_START_HOUR == 0, "a wrapping window needs a union");
    local_hour < QUIET_END_HOUR
}

/// The clock facts a quiet decision needs, resolved by the caller.
#[derive(Clone, Copy, Debug)]
pub struct QuietClock {
    pub now_unix_ms: i64,
    pub local_hour: u32,
    /// The instant the quiet period governing `now` released its hard timer —
    /// today's 08:00, or yesterday's if it is not yet eight.
    ///
    /// Anchored to the window's END rather than its start, matching
    /// `quietPeriodEnd`. Anchoring to the start would let a question asked at
    /// 00:20 satisfy that same night's hold, so that at 08:00:00 sharp every
    /// withheld thing would release into a dark bedroom with no act from him.
    pub period_end_unix_ms: i64,
}

/// Where unprompted speech stands right now.
///
/// `owner_engaged_at_unix_ms` is the last time the owner *deliberately* came to
/// Eevee. Presence is deliberately not accepted in its place: a machine left
/// running in an empty room registers as present all night, and the hold is a
/// consent fact rather than a proximity one.
///
/// `None` reads as [`QuietPhase::Holding`], which is the fail-closed direction.
/// An unresolved hold means Eevee does not know whether he has shown up, and
/// the cost of staying quiet when he had is a nudge nobody hears — against the
/// cost of speaking into a bedroom.
pub fn quiet_phase(clock: &QuietClock, owner_engaged_at_unix_ms: Option<i64>) -> QuietPhase {
    if is_within_quiet_window(clock.local_hour) {
        return QuietPhase::Silent;
    }
    match owner_engaged_at_unix_ms {
        Some(engaged) if engaged >= clock.period_end_unix_ms => QuietPhase::Off,
        _ => QuietPhase::Holding,
    }
}

// ---------------------------------------------------------------------------
// The intake log
// ---------------------------------------------------------------------------

/// What was logged. A closed vocabulary, and that is a security property as
/// much as a modelling one: untrusted text reaches the context that emits these
/// calls, and there is no free-text field here for a sentence from an article
/// to arrive in.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IntakeKind {
    Meal,
    Caffeine,
    Water,
}

impl IntakeKind {
    pub const ALL: [Self; 3] = [Self::Meal, Self::Caffeine, Self::Water];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Meal => "meal",
            Self::Caffeine => "caffeine",
            Self::Water => "water",
        }
    }

    /// The word a sentence counts in. "Five servings of caffeine" rather than
    /// "five caffeines".
    pub const fn noun(self) -> &'static str {
        match self {
            Self::Meal => "meals",
            Self::Caffeine => "caffeine",
            Self::Water => "water",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }
}

/// Which meal it was, so "that was lunch" is a recorded fact rather than a
/// guess from the hour it happened.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MealLabel {
    Breakfast,
    Lunch,
    Dinner,
    Snack,
}

impl MealLabel {
    pub const ALL: [Self; 4] = [Self::Breakfast, Self::Lunch, Self::Dinner, Self::Snack];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Breakfast => "breakfast",
            Self::Lunch => "lunch",
            Self::Dinner => "dinner",
            Self::Snack => "a snack",
        }
    }

    /// The stored form, which is the enum name rather than the spoken one.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Breakfast => "breakfast",
            Self::Lunch => "lunch",
            Self::Dinner => "dinner",
            Self::Snack => "snack",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|meal| meal.label() == value)
    }
}

/// Ceiling on one logged entry. Nobody drinks twenty coffees at once, and a
/// bound is what stops one fat-fingered call from making every count useless.
pub const CARE_MAX_SERVINGS: u32 = 20;

/// Ceiling on how far back a care reading may look.
///
/// A week. Longer than any figure this module quotes and short enough that one
/// call cannot be made to read the whole activity table.
pub const CARE_MAX_WINDOW_HOURS: u64 = 168;
/// The window used when a caller does not ask for one.
///
/// A day, because the two figures that most often reach past an hour — "how
/// long since you ate" and "how long have you been up" — both need one. An
/// hour's history would make every meal gap read as `bounded_by_window`.
pub const CARE_DEFAULT_WINDOW_HOURS: u64 = 24;

/// One thing the owner said he consumed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct IntakeEntry {
    pub kind: IntakeKind,
    /// Only ever set for [`IntakeKind::Meal`].
    pub meal: Option<MealLabel>,
    /// When it happened, which is what every "since" figure is measured from.
    pub at_unix_ms: i64,
    pub servings: u32,
    /// When he told her, kept apart from when it happened so that a meal
    /// remembered at four o'clock does not become a meal eaten at four o'clock.
    pub stated_at_unix_ms: i64,
}

// ---------------------------------------------------------------------------
// Derived signals
// ---------------------------------------------------------------------------

/// A break long enough to be one. Reuses the sampler's own away threshold
/// rather than inventing a second number that could disagree with it.
pub const CARE_BREAK_THRESHOLD_MS: i64 = ACTIVITY_AWAY_THRESHOLD_MS;
/// A gap long enough to have been a night. Same four hours the activity
/// summary uses for "how long has he been up", for the same reason: lunch must
/// not break the run and sleep must.
pub const CARE_SLEEP_GAP_MS: i64 = ACTIVITY_AWAKE_DEFAULT_GAP_MINUTES as i64 * 60_000;

/// What he is on, and for how long without stopping.
#[derive(Clone, Debug, PartialEq)]
pub struct FocusSignal {
    pub application: String,
    pub bundle_id: Option<String>,
    pub session_started_at_unix_ms: i64,
    /// The later of "this span began" and "the last break ended". A span with
    /// a twenty-minute absence in the middle of it is not an unbroken hour, and
    /// the sentence "you've been staring at this for an hour" is a claim about
    /// the unbroken part.
    pub unbroken_since_unix_ms: i64,
    pub continuous_ms: i64,
    /// Of that, how much he was actually at the keyboard for.
    pub active_ms: i64,
    /// Whether this names an application or a window. A caller must never read
    /// "in the editor" as "on auth.rs" — see [`ActivityDetailLevel`].
    pub detail_level: ActivityDetailLevel,
}

/// When he last stopped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakSignal {
    pub last_break_ended_at_unix_ms: Option<i64>,
    pub since_ms: i64,
    /// True when no break was found and the figure is therefore "at least this
    /// long" rather than "this long". Reported rather than hidden, because the
    /// difference is whether Eevee watched the beginning of it.
    pub bounded_by_window: bool,
}

/// How long he has been up, in the only sense Eevee can defend: the current
/// run of presence, unbroken by an absence or a hole in observation longer than
/// a night.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AwakeSignal {
    pub since_unix_ms: i64,
    pub ms: i64,
    pub bounded_by_window: bool,
}

/// The last thing of a kind that was logged, and how long ago.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LastIntakeSignal {
    pub kind: IntakeKind,
    pub meal: Option<MealLabel>,
    pub at_unix_ms: i64,
    pub since_ms: i64,
}

/// How much of a kind has been logged since a reference instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntakeCountSignal {
    pub kind: IntakeKind,
    pub servings: u32,
    pub entries: u32,
    pub since_unix_ms: i64,
}

/// Everything the policy reads, and everything `eevee.care.status` reports.
#[derive(Clone, Debug, PartialEq)]
pub struct CareSignals {
    pub now_unix_ms: i64,
    /// Whether the sampler is alive. Every figure below is a measurement of the
    /// past; this is the field that says whether the past reaches to now.
    pub observing: bool,
    /// `None` when nobody is watching — unknown, never "present".
    pub present: Option<bool>,
    pub focus: Option<FocusSignal>,
    pub last_break: BreakSignal,
    pub awake: AwakeSignal,
    pub last_intake: Vec<LastIntakeSignal>,
    pub counts: Vec<IntakeCountSignal>,
    /// True when nothing has ever been logged as eaten. The distinction that
    /// keeps this honest: "he has not eaten in thirteen hours" and "he has not
    /// told me about a meal in thirteen hours" are different claims, and only
    /// the second is one Eevee is entitled to make.
    pub meal_log_empty: bool,
    pub detail_level: ActivityDetailLevel,
    pub accessibility_granted: bool,
}

impl CareSignals {
    pub fn last_meal(&self) -> Option<LastIntakeSignal> {
        self.last_intake
            .iter()
            .copied()
            .find(|entry| entry.kind == IntakeKind::Meal)
    }

    pub fn count_of(&self, kind: IntakeKind) -> Option<IntakeCountSignal> {
        self.counts.iter().copied().find(|count| count.kind == kind)
    }
}

/// Everything [`derive_care_signals`] reads, including the clock.
#[derive(Clone, Copy, Debug)]
pub struct CareSignalInput<'a> {
    pub now_unix_ms: i64,
    /// The earliest instant the caller pulled history for. Figures that find no
    /// boundary inside it report `bounded_by_window`.
    pub window_from_unix_ms: i64,
    pub sessions: &'a [ActivitySessionSpan],
    pub absences: &'a [ActivityAbsenceSpan],
    /// The most recent entry of each kind, whenever it happened — deliberately
    /// *not* clipped to the window, because "thirteen hours since you last ate"
    /// is precisely the case where the answer lies outside an hour of history.
    pub latest_intake: &'a [IntakeEntry],
    /// Entries at or after `count_since_unix_ms`, which is what the counts sum.
    pub counted_intake: &'a [IntakeEntry],
    pub count_since_unix_ms: i64,
    pub break_threshold_ms: i64,
    pub sleep_gap_ms: i64,
    pub accessibility_granted: bool,
}

/// Turn spans and a log into the handful of numbers a sentence is built from.
pub fn derive_care_signals(input: &CareSignalInput<'_>) -> CareSignals {
    let now = input.now_unix_ms;
    let latest_session = input
        .sessions
        .iter()
        .max_by_key(|span| span.started_at_unix_ms);
    let observation_age = latest_session.map(|span| now.saturating_sub(span.ended_at_unix_ms));
    let observing =
        observation_age.is_some_and(|age| (0..=ACTIVITY_MAX_SAMPLE_GAP_MS).contains(&age));
    let open_absence = input
        .absences
        .iter()
        .find(|absence| absence.ended_at_unix_ms.is_none());
    let present = observing.then(|| open_absence.is_none());

    let coverage = merged_coverage(input.sessions, input.window_from_unix_ms, now);
    let awake_since = presence_run_start(
        input.window_from_unix_ms,
        now,
        &coverage,
        input.absences,
        input.sleep_gap_ms,
    );
    let awake = AwakeSignal {
        since_unix_ms: awake_since.unwrap_or(input.window_from_unix_ms),
        ms: now.saturating_sub(awake_since.unwrap_or(input.window_from_unix_ms)),
        bounded_by_window: awake_since.is_none(),
    };

    // A break that ended before he woke is not "the last break" — the night
    // itself was the break, and the run starts where it ended.
    let last_break_end = input
        .absences
        .iter()
        .filter(|absence| absence.duration_ms(now) >= input.break_threshold_ms)
        .filter_map(|absence| absence.ended_at_unix_ms)
        .filter(|ended| *ended <= now)
        .max()
        .filter(|ended| *ended >= awake.since_unix_ms);
    let break_anchor = last_break_end.unwrap_or(awake.since_unix_ms);
    let last_break = BreakSignal {
        last_break_ended_at_unix_ms: last_break_end,
        since_ms: now.saturating_sub(break_anchor),
        bounded_by_window: last_break_end.is_none() && awake.bounded_by_window,
    };

    let focus = latest_session
        .filter(|span| observing && !span.closed)
        .map(|span| {
            let unbroken_since = span.started_at_unix_ms.max(break_anchor);
            FocusSignal {
                application: span.application.clone(),
                bundle_id: span.bundle_id.clone(),
                session_started_at_unix_ms: span.started_at_unix_ms,
                unbroken_since_unix_ms: unbroken_since,
                continuous_ms: now.saturating_sub(unbroken_since).max(0),
                active_ms: span.active_ms.max(0),
                detail_level: span.detail_level,
            }
        });

    let mut last_intake = Vec::new();
    for kind in IntakeKind::ALL {
        if let Some(entry) = input
            .latest_intake
            .iter()
            .filter(|entry| entry.kind == kind)
            .max_by_key(|entry| entry.at_unix_ms)
        {
            last_intake.push(LastIntakeSignal {
                kind,
                meal: entry.meal,
                at_unix_ms: entry.at_unix_ms,
                since_ms: now.saturating_sub(entry.at_unix_ms).max(0),
            });
        }
    }

    let counts = IntakeKind::ALL
        .into_iter()
        .map(|kind| {
            let matching = input.counted_intake.iter().filter(|entry| {
                entry.kind == kind && entry.at_unix_ms >= input.count_since_unix_ms
            });
            IntakeCountSignal {
                kind,
                servings: matching.clone().map(|entry| entry.servings).sum(),
                entries: matching.count() as u32,
                since_unix_ms: input.count_since_unix_ms,
            }
        })
        .collect();

    CareSignals {
        now_unix_ms: now,
        observing,
        present,
        focus,
        last_break,
        awake,
        meal_log_empty: !last_intake
            .iter()
            .any(|entry| entry.kind == IntakeKind::Meal),
        last_intake,
        counts,
        detail_level: latest_session
            .map(|span| span.detail_level)
            .unwrap_or_default(),
        accessibility_granted: input.accessibility_granted,
    }
}

/// Session spans as a union of intervals clipped to the window.
fn merged_coverage(
    sessions: &[ActivitySessionSpan],
    from_unix_ms: i64,
    to_unix_ms: i64,
) -> Vec<(i64, i64)> {
    let mut spans = sessions
        .iter()
        .filter_map(|span| {
            let start = span.started_at_unix_ms.max(from_unix_ms);
            let end = span.ended_at_unix_ms.min(to_unix_ms);
            (end > start).then_some((start, end))
        })
        .collect::<Vec<_>>();
    spans.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::with_capacity(spans.len());
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// When the current run of being around began, or `None` if it began before the
/// window did.
///
/// Broken by two things, and the second is what keeps "you've been up for
/// fourteen hours" from being a lie: a long absence, and a long hole in
/// *observation*. A Mac that was switched off overnight leaves no absence row
/// at all, and without the second rule that silence would read as fourteen
/// hours of unbroken presence.
fn presence_run_start(
    from_unix_ms: i64,
    to_unix_ms: i64,
    coverage: &[(i64, i64)],
    absences: &[ActivityAbsenceSpan],
    gap_ms: i64,
) -> Option<i64> {
    let mut break_ends = absences
        .iter()
        .filter(|absence| absence.duration_ms(to_unix_ms) >= gap_ms)
        .map(|absence| absence.ended_at_unix_ms.unwrap_or(to_unix_ms))
        .filter(|ended| *ended <= to_unix_ms)
        .collect::<Vec<_>>();
    let mut cursor = from_unix_ms;
    for &(start, end) in coverage {
        if start - cursor >= gap_ms {
            break_ends.push(start);
        }
        cursor = cursor.max(end);
    }
    // A trailing hole means the run is not running: it ended when observation
    // did, and "now" is on the far side of it.
    if to_unix_ms - cursor >= gap_ms {
        break_ends.push(to_unix_ms);
    }
    break_ends.into_iter().max()
}

// ---------------------------------------------------------------------------
// The number
// ---------------------------------------------------------------------------

/// The unit a nudge's figure is quoted in.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementUnit {
    Hours,
    Minutes,
    Servings,
}

impl MeasurementUnit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hours => "hours",
            Self::Minutes => "minutes",
            Self::Servings => "servings",
        }
    }
}

/// A whole number the owner can check, with the unit it is in.
///
/// The fields are private and there is no infallible constructor. That is the
/// mechanism behind "a nudge must carry a real number": [`Nudge`] holds one of
/// these by value, so the only way to obtain a nudge is to have first obtained
/// a measurement, and the only ways to obtain a measurement are the two
/// fallible constructors below — both of which return `None` when the figure
/// would round to zero or falls short of the threshold that made it worth
/// saying. No other module, in this crate or any other, can build one from
/// parts.
///
/// The value is always truncated *down*. Thirteen hours and forty minutes is
/// "thirteen hours", never fourteen: a figure he can check must never be larger
/// than the thing it measures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Measurement {
    value: i64,
    unit: MeasurementUnit,
}

impl Measurement {
    /// A duration, in whichever of hours or minutes reads as a round figure.
    ///
    /// `None` below `floor_ms`, and `None` whenever the whole-number value
    /// would be zero — "zero minutes since your last break" is not a number he
    /// can check, it is a sentence with a digit in it.
    pub fn duration(milliseconds: i64, floor_ms: i64) -> Option<Self> {
        if milliseconds < floor_ms || floor_ms <= 0 {
            return None;
        }
        let minutes = milliseconds / 60_000;
        let (value, unit) = if minutes >= 60 {
            (minutes / 60, MeasurementUnit::Hours)
        } else {
            (minutes, MeasurementUnit::Minutes)
        };
        (value > 0).then_some(Self { value, unit })
    }

    /// A count of logged servings, at or above the threshold worth remarking on.
    pub fn servings(servings: u32, floor: u32) -> Option<Self> {
        if floor == 0 || servings < floor {
            return None;
        }
        (servings > 0).then_some(Self {
            value: i64::from(servings),
            unit: MeasurementUnit::Servings,
        })
    }

    pub const fn value(&self) -> i64 {
        self.value
    }

    pub const fn unit(&self) -> MeasurementUnit {
        self.unit
    }

    /// The figure as a sentence would carry it: "13 hours", "45 minutes", "5".
    pub fn human(&self) -> String {
        match self.unit {
            MeasurementUnit::Hours if self.value == 1 => "1 hour".into(),
            MeasurementUnit::Hours => format!("{} hours", self.value),
            MeasurementUnit::Minutes if self.value == 1 => "1 minute".into(),
            MeasurementUnit::Minutes => format!("{} minutes", self.value),
            MeasurementUnit::Servings => self.value.to_string(),
        }
    }

    /// Every rendering of this figure that counts as having said it.
    ///
    /// Eevee speaks, so "13" will reach the owner's ear as "thirteen" and a
    /// count will often arrive as an ordinal — "that's your fifth". A validator
    /// that only accepted digits would reject every natural reading of the very
    /// sentences this feature exists for, so the words are enumerated here and
    /// [`validate_nudge_speech`] accepts any of them.
    pub fn spoken_forms(&self) -> Vec<String> {
        let mut forms = vec![self.value.to_string()];
        if let Some(word) = cardinal_word(self.value) {
            forms.push(word.to_string());
        }
        match self.unit {
            MeasurementUnit::Servings => {
                if let Some(word) = ordinal_word(self.value) {
                    forms.push(word.to_string());
                }
            }
            MeasurementUnit::Hours if self.value == 1 => forms.push("an hour".into()),
            MeasurementUnit::Minutes if self.value == 1 => forms.push("a minute".into()),
            _ => {}
        }
        forms
    }
}

const CARDINALS: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
const ORDINALS: [&str; 20] = [
    "zeroth",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
];

/// "thirteen". `None` past ninety-nine, which no figure this module produces
/// reaches — hours are bounded by the sampling window and servings by
/// [`CARE_MAX_SERVINGS`].
fn cardinal_word(value: i64) -> Option<String> {
    match value {
        0..=19 => Some(CARDINALS[value as usize].to_string()),
        20..=99 => {
            let (tens, ones) = ((value / 10) as usize, (value % 10) as usize);
            Some(match ones {
                0 => TENS[tens].to_string(),
                _ => format!("{}-{}", TENS[tens], CARDINALS[ones]),
            })
        }
        _ => None,
    }
}

/// "fifth".
fn ordinal_word(value: i64) -> Option<String> {
    match value {
        0..=19 => Some(ORDINALS[value as usize].to_string()),
        20..=99 => {
            let (tens, ones) = ((value / 10) as usize, (value % 10) as usize);
            Some(match ones {
                0 => format!("{}ieth", TENS[tens].trim_end_matches('y')),
                _ => format!("{}-{}", TENS[tens], ORDINALS[ones]),
            })
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The nudge
// ---------------------------------------------------------------------------

/// What a nudge is about.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NudgeKind {
    /// How long since the last logged meal.
    MealGap,
    /// How long on one thing without stopping.
    ContinuousFocus,
    /// How much of something has been logged since a reference instant.
    IntakeCount,
}

impl NudgeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MealGap => "meal_gap",
            Self::ContinuousFocus => "continuous_focus",
            Self::IntakeCount => "intake_count",
        }
    }
}

/// The instant a count is measured from, as a word rather than a timestamp.
///
/// A closed vocabulary for the same reason the intake kinds are: the reference
/// ends up inside a spoken sentence, and there must be no field in which
/// arbitrary prose can get there.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NudgeReference {
    Noon,
    Midnight,
    Waking,
}

impl NudgeReference {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Noon => "noon",
            Self::Midnight => "midnight",
            Self::Waking => "waking",
        }
    }

    /// How a sentence says it: "since noon", "since you got up".
    pub const fn phrase(self) -> &'static str {
        match self {
            Self::Noon => "noon",
            Self::Midnight => "midnight",
            Self::Waking => "you got up",
        }
    }
}

/// One thing worth saying, once.
///
/// Every field is private, and the only constructor is [`decide_nudge`]'s
/// internal one. Downstream crates therefore cannot build a nudge at all —
/// not from a struct literal, not from `Default`, not by mutating one they were
/// handed. Combined with [`Measurement`] having no infallible constructor, a
/// nudge carrying no real number is unrepresentable rather than merely
/// discouraged.
#[derive(Clone, Debug, PartialEq)]
pub struct Nudge {
    kind: NudgeKind,
    /// The fact this is about, as a stable string. Once an occasion has been
    /// stated it is never stated again — and because the key is derived from
    /// the underlying fact rather than from the clock, "again" means *ever*,
    /// including after a restart.
    occasion: String,
    measurement: Measurement,
    /// The application, for a focus nudge. Never a document or a window title:
    /// the detail level below says which of those Eevee actually has.
    subject: Option<String>,
    detail_level: ActivityDetailLevel,
    /// Only set for a count.
    reference: Option<NudgeReference>,
    /// Only set for a meal gap that has a logged meal behind it.
    meal: Option<MealLabel>,
    /// True when nothing has ever been logged as eaten, which changes the claim
    /// from "since you ate" to "since I started watching".
    meal_log_empty: bool,
}

impl Nudge {
    pub const fn kind(&self) -> NudgeKind {
        self.kind
    }

    pub fn occasion(&self) -> &str {
        &self.occasion
    }

    pub const fn measurement(&self) -> Measurement {
        self.measurement
    }

    pub fn subject(&self) -> Option<&str> {
        self.subject.as_deref()
    }

    pub const fn detail_level(&self) -> ActivityDetailLevel {
        self.detail_level
    }

    pub const fn reference(&self) -> Option<NudgeReference> {
        self.reference
    }

    pub const fn meal(&self) -> Option<MealLabel> {
        self.meal
    }

    /// The minimum honest statement of this nudge.
    ///
    /// Rendered from the measurement every time rather than stored, so there is
    /// no field in which a sentence without the figure could be kept. The model
    /// may re-voice it — that is what [`NUDGE_SPEECH_CONTRACT`] is for — but
    /// whatever it says has to pass [`validate_nudge_speech`], which measures
    /// the rendering against this same number.
    pub fn sentence(&self) -> String {
        let figure = self.measurement.human();
        match self.kind {
            NudgeKind::MealGap if self.meal_log_empty => {
                format!("Nothing logged as eaten in the {figure} I have been watching.")
            }
            NudgeKind::MealGap => match self.meal {
                Some(meal) => format!("{figure} since you last ate. That was {}.", meal.as_str()),
                None => format!("{figure} since you last ate."),
            },
            NudgeKind::ContinuousFocus => match self.subject.as_deref() {
                Some(subject) => format!("{figure} in {subject}, unbroken."),
                None => format!("{figure} on this, unbroken."),
            },
            NudgeKind::IntakeCount => {
                let reference = self
                    .reference
                    .map(NudgeReference::phrase)
                    .unwrap_or("you got up");
                format!("That's {figure} since {reference}.")
            }
        }
    }
}

/// When each kind of nudge becomes worth saying at all.
#[derive(Clone, Copy, Debug)]
pub struct NudgeThresholds {
    pub meal_gap_ms: i64,
    pub focus_ms: i64,
    pub intake_servings: u32,
    /// The floor between any two self-care nudges, whatever their kind.
    ///
    /// The once-only rule already stops the same fact being repeated; this
    /// stops three *different* facts arriving in one breath, which reads as
    /// nagging even though no single line repeats.
    pub min_spacing_ms: i64,
    /// The kind counted against [`Self::intake_servings`]. One at a time, so
    /// the policy can never emit two count nudges from one evaluation.
    pub counted_kind: IntakeKind,
    /// How close a commitment has to be before Eevee holds her tongue.
    ///
    /// Not a spacing rule — it is about him, not about her. Fifteen minutes,
    /// because that is roughly the window in which he is finding the link,
    /// putting headphones on and reading the last message, and none of that is
    /// improved by being told to eat.
    pub meeting_grace_ms: i64,
}

pub const CARE_MEAL_GAP_NUDGE_MS: i64 = 6 * 3_600_000;
pub const CARE_FOCUS_NUDGE_MS: i64 = 60 * 60_000;
pub const CARE_INTAKE_COUNT_NUDGE_SERVINGS: u32 = 4;
pub const CARE_NUDGE_MIN_SPACING_MS: i64 = 90 * 60_000;
pub const CARE_MEETING_GRACE_MS: i64 = 15 * 60_000;

impl Default for NudgeThresholds {
    fn default() -> Self {
        Self {
            meal_gap_ms: CARE_MEAL_GAP_NUDGE_MS,
            focus_ms: CARE_FOCUS_NUDGE_MS,
            intake_servings: CARE_INTAKE_COUNT_NUDGE_SERVINGS,
            min_spacing_ms: CARE_NUDGE_MIN_SPACING_MS,
            counted_kind: IntakeKind::Caffeine,
            meeting_grace_ms: CARE_MEETING_GRACE_MS,
        }
    }
}

/// Why nothing is being said. Every one of these is reported rather than
/// collapsed into "nothing", because "I am not allowed to speak" and "there is
/// nothing to say" are different answers and the owner is entitled to both.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NudgeWithheld {
    /// Inside the hard window. The absolute one.
    QuietWindow,
    /// Past the window, but he has not shown up since it released.
    OwnerHasNotShownUp,
    /// The sampler is not running, so there is no figure to quote.
    NotObserving,
    /// He is not at the machine. A nudge to an empty chair is noise.
    OwnerAway,
    /// Everything due has already been said once.
    AlreadyStated,
    /// Something is due, but too soon after the last one.
    TooSoon,
    /// Something is due, and he has a meeting starting in a moment.
    ///
    /// Its own reason rather than folded into `TooSoon`, because the two are
    /// answers to different questions: "too soon" is about Eevee's own
    /// spacing, this is about his. "You've been at this four hours, go for a
    /// walk" ninety seconds before a call is the single most annoying thing
    /// this module can do, and it was doing it because it could not see his
    /// calendar at all.
    MeetingImminent,
    NothingDue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NudgeDecision {
    Speak(Nudge),
    Withheld(NudgeWithheld),
}

/// Everything the decision reads.
#[derive(Clone, Copy, Debug)]
pub struct NudgeInput<'a> {
    pub signals: &'a CareSignals,
    pub quiet: QuietPhase,
    /// Occasion keys already stated, ever. Durable on the caller's side — an
    /// app restart must not turn "said once" back into "not said yet".
    pub already_stated: &'a BTreeSet<String>,
    pub last_nudge_at_unix_ms: Option<i64>,
    pub reference: NudgeReference,
    pub thresholds: NudgeThresholds,
    /// How long until his next commitment, when that is known.
    ///
    /// `None` means "nobody looked" — no calendar reachable, no grant — and is
    /// deliberately NOT the same as `Some(large)`. A caller that cannot see his
    /// calendar gets the old behaviour rather than a silent claim that he has
    /// nothing on.
    pub next_event_in_ms: Option<i64>,
}

/// Decide whether one thing is worth saying, and which.
///
/// The order of the gates is the policy. Quiet hours come first and are not
/// weighed against anything — there is no urgency parameter, no severity, and
/// no caller-supplied override, because the whole point of the window is that
/// nothing gets to argue with it.
pub fn decide_nudge(input: &NudgeInput<'_>) -> NudgeDecision {
    match input.quiet {
        QuietPhase::Silent => return NudgeDecision::Withheld(NudgeWithheld::QuietWindow),
        QuietPhase::Holding => {
            return NudgeDecision::Withheld(NudgeWithheld::OwnerHasNotShownUp);
        }
        QuietPhase::Off => {}
    }
    let signals = input.signals;
    if !signals.observing {
        return NudgeDecision::Withheld(NudgeWithheld::NotObserving);
    }
    if signals.present != Some(true) {
        return NudgeDecision::Withheld(NudgeWithheld::OwnerAway);
    }

    // Before anything is chosen, not after: this is a fact about his next few
    // minutes, and it applies to whichever nudge would have won.
    if input
        .next_event_in_ms
        .is_some_and(|until| until <= input.thresholds.meeting_grace_ms)
    {
        return NudgeDecision::Withheld(NudgeWithheld::MeetingImminent);
    }
    let candidates = candidates(signals, input.reference, input.thresholds);
    if candidates.is_empty() {
        return NudgeDecision::Withheld(NudgeWithheld::NothingDue);
    }
    let mut unsaid = candidates
        .into_iter()
        .filter(|nudge| !input.already_stated.contains(&nudge.occasion));
    let Some(nudge) = unsaid.next() else {
        return NudgeDecision::Withheld(NudgeWithheld::AlreadyStated);
    };
    // Spacing is checked after the once-only filter so that a nudge already
    // said does not shadow the answer with "too soon" — the owner asking why
    // Eevee is quiet deserves the real reason.
    if input.last_nudge_at_unix_ms.is_some_and(|last| {
        signals.now_unix_ms.saturating_sub(last) < input.thresholds.min_spacing_ms
    }) {
        return NudgeDecision::Withheld(NudgeWithheld::TooSoon);
    }
    NudgeDecision::Speak(nudge)
}

/// Everything currently over threshold, body first.
///
/// The ordering is a judgement rather than an accident: a meal gap is a fact
/// about him, an unbroken hour is a fact about his afternoon, and a count is a
/// fact about a habit. If two are true at once the first is the one worth the
/// interruption.
fn candidates(
    signals: &CareSignals,
    reference: NudgeReference,
    thresholds: NudgeThresholds,
) -> Vec<Nudge> {
    let mut candidates = Vec::new();

    match signals.last_meal() {
        Some(meal) => {
            if let Some(measurement) = Measurement::duration(meal.since_ms, thresholds.meal_gap_ms)
            {
                candidates.push(Nudge {
                    kind: NudgeKind::MealGap,
                    occasion: format!("meal:{}", meal.at_unix_ms),
                    measurement,
                    subject: None,
                    detail_level: signals.detail_level,
                    reference: None,
                    meal: meal.meal,
                    meal_log_empty: false,
                });
            }
        }
        // Nothing has ever been logged. The figure quoted is how long Eevee
        // has been watching, and the sentence says exactly that — a gap in the
        // log is never reported as a gap in his eating.
        None => {
            if let Some(measurement) =
                Measurement::duration(signals.awake.ms, thresholds.meal_gap_ms)
            {
                candidates.push(Nudge {
                    kind: NudgeKind::MealGap,
                    occasion: format!("meal:none:{}", signals.awake.since_unix_ms),
                    measurement,
                    subject: None,
                    detail_level: signals.detail_level,
                    reference: None,
                    meal: None,
                    meal_log_empty: true,
                });
            }
        }
    }

    if let Some(focus) = signals.focus.as_ref()
        && let Some(measurement) = Measurement::duration(focus.continuous_ms, thresholds.focus_ms)
    {
        candidates.push(Nudge {
            kind: NudgeKind::ContinuousFocus,
            occasion: format!("focus:{}", focus.unbroken_since_unix_ms),
            measurement,
            subject: Some(focus.application.clone()),
            detail_level: focus.detail_level,
            reference: None,
            meal: None,
            meal_log_empty: signals.meal_log_empty,
        });
    }

    if let Some(count) = signals.count_of(thresholds.counted_kind)
        && let Some(measurement) = Measurement::servings(count.servings, thresholds.intake_servings)
    {
        candidates.push(Nudge {
            kind: NudgeKind::IntakeCount,
            // Anchored to the FACT, not to the window the caller happened to
            // ask over.
            //
            // This was keyed on `count.since_unix_ms`, which is the start of
            // the lookback window. Callers compute that as a rolling offset
            // from now, so it moved on every evaluation, every evaluation
            // produced a key that had never been stated, and the same sentence
            // came out verbatim forever. That is precisely the nagging this
            // module's own rule — "once, then never" — exists to prevent, and
            // the sliding key silently disabled it.
            //
            // Servings and entry count are what the sentence is *about*, so a
            // key built from them changes exactly when the thing being
            // remarked on changes: he has another coffee, and it is a new
            // occasion. He does not, and she has already said it.
            occasion: format!(
                "intake:{}:{}:{}",
                thresholds.counted_kind.as_str(),
                count.servings,
                count.entries
            ),
            measurement,
            subject: None,
            detail_level: signals.detail_level,
            reference: Some(reference),
            meal: None,
            meal_log_empty: signals.meal_log_empty,
        });
    }

    candidates
}

// ---------------------------------------------------------------------------
// What may be said
// ---------------------------------------------------------------------------

/// The instruction that travels with a nudge.
///
/// Handed to the model rather than enforced only after the fact, because a
/// constraint discovered at rejection time costs a turn. [`validate_nudge_speech`]
/// is the enforcement; this is the brief.
pub const NUDGE_SPEECH_CONTRACT: &str = "Say this once, flatly, then drop it. \
Keep the figure — it is the only part he can check. Do not repeat it later in \
the conversation, do not ask whether he is all right, and do not tell him to \
rest, stop, sleep or take a break: state the number and comply with whatever he \
was doing. Name only the application, never a file or a window, unless the \
detail level says otherwise.";

/// The phrasings that turn an observation into nagging.
///
/// A list rather than a heuristic, and a short one, so that "what can Eevee
/// not say" has a readable answer. Every entry is either an instruction to rest
/// (which `hermesVoice.ts` forbids outright in the small hours and which reads
/// as moralising at any hour) or a vague prompt with no number in it — the two
/// failure modes that make this feature get switched off.
pub const NUDGE_FORBIDDEN_PHRASES: [&str; 16] = [
    "go to bed",
    "get some sleep",
    "get some rest",
    "you should",
    "you need to",
    "you ought to",
    "take a break",
    "why don't you",
    "make sure you",
    "don't forget",
    "how about",
    "maybe it's time",
    "perhaps you",
    "i'd suggest",
    "i suggest",
    "call it a night",
];

/// Longest a nudge may be. One sentence, two at most — the register rules cap
/// ordinary replies at one to three sentences and a nudge is the smaller half
/// of one of them.
pub const NUDGE_MAX_CHARS: usize = 200;

/// Check a rendering of a nudge before it is spoken.
///
/// Three things, in the order they matter: the figure survived, nothing on the
/// forbidden list appeared, and it is still one line. The first is the one that
/// justifies the whole module — a nudge whose number was paraphrased away is
/// "you've been at that a while", which is the vague nudge this policy exists
/// to make impossible.
pub fn validate_nudge_speech(nudge: &Nudge, spoken: &str) -> Result<(), String> {
    let trimmed = spoken.trim();
    if trimmed.is_empty() {
        return Err("A nudge with nothing in it is not a nudge.".into());
    }
    if trimmed.chars().count() > NUDGE_MAX_CHARS {
        return Err(format!(
            "A nudge runs to {NUDGE_MAX_CHARS} characters at most; this one is {}.",
            trimmed.chars().count()
        ));
    }
    let lowered = trimmed.to_lowercase();
    if let Some(phrase) = NUDGE_FORBIDDEN_PHRASES
        .iter()
        .find(|phrase| lowered.contains(**phrase))
    {
        return Err(format!(
            "A nudge states a fact and complies; it does not say {phrase:?}."
        ));
    }
    let forms = nudge.measurement().spoken_forms();
    if !forms.iter().any(|form| contains_token(&lowered, form)) {
        return Err(format!(
            "A nudge must carry its figure ({}); this rendering dropped it.",
            nudge.measurement().human()
        ));
    }
    Ok(())
}

/// Substring search that respects word boundaries, so the "13" in "2013" does
/// not count as having said thirteen.
fn contains_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    haystack.match_indices(needle).any(|(start, matched)| {
        let end = start + matched.len();
        let before_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|character| !character.is_alphanumeric());
        let after_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|character| !character.is_alphanumeric());
        before_ok && after_ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;

    fn span(name: &str, start: i64, end: i64, active: i64, closed: bool) -> ActivitySessionSpan {
        ActivitySessionSpan {
            application: name.into(),
            bundle_id: Some(format!("com.test.{name}")),
            detail_level: ActivityDetailLevel::Application,
            started_at_unix_ms: start,
            ended_at_unix_ms: end,
            active_ms: active,
            sample_count: 1,
            closed,
        }
    }

    fn absence(start: i64, end: Option<i64>) -> ActivityAbsenceSpan {
        ActivityAbsenceSpan {
            started_at_unix_ms: start,
            ended_at_unix_ms: end,
        }
    }

    fn meal(at_unix_ms: i64, label: MealLabel) -> IntakeEntry {
        IntakeEntry {
            kind: IntakeKind::Meal,
            meal: Some(label),
            at_unix_ms,
            servings: 1,
            stated_at_unix_ms: at_unix_ms,
        }
    }

    fn caffeine(at_unix_ms: i64, servings: u32) -> IntakeEntry {
        IntakeEntry {
            kind: IntakeKind::Caffeine,
            meal: None,
            at_unix_ms,
            servings,
            stated_at_unix_ms: at_unix_ms,
        }
    }

    /// An ordinary moment at the machine: present, freshly observed, twenty
    /// minutes into the current run after a quarter-hour break.
    ///
    /// Deliberately *under* every threshold, so a test that wants one
    /// particular nudge gets one particular nudge. A fixture that quietly sat
    /// over the focus threshold would have every meal-gap assertion silently
    /// answered by a focus nudge instead.
    fn day(now: i64) -> (Vec<ActivitySessionSpan>, Vec<ActivityAbsenceSpan>) {
        (
            vec![span(
                "Xcode",
                now - 20 * MINUTE,
                now - 5_000,
                18 * MINUTE,
                false,
            )],
            vec![absence(now - 40 * MINUTE, Some(now - 25 * MINUTE))],
        )
    }

    fn signals_for(
        now: i64,
        sessions: &[ActivitySessionSpan],
        absences: &[ActivityAbsenceSpan],
        latest: &[IntakeEntry],
        counted: &[IntakeEntry],
        count_since: i64,
    ) -> CareSignals {
        derive_care_signals(&CareSignalInput {
            now_unix_ms: now,
            window_from_unix_ms: now - 24 * HOUR,
            sessions,
            absences,
            latest_intake: latest,
            counted_intake: counted,
            count_since_unix_ms: count_since,
            break_threshold_ms: CARE_BREAK_THRESHOLD_MS,
            sleep_gap_ms: CARE_SLEEP_GAP_MS,
            accessibility_granted: false,
        })
    }

    fn stated(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|key| (*key).to_string()).collect()
    }

    // -----------------------------------------------------------------------
    // Quiet hours
    // -----------------------------------------------------------------------

    /// The constants are a mirror of `quietHours.ts`, and a mirror that has
    /// drifted is worse than no mirror. Read the TypeScript rather than
    /// trusting a comment.
    #[test]
    fn the_quiet_window_matches_the_one_the_interface_enforces() {
        const QUIET_HOURS_TS: &str = include_str!("../../../apps/desktop/ui/src/quietHours.ts");
        assert!(
            QUIET_HOURS_TS.contains(&format!("QUIET_START_HOUR = {QUIET_START_HOUR}")),
            "quietHours.ts no longer starts silence at {QUIET_START_HOUR}"
        );
        assert!(
            QUIET_HOURS_TS.contains(&format!("QUIET_END_HOUR = {QUIET_END_HOUR}")),
            "quietHours.ts no longer releases at {QUIET_END_HOUR}"
        );
    }

    #[test]
    fn silence_covers_midnight_to_eight_and_nothing_else() {
        for hour in 0..24 {
            assert_eq!(
                is_within_quiet_window(hour),
                hour < 8,
                "hour {hour} classified wrongly"
            );
        }
    }

    /// The hold is a consent fact: eight in the morning stops the timer, not
    /// Eevee's silence.
    #[test]
    fn the_hold_outlives_the_window_until_he_actually_shows_up() {
        let clock = QuietClock {
            now_unix_ms: 1_000 * HOUR,
            local_hour: 9,
            period_end_unix_ms: 1_000 * HOUR - HOUR,
        };
        assert_eq!(quiet_phase(&clock, None), QuietPhase::Holding);
        // A question asked at 2am is before the release, so it does not count.
        assert_eq!(
            quiet_phase(&clock, Some(clock.period_end_unix_ms - 6 * HOUR)),
            QuietPhase::Holding
        );
        assert_eq!(
            quiet_phase(&clock, Some(clock.period_end_unix_ms)),
            QuietPhase::Off
        );
    }

    #[test]
    fn nothing_clears_the_window_itself() {
        let clock = QuietClock {
            now_unix_ms: 1_000 * HOUR,
            local_hour: 3,
            period_end_unix_ms: 1_000 * HOUR - 20 * HOUR,
        };
        // Even with the owner demonstrably at the machine and engaged seconds
        // ago, the window is the window.
        assert_eq!(
            quiet_phase(&clock, Some(clock.now_unix_ms)),
            QuietPhase::Silent
        );
    }

    // -----------------------------------------------------------------------
    // Signals
    // -----------------------------------------------------------------------

    /// "You've been staring at this for an hour": the unbroken part, measured
    /// from the end of the last break rather than from the start of the span.
    #[test]
    fn continuous_focus_starts_at_the_last_break_not_at_the_span() {
        let now = 100 * HOUR;
        let sessions = vec![span("Xcode", now - 3 * HOUR, now - 5_000, 2 * HOUR, false)];
        let absences = vec![absence(now - 2 * HOUR, Some(now - HOUR))];
        let signals = signals_for(now, &sessions, &absences, &[], &[], now - 6 * HOUR);
        let focus = signals.focus.expect("the span is open and fresh");
        assert_eq!(focus.session_started_at_unix_ms, now - 3 * HOUR);
        assert_eq!(focus.unbroken_since_unix_ms, now - HOUR);
        assert_eq!(focus.continuous_ms, HOUR, "not three hours");
        assert_eq!(signals.last_break.since_ms, HOUR);
        assert_eq!(
            signals.last_break.last_break_ended_at_unix_ms,
            Some(now - HOUR)
        );
    }

    /// A sampler that stopped is a stopped sampler, not a very long silence.
    #[test]
    fn a_stale_record_reports_no_focus_and_unknown_presence() {
        let now = 100 * HOUR;
        let sessions = vec![span("Xcode", now - 3 * HOUR, now - 2 * HOUR, HOUR, false)];
        let signals = signals_for(now, &sessions, &[], &[], &[], now - 6 * HOUR);
        assert!(!signals.observing);
        assert_eq!(signals.present, None);
        assert!(signals.focus.is_none());
    }

    /// A night breaks the run of being up; lunch does not.
    #[test]
    fn how_long_he_has_been_up_is_broken_by_sleep_and_not_by_lunch() {
        let now = 100 * HOUR;
        let sessions = vec![span(
            "Xcode",
            now - 20 * HOUR,
            now - 5_000,
            10 * HOUR,
            false,
        )];
        let absences = vec![
            absence(now - 18 * HOUR, Some(now - 10 * HOUR)),
            absence(now - 4 * HOUR, Some(now - 3 * HOUR)),
        ];
        let signals = signals_for(now, &sessions, &absences, &[], &[], now - 24 * HOUR);
        assert_eq!(signals.awake.since_unix_ms, now - 10 * HOUR);
        assert_eq!(signals.awake.ms, 10 * HOUR);
        assert!(!signals.awake.bounded_by_window);
    }

    /// The dishonest reading this guards against: a Mac that was switched off
    /// is not a Mac whose owner was awake at it.
    #[test]
    fn a_hole_in_observation_breaks_the_run_the_way_an_absence_does() {
        let now = 100 * HOUR;
        let sessions = vec![
            span("Xcode", now - 30 * HOUR, now - 26 * HOUR, 3 * HOUR, true),
            span("Xcode", now - 2 * HOUR, now - 5_000, HOUR, false),
        ];
        let signals = signals_for(now, &sessions, &[], &[], &[], now - 48 * HOUR);
        assert_eq!(
            signals.awake.since_unix_ms,
            now - 2 * HOUR,
            "twenty-four dark hours must not read as twenty-four hours awake"
        );
    }

    /// The target line's raw material.
    #[test]
    fn the_meal_gap_is_measured_from_the_meal_and_carries_its_label() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let lunch = meal(now - 13 * HOUR - 40 * MINUTE, MealLabel::Lunch);
        let signals = signals_for(
            now,
            &sessions,
            &absences,
            &[lunch],
            &[lunch],
            now - 6 * HOUR,
        );
        let last = signals.last_meal().expect("a meal was logged");
        assert_eq!(last.meal, Some(MealLabel::Lunch));
        assert_eq!(last.since_ms, 13 * HOUR + 40 * MINUTE);
        assert!(!signals.meal_log_empty);
    }

    /// Nothing logged is a fact about the log, and the signal says which.
    #[test]
    fn an_empty_meal_log_is_reported_as_an_empty_log() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let signals = signals_for(now, &sessions, &absences, &[], &[], now - 6 * HOUR);
        assert!(signals.meal_log_empty);
        assert!(signals.last_meal().is_none());
    }

    #[test]
    fn counts_sum_servings_at_or_after_the_reference_and_ignore_what_came_before() {
        let now = 100 * HOUR;
        let noon = now - 5 * HOUR;
        let entries = [
            caffeine(noon - HOUR, 2),
            caffeine(noon, 1),
            caffeine(noon + HOUR, 2),
            caffeine(noon + 2 * HOUR, 1),
        ];
        let (sessions, absences) = day(now);
        let signals = signals_for(now, &sessions, &absences, &entries, &entries, noon);
        let count = signals.count_of(IntakeKind::Caffeine).unwrap();
        assert_eq!(count.servings, 4, "the one before noon does not count");
        assert_eq!(count.entries, 3);
    }

    // -----------------------------------------------------------------------
    // The number
    // -----------------------------------------------------------------------

    /// The construction half of "a nudge must carry a real number".
    #[test]
    fn a_measurement_cannot_be_built_from_nothing() {
        assert_eq!(Measurement::duration(0, HOUR), None);
        assert_eq!(Measurement::duration(59 * MINUTE, HOUR), None);
        // Over the floor, but rounds to zero of any unit — still not a figure.
        assert_eq!(Measurement::duration(30_000, 1_000), None);
        assert_eq!(
            Measurement::duration(HOUR, 0),
            None,
            "a floor of zero is no floor"
        );
        assert_eq!(Measurement::servings(3, 4), None);
        assert_eq!(Measurement::servings(0, 0), None);
        assert!(Measurement::duration(HOUR, HOUR).is_some());
        assert!(Measurement::servings(4, 4).is_some());
    }

    /// Truncated down, always. A checkable figure must never exceed the thing
    /// it measures.
    #[test]
    fn a_duration_reads_as_a_round_figure_and_never_rounds_up() {
        let thirteen = Measurement::duration(13 * HOUR + 59 * MINUTE, HOUR).unwrap();
        assert_eq!(thirteen.human(), "13 hours");
        assert_eq!(thirteen.value(), 13);
        assert_eq!(
            Measurement::duration(HOUR, HOUR).unwrap().human(),
            "1 hour",
            "not '1 hours'"
        );
        assert_eq!(
            Measurement::duration(45 * MINUTE, 30 * MINUTE)
                .unwrap()
                .human(),
            "45 minutes"
        );
        assert_eq!(
            Measurement::duration(90 * MINUTE, HOUR).unwrap().human(),
            "1 hour"
        );
    }

    #[test]
    fn a_figure_knows_every_way_it_might_be_spoken() {
        let thirteen = Measurement::duration(13 * HOUR, HOUR).unwrap();
        assert!(thirteen.spoken_forms().contains(&"thirteen".to_string()));
        assert!(thirteen.spoken_forms().contains(&"13".to_string()));

        let hour = Measurement::duration(HOUR, HOUR).unwrap();
        assert!(hour.spoken_forms().contains(&"an hour".to_string()));

        let fifth = Measurement::servings(5, 4).unwrap();
        assert!(fifth.spoken_forms().contains(&"fifth".to_string()));
        assert!(fifth.spoken_forms().contains(&"five".to_string()));

        assert_eq!(cardinal_word(42).as_deref(), Some("forty-two"));
        assert_eq!(ordinal_word(21).as_deref(), Some("twenty-first"));
        assert_eq!(ordinal_word(30).as_deref(), Some("thirtieth"));
        assert_eq!(cardinal_word(100), None);
    }

    // -----------------------------------------------------------------------
    // The nudge policy
    // -----------------------------------------------------------------------

    fn nudge_input<'a>(
        signals: &'a CareSignals,
        quiet: QuietPhase,
        already_stated: &'a BTreeSet<String>,
        last_nudge_at_unix_ms: Option<i64>,
    ) -> NudgeInput<'a> {
        NudgeInput {
            signals,
            quiet,
            already_stated,
            last_nudge_at_unix_ms,
            reference: NudgeReference::Noon,
            thresholds: NudgeThresholds::default(),
            // Nothing looked, which is the pre-calendar behaviour every test
            // below was written against. The gate has its own tests.
            next_event_in_ms: None,
        }
    }

    /// The whole target line, end to end.
    #[test]
    fn thirteen_hours_since_lunch_becomes_a_nudge_that_says_so() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let lunch = meal(now - 13 * HOUR - 40 * MINUTE, MealLabel::Lunch);
        let signals = signals_for(
            now,
            &sessions,
            &absences,
            &[lunch],
            &[lunch],
            now - 5 * HOUR,
        );
        let empty = BTreeSet::new();
        let NudgeDecision::Speak(nudge) =
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &empty, None))
        else {
            panic!("a thirteen-hour meal gap is worth one sentence");
        };
        assert_eq!(nudge.kind(), NudgeKind::MealGap);
        assert_eq!(
            nudge.sentence(),
            "13 hours since you last ate. That was lunch."
        );
        assert_eq!(nudge.occasion(), format!("meal:{}", lunch.at_unix_ms));
    }

    /// The line this gate exists to stop: "go and eat", ninety seconds before a
    /// call he cannot be late for.
    #[test]
    fn a_nudge_that_is_due_is_held_when_a_meeting_is_about_to_start() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let lunch = meal(now - 13 * HOUR - 40 * MINUTE, MealLabel::Lunch);
        let signals = signals_for(
            now,
            &sessions,
            &absences,
            &[lunch],
            &[lunch],
            now - 5 * HOUR,
        );
        let empty = BTreeSet::new();
        let mut input = nudge_input(&signals, QuietPhase::Off, &empty, None);

        input.next_event_in_ms = Some(90_000);
        assert_eq!(
            decide_nudge(&input),
            NudgeDecision::Withheld(NudgeWithheld::MeetingImminent)
        );

        // Far enough out and the same nudge is worth saying — the gate is about
        // his next few minutes, not a new reason to stay quiet all day.
        input.next_event_in_ms = Some(4 * HOUR);
        assert!(matches!(decide_nudge(&input), NudgeDecision::Speak(_)));

        // And a caller that cannot see his calendar gets the old behaviour
        // rather than a silent claim that he has nothing on.
        input.next_event_in_ms = None;
        assert!(matches!(decide_nudge(&input), NudgeDecision::Speak(_)));
    }

    /// Quiet hours are not weighed against anything, including this.
    #[test]
    fn the_meeting_gate_never_overrides_the_quiet_window() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let lunch = meal(now - 13 * HOUR, MealLabel::Lunch);
        let signals = signals_for(
            now,
            &sessions,
            &absences,
            &[lunch],
            &[lunch],
            now - 5 * HOUR,
        );
        let empty = BTreeSet::new();
        let mut input = nudge_input(&signals, QuietPhase::Silent, &empty, None);
        input.next_event_in_ms = Some(4 * HOUR);
        assert_eq!(
            decide_nudge(&input),
            NudgeDecision::Withheld(NudgeWithheld::QuietWindow)
        );
    }

    /// "That's your fifth since noon."
    #[test]
    fn a_count_nudge_names_the_number_and_the_reference() {
        let now = 100 * HOUR;
        let noon = now - 5 * HOUR;
        let (sessions, absences) = day(now);
        let entries = (0..5)
            .map(|n| caffeine(noon + n * 30 * MINUTE, 1))
            .collect::<Vec<_>>();
        // Fed within the meal threshold so the meal gap does not outrank it.
        let recent = meal(now - HOUR, MealLabel::Lunch);
        let latest = [recent];
        let signals = signals_for(now, &sessions, &absences, &latest, &entries, noon);
        let empty = BTreeSet::new();
        let NudgeDecision::Speak(nudge) =
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &empty, None))
        else {
            panic!("five since noon is over the threshold");
        };
        assert_eq!(nudge.kind(), NudgeKind::IntakeCount);
        assert_eq!(nudge.sentence(), "That's 5 since noon.");
        assert!(validate_nudge_speech(&nudge, "That's your fifth since noon.").is_ok());
    }

    /// "You've been staring at this file for an hour" — degraded honestly to
    /// the application, because Accessibility is not granted.
    #[test]
    fn a_focus_nudge_names_the_application_and_says_it_is_only_that() {
        let now = 100 * HOUR;
        let sessions = vec![span("Xcode", now - 3 * HOUR, now - 5_000, 2 * HOUR, false)];
        let absences = vec![absence(now - 2 * HOUR, Some(now - HOUR))];
        let recent = meal(now - HOUR, MealLabel::Lunch);
        let latest = [recent];
        let signals = signals_for(now, &sessions, &absences, &latest, &[], now - 5 * HOUR);
        let empty = BTreeSet::new();
        let NudgeDecision::Speak(nudge) =
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &empty, None))
        else {
            panic!("an unbroken hour is worth one sentence");
        };
        assert_eq!(nudge.kind(), NudgeKind::ContinuousFocus);
        assert_eq!(nudge.subject(), Some("Xcode"));
        assert_eq!(nudge.detail_level(), ActivityDetailLevel::Application);
        assert_eq!(nudge.sentence(), "1 hour in Xcode, unbroken.");
    }

    /// An empty log is quoted as an empty log, never as an empty stomach.
    #[test]
    fn with_nothing_logged_the_claim_is_about_the_record_not_about_him() {
        let now = 100 * HOUR;
        let sessions = vec![span("Xcode", now - 9 * HOUR, now - 5_000, 6 * HOUR, false)];
        let signals = signals_for(now, &sessions, &[], &[], &[], now - 5 * HOUR);
        let empty = BTreeSet::new();
        let NudgeDecision::Speak(nudge) =
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &empty, None))
        else {
            panic!("nine hours of watching with nothing logged is worth saying once");
        };
        assert_eq!(nudge.kind(), NudgeKind::MealGap);
        assert_eq!(
            nudge.sentence(),
            "Nothing logged as eaten in the 9 hours I have been watching."
        );
        assert!(
            !nudge.sentence().contains("since you last ate"),
            "Eevee has no idea when he last ate and must not imply she does"
        );
    }

    // --- Quiet hours, hard ---

    /// Nothing gets through the window. Not a fourteen-hour meal gap, not a
    /// six-hour unbroken session, nothing.
    #[test]
    fn the_quiet_window_suppresses_every_nudge_however_overdue() {
        let now = 100 * HOUR;
        let sessions = vec![span("Xcode", now - 8 * HOUR, now - 5_000, 7 * HOUR, false)];
        let lunch = meal(now - 20 * HOUR, MealLabel::Lunch);
        let coffee = (0..9)
            .map(|n| caffeine(now - 9 * HOUR + n * HOUR, 1))
            .collect::<Vec<_>>();
        let latest = [lunch];
        let signals = signals_for(now, &sessions, &[], &latest, &coffee, now - 12 * HOUR);
        // Everything is over threshold with plenty of margin.
        assert!(!candidates(&signals, NudgeReference::Noon, NudgeThresholds::default()).is_empty());
        let empty = BTreeSet::new();
        assert_eq!(
            decide_nudge(&nudge_input(&signals, QuietPhase::Silent, &empty, None)),
            NudgeDecision::Withheld(NudgeWithheld::QuietWindow)
        );
        assert_eq!(
            decide_nudge(&nudge_input(&signals, QuietPhase::Holding, &empty, None)),
            NudgeDecision::Withheld(NudgeWithheld::OwnerHasNotShownUp)
        );
    }

    /// The clock is the only input to the window, so a 3am nudge is impossible
    /// no matter what else is true. Swept across the whole day rather than
    /// asserted at one hour.
    #[test]
    fn no_hour_between_midnight_and_eight_can_produce_a_nudge() {
        let now = 100 * HOUR;
        let sessions = vec![span("Xcode", now - 8 * HOUR, now - 5_000, 7 * HOUR, false)];
        let lunch = meal(now - 20 * HOUR, MealLabel::Lunch);
        let latest = [lunch];
        let signals = signals_for(now, &sessions, &[], &latest, &[], now - 12 * HOUR);
        let empty = BTreeSet::new();
        for hour in 0..24 {
            let clock = QuietClock {
                now_unix_ms: now,
                local_hour: hour,
                period_end_unix_ms: now - 24 * HOUR,
            };
            // Engaged one second ago: the strongest possible consent signal.
            let phase = quiet_phase(&clock, Some(now));
            let decision = decide_nudge(&nudge_input(&signals, phase, &empty, None));
            if hour < 8 {
                assert_eq!(
                    decision,
                    NudgeDecision::Withheld(NudgeWithheld::QuietWindow),
                    "hour {hour} let a nudge through the window"
                );
            } else {
                assert!(
                    matches!(decision, NudgeDecision::Speak(_)),
                    "hour {hour} withheld a due nudge outside the window"
                );
            }
        }
    }

    // --- Once only ---

    /// The rule that decides whether the feature survives contact with him.
    #[test]
    fn a_nudge_is_stated_once_and_then_never_again() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let lunch = meal(now - 13 * HOUR, MealLabel::Lunch);
        let latest = [lunch];
        let signals = signals_for(now, &sessions, &absences, &latest, &[], now - 5 * HOUR);
        let empty = BTreeSet::new();
        let NudgeDecision::Speak(first) =
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &empty, None))
        else {
            panic!("the first one is due");
        };

        let said = stated(&[first.occasion()]);
        // Immediately after, an hour later, six hours later — the gap is
        // longer every time and the answer never changes. The record is rebuilt
        // at each instant so the sampler is still live and the refusal is the
        // once-only rule rather than a stale record.
        for later in [0, HOUR, 6 * HOUR] {
            let (sessions, absences) = day(now + later);
            let signals = signals_for(
                now + later,
                &sessions,
                &absences,
                &latest,
                &[],
                now - 5 * HOUR,
            );
            assert_eq!(
                decide_nudge(&nudge_input(&signals, QuietPhase::Off, &said, None)),
                NudgeDecision::Withheld(NudgeWithheld::AlreadyStated),
                "the same fact was raised twice, {later} ms later"
            );
        }
    }

    /// Eating creates a new occasion; that is the only thing that does.
    #[test]
    fn a_new_occasion_only_arrives_when_the_underlying_fact_changes() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let old = meal(now - 13 * HOUR, MealLabel::Lunch);
        let said = stated(&[&format!("meal:{}", old.at_unix_ms)]);

        // He eats, and much later the gap reopens against the new anchor.
        let dinner = meal(now - 7 * HOUR, MealLabel::Dinner);
        let latest = [dinner];
        let signals = signals_for(now, &sessions, &absences, &latest, &[], now - 5 * HOUR);
        let NudgeDecision::Speak(nudge) =
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &said, None))
        else {
            panic!("a fresh meal anchor is a fresh occasion");
        };
        assert_eq!(nudge.occasion(), format!("meal:{}", dinner.at_unix_ms));
        assert_eq!(
            nudge.sentence(),
            "7 hours since you last ate. That was dinner."
        );
    }

    /// A break resets focus; without one, the same hour is never mentioned
    /// twice however long it runs.
    #[test]
    fn a_focus_run_is_one_occasion_however_long_it_lasts() {
        let now = 100 * HOUR;
        let recent = meal(now - HOUR, MealLabel::Lunch);
        let latest = [recent];
        let sessions = vec![span("Xcode", now - 4 * HOUR, now - 5_000, 3 * HOUR, false)];
        let signals = signals_for(now, &sessions, &[], &latest, &[], now - 5 * HOUR);
        let NudgeDecision::Speak(first) = decide_nudge(&nudge_input(
            &signals,
            QuietPhase::Off,
            &BTreeSet::new(),
            None,
        )) else {
            panic!("four unbroken hours is due");
        };
        let said = stated(&[first.occasion()]);

        // Two hours further into the same unbroken run.
        let later = now + 2 * HOUR;
        let sessions = vec![span(
            "Xcode",
            now - 4 * HOUR,
            later - 5_000,
            5 * HOUR,
            false,
        )];
        let signals = signals_for(later, &sessions, &[], &latest, &[], now - 5 * HOUR);
        assert_eq!(
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &said, None)),
            NudgeDecision::Withheld(NudgeWithheld::AlreadyStated)
        );

        // He takes a break; the run that follows is a different run.
        let absences = vec![absence(later, Some(later + 20 * MINUTE))];
        let after = later + 90 * MINUTE;
        let sessions = vec![span(
            "Xcode",
            now - 4 * HOUR,
            after - 5_000,
            6 * HOUR,
            false,
        )];
        let signals = signals_for(after, &sessions, &absences, &latest, &[], now - 5 * HOUR);
        let NudgeDecision::Speak(second) =
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &said, None))
        else {
            panic!("a run after a break is a new run");
        };
        assert_ne!(second.occasion(), first.occasion());
    }

    /// Different facts must not arrive in one breath.
    #[test]
    fn two_different_nudges_are_spaced_rather_than_stacked() {
        let now = 100 * HOUR;
        let sessions = vec![span("Xcode", now - 4 * HOUR, now - 5_000, 3 * HOUR, false)];
        let lunch = meal(now - 13 * HOUR, MealLabel::Lunch);
        let latest = [lunch];
        let signals = signals_for(now, &sessions, &[], &latest, &[], now - 5 * HOUR);
        assert_eq!(
            candidates(&signals, NudgeReference::Noon, NudgeThresholds::default()).len(),
            2,
            "the meal gap and the focus run are both over threshold"
        );
        let empty = BTreeSet::new();
        assert_eq!(
            decide_nudge(&nudge_input(
                &signals,
                QuietPhase::Off,
                &empty,
                Some(now - 10 * MINUTE),
            )),
            NudgeDecision::Withheld(NudgeWithheld::TooSoon)
        );
        assert!(matches!(
            decide_nudge(&nudge_input(
                &signals,
                QuietPhase::Off,
                &empty,
                Some(now - 3 * HOUR),
            )),
            NudgeDecision::Speak(_)
        ));
    }

    /// Nobody is spoken to when nobody is there, and the two reasons are told
    /// apart.
    #[test]
    fn an_empty_chair_and_a_dead_sampler_are_different_silences() {
        let now = 100 * HOUR;
        let lunch = meal(now - 13 * HOUR, MealLabel::Lunch);
        let latest = [lunch];
        let empty = BTreeSet::new();

        let stale = vec![span("Xcode", now - 4 * HOUR, now - 2 * HOUR, HOUR, false)];
        let signals = signals_for(now, &stale, &[], &latest, &[], now - 5 * HOUR);
        assert_eq!(
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &empty, None)),
            NudgeDecision::Withheld(NudgeWithheld::NotObserving)
        );

        let live = vec![span("Xcode", now - 4 * HOUR, now - 5_000, HOUR, false)];
        let away = vec![absence(now - 30 * MINUTE, None)];
        let signals = signals_for(now, &live, &away, &latest, &[], now - 5 * HOUR);
        assert_eq!(
            decide_nudge(&nudge_input(&signals, QuietPhase::Off, &empty, None)),
            NudgeDecision::Withheld(NudgeWithheld::OwnerAway)
        );
    }

    #[test]
    fn nothing_due_is_reported_as_nothing_due() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let recent = meal(now - 30 * MINUTE, MealLabel::Lunch);
        let latest = [recent];
        let signals = signals_for(now, &sessions, &absences, &latest, &[], now - 5 * HOUR);
        assert_eq!(
            decide_nudge(&nudge_input(
                &signals,
                QuietPhase::Off,
                &BTreeSet::new(),
                None
            )),
            NudgeDecision::Withheld(NudgeWithheld::NothingDue)
        );
    }

    // -----------------------------------------------------------------------
    // What may be said
    // -----------------------------------------------------------------------

    /// The delivery half of "a nudge must carry a real number". Every nudge the
    /// policy can emit is checked, so this cannot rot as kinds are added.
    #[test]
    fn every_nudge_the_policy_emits_carries_its_own_figure() {
        let now = 100 * HOUR;
        let sessions = vec![span("Xcode", now - 8 * HOUR, now - 5_000, 6 * HOUR, false)];
        let lunch = meal(now - 13 * HOUR, MealLabel::Lunch);
        let coffee = (0..6)
            .map(|n| caffeine(now - 5 * HOUR + n * 30 * MINUTE, 1))
            .collect::<Vec<_>>();
        let latest = [lunch];
        let signals = signals_for(now, &sessions, &[], &latest, &coffee, now - 5 * HOUR);
        let all = candidates(&signals, NudgeReference::Noon, NudgeThresholds::default());
        assert_eq!(all.len(), 3, "all three kinds are exercised");

        for nudge in &all {
            let sentence = nudge.sentence();
            assert!(
                validate_nudge_speech(nudge, &sentence).is_ok(),
                "the runtime's own rendering failed its own validator: {sentence}"
            );
            assert!(
                sentence.chars().any(|character| character.is_ascii_digit()),
                "{sentence} has no figure in it"
            );
        }
        // And with nothing logged, which is the fourth shape a meal gap takes.
        let bare = signals_for(now, &sessions, &[], &[], &[], now - 5 * HOUR);
        for nudge in candidates(&bare, NudgeReference::Noon, NudgeThresholds::default()) {
            assert!(validate_nudge_speech(&nudge, &nudge.sentence()).is_ok());
        }
    }

    #[test]
    fn a_rendering_that_lost_the_number_is_rejected() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let lunch = meal(now - 13 * HOUR, MealLabel::Lunch);
        let latest = [lunch];
        let signals = signals_for(now, &sessions, &absences, &latest, &[], now - 5 * HOUR);
        let NudgeDecision::Speak(nudge) = decide_nudge(&nudge_input(
            &signals,
            QuietPhase::Off,
            &BTreeSet::new(),
            None,
        )) else {
            panic!("due");
        };

        for vague in [
            "You've been at that a while.",
            "It's been some time since you ate.",
            "You haven't eaten in ages.",
            "",
            "   ",
        ] {
            assert!(
                validate_nudge_speech(&nudge, vague).is_err(),
                "{vague:?} passed without a figure"
            );
        }
        // The digit inside a year is not the figure.
        assert!(validate_nudge_speech(&nudge, "Since 2013, apparently.").is_err());
        for good in [
            "Thirteen hours since you last ate. That was lunch.",
            "13 hours since food. Lunch.",
            "That was lunch, thirteen hours ago.",
        ] {
            assert!(validate_nudge_speech(&nudge, good).is_ok(), "{good:?}");
        }
    }

    /// Never moralise about rest — enforced, not merely written down.
    #[test]
    fn a_rendering_that_moralises_is_rejected_even_with_the_figure_intact() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let lunch = meal(now - 13 * HOUR, MealLabel::Lunch);
        let latest = [lunch];
        let signals = signals_for(now, &sessions, &absences, &latest, &[], now - 5 * HOUR);
        let NudgeDecision::Speak(nudge) = decide_nudge(&nudge_input(
            &signals,
            QuietPhase::Off,
            &BTreeSet::new(),
            None,
        )) else {
            panic!("due");
        };

        for nagging in [
            "Thirteen hours since you ate. You should eat something.",
            "Thirteen hours. Maybe it's time to call it a night.",
            "Thirteen hours since lunch — why don't you take a break?",
            "Thirteen hours. Go to bed.",
            "Thirteen hours since you ate, and don't forget to drink something.",
        ] {
            assert!(
                validate_nudge_speech(&nudge, nagging).is_err(),
                "{nagging:?} was allowed through"
            );
        }
    }

    #[test]
    fn a_nudge_that_ran_on_into_a_lecture_is_rejected() {
        let now = 100 * HOUR;
        let (sessions, absences) = day(now);
        let lunch = meal(now - 13 * HOUR, MealLabel::Lunch);
        let latest = [lunch];
        let signals = signals_for(now, &sessions, &absences, &latest, &[], now - 5 * HOUR);
        let NudgeDecision::Speak(nudge) = decide_nudge(&nudge_input(
            &signals,
            QuietPhase::Off,
            &BTreeSet::new(),
            None,
        )) else {
            panic!("due");
        };
        let lecture = format!(
            "Thirteen hours since you last ate. {}",
            "Something else. ".repeat(20)
        );
        assert!(validate_nudge_speech(&nudge, &lecture).is_err());
    }

    /// The contract handed to the model has to actually say the things the
    /// validator enforces, or the first rejection is a surprise.
    #[test]
    fn the_speech_contract_states_the_rules_the_validator_applies() {
        let lowered = NUDGE_SPEECH_CONTRACT.to_lowercase();
        assert!(lowered.contains("once"));
        assert!(lowered.contains("figure"));
        assert!(lowered.contains("rest"));
        assert!(lowered.contains("do not repeat"));
    }
}
