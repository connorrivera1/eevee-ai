//! Live, incremental Obsidian ingestion into authoritative Core state.
//!
//! The filesystem watcher itself is metadata/digest based and reads Markdown
//! only when a note appears or materially changes. This desktop loop owns the
//! production connection that was previously missing: it applies those
//! bounded events transactionally, persists the resulting index, updates the
//! workspace surfaces, and actually pauses indexing when resource policy says
//! optional work must stop.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use eevee_runtime::domains::{DegradationStep, VaultEvent};
use eevee_runtime::obsidian_watcher::ObsidianVaultWatcher;
use tauri::{AppHandle, Emitter, Manager};

const POLL_INTERVAL: Duration = Duration::from_secs(2);

pub(crate) async fn run_obsidian_ingress_loop(app: AppHandle) {
    let Some(root) = eevee_runtime::vault::folder() else {
        crate::note("[obsidian] no configured Eevee vault folder; live indexing is unavailable");
        return;
    };
    let watcher = match ObsidianVaultWatcher::new(&root) {
        Ok(watcher) => Arc::new(Mutex::new(watcher)),
        Err(error) => {
            crate::note(&format!("[obsidian] live indexing did not start: {error}"));
            return;
        }
    };
    let mut interval = tokio::time::interval(POLL_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        if crate::resource_monitor::degradation_active(&app, DegradationStep::PauseOptionalIndexing)
        {
            continue;
        }
        let scan = Arc::clone(&watcher);
        let result = tauri::async_runtime::spawn_blocking(move || {
            scan.lock()
                .map_err(|_| "Obsidian watcher lock was poisoned".to_string())?
                .scan_once()
        })
        .await;
        match result {
            Ok(Ok(events)) if !events.is_empty() => commit_events(&app, events),
            Ok(Ok(_)) => {}
            Ok(Err(error)) => crate::note(&format!("[obsidian] scan failed: {error}")),
            Err(error) => crate::note(&format!("[obsidian] scan task failed: {error}")),
        }
    }
}

fn commit_events(app: &AppHandle, events: Vec<VaultEvent>) {
    let state = app.state::<crate::RuntimeState>();
    let domain = {
        let Ok(mut runtime) = state.runtime.lock() else {
            return;
        };
        let applied = match runtime.apply_vault_events(events) {
            Ok(applied) => applied,
            Err(error) => {
                crate::note(&format!("[obsidian] event batch rejected: {error}"));
                return;
            }
        };
        if applied == 0 {
            return;
        }
        if let Err(error) = state.store.save(&runtime.persisted_state()) {
            crate::note(&format!("[obsidian] index could not be persisted: {error}"));
            return;
        }
        runtime.domain_state().clone()
    };
    let _ = app.emit("domain-state://updated", domain);
}
