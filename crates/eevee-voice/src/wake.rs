//! Always-on wake-word detection: the narrow seam the rest of Eevee sees.
//!
//! # Why this is a trait and not just a struct
//!
//! The chosen engine (`livekit-wakeword`, Apache-2.0) is a v0.1.x crate. Its
//! accuracy is the reason it was chosen — a published 0.08 false-accepts per
//! hour against openWakeWord's 8.50, which for something that sits silently
//! in a room all day is the difference between a livable feature and one
//! spurious wake every seven minutes. But a young dependency under a core
//! always-on feature is a real risk, and the mitigation is that nothing
//! outside the module implementing this trait may name its types. Swapping
//! engines then costs one module rather than a re-plumbing.
//!
//! # Why the trait says nothing about audio
//!
//! There was an unresolved question about whether macOS will let the Rust side
//! hold a capture stream while the webview separately calls `getUserMedia` for
//! the transcription pipeline. If it does, a detector owns its own input. If it
//! does not, the fallback is that Rust owns the single stream and forwards
//! frames. This trait is deliberately silent on which — a detector either opens
//! its own device inside `start`, or is fed by `push_audio`.
//!
//! ## The contention spike, measured 2026-07-31
//!
//! Two `AVAudioEngine` clients were run concurrently against the default input
//! on the owner's Mac, while the app itself was running:
//!
//! ```text
//! clientA: STARTED rate=48000.0 channels=1
//! clientA: CAPTURED 240000 frames over 5.0s   (= 5 x 48000, no loss)
//! clientB: STARTED rate=48000.0 channels=1
//! clientB: CAPTURED 192000 frames over 4.0s   (= 4 x 48000, no loss)
//! ```
//!
//! Both started, and both received their full frame count — the second check
//! being the one that matters, since a stream that opens and is then starved
//! of frames looks like success and is useless. CoreAudio input on macOS is
//! shared, not exclusive.
//!
//! So a detector may own its own device, and that is the intended path.
//!
//! One honest limit on this result: the probes were native clients, not
//! WKWebView `getUserMedia`. The webview's capture is itself an ordinary
//! CoreAudio client in a separate process, so the same sharing should apply,
//! but that exact pairing has not been exercised. `wants_pushed_audio` stays in
//! the contract for that reason — if the webview turns out to be special, the
//! fallback costs one implementation rather than this interface.
//!
//! # What a detector must not do
//!
//! Emit a signal, and nothing else. It does not know about `VoicePhase`, the
//! transcription socket, or text-to-speech. A second state machine living
//! down here is how two of them end up disagreeing about whether the
//! microphone is live.

use std::sync::Arc;

/// Which phrase matched.
///
/// These are handled very differently downstream and so must be
/// distinguishable at the source: `HeyEevee` is a distinctive two-word phrase
/// and wakes her normally, while the bare trigger wakes silently.
///
/// # The wire names are still `hey_friday` and `friday`, and that is not a
/// missed rename
///
/// A wake phrase is not a string, it is a trained ONNX classifier, and the two
/// shipped models were trained on the spoken word "Friday". Renaming the code
/// does not retrain them. Until new models exist, the sound that wakes her is
/// still her old name — so these keys go on matching the exported model file
/// stems, because that is what is actually on disk and what the sidecar loads.
///
/// This also means the reason the bare trigger stays silent has NOT gone away
/// yet. "Friday" is an ordinary English word that occurs constantly in speech
/// about the calendar, and the detector still fires on it. Once a model trained
/// on "Eevee" ships, that ambiguity disappears with it — "Eevee" is nobody's
/// weekday — and the bare trigger can stop being silent. Not before.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakePhrase {
    /// "Hey Eevee" — primary trigger, responds normally.
    HeyEevee,
    /// "Eevee" — secondary trigger, wakes silently pending intent.
    Eevee,
}

impl WakePhrase {
    /// The wire name, matching the exported model file stem.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HeyEevee => "hey_eevee",
            Self::Eevee => "eevee",
        }
    }

    pub fn from_model_name(name: &str) -> Option<Self> {
        // Her own name now, and the retired one still accepted.
        //
        // The models were trained under `hey_friday` and a `hey_eevee` run
        // landed on 2026-08-03 without ever being promoted, so she went on
        // answering to a name he had retired — the single most visible instance
        // of the two being confused, in the one place he cannot avoid it.
        //
        // The old stems stay readable because a bundle built before this change
        // ships `hey_friday.onnx`, and a sidecar that refused it would take her
        // wake word away entirely rather than renaming it.
        match name {
            "hey_eevee" => Some(Self::HeyEevee),
            "eevee" => Some(Self::Eevee),
            "hey_friday" => Some(Self::HeyEevee),
            "friday" => Some(Self::Eevee),
            _ => None,
        }
    }

    /// May Eevee answer out loud on this trigger without first checking that
    /// she was being spoken to?
    ///
    /// Only the distinctive phrase. The asymmetry is deliberate: a missed
    /// wake costs the owner one repeat, a false wake interrupts him
    /// mid-sentence, and the word the bare model is trained on — "Friday" —
    /// appears in ordinary speech far too often to spend that cost on.
    pub fn responds_unprompted(self) -> bool {
        matches!(self, Self::HeyEevee)
    }
}

