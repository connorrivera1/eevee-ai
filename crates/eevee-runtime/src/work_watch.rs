//! Noticing that something about his work has changed.
//!
//! # What this is for
//!
//! > "I want it to be smart, running on its own, and I don't want to keep
//! > prompting Eevee all the time."
//!
//! She can look at his repository — the tools have existed for weeks. What has
//! never existed is anything that looks *without being asked*, so every fact she
//! holds arrives only because he thought to request it. That is the difference
//! between a reference and an assistant.
//!
//! # Transitions, never states
//!
//! The whole design is here. A watcher that reports state says "you have
//! nineteen uncommitted files" every time it runs, which is noise by the second
//! hearing and muted by the third. A watcher that reports *change* says it once,
//! when it becomes true, which is the only moment the sentence carries
//! information.
//!
//! So every rule below compares two snapshots and speaks only about the
//! difference. Given the same input twice, this module is silent — and that
//! property is asserted rather than assumed, because it is the one that decides
//! whether he keeps the feature or turns it off.
//!
//! # Cheap on purpose
//!
//! Nothing here runs his test suite. Spinning his fans up every few minutes to
//! have something to say would be a machine serving its own feature, and he has
//! spent the day fighting this laptop for RAM already. The signals are the ones
//! a `git status` already knows, plus whatever she happened to observe while he
//! was talking to her.

use serde::{Deserialize, Serialize};

/// What his repository looked like at one moment.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct WorkSnapshot {
    /// Repository directory name, as he would say it.
    pub project: String,
    pub branch: String,
    /// Files changed and not committed.
    pub uncommitted: u32,
    /// Commits made here that the remote has not seen.
    pub unpushed: u32,
    /// When this was taken.
    pub at_unix_ms: i64,
    /// When the pile of uncommitted work first crossed the threshold, if it is
    /// over it now.
    ///
    /// # Why the age cannot be derived from the two snapshots
    ///
    /// It used to be, and the branch was dead. `notice` computed
    /// `current.at_unix_ms - previous.at_unix_ms` — the gap between two LOOKS,
    /// not the age of the pile — and the looks are ten minutes apart, so the
    /// figure was zero by integer division on every tick of every day. Three
    /// hours takes eighteen steps and the crossing condition can only be true
    /// on one, so the two halves of the test were mutually exclusive.
    ///
    /// The age has to be remembered, because it is older than any pair of
    /// observations. `None` when the count is under the threshold.
    pub uncommitted_since_unix_ms: Option<i64>,
    /// The last test result she actually observed, if she has ever seen one.
    ///
    /// `None` means "never looked", which is different from "passing" and must
    /// never be reported as though it were.
    pub tests_passing: Option<bool>,
    /// What the failure actually said, kept from the run she watched.
    ///
    /// # Why she keeps it
    ///
    /// Noticing that something broke and then having to go and look again when
    /// he asks "what broke?" is the difference between an alarm and an
    /// assistant. JARVIS does not say "something is wrong, shall I check?" — he
    /// says what is wrong, because he already looked.
    ///
    /// Bounded hard, because this rides along in the session instructions on
    /// every turn: a full `cargo test` failure log would crowd out the prompt
    /// that gives her a voice.
    pub failure_detail: Option<String>,
}

/// Longest failure excerpt she carries.
///
/// Enough for the failing test names and the assertion, which is what he
/// actually asks about; short enough that it cannot displace the register.
pub const FAILURE_DETAIL_LIMIT: usize = 480;

/// Trim a test failure to the part he would want read back.
///
/// Keeps the tail rather than the head: a test runner prints its summary and
/// its failures last, and the first 480 characters of `cargo test` output are
/// compilation notices nobody has ever wanted repeated to them.
pub fn failure_excerpt(output: &str) -> Option<String> {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return None;
    }
    let interesting: Vec<&str> = trimmed
        .lines()
        .filter(|line| {
            let line = line.trim();
            !line.is_empty() && !line.starts_with("Compiling") && !line.starts_with("Finished")
        })
        .collect();
    let joined = interesting.join("\n");
    let excerpt = if joined.chars().count() > FAILURE_DETAIL_LIMIT {
        let start = joined
            .char_indices()
            .rev()
            .nth(FAILURE_DETAIL_LIMIT - 1)
            .map(|(index, _)| index)
            .unwrap_or(0);
        joined[start..].to_string()
    } else {
        joined
    };
    (!excerpt.trim().is_empty()).then(|| excerpt.trim().to_string())
}

