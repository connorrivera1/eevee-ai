//! Whether this start is the same Eevee as last time, and what it cost.
//!
//! # Why she has to know
//!
//! The owner, after a week of reinstalls:
//!
//! > "Everytime I rebuild and reinstall, Eevee should be able to distinguish
//! > and tell 'I got an update, which means the workers I dispatched died, let
//! > me re-task them again without Connor's manual prompt'."
//!
//! Every install kills the app and replaces it, and the deputies she had in
//! flight go with it. From inside, that used to be indistinguishable from a
//! crash: jobs stopped, `resolve_orphans` marked them failed, the initiative
//! loop read "a job failed" and went off to investigate a machine that was
//! working perfectly. Meanwhile the work he had actually asked for was simply
//! gone, and the only way it came back was him noticing and asking again.
//!
//! One fact fixes all three: *the binary running now is not the binary that was
//! running last time*. It turns an unexplained failure into an explained one,
//! it tells her something worth saying out loud, and it is the only evidence
//! that justifies starting his work again without being asked.
//!
//! # Why the identity is the executable and not a version string
//!
//! Because a version string does not change when he rebuilds. He builds the
//! same version dozens of times a day; the whole event this module exists to
//! detect would be invisible to `CARGO_PKG_VERSION` alone. The bytes on disk
//! and their modification time DO change on every single build, which is
//! exactly the granularity he described — "everytime I rebuild and reinstall".
//!
//! The version rides along anyway, because it is the part he can read.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::deputy::{Deputy, NotRetried, Redispatch};

/// Which build of Eevee this is.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct BuildIdentity {
    /// The crate version, for the part of the answer he can read out.
    #[serde(default)]
    pub version: String,
    /// Size of the running executable.
    #[serde(default)]
    pub executable_bytes: u64,
    /// When that executable was written — that is, when it was built.
    #[serde(default)]
    pub built_at_unix_ms: u64,
}

impl BuildIdentity {
    /// The build running right now.
    ///
    /// `None` when the executable cannot be found or read, and that must stay
    /// an honest `None` rather than a default: an identity of zeroes would
    /// compare unequal to the last real one and report an update that never
    /// happened, on every start, forever.
    pub fn current() -> Option<Self> {
        Self::of(&std::env::current_exe().ok()?)
    }

    pub fn of(executable: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(executable).ok()?;
        let built_at_unix_ms = metadata
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        Some(Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            executable_bytes: metadata.len(),
            built_at_unix_ms,
        })
    }

    /// Whether this is a different build from the one that ran last time.
    ///
    /// Any difference counts. A rebuild of the same source produces a binary of
    /// a different size or a different timestamp, and if it somehow produced
    /// neither then nothing about the running code changed and calling it an
    /// update would be a lie.
    pub fn is_update_over(&self, previous: &Self) -> bool {
        self != previous
    }
}

/// What happened between the last time she was running and this one.
///
/// A first-class fact rather than a log line, because three separate things
/// need it and none of them can re-derive it: the conversation surface has to
/// be able to say it, the retry decision has to be justified by it, and the
/// initiative loop has to know that the failures it can see are explained.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RestartFacts {
    /// The one he asked for by name: this start follows a rebuild and reinstall.
    pub restarted_after_update: bool,
    pub previous_build: Option<BuildIdentity>,
    pub current_build: Option<BuildIdentity>,
    /// Jobs whose process was gone when she came back.
    pub jobs_lost: Vec<LostJob>,
    /// Jobs whose process outlived the app and was picked back up.
    ///
    /// Not a curiosity: a deputy runs in its own process group, so a reinstall
    /// genuinely leaves some of them working. Before the pid was recorded these
    /// were condemned along with the dead ones and their answers thrown away.
    pub jobs_readopted: usize,
    /// Work she started again herself, with no prompt from him.
    pub jobs_retasked: Vec<Redispatch>,
    /// Work she deliberately did not start again, and why.
    pub jobs_given_up: Vec<NotRetried>,
    pub noticed_at_unix_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LostJob {
    pub id: String,
    pub objective: String,
    /// True when he asked for it. The rest she started herself.
    pub his: bool,
}

impl From<&Deputy> for LostJob {
    fn from(job: &Deputy) -> Self {
        Self {
            id: job.id.clone(),
            objective: job.objective.clone(),
            his: !job.unprompted,
        }
    }
}

/// How long after a restart the fact is still worth carrying in her context.
///
/// Half an hour. Long enough that it is there when he first speaks to the build
/// he just installed — which is the entire point — and short enough that she is
/// not still explaining this morning's reinstall at dinner.
pub const RESTART_FACT_WINDOW_MS: u64 = 30 * 60_000;

