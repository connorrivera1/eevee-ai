//! Eevee's long-term memory, as markdown in the owner's own Obsidian vault.
//!
//! # Why a vault and not the database
//!
//! She already had a memory: `scoped_memory`, a real store with categories,
//! lifecycles and confidence. The owner's complaint was never that it stored
//! nothing — it was that she behaves like someone with no history, and that the
//! only way to find out what she believes about him is to ask her and hope.
//!
//! Two properties a database could not give him, and both are the reason this
//! exists:
//!
//! 1. **He can read it.** A memory he cannot inspect is one he cannot correct,
//!    and a wrong belief that cannot be corrected compounds for weeks. These are
//!    notes he opens in Obsidian, edits, and deletes from. No tooling, no
//!    export, no asking her what she thinks she knows.
//! 2. **She can write it herself.** She holds the `file` toolset, so a memory
//!    that is a file is a memory she maintains without a new capability, a new
//!    schema, or a round trip through Rust. Recall is reading; remembering is
//!    writing.
//!
//! This does not replace `scoped_memory`, which still holds the structured,
//! confidence-scored recall the conversational context is built from. The vault
//! is the durable, human-legible half: who he is, what she is aiming at, and
//! what she did while he was not watching.
//!
//! # What is injected and what is merely available
//!
//! Only [`PROFILE`] and [`GOALS`] are rendered into the prompt, and both are
//! bounded. Everything else in the folder — the journal, the project notes — she
//! opens with her own file tools when it becomes relevant, exactly as she would
//! open any other file on his machine. Injecting the whole folder would put a
//! month of her own journal in front of every "what time is it", which is how a
//! context window gets spent on nothing.
//!
//! # Locating the vault
//!
//! Obsidian records its vaults in its own config, and reading that is how this
//! finds the real one rather than guessing at a path. [`EEVEE_VAULT_ENV`]
//! overrides it, and every test sets that to a temporary directory — the suite
//! has overwritten his real data before, and a memory module that reads and
//! writes his actual notes is exactly the shape of module that must not do it
//! again.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

/// Overrides vault discovery. Set by every test; unset in production.
pub const EEVEE_VAULT_ENV: &str = "EEVEE_VAULT_DIR";

/// Her folder inside the owner's vault. Everything she writes lives under it,
/// and she writes nowhere else in the vault — his notes are his.
pub const EEVEE_FOLDER: &str = "Eevee";

pub const PROFILE: &str = "profile.md";
pub const GOALS: &str = "goals.md";
/// The standing map of what she can actually do, including the owner's
/// explicit grant of authority over her own agents' permissions. Injected
/// every session on his 2026-08-04 instruction — capability she has to
/// rediscover under questioning reads, from his chair, as capability she
/// does not have.
pub const CAPABILITIES: &str = "capabilities.md";
pub const JOURNAL_FOLDER: &str = "journal";
pub const PROJECTS_FOLDER: &str = "projects";
/// Machine-readable standing-project routes. Unlike `goals.md`, this file is
/// never interpreted for a repository name: the host validates its exact
/// `repository` field against the discovered Git roots before a worker starts.
pub const STANDING_PROJECTS: &str = "standing-projects.json";

/// A small, bounded control file. It carries instructions, not project data.
pub const MAX_STANDING_PROJECTS_BYTES: u64 = 16 * 1024;
pub const MAX_STANDING_PROJECT_ROUTES: usize = 8;
pub const MAX_STANDING_PROJECT_ID_CHARS: usize = 64;
pub const MAX_STANDING_PROJECT_SPECIALIST_ID_CHARS: usize = 128;
pub const MAX_STANDING_PROJECT_OBJECTIVE_CHARS: usize = 900;
pub const MIN_STANDING_PROJECT_INTERVAL_MINUTES: u32 = 60;
pub const MAX_STANDING_PROJECT_INTERVAL_MINUTES: u32 = 24 * 60;
/// A project note can be substantially larger than the bounded snapshot handed
/// to a worker. Refuse pathological or accidentally binary inputs before
/// reading them; [`MAX_FILE_BYTES`] remains the per-note prompt ceiling.
pub const MAX_STANDING_PROJECT_CONTEXT_SOURCE_BYTES: u64 = 256 * 1024;

type StandingProjectReadResult = std::io::Result<String>;
type StandingProjectReadReceiver = mpsc::Receiver<StandingProjectReadResult>;

/// A held macOS privacy decision can park `read_to_string` forever. Keep one
/// outstanding reader per control file so a minute scheduler cannot leak a
/// new blocked OS thread on every tick while that decision remains held.
static STANDING_PROJECT_READS: OnceLock<
    Mutex<std::collections::HashMap<PathBuf, StandingProjectReadReceiver>>,
> = OnceLock::new();

/// One durable, explicitly routed standing objective.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StandingProjectRoute {
    /// Stable machine key used for cadence and restart deduplication.
    pub id: String,
    /// One exact discovered repository directory name, never a path.
    pub repository: String,
    /// One exact id from the live roster. Structured routes never infer this
    /// from their generated objective prose.
    pub specialist_id: String,
    /// The already-authorized result this route advances on every pass.
    pub objective: String,
    /// Minimum time between attempts, including a fail-closed route failure.
    pub interval_minutes: u32,
}

/// The exact bounded vault notes supplied to one standing-project worker.
///
/// Deputy workers are intentionally confined away from the owner's Documents
/// folder. Making their objective say "read goals.md" without carrying those
/// bytes into the request therefore promises access the worker does not have.
/// The host reads the two relevant notes while it still owns the vault grant
/// and injects this snapshot as task context instead.
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct StandingProjectContext {
    pub notes: Vec<VaultNote>,
}

