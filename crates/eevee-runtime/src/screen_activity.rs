//! What Eevee is allowed to know about the screen in front of her owner, and
//! how a stream of cheap samples becomes "fifty-two minutes on this".
//!
//! # The line this exists to make true
//!
//! "Fifty-two minutes. You changed two characters and reverted both." Eevee
//! said that to an owner whose machine she could not see at all. The half of it
//! this module can honestly supply is the fifty-two minutes: which application
//! has been in front, since when, and whether he was actually there for it.
//!
//! # Why the policy is here and the sampling is not
//!
//! Nothing in this crate opens a file or spawns a process, so the two macOS
//! probes (`lsappinfo` for the frontmost application, `ioreg` for the HID idle
//! clock) live in `apps/desktop`. What lives here is the part that has to be
//! *right*: when one span of attention ends and the next begins, how much of a
//! span the owner was present for, when an absence started, and what a window
//! of history adds up to. All of it is a pure function of a sample stream, so
//! all of it is testable without a Mac, a clock or a database.
//!
//! # The three things that make the record honest
//!
//! **Presence is measured, not assumed.** Every sample carries the HID idle
//! clock, so a span's *wall* time and the time the owner was actually at the
//! keyboard are two different numbers and are stored as two different numbers.
//! Fifty-two minutes of wall time with a forty-minute lunch in it is not fifty-
//! two minutes of work, and Eevee must not be able to say it was.
//!
//! **An absence knows when it started, exactly.** The idle clock is not a
//! sample — it is a measurement of how long ago the last input was, so the
//! start of an absence is *backdated* from it rather than rounded to the
//! sampling grid. "You've been away since 3:20" is true to the second no matter
//! how slowly Eevee was sampling, which is what lets the sampler slow right
//! down while he is gone.
//!
//! **A gap is not a span.** If Eevee stops sampling — the app quits, the Mac
//! sleeps — the open span is closed at the last moment she actually observed,
//! not extended across the dark. See [`ACTIVITY_MAX_SAMPLE_GAP_MS`]. Dwell that
//! survives a restart is a feature; dwell that survives an overnight shutdown
//! is a lie.
//!
//! # What is never recorded
//!
//! The name of an application and, where the grant exists, the title of a
//! window. Never the contents of a window, never a document's bytes, never a
//! keystroke. See [`ActivityDetailLevel`] for the honesty rule that goes with
//! that: a caller must always be able to tell "he was in the editor" from "he
//! was editing auth.rs", because the second needs an Accessibility grant that
//! may not exist.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How often the sampler looks while the owner is present.
///
/// Fifteen seconds is chosen against the claim, not against the hardware. The
/// error in a dwell figure is bounded by one interval on each end, so at 15 s a
/// "fifty-two minutes" is right to within half a percent and can never round to
/// the wrong minute. A 60 s cadence would put the error at the granularity of
/// the sentence itself, which is the one place it must not be.
///
/// The cost was measured on the owner's Mac rather than guessed: the two probes
/// together are about 20 ms of CPU, so 15 s sampling is roughly 0.13% of one
/// core. That is cheap enough that the argument above is the only one that had
/// to be made.
pub const ACTIVITY_SAMPLE_INTERVAL_MS: u64 = 15_000;

/// How often the sampler looks while the owner is away.
///
/// Sampling four times slower while he is gone costs *nothing* in the figures
/// that matter, and that is a property of the idle clock rather than a
/// tolerance being accepted: an absence's start is backdated from the HID
/// reading, so it stays exact at any cadence, and dwell accrues no active time
/// during an absence to be imprecise about. What the slower cadence does cost
/// is up to a minute of latency in noticing he came back — the one figure that
/// nothing can backdate — and a minute of lag on "he's at his desk again" is
/// not a claim anyone makes to the second.
pub const ACTIVITY_AWAY_SAMPLE_INTERVAL_MS: u64 = 60_000;

/// Idle time past which the owner counts as away rather than thinking.
///
/// Only absence *spans* use a threshold at all — active time is computed from
/// the idle clock exactly (see [`ActivityTracker::observe`]), so this number
/// never distorts a dwell figure. What it decides is when Eevee is entitled to
/// say "you've been away since", and five minutes is the shortest gap that is
/// unambiguously a person leaving rather than a person reading.
pub const ACTIVITY_AWAY_THRESHOLD_MS: i64 = 5 * 60 * 1_000;

/// The longest gap between two samples that still counts as continuous
/// observation.
///
/// Three away-cadence intervals: long enough that a slow tick, a busy machine
/// or a quick relaunch does not shatter a real span, short enough that a
/// sleeping Mac cannot be mistaken for a long afternoon in one editor. Past
/// this, whatever was open is closed at the last observed moment and a new span
/// begins — Eevee reports what she watched, not what she assumes happened.
pub const ACTIVITY_MAX_SAMPLE_GAP_MS: i64 = 3 * ACTIVITY_AWAY_SAMPLE_INTERVAL_MS as i64;

/// Ceiling on the window an activity summary may cover.
pub const ACTIVITY_SUMMARY_MAX_WINDOW_MINUTES: u64 = 14 * 24 * 60;
/// Window used when a summary does not ask for one.
pub const ACTIVITY_SUMMARY_DEFAULT_WINDOW_MINUTES: u64 = 60;
/// Ceiling on applications returned in one summary.
pub const ACTIVITY_SUMMARY_MAX_APPLICATIONS: u64 = 50;
/// Ceiling on absence spans returned in one summary.
pub const ACTIVITY_SUMMARY_MAX_ABSENCES: usize = 50;
/// Default gap that breaks a run of "he has been up since".
///
/// Four hours. A summary asked for the longest continuous stretch the owner was
/// around must not have that stretch broken by lunch, and must be broken by a
/// night's sleep; four hours is comfortably between the two.
pub const ACTIVITY_AWAKE_DEFAULT_GAP_MINUTES: u64 = 240;
/// Longest application name kept. A name is a label, not a payload.
pub const ACTIVITY_NAME_MAX_CHARS: usize = 120;

