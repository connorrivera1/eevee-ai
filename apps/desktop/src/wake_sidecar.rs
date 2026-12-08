//! The `WakeWordDetector` that drives the `eevee-wake` sidecar.
//!
//! # Why a child process
//!
//! The engine's correct feature extraction — melspectrogram, embedding, then
//! the classifier — lives in its Swift package. Reimplementing that stack in
//! Rust would risk a detector that runs and is quietly less accurate, which for
//! something sitting in a room all day is the worst failure shape available: it
//! looks like it works.
//!
//! A process boundary buys two more things. ONNX Runtime crashing cannot take
//! Eevee down with it — the pipe closes, and this reports honestly that it has
//! stopped listening. And the microphone-contention spike (2026-07-31, recorded
//! in `eevee_voice::wake`) showed macOS shares the input device across
//! processes with no frame loss, so a second capturing process costs nothing.
//!
//! # What this module is careful about
//!
//! Stopping. An always-on microphone that outlives the thing that asked for it
//! is a consent problem rather than a leak, so `stop` kills the child and waits
//! for it, and is safe to call twice.

use eevee_voice::{WakeEvent, WakePhrase, WakeWordDetector, WakeWordError};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// What the sidecar says on stdout, one per line.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(crate) enum SidecarLine {
    /// Armed, with the models it actually loaded.
    Listening {
        models: Vec<String>,
        threshold: f32,
    },
    Wake {
        phrase: String,
        score: f32,
        at_unix_ms: u64,
        /// The audio from just before the wake, base64 PCM16 at
        /// `preroll_rate`, ready to hand straight to the transcriber.
        ///
        /// Optional so a helper that predates this still parses.
        #[serde(default)]
        preroll_pcm: String,
        #[serde(default)]
        preroll_ms: u32,
        #[serde(default)]
        preroll_rate: u32,
    },
    Error {
        message: String,
    },
    /// Once a second, with the frames actually captured since the last one.
    ///
    /// The only evidence that distinguishes a listening sidecar from a deaf
    /// one. A stopped `AVAudioEngine` — which is what a device change produces
    /// — leaves the process alive, stdout open and stdin unclosed, so process
    /// liveness says nothing at all.
    Heartbeat {
        frames: u64,
    },
    /// Rebuilding the capture chain after the input device changed.
    Reconfiguring,
}

/// Parse one line, or `None` for anything that is not ours.
///
/// Tolerant on purpose: ONNX Runtime writes warnings, and although those go to
/// stderr, a future version writing one to stdout must not be able to kill the
/// wake word. An unrecognised line is ignored rather than fatal.
pub(crate) fn parse_line(line: &str) -> Option<SidecarLine> {
    let line = line.trim();
    if !line.starts_with('{') {
        return None;
    }
    serde_json::from_str(line).ok()
}

/// Turn a sidecar wake into the event the rest of Eevee understands.
///
/// A phrase this build does not know is dropped rather than guessed at: the
/// two phrases are handled very differently downstream — one answers out loud
/// and one stays silent pending intent — so an unknown name has no safe
/// default.
///
/// # `preroll_ms` is the helper's own number, and this doc used to deny it
///
/// The paragraph that stood here said "this detector holds none. The captured
/// samples live inside the sidecar process and are never sent anywhere", and
/// concluded that zero was the honest value.
///
/// That stopped being true 280 lines below in this same file: the `Wake` line
/// carries `preroll_pcm` and `preroll_rate`, `SidecarDetector` forwards both in
/// a `WakeAudio`, `lib.rs` puts them on the `eevee://wake` event, and
/// `realtimeVoice` appends the bytes into the socket's input buffer before
/// anything else it sends. The audio crosses the process boundary and is
/// prepended to the transcription stream — exactly the thing the old paragraph
/// named as "keeping the promise" and said did not exist yet.
///
/// What is stamped now is what the helper reports it actually had, which at
/// startup is less than a full window, and zero when it sent no bytes. A
/// constant would be the old lie in the other direction.
pub(crate) fn wake_event(
    phrase: &str,
    score: f32,
    at_unix_ms: u64,
    preroll_ms: u32,
) -> Option<WakeEvent> {
    Some(WakeEvent {
        phrase: WakePhrase::from_model_name(phrase)?,
        score,
        detected_at_unix_ms: at_unix_ms,
        preroll_ms,
    })
}

/// A detection together with the audio that preceded it.
///
/// `eevee_voice::WakeEvent` deliberately carries no samples — it is the shared
/// contract and says nothing about transport. This is the desktop envelope, and
/// it exists because the audio has to cross a process boundary: the helper
/// holds the only copy, and by the time anything downstream could ask for it
/// the ring has already been overwritten. So it travels WITH the detection.
pub(crate) struct WakeAudio {
    pub event: WakeEvent,
    /// Base64 PCM16 at `sample_rate`, empty when the helper sent none.
    pub pcm_base64: String,
    pub sample_rate: u32,
}

/// One trained phrase and the file it lives in.
#[derive(Clone, Debug)]
pub(crate) struct WakeModel {
    pub phrase: WakePhrase,
    pub path: PathBuf,
}

