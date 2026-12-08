//! The sampler that watches which application is in front of the owner, and
//! the two tools that read what it wrote.
//!
//! # What this makes true
//!
//! "Fifty-two minutes." Eevee could not previously tell whether the owner had
//! been in one window for a minute or an afternoon. Two probes, neither of
//! which needs a permission grant, close that:
//!
//! * `lsappinfo front` names the frontmost application, and
//! * `ioreg -c IOHIDSystem` carries `HIDIdleTime` in nanoseconds — the real
//!   time since the last human input, which is what turns "the editor was in
//!   front for an hour" into "he was at the keyboard for twenty minutes of it".
//!
//! The decisions those samples feed — when a span begins, how much of it counts
//! as presence, when an absence started — are in
//! `eevee_runtime::screen_activity`, which has no I/O and can therefore be
//! tested exhaustively. What is here is the part that has to touch macOS.
//!
//! # Why this is inside the machine-access tier
//!
//! Because it is a standing watch on the owner's screen, and the tier is where
//! Eevee keeps the two properties that makes that acceptable: a kill switch
//! resolved on every single tick, and an append-only record of what she
//! observed. Both apply by membership in
//! `ExecutorBackedTool::is_machine_access`, so neither could be forgotten here.
//!
//! The switch is checked per tick rather than at startup for the same reason it
//! is checked per invocation elsewhere: switching observation off has to mean
//! *now*, not at the next relaunch. When it is off the sampler closes whatever
//! span is open and writes nothing further, so the record shows a hole rather
//! than a guess.
//!
//! # Why the audit rows are not one per sample
//!
//! One row per fifteen seconds is 5,760 a day, and a log in which the rows that
//! matter — a refused read, an approved mutation — sit one in every thousand is
//! a log nobody can read. So the sampler writes rows at the boundaries that
//! actually carry information: it started, it was switched off, it was switched
//! back on, it stopped, and once an hour, how much it saw. The blow-by-blow of
//! *what* it saw is the `activity_session` table, which the owner can query
//! with the same SQL and which is the more honest place for it anyway.
//!
//! # What is never captured
//!
//! Application names and bundle identifiers. Not window contents, not
//! keystrokes, not document bytes — and not window titles either, because those
//! need an Accessibility grant this Mac has not given. Every payload says which
//! of those it is, every time, so a caller can never read "he was in the editor"
//! as "he was editing auth.rs". See [`accessibility_granted`].
//!
//! # Quiet hours
//!
//! Nothing here speaks or raises a surface. The sampler emits no event and the
//! two tools answer questions that were asked, so there is nothing for
//! `quietHoursGate.mayInterrupt` to gate — the gate stays where it belongs, on
//! the paths that interrupt. A self-care nudge built *on* this data is one of
//! those paths and must consult it.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use eevee_actions::{ExecutionFailure, FailureCategory, ToolInvocation};
use eevee_db::{MachineAccessLogEntry, MachineAccessOutcome};
use eevee_runtime::ExecutorBackedTool;
use eevee_runtime::screen_activity::{
    ACTIVITY_AWAKE_DEFAULT_GAP_MINUTES, ACTIVITY_AWAY_SAMPLE_INTERVAL_MS,
    ACTIVITY_AWAY_THRESHOLD_MS, ACTIVITY_MAX_SAMPLE_GAP_MS, ACTIVITY_SAMPLE_INTERVAL_MS,
    ACTIVITY_SUMMARY_DEFAULT_WINDOW_MINUTES, ACTIVITY_SUMMARY_MAX_APPLICATIONS,
    ACTIVITY_SUMMARY_MAX_WINDOW_MINUTES, ActivityAbsenceSpan, ActivityDetailLevel, ActivitySample,
    ActivitySessionSpan, ActivityTracker, ActivityWrite, ObservedApplication,
    activity_detail_caveat, human_duration_ms, summarise_activity,
};
use serde_json::{Value, json};

use super::machine_access::{MachineAccessContext, run_command};

/// The pseudo tool id the sampler's own audit rows carry.
///
/// Deliberately not one of the registered tool ids: nobody called this. A
/// reader has to be able to tell an observation the owner asked for from the
/// standing watch that runs whether he asks or not, and the tool id is the
/// column that says which.
pub(crate) const ACTIVITY_SAMPLER_TOOL_ID: &str = "eevee.machine.activity_sampler";

/// How often the sampler writes a row saying it is still watching.
pub(crate) const ACTIVITY_AUDIT_HEARTBEAT_MS: i64 = 60 * 60 * 1_000;

/// Most spans one query pulls back. Two weeks of ordinary use is well inside
/// this; the bound exists so a summary cannot be made to read a whole table.
const ACTIVITY_QUERY_MAX_ROWS: u32 = 5_000;

/// The default number of applications a summary ranks.
const ACTIVITY_SUMMARY_DEFAULT_APPLICATIONS: u64 = 10;

// ---------------------------------------------------------------------------
// Ports
// ---------------------------------------------------------------------------

/// Where spans are kept.
///
/// A port for the same reason the machine-access audit is one: the sampler's
/// logic and the two executors should be testable without a sqlite file, and
/// `eevee_db::ActivityStore` is the only thing that needs to know there is
/// one. Read and write are one trait rather than two because there is exactly
/// one implementor of each and splitting them would double the plumbing to
/// express a separation nothing enforces.
pub(crate) trait ActivityHistory: std::fmt::Debug + Send + Sync {
    fn apply(&self, writes: &[ActivityWrite]) -> Result<(), String>;
    fn open_session(&self) -> Result<Option<ActivitySessionSpan>, String>;
    fn open_absence(&self) -> Result<Option<ActivityAbsenceSpan>, String>;
    fn latest_session(&self) -> Result<Option<ActivitySessionSpan>, String>;
    fn sessions_within(
        &self,
        from_unix_ms: i64,
        to_unix_ms: i64,
    ) -> Result<Vec<ActivitySessionSpan>, String>;
    fn absences_within(
        &self,
        from_unix_ms: i64,
        to_unix_ms: i64,
    ) -> Result<Vec<ActivityAbsenceSpan>, String>;
}

impl ActivityHistory for eevee_db::ActivityStore {
    fn apply(&self, writes: &[ActivityWrite]) -> Result<(), String> {
        eevee_db::ActivityStore::apply(self, writes)
    }

    fn open_session(&self) -> Result<Option<ActivitySessionSpan>, String> {
        eevee_db::ActivityStore::open_session(self)
    }

    fn open_absence(&self) -> Result<Option<ActivityAbsenceSpan>, String> {
        eevee_db::ActivityStore::open_absence(self)
    }

    fn latest_session(&self) -> Result<Option<ActivitySessionSpan>, String> {
        eevee_db::ActivityStore::latest_session(self)
    }

    fn sessions_within(
        &self,
        from_unix_ms: i64,
        to_unix_ms: i64,
    ) -> Result<Vec<ActivitySessionSpan>, String> {
        eevee_db::ActivityStore::sessions_within(
            self,
            from_unix_ms,
            to_unix_ms,
            ACTIVITY_QUERY_MAX_ROWS,
        )
    }