/// Something worth saying out loud, unprompted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Notice {
    /// Tests were passing and now are not. The one that always earns a sentence.
    TestsBroke { project: String },
    /// They were failing and now pass. He probably knows; saying so once is
    /// still the difference between a colleague and a linter.
    TestsFixed { project: String },
    /// Work has been sitting uncommitted for a long time.
    ///
    /// Not a scold and not a reminder to commit — an observation that a lot of
    /// unsaved work exists, which is worth one sentence before a laptop dies.
    UncommittedPileUp {
        project: String,
        files: u32,
        hours: u32,
    },
    /// He changed branch since she last looked.
    BranchChanged {
        project: String,
        from: String,
        to: String,
    },
}

/// How much has to change before it is worth interrupting him.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WatchThresholds {
    /// Fewest uncommitted files worth remarking on.
    pub pile_up_files: u32,
    /// How long they must have been sitting.
    pub pile_up_hours: u32,
}

impl Default for WatchThresholds {
    fn default() -> Self {
        Self {
            // Twelve, because a handful of dirty files is Tuesday. This is the
            // number at which a lost machine costs him a real afternoon.
            pile_up_files: 12,
            // Three hours. Long enough that it is a body of work rather than a
            // session in progress, short enough to still be actionable.
            pile_up_hours: 3,
        }
    }
}

/// Compare two looks at the same project and decide whether to speak.
///
/// Returns at most one notice, deliberately. Two unprompted sentences about the
/// same project in the same breath is a report, and a report is the thing he
/// said he did not want.
///
/// Ordering is by what he would want to hear first: something broke, something
/// he was waiting on got fixed, then the quieter observations.
pub fn notice(
    previous: &WorkSnapshot,
    current: &WorkSnapshot,
    thresholds: WatchThresholds,
) -> Option<Notice> {
    if previous.project != current.project {
        return None;
    }

    // Only a real transition. `None -> Some(false)` is her looking for the first
    // time and finding it already broken, which she must not announce as
    // "just broke" — he may have known for a week.
    match (previous.tests_passing, current.tests_passing) {
        (Some(true), Some(false)) => {
            return Some(Notice::TestsBroke {
                project: current.project.clone(),
            });
        }
        (Some(false), Some(true)) => {
            return Some(Notice::TestsFixed {
                project: current.project.clone(),
            });
        }
        _ => {}
    }

    if previous.branch != current.branch
        && !previous.branch.is_empty()
        && !current.branch.is_empty()
    {
        return Some(Notice::BranchChanged {
            project: current.project.clone(),
            from: previous.branch.clone(),
            to: current.branch.clone(),
        });
    }

    // Said once, when the pile becomes old enough — not when the count crosses
    // the line, which is a different moment and usually a much earlier one.
    //
    // The condition used to be `current >= threshold && previous < threshold`,
    // i.e. the count crossing between two adjacent looks, ANDed with an age
    // computed from those same two looks' timestamps. Ten minutes apart, that
    // age is always zero hours, so the two halves could never both hold: the
    // crossing happens in one ten-minute step and three hours takes eighteen.
    // The branch never ran.
    //
    // What fires it now is the age of the pile itself, carried on the snapshot,
    // and the guard against repeating is that `previous` was not yet old enough.
    if current.uncommitted >= thresholds.pile_up_files
        && let Some(since) = current.uncommitted_since_unix_ms
    {
        let age_hours = |at: i64, since: i64| at.saturating_sub(since).max(0) / (60 * 60 * 1_000);
        let hours = age_hours(current.at_unix_ms, since);
        let previously = previous
            .uncommitted_since_unix_ms
            .filter(|_| previous.uncommitted >= thresholds.pile_up_files)
            .map_or(0, |previous_since| {
                age_hours(previous.at_unix_ms, previous_since)
            });
        if hours >= i64::from(thresholds.pile_up_hours)
            && previously < i64::from(thresholds.pile_up_hours)
        {
            return Some(Notice::UncommittedPileUp {
                project: current.project.clone(),
                files: current.uncommitted,
                hours: hours as u32,
            });
        }
    }

    None
}

