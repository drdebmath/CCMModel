use crate::{generate_graph_with_direction, place_agents, GraphSpec, PlacementSpec};
use ccm_algorithms::bfs_tree::RootChoice;
use ccm_core::{
    AgentId, AgentOutput, Algorithm, ComplexityMetrics, FaultReport, ModelAssumptions, NodeId,
    PortAssignment, PortGraph, SchedulerModel, Termination,
};
use ccm_trace::NoTrace;
use core::fmt;

/// One fully specified independent simulation trial.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunRequest {
    pub algorithm: Algorithm,
    pub graph: GraphSpec,
    pub port_assignment: PortAssignment,
    pub placement: PlacementSpec,
    pub agents: usize,
    pub seed: u64,
    pub round_limit: Option<u64>,
    pub scheduler: SchedulerModel,
    /// Agent labels, for the algorithms whose agents carry one (rendezvous).
    /// Empty means the default, 1, 2, …; dispersion ignores labels.
    pub labels: Vec<u32>,
    /// The assumption axes beyond placement and scheduler: dynamics,
    /// direction, faults, communication, node memory, IDs and agent count.
    /// Every axis defaults to the classic model; only `RandomWalkDisp` runs
    /// under another value.
    pub assumptions: ModelAssumptions,
}

impl RunRequest {
    #[must_use]
    pub fn graph_label(&self) -> String {
        self.graph.label()
    }
}

