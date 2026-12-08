//! Tauri boundary for authoritative domain and surface state.
//!
//! The webview renders projections.  Every selection or graph mutation comes
//! back through this module, is applied atomically to Core, and is persisted
//! before the updated projection is returned.

use eevee_runtime::core_registry::{ProjectDefinition, ProjectId};
use eevee_runtime::domains::{
    ArchitectureEditEvent, ArchitectureGraph, ArchitectureValidationLevel,
    ArchitectureValidationReceipt, DomainState, SurfaceActionKind, SurfaceCommand,
    SurfaceContextEvent,
};
use serde::Serialize;
use std::path::Path;
use std::process::Command;
use tauri::{AppHandle, Emitter, State};

use super::RuntimeState;

const ARCHITECTURE_SURFACE_ID: &str = "surface.architecture";

fn persist(state: &RuntimeState, runtime: &eevee_runtime::EeveeRuntime) -> Result<(), String> {
    state.store.save(&runtime.persisted_state())
}

#[tauri::command]
pub(crate) fn domain_state_snapshot(state: State<'_, RuntimeState>) -> Result<DomainState, String> {
    Ok(state
        .runtime
        .lock()
        .map_err(|_| "Runtime state lock was poisoned".to_string())?
        .domain_state()
        .clone())
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ProjectSurfaceSnapshot {
    projects: Vec<ProjectDefinition>,
    active_project_id: Option<String>,
    active_workspace_id: Option<String>,
}

#[tauri::command]
pub(crate) fn project_surface_snapshot(
    state: State<'_, RuntimeState>,
) -> Result<ProjectSurfaceSnapshot, String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Runtime state lock was poisoned".to_string())?;
    let workspaces = &runtime.core_registry_state().workspaces;
    let active_project_id = workspaces.active_project_id().map(ToString::to_string);
    let mut projects = workspaces.projects().cloned().collect::<Vec<_>>();
    projects.sort_by(|left, right| {
        let left_active = active_project_id.as_deref() == Some(left.id.as_str());
        let right_active = active_project_id.as_deref() == Some(right.id.as_str());
        right_active
            .cmp(&left_active)
            .then_with(|| right.updated_at_unix_ms.cmp(&left.updated_at_unix_ms))
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(ProjectSurfaceSnapshot {
        projects,
        active_project_id,
        active_workspace_id: workspaces.active_workspace_id().map(ToString::to_string),
    })
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct CodeDiffSurfaceSnapshot {
    project_id: Option<String>,
    project_name: Option<String>,
    local_root: Option<String>,
    branch: Option<String>,
    head: Option<String>,
    status: String,
    diff: String,
    clean: Option<bool>,
    unavailable_reason: Option<String>,
}

fn bounded_git_text(value: String, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        value
    } else {
        let mut bounded = value.chars().take(max_chars).collect::<String>();
        bounded.push_str("\n… output truncated by Eevee …");
        bounded
    }
}

fn trusted_git(root: &Path, arguments: &[&str]) -> Result<String, String> {
    let output = Command::new("/usr/bin/git")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "core.attributesfile=/dev/null"])
        .args(["-c", "core.fsmonitor=false"])
        .arg("-C")
        .arg(root)
        .args(arguments)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr)
            .trim()
            .chars()
            .take(500)
            .collect::<String>();
        return Err(if detail.is_empty() {
            format!("Git inspection exited with {}", output.status)
        } else {
            detail
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string())
}

fn inspect_code_diff(project: Option<ProjectDefinition>) -> CodeDiffSurfaceSnapshot {
    let Some(project) = project else {
        return CodeDiffSurfaceSnapshot {
            project_id: None,
            project_name: None,
            local_root: None,
            branch: None,
            head: None,
            status: String::new(),
            diff: String::new(),
            clean: None,
            unavailable_reason: Some("No registered project has a local repository.".into()),
        };
    };
    let Some(root) = project.local_root.as_deref().map(Path::new) else {
        return CodeDiffSurfaceSnapshot {
            project_id: Some(project.id.to_string()),
            project_name: Some(project.name),
            local_root: None,
            branch: None,
            head: None,
            status: String::new(),
            diff: String::new(),
            clean: None,
            unavailable_reason: Some("This project has no registered local root.".into()),
        };
    };
    let base = || CodeDiffSurfaceSnapshot {
        project_id: Some(project.id.to_string()),
        project_name: Some(project.name.clone()),
        local_root: Some(root.display().to_string()),
        branch: None,
        head: None,
        status: String::new(),
        diff: String::new(),
        clean: None,
        unavailable_reason: None,
    };
    if !root.is_dir() {
        return CodeDiffSurfaceSnapshot {
            unavailable_reason: Some("The registered local root is unavailable.".into()),
            ..base()
        };
    }
    if trusted_git(root, &["rev-parse", "--is-inside-work-tree"]).as_deref() != Ok("true") {
        return CodeDiffSurfaceSnapshot {
            unavailable_reason: Some("The registered local root is not a Git worktree.".into()),
            ..base()
        };
    }
    let status = trusted_git(root, &["status", "--short", "--untracked-files=all"])
        .unwrap_or_else(|error| format!("Status unavailable: {error}"));
    let branch = trusted_git(root, &["branch", "--show-current"])
        .ok()
        .filter(|value| !value.is_empty());
    let head = trusted_git(root, &["rev-parse", "--short=12", "HEAD"])
        .ok()
        .filter(|value| !value.is_empty());
    let diff = trusted_git(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "HEAD",
            "--",
        ],
    )
    .or_else(|_| {
        trusted_git(
            root,
            &["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--"],
        )
    })
    .unwrap_or_else(|error| format!("Diff unavailable: {error}"));
    CodeDiffSurfaceSnapshot {
        project_id: Some(project.id.to_string()),
        project_name: Some(project.name),
        local_root: Some(root.display().to_string()),
        branch,
        head,
        clean: Some(status.is_empty()),
        status: bounded_git_text(status, 20_000),
        diff: bounded_git_text(diff, 80_000),
        unavailable_reason: None,
    }
}

