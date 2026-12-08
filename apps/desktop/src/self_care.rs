//! The three self-care tools, and the local clock they need.
//!
//! # What is here and what is not
//!
//! The policy — what the activity record implies, whether any of it is worth
//! saying, and whether saying it is allowed — is in
//! `eevee_runtime::self_care`, which touches no clock and no database and can
//! therefore be driven through a week of edge cases in a millisecond. What is
//! here is the part that has to touch the machine: reading the two records,
//! resolving "noon" and "eight in the morning" against the owner's own wall
//! clock, and writing the claim that makes a nudge unrepeatable.
//!
//! # Why these run through the machine-access entry point
//!
//! All three are reached only via `machine_access::execute_machine_access_tool`,
//! so the kill switch is resolved per invocation and every call lands in the
//! append-only record whichever way it returns. That is not incidental: two of
//! them derive facts about the owner from a standing watch on his screen, and
//! the switch and the record are exactly what make that watch acceptable. An
//! owner who turns observation off has not agreed to Eevee still telling him
//! how long he has been at his desk, from what she saw before he turned it off.
//!
//! # The clock
//!
//! Quiet hours are a fact about the owner's wall, not about UTC, so the local
//! hour and the local boundaries are resolved here with `chrono::Local` and
//! passed into the pure policy. Every boundary resolves through the local date
//! rather than by subtracting hours, which is what keeps the spring-forward
//! night — on which 02:00 never happens — from producing a boundary that does
//! not exist.
//!
//! # Fail closed
//!
//! Three places, all in the same direction. A clock that will not resolve
//! refuses rather than guessing a boundary; a context with no care record
//! refuses rather than reporting an empty log, which would be a claim about the
//! owner rather than about Eevee's reach; and an unresolved morning hold
//! withholds, because "I do not know whether he has come back" must not read as
//! "he has".

use chrono::{Local, LocalResult, TimeZone, Timelike};
use eevee_actions::{ExecutionFailure, FailureCategory, ToolInvocation};
use eevee_runtime::ExecutorBackedTool;
use eevee_runtime::screen_activity::{
    ActivityAbsenceSpan, ActivitySessionSpan, activity_detail_caveat, human_duration_ms,
};
use eevee_runtime::self_care::{
    CARE_BREAK_THRESHOLD_MS, CARE_DEFAULT_WINDOW_HOURS, CARE_MAX_SERVINGS, CARE_MAX_WINDOW_HOURS,
    CARE_SLEEP_GAP_MS, CareSignalInput, CareSignals, IntakeEntry, IntakeKind, MealLabel,
    NUDGE_SPEECH_CONTRACT, NudgeDecision, NudgeInput, NudgeReference, NudgeThresholds,
    QUIET_END_HOUR, QUIET_START_HOUR, QuietClock, QuietPhase, decide_nudge, derive_care_signals,
    quiet_phase,
};
use serde_json::{Value, json};

use super::machine_access::MachineAccessContext;
use super::screen_activity::accessibility_granted;

/// How far back an entry may be back-dated.
///
/// A month. Long enough for "I had lunch at one" said at midnight, and short
/// enough that a seconds-versus-milliseconds mix-up or a garbage value is
/// rejected rather than quietly filed in 1970 where no figure will ever find it.
const CARE_MAX_BACKDATE_MS: i64 = 30 * 24 * 60 * 60 * 1_000;
/// How far ahead one may be dated. A few minutes of clock skew, and nothing
/// more: he has not eaten tomorrow.
const CARE_MAX_FUTURE_MS: i64 = 5 * 60 * 1_000;

/// The sentence that travels with every meal figure.
///
/// Three cases, because "he has not eaten" and "he has not told me he ate" are
/// different claims about different subjects, and only the second is one Eevee
/// is entitled to make.
const fn log_caveat(meal_log_empty: bool) -> &'static str {
    if meal_log_empty {
        "Nothing has ever been logged as eaten. Meals cannot be sensed, so this is a fact about Eevee's record and never about whether the owner has eaten."
    } else {
        "Meals and drinks are recorded only because the owner said so; nothing on the machine can sense them. Times are when he says it happened, not when he mentioned it."
    }
}

// ---------------------------------------------------------------------------
// Ports
// ---------------------------------------------------------------------------

/// Where the care record lives.
///
/// A port for the same reason `ActivityHistory` is one: the executors should be
/// testable without a sqlite file, and the sweep in `goal_tools` needs a record
/// that answers without one. Read and write in one trait because there is
/// exactly one implementor of each and splitting them would double the plumbing
/// to express a separation nothing enforces.
pub(crate) trait CareLog: std::fmt::Debug + Send + Sync {
    fn log_intake(&self, entry_id: &str, entry: &IntakeEntry) -> Result<bool, String>;
    fn latest_intake(&self) -> Result<Vec<IntakeEntry>, String>;
    fn intake_since(&self, from_unix_ms: i64) -> Result<Vec<IntakeEntry>, String>;
    fn previous_intake_at(
        &self,
        kind: IntakeKind,
        before_unix_ms: i64,
    ) -> Result<Option<i64>, String>;
    fn stated_occasions(&self) -> Result<std::collections::BTreeSet<String>, String>;
    fn last_nudge_at(&self) -> Result<Option<i64>, String>;
    fn claim_nudge(
        &self,
        nudge: &eevee_runtime::self_care::Nudge,
        stated_at_unix_ms: i64,
    ) -> Result<bool, String>;
    fn prune_nudges(&self, now_unix_ms: i64) -> Result<usize, String>;
    fn record_owner_engagement(&self, at_unix_ms: i64) -> Result<(), String>;
    fn owner_engaged_at(&self) -> Result<Option<i64>, String>;
}

impl CareLog for eevee_db::CareStore {
    fn log_intake(&self, entry_id: &str, entry: &IntakeEntry) -> Result<bool, String> {
        eevee_db::CareStore::log_intake(self, entry_id, entry)
    }

    fn latest_intake(&self) -> Result<Vec<IntakeEntry>, String> {
        eevee_db::CareStore::latest_intake(self)
    }

    fn intake_since(&self, from_unix_ms: i64) -> Result<Vec<IntakeEntry>, String> {
        eevee_db::CareStore::intake_since(self, from_unix_ms)
    }

    fn previous_intake_at(
        &self,
        kind: IntakeKind,
        before_unix_ms: i64,
    ) -> Result<Option<i64>, String> {
        eevee_db::CareStore::previous_intake_at(self, kind, before_unix_ms)
    }

    fn stated_occasions(&self) -> Result<std::collections::BTreeSet<String>, String> {
        eevee_db::CareStore::stated_occasions(self)
    }

    fn last_nudge_at(&self) -> Result<Option<i64>, String> {
        eevee_db::CareStore::last_nudge_at(self)
    }

