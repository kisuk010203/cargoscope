//! Graph metrics: structural entropy, coupling, cohesion, health scoring,
//! and refactoring suggestions.

mod entropy;

pub mod ahs;
pub mod cycle;
pub mod graph;
pub mod module;
pub mod suggestions;

// Re-export public API for backwards compatibility.
pub use ahs::{AhsWeights, compute_ahs};
pub use cycle::{CycleMetrics, compute_cycle_metrics};
pub use graph::{FanEntry, GraphMetrics, compute_metrics};
pub use module::{ModuleMetrics, compute_module_metrics};
pub use suggestions::{Severity, Suggestion, generate_suggestions};
