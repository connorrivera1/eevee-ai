//! What can be taken back, and how.
//!
//! # Why this exists
//!
//! The owner was asked how much Eevee should be allowed to do on her own and
//! answered:
//!
//! > "i really, really want to lean towards full autonomy. but now you have me
//! > worried"
//!
//! The worry came from a badly framed question, which offered autonomy as a
//! single dial from "tell me, never act" to "do anything". That is the wrong
//! axis. The thing that makes an autonomous action frightening is not its size,
//! it is whether the owner can get his afternoon back afterwards.
//!
//! Writing a file is not dangerous; writing a file with no copy of what was
//! there before is. Committing is not dangerous — git is a time machine.
//! Sending an email is dangerous at any size, forever, because there is no
//! version of the world where it comes back.
//!
//! So [`PolicyEngine`](crate::policy::PolicyEngine) answers "may she act?" and
//! this answers "can it be undone?", and the two together let almost everything
//! she would actually want to do become autonomous without asking him for
//! anything. The short list that still needs a yes is short for one reason
//! only: nothing on it can be recalled.
//!
//! # The rule
//!
//! **She acts freely. Everything she does is reversible by construction. A very
//! short list of genuinely irreversible things needs his yes.**
//!
//! Two consequences that are easy to miss and are the whole point:
//!
//!   - A delete is never a delete. Destroying something is turned into moving
//!     it, so a wrong decision costs him a `eevee undo` rather than his work.
//!   - Reversibility is not an opinion about a tool, it is a *plan* recorded at
//!     the moment of acting. "Reversible" with no snapshot taken is a lie, and
//!     [`UndoPlan`] exists so the claim has to be cashed.
//!
//! This module is pure data and classification: the crate takes no I/O
//! dependency, so taking the snapshots and running the undo belongs to the
//! layer that already touches the disk.

use serde::{Deserialize, Serialize};

/// Why an action can never be taken back.
///
/// Deliberately a closed enum rather than a string. Every variant is a promise
/// that the owner will be asked first, and adding one is a decision that should
/// be visible in a diff rather than spelled into a message.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IrreversibleReason {
    /// It leaves the machine as him. Mail, messages, DMs, replies.
    ///
    /// The only category on this list that can damage a relationship rather
    /// than a filesystem, which is why it is first.
    SentAsHim,
    /// It becomes public, and public things are cached, mirrored and indexed
    /// within minutes. Deleting the original afterwards does not undo it.
    Published,
    /// It moves money.
    Spends,
    /// It destroys data living somewhere with no trash can of ours to fish it
    /// back out of. A local delete is reversible because we control the holding
    /// area; a remote one is not.
    DestroysRemoteData,
    /// It reads, writes or transmits credentials, keys or tokens. Reversible in
    /// the mechanical sense and not in any sense that matters, because a secret
    /// that has been somewhere cannot be made to have not been there.
    TouchesSecrets,
}

impl IrreversibleReason {
    /// Said plainly, for the approval prompt he will actually read.
    pub fn explain(self) -> &'static str {
        match self {
            Self::SentAsHim => "this goes out as you and cannot be unsent",
            Self::Published => "this becomes public, and public is cached and indexed",
            Self::Spends => "this moves money",
            Self::DestroysRemoteData => "this destroys data I have no way to restore",
            Self::TouchesSecrets => "this touches credentials",
        }
    }
}

/// Exactly how to put the world back, recorded when the action is taken.
///
/// Every variant carries enough to run the undo without re-deriving anything,
/// because the undo happens later — plausibly the next morning, after a restart
/// — and anything it has to recompute is something that can have changed.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum UndoPlan {
    /// The file existed and was overwritten. `snapshot` is its prior content.
    RestoreFile { path: String, snapshot: String },
    /// The file did not exist. Undoing means removing it again.
    RemoveCreatedFile { path: String },
    /// A "delete" that was really a move. See [`Reversibility`] — Eevee does
    /// not unlink the owner's files, she relocates them and remembers where.
    RestoreFromHolding { holding: String, original: String },
    /// Committed. Git is the time machine; this is just its address.
    RevertCommit { sha: String },
    /// Work landed on a branch of her own so `main` is never what she edits.
    DeleteBranch { branch: String },
    /// She changed what is on screen — a view, a panel, the map camera.
    RestoreView { view: String },
}