    fn claim_nudge(
        &self,
        nudge: &eevee_runtime::self_care::Nudge,
        stated_at_unix_ms: i64,
    ) -> Result<bool, String> {
        eevee_db::CareStore::claim_nudge(self, nudge, stated_at_unix_ms)
    }

    fn prune_nudges(&self, now_unix_ms: i64) -> Result<usize, String> {
        eevee_db::CareStore::prune_nudges(self, now_unix_ms)
    }

    fn record_owner_engagement(&self, at_unix_ms: i64) -> Result<(), String> {
        eevee_db::CareStore::record_owner_engagement(self, at_unix_ms)
    }

    fn owner_engaged_at(&self) -> Result<Option<i64>, String> {
        eevee_db::CareStore::owner_engaged_at(self)
    }
}

/// Record that the owner deliberately came to Eevee.
///
/// Called from the command the interface already invokes when he speaks, so the
/// Rust side can resolve the morning hold without trusting a tool argument for
/// it — a model-supplied "he opened the app at 08:01" would be a way to talk
/// through the hold, and there must not be one.
///
/// Best-effort on purpose: a failure here costs an unresolved hold, which
/// withholds a nudge. Failing the owner's utterance because a stamp could not
/// be written would be the wrong trade by a wide margin.
pub(crate) fn note_owner_engagement(context: Option<&MachineAccessContext>, at_unix_ms: i64) {
    let Some(care) = context.and_then(|context| context.care.as_ref()) else {
        return;
    };
    if let Err(error) = care.record_owner_engagement(at_unix_ms) {
        eprintln!("[care] could not stamp owner engagement: {error}");
    }
}

/// When the owner last deliberately came to Eevee, if the store knows.
///
/// The read half of `note_owner_engagement`, for callers deciding whether an
/// unprompted *text* line may post overnight: a chat he is actively typing
/// into is consent in a way the wall clock cannot overrule, while an app left
/// open in an empty room shows a stale stamp and stays quiet.
pub(crate) fn owner_engaged_at(context: Option<&MachineAccessContext>) -> Option<i64> {
    context
        .and_then(|context| context.care.as_ref())
        .and_then(|care| care.owner_engaged_at().ok().flatten())
}

// ---------------------------------------------------------------------------
// The local clock
// ---------------------------------------------------------------------------

/// The most recent local occurrence of `hour:00`, at or before `now`.
///
/// Resolved through the local *date* rather than by subtracting hours, so the
/// two nights a year that are not twenty-four hours long behave the way a
/// person expects. An hour that does not exist on this date — 02:00 on the
/// spring-forward night — resolves to the instant the clock jumped to, and an
/// hour that happens twice resolves to the first, which is the reading that
/// makes a window start no later than the owner would say it did.
fn local_hour_boundary(now_unix_ms: i64, hour: u32) -> Option<i64> {
    let now = Local.timestamp_millis_opt(now_unix_ms).single()?;
    let mut date = now.date_naive();
    for _ in 0..2 {
        let naive = date.and_hms_opt(hour, 0, 0)?;
        let resolved = match Local.from_local_datetime(&naive) {
            LocalResult::Single(at) => Some(at),
            LocalResult::Ambiguous(earliest, _) => Some(earliest),
            // The hour was skipped. The instant the clock jumped to is the
            // honest stand-in; it is the first moment of that local day past
            // the boundary.
            LocalResult::None => Local
                .from_local_datetime(&(naive + chrono::Duration::hours(1)))
                .earliest(),
        }?;
        if resolved <= now {
            return Some(resolved.timestamp_millis());
        }
        date = date.pred_opt()?;
    }
    None
}

/// The clock facts the quiet decision needs, resolved against the owner's wall.
pub(crate) fn local_quiet_clock(now_unix_ms: i64) -> Option<QuietClock> {
    let local_hour = Local.timestamp_millis_opt(now_unix_ms).single()?.hour();
    Some(QuietClock {
        now_unix_ms,
        local_hour,
        period_end_unix_ms: local_hour_boundary(now_unix_ms, QUIET_END_HOUR)?,
    })
}

/// The instant a count is measured from.
///
/// `Waking` is the one that comes from the record rather than the clock, which
/// is why it is passed in: it is the end of the last sleep-sized gap, and that
/// is a fact about what Eevee watched rather than about what time it is.
fn reference_instant(
    reference: NudgeReference,
    now_unix_ms: i64,
    awake_since_unix_ms: i64,
) -> Option<i64> {
    match reference {
        NudgeReference::Noon => local_hour_boundary(now_unix_ms, 12),
        NudgeReference::Midnight => local_hour_boundary(now_unix_ms, QUIET_START_HOUR),
        NudgeReference::Waking => Some(awake_since_unix_ms),
    }
}

fn parse_reference(arguments: &Value) -> NudgeReference {
    match arguments.get("count_since").and_then(Value::as_str) {
        Some("midnight") => NudgeReference::Midnight,
        Some("waking") => NudgeReference::Waking,
        // Noon by default because it is the reference the owner's own lines
        // use — "that's your fifth since noon" — and because it is the only one
        // of the three that divides a working day where he would divide it.
        _ => NudgeReference::Noon,
    }
}

// ---------------------------------------------------------------------------
// Reading both records
// ---------------------------------------------------------------------------

/// Everything the two reading tools share: the spans, the log, and the signals
/// derived from them against a resolved reference.
struct CareReading {
    signals: CareSignals,
    reference: NudgeReference,
    reference_unix_ms: i64,
}

