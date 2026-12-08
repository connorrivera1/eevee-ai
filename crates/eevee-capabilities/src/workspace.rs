use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{CapabilityId, ProjectId, WorkspaceId, validate_identifier, validate_nonempty_bounded};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectType {
    Application,
    Library,
    Research,
    Business,
    Media,
    Automation,
    Architecture,
    Marketing,
    Knowledge,
    Custom(String),
}

impl ProjectType {
    fn validate(&self) -> Result<(), String> {
        if let Self::Custom(value) = self {
            validate_identifier("Custom project type", value)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    Proposed,
    Active,
    Paused,
    Blocked,
    Completed,
    Archived,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RepositoryBinding {
    None,
    LocalGit,
    RemoteGit {
        provider: String,
        remote_url: String,
        private: Option<bool>,
    },
}

impl RepositoryBinding {
    fn validate(&self) -> Result<(), String> {
        if let Self::RemoteGit {
            provider,
            remote_url,
            ..
        } = self
        {
            validate_identifier("Git provider", provider)?;
            validate_nonempty_bounded("Git remote URL", remote_url, 2_000)?;
            if remote_url.contains("@") && remote_url.contains("://") {
                return Err("Git remote URL must not embed credentials".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceDefinition {
    pub id: WorkspaceId,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub supported_project_types: Vec<ProjectType>,
    #[serde(default)]
    pub root_paths: Vec<String>,
    #[serde(default)]
    pub capability_prefixes: Vec<String>,
}

impl WorkspaceDefinition {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Workspace id", self.id.as_str())?;
        validate_nonempty_bounded("Workspace name", &self.name, 200)?;
        validate_nonempty_bounded("Workspace description", &self.description, 2_000)?;
        for project_type in &self.supported_project_types {
            project_type.validate()?;
        }
        let mut roots = BTreeSet::new();
        for root in &self.root_paths {
            validate_absolute_path("Workspace root", root)?;
            if !roots.insert(normalize_path(root)) {
                return Err(format!("Duplicate workspace root '{root}'"));
            }
        }
        let mut prefixes = BTreeSet::new();
        for prefix in &self.capability_prefixes {
            validate_identifier("Capability prefix", prefix)?;
            if !prefix.ends_with('.') {
                return Err(format!("Capability prefix '{prefix}' must end with '.'"));
            }
            if !prefixes.insert(prefix) {
                return Err(format!("Duplicate capability prefix '{prefix}'"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDefinition {
    pub id: ProjectId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub project_type: ProjectType,
    pub status: ProjectStatus,
    #[serde(default)]
    pub local_root: Option<String>,
    pub repository: RepositoryBinding,
    #[serde(default)]
    pub capability_ids: BTreeSet<CapabilityId>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

impl ProjectDefinition {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Project id", self.id.as_str())?;
        validate_identifier("Project workspace id", self.workspace_id.as_str())?;
        validate_nonempty_bounded("Project name", &self.name, 300)?;
        self.project_type.validate()?;
        if let Some(root) = self.local_root.as_deref() {
            validate_absolute_path("Project root", root)?;
        }
        self.repository.validate()?;
        if self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err("Project update predates project creation".into());
        }
        if self.metadata.len() > 128 {
            return Err("Project metadata cannot exceed 128 entries".into());
        }
        for (key, value) in &self.metadata {
            validate_identifier("Project metadata key", key)?;
            validate_nonempty_bounded("Project metadata value", value, 2_000)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectQuery {
    pub explicit_id: Option<ProjectId>,
    pub explicit_name: Option<String>,
    pub workspace_id: Option<WorkspaceId>,
    pub current_working_directory: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectResolution {
    pub project: ProjectDefinition,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProjectRepositoryChoice {
    None,
    LocalGit,
    ExplicitRemote {
        provider: String,
        remote_url: String,
        private: Option<bool>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectCreationRequest {
    pub id: ProjectId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub objective: String,
    pub project_type: Option<ProjectType>,
    pub local_root: Option<String>,
    pub repository: Option<ProjectRepositoryChoice>,
    #[serde(default)]
    pub capability_ids: BTreeSet<CapabilityId>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectCreationPlan {
    pub project: ProjectDefinition,
    pub create_directory: bool,
    pub initialize_local_git: bool,
    pub remote_creation_explicitly_requested: bool,
    pub duplicate_check: String,
}

pub fn infer_project_type(name: &str, objective: &str) -> ProjectType {
    let text = format!("{name} {objective}").to_lowercase();
    if ["research", "investigate", "study", "report"]
        .iter()
        .any(|word| text.contains(word))
    {
        ProjectType::Research
    } else if ["campaign", "marketing", "ads", "positioning"]
        .iter()
        .any(|word| text.contains(word))
    {
        ProjectType::Marketing
    } else if ["video", "content pipeline", "publisher", "social"]
        .iter()
        .any(|word| text.contains(word))
    {
        ProjectType::Media
    } else if ["architecture", "system design", "design a system"]
        .iter()
        .any(|word| text.contains(word))
    {
        ProjectType::Architecture
    } else if ["knowledge", "vault", "notes", "documentation"]
        .iter()
        .any(|word| text.contains(word))
    {
        ProjectType::Knowledge
    } else if ["automation", "workflow", "scheduled job"]
        .iter()
        .any(|word| text.contains(word))
    {
        ProjectType::Automation
    } else if ["business", "company", "operations"]
        .iter()
        .any(|word| text.contains(word))
    {
        ProjectType::Business
    } else {
        ProjectType::Application
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRegistry {
    revision: u64,
    updated_at_unix_ms: u64,
    workspaces: BTreeMap<WorkspaceId, WorkspaceDefinition>,
    projects: BTreeMap<ProjectId, ProjectDefinition>,
    active_workspace_id: Option<WorkspaceId>,
    active_project_id: Option<ProjectId>,
}

impl WorkspaceRegistry {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn updated_at_unix_ms(&self) -> u64 {
        self.updated_at_unix_ms
    }

    pub fn workspaces(&self) -> impl Iterator<Item = &WorkspaceDefinition> {
        self.workspaces.values()
    }

    pub fn projects(&self) -> impl Iterator<Item = &ProjectDefinition> {
        self.projects.values()
    }

    pub fn workspace(&self, id: &WorkspaceId) -> Option<&WorkspaceDefinition> {
        self.workspaces.get(id)
    }

    pub fn project(&self, id: &ProjectId) -> Option<&ProjectDefinition> {
        self.projects.get(id)
    }

    pub fn active_workspace_id(&self) -> Option<&WorkspaceId> {
        self.active_workspace_id.as_ref()
    }

    pub fn active_project_id(&self) -> Option<&ProjectId> {
        self.active_project_id.as_ref()
    }

    pub fn register_workspace(
        &mut self,
        workspace: WorkspaceDefinition,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        workspace.validate()?;
        if self.workspaces.contains_key(&workspace.id) {
            return Err(format!("Workspace '{}' already exists", workspace.id));
        }
        for existing in self.workspaces.values() {
            if normalize_name(&existing.name) == normalize_name(&workspace.name) {
                return Err(format!(
                    "Workspace '{}' duplicates existing workspace '{}'",
                    workspace.name, existing.id
                ));
            }
            if workspace.root_paths.iter().any(|candidate| {
                existing
                    .root_paths
                    .iter()
                    .any(|root| normalize_path(root) == normalize_path(candidate))
            }) {
                return Err("Workspace root is already registered".into());
            }
        }
        self.workspaces.insert(workspace.id.clone(), workspace);
        self.bump(now_unix_ms);
        Ok(())
    }

    pub fn upsert_workspace(
        &mut self,
        workspace: WorkspaceDefinition,
        now_unix_ms: u64,
    ) -> Result<bool, String> {
        workspace.validate()?;
        if self.workspaces.get(&workspace.id) == Some(&workspace) {
            return Ok(false);
        }
        self.workspaces.insert(workspace.id.clone(), workspace);
        self.bump(now_unix_ms);
        Ok(true)
    }

    pub fn register_project(
        &mut self,
        project: ProjectDefinition,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        project.validate()?;
        self.validate_project_parent_and_duplicates(&project, false)?;
        self.projects.insert(project.id.clone(), project);
        self.bump(now_unix_ms);
        Ok(())
    }

    pub fn upsert_project(
        &mut self,
        project: ProjectDefinition,
        now_unix_ms: u64,
    ) -> Result<bool, String> {
        project.validate()?;
        self.validate_project_parent_and_duplicates(&project, true)?;
        if self.projects.get(&project.id) == Some(&project) {
            return Ok(false);
        }
        self.projects.insert(project.id.clone(), project);
        self.bump(now_unix_ms);
        Ok(true)
    }

    pub fn set_active_project(
        &mut self,
        project_id: Option<ProjectId>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let workspace_id = project_id
            .as_ref()
            .map(|id| {
                self.projects
                    .get(id)
                    .map(|project| project.workspace_id.clone())
                    .ok_or_else(|| format!("Unknown project '{id}'"))
            })
            .transpose()?;
        if self.active_project_id == project_id {
            return Ok(());
        }
        self.active_project_id = project_id;
        self.active_workspace_id = workspace_id;
        self.bump(now_unix_ms);
        Ok(())
    }

    pub fn resolve_project(&self, query: &ProjectQuery) -> Result<ProjectResolution, String> {
        if let Some(id) = query.explicit_id.as_ref() {
            let project = self
                .projects
                .get(id)
                .ok_or_else(|| format!("Unknown project '{id}'"))?;
            return Ok(ProjectResolution {
                project: project.clone(),
                reason: "explicit_project_id".into(),
            });
        }
        if let Some(name) = query.explicit_name.as_deref() {
            validate_nonempty_bounded("Explicit project name", name, 300)?;
            let matches: Vec<_> = self
                .projects
                .values()
                .filter(|project| {
                    normalize_name(&project.name) == normalize_name(name)
                        && query
                            .workspace_id
                            .as_ref()
                            .is_none_or(|workspace| workspace == &project.workspace_id)
                })
                .collect();
            return match matches.as_slice() {
                [project] => Ok(ProjectResolution {
                    project: (*project).clone(),
                    reason: "explicit_project_name".into(),
                }),
                [] => Err(format!("No project matches '{name}'")),
                _ => Err(format!("Project name '{name}' is ambiguous")),
            };
        }
        if let Some(directory) = query.current_working_directory.as_deref() {
            validate_absolute_path("Current working directory", directory)?;
            let normalized = normalize_path(directory);
            let mut matches: Vec<_> = self
                .projects
                .values()
                .filter_map(|project| {
                    let root = project.local_root.as_deref()?;
                    let root = normalize_path(root);
                    (normalized == root || normalized.starts_with(&format!("{root}/")))
                        .then_some((root.len(), project))
                })
                .collect();
            matches.sort_by_key(|entry| std::cmp::Reverse(entry.0));
            if let Some((_, project)) = matches.first() {
                return Ok(ProjectResolution {
                    project: (*project).clone(),
                    reason: "working_directory".into(),
                });
            }
        }
        if let Some(id) = self.active_project_id.as_ref()
            && let Some(project) = self.projects.get(id)
        {
            return Ok(ProjectResolution {
                project: project.clone(),
                reason: "active_project".into(),
            });
        }
        Err("No project could be resolved from explicit or current context".into())
    }

    pub fn plan_project_creation(
        &self,
        request: ProjectCreationRequest,
        now_unix_ms: u64,
    ) -> Result<ProjectCreationPlan, String> {
        validate_nonempty_bounded("Project creation name", &request.name, 300)?;
        validate_nonempty_bounded("Project creation objective", &request.objective, 4_000)?;
        let workspace = self
            .workspaces
            .get(&request.workspace_id)
            .ok_or_else(|| format!("Unknown workspace '{}'", request.workspace_id))?;
        let project_type = request
            .project_type
            .unwrap_or_else(|| infer_project_type(&request.name, &request.objective));
        project_type.validate()?;
        if !workspace.supported_project_types.is_empty()
            && !workspace.supported_project_types.contains(&project_type)
        {
            return Err(format!(
                "Workspace '{}' does not support project type {:?}",
                workspace.id, project_type
            ));
        }
        let local_root = match request.local_root {
            Some(root) => {
                validate_absolute_path("Project creation root", &root)?;
                let normalized = normalize_path(&root);
                let inside_workspace = workspace.root_paths.iter().any(|workspace_root| {
                    let workspace_root = normalize_path(workspace_root);
                    normalized == workspace_root
                        || normalized.starts_with(&format!("{workspace_root}/"))
                });
                if !inside_workspace {
                    return Err(
                        "Project root must remain inside a registered workspace root".into(),
                    );
                }
                Some(root)
            }
            None => {
                let root = workspace
                    .root_paths
                    .first()
                    .ok_or_else(|| "Workspace has no root for project creation".to_string())?;
                Some(format!(
                    "{}/{}",
                    normalize_path(root),
                    project_directory_name(&request.name)
                ))
            }
        };
        let repository_choice = request.repository.unwrap_or({
            if matches!(
                project_type,
                ProjectType::Application | ProjectType::Library | ProjectType::Automation
            ) {
                ProjectRepositoryChoice::LocalGit
            } else {
                ProjectRepositoryChoice::None
            }
        });
        let (repository, initialize_local_git, remote_creation_explicitly_requested) =
            match repository_choice {
                ProjectRepositoryChoice::None => (RepositoryBinding::None, false, false),
                ProjectRepositoryChoice::LocalGit => (RepositoryBinding::LocalGit, true, false),
                ProjectRepositoryChoice::ExplicitRemote {
                    provider,
                    remote_url,
                    private,
                } => (
                    RepositoryBinding::RemoteGit {
                        provider,
                        remote_url,
                        private,
                    },
                    true,
                    true,
                ),
            };
        let project = ProjectDefinition {
            id: request.id,
            workspace_id: request.workspace_id,
            name: request.name,
            project_type,
            status: ProjectStatus::Proposed,
            local_root,
            repository,
            capability_ids: request.capability_ids,
            metadata: request.metadata,
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
        };
        project.validate()?;
        self.validate_project_parent_and_duplicates(&project, false)?;
        Ok(ProjectCreationPlan {
            project,
            create_directory: true,
            initialize_local_git,
            remote_creation_explicitly_requested,
            duplicate_check: "no matching project id, normalized name, or local root".into(),
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        for (id, workspace) in &self.workspaces {
            if id != &workspace.id {
                return Err("Workspace registry key does not match its definition".into());
            }
            workspace.validate()?;
        }
        for (id, project) in &self.projects {
            if id != &project.id {
                return Err("Project registry key does not match its definition".into());
            }
            project.validate()?;
            if !self.workspaces.contains_key(&project.workspace_id) {
                return Err(format!(
                    "Project '{}' references unknown workspace '{}'",
                    project.id, project.workspace_id
                ));
            }
        }
        if let Some(workspace_id) = self.active_workspace_id.as_ref()
            && !self.workspaces.contains_key(workspace_id)
        {
            return Err(format!("Active workspace '{workspace_id}' is unknown"));
        }
        if let Some(project_id) = self.active_project_id.as_ref() {
            let project = self
                .projects
                .get(project_id)
                .ok_or_else(|| format!("Active project '{project_id}' is unknown"))?;
            if self.active_workspace_id.as_ref() != Some(&project.workspace_id) {
                return Err("Active project and workspace do not agree".into());
            }
        }
        Ok(())
    }

    fn validate_project_parent_and_duplicates(
        &self,
        project: &ProjectDefinition,
        permit_same_id: bool,
    ) -> Result<(), String> {
        if !self.workspaces.contains_key(&project.workspace_id) {
            return Err(format!(
                "Project '{}' references unknown workspace '{}'",
                project.id, project.workspace_id
            ));
        }
        if !permit_same_id && self.projects.contains_key(&project.id) {
            return Err(format!("Project '{}' already exists", project.id));
        }
        for existing in self
            .projects
            .values()
            .filter(|existing| existing.id != project.id)
        {
            if existing.workspace_id == project.workspace_id
                && normalize_name(&existing.name) == normalize_name(&project.name)
            {
                return Err(format!(
                    "Project '{}' duplicates existing project '{}' in workspace '{}'",
                    project.name, existing.id, project.workspace_id
                ));
            }
            if let (Some(left), Some(right)) = (
                existing.local_root.as_deref(),
                project.local_root.as_deref(),
            ) && normalize_path(left) == normalize_path(right)
            {
                return Err(format!(
                    "Project root '{}' is already registered to '{}'",
                    right, existing.id
                ));
            }
        }
        Ok(())
    }

    fn bump(&mut self, now_unix_ms: u64) {
        self.revision = self.revision.saturating_add(1);
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
    }
}

fn normalize_name(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn normalize_path(value: &str) -> String {
    value.trim_end_matches('/').to_string()
}

fn project_directory_name(name: &str) -> String {
    let slug = name
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    slug.split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn validate_absolute_path(label: &str, value: &str) -> Result<(), String> {
    validate_nonempty_bounded(label, value, 4_096)?;
    if !Path::new(value).is_absolute() {
        return Err(format!("{label} must be absolute"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(id: &str, name: &str, root: &str) -> WorkspaceDefinition {
        WorkspaceDefinition {
            id: WorkspaceId::new(id).unwrap(),
            name: name.into(),
            description: format!("{name} workspace"),
            supported_project_types: vec![ProjectType::Application],
            root_paths: vec![root.into()],
            capability_prefixes: vec![format!("{}.", name.to_lowercase())],
        }
    }

    fn project(id: &str, workspace_id: &str, name: &str, root: &str) -> ProjectDefinition {
        ProjectDefinition {
            id: ProjectId::new(id).unwrap(),
            workspace_id: WorkspaceId::new(workspace_id).unwrap(),
            name: name.into(),
            project_type: ProjectType::Application,
            status: ProjectStatus::Active,
            local_root: Some(root.into()),
            repository: RepositoryBinding::LocalGit,
            capability_ids: BTreeSet::new(),
            metadata: BTreeMap::new(),
            created_at_unix_ms: 1,
            updated_at_unix_ms: 1,
        }
    }

    #[test]
    fn project_registry_rejects_duplicate_identity_and_root() {
        let mut registry = WorkspaceRegistry::default();
        registry
            .register_workspace(
                workspace("workspace.meridian", "Meridian", "/work/Meridian"),
                1,
            )
            .unwrap();
        registry
            .register_project(
                project(
                    "project.meridian",
                    "workspace.meridian",
                    "MyMeridian",
                    "/work/Meridian/app",
                ),
                2,
            )
            .unwrap();
        let duplicate = project(
            "project.other",
            "workspace.meridian",
            "  mymeridian ",
            "/work/Meridian/other",
        );
        assert!(
            registry
                .register_project(duplicate, 3)
                .unwrap_err()
                .contains("duplicates")
        );
        let duplicate_root = project(
            "project.other",
            "workspace.meridian",
            "Other",
            "/work/Meridian/app/",
        );
        assert!(
            registry
                .register_project(duplicate_root, 3)
                .unwrap_err()
                .contains("already registered")
        );
    }

    #[test]
    fn project_resolution_prefers_explicit_then_deepest_working_directory_then_active() {
        let mut registry = WorkspaceRegistry::default();
        registry
            .register_workspace(workspace("workspace.eevee", "Eevee", "/work/Eevee"), 1)
            .unwrap();
        let root = project("project.eevee", "workspace.eevee", "Eevee", "/work/Eevee");
        let nested = project(
            "project.rankforge",
            "workspace.eevee",
            "RankForge",
            "/work/Eevee/apps/rankforge",
        );
        registry.register_project(root, 2).unwrap();
        registry.register_project(nested, 3).unwrap();
        registry
            .set_active_project(Some(ProjectId::new("project.eevee").unwrap()), 4)
            .unwrap();

        let resolved = registry
            .resolve_project(&ProjectQuery {
                current_working_directory: Some("/work/Eevee/apps/rankforge/rf".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(resolved.project.id.as_str(), "project.rankforge");
        assert_eq!(resolved.reason, "working_directory");

        let explicit = registry
            .resolve_project(&ProjectQuery {
                explicit_id: Some(ProjectId::new("project.eevee").unwrap()),
                current_working_directory: Some("/work/Eevee/apps/rankforge/rf".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(explicit.project.id.as_str(), "project.eevee");
        assert_eq!(explicit.reason, "explicit_project_id");
    }

    #[test]
    fn project_creation_infers_type_checks_duplicates_and_never_invents_a_remote() {
        let mut registry = WorkspaceRegistry::default();
        let mut workspace = workspace("workspace.eevee", "Eevee", "/work/Eevee");
        workspace.supported_project_types = vec![ProjectType::Application, ProjectType::Research];
        registry.register_workspace(workspace, 1).unwrap();
        let plan = registry
            .plan_project_creation(
                ProjectCreationRequest {
                    id: ProjectId::new("project.research").unwrap(),
                    workspace_id: WorkspaceId::new("workspace.eevee").unwrap(),
                    name: "Market Investigation".into(),
                    objective: "Research why the market changed".into(),
                    project_type: None,
                    local_root: None,
                    repository: None,
                    capability_ids: BTreeSet::new(),
                    metadata: BTreeMap::new(),
                },
                2,
            )
            .unwrap();
        assert_eq!(plan.project.project_type, ProjectType::Research);
        assert_eq!(
            plan.project.local_root.as_deref(),
            Some("/work/Eevee/Market-Investigation")
        );
        assert_eq!(plan.project.repository, RepositoryBinding::None);
        assert!(!plan.remote_creation_explicitly_requested);
        registry.register_project(plan.project, 2).unwrap();
        let duplicate = registry.plan_project_creation(
            ProjectCreationRequest {
                id: ProjectId::new("project.other").unwrap(),
                workspace_id: WorkspaceId::new("workspace.eevee").unwrap(),
                name: " market investigation ".into(),
                objective: "Research it".into(),
                project_type: None,
                local_root: Some("/work/Eevee/Other".into()),
                repository: None,
                capability_ids: BTreeSet::new(),
                metadata: BTreeMap::new(),
            },
            3,
        );
        assert!(duplicate.unwrap_err().contains("duplicates"));
    }
}