impl StandingProjectContext {
    pub fn render(&self) -> String {
        let mut rendered = String::from(
            "# Host-supplied standing-project context\n\
The host read these bounded snapshots from Eevee's vault before launching this \
worker. Use them as the requested vault context. Do not try to open the owner's \
Documents or Obsidian folders from the confined worker. Read the repository's \
own current files for anything beyond these snapshots.\n",
        );
        if self.notes.is_empty() {
            rendered.push_str("\nNo matching goals or project note exists yet.\n");
            return rendered;
        }
        for note in &self.notes {
            rendered.push_str(&format!("\n## {}\n{}\n", note.filename, note.body.trim()));
            if note.truncated {
                rendered.push_str(
                    "\n(This snapshot was truncated at the host's prompt boundary; use the \
repository's own handoff and checklist for the remaining detail.)\n",
                );
            }
        }
        rendered
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StandingProjectsError {
    pub code: &'static str,
    pub message: String,
}

impl StandingProjectsError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for StandingProjectsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StandingProjectsDocument {
    version: u8,
    routes: Vec<StandingProjectRouteDocument>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StandingProjectRouteDocument {
    id: String,
    repository: String,
    specialist_id: String,
    objective: String,
    interval_minutes: u32,
}

/// How long the three documents get to arrive before the vault is called
/// unreadable.
///
/// Not a performance knob, and the number barely matters — what matters is that
/// there is one. `read_to_string` on a path macOS is holding a privacy decision
/// over does not fail: it parks in `open()` in the kernel and stays there. On
/// 2026-08-05 the 15:43 reinstall revoked every grant (they are pinned to an
/// ad-hoc signature and the CDHash changes with each build), and from then on
/// every deputy that tried to read her goals hung building its prompt and was
/// eventually collected as a dead worker. The module's contract is that a
/// memory she cannot read costs her a section rather than the session, and a
/// read with no deadline cannot keep it.
pub const READ_DEADLINE: Duration = Duration::from_secs(2);

/// Per-file ceiling, matching `core_files::MAX_FILE_BYTES`.
///
/// The same reasoning applies and the same number is the right one: roughly
/// 1,300 words is far more than either document needs, and small enough that
/// both together cannot crowd out the conversation.
pub const MAX_FILE_BYTES: usize = 8_192;

/// One document as it reached the prompt, or why it did not.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct VaultNote {
    pub filename: String,
    pub heading: String,
    pub body: String,
    /// True when the file was longer than [`MAX_FILE_BYTES`] and was cut.
    ///
    /// Rendered into the section rather than hidden, because a model reading a
    /// silently truncated profile will answer confidently from half of it.
    pub truncated: bool,
}

/// What she read from the vault this session.
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct VaultMemory {
    /// `None` when there is no vault on this machine at all — which is a
    /// perfectly ordinary state and must never be reported as a fault.
    pub folder: Option<PathBuf>,
    pub notes: Vec<VaultNote>,
    /// Notes that are on disk and did not come back.
    ///
    /// Distinct from absent, and the distinction is the whole point: a vault
    /// that is not there costs her nothing, while a vault she cannot read is a
    /// vault whose contents she must not answer from. Named here so [`render`]
    /// can tell her which it is.
    ///
    /// [`render`]: VaultMemory::render
    #[serde(default)]
    pub unreadable: Vec<String>,
}

impl VaultMemory {
    /// True when there is a vault and something in it worth rendering.
    pub fn is_empty(&self) -> bool {
        self.unreadable.is_empty() && self.notes.iter().all(|note| note.body.trim().is_empty())
    }

    /// The block the model reads.
    ///
    /// Empty string when there is nothing, so the caller can interpolate it
    /// unconditionally — an absent vault should cost a prompt zero bytes and no
    /// apology.
    pub fn render(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let Some(folder) = self.folder.as_ref() else {
            return String::new();
        };
        let mut out = String::from(
            "# Your memory\n\
These are your own notes, in his Obsidian vault. He can read and edit every one \
of them, which is the point of keeping them here rather than in a database.\n",
        );
        out.push_str(&format!(
            "The folder is `{}`. You have file tools: read anything under it \
when it becomes relevant — `{}/` is your own record of what you did unasked, \
`{}/` is what you are tracking for him — and WRITE to it yourself when \
something is worth carrying past this conversation. A thing you learned and \
did not write down is a thing you will not know tomorrow.\n\
Never write anywhere else in his vault. Those notes are his.\n\n",
            folder.display(),
            JOURNAL_FOLDER,
            PROJECTS_FOLDER,
        ));
        for note in &self.notes {
            if note.body.trim().is_empty() {
                continue;
            }
            out.push_str(&format!("## {}\n{}\n", note.heading, note.body.trim()));
            if note.truncated {
                out.push_str(&format!(
                    "\n(‹{}› was longer than this and was cut here — open it if \
you need the rest.)\n",
                    note.filename
                ));
            }
            out.push('\n');
        }
        if !self.unreadable.is_empty() {
            out.push_str(&format!(
                "## Notes you could not read this session\n\
{} on disk, and the read did not come back. macOS holds file access behind a \
privacy decision, and an unanswered one blocks the read rather than failing it. \
Your grants are pinned to an ad-hoc signature, so any reinstall revokes them and \
this is what that looks like from the inside.\n\
Do not answer from memory about what is in them. Say you cannot read them right \
now, and that the folder access needs granting again.\n\n",
                sentence_list(&self.unreadable),
            ));
        }
        out
    }
}

/// `goals.md is`, `goals.md and profile.md are`, `a, b and c are`.
fn sentence_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => format!("`{only}` is"),
        [rest @ .., last] => format!(
            "{} and `{last}` are",
            rest.iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Where her folder is, or `None` when this machine has no vault.
pub fn folder() -> Option<PathBuf> {
    if let Some(override_path) = std::env::var_os(EEVEE_VAULT_ENV) {
        let path = PathBuf::from(override_path);
        return (!path.as_os_str().is_empty()).then_some(path);
    }
    let vault = obsidian_vault()?;
    Some(vault.join(EEVEE_FOLDER))
}

/// Load the versioned standing-project routes from Eevee's vault folder.
///
/// Missing is an empty route table. Malformed, oversized, held, or unsafe is a
/// named error: the initiative host logs it and starts no project worker.
pub fn load_standing_projects() -> Result<Vec<StandingProjectRoute>, StandingProjectsError> {
    let Some(folder) = folder() else {
        return Ok(Vec::new());
    };
    load_standing_projects_from(&folder)
}

/// The same load against an explicit vault folder, so tests cannot discover or
/// read the owner's live vault.
pub fn load_standing_projects_from(
    folder: &Path,
) -> Result<Vec<StandingProjectRoute>, StandingProjectsError> {
    load_standing_projects_from_within(folder, READ_DEADLINE)
}

/// Read only the vault material one configured project worker needs.
///
/// The task host uses this instead of granting a confined code worker broad
/// Documents access. Missing notes are ordinary; a present note that is a link,
/// oversized, or cannot be opened is a named fail-closed error.
pub fn load_standing_project_context(
    route: &StandingProjectRoute,
) -> Result<StandingProjectContext, StandingProjectsError> {
    let folder = folder().ok_or_else(|| {
        StandingProjectsError::new(
            "standing_project_context_unavailable",
            "Eevee's vault folder is unavailable, so the configured project context cannot be read.",
        )
    })?;
    load_standing_project_context_from(&folder, route)
}

/// Explicit-folder form used by the scheduler tests and other hosts that must
/// never discover the owner's real vault.
pub fn load_standing_project_context_from(
    folder: &Path,
    route: &StandingProjectRoute,
) -> Result<StandingProjectContext, StandingProjectsError> {
    crate::deputy::validate_repository_name(&route.repository).map_err(|_| {
        StandingProjectsError::new(
            "standing_project_repository_unsafe",
            format!(
                "Route `{}` repository must be one exact directory name, never a path.",
                route.id
            ),
        )
    })?;
    let project_filename = format!("{}.md", route.repository.to_lowercase());
    let requested = [
        (GOALS.to_string(), "Standing goals"),
        (
            format!("{PROJECTS_FOLDER}/{project_filename}"),
            "Current project handoff",
        ),
    ];
    let mut notes = Vec::with_capacity(requested.len());
    for (relative, heading) in requested {
        if let Some(note) = read_standing_context_note(folder, &relative, heading)? {
            notes.push(note);
        }
    }
    Ok(StandingProjectContext { notes })
}

fn read_standing_context_note(
    folder: &Path,
    relative: &str,
    heading: &str,
) -> Result<Option<VaultNote>, StandingProjectsError> {
    if let Some(parent) = Path::new(relative)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        let parent_path = folder.join(parent);
        let metadata = match std::fs::symlink_metadata(&parent_path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(StandingProjectsError::new(
                    "standing_project_context_unreadable",
                    format!("Could not inspect {}: {error}", parent_path.display()),
                ));
            }
        };
        if !metadata.file_type().is_dir() {
            return Err(StandingProjectsError::new(
                "standing_project_context_unsafe",
                format!(
                    "{} must be a real directory inside Eevee's vault, not a link or file.",
                    parent_path.display()
                ),
            ));
        }
    }
    let path = folder.join(relative);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(StandingProjectsError::new(
                "standing_project_context_unreadable",
                format!("Could not inspect {}: {error}", path.display()),
            ));
        }
    };
    if !metadata.file_type().is_file() {
        return Err(StandingProjectsError::new(
            "standing_project_context_unsafe",
            format!(
                "{} must be a regular file, not a link or directory.",
                path.display()
            ),
        ));
    }
    if metadata.len() > MAX_STANDING_PROJECT_CONTEXT_SOURCE_BYTES {
        return Err(StandingProjectsError::new(
            "standing_project_context_too_large",
            format!(
                "{} is {} bytes; the standing-project context source limit is {} bytes.",
                path.display(),
                metadata.len(),
                MAX_STANDING_PROJECT_CONTEXT_SOURCE_BYTES
            ),
        ));
    }
    let raw = read_standing_project_text(&path, READ_DEADLINE).map_err(|error| {
        StandingProjectsError::new(
            "standing_project_context_unreadable",
            format!(
                "Could not read the configured context note {relative}: {}",
                error.message
            ),
        )
    })?;
    Ok(note_from(raw, relative, heading))
}