fn read_care(
    context: &MachineAccessContext,
    arguments: &Value,
    now_unix_ms: i64,
) -> Result<CareReading, ExecutionFailure> {
    let activity = context.activity.as_ref().ok_or_else(|| {
        failure(
            FailureCategory::ToolUnavailable,
            "care_record_unavailable",
            "This execution context keeps no record of the owner's activity",
            false,
        )
    })?;
    let care = context.care.as_ref().ok_or_else(|| {
        failure(
            FailureCategory::ToolUnavailable,
            "care_record_unavailable",
            "This execution context keeps no care record, so it will not answer as though it looked",
            false,
        )
    })?;

    let window_hours = argument_u64(
        arguments,
        "window_hours",
        CARE_DEFAULT_WINDOW_HOURS,
        CARE_MAX_WINDOW_HOURS,
    );
    let window_from = now_unix_ms.saturating_sub(window_hours as i64 * 3_600_000);
    let reference = parse_reference(arguments);

    let sessions: Vec<ActivitySessionSpan> = activity
        .sessions_within(window_from, now_unix_ms)
        .map_err(unreadable)?;
    let absences: Vec<ActivityAbsenceSpan> = activity
        .absences_within(window_from, now_unix_ms)
        .map_err(unreadable)?;
    let latest_intake = care.latest_intake().map_err(unreadable)?;

    // One read wide enough for any reference. Noon and midnight are both inside
    // the last day and `Waking` cannot precede the window, so the earliest
    // instant a count could be measured from is bounded by these three.
    let earliest_reference = [
        window_from,
        local_hour_boundary(now_unix_ms, 12).unwrap_or(window_from),
        local_hour_boundary(now_unix_ms, QUIET_START_HOUR).unwrap_or(window_from),
    ]
    .into_iter()
    .min()
    .unwrap_or(window_from);
    let counted_intake = care.intake_since(earliest_reference).map_err(unreadable)?;

    let granted = accessibility_granted();
    let input = |count_since_unix_ms: i64| CareSignalInput {
        now_unix_ms,
        window_from_unix_ms: window_from,
        sessions: &sessions,
        absences: &absences,
        latest_intake: &latest_intake,
        counted_intake: &counted_intake,
        count_since_unix_ms,
        break_threshold_ms: CARE_BREAK_THRESHOLD_MS,
        sleep_gap_ms: CARE_SLEEP_GAP_MS,
        accessibility_granted: granted,
    };

    // Two passes, because `Waking` is derived from the same signals it then
    // parameterises. Deriving is pure and allocates nothing worth counting, and
    // the alternative — resolving the reference from a half-built signal set —
    // would be the kind of ordering bug nobody finds until a Tuesday.
    let provisional = derive_care_signals(&input(window_from));
    let reference_unix_ms =
        reference_instant(reference, now_unix_ms, provisional.awake.since_unix_ms).ok_or_else(
            || {
                failure(
                    FailureCategory::Environment,
                    "care_clock_unresolved",
                    "Eevee could not resolve the owner's local clock, so she will not guess at a reference point",
                    true,
                )
            },
        )?;

    Ok(CareReading {
        signals: derive_care_signals(&input(reference_unix_ms)),
        reference,
        reference_unix_ms,
    })
}

// ---------------------------------------------------------------------------
// The three executors
// ---------------------------------------------------------------------------

/// Run one of the self-care tools.
///
/// Reached only through `machine_access::execute_machine_access_tool`, so the
/// kill switch has already been resolved and the invocation is already on its
/// way into the append-only record whichever way this returns.
pub(crate) fn execute_care_tool(
    tool: ExecutorBackedTool,
    invocation: &ToolInvocation,
    context: &MachineAccessContext,
) -> Result<Value, ExecutionFailure> {
    let now = now_unix_ms();
    let arguments = &invocation.action.arguments;
    match tool {
        ExecutorBackedTool::CareStatus => care_status(context, arguments, now),
        // `None`, and deliberately: this is the tool the model asked for, and
        // a model that is wondering whether to nudge him can read
        // `calendar__agenda` itself. The gate exists for the ambient tick,
        // which has nobody to ask.
        ExecutorBackedTool::CareNudge => care_nudge(context, arguments, now, None),
        ExecutorBackedTool::CareLogIntake => log_intake(context, invocation, now),
        other => Err(failure(
            FailureCategory::Unknown,
            "care_misrouted",
            format!("'{}' is not a self-care tool", other.tool_id()),
            false,
        )),
    }
}

fn care_status(
    context: &MachineAccessContext,
    arguments: &Value,
    now_unix_ms: i64,
) -> Result<Value, ExecutionFailure> {
    let reading = read_care(context, arguments, now_unix_ms)?;
    let signals = &reading.signals;
    let granted = signals.accessibility_granted;

    Ok(json!({
        "status": "reported",
        "observing": signals.observing,
        // Unknown, not "present", when nobody is watching.
        "present": signals.present,
        "focus": signals.focus.as_ref().map(|focus| json!({
            "application": focus.application,
            "bundle_id": focus.bundle_id,
            "session_started_at_unix_ms": focus.session_started_at_unix_ms,
            // The unbroken part, which is the only part a sentence may quote:
            // a span with a lunch break in it is not an unbroken afternoon.
            "unbroken_since_unix_ms": focus.unbroken_since_unix_ms,
            "continuous_ms": focus.continuous_ms,
            "continuous_human": human_duration_ms(focus.continuous_ms),
            "active_ms": focus.active_ms,
            "active_human": human_duration_ms(focus.active_ms),
            "detail_level": focus.detail_level.label(),
        })),
        "since_last_break_ms": signals.last_break.since_ms,
        "since_last_break_human": human_duration_ms(signals.last_break.since_ms),
        "last_break_ended_at_unix_ms": signals.last_break.last_break_ended_at_unix_ms,
        "since_last_break_bounded_by_window": signals.last_break.bounded_by_window,
        "awake_since_unix_ms": signals.awake.since_unix_ms,
        "awake_ms": signals.awake.ms,
        "awake_human": human_duration_ms(signals.awake.ms),
        "awake_bounded_by_window": signals.awake.bounded_by_window,
        "last_intake": signals.last_intake.iter().map(|entry| json!({
            "kind": entry.kind.as_str(),
            "meal": entry.meal.map(MealLabel::label),
            "at_unix_ms": entry.at_unix_ms,
            "since_ms": entry.since_ms,
            "since_human": human_duration_ms(entry.since_ms),
        })).collect::<Vec<_>>(),
        "counts": signals.counts.iter().map(|count| json!({
            "kind": count.kind.as_str(),
            "servings": count.servings,
            "entries": count.entries,
            "since_unix_ms": count.since_unix_ms,
        })).collect::<Vec<_>>(),
        "count_since": reading.reference.as_str(),
        "count_since_unix_ms": reading.reference_unix_ms,
        "meal_log_empty": signals.meal_log_empty,
        "log_caveat": log_caveat(signals.meal_log_empty),
        "detail_level": signals.detail_level.label(),
        "accessibility_granted": granted,
        "detail_caveat": activity_detail_caveat(signals.detail_level, granted),
    }))
}

/// Decide whether one observation is worth saying, and take the occasion if so.
///
/// The claim is written before the nudge is returned. A caller that never
/// speaks therefore burns the occasion — which is the correct direction for
/// this feature and the opposite of the overnight summary's peek/commit
/// handshake. The two failures available are "said zero times" and "said
/// twice"; the owner shrugs at the first and switches the feature off after the
/// second.
/// Ask, unprompted, whether there is one thing worth saying right now.
///
/// The same decision the `care_nudge` tool makes, reachable without the model
/// asking for it — which is the entire difference between an assistant that can
/// answer a question about his day and one that notices something about it.
///
/// `decide_nudge` and everything under it were built, unit-tested and then never
/// called: `care_nudge` was only reachable through the tool registry, so Eevee
/// could report a nudge if he thought to ask for one. The `care_nudge` table has
/// nought rows to show for it.
/// What the once-a-minute nudge evaluation is recorded as.
///
/// Not `eevee.care.nudge`. That is the id of the tool the OWNER can ask for,
/// and the trail rightly treats it as something he did. This is a heartbeat: it
/// runs every minute whether or not anything is due, and under the real id it
/// filled the trail's whole bounded window and hid everything else she had
/// done. `eevee_db::trail::is_ambient_tool` is the list that decides.
pub(crate) const AMBIENT_NUDGE_CHECK_TOOL_ID: &str = "eevee.care.ambient_nudge_check";

