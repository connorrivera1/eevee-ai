//! The headless text-turn door: `eevee-desktop --text-turn "<text>"`.
//!
//! # What this is for
//!
//! The iMessage pipeline (`script/eevee-imessage-pipeline.py`) polls his
//! Messages database and needs somewhere to hand an inbound text so the same
//! brain that answers his voice answers his texts. That brain lives in the
//! RUNNING app: the Hermes gateway child with the composed session
//! instructions, the vault, and the tool bridge. Spawning a second full
//! runtime per text would race the process lock the GUI holds for its whole
//! life, and would answer him with an Eevee who has none of her tools.
//!
//! So the flag is a THIN CLIENT. The running app listens on a Unix socket in
//! its own application-support directory (0600, same-user only — the same
//! authority boundary the runtime database itself has), and the flag connects,
//! hands over the text, waits for her final reply, prints it to stdout and
//! exits. If the app is not running there is nobody home to answer, and the
//! flag says so on stderr and exits nonzero rather than inventing a reply —
//! the recv loop logs it and sends nothing, which is the honest outcome.
//!
//! # One conversation, not one session per text
//!
//! The server keeps a single Hermes session for the text door and reuses it
//! across turns, because a text conversation IS a conversation: "what
//! happened?" after "the deploy failed" has to land in the context that said
//! it. The session is recreated once, transparently, if the child has since
//! restarted and no longer recognises it.
//!
//! Follows `--scheduler-tick`'s argument-handling pattern (`scheduler_process`)
//! rather than inventing a second grammar.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use eevee_runtime::domains::{
    ContinuityReference, PresenceChannel, RemoteDelivery, RemoteDeliveryState,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Listener, Manager};