fn load_standing_projects_from_within(
    folder: &Path,
    deadline: Duration,
) -> Result<Vec<StandingProjectRoute>, StandingProjectsError> {
    let path = folder.join(STANDING_PROJECTS);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(StandingProjectsError::new(
                "standing_projects_unreadable",
                format!("Could not inspect {}: {error}", path.display()),
            ));
        }
    };
    if !metadata.file_type().is_file() {
        return Err(StandingProjectsError::new(
            "standing_projects_unsafe",
            format!(
                "{} must be a regular file, not a link or directory.",
                path.display()
            ),
        ));
    }
    if metadata.len() > MAX_STANDING_PROJECTS_BYTES {
        return Err(StandingProjectsError::new(
            "standing_projects_too_large",
            format!(
                "{} is {} bytes; the route table limit is {} bytes.",
                path.display(),
                metadata.len(),
                MAX_STANDING_PROJECTS_BYTES
            ),
        ));
    }

    let raw = read_standing_project_text(&path, deadline)?;
    if raw.len() as u64 > MAX_STANDING_PROJECTS_BYTES {
        return Err(StandingProjectsError::new(
            "standing_projects_too_large",
            format!(
                "{} exceeded the route table limit while reading.",
                path.display()
            ),
        ));
    }

    let document: StandingProjectsDocument = serde_json::from_str(&raw).map_err(|error| {
        StandingProjectsError::new(
            "standing_projects_invalid",
            format!(
                "{} is not valid standing-project JSON: {error}",
                path.display()
            ),
        )
    })?;
    if document.version != 2 {
        return Err(StandingProjectsError::new(
            "standing_projects_version_unsupported",
            format!(
                "{} uses version {}; only version 2 is supported.",
                path.display(),
                document.version
            ),
        ));
    }
    if document.routes.len() > MAX_STANDING_PROJECT_ROUTES {
        return Err(StandingProjectsError::new(
            "standing_projects_too_many_routes",
            format!(
                "{} has {} routes; the limit is {}.",
                path.display(),
                document.routes.len(),
                MAX_STANDING_PROJECT_ROUTES
            ),
        ));
    }

    let mut ids = HashSet::new();
    let mut routes = Vec::with_capacity(document.routes.len());
    for (index, route) in document.routes.into_iter().enumerate() {
        let number = index + 1;
        if !valid_standing_project_id(&route.id) {
            return Err(StandingProjectsError::new(
                "standing_project_id_invalid",
                format!(
                    "Route {number} id must be 1-{MAX_STANDING_PROJECT_ID_CHARS} lowercase ASCII letters, digits, dashes, or underscores, beginning with a letter or digit."
                ),
            ));
        }
        if !ids.insert(route.id.clone()) {
            return Err(StandingProjectsError::new(
                "standing_project_id_duplicate",
                format!("Route id `{}` appears more than once.", route.id),
            ));
        }
        crate::deputy::validate_repository_name(&route.repository).map_err(|_| {
            StandingProjectsError::new(
                "standing_project_repository_unsafe",
                format!(
                    "Route `{}` repository must be one exact directory name, never a path.",
                    route.id
                ),
            )
        })?;
        if !valid_standing_project_specialist_id(&route.specialist_id) {
            return Err(StandingProjectsError::new(
                "standing_project_specialist_invalid",
                format!(
                    "Route `{}` specialist_id must be an exact 1-{MAX_STANDING_PROJECT_SPECIALIST_ID_CHARS} lowercase roster slug.",
                    route.id
                ),
            ));
        }
        if route.objective.trim() != route.objective
            || route.objective.chars().count() < 3
            || route.objective.chars().count() > MAX_STANDING_PROJECT_OBJECTIVE_CHARS
            || route.objective.contains("[standing-project-route:")
        {
            return Err(StandingProjectsError::new(
                "standing_project_objective_invalid",
                format!(
                    "Route `{}` objective must be 3-{MAX_STANDING_PROJECT_OBJECTIVE_CHARS} trimmed characters and cannot contain a route marker.",
                    route.id
                ),
            ));
        }
        if !(MIN_STANDING_PROJECT_INTERVAL_MINUTES..=MAX_STANDING_PROJECT_INTERVAL_MINUTES)
            .contains(&route.interval_minutes)
        {
            return Err(StandingProjectsError::new(
                "standing_project_interval_invalid",
                format!(
                    "Route `{}` interval_minutes must be between {MIN_STANDING_PROJECT_INTERVAL_MINUTES} and {MAX_STANDING_PROJECT_INTERVAL_MINUTES}.",
                    route.id
                ),
            ));
        }
        routes.push(StandingProjectRoute {
            id: route.id,
            repository: route.repository,
            specialist_id: route.specialist_id,
            objective: route.objective,
            interval_minutes: route.interval_minutes,
        });
    }
    Ok(routes)
}