pub(crate) fn care_nudge_now(
    context: &MachineAccessContext,
    now_unix_ms: i64,
    // How long until his next commitment, or `None` when nothing could look.
    // The caller resolves this rather than this function reaching for a
    // calendar, because a calendar is not machine access and does not belong on
    // the context this tier is built around.
    next_event_in_ms: Option<i64>,
) -> Option<String> {
    // Through the machine-access guarantees, not around them.
    //
    // This used to call `care_nudge` directly, which is how the once-a-minute
    // ambient read of his activity spans and his care record — and the
    // `claim_nudge` write — reached the store with the kill switch unread and
    // no audit row. Both are things the module header promises are impossible.
    let value = crate::machine_access::execute_ambient_machine_read(
        ExecutorBackedTool::CareNudge,
        context,
        AMBIENT_NUDGE_CHECK_TOOL_ID,
        "ambient care-nudge tick",
        || {
            care_nudge(
                context,
                &serde_json::json!({}),
                now_unix_ms,
                next_event_in_ms,
            )
        },
    )
    .ok()?;
    if value.get("speak").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    value
        .get("nudge")
        .and_then(|nudge| nudge.get("sentence"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn care_nudge(
    context: &MachineAccessContext,
    arguments: &Value,
    now_unix_ms: i64,
    next_event_in_ms: Option<i64>,
) -> Result<Value, ExecutionFailure> {
    let care = context.care.as_ref().ok_or_else(|| {
        failure(
            FailureCategory::ToolUnavailable,
            "care_record_unavailable",
            "This execution context keeps no care record, so it cannot promise to say anything only once",
            false,
        )
    })?;
    let reading = read_care(context, arguments, now_unix_ms)?;

    // The clock first. A clock that will not resolve is silence, not a guess:
    // the one thing worse than a missed nudge is a nudge at three in the
    // morning because the hour could not be worked out.
    let Some(clock) = local_quiet_clock(now_unix_ms) else {
        return Ok(withheld("quiet_window", "silent"));
    };
    let phase = quiet_phase(&clock, care.owner_engaged_at().map_err(unreadable)?);

    let stated = care.stated_occasions().map_err(unreadable)?;
    let decision = decide_nudge(&NudgeInput {
        signals: &reading.signals,
        quiet: phase,
        already_stated: &stated,
        last_nudge_at_unix_ms: care.last_nudge_at().map_err(unreadable)?,
        reference: reading.reference,
        thresholds: NudgeThresholds::default(),
        next_event_in_ms,
    });

    let phase_label = quiet_phase_label(phase);
    let nudge = match decision {
        NudgeDecision::Withheld(reason) => {
            return Ok(withheld(withheld_label(reason), phase_label));
        }
        NudgeDecision::Speak(nudge) => nudge,
    };

    // Taking the occasion is what makes "once" true. A losing racer is told the
    // fact was already stated rather than handed a second copy of it.
    if !care.claim_nudge(&nudge, now_unix_ms).map_err(unwritable)? {
        return Ok(withheld("already_stated", phase_label));
    }
    // Cheap, and only on the path that just wrote a row, so the table cannot
    // grow without bound on a machine that runs for years.
    if let Err(error) = care.prune_nudges(now_unix_ms) {
        eprintln!("[care] could not prune stated occasions: {error}");
    }

    // The enforcement half of the speech contract, on the one rendering this
    // side actually produces.
    //
    // `validate_nudge_speech` was written, documented as running "at delivery",
    // unit-tested nine times over — and called from nowhere in production. The
    // module header states two rules as enforced by it: no moralising about
    // rest, and a real number or nothing. Neither was checked on anything that
    // left this process.
    //
    // What can be checked here is `nudge.sentence()`, which is the floor the
    // surface speaks from. What the MODEL finally says still cannot be checked
    // — it is produced in the webview and never comes back — so this is not the
    // whole guarantee the header claims. It is the half that can be kept, and a
    // sentence that fails it is withheld rather than spoken, because a nudge
    // that breaks its own contract is worse than no nudge.
    if let Err(reason) = eevee_runtime::self_care::validate_nudge_speech(&nudge, &nudge.sentence())
    {
        eprintln!("[care] a nudge failed its own speech contract and was withheld: {reason}");
        return Ok(withheld("contract_violation", phase_label));
    }

    let measurement = nudge.measurement();
    Ok(json!({
        "status": "evaluated",
        "speak": true,
        "withheld_reason": Value::Null,
        "quiet_phase": phase_label,
        "speech_contract": NUDGE_SPEECH_CONTRACT,
        "nudge": {
            "kind": nudge.kind().as_str(),
            "occasion": nudge.occasion(),
            // The floor, not the script. Whatever is actually said has to carry
            // one of `spoken_forms` below.
            "sentence": nudge.sentence(),
            "measurement": {
                "value": measurement.value(),
                "unit": measurement.unit().as_str(),
                "human": measurement.human(),
                "spoken_forms": measurement.spoken_forms(),
            },
            "subject": nudge.subject(),
            "detail_level": nudge.detail_level().label(),
            "detail_caveat": activity_detail_caveat(
                nudge.detail_level(),
                reading.signals.accessibility_granted,
            ),
            "reference": nudge.reference().map(NudgeReference::as_str),
            "meal": nudge.meal().map(MealLabel::label),
            "log_caveat": log_caveat(reading.signals.meal_log_empty),
        },
    }))
}

fn withheld(reason: &str, phase: &str) -> Value {
    json!({
        "status": "evaluated",
        "speak": false,
        "nudge": Value::Null,
        "withheld_reason": reason,
        "quiet_phase": phase,
        "speech_contract": NUDGE_SPEECH_CONTRACT,
    })
}

const fn quiet_phase_label(phase: QuietPhase) -> &'static str {
    match phase {
        QuietPhase::Silent => "silent",
        QuietPhase::Holding => "holding",
        QuietPhase::Off => "off",
    }
}

const fn withheld_label(reason: eevee_runtime::self_care::NudgeWithheld) -> &'static str {
    use eevee_runtime::self_care::NudgeWithheld as Reason;
    match reason {
        Reason::QuietWindow => "quiet_window",
        Reason::OwnerHasNotShownUp => "owner_has_not_shown_up",
        Reason::NotObserving => "not_observing",
        Reason::OwnerAway => "owner_away",
        Reason::AlreadyStated => "already_stated",
        Reason::TooSoon => "too_soon",
        Reason::MeetingImminent => "meeting_imminent",
        Reason::NothingDue => "nothing_due",
    }
}

/// Write down something only the owner can know.
fn log_intake(
    context: &MachineAccessContext,
    invocation: &ToolInvocation,
    now_unix_ms: i64,
) -> Result<Value, ExecutionFailure> {
    let care = context.care.as_ref().ok_or_else(|| {
        failure(
            FailureCategory::ToolUnavailable,
            "care_record_unavailable",
            "This execution context keeps no care record, so it will not report having written one",
            false,
        )
    })?;
    let arguments = &invocation.action.arguments;

    let kind = arguments
        .get("kind")
        .and_then(Value::as_str)
        .and_then(IntakeKind::parse)
        .ok_or_else(|| {
            rejected("A log entry needs a kind: meal, caffeine or water.".to_string())
        })?;
    let meal = match arguments.get("meal").and_then(Value::as_str) {
        Some(label) => Some(
            MealLabel::parse(label)
                .ok_or_else(|| rejected(format!("{label:?} is not a meal Eevee records.")))?,
        ),
        None => None,
    };
    // Rejected rather than dropped. A caller that labelled a coffee "lunch" has
    // misunderstood something, and silently discarding the label would leave it
    // believing a meal was recorded when none was.
    if meal.is_some() && kind != IntakeKind::Meal {
        return Err(rejected(
            "Only a meal carries a meal label; a drink does not.".to_string(),
        ));
    }

    let at_unix_ms = arguments
        .get("at_unix_ms")
        .and_then(Value::as_i64)
        .unwrap_or(now_unix_ms);
    if at_unix_ms > now_unix_ms + CARE_MAX_FUTURE_MS {
        return Err(rejected(
            "That is in the future; the owner has not eaten it yet.".to_string(),
        ));
    }
    if at_unix_ms < now_unix_ms - CARE_MAX_BACKDATE_MS {
        return Err(rejected(
            "That is more than a month ago, which is a clock error rather than a meal.".to_string(),
        ));
    }
    let servings = arguments
        .get("servings")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, u64::from(CARE_MAX_SERVINGS)) as u32;

    // The idempotency key, so a retried call lands on the row the first attempt
    // wrote. `IdempotencyBehavior::Keyed` means the descriptor guarantees one,
    // and the invocation id is a distinct-per-call fallback rather than a
    // shared constant — the failure mode to avoid is two different calls
    // colliding, not one call failing to dedupe.
    let entry_id = invocation
        .action
        .idempotency_key
        .as_deref()
        .unwrap_or(invocation.invocation_id.as_str());

    let previous = care
        .previous_intake_at(kind, at_unix_ms)
        .map_err(unreadable)?;
    let entry = IntakeEntry {
        kind,
        meal,
        at_unix_ms,
        servings,
        // Kept apart from `at_unix_ms` so a lunch remembered at four o'clock
        // does not become a lunch eaten at four o'clock.
        stated_at_unix_ms: now_unix_ms,
    };
    let newly_logged = care.log_intake(entry_id, &entry).map_err(unwritable)?;

    Ok(json!({
        "status": "logged",
        "kind": kind.as_str(),
        "meal": meal.map(MealLabel::label),
        "at_unix_ms": at_unix_ms,
        "servings": servings,
        // Reported rather than hidden: a retry is not a second coffee, and the
        // caller has to be able to tell the two apart.
        "already_logged": !newly_logged,
        "since_previous_ms": previous.map(|previous| at_unix_ms.saturating_sub(previous)),
        "since_previous_human": previous
            .map(|previous| human_duration_ms(at_unix_ms.saturating_sub(previous))),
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
        "care_record_unreadable",
        format!("Eevee could not read her care record: {error}"),
        true,
    )
}

fn unwritable(error: String) -> ExecutionFailure {
    failure(
        FailureCategory::Environment,
        "care_record_unwritable",
        format!("Eevee could not write to her care record: {error}"),
        true,
    )
}

fn rejected(message: String) -> ExecutionFailure {
    failure(
        FailureCategory::Input,
        "care_input_rejected",
        message,
        false,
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
/// tool into a real executor and so needs a care record that answers without a
/// sqlite file behind it.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    /// A care record in a `BTreeMap`, with the same keying and the same
    /// once-only semantics as the sqlite one, so a test that passes here means
    /// something.
    #[derive(Debug, Default)]
    pub(crate) struct MemoryCareLog {
        intake: Mutex<BTreeMap<String, IntakeEntry>>,
        nudges: Mutex<BTreeMap<String, i64>>,
        engaged_at: Mutex<Option<i64>>,
    }

    impl MemoryCareLog {
        pub(crate) fn seeded(entries: Vec<IntakeEntry>) -> Self {
            let log = Self::default();
            for (index, entry) in entries.into_iter().enumerate() {
                log.log_intake(&format!("seed-{index}"), &entry).unwrap();
            }
            log
        }

        pub(crate) fn engaged(self, at_unix_ms: i64) -> Self {
            *self.engaged_at.lock().unwrap() = Some(at_unix_ms);
            self
        }
    }

    impl CareLog for MemoryCareLog {
        fn log_intake(&self, entry_id: &str, entry: &IntakeEntry) -> Result<bool, String> {
            if entry_id.trim().is_empty() {
                return Err("A care record needs an intake entry id.".into());
            }
            let mut intake = self.intake.lock().unwrap();
            if intake.contains_key(entry_id) {
                return Ok(false);
            }
            intake.insert(entry_id.to_string(), *entry);
            Ok(true)
        }

        fn latest_intake(&self) -> Result<Vec<IntakeEntry>, String> {
            let intake = self.intake.lock().unwrap();
            Ok(IntakeKind::ALL
                .into_iter()
                .filter_map(|kind| {
                    intake
                        .values()
                        .filter(|entry| entry.kind == kind)
                        .max_by_key(|entry| entry.at_unix_ms)
                        .copied()
                })
                .collect())
        }

        fn intake_since(&self, from_unix_ms: i64) -> Result<Vec<IntakeEntry>, String> {
            let intake = self.intake.lock().unwrap();
            let mut entries = intake
                .values()
                .filter(|entry| entry.at_unix_ms >= from_unix_ms)
                .copied()
                .collect::<Vec<_>>();
            entries.sort_by_key(|entry| entry.at_unix_ms);
            Ok(entries)
        }

        fn previous_intake_at(
            &self,
            kind: IntakeKind,
            before_unix_ms: i64,
        ) -> Result<Option<i64>, String> {
            let intake = self.intake.lock().unwrap();
            Ok(intake
                .values()
                .filter(|entry| entry.kind == kind && entry.at_unix_ms < before_unix_ms)
                .map(|entry| entry.at_unix_ms)
                .max())
        }

        fn stated_occasions(&self) -> Result<std::collections::BTreeSet<String>, String> {
            Ok(self.nudges.lock().unwrap().keys().cloned().collect())
        }

        fn last_nudge_at(&self) -> Result<Option<i64>, String> {
            Ok(self.nudges.lock().unwrap().values().copied().max())
        }

        fn claim_nudge(
            &self,
            nudge: &eevee_runtime::self_care::Nudge,
            stated_at_unix_ms: i64,
        ) -> Result<bool, String> {
            let mut nudges = self.nudges.lock().unwrap();
            if nudges.contains_key(nudge.occasion()) {
                return Ok(false);
            }
            nudges.insert(nudge.occasion().to_string(), stated_at_unix_ms);
            Ok(true)
        }

        fn prune_nudges(&self, now_unix_ms: i64) -> Result<usize, String> {
            let mut nudges = self.nudges.lock().unwrap();
            let before = nudges.len();
            nudges.retain(|_, stated| {
                *stated >= now_unix_ms.saturating_sub(eevee_db::CARE_NUDGE_RETENTION_MS)
            });
            Ok(before - nudges.len())
        }

        fn record_owner_engagement(&self, at_unix_ms: i64) -> Result<(), String> {
            let mut engaged = self.engaged_at.lock().unwrap();
            *engaged = Some(engaged.unwrap_or(i64::MIN).max(at_unix_ms));
            Ok(())
        }

        fn owner_engaged_at(&self) -> Result<Option<i64>, String> {
            Ok(*self.engaged_at.lock().unwrap())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::MemoryCareLog;
    use super::*;
    use crate::machine_access::testing::recording_context;
    use crate::screen_activity::testing::MemoryActivityHistory;
    use eevee_runtime::screen_activity::ActivityDetailLevel;
    use std::sync::Arc;

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;

    fn temp_root(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("eevee-care-desktop-{}-{tag}", std::process::id()))
    }

    fn span(name: &str, start: i64, end: i64, active: i64) -> ActivitySessionSpan {
        ActivitySessionSpan {
            application: name.into(),
            bundle_id: Some(format!("com.test.{name}")),
            detail_level: ActivityDetailLevel::Application,
            started_at_unix_ms: start,
            ended_at_unix_ms: end,
            active_ms: active,
            sample_count: 40,
            closed: false,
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

    /// An instant whose local wall clock reads `hour:00`.
    ///
    /// Derived from the real clock through the same boundary resolver the
    /// executor uses, so these tests state the hour they mean and run correctly
    /// in whatever zone this machine is in — rather than branching on whenever
    /// the suite happens to run, which leaves half of every assertion dead for
    /// most of the day.
    fn at_local_hour(hour: u32) -> i64 {
        local_hour_boundary(now_unix_ms(), hour).expect("this machine has a local clock")
    }

    /// A context whose two records answer from memory, with the owner present,
    /// freshly observed, and having spoken to Eevee a minute ago — so the
    /// morning hold is cleared and the only thing left to decide is the policy.
    fn care_context(
        tag: &str,
        now: i64,
        sessions: Vec<ActivitySessionSpan>,
        absences: Vec<ActivityAbsenceSpan>,
        intake: Vec<IntakeEntry>,
    ) -> MachineAccessContext {
        let root = temp_root(tag);
        std::fs::create_dir_all(&root).unwrap();
        let (mut context, _) = recording_context(root);
        context.activity = Some(Arc::new(MemoryActivityHistory::seeded(sessions, absences)));
        context.care = Some(Arc::new(
            MemoryCareLog::seeded(intake).engaged(now - MINUTE),
        ));
        context
    }

    // -----------------------------------------------------------------------
    // The local clock
    // -----------------------------------------------------------------------

    /// The boundary is at or before now, on the hour, and never more than a day
    /// back — asserted across a fortnight of instants so a daylight-saving
    /// transition inside the run cannot slip past.
    #[test]
    fn a_local_hour_boundary_lands_on_that_hour_at_or_before_now() {
        let base = 1_770_000_000_000_i64;
        for step in 0..(14 * 24) {
            let now = base + step * HOUR + 37 * MINUTE;
            for hour in [0, 8, 12] {
                let boundary = local_hour_boundary(now, hour)
                    .unwrap_or_else(|| panic!("no boundary for hour {hour} at {now}"));
                assert!(boundary <= now, "hour {hour} resolved into the future");
                assert!(
                    now - boundary < 25 * HOUR,
                    "hour {hour} resolved more than a day back"
                );
                let local = Local.timestamp_millis_opt(boundary).single().unwrap();
                assert_eq!(local.minute(), 0);
                assert_eq!(local.second(), 0);
            }
        }
    }

    /// The window is read off the same wall clock the owner reads, and the
    /// phase the policy is handed is derived from it rather than passed in.
    #[test]
    fn the_quiet_clock_reports_the_owners_own_hour() {
        let now = now_unix_ms();
        let clock = local_quiet_clock(now).expect("this machine has a local clock");
        assert_eq!(clock.now_unix_ms, now);
        assert_eq!(clock.local_hour, Local::now().hour());
        assert!(clock.period_end_unix_ms <= now);
        // The release is today's eight or yesterday's, never further back.
        assert!(now - clock.period_end_unix_ms < 25 * HOUR);
    }

    // -----------------------------------------------------------------------
    // Status
    // -----------------------------------------------------------------------

    #[test]
    fn status_separates_what_was_observed_from_what_was_logged() {
        let now = now_unix_ms();
        let context = care_context(
            "status",
            now,
            vec![span("Xcode", now - 3 * HOUR, now - 5_000, 2 * HOUR)],
            vec![ActivityAbsenceSpan {
                started_at_unix_ms: now - 2 * HOUR,
                ended_at_unix_ms: Some(now - HOUR),
            }],
            vec![meal(now - 13 * HOUR, MealLabel::Lunch)],
        );
        let output = care_status(&context, &json!({}), now).unwrap();

        assert_eq!(output["status"], "reported");
        assert_eq!(output["observing"], true);
        assert_eq!(output["present"], true);
        assert_eq!(output["focus"]["application"], "Xcode");
        // The unbroken hour, not the three-hour span it sits inside.
        assert_eq!(output["focus"]["continuous_human"], "1h 0m");
        assert_eq!(output["since_last_break_human"], "1h 0m");
        assert_eq!(output["meal_log_empty"], false);
        let intake = output["last_intake"].as_array().unwrap();
        assert_eq!(intake[0]["kind"], "meal");
        assert_eq!(intake[0]["meal"], "lunch");
        assert_eq!(intake[0]["since_human"], "13h 0m");
        // The caveat that stops "he was in the editor" reading as "on auth.rs".
        assert!(
            output["detail_caveat"]
                .as_str()
                .unwrap()
                .contains("application")
        );
    }

    /// The distinction the whole meal design turns on.
    #[test]
    fn an_empty_log_is_reported_as_a_fact_about_the_record() {
        let now = now_unix_ms();
        let context = care_context(
            "empty-log",
            now,
            vec![span("Xcode", now - 3 * HOUR, now - 5_000, 2 * HOUR)],
            vec![],
            vec![],
        );
        let output = care_status(&context, &json!({}), now).unwrap();
        assert_eq!(output["meal_log_empty"], true);
        assert!(output["last_intake"].as_array().unwrap().is_empty());
        let caveat = output["log_caveat"].as_str().unwrap();
        assert!(caveat.contains("Eevee's record"));
        assert!(caveat.contains("never about whether the owner has eaten"));
    }

    /// A context with nowhere to look refuses rather than reporting an empty
    /// day, which would be a claim about the owner instead of about Eevee.
    #[test]
    fn a_context_with_no_care_record_refuses_rather_than_reporting_nothing() {
        let now = now_unix_ms();
        let root = temp_root("no-record");
        std::fs::create_dir_all(&root).unwrap();
        let (mut context, _) = recording_context(root);
        context.care = None;
        let error = care_status(&context, &json!({}), now).unwrap_err();
        assert_eq!(error.code, "care_record_unavailable");
        let error = care_nudge(&context, &json!({}), now, None).unwrap_err();
        assert_eq!(error.code, "care_record_unavailable");
    }

    // -----------------------------------------------------------------------
    // Logging
    // -----------------------------------------------------------------------

    #[test]
    fn a_meal_is_logged_with_its_label_and_a_retry_is_not_a_second_meal() {
        let now = now_unix_ms();
        let context = care_context("log", now, vec![], vec![], vec![]);
        let invocation = crate::machine_access::testing::probe_invocation(
            "eevee.care.log_intake",
            json!({"kind": "meal", "meal": "lunch", "at_unix_ms": now - 4 * HOUR}),
        );

        let first = log_intake(&context, &invocation, now).unwrap();
        assert_eq!(first["status"], "logged");
        assert_eq!(first["meal"], "lunch");
        assert_eq!(first["at_unix_ms"], now - 4 * HOUR);
        assert_eq!(first["already_logged"], false);

        let second = log_intake(&context, &invocation, now).unwrap();
        assert_eq!(
            second["already_logged"], true,
            "one call retried is one lunch"
        );
    }

    #[test]
    fn a_second_serving_reports_how_long_it_had_been() {
        let now = now_unix_ms();
        let context = care_context(
            "servings",
            now,
            vec![],
            vec![],
            vec![IntakeEntry {
                kind: IntakeKind::Caffeine,
                meal: None,
                at_unix_ms: now - 3 * HOUR,
                servings: 1,
                stated_at_unix_ms: now - 3 * HOUR,
            }],
        );
        let invocation = crate::machine_access::testing::probe_invocation(
            "eevee.care.log_intake",
            json!({"kind": "caffeine", "servings": 2}),
        );
        let output = log_intake(&context, &invocation, now).unwrap();
        assert_eq!(output["servings"], 2);
        assert_eq!(output["since_previous_human"], "3h 0m");
    }

    /// Nonsense is rejected with a reason rather than filed somewhere it will
    /// quietly poison a figure.
    #[test]
    fn impossible_entries_are_rejected_rather_than_recorded() {
        let now = now_unix_ms();
        let context = care_context("reject", now, vec![], vec![], vec![]);
        for (arguments, why) in [
            (
                json!({"kind": "caffeine", "meal": "lunch"}),
                "a labelled drink",
            ),
            (
                json!({"kind": "meal", "at_unix_ms": now + 6 * HOUR}),
                "tomorrow's lunch",
            ),
            (
                json!({"kind": "meal", "at_unix_ms": 0}),
                "a seconds-versus-milliseconds mix-up",
            ),
        ] {
            let invocation = crate::machine_access::testing::probe_invocation(
                "eevee.care.log_intake",
                arguments,
            );
            let error = log_intake(&context, &invocation, now).unwrap_err();
            assert_eq!(error.code, "care_input_rejected", "{why}");
        }
    }

    // -----------------------------------------------------------------------
    // The nudge, through the executor
    // -----------------------------------------------------------------------

    /// The whole thing end to end: the figure, the claim, and the refusal that
    /// follows it.
    #[test]
    fn a_released_nudge_carries_its_figure_and_is_never_released_twice() {
        let now = at_local_hour(14);
        let context = care_context(
            "nudge",
            now,
            vec![span("Xcode", now - 20 * MINUTE, now - 5_000, 18 * MINUTE)],
            vec![],
            vec![meal(now - 13 * HOUR, MealLabel::Lunch)],
        );

        let first = care_nudge(&context, &json!({}), now, None).unwrap();
        assert_eq!(first["status"], "evaluated");
        assert_eq!(first["quiet_phase"], "off");
        assert_eq!(first["speak"], true, "{first}");
        assert_eq!(first["nudge"]["kind"], "meal_gap");
        assert_eq!(first["nudge"]["meal"], "lunch");
        assert_eq!(first["nudge"]["measurement"]["value"], 13);
        assert_eq!(first["nudge"]["measurement"]["unit"], "hours");
        let sentence = first["nudge"]["sentence"].as_str().unwrap();
        assert_eq!(sentence, "13 hours since you last ate. That was lunch.");
        // The spoken forms are what makes "thirteen hours" count as having said
        // the figure; without them the validator would reject every natural
        // reading of this very sentence.
        assert!(
            first["nudge"]["measurement"]["spoken_forms"]
                .as_array()
                .unwrap()
                .iter()
                .any(|form| form == "thirteen")
        );
        assert!(first["speech_contract"].as_str().unwrap().contains("once"));

        // The claim landed, so the same fact cannot come round again.
        let second = care_nudge(&context, &json!({}), now, None).unwrap();
        assert_eq!(second["speak"], false);
        assert_eq!(second["withheld_reason"], "already_stated");
        assert!(second["nudge"].is_null());

        // Nor an hour later, when the gap is an hour longer and the sampler is
        // still live. The care record is carried across deliberately — it is
        // the thing that remembers, and rebuilding it would test nothing.
        let later = now + HOUR;
        let ongoing = MachineAccessContext {
            activity: Some(Arc::new(MemoryActivityHistory::seeded(
                vec![span(
                    "Xcode",
                    later - 20 * MINUTE,
                    later - 5_000,
                    18 * MINUTE,
                )],
                vec![],
            ))),
            care: context.care.clone(),
            ..context
        };
        let third = care_nudge(&ongoing, &json!({}), later, None).unwrap();
        assert_eq!(
            third["withheld_reason"], "already_stated",
            "an hour on, the gap is longer and the answer is the same: {third}"
        );
    }

    /// The absolute rule, driven through the real executor rather than only
    /// through the policy: at four in the morning an overdue nudge is refused,
    /// nothing is claimed, and the identical context an hour past noon speaks.
    ///
    /// The pair is the point. Refusing proves the window is enforced; the
    /// daytime half proves the refusal was the hour and not some other reason
    /// quietly suppressing everything.
    #[test]
    fn inside_the_window_the_executor_refuses_and_claims_nothing() {
        let night = at_local_hour(4);
        let context = care_context(
            "quiet",
            night,
            vec![span(
                "Xcode",
                night - 20 * MINUTE,
                night - 5_000,
                18 * MINUTE,
            )],
            vec![],
            vec![meal(night - 20 * HOUR, MealLabel::Lunch)],
        );
        let care = context.care.clone().unwrap();

        let output = care_nudge(&context, &json!({}), night, None).unwrap();
        assert_eq!(output["speak"], false, "{output}");
        assert_eq!(output["withheld_reason"], "quiet_window");
        assert_eq!(output["quiet_phase"], "silent");
        assert!(
            care.stated_occasions().unwrap().is_empty(),
            "a refused nudge must not burn the occasion it refused to state"
        );
        assert_eq!(care.last_nudge_at().unwrap(), None);

        let day = at_local_hour(13);
        let daylight = care_context(
            "quiet-day",
            day,
            vec![span("Xcode", day - 20 * MINUTE, day - 5_000, 18 * MINUTE)],
            vec![],
            vec![meal(day - 20 * HOUR, MealLabel::Lunch)],
        );
        let output = care_nudge(&daylight, &json!({}), day, None).unwrap();
        assert_eq!(
            output["speak"], true,
            "the same facts an hour past noon: it was the hour that refused, {output}"
        );
    }

    /// Every hour of the window refuses, not merely the one somebody picked.
    #[test]
    fn no_hour_of_the_night_gets_through_the_executor() {
        for hour in QUIET_START_HOUR..QUIET_END_HOUR {
            let now = at_local_hour(hour);
            let context = care_context(
                &format!("night-{hour}"),
                now,
                vec![span("Xcode", now - 20 * MINUTE, now - 5_000, 18 * MINUTE)],
                vec![],
                vec![meal(now - 20 * HOUR, MealLabel::Lunch)],
            );
            let output = care_nudge(&context, &json!({}), now, None).unwrap();
            assert_eq!(
                output["withheld_reason"], "quiet_window",
                "{hour}:00 let something through: {output}"
            );
        }
    }

    /// The hold, which is the half that cannot be read off the clock. Without a
    /// record that the owner has come back, nothing is said — and nothing is
    /// claimed either, so it is still there when he does.
    #[test]
    fn an_unresolved_morning_hold_withholds_without_spending_the_occasion() {
        let now = at_local_hour(9);
        let root = temp_root("hold");
        std::fs::create_dir_all(&root).unwrap();
        let (mut context, _) = recording_context(root);
        context.activity = Some(Arc::new(MemoryActivityHistory::seeded(
            vec![span("Xcode", now - 20 * MINUTE, now - 5_000, 18 * MINUTE)],
            vec![],
        )));
        // Never engaged: the fail-closed case.
        let care = Arc::new(MemoryCareLog::seeded(vec![meal(
            now - 13 * HOUR,
            MealLabel::Lunch,
        )]));
        context.care = Some(care.clone());

        let output = care_nudge(&context, &json!({}), now, None).unwrap();
        assert_eq!(output["speak"], false, "{output}");
        assert_eq!(output["withheld_reason"], "owner_has_not_shown_up");
        assert_eq!(output["quiet_phase"], "holding");
        assert!(care.stated_occasions().unwrap().is_empty());

        // A question asked at 2am *that same night* is before the window
        // released, so it is not him showing up — the same rule
        // `quietPeriodEnd` applies in the interface. Anchored to the test's
        // `now` rather than to the real clock, or on a run that happens to
        // start before dawn it would name the following night's 2am.
        care.record_owner_engagement(local_hour_boundary(now, 2).unwrap())
            .unwrap();
        let output = care_nudge(&context, &json!({}), now, None).unwrap();
        assert_eq!(output["withheld_reason"], "owner_has_not_shown_up");

        // He opens the app. The same fact is now sayable.
        care.record_owner_engagement(now - MINUTE).unwrap();
        let output = care_nudge(&context, &json!({}), now, None).unwrap();
        assert_eq!(output["speak"], true, "{output}");
    }

    /// Nobody is spoken to when nobody is there.
    #[test]
    fn an_absent_owner_is_not_nudged() {
        let now = at_local_hour(15);
        let context = care_context(
            "away",
            now,
            vec![span("Xcode", now - 3 * HOUR, now - 5_000, HOUR)],
            vec![ActivityAbsenceSpan {
                started_at_unix_ms: now - 30 * MINUTE,
                ended_at_unix_ms: None,
            }],
            vec![meal(now - 13 * HOUR, MealLabel::Lunch)],
        );
        let output = care_nudge(&context, &json!({}), now, None).unwrap();
        assert_eq!(output["speak"], false);
        assert_eq!(output["withheld_reason"], "owner_away");
    }

    /// A sampler that stopped is not an owner who has been concentrating, and
    /// the two silences are told apart.
    #[test]
    fn a_dead_sampler_withholds_for_its_own_reason() {
        let now = at_local_hour(15);
        let context = care_context(
            "stale",
            now,
            vec![span("Xcode", now - 3 * HOUR, now - 2 * HOUR, HOUR)],
            vec![],
            vec![meal(now - 13 * HOUR, MealLabel::Lunch)],
        );
        let output = care_nudge(&context, &json!({}), now, None).unwrap();
        assert_eq!(output["withheld_reason"], "not_observing");
    }

    #[test]
    fn the_ambient_check_is_recorded_as_heartbeat_not_as_history() {
        // The owner trail reads a bounded window — thirty entries times an
        // oversample of six — and classifies anything not on its ambient list
        // as Consequential. A once-a-minute tick recorded under the real
        // `eevee.care.nudge` id fills all 180 slots in about three hours, so
        // the machine half of the trail becomes one collapsed line saying
        // "nudge x180" and every file Eevee read and every command she ran
        // falls out of the window entirely.
        assert!(eevee_db::trail::is_ambient_tool(
            AMBIENT_NUDGE_CHECK_TOOL_ID
        ));
        // And it is NOT the id of the tool he can ask for, which the trail
        // should go on treating as something he did.
        assert_ne!(
            AMBIENT_NUDGE_CHECK_TOOL_ID,
            ExecutorBackedTool::CareNudge.tool_id()
        );
        assert!(!eevee_db::trail::is_ambient_tool(
            ExecutorBackedTool::CareNudge.tool_id()
        ));
    }
}