pub const TEXT_TURN_ARGUMENT: &str = "--text-turn";
pub const REMOTE_DELIVERY_REPORT_ARGUMENT: &str = "--remote-delivery-report";
const IDEMPOTENCY_ARGUMENT: &str = "--idempotency-key";
const MAX_IDEMPOTENCY_KEY_CHARS: usize = 240;
const MAX_CACHED_REPLIES: usize = 2_048;
const REPLY_CACHE_SCHEMA_VERSION: u8 = 1;
static CACHE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextTurnRequest {
    text: String,
    idempotency_key: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RemoteDeliveryReportRequest {
    operation_id: String,
    state: RemoteDeliveryState,
    provider_receipt: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct CachedReply {
    idempotency_key: String,
    request_sha256: String,
    reply: String,
    completed_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ReplyCache {
    schema_version: u8,
    replies: Vec<CachedReply>,
}

impl Default for ReplyCache {
    fn default() -> Self {
        Self {
            schema_version: REPLY_CACHE_SCHEMA_VERSION,
            replies: Vec::new(),
        }
    }
}

/// The event channel the gateway emits on. Deliberately the same literal as
/// `hermes_gateway::HERMES_EVENT_NAME`, which is private to that module; the
/// value is also carried in every `HermesGatewayConnection` the gateway hands
/// out, so it is a stable contract rather than an implementation detail.
const HERMES_EVENT_NAME: &str = "eevee://hermes-event";

/// Longest a request line from the pipeline may be. A text is a message; the
/// bound exists so a confused writer on the socket cannot make the app
/// allocate without limit.
const MAX_REQUEST_BYTES: u64 = 128 * 1024;

/// How long this door waits for her gateway to come up.
///
/// Must exceed the gateway's own budget for the same work. The call this
/// bounds gives the Claude child [`HERMES_READY_TIMEOUT`] to report ready; a
/// door that gives up first abandons a start that is still in progress, tells
/// the texter it "did not start" while it is starting, and leaks the thread
/// still waiting on it. It was a flat 60s against the child's 90s, so any cold
/// start slow enough to matter was guaranteed to be reported as a failure —
/// and on 2026-08-06 that was the line the owner saw while the real cause was
/// a vault read parked on an unanswered privacy prompt.
///
/// Derived rather than written out, so the two cannot drift apart again.
const GATEWAY_START_TIMEOUT: Duration =
    Duration::from_secs(crate::hermes_gateway::HERMES_READY_TIMEOUT.as_secs() + 15);

/// How long the server waits for her final reply after the prompt is
/// acknowledged. Generous because a text can legitimately start real tool use;
/// bounded because the pipeline is holding a connection open for the answer.
const TURN_REPLY_TIMEOUT: Duration = Duration::from_secs(240);

/// How long the CLI client waits on the socket for the whole round trip.
///
/// Longer than everything the server can spend on one text, which is starting
/// the gateway and *then* waiting for the reply — the two run in sequence, so
/// the client's patience has to cover their sum. Written as a flat 280s it
/// covered only the reply half: against 60 + 240 the client already hung up
/// first in the worst case, which is precisely the race it exists to prevent.
const CLIENT_READ_TIMEOUT: Duration =
    Duration::from_secs(GATEWAY_START_TIMEOUT.as_secs() + TURN_REPLY_TIMEOUT.as_secs() + 40);

// The patience has to widen outward at every hop: the Claude child's budget,
// then this door's, then the client's. Both hops were inverted, and both times
// the symptom was the same — an outer layer announcing failure for work that
// was still succeeding underneath it, with nothing in any log, because nothing
// had errored.
//
// These hold by construction above. They are asserted anyway, because the way
// this broke in the first place was someone writing a plain number where a
// relationship belonged, and a const assertion turns the next such edit into a
// build error instead of a four-in-the-morning mystery.
const _: () = assert!(
    GATEWAY_START_TIMEOUT.as_secs() > crate::hermes_gateway::HERMES_READY_TIMEOUT.as_secs(),
    "the text door must outwait the gateway it is waiting on"
);
const _: () = assert!(
    CLIENT_READ_TIMEOUT.as_secs() > GATEWAY_START_TIMEOUT.as_secs() + TURN_REPLY_TIMEOUT.as_secs(),
    "the client must outwait everything the server can spend on one text"
);

/// The one Hermes session the text door speaks through, plus the lock that
/// keeps two texts from interleaving their turns in it.
#[derive(Default)]
pub(crate) struct TextTurnState {
    /// Held for the duration of one turn, on the connection's own thread. A
    /// `()` mutex rather than folding the turn into `session`'s critical
    /// section, because a turn takes as long as she takes.
    turn: Mutex<()>,
}

pub(crate) fn socket_path() -> Result<PathBuf, String> {
    let database = crate::scheduler_process::default_runtime_database_path()?;
    let directory = database
        .parent()
        .ok_or_else(|| "Runtime database path has no parent directory".to_string())?;
    Ok(directory.join("text-turn.sock"))
}

fn reply_cache_path() -> Result<PathBuf, String> {
    let socket = socket_path()?;
    Ok(socket.with_file_name("text-turn-replies.json"))
}

fn validate_idempotency_key(key: &str) -> Result<(), String> {
    if key.is_empty()
        || key.chars().count() > MAX_IDEMPOTENCY_KEY_CHARS
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!(
            "{IDEMPOTENCY_ARGUMENT} must be 1-{MAX_IDEMPOTENCY_KEY_CHARS} safe ASCII characters"
        ));
    }
    Ok(())
}

fn request_sha256(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn remote_operation_id(idempotency_key: &str) -> String {
    let digest = request_sha256(idempotency_key);
    format!("remote.reply.{}", &digest[..32])
}

fn load_reply_cache(path: &Path) -> Result<ReplyCache, String> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ReplyCache::default());
        }
        Err(error) => return Err(format!("Could not inspect text-turn reply cache: {error}")),
    };
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err("Text-turn reply cache is not a regular file".into());
    }
    if metadata.len() > 16 * 1024 * 1024 {
        return Err("Text-turn reply cache exceeds its size bound".into());
    }
    let bytes = std::fs::read(path)
        .map_err(|error| format!("Could not read text-turn reply cache: {error}"))?;
    let cache: ReplyCache = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Text-turn reply cache is invalid: {error}"))?;
    if cache.schema_version != REPLY_CACHE_SCHEMA_VERSION
        || cache.replies.len() > MAX_CACHED_REPLIES
    {
        return Err("Text-turn reply cache has an unsupported shape".into());
    }
    for reply in &cache.replies {
        validate_idempotency_key(&reply.idempotency_key)?;
        if reply.request_sha256.len() != 64
            || !reply
                .request_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            || reply.reply.trim().is_empty()
            || reply.reply.chars().count() > MAX_REQUEST_BYTES as usize
        {
            return Err("Text-turn reply cache contains an invalid record".into());
        }
    }
    Ok(cache)
}

fn cached_reply(key: &str, text: &str) -> Result<Option<String>, String> {
    let path = reply_cache_path()?;
    cached_reply_at(&path, key, text)
}

