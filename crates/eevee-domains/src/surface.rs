use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SurfaceActionKind {
    Show,
    Update,
    Focus,
    Select,
    Annotate,
    Compare,
    Highlight,
    GetState,
    HandleUserEvent,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceDefinition {
    pub id: String,
    pub title: String,
    pub capability_ids: BTreeSet<String>,
    pub supported_actions: BTreeSet<SurfaceActionKind>,
    pub state_schema_version: u16,
}

impl SurfaceDefinition {
    pub fn validate(&self) -> Result<(), String> {
        validate_id("Surface id", &self.id)?;
        if self.title.trim().is_empty() || self.title.len() > 160 {
            return Err("Surface title must be 1-160 characters".into());
        }
        if self.capability_ids.is_empty() || self.supported_actions.is_empty() {
            return Err("Surface requires capabilities and supported actions".into());
        }
        if self.state_schema_version == 0 {
            return Err("Surface state schema version must be positive".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceInstanceState {
    pub surface_id: String,
    pub visible: bool,
    pub focused: bool,
    #[serde(default)]
    pub selected_object_ids: BTreeSet<String>,
    #[serde(default)]
    pub highlighted_object_ids: BTreeSet<String>,
    pub payload: Value,
    pub revision: u64,
    pub updated_at_unix_ms: u64,
}

impl SurfaceInstanceState {
    fn validate(&self) -> Result<(), String> {
        validate_id("Surface state id", &self.surface_id)?;
        if !self.payload.is_object() {
            return Err("Surface payload must be an object".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceCommand {
    pub command_id: String,
    pub surface_id: String,
    pub action: SurfaceActionKind,
    #[serde(default)]
    pub object_ids: Vec<String>,
    #[serde(default)]
    pub payload: Value,
    pub issued_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceContextEvent {
    pub command_id: String,
    pub surface_id: String,
    pub action: SurfaceActionKind,
    pub selected_object_ids: Vec<String>,
    pub state_revision: u64,
    pub occurred_at_unix_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceRegistryState {
    definitions: BTreeMap<String, SurfaceDefinition>,
    instances: BTreeMap<String, SurfaceInstanceState>,
    #[serde(default)]
    events: Vec<SurfaceContextEvent>,
    updated_at_unix_ms: u64,
}

impl SurfaceRegistryState {
    pub fn register(
        &mut self,
        definition: SurfaceDefinition,
        initial_payload: Value,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        definition.validate()?;
        if !initial_payload.is_object() {
            return Err("Initial surface payload must be an object".into());
        }
        if self.definitions.contains_key(&definition.id) {
            return Err(format!("Surface '{}' is already registered", definition.id));
        }
        let id = definition.id.clone();
        self.definitions.insert(id.clone(), definition);
        self.instances.insert(
            id.clone(),
            SurfaceInstanceState {
                surface_id: id,
                visible: false,
                focused: false,
                selected_object_ids: BTreeSet::new(),
                highlighted_object_ids: BTreeSet::new(),
                payload: initial_payload,
                revision: 0,
                updated_at_unix_ms: now_unix_ms,
            },
        );
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn definition(&self, id: &str) -> Option<&SurfaceDefinition> {
        self.definitions.get(id)
    }

    pub fn state(&self, id: &str) -> Option<&SurfaceInstanceState> {
        self.instances.get(id)
    }

    pub fn states(&self) -> impl Iterator<Item = &SurfaceInstanceState> {
        self.instances.values()
    }

    pub fn handle(&mut self, command: SurfaceCommand) -> Result<SurfaceContextEvent, String> {
        validate_id("Surface command id", &command.command_id)?;
        let definition = self
            .definitions
            .get(&command.surface_id)
            .ok_or_else(|| format!("Unknown surface '{}'", command.surface_id))?;
        if !definition.supported_actions.contains(&command.action) {
            return Err(format!(
                "Surface '{}' does not support {:?}",
                command.surface_id, command.action
            ));
        }
        for object_id in &command.object_ids {
            validate_id("Surface object id", object_id)?;
        }
        if command.action == SurfaceActionKind::Focus {
            for other in self.instances.values_mut() {
                other.focused = false;
            }
        }
        let state = self
            .instances
            .get_mut(&command.surface_id)
            .expect("registered surface has state");
        match command.action {
            SurfaceActionKind::Show => state.visible = true,
            SurfaceActionKind::Focus => {
                state.visible = true;
                state.focused = true;
            }
            SurfaceActionKind::Select | SurfaceActionKind::HandleUserEvent => {
                state.selected_object_ids = command.object_ids.iter().cloned().collect();
            }
            SurfaceActionKind::Highlight => {
                state.highlighted_object_ids = command.object_ids.iter().cloned().collect();
            }
            SurfaceActionKind::Update
            | SurfaceActionKind::Annotate
            | SurfaceActionKind::Compare => {
                if !command.payload.is_object() {
                    return Err("Surface mutation payload must be an object".into());
                }
                state.payload = command.payload;
            }
            SurfaceActionKind::GetState => {}
        }
        state.revision = state.revision.saturating_add(1);
        state.updated_at_unix_ms = command.issued_at_unix_ms;
        let event = SurfaceContextEvent {
            command_id: command.command_id,
            surface_id: command.surface_id,
            action: command.action,
            selected_object_ids: state.selected_object_ids.iter().cloned().collect(),
            state_revision: state.revision,
            occurred_at_unix_ms: command.issued_at_unix_ms,
        };
        self.events.push(event.clone());
        if self.events.len() > 2_048 {
            self.events.drain(..self.events.len() - 2_048);
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(command.issued_at_unix_ms);
        Ok(event)
    }

    pub fn updated_at_unix_ms(&self) -> u64 {
        self.updated_at_unix_ms
    }

    pub fn validate(&self) -> Result<(), String> {
        for (id, definition) in &self.definitions {
            if id != &definition.id {
                return Err("Surface registry key does not match definition".into());
            }
            definition.validate()?;
            let state = self
                .instances
                .get(id)
                .ok_or_else(|| format!("Surface '{id}' has no state"))?;
            state.validate()?;
        }
        if self
            .instances
            .keys()
            .any(|id| !self.definitions.contains_key(id))
        {
            return Err("Surface state exists without a definition".into());
        }
        Ok(())
    }
}

fn validate_id(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err(format!("{label} must be a 1-160 character identifier"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_ui_state_becomes_durable_core_context() {
        let mut registry = SurfaceRegistryState::default();
        registry
            .register(
                SurfaceDefinition {
                    id: "surface.architecture".into(),
                    title: "Architecture".into(),
                    capability_ids: BTreeSet::from(["architecture.show".into()]),
                    supported_actions: BTreeSet::from([
                        SurfaceActionKind::Show,
                        SurfaceActionKind::Select,
                        SurfaceActionKind::GetState,
                    ]),
                    state_schema_version: 1,
                },
                serde_json::json!({"graph_id": "graph-1"}),
                1,
            )
            .unwrap();
        let event = registry
            .handle(SurfaceCommand {
                command_id: "command-1".into(),
                surface_id: "surface.architecture".into(),
                action: SurfaceActionKind::Select,
                object_ids: vec!["node-core".into()],
                payload: serde_json::json!({}),
                issued_at_unix_ms: 2,
            })
            .unwrap();
        assert_eq!(event.selected_object_ids, ["node-core"]);
        assert_eq!(registry.state("surface.architecture").unwrap().revision, 1);
        registry.validate().unwrap();
    }

    #[test]
    fn focus_tracks_the_one_surface_the_owner_is_actually_using() {
        let mut registry = SurfaceRegistryState::default();
        for id in ["surface.project", "surface.code_diff"] {
            registry
                .register(
                    SurfaceDefinition {
                        id: id.into(),
                        title: id.into(),
                        capability_ids: BTreeSet::from(["surface.show".into()]),
                        supported_actions: BTreeSet::from([SurfaceActionKind::Focus]),
                        state_schema_version: 1,
                    },
                    serde_json::json!({}),
                    1,
                )
                .unwrap();
        }
        for (index, id) in ["surface.project", "surface.code_diff"]
            .into_iter()
            .enumerate()
        {
            registry
                .handle(SurfaceCommand {
                    command_id: format!("focus-{index}"),
                    surface_id: id.into(),
                    action: SurfaceActionKind::Focus,
                    object_ids: Vec::new(),
                    payload: serde_json::json!({}),
                    issued_at_unix_ms: index as u64 + 2,
                })
                .unwrap();
        }
        assert!(!registry.state("surface.project").unwrap().focused);
        assert!(registry.state("surface.code_diff").unwrap().focused);
    }
}