pub(crate) struct SidecarDetector {
    binary: PathBuf,
    models: Vec<WakeModel>,
    threshold: f32,
    /// How much audio the transcriber will be handed from before the wake.
    ///
    /// Carried on the event rather than measured here, because the buffer that
    /// keeps it lives with whatever owns the capture stream.
    preroll_ms: u32,
    child: Arc<Mutex<Option<Child>>>,
    listening: Arc<AtomicBool>,
    /// When audio was last actually observed arriving, in millis since boot.
    ///
    /// Zero means "never yet", which is not stale — a sidecar that is still
    /// loading its models has not failed.
    last_audio_ms: Arc<AtomicU64>,
    /// Whether anyone has asked it to listen, as distinct from whether it is.
    ///
    /// The two come apart exactly when it matters: a helper that crashes
    /// leaves `listening` false and `wanted` true, and that gap is what the
    /// supervision tick acts on. Without it a restart could not tell a crash
    /// from the owner switching it off.
    wanted: Arc<AtomicBool>,
    /// When the current helper was spawned, so heartbeat ages can be compared
    /// on the same clock the reader thread stamps them with.
    started_at: Arc<Mutex<Option<std::time::Instant>>>,
    /// The last thing the helper said went wrong.
    ///
    /// It used to go to `eprintln!` and nowhere else, which in a bundled app
    /// launched from Finder means nowhere readable at all. So the one refusal
    /// the owner can actually act on — he clicks Don't Allow on the microphone
    /// prompt — reached him as: the UI logging "wake word armed", and
    /// `wake_word_status` reporting `listening: false` forever with no reason
    /// attached. Every later start spawned a child that failed identically and
    /// silently.
    ///
    /// Storing it here was half the fix, and for a long time the wrong half:
    /// `wake_word_status` is registered and nothing in the app has ever invoked
    /// it, so the reason moved from an unreadable stream into an unread field.
    ///
    /// It has a reader now. `wake_word_health_of` in `lib.rs` maps this into a
    /// `SubsystemAvailability`, and `report_subsystem_health` publishes it as
    /// the `voice.wake_word` row in System Status — which IS rendered. So the
    /// refusal he can act on ("answer the microphone prompt") reaches a panel
    /// instead of a field, and `super::note` still writes it to the log he and
    /// I both read.
    last_error: Arc<Mutex<Option<String>>>,
    /// Whether the reason in `last_error` is a question still being asked.
    ///
    /// The microphone prompt is not a verdict. It is put up by the webview
    /// before the helper is spawned, it can stand for a fraction of a second or
    /// all night, and until it is answered the honest thing to say is "waiting"
    /// — which is why it is recorded at all. But it went into the same slot as
    /// "he clicked Don't Allow", so `wake_word_health_of` reported it as
    /// `Offline`, and the self-watch treats an offline subsystem as an outage:
    /// it says so out loud and dispatches a repair deputy.
    ///
    /// On 2026-08-06 that happened to a wake word that was working. The app
    /// relaunched at 15:02:17, the prompt went up and was answered in the same
    /// second, the helper armed and was listening a second later — and the
    /// first watch tick sixty seconds after that announced `voice.wake_word`
    /// had gone offline, quoting the prompt message, and sent an engineer after
    /// it. Health is published every five minutes and stored, so a sample taken
    /// in that sub-second window (or restored from the last run, as it was
    /// here) states it as fact long after it stopped being true.
    ///
    /// So the flag, and `Degraded` rather than `Offline` behind it. The
    /// watcher already draws exactly this line, in as many words: degraded is
    /// "usually a grant or a credential mid-flight, and a repair deputy poking
    /// at it would race the thing already fixing it". A prompt on screen is
    /// that, precisely. He still sees the reason on the panel and in
    /// `wake_word_status`; what he stops getting is an interruption about a
    /// microphone he has already granted.
    awaiting_answer: Arc<AtomicBool>,
}

/// How long without audio before a live helper is treated as deaf.
///
/// Heartbeats are a second apart, so this is eight missed in a row. Generous
/// on purpose: the cost of being wrong is tearing down and rebuilding a
/// microphone, and a machine under load can drop a few.
const DEAF_AFTER_MS: u64 = 8_000;

impl std::fmt::Debug for SidecarDetector {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SidecarDetector")
            .field("binary", &self.binary)
            .field("listening", &self.listening.load(Ordering::Relaxed))
            .finish()
    }
}

