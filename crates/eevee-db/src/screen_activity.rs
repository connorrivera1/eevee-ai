//! Durable store for spans of attention: which application was in front, from
//! when to when, and how much of that the owner was actually there for.
//!
//! # Why this is not shaped like the audit log
//!
//! [`crate::machine_access_log`] writes through a thread behind a channel
//! because its one hard property is that it must never block or fail the tool
//! it is describing. Nothing here has that property to protect. The only writer
//! is a sampler on a fifteen-second timer with nothing to hold up, and the
//! readers are tools that need the row the sampler just wrote — so a channel
//! would buy a race and pay for it with a thread. This is a
//! connection-per-operation store like [`crate::SqliteRuntimeStore`], in the
//! same file, under the same migrations.
//!
//! # Why spans are keyed by when they began
//!
//! Spans do not overlap, so `started_at_unix_ms` identifies one. Making it the
//! primary key means the tracker in
//! `eevee_runtime::screen_activity` — which is pure, and holds no row ids —
//! can extend what it opened without a round trip, and it means a sampler that
//! is restarted and re-observes the same absence upserts the row it already
//! wrote rather than writing a second one that disagrees with it.
//!
//! # What is in here and what never will be
//!
//! Application names, bundle identifiers, timestamps and counts. Never a window
//! title unless an Accessibility grant makes one available — and never, under
//! any grant, the contents of a window, a document, or a keystroke. The column
//! that says which of those a row contains is `detail_level`, stored per span
//! so a row written before a grant existed keeps admitting what it is.

use std::path::{Path, PathBuf};

use eevee_runtime::screen_activity::{
    ActivityAbsenceSpan, ActivityDetailLevel, ActivitySessionSpan, ActivityWrite,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::audit::run_migrations;
use crate::database_error;

/// How long a connection waits for the other side of the file.
///
/// The sampler writes on a timer while the tools read on the owner's schedule,
/// which is the only place in Eevee where two connections routinely want the
/// same file at once. Both sides are sub-millisecond, so a short wait turns a
/// collision into a pause instead of a lost span.
const ACTIVITY_BUSY_TIMEOUT_MS: u32 = 2_000;

/// Read and write side of the activity record.
#[derive(Debug)]
pub struct ActivityStore {
    path: PathBuf,
}

impl ActivityStore {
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
                ACTIVITY_BUSY_TIMEOUT_MS.into(),
            ))
            .map_err(database_error)?;
        run_migrations(&mut connection)?;
        Ok(connection)
    }

    /// Apply one tick's worth of writes in a single transaction.
    ///
    /// All of a tick or none of it: a sample that closes one span and opens the
    /// next must not be able to leave a record with two open spans in it, since
    /// "what is he doing now" is answered by reading the open one.
    pub fn apply(&self, writes: &[ActivityWrite]) -> Result<(), String> {
        if writes.is_empty() {
            return Ok(());
        }
        let mut connection = self.connect()?;
        let transaction = connection.transaction().map_err(database_error)?;
        for write in writes {
            apply_one(&transaction, write)?;
        }
        transaction.commit().map_err(database_error)
    }

    /// The span in progress, if there is one.
    pub fn open_session(&self) -> Result<Option<ActivitySessionSpan>, String> {
        let connection = self.connect()?;
        connection
            .query_row(
                "SELECT application, bundle_id, detail_level, started_at_unix_ms,
                        ended_at_unix_ms, active_ms, sample_count, closed
                 FROM activity_session WHERE closed = 0
                 ORDER BY started_at_unix_ms DESC LIMIT 1",
                [],
                session_from_row,
            )
            .optional()
            .map_err(database_error)
    }

    /// The absence in progress, if he is still away.
    pub fn open_absence(&self) -> Result<Option<ActivityAbsenceSpan>, String> {
        let connection = self.connect()?;
        connection
            .query_row(
                "SELECT started_at_unix_ms, ended_at_unix_ms FROM activity_absence
                 WHERE closed = 0 ORDER BY started_at_unix_ms DESC LIMIT 1",
                [],
                absence_from_row,
            )
            .optional()
            .map_err(database_error)
    }

    /// The most recent span whether or not it is still open, which is what
    /// "what was he doing" has to read when the sampler has since stopped.
    pub fn latest_session(&self) -> Result<Option<ActivitySessionSpan>, String> {
        let connection = self.connect()?;
        connection
            .query_row(
                "SELECT application, bundle_id, detail_level, started_at_unix_ms,
                        ended_at_unix_ms, active_ms, sample_count, closed
                 FROM activity_session ORDER BY started_at_unix_ms DESC LIMIT 1",
                [],
                session_from_row,
            )
            .optional()
            .map_err(database_error)
    }

    /// Every span touching `[from, to]`, oldest first.
    ///
    /// Overlapping rather than contained: the span he is in right now started
    /// before the window did, and dropping it would answer "what has he been
    /// doing for the last hour" without the thing he is doing.
    ///
    /// Both bounds are inclusive, which matters for the span that has been
    /// sampled exactly once and so has no duration yet. A strict comparison
    /// drops it at the boundary, making the answer depend on where the sampling
    /// grid happened to fall; an inclusive one returns it and lets the caller
    /// clip it to the nothing it contributes.
    pub fn sessions_within(
        &self,
        from_unix_ms: i64,
        to_unix_ms: i64,
        limit: u32,
    ) -> Result<Vec<ActivitySessionSpan>, String> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare(
                "SELECT application, bundle_id, detail_level, started_at_unix_ms,
                        ended_at_unix_ms, active_ms, sample_count, closed
                 FROM activity_session
                 WHERE ended_at_unix_ms >= ?1 AND started_at_unix_ms <= ?2
                 ORDER BY started_at_unix_ms ASC LIMIT ?3",
            )
            .map_err(database_error)?;
        let rows = statement
            .query_map(params![from_unix_ms, to_unix_ms, limit], session_from_row)
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        Ok(rows)
    }

    /// Every absence touching `[from, to]`, oldest first. An absence still in
    /// progress has no end, so it is matched on its start alone.
    pub fn absences_within(
        &self,
        from_unix_ms: i64,
        to_unix_ms: i64,
        limit: u32,
    ) -> Result<Vec<ActivityAbsenceSpan>, String> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare(
                "SELECT started_at_unix_ms, ended_at_unix_ms FROM activity_absence
                 WHERE started_at_unix_ms <= ?2
                   AND (ended_at_unix_ms IS NULL OR ended_at_unix_ms >= ?1)
                 ORDER BY started_at_unix_ms ASC LIMIT ?3",
            )
            .map_err(database_error)?;
        let rows = statement
            .query_map(params![from_unix_ms, to_unix_ms, limit], absence_from_row)
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        Ok(rows)
    }
}

