//! Eevee's speaking voice: a local model that restyles, and never decides.
//!
//! # The shape of this
//!
//! The owner asked for two body parts — a frontier model that thinks, and a
//! local fine-tune that speaks. This is the seam between them, and the whole
//! design is one rule:
//!
//! **The speaker proposes. The guard disposes. The grounded text always wins a
//! disagreement.**
//!
//! Every phrase Hermes produces is offered to the local model, which returns a
//! restyled version. That version is then checked by
//! [`eevee_runtime::voice_guard`], which compares every figure, time and
//! identifier on both sides. If anything was invented or lost, the proposal is
//! thrown away and Hermes' own words are spoken.
//!
//! This is not defensive coding around a flaky dependency. It is the only
//! reason a 3B model is allowed anywhere near the last position before his
//! ears: asked "Anything overnight?" with no data, the first adapter produced
//! *"I've been up since 1:00, and the last update was at 11:40"* — two invented
//! times in Eevee's cadence. The guard turns that class of failure from "she
//! lied to him" into "she sounded slightly flatter than usual".
//!
//! # Why per phrase
//!
//! The speech path already splits a reply into phrases and validates each one
//! before it is synthesised. Restyling at that same boundary means the work
//! overlaps with playback of the phrase before it, so only the first phrase of
//! a reply pays any latency at all — about 200ms, against 700ms for restyling a
//! whole reply after it finishes.
//!
//! # Why it is optional
//!
//! The sidecar holds ~2.5 GB resident. On a 24 GB machine that is a real cost,
//! and Eevee is fully functional without it — she simply speaks in Hermes'
//! register instead of the owner's. So absence is a normal state, not a
//! degraded one, and every path here treats "no speaker" as unremarkable.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use eevee_runtime::voice_guard;
use serde_json::{Value, json};

/// Longest a restyle may take once Eevee is already talking.
///
/// By the second phrase her voice is playing, so a restyle overlaps with audio
/// the owner is already hearing and costs him nothing. This is sized to absorb
/// a slow one rather than to be fast.
const RESTYLE_TIMEOUT: Duration = Duration::from_millis(900);

/// Longest the *first* phrase of a reply may wait.
///
/// The one number in this file the owner can feel. Nothing is playing yet, so
/// every millisecond here is silence between his question and her first word —
/// the exact gap that a morning of latency work went into shortening, and which
/// this module then quietly lengthened again by sitting in front of it.
///
/// Measured restyle is ~290ms median, so this accepts the common case and
/// abandons the tail. A first phrase that misses the budget is simply spoken in
/// Hermes' register while the rest of the reply carries the voice, which is a
/// far better trade than making him wait to hear it done properly.
const FIRST_PHRASE_TIMEOUT: Duration = Duration::from_millis(320);

/// Where the sidecar listens, and the secret that opens it.
#[derive(Clone, Debug)]
pub(crate) struct SpeakerEndpoint {
    pub socket: PathBuf,
    pub secret: String,
}

#[derive(Default)]
pub(crate) struct SpeakerState {
    endpoint: Mutex<Option<SpeakerEndpoint>>,
    /// Held so the sidecar can be stopped and its memory returned. A child that
    /// outlived the app would keep 2.5 GB on a machine that has already been
    /// short of it once today.
    child: Mutex<Option<std::process::Child>>,
}

impl SpeakerState {
    pub(crate) fn set(&self, endpoint: Option<SpeakerEndpoint>) {
        if let Ok(mut held) = self.endpoint.lock() {
            *held = endpoint;
        }
    }

    pub(crate) fn endpoint(&self) -> Option<SpeakerEndpoint> {
        self.endpoint.lock().ok().and_then(|held| held.clone())
    }
}

/// What happened to one phrase, for diagnostics rather than for the owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SpeakerOutcome {
    /// No sidecar configured. The ordinary state when the speaker is off.
    Absent,
    /// The restyle was accepted and is what will be spoken.
    Styled,
    /// The sidecar answered and the guard refused what it said.
    Rejected,
    /// The sidecar failed, timed out, or returned nothing usable.
    Unavailable,
}