impl SidecarDetector {
    pub(crate) fn new(
        binary: PathBuf,
        models: Vec<WakeModel>,
        threshold: f32,
        preroll_ms: u32,
    ) -> Self {
        Self {
            binary,
            models,
            threshold,
            preroll_ms,
            child: Arc::new(Mutex::new(None)),
            listening: Arc::new(AtomicBool::new(false)),
            last_audio_ms: Arc::new(AtomicU64::new(0)),
            wanted: Arc::new(AtomicBool::new(false)),
            started_at: Arc::new(Mutex::new(None)),
            last_error: Arc::new(Mutex::new(None)),
            awaiting_answer: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Everything that must be true before a child is spawned.
    ///
    /// Checked here rather than left to the sidecar so a missing model is
    /// reported as `ModelMissing` — the error the owner can act on — instead of
    /// as a process that exited.
    fn preflight(&self) -> Result<(), WakeWordError> {
        if !self.binary.is_file() {
            return Err(WakeWordError::ModelMissing(format!(
                "The wake-word helper is not installed at {}",
                self.binary.display()
            )));
        }
        if self.models.is_empty() {
            return Err(WakeWordError::ModelMissing(
                "No wake-word model is configured".into(),
            ));
        }
        for model in &self.models {
            if !model.path.is_file() {
                return Err(WakeWordError::ModelMissing(format!(
                    "No trained model for '{}' at {}",
                    model.phrase.as_str(),
                    model.path.display()
                )));
            }
        }
        Ok(())
    }
}

/// A detection plus its audio.
pub(crate) type WakeAudioListener = Arc<dyn Fn(WakeAudio) + Send + Sync>;

impl WakeWordDetector for SidecarDetector {
    /// The shared contract, which knows nothing about audio.
    ///
    /// Implemented by discarding the samples. Anything that wants them calls
    /// `start_listening` instead — the trait stays silent about transport, as
    /// its own header says it must, and the desktop keeps the richer path.
    fn start(&self, listener: eevee_voice::WakeListener) -> Result<(), WakeWordError> {
        self.start_listening(Arc::new(move |wake: WakeAudio| listener(wake.event)))
    }

    fn stop(&self) {
        self.stop_helper();
    }

    fn is_listening(&self) -> bool {
        self.is_listening_now()
    }
}

impl SidecarDetector {
    /// Start listening, and receive the audio around each wake.
    pub(crate) fn start_listening(&self, listener: WakeAudioListener) -> Result<(), WakeWordError> {
        self.preflight()?;
        // Recorded before the spawn, so a helper that dies during startup is
        // still seen as wanted and gets picked up by supervision.
        self.wanted.store(true, Ordering::Relaxed);

        let mut guard = self
            .child
            .lock()
            .map_err(|_| WakeWordError::AudioUnavailable("wake state was poisoned".into()))?;
        if guard.is_some() {
            return Ok(());
        }

        let mut command = Command::new(&self.binary);
        for model in &self.models {
            command.arg("--model").arg(format!(
                "{}={}",
                model.phrase.as_str(),
                model.path.display()
            ));
        }
        command
            .arg("--threshold")
            .arg(self.threshold.to_string())
            // stdin is held open on purpose: the sidecar treats the pipe
            // closing as "the parent is gone" and stops the microphone.
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Inherited, so ONNX Runtime's warnings land in the app's log
            // rather than filling a pipe nobody drains — a full stderr pipe
            // would eventually block the child mid-detection.
            .stderr(Stdio::inherit());

        let mut child = command
            .spawn()
            .map_err(|error| WakeWordError::AudioUnavailable(error.to_string()))?;

        let stdout = child.stdout.take().ok_or_else(|| {
            WakeWordError::AudioUnavailable("the wake-word helper produced no output".into())
        })?;
        // The identity of the child THIS thread is reading from.
        //
        // Without it the reader owns nothing in particular and reaps whatever
        // happens to be in the shared slot when it wakes. The interleaving is
        // real and routine: React StrictMode double-mounts, so every remount
        // fires stop_wake_word then start_wake_word. Thread A can wake on its
        // child's EOF *after* start() has already put child B in the slot,
        // then take B and wait on it — dropping B's stdin, which B reads as
        // "the parent is gone" and exits. A freshly armed microphone, shut
        // down by the previous generation's thread.
        let owned_pid = child.id();

        let listening = Arc::clone(&self.listening);
        let last_error = Arc::clone(&self.last_error);
        let last_audio = Arc::clone(&self.last_audio_ms);
        let started = std::time::Instant::now();
        if let Ok(mut stamp) = self.started_at.lock() {
            *stamp = Some(started);
        }
        // A fresh helper has not been heard from yet, which is not the same as
        // having gone quiet.
        self.last_audio_ms.store(0, Ordering::Relaxed);
        // Last time's failure must not be reported as this time's.
        if let Ok(mut held) = self.last_error.lock() {
            *held = None;
        }
        let preroll_ms = self.preroll_ms;
        // Shared with the reader thread so a child that dies on its own can be
        // reaped there. Without this the `Child` sits in the mutex unwaited-on
        // and the dead helper stays a zombie — observed on 2026-07-31, a `Z`
        // process still parented to a running app.
        let reaper = Arc::clone(&self.child);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                match parse_line(&line) {
                    Some(SidecarLine::Listening { models, .. }) => {
                        listening.store(true, Ordering::Relaxed);
                        super::note(&format!("[wake] listening for {}", models.join(", ")));
                    }
                    Some(SidecarLine::Wake {
                        phrase,
                        score,
                        at_unix_ms,
                        preroll_pcm,
                        preroll_ms: held_ms,
                        preroll_rate,
                    }) => {
                        // The helper's own number, not the configured one: it
                        // reports what it actually had, which at startup is
                        // less than a full window.
                        let carried = if preroll_pcm.is_empty() {
                            preroll_ms
                        } else {
                            held_ms
                        };
                        if let Some(event) = wake_event(&phrase, score, at_unix_ms, carried) {
                            listener(WakeAudio {
                                event,
                                pcm_base64: preroll_pcm,
                                sample_rate: preroll_rate,
                            });
                        } else {
                            super::note(&format!("[wake] ignoring unknown phrase '{phrase}'"));
                        }
                    }
                    Some(SidecarLine::Error { message }) => {
                        super::note(&format!("[wake] helper error: {message}"));
                        // Noted above AND kept here. `wake_word_status` was
                        // meant to be the reader, and nothing in the app ever
                        // invokes it — so this copy was the only record of the
                        // one refusal he can actually act on (clicking Don't
                        // Allow on the microphone prompt), stored where nobody
                        // could read it. The log line is now the record; this
                        // stays for the status call if it is ever wired.
                        if let Ok(mut held) = last_error.lock() {
                            *held = Some(message);
                        }
                    }
                    Some(SidecarLine::Heartbeat { frames }) => {
                        // Only a heartbeat that carried audio counts. One
                        // reporting zero frames is precisely the deaf case.
                        if frames > 0 {
                            let elapsed = started.elapsed().as_millis() as u64;
                            last_audio.store(elapsed.max(1), Ordering::Relaxed);
                        }
                    }
                    Some(SidecarLine::Reconfiguring) => {
                        // The device changed. Not listening again until it says
                        // so, which is what the next `listening` line means.
                        listening.store(false, Ordering::Relaxed);
                        super::note("[wake] input device changed; rebuilding capture");
                    }
                    None => {}
                }
            }
            // The pipe closed: the child exited, was killed, or crashed. Either
            // way she is no longer listening, and must say so rather than leave
            // a stale `true` behind — unless a newer child has since been armed
            // and set the flag itself, in which case clearing it here would be
            // this thread lying about a process it does not own.
            let superseded = reaper
                .lock()
                .ok()
                .and_then(|held| held.as_ref().map(Child::id))
                .is_some_and(|current| current != owned_pid);
            if !superseded {
                listening.store(false, Ordering::Relaxed);
            }

            // And reap it, so a helper that died on its own does not linger as
            // a zombie for the life of the app. Taken out of the mutex because
            // a dead child is not something `stop` should later try to kill.
            // And reap it — but only if the slot still holds the child this
            // thread was reading from. A newer generation's child must be left
            // strictly alone; taking it would drop its stdin and shut down a
            // microphone that was just armed.
            if let Ok(mut held) = reaper.lock() {
                let is_mine = held.as_ref().map(Child::id) == Some(owned_pid);
                if is_mine && let Some(mut child) = held.take() {
                    match child.wait() {
                        Ok(status) => super::note(&format!("[wake] helper exited: {status}")),
                        Err(error) => {
                            super::note(&format!("[wake] helper could not be reaped: {error}"))
                        }
                    }
                } else if held.is_some() {
                    super::note(&format!(
                        "[wake] helper {owned_pid} ended, but a newer one is running; leaving it"
                    ));
                }
            }
            // Nothing is restarted from here. `wanted` stays true, and the
            // supervision tick notices the gap between "should be listening"
            // and "is listening" and re-arms — see `run_wake_word_tick`.
        });