fn apply_one(connection: &Connection, write: &ActivityWrite) -> Result<(), String> {
    match write {
        // Upsert rather than insert. A sampler that restarts mid-span re-opens
        // the one it finds; a sampler that restarts mid-absence re-derives the
        // same backdated start from the same idle clock. Both must land on the
        // row that is already there instead of colliding with it.
        ActivityWrite::OpenSession(span) => connection
            .execute(
                "INSERT INTO activity_session (
                     started_at_unix_ms, application, bundle_id, detail_level,
                     ended_at_unix_ms, active_ms, sample_count, closed
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)
                 ON CONFLICT(started_at_unix_ms) DO UPDATE SET
                     ended_at_unix_ms = excluded.ended_at_unix_ms,
                     active_ms = excluded.active_ms,
                     sample_count = excluded.sample_count,
                     closed = 0",
                params![
                    span.started_at_unix_ms,
                    span.application,
                    span.bundle_id,
                    span.detail_level.label(),
                    span.ended_at_unix_ms,
                    span.active_ms,
                    span.sample_count,
                ],
            )
            .map(|_| ())
            .map_err(database_error),
        ActivityWrite::ExtendSession {
            started_at_unix_ms,
            ended_at_unix_ms,
            active_ms,
            sample_count,
        } => connection
            .execute(
                "UPDATE activity_session
                 SET ended_at_unix_ms = ?2, active_ms = ?3, sample_count = ?4
                 WHERE started_at_unix_ms = ?1",
                params![
                    started_at_unix_ms,
                    ended_at_unix_ms,
                    active_ms,
                    sample_count
                ],
            )
            .map(|_| ())
            .map_err(database_error),
        ActivityWrite::CloseSession {
            started_at_unix_ms,
            ended_at_unix_ms,
        } => connection
            .execute(
                "UPDATE activity_session SET closed = 1, ended_at_unix_ms = ?2
                 WHERE started_at_unix_ms = ?1",
                params![started_at_unix_ms, ended_at_unix_ms],
            )
            .map(|_| ())
            .map_err(database_error),
        ActivityWrite::OpenAbsence { started_at_unix_ms } => connection
            .execute(
                "INSERT INTO activity_absence (started_at_unix_ms, ended_at_unix_ms, closed)
                 VALUES (?1, NULL, 0)
                 ON CONFLICT(started_at_unix_ms) DO UPDATE SET
                     ended_at_unix_ms = NULL, closed = 0",
                params![started_at_unix_ms],
            )
            .map(|_| ())
            .map_err(database_error),
        ActivityWrite::CloseAbsence {
            started_at_unix_ms,
            ended_at_unix_ms,
        } => connection
            .execute(
                "UPDATE activity_absence SET ended_at_unix_ms = ?2, closed = 1
                 WHERE started_at_unix_ms = ?1",
                params![started_at_unix_ms, ended_at_unix_ms],
            )
            .map(|_| ())
            .map_err(database_error),
    }
}

