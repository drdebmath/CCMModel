//! Pure simulation primitives shared by native experiments and browser WASM.
//!
//! This crate deliberately has no filesystem, browser, serialization, or CLI
//! dependencies. Algorithm implementations consume these types rather than
//! defining a second platform-specific model.

mod agents;
mod config;
mod faults;
mod graph;
mod ids;
mod metrics;
mod model;
mod output;
mod rng;
mod scheduler;
mod termination;

pub use agents::{AgentState, AgentStatus, AgentStore, AgentStoreError, OccupancyIndex};
pub use config::{
    Algorithm, ExperimentConfig, GraphModel, PortAssignment, SchedulerModel, StartingModel,
};
pub use faults::{FaultModel, FaultReport};
pub use graph::{
    EdgeDirection, EdgeDynamics, GraphError, NodePorts, PortEdge, PortGraph, Snapshot,
};
pub use ids::{
    visible_agent_id, visible_node_id, AgentId, AgentIdModel, NodeId, NodeIdModel, PortId,
};
pub use metrics::{ComplexityMetrics, LogicalMemory, Metrics, NoMetrics, RoundKind};
pub use model::{
    CommunicationModel, ModelAssumptions, NodeMemoryModel, WhiteboardError, Whiteboards,
};
pub use output::{AgentOutput, MisColour};
pub use rng::{agent_rng_streams, AgentRng, DeterministicRng};
pub use scheduler::{apply_move_intents, MoveIntent, SchedulerError};
pub use termination::{InvalidConfiguration, InvariantViolation, Termination};
