//! Durable store for the two things the self-care layer cannot recompute: what
//! the owner said he consumed, and what Eevee has already said to him about it.
//!
//! # Why both halves have to survive a restart
//!
//! The intake log is obvious — nothing on a Mac can sense a meal, so if the row
//! is lost the fact is lost, and "thirteen hours since you last ate" silently
//! becomes "nothing logged as eaten", which is a different sentence about a
//! different subject.
//!
//! The nudge record is the half that is easy to get wrong. The policy's central
//! promise is that a fact is stated *once* and then never again, and the app
//! restarts for entirely ordinary reasons — a crash, an update, a reboot. An
//! in-memory "already said" set turns every one of those into Eevee raising
//! the same thirteen-hour meal gap a second time, which is precisely the
//! nagging that makes the feature get switched off. So the claim is written
//! before the nudge is handed over, synchronously, not batched and not flushed
//! at shutdown: a process that crashes does not run a shutdown hook.
//!
//! # Shaped like the activity store, not like the audit log
//!
//! [`crate::machine_access_log`] writes through a thread behind a channel
//! because it must never block or fail the tool it describes. Nothing here has
//! that property: the reader always needs the row the writer just wrote — a
//! nudge claim is read back in the same call that made it — and a channel would
//! buy exactly the race this store exists to prevent. Connection-per-operation,
//! same file, same migrations, like [`crate::screen_activity`].
//!
//! # Claiming, and why it is an insert rather than a check
//!
//! [`CareStore::claim_nudge`] is `INSERT OR IGNORE` and reports whether the row
//! was new. The once-only rule is therefore enforced by a primary key rather
//! than by a read-then-write, so two evaluations racing on the same occasion
//! cannot both conclude they are first.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use eevee_runtime::self_care::{IntakeEntry, IntakeKind, MealLabel, Measurement, Nudge};
use rusqlite::{Connection, OptionalExtension, params};

use crate::audit::run_migrations;
use crate::database_error;

/// Same short wait as the activity store, for the same reason: the sampler and
/// the tools routinely want this file at once and both are sub-millisecond, so
/// waiting turns a collision into a pause instead of a lost row.
const CARE_BUSY_TIMEOUT_MS: u32 = 2_000;

/// How long a stated occasion is remembered.
///
/// "Never again" is the rule, and a year comfortably outlives every occasion
/// key this policy generates: each one embeds the instant of the fact behind
/// it, so a key older than this describes a meal, a focus run or a day that no
/// longer exists to be re-derived. The prune exists only so a machine running
/// for a decade does not accumulate a table nobody reads.
pub const CARE_NUDGE_RETENTION_MS: i64 = 400 * 24 * 60 * 60 * 1_000;

/// Bound on rows one query returns. Generous against a week of ordinary use;
/// present so that one call cannot be made to read a whole table.
const CARE_QUERY_MAX_ROWS: u32 = 5_000;

/// Longest entry identity accepted. These arrive as tool idempotency keys.
const CARE_MAX_ENTRY_ID_CHARS: usize = 160;
/// Longest occasion key accepted. Built by the policy from a kind and an
/// instant, so this is generous by an order of magnitude.
const CARE_MAX_OCCASION_CHARS: usize = 200;

/// Read and write side of the care record.
#[derive(Debug)]
pub struct CareStore {
    path: PathBuf,
}

