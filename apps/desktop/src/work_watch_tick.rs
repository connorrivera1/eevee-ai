//! Looking at his work without being asked.
//!
//! The I/O half of [`eevee_runtime::work_watch`], which holds every decision
//! and none of the file access. This reads git and remembers what it saw; that
//! module decides whether anything is worth a sentence.
//!
//! # Only what a `git status` already knows
//!
//! No test runs, no builds, no compilation. Spinning his fans up every few
//! minutes so the feature has something to report would be a machine serving
//! itself, and he spent this morning killing processes to get his RAM back.
//! Two short git commands per project, a few milliseconds each.
//!
//! The test result is not measured here at all. It is remembered from whenever
//! she last actually ran his suite because he asked — which is why
//! `tests_passing` is an `Option` and why "never looked" can never be reported
//! as "passing".

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use eevee_runtime::work_watch::{Notice, WatchThresholds, WorkSnapshot, notice};

/// How often his work is looked at.
///
/// Five minutes. Slow enough to be free, fast enough that a broken build is
/// news rather than history — and the notice speaks about a *transition*, so a
/// slower cadence costs freshness rather than correctness.
pub(crate) const WORK_WATCH_INTERVAL_SECONDS: u64 = 300;

/// A test result she watched run, kept apart from the looks.
#[derive(Clone, Debug)]
struct ObservedTests {
    project: String,
    passing: bool,
    failure_detail: Option<String>,
}

/// What she remembers seeing last time, per project.
#[derive(Debug, Default)]
pub(crate) struct WorkWatchState {
    seen: Mutex<Vec<WorkSnapshot>>,
    /// The last test result she actually watched run, per project.
    ///
    /// # Why this is not just a field on the remembered snapshot
    ///
    /// It was, and it made `TestsBroke` and `TestsFixed` unreachable.
    ///
    /// `note_test_result` mutated the stored snapshot in place — and that
    /// snapshot is exactly the one `advance` hands back as `previous` on the
    /// next look, while `look` copied `tests_passing` off it to build
    /// `current`. So `previous.tests_passing == current.tests_passing` on every
    /// tick, and both notices require the two to DIFFER. Recording the failure
    /// erased the transition in the same instant it created it.
    ///
    /// Kept separately, the snapshots hold the result as of each look, so a
    /// suite that went red between two looks is a difference between them.
    observed: Mutex<Vec<ObservedTests>>,
    /// The most recent transition found, and when it was found.
    ///
    /// # Why the notice is stored rather than returned to one caller
    ///
    /// A transition exists exactly once. `advance` replaces the remembered
    /// snapshot, so the very next look compares against the new state and finds
    /// nothing — which is correct, and is what stops "your tests are broken"
    /// being said every five minutes forever.
    ///
    /// It also means the FIRST caller to run the watcher consumes it. There are
    /// now two callers who both need it: the spoken notice, and the initiative
    /// tick that may go and investigate. Left as it was, adding the second one
    /// would have silently stopped the first from ever speaking again — the
    /// tests would still pass, and he would simply never be told his build
    /// broke.
    ///
    /// So the watcher runs once and records what it found here, and each
    /// consumer reads it through its own cursor. One stream, two independent
    /// readers.
    latest: Mutex<Option<(Notice, i64)>>,
}

impl WorkWatchState {
    /// Record the new look and return the previous one for the same project.
    fn advance(&self, current: WorkSnapshot) -> Option<WorkSnapshot> {
        let mut seen = self.seen.lock().ok()?;
        let previous = seen
            .iter()
            .position(|snapshot| snapshot.project == current.project)
            .map(|index| seen.remove(index));
        seen.push(current);
        previous
    }

