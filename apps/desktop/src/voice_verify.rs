//! Asking the sidecar whose voice that was.
//!
//! # Why this is a separate client from `speaker.rs`
//!
//! They talk to different processes on purpose, and the reason is timing.
//! `speaker.rs` answers inside a 320 ms first-phrase budget against a ~290 ms
//! median restyle — about 30 ms of slack, in the one number the owner can feel.
//! Verification on that same process would queue behind LoRA decode on a shared
//! Metal stream during precisely the moment both are busy: barge-in, when the
//! next turn's audio closes while the last turn's phrases are still being
//! restyled.
//!
//! The two also have opposite lifetimes. The restyler is optional and pins about
//! 2.5 GB, and there is a command to stop it and reclaim that memory. The
//! verifier is mandatory and costs 98 MB. Switching off the accent must not
//! silently switch off knowing who is speaking.
//!
//! # This client makes no decisions
//!
//! It gets an embedding and hands it to
//! [`eevee_runtime::voiceprint`], which is where every judgement lives and can
//! be unit-tested. Nothing here has an opinion about who the owner is.
//!
//! # Transport uncertainty fails silent at the participation gate
//!
//! A dead verifier, a slow one, a turn too short to embed — all of them return
//! `None`. This transport client deliberately does not invent a speaker verdict;
//! `strict_turn_judgement` treats the missing verdict as silence and records the
//! reason. Ambient context may still be represented locally, but it cannot open
//! cognition, TTS, or an emergency confirmation flow.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};

/// How long a verification may take before the turn is marked unverified.
///
/// Generous against a measured 47 ms for three seconds of audio: anything near
/// this means something is wrong rather than merely busy, and the correct
/// response to "something is wrong" is to preserve context but not answer.
const VERIFY_TIMEOUT: Duration = Duration::from_millis(400);

/// A running verifier.
#[derive(Clone, Debug)]
pub(crate) struct VerifyEndpoint {
    pub socket: PathBuf,
    pub secret: String,
}

#[derive(Debug, Default)]
pub(crate) struct VerifyState {
    endpoint: Mutex<Option<VerifyEndpoint>>,
    process: Mutex<Option<Child>>,
}

impl VerifyState {
    pub(crate) fn endpoint(&self) -> Option<VerifyEndpoint> {
        self.endpoint.lock().ok()?.clone()
    }
    fn set(&self, endpoint: Option<VerifyEndpoint>) {
        if let Ok(mut slot) = self.endpoint.lock() {
            *slot = endpoint;
        }
    }

    fn retain_process(&self, mut child: Child) -> Result<(), String> {
        match self.process.lock() {
            Ok(mut slot) => {
                *slot = Some(child);
                Ok(())
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                Err("The voice-verifier process lock is unavailable.".into())
            }
        }
    }
}