/// How much of the screen the record actually describes.
///
/// This is the honesty rule the whole module turns on. macOS hands out the
/// frontmost application's name to anyone who asks; the *title* of its window,
/// and with it any hint of which file is open, requires an Accessibility grant.
/// A caller has to be able to tell "he was in the editor for fifty-two minutes"
/// from "he was editing auth.rs for fifty-two minutes", so the level is stored
/// on every span rather than inferred later, and a span recorded before a grant
/// existed keeps saying so forever.
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ActivityDetailLevel {
    /// The name of the frontmost application, and nothing else.
    #[default]
    Application,
    /// The application plus the title of its focused window.
    ///
    /// Reachable only with an Accessibility grant. The vocabulary exists here
    /// so that the storage shape, the tools and the caveat text below are
    /// already able to say which of the two a row is — a record that had to be
    /// migrated to express the distinction would express it for new rows only,
    /// which is the half that does not matter.
    Window,
}

impl ActivityDetailLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Window => "window",
        }
    }

    pub fn from_label(label: &str) -> Self {
        match label {
            "window" => Self::Window,
            // Anything unrecognised reads as the *lesser* claim. A row whose
            // level could not be parsed must not be taken to contain more than
            // it does.
            _ => Self::Application,
        }
    }
}

/// The sentence a caller must be shown alongside app-level data.
///
/// Three cases and not two, because "Eevee cannot see the window" and "Eevee
/// can see the window and does not look" are different facts about the owner's
/// machine, and only the first is something he can change.
pub const fn activity_detail_caveat(
    level: ActivityDetailLevel,
    accessibility_granted: bool,
) -> &'static str {
    match (level, accessibility_granted) {
        (ActivityDetailLevel::Application, false) => {
            "Accessibility is not granted, so Eevee can name the application in front but not the window or the file open in it."
        }
        (ActivityDetailLevel::Application, true) => {
            "Eevee records application names only. Accessibility is granted, so window titles are available, but none are captured."
        }
        (ActivityDetailLevel::Window, _) => {
            "Eevee records the application and the title of its focused window. Window contents are never captured."
        }
    }
}

/// The frontmost application, as macOS names it.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ObservedApplication {
    pub name: String,
    /// `None` for the handful of processes macOS runs without one.
    pub bundle_id: Option<String>,
}

impl ObservedApplication {
    /// Build one with both fields bounded, because these strings come from
    /// another process's stdout and end up in a database and a model context.
    pub fn new(name: &str, bundle_id: Option<&str>) -> Option<Self> {
        let name = bounded_name(name)?;
        Some(Self {
            name,
            bundle_id: bundle_id.and_then(bounded_name),
        })
    }

    /// The key two spans are compared on.
    ///
    /// The bundle id where there is one, because a display name can change
    /// under the same app (a document name in the title, a localisation) and
    /// splitting one span into two on that would invent an application switch
    /// that never happened.
    fn identity(&self) -> &str {
        self.bundle_id.as_deref().unwrap_or(&self.name)
    }
}

fn bounded_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(ACTIVITY_NAME_MAX_CHARS).collect())
}

/// One observation.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivitySample {
    pub at_unix_ms: i64,
    /// `None` when nothing is frontmost — the login window, a locked screen, a
    /// probe that could not resolve the answer. Recorded as "no span", never as
    /// a guess at the last one.
    pub application: Option<ObservedApplication>,
    /// Milliseconds since the last human input, from the HID idle clock.
    pub idle_ms: i64,
    pub detail_level: ActivityDetailLevel,
}

/// One contiguous span of attention, as it is stored and read back.
///
/// `started_at_unix_ms` is the natural key: spans do not overlap, so the moment
/// one began identifies it, and no row id has to be threaded back into the
/// tracker for it to extend what it opened.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivitySessionSpan {
    pub application: String,
    pub bundle_id: Option<String>,
    pub detail_level: ActivityDetailLevel,
    pub started_at_unix_ms: i64,
    /// The last moment Eevee actually observed this span. Not "now" — an open
    /// span whose sampler died stops here, and the gap after it is visible.
    pub ended_at_unix_ms: i64,
    /// Of the wall time above, how much the owner was at the keyboard for.
    pub active_ms: i64,
    pub sample_count: i64,
    /// `false` while this is the span in progress.
    pub closed: bool,
}

impl ActivitySessionSpan {
    pub const fn wall_ms(&self) -> i64 {
        self.ended_at_unix_ms
            .saturating_sub(self.started_at_unix_ms)
    }
}

/// One span the owner was away for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActivityAbsenceSpan {
    /// Backdated from the idle clock, so this is when he actually stopped
    /// touching the machine rather than when Eevee next looked.
    pub started_at_unix_ms: i64,
    /// `None` while he is still away.
    pub ended_at_unix_ms: Option<i64>,
}

impl ActivityAbsenceSpan {
    pub fn duration_ms(&self, now_unix_ms: i64) -> i64 {
        self.ended_at_unix_ms
            .unwrap_or(now_unix_ms)
            .saturating_sub(self.started_at_unix_ms)
            .max(0)
    }
}