impl CareStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn connect(&self) -> Result<Connection, String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut connection = Connection::open(&self.path).map_err(database_error)?;
        connection
            .busy_timeout(std::time::Duration::from_millis(
                CARE_BUSY_TIMEOUT_MS.into(),
            ))
            .map_err(database_error)?;
        run_migrations(&mut connection)?;
        Ok(connection)
    }

    /// Write down something the owner said he consumed.
    ///
    /// `entry_id` is the invocation's idempotency key, and it is the primary
    /// key here. That is what makes a retried tool call land on the row the
    /// first attempt wrote instead of beside it — and the counts are the whole
    /// point of this table, so one retry turning into a second coffee would
    /// corrupt every figure derived from it.
    ///
    /// Returns `false` when the row already existed, which the executor reports
    /// as `already_logged` rather than hiding.
    pub fn log_intake(&self, entry_id: &str, entry: &IntakeEntry) -> Result<bool, String> {
        let entry_id = bounded(entry_id, CARE_MAX_ENTRY_ID_CHARS, "intake entry id")?;
        let connection = self.connect()?;
        let changed = connection
            .execute(
                "INSERT OR IGNORE INTO care_intake
                     (entry_id, kind, meal, at_unix_ms, servings, stated_at_unix_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    entry_id,
                    entry.kind.as_str(),
                    entry.meal.map(MealLabel::label),
                    entry.at_unix_ms,
                    entry.servings,
                    entry.stated_at_unix_ms,
                ],
            )
            .map_err(database_error)?;
        Ok(changed > 0)
    }

    /// The most recent entry of each kind, however long ago.
    ///
    /// Deliberately unbounded in time, because "thirteen hours since you last
    /// ate" is exactly the question a windowed query gets wrong: the answer
    /// lies outside any window short enough to be worth reading.
    pub fn latest_intake(&self) -> Result<Vec<IntakeEntry>, String> {
        let connection = self.connect()?;
        let mut entries = Vec::new();
        for kind in IntakeKind::ALL {
            let entry = connection
                .query_row(
                    "SELECT kind, meal, at_unix_ms, servings, stated_at_unix_ms
                     FROM care_intake WHERE kind = ?1
                     ORDER BY at_unix_ms DESC LIMIT 1",
                    params![kind.as_str()],
                    intake_from_row,
                )
                .optional()
                .map_err(database_error)?;
            entries.extend(entry.flatten());
        }
        Ok(entries)
    }

    /// Everything logged at or after `from_unix_ms`, oldest first.
    pub fn intake_since(&self, from_unix_ms: i64) -> Result<Vec<IntakeEntry>, String> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare(
                "SELECT kind, meal, at_unix_ms, servings, stated_at_unix_ms
                 FROM care_intake WHERE at_unix_ms >= ?1
                 ORDER BY at_unix_ms ASC LIMIT ?2",
            )
            .map_err(database_error)?;
        let rows = statement
            .query_map(params![from_unix_ms, CARE_QUERY_MAX_ROWS], intake_from_row)
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        Ok(rows.into_iter().flatten().collect())
    }

    /// When the previous entry of this kind was, before `at_unix_ms`.
    ///
    /// Only used to tell him how long it had been — "four hours since the last
    /// one" — which is a figure he can check against his own memory, and so the
    /// cheapest possible confirmation that the log is right.
    pub fn previous_intake_at(
        &self,
        kind: IntakeKind,
        before_unix_ms: i64,
    ) -> Result<Option<i64>, String> {
        let connection = self.connect()?;
        connection
            .query_row(
                "SELECT MAX(at_unix_ms) FROM care_intake
                 WHERE kind = ?1 AND at_unix_ms < ?2",
                params![kind.as_str(), before_unix_ms],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(database_error)
    }

    /// Every occasion Eevee has already spoken about.
    ///
    /// The whole set rather than a windowed slice, because the rule is "never
    /// again" and a window would quietly turn it into "not for a while". Bounded
    /// instead by [`Self::prune_nudges`], which drops keys whose underlying fact
    /// can no longer be re-derived.
    pub fn stated_occasions(&self) -> Result<BTreeSet<String>, String> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare("SELECT occasion FROM care_nudge ORDER BY stated_at_unix_ms DESC LIMIT ?1")
            .map_err(database_error)?;
        let rows = statement
            .query_map(params![CARE_QUERY_MAX_ROWS], |row| row.get::<_, String>(0))
            .map_err(database_error)?
            .collect::<Result<BTreeSet<_>, _>>()
            .map_err(database_error)?;
        Ok(rows)
    }

    /// When Eevee last said one of these out loud, whatever it was about.
    pub fn last_nudge_at(&self) -> Result<Option<i64>, String> {
        let connection = self.connect()?;
        connection
            .query_row("SELECT MAX(stated_at_unix_ms) FROM care_nudge", [], |row| {
                row.get::<_, Option<i64>>(0)
            })
            .optional()
            .map(Option::flatten)
            .map_err(database_error)
    }

    /// Take an occasion, if nobody has taken it already.
    ///
    /// `true` means this caller owns it and may speak. `false` means it was
    /// already claimed and must be dropped — including when the earlier claim
    /// belongs to a process that has since died, which is the case an in-memory
    /// set gets wrong.
    ///
    /// The claim is written *before* the nudge is handed over, and that
    /// asymmetry is deliberate. Speech can fail after the decision to speak, so
    /// the two possible errors are "said zero times" and "said twice"; for a
    /// self-care nudge the first is a shrug and the second is the reason the
    /// owner turns the feature off. (The overnight summary in
    /// `quietHours.ts` makes the opposite trade with a peek/commit handshake,
    /// because there losing the record is the serious failure.)
    pub fn claim_nudge(&self, nudge: &Nudge, stated_at_unix_ms: i64) -> Result<bool, String> {
        let occasion = bounded(nudge.occasion(), CARE_MAX_OCCASION_CHARS, "nudge occasion")?;
        let measurement: Measurement = nudge.measurement();
        let connection = self.connect()?;
        let changed = connection
            .execute(
                "INSERT OR IGNORE INTO care_nudge
                     (occasion, kind, stated_at_unix_ms, measurement_value,
                      measurement_unit, sentence)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    occasion,
                    nudge.kind().as_str(),
                    stated_at_unix_ms,
                    measurement.value(),
                    measurement.unit().as_str(),
                    nudge.sentence(),
                ],
            )
            .map_err(database_error)?;
        Ok(changed > 0)
    }

    /// Drop claims whose underlying fact can no longer exist. See
    /// [`CARE_NUDGE_RETENTION_MS`].
    pub fn prune_nudges(&self, now_unix_ms: i64) -> Result<usize, String> {
        let connection = self.connect()?;
        connection
            .execute(
                "DELETE FROM care_nudge WHERE stated_at_unix_ms < ?1",
                params![now_unix_ms.saturating_sub(CARE_NUDGE_RETENTION_MS)],
            )
            .map_err(database_error)
    }

    /// Stamp the last time the owner deliberately came to Eevee.
    ///
    /// This is the durable half of `quietHoursGate.markOpened`, and it is what
    /// lets the Rust policy resolve the morning hold at all. Presence is
    /// deliberately not written here: a machine left running in an empty room
    /// registers as present all night, and the hold is a consent fact.
    ///
    /// Monotonic, so an out-of-order or replayed call cannot walk the stamp
    /// backwards and re-impose a hold the owner has already cleared.
    pub fn record_owner_engagement(&self, at_unix_ms: i64) -> Result<(), String> {
        let connection = self.connect()?;
        connection
            .execute(
                "INSERT INTO care_engagement (singleton_id, last_engaged_at_unix_ms)
                 VALUES (1, ?1)
                 ON CONFLICT(singleton_id) DO UPDATE SET
                     last_engaged_at_unix_ms = MAX(last_engaged_at_unix_ms, excluded.last_engaged_at_unix_ms)",
                params![at_unix_ms],
            )
            .map(|_| ())
            .map_err(database_error)
    }

    pub fn owner_engaged_at(&self) -> Result<Option<i64>, String> {
        let connection = self.connect()?;
        connection
            .query_row(
                "SELECT last_engaged_at_unix_ms FROM care_engagement WHERE singleton_id = 1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(database_error)
    }
}