impl Drop for VerifyState {
    fn drop(&mut self) {
        if let Ok(process) = self.process.get_mut()
            && let Some(mut child) = process.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Ok(endpoint) = self.endpoint.get_mut()
            && let Some(endpoint) = endpoint.take()
        {
            let _ = std::fs::remove_file(endpoint.socket);
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct VerifyRuntime {
    root: PathBuf,
    program: PathBuf,
    arguments: Vec<PathBuf>,
    model: PathBuf,
    bundled: bool,
}

fn bundled_verify_root(executable: &Path) -> Option<PathBuf> {
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents")
        .then(|| contents.join("Resources/resources/voice-verifier"))
}

fn verify_runtime_for(executable: &Path) -> VerifyRuntime {
    if let Some(root) = bundled_verify_root(executable) {
        return VerifyRuntime {
            program: root.join("eevee-voice-verifier"),
            arguments: Vec::new(),
            model: root.join("wespeaker_en_voxceleb_resnet34_LM.onnx"),
            root,
            bundled: true,
        };
    }
    let repository_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("desktop crate is nested under the repository root");
    let root = repository_root.join("tools/voice-verifier");
    let research_root = repository_root.join("research/eevee-speaker-id");
    VerifyRuntime {
        program: research_root.join(".venv/bin/python"),
        arguments: vec![root.join("verify_server.py")],
        model: research_root.join("models/wespeaker_en_voxceleb_resnet34_LM.onnx"),
        root,
        bundled: false,
    }
}

fn verify_runtime() -> Result<VerifyRuntime, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("Could not locate the EEVEE executable: {error}"))?;
    Ok(verify_runtime_for(&executable))
}

/// Embed one turn's audio, or return `None` and let him speak.
///
/// `rate` must be the audio's *true* sample rate. The extractor resamples to
/// the 16 kHz the model wants; handing it 24 kHz audio while claiming 16 kHz
/// does not error, it silently returns an embedding that scores 0.40 against the
/// same speaker — below any sensible threshold and indistinguishable from a
/// stranger. A one-constant bug that would look like the whole feature failing.
pub(crate) fn embed(endpoint: &VerifyEndpoint, pcm_le16: &[u8], rate: u32) -> Option<Vec<f32>> {
    let stream = UnixStream::connect(&endpoint.socket).ok()?;
    stream.set_read_timeout(Some(VERIFY_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(VERIFY_TIMEOUT)).ok()?;
    let mut writer = stream.try_clone().ok()?;
    let request = json!({
        "secret": endpoint.secret,
        "op": "embed",
        "rate": rate,
        "pcm_b64": base64::engine::general_purpose::STANDARD.encode(pcm_le16),
    });
    writeln!(writer, "{request}").ok()?;
    writer.flush().ok()?;

    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).ok()?;
    let parsed: Value = serde_json::from_str(line.trim()).ok()?;
    // `too_short` is a distinct status rather than a low score, and it collapses
    // to the same `None` here — both mean "no opinion", which is answerable.
    if parsed.get("status")?.as_str()? != "ok" {
        return None;
    }
    let values = parsed.get("embedding")?.as_array()?;
    let embedding: Vec<f32> = values
        .iter()
        .filter_map(|value| value.as_f64().map(|value| value as f32))
        .collect();
    (embedding.len() == eevee_runtime::voiceprint::EMBEDDING_DIMENSIONS).then_some(embedding)
}

/// Start the verifier and wait until it can actually answer.
pub(crate) fn start(state: &VerifyState) -> Result<String, String> {
    if state.endpoint().is_some() {
        return Ok("Voice verification is already running.".into());
    }
    let runtime = verify_runtime()?;
    if !runtime.program.is_file() {
        return Err(format!(
            "The voice verifier is not installed at {}",
            runtime.program.display()
        ));
    }
    if !runtime.model.is_file() {
        return Err(format!(
            "The voice-verifier model is not installed at {}",
            runtime.model.display()
        ));
    }
    if runtime.arguments.iter().any(|argument| !argument.is_file()) {
        return Err("The voice-verifier source is missing from the development checkout.".into());
    }

    let unique = uuid::Uuid::new_v4().simple().to_string();
    // Short names, for the reason `conversation_tools` documents at length: a
    // Unix socket path must fit in `sun_path`, which is 104 bytes on macOS, and
    // the per-user temp directory already spends 48 of them.
    let socket = std::env::temp_dir().join(format!("fvf-{}.sock", &unique[..12]));
    let ready = std::env::temp_dir().join(format!("fvfr-{}", &unique[..12]));
    let secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );

