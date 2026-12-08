//! Speaking without paying anybody — the launch half of Phase 10's TTS.
//!
//! # What this owns
//!
//! The resident Kokoro synthesis helper on `127.0.0.1:8179`, exactly the way
//! `local_stt` owns whisper-server on `:8177`: bring it up on demand, notice
//! when it has died, refuse honestly when it cannot start. The synthesis
//! itself never passes through Rust — the webview `fetch`es WAVs from the
//! helper directly (`localTts.ts`), because the audio is decoded and played
//! in the webview anyway and a base64 round trip through `invoke` would be
//! copying for no one's benefit. All this module does is make sure there is
//! something listening when the flag is on.
//!
//! # Why the helper is Python
//!
//! kokoro-onnx has no C server the way whisper.cpp does. The venv under
//! `~/Library/Application Support/com.eevee.desktop/tts/` (built by
//! `script/install_local_tts.sh`) holds the model resident for the same
//! reason whisper does: the CLI-per-call shape measured 7.7s where the
//! resident shape measures 58ms, and that law does not care which model it
//! is. Measured here: ~0.6s to synthesize a 3.5s sentence, model resident.
//!
//! The app registers this state beside local STT, exposes `ensure_local_tts`
//! to the UI, and shuts the helper down with the desktop process.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The loopback port of the resident synthesizer; whisper's ear owns 8177 and
/// the local LFM Presence owns 8178.
const PORT: u16 = 8179;

/// Model load plus warm-up synthesis measures ~3s; thirty forgives a slow
/// disk without hanging a session on a helper that is never coming up.
const READY_TIMEOUT: Duration = Duration::from_secs(30);
const READY_POLL: Duration = Duration::from_millis(200);

/// Where the venv, model, and server live — installed by
/// `script/install_local_tts.sh`, deliberately outside the bundle: 340MB of
/// weights are his, not the app's, and a reinstall must not re-download them.
fn tts_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(Path::new(&home).join("Library/Application Support/com.eevee.desktop/tts"))
}

/// Why local synthesis is not available right now — same shape as the STT
/// side, because the caller faces the same fork: missing installation is
/// permanent until he runs the installer, a dead helper is worth retrying.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "reason")]
pub(crate) enum Unavailable {
    /// The venv or server script is not installed.
    NotInstalled { expected: String },
    /// The model weights are not on disk.
    NoModel { expected: String },
    /// It would not start, or did not become ready in time.
    WouldNotStart { detail: String },
}

impl Unavailable {
    /// What Eevee can actually say out loud about it.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::NotInstalled { expected } => format!(
                "local speech is not installed at {expected} (run script/install_local_tts.sh)"
            ),
            Self::NoModel { expected } => {
                format!("the local voice model is not at {expected}")
            }
            Self::WouldNotStart { detail } => {
                format!("the local voice helper would not start: {detail}")
            }
        }
    }
}

/// What `ensure_local_tts` reports to the UI.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct LocalTtsStatus {
    pub(crate) available: bool,
    pub(crate) port: u16,
    pub(crate) detail: Option<String>,
}

/// The resident helper, and nothing else.
#[derive(Default)]
pub(crate) struct LocalTts {
    child: Mutex<Option<Child>>,
}

/// Ensure the resident voice is up and report how that went.
///
/// The UI calls this when the local-TTS flag is on, before its first phrase;
/// synthesis afterwards goes straight from the webview to the helper.
#[tauri::command]
pub(crate) fn ensure_local_tts(tts: tauri::State<'_, LocalTts>) -> LocalTtsStatus {
    tts.status()
}

impl LocalTts {
    /// Whether the helper is answering right now.
    ///
    /// A live TCP check rather than "did we spawn something": a helper
    /// started by `tts-serverctl` before the app launched is just as good as
    /// one we spawned, and a crashed child with a live handle is no good at
    /// all.
    fn responding() -> bool {
        std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], PORT)),
            Duration::from_millis(400),
        )
        .is_ok()
    }

    /// Bring the helper up if it is not already, and wait for the model.
    ///
    /// Idempotent and safe to call on every turn: the common case is one TCP
    /// connect against an already-running child.
    pub(crate) fn ensure_ready(&self) -> Result<(), Unavailable> {
        if Self::responding() {
            return Ok(());
        }
        let dir = tts_dir().ok_or_else(|| Unavailable::NotInstalled {
            expected: "$HOME is unset".into(),
        })?;
        let python = dir.join("venv/bin/python");
        let server = dir.join("server.py");
        if !python.is_file() || !server.is_file() {
            return Err(Unavailable::NotInstalled {
                expected: dir.display().to_string(),
            });
        }
        let model = dir.join("kokoro-v1.0.onnx");
        if !model.is_file() {
            return Err(Unavailable::NoModel {
                expected: model.display().to_string(),
            });
        }

        let mut guard = self.child.lock().map_err(|_| Unavailable::WouldNotStart {
            detail: "the helper lock was poisoned".into(),
        })?;
        // Reap a dead handle before spawning a second one — without this a
        // helper that crashes on every start leaks a zombie per attempt.
        if let Some(existing) = guard.as_mut()
            && matches!(existing.try_wait(), Ok(Some(_)))
        {
            *guard = None;
        }

        let spawned = Command::new(&python)
            .arg(&server)
            .stdin(Stdio::null())
            // Discarded on purpose, same as whisper: the helper logs one line
            // per request, and a pipe with no reader eventually wedges it.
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

    /// One line for the System panel: is the local voice reachable, and if
    /// not, what would Eevee say about why.
    pub(crate) fn status(&self) -> LocalTtsStatus {
        match self.ensure_ready() {
            Ok(()) => LocalTtsStatus {
                available: true,
                port: PORT,
                detail: None,
            },
            Err(unavailable) => LocalTtsStatus {
                available: false,
                port: PORT,
                detail: Some(unavailable.message()),
            },
        }
    }

    /// Stop the helper. Called when the app goes down, so a developer who
    /// restarts twenty times does not hold twenty resident models.
    ///
    /// Only children *we* spawned: a helper the owner started with
    /// `tts-serverctl` has its own lifecycle and is not ours to kill.
    pub(crate) fn shutdown(&self) {
        if let Ok(mut guard) = self.child.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