    fn absences_within(
        &self,
        from_unix_ms: i64,
        to_unix_ms: i64,
    ) -> Result<Vec<ActivityAbsenceSpan>, String> {
        eevee_db::ActivityStore::absences_within(
            self,
            from_unix_ms,
            to_unix_ms,
            ACTIVITY_QUERY_MAX_ROWS,
        )
    }
}

/// One look at the machine.
///
/// Async, and boxed for the same reason `HermesConnectivityProbe` is: the
/// implementation spawns subprocesses with a deadline, and a blocking trait
/// would give a wedged `lsappinfo` the power to hold the sampler forever.
pub(crate) trait ActivityProbe: std::fmt::Debug + Send + Sync {
    fn sample<'a>(
        &'a self,
        at_unix_ms: i64,
    ) -> Pin<Box<dyn Future<Output = Result<ActivitySample, String>> + Send + 'a>>;
}

// ---------------------------------------------------------------------------
// The macOS probe
// ---------------------------------------------------------------------------

/// Deadline on one probe. Generous against the ~120 ms these two commands
/// actually take, and short enough that a stuck one costs a sample rather than
/// a cadence.
const ACTIVITY_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// The real thing: two short-lived commands, no permission grant, no window
/// contents.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SystemActivityProbe;

impl ActivityProbe for SystemActivityProbe {
    fn sample<'a>(
        &'a self,
        at_unix_ms: i64,
    ) -> Pin<Box<dyn Future<Output = Result<ActivitySample, String>> + Send + 'a>> {
        Box::pin(async move {
            let idle_ms = probe_idle_ms().await?;
            // An unresolvable frontmost application is not an error: the login
            // window and a locked screen both legitimately have none, and the
            // tracker records that as "no span" rather than as more of the last
            // one. Only the idle clock failing means the sample is worthless.
            let application = probe_frontmost_application().await.unwrap_or(None);
            Ok(ActivitySample {
                at_unix_ms,
                application,
                idle_ms,
                detail_level: ActivityDetailLevel::Application,
            })
        })
    }
}

async fn probe_idle_ms() -> Result<i64, String> {
    // `-r -d 1` roots the dump at the HID system and stops one level down,
    // which is the cheapest form that still contains HIDIdleTime: measured at
    // ~75 ms against ~160 ms for the unfiltered dump.
    let output = run_command(
        "ioreg",
        &["-c", "IOHIDSystem", "-r", "-d", "1"],
        None,
        ACTIVITY_PROBE_TIMEOUT,
        "machine_activity_probe_failed",
    )
    .await
    .map_err(|failure| failure.message)?;
    parse_hid_idle_ms(&output.stdout).ok_or_else(|| "ioreg reported no HIDIdleTime".to_string())
}

async fn probe_frontmost_application() -> Result<Option<ObservedApplication>, String> {
    let front = run_command(
        "lsappinfo",
        &["front"],
        None,
        ACTIVITY_PROBE_TIMEOUT,
        "machine_activity_probe_failed",
    )
    .await
    .map_err(|failure| failure.message)?;
    let Some(asn) = parse_application_serial_number(&front.stdout) else {
        return Ok(None);
    };
    let info = run_command(
        "lsappinfo",
        &["info", "-only", "name,bundleid", &asn],
        None,
        ACTIVITY_PROBE_TIMEOUT,
        "machine_activity_probe_failed",
    )
    .await
    .map_err(|failure| failure.message)?;
    Ok(parse_application_info(&info.stdout))
}

/// `"HIDIdleTime" = 11702013335583` — nanoseconds since the last human input.
///
/// Read as nanoseconds and converted here, because the one way to get this
/// badly wrong is to treat the number as milliseconds and conclude the owner
/// has been away since the Bronze Age.
fn parse_hid_idle_ms(output: &str) -> Option<i64> {
    output.lines().find_map(|line| {
        let (_, rest) = line.split_once("\"HIDIdleTime\"")?;
        let value = rest.split_once('=')?.1.trim();
        let nanoseconds = value
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse::<u64>()
            .ok()?;
        Some((nanoseconds / 1_000_000).min(i64::MAX as u64) as i64)
    })
}

/// `ASN:0x0-0x317c179:` — the token the second `lsappinfo` call takes.
///
/// Validated rather than passed through, even though it goes into a fixed argv
/// with no shell. It costs one predicate and it means the only thing that can
/// reach that argument vector is a token of exactly the shape macOS emits.
fn parse_application_serial_number(output: &str) -> Option<String> {
    let candidate = output.trim();
    if candidate.is_empty() || !candidate.starts_with("ASN:") || candidate.len() > 64 {
        return None;
    }
    candidate
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, ':' | '-' | 'x'))
        .then(|| candidate.to_string())
}

fn application_info_value<'a>(output: &'a str, keys: &[&str]) -> Option<&'a str> {
    output.lines().find_map(|line| {
        let (raw_key, raw_value) = line.trim().trim_end_matches(';').split_once('=')?;
        let key = raw_key.trim().trim_matches('"');
        if !keys.contains(&key) {
            return None;
        }
        let value = raw_value.trim();
        value
            .strip_prefix('"')
            .and_then(|rest| rest.split_once('"'))
            .map(|(value, _)| value)
            .filter(|value| !value.is_empty())
    })
}

/// Older macOS prints `"Display Name" ASN:… (in front)`; current macOS
/// prints `"LSDisplayName"="Display Name"`. Bundle identifiers have the
/// same old/new split between `bundleID` and `CFBundleIdentifier`.
fn parse_application_info(output: &str) -> Option<ObservedApplication> {
    let name = application_info_value(output, &["LSDisplayName", "name"]).or_else(|| {
        let first = output.lines().next()?.trim();
        if first.contains('=') {
            return None;
        }
        first
            .strip_prefix('"')
            .and_then(|rest| rest.split_once('"'))
            .map(|(name, _)| name)
    })?;
    let bundle_id = application_info_value(output, &["CFBundleIdentifier", "bundleID", "bundleid"]);
    ObservedApplication::new(name, bundle_id)
}

/// Whether this process may read window titles.
///
/// `AXIsProcessTrusted` is declared here rather than pulled in with a crate
/// because one symbol is not worth a dependency, and it is deliberately the
/// *non*-prompting form: a background sampler that made macOS throw a
/// permission dialog at the owner would be a worse bug than the missing detail
/// it was trying to fix.
///
/// Today the answer only ever changes the *caveat* Eevee attaches, never the
/// data: window titles are not captured under either answer. That is the honest
/// position while the grant is absent, and it keeps the two facts a caller
/// needs separate — what Eevee recorded, and whether more was even available.
#[cfg(target_os = "macos")]
pub(crate) fn accessibility_granted() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }
    // Safe: no arguments, no pointers, no allocation. It reads a per-process
    // flag macOS maintains and returns a bool.
    unsafe { AXIsProcessTrusted() }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn accessibility_granted() -> bool {
    false
}