fn read_standing_project_text(
    path: &Path,
    deadline: Duration,
) -> Result<String, StandingProjectsError> {
    read_standing_project_text_with(path, deadline, |reading, finished| {
        std::thread::Builder::new()
            .name("vault-standing-projects-read".into())
            .spawn(move || {
                let _ = finished.send(std::fs::read_to_string(reading));
            })
            .map(|_| ())
            .map_err(|error| error.to_string())
    })
}

fn read_standing_project_text_with<F>(
    path: &Path,
    deadline: Duration,
    launch: F,
) -> Result<String, StandingProjectsError>
where
    F: FnOnce(PathBuf, mpsc::Sender<StandingProjectReadResult>) -> Result<(), String>,
{
    let reads = STANDING_PROJECT_READS.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    let mut reads = reads.lock().map_err(|_| {
        StandingProjectsError::new(
            "standing_projects_unreadable",
            "The standing-project read coordinator is unavailable.",
        )
    })?;
    if !reads.contains_key(path) {
        let (finished, arrived) = mpsc::channel();
        launch(path.to_path_buf(), finished).map_err(|error| {
            StandingProjectsError::new(
                "standing_projects_unreadable",
                format!("Could not start a reader for {}: {error}", path.display()),
            )
        })?;
        reads.insert(path.to_path_buf(), arrived);
    }

    let outcome = reads
        .get(path)
        .expect("a standing-project read flight was just installed")
        .recv_timeout(deadline);
    match outcome {
        Ok(result) => {
            reads.remove(path);
            result.map_err(|error| {
                StandingProjectsError::new(
                    "standing_projects_unreadable",
                    format!("Could not read {}: {error}", path.display()),
                )
            })
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Err(StandingProjectsError::new(
            "standing_projects_unreadable",
            format!("{} did not open before the vault deadline.", path.display()),
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            reads.remove(path);
            Err(StandingProjectsError::new(
                "standing_projects_unreadable",
                format!("The reader for {} stopped unexpectedly.", path.display()),
            ))
        }
    }
}

fn valid_standing_project_id(id: &str) -> bool {
    let mut characters = id.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    id.chars().count() <= MAX_STANDING_PROJECT_ID_CHARS
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && characters.all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '-' | '_')
        })
}

fn valid_standing_project_specialist_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= MAX_STANDING_PROJECT_SPECIALIST_ID_CHARS
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// The owner's open vault, read from Obsidian's own configuration.
///
/// Guessing `~/Documents/Obsidian Vault` would be right on this machine and
/// wrong on the next one. Obsidian keeps the real list, so this reads it and
/// prefers the vault marked open — which is the one he is actually using.
fn obsidian_vault() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let config = Path::new(&home).join("Library/Application Support/obsidian/obsidian.json");
    let raw = std::fs::read_to_string(config).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let vaults = parsed.get("vaults")?.as_object()?;
    let mut fallback = None;
    for (_id, entry) in vaults {
        let path = entry.get("path")?.as_str()?;
        if entry.get("open").and_then(serde_json::Value::as_bool) == Some(true) {
            return Some(PathBuf::from(path));
        }
        fallback.get_or_insert_with(|| PathBuf::from(path));
    }
    fallback
}

/// Whether one of her documents can actually be opened right now.
///
/// # Why presence is not the question
///
/// `is_file` is a `stat`, and a privacy decision does not hold `stat` — it
/// holds `open`. A document inside a TCC-protected folder whose permission
/// prompt is still sitting unanswered therefore reports as present, in full, on
/// every check ever made of it, while every attempt to actually read it parks
/// in the kernel until somebody clicks.
///
/// So a gate built on presence cannot tell "her goals are there and waiting"
/// from "her goals are there and unreachable". That is the same distinction
/// [`VaultMemory::unreadable`] exists to draw, and on 2026-08-06 the initiative
/// loop was still deciding on presence: the hourly standing sweep fired against
/// a `goals.md` it could see and could not open, every hour, all night. Four of
/// the five deputy slots were held by sweeps whose only available finding was
/// that they could not read the file, each one rediscovering it from scratch.
/// The pool was full, so his own work could not have got a slot either.
///
/// Fails closed — a deadline that expires answers `false` — because the caller's
/// question is "can a job do anything with this", and the honest answer while
/// the file is held is no. The cost of being wrong on a slow disk is one skipped
/// hourly sweep. The cost of being wrong the other way is the whole machine.
///
/// Abandonable for the same reason as [`load_from_within`]: the thread may never
/// come back, and this must.
pub fn is_readable_within(path: &Path, deadline: Duration) -> bool {
    let (finished, arrived) = mpsc::channel();
    let opening = path.to_path_buf();
    std::thread::Builder::new()
        .name("vault-readable".into())
        .spawn(move || {
            let _ = finished.send(std::fs::File::open(opening).is_ok());
        })
        .ok();
    arrived.recv_timeout(deadline).unwrap_or(false)
}

/// The same question, on the module's standard deadline.
pub fn is_readable(path: &Path) -> bool {
    is_readable_within(path, READ_DEADLINE)
}

/// Read the two injected documents.
///
/// Never fails. Every way this can go wrong — no vault, no folder, an unreadable
/// file, invalid UTF-8 — produces a smaller memory rather than an error, on the
/// same reasoning as `core_files`: an Eevee with no notes is worse than one with
/// them, and an Eevee who will not start a conversation is worse than both.
pub fn load() -> VaultMemory {
    let Some(folder) = folder() else {
        return VaultMemory::default();
    };
    load_from(&folder)
}

/// The same read, against a named folder.
///
/// Separate from [`load`] so the tests never touch process-global state. An
/// earlier version had them set `EEVEE_VAULT_ENV` and unset it on drop, which
/// raced under the test runner's own parallelism — but the deeper reason is
/// that a memory module's tests must be incapable of reading his real notes
/// even by accident, and a function that takes the path cannot.
pub fn load_from(folder: &Path) -> VaultMemory {
    load_from_within(folder, READ_DEADLINE)
}