/// What the tracker asks the store to do.
///
/// Deliberately a list of small, idempotent statements about one keyed row
/// rather than "save this state": the sampler is the only writer, it writes
/// once per tick, and a crash between two of these leaves a record that is
/// merely shorter than the truth rather than one that disagrees with it.
#[derive(Clone, Debug, PartialEq)]
pub enum ActivityWrite {
    OpenSession(ActivitySessionSpan),
    ExtendSession {
        started_at_unix_ms: i64,
        ended_at_unix_ms: i64,
        active_ms: i64,
        sample_count: i64,
    },
    CloseSession {
        started_at_unix_ms: i64,
        ended_at_unix_ms: i64,
    },
    OpenAbsence {
        started_at_unix_ms: i64,
    },
    CloseAbsence {
        started_at_unix_ms: i64,
        ended_at_unix_ms: i64,
    },
}

/// The sampler's state machine: samples in, writes out, no clock and no I/O.
#[derive(Clone, Debug, Default)]
pub struct ActivityTracker {
    session: Option<ActivitySessionSpan>,
    absence: Option<ActivityAbsenceSpan>,
    last_sample_at_unix_ms: Option<i64>,
}

impl ActivityTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pick up whatever a previous run left open.
    ///
    /// This is what makes dwell survive a restart. The spans are adopted as
    /// they stand, and the *next* sample decides whether they continue: if it
    /// lands within [`ACTIVITY_MAX_SAMPLE_GAP_MS`] of where the old run stopped
    ///, the fifty-two minutes carries across the relaunch; if it does not, the
    /// old span is closed where it really ended and a new one starts. The
    /// tracker never has to know which happened.
    pub fn resume(
        session: Option<ActivitySessionSpan>,
        absence: Option<ActivityAbsenceSpan>,
    ) -> Self {
        let last_sample_at_unix_ms = session.as_ref().map(|span| span.ended_at_unix_ms);
        Self {
            session,
            absence,
            last_sample_at_unix_ms,
        }
    }

    pub fn open_session(&self) -> Option<&ActivitySessionSpan> {
        self.session.as_ref()
    }

    pub fn open_absence(&self) -> Option<ActivityAbsenceSpan> {
        self.absence
    }

    /// Fold one sample in and say what to persist.
    ///
    /// The active-time rule is the part worth reading twice. A sample says "the
    /// last input was `idle_ms` ago", so over an interval of `elapsed` the owner
    /// was at the keyboard for `elapsed - min(idle_ms, elapsed)` — exactly, with
    /// no threshold anywhere. Fifteen seconds with three seconds idle is twelve
    /// seconds of presence; fifteen seconds with an hour idle is none. That is
    /// why [`ACTIVITY_AWAY_THRESHOLD_MS`] never touches a dwell figure: it
    /// decides only when an *absence* is worth naming.
    pub fn observe(&mut self, sample: &ActivitySample) -> Vec<ActivityWrite> {
        let mut writes = Vec::new();
        let elapsed = self
            .last_sample_at_unix_ms
            .map(|previous| sample.at_unix_ms.saturating_sub(previous));
        // A negative elapsed means the wall clock moved backwards under us.
        // Treated as a gap rather than as a negative interval, because the one
        // thing that must not happen is time being subtracted from a span.
        let continuous =
            elapsed.is_some_and(|elapsed| (0..=ACTIVITY_MAX_SAMPLE_GAP_MS).contains(&elapsed));

        if !continuous {
            writes.extend(self.close_everything());
        }

        writes.extend(self.observe_absence(sample, continuous));
        writes.extend(self.observe_session(sample, elapsed.filter(|_| continuous)));

        self.last_sample_at_unix_ms = Some(sample.at_unix_ms);
        writes
    }

    /// Close whatever is open, at the last moment it was observed.
    ///
    /// Called on a gap and on shutdown. The end is the recorded end, never
    /// "now": a span Eevee was not watching must not grow while she was away
    /// from it.
    pub fn close_everything(&mut self) -> Vec<ActivityWrite> {
        let mut writes = Vec::new();
        if let Some(session) = self.session.take() {
            writes.push(ActivityWrite::CloseSession {
                started_at_unix_ms: session.started_at_unix_ms,
                ended_at_unix_ms: session.ended_at_unix_ms,
            });
        }
        if let Some(absence) = self.absence.take()
            && let Some(ended_at_unix_ms) = self.last_sample_at_unix_ms
        {
            writes.push(ActivityWrite::CloseAbsence {
                started_at_unix_ms: absence.started_at_unix_ms,
                ended_at_unix_ms,
            });
        }
        writes
    }

    fn observe_absence(&mut self, sample: &ActivitySample, continuous: bool) -> Vec<ActivityWrite> {
        let away = sample.idle_ms >= ACTIVITY_AWAY_THRESHOLD_MS;
        match (self.absence, away) {
            (None, true) => {
                // Backdated, which is the whole reason this is worth recording:
                // the idle clock knows when the last keystroke was, so "away
                // since 3:20" does not depend on when Eevee next looked. A
                // gap in observation does not spoil it either — the reading is
                // about the machine, not about the sampler.
                let started_at_unix_ms = sample.at_unix_ms.saturating_sub(sample.idle_ms);
                self.absence = Some(ActivityAbsenceSpan {
                    started_at_unix_ms,
                    ended_at_unix_ms: None,
                });
                vec![ActivityWrite::OpenAbsence { started_at_unix_ms }]
            }
            (Some(absence), false) => {
                self.absence = None;
                vec![ActivityWrite::CloseAbsence {
                    started_at_unix_ms: absence.started_at_unix_ms,
                    ended_at_unix_ms: sample.at_unix_ms,
                }]
            }
            // Still away, and continuously observed: nothing to write, the row
            // is already open and its end is read as "now" until it closes.
            (Some(_), true) if continuous => Vec::new(),
            // Still away across a gap. `close_everything` already dropped the
            // old row, so this reopens one from the live idle reading.
            (Some(_), true) => {
                let started_at_unix_ms = sample.at_unix_ms.saturating_sub(sample.idle_ms);
                self.absence = Some(ActivityAbsenceSpan {
                    started_at_unix_ms,
                    ended_at_unix_ms: None,
                });
                vec![ActivityWrite::OpenAbsence { started_at_unix_ms }]
            }
            (None, false) => Vec::new(),
        }
    }

    fn observe_session(
        &mut self,
        sample: &ActivitySample,
        elapsed: Option<i64>,
    ) -> Vec<ActivityWrite> {
        let Some(application) = sample.application.as_ref() else {
            // Nothing is frontmost. Close rather than guess.
            let mut writes = Vec::new();
            if let Some(session) = self.session.take() {
                writes.push(ActivityWrite::CloseSession {
                    started_at_unix_ms: session.started_at_unix_ms,
                    ended_at_unix_ms: session.ended_at_unix_ms,
                });
            }
            return writes;
        };

        let same = self.session.as_ref().is_some_and(|session| {
            session.bundle_id.as_deref().unwrap_or(&session.application) == application.identity()
        });
        if same && let Some(elapsed) = elapsed {
            let session = self.session.as_mut().expect("same implies a session");
            session.ended_at_unix_ms = sample.at_unix_ms;
            session.active_ms += elapsed.saturating_sub(sample.idle_ms.min(elapsed)).max(0);
            session.sample_count += 1;
            return vec![ActivityWrite::ExtendSession {
                started_at_unix_ms: session.started_at_unix_ms,
                ended_at_unix_ms: session.ended_at_unix_ms,
                active_ms: session.active_ms,
                sample_count: session.sample_count,
            }];
        }

        let mut writes = Vec::new();
        if let Some(previous) = self.session.take() {
            // A switch is observed *between* two samples, so the old span ends
            // where it was last seen and the new one starts now. The interval
            // between belongs to neither, which is the honest place to put a
            // couple of seconds nobody watched.
            writes.push(ActivityWrite::CloseSession {
                started_at_unix_ms: previous.started_at_unix_ms,
                ended_at_unix_ms: previous.ended_at_unix_ms,
            });
        }
        let span = ActivitySessionSpan {
            application: application.name.clone(),
            bundle_id: application.bundle_id.clone(),
            detail_level: sample.detail_level,
            started_at_unix_ms: sample.at_unix_ms,
            ended_at_unix_ms: sample.at_unix_ms,
            active_ms: 0,
            sample_count: 1,
            closed: false,
        };
        self.session = Some(span.clone());
        writes.push(ActivityWrite::OpenSession(span));
        writes
    }
}