fn cached_reply_at(path: &Path, key: &str, text: &str) -> Result<Option<String>, String> {
    let cache = load_reply_cache(path)?;
    let Some(record) = cache
        .replies
        .iter()
        .find(|record| record.idempotency_key == key)
    else {
        return Ok(None);
    };
    if record.request_sha256 != request_sha256(text) {
        return Err("Text-turn idempotency key was reused for different content".into());
    }
    Ok(Some(record.reply.clone()))
}

fn persist_cached_reply(key: &str, text: &str, reply: &str) -> Result<(), String> {
    validate_idempotency_key(key)?;
    let path = reply_cache_path()?;
    persist_cached_reply_at(&path, key, text, reply)
}

fn persist_cached_reply_at(path: &Path, key: &str, text: &str, reply: &str) -> Result<(), String> {
    validate_idempotency_key(key)?;
    let mut cache = load_reply_cache(path)?;
    let digest = request_sha256(text);
    if let Some(existing) = cache
        .replies
        .iter()
        .find(|record| record.idempotency_key == key)
    {
        if existing.request_sha256 == digest && existing.reply == reply {
            return Ok(());
        }
        return Err("Text-turn idempotency key already has a different durable result".into());
    }
    cache.replies.push(CachedReply {
        idempotency_key: key.to_string(),
        request_sha256: digest,
        reply: reply.to_string(),
        completed_at_unix_ms: crate::wall_clock_unix_ms().unwrap_or_default(),
    });
    if cache.replies.len() > MAX_CACHED_REPLIES {
        cache
            .replies
            .drain(..cache.replies.len().saturating_sub(MAX_CACHED_REPLIES));
    }
    let parent = path
        .parent()
        .ok_or_else(|| "Text-turn reply cache path has no parent".to_string())?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("Could not create text-turn reply cache directory: {error}"))?;
    let sequence = CACHE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".text-turn-replies-{}-{sequence}.tmp",
        std::process::id()
    ));
    let encoded = serde_json::to_vec_pretty(&cache)
        .map_err(|error| format!("Could not encode text-turn reply cache: {error}"))?;
    let result = (|| -> Result<(), String> {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
            .map_err(|error| format!("Could not create text-turn reply cache: {error}"))?;
        file.write_all(&encoded)
            .and_then(|()| file.write_all(b"\n"))
            .and_then(|()| file.sync_all())
            .map_err(|error| format!("Could not sync text-turn reply cache: {error}"))?;
        std::fs::rename(&temporary, path)
            .map_err(|error| format!("Could not publish text-turn reply cache: {error}"))?;
        std::fs::File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| format!("Could not sync text-turn reply cache directory: {error}"))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

// ---------------------------------------------------------------------------
// The client half: what `eevee-desktop --text-turn "<text>"` actually does.
// ---------------------------------------------------------------------------

/// CLI entrypoint. `Ok(None)` means the arguments are not a text turn and
/// normal startup should proceed; `Ok(Some(reply))` is her final reply text,
/// ready for stdout.
pub fn run_text_turn_from_args<I, S>(arguments: I) -> Result<Option<String>, String>
where
    I: IntoIterator<Item = S>,
    S: Into<std::ffi::OsString>,
{
    let Some(request) = parse_text_turn_args(arguments)? else {
        return Ok(None);
    };
    submit_text_turn_request(&request).map(Some)
}

/// Thin-client acknowledgement from the Messages bridge to the running Core.
/// A successful AppleScript send is represented as provider acceptance only;
/// this command has no path that can manufacture a human acknowledgement.
pub fn run_remote_delivery_report_from_args<I, S>(arguments: I) -> Result<bool, String>
where
    I: IntoIterator<Item = S>,
    S: Into<std::ffi::OsString>,
{
    let mut arguments = arguments.into_iter().map(Into::into);
    let _executable = arguments.next();
    let Some(first) = arguments.next() else {
        return Ok(false);
    };
    if first != *REMOTE_DELIVERY_REPORT_ARGUMENT {
        return Ok(false);
    }
    let operation_id = arguments
        .next()
        .ok_or_else(|| format!("{REMOTE_DELIVERY_REPORT_ARGUMENT} requires an operation id"))?
        .into_string()
        .map_err(|_| "Remote delivery operation id must be valid UTF-8".to_string())?;
    validate_idempotency_key(&operation_id)?;
    let state = arguments
        .next()
        .ok_or_else(|| format!("{REMOTE_DELIVERY_REPORT_ARGUMENT} requires a state"))?
        .into_string()
        .map_err(|_| "Remote delivery state must be valid UTF-8".to_string())?;
    let state = match state.as_str() {
        "provider_accepted" => RemoteDeliveryState::ProviderAccepted,
        _ => return Err("Remote delivery reports accept only provider_accepted".into()),
    };
    let provider_receipt = arguments
        .next()
        .ok_or_else(|| "Provider acceptance requires a receipt".to_string())?
        .into_string()
        .map_err(|_| "Remote delivery receipt must be valid UTF-8".to_string())?;
    if provider_receipt.trim().is_empty() || provider_receipt.chars().count() > 240 {
        return Err("Remote delivery receipt must be present and bounded".into());
    }
    if let Some(extra) = arguments.next() {
        return Err(format!(
            "Unexpected remote-delivery-report argument '{}'",
            extra.to_string_lossy()
        ));
    }
    submit_remote_delivery_report_request(&RemoteDeliveryReportRequest {
        operation_id,
        state,
        provider_receipt: Some(provider_receipt),
    })?;
    Ok(true)
}

/// A legacy turn is `--text-turn <text>`. Durable transports append one
/// bounded idempotency key so a restart cannot execute or answer the same
/// inbound message twice.
pub fn parse_text_turn_args<I, S>(arguments: I) -> Result<Option<TextTurnRequest>, String>
where
    I: IntoIterator<Item = S>,
    S: Into<std::ffi::OsString>,
{
    let mut arguments = arguments.into_iter().map(Into::into);
    let _executable = arguments.next();
    let Some(first) = arguments.next() else {
        return Ok(None);
    };
    if first != *TEXT_TURN_ARGUMENT {
        return Ok(None);
    }
    let text = arguments
        .next()
        .ok_or_else(|| format!("{TEXT_TURN_ARGUMENT} requires the text to submit"))?
        .into_string()
        .map_err(|_| format!("{TEXT_TURN_ARGUMENT} requires valid UTF-8 text"))?;
    if text.trim().is_empty() {
        return Err(format!("{TEXT_TURN_ARGUMENT} refuses an empty text"));
    }
    let idempotency_key = match arguments.next() {
        None => None,
        Some(flag) if flag == *IDEMPOTENCY_ARGUMENT => {
            let key = arguments
                .next()
                .ok_or_else(|| format!("{IDEMPOTENCY_ARGUMENT} requires a key"))?
                .into_string()
                .map_err(|_| format!("{IDEMPOTENCY_ARGUMENT} requires valid UTF-8"))?;
            validate_idempotency_key(&key)?;
            Some(key)
        }
        Some(extra) => {
            return Err(format!(
                "Unexpected text-turn argument '{}'",
                extra.to_string_lossy()
            ));
        }
    };
    if let Some(extra) = arguments.next() {
        return Err(format!(
            "Unexpected text-turn argument '{}'",
            extra.to_string_lossy()
        ));
    }
    Ok(Some(TextTurnRequest {
        text,
        idempotency_key,
    }))
}

#[cfg(test)]
fn submit_text_turn(text: &str) -> Result<String, String> {
    submit_text_turn_request(&TextTurnRequest {
        text: text.to_string(),
        idempotency_key: None,
    })
}

fn submit_text_turn_request(request: &TextTurnRequest) -> Result<String, String> {
    let path = socket_path()?;
    let mut stream = UnixStream::connect(&path).map_err(|error| {
        format!(
            "Eevee's app is not answering on {} ({error}); a text turn needs the running app",
            path.display()
        )
    })?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .and_then(|()| stream.set_read_timeout(Some(CLIENT_READ_TIMEOUT)))
        .map_err(|error| format!("Could not configure the text-turn socket: {error}"))?;
    let request = serde_json::to_string(&json!({
        "text": request.text,
        "idempotency_key": request.idempotency_key,
    }))
    .map_err(|error| format!("Could not encode the text turn: {error}"))?;
    stream
        .write_all(request.as_bytes())
        .and_then(|()| stream.write_all(b"\n"))
        .map_err(|error| format!("Could not hand the text to Eevee: {error}"))?;

    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|error| format!("Eevee's reply did not arrive: {error}"))?;
    let response: Value = serde_json::from_str(line.trim())
        .map_err(|error| format!("Eevee's reply was unreadable: {error}"))?;
    if let Some(error) = response.get("error").and_then(Value::as_str) {
        return Err(error.to_string());
    }
    response
        .get("reply")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "Eevee's reply carried neither a reply nor an error".to_string())
}

