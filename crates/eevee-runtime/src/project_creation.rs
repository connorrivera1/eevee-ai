use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use eevee_capabilities::{ProjectCreationPlan, ProjectStatus, RepositoryBinding};

use crate::EeveeRuntime;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectProvisionReceipt {
    pub project_id: String,
    pub local_root: String,
    pub directory_created: bool,
    pub local_git_initialized: bool,
    pub local_git_head_initialized: bool,
    pub local_remote_configured: bool,
    /// Creating a hosted repository is consequential and is deliberately not
    /// folded into local project creation. This remains true until a separate
    /// authorized provider operation returns a receipt.
    pub hosted_remote_creation_pending: bool,
    pub registered: bool,
}

impl EeveeRuntime {
    pub fn provision_project(
        &mut self,
        mut plan: ProjectCreationPlan,
        now_unix_ms: u64,
    ) -> Result<ProjectProvisionReceipt, String> {
        let root = plan
            .project
            .local_root
            .as_deref()
            .ok_or_else(|| "Project creation plan has no local root".to_string())?;
        let root = PathBuf::from(root);
        ensure_safe_project_target(&root)?;
        let existed_before = root.exists();
        if existed_before {
            let mut entries = fs::read_dir(&root)
                .map_err(|error| format!("Could not inspect project directory: {error}"))?;
            if entries.next().is_some() {
                return Err("Project directory already exists and is not empty".into());
            }
        } else if plan.create_directory {
            fs::create_dir_all(&root)
                .map_err(|error| format!("Could not create project directory: {error}"))?;
        }
        if !root.is_dir() {
            return Err("Project directory was not created".into());
        }

        let core_checkpoint = self.core_registry.clone();
        let revision_checkpoint = self.snapshot_revision;
        let git_existed_before = root.join(".git").exists();
        let operation = (|| {
            let mut local_git_initialized = false;
            let mut local_git_head_initialized = false;
            let mut local_remote_configured = false;
            if plan.initialize_local_git {
                initialize_local_git_repository(&root)?;
                local_git_initialized = true;
                local_git_head_initialized = true;
            }
            if let RepositoryBinding::RemoteGit { remote_url, .. } = &plan.project.repository {
                run_git(&root, &["remote", "add", "origin", remote_url])?;
                local_remote_configured = true;
            }
            plan.project.status = ProjectStatus::Active;
            plan.project.updated_at_unix_ms = now_unix_ms;
            self.register_project(plan.project.clone(), now_unix_ms)?;
            self.core_registry
                .workspaces
                .set_active_project(Some(plan.project.id.clone()), now_unix_ms)?;
            self.core_registry.refresh_updated_at();
            self.core_registry.validate()?;
            self.snapshot_revision = self.snapshot_revision.saturating_add(1);
            Ok(ProjectProvisionReceipt {
                project_id: plan.project.id.to_string(),
                local_root: root.to_string_lossy().to_string(),
                directory_created: !existed_before,
                local_git_initialized,
                local_git_head_initialized,
                local_remote_configured,
                hosted_remote_creation_pending: plan.remote_creation_explicitly_requested,
                registered: true,
            })
        })();

        if operation.is_err() {
            self.core_registry = core_checkpoint;
            self.snapshot_revision = revision_checkpoint;
            if !existed_before && root.exists() {
                // Exact target, created in this call, and never a workspace
                // root. A failed atomic provision must not leave a
                // half-created project.
                let _ = fs::remove_dir_all(&root);
            } else if !git_existed_before && root.join(".git").exists() {
                // The caller supplied an empty directory. Preserve that
                // directory, but remove the repository metadata this attempt
                // created before it failed.
                let _ = fs::remove_dir_all(root.join(".git"));
            }
        }
        operation
    }
}

fn ensure_safe_project_target(path: &Path) -> Result<(), String> {
    if !path.is_absolute() || path.parent().is_none() || path == Path::new("/") {
        return Err("Project target must be an absolute child directory".into());
    }
    let components = path.components().count();
    if components < 3 {
        return Err("Project target is too broad".into());
    }
    Ok(())
}