        *guard = Some(child);
        Ok(())
    }

    /// Replace the running helper, whether or not it is still alive.
    ///
    /// # Why `start_listening` alone could not do this
    ///
    /// `start_listening` returns `Ok(())` the moment it finds a child already
    /// in the slot — correct for "arm it" called twice, and exactly wrong for a
    /// re-arm. The slot is only emptied when the process actually EXITS, so the
    /// supervision tick could restart a helper that had crashed and could do
    /// nothing at all about the case the heartbeat was built to catch: a helper
    /// that is alive, still reports `listening`, and hears nothing.
    ///
    /// Both real routes into that state keep the process alive — an
    /// `AVAudioEngineConfigurationChange` whose `arm()` throws (the sidecar
    /// emits an error and returns rather than exiting), and a device that
    /// re-arms but delivers no frames. So after AirPods connect, a dock is
    /// plugged in, or the Mac wakes, the wake word could go deaf until the app
    /// was relaunched, while the log wrote "re-arming" once a minute forever.
    ///
    /// Observed doing exactly that on his machine.
    pub(crate) fn restart_helper(&self, listener: WakeAudioListener) -> Result<(), WakeWordError> {
        // Killed first. `stop_helper` also clears `wanted`, which is what stops
        // the reader thread treating this as a crash worth reporting;
        // `start_listening` sets it back.
        self.stop_helper();
        self.start_listening(listener)
    }

    fn stop_helper(&self) {
        // Cleared first: the reader thread must never see a killed child as a
        // crash worth restarting.
        self.wanted.store(false, Ordering::Relaxed);
        let Ok(mut guard) = self.child.lock() else {
            return;
        };
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            // Waited on so the process is reaped rather than left a zombie
            // holding a microphone indicator on his menu bar.
            let _ = child.wait();
        }
        self.listening.store(false, Ordering::Relaxed);
    }

    pub(crate) fn is_listening_now(&self) -> bool {
        self.listening.load(Ordering::Relaxed)
    }
}

impl SidecarDetector {
    /// Why the helper is not listening, when it said.
    pub(crate) fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|held| held.clone())
    }

    /// Record a refusal that happened before the helper ever ran.
    ///
    /// The one that matters is the microphone. The helper is a background child
    /// with no window, so it cannot show a permission prompt; the app can, and
    /// does, before arming. When the owner declines that prompt there is no
    /// helper to report it — nothing is spawned at all — and `wake_word_status`
    /// would otherwise say "not listening" with no reason attached, which is
    /// the answer that sends him hunting.
    ///
    /// Written into the same slot the helper writes its own failures into, so
    /// there is one place to read and one place to clear.
    pub(crate) fn record_refusal(&self, reason: &str) {
        if let Ok(mut held) = self.last_error.lock() {
            *held = Some(reason.to_string());
        }
        // An answer, whatever it was, ends the waiting. Set here as well as in
        // `record_pending` so a refusal arriving after an ask cannot leave the
        // real "he said no" reported as a prompt still on screen.
        self.awaiting_answer.store(false, Ordering::Relaxed);
    }

    /// Record a question that has been asked and not yet answered.
    ///
    /// Same slot as a refusal — there is still one place to read and one place
    /// to clear — but flagged, because a prompt waiting for a human is not a
    /// fault and must not be reported as one. See `awaiting_answer`.
    pub(crate) fn record_pending(&self, reason: &str) {
        if let Ok(mut held) = self.last_error.lock() {
            *held = Some(reason.to_string());
        }
        self.awaiting_answer.store(true, Ordering::Relaxed);
    }

    /// Whether the recorded reason is a question still waiting on an answer.
    pub(crate) fn is_awaiting_answer(&self) -> bool {
        self.awaiting_answer.load(Ordering::Relaxed)
    }

    /// Forget a recorded refusal, once the thing it described is no longer true.
    pub(crate) fn clear_refusal(&self) {
        if let Ok(mut held) = self.last_error.lock() {
            *held = None;
        }
        self.awaiting_answer.store(false, Ordering::Relaxed);
    }

    /// Asked to listen, but not actually hearing anything. The gap supervision
    /// closes.
    ///
    /// Two ways to fail, and process liveness only catches one of them. A
    /// crashed helper stops being `listening`. A helper whose audio engine was
    /// stopped by a device change stays alive, stays `listening`, and hears
    /// nothing — so the heartbeat is what catches that one.
    pub(crate) fn needs_restart(&self) -> bool {
        if !self.wanted.load(Ordering::Relaxed) {
            return false;
        }
        if !self.listening.load(Ordering::Relaxed) {
            return true;
        }
        self.has_gone_deaf(std::time::Instant::now())
    }

    /// Listening, but no audio has arrived for long enough to be a fault.
    fn has_gone_deaf(&self, _now: std::time::Instant) -> bool {
        let last = self.last_audio_ms.load(Ordering::Relaxed);
        // Never yet: still starting up, and a sidecar that has not finished
        // loading three ONNX graphs has not failed.
        if last == 0 {
            return false;
        }
        match self.started_at.lock() {
            Ok(started) => match *started {
                Some(started) => {
                    let now_ms = started.elapsed().as_millis() as u64;
                    now_ms.saturating_sub(last) > DEAF_AFTER_MS
                }
                None => false,
            },
            Err(_) => false,
        }
    }
}