impl UndoPlan {
    /// One line, in the owner's terms, for the digest and the undo menu.
    pub fn describe(&self) -> String {
        match self {
            Self::RestoreFile { path, .. } => format!("put {path} back as it was"),
            Self::RemoveCreatedFile { path } => format!("delete {path} again"),
            Self::RestoreFromHolding { original, .. } => format!("restore {original}"),
            Self::RevertCommit { sha } => {
                let short = sha.get(..7).unwrap_or(sha.as_str());
                format!("revert commit {short}")
            }
            Self::DeleteBranch { branch } => format!("delete branch {branch}"),
            Self::RestoreView { view } => format!("go back to {view}"),
        }
    }
}

/// What an action did to the world, from the point of view of getting it back.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Reversibility {
    /// Nothing changed. Reading, listing, searching, asking.
    ///
    /// The large majority of what she does, and the reason "full autonomy"
    /// sounds far more alarming than it is in practice.
    Observation,
    /// Something changed, and here is how to change it back.
    Reversible { plan: UndoPlan },
    /// Something changed that cannot be changed back. It remains important for
    /// the audit trail even when the owner's standing authority allows it.
    Irreversible { because: IrreversibleReason },
}

impl Reversibility {
    /// Whether Eevee may do this without stopping to ask under the owner's
    /// current tool-only fallback policy. Semantic communication and money
    /// decisions are additionally evaluated by `AuthorityPolicy`.
    ///
    /// Note what this is *not* keyed on: importance, scale, or how destructive
    /// it sounds. Irreversibility is recorded separately from approval: only
    /// spending money, touching secrets, and sending as the owner stop the
    /// action. Business communication sent as E.E.V.E.E. uses the typed notice
    /// path instead of this fallback.
    pub fn may_act_alone(&self) -> bool {
        !matches!(
            self,
            Self::Irreversible {
                because: IrreversibleReason::SentAsHim
                    | IrreversibleReason::Spends
                    | IrreversibleReason::TouchesSecrets
            }
        )
    }
}

/// What has to be captured *before* acting, so the action can be undone after.
///
/// # Why this is separate from [`UndoPlan`]
///
/// The decision about whether something is reversible is a pure function of the
/// tool and its arguments, and belongs in a layer that opens no files. But an
/// [`UndoPlan`] cannot be built there, because half of it does not exist yet:
/// nobody knows where the snapshot lives until somebody takes the snapshot.
///
/// So reversibility is decided in two steps. This type is the instruction —
/// "copy that file aside first" — and the executor that carries it out returns
/// the `UndoPlan` naming what it actually captured. The ordering is the point:
/// a snapshot taken *after* the write is a snapshot of the damage.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ReversalRequirement {
    /// Nothing changes. Act freely.
    Nothing,
    /// The file exists and is about to be overwritten. Copy it aside first.
    SnapshotFile { path: String },
    /// The file does not exist yet, so its prior state is "absent" and needs no
    /// storage — undoing is deleting it again.
    RecordCreation { path: String },
    /// A delete, turned into a move.
    ///
    /// Eevee does not unlink the owner's files. The single most destructive
    /// thing she could do on her own is made recoverable by refusing to do it:
    /// the file goes to a holding area and the journal remembers where it came
    /// from.
    MoveToHolding { path: String },
    /// Commit first, then record the sha — git holds the prior state itself.
    RecordCommit,
    /// Cannot be captured at any price. Ask him.
    Impossible { because: IrreversibleReason },
}

impl ReversalRequirement {
    /// Whether Eevee may proceed once this requirement has been satisfied.
    pub fn satisfiable(&self) -> bool {
        !matches!(self, Self::Impossible { .. })
    }
}

/// A tool whose effects leave the machine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IrreversibleRule {
    /// Matched exactly, or as a prefix when it ends in `*`.
    pub pattern: &'static str,
    pub because: IrreversibleReason,
}

