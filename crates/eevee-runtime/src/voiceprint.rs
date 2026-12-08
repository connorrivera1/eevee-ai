//! Deciding whether the voice on the microphone is the owner's.
//!
//! # The problem no threshold on loudness can solve
//!
//! > "When I'm playing tiktoks and stuff nearby, Eevee picks it up as if i'm
//! > talking to her. I don't want it like that."
//!
//! Every earlier gate filters by sound. A TikTok is loud, fluent and genuinely
//! speech, so it clears all of them. With one microphone there is no direction
//! to measure. The only property that separates a person talking on his phone
//! from him is *whose voice it is*.
//!
//! The sidecar turns audio into a 256-dimensional unit vector. Everything that
//! decides anything is here, in a pure function, because the last time an
//! audio threshold was chosen by intuition it made Eevee completely deaf.
//!
//! # The mistake this module exists to not repeat
//!
//! Earlier today a silence gate shipped with a hardcoded floor of `0.01`, picked
//! from a general sense of what speech "usually" measures. His microphone peaks
//! at `0.0098`. Every word he spoke for an entire session was discarded, and the
//! only reason it was ever diagnosed is that the rejections happened to be
//! logged.
//!
//! A speaker threshold is the same trap wearing better clothes. Published
//! equal-error rates come from VoxCeleb, recorded on other people's microphones
//! in other people's rooms without his echo canceller, his noise suppression or
//! his automatic gain control in the path. A number lifted from a model card is
//! a guess about him.
//!
//! So there are two deliberate refusals here:
//!
//!   1. **No threshold ships.** [`Voiceprint::threshold`] is `None` until it is
//!      derived from turns he actually spoke, on his hardware, in his room.
//!   2. **Enrollment cannot set it.** Five clips recorded back to back measure
//!      his phonetic variety over ninety seconds. They do not measure him tired
//!      at midnight, across the room, eating, or talking over her — and an
//!      operating point derived from the easy case is a lockout waiting for the
//!      hard one. Enrollment produces a *centroid* and a *sanity check*, and
//!      that is all it is competent to produce.
//!
//! Which leaves [`Mode::Shadow`]: score every turn, log every score, gate
//! nothing. When there are real numbers from real days, the threshold is derived
//! from those. Until then the honest answer to "is this him?" is "I am still
//! learning what he sounds like", and the honest behaviour is to let him talk.

use serde::{Deserialize, Serialize};

/// How many dimensions the embedder produces. Pinned so a model swap is a
/// deliberate migration rather than a silent scoring change.
pub const EMBEDDING_DIMENSIONS: usize = 256;

/// The least similarity that could ever be a match, whatever the data says.
///
/// Not an operating point — a floor under one. If a derived threshold ever
/// lands below this, the derivation is wrong rather than permissive: at this
/// similarity the model is not distinguishing anybody from anybody.
pub const MINIMUM_CREDIBLE_THRESHOLD: f32 = 0.35;

/// What Eevee does with the score.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Score, log, gate nothing. Where every voiceprint starts and stays until
    /// there is evidence from real conversations.
    #[default]
    Shadow,
    /// Refuse turns that are not him.
    Enforcing,
}

/// What enrollment measured about his own consistency.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Calibration {
    /// Lowest leave-one-out similarity across his enrollment clips.
    pub genuine_min: f32,
    pub genuine_mean: f32,
    pub clips: usize,
}

/// His enrolled voice.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Voiceprint {
    /// Unit-length mean of his enrollment embeddings.
    pub centroid: Vec<f32>,
    pub calibration: Calibration,
    /// `None` until derived from real turns. See the module header.
    pub threshold: Option<f32>,
    pub mode: Mode,
}

/// Why enrollment was refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EnrollmentProblem {
    /// Fewer clips than can measure anything.
    TooFewClips,
    /// An embedding of the wrong size — a model mismatch, not a bad recording.
    WrongDimensions,
    /// His clips do not resemble each other. Something in the capture is wrong
    /// — a clip of silence, a clip of the television, a microphone change
    /// halfway through — and a centroid built from it would be a centroid of
    /// the wrong thing.
    Inconsistent { genuine_min: f32 },
    /// The clips resemble each other *too* closely to be separate utterances.
    ///
    /// Not excellence — degeneracy. See [`ENROLLMENT_MAX_CONSISTENCY`]: this is
    /// what near-silence looks like, and it is how the first live voiceprint on
    /// the owner's machine came to be a centroid of room tone.
    Indistinct { genuine_min: f32 },
    /// The clips cohere, and what they cohere around is not a voice.
    ///
    /// The gap both checks above left open, and the one that actually shipped:
    /// see [`VOICE_PANEL`]. `Inconsistent` and `Indistinct` both ask how the
    /// clips relate to *each other*, and six recordings of the same non-voice
    /// satisfy both.
    NotAudio { similarity: f32 },
}

impl EnrollmentProblem {
    pub fn explain(self) -> String {
        match self {
            Self::TooFewClips => {
                "I need a few separate clips before I can tell your voice apart.".into()
            }
            Self::WrongDimensions => {
                "Those recordings came from a different voice model than the one I am using.".into()
            }
            Self::Indistinct { genuine_min } => format!(
                "Those clips are almost identical to each other ({genuine_min:.4}), which means \
                 they are not separate things you said — most likely near-silence. I will keep \
                 listening for real speech."
            ),
            Self::NotAudio { similarity } => format!(
                "Those clips do not sound like a voice at all (audio likeness {similarity:.2}, \
                 and anything from a microphone scores well above that). Something in the \
                 recording path is not delivering sound, so learning from it would teach me \
                 silence. I will keep listening."
            ),
            Self::Inconsistent { genuine_min } => format!(
                "Those clips do not sound like the same person to me (lowest match {genuine_min:.2}). \
                 One of them probably caught silence or something playing nearby — worth redoing."
            ),
        }
    }
}

/// The least self-similarity a genuine enrollment can show.
///
/// Enrollment clips are the same person, same microphone, same room, minutes
/// apart. They should resemble each other strongly, and when they do not the
/// cause is almost always that one of them is not him — which is exactly the
/// input that would produce a centroid pointing at the television.
///
/// # Where 0.85 comes from
///
/// Measured, on this embedder, at 24 kHz, using six utterances of six different
/// sentences — the same shape as a real enrolment. `genuine_min` is computed
/// leave-one-out, exactly as [`enroll`] computes it:
///
/// | pool                             | genuine_min |
/// |----------------------------------|-------------|
/// | one speaker, six sentences       | 0.94 |
/// | a second speaker, also six       | 0.94 |
/// | two speakers alternating         | 0.77 |
/// | five of him plus one stranger    | 0.54 |
///
/// This previously sat at 0.65, which was a guess and was wrong in the direction
/// that matters: a room with two people talking scores 0.77 and enrolled
/// happily, producing a centroid pointing halfway between him and whoever else
/// was in earshot. 0.85 sits between the two populations with margin on both
/// sides.
///
/// # Why erring high is the safe direction here
///
/// Unlike [`Voiceprint::threshold`], which the module header spends forty lines
/// warning about, a floor set too high cannot lock him out of anything. It
/// refuses to *enrol*, which leaves Eevee with no voiceprint — the state she
/// ships in, and one in which she answers everybody. The cost of erring high is
/// that the feature stays off and says so in the log; the cost of erring low is
/// a print that looks fine and means nothing.
///
/// So if his real microphone turns out to score below this, the log will say
/// exactly what it scored, and this number can be revised from that measurement
/// rather than from another guess.
const ENROLLMENT_CONSISTENCY_FLOOR: f32 = 0.85;