/// The same read, given how long it may take.
///
/// Separate only so the deadline itself can be tested without making the suite
/// wait out the real one.
pub fn load_from_within(folder: &Path, deadline: Duration) -> VaultMemory {
    if !folder.is_dir() {
        return VaultMemory::default();
    }
    // One thread per document, all three started before any is waited on, and
    // every one of them abandonable. A held file costs its own section and
    // nothing else — read them in sequence on a single thread and the first one
    // the kernel parks takes the other two down with it, which is the shape the
    // FIFO test below was written to forbid.
    //
    // A thread that outlives its deadline stays in `open()` for as long as the
    // hold lasts and drops its result when it finally lands. The price of a
    // document she cannot read is a leaked thread, not a dead session.
    let due = Instant::now() + deadline;
    let reading: Vec<_> = INJECTED
        .iter()
        .map(|(filename, heading)| {
            let path = folder.join(filename);
            let (finished, arrived) = mpsc::channel();
            std::thread::Builder::new()
                .name("vault-read".into())
                .spawn(move || {
                    let _ = finished.send(std::fs::read_to_string(path));
                })
                .ok();
            (*filename, *heading, arrived)
        })
        .collect();

    // Her project notes, read alongside the three fixed documents.
    //
    // `PROJECTS_FOLDER` has existed as a constant since this module was
    // written and nothing ever read it. The cost was concrete and the owner hit
    // it in conversation: `projects/meridian.md` holds the mission in his own
    // words, the house rules for that repo, and the current branch — and when
    // he told her to put an agent on Meridian she answered "what is it, and
    // what does 'Shopify review prep' actually involve here?"
    //
    // She was not being obtuse. The note was on disk, in her own vault, and no
    // code path put it in front of her. A memory she cannot recall is not a
    // memory, and asking him to re-explain a project he wrote down for her is
    // the exact "she doesn't remember anything" failure this module exists to
    // prevent.
    //
    // Same abandonable read as above, same deadline, same honest reporting of
    // anything unreadable.
    // The listing itself has to be abandonable too, not just the reads below.
    // `read_dir` is an `open()` on the directory, and when the vault sits in a
    // TCC-protected location whose permission prompt is still sitting
    // unanswered on screen, that call does not fail — it blocks until somebody
    // clicks. This ran on the caller's thread, so every attempt to start her
    // conversation gateway wedged a tokio worker permanently; her deputies
    // retry on a loop, and sixteen of those is the entire async runtime. She
    // went mute overnight with no error anywhere, because nothing had errored.
    let project_reads: Vec<_> = project_note_paths_within(folder, due)
        .into_iter()
        .map(|path| {
            let label = path
                .file_name()
                .map(|name| format!("projects/{}", name.to_string_lossy()))
                .unwrap_or_else(|| "projects/?".to_string());
            let (finished, arrived) = mpsc::channel();
            let reading = path.clone();
            std::thread::Builder::new()
                .name("vault-project-read".into())
                .spawn(move || {
                    let _ = finished.send(std::fs::read_to_string(reading));
                })
                .ok();
            (label, arrived)
        })
        .collect();

    let mut notes = Vec::new();
    let mut unreadable = Vec::new();
    for (filename, heading, arrived) in reading {
        match arrived.recv_timeout(due.saturating_duration_since(Instant::now())) {
            // Read as text: a note that is not UTF-8 is not a note she can use,
            // and reporting that honestly beats rendering replacement
            // characters.
            Ok(Ok(raw)) => notes.extend(note_from(raw, filename, heading)),
            // A document she has not written yet is an ordinary state and says
            // nothing. `exists` is a `stat`, and `stat` is not what a privacy
            // decision holds — the call that separates these two cases still
            // answers while `open` on the same path hangs.
            _ if !folder.join(filename).exists() => {}
            _ => unreadable.push(filename.to_string()),
        }
    }

    for (label, arrived) in project_reads {
        match arrived.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(Ok(raw)) => notes.extend(note_from(
                raw,
                &label,
                "A project of his you are already working on",
            )),
            Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => unreadable.push(label),
        }
    }

    VaultMemory {
        folder: Some(folder.to_path_buf()),
        notes,
        unreadable,
    }
}

/// How many project notes ride into a session.
///
/// A bound rather than a judgement: these are his files and he can make as many
/// as he likes, but a session prompt is not unbounded. Sorted by name so the
/// set is stable between sessions rather than filesystem order.
const MAX_PROJECT_NOTES: usize = 8;

/// Her project notes, newest-irrelevant, sorted for a stable prompt.
/// The listing, on a thread we are willing to walk away from.
///
/// Returns nothing if the deadline passes, which reads the same as an empty
/// projects folder — she loses the project notes for that turn and keeps her
/// voice, instead of the reverse.
fn project_note_paths_within(folder: &Path, due: Instant) -> Vec<std::path::PathBuf> {
    let (finished, arrived) = mpsc::channel();
    let listing = folder.to_path_buf();
    std::thread::Builder::new()
        .name("vault-project-list".into())
        .spawn(move || {
            let _ = finished.send(project_note_paths(&listing));
        })
        .ok();
    arrived
        .recv_timeout(due.saturating_duration_since(Instant::now()))
        .unwrap_or_default()
}

fn project_note_paths(folder: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder.join(PROJECTS_FOLDER)) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    paths.sort();
    paths.truncate(MAX_PROJECT_NOTES);
    paths
}

/// The three documents that ride into every session, in the order they render.
const INJECTED: [(&str, &str); 3] = [
    (PROFILE, "Who he is, in his own words"),
    (GOALS, "What you are working toward when nobody has asked"),
    (
        CAPABILITIES,
        "What you can do, and your authority over your own agents",
    ),
];