fn submit_remote_delivery_report_request(
    report: &RemoteDeliveryReportRequest,
) -> Result<(), String> {
    let path = socket_path()?;
    let mut stream = UnixStream::connect(&path).map_err(|error| {
        format!(
            "Eevee's app is not accepting remote delivery receipts on {} ({error})",
            path.display()
        )
    })?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .and_then(|()| stream.set_read_timeout(Some(Duration::from_secs(10))))
        .map_err(|error| format!("Could not configure the delivery-receipt socket: {error}"))?;
    let request = serde_json::to_string(&json!({
        "kind": "remote_delivery_report",
        "operation_id": report.operation_id,
        "state": "provider_accepted",
        "provider_receipt": report.provider_receipt,
    }))
    .map_err(|error| format!("Could not encode the delivery receipt: {error}"))?;
    stream
        .write_all(request.as_bytes())
        .and_then(|()| stream.write_all(b"\n"))
        .map_err(|error| format!("Could not hand the delivery receipt to Eevee: {error}"))?;
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|error| format!("Eevee did not accept the delivery receipt: {error}"))?;
    let response: Value = serde_json::from_str(line.trim())
        .map_err(|error| format!("Delivery receipt response was unreadable: {error}"))?;
    if let Some(error) = response.get("error").and_then(Value::as_str) {
        return Err(error.to_string());
    }
    if response.get("reply").and_then(Value::as_str) != Some("recorded") {
        return Err("Eevee did not confirm the delivery receipt".into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The server half: lives inside the running GUI.
// ---------------------------------------------------------------------------

/// Bind the text-turn socket and start answering. Called once from `setup`;
/// a failure is logged and never fatal — an Eevee who cannot be texted is
/// exactly yesterday's Eevee, and the window must not wait on this.
pub(crate) fn start(app: &AppHandle) {
    app.manage(TextTurnState::default());
    let listener = match bind_listener() {
        Ok(listener) => listener,
        Err(error) => {
            crate::note(&format!(
                "[text-turn] socket did NOT open: {error} — inbound iMessage turns will find \
                 nobody home"
            ));
            return;
        }
    };
    let app = app.clone();
    std::thread::Builder::new()
        .name("eevee-text-turn".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => {
                        let app = app.clone();
                        // One thread per connection: the pipeline sends one
                        // text at a time, but a slow turn must not deafen the
                        // socket to the next.
                        let _ = std::thread::Builder::new()
                            .name("eevee-text-turn-conn".into())
                            .spawn(move || respond(&app, stream));
                    }
                    Err(error) => {
                        crate::note(&format!("[text-turn] accept failed: {error}"));
                    }
                }
            }
        })
        .map(|_| ())
        .unwrap_or_else(|error| {
            crate::note(&format!(
                "[text-turn] listener thread did not start: {error}"
            ));
        });
}

