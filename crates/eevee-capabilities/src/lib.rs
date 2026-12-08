//! Dynamic capability, intent, workspace, authorization, and failure contracts.
//!
//! This crate is deliberately pure data plus deterministic registries. It has
//! no model, async, filesystem, network, database, or UI dependency. EEVEE Core
//! owns these values; providers receive only the narrowed definitions selected
//! for the current context.

mod authorization;
mod capability;
mod demand;
mod execution;
mod failure;
mod state;
mod types;
mod verification;
mod workspace;

pub use authorization::*;
pub use capability::*;
pub use demand::*;
pub use execution::*;
pub use failure::*;
pub use state::*;
pub use types::*;
pub use verification::*;
pub use workspace::*;

pub const CORE_REGISTRY_SCHEMA_VERSION: u16 = 2;
