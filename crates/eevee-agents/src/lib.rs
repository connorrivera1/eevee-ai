//! Provider-neutral worker execution for Eevee.
//!
//! This crate owns process isolation and the worker-runtime boundary. It does
//! not select inference providers, models, credentials, or mutate Hermes
//! profiles. Hermes remains responsible for those choices through its native
//! configuration and profile aliases.

pub mod claude;
pub mod codex;
mod hermes;
mod result;
pub mod routed;
mod runtime;

pub use codex::{CodexAgent, CodexAgentRuntime};
pub use hermes::{DetachedAgentProcess, HermesAgentRuntime, HermesRuntimeConfig};
pub use routed::{Backend as RoutedBackend, RoutedAgentRuntime};
pub use runtime::{
    AgentRuntime, AgentRuntimeAvailability, AgentRuntimeError, DeepCapabilityBackend,
    DeepCapabilityStatus,
};