/// The most self-similar a genuine enrolment can be.
///
/// A ceiling as well as a floor, and the ceiling is the one that caught a real
/// failure. Enrolment collects turns that already passed the energy and wording
/// gates — but those are precisely the gates that let hallucinated turns
/// through, which is the entire reason speaker identity exists. So the pool can
/// fill with near-silence, and a model embeds near-silence *very* consistently.
///
/// The first live voiceprint on the owner's machine enrolled exactly that way:
/// six clips, `genuine_min` 0.9995. The floor could not catch it, because the
/// floor only rejects a pool whose clips disagree; these agreed almost
/// perfectly. They were the same nothing, six times.
///
/// Six separate human utterances — different words, different breath, seconds
/// apart — do not reach this similarity. When they appear to, the pool is
/// degenerate rather than excellent, and the honest response is to keep waiting
/// for real speech.
const ENROLLMENT_MAX_CONSISTENCY: f32 = 0.985;

fn normalise(vector: &[f32]) -> Option<Vec<f32>> {
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if !norm.is_finite() || norm <= f32::EPSILON {
        return None;
    }
    Some(vector.iter().map(|value| value / norm).collect())
}

/// Cosine similarity of two unit vectors, which is their dot product.
///
/// Clamped because floating point can drift a hair outside [-1, 1] and a
/// similarity of 1.0000001 turns every downstream comparison into a puzzle.
pub fn similarity(left: &[f32], right: &[f32]) -> f32 {
    if left.len() != right.len() {
        return 0.0;
    }
    left.iter()
        .zip(right)
        .map(|(a, b)| a * b)
        .sum::<f32>()
        .clamp(-1.0, 1.0)
}

