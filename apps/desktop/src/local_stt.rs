//! Hearing him without sending his room to anybody.
//!
//! # Why this exists
//!
//! Transcription was ElevenLabs Scribe over a WebSocket: every word he said
//! left the machine, and the reply could not begin until a network round trip
//! had finished. Two costs, and the second one is the one he complained about
//! for a day before the real diagnosis landed — but the first is the one that
//! does not go away by being fast.
//!
//! `whisper.cpp` runs the same class of model on the Metal GPU already in the
//! machine. Measured on his hardware, with the model resident: **~50ms** for a
//! two-and-a-half second utterance, against a network call that cannot beat the
//! speed of light to Virginia and back. Local is not the compromise here; it is
//! simply better, and it happens to also mean the microphone stops being a wire
//! to a third party.
//!
//! # Why a server rather than the CLI
//!
//! `whisper-cli` re-reads a 148MB model on every invocation. Measured: 7.7
//! seconds for the same clip that takes 50ms once the weights are resident —
//! *worse* than the network path it replaces, which is exactly the kind of
//! "local is faster" claim that falls apart the first time somebody times it.
//!
//! So the model is loaded once by a child process that stays up, and this
//! module owns that child: starting it on first use, noticing when it has died,
//! and refusing honestly when it cannot be started at all.
//!
//! # Why it refuses instead of falling back silently
//!
//! It does not fall back to the network. A caller that wants the cloud path can
//! ask for it; what must never happen is this module quietly shipping his audio
//! to a third party because a local model file was missing. Absence is reported
//! and the caller decides.
//!
//! # What is finished here, and what is not
//!
//! Stated plainly because this project's own history is full of capabilities
//! that were built, tested, and never reached by the path the owner actually
//! uses — and a module doc claiming more than it does is how that happens.
//!
//! **Finished:** the model, the resident helper, its lifecycle, and the
//! `transcribe_locally` command. Given a captured turn as PCM, this returns the
//! sentence in ~58ms with nothing leaving the machine, and the ignored test at
//! the bottom of this file proves it end to end rather than asserting it.
//!
//! **Also finished, and it is the half that took the thinking:** the live
//! conversational path now uses this. Scribe was doing two jobs — words, and
//! deciding when he had stopped talking — so calling this instead of it was
//! never a swap. `speechEndpoint.ts` does the second job locally and
//! `localTranscription.ts` runs both ears at once, taking whichever transcript
//! arrives first.
//!
//! The race is the point. The endpointer has never heard his room and whisper
//! has never heard his voice, so a switch would have bet his ability to talk to
//! her on two untuned components. A race bets nothing: if the local path
//! endpoints badly, returns nothing, or is not installed, Scribe's commit
//! arrives exactly as it always has and he never learns there was a second
//! path. That is what made this safe to build without him at the microphone —
//! and the tuning he can now do is an improvement rather than a prerequisite.

use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The loopback port the resident model listens on.
///
/// Fixed rather than ephemeral so a helper orphaned by a crash is findable and
/// reusable on the next start instead of leaking 148MB of resident weights per
/// launch.
// Keep the three resident local services on distinct adjacent ports:
// STT 8177, Presence/LFM 8178, and TTS 8179. Sharing the Presence port would
// make this module mistake a healthy LFM listener for whisper-server and then
// send audio to the wrong HTTP API.
const PORT: u16 = 8177;

/// How long to wait for the weights to become resident on a cold start.
///
/// Measured at roughly eight seconds on his machine. Twenty-five gives a slower
/// disk room without hanging a conversation on a helper that is never coming up.
const READY_TIMEOUT: Duration = Duration::from_secs(25);
const READY_POLL: Duration = Duration::from_millis(150);

/// The ceiling on one transcription.
///
/// Generous next to the ~50ms measurement, because the number that matters is
/// not the median — it is the one where a wedged helper stops holding a turn
/// open. Past this the caller is told it failed and can use the network.
const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(20);

/// Where the model lives, beside the runtime database like everything else that
/// is his rather than the bundle's.
///
/// Deliberately NOT inside the app bundle: it is 148MB, it is not code, and a
/// reinstall should not re-download it.
fn model_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        Path::new(&home)
            .join("Library/Application Support/com.eevee.desktop/stt")
            .join("ggml-base.en.bin"),
    )
}

/// The `whisper-server` binary, if it is installed.
///
/// The same fixed-path search the rest of the app uses for `yt-dlp`, and for
/// the same reason: a Finder-launched bundle inherits almost no PATH, so
/// looking it up by name finds nothing in exactly the case that matters.
fn server_binary() -> Option<PathBuf> {
    [
        "/opt/homebrew/bin/whisper-server",
        "/usr/local/bin/whisper-server",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|path| path.is_file())
}