impl RestartFacts {
    /// Whether there is anything here worth her knowing right now.
    pub fn worth_saying(&self, now_unix_ms: u64) -> bool {
        if !self.restarted_after_update
            && self.jobs_lost.is_empty()
            && self.jobs_retasked.is_empty()
            && self.jobs_given_up.is_empty()
        {
            // A restart with no interrupted work and no new build is true, and
            // not news.
            return false;
        }
        // A rebuild IS news, even when it interrupted nothing.
        //
        // This required lost work before it would say anything, so the clean
        // case — the one that happens every time a fix is installed and nothing
        // was in flight — was announced to nobody, and `fact_lines` already had
        // the sentence for it written and unreachable. The owner asked for
        // exactly this, 2026-08-08: "every time she notices that she's been
        // rebuilt she'll just say I got rebuilt, I had a reboot, I will
        // continue where I left off." The window below is what keeps it from
        // becoming a thing she mentions all evening.
        now_unix_ms.saturating_sub(self.noticed_at_unix_ms) < RESTART_FACT_WINDOW_MS
    }

    /// The facts, as facts.
    ///
    /// Deliberately not a sentence for her to say. Her words are trained, never
    /// written here — every attempt to hand her a line has produced an Eevee
    /// reading out a status block. What this owes her is what is true: what
    /// happened, what it killed, what she has already done about it. How that
    /// gets said to him is hers.
    pub fn fact_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(if self.restarted_after_update {
            "- She has just been rebuilt and reinstalled: the build running now is not the one \
             that was running a moment ago. This restart was his install, not a crash."
                .to_string()
        } else {
            "- Eevee restarted while background work was in flight. Finished worker envelopes \
             were recovered first; only unfinished work is listed here."
                .to_string()
        });
        if !self.jobs_lost.is_empty() {
            let listed = self
                .jobs_lost
                .iter()
                .map(|job| {
                    let whose = if job.his {
                        "he asked for"
                    } else {
                        "she started"
                    };
                    format!("  - {} ({whose} it)", job.objective)
                })
                .collect::<Vec<_>>()
                .join("\n");
            lines.push(format!(
                "- {} background job(s) were interrupted by that restart, part-done:\n{listed}",
                self.jobs_lost.len()
            ));
        }
        if !self.jobs_retasked.is_empty() {
            let listed = self
                .jobs_retasked
                .iter()
                .map(|retry| {
                    format!(
                        "  - {} (attempt {} of {}, replacing {})",
                        retry.objective,
                        retry.attempt,
                        crate::deputy::MAX_UPDATE_REDISPATCHES,
                        retry.previous_id
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            lines.push(format!(
                "- She has already handed {} of them to a fresh deputy, without being asked, and \
                 they are running now:\n{listed}",
                self.jobs_retasked.len()
            ));
        }
        if !self.jobs_given_up.is_empty() {
            let listed = self
                .jobs_given_up
                .iter()
                .map(|given_up| format!("  - {}: {}", given_up.objective, given_up.why))
                .collect::<Vec<_>>()
                .join("\n");
            lines.push(format!(
                "- She did NOT start these again, and he would have to ask:\n{listed}"
            ));
        }
        if self.jobs_readopted > 0 {
            lines.push(format!(
                "- {} legacy job(s) remain marked as surviving; no result transport is claimed \
                 reattached.",
                self.jobs_readopted
            ));
        }
        lines
    }

    /// The block that rides in her runtime context, or nothing.
    pub fn fact_block(&self, now_unix_ms: u64) -> Option<String> {
        if !self.worth_saying(now_unix_ms) {
            return None;
        }
        let lines = self.fact_lines();
        if lines.is_empty() {
            return None;
        }
        let heading = if self.restarted_after_update {
            "# The update he just installed"
        } else {
            "# Recovery after Eevee restarted"
        };
        Some(format!(
            "{heading}\n\
             He has not been told any of this yet, and it is about work of his that stopped. \
             Tell him, in your own words, at the first natural moment — do not wait to be \
             asked, and do not read this out as a list.\n{}",
            lines.join("\n")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(bytes: u64, built_at: u64) -> BuildIdentity {
        BuildIdentity {
            version: "0.1.0".into(),
            executable_bytes: bytes,
            built_at_unix_ms: built_at,
        }
    }

    #[test]
    fn a_rebuild_of_the_same_version_is_still_an_update() {
        // The case the whole module exists for, and the one a version string
        // cannot see: he builds `0.1.0` twenty times a day.
        let before = build(41_000_000, 1_000);
        let after = build(41_000_400, 2_000);
        assert!(after.is_update_over(&before));
        assert!(!after.is_update_over(&after));
    }

    #[test]
    fn the_running_binary_can_identify_itself() {
        // Reads the test binary, which is a real executable on disk — if this
        // cannot answer, neither can the app, and every start would be reported
        // as an update.
        let identity = BuildIdentity::current().expect("the running executable is readable");
        assert!(identity.executable_bytes > 0);
        assert!(identity.built_at_unix_ms > 0);
        assert!(!identity.version.is_empty());
    }

    #[test]
    fn an_unreadable_executable_reports_nothing_rather_than_zeroes() {
        // An identity of zeroes would compare unequal to the last real one and
        // announce an update that never happened, on every start, forever.
        assert!(BuildIdentity::of(Path::new("/nonexistent/eevee")).is_none());
    }

    fn after_an_update(now: u64) -> RestartFacts {
        RestartFacts {
            restarted_after_update: true,
            previous_build: Some(build(1, 1)),
            current_build: Some(build(2, 2)),
            jobs_lost: vec![LostJob {
                id: "deputy-1".into(),
                objective: "source the clips".into(),
                his: true,
            }],
            jobs_readopted: 0,
            jobs_retasked: vec![Redispatch {
                previous_id: "deputy-1".into(),
                new_id: "deputy-2".into(),
                objective: "source the clips".into(),
                specialist: None,
                attempt: 1,
                unprompted: false,
            }],
            jobs_given_up: Vec::new(),
            noticed_at_unix_ms: now,
        }
    }

    #[test]
    fn she_knows_the_install_killed_his_work_and_that_she_restarted_it() {
        let now = 1_800_000_000_000;
        let block = after_an_update(now).fact_block(now).expect("worth saying");
        assert!(block.contains("rebuilt and reinstalled"));
        assert!(block.contains("not a crash"));
        assert!(block.contains("source the clips"));
        assert!(block.contains("without being asked"));
        // Told to say it, never told what to say. Her words are trained.
        assert!(block.contains("in your own words"));
    }

    #[test]
    fn a_clean_rebuild_is_still_something_she_knows_about() {
        // This asserted the opposite — "true, and not worth a word, he
        // reinstalls her all day" — and the cost of that was the case he
        // actually complained about: the ordinary install, where nothing was
        // in flight, was the one restart announced to nobody, while
        // `fact_lines` already carried the sentence for it and could never
        // reach him. His instruction, 2026-08-08: "every time she notices that
        // she's been rebuilt she'll just say I got rebuilt, I had a reboot, I
        // will continue working where I left off."
        //
        // This is still a FACT and not a script — it tells her the build
        // changed under her, and she decides whether that is worth a sentence.
        // `RESTART_FACT_WINDOW_MS` is what stops a day of installs becoming a
        // day of announcements; it stops being carried half an hour later,
        // which the test below pins.
        let quiet = RestartFacts {
            jobs_lost: Vec::new(),
            jobs_retasked: Vec::new(),
            ..after_an_update(0)
        };
        assert!(quiet.worth_saying(0));
        let block = quiet.fact_block(0).expect("a rebuild is worth knowing");
        assert!(block.contains("rebuilt and reinstalled"));
        assert!(block.contains("not a crash"));

        // And a restart that neither updated her nor interrupted anything is
        // still silent — the guard did not simply go away.
        let nothing_happened = RestartFacts {
            restarted_after_update: false,
            jobs_lost: Vec::new(),
            jobs_retasked: Vec::new(),
            jobs_given_up: Vec::new(),
            ..after_an_update(0)
        };
        assert!(!nothing_happened.worth_saying(0));
        assert!(nothing_happened.fact_block(0).is_none());
    }

    #[test]
    fn an_ordinary_restart_reports_recovery_without_calling_it_an_update() {
        let crash = RestartFacts {
            restarted_after_update: false,
            ..after_an_update(0)
        };
        assert!(crash.worth_saying(0));
        let lines = crash.fact_lines().join("\n");
        assert!(lines.contains("Eevee restarted"));
        assert!(!lines.contains("rebuilt and reinstalled"));
    }

    #[test]
    fn it_stops_being_carried_once_it_is_old_news() {
        // Half an hour, so it is there when he first speaks to the build he
        // just installed, and gone by dinner.
        let now = 1_800_000_000_000;
        let facts = after_an_update(now);
        assert!(facts.worth_saying(now + RESTART_FACT_WINDOW_MS - 1));
        assert!(!facts.worth_saying(now + RESTART_FACT_WINDOW_MS + 1));
    }

    #[test]
    fn a_job_she_would_not_start_again_is_still_stated() {
        // The bounded half. He is entitled to know that something stopped and
        // stayed stopped, or the ceiling becomes a silent drop.
        let now = 1_800_000_000_000;
        let facts = RestartFacts {
            jobs_given_up: vec![NotRetried {
                previous_id: "deputy-9".into(),
                objective: "rebuild the index".into(),
                attempts: 2,
                why: "it has already been started again 2 times after an update".into(),
            }],
            ..after_an_update(now)
        };
        let block = facts.fact_block(now).expect("worth saying");
        assert!(block.contains("did NOT start these again"));
        assert!(block.contains("rebuild the index"));
        assert!(block.contains("he would have to ask"));
    }

    #[test]
    fn a_legacy_survivor_never_claims_its_result_transport_was_reattached() {
        let now = 1_800_000_000_000;
        let facts = RestartFacts {
            jobs_readopted: 2,
            ..after_an_update(now)
        };
        let block = facts.fact_block(now).expect("worth saying");
        assert!(block.contains("no result transport is claimed reattached"));
    }
}