fn run_git(root: &Path, arguments: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(arguments)
        .output()
        .map_err(|error| format!("Could not run Git: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// Make a local repository immediately usable by isolated workers.
///
/// `git init` alone leaves an unborn branch. Git worktrees require a real
/// revision, so every locally-created project receives one content-free local
/// initialization commit. The identity is scoped to this command, signing and
/// hooks are disabled, and no remote or user configuration is changed.
pub fn initialize_local_git_repository(root: &Path) -> Result<(), String> {
    ensure_safe_project_target(root)?;
    if !root.is_dir() {
        return Err("Project directory does not exist".into());
    }
    run_git(root, &["init", "--quiet"])?;
    if git_head_exists(root) {
        return Ok(());
    }
    run_git(
        root,
        &[
            "-c",
            "user.name=Eevee",
            "-c",
            "user.email=eevee@localhost",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "--allow-empty",
            "--no-verify",
            "--quiet",
            "-m",
            "Initialize local project",
        ],
    )?;
    if git_head_exists(root) {
        Ok(())
    } else {
        Err("Local Git repository has no initial HEAD".into())
    }
}

fn git_head_exists(root: &Path) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use eevee_capabilities::{
        ProjectCreationRequest, ProjectId, ProjectRepositoryChoice, ProjectType,
        WorkspaceDefinition, WorkspaceId,
    };

    use super::*;

    #[test]
    fn local_project_is_created_registered_and_git_initialized_without_hosted_remote() {
        let temporary_root =
            std::env::temp_dir().join(format!("eevee-project-provision-{}", crate::now_unix_ms()));
        fs::create_dir_all(&temporary_root).unwrap();
        let workspace_id = WorkspaceId::new("workspace.test").unwrap();
        let mut runtime = EeveeRuntime::start();
        runtime
            .register_workspace(
                WorkspaceDefinition {
                    id: workspace_id.clone(),
                    name: "Test".into(),
                    description: "Test project workspace".into(),
                    supported_project_types: vec![ProjectType::Application],
                    root_paths: vec![temporary_root.to_string_lossy().to_string()],
                    capability_prefixes: vec!["project.".into()],
                },
                1,
            )
            .unwrap();
        let plan = runtime
            .core_registry_state()
            .workspaces
            .plan_project_creation(
                ProjectCreationRequest {
                    id: ProjectId::new("project.test").unwrap(),
                    workspace_id,
                    name: "New App".into(),
                    objective: "Build a local application".into(),
                    project_type: Some(ProjectType::Application),
                    local_root: None,
                    repository: Some(ProjectRepositoryChoice::LocalGit),
                    capability_ids: BTreeSet::new(),
                    metadata: BTreeMap::new(),
                },
                2,
            )
            .unwrap();
        let receipt = runtime.provision_project(plan, 3).unwrap();
        assert!(receipt.directory_created);
        assert!(receipt.local_git_initialized);
        assert!(receipt.local_git_head_initialized);
        assert!(!receipt.hosted_remote_creation_pending);
        assert!(Path::new(&receipt.local_root).join(".git").is_dir());
        assert!(git_head_exists(Path::new(&receipt.local_root)));
        let remote = Command::new("git")
            .arg("-C")
            .arg(&receipt.local_root)
            .args(["remote"])
            .output()
            .unwrap();
        assert!(remote.status.success());
        assert!(remote.stdout.is_empty());
        assert!(
            runtime
                .core_registry_state()
                .workspaces
                .project(&ProjectId::new("project.test").unwrap())
                .is_some()
        );
        fs::remove_dir_all(&temporary_root).unwrap();
    }

    #[test]
    fn local_git_initialization_repairs_an_unborn_repository_and_is_idempotent() {
        let root =
            std::env::temp_dir().join(format!("eevee-project-head-{}", crate::now_unix_ms()));
        fs::create_dir_all(&root).unwrap();
        run_git(&root, &["init", "--quiet"]).unwrap();
        assert!(!git_head_exists(&root));

        initialize_local_git_repository(&root).unwrap();
        assert!(git_head_exists(&root));
        let first_head = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout;

        initialize_local_git_repository(&root).unwrap();
        let second_head = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout;
        assert_eq!(first_head, second_head);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn failed_registration_rolls_back_core_and_new_filesystem_state() {
        let temporary_root = std::env::temp_dir().join(format!(
            "eevee-project-provision-rollback-{}",
            crate::now_unix_ms()
        ));
        fs::create_dir_all(&temporary_root).unwrap();
        let workspace_id = WorkspaceId::new("workspace.rollback").unwrap();
        let mut runtime = EeveeRuntime::start();
        runtime
            .register_workspace(
                WorkspaceDefinition {
                    id: workspace_id.clone(),
                    name: "Rollback".into(),
                    description: "Rollback test workspace".into(),
                    supported_project_types: vec![ProjectType::Application],
                    root_paths: vec![temporary_root.to_string_lossy().to_string()],
                    capability_prefixes: vec!["project.".into()],
                },
                1,
            )
            .unwrap();
        let first = runtime
            .core_registry_state()
            .workspaces
            .plan_project_creation(
                ProjectCreationRequest {
                    id: ProjectId::new("project.rollback").unwrap(),
                    workspace_id: workspace_id.clone(),
                    name: "Existing Identity".into(),
                    objective: "Reserve the project identity".into(),
                    project_type: Some(ProjectType::Application),
                    local_root: None,
                    repository: Some(ProjectRepositoryChoice::None),
                    capability_ids: BTreeSet::new(),
                    metadata: BTreeMap::new(),
                },
                2,
            )
            .unwrap();
        runtime.register_project(first.project, 2).unwrap();

        let failed_root = temporary_root.join("failed-project");
        let mut duplicate = runtime
            .core_registry_state()
            .workspaces
            .plan_project_creation(
                ProjectCreationRequest {
                    id: ProjectId::new("project.rollback-second").unwrap(),
                    workspace_id,
                    name: "Another Project".into(),
                    objective: "Force a duplicate identity during provision".into(),
                    project_type: Some(ProjectType::Application),
                    local_root: Some(failed_root.to_string_lossy().to_string()),
                    repository: Some(ProjectRepositoryChoice::LocalGit),
                    capability_ids: BTreeSet::new(),
                    metadata: BTreeMap::new(),
                },
                3,
            )
            .unwrap();
        duplicate.project.id = ProjectId::new("project.rollback").unwrap();
        let project_count = runtime.core_registry_state().workspaces.projects().count();
        assert!(runtime.provision_project(duplicate, 4).is_err());
        assert_eq!(
            runtime.core_registry_state().workspaces.projects().count(),
            project_count
        );
        assert!(!failed_root.exists());
        fs::remove_dir_all(&temporary_root).unwrap();
    }
}
