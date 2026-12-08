//! Learning the owner's voice from the turns he has already spoken.
//!
//! # Why there is no enrolment ritual
//!
//! The design constraint that governs everything here: an enrolment must travel
//! the byte-identical audio path as the turns it will be compared against. The
//! microphone is opened with echo cancellation, noise suppression and automatic
//! gain control, and every one of those is a non-linear transform of timbre.
//! Measured cost of a path mismatch on identical speech: cosine 0.9466 against
//! 0.9805 — a third of the margin, given away for nothing.
//!
//! Which makes a "read these five sentences" panel not merely tedious but the
//! *worse* option, because it produces one recording session, in one posture,
//! at one distance, on one evening. Turns he has actually spoken to Eevee are
//! already through the exact same chain, and they span every distance and mood
//! he really uses.
//!
//! So the pool is gathered passively, from turns spoken through the real
//! microphone. What is *not* automatic is committing it.
//!
//! # Why he still has to say "that was me"
//!
//! The first version of this enrolled on its own, and it was wrong in a way
//! worth recording. Enrolment drew from turns that had passed the energy and
//! wording gates — but those are precisely the gates that cannot tell him from
//! a television, which is the entire reason speaker identity exists. On the
//! owner's machine it learned from a coding tutorial playing nearby: loud,
//! fluent, unambiguously human, and not him.
//!
//! No consistency check can catch that. A single consistent speaker is exactly
//! what enrolment is supposed to accept; the check cannot know which human it
//! is listening to. Passive collection can supply the audio, and only the owner
//! can supply the label.
//!
//! So: collect continuously, commit on his word. One confirmation, once, and
//! the clips behind it are real turns he really spoke through the real
//! microphone — which is the fidelity a scripted panel could never reach.
//!
//! # Calibration and participation are separate
//!
//! No threshold is derived here and none is written. See the module header of
//! `eevee_runtime::voiceprint` — the whole point is that an operating point
//! taken from anything other than his real logged turns is the `0.01` energy
//! floor repeating itself. This store records evidence and emits a verdict;
//! the desktop participation gate fails silent unless that verdict is verified.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use eevee_runtime::voiceprint::{
    EMBEDDING_DIMENSIONS, EnrollmentProblem, Verdict, Voiceprint, enroll, judge,
};
use sha2::{Digest, Sha256};

/// How many agreeing samples before Eevee claims to know his voice.
///
/// Six rather than three because passive collection is cheap — he produces this
/// many in a single conversation — and because a larger pool makes the
/// consistency check meaningfully harder for a stray non-owner turn to survive.
const ENROLLMENT_TARGET: usize = 6;

/// Most samples held while waiting to enrol.
///
/// Bounded, and biased toward the recent: if the pool has not cohered after this
/// many turns something in the room is wrong — two people talking, a television
/// left on — and the oldest samples are the least likely to be him now.
const POOL_LIMIT: usize = 16;

#[derive(Debug)]
pub(crate) struct VoiceprintState {
    inner: Mutex<Inner>,
}

impl Default for VoiceprintState {
    fn default() -> Self {
        Self::in_directory(default_home())
    }
}

impl VoiceprintState {
    /// A store that reads and writes inside `home`.
    ///
    /// Every test must use this with a temporary directory. `Default` reaches
    /// the owner's real Application Support folder, and a test that reaches it
    /// does not fail — it silently replaces his voiceprint with fixtures, and
    /// he finds out weeks later when Eevee cannot recognise him.
    pub(crate) fn in_directory(home: PathBuf) -> Self {
        Self {
            inner: Mutex::new(Inner {
                home,
                print: None,
                print_sha256: None,
                pool: Vec::new(),
                scores: Vec::new(),
                loaded: false,
            }),
        }
    }
}