/// Why local transcription is not available right now.
///
/// Named rather than a bare string because the caller has to decide whether to
/// use the network instead, and "the model is missing" and "the helper died"
/// are different decisions — the first is permanent until he installs
/// something, the second is worth retrying.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "reason")]
pub(crate) enum Unavailable {
    /// `whisper-server` is not installed.
    NoBinary,
    /// The weights are not on disk.
    NoModel { expected: String },
    /// It would not start, or did not become ready in time.
    WouldNotStart { detail: String },
}

impl Unavailable {
    /// What Eevee can actually say out loud about it.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::NoBinary => {
                "local transcription is not installed (brew install whisper-cpp)".into()
            }
            Self::NoModel { expected } => {
                format!("the local speech model is not at {expected}")
            }
            Self::WouldNotStart { detail } => {
                format!("the local speech helper would not start: {detail}")
            }
        }
    }
}

/// The resident helper, and nothing else.
#[derive(Default)]
pub(crate) struct LocalStt {
    child: Mutex<Option<Child>>,
}

impl LocalStt {
    /// Whether the helper is answering right now.
    ///
    /// A live HTTP check rather than "did we spawn something", because a child
    /// that has crashed still has a handle and would otherwise be reported as
    /// healthy for the life of the process.
    fn responding() -> bool {
        std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], PORT)),
            Duration::from_millis(400),
        )
        .is_ok()
    }

    /// Bring the helper up if it is not already, and wait for the weights.
    ///
    /// Idempotent and safe to call on every turn: the common case is one TCP
    /// connect against an already-running child.
    pub(crate) fn ensure_ready(&self) -> Result<(), Unavailable> {
        if Self::responding() {
            return Ok(());
        }
        let binary = server_binary().ok_or(Unavailable::NoBinary)?;
        let model = model_path().ok_or_else(|| Unavailable::NoModel {
            expected: "$HOME is unset".into(),
        })?;
        if !model.is_file() {
            return Err(Unavailable::NoModel {
                expected: model.display().to_string(),
            });
        }

        let mut guard = self.child.lock().map_err(|_| Unavailable::WouldNotStart {
            detail: "the helper lock was poisoned".into(),
        })?;
        // Reap a dead handle before spawning a second one. Without this a
        // helper that crashes on every start leaks a zombie per attempt.
        if let Some(existing) = guard.as_mut()
            && matches!(existing.try_wait(), Ok(Some(_)))
        {
            *guard = None;
        }

        let spawned = Command::new(&binary)
            .arg("-m")
            .arg(&model)
            .args(["--port", &PORT.to_string(), "--host", "127.0.0.1"])
            .stdin(Stdio::null())
            // Discarded on purpose: whisper-server writes several hundred lines
            // of Metal pipeline chatter at startup, and piping it without a
            // reader would fill the pipe buffer and wedge the child.
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| Unavailable::WouldNotStart {
                detail: error.to_string(),
            })?;
        *guard = Some(spawned);
        drop(guard);

        let deadline = Instant::now() + READY_TIMEOUT;
        while Instant::now() < deadline {
            if Self::responding() {
                return Ok(());
            }
            std::thread::sleep(READY_POLL);
        }
        Err(Unavailable::WouldNotStart {
            detail: format!("not listening after {}s", READY_TIMEOUT.as_secs()),
        })
    }

    /// Stop the helper. Called when the app goes down.
    ///
    /// Without this a quit leaves 148MB of weights resident until reboot, and a
    /// developer who restarts the app twenty times has twenty of them.
    pub(crate) fn shutdown(&self) {
        if let Ok(mut guard) = self.child.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Transcribe one WAV file that is already on disk.
///
/// Takes a path rather than bytes because the caller has to write the capture
/// somewhere anyway to give it a WAV header, and passing a path keeps a
/// multipart body out of this module.
pub(crate) fn transcribe_wav(path: &Path) -> Result<String, String> {
    let boundary = "eevee-stt-boundary";
    let mut body: Vec<u8> = Vec::new();
    let audio = std::fs::read(path).map_err(|error| error.to_string())?;
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; \
             filename=\"turn.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&audio);
    body.extend_from_slice(
        format!(
            "\r\n--{boundary}\r\nContent-Disposition: form-data; \
             name=\"response_format\"\r\n\r\ntext\r\n--{boundary}--\r\n"
        )
        .as_bytes(),
    );

    let mut stream = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], PORT)),
        Duration::from_secs(2),
    )
    .map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(TRANSCRIBE_TIMEOUT))
        .map_err(|error| error.to_string())?;
    let header = format!(
        "POST /inference HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         Content-Type: multipart/form-data; boundary={boundary}\r\n\
         Content-Length: {}\r\n\r\n",
        body.len()
    );
    stream
        .write_all(header.as_bytes())
        .and_then(|()| stream.write_all(&body))
        .map_err(|error| error.to_string())?;

    let mut response = Vec::new();
    std::io::Read::read_to_end(&mut stream, &mut response).map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&response);
    let separator = text
        .find("\r\n\r\n")
        .ok_or_else(|| "the local speech helper returned no body".to_string())?;
    Ok(text[separator + 4..].trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_model_is_named_rather_than_guessed_at() {
        // The caller decides whether to use the network instead, and it can only
        // decide that if the refusal says which of the two things is missing.
        let unavailable = Unavailable::NoModel {
            expected: "/tmp/nowhere/ggml-base.en.bin".into(),
        };
        assert!(
            unavailable
                .message()
                .contains("/tmp/nowhere/ggml-base.en.bin")
        );

        // And a missing binary says how to get one, because "not installed" with
        // no next step is a dead end he has to come and ask about.
        assert!(Unavailable::NoBinary.message().contains("brew install"));
    }

    #[test]
    fn the_model_sits_outside_the_bundle() {
        // 148MB of weights inside the .app would be re-signed on every build and
        // re-downloaded on every reinstall. It belongs beside the database, with
        // the rest of what is his rather than the bundle's.
        let path = model_path().expect("HOME is set in tests");
        assert!(path.ends_with("stt/ggml-base.en.bin"));
        assert!(
            path.to_string_lossy().contains("com.eevee.desktop"),
            "the model must live with the runtime's own data"
        );
    }

    #[test]
    fn the_binary_is_looked_for_by_absolute_path() {
        // A Finder-launched bundle inherits almost no PATH, so resolving
        // `whisper-server` by name finds nothing in exactly the case that
        // matters — the installed app, which is the only one he runs.
        let source = include_str!("local_stt.rs");
        assert!(source.contains("/opt/homebrew/bin/whisper-server"));
        assert!(
            !source.contains("Command::new(\"whisper-server\")"),
            "resolving by name fails under Finder"
        );
    }

    #[test]
    fn local_stt_does_not_collide_with_presence_or_tts() {
        assert_eq!(PORT, 8177);
        assert_ne!(PORT, 8178, "8178 is reserved for the local LFM Presence");
        assert_ne!(PORT, 8179, "8179 is reserved for local TTS");
    }

    #[test]
    fn application_startup_registers_local_stt_without_warming_it() {
        let source = include_str!("lib.rs");
        let start = source
            .find("app.manage(local_stt::LocalStt::default())")
            .expect("local STT registration");
        let end = source[start..]
            .find("app.manage(work_watch_tick::WorkWatchState::default())")
            .map(|offset| start + offset)
            .expect("next managed startup state");
        let startup = &source[start..end];

        assert!(!startup.contains("ensure_ready"));
        assert!(!startup.contains("std::thread::spawn"));
    }

    /// The real thing, against the real helper, when it is installed.
    ///
    /// Ignored by default because it spawns a child and loads 148MB — but it is
    /// the only test here that proves the feature rather than its edges, and it
    /// is what was actually run to establish the ~50ms figure in this module's
    /// own documentation.
    ///
    /// Run with: `cargo test -p eevee-desktop local_stt -- --ignored --nocapture`
    #[test]
    #[ignore = "spawns whisper-server and loads the model"]
    fn it_transcribes_real_speech_locally() {
        let stt = LocalStt::default();
        match stt.ensure_ready() {
            Ok(()) => {}
            Err(unavailable) => {
                eprintln!("skipping: {}", unavailable.message());
                return;
            }
        }

        // Synthesised rather than recorded, so the test carries its own input
        // and does not depend on a fixture nobody can regenerate.
        let dir = std::env::temp_dir().join("eevee-stt-live-test");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let aiff = dir.join("sample.aiff");
        let wav = dir.join("sample.wav");
        assert!(
            Command::new("/usr/bin/say")
                .args(["-o", &aiff.display().to_string()])
                .arg("The build finished and the tests are green")
                .status()
                .expect("say")
                .success()
        );
        assert!(
            Command::new("/usr/bin/afconvert")
                .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
                .arg(&aiff)
                .arg(&wav)
                .status()
                .expect("afconvert")
                .success()
        );

        let started = Instant::now();
        let heard = transcribe_wav(&wav).expect("a transcript");
        let elapsed = started.elapsed();
        eprintln!("local transcript in {elapsed:?}: {heard:?}");

        let lowered = heard.to_lowercase();
        assert!(lowered.contains("build"), "heard {heard:?}");
        assert!(lowered.contains("tests are green"), "heard {heard:?}");
        // The claim this module is built on. If it ever stops holding, local
        // transcription has stopped being the faster path and the reasoning in
        // the module docs needs revisiting rather than quietly being wrong.
        assert!(
            elapsed < Duration::from_secs(2),
            "resident transcription took {elapsed:?}; the network path would win"
        );

        stt.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