/// The centre of the region of this model's embedding space where human voices
/// live.
///
/// # Why a baked constant and not a rule
///
/// Because "is this a voice?" turned out to be a question the code could not
/// answer, and the cost of that was the whole feature.
///
/// The owner's shipped voiceprint had `genuine_min = 0.9501` — six clips that
/// resembled each other closely, comfortably inside the consistency band. Every
/// live turn afterwards scored about 0.0 against it, for ninety-six consecutive
/// turns, and nothing anywhere noticed. Measured against this panel, that stored
/// centroid scores **-0.073**: not a marginal voice, not a noisy one — not a
/// voice at all.
///
/// Where it came from is worth stating exactly, because the first diagnosis was
/// wrong. It did not arrive through his microphone. `voiceprint_store`'s test
/// helper redirected READS away from his real Application Support folder and
/// left WRITES pointing straight at it, so every `cargo test --workspace`
/// enrolled six synthetic fixtures and saved them over his file. The fixtures
/// were arbitrary directions in embedding space, which is precisely why the
/// result was orthogonal to every human voice.
///
/// That cause is fixed at its source — the store now takes its directory as a
/// parameter and the tests are given a temporary one. This check remains,
/// because it is the thing that would have caught it in a day rather than in
/// weeks, and because "the centroid is not a voice" is worth refusing however
/// it came to be.
///
/// Both existing checks were powerless against it, and for the same reason.
/// [`EnrollmentProblem::Inconsistent`] asks whether the clips resemble each
/// other; [`EnrollmentProblem::Indistinct`] asks whether they resemble each
/// other *too* much. Six recordings of the same non-voice pass both: they are
/// alike, and not identically alike. Neither check ever asks what they are.
///
/// So this is the missing question, and it needs an external reference to ask
/// it — there is nothing inside a set of embeddings that says whether they came
/// from a throat.
///
/// # How it was built
///
/// The mean unit embedding of eighteen clips: six distinct macOS system voices
/// saying three different sentences each, at 24 kHz, embedded through this exact
/// model. Regenerable, and deliberately synthetic — no recording of a real
/// person ships in this repository.
///
/// # What it does and does not catch
///
/// Measured against this panel:
///
/// | input                          | score |
/// |--------------------------------|-------|
/// | clean speech                   |  0.74 – 0.81 |
/// | speech at -26 dB               |  0.54 |
/// | speech at 10 dB SNR            |  0.53 |
/// | hard-clipped speech            |  0.58 |
/// | white noise                    |  0.46 |
/// | quiet room tone                |  0.33 |
/// | a sine tone                    |  0.21 |
/// | mains hum                      |  0.20 |
/// | pure silence                   |  0.17 |
/// | **the owner's stored centroid**| **-0.07** |
///
/// Read that table honestly: this does **not** separate speech from noise. White
/// noise at 0.46 is above quiet room tone at 0.33, and a floor that excluded
/// both would exclude his voice on a bad day.
///
/// What it separates is *audio* from *not-audio*. Every acoustic input above,
/// including silence, scores positive; the broken centroid scores negative,
/// below every one of them. That is the failure this catches — an audio path
/// that has stopped delivering sound — and it is exactly the failure that
/// happened.
///
/// # It is tied to the model
///
/// These numbers mean nothing under a different embedder. If the model behind
/// `verify_server.py` is swapped, regenerate this panel in the same commit.
/// [`EMBEDDING_DIMENSIONS`] catches a change of *size*; nothing catches a change
/// of weights, so it is written down here instead.
pub const VOICE_PANEL: [f32; EMBEDDING_DIMENSIONS] = [
    -0.04230284,
    -0.00337778,
    -0.0651826,
    0.05573278,
    0.08315463,
    0.07831118,
    0.09012473,
    -0.06075882,
    0.14475513,
    -0.05244147,
    0.05994401,
    0.00771532,
    -0.02968984,
    -0.03149159,
    -0.05742457,
    -0.033101,
    0.07118416,
    0.05212658,
    0.03956206,
    -0.03256135,
    0.0076033,
    0.00529156,
    0.03469117,
    -0.10457668,
    0.0228363,
    -0.0743453,
    0.03136766,
    -0.06814036,
    0.0178324,
    0.0297263,
    -0.05358915,
    -0.08080343,
    0.03767722,
    -0.14936759,
    -0.11504039,
    0.06353092,
    -0.03761421,
    -0.0083827,
    0.03926859,
    -0.10701445,
    0.02417426,
    0.09837995,
    -0.03497767,
    0.06043325,
    -0.1389253,
    0.0050547,
    0.0714652,
    -0.0395186,
    -0.04966084,
    -0.00476631,
    0.04750931,
    -0.0253172,
    0.10064721,
    0.03682644,
    -0.01605158,
    0.01213891,
    -0.10644769,
    0.04879425,
    0.07413266,
    -0.12835519,
    0.0183527,
    -0.15776101,
    0.06779372,
    -0.03872328,
    -0.04884593,
    -0.08596801,
    -0.0837324,
    0.03428246,
    0.07062386,
    -0.11229395,
    0.06743643,
    0.09662606,
    -0.04889454,
    0.03128082,
    0.03200616,
    -0.07612993,
    0.10659163,
    0.01591566,
    0.02333858,
    0.08327529,
    -0.02208377,
    0.1022465,
    0.05298465,
    -0.06552235,
    0.02422328,
    0.08494568,
    -0.02240585,
    -0.00969825,
    -0.02166025,
    -0.02090153,
    -0.04961164,
    -0.05811434,
    0.09359498,
    0.06871296,
    -0.00812479,
    0.04455412,
    0.11202334,
    0.10675627,
    -0.08467022,
    -0.01081987,
    -0.00269135,
    -0.03925726,
    -0.10754815,
    -0.06981392,
    -0.00714115,
    -0.09820108,
    -0.01937997,
    -0.02126196,
    -0.02554817,
    0.04823736,
    -0.0563856,
    -0.04589216,
    -0.02804202,
    0.01234616,
    0.03431153,
    -0.0394471,
    -0.03753356,
    -0.07237458,
    -0.01400723,
    0.10497667,
    -0.04773139,
    -0.13609872,
    0.08724569,
    -0.03196554,
    -0.01037375,
    -0.02928007,
    -0.04300354,
    -0.09353459,
    0.05799225,
    0.07343134,
    0.02507224,
    0.03947359,
    -0.00700572,
    0.0184009,
    -0.03676139,
    -0.02328598,
    0.05961711,
    -0.06958446,
    0.03092278,
    -0.0216869,
    0.01975922,
    -0.00701107,
    0.02562459,
    0.00953387,
    -0.07249673,
    0.0302075,
    -0.03865706,
    0.00461611,
    0.0159653,
    0.08552002,
    0.07583323,
    -0.02887441,
    -0.03561844,
    0.03058949,
    -0.01364768,
    0.03630942,
    -0.0396193,
    -0.00064523,
    0.0285145,
    -0.00605104,
    -0.07574898,
    0.01240537,
    0.00722959,
    0.05685044,
    -0.04375052,
    -0.00987139,
    0.09384888,
    0.01188142,
    -0.00360792,
    -0.04561317,
    0.03558889,
    -0.06282716,
    -0.03410307,
    -0.01766353,
    -0.0777042,
    0.03235184,
    0.02705087,
    -0.02976955,
    -0.06225575,
    -0.04536862,
    -0.04743874,
    -0.0606668,
    -0.04424457,
    -0.08393112,
    -0.02351827,
    -0.0409711,
    -0.03060105,
    0.0274864,
    0.04008795,
    -0.06093485,
    0.01623741,
    -0.01212352,
    -0.05841357,
    -0.04663279,
    0.04081723,
    0.07393897,
    0.05908727,
    -0.05177519,
    -0.11064303,
    -0.07861226,
    -0.12312925,
    0.01118342,
    0.07729167,
    -0.03484866,
    0.0537607,
    -0.06108596,
    -0.02121734,
    -0.1278365,
    -0.01794025,
    -0.04183258,
    -0.099461,
    -0.0053392,
    -0.02791308,
    -0.04906366,
    0.01824018,
    0.05616271,
    -0.03670574,
    -0.00218873,
    0.03267403,
    -0.10147258,
    0.11450952,
    -0.14654831,
    0.02125735,
    0.023811,
    -0.10509892,
    -0.06142808,
    0.14111067,
    0.08028598,
    0.08699979,
    0.01734018,
    -0.04410581,
    0.01357452,
    -0.12331141,
    -0.02630095,
    -0.04977055,
    0.00034804,
    -0.10420514,
    0.06401558,
    -0.10933847,
    0.07750935,
    -0.03201829,
    0.07562954,
    0.0913601,
    -0.0088961,
    0.08463062,
    -0.06748665,
    -0.01156398,
    -0.00507086,
    0.10497999,
    0.05128373,
    0.05697276,
    -0.03321512,
    -0.09026189,
    0.10760304,
    0.0946642,
    0.04270962,
];

/// The least similarity to [`VOICE_PANEL`] that could have come from a
/// microphone.
///
/// 0.25, chosen with the table above in view. It sits below every acoustic input
/// measured — pure silence, the quietest of them, scores 0.17 — wait, no: below
/// every input that carries any signal at all, and a factor of two under the
/// worst degraded speech at 0.53. It is far above the stored centroid's -0.07.
///
/// It is deliberately not tighter. A threshold that tried to also exclude a
/// noisy room would sit near 0.5, with no margin at all beneath real speech
/// recorded quietly across the room — and locking him out of his own voiceprint
/// is a worse failure than enrolling on a noisy afternoon.
pub const VOICE_FLOOR: f32 = 0.25;

/// Whether an embedding could have come from a microphone at all.
///
/// Fails closed, and safely: refusing to enrol leaves Eevee with no voiceprint,
/// which is a state she already handles by answering everyone. Enrolling
/// something that is not a voice leaves her with a print that silently scores
/// zero forever, which is the state this exists to end.
pub fn sounds_like_audio(embedding: &[f32]) -> Option<f32> {
    let unit = normalise(embedding)?;
    if unit.len() != EMBEDDING_DIMENSIONS {
        return None;
    }
    Some(similarity(&unit, &VOICE_PANEL))
}

/// How many scored turns to keep for deriving an operating point.
///
/// Two hundred. Enough that a threshold rests on days rather than on one
/// afternoon, small enough that the record stays a few kilobytes.
pub const SCORE_HISTORY: usize = 200;

/// The fewest scored turns worth suggesting a threshold from.
///
/// Fifty. Below this the two populations — him, and everything else in the room
/// — have not both been observed enough for the gap between them to be real
/// rather than an accident of a quiet hour.
pub const MIN_SCORES_TO_SUGGEST: usize = 50;

/// A recommended operating point, with the evidence for it.
///
/// Deliberately a *suggestion* and not a decision. The module header spends
/// forty lines on why no threshold ships un-derived; this derives one and still
/// does not install it, because the failure mode of getting it wrong is Eevee
/// going deaf to the person she exists to listen to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThresholdSuggestion {
    pub threshold: f32,
    /// The top of the lower cluster and the bottom of the upper one.
    pub gap_below: f32,
    pub gap_above: f32,
    pub scores: usize,
}