impl Notice {
    /// The bare fact, for the speech brief to have a view about.
    ///
    /// Deliberately not a sentence she says. It is what she *noticed*; the brief
    /// downstream asks her what she makes of it, and that is where the character
    /// comes from. A finished sentence here would be a canned line, which is the
    /// one thing the owner ruled out.
    pub fn observed(&self) -> String {
        match self {
            Self::TestsBroke { project } => {
                format!("The tests in {project} were passing and are now failing.")
            }
            Self::TestsFixed { project } => {
                format!("The tests in {project} were failing and now pass.")
            }
            Self::UncommittedPileUp {
                project,
                files,
                hours,
            } => format!(
                "{files} files have been sitting uncommitted in {project} for about {hours} hours."
            ),
            Self::BranchChanged { project, from, to } => {
                format!("He moved {project} from branch {from} to branch {to}.")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 60 * 60 * 1_000;

    fn snapshot(uncommitted: u32, hours_ago: i64) -> WorkSnapshot {
        WorkSnapshot {
            project: "Eevee".into(),
            branch: "main".into(),
            uncommitted,
            unpushed: 0,
            at_unix_ms: 1_700_000_000_000 - hours_ago * HOUR,
            // Sitting exactly as long as this look is old, which is what the
            // pile-up tests below were assuming all along — they spaced the two
            // LOOKS five hours apart, a spacing the shipped ten-minute cadence
            // never produces, and passed against a branch no tick could reach.
            uncommitted_since_unix_ms: (uncommitted > 0)
                .then(|| 1_700_000_000_000 - hours_ago * HOUR),
            tests_passing: Some(true),
            failure_detail: None,
        }
    }

    /// A pile that has been sitting for `age_hours` as of this look.
    fn aged_pile(uncommitted: u32, hours_ago: i64, age_hours: i64) -> WorkSnapshot {
        let mut snapshot = snapshot(uncommitted, hours_ago);
        snapshot.uncommitted_since_unix_ms = Some(snapshot.at_unix_ms - age_hours * HOUR);
        snapshot
    }

    #[test]
    fn the_same_look_twice_says_nothing() {
        // THE property the whole feature lives or dies on. A watcher that
        // reports state repeats itself until he mutes it; one that reports
        // change speaks once, at the only moment the sentence carries anything.
        let now = snapshot(3, 0);
        assert_eq!(notice(&now, &now, WatchThresholds::default()), None);
    }

    #[test]
    fn tests_going_red_is_always_worth_a_sentence() {
        let before = snapshot(3, 1);
        let after = WorkSnapshot {
            tests_passing: Some(false),
            ..snapshot(3, 0)
        };
        assert_eq!(
            notice(&before, &after, WatchThresholds::default()),
            Some(Notice::TestsBroke {
                project: "Eevee".into()
            })
        );
    }

    #[test]
    fn finding_them_already_broken_is_not_announced_as_news() {
        // Looking for the first time and finding a failure is not "it just
        // broke" — he may have known for a week, and telling him it just
        // happened is a confident false claim about his own day.
        let never_looked = WorkSnapshot {
            tests_passing: None,
            ..snapshot(3, 1)
        };
        let broken = WorkSnapshot {
            tests_passing: Some(false),
            ..snapshot(3, 0)
        };
        assert_eq!(
            notice(&never_looked, &broken, WatchThresholds::default()),
            None
        );
    }

    #[test]
    fn a_fix_is_worth_saying_once() {
        let broken = WorkSnapshot {
            tests_passing: Some(false),
            ..snapshot(3, 1)
        };
        let fixed = snapshot(3, 0);
        assert_eq!(
            notice(&broken, &fixed, WatchThresholds::default()),
            Some(Notice::TestsFixed {
                project: "Eevee".into()
            })
        );
    }

    #[test]
    fn a_pile_of_uncommitted_work_is_mentioned_once_it_has_been_sitting() {
        // Two looks TEN MINUTES apart — the shipped cadence — over a pile that
        // has been sitting for three hours.
        //
        // This test used to space the two looks five hours apart and take the
        // age from the gap between them. That passed, and no tick could ever
        // reproduce it: `run_work_watch_tick` runs on the initiative loop's
        // ten-minute interval, so the gap was always zero hours by integer
        // division and the branch was unreachable in production.
        let before = aged_pile(19, 0, 2);
        let after = WorkSnapshot {
            at_unix_ms: before.at_unix_ms + 10 * 60 * 1_000,
            ..aged_pile(19, 0, 3)
        };
        match notice(&before, &after, WatchThresholds::default()) {
            Some(Notice::UncommittedPileUp { files, hours, .. }) => {
                assert_eq!(files, 19);
                assert!(hours >= 3, "{hours}");
            }
            other => panic!("expected a pile-up, got {other:?}"),
        }
    }

    #[test]
    fn a_pile_already_noticed_is_not_noticed_again() {
        // It became old enough once. Saying it again every ten minutes is the
        // behaviour that gets a feature switched off.
        let before = aged_pile(19, 0, 4);
        let after = WorkSnapshot {
            at_unix_ms: before.at_unix_ms + 10 * 60 * 1_000,
            ..aged_pile(23, 0, 4)
        };
        assert_eq!(notice(&before, &after, WatchThresholds::default()), None);
    }

    #[test]
    fn a_pile_that_grows_past_the_line_is_still_only_worth_saying_once_it_is_old() {
        // Nineteen files that appeared in the last ten minutes is a refactor in
        // progress. The count crossing the line is not the event; the work
        // having sat there is.
        let before = aged_pile(4, 0, 0);
        let after = WorkSnapshot {
            at_unix_ms: before.at_unix_ms + 10 * 60 * 1_000,
            ..aged_pile(19, 0, 0)
        };
        assert_eq!(notice(&before, &after, WatchThresholds::default()), None);
    }

    #[test]
    fn a_handful_of_dirty_files_is_just_tuesday() {
        assert_eq!(
            notice(&snapshot(1, 6), &snapshot(5, 0), WatchThresholds::default()),
            None
        );
    }

    #[test]
    fn a_pile_that_appeared_minutes_ago_is_work_in_progress() {
        // Fifteen files ten minutes after a checkout is a refactor happening
        // right now, not something forgotten.
        let before = aged_pile(2, 0, 0);
        let after = WorkSnapshot {
            at_unix_ms: before.at_unix_ms + 10 * 60 * 1_000,
            ..aged_pile(15, 0, 0)
        };
        assert_eq!(notice(&before, &after, WatchThresholds::default()), None);
    }

    #[test]
    fn a_branch_change_is_worth_knowing_she_knows() {
        let before = snapshot(3, 1);
        let after = WorkSnapshot {
            branch: "voice-fixes".into(),
            ..snapshot(3, 0)
        };
        assert_eq!(
            notice(&before, &after, WatchThresholds::default()),
            Some(Notice::BranchChanged {
                project: "Eevee".into(),
                from: "main".into(),
                to: "voice-fixes".into(),
            })
        );
    }

    #[test]
    fn a_broken_build_outranks_a_branch_change() {
        // At most one sentence, and it should be the one he would want first.
        let before = snapshot(3, 1);
        let after = WorkSnapshot {
            branch: "elsewhere".into(),
            tests_passing: Some(false),
            ..snapshot(3, 0)
        };
        assert!(matches!(
            notice(&before, &after, WatchThresholds::default()),
            Some(Notice::TestsBroke { .. })
        ));
    }

    #[test]
    fn two_different_projects_are_never_compared() {
        let eevee = snapshot(3, 1);
        let other = WorkSnapshot {
            project: "KAIRA".into(),
            tests_passing: Some(false),
            ..snapshot(3, 0)
        };
        assert_eq!(notice(&eevee, &other, WatchThresholds::default()), None);
    }

    #[test]
    fn she_keeps_the_part_of_a_failure_he_would_ask_about() {
        // The tail, not the head: a test runner prints its summary and its
        // failures last, and the first lines of `cargo test` are compilation
        // notices nobody has ever wanted read back to them.
        let output = "Compiling eevee-runtime v0.1.0\nFinished test profile\n                      test storyLocation::places_a_country ... FAILED\n                      assertion failed: Ghana was not found";
        let excerpt = failure_excerpt(output).expect("a real failure");
        assert!(excerpt.contains("storyLocation::places_a_country"));
        assert!(excerpt.contains("assertion failed"));
        assert!(!excerpt.contains("Compiling"), "{excerpt}");
    }

    #[test]
    fn a_long_failure_is_bounded_so_it_cannot_crowd_out_her_voice() {
        // This rides along in the session instructions on every turn. A full
        // failure log would displace the prompt that gives her a register,
        // which would fix one complaint by causing the one before it.
        let huge = "x".repeat(20_000);
        let excerpt = failure_excerpt(&huge).expect("non-empty");
        assert!(
            excerpt.chars().count() <= FAILURE_DETAIL_LIMIT,
            "{}",
            excerpt.len()
        );
    }

    #[test]
    fn nothing_worth_keeping_is_kept() {
        assert_eq!(failure_excerpt("   "), None);
        assert_eq!(failure_excerpt("Compiling eevee-runtime\nFinished"), None);
    }

    #[test]
    fn what_she_noticed_is_a_fact_rather_than_a_line_she_says() {
        // The observation is raw on purpose: the speech brief downstream asks
        // her what she makes of it, and that is where the character comes from.
        // A finished sentence here would be a canned saying, which the owner
        // ruled out explicitly.
        let observed = Notice::TestsBroke {
            project: "Eevee".into(),
        }
        .observed();
        assert!(observed.contains("Eevee"));
        assert!(observed.contains("now failing"));
    }
}