// ---------------------------------------------------------------------------
// Reading a window back
// ---------------------------------------------------------------------------

/// One application's share of a window.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityApplicationTotal {
    pub application: String,
    pub bundle_id: Option<String>,
    pub total_ms: i64,
    pub active_ms: i64,
    pub session_count: u64,
    pub longest_session_ms: i64,
    pub last_seen_unix_ms: i64,
}

/// One absence, as a summary reports it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActivityAbsenceSummary {
    pub started_at_unix_ms: i64,
    pub ended_at_unix_ms: Option<i64>,
    pub duration_ms: i64,
    pub ongoing: bool,
}

/// What a window of history adds up to.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivitySummary {
    pub from_unix_ms: i64,
    pub to_unix_ms: i64,
    pub window_ms: i64,
    /// How much of the window Eevee was actually watching. The complement is
    /// reported too, because a summary of a window she was absent from must
    /// read as "I did not see it", not as "nothing happened".
    pub observed_ms: i64,
    pub unobserved_ms: i64,
    pub applications: Vec<ActivityApplicationTotal>,
    pub application_count: u64,
    pub truncated: bool,
    pub switch_count: u64,
    pub away_ms: i64,
    pub absences: Vec<ActivityAbsenceSummary>,
    pub longest_absence_ms: i64,
    /// The longest stretch he was around for, unbroken by an absence or by a
    /// hole in observation longer than the caller's gap. This is the figure
    /// behind "you've been awake since Thursday morning".
    pub longest_presence_ms: i64,
    pub longest_presence_started_at_unix_ms: Option<i64>,
    /// The most detailed level any span in the window carries.
    pub detail_level: ActivityDetailLevel,
}