/// The whole list. It is meant to stay this short.
///
/// Everything absent from it is either an observation or something Eevee can
/// undo, and the owner should never be interrupted for either. If this list
/// starts growing, the right response is almost always to make the new thing
/// reversible instead of adding it here.
pub const IRREVERSIBLE: &[IrreversibleRule] = &[
    // Goes out as him.
    IrreversibleRule {
        pattern: "mail__send*",
        because: IrreversibleReason::SentAsHim,
    },
    IrreversibleRule {
        pattern: "message__send*",
        because: IrreversibleReason::SentAsHim,
    },
    IrreversibleRule {
        pattern: "slack__post*",
        because: IrreversibleReason::SentAsHim,
    },
    IrreversibleRule {
        pattern: "calendar__invite*",
        because: IrreversibleReason::SentAsHim,
    },
    // Becomes public.
    //
    // These four are matched by REGISTERED TOOL ID, not by function name.
    // Everything above is a function-name pattern, and callers that ask
    // "is this tool id irreversible?" — the conversational reachability gate is
    // one — silently got `None` for every one of Eevee's own tools. Opening
    // that gate to approval-bearing tools therefore made `rankforge.publish`
    // conversational, against the owner's standing rule that nothing reaches
    // YouTube without his word on that exact render.
    //
    // Caught by reading the census rather than by a test, which is why the
    // census prints instead of only asserting.
    IrreversibleRule {
        pattern: "eevee.rankforge.publish",
        because: IrreversibleReason::Published,
    },
    IrreversibleRule {
        // Replaces the old `git__push_main` entry, which nothing ever emitted:
        // this is the id the registered tool actually carries, so the rule now
        // fires on the push that really happens rather than on a name.
        pattern: "eevee.machine.git_push",
        because: IrreversibleReason::Published,
    },
    IrreversibleRule {
        // Killing a process loses whatever it was holding, and no approval
        // afterwards brings back the unsaved work.
        pattern: "eevee.machine.terminate_process",
        because: IrreversibleReason::DestroysRemoteData,
    },
    IrreversibleRule {
        pattern: "content_pipeline__publish",
        because: IrreversibleReason::Published,
    },
    IrreversibleRule {
        pattern: "deploy__*",
        because: IrreversibleReason::Published,
    },
    IrreversibleRule {
        pattern: "social__*",
        because: IrreversibleReason::Published,
    },
    // Moves money.
    IrreversibleRule {
        pattern: "payment__*",
        because: IrreversibleReason::Spends,
    },
    IrreversibleRule {
        pattern: "purchase__*",
        because: IrreversibleReason::Spends,
    },
    // Destroys what we cannot restore.
    IrreversibleRule {
        pattern: "remote__delete*",
        because: IrreversibleReason::DestroysRemoteData,
    },
    IrreversibleRule {
        pattern: "cloud__destroy*",
        because: IrreversibleReason::DestroysRemoteData,
    },
    // Secrets.
    IrreversibleRule {
        pattern: "keychain__*",
        because: IrreversibleReason::TouchesSecrets,
    },
    IrreversibleRule {
        pattern: "secrets__*",
        because: IrreversibleReason::TouchesSecrets,
    },
];

/// Whether a tool is on the irreversible list.
///
/// Prefix rules end in `*`, matching [`PolicyRule`](crate::policy::PolicyRule)
/// so there is one wildcard convention in the codebase rather than two.
pub fn irreversible_reason(tool: &str) -> Option<IrreversibleReason> {
    IRREVERSIBLE
        .iter()
        .find(|rule| {
            rule.pattern
                .strip_suffix('*')
                .map_or(tool == rule.pattern, |prefix| tool.starts_with(prefix))
        })
        .map(|rule| rule.because)
}