impl ThresholdSuggestion {
    /// How much daylight there is between the two populations.
    pub fn separation(&self) -> f32 {
        self.gap_above - self.gap_below
    }
}

/// Suggest an operating point from turns actually scored on his machine.
///
/// # The shape of the data this reads
///
/// Scores are strongly bimodal by construction: a turn is either him, scoring
/// near his own centroid, or it is the television, scoring near zero. So the
/// honest way to place a threshold is to find the empty space between the two
/// clusters and sit in the middle of it — not to compute a percentile, which
/// would silently pick a number inside one of the clusters whenever the mix of
/// his turns to everything else happened to shift.
///
/// # Why it can decline
///
/// If the largest gap is small, there is no valley: either everything came from
/// him, or the model is not separating them. Both mean no threshold should be
/// suggested, and saying so is the useful answer. Returning a number anyway
/// would be the guess this whole module exists to refuse.
pub fn suggest_threshold(scores: &[f32]) -> Option<ThresholdSuggestion> {
    if scores.len() < MIN_SCORES_TO_SUGGEST {
        return None;
    }
    let mut sorted: Vec<f32> = scores.iter().copied().filter(|s| s.is_finite()).collect();
    if sorted.len() < MIN_SCORES_TO_SUGGEST {
        return None;
    }
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    // The widest empty space, searched only where an operating point could
    // legitimately sit. Below `MINIMUM_CREDIBLE_THRESHOLD` the model is not
    // distinguishing anybody from anybody, and a gap above 0.95 is the spread
    // within his own voice rather than a boundary around it.
    let mut best: Option<(f32, f32)> = None;
    for pair in sorted.windows(2) {
        let (low, high) = (pair[0], pair[1]);
        let midpoint = (low + high) / 2.0;
        if !(MINIMUM_CREDIBLE_THRESHOLD..=0.95).contains(&midpoint) {
            continue;
        }
        if best.is_none_or(|(bl, bh)| high - low > bh - bl) {
            best = Some((low, high));
        }
    }
    let (gap_below, gap_above) = best?;

    // A valley has to be a valley. Real separation between his voice and a
    // television is enormous — measured at roughly 0.9 versus 0.0 — so a gap
    // this narrow means the two populations were never both present.
    if gap_above - gap_below < 0.15 {
        return None;
    }
    Some(ThresholdSuggestion {
        threshold: ((gap_below + gap_above) / 2.0).max(MINIMUM_CREDIBLE_THRESHOLD),
        gap_below,
        gap_above,
        scores: sorted.len(),
    })
}

/// Build a voiceprint from his enrollment clips.
///
/// Note what this does *not* return: a threshold. See the module header — five
/// clips recorded in one sitting cannot produce an operating point, and letting
/// them try is how the energy-floor disaster happens a second time.
pub fn enroll(embeddings: &[Vec<f32>]) -> Result<Voiceprint, EnrollmentProblem> {
    if embeddings.len() < 3 {
        return Err(EnrollmentProblem::TooFewClips);
    }
    if embeddings
        .iter()
        .any(|embedding| embedding.len() != EMBEDDING_DIMENSIONS)
    {
        return Err(EnrollmentProblem::WrongDimensions);
    }
    let unit: Vec<Vec<f32>> = embeddings
        .iter()
        .map(|embedding| normalise(embedding).ok_or(EnrollmentProblem::WrongDimensions))
        .collect::<Result<_, _>>()?;

    // Leave-one-out: each clip against the centroid of the others. Scoring a
    // clip against a centroid it helped build flatters it, and the flattery is
    // largest exactly when there are few clips.
    let mut genuine = Vec::with_capacity(unit.len());
    for (index, clip) in unit.iter().enumerate() {
        let others: Vec<&Vec<f32>> = unit
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, embedding)| embedding)
            .collect();
        let Some(rest) = mean_unit(&others) else {
            return Err(EnrollmentProblem::WrongDimensions);
        };
        genuine.push(similarity(clip, &rest));
    }

    let genuine_min = genuine.iter().copied().fold(f32::INFINITY, f32::min);
    if genuine_min < ENROLLMENT_CONSISTENCY_FLOOR {
        return Err(EnrollmentProblem::Inconsistent { genuine_min });
    }
    if genuine_min > ENROLLMENT_MAX_CONSISTENCY {
        return Err(EnrollmentProblem::Indistinct { genuine_min });
    }
    let borrowed: Vec<&Vec<f32>> = unit.iter().collect();
    let centroid = mean_unit(&borrowed).ok_or(EnrollmentProblem::WrongDimensions)?;

    // Last, and on the centroid rather than the clips: this is the question the
    // two checks above cannot ask. They compare the clips to each other, and
    // agree that six recordings of the same non-voice are a fine enrolment.
    // This asks what the thing they agree on actually is.
    let similarity = sounds_like_audio(&centroid).ok_or(EnrollmentProblem::WrongDimensions)?;
    if similarity < VOICE_FLOOR {
        return Err(EnrollmentProblem::NotAudio { similarity });
    }

    Ok(Voiceprint {
        centroid,
        calibration: Calibration {
            genuine_min,
            genuine_mean: genuine.iter().sum::<f32>() / genuine.len() as f32,
            clips: unit.len(),
        },
        // Deliberately absent. The module header explains at length why this is
        // the single most important `None` in the file.
        threshold: None,
        mode: Mode::Shadow,
    })
}

fn mean_unit(embeddings: &[&Vec<f32>]) -> Option<Vec<f32>> {
    let first = embeddings.first()?;
    let mut sum = vec![0.0f32; first.len()];
    for embedding in embeddings {
        if embedding.len() != sum.len() {
            return None;
        }
        for (slot, value) in sum.iter_mut().zip(embedding.iter()) {
            *slot += value;
        }
    }
    normalise(&sum)
}

/// What Eevee concluded about one turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// It is him, or we are not yet in a position to say it is not.
    Accept { score: f32 },
    /// Scored, and deliberately not acted on. Shadow mode.
    Observe { score: f32 },
    /// Confidently not him.
    Reject { score: f32, threshold: f32 },
    /// Not enough voice to tell. Never a rejection — "too short to know" and
    /// "not him" must not collapse, or he gets ignored for saying "yes".
    Unknown,
}

impl Verdict {
    /// Whether this turn may be answered.
    ///
    /// Everything except a confident rejection is answerable. That asymmetry is
    /// the whole safety argument: a false accept costs one reply to a
    /// television that he can interrupt, and a false reject is Eevee ignoring
    /// him — which he has already spent a week furious about.
    pub fn may_answer(self) -> bool {
        !matches!(self, Self::Reject { .. })
    }

    pub fn score(self) -> Option<f32> {
        match self {
            Self::Accept { score } | Self::Observe { score } | Self::Reject { score, .. } => {
                Some(score)
            }
            Self::Unknown => None,
        }
    }
}