/// Aggregate a window. Pure: every input is passed in, including the clock.
pub fn summarise_activity(
    from_unix_ms: i64,
    to_unix_ms: i64,
    now_unix_ms: i64,
    sessions: &[ActivitySessionSpan],
    absences: &[ActivityAbsenceSpan],
    awake_gap_ms: i64,
    max_applications: usize,
) -> ActivitySummary {
    let to_unix_ms = to_unix_ms.max(from_unix_ms);
    let window_ms = to_unix_ms - from_unix_ms;

    let mut totals: BTreeMap<String, ActivityApplicationTotal> = BTreeMap::new();
    let mut coverage: Vec<(i64, i64)> = Vec::new();
    let mut detail_level = ActivityDetailLevel::Application;
    let mut switch_count = 0u64;

    for session in sessions {
        let start = session.started_at_unix_ms.max(from_unix_ms);
        let end = session.ended_at_unix_ms.min(to_unix_ms);
        if end <= start {
            continue;
        }
        switch_count += 1;
        coverage.push((start, end));
        if session.detail_level == ActivityDetailLevel::Window {
            detail_level = ActivityDetailLevel::Window;
        }
        let clipped = end - start;
        // Only the two spans that straddle the window's edges are affected, and
        // the alternatives are both worse: dropping their active time
        // undercounts a whole span, keeping it whole overcounts one. Prorating
        // is the only choice whose error is bounded by the clipping itself.
        let wall = session.wall_ms();
        let active = if wall <= 0 {
            0
        } else {
            (session.active_ms.clamp(0, wall) as i128 * clipped as i128 / wall as i128) as i64
        };
        let entry = totals
            .entry(
                session
                    .bundle_id
                    .clone()
                    .unwrap_or_else(|| session.application.clone()),
            )
            .or_insert_with(|| ActivityApplicationTotal {
                application: session.application.clone(),
                bundle_id: session.bundle_id.clone(),
                total_ms: 0,
                active_ms: 0,
                session_count: 0,
                longest_session_ms: 0,
                last_seen_unix_ms: 0,
            });
        entry.total_ms += clipped;
        entry.active_ms += active;
        entry.session_count += 1;
        entry.longest_session_ms = entry.longest_session_ms.max(clipped);
        entry.last_seen_unix_ms = entry.last_seen_unix_ms.max(end);
    }

    let coverage = merged(coverage);
    let observed_ms = coverage.iter().map(|(start, end)| end - start).sum::<i64>();

    let mut clipped_absences: Vec<(i64, i64, bool)> = Vec::new();
    let mut away_ms = 0;
    for absence in absences {
        let open_end = absence.ended_at_unix_ms.unwrap_or(now_unix_ms);
        let start = absence.started_at_unix_ms.max(from_unix_ms);
        let end = open_end.min(to_unix_ms);
        if end <= start {
            continue;
        }
        away_ms += end - start;
        clipped_absences.push((start, end, absence.ended_at_unix_ms.is_none()));
    }
    clipped_absences.sort_by_key(|(start, _, _)| *start);
    let longest_absence_ms = clipped_absences
        .iter()
        .map(|(start, end, _)| end - start)
        .max()
        .unwrap_or_default();

    let (longest_presence_ms, longest_presence_started_at_unix_ms) = longest_presence(
        from_unix_ms,
        to_unix_ms,
        &coverage,
        &clipped_absences,
        awake_gap_ms,
    );

    let mut applications = totals.into_values().collect::<Vec<_>>();
    // Longest first: the question this answers is always "where did the time
    // go", and the answer's first row should be the answer.
    applications.sort_by(|left, right| {
        right
            .total_ms
            .cmp(&left.total_ms)
            .then_with(|| left.application.cmp(&right.application))
    });
    let application_count = applications.len() as u64;
    let truncated = applications.len() > max_applications;
    applications.truncate(max_applications);

    let absences = clipped_absences
        .iter()
        .rev()
        .take(ACTIVITY_SUMMARY_MAX_ABSENCES)
        .map(|&(start, end, ongoing)| ActivityAbsenceSummary {
            started_at_unix_ms: start,
            ended_at_unix_ms: (!ongoing).then_some(end),
            duration_ms: end - start,
            ongoing,
        })
        .collect();

    ActivitySummary {
        from_unix_ms,
        to_unix_ms,
        window_ms,
        observed_ms,
        unobserved_ms: (window_ms - observed_ms).max(0),
        applications,
        application_count,
        truncated,
        switch_count,
        away_ms,
        absences,
        longest_absence_ms,
        longest_presence_ms,
        longest_presence_started_at_unix_ms,
        detail_level,
    }
}

/// The longest run the owner was around for, and when it began.
///
/// Broken by two things, and the second is the one that keeps this honest: a
/// long absence, and a long hole in *observation*. Without the second, a Mac
/// that was switched off for three days would read as three days of unbroken
/// presence — the exact shape of claim ("you've been awake since Thursday") that
/// is worst to get wrong.
fn longest_presence(
    from_unix_ms: i64,
    to_unix_ms: i64,
    coverage: &[(i64, i64)],
    absences: &[(i64, i64, bool)],
    awake_gap_ms: i64,
) -> (i64, Option<i64>) {
    let mut breaks = absences
        .iter()
        .filter(|(start, end, _)| end - start >= awake_gap_ms)
        .map(|&(start, end, _)| (start, end))
        .collect::<Vec<_>>();
    let mut cursor = from_unix_ms;
    for &(start, end) in coverage {
        if start - cursor >= awake_gap_ms {
            breaks.push((cursor, start));
        }
        cursor = cursor.max(end);
    }
    if to_unix_ms - cursor >= awake_gap_ms {
        breaks.push((cursor, to_unix_ms));
    }
    breaks.sort();

    let mut best = 0;
    let mut best_start = None;
    let mut run_start = from_unix_ms;
    for (start, end) in breaks.into_iter().chain(std::iter::once((
        to_unix_ms.max(from_unix_ms),
        to_unix_ms.max(from_unix_ms),
    ))) {
        let run_end = start.max(run_start);
        if run_end - run_start > best {
            best = run_end - run_start;
            best_start = Some(run_start);
        }
        run_start = run_start.max(end);
    }
    (best, best_start.filter(|_| best > 0))
}