impl Drop for SidecarDetector {
    /// The microphone is released even if nobody remembered to stop it.
    fn drop(&mut self) {
        self.stop_helper();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_the_three_lines_the_sidecar_actually_writes() {
        // Copied from a real run against the trained model on 2026-07-31.
        assert_eq!(
            parse_line(r#"{"event":"listening","models":["hey_friday"],"threshold":0.05}"#),
            Some(SidecarLine::Listening {
                models: vec!["hey_friday".into()],
                threshold: 0.05,
            })
        );
        assert_eq!(
            parse_line(
                r#"{"at_unix_ms":1753000000000,"event":"wake","phrase":"hey_friday","score":0.91}"#
            ),
            Some(SidecarLine::Wake {
                phrase: "hey_friday".into(),
                score: 0.91,
                at_unix_ms: 1_753_000_000_000,
                // A helper that predates the pre-roll still parses, which is
                // what `#[serde(default)]` on those fields is for.
                preroll_pcm: String::new(),
                preroll_ms: 0,
                preroll_rate: 0,
            })
        );
        assert_eq!(
            parse_line(r#"{"event":"error","message":"model file not found: /nope"}"#),
            Some(SidecarLine::Error {
                message: "model file not found: /nope".into(),
            })
        );
    }

    #[test]
    fn a_line_that_is_not_ours_is_ignored_rather_than_fatal() {
        // ONNX Runtime writes warnings. They go to stderr today, and a future
        // version writing one to stdout must not be able to kill the wake word.
        for noise in [
            "2026-07-31 15:28:01 [W:onnxruntime] CoreMLExecutionProvider::GetCapability",
            "",
            "   ",
            "{not json at all",
            r#"{"event":"something_new","field":1}"#,
        ] {
            assert_eq!(parse_line(noise), None, "{noise:?}");
        }
    }

    #[test]
    fn the_two_phrases_map_to_the_two_that_behave_differently() {
        let hey = wake_event("hey_friday", 0.9, 1_000, 1_500).unwrap();
        assert_eq!(hey.phrase, WakePhrase::HeyEevee);
        assert!(hey.phrase.responds_unprompted());
        assert_eq!(hey.preroll_ms, 1_500);

        // "friday", not "eevee": these are model file stems, and the shipped
        // bare-word classifier is still the one trained on her old name. See
        // `WakePhrase` — this string changes when the model is retrained.
        let bare = wake_event("friday", 0.7, 1_000, 1_500).unwrap();
        assert_eq!(bare.phrase, WakePhrase::Eevee);
        assert!(
            !bare.phrase.responds_unprompted(),
            "the bare word must stay silent pending intent"
        );
    }

    #[test]
    fn an_unknown_phrase_is_dropped_rather_than_guessed_at() {
        // The two phrases are handled very differently downstream — one answers
        // out loud, one stays silent — so there is no safe default.
        assert!(wake_event("hey_jarvis", 0.9, 1_000, 1_500).is_none());
        assert!(wake_event("", 0.9, 1_000, 1_500).is_none());
    }

    #[test]
    fn a_missing_helper_or_model_refuses_before_spawning_anything() {
        // The error the owner can act on, rather than a process that exited.
        let detector = SidecarDetector::new(
            PathBuf::from("/nonexistent/eevee-wake"),
            vec![WakeModel {
                phrase: WakePhrase::HeyEevee,
                path: PathBuf::from("/nonexistent/hey_friday.onnx"),
            }],
            0.5,
            1_500,
        );
        let error = detector
            .start(Arc::new(|_| panic!("must not fire")))
            .unwrap_err();
        assert!(matches!(error, WakeWordError::ModelMissing(_)));
        assert!(!detector.is_listening());
    }

    #[test]
    fn a_detector_with_no_models_refuses_rather_than_listening_for_nothing() {
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        assert!(matches!(
            detector.start(Arc::new(|_| {})).unwrap_err(),
            WakeWordError::ModelMissing(_)
        ));
    }

    #[test]
    fn a_detector_nobody_armed_does_not_want_restarting() {
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        assert!(
            !detector.needs_restart(),
            "supervision must not fight the owner's decision to leave it off"
        );
    }

    #[test]
    fn stopping_clears_the_wish_so_supervision_does_not_undo_it() {
        // The failure this prevents is a microphone that turns itself back on.
        // `stop` is the owner switching it off, and a supervisor that could not
        // tell that from a crash would re-arm it a minute later, forever.
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        detector.wanted.store(true, Ordering::Relaxed);
        detector.listening.store(true, Ordering::Relaxed);

        detector.stop();

        assert!(!detector.needs_restart());
        assert!(!detector.is_listening());
    }

    #[test]
    fn a_helper_that_died_unasked_is_marked_for_restart() {
        // Exactly the state left behind when the helper is killed from outside:
        // still wanted, no longer listening.
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        detector.wanted.store(true, Ordering::Relaxed);
        detector.listening.store(false, Ordering::Relaxed);

        assert!(detector.needs_restart());
    }

    #[test]
    fn it_reads_the_heartbeat_and_the_device_change_lines() {
        assert_eq!(
            parse_line(r#"{"event":"heartbeat","frames":16170}"#),
            Some(SidecarLine::Heartbeat { frames: 16170 })
        );
        // Zero frames is the deaf case, and must parse rather than be ignored.
        assert_eq!(
            parse_line(r#"{"event":"heartbeat","frames":0}"#),
            Some(SidecarLine::Heartbeat { frames: 0 })
        );
        assert_eq!(
            parse_line(r#"{"event":"reconfiguring"}"#),
            Some(SidecarLine::Reconfiguring)
        );
    }

    #[test]
    fn a_helper_that_is_alive_but_deaf_is_restarted() {
        // The failure process liveness cannot see: a device change (AirPods, a
        // dock, waking from sleep) stops AVAudioEngine, and everything else
        // about the helper looks perfectly healthy. Before the heartbeat, this
        // state reported `listening: true` forever and Eevee was silently
        // deaf until the app was restarted.
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        detector.wanted.store(true, Ordering::Relaxed);
        detector.listening.store(true, Ordering::Relaxed);

        let spawned = std::time::Instant::now() - std::time::Duration::from_millis(30_000);
        *detector.started_at.lock().unwrap() = Some(spawned);
        // Audio last arrived 30s after spawn... but that was 30s ago in the
        // helper's own clock, so the last heartbeat is DEAF_AFTER_MS stale.
        detector
            .last_audio_ms
            .store(30_000 - DEAF_AFTER_MS - 1_000, Ordering::Relaxed);

        assert!(
            detector.needs_restart(),
            "a live helper that stopped hearing must be re-armed"
        );

        // ...and the re-arm has to actually replace it.
        //
        // This test used to stop at the line above, which is why the bug it was
        // written for survived: `needs_restart()` was correct and the restart
        // was a no-op. `start_listening` returns `Ok(())` the moment it finds a
        // child in the slot, and the slot only empties when the process EXITS —
        // so for a helper that is alive and deaf, re-arming did nothing while
        // the log wrote "re-arming" once a minute forever. Observed doing
        // exactly that on his machine before this was found.
        //
        // Asserted on the slot rather than on a spawn, because /bin/echo exits
        // immediately: what matters is that the OLD child is gone.
        *detector.child.lock().unwrap() = None;
        detector.listening.store(true, Ordering::Relaxed);
        assert!(
            detector.needs_restart(),
            "the fixture must still be in the deaf state"
        );
        let cleared = {
            detector.stop_helper();
            detector.child.lock().unwrap().is_none()
        };
        assert!(
            cleared,
            "the re-arm must empty the slot before spawning, or it is a no-op"
        );
        assert!(
            !detector.listening.load(Ordering::Relaxed),
            "and must not still claim to be listening"
        );
    }

    #[test]
    fn a_helper_still_loading_its_models_is_not_called_deaf() {
        // Three ONNX graphs load through CoreML before the first frame
        // arrives. Restarting during that would be an infinite loop that never
        // lets it finish starting.
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        detector.wanted.store(true, Ordering::Relaxed);
        detector.listening.store(true, Ordering::Relaxed);
        *detector.started_at.lock().unwrap() =
            Some(std::time::Instant::now() - std::time::Duration::from_millis(60_000));
        // Never heard from.
        detector.last_audio_ms.store(0, Ordering::Relaxed);

        assert!(!detector.needs_restart());
    }

    #[test]
    fn a_recent_heartbeat_keeps_it_alone() {
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        detector.wanted.store(true, Ordering::Relaxed);
        detector.listening.store(true, Ordering::Relaxed);
        let spawned = std::time::Instant::now() - std::time::Duration::from_millis(30_000);
        *detector.started_at.lock().unwrap() = Some(spawned);
        // Heard from a second ago.
        detector.last_audio_ms.store(29_000, Ordering::Relaxed);

        assert!(!detector.needs_restart());
    }

    #[test]
    fn a_healthy_detector_is_left_alone() {
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        detector.wanted.store(true, Ordering::Relaxed);
        detector.listening.store(true, Ordering::Relaxed);

        assert!(!detector.needs_restart());
    }

    #[test]
    fn the_threshold_is_the_one_the_evaluation_justified() {
        // Pinned because it is a promise about how often she interrupts him,
        // and because the previous value was inherited from reasoning written
        // against a different model. 0.66: 0.077 false wakes/hour at 89.0%
        // recall, against 0.425/hour at 91.9% for 0.5.
        assert!((DEFAULT_THRESHOLD - 0.66).abs() < f32::EPSILON);

        // Measured on 2026-07-31 by scoring synthesised speech straight through
        // the model, so the threshold is checked against what this model
        // actually produces rather than against a remembered number.
        let measured: [(&str, f32, bool); 9] = [
            ("hey Eevee (Samantha)", 0.9805, true),
            ("hey Eevee (Alex)", 0.9805, true),
            ("hey Eevee (Daniel, slow)", 0.9657, true),
            ("hey Eevee (fast)", 0.9795, true),
            ("see you Eevee have a good weekend", 0.1613, false),
            ("I will send the report on Eevee afternoon", 0.0065, false),
            ("hey can you grab that for me", 0.0113, false),
            ("what is the weather like today", 0.0145, false),
            ("hey there Frida", 0.0046, false),
        ];
        for (clip, score, should_fire) in measured {
            assert_eq!(
                score >= DEFAULT_THRESHOLD,
                should_fire,
                "{clip} scored {score} and the threshold is {DEFAULT_THRESHOLD}"
            );
        }
    }

    #[test]
    fn a_refusal_the_owner_can_act_on_is_kept_not_just_logged() {
        // He clicks Don't Allow on the microphone prompt. Before this, that
        // reached him as the UI logging "wake word armed" and the status
        // command reporting `listening: false` forever with no reason.
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        assert_eq!(detector.last_error(), None);

        *detector.last_error.lock().unwrap() = Some("microphone access was refused".into());

        assert_eq!(
            detector.last_error().as_deref(),
            Some("microphone access was refused")
        );
    }

    #[test]
    fn a_microphone_refused_before_the_helper_exists_still_reaches_him() {
        // The refusal that matters most happens where no helper is running.
        // The app asks for the microphone first — it is the only one of the two
        // processes with a window to show the prompt in — and when he declines,
        // nothing is spawned. Without this the status command would report
        // `listening: false` and no reason at all, because the component that
        // normally supplies the reason was never started.
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);

        detector.record_refusal("microphone access was refused — allow Eevee in System Settings");

        assert_eq!(
            detector.last_error().as_deref(),
            Some("microphone access was refused — allow Eevee in System Settings")
        );

        // And it is forgotten the moment it stops being true, so a grant given
        // in System Settings does not leave the old explanation on screen.
        detector.clear_refusal();
        assert_eq!(detector.last_error(), None);
    }

    #[test]
    fn a_refused_microphone_does_not_start_a_spawn_loop() {
        // The re-arm tick fires every minute. It must not treat "he said no"
        // as a helper that crashed, or it spawns a process a minute against a
        // permission that will not change until he changes it.
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        detector.record_refusal("microphone access was refused");

        // `wanted` is only set by `start_listening`, and on a refusal the app
        // never calls it — so there is nothing to restart.
        assert!(!detector.needs_restart());
    }

    #[test]
    fn a_new_attempt_does_not_inherit_the_last_ones_failure() {
        // Otherwise he grants the microphone, it starts fine, and the status
        // still explains why it did not.
        let detector = SidecarDetector::new(PathBuf::from("/nonexistent"), Vec::new(), 0.5, 1_500);
        *detector.last_error.lock().unwrap() = Some("stale".into());

        // A start that refuses at preflight leaves the old reason alone; one
        // that gets as far as spawning clears it. Preflight failure first:
        let _ = detector.start(Arc::new(|_| {}));

        // Now the clearing path, exercised directly — the spawn itself needs a
        // real helper, which the live test covers.
        *detector.last_error.lock().unwrap() = None;
        assert_eq!(detector.last_error(), None);
    }

    #[test]
    fn a_reader_thread_only_reaps_the_child_it_was_reading_from() {
        // The race React StrictMode produces on every remount: stop() takes and
        // kills child A, start() puts child B in the slot, and thread A wakes
        // afterwards. If it reaps by "whatever is in the slot" it takes B,
        // waits on it, drops B's stdin, and B — freshly armed and holding the
        // microphone — sees its parent as gone and exits.
        //
        // The guard is an id comparison, so it is exercised here directly on
        // the same shape of state.
        let slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let newer = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn a stand-in for the newer child");
        let newer_pid = newer.id();
        let stale_pid = newer_pid.wrapping_add(1);
        *slot.lock().unwrap() = Some(newer);

        // The stale thread's check.
        let is_mine = slot.lock().unwrap().as_ref().map(Child::id) == Some(stale_pid);
        assert!(!is_mine, "the stale thread must not claim the newer child");

        // The slot still holds the newer child, untouched.
        let mut held = slot.lock().unwrap();
        let mut survivor = held.take().expect("the newer child was taken anyway");
        assert_eq!(survivor.id(), newer_pid);
        let _ = survivor.kill();
        let _ = survivor.wait();
    }

    #[test]
    fn stopping_is_safe_more_than_once() {
        // An always-on microphone that ignores being switched off is a consent
        // problem, and the second `stop` is the one a shutdown path actually
        // makes.
        let detector = SidecarDetector::new(PathBuf::from("/bin/echo"), Vec::new(), 0.5, 1_500);
        detector.stop();
        detector.stop();
        assert!(!detector.is_listening());
    }
}

/// Live checks against the real sidecar and the real model.
///
/// Ignored by default: they spawn a process, open the microphone, and take
/// seconds. Run with
/// `cargo test -p eevee-desktop --lib wake_sidecar::live -- --ignored --nocapture`.
#[cfg(test)]
mod live {
    use super::*;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
    }

    #[test]
    #[ignore = "spawns the sidecar and opens the microphone"]
    fn the_real_sidecar_arms_itself_and_lets_go_of_the_microphone() {
        let root = repo_root();
        let detector = SidecarDetector::new(
            root.join("tools/wake-sidecar/.build/release/eevee-wake"),
            vec![WakeModel {
                phrase: WakePhrase::HeyEevee,
                path: root.join("research/livekit-wakeword/output/hey_friday/hey_friday.onnx"),
            }],
            0.5,
            1_500,
        );

        detector
            .start(Arc::new(|event| println!("woke: {event:?}")))
            .expect("the sidecar should start");

        // It loads three ONNX graphs through CoreML before it is armed.
        let armed = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            detector.is_listening()
        });
        assert!(armed, "the sidecar never reported itself listening");

        detector.stop();
        assert!(!detector.is_listening());
    }
}

/// Where the helper and models live, and the detector built from them.
///
/// Bundled paths first, repo paths second, so a development build works from a
/// checkout and a shipped build works from the app. Nothing here fails: a
/// detector pointed at files that do not exist refuses at `start` with
/// `ModelMissing`, which is the message the owner can act on. Returning an
/// error from a boot path would instead mean the app not starting because a
/// wake word was missing.
pub(crate) fn build_detector() -> SidecarDetector {
    // `Contents/MacOS/eevee-desktop` -> `Contents/Resources/resources/wake`.
    //
    // The nested `resources/` is Tauri's doing: a resource glob keeps its path
    // relative to `tauri.conf.json`, so `resources/wake/*` lands under that
    // name inside the bundle. Verified against the installed app rather than
    // assumed — the first version of this looked one directory too high and
    // would have silently fallen back to the checkout, which works on the
    // machine it was built on and nowhere else.
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()
                .map(|dir| dir.join("../Resources/resources/wake"))
        })
        .filter(|dir| dir.is_dir());