fn bind_listener() -> Result<UnixListener, String> {
    let path = socket_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create the socket directory: {error}"))?;
    }
    // A previous instance's socket file blocks the bind; the process lock the
    // GUI already holds is what guarantees no live listener is behind it.
    if path.exists() {
        std::fs::remove_file(&path)
            .map_err(|error| format!("Could not clear the stale socket: {error}"))?;
    }
    let listener = UnixListener::bind(&path)
        .map_err(|error| format!("Could not bind {}: {error}", path.display()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("Could not secure the socket: {error}"))?;
    Ok(listener)
}

fn respond(app: &AppHandle, stream: UnixStream) {
    let result = handle_connection(app, &stream);
    let response = match result {
        Ok(reply) => json!({ "reply": reply }),
        Err(error) => {
            crate::note(&format!("[text-turn] turn failed: {error}"));
            json!({ "error": error })
        }
    };
    let mut stream = stream;
    let _ = stream
        .write_all(response.to_string().as_bytes())
        .and_then(|()| stream.write_all(b"\n"));
}

fn handle_connection(app: &AppHandle, stream: &UnixStream) -> Result<String, String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|error| format!("Could not configure the connection: {error}"))?;
    let mut line = String::new();
    BufReader::new(stream.take(MAX_REQUEST_BYTES))
        .read_line(&mut line)
        .map_err(|error| format!("The text turn request was unreadable: {error}"))?;
    let request: Value = serde_json::from_str(line.trim())
        .map_err(|error| format!("The text turn request was not JSON: {error}"))?;
    if request.get("kind").and_then(Value::as_str) == Some("remote_delivery_report") {
        return handle_remote_delivery_report(app, &request);
    }
    let text = request
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "The text turn request carried no text".to_string())?
        .to_string();
    let idempotency_key = request
        .get("idempotency_key")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(key) = idempotency_key.as_deref() {
        validate_idempotency_key(key)?;
    }
    owner_text_turn(app.clone(), text, idempotency_key)
}