/// One detection.
#[derive(Clone, Debug, PartialEq)]
pub struct WakeEvent {
    pub phrase: WakePhrase,
    /// Model confidence, 0.0–1.0, as reported by the detector.
    pub score: f32,
    pub detected_at_unix_ms: u64,
    /// How much audio preceding the detection the detector still holds.
    ///
    /// A wake word is only recognised once it has been *said*, so by the time
    /// this fires the owner is already partway into their sentence. Handing
    /// the preceding buffer to the transcriber is what stops the first
    /// syllables of the actual request being clipped.
    pub preroll_ms: u32,
}

/// Callback into whatever cares that she was addressed.
///
/// `Arc` rather than a channel so the detector has no opinion about the
/// consumer's runtime, and `Send + Sync` because detection happens on an
/// audio thread that is not the caller's.
pub type WakeListener = Arc<dyn Fn(WakeEvent) + Send + Sync>;

/// Why a detector could not start.
///
/// Distinguishes the cases that need different responses from the owner: a
/// missing model is a build problem, a refused device is a permission
/// problem, and a busy device is the microphone-contention question.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WakeWordError {
    /// No model file for a phrase Eevee needs.
    ModelMissing(String),
    /// The audio device could not be opened at all.
    AudioUnavailable(String),
    /// The device exists but is held by something else.
    AudioBusy(String),
    /// The engine loaded the model but refused it.
    EngineRejected(String),
}

impl std::fmt::Display for WakeWordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ModelMissing(detail) => {
                write!(f, "wake-word model is missing: {detail}")
            }
            Self::AudioUnavailable(detail) => {
                write!(f, "microphone unavailable: {detail}")
            }
            Self::AudioBusy(detail) => {
                write!(f, "microphone is held by another client: {detail}")
            }
            Self::EngineRejected(detail) => {
                write!(f, "wake-word engine rejected the model: {detail}")
            }
        }
    }
}

impl std::error::Error for WakeWordError {}

/// An always-on keyword spotter.
///
/// Implementations must be safe to `stop` more than once and must never keep
/// running after it: an always-on microphone that ignores being switched off
/// is a consent problem, not a bug.
pub trait WakeWordDetector: Send + Sync {
    /// Begin listening. Returns an error rather than degrading quietly —
    /// a detector that reports itself armed while capturing nothing is
    /// exactly the "never invent progress" failure the project bans.
    fn start(&self, listener: WakeListener) -> Result<(), WakeWordError>;

    /// Stop listening and release the device. Idempotent.
    fn stop(&self);

    /// Is the detector currently holding the microphone?
    fn is_listening(&self) -> bool;

    /// Feed audio in, for the deployment where Rust owns a single capture
    /// stream and shares it rather than each consumer opening its own.
    ///
    /// The default is `false`, meaning "I open my own device" — a detector
    /// that wants frames overrides this and `push_audio`.
    fn wants_pushed_audio(&self) -> bool {
        false
    }

    /// 16 kHz mono PCM. Ignored unless `wants_pushed_audio` is true.
    fn push_audio(&self, _frames: &[i16]) {}
}

/// A detector that never fires.
///
/// The honest default when no trained model is present. It exists so the
/// product runs without one and *says* it is not listening, rather than
/// shipping a stub that reports itself armed — the same distinction the news
/// pane draws between "the tool is missing" and "nothing matched".
#[derive(Clone, Debug, Default)]
pub struct UnavailableDetector {
    reason: String,
}

impl UnavailableDetector {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl WakeWordDetector for UnavailableDetector {
    fn start(&self, _listener: WakeListener) -> Result<(), WakeWordError> {
        Err(WakeWordError::ModelMissing(self.reason.clone()))
    }

    fn stop(&self) {}

    fn is_listening(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn only_the_distinctive_phrase_answers_unprompted() {
        // The owner's decision, encoded: "Eevee" is an ordinary English word
        // and must not interrupt him every time he discusses scheduling.
        assert!(WakePhrase::HeyEevee.responds_unprompted());
        assert!(!WakePhrase::Eevee.responds_unprompted());
    }

    #[test]
    fn phrase_names_round_trip_with_the_model_files() {
        for phrase in [WakePhrase::HeyEevee, WakePhrase::Eevee] {
            assert_eq!(WakePhrase::from_model_name(phrase.as_str()), Some(phrase));
        }
        assert_eq!(WakePhrase::from_model_name("hey_jarvis"), None);
    }

    #[test]
    fn an_absent_model_refuses_to_start_rather_than_pretending() {
        let detector = UnavailableDetector::new("no hey_friday.onnx bundled");
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let result = detector.start(Arc::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
        }));

        assert!(matches!(result, Err(WakeWordError::ModelMissing(_))));
        assert!(!detector.is_listening());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        // ...and stopping something that never started is not an error.
        detector.stop();
    }

    #[test]
    fn errors_say_which_kind_of_problem_they_are() {
        // These need different responses — a build fix, a permission grant,
        // and the microphone-contention question respectively — so they must
        // not collapse into one opaque failure.
        assert!(
            WakeWordError::ModelMissing("x".into())
                .to_string()
                .contains("model is missing")
        );
        assert!(
            WakeWordError::AudioUnavailable("x".into())
                .to_string()
                .contains("unavailable")
        );
        assert!(
            WakeWordError::AudioBusy("x".into())
                .to_string()
                .contains("held by another client")
        );
    }

    #[test]
    fn a_detector_defaults_to_owning_its_own_input() {
        assert!(!UnavailableDetector::default().wants_pushed_audio());
    }
}