// ---------------------------------------------------------------------------
// The sampler
// ---------------------------------------------------------------------------

/// What one tick did, which is all the loop needs in order to pick a cadence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ActivityTick {
    /// Observed, and whether the owner is away — the only input to the cadence.
    Observed { away: bool },
    /// The kill switch is off. Nothing was written and nothing was watched.
    Disabled,
    /// The probe failed. The record simply has a gap, which is the honest
    /// result and is exactly what a gap in the table means everywhere else.
    Failed,
}

/// The standing watch.
///
/// Holds the pure tracker, the store, and just enough audit state to keep the
/// record at the boundaries rather than one row per fifteen seconds.
#[derive(Debug)]
pub(crate) struct ActivitySampler {
    context: MachineAccessContext,
    probe: Arc<dyn ActivityProbe>,
    tracker: ActivityTracker,
    run_id: String,
    /// `None` until the first tick decides, so the transition into "off" is
    /// written down once rather than every minute the switch stays off.
    enabled: Option<bool>,
    heartbeat_due_at_unix_ms: i64,
    samples_since_heartbeat: u64,
    away: bool,
}

impl ActivitySampler {
    /// Build a sampler, adopting whatever a previous run left open.
    ///
    /// A store that cannot be read is not a reason to refuse to watch: the
    /// tracker simply starts empty, the first span of this run begins now, and
    /// the earlier one stays in the table unclosed — visible as the gap it is.
    pub(crate) fn new(
        context: MachineAccessContext,
        probe: Arc<dyn ActivityProbe>,
        started_at_unix_ms: i64,
    ) -> Self {
        let tracker = match context.activity.as_ref() {
            Some(history) => ActivityTracker::resume(
                history.open_session().unwrap_or_default(),
                history.open_absence().unwrap_or_default(),
            ),
            None => ActivityTracker::new(),
        };
        let sampler = Self {
            context,
            probe,
            tracker,
            run_id: format!("activity-sampler-{started_at_unix_ms}"),
            enabled: None,
            heartbeat_due_at_unix_ms: started_at_unix_ms + ACTIVITY_AUDIT_HEARTBEAT_MS,
            samples_since_heartbeat: 0,
            away: false,
        };
        sampler.record(
            MachineAccessOutcome::Succeeded,
            started_at_unix_ms,
            "started",
            "Eevee began sampling the frontmost application and the idle clock",
        );
        sampler
    }

    /// How long to wait before the next tick.
    ///
    /// Four times slower while he is away, which costs nothing measurable: an
    /// absence's start is backdated from the idle clock rather than rounded to
    /// the grid, and no active time accrues during one to be imprecise about.
    /// While the switch is off the slow cadence is used too — a disabled
    /// sampler should be cheap, and the only thing it is waiting for is the
    /// switch to come back.
    pub(crate) fn next_interval(&self) -> Duration {
        if self.away || self.enabled == Some(false) {
            Duration::from_millis(ACTIVITY_AWAY_SAMPLE_INTERVAL_MS)
        } else {
            Duration::from_millis(ACTIVITY_SAMPLE_INTERVAL_MS)
        }
    }

    /// One observation, from the switch through to the record.
    pub(crate) async fn tick(&mut self, now_unix_ms: i64) -> ActivityTick {
        // Before anything else, and every time. A switch that only took effect
        // at the next relaunch would not be a switch.
        let switch = self.context.switch();
        if !switch.enabled {
            if self.enabled != Some(false) {
                self.enabled = Some(false);
                // Closing rather than leaving open: the record must not show a
                // span growing through a period Eevee was forbidden to watch.
                let writes = self.tracker.close_everything();
                self.flush(writes);
                self.record(
                    MachineAccessOutcome::Refused,
                    now_unix_ms,
                    "machine_access_disabled",
                    &format!("Activity sampling stopped: {}", switch.reason),
                );
            }
            self.away = false;
            return ActivityTick::Disabled;
        }
        if self.enabled == Some(false) {
            self.record(
                MachineAccessOutcome::Succeeded,
                now_unix_ms,
                "resumed",
                "Activity sampling resumed after the switch was turned back on",
            );
        }
        self.enabled = Some(true);

        let sample = match self.probe.sample(now_unix_ms).await {
            Ok(sample) => sample,
            Err(error) => {
                self.record(
                    MachineAccessOutcome::Failed,
                    now_unix_ms,
                    "machine_activity_probe_failed",
                    &error,
                );
                return ActivityTick::Failed;
            }
        };
        self.away = sample.idle_ms >= ACTIVITY_AWAY_THRESHOLD_MS;
        let writes = self.tracker.observe(&sample);
        self.flush(writes);
        self.samples_since_heartbeat += 1;
        self.heartbeat(now_unix_ms);
        ActivityTick::Observed { away: self.away }
    }

    fn heartbeat(&mut self, now_unix_ms: i64) {
        if now_unix_ms < self.heartbeat_due_at_unix_ms {
            return;
        }
        self.record(
            MachineAccessOutcome::Succeeded,
            now_unix_ms,
            "observing",
            &format!("{} samples in the last hour", self.samples_since_heartbeat),
        );
        self.samples_since_heartbeat = 0;
        self.heartbeat_due_at_unix_ms = now_unix_ms + ACTIVITY_AUDIT_HEARTBEAT_MS;
    }

    fn flush(&self, writes: Vec<ActivityWrite>) {
        let Some(history) = self.context.activity.as_ref() else {
            return;
        };
        if let Err(error) = history.apply(&writes) {
            // Loudly, and then onwards. A sampler that stopped watching because
            // one write failed would turn a full disk into permanent blindness;
            // the record simply has a gap, which is what a gap already means.
            eprintln!("[activity] could not persist a sample: {error}");
        }
    }

    /// One row in the machine-access log.
    ///
    /// Built here rather than through `machine_access::record` because there is
    /// no `ToolInvocation` to build it from — nobody called this, which is the
    /// whole reason it needs recording at all. `arguments_json` carries the
    /// sampler's cadence instead of a caller's arguments, so a reader can tell
    /// what the watch was actually doing.
    fn record(&self, outcome: MachineAccessOutcome, at_unix_ms: i64, code: &str, detail: &str) {
        self.context.audit.record(MachineAccessLogEntry {
            tool_id: ACTIVITY_SAMPLER_TOOL_ID.to_string(),
            invocation_id: self.run_id.clone(),
            invoked_at_unix_ms: at_unix_ms,
            arguments_json: json!({
                "sample_interval_ms": ACTIVITY_SAMPLE_INTERVAL_MS,
                "away_sample_interval_ms": ACTIVITY_AWAY_SAMPLE_INTERVAL_MS,
                "captures": "application names only",
            })
            .to_string(),
            outcome,
            failure_code: (outcome != MachineAccessOutcome::Succeeded).then(|| code.to_string()),
            bytes_returned: 0,
            detail: Some(detail.to_string()),
            // Never. Observation is in the ungated tier, and an approval id
            // here would make the mutation query wrong.
            approval_id: None,
        });
    }
}

