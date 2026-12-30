//! Typed browser adapter for the shared CCM simulation implementations.
//!
//! The adapter accepts dense typed graph/placement buffers, invokes the same
//! native algorithm functions, and exposes final state plus a compact binary
//! render stream.  It does not contain algorithm transitions or browser UI
//! code.  Binary stream records are observer data, never a second simulation.
//!
//! Render stream wire format is little-endian and versioned: an eight-byte
//! header is `[version=1, kind, flags, reserved, record_count:u32]`.
//! `kind=2` contains semantic trace events/checkpoints. `flags & 1` means bounded retention sampled or
//! evicted records. Each record begins with a one-byte record kind followed by
//! fixed-width dense IDs; group records carry an explicit agent count.

use ccm_algorithms::drop_and_freeze::{DropStatus, SharedRecorder, SimulationState as DropState};
use ccm_core::{
    AgentOutput, AgentStatus, ComplexityMetrics, MisColour, NodeId, PortEdge, PortGraph,
    Termination,
};
use ccm_trace::{
    BoundedTrace, Checkpoint, FullTrace, NoTrace, Phase, SimulationEvent, Trace, TraceBudget,
};
use std::fmt;
use wasm_bindgen::prelude::*;

mod walk;
pub use walk::{WalkOutput, WalkSimulation};

/// Algorithm selector shared by native and browser callers.
#[wasm_bindgen]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlgorithmSelector {
    HelpByScouts = 0,
    DropAndFreeze = 1,
    P1Tree = 2,
    RootedDisp = 3,
    /// `RootedAsync` under the synchronous scheduler: one cycle per agent per
    /// round.
    RootedAsync = 4,
    /// `RootedAsync` under the paper's asynchronous schedule, seeded by
    /// [`WasmSimulation::set_schedule_seed`]. Time is counted in epochs.
    RootedAsyncRandom = 5,
    /// `GeneralDisp`: agents may start on any nodes.
    GeneralDisp = 6,
    /// Leader election by agents: one agent per node, dispersed, or all on
    /// one node and dispersed by `RootedDisp` first.
    LeaderElection = 7,
    /// Rendezvous of two labelled agents in a tree, with the labels set by
    /// [`WasmSimulation::set_labels`].
    Rendezvous = 8,
    /// Maximal independent set by agents, from a rooted start with one agent
    /// per node.
    Mis = 9,
    /// BFS tree by agents from a known root, ID 1: one agent per node,
    /// dispersed.
    BfsTree = 10,
    /// Leader election, then the BFS tree from the elected leader.
    LeaderElectionBfs = 11,
    /// Maximal independent set by agents, from any start with one agent per
    /// node.
    MisGeneral = 12,
}

/// Trace policy. `Bounded` uses the supplied record and sampling limits.
#[wasm_bindgen]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TraceMode {
    Off = 0,
    Full = 1,
    Bounded = 2,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum AdapterError {
    Input(String),
    Graph(String),
    Help(String),
    Drop(String),
    P1Tree(String),
    RootedAsync(String),
    RootedDisp(String),
    GeneralDisp(String),
    LeaderElection(String),
    Rendezvous(String),
    Mis(String),
    MisGeneral(String),
    BfsTree(String),
    Trace(String),
}

impl fmt::Display for AdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(message)
            | Self::Graph(message)
            | Self::Help(message)
            | Self::Drop(message)
            | Self::P1Tree(message)
            | Self::RootedAsync(message)
            | Self::RootedDisp(message)
            | Self::GeneralDisp(message)
            | Self::LeaderElection(message)
            | Self::Rendezvous(message)
            | Self::Mis(message)
            | Self::MisGeneral(message)
            | Self::BfsTree(message)
            | Self::Trace(message) => f.write_str(message),
        }
    }
}

/// An opaque simulation instance.  The graph and initial placement are
/// immutable after construction; cancellation and trace policy are explicit.
#[wasm_bindgen]
pub struct WasmSimulation {
    graph: PortGraph,
    starts: Vec<NodeId>,
    algorithm: AlgorithmSelector,
    trace_mode: TraceMode,
    round_limit: u64,
    max_trace_records: usize,
    sample_every: u64,
    cancelled: bool,
    /// Seeds the random order of [`AlgorithmSelector::RootedAsyncRandom`].
    schedule_seed: u64,
    /// Agent labels for [`AlgorithmSelector::Rendezvous`]; empty means 1, 2.
    labels: Vec<u32>,
}

#[wasm_bindgen]
impl WasmSimulation {
    /// Creates a canonical-port graph from `[source, destination, ...]` edge
    /// pairs and dense start-node IDs.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(constructor)]
    pub fn new(
        node_count: u32,
        edges: &[u32],
        starts: &[u32],
        algorithm: AlgorithmSelector,
        trace_mode: TraceMode,
        round_limit: u64,
        max_trace_records: u32,
        sample_every: u32,
    ) -> Result<WasmSimulation, JsValue> {
        let graph = graph_from_edges(node_count as usize, edges).map_err(to_js)?;
        let starts = starts.iter().copied().map(NodeId).collect();
        Self::from_parts(
            graph,
            starts,
            algorithm,
            trace_mode,
            round_limit,
            max_trace_records,
            sample_every,
        )
        .map_err(to_js)
    }

    /// Creates a graph from CSR-like local port tables. `offsets` has
    /// `node_count + 1` entries; neighbors and reciprocal ports have one entry
    /// per local port. This preserves independently assigned local labels.
    #[allow(clippy::too_many_arguments)]
    pub fn from_port_tables(
        node_count: u32,
        offsets: &[u32],
        neighbors: &[u32],
        remote_ports: &[u16],
        starts: &[u32],
        algorithm: AlgorithmSelector,
        trace_mode: TraceMode,
        round_limit: u64,
        max_trace_records: u32,
        sample_every: u32,
    ) -> Result<WasmSimulation, JsValue> {
        let graph = graph_from_port_tables(node_count as usize, offsets, neighbors, remote_ports)
            .map_err(to_js)?;
        let starts = starts.iter().copied().map(NodeId).collect();
        Self::from_parts(
            graph,
            starts,
            algorithm,
            trace_mode,
            round_limit,
            max_trace_records,
            sample_every,
        )
        .map_err(to_js)
    }

    /// Runs once and returns compact typed final state plus binary render data.
    pub fn run(&mut self) -> Result<SimulationOutput, JsValue> {
        self.run_internal().map_err(to_js)
    }

    /// Requests cancellation before the next run. The current algorithm APIs
    /// are synchronous, so an in-flight call cannot be interrupted safely;
    /// callers should run in a Web Worker and cancel between calls.
    pub fn cancel(&mut self) {
        self.cancelled = true;
    }

    /// Seeds the random activation order used by
    /// [`AlgorithmSelector::RootedAsyncRandom`]; other algorithms ignore it.
    pub fn set_schedule_seed(&mut self, seed: u64) {
        self.schedule_seed = seed;
    }

    /// Sets the agents' labels for [`AlgorithmSelector::Rendezvous`]; other
    /// algorithms ignore them.
    pub fn set_labels(&mut self, labels: &[u32]) {
        self.labels = labels.to_vec();
    }

    pub fn clear_cancelled(&mut self) {
        self.cancelled = false;
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    #[must_use]
    pub fn algorithm(&self) -> AlgorithmSelector {
        self.algorithm
    }

    #[must_use]
    pub fn trace_mode(&self) -> TraceMode {
        self.trace_mode
    }

    #[must_use]
    pub fn node_count(&self) -> u32 {
        self.graph.node_count() as u32
    }

    #[must_use]
    pub fn agent_count(&self) -> u32 {
        self.starts.len() as u32
    }

    fn from_parts(
        graph: PortGraph,
        starts: Vec<NodeId>,
        algorithm: AlgorithmSelector,
        trace_mode: TraceMode,
        round_limit: u64,
        max_trace_records: u32,
        sample_every: u32,
    ) -> Result<Self, AdapterError> {
        if starts.iter().any(|node| node.index() >= graph.node_count()) {
            return Err(AdapterError::Input(
                "start node is outside graph".to_owned(),
            ));
        }
        if starts.len() > graph.node_count() {
            return Err(AdapterError::Input(
                "agent count cannot exceed graph node count".to_owned(),
            ));
        }
        if sample_every == 0 {
            return Err(AdapterError::Input(
                "sample_every must be nonzero".to_owned(),
            ));
        }
        Ok(Self {
            graph,
            starts,
            algorithm,
            trace_mode,
            round_limit,
            max_trace_records: max_trace_records as usize,
            sample_every: sample_every as u64,
            cancelled: false,
            schedule_seed: 0,
            labels: Vec::new(),
        })
    }

    fn run_internal(&mut self) -> Result<SimulationOutput, AdapterError> {
        if self.cancelled {
            return Ok(initial_output(
                self.algorithm,
                &self.starts,
                Termination::Cancelled,
            ));
        }
        if self.round_limit == 0 {
            return Ok(initial_output(
                self.algorithm,
                &self.starts,
                Termination::RoundLimitReached { limit: 0 },
            ));
        }
        match self.algorithm {
            AlgorithmSelector::DropAndFreeze => self.run_drop(),
            AlgorithmSelector::HelpByScouts => self.run_help(),
            AlgorithmSelector::P1Tree => self.run_p1tree(),
            AlgorithmSelector::RootedDisp => self.run_rooted_disp(),
            AlgorithmSelector::GeneralDisp => self.run_general_disp(),
            AlgorithmSelector::LeaderElection => self.run_leader_election(),
            AlgorithmSelector::Rendezvous => self.run_rendezvous(),
            AlgorithmSelector::Mis => self.run_mis(),
            AlgorithmSelector::MisGeneral => self.run_mis_general(),
            AlgorithmSelector::BfsTree => {
                self.run_bfs_tree(ccm_algorithms::bfs_tree::RootChoice::Known)
            }
            AlgorithmSelector::LeaderElectionBfs => {
                self.run_bfs_tree(ccm_algorithms::bfs_tree::RootChoice::Elected)
            }
            AlgorithmSelector::RootedAsync | AlgorithmSelector::RootedAsyncRandom => {
                self.run_rooted_async()
            }
        }
    }

    fn run_rooted_async(&self) -> Result<SimulationOutput, AdapterError> {
        use ccm_algorithms::rooted_async::{simulate, Schedule};
        // The page's asynchronous schedule is the paper's ASYNC in full: a
        // random order in which each cycle's look and write are separate
        // steps, so other agents act in between.
        let schedule = if self.algorithm == AlgorithmSelector::RootedAsyncRandom {
            Schedule::Interleaved {
                seed: self.schedule_seed,
            }
        } else {
            Schedule::Synchronous
        };
        let error = |e: ccm_algorithms::rooted_async::RootedAsyncError| {
            AdapterError::RootedAsync(e.to_string())
        };
        let (graph, starts, limit) = (&self.graph, &self.starts, self.round_limit);
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) = simulate(
                    graph,
                    starts,
                    schedule,
                    limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(error)?;
                Ok(output_from_rooted_async(
                    self.algorithm,
                    result,
                    metrics,
                    None,
                ))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) = simulate(
                    graph,
                    starts,
                    schedule,
                    limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .map_err(error)?;
                let trace = encode_trace(&recorder.into_trace(), false);
                Ok(output_from_rooted_async(
                    self.algorithm,
                    result,
                    metrics,
                    Some(trace),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|e| AdapterError::Trace(e.to_string()))?;
                let (result, metrics, recorder) = simulate(
                    graph,
                    starts,
                    schedule,
                    limit,
                    ComplexityMetrics::default(),
                    recorder,
                )
                .map_err(error)?;
                let truncated = trace_was_truncated(&recorder);
                let trace = encode_trace(&recorder.into_trace(), truncated);
                Ok(output_from_rooted_async(
                    self.algorithm,
                    result,
                    metrics,
                    Some(trace),
                ))
            }
        }
    }