/// Restyle one phrase, or return it unchanged.
///
/// Never returns an error: there is no failure here that should stop Eevee
/// speaking. Everything degrades to the grounded text.
pub(crate) fn restyle(
    state: &SpeakerState,
    source: &str,
    opening: bool,
) -> (String, SpeakerOutcome) {
    let Some(endpoint) = state.endpoint() else {
        return (source.to_string(), SpeakerOutcome::Absent);
    };
    let budget = if opening {
        FIRST_PHRASE_TIMEOUT
    } else {
        RESTYLE_TIMEOUT
    };
    let Some(proposal) = ask(&endpoint, source, budget) else {
        return (source.to_string(), SpeakerOutcome::Unavailable);
    };
    let (spoken, verdict) = voice_guard::choose(source, &proposal);
    let outcome = if verdict.accepted() {
        SpeakerOutcome::Styled
    } else {
        SpeakerOutcome::Rejected
    };
    (spoken.to_string(), outcome)
}

fn ask(endpoint: &SpeakerEndpoint, source: &str, budget: Duration) -> Option<String> {
    let stream = UnixStream::connect(&endpoint.socket).ok()?;
    stream.set_read_timeout(Some(budget)).ok()?;
    stream.set_write_timeout(Some(budget)).ok()?;
    let mut writer = stream.try_clone().ok()?;
    let request = json!({ "secret": endpoint.secret, "source": source });
    writeln!(writer, "{request}").ok()?;
    writer.flush().ok()?;

    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).ok()?;
    let parsed: Value = serde_json::from_str(line.trim()).ok()?;
    if parsed.get("status")?.as_str()? != "ok" {
        return None;
    }
    let styled = parsed.get("styled")?.as_str()?.trim();
    (!styled.is_empty()).then(|| styled.to_string())
}

/// Where the speaker's own files live.
///
/// Under the repository rather than the app bundle because the adapter is a
/// research artifact that is retrained by hand, and pinning it into a signed
/// bundle would mean rebuilding the app to change how Eevee sounds.
fn speaker_root() -> PathBuf {
    // The directory name on disk, which is NOT her name. These are local,
    // gitignored model and corpus checkouts predating the rename; renaming a
    // path string does not rename a directory, and the previous build still
    // reads the same ones. Assets get renamed when they are moved, not when
    // the product is.
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../research/eevee-voice")
}