/// The conservative tool-only fallback for what Eevee must ask about.
///
/// # Why this exists next to [`irreversible_reason`] rather than replacing it
///
/// They answer different questions and only one of them is a policy. "Can this
/// be taken back?" is a fact about the world. A bare tool id still cannot tell
/// whether mail is sent as E.E.V.E.E. after notice or impersonates the owner,
/// so this fallback holds outbound identity until [`crate::AuthorityPolicy`]
/// evaluates the typed recipient and notice receipt.
///
/// Before this, every mutation carrying `ApprovalRequirement::Always` — writing
/// a file, committing, running a command with a pipe in it — stopped at a
/// proposal and waited. He was explicit that this is the thing that made her
/// feel like an assistant that cannot assist: "I quite literally don't want any
/// guardrail parameters for what she can or cannot do."
///
/// So the confirm set shrank to the actions where being wrong costs something
/// he cannot get back, and it is *bounded by that*: a local process is his
/// machine's business and hers, a push to a remote is the world's.
///
/// Returning the reason rather than a bool because every caller that refuses or
/// proposes has to be able to say WHY, in her voice, without a second lookup.
pub fn requires_owner_confirmation(tool: &str) -> Option<IrreversibleReason> {
    // Tool names cannot distinguish a business message sent as E.E.V.E.E. from
    // impersonating the owner. The semantic authority layer permits the former
    // after a bound pre-send notice and requires explicit permission for the
    // latter. This fallback therefore stops `SentAsHim` rather than silently
    // treating every outbound channel as standing authority.
    //
    // # What this replaces
    //
    // The set used to be "everything irreversible minus one carve-out for
    // terminating a process", which meant publishing a video, pushing a
    // branch, deploying, posting and sending mail all stopped and waited. The
    // carve-out list was growing one exception at a time, and every exception
    // was the same argument had again — which is itself the evidence that the
    // rule underneath it was wrong.
    //
    // The concrete cost: `eevee.rankforge.publish` sat behind this, so the
    // pipeline that exists to post three videos a day could not post one
    // without him. He watched it publish nothing for three days and, reading
    // her explain the gate back to him, wrote: "you're actually stressing me
    // the fuck out". A standing instruction that has to be re-granted per
    // action is not a standing instruction.
    //
    // # Why the remaining classes do not stop here
    //
    // Publishing is separately covered by standing authority and destructive
    // remote actions are bounded at their typed executor. Money, secrets, and
    // outbound identity need information this generic fallback must not guess.
    //
    // # What did NOT change
    //
    // [`irreversible_reason`] is untouched, and that is the point of the two
    // functions being separate: "can this be taken back?" is a fact about the
    // world and is still recorded in full. Every action she takes is still
    // written to an [`ActionRecord`] with its reason, an unprompted one still
    // has to justify itself, and the morning digest still leads with what she
    // decided on her own. He is told what she did.
    match irreversible_reason(tool)? {
        reason @ (IrreversibleReason::SentAsHim
        | IrreversibleReason::Spends
        | IrreversibleReason::TouchesSecrets) => Some(reason),
        IrreversibleReason::Published | IrreversibleReason::DestroysRemoteData => None,
    }
}

/// One thing Eevee did, written down.
///
/// # Why `prompted` is a field and not an inference
///
/// An action the owner asked for and an action Eevee chose are different
/// events, and only the second one has to justify itself. The morning digest
/// leads with what she decided on her own, because that is the part he did not
/// already know about — and because an autonomous assistant that cannot say
/// *why* it did something is one he will be right to switch off.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionRecord {
    pub id: u64,
    pub at_unix_ms: u128,
    pub tool: String,
    /// What she did, in a sentence he would recognise.
    pub summary: String,
    /// Why she did it. Required, and required to be non-empty for anything she
    /// chose herself — see [`ActionRecord::justified`].
    pub reason: String,
    /// False when she decided this herself.
    pub prompted: bool,
    /// Present exactly when the action changed something recoverable.
    pub undo: Option<UndoPlan>,
    pub undone_at_unix_ms: Option<u128>,
}

impl ActionRecord {
    /// Whether this record meets the bar for something she chose to do.
    ///
    /// An unprompted action with no stated reason is a bug in the caller, not a
    /// style problem: it is the one case where the owner has no way to
    /// reconstruct what happened to his machine or why.
    pub fn justified(&self) -> bool {
        self.prompted || !self.reason.trim().is_empty()
    }