    fn run_drop(&self) -> Result<SimulationOutput, AdapterError> {
        match self.trace_mode {
            TraceMode::Off => {
                let mut metrics = ComplexityMetrics::default();
                let run = ccm_algorithms::drop_and_freeze::simulate_with(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    &mut metrics,
                    SharedRecorder::new(NoTrace),
                )
                .map_err(|error| AdapterError::Drop(error.to_string()))?;
                Ok(output_from_drop(
                    run.final_state,
                    run.termination,
                    metrics,
                    None,
                ))
            }
            TraceMode::Full => {
                let mut metrics = ComplexityMetrics::default();
                let run = ccm_algorithms::drop_and_freeze::simulate_with(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    &mut metrics,
                    SharedRecorder::new(FullTrace::new()),
                )
                .map_err(|error| AdapterError::Drop(error.to_string()))?;
                Ok(output_from_drop(
                    run.final_state,
                    run.termination,
                    metrics,
                    Some(encode_trace(&run.trace.into_trace(), false)),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|error| AdapterError::Trace(error.to_string()))?;
                let mut metrics = ComplexityMetrics::default();
                let run = ccm_algorithms::drop_and_freeze::simulate_with(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    &mut metrics,
                    SharedRecorder::new(recorder),
                )
                .map_err(|error| AdapterError::Drop(error.to_string()))?;
                let recorder = run.trace;
                let truncated = trace_was_truncated(&recorder);
                Ok(output_from_drop(
                    run.final_state,
                    run.termination,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), truncated)),
                ))
            }
        }
    }

    fn run_help(&self) -> Result<SimulationOutput, AdapterError> {
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) = ccm_algorithms::help_by_scouts::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(|error| AdapterError::Help(error.to_string()))?;
                Ok(output_from_help(result, metrics, None))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) = ccm_algorithms::help_by_scouts::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .map_err(|error| AdapterError::Help(error.to_string()))?;
                Ok(output_from_help(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), false)),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|error| AdapterError::Trace(error.to_string()))?;
                let (result, metrics, recorder) = ccm_algorithms::help_by_scouts::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    recorder,
                )
                .map_err(|error| AdapterError::Help(error.to_string()))?;
                let truncated = trace_was_truncated(&recorder);
                Ok(output_from_help(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), truncated)),
                ))
            }
        }
    }

    fn run_p1tree(&self) -> Result<SimulationOutput, AdapterError> {
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) = ccm_algorithms::p1tree::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(|error| AdapterError::P1Tree(error.to_string()))?;
                Ok(output_from_p1tree(result, metrics, None))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) = ccm_algorithms::p1tree::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .map_err(|error| AdapterError::P1Tree(error.to_string()))?;
                Ok(output_from_p1tree(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), false)),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|error| AdapterError::Trace(error.to_string()))?;
                let (result, metrics, recorder) = ccm_algorithms::p1tree::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    recorder,
                )
                .map_err(|error| AdapterError::P1Tree(error.to_string()))?;
                let truncated = trace_was_truncated(&recorder);
                Ok(output_from_p1tree(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), truncated)),
                ))
            }
        }
    }

    fn run_rooted_disp(&self) -> Result<SimulationOutput, AdapterError> {
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) = ccm_algorithms::rooted_disp::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(|error| AdapterError::RootedDisp(error.to_string()))?;
                Ok(output_from_rooted_disp(result, metrics, None))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) = ccm_algorithms::rooted_disp::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .map_err(|error| AdapterError::RootedDisp(error.to_string()))?;
                Ok(output_from_rooted_disp(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), false)),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|error| AdapterError::Trace(error.to_string()))?;
                let (result, metrics, recorder) = ccm_algorithms::rooted_disp::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    recorder,
                )
                .map_err(|error| AdapterError::RootedDisp(error.to_string()))?;
                let truncated = trace_was_truncated(&recorder);
                Ok(output_from_rooted_disp(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), truncated)),
                ))
            }
        }
    }

    fn run_general_disp(&self) -> Result<SimulationOutput, AdapterError> {
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) = ccm_algorithms::general_disp::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(|error| AdapterError::GeneralDisp(error.to_string()))?;
                Ok(output_from_general_disp(result, metrics, None))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) = ccm_algorithms::general_disp::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .map_err(|error| AdapterError::GeneralDisp(error.to_string()))?;
                Ok(output_from_general_disp(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), false)),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|error| AdapterError::Trace(error.to_string()))?;
                let (result, metrics, recorder) = ccm_algorithms::general_disp::simulate(
                    &self.graph,
                    &self.starts,
                    self.round_limit,
                    ComplexityMetrics::default(),
                    recorder,
                )
                .map_err(|error| AdapterError::GeneralDisp(error.to_string()))?;
                let truncated = trace_was_truncated(&recorder);
                Ok(output_from_general_disp(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), truncated)),
                ))
            }
        }
    }

    fn run_leader_election(&self) -> Result<SimulationOutput, AdapterError> {
        use ccm_algorithms::leader_election::simulate;
        let error = |e: ccm_algorithms::leader_election::ElectionError| {
            AdapterError::LeaderElection(e.to_string())
        };
        let (graph, starts, limit) = (&self.graph, &self.starts, self.round_limit);
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) =
                    simulate(graph, starts, limit, ComplexityMetrics::default(), NoTrace)
                        .map_err(error)?;
                Ok(output_from_leader_election(result, metrics, None))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) = simulate(
                    graph,
                    starts,
                    limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .map_err(error)?;
                Ok(output_from_leader_election(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), false)),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|error| AdapterError::Trace(error.to_string()))?;
                let (result, metrics, recorder) =
                    simulate(graph, starts, limit, ComplexityMetrics::default(), recorder)
                        .map_err(error)?;
                let truncated = trace_was_truncated(&recorder);
                Ok(output_from_leader_election(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), truncated)),
                ))
            }
        }
    }

    fn run_mis(&self) -> Result<SimulationOutput, AdapterError> {
        use ccm_algorithms::mis::{simulate, MisError};
        let error = |e: MisError| AdapterError::Mis(e.to_string());
        let (graph, starts, limit) = (&self.graph, &self.starts, self.round_limit);
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) =
                    simulate(graph, starts, limit, ComplexityMetrics::default(), NoTrace)
                        .map_err(error)?;
                Ok(output_from_mis(result, metrics, None))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) = simulate(
                    graph,
                    starts,
                    limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .map_err(error)?;
                Ok(output_from_mis(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), false)),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|error| AdapterError::Trace(error.to_string()))?;
                let (result, metrics, recorder) =
                    simulate(graph, starts, limit, ComplexityMetrics::default(), recorder)
                        .map_err(error)?;
                let truncated = trace_was_truncated(&recorder);
                Ok(output_from_mis(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), truncated)),
                ))
            }
        }
    }

    fn run_mis_general(&self) -> Result<SimulationOutput, AdapterError> {
        use ccm_algorithms::mis_general::{simulate, MisGeneralError};
        let error = |e: MisGeneralError| AdapterError::MisGeneral(e.to_string());
        let (graph, starts, limit) = (&self.graph, &self.starts, self.round_limit);
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) =
                    simulate(graph, starts, limit, ComplexityMetrics::default(), NoTrace)
                        .map_err(error)?;
                Ok(output_from_mis_general(result, metrics, None))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) = simulate(
                    graph,
                    starts,
                    limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .map_err(error)?;
                Ok(output_from_mis_general(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), false)),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|error| AdapterError::Trace(error.to_string()))?;
                let (result, metrics, recorder) =
                    simulate(graph, starts, limit, ComplexityMetrics::default(), recorder)
                        .map_err(error)?;
                let truncated = trace_was_truncated(&recorder);
                Ok(output_from_mis_general(
                    result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), truncated)),
                ))
            }
        }
    }

    fn run_bfs_tree(
        &self,
        root: ccm_algorithms::bfs_tree::RootChoice,
    ) -> Result<SimulationOutput, AdapterError> {
        use ccm_algorithms::bfs_tree::{simulate, BfsError};
        let error = |e: BfsError| AdapterError::BfsTree(e.to_string());
        let (graph, starts, limit) = (&self.graph, &self.starts, self.round_limit);
        let selector = self.algorithm;
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) = simulate(
                    graph,
                    starts,
                    root,
                    limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(error)?;
                Ok(output_from_bfs_tree(selector, &result, metrics, None))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) = simulate(
                    graph,
                    starts,
                    root,
                    limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .map_err(error)?;
                Ok(output_from_bfs_tree(
                    selector,
                    &result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), false)),
                ))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|error| AdapterError::Trace(error.to_string()))?;
                let (result, metrics, recorder) = simulate(
                    graph,
                    starts,
                    root,
                    limit,
                    ComplexityMetrics::default(),
                    recorder,
                )
                .map_err(error)?;
                let truncated = trace_was_truncated(&recorder);
                Ok(output_from_bfs_tree(
                    selector,
                    &result,
                    metrics,
                    Some(encode_trace(&recorder.into_trace(), truncated)),
                ))
            }
        }
    }

    fn run_rendezvous(&self) -> Result<SimulationOutput, AdapterError> {
        use ccm_algorithms::rendezvous::{default_labels, simulate, RendezvousError};
        let labels = if self.labels.is_empty() {
            default_labels(self.starts.len())
        } else {
            self.labels.clone()
        };
        let error = |e: RendezvousError| AdapterError::Rendezvous(e.to_string());
        let (graph, starts, limit) = (&self.graph, &self.starts, self.round_limit);
        let metrics = ComplexityMetrics::default();
        match self.trace_mode {
            TraceMode::Off => {
                let (result, metrics, _) =
                    simulate(graph, starts, &labels, limit, metrics, NoTrace).map_err(error)?;
                Ok(output_from_rendezvous(result, metrics, None))
            }
            TraceMode::Full => {
                let (result, metrics, recorder) =
                    simulate(graph, starts, &labels, limit, metrics, FullTrace::new())
                        .map_err(error)?;
                let trace = encode_trace(&recorder.into_trace(), false);
                Ok(output_from_rendezvous(result, metrics, Some(trace)))
            }
            TraceMode::Bounded => {
                let recorder = BoundedTrace::new(self.trace_budget())
                    .map_err(|e| AdapterError::Trace(e.to_string()))?;
                let (result, metrics, recorder) =
                    simulate(graph, starts, &labels, limit, metrics, recorder).map_err(error)?;
                let truncated = trace_was_truncated(&recorder);
                let trace = encode_trace(&recorder.into_trace(), truncated);
                Ok(output_from_rendezvous(result, metrics, Some(trace)))
            }
        }
    }

    fn trace_budget(&self) -> TraceBudget {
        let checkpoint_words = 1_usize
            .saturating_add(self.starts.len().saturating_mul(3))
            .saturating_add(self.graph.node_count());
        TraceBudget {
            max_event_count: self.max_trace_records,
            max_checkpoint_count: self.max_trace_records,
            max_event_words: self.max_trace_records.saturating_mul(64),
            max_checkpoint_words: self
                .max_trace_records
                .saturating_mul(checkpoint_words)
                .min(4_000_000),
            event_sample_every: self.sample_every,
            checkpoint_sample_every: self.sample_every,
        }
    }
}