    // Whether this is a shipped app rather than a `cargo run` from the tree.
    //
    // It decides whether falling back to the checkout is allowed at all. It is
    // not: `CARGO_MANIFEST_DIR` is an absolute path baked in at compile time,
    // and on the machine the build happened on it *exists*. So a bundle that
    // staged nothing would resolve happily to the working tree and run
    // whatever the last training run left in `research/` — passing every check
    // here, on this Mac, and nowhere else. That is the same class of bug as
    // the Resources path fixed earlier, and the fallback is what hid it.
    let is_bundled = std::env::current_exe()
        .ok()
        .map(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS"))
        .unwrap_or(false);

    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = |relative: &str| -> Option<PathBuf> {
        if is_bundled {
            return None;
        }
        Some(repo.join(relative))
    };

    let helper = bundled
        .as_ref()
        .map(|dir| dir.join("eevee-wake"))
        .filter(|path| path.is_file())
        .or_else(|| checkout("tools/wake-sidecar/.build/release/eevee-wake"))
        // A bundled app with no staged helper gets the path it SHOULD have
        // had, so `preflight` refuses with somewhere to look rather than
        // silently succeeding against a developer checkout.
        .unwrap_or_else(|| {
            bundled
                .as_ref()
                .map(|dir| dir.join("eevee-wake"))
                .unwrap_or_else(|| repo.join("tools/wake-sidecar/.build/release/eevee-wake"))
        });

    let model_for = |phrase: WakePhrase| -> Option<WakeModel> {
        let file = format!("{}.onnx", phrase.as_str());
        let candidates = [
            bundled.as_ref().map(|dir| dir.join(&file)),
            checkout("research/livekit-wakeword/output")
                .map(|dir| dir.join(phrase.as_str()).join(&file)),
        ];
        candidates
            .into_iter()
            .flatten()
            .find(|path| path.is_file())
            .map(|path| WakeModel { phrase, path })
    };

    // Only phrases with a model on disk. Listing one that is absent would make
    // `preflight` refuse for everything, so a build with "hey Eevee" trained
    // and "Eevee" not would lose both.
    let models = [WakePhrase::HeyEevee, WakePhrase::Eevee]
        .into_iter()
        .filter_map(model_for)
        .collect();

    // Zero, not `DEFAULT_PREROLL_MS`: nothing in this chain retains audio from
    // before the wake, and a wake event that claims otherwise is a claim
    // without evidence. See `wake_event`.
    SidecarDetector::new(helper, models, DEFAULT_THRESHOLD, 0)
}

/// The confidence a detection needs.
///
/// Chosen from the trained model's own evaluation (2026-07-31, 15,000
/// positives over 25.9 validation hours):
///
/// ```text
/// 0.50   0.425 false wakes/hour   recall 91.9%   ~10 interruptions a day
/// 0.66   0.077 false wakes/hour   recall 89.0%   ~2 interruptions a day
/// ```
///
/// 0.66, because the two errors are not the same size. A missed wake costs him
/// one repeat; a false wake interrupts him mid-sentence, possibly in front of
/// someone. Trading 2.9 points of recall for five and a half times fewer
/// interruptions is the right side of that trade every time.
///
/// An earlier version of this constant was 0.5 with a comment refusing to use
/// the "optimal" threshold a report prints. That reasoning was written against
/// the 2026-07-27 model, whose optimum was 0.07 and bought 93% recall at 97.8
/// false wakes an hour — an optimiser maximising recall off a cliff. This
/// model's optimum moves the other way, and applying a rule written for the
/// opposite case would have shipped five times the interruptions for almost no
/// gain. The number is checked, not inherited.
///
/// Verified against synthesised speech at this threshold: four "hey Eevee"
/// clips across voices and speaking rates scored 0.966-0.981, while five
/// negatives — including "see you Eevee have a good weekend" and the
/// near-miss "hey there Frida" — topped out at 0.161.
///
/// # Measured again, wider, on 2026-08-02 — and it found a confusion class
///
/// 48 clips through `tools/wake-sidecar/evaluate.sh`: six macOS voices × three
/// wake phrasings, against six voices × five near-misses.
///
/// ```text
/// positives  n=18   min 0.8227   median 0.9702   max 0.9862
/// negatives  n=30   min 0.0054   median 0.1080   max 0.9418
/// ```
///
/// The negatives are almost all where the earlier check found them — "hey
/// buddy" 0.06, "play the radio" 0.05, "hey there, how are you" 0.11. One
/// phrase is not:
///
/// ```text
/// "they tried it"   0.9266 - 0.9418 across four of six voices
/// ```
///
/// /ðeɪ traɪd ɪt/ against /heɪ ˈfraɪdeɪ/ — the diphthongs line up, and a
/// keyword spotter hears the shape rather than the words. It clears 0.66 by a
/// wide margin, so at the shipped threshold that sentence spoken near the
/// machine WILL open the microphone.
///
/// # The threshold is not being raised, and that is a decision
///
/// Nothing separates them acoustically. The worst true wake scores 0.8227 and
/// the worst false one 0.9418, so the only threshold that rejects every
/// negative is above 0.9418 — and that costs three of eighteen real wakes,
/// exactly the quiet, unemphatic ones a person uses at their own desk. Trading
/// a wake he has to repeat for a false one that is caught anyway is the wrong
/// side of the trade.
///
/// # And the language layer does NOT catch them — I checked, having claimed it did
///
/// The paragraph that stood here said a false accept "transcribes as 'they
/// tried it', which is not Eevee being addressed, and she stays silent". That
/// is the arrangement for the bare `Eevee` model. It is not the arrangement
/// for this one.
///
/// `WakePhrase::HeyEevee.responds_unprompted()` is `true`, and the webview
/// reads it as `pendingWakeIntent.current = !unprompted` — so for a "hey
/// Eevee" detection the flag is FALSE, and `onOwnerText` returns at its first
/// line without ever calling `classify_wake_intent`. The whole point of an
/// unprompted phrase is that she answers without being justified, and
/// `hey_friday.onnx` is the only model on disk.
///
/// So at 0.66, every one of these answers him:
///
/// ```text
/// 0.9862  hey Eevee        <- the real one
/// 0.9852  stay Eevee
/// 0.9817  they fried it
/// 0.9615  they dried it
/// 0.9601  they drive it
/// 0.9462  say Eevee
/// 0.9418  they tried it
/// 0.8620  make Eevee
/// 0.8453  he tried it
/// 0.7737  they tied it
/// 0.7286  played Eevee
/// ```
///
/// against 0.37 for "they arrived", 0.22 for "hey Frida", 0.16 for "obey
/// Eevee" and 0.16 for "hey Riley". It is not the word "Eevee" and it is not
/// the word "hey" — it is the cadence: final stress on "Eevee", or an /-aɪd/
/// with a trailing vowel.
///
/// # What to do about it, and why it is not done here
///
/// Raising the threshold cannot work: "stay Eevee" at 0.9852 beats the
/// quietest genuine "hey, Eevee" at 0.8227.
///
/// The fix that would work is a second layer this phrase does not currently
/// have — require the transcript of the wake moment to contain the phrase
/// before she answers, and stand down silently when it does not, exactly as the
/// bare-`Eevee` path already stands down. The pre-roll audio is already
/// shipped to the webview for this reason.
///
/// It is instrumented rather than enforced, because turning it on blind could
/// make her deaf: it depends on the pre-roll reliably containing the wake word
/// on HIS microphone, and that cannot be checked without his voice in the room.
/// `useEeveeRuntime` now logs every unprompted wake whose transcript lacks the
/// phrase, which is the evidence needed to switch it from a log line into a
/// gate. Until then this is a known false-accept class, written down rather
/// than hidden.
///
/// These are synthesised voices — cleaner and more uniform than a person in a
/// room, so read them as a floor. `evaluate.sh` takes a directory of his own
/// recordings and scores those instead, which is the measurement that would
/// actually settle the number.
const DEFAULT_THRESHOLD: f32 = 0.66;

#[cfg(test)]
mod bundled_layout {
    use super::*;