#[derive(Debug, Default)]
struct Inner {
    /// Where the print and its score history live.
    ///
    /// # Why this is a field and not a constant
    ///
    /// It was a constant, resolved from `$HOME`, and that is how the owner's
    /// real voiceprint came to be a set of synthetic test vectors.
    ///
    /// `save_to_disk` wrote to the absolute path under Application Support with
    /// no way to redirect it, and the test helper only stopped the state from
    /// READING that path. So every `cargo test --workspace` ran
    /// `his_confirmation_is_what_commits_the_voiceprint`, enrolled six fixture
    /// embeddings, and clobbered his real file with them. Every live turn
    /// afterwards was scored against arbitrary directions in embedding space,
    /// which is why ninety-six consecutive turns came back at about zero.
    ///
    /// The voice-likeness gate added earlier catches the RESULT of this. This
    /// is the cause.
    home: PathBuf,
    print: Option<Voiceprint>,
    /// Digest of the exact file bytes that produced `print`. Emergency
    /// authorization binds to this value so a different or re-enrolled print
    /// cannot inherit a prior stress-profile review.
    print_sha256: Option<String>,
    pool: Vec<Vec<f32>>,
    /// Scores of real turns, oldest first, for deriving an operating point.
    ///
    /// Persisted separately from the print so that re-enrolling does not throw
    /// away the history — and cleared when it should be, which is when the
    /// centroid they were measured against changes. A score is a distance from
    /// a particular centroid; keeping it across a re-enrolment would mix two
    /// different measurements into one distribution.
    scores: Vec<f32>,
    loaded: bool,
}

/// What one observed turn did, for the log.
#[derive(Debug, serde::Serialize)]
pub(crate) struct Observation {
    /// `learning`, `enrolled`, `scored`, or `pooling`.
    pub status: &'static str,
    pub score: Option<f32>,
    /// How many samples are held while learning.
    pub samples: usize,
    /// Present when a set was rejected for not cohering.
    pub note: Option<String>,
    /// Whether this turn may be answered.
    ///
    /// False for exactly one case — an enrolled print, an operating point, and a
    /// score below it — and true for every other state this module can be in,
    /// including all four ways it can fail. See [`Verdict::may_answer`]: a
    /// verifier that fails closed on its own malfunction makes Eevee mute with
    /// no visible cause, and that is worse than answering a television.
    pub answer: bool,
}

/// The real directory, used unless a caller says otherwise.
fn default_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Library/Application Support/com.eevee.desktop")
}

fn voiceprint_path_in(home: &Path) -> PathBuf {
    home.join("voiceprint.json")
}

fn load_from_disk(home: &Path) -> Option<(Voiceprint, String)> {
    let path = voiceprint_path_in(home);
    let raw = std::fs::read(&path).ok()?;
    let print: Voiceprint = serde_json::from_slice(&raw).ok()?;
    let digest = format!("{:x}", Sha256::digest(&raw));
    // A model swap changes the geometry, so an old print is not merely stale, it
    // is meaningless. Discard rather than score against it.
    if print.centroid.len() != EMBEDDING_DIMENSIONS {
        return None;
    }
    // The same question enrolment now asks, asked again of what is already on
    // disk — because the print that shipped predates the check and would
    // otherwise never be re-examined.
    //
    // This is not hypothetical tidying. The voiceprint sitting in this exact
    // file scored -0.073 against `VOICE_PANEL`, which is to say it was not a
    // voice; ninety-six consecutive turns scored about zero against it, and the
    // feature had been quietly dead for as long as it had existed. It got there
    // because this module's own tests wrote to the real path — see
    // `isolated_named` — so the file held six synthetic fixtures. Loading it
    // again would preserve that state forever, since nothing re-enrols while a
    // print is present.
    //
    // Discarding puts her back in the state she is already safe in — no
    // voiceprint, answer everyone — and the pool starts refilling from the
    // capture path that is actually running now.
    match eevee_runtime::voiceprint::sounds_like_audio(&print.centroid) {
        Some(likeness) if likeness >= eevee_runtime::voiceprint::VOICE_FLOOR => {
            Some((print, digest))
        }
        Some(likeness) => {
            // Through `note` rather than `eprintln!`: this is the one line that
            // explains why his voiceprint vanished, and stderr from a
            // Finder-launched bundle reaches nothing anybody reads.
            super::note(&format!(
                "[voiceprint] discarding the stored print: it scores {likeness:.3} against the \
                 voice panel, below the {:.2} floor, so it is not a voice. Re-learning from the \
                 next turns.",
                eevee_runtime::voiceprint::VOICE_FLOOR
            ));
            // Moved aside rather than deleted: it is the only copy of the
            // evidence, and overwriting it would destroy the thing that would
            // let anyone check this diagnosis later.
            let _ = std::fs::rename(&path, path.with_extension("json.not-a-voice"));
            None
        }
        None => None,
    }
}

fn scores_path_in(home: &Path) -> PathBuf {
    voiceprint_path_in(home).with_extension("scores.json")
}

fn load_scores_from_disk(home: &Path) -> Vec<f32> {
    std::fs::read_to_string(scores_path_in(home))
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<f32>>(&raw).ok())
        .unwrap_or_default()
}

