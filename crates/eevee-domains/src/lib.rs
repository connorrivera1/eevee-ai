mod architecture;
mod health;
mod marketing;
mod memory;
mod meridian;
mod proactivity;
mod rankforge;
mod remote;
mod research;
mod resources;
mod screen;
mod surface;
mod thoughts;

pub use architecture::*;
pub use health::*;
pub use marketing::*;
pub use memory::*;
pub use meridian::*;
pub use proactivity::*;
pub use rankforge::*;
pub use remote::*;
pub use research::*;
pub use resources::*;
pub use screen::*;
pub use surface::*;
pub use thoughts::*;

pub use eevee_skills;
use serde::{Deserialize, Serialize};

pub const DOMAIN_STATE_SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DomainState {
    pub schema_version: u16,
    pub architecture: ArchitectureWorkspace,
    #[serde(default)]
    pub health: HealthWorkspace,
    #[serde(default)]
    pub research: ResearchWorkspace,
    #[serde(default)]
    pub meridian: MeridianWorkspace,
    #[serde(default)]
    pub rankforge: RankForgeWorkspace,
    #[serde(default)]
    pub marketing: MarketingWorkspace,
    #[serde(default)]
    pub memory: MemoryRepository,
    #[serde(default)]
    pub obsidian: ObsidianIndex,
    #[serde(default)]
    pub proactivity: ProactivityState,
    #[serde(default)]
    pub resources: ResourceManagerState,
    #[serde(default)]
    pub controls: ControlPlaneState,
    #[serde(default)]
    pub remote: RemotePresenceState,
    #[serde(default)]
    pub screen: ScreenWorldState,
    #[serde(default)]
    pub thoughts: ThoughtRepository,
    #[serde(default)]
    pub skills: eevee_skills::SkillRegistry,
    pub surfaces: SurfaceRegistryState,
    pub updated_at_unix_ms: u64,
}

impl Default for DomainState {
    fn default() -> Self {
        Self {
            schema_version: DOMAIN_STATE_SCHEMA_VERSION,
            architecture: ArchitectureWorkspace::default(),
            health: HealthWorkspace::default(),
            research: ResearchWorkspace::default(),
            meridian: MeridianWorkspace::default(),
            rankforge: RankForgeWorkspace::default(),
            marketing: MarketingWorkspace::default(),
            memory: MemoryRepository::default(),
            obsidian: ObsidianIndex::default(),
            proactivity: ProactivityState::default(),
            resources: ResourceManagerState::default(),
            controls: ControlPlaneState::default(),
            remote: RemotePresenceState::default(),
            screen: ScreenWorldState::default(),
            thoughts: ThoughtRepository::default(),
            skills: eevee_skills::SkillRegistry::default(),
            surfaces: SurfaceRegistryState::default(),
            updated_at_unix_ms: 0,
        }
    }
}

impl DomainState {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != DOMAIN_STATE_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported domain-state schema version {}",
                self.schema_version
            ));
        }
        self.architecture.validate()?;
        self.health.validate()?;
        self.research.validate()?;
        self.meridian.validate()?;
        self.rankforge.validate()?;
        self.marketing.validate()?;
        self.memory.validate()?;
        self.obsidian.validate()?;
        self.proactivity.validate()?;
        self.resources.validate()?;
        self.controls.validate()?;
        self.remote.validate()?;
        self.screen.validate()?;
        self.thoughts.validate()?;
        self.skills.validate()?;
        self.surfaces.validate()
    }

    pub fn refresh_updated_at(&mut self) {
        self.updated_at_unix_ms = self
            .updated_at_unix_ms
            .max(self.architecture.updated_at_unix_ms())
            .max(self.health.updated_at_unix_ms)
            .max(self.research.updated_at_unix_ms)
            .max(self.meridian.updated_at_unix_ms)
            .max(self.rankforge.updated_at_unix_ms)
            .max(self.marketing.updated_at_unix_ms)
            .max(self.memory.updated_at_unix_ms)
            .max(self.obsidian.updated_at_unix_ms)
            .max(self.proactivity.updated_at_unix_ms)
            .max(self.resources.updated_at_unix_ms)
            .max(self.controls.updated_at_unix_ms)
            .max(self.remote.updated_at_unix_ms)
            .max(self.screen.updated_at_unix_ms)
            .max(self.thoughts.updated_at_unix_ms)
            .max(self.skills.updated_at_unix_ms)
            .max(self.surfaces.updated_at_unix_ms());
    }

    pub fn to_durable_json(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string(self).map_err(|error| error.to_string())
    }

    pub fn from_durable_json(value: &str) -> Result<Self, String> {
        let state: Self = serde_json::from_str(value).map_err(|error| error.to_string())?;
        state.validate()?;
        Ok(state)
    }
}