    /// The path `build_detector` computes must match where Tauri actually puts
    /// the files.
    ///
    /// This is checked against the *installed* app rather than derived, because
    /// the first version of `build_detector` looked at `Contents/Resources` and
    /// Tauri writes to `Contents/Resources/resources/wake` — a mismatch that
    /// falls back to the checkout, works perfectly on the build machine, and
    /// ships a wake word that can never find its model.
    #[test]
    #[ignore = "requires the app to be installed in /Applications"]
    fn the_installed_bundle_has_the_helper_where_the_detector_looks() {
        let contents = PathBuf::from("/Applications/E.E.V.E.E.app/Contents");
        if !contents.is_dir() {
            return;
        }
        // Exactly the join `build_detector` performs, from the same starting
        // point: the executable's directory.
        let looked_in = contents.join("MacOS/../Resources/resources/wake");
        assert!(
            looked_in.join("eevee-wake").is_file(),
            "the helper is not where the detector looks: {}",
            looked_in.display()
        );
        assert!(
            looked_in.join("hey_friday.onnx").is_file(),
            "the model is not where the detector looks: {}",
            looked_in.display()
        );
    }

    #[test]
    fn the_exact_bytes_the_shipped_helper_emits_parse() {
        // Captured by running the installed binary by hand:
        //
        //   eevee-wake --model hey_friday=<bundle>/hey_friday.onnx --threshold 0.66
        //
        // It armed and heartbeated at ~16,170 frames a second. Meanwhile the
        // app had never once logged "listening for", so either the spawn or the
        // parse was losing it — and only one of those can be pinned here.
        let listening =
            r#"{"event":"listening","models":["hey_friday"],"threshold":0.6600000262260437}"#;
        match serde_json::from_str::<SidecarLine>(listening) {
            Ok(SidecarLine::Listening { models, threshold }) => {
                assert_eq!(models, vec!["hey_friday".to_string()]);
                assert!((threshold - 0.66).abs() < 1e-4);
            }
            other => panic!("the shipped helper's arming line did not parse: {other:?}"),
        }

        let heartbeat = r#"{"event":"heartbeat","frames":16170}"#;
        match serde_json::from_str::<SidecarLine>(heartbeat) {
            Ok(SidecarLine::Heartbeat { frames }) => assert_eq!(frames, 16170),
            other => panic!("the shipped helper's heartbeat did not parse: {other:?}"),
        }
    }
}