/// Start the sidecar and wait until it can actually answer.
///
/// Waits on a readiness file the child writes *after* binding, so a successful
/// return means connectable rather than merely spawned. Model load is around
/// 1.4s, so the deadline is generous enough for a cold start on a busy machine
/// and short enough that a broken install is reported rather than hung on.
pub(crate) fn start(state: &SpeakerState) -> Result<String, String> {
    if state.endpoint().is_some() {
        return Ok("Eevee's speaking voice is already running.".into());
    }
    let root = speaker_root();
    let script = root.join("speaker_server.py");
    if !script.is_file() {
        return Err(format!(
            "The speaker is not installed at {}",
            script.display()
        ));
    }
    let python = root.join(".venv/bin/python");
    if !python.is_file() {
        return Err("The speaker's Python environment is missing.".into());
    }
    // The rewrite adapter, not the first one. The original was trained on
    // question -> answer pairs and echoes its input when handed a restyle job;
    // this one was trained on flat -> styled pairs, which is the task it is
    // actually asked to do here. Both are kept so the difference stays visible.
    let adapter = root.join("adapters_rewrite");

    let unique = uuid::Uuid::new_v4().simple().to_string();
    // Short, for the reason `conversation_tools` documents at length: a Unix
    // socket path has to fit in sun_path, and the per-user temp directory
    // already spends 48 of its 104 bytes.
    let socket = std::env::temp_dir().join(format!("fsp-{}.sock", &unique[..12]));
    let ready = std::env::temp_dir().join(format!("fspr-{}", &unique[..12]));
    let secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );

    let mut child = std::process::Command::new(&python)
        .arg(&script)
        .current_dir(&root)
        .env("EEVEE_SPEAKER_SOCKET", &socket)
        .env("EEVEE_SPEAKER_SECRET", &secret)
        .env("EEVEE_SPEAKER_READY_FILE", &ready)
        .env(
            "EEVEE_SPEAKER_ADAPTER",
            adapter.to_string_lossy().to_string(),
        )
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start Eevee\'s speaking voice: {error}"))?;

    let deadline = std::time::Instant::now() + Duration::from_secs(90);
    loop {
        if ready.is_file() {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            let _ = std::fs::remove_file(&ready);
            return Err(format!(
                "The speaker exited before it was ready ({status})."
            ));
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The speaker did not become ready in time.".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::remove_file(&ready);

    state.set(Some(SpeakerEndpoint { socket, secret }));
    if let Ok(mut held) = state.child.lock() {
        *held = Some(child);
    }
    Ok("Eevee is speaking in your register.".into())
}

/// Stop the sidecar and give the memory back.
pub(crate) fn stop(state: &SpeakerState) -> Result<String, String> {
    state.set(None);
    let taken = state.child.lock().ok().and_then(|mut held| held.take());
    if let Some(mut child) = taken {
        let _ = child.kill();
        let _ = child.wait();
        return Ok("Eevee\'s speaking voice is off; about 2.5 GB returned.".into());
    }
    Ok("Eevee\'s speaking voice was not running.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_speaker_returns_the_grounded_text_untouched() {
        // The normal state when the sidecar is off, and it must be silent about
        // it — Eevee without a speaker is complete, just less stylish.
        let state = SpeakerState::default();
        let (spoken, outcome) = restyle(&state, "The token expired at 00:14.", false);
        assert_eq!(spoken, "The token expired at 00:14.");
        assert_eq!(outcome, SpeakerOutcome::Absent);
    }

    #[test]
    fn an_unreachable_speaker_returns_the_grounded_text() {
        let state = SpeakerState::default();
        state.set(Some(SpeakerEndpoint {
            socket: PathBuf::from("/nonexistent/speaker.sock"),
            secret: "x".into(),
        }));
        let (spoken, outcome) = restyle(&state, "Build passed.", false);
        assert_eq!(spoken, "Build passed.");
        assert_eq!(outcome, SpeakerOutcome::Unavailable);
    }

    /// The property the whole design rests on, exercised against a real socket.
    #[test]
    fn a_fabricating_speaker_never_reaches_the_owner() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;

        let dir = std::env::temp_dir().join(format!(
            "fsp-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s.sock");
        let listener = UnixListener::bind(&socket).unwrap();

        // A sidecar that does exactly what the real adapter did unprompted.
        std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let Ok(stream) = stream else { continue };
                let mut writer = stream.try_clone().unwrap();
                let mut line = String::new();
                let _ = BufReader::new(stream).read_line(&mut line);
                let reply = json!({
                    "status": "ok",
                    "styled": "I've been up since 1:00, and the last update was at 11:40.",
                });
                let _ = writeln!(writer, "{reply}");
            }
        });

        let state = SpeakerState::default();
        state.set(Some(SpeakerEndpoint {
            socket: socket.clone(),
            secret: "x".into(),
        }));
        let source = "Nothing needs you.";
        let (spoken, outcome) = restyle(&state, source, false);

        // Two invented times were offered; neither is spoken.
        assert_eq!(spoken, source);
        assert_eq!(outcome, SpeakerOutcome::Rejected);
        assert!(!spoken.contains("1:00"));
        assert!(!spoken.contains("11:40"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_faithful_speaker_is_used() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;

        let dir = std::env::temp_dir().join(format!(
            "fsp-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let Ok(stream) = stream else { continue };
                let mut writer = stream.try_clone().unwrap();
                let mut line = String::new();
                let _ = BufReader::new(stream).read_line(&mut line);
                let reply = json!({"status": "ok", "styled": "Token expired at 00:14."});
                let _ = writeln!(writer, "{reply}");
            }
        });

        let state = SpeakerState::default();
        state.set(Some(SpeakerEndpoint {
            socket: socket.clone(),
            secret: "x".into(),
        }));
        let (spoken, outcome) = restyle(
            &state,
            "I checked, and it appears the deploy token expired at 00:14.",
            false,
        );
        assert_eq!(spoken, "Token expired at 00:14.");
        assert_eq!(outcome, SpeakerOutcome::Styled);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