/// Union of possibly-overlapping intervals, in order.
fn merged(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.sort();
    let mut merged: Vec<(i64, i64)> = Vec::with_capacity(spans.len());
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// `3h 14m` — a duration in the shape a sentence is built from.
///
/// Deliberately compact and numeric. Turning "52m" into "fifty-two minutes" is
/// the model's job; deciding that it *was* fifty-two minutes is this crate's,
/// and the two must not be done by the same code.
pub fn human_duration_ms(milliseconds: i64) -> String {
    let seconds = milliseconds.max(0) / 1_000;
    let (days, hours, minutes) = (
        seconds / 86_400,
        seconds % 86_400 / 3_600,
        seconds % 3_600 / 60,
    );
    if days > 0 {
        return format!("{days}d {hours}h");
    }
    if hours > 0 {
        return format!("{hours}h {minutes}m");
    }
    if minutes > 0 {
        return format!("{minutes}m");
    }
    format!("{seconds}s")
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;

    fn application(name: &str) -> Option<ObservedApplication> {
        ObservedApplication::new(name, Some(&format!("com.test.{name}")))
    }

    fn sample(at_unix_ms: i64, name: &str, idle_ms: i64) -> ActivitySample {
        ActivitySample {
            at_unix_ms,
            application: application(name),
            idle_ms,
            detail_level: ActivityDetailLevel::Application,
        }
    }

    /// Feed a tracker a regular stream and hand back everything it asked to
    /// persist, so a test can assert on the record rather than on the state.
    fn drive(tracker: &mut ActivityTracker, samples: &[ActivitySample]) -> Vec<ActivityWrite> {
        samples
            .iter()
            .flat_map(|sample| tracker.observe(sample))
            .collect()
    }

    /// The target line, as a test. Fifty-two minutes in one editor, sampled
    /// every fifteen seconds, comes back as fifty-two minutes.
    #[test]
    fn a_long_dwell_in_one_application_is_one_span() {
        let mut tracker = ActivityTracker::new();
        let samples = (0..=208)
            .map(|tick| sample(1_000_000 + tick * 15_000, "Editor", 2_000))
            .collect::<Vec<_>>();
        let writes = drive(&mut tracker, &samples);

        assert_eq!(
            writes
                .iter()
                .filter(|write| matches!(write, ActivityWrite::OpenSession(_)))
                .count(),
            1,
            "one application in front is one span, however often it is sampled"
        );
        let session = tracker.open_session().expect("still open");
        assert_eq!(session.wall_ms(), 52 * MINUTE);
        // Two seconds idle out of every fifteen is thirteen seconds of presence.
        assert_eq!(session.active_ms, 208 * 13_000);
    }

    /// Presence is measured, not assumed: a lunch break inside a span does not
    /// count as time at the keyboard, and no threshold is involved.
    #[test]
    fn wall_time_and_time_at_the_keyboard_are_different_numbers() {
        let mut tracker = ActivityTracker::new();
        let mut samples = vec![sample(0, "Editor", 0)];
        // Ten minutes of work, then forty minutes away, then ten more.
        for tick in 1..=40 {
            samples.push(sample(tick * 15_000, "Editor", 1_000));
        }
        for tick in 41..=200 {
            samples.push(sample(tick * 15_000, "Editor", (tick - 40) * 15_000));
        }
        for tick in 201..=240 {
            samples.push(sample(tick * 15_000, "Editor", 1_000));
        }
        drive(&mut tracker, &samples);

        let session = tracker.open_session().expect("one unbroken span");
        assert_eq!(session.wall_ms(), 60 * MINUTE);
        // Roughly twenty minutes of it, and never sixty.
        assert!(
            (18 * MINUTE..=21 * MINUTE).contains(&session.active_ms),
            "active {} of wall {}",
            session.active_ms,
            session.wall_ms()
        );
    }

    /// The absence's start is the last keystroke, not the next sample. This is
    /// what lets the sampler slow down while he is gone without blurring the
    /// one figure anybody quotes.
    #[test]
    fn an_absence_starts_when_he_stopped_not_when_eevee_next_looked() {
        let mut tracker = ActivityTracker::new();
        let writes = drive(
            &mut tracker,
            &[
                sample(1_000_000, "Editor", 1_000),
                // Sampled a full minute later, by which point he has been gone
                // for twenty minutes.
                sample(1_060_000, "Editor", 20 * MINUTE),
            ],
        );
        let opened = writes
            .iter()
            .find_map(|write| match write {
                ActivityWrite::OpenAbsence { started_at_unix_ms } => Some(*started_at_unix_ms),
                _ => None,
            })
            .expect("an absence is recorded");
        assert_eq!(opened, 1_060_000 - 20 * MINUTE);
        assert_eq!(tracker.open_absence().unwrap().started_at_unix_ms, opened);

        let back = tracker.observe(&sample(1_075_000, "Editor", 500));
        assert!(matches!(
            back.as_slice(),
            [ActivityWrite::CloseAbsence { .. }, ..]
        ));
        assert!(tracker.open_absence().is_none());
    }

    /// Switching applications ends one span and begins another; it never
    /// rewrites the first one's end to the moment of the switch, because that
    /// moment was not observed.
    #[test]
    fn a_switch_closes_one_span_and_opens_the_next() {
        let mut tracker = ActivityTracker::new();
        let writes = drive(
            &mut tracker,
            &[
                sample(0, "Editor", 0),
                sample(15_000, "Editor", 0),
                sample(30_000, "Browser", 0),
            ],
        );
        assert_eq!(
            writes.last(),
            Some(&ActivityWrite::OpenSession(ActivitySessionSpan {
                application: "Browser".into(),
                bundle_id: Some("com.test.Browser".into()),
                detail_level: ActivityDetailLevel::Application,
                started_at_unix_ms: 30_000,
                ended_at_unix_ms: 30_000,
                active_ms: 0,
                sample_count: 1,
                closed: false,
            }))
        );
        assert!(writes.contains(&ActivityWrite::CloseSession {
            started_at_unix_ms: 0,
            ended_at_unix_ms: 15_000,
        }));
    }

    /// A display name that changes under a stable bundle id is the same
    /// application. Splitting there would invent a switch that never happened.
    #[test]
    fn a_renamed_window_does_not_look_like_an_application_switch() {
        let mut tracker = ActivityTracker::new();
        let mut second = sample(15_000, "Editor — auth.rs", 0);
        second.application = ObservedApplication::new("Editor — auth.rs", Some("com.test.Editor"));
        let writes = drive(&mut tracker, &[sample(0, "Editor", 0), second]);
        assert_eq!(
            writes
                .iter()
                .filter(|write| matches!(write, ActivityWrite::OpenSession(_)))
                .count(),
            1
        );
    }

    /// The line between "Eevee was restarted" and "the Mac was asleep". One
    /// preserves the dwell; the other must not.
    #[test]
    fn a_restart_keeps_the_dwell_and_a_dark_night_does_not() {
        let mut tracker = ActivityTracker::new();
        drive(
            &mut tracker,
            &(0..=100)
                .map(|tick| sample(tick * 15_000, "Editor", 0))
                .collect::<Vec<_>>(),
        );
        let carried = tracker.open_session().cloned().expect("open");

        // Relaunched eight seconds later: the span continues.
        let mut resumed = ActivityTracker::resume(Some(carried.clone()), None);
        resumed.observe(&sample(100 * 15_000 + 8_000, "Editor", 0));
        assert_eq!(
            resumed.open_session().unwrap().started_at_unix_ms,
            carried.started_at_unix_ms,
            "a relaunch must not throw away the dwell it already earned"
        );

        // Relaunched the next morning: the old span is closed where it really
        // ended, and today starts fresh.
        let mut overnight = ActivityTracker::resume(Some(carried.clone()), None);
        let writes = overnight.observe(&sample(
            carried.ended_at_unix_ms + 9 * 3_600_000,
            "Editor",
            0,
        ));
        assert!(writes.contains(&ActivityWrite::CloseSession {
            started_at_unix_ms: carried.started_at_unix_ms,
            ended_at_unix_ms: carried.ended_at_unix_ms,
        }));
        assert_ne!(
            overnight.open_session().unwrap().started_at_unix_ms,
            carried.started_at_unix_ms
        );
    }

    /// Nothing frontmost is recorded as nothing, not as more of the last thing.
    #[test]
    fn a_locked_screen_closes_the_span_rather_than_extending_it() {
        let mut tracker = ActivityTracker::new();
        drive(
            &mut tracker,
            &[sample(0, "Editor", 0), sample(15_000, "Editor", 0)],
        );
        let writes = tracker.observe(&ActivitySample {
            at_unix_ms: 30_000,
            application: None,
            idle_ms: 0,
            detail_level: ActivityDetailLevel::Application,
        });
        assert_eq!(
            writes,
            vec![ActivityWrite::CloseSession {
                started_at_unix_ms: 0,
                ended_at_unix_ms: 15_000,
            }]
        );
        assert!(tracker.open_session().is_none());
    }

    fn span(name: &str, start: i64, end: i64, active: i64) -> ActivitySessionSpan {
        ActivitySessionSpan {
            application: name.into(),
            bundle_id: Some(format!("com.test.{name}")),
            detail_level: ActivityDetailLevel::Application,
            started_at_unix_ms: start,
            ended_at_unix_ms: end,
            active_ms: active,
            sample_count: (end - start) / 15_000,
            closed: true,
        }
    }

    #[test]
    fn a_summary_ranks_applications_and_separates_wall_time_from_presence() {
        let summary = summarise_activity(
            0,
            120 * MINUTE,
            120 * MINUTE,
            &[
                span("Editor", 0, 60 * MINUTE, 50 * MINUTE),
                span("Browser", 60 * MINUTE, 75 * MINUTE, 15 * MINUTE),
                span("Editor", 75 * MINUTE, 90 * MINUTE, 15 * MINUTE),
            ],
            &[],
            4 * 60 * MINUTE,
            10,
        );
        assert_eq!(summary.applications[0].application, "Editor");
        assert_eq!(summary.applications[0].total_ms, 75 * MINUTE);
        assert_eq!(summary.applications[0].active_ms, 65 * MINUTE);
        assert_eq!(summary.applications[0].session_count, 2);
        assert_eq!(summary.applications[0].longest_session_ms, 60 * MINUTE);
        assert_eq!(summary.switch_count, 3);
        // Half an hour at the end that nobody watched, reported as such rather
        // than as half an hour of nothing happening.
        assert_eq!(summary.observed_ms, 90 * MINUTE);
        assert_eq!(summary.unobserved_ms, 30 * MINUTE);
    }

    /// A span that straddles the edge of the window contributes the part
    /// inside it, and its presence figure is scaled the same way.
    #[test]
    fn a_window_clips_the_spans_that_cross_its_edges() {
        let summary = summarise_activity(
            30 * MINUTE,
            90 * MINUTE,
            90 * MINUTE,
            &[span("Editor", 0, 60 * MINUTE, 30 * MINUTE)],
            &[],
            4 * 60 * MINUTE,
            10,
        );
        assert_eq!(summary.applications[0].total_ms, 30 * MINUTE);
        assert_eq!(summary.applications[0].active_ms, 15 * MINUTE);
    }

    /// "You've been awake since Thursday morning": the longest run unbroken by
    /// a gap the caller calls sleep-sized.
    #[test]
    fn the_longest_presence_run_is_broken_by_sleep_and_not_by_lunch() {
        let hour = 60 * MINUTE;
        let summary = summarise_activity(
            0,
            48 * hour,
            48 * hour,
            &[span("Editor", 0, 48 * hour, 30 * hour)],
            &[
                // A night.
                ActivityAbsenceSpan {
                    started_at_unix_ms: 8 * hour,
                    ended_at_unix_ms: Some(16 * hour),
                },
                // Lunch, which must not break the run.
                ActivityAbsenceSpan {
                    started_at_unix_ms: 20 * hour,
                    ended_at_unix_ms: Some(21 * hour),
                },
            ],
            4 * hour,
            10,
        );
        assert_eq!(summary.longest_presence_ms, 32 * hour);
        assert_eq!(summary.longest_presence_started_at_unix_ms, Some(16 * hour));
        assert_eq!(summary.longest_absence_ms, 8 * hour);
        assert_eq!(summary.away_ms, 9 * hour);
    }

    /// The dishonest reading this guards against: a Mac that was switched off
    /// is not a Mac whose owner was awake at it.
    #[test]
    fn unobserved_time_breaks_a_presence_run_just_as_an_absence_does() {
        let hour = 60 * MINUTE;
        let summary = summarise_activity(
            0,
            72 * hour,
            72 * hour,
            &[
                span("Editor", 0, 2 * hour, hour),
                span("Editor", 60 * hour, 66 * hour, 5 * hour),
            ],
            &[],
            4 * hour,
            10,
        );
        assert_eq!(
            summary.longest_presence_ms,
            6 * hour,
            "three days Eevee was not running must not read as three days awake"
        );
        assert_eq!(summary.longest_presence_started_at_unix_ms, Some(60 * hour));
    }

    #[test]
    fn an_ongoing_absence_is_measured_to_now_and_says_it_is_ongoing() {
        let summary = summarise_activity(
            0,
            60 * MINUTE,
            60 * MINUTE,
            &[span("Editor", 0, 60 * MINUTE, 30 * MINUTE)],
            &[ActivityAbsenceSpan {
                started_at_unix_ms: 40 * MINUTE,
                ended_at_unix_ms: None,
            }],
            4 * 60 * MINUTE,
            10,
        );
        assert_eq!(summary.away_ms, 20 * MINUTE);
        assert!(summary.absences[0].ongoing);
        assert_eq!(summary.absences[0].ended_at_unix_ms, None);
    }

    #[test]
    fn the_caveat_distinguishes_a_missing_grant_from_a_deliberate_limit() {
        let ungranted = activity_detail_caveat(ActivityDetailLevel::Application, false);
        let granted = activity_detail_caveat(ActivityDetailLevel::Application, true);
        assert!(ungranted.contains("not granted"));
        assert!(granted.contains("application names only"));
        assert_ne!(ungranted, granted);
        assert_eq!(
            ActivityDetailLevel::from_label("window"),
            ActivityDetailLevel::Window
        );
        // Fail towards the smaller claim.
        assert_eq!(
            ActivityDetailLevel::from_label("everything"),
            ActivityDetailLevel::Application
        );
    }

    #[test]
    fn names_from_another_process_are_trimmed_bounded_and_never_empty() {
        assert!(ObservedApplication::new("   ", None).is_none());
        let long = ObservedApplication::new(&"x".repeat(500), Some("com.test.app")).unwrap();
        assert_eq!(long.name.chars().count(), ACTIVITY_NAME_MAX_CHARS);
        assert_eq!(
            ObservedApplication::new(" Xcode ", Some(" com.apple.dt.Xcode ")).unwrap(),
            ObservedApplication {
                name: "Xcode".into(),
                bundle_id: Some("com.apple.dt.Xcode".into()),
            }
        );
    }

    #[test]
    fn durations_read_the_way_a_sentence_would_use_them() {
        assert_eq!(human_duration_ms(52 * MINUTE), "52m");
        assert_eq!(human_duration_ms(3 * 3_600_000 + 14 * MINUTE), "3h 14m");
        assert_eq!(human_duration_ms(50 * 3_600_000), "2d 2h");
        assert_eq!(human_duration_ms(9_000), "9s");
        assert_eq!(human_duration_ms(-5), "0s");
    }

    /// A clock that steps backwards must not subtract time from a span.
    #[test]
    fn time_running_backwards_is_a_gap_not_a_negative_interval() {
        let mut tracker = ActivityTracker::new();
        drive(
            &mut tracker,
            &[sample(100_000, "Editor", 0), sample(115_000, "Editor", 0)],
        );
        let writes = tracker.observe(&sample(40_000, "Editor", 0));
        assert!(writes.contains(&ActivityWrite::CloseSession {
            started_at_unix_ms: 100_000,
            ended_at_unix_ms: 115_000,
        }));
        assert_eq!(tracker.open_session().unwrap().started_at_unix_ms, 40_000);
        assert_eq!(tracker.open_session().unwrap().active_ms, 0);
    }
}