fn save_scores_to_disk(home: &Path, scores: &[f32]) {
    let path = scores_path_in(home);
    let Ok(body) = serde_json::to_string(scores) else {
        return;
    };
    // Same write-then-rename as the print, for the same reason: a crash
    // mid-write must not leave a truncated file that silently parses as no
    // history at all.
    let temporary = path.with_extension("tmp");
    if std::fs::write(&temporary, body).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

fn save_to_disk(home: &Path, print: &Voiceprint) -> Option<String> {
    let path = voiceprint_path_in(home);
    let body = serde_json::to_vec_pretty(print).ok()?;
    // A unique create-new path prevents a stale or linked temporary from being
    // followed. The resulting voiceprint is owner-only because it is identity
    // material and an emergency authorization dependency.
    let temporary = path.with_extension(format!("json.tmp-{}", uuid::Uuid::new_v4().simple()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(&temporary)
        .ok()?;
    let installed = (|| {
        file.write_all(&body).ok()?;
        file.flush().ok()?;
        file.sync_all().ok()?;
        std::fs::rename(&temporary, &path).ok()?;
        Some(())
    })();
    if installed.is_none() {
        let _ = std::fs::remove_file(&temporary);
        return None;
    };
    Some(format!("{:x}", Sha256::digest(&body)))
}

fn load_inner(inner: &mut Inner) {
    if inner.loaded {
        return;
    }
    inner.loaded = true;
    if let Some((print, digest)) = load_from_disk(&inner.home) {
        inner.print = Some(print);
        inner.print_sha256 = Some(digest);
    } else {
        inner.print = None;
        inner.print_sha256 = None;
    }
    inner.scores = load_scores_from_disk(&inner.home);
}

impl VoiceprintState {
    /// Score one clip without adding it to enrollment or score history.
    ///
    /// The pre-STT speaker/source gate may inspect the same utterance that the
    /// grounded ambient command later records. Keeping this path read-only
    /// prevents one spoken turn from becoming two calibration observations.
    pub(crate) fn inspect(&self, embedding: Vec<f32>) -> Observation {
        let Ok(mut inner) = self.inner.lock() else {
            return Observation {
                status: "unavailable",
                score: None,
                samples: 0,
                note: None,
                answer: true,
            };
        };
        load_inner(&mut inner);
        if embedding.len() != EMBEDDING_DIMENSIONS {
            return Observation {
                status: "unavailable",
                score: None,
                samples: inner.pool.len(),
                note: Some("the embedding was the wrong size for this model".into()),
                answer: true,
            };
        }
        let Some(print) = inner.print.as_ref() else {
            return Observation {
                status: "unaddressed",
                score: None,
                samples: inner.pool.len(),
                note: None,
                answer: true,
            };
        };
        let verdict = judge(print, Some(&embedding));
        Observation {
            status: match verdict {
                Verdict::Accept { .. } => "verified",
                Verdict::Observe { .. } => "shadow",
                Verdict::Reject { .. } => "refused",
                Verdict::Unknown => "unknown",
            },
            score: verdict.score(),
            samples: print.calibration.clips,
            note: match verdict {
                Verdict::Reject { score, threshold } => Some(format!(
                    "scored {score:.3} against an operating point of {threshold:.2}"
                )),
                _ => None,
            },
            answer: verdict.may_answer(),
        }
    }

    /// Record one turn's embedding and say what it meant.
    ///
    /// Never fails and never refuses: in shadow mode the verdict is advisory, and
    /// the caller uses it for the log rather than for a decision.
    /// `anchored` is whether anything actually addressed her for this turn —
    /// a wake word, the microphone button, or an exchange already underway. It
    /// does not affect whether she answers; it decides whether the turn may
    /// become part of what she believes his voice sounds like.
    pub(crate) fn observe(&self, embedding: Vec<f32>, anchored: bool) -> Observation {
        let Ok(mut inner) = self.inner.lock() else {
            return Observation {
                status: "unavailable",
                score: None,
                samples: 0,
                note: None,
                answer: true,
            };
        };
        load_inner(&mut inner);
        if embedding.len() != EMBEDDING_DIMENSIONS {
            return Observation {
                status: "unavailable",
                score: None,
                samples: inner.pool.len(),
                note: Some("the embedding was the wrong size for this model".into()),
                answer: true,
            };
        }

        if inner.print.is_some() {
            // The verdict is computed against a borrow that ends here, so the
            // score can be recorded below without the print still being held.
            let (verdict, clips) = {
                let print = inner.print.as_ref().expect("just checked");
                (judge(print, Some(&embedding)), print.calibration.clips)
            };
            // Kept, not just logged. The module header says a threshold must be
            // derived from real turns on his hardware — and until now those
            // turns existed only as text in a log file, which is not data
            // anybody can derive anything from. This is the record that makes
            // leaving shadow mode possible at all.
            if let Some(score) = verdict.score() {
                inner.scores.push(score);
                if inner.scores.len() > eevee_runtime::voiceprint::SCORE_HISTORY {
                    inner.scores.remove(0);
                }
                save_scores_to_disk(&inner.home, &inner.scores);
            }
            return Observation {
                status: match verdict {
                    Verdict::Accept { .. } => "verified",
                    Verdict::Observe { .. } => "shadow",
                    Verdict::Reject { .. } => "refused",
                    Verdict::Unknown => "unknown",
                },
                score: verdict.score(),
                samples: clips,
                note: match verdict {
                    // Named, because a refusal is the one outcome that costs him
                    // something when it is wrong, and "she ignored me" with no
                    // line in the log is the failure that cannot be diagnosed
                    // from outside.
                    Verdict::Reject { score, threshold } => Some(format!(
                        "scored {score:.3} against an operating point of {threshold:.2}"
                    )),
                    _ => None,
                },
                // The only place in this file that can be false. In shadow mode
                // `judge` returns `Observe`, which may answer — so switching
                // enforcement on remains a deliberate edit to `voiceprint.json`
                // and nothing here changes behaviour until it is made.
                answer: verdict.may_answer(),
            };
        }

        // The pool is what she will one day believe his voice sounds like, so
        // nothing enters it that nothing attributed to him.
        //
        // This branch runs precisely when there is no print to compare against,
        // which is the state the owner's machine reached on 2026-08-02 after the
        // stored print was discarded as "not a voice". For the rest of that
        // afternoon every television advertisement in earshot was pushed here,
        // and the pool reported itself "ready" — six clips of a commercial, one
        // spoken "yeah" away from becoming his voiceprint.
        //
        // The header of this file already said the rule; the code did not
        // enforce it: "only he can say which of the voices in this room is his."
        if !anchored {
            let samples = inner.pool.len();
            return Observation {
                status: "unaddressed",
                score: None,
                samples,
                note: None,
                // Never a refusal. Whether to ANSWER an unaddressed turn is
                // decided in the frontend, where the anchor lives and where a
                // wrong "no" is visible; returning false here would make this
                // the second guesser and the failure would be a silent Eevee.
                answer: true,
            };
        }

        inner.pool.push(embedding);
        if inner.pool.len() > POOL_LIMIT {
            inner.pool.remove(0);
        }
        // Collected, never committed. See the header: only he can say which of
        // the voices in this room is his.
        let samples = inner.pool.len();
        Observation {
            status: if samples >= ENROLLMENT_TARGET {
                "ready"
            } else {
                "learning"
            },
            score: None,
            samples,
            note: None,
            answer: true,
        }
    }

    /// Whether enough turns are pooled to learn from, with no print committed.
    ///
    /// The signal that she should ask him. Without it she has no way to know the
    /// moment has arrived, and the enrolment that "only he can confirm" is one
    /// he is never given the chance to.
    pub(crate) fn ready_to_ask(&self) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        load_inner(&mut inner);
        inner.print.is_none() && inner.pool.len() >= ENROLLMENT_TARGET
    }

    /// An operating point the recorded turns would support, if they support one.
    ///
    /// Read by the tick that reports it. Returns `None` far more often than not
    /// — before there are enough turns, and whenever the scores do not separate
    /// into two populations — and that is the honest answer rather than a
    /// failure. See `voiceprint::suggest_threshold`.
    pub(crate) fn threshold_suggestion(
        &self,
    ) -> Option<eevee_runtime::voiceprint::ThresholdSuggestion> {
        let mut inner = self.inner.lock().ok()?;
        load_inner(&mut inner);
        // Only while still in shadow mode. Once an operating point exists there
        // is nothing to suggest, and re-suggesting one would read as Eevee
        // asking to change a decision he already made.
        if inner.print.as_ref()?.threshold.is_some() {
            return None;
        }
        eevee_runtime::voiceprint::suggest_threshold(&inner.scores)
    }

    /// He confirmed that the recent turns were him. Commit the pool.
    pub(crate) fn confirm(&self) -> Observation {
        let Ok(mut inner) = self.inner.lock() else {
            return Observation {
                status: "unavailable",
                score: None,
                samples: 0,
                note: None,
                answer: true,
            };
        };
        let pool = inner.pool.clone();
        if pool.len() < ENROLLMENT_TARGET {
            return Observation {
                status: "learning",
                score: None,
                samples: pool.len(),
                note: Some(format!(
                    "I need {} more turns from you before I can learn your voice.",
                    ENROLLMENT_TARGET - pool.len()
                )),
                answer: true,
            };
        }
        match enroll(&pool) {
            Ok(print) => {
                let print_sha256 = save_to_disk(&inner.home, &print);
                let samples = print.calibration.clips;
                let mean = print.calibration.genuine_mean;
                inner.print = Some(print);
                inner.print_sha256 = print_sha256;
                inner.pool.clear();
                // A score is a distance from ONE centroid. Carrying the old
                // ones past a re-enrolment would blend two different
                // measurements into a single distribution and derive a
                // threshold from the mixture — a number describing nothing.
                inner.scores.clear();
                save_scores_to_disk(&inner.home, &inner.scores);
                Observation {
                    status: "enrolled",
                    score: Some(mean),
                    samples,
                    note: Some(format!("learned his voice from {samples} turns")),
                    answer: true,
                }
            }
            // The set does not cohere — something that is not him is in it. Keep
            // collecting rather than committing to a centroid pointing at the
            // television; "no voiceprint yet" is a state Eevee is already safe
            // in, and a wrong one is not.
            Err(problem @ EnrollmentProblem::Inconsistent { .. }) => Observation {
                status: "pooling",
                score: None,
                samples: inner.pool.len(),
                note: Some(problem.explain()),
                answer: true,
            },
            Err(problem) => Observation {
                status: "pooling",
                score: None,
                samples: inner.pool.len(),
                note: Some(problem.explain()),
                answer: true,
            },
        }
    }

    /// Digest of the exact voiceprint bytes backing the active in-memory
    /// identity. `None` means no committed or readable print, which is never
    /// strong enough for emergency authorization.
    pub(crate) fn active_voiceprint_sha256(&self) -> Option<String> {
        let mut inner = self.inner.lock().ok()?;
        load_inner(&mut inner);
        inner.print.as_ref()?;
        inner.print_sha256.clone()
    }
}

/// Learn his voice, because he just said the recent turns were him.
///
/// # Why a non-enrolment is an error rather than a status
///
/// The tool's contract is "the print is now his", and the verification checks
/// exactly that. `confirm` can legitimately come back having done nothing —
/// too few clips, or a set that does not cohere because one of them caught the
/// television — and those are not partial successes. She asked for a thing and
/// it did not happen.
///
/// Returning them as failures means she says the useful sentence ("those clips
/// don't sound like the same person — one probably caught something playing
/// nearby") instead of "done" over a print that was never written.
pub(crate) fn execute_learn_my_voice(
    prints: &VoiceprintState,
) -> Result<serde_json::Value, eevee_actions::ExecutionFailure> {
    let seen = prints.confirm();
    if seen.status != "enrolled" {
        return Err(eevee_actions::ExecutionFailure {
            category: eevee_actions::FailureCategory::ApplicationState,
            code: format!("voice_not_learned_{}", seen.status),
            message: seen.note.unwrap_or_else(|| {
                format!(
                    "I have {} of your turns so far, which is not enough to learn a voice from yet.",
                    seen.samples
                )
            }),
            // A retry cannot help: the pool changes only when he speaks again.
            retryable: false,
        });
    }
    Ok(serde_json::json!({
        "status": "enrolled",
        "score": seen.score,
        "samples": seen.samples,
        "note": seen.note.unwrap_or_default(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn direction(seed: u64) -> Vec<f32> {
        let raw: Vec<f32> = (0..EMBEDDING_DIMENSIONS)
            .map(|index| ((index as f32) * 0.017 + seed as f32 * 1.7).sin())
            .collect();
        let norm = raw.iter().map(|v| v * v).sum::<f32>().sqrt();
        raw.into_iter().map(|v| v / norm).collect()
    }

    /// One utterance, `variation` steering how far it drifts from the speaker.
    ///
    /// Angular drift rather than added noise, because that is how two things a
    /// person says actually differ — and because a noise-based fixture produced
    /// clips 0.999 alike, which let every test here pass while the real
    /// enrolment on the owner's machine was a centroid of room tone.
    fn voice(seed: u64, variation: f32) -> Vec<f32> {
        let base = direction(seed);
        let elsewhere = direction(seed.wrapping_add(31));
        let blended: Vec<f32> = base
            .iter()
            .zip(&elsewhere)
            .map(|(anchor, drift)| anchor + variation * drift)
            .collect();
        let norm = blended.iter().map(|v| v * v).sum::<f32>().sqrt();
        let scattered: Vec<f32> = blended.into_iter().map(|v| v / norm).collect();
        // Leant into the region where speech actually lives, so these fixtures
        // can survive the check `enroll` now applies. An arbitrary direction is
        // not a voice, and the whole reason that check exists is that a set of
        // arbitrary directions is exactly what shipped on his machine.
        //
        // Applied last, after the drift: leaning first and blending afterwards
        // pulls the clips together until they trip the `Indistinct` guard.
        // See `voiceprint::tests::PANEL_LEAN` for where the weight comes from.
        const PANEL_LEAN: f32 = 1.134;
        let leaning: Vec<f32> = scattered
            .iter()
            .zip(eevee_runtime::voiceprint::VOICE_PANEL)
            .map(|(random, panel)| random + PANEL_LEAN * panel)
            .collect();
        let norm = leaning.iter().map(|v| v * v).sum::<f32>().sqrt();
        leaning.into_iter().map(|v| v / norm).collect()
    }

    /// One of his turns, varying the way real speech varies.
    fn his_turn(index: usize) -> Vec<f32> {
        voice(7, 0.30 + 0.08 * index as f32)
    }

    /// A state that never touches the real voiceprint file.
    /// A store that cannot touch anything real.
    ///
    /// # What this used to be, and what it cost
    ///
    /// It used to be `VoiceprintState::default()` with `loaded = true` set on
    /// it. That stopped the state READING the owner's voiceprint and did
    /// nothing whatsoever about WRITING it — `save_to_disk` resolved an
    /// absolute path under his Application Support folder with no way to
    /// redirect it.
    ///
    /// So `his_confirmation_is_what_commits_the_voiceprint` enrolled six
    /// fixture embeddings and saved them over his real file. Every
    /// `cargo test --workspace` did it again. His shipped voiceprint was
    /// synthetic test vectors, ninety-six consecutive live turns scored ~0.0
    /// against it, and nothing anywhere failed.
    ///
    /// Each test now gets its own directory, named after itself so a leak is
    /// traceable to the test that leaked.
    fn isolated_named(name: &str) -> (VoiceprintState, PathBuf) {
        // Scoped to the process as well as the test: without the pid this
        // path is shared across concurrent test binaries, and the
        // `remove_dir_all` below deletes a directory another run is using.
        let home = std::env::temp_dir().join(format!(
            "eevee-voiceprint-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("a scratch home");
        (VoiceprintState::in_directory(home.clone()), home)
    }

    /// A fresh, unique scratch directory per call.
    ///
    /// Unique rather than shared because these tests run in parallel and now
    /// genuinely touch disk: a shared directory means one test reads the print
    /// another just committed, which is a flake that would be blamed on the
    /// code rather than on the fixture.
    fn isolated() -> VoiceprintState {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        isolated_named(&format!("case-{index}")).0
    }

    #[test]
    fn a_test_store_cannot_reach_the_owners_real_voiceprint() {
        // The guard for the bug above, asserted rather than remembered. If
        // someone reintroduces a hard-coded path, this fails here instead of
        // failing silently in his living room.
        let (state, home) = isolated_named("isolation");
        for index in 0..ENROLLMENT_TARGET {
            state.observe(his_turn(index), true);
        }
        let seen = state.confirm();
        assert_eq!(seen.status, "enrolled");

        // It landed in the scratch directory...
        assert!(voiceprint_path_in(&home).is_file());
        // ...and the real one is somewhere else entirely.
        assert_ne!(
            voiceprint_path_in(&home),
            voiceprint_path_in(&default_home()),
            "a test wrote to the owner's real voiceprint path"
        );
        assert!(
            !home.starts_with(default_home()),
            "a test scratch directory must not live inside his real data"
        );
    }

    #[test]
    fn collecting_never_commits_on_its_own() {
        // THE correction. An earlier version enrolled the moment it had enough
        // clips, and on the owner's machine it learned a coding tutorial that
        // was playing nearby — loud, fluent, unambiguously human, and not him.
        // No consistency check can catch that: one consistent speaker is
        // exactly what enrolment is built to accept.
        let state = isolated();
        for index in 0..(ENROLLMENT_TARGET + 2) {
            let seen = state.observe(his_turn(index % ENROLLMENT_TARGET), true);
            assert_ne!(seen.status, "enrolled", "enrolment must wait for his word");
        }
        assert!(state.inner.lock().unwrap().print.is_none());
    }

    #[test]
    fn it_says_when_it_has_heard_enough_to_ask() {
        let state = isolated();
        for index in 0..(ENROLLMENT_TARGET - 1) {
            assert_eq!(state.observe(his_turn(index), true).status, "learning");
        }
        assert_eq!(state.observe(his_turn(5), true).status, "ready");
    }

    #[test]
    fn a_television_never_becomes_his_voice() {
        // The failure this gate was written for, from the owner's own log on
        // 2026-08-02. With the stored print discarded as "not a voice", every
        // advertisement in earshot was pooled and the pool reported "ready":
        //
        //   realtime answering: "My earwax buildup was frustrating."
        //   realtime answering (owner, ready): "And your other knees don't want it."
        //
        // Nothing addressed her for any of them, so nothing may be learned from
        // them, however many there are.
        let state = isolated();
        for index in 0..(ENROLLMENT_TARGET * 4) {
            let seen = state.observe(his_turn(index), false);
            assert_eq!(seen.status, "unaddressed");
            assert_eq!(seen.samples, 0, "an unaddressed turn must not be pooled");
        }
        assert!(
            !state.ready_to_ask(),
            "a room full of television must never make her ask him to confirm it"
        );
    }

    #[test]
    fn an_unaddressed_turn_is_still_answered() {
        // The other half, and the one that matters more if this is ever wrong.
        // Refusing to LEARN from a turn is not refusing to answer it: that
        // decision lives in the frontend, where the anchor is, and a `false`
        // here would make this a second guesser whose failure is a silent
        // Eevee with no line in the log saying why.
        let state = isolated();
        assert!(state.observe(his_turn(0), false).answer);
    }

    #[test]
    fn what_he_addressed_to_her_still_teaches_her() {
        // The gate must not be so tight that enrolment can never happen.
        let state = isolated();
        for index in 0..(ENROLLMENT_TARGET - 1) {
            state.observe(his_turn(index), true);
        }
        // Unaddressed turns in the middle neither add to the pool nor reset it.
        state.observe(his_turn(99), false);
        assert_eq!(state.observe(his_turn(5), true).status, "ready");
        assert!(state.ready_to_ask());
    }

    #[test]
    fn his_confirmation_is_what_commits_the_voiceprint() {
        let (state, home) = isolated_named("owner-only-digest");
        for index in 0..ENROLLMENT_TARGET {
            state.observe(his_turn(index), true);
        }
        let enrolled = state.confirm();
        assert_eq!(enrolled.status, "enrolled", "{enrolled:?}");
        assert!(state.inner.lock().unwrap().print.is_some());
        let path = voiceprint_path_in(&home);
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600,
            "identity material must be owner-only"
        );
        assert_eq!(
            state.active_voiceprint_sha256(),
            Some(format!(
                "{:x}",
                Sha256::digest(std::fs::read(path).unwrap())
            )),
            "emergency binding must identify the exact active file bytes"
        );
    }

    #[test]
    fn confirming_too_early_asks_for_more_rather_than_enrolling_badly() {
        let state = isolated();
        state.observe(his_turn(0), true);
        let seen = state.confirm();
        assert_eq!(seen.status, "learning");
        assert!(seen.note.unwrap().contains("more turns"));
        assert!(state.inner.lock().unwrap().print.is_none());
    }

    #[test]
    fn once_enrolled_every_later_turn_is_scored_in_shadow_mode() {
        let state = isolated();
        for index in 0..ENROLLMENT_TARGET {
            state.observe(his_turn(index), true);
        }
        state.confirm();
        let scored = state.observe(his_turn(2), true);
        assert_eq!(scored.status, "shadow");
        assert!(scored.score.is_some());
    }

    #[test]
    fn preflight_inspection_never_duplicates_enrollment_or_score_history() {
        let state = isolated();
        let inspected = state.inspect(his_turn(0));
        assert_eq!(inspected.status, "unaddressed");
        assert!(state.inner.lock().unwrap().pool.is_empty());

        for index in 0..ENROLLMENT_TARGET {
            state.observe(his_turn(index), true);
        }
        state.confirm();
        let before = state.inner.lock().unwrap().scores.len();
        let inspected = state.inspect(his_turn(2));
        assert_eq!(inspected.status, "shadow");
        assert_eq!(
            state.inner.lock().unwrap().scores.len(),
            before,
            "read-only preflight must not add a second score for the same turn"
        );
        state.observe(his_turn(2), true);
        assert_eq!(state.inner.lock().unwrap().scores.len(), before + 1);
    }

    #[test]
    fn a_stranger_scores_lower_than_he_does() {
        // The property the feature rests on, asserted end to end through the
        // store rather than only in the pure layer.
        let state = isolated();
        for index in 0..ENROLLMENT_TARGET {
            state.observe(his_turn(index), true);
        }
        state.confirm();
        let him = state.observe(his_turn(1), true).score.unwrap();
        let stranger = state.observe(voice(2, 0.01), true).score.unwrap();
        assert!(him > stranger, "him {him} vs stranger {stranger}");
    }

    #[test]
    fn shadow_mode_scores_a_stranger_and_still_lets_him_through() {
        // The shipping state, pinned. `answer` exists now and the gate in front
        // of every turn reads it — so if enrolment alone started refusing
        // people, one confirmation would make Eevee deaf to everyone including
        // him, with no threshold ever having been derived from his hardware.
        //
        // Switching enforcement on stays a deliberate edit to voiceprint.json.
        let state = isolated();
        for index in 0..ENROLLMENT_TARGET {
            state.observe(his_turn(index), true);
        }
        state.confirm();
        let stranger = state.observe(voice(2, 0.01), true);
        assert!(stranger.score.is_some(), "it must still be measured");
        assert!(stranger.answer, "shadow mode gates nothing: {stranger:?}");
    }

    #[test]
    fn enforcing_refuses_a_voice_that_is_not_his_and_says_so() {
        // The whole feature, end to end through the store: with a print, an
        // operating point and enforcement on, a different speaker is refused —
        // and the refusal carries the two numbers that let it be argued with.
        // A refusal nobody can diagnose is how the last audio gate cost a day.
        let state = isolated();
        for index in 0..ENROLLMENT_TARGET {
            state.observe(his_turn(index), true);
        }
        state.confirm();
        {
            let mut inner = state.inner.lock().unwrap();
            let print = inner.print.as_mut().unwrap();
            print.threshold = Some(0.7);
            print.mode = eevee_runtime::voiceprint::Mode::Enforcing;
        }
        let stranger = state.observe(voice(2, 0.01), true);
        assert!(!stranger.answer, "{stranger:?}");
        assert_eq!(stranger.status, "refused");
        assert!(
            stranger.note.unwrap().contains("operating point"),
            "a refusal must say what it scored against what",
        );
        // And the direction that matters more: he still gets through.
        let him = state.observe(his_turn(1), true);
        assert!(
            him.answer,
            "enforcement must not lock the owner out: {him:?}"
        );
        assert_eq!(him.status, "verified");
    }

    #[test]
    fn a_television_in_the_pool_stops_her_committing_to_the_wrong_voice() {
        // Passive collection means something that is not him can get in. The
        // consistency check is what stops that becoming a permanent centroid
        // pointing at the wrong person, and the safe answer is "not yet".
        let state = isolated();
        for index in 0..(ENROLLMENT_TARGET - 1) {
            state.observe(his_turn(index), true);
        }
        state.observe(voice(2, 0.0), true);
        let polluted = state.confirm();
        assert_eq!(polluted.status, "pooling", "{polluted:?}");
        assert!(polluted.note.is_some(), "it must say why it held off");
    }

    #[test]
    fn the_pool_is_bounded_and_favours_recent_turns() {
        // If the room never settles, the oldest samples are the least likely to
        // be him now, and an unbounded pool is a leak on a long-running app.
        let state = isolated();
        for index in 0..(POOL_LIMIT + 8) {
            // Alternating speakers never cohere, so this never enrols.
            state.observe(voice(if index % 2 == 0 { 7 } else { 2 }, 0.0), true);
        }
        state.confirm();
        let inner = state.inner.lock().unwrap();
        assert!(
            inner.pool.len() <= POOL_LIMIT,
            "pool grew to {}",
            inner.pool.len()
        );
        assert!(
            inner.print.is_none(),
            "must not enrol on a room with two voices"
        );
    }

    #[test]
    fn a_wrong_sized_embedding_is_reported_rather_than_pooled() {
        // A model swap must not silently poison the pool with vectors from a
        // different geometry.
        let state = isolated();
        let seen = state.observe(vec![0.5; 192], true);
        assert_eq!(seen.status, "unavailable");
        assert_eq!(state.inner.lock().unwrap().pool.len(), 0);
    }
}