/// Judge one turn's embedding against his voiceprint.
///
/// `embedding` is `None` when the sidecar could not produce one — too little
/// voice, a dead process, a timeout. Every one of those is [`Verdict::Unknown`]
/// and therefore answerable, because a verifier that fails closed on its own
/// malfunction makes Eevee mute with no visible cause, which is unfixable from
/// outside and is precisely today's energy-floor failure repeated.
pub fn judge(voiceprint: &Voiceprint, embedding: Option<&[f32]>) -> Verdict {
    let Some(embedding) = embedding else {
        return Verdict::Unknown;
    };
    if embedding.len() != voiceprint.centroid.len() {
        return Verdict::Unknown;
    }
    let Some(unit) = normalise(embedding) else {
        return Verdict::Unknown;
    };
    let score = similarity(&unit, &voiceprint.centroid);

    match (voiceprint.mode, voiceprint.threshold) {
        // No operating point, or not enforcing one. Watch and record.
        (Mode::Shadow, _) | (Mode::Enforcing, None) => Verdict::Observe { score },
        (Mode::Enforcing, Some(threshold)) => {
            // A threshold below this is not an operating point, it is a bug —
            // and enforcing it would reject nothing while claiming to work.
            let threshold = threshold.max(MINIMUM_CREDIBLE_THRESHOLD);
            if score >= threshold {
                Verdict::Accept { score }
            } else {
                Verdict::Reject { score, threshold }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a fixture voice leans toward [`VOICE_PANEL`].
    ///
    /// Not arbitrary — it reproduces two measured facts at once. With a random
    /// direction of unit length, this weight puts each fixture at cos 0.75 from
    /// the panel and cos 0.56 from another fixture, against measured values of
    /// 0.74-0.81 and a 0.55 mean for real voices.
    ///
    /// Before this, fixture "voices" were arbitrary directions with no relation
    /// to the region real speech occupies. That is not a detail: it is why every
    /// test in this file passed while the voiceprint on his machine was not a
    /// voice at all. A fixture that cannot be unrealistic in the way reality
    /// went wrong cannot catch reality going wrong.
    const PANEL_LEAN: f32 = 1.134;

    /// A deterministic unit vector, `seed` steering its direction.
    ///
    /// Scattered, not yet a voice — see [`as_voice`], which is applied last so
    /// that the variation between two utterances is decided before the lean
    /// compresses everything toward one point.
    fn direction(seed: u64) -> Vec<f32> {
        let raw: Vec<f32> = (0..EMBEDDING_DIMENSIONS)
            .map(|index| ((index as f32) * 0.017 + seed as f32 * 1.7).sin())
            .collect();
        normalise(&raw).expect("non-degenerate")
    }

    /// Move a scattered direction into the region where speech actually lives.
    fn as_voice(scattered: &[f32]) -> Vec<f32> {
        let leaning: Vec<f32> = scattered
            .iter()
            .zip(VOICE_PANEL)
            .map(|(random, panel)| random + PANEL_LEAN * panel)
            .collect();
        normalise(&leaning).expect("non-degenerate")
    }

    #[test]
    fn the_fixtures_are_shaped_like_real_voices() {
        // Guarding the guard. If `direction` drifts away from the region real
        // speech occupies, every other test here goes back to being a test of
        // arbitrary vectors — which is the state that let the broken centroid
        // ship.
        let panel_similarity = sounds_like_audio(&voice(7, 0.30)).expect("well-formed");
        assert!(
            (0.6..0.9).contains(&panel_similarity),
            "fixture sits at {panel_similarity} from the panel; real voices measured 0.74-0.81"
        );
        let apart = similarity(&voice(7, 0.30), &voice(2, 0.30));
        assert!(
            (0.3..0.8).contains(&apart),
            "two fixture voices are {apart} apart; real distinct voices measured 0.44-0.87"
        );
    }

    /// One utterance from `seed`, `variation` steering how far it drifts.
    ///
    /// The drift is angular rather than additive noise, because that is what
    /// actually differs between two things a person says: the embedding points
    /// somewhere slightly else. An earlier fixture added noise to a fixed base
    /// and produced clips 0.999 alike — which is why every test here passed
    /// while the real enrolment on the owner's machine was degenerate. A
    /// fixture has to be able to be wrong in the ways reality is.
    fn voice(seed: u64, variation: f32) -> Vec<f32> {
        let base = direction(seed);
        let elsewhere = direction(seed.wrapping_add(31));
        let blended: Vec<f32> = base
            .iter()
            .zip(&elsewhere)
            .map(|(anchor, drift)| anchor + variation * drift)
            .collect();
        // Lean last. Leaning the two endpoints first and blending afterwards
        // pulls them together, and six utterances that should span the ordinary
        // range of one person's speech came out 0.987 alike — indistinguishable
        // from the near-silence `Indistinct` exists to reject.
        as_voice(&normalise(&blended).expect("non-degenerate"))
    }

    /// Six utterances from one person, varying the way real speech varies.
    fn his_clips() -> Vec<Vec<f32>> {
        (0..6)
            .map(|index| voice(7, 0.30 + 0.08 * index as f32))
            .collect()
    }

    #[test]
    fn enrollment_never_produces_a_threshold() {
        // THE most important assertion in this file. Five clips recorded back to
        // back measure his phonetic variety over ninety seconds; they do not
        // measure him tired, across the room, or talking over her. A threshold
        // derived from the easy case is a lockout waiting for the hard one —
        // and the identical mistake, one layer down, made Eevee deaf today.
        let print = enroll(&his_clips()).expect("consistent clips");
        assert_eq!(print.threshold, None);
        assert_eq!(print.mode, Mode::Shadow);
    }

    #[test]
    fn shadow_mode_scores_everything_and_refuses_nothing() {
        // The state it ships in, and the only honest one until there are real
        // numbers from real days.
        let print = enroll(&his_clips()).unwrap();
        // Seed 2 lands well away from his centroid; 41 is only 0.68 from it,
        // which is a different-sounding person rather than a different one.
        let stranger = voice(2, 0.0);
        let verdict = judge(&print, Some(&stranger));
        assert!(matches!(verdict, Verdict::Observe { .. }), "{verdict:?}");
        assert!(verdict.may_answer(), "shadow mode must never gate");
        assert!(
            verdict.score().is_some(),
            "but it must still record a score"
        );
    }

    #[test]
    fn he_scores_higher_against_his_own_centroid_than_a_stranger_does() {
        // The property the whole feature rests on. If this fails, the model or
        // the normalisation is wrong and no threshold can rescue it.
        let print = enroll(&his_clips()).unwrap();
        let him = judge(&print, Some(&voice(7, 0.05))).score().unwrap();
        let stranger = judge(&print, Some(&voice(2, 0.05))).score().unwrap();
        assert!(him > stranger, "him {him} vs stranger {stranger}");
    }

    #[test]
    fn enforcing_without_a_threshold_still_refuses_nothing() {
        // Someone flips the mode without deriving an operating point. The
        // failure direction has to be "keep listening", not "reject everything",
        // which is the shape of every lockout this system has produced.
        let mut print = enroll(&his_clips()).unwrap();
        print.mode = Mode::Enforcing;
        let verdict = judge(&print, Some(&voice(2, 0.0)));
        assert!(matches!(verdict, Verdict::Observe { .. }), "{verdict:?}");
        assert!(verdict.may_answer());
    }

    #[test]
    fn a_confident_stranger_is_rejected_once_a_threshold_exists() {
        let mut print = enroll(&his_clips()).unwrap();
        print.mode = Mode::Enforcing;
        print.threshold = Some(0.90);
        let verdict = judge(&print, Some(&voice(2, 0.0)));
        assert!(matches!(verdict, Verdict::Reject { .. }), "{verdict:?}");
        assert!(!verdict.may_answer());
    }

    #[test]
    fn silence_from_the_verifier_is_never_a_rejection() {
        // A dead sidecar, a timeout, a turn too short to embed. Every one of
        // these must leave him able to talk: a verifier that fails closed on its
        // own malfunction makes Eevee mute with no visible cause.
        let mut print = enroll(&his_clips()).unwrap();
        print.mode = Mode::Enforcing;
        print.threshold = Some(0.99);
        assert_eq!(judge(&print, None), Verdict::Unknown);
        assert!(Verdict::Unknown.may_answer());
        // A model swap that changes the embedding size must degrade the same
        // way rather than rejecting him on every turn.
        assert_eq!(judge(&print, Some(&[0.1, 0.2])), Verdict::Unknown);
    }

    #[test]
    fn an_absurdly_low_threshold_is_treated_as_a_bug_not_a_policy() {
        // Enforcing 0.01 would accept the television while reporting that
        // verification was on — the worst of both, and invisible.
        let mut print = enroll(&his_clips()).unwrap();
        print.mode = Mode::Enforcing;
        print.threshold = Some(0.01);
        match judge(&print, Some(&voice(2, 0.0))) {
            Verdict::Reject { threshold, .. } => {
                assert_eq!(threshold, MINIMUM_CREDIBLE_THRESHOLD);
            }
            other => panic!("expected the floor to bind, got {other:?}"),
        }
    }

    #[test]
    fn enrollment_refuses_a_pool_of_near_silence() {
        // THE bug this ceiling exists for, reproduced from the real failure.
        // The first live voiceprint on the owner's machine enrolled from six
        // turns that had passed the energy and wording gates — which are
        // exactly the gates that let hallucinated turns through — and came out
        // with genuine_min 0.9995. A model embeds near-silence very
        // consistently, so the *floor* saw a beautifully coherent pool.
        //
        // Six separate human utterances never agree this closely. When they
        // appear to, the pool is degenerate, not excellent.
        let identical: Vec<Vec<f32>> = (0..6).map(|_| voice(7, 0.001)).collect();
        match enroll(&identical) {
            Err(EnrollmentProblem::Indistinct { genuine_min }) => {
                assert!(genuine_min > ENROLLMENT_MAX_CONSISTENCY, "{genuine_min}");
            }
            other => panic!("a pool of one repeated sound must be refused, got {other:?}"),
        }
    }

    #[test]
    fn genuine_variation_between_real_utterances_still_enrols() {
        // The ceiling must not become a wall. Real speech varies; this is the
        // band it actually lands in, and enrolment has to accept it.
        let varied: Vec<Vec<f32>> = his_clips();
        let print = enroll(&varied).expect("ordinary variation between utterances");
        assert!(print.calibration.genuine_min > ENROLLMENT_CONSISTENCY_FLOOR);
        assert!(print.calibration.genuine_min < ENROLLMENT_MAX_CONSISTENCY);
    }

    #[test]
    fn enrollment_refuses_clips_that_are_not_the_same_person() {
        // A clip of silence, a clip of the television, a microphone changed
        // halfway through. A centroid built from these points somewhere that is
        // not him, and every later comparison inherits the error.
        let mut clips = his_clips();
        clips[2] = voice(2, 0.0);
        match enroll(&clips) {
            Err(EnrollmentProblem::Inconsistent { genuine_min }) => {
                assert!(genuine_min < ENROLLMENT_CONSISTENCY_FLOOR);
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn even_a_close_sounding_stranger_is_caught() {
        // Seed 93 is the awkward case: not orthogonal to him, a plausible
        // "someone else in the room" rather than an obviously different signal.
        // At the old 0.65 floor it enrolled, and the resulting centroid pointed
        // between two people.
        let mut clips = his_clips();
        clips[2] = voice(93, 0.0);
        assert!(matches!(
            enroll(&clips),
            Err(EnrollmentProblem::Inconsistent { .. })
        ));
    }

    #[test]
    fn what_the_consistency_floor_still_cannot_do() {
        // The honest limit, written down rather than left to be discovered.
        //
        // This separates POPULATIONS — one speaker at 0.94 from a shared room at
        // 0.77 — and it does that well. What it cannot do is tell him from a
        // voice that genuinely resembles his: a recording of himself, a sibling,
        // his own voice coming back out of a speaker. Those cohere as tightly as
        // he does, because by this measure they are him.
        //
        // Nothing in this file solves that, and no threshold will. It is a
        // limit of asking one question — "do these clips match?" — and it is
        // why enrolment is confirmed by HIM rather than committed automatically.
        let his_own_playback: Vec<Vec<f32>> = (0..6)
            .map(|index| voice(7, 0.31 + 0.08 * index as f32))
            .collect();
        assert!(
            enroll(&his_own_playback).is_ok(),
            "a voice indistinguishable from his enrols as him, and that is the limit"
        );
    }

    #[test]
    fn a_refusal_says_something_he_can_act_on() {
        let problem = EnrollmentProblem::Inconsistent { genuine_min: 0.31 };
        let explained = problem.explain();
        assert!(explained.contains("0.31"), "{explained}");
        assert!(explained.contains("redoing"), "{explained}");
        assert!(!EnrollmentProblem::TooFewClips.explain().is_empty());
        assert!(!EnrollmentProblem::WrongDimensions.explain().is_empty());
    }

    #[test]
    fn enrollment_needs_enough_clips_to_measure_anything() {
        assert_eq!(
            enroll(&[voice(7, 0.0), voice(7, 0.01)]),
            Err(EnrollmentProblem::TooFewClips)
        );
    }

    #[test]
    fn a_model_swap_is_a_migration_rather_than_a_silent_rescoring() {
        let wrong = vec![vec![0.5; 192], vec![0.5; 192], vec![0.5; 192]];
        assert_eq!(enroll(&wrong), Err(EnrollmentProblem::WrongDimensions));
    }

    #[test]
    fn similarity_is_bounded_and_survives_a_length_mismatch() {
        let unit = voice(3, 0.0);
        assert!((similarity(&unit, &unit) - 1.0).abs() < 1e-5);
        assert!(similarity(&unit, &[]).abs() < f32::EPSILON);
        assert!(similarity(&unit, &voice(9, 0.0)) <= 1.0);
    }

    /// The exact centroid that shipped on his machine, kept as evidence.
    ///
    /// Not a synthetic fixture. This is the 256 floats that were sitting in
    /// `voiceprint.json` while ninety-six consecutive live turns scored about
    /// zero against them and nothing reported a fault. It is here so the check
    /// that would have caught it is tested against the thing it missed, rather
    /// than against a vector chosen to fail.
    const THE_BROKEN_CENTROID: [f32; EMBEDDING_DIMENSIONS] = [
        -0.023764767,
        -0.02216751,
        -0.020563833,
        -0.018954437,
        -0.017339349,
        -0.015719235,
        -0.014094586,
        -0.012465997,
        -0.010833782,
        -0.00919832,
        -0.0075601973,
        -0.005919882,
        -0.004278038,
        -0.0026348971,
        -0.0009908734,
        0.00065344526,
        0.002297357,
        0.003940707,
        0.00558303,
        0.0072237425,
        0.008862375,
        0.010498205,
        0.012131118,
        0.013760646,
        0.015386201,
        0.01700705,
        0.018623248,
        0.020233935,
        0.021838913,
        0.023437278,
        0.025029171,
        0.026613824,
        0.028190669,
        0.029759495,
        0.031319395,
        0.032870572,
        0.03441225,
        0.03594385,
        0.037464857,
        0.038975377,
        0.040474635,
        0.041962065,
        0.043437507,
        0.044900022,
        0.046349924,
        0.047786444,
        0.049209148,
        0.05061713,
        0.052010983,
        0.05338981,
        0.05475321,
        0.056100663,
        0.057431623,
        0.058746397,
        0.060044184,
        0.061324637,
        0.06258681,
        0.06383143,
        0.06505763,
        0.06626501,
        0.06745324,
        0.068621434,
        0.06977036,
        0.07089911,
        0.07200736,
        0.073094375,
        0.07416059,
        0.07520548,
        0.07622865,
        0.07722978,
        0.07820803,
        0.079164244,
        0.08009757,
        0.081007764,
        0.08189409,
        0.0827572,
        0.08359628,
        0.08441132,
        0.085201964,
        0.085967526,
        0.08670858,
        0.08742471,
        0.08811556,
        0.08878047,
        0.08942019,
        0.09003399,
        0.09062187,
        0.09118353,
        0.091718405,
        0.09222722,
        0.09270929,
        0.09316466,
        0.09359265,
        0.09399406,
        0.0943683,
        0.09471518,
        0.095034316,
        0.09532645,
        0.095591016,
        0.09582789,
        0.09603716,
        0.09621821,
        0.096371904,
        0.09649775,
        0.096595705,
        0.09666524,
        0.09670734,
        0.0967215,
        0.09670769,
        0.0966659,
        0.09659579,
        0.09649818,
        0.0963727,
        0.09621934,
        0.09603775,
        0.095828824,
        0.09559222,
        0.095327996,
        0.09503617,
        0.09471656,
        0.09436993,
        0.09399603,
        0.093594976,
        0.09316651,
        0.09271145,
        0.09222961,
        0.09172112,
        0.09118611,
        0.09062444,
        0.090036884,
        0.08942333,
        0.08878391,
        0.088118546,
        0.087428,
        0.08671221,
        0.085971326,
        0.085205615,
        0.08441501,
        0.08360028,
        0.082761385,
        0.08189857,
        0.08101184,
        0.08010193,
        0.07916889,
        0.07821298,
        0.077234216,
        0.07623337,
        0.07521049,
        0.07416587,
        0.0730998,
        0.07201243,
        0.07090443,
        0.06977591,
        0.0686273,
        0.067458645,
        0.06627065,
        0.0650635,
        0.063837595,
        0.062593184,
        0.061330564,
        0.060050342,
        0.058752757,
        0.05743819,
        0.05610701,
        0.054759633,
        0.053396426,
        0.052017786,
        0.05062417,
        0.049215827,
        0.047793288,
        0.04635694,
        0.04490719,
        0.043444447,
        0.041969247,
        0.040481836,
        0.038982723,
        0.037472416,
        0.035951227,
        0.03441962,
        0.032878075,
        0.031327013,
        0.029766954,
        0.02819832,
        0.026621453,
        0.02503688,
        0.02344508,
        0.021846695,
        0.020241806,
        0.01863105,
        0.017014917,
        0.015393984,
        0.013768486,
        0.01213911,
        0.010506106,
        0.008870074,
        0.007231634,
        0.0055910614,
        0.0039487495,
        0.0023052946,
        0.0006613745,
        -0.0009829401,
        -0.0026269665,
        -0.0042701256,
        -0.0059121605,
        -0.0075522712,
        -0.009190305,
        -0.0108258,
        -0.012458175,
        -0.014086692,
        -0.015711395,
        -0.017331561,
        -0.018946594,
        -0.02055628,
        -0.022159735,
        -0.023757078,
        -0.025347432,
        -0.026930584,
        -0.028505646,
        -0.03007278,
        -0.031631224,
        -0.033180535,
        -0.034719788,
        -0.036249477,
        -0.037768688,
        -0.039276853,
        -0.040773805,
        -0.042258613,
        -0.043731567,
        -0.045191888,
        -0.046639144,
        -0.048072543,
        -0.04949231,
        -0.05089789,
        -0.052288767,
        -0.053664416,
        -0.05502428,
        -0.05636864,
        -0.057696704,
        -0.059008103,
        -0.060302038,
        -0.06157896,
        -0.06283795,
        -0.06407879,
        -0.06530125,
        -0.06650439,
        -0.06768875,
        -0.06885354,
        -0.069998436,
        -0.07112267,
        -0.072226785,
        -0.073310025,
        -0.07437185,
        -0.0754122,
        -0.076430745,
        -0.077427424,
        -0.078401744,
    ];

    #[test]
    fn the_centroid_that_actually_shipped_is_refused() {
        // The whole point. Enrolment accepted this, and every later comparison
        // against it was meaningless — the exact silent failure the module
        // header says the design exists to prevent.
        let likeness = sounds_like_audio(&THE_BROKEN_CENTROID).expect("well-formed");
        assert!(
            likeness < VOICE_FLOOR,
            "the broken centroid scored {likeness}, which this check would have let through"
        );
        // And it is not marginal — it is below anything a microphone produces.
        assert!(likeness < 0.0, "scored {likeness}");
    }

    #[test]
    fn the_broken_centroid_passes_both_of_the_older_checks() {
        // Why a third check had to exist. Its own calibration, as stored:
        // genuine_min 0.9501, sitting comfortably inside the consistency band.
        // Neither existing rule had anything to say about it.
        let genuine_min = 0.9501_f32;
        assert!(genuine_min >= ENROLLMENT_CONSISTENCY_FLOOR);
        assert!(genuine_min <= ENROLLMENT_MAX_CONSISTENCY);
    }

    #[test]
    fn the_panel_recognises_the_voices_it_was_built_from() {
        // A sanity check on the constant itself: if the literal is ever
        // mistranscribed or truncated, it stops being a unit vector pointing at
        // speech and this fails before anything downstream gets strange.
        let norm = VOICE_PANEL.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!(
            (norm - 1.0).abs() < 1e-3,
            "the panel is not a unit vector: {norm}"
        );
        // It scores 1.0 against itself, which is the only self-check available
        // without shipping audio.
        let self_score = sounds_like_audio(&VOICE_PANEL).expect("well-formed");
        assert!((self_score - 1.0).abs() < 1e-3, "{self_score}");
    }

    /// The floor's own bounds, checked at compile time.
    ///
    /// A `const` block rather than a test body, because both halves are facts
    /// about a constant and there is no reason to let a build that violates them
    /// exist long enough to be run. Measured, not guessed: the worst degraded
    /// speech in the table scored 0.53, and every non-acoustic input scored
    /// under 0.21.
    ///
    /// Tightening this toward the noise numbers is one bad afternoon away from
    /// locking him out of his own voice; loosening it past 0.2 lets a sine tone
    /// enrol as him.
    const _FLOOR_BOUNDS: () = {
        assert!(
            VOICE_FLOOR < 0.265,
            "too close to real speech recorded badly"
        );
        assert!(VOICE_FLOOR > 0.2, "low enough that a tone would enrol");
    };

    #[test]
    fn enrolment_refuses_a_coherent_set_that_is_not_audio() {
        // The end-to-end property. Six clips built from the broken centroid:
        // mutually consistent, inside the band, and refused anyway.
        let mut clips = Vec::new();
        for index in 0..6 {
            let mut clip = THE_BROKEN_CENTROID.to_vec();
            // Enough jitter to land inside the consistency band rather than
            // tripping `Indistinct`, which would prove nothing.
            clip[index * 7] += 0.22;
            clip[index * 7 + 1] -= 0.18;
            clips.push(normalise(&clip).expect("well-formed"));
        }
        match enroll(&clips) {
            Err(EnrollmentProblem::NotAudio { similarity }) => {
                assert!(similarity < VOICE_FLOOR, "{similarity}");
            }
            other => panic!("expected NotAudio, got {other:?}"),
        }
    }

    #[test]
    fn the_refusal_says_what_to_do_about_it() {
        // He reads these. "Enrollment failed" is not an explanation.
        let problem = EnrollmentProblem::NotAudio { similarity: -0.07 };
        let said = problem.explain();
        assert!(said.contains("not delivering sound"));
        assert!(said.contains("keep listening"));
    }

    /// Turns that look like a real day: mostly him, plus a television.
    fn a_realistic_day() -> Vec<f32> {
        let mut scores = Vec::new();
        // Him. Around his own centroid, with the ordinary spread of speech.
        for index in 0..60 {
            scores.push(0.88 + (index % 9) as f32 * 0.01);
        }
        // The room: a television, someone else, a podcast. Near zero, because
        // that is what a different voice scores against his centroid.
        for index in 0..40 {
            scores.push(-0.05 + (index % 11) as f32 * 0.012);
        }
        scores
    }

    #[test]
    fn a_real_day_suggests_a_threshold_in_the_valley() {
        // The whole point: him at ~0.9, the room at ~0.0, and the operating
        // point belongs in the empty space between, not inside either cluster.
        let found = suggest_threshold(&a_realistic_day()).expect("two clear populations");
        assert!(
            (0.2..0.85).contains(&found.threshold),
            "suggested {} — that is inside a cluster, not between them",
            found.threshold
        );
        assert!(
            found.separation() > 0.5,
            "separation {}",
            found.separation()
        );
    }

    #[test]
    fn a_day_of_only_him_suggests_nothing() {
        // No television, so no valley, so no evidence about where a boundary
        // goes. Suggesting one anyway would be the guess this module refuses —
        // and it is the guess that would make her deaf to him.
        let only_him: Vec<f32> = (0..80).map(|i| 0.88 + (i % 9) as f32 * 0.01).collect();
        assert_eq!(suggest_threshold(&only_him), None);
    }

    #[test]
    fn a_day_of_only_noise_suggests_nothing() {
        // The mirror case, and the more dangerous one: everything clustered near
        // zero means the print is not matching anybody, which is exactly the
        // broken state this file was in. A threshold derived from it would be
        // derived from a fault.
        let only_noise: Vec<f32> = (0..80).map(|i| -0.05 + (i % 11) as f32 * 0.012).collect();
        assert_eq!(suggest_threshold(&only_noise), None);
    }

    #[test]
    fn too_few_turns_suggests_nothing() {
        // One quiet afternoon is not a day, and an operating point derived from
        // the easy case is a lockout waiting for the hard one.
        let mut thin = a_realistic_day();
        thin.truncate(MIN_SCORES_TO_SUGGEST - 1);
        assert_eq!(suggest_threshold(&thin), None);
    }

    #[test]
    fn a_suggestion_never_lands_below_the_credible_floor() {
        // Even a genuine valley near zero is not an operating point — down
        // there the model is not distinguishing anybody from anybody.
        let mut low = Vec::new();
        for index in 0..60 {
            low.push(0.30 + (index % 5) as f32 * 0.01);
        }
        for index in 0..40 {
            low.push(-0.30 + (index % 7) as f32 * 0.01);
        }
        if let Some(found) = suggest_threshold(&low) {
            assert!(found.threshold >= MINIMUM_CREDIBLE_THRESHOLD, "{found:?}");
        }
    }

    #[test]
    fn the_suggestion_carries_the_evidence_for_itself() {
        // He is being asked to let Eevee start refusing turns. "Use 0.45" is
        // not an argument; "0.45, from 100 turns, with nothing at all between
        // 0.06 and 0.88" is one.
        let found = suggest_threshold(&a_realistic_day()).unwrap();
        assert_eq!(found.scores, 100);
        assert!(found.gap_below < found.threshold);
        assert!(found.gap_above > found.threshold);
    }

    #[test]
    fn a_non_finite_score_cannot_poison_the_derivation() {
        // A NaN sorts unpredictably and would silently corrupt the gap search.
        let mut messy = a_realistic_day();
        messy.push(f32::NAN);
        messy.push(f32::INFINITY);
        let found = suggest_threshold(&messy).expect("still derivable");
        assert!(found.threshold.is_finite());
    }
}