#[tauri::command]
pub(crate) fn code_diff_surface_snapshot(
    state: State<'_, RuntimeState>,
    project_id: Option<String>,
) -> Result<CodeDiffSurfaceSnapshot, String> {
    let project = {
        let runtime = state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        let workspaces = &runtime.core_registry_state().workspaces;
        let explicit = project_id
            .as_deref()
            .map(ProjectId::new)
            .transpose()?
            .and_then(|id| workspaces.project(&id).cloned());
        explicit
            .or_else(|| {
                workspaces
                    .active_project_id()
                    .and_then(|id| workspaces.project(id))
                    .cloned()
            })
            .or_else(|| {
                workspaces
                    .projects()
                    .find(|project| project.local_root.is_some())
                    .cloned()
            })
    };
    Ok(inspect_code_diff(project))
}

#[tauri::command]
pub(crate) fn surface_command(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    command: SurfaceCommand,
) -> Result<SurfaceContextEvent, String> {
    let (event, domain) = {
        let mut runtime = state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        let event = runtime.handle_surface_command(command)?;
        persist(&state, &runtime)?;
        (event, runtime.domain_state().clone())
    };
    app.emit("domain-state://updated", &domain)
        .map_err(|error| error.to_string())?;
    Ok(event)
}

#[tauri::command]
pub(crate) fn architecture_graph_snapshot(
    state: State<'_, RuntimeState>,
    graph_id: Option<String>,
) -> Result<ArchitectureGraph, String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Runtime state lock was poisoned".to_string())?;
    let workspace = &runtime.domain_state().architecture;
    graph_id
        .as_deref()
        .and_then(|id| workspace.graph(id))
        .or_else(|| workspace.active_graph())
        .cloned()
        .ok_or_else(|| "No architecture graph is registered".to_string())
}

#[tauri::command]
pub(crate) fn architecture_edit(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    graph_id: String,
    event: ArchitectureEditEvent,
) -> Result<ArchitectureGraph, String> {
    let now_unix_ms = super::wall_clock_unix_ms()?;
    let selected = match &event {
        ArchitectureEditEvent::Select { node_ids } => Some(node_ids.clone()),
        _ => None,
    };
    let graph = {
        let mut runtime = state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        let graph = runtime.apply_domain_mutation(|domain| {
            domain
                .architecture
                .graph_mut(&graph_id)
                .ok_or_else(|| format!("Unknown architecture graph '{graph_id}'"))?
                .apply(event, now_unix_ms)?;
            if let Some(node_ids) = selected {
                domain.surfaces.handle(SurfaceCommand {
                    command_id: format!("architecture-selection-{now_unix_ms}"),
                    surface_id: ARCHITECTURE_SURFACE_ID.into(),
                    action: SurfaceActionKind::Select,
                    object_ids: node_ids,
                    payload: serde_json::json!({}),
                    issued_at_unix_ms: now_unix_ms,
                })?;
            }
            domain
                .architecture
                .graph(&graph_id)
                .cloned()
                .ok_or_else(|| "Architecture graph disappeared during mutation".to_string())
        })?;
        persist(&state, &runtime)?;
        graph
    };
    app.emit("architecture://updated", &graph)
        .map_err(|error| error.to_string())?;
    Ok(graph)
}

#[tauri::command]
pub(crate) fn architecture_choose_graph(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    graph_id: String,
) -> Result<ArchitectureGraph, String> {
    let now_unix_ms = super::wall_clock_unix_ms()?;
    let graph = {
        let mut runtime = state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        let graph = runtime.apply_domain_mutation(|domain| {
            domain
                .architecture
                .set_active_graph(&graph_id, now_unix_ms)?;
            domain.surfaces.handle(SurfaceCommand {
                command_id: format!("architecture-graph-{now_unix_ms}"),
                surface_id: ARCHITECTURE_SURFACE_ID.into(),
                action: SurfaceActionKind::Update,
                object_ids: Vec::new(),
                payload: serde_json::json!({"graph_id": graph_id}),
                issued_at_unix_ms: now_unix_ms,
            })?;
            domain
                .architecture
                .graph(&graph_id)
                .cloned()
                .ok_or_else(|| "Selected architecture graph is missing".to_string())
        })?;
        persist(&state, &runtime)?;
        graph
    };
    app.emit("architecture://updated", &graph)
        .map_err(|error| error.to_string())?;
    Ok(graph)
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct ArchitectureValidationResult {
    pub graph: ArchitectureGraph,
    pub receipt: ArchitectureValidationReceipt,
}

#[tauri::command]
pub(crate) fn architecture_validate(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    graph_id: String,
    level: ArchitectureValidationLevel,
) -> Result<ArchitectureValidationResult, String> {
    let now_unix_ms = super::wall_clock_unix_ms()?;
    let result = {
        let mut runtime = state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        let receipt = runtime.validate_architecture_graph(&graph_id, level, now_unix_ms)?;
        let graph = runtime
            .domain_state()
            .architecture
            .graph(&graph_id)
            .cloned()
            .ok_or_else(|| "Validated architecture graph is missing".to_string())?;
        persist(&state, &runtime)?;
        ArchitectureValidationResult { graph, receipt }
    };
    app.emit("architecture://updated", &result.graph)
        .map_err(|error| error.to_string())?;
    Ok(result)
}