    /// Remember a test result she actually observed, so a later look can notice
    /// it changing. Called when a suite genuinely ran, never inferred.
    pub(crate) fn note_test_result(&self, project: &str, passing: bool, output: &str) {
        // Only for a repository she actually watches.
        //
        // This used to fall out of the storage — the result was written into the
        // remembered snapshot, so a project with no snapshot had nowhere to put
        // it. Now that the two are separate the guard has to be explicit, or a
        // suite run in some unrelated checkout would show up in `known_failure`
        // and she would answer "what broke?" about a repository he is not
        // working in.
        if !is_watched_project(project) {
            return;
        }
        let Ok(mut observed) = self.observed.lock() else {
            return;
        };
        let record = ObservedTests {
            project: project.to_string(),
            passing,
            // Kept only for a failure. Carrying the tail of a passing run would
            // put "test result: ok" in front of the model on every turn for no
            // reason at all.
            failure_detail: if passing {
                None
            } else {
                eevee_runtime::work_watch::failure_excerpt(output)
            },
        };
        match observed.iter_mut().find(|held| held.project == project) {
            Some(held) => *held = record,
            None => observed.push(record),
        }
    }

    /// The last result she watched for this project, if any.
    fn observed_tests(&self, project: &str) -> Option<ObservedTests> {
        let observed = self.observed.lock().ok()?;
        observed
            .iter()
            .find(|held| held.project == project)
            .cloned()
    }

    /// What she already knows about the last failure she watched.
    ///
    /// The anticipation property. Noticing that something broke and then having
    /// to go and look again when he asks "what broke?" is the difference
    /// between an alarm and an assistant — JARVIS does not say "something is
    /// wrong, shall I check?", he says what is wrong, because he already looked.
    pub(crate) fn known_failure(&self) -> Option<(String, String)> {
        let observed = self.observed.lock().ok()?;
        observed.iter().find(|held| !held.passing).and_then(|held| {
            held.failure_detail
                .as_ref()
                .map(|detail| (held.project.clone(), detail.clone()))
        })
    }
}

/// Whether this is one of the repositories she looks at.
fn is_watched_project(project: &str) -> bool {
    watched_repositories()
        .iter()
        .any(|repository| repository.file_name().is_some_and(|name| name == project))
}