/// The loop the app spawns.
///
/// Deliberately thin: everything that could be wrong is in
/// [`ActivitySampler::tick`], which takes its clock as an argument and can be
/// driven a thousand ticks deep in a unit test.
///
/// There is no shutdown path, and that is a decision rather than an omission.
/// The app is quit, not asked, so a cleanup handler would be the one piece of
/// this that never actually ran when it mattered. What makes the record correct
/// after a hard exit is instead a property of the data: the open span records
/// the last moment it was *observed*, and the next run either continues it or
/// closes it there, depending on how long the dark lasted. A graceful stop
/// would improve nothing and would invite trusting it.
pub(crate) async fn run_activity_sampler_loop(
    context: MachineAccessContext,
    probe: Arc<dyn ActivityProbe>,
) {
    let mut sampler = ActivitySampler::new(context, probe, now_unix_ms());
    loop {
        tokio::time::sleep(sampler.next_interval()).await;
        sampler.tick(now_unix_ms()).await;
    }
}

// ---------------------------------------------------------------------------
// The two executors
// ---------------------------------------------------------------------------

/// Run one of the activity tools.
///
/// Reached only through `machine_access::execute_machine_access_tool`, so the
/// kill switch has already been resolved and the invocation is already on its
/// way into the append-only record whichever way this returns.
pub(crate) fn execute_activity_tool(
    tool: ExecutorBackedTool,
    invocation: &ToolInvocation,
    context: &MachineAccessContext,
) -> Result<Value, ExecutionFailure> {
    let history = context.activity.as_ref().ok_or_else(|| {
        failure(
            FailureCategory::ToolUnavailable,
            "machine_activity_unavailable",
            "This execution context keeps no record of the owner's activity",
            false,
        )
    })?;
    let now = now_unix_ms();
    match tool {
        ExecutorBackedTool::MachineCurrentActivity => current_activity(history.as_ref(), now),
        ExecutorBackedTool::MachineActivitySummary => {
            activity_summary(history.as_ref(), &invocation.action.arguments, now)
        }
        other => Err(failure(
            FailureCategory::Unknown,
            "machine_activity_misrouted",
            format!("'{}' is not an activity tool", other.tool_id()),
            false,
        )),
    }
}

fn current_activity(
    history: &dyn ActivityHistory,
    now_unix_ms: i64,
) -> Result<Value, ExecutionFailure> {
    let session = history.latest_session().map_err(unreadable)?;
    let absence = history.open_absence().map_err(unreadable)?;
    let granted = accessibility_granted();

    let observed_at = session.as_ref().map(|span| span.ended_at_unix_ms);
    let age = observed_at.map(|at| now_unix_ms.saturating_sub(at));
    // "Is the sampler alive", asked of the data rather than of a flag someone
    // has to remember to clear. One missed tick is a busy machine; three is a
    // sampler that is not running, and the caller must be able to tell a live
    // silence from a dead one.
    let observing = age.is_some_and(|age| (0..=ACTIVITY_MAX_SAMPLE_GAP_MS).contains(&age));

    let live = session.as_ref().filter(|span| !span.closed && observing);
    let detail_level = session
        .as_ref()
        .map(|span| span.detail_level)
        .unwrap_or_default();

    Ok(json!({
        "status": "reported",
        "observing": observing,
        "observed_at_unix_ms": observed_at,
        "observation_age_ms": age,
        "sample_interval_ms": ACTIVITY_SAMPLE_INTERVAL_MS,
        "application": session.as_ref().map(|span| span.application.clone()),
        "bundle_id": session.as_ref().and_then(|span| span.bundle_id.clone()),
        "session_started_at_unix_ms": session.as_ref().map(|span| span.started_at_unix_ms),
        // An open span is still running, so its dwell reaches to now. A closed
        // one — or an open one nobody has extended in minutes — stops where it
        // was last observed, because time Eevee did not watch is not dwell.
        "dwell_ms": session.as_ref().map(|span| match live {
            Some(_) => now_unix_ms.saturating_sub(span.started_at_unix_ms),
            None => span.wall_ms(),
        }),
        "dwell_human": session.as_ref().map(|span| human_duration_ms(match live {
            Some(_) => now_unix_ms.saturating_sub(span.started_at_unix_ms),
            None => span.wall_ms(),
        })),
        // Lags by up to one sampling interval, and is never inflated to cover
        // the lag: the smaller of the two numbers is the one that must not be
        // guessed upwards.
        "active_ms": session.as_ref().map(|span| span.active_ms),
        "active_human": session.as_ref().map(|span| human_duration_ms(span.active_ms)),
        // Unknown, not "present", when nobody is watching.
        "present": observing.then(|| absence.is_none()),
        "away_since_unix_ms": absence.map(|absence| absence.started_at_unix_ms),
        "away_ms": absence.map(|absence| absence.duration_ms(now_unix_ms)),
        "away_human": absence.map(|absence| human_duration_ms(absence.duration_ms(now_unix_ms))),
        "detail_level": detail_level.label(),
        "accessibility_granted": granted,
        "detail_caveat": activity_detail_caveat(detail_level, granted),
    }))
}