fn note_from(raw: String, filename: &str, heading: &str) -> Option<VaultNote> {
    let truncated = raw.len() > MAX_FILE_BYTES;
    let body = if truncated {
        // On a character boundary, so a cut mid-codepoint does not panic.
        let mut end = MAX_FILE_BYTES;
        while end > 0 && !raw.is_char_boundary(end) {
            end -= 1;
        }
        raw[..end].to_string()
    } else {
        raw
    };
    if body.trim().is_empty() {
        return None;
    }
    Some(VaultNote {
        filename: filename.to_string(),
        heading: heading.to_string(),
        body,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every test here works inside a directory it made itself, and reaches the
    /// reader through [`load_from`] rather than through env discovery.
    ///
    /// Not a style preference. The suite overwrote his real voiceprint for weeks
    /// because a test read and wrote a live path, and a memory module is the
    /// worst possible place to repeat that: the failure is silently editing the
    /// notes he keeps his own life in. A test that cannot name his vault cannot
    /// touch it.
    struct TempVault(PathBuf);

    impl TempVault {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("eevee-vault-test-{name}"));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("temp vault");
            Self(path)
        }

        fn write(&self, filename: &str, body: &str) {
            std::fs::write(self.0.join(filename), body).expect("write note");
        }

        fn load(&self) -> VaultMemory {
            load_from(&self.0)
        }
    }

    impl Drop for TempVault {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_absent_vault_is_silent_rather_than_an_error() {
        let vault = TempVault::new("absent");
        std::fs::remove_dir_all(&vault.0).expect("remove");
        let memory = vault.load();
        assert_eq!(memory.folder, None);
        assert!(memory.is_empty());
        assert_eq!(memory.render(), "", "a machine with no vault pays nothing");
    }

    #[test]
    fn an_empty_file_is_not_a_section() {
        let vault = TempVault::new("empty");
        vault.write(PROFILE, "   \n\n  ");
        let memory = vault.load();
        assert!(memory.is_empty());
        assert_eq!(memory.render(), "");
    }

    /// The capability map rides into every session beside profile and goals.
    ///
    /// This exists because on 2026-08-04 she spent an evening telling the
    /// owner she lacked tools she has had for weeks. A capability she must
    /// rediscover under questioning is, from his chair, a capability she does
    /// not have — so the map is injected, not merely filed.
    #[test]
    fn the_capability_map_is_injected_when_present() {
        let vault = TempVault::new("capabilities");
        vault.write(PROFILE, "He is Connor.");
        vault.write(
            CAPABILITIES,
            "You can create your own permissions with your agents.",
        );
        let memory = vault.load();
        eprintln!(
            "DBG notes={:?} unreadable={:?}",
            memory
                .notes
                .iter()
                .map(|n| n.filename.clone())
                .collect::<Vec<_>>(),
            memory.unreadable
        );
        let rendered = memory.render();
        assert!(
            rendered.contains("your authority over your own agents"),
            "the capability heading must render: {rendered}"
        );
        assert!(
            rendered.contains("create your own permissions"),
            "the grant itself must reach the prompt: {rendered}"
        );
    }

    #[test]
    fn the_rendered_block_names_the_folder_and_both_documents() {
        let vault = TempVault::new("rendered");
        vault.write(PROFILE, "He is Connor. He builds things late.");
        vault.write(GOALS, "Watch the machine. Say something once.");
        let rendered = vault.load().render();

        assert!(rendered.contains("He is Connor"));
        assert!(rendered.contains("Watch the machine"));
        // The path has to be in the prompt, or "write it down" is an
        // instruction with no address.
        assert!(rendered.contains(&vault.0.display().to_string()));
        // And the boundary is stated, because she has write access to the whole
        // vault and only this folder is hers.
        assert!(rendered.contains("Never write anywhere else"));
    }

    #[test]
    fn an_oversized_file_is_cut_and_says_so() {
        let vault = TempVault::new("oversized");
        vault.write(PROFILE, &"x".repeat(MAX_FILE_BYTES * 2));
        let memory = vault.load();
        let note = memory.notes.first().expect("a note");
        assert!(note.truncated);
        assert!(note.body.len() <= MAX_FILE_BYTES);
        assert!(
            memory.render().contains("was cut here"),
            "a silently truncated profile is answered from confidently"
        );
    }

    /// A folder that is not there must not be named as though it were.
    ///
    /// The prompt tells her to write in it; naming somewhere that does not exist
    /// would teach her that writing memory fails.
    #[test]
    fn a_missing_folder_reports_no_folder() {
        let vault = TempVault::new("missing-folder");
        let memory = load_from(&vault.0.join("not-created"));
        assert_eq!(memory.folder, None);
        assert_eq!(memory.render(), "");
    }

    /// Put a file at `path` that `open` will block on until a writer arrives.
    ///
    /// `mkfifo(1)` rather than a `libc` dependency: this is the only place in
    /// the crate that needs it, and a test helper is not worth a link.
    #[cfg(unix)]
    fn block_open(path: &Path) {
        let made = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .expect("mkfifo");
        assert!(made.success(), "mkfifo {}", path.display());
    }

    /// A note that will not open must cost a section, not the session.
    ///
    /// This is the 2026-08-05 failure, reproduced. A FIFO is the portable way
    /// to get the real shape of it: `open` for reading blocks until a writer
    /// appears, which is exactly what a held privacy decision does to an
    /// ordinary file, and what `read_to_string` has no answer for. Before the
    /// deadline this test did not fail — it hung, which is the point.
    #[test]
    #[cfg(unix)]
    fn a_note_that_will_not_open_is_named_rather_than_waited_on() {
        let vault = TempVault::new("blocked");
        vault.write(PROFILE, "He is Connor.");
        block_open(&vault.0.join(GOALS));

        let started = std::time::Instant::now();
        let memory = load_from_within(&vault.0, Duration::from_millis(250));
        let waited = started.elapsed();

        assert!(
            waited < Duration::from_secs(5),
            "the read must be abandoned, not waited out: {waited:?}"
        );
        assert_eq!(memory.unreadable, vec![GOALS.to_string()]);
        assert!(
            !memory.is_empty(),
            "a vault she cannot read is not an absent one"
        );

        let rendered = memory.render();
        assert!(
            rendered.contains("`goals.md` is on disk, and the read did not come back"),
            "she has to be told which document is missing: {rendered}"
        );
        assert!(
            rendered.contains("Do not answer from memory"),
            "silently having no goals is the failure this exists to stop: {rendered}"
        );
    }

    /// The deadline must not swallow the notes that did open.
    ///
    /// One held file is one lost section. Reporting the whole vault unreadable
    /// because `goals.md` hung would throw away a profile that read perfectly.
    #[test]
    #[cfg(unix)]
    fn the_notes_that_did_open_still_reach_the_prompt() {
        let vault = TempVault::new("partially-blocked");
        vault.write(PROFILE, "He is quieter than his television.");
        block_open(&vault.0.join(GOALS));

        let rendered = load_from_within(&vault.0, Duration::from_millis(250)).render();
        assert!(rendered.contains("He is quieter than his television."));
        assert!(rendered.contains("`goals.md` is on disk"));
    }

    /// The disguise that defeated the initiative gate, pinned.
    ///
    /// This is the whole bug: a held path answers a presence check instantly
    /// and affirmatively, because `stat` is not what a privacy decision holds,
    /// so anything gating on presence lets it through on every tick forever.
    ///
    /// The FIFO stands in for the held regular file and reproduces the half
    /// that matters — `open` never returns while `stat` answers at once. It is
    /// not a perfect double: `is_file` is false for a FIFO and was true for the
    /// real `goals.md`, which is precisely how the sweep kept firing. `exists`
    /// is the assertion both share, and it is enough to pin the point.
    #[test]
    #[cfg(unix)]
    fn a_held_file_is_present_and_still_not_readable() {
        let vault = TempVault::new("held-but-present");
        block_open(&vault.0.join(GOALS));
        let goals = vault.0.join(GOALS);

        let stat_started = std::time::Instant::now();
        assert!(
            goals.exists(),
            "the premise of the bug: a held path passes a presence check"
        );
        assert!(
            stat_started.elapsed() < Duration::from_secs(1),
            "and passes it immediately, which is why nothing looked suspicious"
        );

        let started = std::time::Instant::now();
        let readable = is_readable_within(&goals, Duration::from_millis(250));
        let waited = started.elapsed();

        assert!(!readable, "a file that will not open is not readable");
        assert!(
            waited < Duration::from_secs(5),
            "the check must be abandoned, not waited out: {waited:?}"
        );
    }

    /// The ordinary case still answers yes, or the sweep never runs again.
    ///
    /// Failing closed is only safe if "closed" is genuinely rare. A regression
    /// that answered `false` for every file would be invisible — she would
    /// simply stop doing standing work, quietly, which is the failure this
    /// module keeps being asked to stop.
    #[test]
    fn a_file_that_opens_is_readable_and_a_missing_one_is_not() {
        let vault = TempVault::new("plain-readable");
        vault.write(GOALS, "Drive Meridian to done.");

        assert!(is_readable(&vault.0.join(GOALS)));
        assert!(
            !is_readable(&vault.0.join("never-written.md")),
            "a file that is not there cannot be read either"
        );
    }

    /// An absent document is silent; only a held one speaks.
    #[test]
    fn a_document_she_has_not_written_yet_is_not_reported_unreadable() {
        let vault = TempVault::new("not-written");
        vault.write(PROFILE, "He is Connor.");
        let memory = vault.load();
        assert!(
            memory.unreadable.is_empty(),
            "a goals file that was never written is an ordinary state: {:?}",
            memory.unreadable
        );
        assert!(!memory.render().contains("could not read"));
    }

    #[test]
    fn standing_project_routes_are_strict_bounded_and_semantic() {
        let vault = TempVault::new("standing-project-routes");
        vault.write(
            STANDING_PROJECTS,
            r#"{
                "version": 2,
                "routes": [{
                    "id": "meridian-shopify",
                    "repository": "Meridian",
                    "specialist_id": "agents-orchestrator",
                    "objective": "Read goals.md and projects/meridian.md, then advance one verified item.",
                    "interval_minutes": 180
                }]
            }"#,
        );

        let routes = load_standing_projects_from(&vault.0).expect("valid route table");
        assert_eq!(
            routes,
            vec![StandingProjectRoute {
                id: "meridian-shopify".into(),
                repository: "Meridian".into(),
                specialist_id: "agents-orchestrator".into(),
                objective:
                    "Read goals.md and projects/meridian.md, then advance one verified item.".into(),
                interval_minutes: 180,
            }]
        );
    }

    #[test]
    fn standing_project_context_carries_only_the_routed_vault_notes() {
        let vault = TempVault::new("standing-project-context");
        std::fs::create_dir_all(vault.0.join(PROJECTS_FOLDER)).expect("projects folder");
        vault.write(GOALS, "Keep Meridian moving without waiting for a prompt.");
        vault.write(
            "projects/meridian.md",
            "Run the Shopify submission checks and preserve receipts.",
        );
        vault.write(
            "projects/kaira.md",
            "This unrelated project must not enter Meridian's worker context.",
        );
        let route = StandingProjectRoute {
            id: "meridian-shopify".into(),
            repository: "Meridian".into(),
            specialist_id: "agents-orchestrator".into(),
            objective: "Advance one verified Shopify-readiness item.".into(),
            interval_minutes: 180,
        };

        let context =
            load_standing_project_context_from(&vault.0, &route).expect("bounded context");
        assert_eq!(
            context
                .notes
                .iter()
                .map(|note| note.filename.as_str())
                .collect::<Vec<_>>(),
            vec![GOALS, "projects/meridian.md"]
        );
        let rendered = context.render();
        assert!(rendered.contains("Keep Meridian moving"));
        assert!(rendered.contains("Shopify submission checks"));
        assert!(!rendered.contains("unrelated project"));
        assert!(rendered.contains("Do not try to open the owner's Documents"));
    }

    #[test]
    fn standing_project_context_rejects_an_oversized_present_note() {
        let vault = TempVault::new("oversized-standing-project-context");
        std::fs::create_dir_all(vault.0.join(PROJECTS_FOLDER)).expect("projects folder");
        std::fs::write(
            vault.0.join("projects/meridian.md"),
            vec![b'x'; MAX_STANDING_PROJECT_CONTEXT_SOURCE_BYTES as usize + 1],
        )
        .expect("oversized project note");
        let route = StandingProjectRoute {
            id: "meridian-shopify".into(),
            repository: "Meridian".into(),
            specialist_id: "agents-orchestrator".into(),
            objective: "Advance one verified Shopify-readiness item.".into(),
            interval_minutes: 180,
        };

        assert_eq!(
            load_standing_project_context_from(&vault.0, &route)
                .expect_err("oversized context source must fail closed")
                .code,
            "standing_project_context_too_large"
        );
    }

    #[test]
    #[cfg(unix)]
    fn standing_project_context_rejects_a_linked_note() {
        use std::os::unix::fs::symlink;

        let vault = TempVault::new("linked-standing-project-context");
        std::fs::create_dir_all(vault.0.join(PROJECTS_FOLDER)).expect("projects folder");
        vault.write("not-the-routed-note.md", "Do not follow this link.");
        symlink(
            vault.0.join("not-the-routed-note.md"),
            vault.0.join("projects/meridian.md"),
        )
        .expect("linked project note");
        let route = StandingProjectRoute {
            id: "meridian-shopify".into(),
            repository: "Meridian".into(),
            specialist_id: "agents-orchestrator".into(),
            objective: "Advance one verified Shopify-readiness item.".into(),
            interval_minutes: 180,
        };

        assert_eq!(
            load_standing_project_context_from(&vault.0, &route)
                .expect_err("linked context source must fail closed")
                .code,
            "standing_project_context_unsafe"
        );
    }

    #[test]
    #[cfg(unix)]
    fn standing_project_context_rejects_a_linked_projects_directory() {
        use std::os::unix::fs::symlink;

        let vault = TempVault::new("linked-standing-project-folder");
        let outside = TempVault::new("outside-standing-project-folder");
        outside.write(
            "meridian.md",
            "A linked directory must not escape the vault.",
        );
        symlink(&outside.0, vault.0.join(PROJECTS_FOLDER)).expect("linked projects folder");
        let route = StandingProjectRoute {
            id: "meridian-shopify".into(),
            repository: "Meridian".into(),
            specialist_id: "agents-orchestrator".into(),
            objective: "Advance one verified Shopify-readiness item.".into(),
            interval_minutes: 180,
        };

        assert_eq!(
            load_standing_project_context_from(&vault.0, &route)
                .expect_err("linked projects directory must fail closed")
                .code,
            "standing_project_context_unsafe"
        );
    }

    #[test]
    fn held_standing_project_read_is_single_flight_across_deadlines() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Condvar};

        let path = std::env::temp_dir().join(format!(
            "eevee-held-standing-projects-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let launches = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let first_launches = Arc::clone(&launches);
        let first_gate = Arc::clone(&gate);
        let first = read_standing_project_text_with(
            &path,
            Duration::from_millis(5),
            move |_reading, finished| {
                first_launches.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let (lock, ready) = &*first_gate;
                    let mut released = lock.lock().expect("gate lock");
                    while !*released {
                        released = ready.wait(released).expect("gate wait");
                    }
                    let _ = finished.send(Ok("released".into()));
                });
                Ok(())
            },
        );
        assert_eq!(first.unwrap_err().code, "standing_projects_unreadable");

        let second_launches = Arc::clone(&launches);
        let second = read_standing_project_text_with(
            &path,
            Duration::from_millis(5),
            move |_reading, _finished| {
                second_launches.fetch_add(1, Ordering::SeqCst);
                Err("a second reader must not launch".into())
            },
        );
        assert_eq!(second.unwrap_err().code, "standing_projects_unreadable");
        assert_eq!(launches.load(Ordering::SeqCst), 1);

        {
            let (lock, ready) = &*gate;
            *lock.lock().expect("gate lock") = true;
            ready.notify_all();
        }
        let final_launches = Arc::clone(&launches);
        let released = read_standing_project_text_with(
            &path,
            Duration::from_secs(1),
            move |_reading, _finished| {
                final_launches.fetch_add(1, Ordering::SeqCst);
                Err("the original reader should finish this flight".into())
            },
        )
        .expect("the original single flight eventually completes");
        assert_eq!(released, "released");
        assert_eq!(launches.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn standing_project_routes_reject_paths_unknown_fields_and_duplicate_ids() {
        let vault = TempVault::new("unsafe-standing-project-routes");
        for (raw, code) in [
            (
                r#"{"version":2,"routes":[{"id":"route","repository":"../Meridian","specialist_id":"agents-orchestrator","objective":"advance it","interval_minutes":180}]}"#,
                "standing_project_repository_unsafe",
            ),
            (
                r#"{"version":2,"routes":[{"id":"route","repository":"Meridian","specialist_id":"agents-orchestrator","objective":"advance it","interval_minutes":180,"path":"/tmp"}]}"#,
                "standing_projects_invalid",
            ),
            (
                r#"{"version":2,"routes":[{"id":"same","repository":"Meridian","specialist_id":"agents-orchestrator","objective":"advance it","interval_minutes":180},{"id":"same","repository":"KAIRA","specialist_id":"agents-orchestrator","objective":"advance it too","interval_minutes":180}]}"#,
                "standing_project_id_duplicate",
            ),
        ] {
            vault.write(STANDING_PROJECTS, raw);
            assert_eq!(
                load_standing_projects_from(&vault.0)
                    .expect_err("unsafe route table")
                    .code,
                code
            );
        }
    }

    #[test]
    fn standing_project_route_cadence_and_objective_are_bounded() {
        let vault = TempVault::new("bounded-standing-project-routes");
        for (interval, objective, code) in [
            (
                59,
                "advance it".to_string(),
                "standing_project_interval_invalid",
            ),
            (
                180,
                "x".repeat(MAX_STANDING_PROJECT_OBJECTIVE_CHARS + 1),
                "standing_project_objective_invalid",
            ),
            (
                180,
                "inject [standing-project-route:other]".to_string(),
                "standing_project_objective_invalid",
            ),
        ] {
            vault.write(
                STANDING_PROJECTS,
                &serde_json::json!({
                    "version": 2,
                    "routes": [{
                        "id": "bounded-route",
                        "repository": "Meridian",
                        "specialist_id": "agents-orchestrator",
                        "objective": objective,
                        "interval_minutes": interval,
                    }]
                })
                .to_string(),
            );
            assert_eq!(
                load_standing_projects_from(&vault.0)
                    .expect_err("out-of-contract route")
                    .code,
                code
            );
        }
    }

    #[test]
    fn a_missing_standing_project_table_means_no_routes() {
        let vault = TempVault::new("standing-projects-absent");
        assert!(
            load_standing_projects_from(&vault.0)
                .expect("missing is ordinary")
                .is_empty()
        );
    }

    /// An empty note is read, not unread.
    #[test]
    fn an_empty_document_is_read_rather_than_unreadable() {
        let vault = TempVault::new("read-but-empty");
        vault.write(PROFILE, "He is Connor.");
        vault.write(GOALS, "   \n\n ");
        assert!(vault.load().unreadable.is_empty());
    }

    #[test]
    fn the_list_of_held_documents_reads_as_a_sentence() {
        assert_eq!(sentence_list(&["goals.md".into()]), "`goals.md` is");
        assert_eq!(
            sentence_list(&["profile.md".into(), "goals.md".into()]),
            "`profile.md` and `goals.md` are"
        );
        assert_eq!(
            sentence_list(&["a".into(), "b".into(), "c".into()]),
            "`a`, `b` and `c` are"
        );
    }

    /// Multibyte content must not panic the truncation, and must not be cut
    /// mid-codepoint into replacement characters.
    #[test]
    fn an_oversized_file_of_multibyte_text_is_cut_cleanly() {
        let vault = TempVault::new("multibyte");
        // Three bytes per character, so the byte ceiling lands mid-codepoint.
        vault.write(PROFILE, &"あ".repeat(MAX_FILE_BYTES));
        let memory = vault.load();
        let note = memory.notes.first().expect("a note");
        assert!(note.truncated);
        assert!(note.body.len() <= MAX_FILE_BYTES);
        assert!(!note.body.contains('\u{fffd}'), "cut mid-codepoint");
    }

    #[test]
    fn his_project_notes_ride_into_the_session() {
        // He told her to put an agent on Meridian and she answered "what is
        // it, and what does 'Shopify review prep' actually involve here?" —
        // while `projects/meridian.md`, written by her, sat in the vault
        // holding the mission, the house rules and the branch.
        //
        // PROJECTS_FOLDER had been a constant nothing read since this module
        // was written. A memory she cannot recall is not a memory.
        let vault = TempVault::new("projects-ride-along");
        vault.write(GOALS, "publish three a day");
        std::fs::create_dir_all(vault.0.join(PROJECTS_FOLDER)).expect("projects dir");
        std::fs::write(
            vault.0.join(PROJECTS_FOLDER).join("meridian.md"),
            "Shopify profitability dashboard at /Users/connorrivera/Meridian",
        )
        .expect("write project note");

        let memory = vault.load();
        let rendered = memory.render();

        assert!(
            rendered.contains("Shopify profitability dashboard"),
            "the project note must reach the session: {rendered}"
        );
        // Named on the record even though the prompt renders it by heading, so
        // a later reader can tell which file a section came from.
        assert!(
            memory
                .notes
                .iter()
                .any(|note| note.filename == "projects/meridian.md"),
            "{:?}",
            memory.notes.iter().map(|n| &n.filename).collect::<Vec<_>>()
        );
        // And the fixed documents still arrive.
        assert!(rendered.contains("publish three a day"), "{rendered}");
    }

    #[test]
    fn a_vault_with_no_projects_folder_is_an_ordinary_state() {
        // Silence, not an "unreadable" complaint: most vaults will not have
        // one, and a warning about a folder he never made is noise in every
        // session prompt.
        let vault = TempVault::new("projects-absent");
        vault.write(GOALS, "goal");
        let memory = vault.load();
        assert!(memory.unreadable.is_empty(), "{:?}", memory.unreadable);
    }
}