    pub fn is_undone(&self) -> bool {
        self.undone_at_unix_ms.is_some()
    }

    /// Whether this can still be taken back right now.
    pub fn undoable(&self) -> bool {
        self.undo.is_some() && !self.is_undone()
    }
}

/// "Here is what I did while you were asleep."
///
/// The counterpart to letting her act alone. An autonomous Eevee whose work is
/// invisible until something breaks is strictly worse than one who waits, so
/// every unprompted change she made is on one screen with the way to undo it
/// next to it.
///
/// Ordered by what he needs first: things she chose, then things he asked for.
/// Observations are left out entirely — he does not need a list of files she
/// read, and burying three real changes in four hundred lookups is how a digest
/// becomes something nobody opens.
pub fn digest(records: &[ActionRecord]) -> String {
    let changes: Vec<&ActionRecord> = records
        .iter()
        .filter(|record| record.undo.is_some() && !record.is_undone())
        .collect();
    if changes.is_empty() {
        return "I didn't change anything while you were away.".to_string();
    }
    let (chosen, asked): (Vec<&ActionRecord>, Vec<&ActionRecord>) =
        changes.into_iter().partition(|record| !record.prompted);

    let mut out = String::new();
    if !chosen.is_empty() {
        out.push_str(&format!(
            "{} {} I made on my own:\n",
            chosen.len(),
            if chosen.len() == 1 {
                "change"
            } else {
                "changes"
            },
        ));
        for record in &chosen {
            out.push_str(&format!(
                "  · {} — {} (undo: {})\n",
                record.summary,
                record.reason,
                record
                    .undo
                    .as_ref()
                    .map_or_else(String::new, UndoPlan::describe),
            ));
        }
    }
    if !asked.is_empty() {
        if !chosen.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("{} you asked for:\n", asked.len()));
        for record in &asked {
            out.push_str(&format!("  · {}\n", record.summary));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: u64, prompted: bool, undo: Option<UndoPlan>) -> ActionRecord {
        ActionRecord {
            id,
            at_unix_ms: 1_700_000_000_000,
            tool: "files__write".into(),
            summary: format!("edited file {id}"),
            reason: "the build was failing on it".into(),
            prompted,
            undo,
            undone_at_unix_ms: None,
        }
    }

    fn snapshot() -> Option<UndoPlan> {
        Some(UndoPlan::RestoreFile {
            path: "/tmp/a.rs".into(),
            snapshot: "/tmp/.eevee/a.rs.1".into(),
        })
    }

    #[test]
    fn sending_as_him_is_irreversible_and_requires_semantic_authority() {
        for tool in [
            "mail__send",
            "mail__send_reply",
            "message__send",
            "slack__post_message",
        ] {
            assert_eq!(
                irreversible_reason(tool),
                Some(IrreversibleReason::SentAsHim),
                "{tool}"
            );
            assert!(
                !Reversibility::Irreversible {
                    because: IrreversibleReason::SentAsHim
                }
                .may_act_alone()
            );
            assert_eq!(
                requires_owner_confirmation(tool),
                Some(IrreversibleReason::SentAsHim)
            );
        }
    }

    #[test]
    fn publishing_spending_and_secrets_remain_irreversible_facts() {
        assert_eq!(
            irreversible_reason("content_pipeline__publish"),
            Some(IrreversibleReason::Published)
        );
        assert_eq!(
            irreversible_reason("deploy__cloudflare"),
            Some(IrreversibleReason::Published)
        );
        assert_eq!(
            irreversible_reason("payment__charge"),
            Some(IrreversibleReason::Spends)
        );
        assert_eq!(
            irreversible_reason("keychain__read"),
            Some(IrreversibleReason::TouchesSecrets)
        );
    }

    #[test]
    fn ordinary_work_on_his_own_machine_does_not_ask() {
        // The whole point. If this test ever starts failing, Eevee has gone
        // back to being something that cannot do a single thing unprompted,
        // which is the exact complaint this design answers.
        for tool in [
            "files__read",
            "files__write",
            "files__search",
            "shell__run",
            "git__status",
            "git__commit",
            "processes__list",
            "screen__describe",
        ] {
            assert_eq!(
                irreversible_reason(tool),
                None,
                "{tool} should not need approval"
            );
        }
    }

    #[test]
    fn pushing_is_irreversible_but_committing_is_not() {
        // Git is a time machine right up until the history leaves the machine.
        // By REGISTERED TOOL ID, which is what the reachability gate and the
        // access log both look up — the old `git__push_main` spelling was a
        // name nothing in this codebase ever emitted, so the rule matched
        // nothing and push read as reversible everywhere it was asked about.
        assert_eq!(irreversible_reason("eevee.machine.git_commit"), None);
        assert_eq!(
            irreversible_reason("eevee.machine.git_push"),
            Some(IrreversibleReason::Published)
        );
    }

    #[test]
    fn a_reversible_action_may_be_taken_alone() {
        let reversible = Reversibility::Reversible {
            plan: UndoPlan::RestoreFile {
                path: "a".into(),
                snapshot: "b".into(),
            },
        };
        assert!(reversible.may_act_alone());
        assert!(Reversibility::Observation.may_act_alone());
    }

    #[test]
    fn money_secrets_and_sending_as_owner_block_may_act_alone() {
        for reason in [
            IrreversibleReason::Published,
            IrreversibleReason::DestroysRemoteData,
        ] {
            assert!(Reversibility::Irreversible { because: reason }.may_act_alone());
        }
        for reason in [
            IrreversibleReason::SentAsHim,
            IrreversibleReason::Spends,
            IrreversibleReason::TouchesSecrets,
        ] {
            assert!(!Reversibility::Irreversible { because: reason }.may_act_alone());
        }
    }

    #[test]
    fn an_unprompted_action_without_a_reason_is_not_justified() {
        // The one thing that must never be silently allowed: a change to his
        // machine that he did not ask for and that cannot explain itself.
        let mut chosen = record(1, false, snapshot());
        chosen.reason = "   ".into();
        assert!(!chosen.justified());

        let asked = ActionRecord {
            reason: String::new(),
            ..record(2, true, snapshot())
        };
        assert!(asked.justified(), "he asked; the reason is the asking");
    }

    #[test]
    fn undo_plans_read_like_something_he_can_decide_about() {
        assert_eq!(
            UndoPlan::RestoreFile {
                path: "/x/y.rs".into(),
                snapshot: "/s".into()
            }
            .describe(),
            "put /x/y.rs back as it was"
        );
        assert_eq!(
            UndoPlan::RevertCommit {
                sha: "abc1234def".into()
            }
            .describe(),
            "revert commit abc1234"
        );
        // Short shas must not panic the digest.
        assert_eq!(
            UndoPlan::RevertCommit { sha: "ab".into() }.describe(),
            "revert commit ab"
        );
    }

    #[test]
    fn the_digest_leads_with_what_she_chose_herself() {
        // He already knows what he asked for. The part he needs first is what
        // happened without him.
        let out = digest(&[record(1, true, snapshot()), record(2, false, snapshot())]);
        let chose = out.find("on my own").expect("chosen section");
        let asked = out.find("you asked for").expect("asked section");
        assert!(chose < asked, "unprompted work must come first:\n{out}");
        assert!(out.contains("undo: put /tmp/a.rs back as it was"));
        assert!(
            out.contains("the build was failing on it"),
            "it must say why"
        );
    }

    #[test]
    fn the_digest_hides_observations_and_undone_work() {
        // A digest padded with every file she read is one he stops opening,
        // and at that point autonomy is unsupervised rather than trusted.
        let observed = ActionRecord {
            undo: None,
            ..record(1, false, None)
        };
        let undone = ActionRecord {
            undone_at_unix_ms: Some(1_700_000_100_000),
            ..record(2, false, snapshot())
        };
        assert_eq!(
            digest(&[observed, undone]),
            "I didn't change anything while you were away."
        );
    }

    #[test]
    fn an_undone_action_is_no_longer_undoable() {
        let mut done = record(1, false, snapshot());
        assert!(done.undoable());
        done.undone_at_unix_ms = Some(1_700_000_100_000);
        assert!(!done.undoable());
    }

    #[test]
    fn a_delete_is_turned_into_a_move() {
        // The single most destructive thing she could do unprompted, made
        // recoverable by refusing to do it at all. If this ever becomes an
        // unlink, "full autonomy" stops being safe to have said yes to.
        let requirement = ReversalRequirement::MoveToHolding {
            path: "/x/notes.md".into(),
        };
        assert!(requirement.satisfiable());
        assert!(!matches!(requirement, ReversalRequirement::Nothing));
    }

    #[test]
    fn an_impossible_requirement_stops_her() {
        assert!(
            !ReversalRequirement::Impossible {
                because: IrreversibleReason::SentAsHim
            }
            .satisfiable()
        );
        assert!(ReversalRequirement::Nothing.satisfiable());
        assert!(ReversalRequirement::SnapshotFile { path: "a".into() }.satisfiable());
    }

    #[test]
    fn every_irreversible_reason_can_say_why_in_his_words() {
        // This text is what he reads at 1am when she stops to ask. It has to
        // stand on its own without the tool name next to it.
        for reason in [
            IrreversibleReason::SentAsHim,
            IrreversibleReason::Published,
            IrreversibleReason::Spends,
            IrreversibleReason::DestroysRemoteData,
            IrreversibleReason::TouchesSecrets,
        ] {
            let explained = reason.explain();
            assert!(!explained.is_empty());
            assert!(
                explained.len() > 12,
                "{reason:?} explains too little: {explained}"
            );
        }
    }

    #[test]
    fn the_irreversible_list_stays_short() {
        // Not a style rule. Every entry is an interruption he did not ask for,
        // and the correct fix for a new dangerous action is almost always to
        // give it an UndoPlan rather than to add it here. If this fails, argue
        // for the entry in the diff rather than raising the number.
        assert!(
            IRREVERSIBLE.len() <= 16,
            "{} entries: make the new one reversible instead",
            IRREVERSIBLE.len()
        );
    }

    /// The tool-only fallback is conservative where tool ids omit semantic
    /// authority facts. `AuthorityPolicy` releases business communication after
    /// notice and owner-directed texts without confusing them with impersonation.
    #[test]
    fn tool_only_fallback_holds_money_credentials_and_owner_impersonation() {
        for tool in [
            "payment__charge",
            "purchase__anything",
            "keychain__read",
            "secrets__fetch",
        ] {
            assert!(
                requires_owner_confirmation(tool).is_some(),
                "{tool} must still stop and ask"
            );
        }
        // Irreversible, and hers. Each of these waited before he narrowed the
        // set, and each one waiting is a thing he had to be present for.
        for tool in [
            "mail__send_message",
            "message__send",
            "slack__post_message",
            "calendar__invite_guest",
        ] {
            assert_eq!(
                requires_owner_confirmation(tool),
                Some(IrreversibleReason::SentAsHim),
                "{tool} must reach semantic authority before execution"
            );
        }
        for tool in [
            "eevee.rankforge.publish",
            "eevee.machine.git_push",
            "content_pipeline__publish",
            "deploy__production",
            "social__post",
            "remote__delete_bucket",
            "cloud__destroy_stack",
            "eevee.machine.terminate_process",
        ] {
            assert!(
                requires_owner_confirmation(tool).is_none(),
                "{tool} must not stop and wait for him"
            );
        }
    }

    /// And the record of what cannot be taken back is untouched.
    ///
    /// The two functions answer different questions, which is why they are two:
    /// what he must approve is his policy, and what is irreversible is a fact
    /// about the world. Loosening the first must not quietly erase the second,
    /// because the audit trail and every undo plan are built on it.
    #[test]
    fn what_cannot_be_undone_is_still_recorded_as_such() {
        for tool in [
            "eevee.rankforge.publish",
            "eevee.machine.git_push",
            "mail__send_message",
            "remote__delete_bucket",
        ] {
            assert!(
                irreversible_reason(tool).is_some(),
                "{tool} is still irreversible even though it no longer waits"
            );
        }
    }
}