fn activity_summary(
    history: &dyn ActivityHistory,
    arguments: &Value,
    now_unix_ms: i64,
) -> Result<Value, ExecutionFailure> {
    let window_minutes = argument_u64(
        arguments,
        "window_minutes",
        ACTIVITY_SUMMARY_DEFAULT_WINDOW_MINUTES,
        ACTIVITY_SUMMARY_MAX_WINDOW_MINUTES,
    );
    let awake_gap_minutes = argument_u64(
        arguments,
        "awake_gap_minutes",
        ACTIVITY_AWAKE_DEFAULT_GAP_MINUTES,
        ACTIVITY_SUMMARY_MAX_WINDOW_MINUTES,
    );
    let max_applications = argument_u64(
        arguments,
        "max_applications",
        ACTIVITY_SUMMARY_DEFAULT_APPLICATIONS,
        ACTIVITY_SUMMARY_MAX_APPLICATIONS,
    );

    let from = now_unix_ms.saturating_sub(window_minutes as i64 * 60_000);
    let sessions = history
        .sessions_within(from, now_unix_ms)
        .map_err(unreadable)?;
    let absences = history
        .absences_within(from, now_unix_ms)
        .map_err(unreadable)?;
    let summary = summarise_activity(
        from,
        now_unix_ms,
        now_unix_ms,
        &sessions,
        &absences,
        awake_gap_minutes as i64 * 60_000,
        max_applications as usize,
    );
    let granted = accessibility_granted();

    Ok(json!({
        "status": "summarised",
        "from_unix_ms": summary.from_unix_ms,
        "to_unix_ms": summary.to_unix_ms,
        "window_ms": summary.window_ms,
        "observed_ms": summary.observed_ms,
        "unobserved_ms": summary.unobserved_ms,
        "observed_human": human_duration_ms(summary.observed_ms),
        "applications": summary.applications.iter().map(|total| json!({
            "application": total.application,
            "bundle_id": total.bundle_id,
            "total_ms": total.total_ms,
            "total_human": human_duration_ms(total.total_ms),
            "active_ms": total.active_ms,
            "active_human": human_duration_ms(total.active_ms),
            "session_count": total.session_count,
            "longest_session_ms": total.longest_session_ms,
            "last_seen_unix_ms": total.last_seen_unix_ms,
        })).collect::<Vec<_>>(),
        "application_count": summary.application_count,
        "truncated": summary.truncated,
        "switch_count": summary.switch_count,
        "away_ms": summary.away_ms,
        "away_human": human_duration_ms(summary.away_ms),
        "absences": summary.absences.iter().map(|absence| json!({
            "started_at_unix_ms": absence.started_at_unix_ms,
            "ended_at_unix_ms": absence.ended_at_unix_ms,
            "duration_ms": absence.duration_ms,
            "duration_human": human_duration_ms(absence.duration_ms),
            "ongoing": absence.ongoing,
        })).collect::<Vec<_>>(),
        "longest_absence_ms": summary.longest_absence_ms,
        "longest_presence_ms": summary.longest_presence_ms,
        "longest_presence_human": human_duration_ms(summary.longest_presence_ms),
        "longest_presence_started_at_unix_ms": summary.longest_presence_started_at_unix_ms,
        "detail_level": summary.detail_level.label(),
        "accessibility_granted": granted,
        "detail_caveat": activity_detail_caveat(summary.detail_level, granted),
    }))
}

fn argument_u64(arguments: &Value, key: &str, default: u64, maximum: u64) -> u64 {
    arguments
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or(default)
        .clamp(1, maximum)
}

/// A store that will not answer is a failure, not a refusal: nothing was
/// decided, something went wrong, and trying again may well work.
fn unreadable(error: String) -> ExecutionFailure {
    failure(
        FailureCategory::Environment,
        "machine_activity_unreadable",
        format!("Eevee could not read her record of the owner's activity: {error}"),
        true,
    )
}

fn failure(
    category: FailureCategory,
    code: impl Into<String>,
    message: impl Into<String>,
    retryable: bool,
) -> ExecutionFailure {
    ExecutionFailure {
        category,
        code: code.into(),
        message: message.into(),
        retryable,
    }
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or_default()
}