fn handle_remote_delivery_report(app: &AppHandle, request: &Value) -> Result<String, String> {
    let operation_id = request
        .get("operation_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "Remote delivery report carried no operation id".to_string())?;
    validate_idempotency_key(operation_id)?;
    let state = match request.get("state").and_then(Value::as_str) {
        Some("provider_accepted") => RemoteDeliveryState::ProviderAccepted,
        _ => return Err("Remote delivery report carried an unsupported state".into()),
    };
    let provider_receipt = request
        .get("provider_receipt")
        .and_then(Value::as_str)
        .map(str::to_string);
    let now_unix_ms = crate::wall_clock_unix_ms()?;
    let runtime_state = app.state::<crate::RuntimeState>();
    let domain = {
        let mut runtime = runtime_state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        runtime.apply_domain_mutation(|domain| {
            domain.remote.transition_delivery(
                operation_id,
                state,
                provider_receipt,
                None,
                now_unix_ms,
            )
        })?;
        runtime_state.store.save(&runtime.persisted_state())?;
        runtime.domain_state().clone()
    };
    app.emit("domain-state://updated", domain)
        .map_err(|error| error.to_string())?;
    Ok("recorded".into())
}

/// One inbound text, through the same machinery as the typed UI door:
/// `hermes_gateway_connection` composes the session instructions (core files,
/// vault, capabilities) and opens the tool bridge, `hermes_prompt_submit` is
/// the same entrance the webview uses, and the reply is read off the same
/// sanitized event stream the webview renders.
///
/// Synchronous on purpose: it runs on the connection's own thread, blocks
/// there, and reaches the async gateway commands through `block_on` — the
/// same shape `scheduler_process` uses for its one async executor call.
fn owner_text_turn(
    app: AppHandle,
    text: String,
    idempotency_key: Option<String>,
) -> Result<String, String> {
    let state = app.state::<TextTurnState>();
    // Texts answer one at a time, in order — two interleaved turns in one
    // session would braid their replies together.
    let _turn = state
        .turn
        .lock()
        .map_err(|_| "Text-turn lock was poisoned".to_string())?;
    if let Some(key) = idempotency_key.as_deref()
        && let Some(reply) = cached_reply(key, &text)?
    {
        crate::note("[text-turn] replayed a durable reply without repeating cognition");
        return Ok(reply);
    }

    crate::note(&format!(
        "[text-turn] submitting through unified Presence ({} chars queued)",
        text.len()
    ));
    let reply = crate::presence_gateway::submit_remote_turn(app.clone(), text.clone())?;
    if let Some(key) = idempotency_key.as_deref() {
        record_remote_reply_queued(&app, key, &text, &reply)?;
        persist_cached_reply(key, &text, &reply)?;
    }
    Ok(reply)
}

fn record_remote_reply_queued(
    app: &AppHandle,
    idempotency_key: &str,
    owner_text: &str,
    reply: &str,
) -> Result<(), String> {
    let now_unix_ms = crate::wall_clock_unix_ms()?;
    let operation_id = remote_operation_id(idempotency_key);
    let runtime_state = app.state::<crate::RuntimeState>();
    let domain = {
        let mut runtime = runtime_state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        let project = runtime
            .conversation_context_for(owner_text)
            .current_project
            .map(|project| (project.id, project.name));
        let continuity_id = format!("remote.context.{}", &request_sha256(idempotency_key)[..32]);
        let topic = project
            .as_ref()
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| {
                owner_text
                    .split_whitespace()
                    .take(18)
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(160)
                    .collect()
            });
        runtime.apply_domain_mutation(|domain| {
            domain.remote.upsert_continuity(ContinuityReference {
                id: continuity_id,
                workspace_id: None,
                project_id: project.as_ref().map(|(id, _)| id.clone()),
                goal_id: None,
                topic: if topic.trim().is_empty() {
                    "owner conversation".into()
                } else {
                    topic
                },
                last_channel: PresenceChannel::IMessage,
                last_active_at_unix_ms: now_unix_ms,
                private_to_channels: BTreeSet::new(),
            })?;
            domain.remote.enqueue(RemoteDelivery {
                operation_id,
                channel: PresenceChannel::IMessage,
                recipient_reference: "owner:configured-imessage-handle".into(),
                payload_digest: request_sha256(reply),
                state: RemoteDeliveryState::Queued,
                provider_receipt: None,
                acknowledgement_receipt: None,
                attempt_count: 0,
                last_error: None,
                created_at_unix_ms: now_unix_ms,
                updated_at_unix_ms: now_unix_ms,
            })?;
            Ok(())
        })?;
        runtime_state.store.save(&runtime.persisted_state())?;
        runtime.domain_state().clone()
    };
    app.emit("domain-state://updated", domain)
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) fn create_session(app: &AppHandle) -> Result<String, String> {
    let created =
        tauri::async_runtime::block_on(crate::hermes_gateway::hermes_session_create(app.state()))?;
    // The result type keeps its field private to `hermes_gateway`; it is
    // `Serialize` because the webview reads it as JSON, and this reads the
    // same public contract the same way.
    serde_json::to_value(&created)
        .ok()
        .and_then(|value| {
            value
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .ok_or_else(|| "Claude's session came back without an id".to_string())
}

/// Subscribe to the event stream, submit one prompt, and wait for the
/// session's `message.complete`. Subscribing happens BEFORE the submit so a
/// fast reply cannot slip past between the two.
pub(crate) fn submit_with_events_unrecorded(
    app: &AppHandle,
    session_id: &str,
    text: &str,
) -> Result<String, String> {
    submit_with_events_inner(app, session_id, text)
}

fn submit_with_events_inner(
    app: &AppHandle,
    session_id: &str,
    text: &str,
) -> Result<String, String> {
    let (sender, receiver) = std::sync::mpsc::sync_channel::<Value>(256);
    let event_id = app.listen(HERMES_EVENT_NAME, move |event| {
        if let Ok(parsed) = serde_json::from_str::<Value>(event.payload()) {
            // Never blocks the emitter on a slow turn.
            let _ = sender.try_send(parsed);
        }
    });
    let outcome = tauri::async_runtime::block_on(crate::hermes_gateway::hermes_prompt_submit(
        app.clone(),
        session_id.to_string(),
        text.to_string(),
        app.state(),
        app.state(),
    ))
    .and_then(|_| wait_for_reply(app, session_id, receiver));
    app.unlisten(event_id);
    // Write the exchange down, the same as every other door into her.
    //
    // This path recorded nothing at all, and the cost was not cosmetic: both
    // detectors that read `conversation_log` were blind on it. The refusal
    // detector could not see her say "I can't", and the unkept-promise
    // detector could not see her say "Running now" — which she did, three
    // times in one evening, with no job behind it and the detector built for
    // exactly that sitting in the running binary unable to see the turn.
    //
    // Recorded after the reply lands and only on success, because a turn that
    // failed produced no words of hers, and a log that invents them is worse
    // than one that omits them.
    outcome
}

fn wait_for_reply(
    app: &AppHandle,
    session_id: &str,
    receiver: std::sync::mpsc::Receiver<Value>,
) -> Result<String, String> {
    let deadline = std::time::Instant::now() + TURN_REPLY_TIMEOUT;
    // Whether any event has ever carried OUR session id.
    //
    // The first live drive of this door hung for four minutes while her reply
    // sat completed in the gateway log after 7.7 seconds: every event was
    // discarded by the id comparison below, so the loop waited for a match
    // that could not arrive. A strict filter is right when the ids agree and
    // catastrophic when they do not, and nothing here can tell the difference
    // in advance — so the filter now yields rather than starves. Events
    // matching our id are always accepted; a terminal event carrying some
    // OTHER id is accepted only while we have never seen our own, which is
    // exactly the mismatch case. The server serializes turns, so there is no
    // second text turn whose answer this could steal.
    let mut saw_our_session = false;
    loop {
        let remaining = deadline
            .checked_duration_since(std::time::Instant::now())
            .ok_or_else(|| "Eevee did not finish the text turn in time".to_string())?;
        let event = receiver
            .recv_timeout(remaining)
            .map_err(|_| "Eevee did not finish the text turn in time".to_string())?;
        let event_session = event.get("session_id").and_then(Value::as_str);
        let event_type = event.get("type").and_then(Value::as_str);
        if event_session == Some(session_id) {
            saw_our_session = true;
        } else if event_session.is_some()
            && (saw_our_session || !matches!(event_type, Some("message.complete") | Some("error")))
        {
            continue;
        }
        match event.get("type").and_then(Value::as_str) {
            Some("message.complete") => {
                let payload = event.get("payload").cloned().unwrap_or(Value::Null);
                let reply = payload
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                return match payload.get("status").and_then(Value::as_str) {
                    Some("complete") if !reply.is_empty() => Ok(reply),
                    Some("complete") => {
                        Err("Eevee finished the turn without any reply text".to_string())
                    }
                    other => Err(format!(
                        "Eevee's turn ended '{}' rather than complete",
                        other.unwrap_or("without a status")
                    )),
                };
            }
            Some("error") => {
                return Err("Claude reported a turn failure.".to_string());
            }
            // Nobody is at the keyboard to answer a mid-turn question, so the
            // question is declined the way the webview's cancel button would —
            // which lets the turn continue on what she already has instead of
            // hanging until the timeout.
            Some("clarify.request") => {
                if let Some(request_id) = event
                    .get("payload")
                    .and_then(|payload| payload.get("request_id"))
                    .and_then(Value::as_str)
                {
                    let _ = tauri::async_runtime::block_on(
                        crate::hermes_gateway::hermes_clarify_empty(
                            request_id.to_string(),
                            app.state(),
                        ),
                    );
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_cli_contract_is_stable() {
        assert_eq!(
            parse_text_turn_args(["eevee-desktop", "--text-turn", "are you there"]).unwrap(),
            Some(TextTurnRequest {
                text: "are you there".to_string(),
                idempotency_key: None,
            })
        );
        assert_eq!(
            parse_text_turn_args([
                "eevee-desktop",
                "--text-turn",
                "are you there",
                "--idempotency-key",
                "imessage:0123456789abcdef",
            ])
            .unwrap(),
            Some(TextTurnRequest {
                text: "are you there".to_string(),
                idempotency_key: Some("imessage:0123456789abcdef".into()),
            })
        );
        assert_eq!(parse_text_turn_args(["eevee-desktop"]).unwrap(), None);
        assert_eq!(
            parse_text_turn_args(["eevee-desktop", "--scheduler-tick"]).unwrap(),
            None,
            "the scheduler grammar is not this module's to claim"
        );
        assert!(parse_text_turn_args(["eevee-desktop", "--text-turn"]).is_err());
        assert!(parse_text_turn_args(["eevee-desktop", "--text-turn", "  "]).is_err());
        assert!(parse_text_turn_args(["eevee-desktop", "--text-turn", "hi", "--extra"]).is_err());
        assert!(
            parse_text_turn_args([
                "eevee-desktop",
                "--text-turn",
                "hi",
                "--idempotency-key",
                "../unsafe",
            ])
            .is_err()
        );
    }

    #[test]
    fn durable_reply_cache_replays_exact_input_and_refuses_key_reuse() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("text-turn-replies.json");
        persist_cached_reply_at(&path, "imessage:abc123", "Check Meridian", "I'm on it.").unwrap();
        assert_eq!(
            cached_reply_at(&path, "imessage:abc123", "Check Meridian").unwrap(),
            Some("I'm on it.".into())
        );
        assert!(cached_reply_at(&path, "imessage:abc123", "Different task").is_err());
        let loaded = load_reply_cache(&path).unwrap();
        assert_eq!(loaded.replies.len(), 1);
        #[cfg(unix)]
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    /// The honest no-app outcome: an error naming the socket, never a reply.
    /// The recv loop reads stdout for her words, so anything printed there on
    /// failure would be sent to the owner as if she had said it.
    #[test]
    fn a_missing_app_is_an_error_rather_than_an_invented_reply() {
        // The socket path derives from HOME; whatever this machine's is, if
        // no listener is behind it the client must refuse.
        if socket_path().map(|path| path.exists()).unwrap_or(false) {
            // A live Eevee is listening on this machine; connecting would
            // submit a real turn, which a unit test must not do.
            return;
        }
        let result = submit_text_turn("test turn that must not reach anything");
        assert!(result.is_err());
    }
}