/// Generated graph and dense starting vector passed to an algorithm adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedRun {
    pub request: RunRequest,
    pub graph: PortGraph,
    pub starts: Vec<NodeId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RunError {
    InvalidConfiguration(ccm_core::InvalidConfiguration),
    Graph(crate::GraphGenerationError),
    Placement(crate::PlacementError),
    AlgorithmUnavailable(Algorithm),
    /// The algorithm is defined only for a rooted start, every agent on one
    /// node, and the placement scattered them. Refused before the run rather
    /// than run under a model the algorithm was not written for.
    RequiresRootedStart {
        algorithm: Algorithm,
        placement: String,
    },
    /// Leader election needs as many agents as nodes, placed either one per
    /// node or all on one node.
    RequiresDispersedOrRootedStart {
        algorithm: Algorithm,
        placement: String,
        agents: usize,
        nodes: usize,
    },
    /// The BFS tree needs as many agents as nodes, one on each node.
    RequiresDispersedStart {
        algorithm: Algorithm,
        placement: String,
        agents: usize,
        nodes: usize,
    },
    Message(String),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for RunError {}

impl From<crate::GraphGenerationError> for RunError {
    fn from(value: crate::GraphGenerationError) -> Self {
        Self::Graph(value)
    }
}

impl From<crate::PlacementError> for RunError {
    fn from(value: crate::PlacementError) -> Self {
        Self::Placement(value)
    }
}

/// Algorithm implementations consume prepared runs through this interface.
/// The trait deliberately does not prescribe algorithm-local state or traces.
pub trait SimulationRunner: Sync {
    /// Executes exactly one trial.  Implementations must not use wall-clock
    /// time, unordered iteration, or shared mutable state to affect results.
    ///
    /// # Errors
    ///
    /// Returns a configuration, generation, placement, or algorithm error.
    fn run(&self, prepared: &PreparedRun) -> Result<RunResult, RunError>;
}

/// Executes the authoritative Rust implementations shipped in this workspace.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuiltinRunner;

impl SimulationRunner for BuiltinRunner {
    fn run(&self, prepared: &PreparedRun) -> Result<RunResult, RunError> {
        let request = &prepared.request;
        preflight(prepared)?;
        let limit = request
            .round_limit
            .unwrap_or_else(|| request_round_limit(prepared));
        let (termination, metrics, outputs, finish) = match prepared.request.algorithm {
            Algorithm::DropAndFreeze => {
                let result = ccm_algorithms::drop_and_freeze::simulate(
                    &prepared.graph,
                    &prepared.starts,
                    limit,
                )
                .map_err(|error| RunError::Message(error.to_string()))?;
                (result.termination, result.metrics, None, None)
            }
            Algorithm::HelpByScouts => {
                let (result, metrics, _) = ccm_algorithms::help_by_scouts::simulate(
                    &prepared.graph,
                    &prepared.starts,
                    limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(|error| RunError::Message(error.to_string()))?;
                (result.termination, metrics, None, None)
            }
            Algorithm::P1Tree => {
                let (result, metrics, _) = ccm_algorithms::p1tree::simulate(
                    &prepared.graph,
                    &prepared.starts,
                    limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(|error| RunError::Message(error.to_string()))?;
                (result.termination, metrics, None, None)
            }
            Algorithm::RootedAsync => {
                let (result, metrics, _) = ccm_algorithms::rooted_async::simulate(
                    &prepared.graph,
                    &prepared.starts,
                    rooted_async_schedule(request.scheduler, request.seed),
                    limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(|error| RunError::Message(error.to_string()))?;
                (result.termination, metrics, None, None)
            }
            Algorithm::RootedDisp => {
                let (result, metrics, _) = ccm_algorithms::rooted_disp::simulate(
                    &prepared.graph,
                    &prepared.starts,
                    limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(|error| RunError::Message(error.to_string()))?;
                let finish = rooted_finish(&result);
                (result.termination, metrics, None, Some(finish))
            }
            Algorithm::GeneralDisp => {
                let (result, metrics, _) = ccm_algorithms::general_disp::simulate(
                    &prepared.graph,
                    &prepared.starts,
                    limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .map_err(|error| RunError::Message(error.to_string()))?;
                let finish = general_finish(&result);
                (result.termination, metrics, None, Some(finish))
            }
            Algorithm::Rendezvous => return run_rendezvous(prepared),
            Algorithm::RandomWalkDisp | Algorithm::FaultTolerantDisp | Algorithm::DynamicDisp => {
                return run_model_algorithm(prepared, limit)
            }
            Algorithm::LeaderElection => {
                let (termination, metrics, outputs) = run_leader_election(prepared, limit)?;
                (termination, metrics, outputs, None)
            }
            Algorithm::Mis => run_mis(prepared, limit)?,
            Algorithm::MisGeneral => run_mis_general(prepared, limit)?,
            Algorithm::BfsTree => return run_bfs_tree(prepared, limit, RootChoice::Known),
            Algorithm::LeaderElectionBfs => {
                return run_bfs_tree(prepared, limit, RootChoice::Elected)
            }
        };
        let mut row = result_row(prepared, termination, metrics, outputs);
        if let Some(finish) = finish {
            row.final_positions = Some(finish.positions);
            row.settled_agents = Some(finish.settled);
        }
        Ok(row)
    }
}

/// The result row of a finished run, without labels or per-agent memory;
/// rendezvous adds those to it.
fn result_row(
    prepared: &PreparedRun,
    termination: Termination,
    metrics: ComplexityMetrics,
    outputs: Option<Vec<AgentOutput>>,
) -> RunResult {
    let request = &prepared.request;
    RunResult {
        algorithm: request.algorithm,
        algorithm_version: ccm_algorithms::ALGORITHM_VERSION,
        git_commit: option_env!("CCM_GIT_COMMIT").unwrap_or("unknown"),
        graph_family: request.graph.label(),
        port_assignment: port_assignment_label(request.port_assignment),
        placement: request.placement.label(),
        nodes: prepared.graph.node_count(),
        edges: prepared.graph.edge_count(),
        agents: request.agents,
        seed: request.seed,
        starts: prepared.starts.clone(),
        termination,
        metrics,
        scheduler: request.scheduler,
        labels: Vec::new(),
        memory_bits_per_agent: None,
        outputs,
        assumptions: request.assumptions,
        fault_report: FaultReport::default(),
        peak_whiteboard_bits: None,
        final_positions: None,
        settled_agents: None,
    }
}

/// The round limit for a request that sets none.
/// The checks every run makes before it starts, with no simulation: the
/// scheduler the algorithm supports, the assumption axes it is written for,
/// the placement it is defined on and, for `RandomWalkDisp`, the model's own
/// consistency with the graph. `ccm run` and `ccm validate` both go through
/// it, so a request that validates is a request that starts.
///
/// # Errors
///
/// Returns the refusal a run would give.
pub fn preflight(prepared: &PreparedRun) -> Result<(), RunError> {
    let request = &prepared.request;
    if request.algorithm != Algorithm::RootedAsync
        && request.scheduler != SchedulerModel::Synchronous
    {
        return Err(RunError::Message(format!(
            "{} runs only under the synchronous scheduler",
            algorithm_label(request.algorithm)
        )));
    }
    if !runs_under_assumptions(request.algorithm) && !request.assumptions.is_default() {
        return Err(RunError::Message(format!(
            "{} is written for the classic model; only random-walk-disp, fault-tolerant-disp and dynamic-disp run under non-default {}",
            algorithm_label(request.algorithm),
            request.assumptions.non_default_axes().join(", ")
        )));
    }
    check_placement(prepared)?;
    let (graph, starts, model) = (&prepared.graph, &prepared.starts, &request.assumptions);
    let refusal = match request.algorithm {
        Algorithm::RandomWalkDisp => {
            ccm_algorithms::random_walk_disp::preflight(graph, starts, model)
                .err()
                .map(|e| e.to_string())
        }
        Algorithm::FaultTolerantDisp => {
            ccm_algorithms::fault_tolerant_disp::preflight(graph, starts, model)
                .err()
                .map(|e| e.to_string())
        }
        Algorithm::DynamicDisp => ccm_algorithms::dynamic_disp::preflight(graph, starts, model)
            .err()
            .map(|e| e.to_string()),
        _ => None,
    };
    if let Some(message) = refusal {
        return Err(RunError::Message(message));
    }
    Ok(())
}

/// Whether an algorithm is written against the assumption axes, so that it may
/// run under a model that is not the classic one.
#[must_use]
pub const fn runs_under_assumptions(algorithm: Algorithm) -> bool {
    matches!(
        algorithm,
        Algorithm::RandomWalkDisp | Algorithm::FaultTolerantDisp | Algorithm::DynamicDisp
    )
}

fn request_round_limit(prepared: &PreparedRun) -> u64 {
    let request = &prepared.request;
    if request.algorithm == Algorithm::LeaderElection {
        leader_election_round_limit(prepared)
    } else if request.algorithm == Algorithm::Mis {
        // Exactly the bound the paper's analysis gives, for the run's root.
        let root = prepared.starts.first().copied().unwrap_or(NodeId(0));
        ccm_algorithms::mis::round_bound(&prepared.graph, root)
    } else if request.algorithm == Algorithm::MisGeneral {
        mis_general_round_limit(prepared)
    } else if request.algorithm == Algorithm::RandomWalkDisp {
        ccm_algorithms::random_walk_disp::default_round_limit(prepared.graph.node_count())
    } else if request.algorithm == Algorithm::FaultTolerantDisp {
        ccm_algorithms::fault_tolerant_disp::default_round_limit(
            &prepared.graph,
            request.assumptions.faults.count(),
        )
    } else if request.algorithm == Algorithm::DynamicDisp {
        ccm_algorithms::dynamic_disp::default_round_limit(request.agents)
    } else if matches!(
        request.algorithm,
        Algorithm::BfsTree | Algorithm::LeaderElectionBfs
    ) {
        bfs_tree_round_limit(prepared)
    } else {
        default_round_limit(request.algorithm, request.agents)
    }
}

/// Leader election's run, with each agent's output.
fn run_leader_election(
    prepared: &PreparedRun,
    limit: u64,
) -> Result<(Termination, ComplexityMetrics, Option<Vec<AgentOutput>>), RunError> {
    let (result, metrics, _) = ccm_algorithms::leader_election::simulate(
        &prepared.graph,
        &prepared.starts,
        limit,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .map_err(|error| RunError::Message(error.to_string()))?;
    let outputs = result.outputs();
    Ok((result.termination, metrics, outputs))
}

/// The BFS tree's run, with each agent's output and the largest per-agent
/// memory in bits.
fn run_bfs_tree(
    prepared: &PreparedRun,
    limit: u64,
    root: RootChoice,
) -> Result<RunResult, RunError> {
    let (result, metrics, _) = ccm_algorithms::bfs_tree::simulate(
        &prepared.graph,
        &prepared.starts,
        root,
        limit,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .map_err(|error| RunError::Message(error.to_string()))?;
    let outputs = result.outputs();
    Ok(RunResult {
        final_positions: Some(result.agents.iter().map(|agent| agent.node).collect()),
        settled_agents: Some(result.agents.iter().filter(|a| a.home.is_some()).count()),
        memory_bits_per_agent: result.agents.iter().map(|agent| agent.memory_bits).max(),
        ..result_row(prepared, result.termination, metrics, outputs)
    })
}

/// Runs rendezvous with the request's labels, or 1, 2, … when it names none.
/// Without a round limit it gets twice the task's exact limit, so a run that
/// overshoots the limit still finishes and the overshoot shows in the rounds
/// column. Its row carries the labels and the larger agent's peak memory.
fn run_rendezvous(prepared: &PreparedRun) -> Result<RunResult, RunError> {
    use ccm_algorithms::rendezvous;
    let request = &prepared.request;
    let labels = if request.labels.is_empty() {
        rendezvous::default_labels(request.agents)
    } else {
        request.labels.clone()
    };
    let limit = request.round_limit.unwrap_or_else(|| {
        2 * rendezvous::round_bound(prepared.graph.node_count(), &labels).max(1)
    });
    let (result, metrics, _) = rendezvous::simulate(
        &prepared.graph,
        &prepared.starts,
        &labels,
        limit,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .map_err(|error| RunError::Message(error.to_string()))?;
    Ok(RunResult {
        labels,
        memory_bits_per_agent: result.agents.iter().map(|agent| agent.memory_bits).max(),
        ..result_row(prepared, result.termination, metrics, None)
    })
}

fn rooted_finish(result: &ccm_algorithms::rooted_disp::RootedResult) -> Finish {
    use ccm_algorithms::rooted_disp::RootedRole;
    Finish {
        positions: result.agents.iter().map(|agent| agent.node).collect(),
        settled: result
            .agents
            .iter()
            .filter(|agent| !matches!(agent.role, RootedRole::Explorer))
            .count(),
    }
}

/// MIS by agents' run: each agent's colour, and where the agents ended.
fn run_mis(prepared: &PreparedRun, limit: u64) -> Result<MisRun, RunError> {
    let (result, metrics, _) = ccm_algorithms::mis::simulate(
        &prepared.graph,
        &prepared.starts,
        limit,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .map_err(|error| RunError::Message(error.to_string()))?;
    let finish = mis_finish(&result);
    let outputs = result.outputs();
    Ok((result.termination, metrics, outputs, Some(finish)))
}

/// MIS by agents' default round limit from an arbitrary start: the paper bound
/// with `GeneralDisp`'s own default limit for its steps and, since `r*` is not
/// known before the run, the graph's minimum degree for `δ(r*)` (decisions G11
/// and G22 of `docs/mis-general.md`).
#[must_use]
pub fn mis_general_round_limit(prepared: &PreparedRun) -> u64 {
    let graph = &prepared.graph;
    let min_degree = (0..graph.node_count())
        .filter_map(|node| graph.degree(NodeId(u32::try_from(node).unwrap_or(u32::MAX))))
        .min()
        .unwrap_or(0);
    let mut occupied = vec![false; graph.node_count()];
    let distinct_starts = prepared
        .starts
        .iter()
        .filter(|node| !std::mem::replace(&mut occupied[node.index()], true))
        .count();
    ccm_algorithms::mis_general::round_bound(
        graph,
        distinct_starts,
        default_round_limit(Algorithm::GeneralDisp, prepared.request.agents),
        min_degree,
    )
}

/// The run of MIS by agents from an arbitrary start: each agent's colour, and
/// where the agents ended.
fn run_mis_general(prepared: &PreparedRun, limit: u64) -> Result<MisRun, RunError> {
    let (result, metrics, _) = ccm_algorithms::mis_general::simulate(
        &prepared.graph,
        &prepared.starts,
        limit,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .map_err(|error| RunError::Message(error.to_string()))?;
    let finish = Finish {
        positions: result.agents.iter().map(|agent| agent.node).collect(),
        settled: result
            .agents
            .iter()
            .filter(|agent| agent.home.is_some())
            .count(),
    };
    let outputs = result.outputs();
    Ok((result.termination, metrics, outputs, Some(finish)))
}

/// A finished run: how it ended, its metrics, each agent's output and where the
/// agents stand.
type MisRun = (
    Termination,
    ComplexityMetrics,
    Option<Vec<AgentOutput>>,
    Option<Finish>,
);

fn mis_finish(result: &ccm_algorithms::mis::MisResult) -> Finish {
    Finish {
        positions: result.agents.iter().map(|agent| agent.node).collect(),
        settled: result
            .agents
            .iter()
            .filter(|agent| agent.memory.settled)
            .count(),
    }
}

fn general_finish(result: &ccm_algorithms::general_disp::GeneralResult) -> Finish {
    use ccm_algorithms::general_disp::GeneralRole;
    Finish {
        positions: result.agents.iter().map(|agent| agent.node).collect(),
        settled: result
            .agents
            .iter()
            .filter(|agent| matches!(agent.role, GeneralRole::Settler | GeneralRole::Helper))
            .count(),
    }
}

/// The end state of a run that reports where its agents stand.
struct Finish {
    positions: Vec<NodeId>,
    settled: usize,
}

/// Runs an algorithm written against the assumption axes: the randomized walk,
/// crash-tolerant DFS dispersion or dynamic-graph dispersion. Its row records
/// the faults that occurred, the whiteboard bits the run used and where every
/// agent ended.
fn run_model_algorithm(prepared: &PreparedRun, limit: u64) -> Result<RunResult, RunError> {
    use ccm_algorithms::{dynamic_disp, fault_tolerant_disp, random_walk_disp};
    let request = &prepared.request;
    let (graph, starts, model, seed) = (
        &prepared.graph,
        &prepared.starts,
        &request.assumptions,
        request.seed,
    );
    let metrics = ComplexityMetrics::default();
    let message = |error: &dyn std::fmt::Display| RunError::Message(error.to_string());
    let (result, metrics) = match request.algorithm {
        Algorithm::FaultTolerantDisp => {
            fault_tolerant_disp::simulate(graph, starts, model, seed, limit, metrics)
                .map_err(|error| message(&error))?
        }
        Algorithm::DynamicDisp => {
            dynamic_disp::simulate(graph, starts, model, seed, limit, metrics)
                .map_err(|error| message(&error))?
        }
        _ => random_walk_disp::simulate(graph, starts, model, seed, limit, metrics)
            .map_err(|error| message(&error))?,
    };
    Ok(RunResult {
        fault_report: result.faults,
        peak_whiteboard_bits: request
            .assumptions
            .node_memory
            .has_whiteboard()
            .then_some(result.peak_whiteboard_bits),
        final_positions: Some(result.agents.iter().map(|agent| agent.node).collect()),
        settled_agents: Some(result.settled),
        ..result_row(prepared, result.termination, metrics, None)
    })
}

/// The schedule a request asks for, seeded from the run's own seed so a run is
/// reproducible from its CSV row.
#[must_use]
pub fn rooted_async_schedule(
    scheduler: SchedulerModel,
    seed: u64,
) -> ccm_algorithms::rooted_async::Schedule {
    use ccm_algorithms::rooted_async::Schedule;
    match scheduler {
        SchedulerModel::Synchronous => Schedule::Synchronous,
        SchedulerModel::Asynchronous => Schedule::Random { seed },
        SchedulerModel::Interleaved => Schedule::Interleaved { seed },
        SchedulerModel::Starved { agent, period } => Schedule::Starve {
            seed,
            agent: AgentId(agent),
            period,
        },
    }
}

/// Canonical result row emitted by native experiments.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunResult {
    pub algorithm: Algorithm,
    pub algorithm_version: &'static str,
    pub git_commit: &'static str,
    pub graph_family: String,
    pub port_assignment: &'static str,
    pub placement: String,
    pub nodes: usize,
    pub edges: usize,
    pub agents: usize,
    pub seed: u64,
    pub starts: Vec<NodeId>,
    pub termination: Termination,
    pub metrics: ComplexityMetrics,
    pub scheduler: SchedulerModel,
    /// The labels the agents ran with; empty for algorithms without labels.
    pub labels: Vec<u32>,
    /// Peak memory of the most demanding agent, in bits, for the algorithms
    /// that count it per agent (rendezvous).
    pub memory_bits_per_agent: Option<u64>,
    /// Each agent's output, in agent-ID order, for algorithms that compute
    /// one; `None` for the dispersion algorithms, whose result is only where
    /// the agents stand. Not written to the CSV.
    pub outputs: Option<Vec<AgentOutput>>,
    /// The assumption axes the run executed under. Not written to the CSV,
    /// whose columns are fixed; the JSON output carries them.
    pub assumptions: ModelAssumptions,
    /// How many agents were faulty and what became of them.
    pub fault_report: FaultReport,
    /// The most whiteboard bits any node used, when the run had whiteboards.
    pub peak_whiteboard_bits: Option<usize>,
    /// The node each agent ended on, in agent-ID order, for the algorithms
    /// that report it (the dispersion algorithms other than the legacy
    /// baselines). Not written to the CSV; the JSON carries it.
    pub final_positions: Option<Vec<NodeId>>,
    /// How many agents hold a settlement at the end, for the same algorithms.
    pub settled_agents: Option<usize>,
}

impl RunResult {
    #[must_use]
    pub fn empty(prepared: &PreparedRun, termination: Termination) -> Self {
        Self {
            algorithm: prepared.request.algorithm,
            algorithm_version: ccm_algorithms::ALGORITHM_VERSION,
            git_commit: option_env!("CCM_GIT_COMMIT").unwrap_or("unknown"),
            graph_family: prepared.request.graph.label(),
            port_assignment: port_assignment_label(prepared.request.port_assignment),
            placement: prepared.request.placement.label(),
            nodes: prepared.graph.node_count(),
            edges: prepared.graph.edge_count(),
            agents: prepared.request.agents,
            seed: prepared.request.seed,
            starts: prepared.starts.clone(),
            termination,
            metrics: ComplexityMetrics::default(),
            scheduler: prepared.request.scheduler,
            labels: prepared.request.labels.clone(),
            memory_bits_per_agent: None,
            outputs: None,
            assumptions: prepared.request.assumptions,
            fault_report: FaultReport::default(),
            peak_whiteboard_bits: None,
            final_positions: None,
            settled_agents: None,
        }
    }

    #[must_use]
    pub fn completed(&self) -> bool {
        matches!(self.termination, Termination::Completed)
    }
}

#[must_use]
pub const fn port_assignment_label(assignment: PortAssignment) -> &'static str {
    match assignment {
        PortAssignment::Canonical => "canonical",
        PortAssignment::Random => "random",
        PortAssignment::Adversarial => "adversarial",
        PortAssignment::Explicit => "explicit",
    }
}

/// Generates the graph and starts once, before invoking an algorithm.
///
/// # Errors
///
/// Returns an invalid-configuration, graph-generation, or placement error.
pub fn prepare_run(request: RunRequest) -> Result<PreparedRun, RunError> {
    if request.graph.nodes == 0 {
        return Err(RunError::InvalidConfiguration(
            ccm_core::InvalidConfiguration::EmptyGraph,
        ));
    }
    request
        .assumptions
        .validate(request.agents)
        .map_err(RunError::InvalidConfiguration)?;
    if request.agents > request.graph.nodes && !request.assumptions.allow_crowded {
        return Err(RunError::InvalidConfiguration(
            ccm_core::InvalidConfiguration::TooManyAgents {
                agents: request.agents,
                nodes: request.graph.nodes,
            },
        ));
    }
    let graph = generate_graph_with_direction(
        &request.graph,
        request.port_assignment,
        request.seed,
        request.assumptions.direction,
    )?;
    let starts = place_agents(
        graph.node_count(),
        request.agents,
        &request.placement,
        request.seed,
    )?;
    Ok(PreparedRun {
        request,
        graph,
        starts,
    })
}

/// Prepares and executes one deterministic trial.
///
/// # Errors
///
/// Returns a preparation or algorithm error.
pub fn execute_one<R: SimulationRunner>(
    runner: &R,
    request: RunRequest,
) -> Result<RunResult, RunError> {
    let prepared = prepare_run(request)?;
    runner.run(&prepared)
}

/// Executes independent trials in bounded worker groups while preserving input
/// order.  The worker count affects throughput only, never result ordering or
/// per-trial seeds.
///
/// # Panics
///
/// Panics if an algorithm runner panics inside a worker thread. Algorithm
/// errors are returned as row results and do not panic.
pub fn execute_many_parallel<R: SimulationRunner>(
    runner: &R,
    requests: &[RunRequest],
    workers: usize,
) -> Vec<Result<RunResult, RunError>> {
    if requests.is_empty() {
        return Vec::new();
    }
    let worker_count = workers.max(1).min(requests.len());
    let chunk_size = requests.len().div_ceil(worker_count);
    std::thread::scope(|scope| {
        let handles: Vec<_> = requests
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .cloned()
                        .map(|request| execute_one(runner, request))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("experiment worker panicked"))
            .collect()
    })
}

/// Whether an algorithm is defined only for a rooted start. Help-by-Scouts is
/// a legacy baseline that supports rooted placements only (see its module
/// documentation); `P1Tree` and `RootedDisp` implement rooted constructions.
#[must_use]
pub const fn requires_rooted_start(algorithm: Algorithm) -> bool {
    matches!(
        algorithm,
        Algorithm::HelpByScouts
            | Algorithm::P1Tree
            | Algorithm::RootedAsync
            | Algorithm::RootedDisp
            | Algorithm::FaultTolerantDisp
            | Algorithm::Mis
    )
}

/// Refuses a placement the algorithm is not defined for.
///
/// # Errors
///
/// Returns [`RunError::RequiresRootedStart`] when a rooted-only algorithm is
/// given agents on more than one node, and
/// [`RunError::RequiresDispersedOrRootedStart`] when leader election is not
/// given one agent per node, either one on each node or all on one node, and
/// [`RunError::RequiresDispersedStart`] when the BFS tree is not given one
/// agent on each node.
pub fn check_placement(prepared: &PreparedRun) -> Result<(), RunError> {
    let algorithm = prepared.request.algorithm;
    let rooted = prepared.starts.windows(2).all(|pair| pair[0] == pair[1]);
    if algorithm == Algorithm::Mis {
        // The module's own messages, so that native and WASM runs read alike.
        use ccm_algorithms::mis::MisError;
        let nodes = prepared.graph.node_count();
        if prepared.starts.len() != nodes {
            return Err(RunError::Message(
                MisError::AgentCountMismatch {
                    agents: prepared.starts.len(),
                    nodes,
                }
                .to_string(),
            ));
        }
        if !rooted {
            return Err(RunError::Message(MisError::NonRootedStart.to_string()));
        }
    }
    if algorithm == Algorithm::MisGeneral {
        // Any placement, but one agent per node; the module's own message.
        let nodes = prepared.graph.node_count();
        if prepared.starts.len() != nodes {
            return Err(RunError::Message(
                ccm_algorithms::mis_general::MisGeneralError::AgentCountMismatch {
                    agents: prepared.starts.len(),
                    nodes,
                }
                .to_string(),
            ));
        }
    }
    if requires_rooted_start(algorithm) && !rooted {
        return Err(RunError::RequiresRootedStart {
            algorithm,
            placement: prepared.request.placement.label(),
        });
    }
    let nodes = prepared.graph.node_count();
    let mut seen = vec![false; nodes];
    let dispersed = prepared
        .starts
        .iter()
        .all(|node| !std::mem::replace(&mut seen[node.index()], true));
    if matches!(algorithm, Algorithm::BfsTree | Algorithm::LeaderElectionBfs)
        && (prepared.starts.len() != nodes || !dispersed)
    {
        return Err(RunError::RequiresDispersedStart {
            algorithm,
            placement: prepared.request.placement.label(),
            agents: prepared.starts.len(),
            nodes,
        });
    }
    if algorithm == Algorithm::LeaderElection
        && (prepared.starts.len() != nodes || !(dispersed || rooted))
    {
        return Err(RunError::RequiresDispersedOrRootedStart {
            algorithm,
            placement: prepared.request.placement.label(),
            agents: prepared.starts.len(),
            nodes,
        });
    }
    Ok(())
}

/// Leader election's round limit when a request sets none: exactly the
/// election's schedule, `(n − 1) · b · 2Δ` rounds, plus `RootedDisp`'s default
/// limit when it must disperse the agents first.
#[must_use]
pub fn leader_election_round_limit(prepared: &PreparedRun) -> u64 {
    let graph = &prepared.graph;
    let max_degree = (0..graph.node_count())
        .filter_map(|node| graph.degree(NodeId(u32::try_from(node).unwrap_or(u32::MAX))))
        .max()
        .unwrap_or(0);
    let election = ccm_algorithms::leader_election::schedule_rounds(graph.node_count(), max_degree);
    let starts = &prepared.starts;
    let rooted = starts.len() > 1 && starts.windows(2).all(|pair| pair[0] == pair[1]);
    if rooted {
        election.saturating_add(default_round_limit(
            Algorithm::RootedDisp,
            prepared.request.agents,
        ))
    } else {
        election
    }
}

/// The BFS tree's round limit when a request sets none: `n · 2Δ`, which no
/// run reaches, since a run takes `(ecc + 1) · 2Δ` rounds and `ecc ≤ n − 1`;
/// plus the election's `(n − 1) · b · 2Δ` when leader election runs first.
#[must_use]
pub fn bfs_tree_round_limit(prepared: &PreparedRun) -> u64 {
    let graph = &prepared.graph;
    let n = graph.node_count();
    let max_degree = (0..n)
        .filter_map(|node| graph.degree(NodeId(u32::try_from(node).unwrap_or(u32::MAX))))
        .max()
        .unwrap_or(0);
    let ecc_bound = u64::try_from(n.saturating_sub(1)).unwrap_or(u64::MAX);
    let bfs = ccm_algorithms::bfs_tree::schedule_rounds(ecc_bound, max_degree);
    if prepared.request.algorithm == Algorithm::LeaderElectionBfs {
        bfs.saturating_add(ccm_algorithms::leader_election::schedule_rounds(
            n, max_degree,
        ))
    } else {
        bfs
    }
}

/// The round limit used when a request sets none.
///
/// Most algorithms get `40 (k + 1)` rounds. `RootedAsync` counts epochs and
/// needs roughly 40 per agent on grids and random graphs, so it gets
/// `100 (k + 1)`. `GeneralDisp` spends twelve steps per unit and Theorem 2
/// bounds its units by `O(k log² k)`, so it gets `480 k (⌈log2 k⌉ + 1)²`
/// steps: far above any run in its tests, and still finite.
#[must_use]
pub fn default_round_limit(algorithm: Algorithm, agents: usize) -> u64 {
    let k = u64::try_from(agents.max(1)).unwrap_or(u64::MAX);
    match algorithm {
        Algorithm::GeneralDisp => {
            let log = u64::from(k.next_power_of_two().trailing_zeros()) + 1;
            480_u64
                .saturating_mul(k)
                .saturating_mul(log)
                .saturating_mul(log)
        }
        Algorithm::RootedAsync => 100_u64.saturating_mul(k.saturating_add(1)),
        _ => 40_u64.saturating_mul(k.saturating_add(1)),
    }
}

#[must_use]
pub fn algorithm_label(algorithm: Algorithm) -> &'static str {
    match algorithm {
        Algorithm::DropAndFreeze => "drop_and_freeze",
        Algorithm::HelpByScouts => "help_by_scouts",
        Algorithm::P1Tree => "p1tree",
        Algorithm::RootedAsync => "rooted_async",
        Algorithm::RootedDisp => "rooted_disp",
        Algorithm::GeneralDisp => "general_disp",
        Algorithm::LeaderElection => "leader_election",
        Algorithm::Rendezvous => "rendezvous",
        Algorithm::RandomWalkDisp => "random_walk_disp",
        Algorithm::FaultTolerantDisp => "fault_tolerant_disp",
        Algorithm::DynamicDisp => "dynamic_disp",
        Algorithm::Mis => "mis",
        Algorithm::BfsTree => "bfs_tree",
        Algorithm::LeaderElectionBfs => "leader_election_bfs",
        Algorithm::MisGeneral => "mis_general",
    }
}

/// The scheduler, as a CSV value: `synchronous`, `asynchronous`,
/// `interleaved`, or `starved:<agent>:<period>`.
#[must_use]
pub fn scheduler_label(scheduler: SchedulerModel) -> String {
    match scheduler {
        SchedulerModel::Synchronous => "synchronous".to_owned(),
        SchedulerModel::Asynchronous => "asynchronous".to_owned(),
        SchedulerModel::Interleaved => "interleaved".to_owned(),
        SchedulerModel::Starved { agent, period } => format!("starved:{agent}:{period}"),
    }
}

/// What the `rounds` column counts: synchronous rounds, or asynchronous
/// epochs. The two are not comparable, so every row says which it holds.
#[must_use]
pub fn time_unit(scheduler: SchedulerModel) -> &'static str {
    match scheduler {
        SchedulerModel::Synchronous => "round",
        SchedulerModel::Asynchronous
        | SchedulerModel::Interleaved
        | SchedulerModel::Starved { .. } => "epoch",
    }
}

/// Whether an algorithm is written from a paper or preserves the behaviour of
/// this repository's historical code. Kept apart from [`algorithm_label`] so
/// that the label stays a stable key across result files.
#[must_use]
pub fn algorithm_kind(algorithm: Algorithm) -> &'static str {
    match algorithm {
        Algorithm::DropAndFreeze | Algorithm::HelpByScouts => "legacy_baseline",
        Algorithm::P1Tree
        | Algorithm::RootedAsync
        | Algorithm::RootedDisp
        | Algorithm::GeneralDisp
        | Algorithm::LeaderElection
        | Algorithm::Rendezvous
        | Algorithm::FaultTolerantDisp
        | Algorithm::DynamicDisp
        | Algorithm::Mis
        | Algorithm::BfsTree
        | Algorithm::LeaderElectionBfs
        | Algorithm::MisGeneral => "paper",
        Algorithm::RandomWalkDisp => "reference",
    }
}

#[must_use]
pub fn termination_label(termination: &Termination) -> &'static str {
    match termination {
        Termination::Completed => "completed",
        Termination::RoundLimitReached { .. } => "round_limit_reached",
        Termination::InvalidConfiguration(_) => "invalid_configuration",
        Termination::Cancelled => "cancelled",
        Termination::InvariantViolation(_) => "invariant_violation",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GraphFamily;

    struct DeterministicStub;

    impl SimulationRunner for DeterministicStub {
        fn run(&self, prepared: &PreparedRun) -> Result<RunResult, RunError> {
            Ok(RunResult::empty(prepared, Termination::Completed))
        }
    }

    fn request(seed: u64) -> RunRequest {
        RunRequest {
            algorithm: Algorithm::DropAndFreeze,
            graph: GraphSpec::new(GraphFamily::Path, 5),
            port_assignment: PortAssignment::Canonical,
            placement: PlacementSpec::SingleNode { node: NodeId(0) },
            agents: 3,
            seed,
            round_limit: Some(20),
            scheduler: SchedulerModel::Synchronous,
            labels: Vec::new(),
            assumptions: ModelAssumptions::default(),
        }
    }

    #[test]
    fn preparation_is_reproducible() {
        let first = prepare_run(request(7)).unwrap();
        let second = prepare_run(request(7)).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn parallel_execution_preserves_single_run_results_and_order() {
        let requests: Vec<_> = (0..12).map(request).collect();
        let runner = DeterministicStub;
        let sequential: Vec<_> = requests
            .iter()
            .cloned()
            .map(|request| execute_one(&runner, request))
            .collect();
        let parallel = execute_many_parallel(&runner, &requests, 3);
        assert_eq!(parallel, sequential);
    }
}