/// Final typed state and compact render stream returned by one run.
#[wasm_bindgen]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimulationOutput {
    algorithm: AlgorithmSelector,
    termination_code: u8,
    positions: Vec<u32>,
    statuses: Vec<u8>,
    homes: Vec<i32>,
    rounds: u64,
    moves: u64,
    probes: u64,
    trace: RenderPayload,
    groups: Vec<u8>,
    outputs: Vec<i32>,
    /// Rendezvous only: where and when the agents met, the block length, the
    /// round limit and the most memory any agent used.
    rendezvous: Option<RendezvousSummary>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RendezvousSummary {
    meeting: Option<(u64, u32)>,
    block_len: u64,
    bound: u64,
    memory_bits: u64,
}

#[wasm_bindgen]
impl SimulationOutput {
    /// Each agent's output in dense agent order, for algorithms that compute
    /// one; empty for the dispersion algorithms or when the run stopped
    /// early. Leader election: the leader's agent ID, so an agent is the
    /// leader exactly when its entry is its own index. BFS tree: three entries
    /// per agent, its depth, the port at its home leading to its parent (-1 at
    /// the root) and its number of children.
    pub fn outputs(&self) -> js_sys::Int32Array {
        js_sys::Int32Array::from(self.outputs.as_slice())
    }

    /// `GeneralDisp` roles, groups, slots and merge events per frame, in the
    /// format of `encode_groups`; empty for other algorithms or without a trace.
    pub fn group_bytes(&self) -> js_sys::Uint8Array {
        js_sys::Uint8Array::from(self.groups.as_slice())
    }

    /// Dense agent-node positions as a JS Uint32Array.
    pub fn positions(&self) -> js_sys::Uint32Array {
        js_sys::Uint32Array::from(self.positions.as_slice())
    }

    /// Numeric status codes in dense agent order. Algorithms retain their
    /// native status conventions: settled=0, unsettled=1, waiting/scout=2.
    pub fn statuses(&self) -> js_sys::Uint8Array {
        js_sys::Uint8Array::from(self.statuses.as_slice())
    }

    /// Home node IDs, or -1 when an agent has no home.
    pub fn homes(&self) -> js_sys::Int32Array {
        js_sys::Int32Array::from(self.homes.as_slice())
    }

    /// Compact binary render records; this avoids one JS message per agent.
    pub fn render_bytes(&self) -> js_sys::Uint8Array {
        js_sys::Uint8Array::from(self.trace.bytes.as_slice())
    }

    #[must_use]
    pub fn algorithm(&self) -> AlgorithmSelector {
        self.algorithm
    }

    #[must_use]
    pub fn termination_code(&self) -> u8 {
        self.termination_code
    }

    #[must_use]
    pub fn rounds(&self) -> u64 {
        self.rounds
    }

    #[must_use]
    pub fn moves(&self) -> u64 {
        self.moves
    }

    #[must_use]
    pub fn probes(&self) -> u64 {
        self.probes
    }

    #[must_use]
    pub fn render_record_count(&self) -> u32 {
        self.trace.record_count
    }

    #[must_use]
    pub fn render_truncated(&self) -> bool {
        self.trace.truncated
    }

    #[must_use]
    pub fn render_byte_len(&self) -> u32 {
        self.trace.bytes.len() as u32
    }

    /// Rendezvous: the node the agents met on, or -1.
    #[must_use]
    pub fn meeting_node(&self) -> i32 {
        self.rendezvous
            .and_then(|summary| summary.meeting)
            .map_or(-1, |(_, node)| node as i32)
    }

    /// Rendezvous: the round they met in, or 0.
    #[must_use]
    pub fn meeting_round(&self) -> u64 {
        self.rendezvous
            .and_then(|summary| summary.meeting)
            .map_or(0, |(round, _)| round)
    }

    /// Rendezvous: rounds per block, `2(n - 1)`; 0 for other algorithms.
    #[must_use]
    pub fn block_len(&self) -> u64 {
        self.rendezvous.map_or(0, |summary| summary.block_len)
    }

    /// Rendezvous: the exact round limit of the task; 0 for other algorithms.
    #[must_use]
    pub fn round_bound(&self) -> u64 {
        self.rendezvous.map_or(0, |summary| summary.bound)
    }