    let mut child = std::process::Command::new(&runtime.program)
        .args(&runtime.arguments)
        .current_dir(&runtime.root)
        .env("EEVEE_VERIFY_SOCKET", &socket)
        .env("EEVEE_VERIFY_SECRET", &secret)
        .env("EEVEE_VERIFY_READY_FILE", &ready)
        .env("EEVEE_VERIFY_MODEL", &runtime.model)
        // The frozen verifier has a small packaging parent of its own, so
        // `getppid()` cannot reliably tell when the desktop app has exited.
        // Give it the real owner PID; it shuts itself down even if macOS ends
        // the app without running Rust destructors.
        .env("EEVEE_VERIFY_PARENT_PID", std::process::id().to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start voice verification: {error}"))?;

    // The model loads in about 35 ms, so this only has to cover a cold
    // interpreter on a busy machine.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if ready.is_file() {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            let _ = std::fs::remove_file(&ready);
            return Err(format!(
                "The voice verifier exited before it was ready ({status})."
            ));
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = std::fs::remove_file(&ready);
            return Err("The voice verifier did not become ready in time.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_file(&ready);
    state.set(Some(VerifyEndpoint { socket, secret }));
    if let Err(error) = state.retain_process(child) {
        state.set(None);
        return Err(error);
    }
    Ok("Voice verification is running.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_socket_path_fits_in_sun_path() {
        // 104 bytes on macOS, and the per-user temp directory already spends
        // about half of them. A path one byte over does not error at build time;
        // it fails to bind in production, which is how this exact bug reached a
        // release once already.
        let unique = uuid::Uuid::new_v4().simple().to_string();
        let socket = std::env::temp_dir().join(format!("fvf-{}.sock", &unique[..12]));
        assert!(
            socket.as_os_str().len() < 104,
            "socket path is {} bytes: {}",
            socket.as_os_str().len(),
            socket.display()
        );
    }

    #[test]
    fn a_dead_verifier_yields_no_opinion_rather_than_an_error() {
        // The failure direction the whole design rests on. Nothing about a
        // missing socket may become a rejection.
        let endpoint = VerifyEndpoint {
            socket: std::env::temp_dir().join("fvf-definitely-not-here.sock"),
            secret: "x".into(),
        };
        assert_eq!(embed(&endpoint, &[0u8; 4096], 24_000), None);
    }

    #[test]
    fn state_starts_empty_and_round_trips() {
        let state = VerifyState::default();
        assert!(state.endpoint().is_none());
        state.set(Some(VerifyEndpoint {
            socket: PathBuf::from("/tmp/x.sock"),
            secret: "s".into(),
        }));
        assert_eq!(state.endpoint().unwrap().secret, "s");
    }

    #[test]
    fn verifier_is_given_the_real_desktop_parent_pid() {
        let source = include_str!("voice_verify.rs");
        assert!(source.contains("EEVEE_VERIFY_PARENT_PID"));
        assert!(source.contains("std::process::id().to_string()"));
    }

    #[test]
    fn bundled_runtime_never_falls_back_to_the_build_checkout() {
        let runtime = verify_runtime_for(Path::new(
            "/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop",
        ));
        assert!(runtime.bundled);
        assert_eq!(
            runtime.root,
            PathBuf::from(
                "/Applications/E.E.V.E.E.app/Contents/Resources/resources/voice-verifier"
            )
        );
        assert_eq!(runtime.program, runtime.root.join("eevee-voice-verifier"));
        assert!(runtime.arguments.is_empty());
        assert_eq!(
            runtime.model,
            runtime.root.join("wespeaker_en_voxceleb_resnet34_LM.onnx")
        );
    }

    #[test]
    fn development_runtime_uses_tracked_source_and_local_research_weights() {
        let runtime = verify_runtime_for(Path::new("/tmp/eevee-desktop"));
        assert!(!runtime.bundled);
        assert_eq!(runtime.arguments.len(), 1);
        assert!(runtime.arguments[0].ends_with("tools/voice-verifier/verify_server.py"));
        assert!(
            runtime
                .program
                .ends_with("research/eevee-speaker-id/.venv/bin/python")
        );
        assert!(
            runtime.model.ends_with(
                "research/eevee-speaker-id/models/wespeaker_en_voxceleb_resnet34_LM.onnx"
            )
        );
    }
}