fn session_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ActivitySessionSpan> {
    let detail_level: String = row.get(2)?;
    Ok(ActivitySessionSpan {
        application: row.get(0)?,
        bundle_id: row.get(1)?,
        detail_level: ActivityDetailLevel::from_label(&detail_level),
        started_at_unix_ms: row.get(3)?,
        ended_at_unix_ms: row.get(4)?,
        active_ms: row.get(5)?,
        sample_count: row.get(6)?,
        closed: row.get::<_, i64>(7)? != 0,
    })
}

fn absence_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ActivityAbsenceSpan> {
    Ok(ActivityAbsenceSpan {
        started_at_unix_ms: row.get(0)?,
        ended_at_unix_ms: row.get(1)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_runtime::screen_activity::{ActivitySample, ActivityTracker, ObservedApplication};

    const MINUTE: i64 = 60_000;

    fn temp_db(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "eevee-activity-test-{}-{}.sqlite3",
            std::process::id(),
            tag
        ))
    }

    fn sample(at_unix_ms: i64, name: &str, idle_ms: i64) -> ActivitySample {
        ActivitySample {
            at_unix_ms,
            application: ObservedApplication::new(name, Some(&format!("com.test.{name}"))),
            idle_ms,
            detail_level: ActivityDetailLevel::Application,
        }
    }

    /// The whole point of persisting anything: a fifty-two minute dwell is
    /// still fifty-two minutes after the process that measured it has gone.
    #[test]
    fn dwell_survives_a_restart_of_the_sampler() {
        let path = temp_db("restart");
        let _ = std::fs::remove_file(&path);
        let store = ActivityStore::new(&path);

        let mut tracker = ActivityTracker::new();
        for tick in 0..=200 {
            store
                .apply(&tracker.observe(&sample(1_000_000 + tick * 15_000, "Editor", 1_000)))
                .unwrap();
        }
        let before = store.open_session().unwrap().unwrap();
        assert_eq!(before.wall_ms(), 50 * MINUTE);

        // A different process picks up where the last one stopped.
        let store = ActivityStore::new(&path);
        let mut resumed =
            ActivityTracker::resume(store.open_session().unwrap(), store.open_absence().unwrap());
        store
            .apply(&resumed.observe(&sample(1_000_000 + 201 * 15_000, "Editor", 1_000)))
            .unwrap();

        let after = store.open_session().unwrap().unwrap();
        assert_eq!(after.started_at_unix_ms, before.started_at_unix_ms);
        assert_eq!(after.wall_ms(), 50 * MINUTE + 15_000);
        assert_eq!(
            store
                .sessions_within(0, 1_000_000 + 300 * 15_000, 100)
                .unwrap()
                .len(),
            1,
            "a relaunch must not split one span into two"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_window_query_returns_the_spans_that_overlap_it_including_the_open_one() {
        let path = temp_db("window");
        let _ = std::fs::remove_file(&path);
        let store = ActivityStore::new(&path);

        let mut tracker = ActivityTracker::new();
        for (tick, name) in
            (0..=40).map(|tick| (tick, if tick < 20 { "Editor" } else { "Browser" }))
        {
            store
                .apply(&tracker.observe(&sample(tick * 15_000, name, 0)))
                .unwrap();
        }

        let all = store.sessions_within(0, 41 * 15_000, 100).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].application, "Editor");
        assert!(all[0].closed);
        assert!(!all[1].closed, "the span in progress is still open");

        // A window that begins inside the first span still returns it, because
        // "the last five minutes" includes what he was already doing.
        let late = store
            .sessions_within(10 * 15_000, 41 * 15_000, 100)
            .unwrap();
        assert_eq!(late.len(), 2);
        let _ = std::fs::remove_file(&path);
    }

    /// Re-deriving the same backdated absence after a restart must land on the
    /// row that already exists, not beside it.
    #[test]
    fn a_re_observed_absence_upserts_rather_than_duplicating() {
        let path = temp_db("absence");
        let _ = std::fs::remove_file(&path);
        let store = ActivityStore::new(&path);

        let mut tracker = ActivityTracker::new();
        store
            .apply(&tracker.observe(&sample(0, "Editor", 0)))
            .unwrap();
        store
            .apply(&tracker.observe(&sample(30 * MINUTE, "Editor", 20 * MINUTE)))
            .unwrap();
        let open = store.open_absence().unwrap().unwrap();
        assert_eq!(open.started_at_unix_ms, 10 * MINUTE);
        assert_eq!(open.ended_at_unix_ms, None);

        // A restart: the tracker starts empty and sees the same idle clock.
        let mut restarted = ActivityTracker::new();
        store
            .apply(&restarted.observe(&sample(31 * MINUTE, "Editor", 21 * MINUTE)))
            .unwrap();
        assert_eq!(
            store.absences_within(0, 60 * MINUTE, 100).unwrap().len(),
            1,
            "one absence observed twice is one absence"
        );

        store
            .apply(&restarted.observe(&sample(32 * MINUTE, "Editor", 1_000)))
            .unwrap();
        let closed = store.absences_within(0, 60 * MINUTE, 100).unwrap();
        assert_eq!(closed[0].ended_at_unix_ms, Some(32 * MINUTE));
        assert!(store.open_absence().unwrap().is_none());
        let _ = std::fs::remove_file(&path);
    }

    /// The level the row was recorded at is stored, not re-derived. A span
    /// written when Accessibility was absent must keep saying so.
    #[test]
    fn the_detail_level_is_a_property_of_the_row() {
        let path = temp_db("detail");
        let _ = std::fs::remove_file(&path);
        let store = ActivityStore::new(&path);

        let mut tracker = ActivityTracker::new();
        store
            .apply(&tracker.observe(&sample(0, "Editor", 0)))
            .unwrap();
        let mut granted = sample(60_000, "Browser", 0);
        granted.detail_level = ActivityDetailLevel::Window;
        store.apply(&tracker.observe(&granted)).unwrap();

        let spans = store.sessions_within(0, 120_000, 10).unwrap();
        assert_eq!(spans[0].detail_level, ActivityDetailLevel::Application);
        assert_eq!(spans[1].detail_level, ActivityDetailLevel::Window);
        let _ = std::fs::remove_file(&path);
    }

    /// One tick lands whole or not at all, so a reader can never find two spans
    /// claiming to be the one in progress.
    #[test]
    fn a_switch_never_leaves_two_open_spans() {
        let path = temp_db("atomic");
        let _ = std::fs::remove_file(&path);
        let store = ActivityStore::new(&path);

        let mut tracker = ActivityTracker::new();
        for (tick, name) in [
            (0, "Editor"),
            (1, "Editor"),
            (2, "Browser"),
            (3, "Terminal"),
        ] {
            store
                .apply(&tracker.observe(&sample(tick * 15_000, name, 0)))
                .unwrap();
        }
        let connection = store.connect().unwrap();
        let open: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM activity_session WHERE closed = 0",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(open, 1);
        assert_eq!(
            store.latest_session().unwrap().unwrap().application,
            "Terminal"
        );
        let _ = std::fs::remove_file(&path);
    }
}