fn git(repository: &Path, arguments: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// One cheap look at a repository.
fn look(
    repository: &Path,
    now_unix_ms: i64,
    remembered: Option<&WorkSnapshot>,
    observed: Option<&ObservedTests>,
    thresholds: WatchThresholds,
) -> Option<WorkSnapshot> {
    let project = repository.file_name()?.to_string_lossy().to_string();
    let branch = git(repository, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let status = git(repository, &["status", "--porcelain"])?;
    let uncommitted = status
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count() as u32;
    // How long the pile has been sitting, carried across looks.
    //
    // The previous look's clock, not this one's, whenever the pile was already
    // over the line — otherwise the age resets every ten minutes and never
    // reaches the three hours the notice needs. Cleared the moment the count
    // drops back under, because a pile he committed is not a pile.
    let uncommitted_since_unix_ms = if uncommitted < thresholds.pile_up_files {
        None
    } else {
        remembered
            .filter(|snapshot| snapshot.uncommitted >= thresholds.pile_up_files)
            .and_then(|snapshot| snapshot.uncommitted_since_unix_ms)
            .or(Some(now_unix_ms))
    };
    Some(WorkSnapshot {
        project,
        branch,
        uncommitted,
        unpushed: 0,
        at_unix_ms: now_unix_ms,
        uncommitted_since_unix_ms,
        // Read from what she actually watched run, never measured here. She
        // knows only what she has seen, and a look that invented a result would
        // be the exact confident-and-wrong claim the rest of this system
        // refuses to make.
        //
        // It used to be copied off `remembered` — the same stored row
        // `note_test_result` mutates in place and `advance` returns as
        // `previous` — so the two sides of every comparison were the same
        // value and neither test notice could ever fire.
        tests_passing: observed.map(|held| held.passing),
        failure_detail: observed.and_then(|held| held.failure_detail.clone()),
    })
}

/// Which repositories she watches.
///
/// His, named rather than discovered: a filesystem sweep for `.git` would find
/// every dependency, every vendored checkout and every experiment he abandoned
/// in March, and then report on them. What he wants noticed is what he is
/// actually working on.
///
/// # Why the first root is probed at runtime and not baked in
///
/// It was `env!("CARGO_MANIFEST_DIR")`, which is resolved by the compiler and
/// then frozen into the binary. That is the same silent-wrong-path shape as the
/// `/tmp` workspace bug: a value that is never absent, never errors, and stops
/// being true the moment the checkout moves.
///
/// It moved. Six worktrees under `~/Developer` were merged into `~/E.E.V.E.E`
/// on 2026-08-05, and until the next rebuild every running binary was watching
/// `~/Developer/eevee-rename` — a directory that no longer existed. The
/// `.git` filter below turns that into silence rather than an error, so the
/// watcher simply never fires and nothing says why.
///
/// [`owner_workspace`](crate::owner_workspace) is the probe the deputies
/// already use. Sharing it means the folder she watches and the folder her
/// agents work in cannot drift apart again.
///
fn watched_repositories() -> Vec<PathBuf> {
    let mut roots = vec![crate::owner_workspace()];
    // The same discovery that grants project-scoped machine access. A new
    // repository becomes observable because it is a repository, not because a
    // developer remembered to add its brand name to another list.
    roots.extend(crate::owner_project_repositories());
    let mut roots: Vec<PathBuf> = roots
        .into_iter()
        // Canonicalised, and that is not tidiness. A path ending in `..` has no
        // `file_name()` — `Path::file_name` returns `None` — so `look` bailed
        // on its first line and the watcher was silently inert. It would never
        // have errored; it would simply never have spoken.
        .map(|root| root.canonicalize().unwrap_or(root))
        .filter(|root| root.join(".git").exists())
        .collect();
    roots.dedup();
    roots
}

/// Look at his work, and return the one thing worth saying — if anything is.
/// The most recent transition found, if it is newer than `since`.
///
/// The read half of the two-reader arrangement above. Takes a cursor rather
/// than consuming, so the other reader still sees it.
pub(crate) fn latest_notice(state: &WorkWatchState, since: i64) -> Option<(Notice, i64)> {
    let latest = state.latest.lock().ok()?;
    latest
        .as_ref()
        .filter(|(_, found_at)| *found_at > since)
        .cloned()
}

pub(crate) fn run_work_watch_tick(state: &WorkWatchState, now_unix_ms: i64) -> Option<Notice> {
    for repository in watched_repositories() {
        let remembered = state.seen.lock().ok().and_then(|seen| {
            seen.iter()
                .find(|snapshot| {
                    repository
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy() == snapshot.project)
                })
                .cloned()
        });
        let observed = repository
            .file_name()
            .and_then(|name| state.observed_tests(&name.to_string_lossy()));
        let Some(current) = look(
            &repository,
            now_unix_ms,
            remembered.as_ref(),
            observed.as_ref(),
            WatchThresholds::default(),
        ) else {
            continue;
        };
        let Some(previous) = state.advance(current.clone()) else {
            // First look. Nothing to compare against, so nothing to say — and
            // deliberately not "you have nineteen uncommitted files", which
            // would be a state report on the very first tick after a restart.
            continue;
        };
        if let Some(found) = notice(&previous, &current, WatchThresholds::default()) {
            // Recorded before it is returned, so a caller that consumes it is
            // not the only one who ever sees it.
            if let Ok(mut latest) = state.latest.lock() {
                *latest = Some((found.clone(), now_unix_ms));
            }
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(project: &str, uncommitted: u32, at: i64) -> WorkSnapshot {
        WorkSnapshot {
            project: project.into(),
            branch: "main".into(),
            uncommitted,
            unpushed: 0,
            at_unix_ms: at,
            uncommitted_since_unix_ms: (uncommitted > 0).then_some(at),
            tests_passing: Some(true),
            failure_detail: None,
        }
    }

    #[test]
    fn the_first_look_at_a_project_says_nothing() {
        // A restart must not produce "you have nineteen uncommitted files".
        // There is no previous look, so there is no change, so there is nothing
        // to say — the alternative is a state report every time the app starts.
        let state = WorkWatchState::default();
        assert!(state.advance(snapshot("Eevee", 19, 0)).is_none());
    }

    #[test]
    fn the_second_look_is_compared_against_the_first() {
        let state = WorkWatchState::default();
        state.advance(snapshot("Eevee", 3, 0));
        let previous = state
            .advance(snapshot("Eevee", 4, 1_000))
            .expect("a previous look");
        assert_eq!(previous.uncommitted, 3);
    }

    #[test]
    fn each_project_is_remembered_separately() {
        // Comparing Eevee's file count against KAIRA's would manufacture a
        // change out of two unrelated repositories.
        let state = WorkWatchState::default();
        state.advance(snapshot("Eevee", 3, 0));
        assert!(state.advance(snapshot("KAIRA", 30, 0)).is_none());
        assert_eq!(
            state.advance(snapshot("Eevee", 5, 1)).unwrap().uncommitted,
            3
        );
    }

    #[test]
    fn a_remembered_test_result_survives_the_next_look() {
        // The result is remembered, never re-measured: she reports on a suite
        // she actually watched run, and `look` never runs one.
        //
        // It is kept OUTSIDE the remembered snapshot, which is the whole fix —
        // written into the snapshot, it was written into the same row that
        // becomes `previous`, so no look could ever see it change.
        let state = WorkWatchState::default();
        let project = watched_repositories()
            .into_iter()
            .next()
            .and_then(|repository| {
                repository
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
            })
            .expect("this checkout is watched");
        state.advance(snapshot(&project, 3, 0));
        state.note_test_result(&project, false, "test storyLocation ... FAILED");

        assert_eq!(
            state.seen.lock().unwrap()[0].tests_passing,
            Some(true),
            "the stored look must not be rewritten under the comparison that reads it"
        );
        assert_eq!(
            state.observed_tests(&project).map(|held| held.passing),
            Some(false)
        );
        // And she kept what it said, so "what broke?" needs no second look.
        let (failed, detail) = state.known_failure().expect("a remembered failure");
        assert_eq!(failed, project);
        assert!(detail.contains("storyLocation"), "{detail}");
    }

    #[test]
    fn a_test_result_for_an_unseen_project_is_dropped_rather_than_invented() {
        let state = WorkWatchState::default();
        state.note_test_result("NeverSeen", false, "boom");
        assert!(state.observed.lock().unwrap().is_empty());
        assert_eq!(state.known_failure(), None);
        assert!(state.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn it_watches_only_real_repositories() {
        // Every path it returns must actually be a git checkout; a missing
        // KAIRA on a different machine is not an error, it is one fewer.
        for repository in watched_repositories() {
            assert!(repository.join(".git").exists(), "{}", repository.display());
        }
    }

    #[test]
    fn a_real_look_reads_the_actual_repository() {
        // Exercised against this very checkout, so the git plumbing is proven
        // rather than assumed.
        // Through the same accessor production uses, so the `..` trap that made
        // the watcher inert is covered rather than side-stepped.
        let workspace = watched_repositories()
            .into_iter()
            .next()
            .expect("this checkout is watched");
        let looked = look(
            &workspace,
            1_700_000_000_000,
            None,
            None,
            WatchThresholds::default(),
        )
        .expect("this repo is a checkout");
        assert!(!looked.branch.is_empty());
        assert!(!looked.project.is_empty(), "a project must have a name");
        assert_eq!(
            looked.tests_passing, None,
            "a look must never invent a result"
        );
    }

    #[test]
    fn two_readers_both_see_the_same_transition() {
        // The regression this arrangement exists to prevent, and it was a
        // silent one: `advance` replaces the remembered snapshot, so a
        // transition exists for exactly one look. When the initiative tick
        // started running the watcher as well, whichever tick ran first
        // consumed the transition and the other saw nothing — meaning Eevee
        // would have quietly stopped telling him his build broke, with every
        // test still green.
        let state = WorkWatchState::default();
        {
            let mut latest = state.latest.lock().unwrap();
            *latest = Some((
                Notice::TestsBroke {
                    project: "Eevee".into(),
                },
                5_000,
            ));
        }

        // Reader A, starting from nothing, sees it.
        let (first, at) = latest_notice(&state, 0).expect("the first reader sees it");
        assert!(matches!(first, Notice::TestsBroke { .. }));
        assert_eq!(at, 5_000);

        // Reader B, with its own cursor, still sees it. This is the assertion
        // that matters.
        let (second, _) = latest_notice(&state, 0).expect("the second reader sees it too");
        assert!(matches!(second, Notice::TestsBroke { .. }));

        // And neither reader sees it twice once its own cursor has moved past.
        assert!(latest_notice(&state, at).is_none());
    }

    #[test]
    fn a_reader_that_has_moved_on_does_not_re_see_an_old_notice() {
        // The other half: a cursor is what stops "your tests are broken" every
        // five minutes for the rest of the day.
        let state = WorkWatchState::default();
        {
            let mut latest = state.latest.lock().unwrap();
            *latest = Some((
                Notice::TestsBroke {
                    project: "Eevee".into(),
                },
                5_000,
            ));
        }
        assert!(latest_notice(&state, 4_999).is_some());
        assert!(
            latest_notice(&state, 5_000).is_none(),
            "strictly newer only"
        );
        assert!(latest_notice(&state, 9_000).is_none());
    }

    #[test]
    fn a_suite_that_goes_red_between_two_looks_is_a_transition() {
        // The bug this split exists to fix, driven through the real seam.
        //
        // `note_test_result` used to write into the very snapshot `advance`
        // hands back as `previous`, while `look` copied the value off that same
        // row to build `current`. Both sides of the comparison were therefore
        // always equal, and `TestsBroke`/`TestsFixed` both require them to
        // differ — so recording the failure destroyed the transition at the
        // instant it created it. Every test in the repo stayed green and Eevee
        // never once said his build had broken.
        let state = WorkWatchState::default();
        let repository = watched_repositories()
            .into_iter()
            .next()
            .expect("this checkout is watched");
        let project = repository
            .file_name()
            .expect("a watched repository has a name")
            .to_string_lossy()
            .to_string();

        // She watches the suite pass, then looks.
        state.note_test_result(&project, true, "test result: ok");
        assert_eq!(run_work_watch_tick(&state, 1_700_000_000_000), None);
        // Second look, still passing: nothing to say.
        assert_eq!(run_work_watch_tick(&state, 1_700_000_600_000), None);

        // She watches it fail, and the NEXT look is where that becomes news.
        state.note_test_result(
            &project,
            false,
            "error[E0432]: unresolved import\nfailures:",
        );
        assert_eq!(
            run_work_watch_tick(&state, 1_700_001_200_000),
            Some(Notice::TestsBroke {
                project: project.clone()
            })
        );
        // Said once. The look after it compares red against red.
        assert_eq!(run_work_watch_tick(&state, 1_700_001_800_000), None);

        // And the failure text is still there to answer "what broke?" with.
        let (failed_project, detail) = state.known_failure().expect("a watched failure is kept");
        assert_eq!(failed_project, project);
        assert!(detail.contains("E0432"), "{detail}");

        // Fixed, and said once.
        state.note_test_result(&project, true, "test result: ok");
        assert_eq!(
            run_work_watch_tick(&state, 1_700_002_400_000),
            Some(Notice::TestsFixed { project })
        );
        assert_eq!(state.known_failure(), None);
    }

    #[test]
    fn a_pile_keeps_its_age_across_looks() {
        // The age has to outlive any pair of observations: the looks are ten
        // minutes apart and the notice needs three hours. Measured between two
        // snapshots it was always zero, and the branch never ran.
        let thresholds = WatchThresholds::default();
        let repository = watched_repositories()
            .into_iter()
            .next()
            .expect("this checkout is watched");

        let first = look(&repository, 1_700_000_000_000, None, None, thresholds)
            .expect("this repo is a checkout");
        let second = look(
            &repository,
            1_700_000_600_000,
            Some(&first),
            None,
            thresholds,
        )
        .expect("this repo is a checkout");

        if first.uncommitted >= thresholds.pile_up_files {
            assert_eq!(
                second.uncommitted_since_unix_ms, first.uncommitted_since_unix_ms,
                "the clock restarted, so the pile can never become three hours old"
            );
        } else {
            assert_eq!(second.uncommitted_since_unix_ms, None);
        }
    }
}