/// Test doubles shared with `goal_tools`, whose sweep drives every available
/// tool into a real executor and so needs an activity record that answers
/// without a sqlite file behind it.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::sync::Mutex;

    /// An activity record in a `Vec`, with the same overlap semantics as the
    /// sqlite one so a test that passes here means something.
    #[derive(Debug, Default)]
    pub(crate) struct MemoryActivityHistory {
        sessions: Mutex<Vec<ActivitySessionSpan>>,
        absences: Mutex<Vec<ActivityAbsenceSpan>>,
    }

    impl MemoryActivityHistory {
        pub(crate) fn seeded(
            sessions: Vec<ActivitySessionSpan>,
            absences: Vec<ActivityAbsenceSpan>,
        ) -> Self {
            Self {
                sessions: Mutex::new(sessions),
                absences: Mutex::new(absences),
            }
        }
    }

    impl ActivityHistory for MemoryActivityHistory {
        fn apply(&self, writes: &[ActivityWrite]) -> Result<(), String> {
            let mut sessions = self.sessions.lock().unwrap();
            let mut absences = self.absences.lock().unwrap();
            for write in writes {
                match write {
                    ActivityWrite::OpenSession(span) => {
                        sessions.retain(|held| held.started_at_unix_ms != span.started_at_unix_ms);
                        sessions.push(span.clone());
                    }
                    ActivityWrite::ExtendSession {
                        started_at_unix_ms,
                        ended_at_unix_ms,
                        active_ms,
                        sample_count,
                    } => {
                        if let Some(span) = sessions
                            .iter_mut()
                            .find(|span| span.started_at_unix_ms == *started_at_unix_ms)
                        {
                            span.ended_at_unix_ms = *ended_at_unix_ms;
                            span.active_ms = *active_ms;
                            span.sample_count = *sample_count;
                        }
                    }
                    ActivityWrite::CloseSession {
                        started_at_unix_ms,
                        ended_at_unix_ms,
                    } => {
                        if let Some(span) = sessions
                            .iter_mut()
                            .find(|span| span.started_at_unix_ms == *started_at_unix_ms)
                        {
                            span.ended_at_unix_ms = *ended_at_unix_ms;
                            span.closed = true;
                        }
                    }
                    ActivityWrite::OpenAbsence { started_at_unix_ms } => {
                        absences.retain(|held| held.started_at_unix_ms != *started_at_unix_ms);
                        absences.push(ActivityAbsenceSpan {
                            started_at_unix_ms: *started_at_unix_ms,
                            ended_at_unix_ms: None,
                        });
                    }
                    ActivityWrite::CloseAbsence {
                        started_at_unix_ms,
                        ended_at_unix_ms,
                    } => {
                        if let Some(absence) = absences
                            .iter_mut()
                            .find(|absence| absence.started_at_unix_ms == *started_at_unix_ms)
                        {
                            absence.ended_at_unix_ms = Some(*ended_at_unix_ms);
                        }
                    }
                }
            }
            sessions.sort_by_key(|span| span.started_at_unix_ms);
            absences.sort_by_key(|absence| absence.started_at_unix_ms);
            Ok(())
        }

        fn open_session(&self) -> Result<Option<ActivitySessionSpan>, String> {
            Ok(self
                .sessions
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|span| !span.closed)
                .cloned())
        }

        fn open_absence(&self) -> Result<Option<ActivityAbsenceSpan>, String> {
            Ok(self
                .absences
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|absence| absence.ended_at_unix_ms.is_none())
                .copied())
        }

        fn latest_session(&self) -> Result<Option<ActivitySessionSpan>, String> {
            Ok(self.sessions.lock().unwrap().last().cloned())
        }

        fn sessions_within(
            &self,
            from_unix_ms: i64,
            to_unix_ms: i64,
        ) -> Result<Vec<ActivitySessionSpan>, String> {
            Ok(self
                .sessions
                .lock()
                .unwrap()
                .iter()
                .filter(|span| {
                    span.ended_at_unix_ms >= from_unix_ms && span.started_at_unix_ms <= to_unix_ms
                })
                .cloned()
                .collect())
        }

        fn absences_within(
            &self,
            from_unix_ms: i64,
            to_unix_ms: i64,
        ) -> Result<Vec<ActivityAbsenceSpan>, String> {
            Ok(self
                .absences
                .lock()
                .unwrap()
                .iter()
                .filter(|absence| {
                    absence.started_at_unix_ms <= to_unix_ms
                        && absence
                            .ended_at_unix_ms
                            .is_none_or(|end| end >= from_unix_ms)
                })
                .copied()
                .collect())
        }
    }

    /// A probe that hands back a scripted stream, so a sampler test can cover a
    /// day in a millisecond.
    #[derive(Debug)]
    pub(crate) struct ScriptedProbe {
        samples: Mutex<std::collections::VecDeque<Result<ActivitySample, String>>>,
    }

    impl ScriptedProbe {
        pub(crate) fn new(
            samples: impl IntoIterator<Item = Result<ActivitySample, String>>,
        ) -> Self {
            Self {
                samples: Mutex::new(samples.into_iter().collect()),
            }
        }
    }

    impl ActivityProbe for ScriptedProbe {
        fn sample<'a>(
            &'a self,
            _at_unix_ms: i64,
        ) -> Pin<Box<dyn Future<Output = Result<ActivitySample, String>> + Send + 'a>> {
            let next = self
                .samples
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err("the script ran out".into()));
            Box::pin(async move { next })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{MemoryActivityHistory, ScriptedProbe};
    use super::*;
    use crate::machine_access::testing::recording_context;

    const MINUTE: i64 = 60_000;

    fn sample(at_unix_ms: i64, name: &str, idle_ms: i64) -> ActivitySample {
        ActivitySample {
            at_unix_ms,
            application: ObservedApplication::new(name, Some(&format!("com.test.{name}"))),
            idle_ms,
            detail_level: ActivityDetailLevel::Application,
        }
    }

    fn temp_root(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "eevee-activity-desktop-{}-{tag}",
            std::process::id()
        ))
    }

    // -----------------------------------------------------------------------
    // Parsing what macOS actually prints
    // -----------------------------------------------------------------------

    /// Captured from the owner's Mac. Nanoseconds, and the one number in this
    /// file that would be catastrophic to read in the wrong unit.
    #[test]
    fn the_idle_clock_is_read_as_nanoseconds() {
        let output = "  | | |   \"HIDIdleTime\" = 11702013335583\n";
        assert_eq!(parse_hid_idle_ms(output), Some(11_702_013));
        assert_eq!(parse_hid_idle_ms("\"HIDIdleTime\" = 0"), Some(0));
        assert_eq!(parse_hid_idle_ms("nothing useful here"), None);
        assert_eq!(parse_hid_idle_ms("\"HIDIdleTime\" = not-a-number"), None);
    }

    #[test]
    fn the_frontmost_application_is_read_from_lsappinfo() {
        let front = "ASN:0x0-0x317c179:\n";
        assert_eq!(
            parse_application_serial_number(front).as_deref(),
            Some("ASN:0x0-0x317c179:")
        );
        // Nothing frontmost, and anything that is not an ASN.
        assert_eq!(parse_application_serial_number(""), None);
        assert_eq!(parse_application_serial_number("ASN:$(rm -rf /)"), None);
        assert_eq!(parse_application_serial_number("Xcode"), None);

        let info = concat!(
            "\"Eevee\" ASN:0x0-0x317c179: (in front) \n",
            "    bundleID=\"com.eevee.desktop\"\n",
            "    bundle path=[ NULL ] \n",
        );
        assert_eq!(
            parse_application_info(info),
            Some(ObservedApplication {
                name: "Eevee".into(),
                bundle_id: Some("com.eevee.desktop".into()),
            })
        );

        let current_info = concat!(
            "\"LSDisplayName\"=\"Codex\";\n",
            "\"CFBundleIdentifier\"=\"com.openai.codex\";\n",
        );
        assert_eq!(
            parse_application_info(current_info),
            Some(ObservedApplication {
                name: "Codex".into(),
                bundle_id: Some("com.openai.codex".into()),
            })
        );
    }

    /// macOS runs processes with no bundle id, and a display name is the only
    /// thing that is always there.
    #[test]
    fn an_application_without_a_bundle_id_is_still_recorded() {
        let info = concat!(
            "\"universalaccessd\" ASN:0x0-0x28e68e4: \n",
            "    bundleID=[ NULL ] \n",
        );
        assert_eq!(
            parse_application_info(info),
            Some(ObservedApplication {
                name: "universalaccessd".into(),
                bundle_id: None,
            })
        );
        assert_eq!(parse_application_info(""), None);
    }

    /// The two probes against the real machine.
    ///
    /// Ignored by default because it depends on this Mac rather than on the
    /// code, and worth keeping because everything else in this file parses
    /// output formats Apple never documented and can change under a point
    /// release. When `lsappinfo` or `ioreg` is reshaped, every other test here
    /// keeps passing against its captured fixture and only this one notices.
    ///
    /// `cargo test -p eevee-desktop -- --ignored the_real_probes`
    #[tokio::test]
    #[ignore = "reads this Mac; run explicitly with --ignored"]
    async fn the_real_probes_still_parse_what_macos_prints() {
        let sample = SystemActivityProbe.sample(1_700_000_000_000).await.unwrap();
        assert!(
            sample.idle_ms >= 0 && sample.idle_ms < 30 * 24 * 3_600_000,
            "idle of {} ms is not a plausible reading — check the nanosecond conversion",
            sample.idle_ms
        );
        let application = sample
            .application
            .expect("something is frontmost while a test is running");
        assert!(!application.name.trim().is_empty());
        assert!(
            application.name.chars().count() <= 120,
            "{}",
            application.name
        );
        // Nothing about a window, under either answer, today.
        assert_eq!(sample.detail_level, ActivityDetailLevel::Application);
        println!(
            "frontmost {:?} ({:?}), idle {} ms, accessibility granted: {}",
            application.name,
            application.bundle_id,
            sample.idle_ms,
            accessibility_granted()
        );
    }

    // -----------------------------------------------------------------------
    // The sampler
    // -----------------------------------------------------------------------

    fn sampler_context(
        tag: &str,
        history: Arc<MemoryActivityHistory>,
    ) -> (
        MachineAccessContext,
        Arc<crate::machine_access::testing::RecordingAudit>,
    ) {
        let root = temp_root(tag);
        std::fs::create_dir_all(&root).unwrap();
        let (mut context, audit) = recording_context(root);
        context.activity = Some(history);
        (context, audit)
    }

    #[tokio::test]
    async fn the_sampler_records_a_span_and_speeds_up_and_down_with_presence() {
        let history = Arc::new(MemoryActivityHistory::default());
        let (context, _) = sampler_context("cadence", history.clone());
        let probe = Arc::new(ScriptedProbe::new([
            Ok(sample(0, "Editor", 1_000)),
            Ok(sample(15_000, "Editor", 1_000)),
            Ok(sample(30_000, "Editor", 10 * MINUTE)),
            Ok(sample(90_000, "Editor", 1_000)),
        ]));
        let mut sampler = ActivitySampler::new(context, probe, 0);

        assert_eq!(
            sampler.tick(0).await,
            ActivityTick::Observed { away: false }
        );
        assert_eq!(
            sampler.next_interval(),
            Duration::from_millis(ACTIVITY_SAMPLE_INTERVAL_MS)
        );
        sampler.tick(15_000).await;
        assert_eq!(
            sampler.tick(30_000).await,
            ActivityTick::Observed { away: true }
        );
        assert_eq!(
            sampler.next_interval(),
            Duration::from_millis(ACTIVITY_AWAY_SAMPLE_INTERVAL_MS),
            "sampling slows while he is gone, and costs nothing to do so"
        );
        sampler.tick(90_000).await;
        assert_eq!(
            sampler.next_interval(),
            Duration::from_millis(ACTIVITY_SAMPLE_INTERVAL_MS)
        );

        let span = history.open_session().unwrap().unwrap();
        assert_eq!(span.application, "Editor");
        assert_eq!(span.started_at_unix_ms, 0);
        // The absence began ten minutes before the sample that spotted it.
        let absences = history.absences_within(-i64::MAX / 2, 200_000).unwrap();
        assert_eq!(absences[0].started_at_unix_ms, 30_000 - 10 * MINUTE);
        assert_eq!(absences[0].ended_at_unix_ms, Some(90_000));
    }

    /// The switch has to mean *now*. Off closes the open span, writes one row
    /// saying why, and writes nothing further until it comes back.
    #[tokio::test]
    async fn the_kill_switch_stops_the_watch_on_the_next_tick_and_says_so_once() {
        let history = Arc::new(MemoryActivityHistory::default());
        let (context, audit) = sampler_context("switch", history.clone());
        let control = context
            .control_directory
            .join(eevee_runtime::machine_access::MACHINE_ACCESS_CONTROL_FILE);
        let probe = Arc::new(ScriptedProbe::new([
            Ok(sample(0, "Editor", 0)),
            Ok(sample(15_000, "Editor", 0)),
        ]));
        let mut sampler = ActivitySampler::new(context, probe, 0);
        sampler.tick(0).await;
        assert!(history.open_session().unwrap().is_some());

        std::fs::write(&control, r#"{"enabled":false}"#).unwrap();
        assert_eq!(sampler.tick(15_000).await, ActivityTick::Disabled);
        assert_eq!(sampler.tick(75_000).await, ActivityTick::Disabled);
        assert!(
            history.open_session().unwrap().is_none(),
            "a span must not keep growing through a period Eevee was forbidden to watch"
        );

        let refusals = audit
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.outcome == MachineAccessOutcome::Refused)
            .count();
        assert_eq!(refusals, 1, "the switch staying off is not news twice");

        let _ = std::fs::remove_file(&control);
        assert_eq!(
            sampler.tick(90_000).await,
            ActivityTick::Observed { away: false },
            "the script's second sample is spent here"
        );
    }

    /// A day of sampling writes a handful of audit rows, not thousands. This is
    /// the property that keeps the machine-access log readable.
    #[tokio::test]
    async fn a_day_of_watching_does_not_drown_the_audit_log() {
        let history = Arc::new(MemoryActivityHistory::default());
        let (context, audit) = sampler_context("audit", history);
        let ticks = 24 * 60 * 60 / 15;
        let probe = Arc::new(ScriptedProbe::new(
            (0..ticks).map(|tick| Ok(sample(tick * 15_000, "Editor", 1_000))),
        ));
        let mut sampler = ActivitySampler::new(context, probe, 0);
        for tick in 0..ticks {
            sampler.tick(tick * 15_000).await;
        }

        let rows = audit.entries.lock().unwrap().len();
        assert!(
            (2..=30).contains(&rows),
            "{rows} audit rows for one day of sampling"
        );
        assert!(
            audit
                .entries
                .lock()
                .unwrap()
                .iter()
                .all(|entry| entry.tool_id == ACTIVITY_SAMPLER_TOOL_ID),
            "the standing watch must be distinguishable from a tool the owner ran"
        );
    }

    /// A failed probe is a gap, not a stop.
    #[tokio::test]
    async fn a_probe_failure_leaves_a_gap_and_the_watch_continues() {
        let history = Arc::new(MemoryActivityHistory::default());
        let (context, audit) = sampler_context("probe-failure", history.clone());
        let probe = Arc::new(ScriptedProbe::new([
            Ok(sample(0, "Editor", 0)),
            Err("ioreg reported no HIDIdleTime".into()),
            Ok(sample(30_000, "Editor", 0)),
        ]));
        let mut sampler = ActivitySampler::new(context, probe, 0);
        sampler.tick(0).await;
        assert_eq!(sampler.tick(15_000).await, ActivityTick::Failed);
        sampler.tick(30_000).await;

        assert_eq!(
            history.open_session().unwrap().unwrap().started_at_unix_ms,
            0
        );
        assert!(
            audit
                .entries
                .lock()
                .unwrap()
                .iter()
                .any(|entry| entry.outcome == MachineAccessOutcome::Failed)
        );
    }

    // -----------------------------------------------------------------------
    // The executors
    // -----------------------------------------------------------------------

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

    /// The target line: fifty-two minutes, and the honest caveat beside it.
    #[test]
    fn current_activity_reports_dwell_presence_and_what_it_cannot_see() {
        let now = 1_000_000_000;
        let history = MemoryActivityHistory::seeded(
            vec![span(
                "Xcode",
                now - 52 * MINUTE,
                now - 5_000,
                40 * MINUTE,
                false,
            )],
            vec![],
        );
        let output = current_activity(&history, now).unwrap();
        assert_eq!(output["status"], "reported");
        assert_eq!(output["observing"], true);
        assert_eq!(output["application"], "Xcode");
        assert_eq!(output["dwell_human"], "52m");
        assert_eq!(output["active_human"], "40m");
        assert_eq!(output["present"], true);
        assert_eq!(output["detail_level"], "application");
        assert!(
            output["detail_caveat"]
                .as_str()
                .unwrap()
                .contains("application"),
            "a caller must never read 'in the editor' as 'editing auth.rs'"
        );
    }

    /// A sampler that stopped an hour ago must read as a stopped sampler, not
    /// as an hour of unbroken concentration.
    #[test]
    fn a_stale_record_says_it_is_stale_rather_than_growing() {
        let now = 1_000_000_000;
        let history = MemoryActivityHistory::seeded(
            vec![span(
                "Xcode",
                now - 3_600_000,
                now - 3_000_000,
                600_000,
                false,
            )],
            vec![],
        );
        let output = current_activity(&history, now).unwrap();
        assert_eq!(output["observing"], false);
        assert_eq!(output["dwell_human"], "10m", "not 60m");
        assert!(output["present"].is_null(), "unknown, not present");
    }

    #[test]
    fn current_activity_reports_an_ongoing_absence_from_when_it_started() {
        let now = 1_000_000_000;
        let history = MemoryActivityHistory::seeded(
            vec![span(
                "Xcode",
                now - 52 * MINUTE,
                now - 5_000,
                40 * MINUTE,
                false,
            )],
            vec![ActivityAbsenceSpan {
                started_at_unix_ms: now - 20 * MINUTE,
                ended_at_unix_ms: None,
            }],
        );
        let output = current_activity(&history, now).unwrap();
        assert_eq!(output["present"], false);
        assert_eq!(output["away_since_unix_ms"], now - 20 * MINUTE);
        assert_eq!(output["away_human"], "20m");
    }

    #[test]
    fn an_empty_record_reports_nothing_rather_than_inventing_a_session() {
        let output = current_activity(&MemoryActivityHistory::default(), 1_000).unwrap();
        assert_eq!(output["observing"], false);
        assert!(output["application"].is_null());
        assert!(output["dwell_ms"].is_null());
        assert!(output["present"].is_null());
    }

    #[test]
    fn the_summary_ranks_applications_and_admits_what_it_did_not_watch() {
        let now = 4 * 3_600_000;
        let history = MemoryActivityHistory::seeded(
            vec![
                span(
                    "Xcode",
                    now - 120 * MINUTE,
                    now - 60 * MINUTE,
                    50 * MINUTE,
                    true,
                ),
                span(
                    "Safari",
                    now - 60 * MINUTE,
                    now - 45 * MINUTE,
                    15 * MINUTE,
                    true,
                ),
            ],
            vec![],
        );
        let output = activity_summary(&history, &json!({"window_minutes": 180}), now).unwrap();
        assert_eq!(output["status"], "summarised");
        let applications = output["applications"].as_array().unwrap();
        assert_eq!(applications[0]["application"], "Xcode");
        assert_eq!(applications[0]["total_human"], "1h 0m");
        assert_eq!(applications[1]["application"], "Safari");
        assert_eq!(output["switch_count"], 2);
        // Forty-five minutes at the end with nothing recorded is reported as
        // unobserved rather than as idle.
        assert_eq!(output["unobserved_ms"], 105 * MINUTE);
        assert_eq!(output["observed_human"], "1h 15m");
    }

    #[test]
    fn the_summary_defaults_to_an_hour_and_clamps_a_silly_window() {
        let now = 100 * 24 * 3_600_000;
        let history = MemoryActivityHistory::default();
        let hour = activity_summary(&history, &json!({}), now).unwrap();
        assert_eq!(hour["window_ms"], 3_600_000);

        let clamped = activity_summary(
            &history,
            &json!({"window_minutes": ACTIVITY_SUMMARY_MAX_WINDOW_MINUTES}),
            now,
        )
        .unwrap();
        assert_eq!(
            clamped["window_ms"],
            ACTIVITY_SUMMARY_MAX_WINDOW_MINUTES as i64 * 60_000
        );
    }

    /// "You've been awake since Thursday morning", and the reason it is safe to
    /// say: a night breaks the run and lunch does not.
    #[test]
    fn the_summary_answers_how_long_he_has_been_up() {
        let hour = 3_600_000;
        let now = 72 * hour;
        let history = MemoryActivityHistory::seeded(
            vec![span("Xcode", 0, now, 40 * hour, false)],
            vec![
                ActivityAbsenceSpan {
                    started_at_unix_ms: 10 * hour,
                    ended_at_unix_ms: Some(18 * hour),
                },
                ActivityAbsenceSpan {
                    started_at_unix_ms: 30 * hour,
                    ended_at_unix_ms: Some(31 * hour),
                },
            ],
        );
        let output = activity_summary(
            &history,
            &json!({"window_minutes": 72 * 60, "awake_gap_minutes": 240}),
            now,
        )
        .unwrap();
        assert_eq!(output["longest_presence_human"], "2d 6h");
        assert_eq!(output["longest_presence_started_at_unix_ms"], 18 * hour);
        assert_eq!(output["longest_absence_ms"], 8 * hour);
    }

    /// A context with nowhere to look refuses rather than reporting an empty
    /// day, which would be a claim about the owner rather than about Eevee.
    #[tokio::test]
    async fn an_executor_with_no_record_refuses_rather_than_reporting_nothing() {
        let root = temp_root("no-record");
        std::fs::create_dir_all(&root).unwrap();
        let (mut context, _) = recording_context(root);
        context.activity = None;
        let invocation = crate::machine_access::testing::probe_invocation(
            "eevee.machine.current_activity",
            json!({}),
        );
        // Synchronous now: it awaited nothing and did sqlite work inline on the
        // async runtime. `machine_access::off_the_async_runtime` is what puts it
        // on a blocking thread.
        let error = execute_activity_tool(
            ExecutorBackedTool::MachineCurrentActivity,
            &invocation,
            &context,
        )
        .unwrap_err();
        assert_eq!(error.code, "machine_activity_unavailable");
    }
}

