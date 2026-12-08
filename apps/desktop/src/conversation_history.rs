//! The full conversation, for the transcript panel to scroll.
//!
//! # Why this exists beside `conversation_log`
//!
//! `conversation_log` is bounded by `REPLAYED_CONVERSATION_ENTRIES` (40), and
//! that number is a *model replay* budget — how much history rides into the
//! next prompt — not a retention policy. The transcript panel was reading it,
//! so "all the logs and transactions said between me and Eevee", as he asked
//! for them, stopped twenty exchanges back and then decayed as he talked.
//!
//! `ConversationArchive` is what actually keeps his history, and nothing put
//! it on the wire. This does, read-only, newest-last so the panel can render
//! it in the order it happened.

use serde::Serialize;
use tauri::State;

use crate::RuntimeState;

/// One exchange as the panel draws it.
#[derive(Debug, Serialize)]
pub(crate) struct ArchivedTurn {
    pub at_unix_ms: u64,
    pub owner: String,
    pub eevee: String,
}

#[tauri::command]
pub(crate) async fn conversation_history(
    limit: Option<usize>,
    runtime_state: State<'_, RuntimeState>,
) -> Result<Vec<ArchivedTurn>, String> {
    // A ceiling rather than a page cursor: the archive is an evening's talk,
    // not a mailbox, and a bound keeps one enormous session from serialising
    // megabytes into the webview on every open.
    let ceiling = limit.unwrap_or(2_000).clamp(1, 5_000);
    let runtime = runtime_state
        .runtime
        .lock()
        .map_err(|_| "Runtime state lock was poisoned".to_string())?;
    let exchanges = runtime.conversation_archive_exchanges();
    let start = exchanges.len().saturating_sub(ceiling);
    Ok(exchanges[start..]
        .iter()
        .map(|exchange| ArchivedTurn {
            at_unix_ms: exchange.occurred_at_unix_ms,
            owner: exchange.owner_said.clone(),
            eevee: exchange.eevee_said.clone().unwrap_or_default(),
        })
        .collect())
}