/// A row whose vocabulary no longer parses is dropped rather than coerced.
///
/// `None` rather than an error, and rather than a default: the kinds decide
/// what a count means, so a row that arrived under a vocabulary this build does
/// not recognise must not be counted as caffeine because caffeine sorts first.
/// Losing a row understates a figure; guessing one invents it.
fn intake_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<IntakeEntry>> {
    let kind: String = row.get(0)?;
    let meal: Option<String> = row.get(1)?;
    let Some(kind) = IntakeKind::parse(&kind) else {
        return Ok(None);
    };
    Ok(Some(IntakeEntry {
        kind,
        meal: meal.as_deref().and_then(MealLabel::parse),
        at_unix_ms: row.get(2)?,
        servings: row.get::<_, i64>(3)?.clamp(0, i64::from(u32::MAX)) as u32,
        stated_at_unix_ms: row.get(4)?,
    }))
}

/// Reject rather than truncate. These are identities: a truncated entry id
/// collides with a different call, and a truncated occasion key collides with a
/// different fact — which would silently suppress a nudge that was never said.
fn bounded(value: &str, maximum: usize, what: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("A care record needs a {what}."));
    }
    if trimmed.chars().count() > maximum {
        return Err(format!(
            "A {what} runs to {maximum} characters at most; this one is {}.",
            trimmed.chars().count()
        ));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_runtime::screen_activity::{ActivityDetailLevel, ActivitySessionSpan};
    use eevee_runtime::self_care::{
        CARE_BREAK_THRESHOLD_MS, CARE_SLEEP_GAP_MS, CareSignalInput, NudgeDecision, NudgeInput,
        NudgeReference, NudgeThresholds, QuietPhase, decide_nudge, derive_care_signals,
    };

    const HOUR: i64 = 3_600_000;

    fn temp_db(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "eevee-care-test-{}-{}.sqlite3",
            std::process::id(),
            tag
        ))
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

    fn caffeine(at_unix_ms: i64) -> IntakeEntry {
        IntakeEntry {
            kind: IntakeKind::Caffeine,
            meal: None,
            at_unix_ms,
            servings: 1,
            stated_at_unix_ms: at_unix_ms,
        }
    }

    /// A live record with one open span, so the policy sees an observed,
    /// present owner.
    fn open_span(now: i64) -> Vec<ActivitySessionSpan> {
        vec![ActivitySessionSpan {
            application: "Xcode".into(),
            bundle_id: Some("com.apple.dt.Xcode".into()),
            detail_level: ActivityDetailLevel::Application,
            started_at_unix_ms: now - 20 * 60_000,
            ended_at_unix_ms: now - 5_000,
            active_ms: 18 * 60_000,
            sample_count: 80,
            closed: false,
        }]
    }

    /// The point of persisting the log at all: a meal survives the process that
    /// recorded it, and the gap is measured from when he ate rather than from
    /// when he mentioned it.
    #[test]
    fn a_logged_meal_outlives_the_process_that_heard_about_it() {
        let path = temp_db("meal");
        let _ = std::fs::remove_file(&path);
        let now = 1_700_000_000_000;

        let store = CareStore::new(&path);
        let lunch = IntakeEntry {
            at_unix_ms: now - 13 * HOUR,
            // Mentioned an hour ago, eaten thirteen hours ago. The two must not
            // collapse into one number.
            stated_at_unix_ms: now - HOUR,
            ..meal(now - 13 * HOUR, MealLabel::Lunch)
        };
        assert!(store.log_intake("call-1", &lunch).unwrap());

        let reopened = CareStore::new(&path);
        let latest = reopened.latest_intake().unwrap();
        assert_eq!(latest.len(), 1);
        assert_eq!(latest[0].at_unix_ms, now - 13 * HOUR);
        assert_eq!(latest[0].stated_at_unix_ms, now - HOUR);
        assert_eq!(latest[0].meal, Some(MealLabel::Lunch));
        let _ = std::fs::remove_file(&path);
    }

    /// A retried tool call is one coffee, not two. The counts are the whole
    /// point of this table, so a duplicate would corrupt every figure from it.
    #[test]
    fn a_retried_log_is_the_same_entry_rather_than_a_second_one() {
        let path = temp_db("idempotent");
        let _ = std::fs::remove_file(&path);
        let store = CareStore::new(&path);
        let now = 1_700_000_000_000;

        assert!(store.log_intake("call-7", &caffeine(now)).unwrap());
        assert!(
            !store.log_intake("call-7", &caffeine(now)).unwrap(),
            "the second attempt must report that it changed nothing"
        );
        // A genuinely different call is a genuinely different coffee.
        assert!(store.log_intake("call-8", &caffeine(now + HOUR)).unwrap());

        assert_eq!(store.intake_since(now - HOUR).unwrap().len(), 2);
        assert_eq!(
            store
                .previous_intake_at(IntakeKind::Caffeine, now + HOUR)
                .unwrap(),
            Some(now)
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn counting_starts_at_the_reference_and_ignores_what_came_before_it() {
        let path = temp_db("counts");
        let _ = std::fs::remove_file(&path);
        let store = CareStore::new(&path);
        let noon = 1_700_000_000_000;

        for (index, offset) in [-HOUR, 0, HOUR, 2 * HOUR].into_iter().enumerate() {
            store
                .log_intake(&format!("call-{index}"), &caffeine(noon + offset))
                .unwrap();
        }
        assert_eq!(store.intake_since(noon).unwrap().len(), 3);
        assert_eq!(store.intake_since(noon - 2 * HOUR).unwrap().len(), 4);
        let _ = std::fs::remove_file(&path);
    }

    /// The rule the whole feature stands on, tested across the failure it is
    /// actually exposed to: the process dying and coming back.
    #[test]
    fn a_claimed_occasion_stays_claimed_across_a_restart() {
        let path = temp_db("claim");
        let _ = std::fs::remove_file(&path);
        let now = 1_700_000_000_000;

        let store = CareStore::new(&path);
        store
            .log_intake("call-1", &meal(now - 13 * HOUR, MealLabel::Lunch))
            .unwrap();

        let sessions = open_span(now);
        let signals = derive_care_signals(&CareSignalInput {
            now_unix_ms: now,
            window_from_unix_ms: now - 24 * HOUR,
            sessions: &sessions,
            absences: &[],
            latest_intake: &store.latest_intake().unwrap(),
            counted_intake: &store.intake_since(now - 5 * HOUR).unwrap(),
            count_since_unix_ms: now - 5 * HOUR,
            break_threshold_ms: CARE_BREAK_THRESHOLD_MS,
            sleep_gap_ms: CARE_SLEEP_GAP_MS,
            accessibility_granted: false,
        });
        let stated = store.stated_occasions().unwrap();
        let NudgeDecision::Speak(nudge) = decide_nudge(&NudgeInput {
            signals: &signals,
            quiet: QuietPhase::Off,
            already_stated: &stated,
            last_nudge_at_unix_ms: store.last_nudge_at().unwrap(),
            reference: NudgeReference::Noon,
            thresholds: NudgeThresholds::default(),
            // No calendar in a database test. `None` is "nothing known about
            // his diary", which is the state every one of these cases was
            // written against.
            next_event_in_ms: None,
        }) else {
            panic!("a thirteen-hour gap is due");
        };
        assert!(store.claim_nudge(&nudge, now).unwrap());
        assert!(
            !store.claim_nudge(&nudge, now).unwrap(),
            "claiming twice in one process must not succeed twice"
        );

        // A different process, the same night.
        let restarted = CareStore::new(&path);
        assert!(
            restarted
                .stated_occasions()
                .unwrap()
                .contains(nudge.occasion())
        );
        assert_eq!(restarted.last_nudge_at().unwrap(), Some(now));
        assert!(
            !restarted.claim_nudge(&nudge, now + HOUR).unwrap(),
            "a restart must not turn 'said once' back into 'not said yet'"
        );

        // And the policy itself now refuses, which is the behaviour the claim
        // exists to produce.
        let later = now + HOUR;
        let sessions = open_span(later);
        let signals = derive_care_signals(&CareSignalInput {
            now_unix_ms: later,
            window_from_unix_ms: later - 24 * HOUR,
            sessions: &sessions,
            absences: &[],
            latest_intake: &restarted.latest_intake().unwrap(),
            counted_intake: &restarted.intake_since(now - 5 * HOUR).unwrap(),
            count_since_unix_ms: now - 5 * HOUR,
            break_threshold_ms: CARE_BREAK_THRESHOLD_MS,
            sleep_gap_ms: CARE_SLEEP_GAP_MS,
            accessibility_granted: false,
        });
        assert_eq!(
            decide_nudge(&NudgeInput {
                signals: &signals,
                quiet: QuietPhase::Off,
                already_stated: &restarted.stated_occasions().unwrap(),
                last_nudge_at_unix_ms: None,
                reference: NudgeReference::Noon,
                thresholds: NudgeThresholds::default(),
                next_event_in_ms: None,
            }),
            NudgeDecision::Withheld(eevee_runtime::self_care::NudgeWithheld::AlreadyStated)
        );
        let _ = std::fs::remove_file(&path);
    }

    /// The hold must not be walked backwards by a stale or replayed stamp.
    #[test]
    fn the_engagement_stamp_only_moves_forwards() {
        let path = temp_db("engagement");
        let _ = std::fs::remove_file(&path);
        let store = CareStore::new(&path);
        let now = 1_700_000_000_000;

        assert_eq!(store.owner_engaged_at().unwrap(), None);
        store.record_owner_engagement(now).unwrap();
        assert_eq!(store.owner_engaged_at().unwrap(), Some(now));
        store.record_owner_engagement(now - 6 * HOUR).unwrap();
        assert_eq!(
            store.owner_engaged_at().unwrap(),
            Some(now),
            "a replayed 2am stamp must not re-impose a hold he has cleared"
        );
        store.record_owner_engagement(now + HOUR).unwrap();
        assert_eq!(store.owner_engaged_at().unwrap(), Some(now + HOUR));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn identities_are_rejected_rather_than_truncated() {
        let path = temp_db("bounds");
        let _ = std::fs::remove_file(&path);
        let store = CareStore::new(&path);
        let entry = caffeine(1_700_000_000_000);
        assert!(store.log_intake("   ", &entry).is_err());
        assert!(store.log_intake(&"k".repeat(500), &entry).is_err());
        assert!(store.log_intake("fine", &entry).is_ok());
        let _ = std::fs::remove_file(&path);
    }

    /// A row written under a vocabulary this build does not know is dropped,
    /// never counted as the kind that happens to sort first.
    #[test]
    fn an_unreadable_kind_is_dropped_rather_than_guessed() {
        let path = temp_db("vocabulary");
        let _ = std::fs::remove_file(&path);
        let store = CareStore::new(&path);
        let now = 1_700_000_000_000;
        store.log_intake("known", &caffeine(now)).unwrap();

        let connection = store.connect().unwrap();
        connection
            .execute(
                "INSERT INTO care_intake
                     (entry_id, kind, meal, at_unix_ms, servings, stated_at_unix_ms)
                 VALUES ('future', 'electrolytes', NULL, ?1, 1, ?1)",
                params![now + 1],
            )
            .unwrap();
        drop(connection);

        let since = store.intake_since(now - HOUR).unwrap();
        assert_eq!(
            since.len(),
            1,
            "the unknown kind is not counted as caffeine"
        );
        assert_eq!(since[0].kind, IntakeKind::Caffeine);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn pruning_drops_only_claims_whose_fact_can_no_longer_exist() {
        let path = temp_db("prune");
        let _ = std::fs::remove_file(&path);
        let store = CareStore::new(&path);
        let now = 1_700_000_000_000;
        store
            .log_intake("call-1", &meal(now - 13 * HOUR, MealLabel::Lunch))
            .unwrap();
        let sessions = open_span(now);
        let signals = derive_care_signals(&CareSignalInput {
            now_unix_ms: now,
            window_from_unix_ms: now - 24 * HOUR,
            sessions: &sessions,
            absences: &[],
            latest_intake: &store.latest_intake().unwrap(),
            counted_intake: &[],
            count_since_unix_ms: now - 5 * HOUR,
            break_threshold_ms: CARE_BREAK_THRESHOLD_MS,
            sleep_gap_ms: CARE_SLEEP_GAP_MS,
            accessibility_granted: false,
        });
        let NudgeDecision::Speak(nudge) = decide_nudge(&NudgeInput {
            signals: &signals,
            quiet: QuietPhase::Off,
            already_stated: &BTreeSet::new(),
            last_nudge_at_unix_ms: None,
            reference: NudgeReference::Noon,
            thresholds: NudgeThresholds::default(),
            // No calendar in a database test. `None` is "nothing known about
            // his diary", which is the state every one of these cases was
            // written against.
            next_event_in_ms: None,
        }) else {
            panic!("due");
        };
        store.claim_nudge(&nudge, now).unwrap();

        assert_eq!(
            store
                .prune_nudges(now + CARE_NUDGE_RETENTION_MS / 2)
                .unwrap(),
            0
        );
        assert_eq!(store.stated_occasions().unwrap().len(), 1);
        assert_eq!(
            store
                .prune_nudges(now + CARE_NUDGE_RETENTION_MS + 1)
                .unwrap(),
            1
        );
        assert!(store.stated_occasions().unwrap().is_empty());
        let _ = std::fs::remove_file(&path);
    }
}