    /// Rendezvous: the most memory any agent used, in bits; 0 otherwise.
    #[must_use]
    pub fn memory_bits(&self) -> u64 {
        self.rendezvous.map_or(0, |summary| summary.memory_bits)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RenderPayload {
    bytes: Vec<u8>,
    record_count: u32,
    truncated: bool,
}

fn graph_from_edges(node_count: usize, edges: &[u32]) -> Result<PortGraph, AdapterError> {
    if edges.len() % 2 != 0 {
        return Err(AdapterError::Input(
            "edges must contain source/destination pairs".to_owned(),
        ));
    }
    let pairs = edges
        .chunks_exact(2)
        .map(|pair| (NodeId(pair[0]), NodeId(pair[1])))
        .collect::<Vec<_>>();
    PortGraph::from_undirected_edges(node_count, &pairs)
        .map_err(|error| AdapterError::Graph(error.to_string()))
}

fn graph_from_port_tables(
    node_count: usize,
    offsets: &[u32],
    neighbors: &[u32],
    remote_ports: &[u16],
) -> Result<PortGraph, AdapterError> {
    if offsets.len() != node_count.saturating_add(1) {
        return Err(AdapterError::Input(
            "offsets must have node_count + 1 entries".to_owned(),
        ));
    }
    if neighbors.len() != remote_ports.len() {
        return Err(AdapterError::Input(
            "neighbors and remote_ports must have equal lengths".to_owned(),
        ));
    }
    let mut tables = Vec::with_capacity(node_count);
    for node in 0..node_count {
        let start = offsets[node] as usize;
        let end = offsets[node + 1] as usize;
        if start > end || end > neighbors.len() {
            return Err(AdapterError::Input("invalid CSR offsets".to_owned()));
        }
        tables.push(
            (start..end)
                .map(|index| PortEdge {
                    neighbor: NodeId(neighbors[index]),
                    remote_port: ccm_core::PortId(remote_ports[index]),
                })
                .collect(),
        );
    }
    PortGraph::from_port_tables(tables).map_err(|error| AdapterError::Graph(error.to_string()))
}

fn initial_output(
    algorithm: AlgorithmSelector,
    starts: &[NodeId],
    termination: Termination,
) -> SimulationOutput {
    SimulationOutput {
        algorithm,
        termination_code: termination_code(&termination),
        positions: starts.iter().map(|node| node.0).collect(),
        statuses: vec![1; starts.len()],
        homes: vec![-1; starts.len()],
        rounds: 0,
        moves: 0,
        probes: 0,
        trace: RenderPayload {
            bytes: Vec::new(),
            record_count: 0,
            truncated: false,
        },
        rendezvous: None,
        groups: Vec::new(),
        outputs: Vec::new(),
    }
}

fn output_from_drop(
    state: DropState,
    termination: Termination,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    SimulationOutput {
        algorithm: AlgorithmSelector::DropAndFreeze,
        termination_code: termination_code(&termination),
        positions: state.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: state
            .agents
            .iter()
            .map(|agent| drop_status(agent.status))
            .collect(),
        homes: vec![-1; state.agents.len()],
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        rendezvous: None,
        groups: Vec::new(),
        outputs: Vec::new(),
    }
}

fn output_from_help(
    result: ccm_algorithms::help_by_scouts::HelpResult,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    SimulationOutput {
        algorithm: AlgorithmSelector::HelpByScouts,
        termination_code: termination_code(&result.termination),
        positions: result.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: result
            .agents
            .iter()
            .map(|agent| match agent.status {
                ccm_algorithms::help_by_scouts::HelpStatus::Settled => 0,
                ccm_algorithms::help_by_scouts::HelpStatus::Unsettled => 1,
                ccm_algorithms::help_by_scouts::HelpStatus::SettledScout => 2,
            })
            .collect(),
        homes: result
            .agents
            .iter()
            .map(|agent| agent.home.map_or(-1, |node| node.0 as i32))
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        rendezvous: None,
        groups: Vec::new(),
        outputs: Vec::new(),
    }
}

fn output_from_p1tree(
    result: ccm_algorithms::p1tree::P1Result,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    SimulationOutput {
        algorithm: AlgorithmSelector::P1Tree,
        termination_code: termination_code(&result.termination),
        positions: result.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: result
            .agents
            .iter()
            .map(|agent| match agent.status {
                ccm_algorithms::p1tree::P1Status::Settled => 0,
                ccm_algorithms::p1tree::P1Status::Unsettled => 1,
                // The renderer's third status is "settled but away", which is
                // what a travelling scout is.
                ccm_algorithms::p1tree::P1Status::SettledScout => 2,
            })
            .collect(),
        homes: result
            .agents
            .iter()
            .map(|agent| agent.home.map_or(-1, |node| node.0 as i32))
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        rendezvous: None,
        groups: Vec::new(),
        outputs: Vec::new(),
    }
}

fn output_from_rooted_disp(
    result: ccm_algorithms::rooted_disp::RootedResult,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    SimulationOutput {
        algorithm: AlgorithmSelector::RootedDisp,
        termination_code: termination_code(&result.termination),
        positions: result.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: result
            .agents
            .iter()
            .map(|agent| match agent.role {
                ccm_algorithms::rooted_disp::RootedRole::Settler => 0,
                ccm_algorithms::rooted_disp::RootedRole::Explorer => 1,
                // A helper is a settler away from home, the renderer's third
                // status.
                ccm_algorithms::rooted_disp::RootedRole::Helper => 2,
            })
            .collect(),
        homes: result
            .agents
            .iter()
            .map(|agent| agent.home.map_or(-1, |node| node.0 as i32))
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        rendezvous: None,
        groups: Vec::new(),
        outputs: Vec::new(),
    }
}

fn output_from_general_disp(
    result: ccm_algorithms::general_disp::GeneralResult,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    use ccm_algorithms::general_disp::GeneralRole;
    let groups = if trace.is_some() {
        encode_groups(&result)
    } else {
        Vec::new()
    };
    SimulationOutput {
        algorithm: AlgorithmSelector::GeneralDisp,
        termination_code: termination_code(&result.termination),
        positions: result.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: result
            .agents
            .iter()
            .map(|agent| match agent.role {
                GeneralRole::Settler => 0,
                GeneralRole::ActiveLeader | GeneralRole::WaitingLeader | GeneralRole::Zombie => 1,
                GeneralRole::Helper => 2,
            })
            .collect(),
        homes: result
            .agents
            .iter()
            .map(|agent| agent.home.map_or(-1, |node| node.0 as i32))
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        groups,
        rendezvous: None,
        outputs: Vec::new(),
    }
}

/// The BFS tree's final state. Outputs are three entries per agent: depth,
/// parent port or -1, number of children.
fn output_from_bfs_tree(
    selector: AlgorithmSelector,
    result: &ccm_algorithms::bfs_tree::BfsResult,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    let outputs = result.outputs().map_or_else(Vec::new, |outputs| {
        outputs
            .iter()
            .flat_map(|output| match output {
                AgentOutput::BfsTree {
                    depth,
                    parent,
                    children,
                } => [
                    *depth as i32,
                    parent.map_or(-1, |port| i32::from(port.0)),
                    i32::from(*children),
                ],
                // The BFS tree never decides a leader-election output.
                AgentOutput::Mis { .. } | AgentOutput::Leader { .. } => [-1, -1, -1],
            })
            .collect()
    });
    SimulationOutput {
        algorithm: selector,
        termination_code: termination_code(&result.termination),
        positions: result.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: result
            .agents
            .iter()
            .map(|agent| match agent.home {
                // At home, settled; away from home, visiting a neighbour.
                Some(home) if home == agent.node => 0,
                Some(_) => 2,
                None => 1,
            })
            .collect(),
        homes: result
            .agents
            .iter()
            .map(|agent| agent.home.map_or(-1, |node| node.0 as i32))
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        groups: Vec::new(),
        outputs,
        rendezvous: None,
    }
}

fn output_from_leader_election(
    result: ccm_algorithms::leader_election::ElectionResult,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    let outputs = result.outputs().map_or_else(Vec::new, |outputs| {
        outputs
            .iter()
            .map(|output| match output {
                AgentOutput::Leader { leader, .. } => leader.0 as i32,
                // Leader election never outputs a MIS colour; -1 is the
                // "undecided" code.
                AgentOutput::Mis { .. } => -1,
                // Leader election never decides a BFS output.
                AgentOutput::BfsTree { .. } => -1,
            })
            .collect()
    });
    SimulationOutput {
        algorithm: AlgorithmSelector::LeaderElection,
        termination_code: termination_code(&result.termination),
        positions: result.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: result
            .agents
            .iter()
            .map(|agent| match agent.home {
                // At home, settled; away from home, visiting a neighbour.
                Some(home) if home == agent.node => 0,
                Some(_) => 2,
                // Rooted mode, stopped before RootedDisp settled it.
                None => 1,
            })
            .collect(),
        homes: result
            .agents
            .iter()
            .map(|agent| agent.home.map_or(-1, |node| node.0 as i32))
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        groups: Vec::new(),
        outputs,
        rendezvous: None,
    }
}

/// MIS by agents' final state from an arbitrary start. Statuses: 0 on its home
/// node, 1 not yet settled or walking, 2 away from home (scanning a neighbour,
/// visiting in the election, or `r*` on its walk). Outputs: 1 black, 0 grey,
/// -1 undecided (every agent, until the run completes).
fn output_from_mis_general(
    result: ccm_algorithms::mis_general::MisGeneralResult,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    let outputs = result.outputs().map_or_else(
        || vec![-1; result.agents.len()],
        |outputs| {
            outputs
                .iter()
                .map(|output| match output {
                    AgentOutput::Mis { colour } => i32::from(*colour == MisColour::Black),
                    AgentOutput::BfsTree { .. } | AgentOutput::Leader { .. } => -1,
                })
                .collect()
        },
    );
    SimulationOutput {
        algorithm: AlgorithmSelector::MisGeneral,
        termination_code: termination_code(&result.termination),
        positions: result.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: result
            .agents
            .iter()
            .map(|agent| match agent.home {
                Some(home) if home == agent.node => 0,
                Some(_) => 2,
                None => 1,
            })
            .collect(),
        homes: result
            .agents
            .iter()
            .map(|agent| agent.home.map_or(-1, |node| node.0 as i32))
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        groups: Vec::new(),
        outputs,
        rendezvous: None,
    }
}

/// MIS by agents' final state. Statuses: 0 on its home node, 1 not yet
/// settled, 2 away from home scanning a neighbour. Outputs: 1 black, 0 grey,
/// -1 undecided (every agent, until the run completes).
fn output_from_mis(
    result: ccm_algorithms::mis::MisResult,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    let outputs = result.outputs().map_or_else(
        || vec![-1; result.agents.len()],
        |outputs| {
            outputs
                .iter()
                .map(|output| match output {
                    AgentOutput::Mis { colour } => i32::from(*colour == MisColour::Black),
                    AgentOutput::BfsTree { .. } | AgentOutput::Leader { .. } => -1,
                })
                .collect()
        },
    );
    SimulationOutput {
        algorithm: AlgorithmSelector::Mis,
        termination_code: termination_code(&result.termination),
        positions: result.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: result
            .agents
            .iter()
            .map(|agent| match agent.home {
                Some(home) if home == agent.node => 0,
                Some(_) => 2,
                None => 1,
            })
            .collect(),
        homes: result
            .agents
            .iter()
            .map(|agent| agent.home.map_or(-1, |node| node.0 as i32))
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        groups: Vec::new(),
        outputs,
        rendezvous: None,
    }
}

/// The slot, 1–12, of `GeneralDisp` time step `step`.
#[wasm_bindgen]
#[must_use]
pub fn general_disp_slot(step: u64) -> u8 {
    ccm_algorithms::general_disp::slot_of(step)
}

/// The `GeneralDisp` group stream, little-endian.
///
/// Header `[version=1, kind=4, truncated, reserved, record_count:u32]`, then
/// records sorted by frame. Each starts `[record kind, frame:u64, slot:u8]`:
/// `frame` is the checkpoint step it shows in, `slot` the slot that produced
/// that frame (0 for frame 0).
/// - Kind 1, role change: `agent:u32, role:u8, level:u32, leader:u32`. Roles:
///   settler 0, helper 1, active leader 2, waiting leader 3, weak zombie 4,
///   strong zombie 5.
/// - Kind 2, group event: `code:u8, agent:u32, node:u32, a, b, c, d:u32`.
///   Codes and fields: became zombie 0 (stronger level, leader), settled 1
///   (group level, leader), incorporated 2 (from level, leader, to level,
///   leader), level up 3 (level, zombie), forward 4 (to), backward 5 (to),
///   zombie levels 6 (location, swarm; node is `u32::MAX`), chase 7 (to, weak).
fn encode_groups(result: &ccm_algorithms::general_disp::GeneralResult) -> Vec<u8> {
    use ccm_algorithms::general_disp::{slot_of, ShownRole, MAX_ROLE_CHANGES};
    let slot = |frame: u64| if frame == 0 { 0 } else { slot_of(frame - 1) };
    let mut records: Vec<(u64, Vec<u8>)> = Vec::new();
    for event in &result.events {
        let (step, code, agent, node, fields) = general_event_fields(event);
        let frame = step + 1;
        let mut bytes = vec![2];
        bytes.extend_from_slice(&frame.to_le_bytes());
        bytes.push(slot(frame));
        bytes.push(code);
        put_u32(&mut bytes, agent);
        put_u32(&mut bytes, node);
        for field in fields {
            put_u32(&mut bytes, field);
        }
        records.push((frame, bytes));
    }
    for change in &result.roles {
        let role = match change.role {
            ShownRole::Settler => 0,
            ShownRole::Helper => 1,
            ShownRole::ActiveLeader => 2,
            ShownRole::WaitingLeader => 3,
            ShownRole::WeakZombie => 4,
            ShownRole::StrongZombie => 5,
        };
        let mut bytes = vec![1];
        bytes.extend_from_slice(&change.step.to_le_bytes());
        bytes.push(slot(change.step));
        put_u32(&mut bytes, change.agent.0);
        bytes.push(role);
        put_u32(&mut bytes, change.group.level);
        put_u32(&mut bytes, change.group.leader.0);
        records.push((change.step, bytes));
    }
    records.sort_by_key(|(frame, _)| *frame);
    let truncated = result.roles.len() >= MAX_ROLE_CHANGES;
    let mut bytes = stream_header(4, records.len() as u32, truncated);
    for (_, record) in records {
        bytes.extend_from_slice(&record);
    }
    bytes
}

fn general_event_fields(
    event: &ccm_algorithms::general_disp::GroupEvent,
) -> (u64, u8, u32, u32, [u32; 4]) {
    use ccm_algorithms::general_disp::GroupEvent as E;
    match *event {
        E::BecameZombie {
            step,
            agent,
            node,
            stronger,
        } => (
            step,
            0,
            agent.0,
            node.0,
            [stronger.level, stronger.leader.0, 0, 0],
        ),
        E::Settled {
            step,
            agent,
            node,
            group,
        } => (
            step,
            1,
            agent.0,
            node.0,
            [group.level, group.leader.0, 0, 0],
        ),
        E::Incorporated {
            step,
            settler,
            node,
            from,
            to,
        } => (
            step,
            2,
            settler.0,
            node.0,
            [from.level, from.leader.0, to.level, to.leader.0],
        ),
        E::LevelUp {
            step,
            leader,
            zombie,
            node,
            level,
        } => (step, 3, leader.0, node.0, [level, zombie.0, 0, 0]),
        E::ForwardMove {
            step,
            leader,
            from,
            to,
        } => (step, 4, leader.0, from.0, [to.0, 0, 0, 0]),
        E::BackwardMove {
            step,
            leader,
            from,
            to,
        } => (step, 5, leader.0, from.0, [to.0, 0, 0, 0]),
        E::ZombieLevels {
            step,
            zombie,
            location,
            swarm,
        } => (step, 6, zombie.0, u32::MAX, [location, swarm, 0, 0]),
        E::Chased {
            step,
            zombie,
            from,
            to,
            weak,
        } => (step, 7, zombie.0, from.0, [to.0, u32::from(weak), 0, 0]),
    }
}

/// `RootedAsync`'s final state. Its round counter holds epochs under the
/// asynchronous schedule; the page labels it accordingly.
fn output_from_rooted_async(
    algorithm: AlgorithmSelector,
    result: ccm_algorithms::rooted_async::RootedAsyncResult,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    use ccm_algorithms::rooted_async::AgentState;
    SimulationOutput {
        algorithm,
        termination_code: termination_code(&result.termination),
        positions: result
            .agents
            .iter()
            .map(|agent| agent.position.node().0)
            .collect(),
        statuses: result
            .agents
            .iter()
            .map(|agent| match agent.memory.state {
                AgentState::Settled => 0,
                AgentState::Unsettled => 1,
                // The renderer's third status is "settled but away", which is
                // what a travelling scout is.
                AgentState::SettledScout => 2,
            })
            .collect(),
        homes: result
            .agents
            .iter()
            .map(|agent| agent.home.map_or(-1, |node| node.0 as i32))
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        groups: Vec::new(),
        outputs: Vec::new(),
        rendezvous: None,
    }
}

/// Rendezvous's final state. Every agent's status is 2, the renderer's
/// "waiting", and its home is its start node; the trace's checkpoints say
/// which agent explored in each round.
fn output_from_rendezvous(
    result: ccm_algorithms::rendezvous::RendezvousResult,
    metrics: ComplexityMetrics,
    trace: Option<RenderPayload>,
) -> SimulationOutput {
    SimulationOutput {
        algorithm: AlgorithmSelector::Rendezvous,
        termination_code: termination_code(&result.termination),
        positions: result.agents.iter().map(|agent| agent.node.0).collect(),
        statuses: vec![2; result.agents.len()],
        homes: result
            .agents
            .iter()
            .map(|agent| agent.start.0 as i32)
            .collect(),
        rounds: metrics.rounds,
        moves: metrics.agent_moves,
        probes: metrics.port_probes,
        trace: trace.unwrap_or_else(empty_payload),
        groups: Vec::new(),
        rendezvous: Some(RendezvousSummary {
            meeting: result
                .meeting
                .map(|meeting| (meeting.round, meeting.node.0)),
            block_len: result.block_len,
            bound: result.bound,
            memory_bits: result
                .agents
                .iter()
                .map(|agent| agent.memory_bits)
                .max()
                .unwrap_or(0),
        }),
        outputs: Vec::new(),
    }
}

fn empty_payload() -> RenderPayload {
    RenderPayload {
        bytes: Vec::new(),
        record_count: 0,
        truncated: false,
    }
}

fn trace_was_truncated(recorder: &BoundedTrace) -> bool {
    let stats = recorder.stats();
    stats.sampled_events > 0
        || stats.sampled_checkpoints > 0
        || stats.retained_event_evictions > 0
        || stats.retained_checkpoint_evictions > 0
        || stats.dropped_events > 0
        || stats.dropped_checkpoints > 0
}

fn drop_status(status: DropStatus) -> u8 {
    match status {
        DropStatus::Settled => 0,
        DropStatus::Unsettled => 1,
        DropStatus::SettledWaiting => 2,
    }
}

fn termination_code(termination: &Termination) -> u8 {
    match termination {
        Termination::Completed => 0,
        Termination::RoundLimitReached { .. } => 1,
        Termination::Cancelled => 2,
        Termination::InvalidConfiguration(_) | Termination::InvariantViolation(_) => 3,
    }
}

fn encode_trace(trace: &Trace, truncated: bool) -> RenderPayload {
    let record_count = trace.events.len().saturating_add(trace.checkpoints.len());
    let mut bytes = stream_header(2, record_count as u32, truncated);
    let mut event_index = 0;
    let mut checkpoint_index = 0;
    while event_index < trace.events.len() || checkpoint_index < trace.checkpoints.len() {
        let next_event_step = trace.events.get(event_index).map(|event| event.step);
        let next_checkpoint_step = trace
            .checkpoints
            .get(checkpoint_index)
            .map(|checkpoint| checkpoint.step);
        if next_event_step.is_some()
            && (next_checkpoint_step.is_none() || next_event_step <= next_checkpoint_step)
        {
            let event = &trace.events[event_index];
            encode_event(&mut bytes, event.step, &event.event);
            event_index += 1;
        } else {
            encode_checkpoint(&mut bytes, &trace.checkpoints[checkpoint_index]);
            checkpoint_index += 1;
        }
    }
    RenderPayload {
        bytes,
        record_count: record_count as u32,
        truncated,
    }
}

fn stream_header(kind: u8, record_count: u32, truncated: bool) -> Vec<u8> {
    let mut bytes = vec![1, kind, u8::from(truncated), 0];
    put_u32(&mut bytes, record_count);
    bytes
}

fn encode_event(bytes: &mut Vec<u8>, step: u64, event: &SimulationEvent) {
    bytes.push(2);
    put_u64(bytes, step);
    match event {
        SimulationEvent::PhaseStarted { phase } => {
            bytes.push(0);
            bytes.push(phase_code(*phase));
        }
        SimulationEvent::AgentMoved {
            agent,
            from,
            to,
            out_port,
            in_port,
        } => {
            bytes.push(1);
            put_u32(bytes, agent.0);
            put_u32(bytes, from.0);
            put_u32(bytes, to.0);
            put_u16(bytes, out_port.0);
            put_optional_u16(bytes, in_port.map(|port| port.0));
        }
        SimulationEvent::GroupMoved {
            agents,
            from,
            to,
            out_port,
        } => {
            bytes.push(2);
            put_u32(bytes, agents.len() as u32);
            for agent in agents {
                put_u32(bytes, agent.0);
            }
            put_u32(bytes, from.0);
            put_u32(bytes, to.0);
            put_u16(bytes, out_port.0);
        }
        SimulationEvent::AgentSettled { agent, node } => {
            bytes.push(3);
            put_u32(bytes, agent.0);
            put_u32(bytes, node.0);
        }
        SimulationEvent::AgentStateChanged { agent, from, to } => {
            bytes.push(4);
            put_u32(bytes, agent.0);
            bytes.push(status_code(*from));
            bytes.push(status_code(*to));
        }
        SimulationEvent::TreeEdgeAdded {
            parent,
            child,
            parent_node,
            child_node,
            parent_port,
            child_port,
        } => {
            bytes.push(5);
            put_u32(bytes, parent.0);
            put_u32(bytes, child.0);
            put_u32(bytes, parent_node.0);
            put_u32(bytes, child_node.0);
            put_optional_u16(bytes, parent_port.map(|port| port.0));
            put_optional_u16(bytes, child_port.map(|port| port.0));
        }
        SimulationEvent::NodeStateChanged { node, occupied } => {
            bytes.push(6);
            put_u32(bytes, node.0);
            bytes.push(u8::from(*occupied));
        }
        SimulationEvent::ProbeConcluded {
            head,
            port,
            rule,
            owner,
        } => {
            bytes.push(7);
            put_u32(bytes, head.0);
            put_u16(bytes, port.0);
            bytes.push(*rule);
            put_optional_u32(bytes, owner.map(|agent| agent.0));
        }
        SimulationEvent::MessageExchanged {
            visitor,
            host,
            node,
        } => {
            bytes.push(9);
            put_u32(bytes, visitor.0);
            put_u32(bytes, host.0);
            put_u32(bytes, node.0);
        }
        SimulationEvent::MinimumChanged { agent, min } => {
            bytes.push(10);
            put_u32(bytes, agent.0);
            put_u32(bytes, min.0);
        }
        // The agent, then the output's kind and its fields. Kind 0 is a
        // leader-election output: is-leader as one byte, then the leader.
        // Kind 2 is a BFS-tree output: the depth, the parent port or none,
        // then the number of children.
        SimulationEvent::OutputDecided { agent, output } => {
            bytes.push(8);
            put_u32(bytes, agent.0);
            match output {
                AgentOutput::Leader { is_leader, leader } => {
                    bytes.push(0);
                    bytes.push(u8::from(*is_leader));
                    put_u32(bytes, leader.0);
                }
                // Kind 1 is a MIS output: one byte, 1 black and 0 grey.
                AgentOutput::Mis { colour } => {
                    bytes.push(1);
                    bytes.push(u8::from(*colour == MisColour::Black));
                }
                AgentOutput::BfsTree {
                    depth,
                    parent,
                    children,
                } => {
                    bytes.push(2);
                    put_u32(bytes, *depth);
                    put_optional_u16(bytes, parent.map(|port| port.0));
                    put_u16(bytes, *children);
                }
            }
        }
    }
}

/// Record type 3 is a checkpoint. Type 4 is the same followed by, for each
/// agent, the node it left if it is on an edge: only `RootedAsync` writes it,
/// so every other algorithm's stream is unchanged.
fn encode_checkpoint(bytes: &mut Vec<u8>, checkpoint: &Checkpoint) {
    let in_transit = checkpoint.transit_from.iter().any(Option::is_some);
    bytes.push(if in_transit { 4 } else { 3 });
    put_u64(bytes, checkpoint.step);
    put_u32(bytes, checkpoint.agent_nodes.len() as u32);
    for (index, node) in checkpoint.agent_nodes.iter().enumerate() {
        put_u32(bytes, node.0);
        bytes.push(
            checkpoint
                .agent_statuses
                .get(index)
                .map_or(0, |status| status_code(*status)),
        );
        put_optional_u32(
            bytes,
            checkpoint
                .home_nodes
                .get(index)
                .and_then(|node| node.map(|value| value.0)),
        );
    }
    if in_transit {
        for index in 0..checkpoint.agent_nodes.len() {
            let from = checkpoint.transit_from.get(index).copied().flatten();
            put_optional_u32(bytes, from.map(|node| node.0));
        }
    }
}

fn phase_code(phase: Phase) -> u8 {
    match phase {
        Phase::MacroRound => 0,
        Phase::ProbeOut => 1,
        Phase::ProbeBack => 2,
        Phase::Movement => 3,
        Phase::Scout => 4,
        Phase::Vacate => 5,
        Phase::Chase => 6,
        Phase::Follow => 7,
        Phase::Retrace => 8,
        Phase::Other => 9,
        Phase::HelperReturn => 10,
        Phase::VisitOut => 11,
        Phase::VisitBack => 12,
        Phase::ScanOut => 13,
        Phase::ScanBack => 14,
        Phase::CastUp => 15,
        Phase::CastDown => 16,
    }
}

fn status_code(status: AgentStatus) -> u8 {
    match status {
        AgentStatus::Unsettled => 1,
        AgentStatus::Settled => 0,
        AgentStatus::SettledWaiting | AgentStatus::SettledScout => 2,
    }
}

fn put_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(bytes: &mut Vec<u8>, value: u64) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_optional_u16(bytes: &mut Vec<u8>, value: Option<u16>) {
    match value {
        Some(value) => {
            bytes.push(1);
            put_u16(bytes, value);
        }
        None => bytes.push(0),
    }
}

fn put_optional_u32(bytes: &mut Vec<u8>, value: Option<u32>) {
    match value {
        Some(value) => {
            bytes.push(1);
            put_u32(bytes, value);
        }
        None => bytes.push(0),
    }
}

fn to_js(error: AdapterError) -> JsValue {
    JsValue::from_str(&error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path_simulation(
        algorithm: AlgorithmSelector,
        mode: TraceMode,
        limit: u64,
        max_records: u32,
    ) -> WasmSimulation {
        WasmSimulation::new(
            3,
            &[0, 1, 1, 2],
            &[0, 0, 0],
            algorithm,
            mode,
            limit,
            max_records,
            1,
        )
        .unwrap()
    }

    #[test]
    fn native_protocol_runs_both_selectors_without_json() {
        let mut drop = path_simulation(AlgorithmSelector::DropAndFreeze, TraceMode::Full, 3, 0);
        let drop_output = drop.run_internal().unwrap();
        assert_eq!(drop_output.termination_code, 0);
        assert_eq!(drop_output.positions, vec![0, 1, 2]);
        assert!(drop_output.trace.record_count > 0);

        let mut help = path_simulation(AlgorithmSelector::HelpByScouts, TraceMode::Full, 200, 0);
        let help_output = help.run_internal().unwrap();
        assert_eq!(help_output.termination_code, 0);
        assert_eq!(help_output.positions, vec![2, 1, 0]);
        assert!(help_output.trace.record_count > 0);
    }

    /// The browser path for `RootedAsync`: both schedules disperse, agree on
    /// where agents end, and give playback something to replay.
    #[test]
    fn rooted_async_runs_under_both_schedules() {
        let mut outputs = Vec::new();
        for (selector, seed) in [
            (AlgorithmSelector::RootedAsync, 0),
            (AlgorithmSelector::RootedAsyncRandom, 7),
            (AlgorithmSelector::RootedAsyncRandom, 8),
        ] {
            let mut simulation = path_simulation(selector, TraceMode::Full, 10_000, 0);
            simulation.set_schedule_seed(seed);
            let output = simulation.run_internal().unwrap();
            assert_eq!(output.termination_code, 0, "{selector:?}");
            assert_eq!(output.algorithm, selector);
            assert!(output.trace.record_count > 0, "{selector:?}");
            assert_eq!(output.statuses, vec![0, 0, 0], "{selector:?}");
            outputs.push(output.positions);
        }
        let mut sorted = outputs[0].clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2], "one agent per node");
        assert!(outputs.iter().all(|p| *p == outputs[0]), "{outputs:?}");
    }

    #[test]
    fn off_trace_has_no_render_bytes_and_bounded_trace_is_deterministic() {
        let mut off = path_simulation(AlgorithmSelector::DropAndFreeze, TraceMode::Off, 3, 0);
        let off_output = off.run_internal().unwrap();
        assert_eq!(off_output.trace, empty_payload());

        let mut left = path_simulation(AlgorithmSelector::HelpByScouts, TraceMode::Bounded, 200, 2);
        let mut right =
            path_simulation(AlgorithmSelector::HelpByScouts, TraceMode::Bounded, 200, 2);
        let left_output = left.run_internal().unwrap();
        let right_output = right.run_internal().unwrap();
        assert_eq!(left_output, right_output);
        assert!(left_output.trace.record_count <= 2);
    }

    #[test]
    fn semantic_stream_interleaves_events_and_checkpoints_by_step() {
        let trace = Trace {
            events: vec![
                ccm_trace::RecordedEvent {
                    step: 1,
                    event: SimulationEvent::PhaseStarted {
                        phase: Phase::Scout,
                    },
                },
                ccm_trace::RecordedEvent {
                    step: 3,
                    event: SimulationEvent::PhaseStarted {
                        phase: Phase::Retrace,
                    },
                },
            ],
            checkpoints: vec![Checkpoint {
                step: 2,
                agent_nodes: Vec::new(),
                agent_statuses: Vec::new(),
                home_nodes: Vec::new(),
                settled_agents: Vec::new(),
                transit_from: Vec::new(),
            }],
        };
        let payload = encode_trace(&trace, false);
        assert_eq!(payload.bytes[8], 2);
        assert_eq!(
            u64::from_le_bytes(payload.bytes[9..17].try_into().unwrap()),
            1
        );
        assert_eq!(payload.bytes[19], 3);
        assert_eq!(
            u64::from_le_bytes(payload.bytes[20..28].try_into().unwrap()),
            2
        );
        assert_eq!(payload.bytes[32], 2);
        assert_eq!(
            u64::from_le_bytes(payload.bytes[33..41].try_into().unwrap()),
            3
        );
    }

    #[test]
    fn cancellation_and_zero_limit_are_explicit_terminations() {
        let mut cancelled =
            path_simulation(AlgorithmSelector::DropAndFreeze, TraceMode::Full, 3, 0);
        cancelled.cancel();
        assert_eq!(cancelled.run_internal().unwrap().termination_code, 2);

        let mut limited = path_simulation(AlgorithmSelector::DropAndFreeze, TraceMode::Full, 0, 0);
        assert_eq!(limited.run_internal().unwrap().termination_code, 1);
    }

    /// Walks a version-1 semantic stream and returns the phase code of every
    /// `PhaseStarted` record, failing if any record is malformed.
    fn phase_codes(bytes: &[u8]) -> Vec<u8> {
        walk_stream(bytes).0
    }

    /// Walks a semantic stream record by record: the phase codes in order, and
    /// the kind of every event.
    fn walk_stream(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let optional = |at: usize, width: usize| if bytes[at] == 0 { 1 } else { 1 + width };
        assert_eq!((bytes[0], bytes[1]), (1, 2), "version 1, semantic stream");
        let records = u32_at(4);
        let mut at = 8;
        let mut phases = Vec::new();
        let mut events = Vec::new();
        for _ in 0..records {
            let kind = bytes[at];
            at += 9; // record kind + u64 step
            if kind == 3 {
                let agents = u32_at(at);
                at += 4;
                for _ in 0..agents {
                    at += 5; // node + status
                    at += optional(at, 4);
                }
                continue;
            }
            assert_eq!(kind, 2, "event or checkpoint record");
            let event = bytes[at];
            events.push(event);
            at += 1;
            match event {
                0 => {
                    phases.push(bytes[at]);
                    at += 1;
                }
                1 => {
                    at += 14;
                    at += optional(at, 2);
                }
                2 => at += 4 + 4 * u32_at(at) + 10,
                3 => at += 8,
                4 => at += 6,
                5 => {
                    at += 16;
                    at += optional(at, 2);
                    at += optional(at, 2);
                }
                6 => at += 5,
                7 => {
                    at += 7;
                    at += optional(at, 4);
                }
                // A decided output: the agent, then its kind. Kind 0, a leader:
                // is-leader and the leader. Kind 2, a BFS tree: the depth, the
                // parent port or none, and the number of children.
                8 => {
                    if bytes[at + 4] == 0 {
                        at += 10;
                    } else if bytes[at + 4] == 1 {
                        at += 6;
                    } else {
                        at += 9;
                        at += optional(at, 2);
                        at += 2;
                    }
                }
                9 => at += 12,
                10 => at += 8,
                other => panic!("unknown event kind {other}"),
            }
        }
        assert_eq!(at, bytes.len(), "the stream ends exactly after its records");
        (phases, events)
    }

    /// The problem page's path: ID 3 (agent 2) on node 0, ID 2 (agent 1) on
    /// node 1 and ID 1 (agent 0) on node 2.
    fn page_example(mode: TraceMode, limit: u64) -> WasmSimulation {
        WasmSimulation::new(
            3,
            &[0, 1, 1, 2],
            &[2, 1, 0],
            AlgorithmSelector::LeaderElection,
            mode,
            limit,
            0,
            1,
        )
        .unwrap()
    }

    #[test]
    fn leader_election_streams_its_visits_meetings_and_outputs() {
        let output = page_example(TraceMode::Full, 1_000).run_internal().unwrap();
        assert_eq!(output.algorithm, AlgorithmSelector::LeaderElection);
        assert_eq!(output.termination_code, 0);
        assert_eq!((output.rounds, output.probes, output.moves), (16, 10, 20));
        assert_eq!(output.positions, vec![2, 1, 0]);
        assert_eq!(output.homes, vec![2, 1, 0]);
        assert_eq!(output.statuses, vec![0, 0, 0]);
        // Every agent names agent 0, ID 1, and only agent 0 names itself.
        assert_eq!(output.outputs, vec![0, 0, 0]);
        let (phases, events) = walk_stream(&output.trace.bytes);
        let count = |codes: &[u8], code: u8| codes.iter().filter(|&&c| c == code).count();
        assert_eq!(count(&phases, phase_code(Phase::VisitOut)), 8);
        assert_eq!(count(&phases, phase_code(Phase::VisitBack)), 8);
        assert_eq!(count(&events, 9), 6, "message exchanges");
        assert_eq!(count(&events, 10), 3, "minimum changes");
        assert_eq!(count(&events, 8), 3, "decided outputs");
    }

    #[test]
    fn mis_streams_phases_and_colours_for_a_rooted_path() {
        // Path 0-1-2, one agent per node, all on node 0.
        let mut sim = WasmSimulation::new(
            3,
            &[0, 1, 1, 2],
            &[0, 0, 0],
            AlgorithmSelector::Mis,
            TraceMode::Full,
            1_000,
            0,
            1,
        )
        .unwrap();
        let output = sim.run_internal().unwrap();
        assert_eq!(output.algorithm, AlgorithmSelector::Mis);
        assert_eq!(output.termination_code, 0);
        assert_eq!(output.positions, vec![0, 1, 2]);
        assert_eq!(output.statuses, vec![0, 0, 0]);
        assert_eq!(output.outputs, vec![1, 0, 1]);
        let (phases, events) = walk_stream(&output.trace.bytes);
        assert!(phases.contains(&13) && phases.contains(&14), "{phases:?}");
        assert_eq!(
            events.iter().filter(|&&e| e == 8).count(),
            3,
            "decided outputs"
        );
    }

    #[test]
    fn mis_refuses_an_agent_count_that_is_not_the_node_count() {
        let mut sim = WasmSimulation::new(
            3,
            &[0, 1, 1, 2],
            &[0, 0],
            AlgorithmSelector::Mis,
            TraceMode::Off,
            1_000,
            0,
            1,
        )
        .unwrap();
        assert!(matches!(sim.run_internal(), Err(AdapterError::Mis(_))));
    }

    #[test]
    fn mis_general_streams_casts_visits_scans_and_colours() {
        // Path 0-1-2, agent i on node i: three trees, so three phases.
        let mut sim = WasmSimulation::new(
            3,
            &[0, 1, 1, 2],
            &[0, 1, 2],
            AlgorithmSelector::MisGeneral,
            TraceMode::Full,
            10_000,
            0,
            1,
        )
        .unwrap();
        let output = sim.run_internal().unwrap();
        assert_eq!(output.algorithm, AlgorithmSelector::MisGeneral);
        assert_eq!(output.termination_code, 0);
        assert_eq!(output.positions, vec![0, 1, 2]);
        assert_eq!(output.statuses, vec![0, 0, 0]);
        assert_eq!(output.outputs, vec![1, 0, 1]);
        let (phases, events) = walk_stream(&output.trace.bytes);
        for code in [11, 12, 13, 14, 15, 16] {
            assert!(phases.contains(&code), "phase {code}: {phases:?}");
        }
        assert_eq!(events.iter().filter(|&&e| e == 5).count(), 2, "tree edges");
        assert_eq!(events.iter().filter(|&&e| e == 8).count(), 3, "outputs");
    }

    #[test]
    fn leader_election_gives_no_output_when_stopped_early() {
        let output = page_example(TraceMode::Off, 10).run_internal().unwrap();
        assert_eq!(
            output.termination_code,
            termination_code(&Termination::RoundLimitReached { limit: 10 })
        );
        assert_eq!(output.rounds, 10);
        assert!(output.outputs.is_empty());
    }

    #[test]
    fn leader_election_disperses_a_rooted_start_first() {
        let mut rooted =
            path_simulation(AlgorithmSelector::LeaderElection, TraceMode::Full, 1_000, 0);
        let output = rooted.run_internal().unwrap();
        assert_eq!(output.termination_code, 0);
        assert_eq!(output.homes, vec![0, 1, 2]);
        assert_eq!(output.outputs, vec![0, 0, 0]);
        let phases = phase_codes(&output.trace.bytes);
        // RootedDisp's probes come before the election's visits.
        let first_visit = phases
            .iter()
            .position(|&code| code == phase_code(Phase::VisitOut))
            .unwrap();
        assert!(phases[..first_visit].contains(&phase_code(Phase::ProbeOut)));
        assert!(!phases[first_visit..].contains(&phase_code(Phase::ProbeOut)));
    }

    /// The BFS problem page's graph, A–E = nodes 0–4, with ID 1 at A, 2 at C,
    /// 3 at E, 4 at B and 5 at D.
    fn bfs_page_example(
        algorithm: AlgorithmSelector,
        mode: TraceMode,
        limit: u64,
    ) -> WasmSimulation {
        WasmSimulation::new(
            5,
            &[0, 1, 0, 2, 1, 2, 1, 3, 2, 4, 3, 4],
            &[0, 2, 4, 1, 3],
            algorithm,
            mode,
            limit,
            0,
            1,
        )
        .unwrap()
    }

    /// Depth, parent port (-1 at the root) and children, per agent.
    const BFS_PAGE_OUTPUTS: [i32; 15] = [0, -1, 2, 1, 0, 1, 2, 0, 0, 1, 0, 1, 2, 0, 0];

    #[test]
    fn bfs_tree_streams_its_visits_tree_edges_and_outputs() {
        let output = bfs_page_example(AlgorithmSelector::BfsTree, TraceMode::Full, 1_000)
            .run_internal()
            .unwrap();
        assert_eq!(output.algorithm, AlgorithmSelector::BfsTree);
        assert_eq!(output.termination_code, 0);
        assert_eq!((output.rounds, output.probes, output.moves), (18, 12, 24));
        assert_eq!(output.positions, vec![0, 2, 4, 1, 3]);
        assert_eq!(output.homes, vec![0, 2, 4, 1, 3]);
        assert_eq!(output.statuses, vec![0; 5]);
        assert_eq!(output.outputs, BFS_PAGE_OUTPUTS.to_vec());
        let (phases, events) = walk_stream(&output.trace.bytes);
        let count = |codes: &[u8], code: u8| codes.iter().filter(|&&c| c == code).count();
        assert_eq!(count(&phases, phase_code(Phase::VisitOut)), 9);
        assert_eq!(count(&phases, phase_code(Phase::VisitBack)), 9);
        assert_eq!(count(&events, 5), 4, "tree edges");
        assert_eq!(count(&events, 8), 5, "decided outputs");
    }

    #[test]
    fn leader_election_bfs_elects_then_builds_the_same_tree() {
        let output = bfs_page_example(AlgorithmSelector::LeaderElectionBfs, TraceMode::Full, 1_000)
            .run_internal()
            .unwrap();
        assert_eq!(output.algorithm, AlgorithmSelector::LeaderElectionBfs);
        assert_eq!(output.termination_code, 0);
        // The election's (n − 1) · b · 2Δ = 4 · 3 · 6 = 72 rounds, then 18.
        assert_eq!(output.rounds, 72 + 18);
        assert_eq!(output.outputs, BFS_PAGE_OUTPUTS.to_vec());
        let (_, events) = walk_stream(&output.trace.bytes);
        // Five leader-election outputs, then five BFS outputs.
        assert_eq!(events.iter().filter(|&&code| code == 8).count(), 10);
    }

    #[test]
    fn bfs_tree_gives_no_output_when_stopped_early() {
        let output = bfs_page_example(AlgorithmSelector::BfsTree, TraceMode::Off, 10)
            .run_internal()
            .unwrap();
        assert_eq!(
            output.termination_code,
            termination_code(&Termination::RoundLimitReached { limit: 10 })
        );
        assert_eq!(output.rounds, 10);
        assert!(output.outputs.is_empty());
    }

    #[test]
    fn rooted_disp_runs_and_streams_its_helper_return_phase() {
        let mut rooted = path_simulation(AlgorithmSelector::RootedDisp, TraceMode::Full, 100, 0);
        let output = rooted.run_internal().unwrap();
        assert_eq!(output.termination_code, 0);
        assert_eq!(output.positions, vec![0, 1, 2]);
        assert_eq!(output.homes, vec![0, 1, 2]);
        assert_eq!(output.statuses, vec![0, 0, 0]);
        assert!(output.trace.record_count > 0);
        assert!(phase_codes(&output.trace.bytes).contains(&phase_code(Phase::HelperReturn)));
    }

    #[test]
    fn rooted_disp_reproduces_the_star_hand_trace_with_tracing_off() {
        let edges: Vec<u32> = (1..9).flat_map(|leaf| [0, leaf]).collect();
        let mut star = WasmSimulation::new(
            9,
            &edges,
            &[0; 9],
            AlgorithmSelector::RootedDisp,
            TraceMode::Off,
            1_000,
            0,
            1,
        )
        .unwrap();
        let output = star.run_internal().unwrap();
        assert_eq!(output.termination_code, 0);
        assert_eq!((output.rounds, output.probes, output.moves), (73, 65, 264));
        assert_eq!(output.trace, empty_payload());
    }

    #[test]
    fn rendezvous_runs_with_set_labels_and_reports_the_meeting() {
        // The hand trace of docs/rendezvous.md: labels 1 and 3 meet on node 0
        // in round 33.
        let mut simulation = WasmSimulation::new(
            6,
            &[0, 1, 1, 2, 1, 3, 3, 4, 3, 5],
            &[0, 5],
            AlgorithmSelector::Rendezvous,
            TraceMode::Full,
            200,
            10_000,
            1,
        )
        .unwrap();
        simulation.set_labels(&[1, 3]);
        let output = simulation.run_internal().unwrap();
        assert_eq!(output.termination_code, 0);
        assert_eq!((output.meeting_round(), output.meeting_node()), (33, 0));
        assert_eq!((output.block_len(), output.round_bound()), (10, 50));
        assert_eq!(output.positions, vec![0, 0]);
        assert_eq!(output.homes, vec![0, 5]);
        assert_eq!(output.rounds, 33);
        assert!(output.trace.record_count > 33);

        let mut cycle = WasmSimulation::new(
            3,
            &[0, 1, 1, 2, 2, 0],
            &[0, 1],
            AlgorithmSelector::Rendezvous,
            TraceMode::Off,
            200,
            0,
            1,
        )
        .unwrap();
        assert!(matches!(
            cycle.run_internal(),
            Err(AdapterError::Rendezvous(message)) if message.contains("trees only")
        ));
    }

    #[test]
    fn rooted_disp_refuses_a_scattered_start() {
        let mut scattered = WasmSimulation::new(
            3,
            &[0, 1, 1, 2],
            &[0, 2],
            AlgorithmSelector::RootedDisp,
            TraceMode::Off,
            100,
            0,
            1,
        )
        .unwrap();
        assert!(matches!(
            scattered.run_internal(),
            Err(AdapterError::RootedDisp(message))
                if message.contains("rooted start") && !message.contains("NonRootedStart")
        ));
    }

    /// Path of 6 nodes with agents on 0, 0, 0, 0, 3, 3.
    fn two_groups(mode: TraceMode) -> WasmSimulation {
        WasmSimulation::new(
            6,
            &[0, 1, 1, 2, 2, 3, 3, 4, 4, 5],
            &[0, 0, 0, 0, 3, 3],
            AlgorithmSelector::GeneralDisp,
            mode,
            100_000,
            0,
            1,
        )
        .unwrap()
    }

    #[test]
    fn general_disp_runs_a_scattered_start_like_the_native_call() {
        let mut simulation = two_groups(TraceMode::Off);
        let output = simulation.run_internal().unwrap();
        let (native, metrics, _) = ccm_algorithms::general_disp::simulate(
            &simulation.graph,
            &simulation.starts,
            100_000,
            ComplexityMetrics::default(),
            NoTrace,
        )
        .unwrap();
        assert_eq!(output.termination_code, 0);
        assert_eq!(output.rounds, native.steps);
        assert_eq!(output.moves, metrics.agent_moves);
        assert_eq!(output.positions, vec![0, 1, 2, 5, 3, 4]);
        assert_eq!(output.statuses, vec![0, 0, 0, 1, 0, 0]);
        assert_eq!(output.homes, vec![0, 1, 2, -1, 3, 4]);
        assert_eq!(output.trace, empty_payload());
    }

    #[test]
    fn general_disp_streams_a_well_formed_trace() {
        let output = two_groups(TraceMode::Full).run_internal().unwrap();
        assert_eq!(output.termination_code, 0);
        assert!(output.trace.record_count > 0);
        assert!(!phase_codes(&output.trace.bytes).is_empty());
        let bounded = two_groups(TraceMode::Bounded);
        let mut bounded = WasmSimulation {
            max_trace_records: 8,
            ..bounded
        };
        let output = bounded.run_internal().unwrap();
        assert!(output.trace.record_count <= 16);
        assert!(output.trace.truncated);
    }

    /// Decodes a group stream into `(kind, frame, slot, fields)` records.
    fn group_records(bytes: &[u8]) -> Vec<(u8, u64, u8, Vec<u32>)> {
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((bytes[0], bytes[1]), (1, 4), "version 1, group stream");
        let mut at = 8;
        let mut records = Vec::new();
        for _ in 0..u32_at(4) {
            let kind = bytes[at];
            let frame = u64::from_le_bytes(bytes[at + 1..at + 9].try_into().unwrap());
            let slot = bytes[at + 9];
            at += 10;
            let fields = match kind {
                1 => {
                    let fields = vec![
                        u32_at(at),
                        u32::from(bytes[at + 4]),
                        u32_at(at + 5),
                        u32_at(at + 9),
                    ];
                    at += 13;
                    fields
                }
                2 => {
                    let mut fields = vec![u32::from(bytes[at])];
                    fields.extend((0..6).map(|i| u32_at(at + 1 + 4 * i)));
                    at += 25;
                    fields
                }
                other => panic!("unknown group record kind {other}"),
            };
            records.push((kind, frame, slot, fields));
        }
        assert_eq!(at, bytes.len(), "the stream ends exactly after its records");
        records
    }

    #[test]
    fn general_disp_streams_roles_slots_and_merges() {
        let output = two_groups(TraceMode::Full).run_internal().unwrap();
        let records = group_records(&output.groups);
        let first: Vec<&Vec<u32>> = records
            .iter()
            .filter(|record| record.0 == 1 && record.1 == 0)
            .map(|record| &record.3)
            .collect();
        assert_eq!(first.len(), 6);
        assert!(first
            .iter()
            .all(|fields| fields[1] == 2 && fields[2] == 1 && fields[3] == fields[0]));
        assert!(records.contains(&(2, 74, 2, vec![2, 4, 3, 1, 5, 2, 3])));
        let mut roles = vec![u32::MAX; 6];
        for record in records.iter().filter(|record| record.0 == 1) {
            roles[record.3[0] as usize] = record.3[1];
        }
        assert_eq!(roles, vec![0, 0, 0, 3, 0, 0]);
        assert!(records.windows(2).all(|pair| pair[0].1 <= pair[1].1));
        for record in &records {
            let slot = if record.1 == 0 {
                0
            } else {
                general_disp_slot(record.1 - 1)
            };
            assert_eq!(record.2, slot);
        }
        assert!(two_groups(TraceMode::Off)
            .run_internal()
            .unwrap()
            .groups
            .is_empty());
        assert!(
            path_simulation(AlgorithmSelector::RootedDisp, TraceMode::Full, 100, 0)
                .run_internal()
                .unwrap()
                .groups
                .is_empty()
        );
    }

    #[test]
    fn port_table_input_preserves_reciprocal_labels() {
        let simulation = WasmSimulation::from_port_tables(
            2,
            &[0, 1, 2],
            &[1, 0],
            &[0, 0],
            &[0],
            AlgorithmSelector::HelpByScouts,
            TraceMode::Off,
            10,
            0,
            1,
        )
        .unwrap();
        assert_eq!(
            simulation
                .graph
                .traverse(NodeId(0), ccm_core::PortId(0))
                .unwrap()
                .neighbor,
            NodeId(1)
        );
    }
}