/// Has he settled into work she can help with, and not been offered yet?
///
/// The bridge between `current_activity` — which has always been able to ANSWER
/// "what is he doing" — and the initiative loop, which needed an Observation
/// and never had one from his activity. That gap is why the capability existed
/// for months and never fired unprompted once.
///
/// An agent session is detected by the PROCESS rather than the window title:
/// `ActivitySessionSpan` carries no title, and a running `claude` or `codex` is
/// both more reliable and readable without an Accessibility grant.
///
/// Returns `None` far more often than `Some`, which is the intended ratio. He
/// tab-hops constantly, and an offer in the first minutes of a session
/// interrupts exactly when he is loading the problem into his head.
pub(crate) fn settled_work_session(
    history: &dyn ActivityHistory,
    now_unix_ms: i64,
    memory: &mut eevee_runtime::work_session::SessionMemory,
) -> Option<eevee_runtime::work_session::SettledInto> {
    let session = history.latest_session().ok()??;

    // A stale span is not a live session — the sampler may simply have stopped.
    if now_unix_ms.saturating_sub(session.ended_at_unix_ms) > 5 * 60 * 1_000 {
        return None;
    }

    let focused_for = std::time::Duration::from_millis(
        session
            .ended_at_unix_ms
            .saturating_sub(session.started_at_unix_ms)
            .max(0) as u64,
    );
    // `active_ms` is keyboard time, so this asks "was he actually here" rather
    // than "was the window in front", which is the difference between working
    // and having left it open.
    let at_the_keyboard = session.active_ms > 60_000;

    eevee_runtime::work_session::settled(
        &session.application,
        agent_session_title().as_deref(),
        None,
        focused_for,
        at_the_keyboard,
        memory,
    )
}

/// A synthetic title naming the agent tool, when one is running.
///
/// `classify` looks for "claude" or "codex" in a window title because that is
/// how these sessions identify themselves on screen. There is no title here, so
/// the running process supplies the same fact.
fn agent_session_title() -> Option<String> {
    let output = std::process::Command::new("/usr/bin/pgrep")
        .args(["-fl", "claude|codex"])
        .output()
        .ok()?;
    let listing = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    if listing.contains("claude") {
        Some("claude".to_string())
    } else if listing.contains("codex") {
        Some("codex".to_string())
    } else {
        None
    }
}
