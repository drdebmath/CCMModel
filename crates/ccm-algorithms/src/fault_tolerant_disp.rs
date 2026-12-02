//! `FaultTolerantDisp`: crash-tolerant dispersion by a depth-first search that
//! restarts when a crash destroys the search's state.
//!
//! **Literature.** Pattanayak, Sharma and Mandal, *Dispersion of Mobile Robots
//! Tolerating Faults*, ICDCN 2021 Adjunct (WDALFR), doi 10.1145/3427477.3429464.
//! Mobility Matters lists it as the first crash-tolerant dispersion algorithm
//! on arbitrary graphs (variant `crash` of problem `dispersion`): rooted start,
//! `O(f * min(m, k * Delta))` rounds, `O(log(k + Delta))` bits per agent, up to
//! `f <= k` agents crashing at any time. The catalogue describes the mechanism
//! as "a DFS that restarts whenever the agent carrying the traversal state
//! crashes". This module implements that mechanism in the CCM model. The
//! paper's pseudocode was not available while writing it, so the rules below
//! are this module's reading of the catalogue entry, not a transcription.
//!
//! # The model it is written for (enforced by [`preflight`])
//!
//! * a **static, undirected** graph with anonymous nodes and port numbers;
//! * **face-to-face communication** and unique agent IDs;
//! * a **rooted** start: every agent on one node, `k <= n`;
//! * **crash** faults, or none: up to `f <= k` agents halt in place for good.
//!   Byzantine agents lie, and nothing here tolerates a lie, so a Byzantine
//!   model is refused instead of run without a guarantee.
//!
//! # The algorithm
//!
//! The unsettled agents walk as one group and run a depth-first search. The
//! lowest-ID unsettled agent settles on each node that holds no settled
//! agent, and the settled agent keeps the search state of its node: the
//! **epoch** it was last visited in, the port to its DFS parent, and the next
//! port to try. That is `O(log f + log Delta)` bits. The group keeps the epoch
//! and whether it arrived going forward or backtracking, which every member
//! knows because they move together.
//!
//! * Arriving **forward** at a node with no settled agent: settle there.
//! * Arriving forward at a node already visited in this epoch: go back.
//! * Arriving forward at a node whose settled agent is from an older epoch:
//!   adopt it into this epoch's tree without settling anyone (it already holds
//!   an agent), then explore from it.
//! * **Backtracking** into a node with no settled agent (or a stale one): its
//!   settled agent crashed, so the search state is lost. Start a new epoch
//!   from here: this node becomes the root of a fresh search that adopts every
//!   settled node it meets and settles the group on the rest.
//! * A root that has tried every port while agents remain unsettled also
//!   starts a new epoch (a settled agent crashed behind the search).
//!
//! Every node a search reaches that has no settled agent receives one while
//! agents remain unsettled, and a search reaches every node, so the surviving
//! agents end on distinct nodes. Crashes happen in the first rounds, so the
//! number of epochs is at most `f + 2`; each epoch walks every edge at most
//! twice. [`default_round_limit`] uses that bound.

use crate::random_walk_disp::{Role, RoundView, WalkAgent, WalkResult};
use ccm_core::{
    AgentId, AgentIdModel, CommunicationModel, EdgeDirection, EdgeDynamics, FaultModel,
    FaultReport, InvalidConfiguration, Metrics, ModelAssumptions, NodeId, PortGraph, PortId,
    RoundKind, Termination,
};
use core::fmt;

/// Why a run could not start.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FaultTolerantError {
    /// An assumption axis has an invalid value.
    Configuration(InvalidConfiguration),
    /// A start node is not in the graph.
    InvalidStart(NodeId),
    /// A run needs at least one agent.
    NoAgents,
    /// More agents than nodes.
    TooManyAgents { agents: usize, nodes: usize },
    /// The agents do not all start on one node.
    NotRooted,
    /// The algorithm tolerates crashes only.
    ByzantineFaults(FaultModel),
    /// The graph or the model is directed.
    Directed,
    /// The edges change over time.
    NotStatic(EdgeDynamics),
    /// Agents cannot talk face to face.
    NeedsCommunication,
    /// The group is held together by distinct agent IDs.
    NeedsUniqueIds(AgentIdModel),
}

impl fmt::Display for FaultTolerantError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration(error) => write!(f, "invalid assumption: {error:?}"),
            Self::InvalidStart(node) => write!(f, "start node {node:?} is not in the graph"),
            Self::NoAgents => f.write_str("a run needs at least one agent"),
            Self::TooManyAgents { agents, nodes } => write!(
                f,
                "fault-tolerant-disp disperses at most one agent per node: {agents} agents on {nodes} nodes"
            ),
            Self::NotRooted => f.write_str(
                "fault-tolerant-disp (Pattanayak et al. 2021) is a rooted algorithm: \
                 start every agent on one node (--placement single)",
            ),
            Self::ByzantineFaults(model) => write!(
                f,
                "fault-tolerant-disp tolerates crash faults only; it has no guarantee under {}",
                model.label()
            ),
            Self::Directed => f.write_str("fault-tolerant-disp needs an undirected graph"),
            Self::NotStatic(dynamics) => write!(
                f,
                "fault-tolerant-disp needs a static graph, not {}",
                dynamics.label()
            ),
            Self::NeedsCommunication => f.write_str(
                "fault-tolerant-disp needs agents to communicate face to face (comm: local or stronger)",
            ),
            Self::NeedsUniqueIds(model) => write!(
                f,
                "fault-tolerant-disp needs unique agent IDs, not {} ones",
                model.label()
            ),
        }
    }
}

impl std::error::Error for FaultTolerantError {}

/// Checks a run's inputs without starting it: the model preconditions of the
/// algorithm and the consistency of the request.
///
/// # Errors
///
/// Returns the first precondition the request violates.
pub fn preflight(
    graph: &PortGraph,
    starts: &[NodeId],
    model: &ModelAssumptions,
) -> Result<(), FaultTolerantError> {
    let nodes = graph.node_count();
    let agents = starts.len();
    if agents == 0 {
        return Err(FaultTolerantError::NoAgents);
    }
    model
        .validate(agents)
        .map_err(FaultTolerantError::Configuration)?;
    if let Some(&bad) = starts.iter().find(|node| node.index() >= nodes) {
        return Err(FaultTolerantError::InvalidStart(bad));
    }
    if agents > nodes {
        return Err(FaultTolerantError::TooManyAgents { agents, nodes });
    }
    if starts.iter().any(|&node| node != starts[0]) {
        return Err(FaultTolerantError::NotRooted);
    }
    if model.faults.is_byzantine() {
        return Err(FaultTolerantError::ByzantineFaults(model.faults));
    }
    if model.direction == EdgeDirection::Directed || graph.is_directed() {
        return Err(FaultTolerantError::Directed);
    }
    if !model.dynamics.is_static() {
        return Err(FaultTolerantError::NotStatic(model.dynamics));
    }
    if model.communication == CommunicationModel::None {
        return Err(FaultTolerantError::NeedsCommunication);
    }
    if model.agent_ids != AgentIdModel::Unique {
        return Err(FaultTolerantError::NeedsUniqueIds(model.agent_ids));
    }
    Ok(())
}

/// The round limit used when a request sets none: at most `f + 2` epochs, each
/// walking every edge twice, with slack for the settling steps.
#[must_use]
pub fn default_round_limit(graph: &PortGraph, faults: usize) -> u64 {
    let n = u64::try_from(graph.node_count()).unwrap_or(u64::MAX);
    let m = u64::try_from(graph.edge_count()).unwrap_or(u64::MAX);
    let epochs = u64::try_from(faults).unwrap_or(u64::MAX).saturating_add(2);
    epochs
        .saturating_mul(2_u64.saturating_mul(m).saturating_add(n).saturating_add(4))
        .saturating_add(16)
}

/// The search state a settled agent keeps for its node.
#[derive(Clone, Copy, Debug, Default)]
struct NodeState {
    epoch: u32,
    /// The port to the DFS parent; `None` at a root.
    parent: Option<PortId>,
    /// The next port to try.
    next: u16,
}

/// How the group arrived where it stands.
#[derive(Clone, Copy, Debug)]
enum Phase {
    /// By an unexplored port, arriving on `arrival` (`None` at the very root).
    Forward { arrival: Option<PortId> },
    /// Back from a child.
    Back,
}

struct Search<'g> {
    graph: &'g PortGraph,
    position: Vec<NodeId>,
    settled: Vec<bool>,
    role: Vec<Role>,
    state: Vec<NodeState>,
    /// The live honest settled agent on each node.
    holder: Vec<Option<usize>>,
    epoch: u32,
    phase: Phase,
}

/// Runs the algorithm for at most `limit` rounds.
///
/// # Errors
///
/// Returns the precondition the request violates, see [`preflight`].
pub fn simulate<M: Metrics>(
    graph: &PortGraph,
    starts: &[NodeId],
    model: &ModelAssumptions,
    seed: u64,
    limit: u64,
    metrics: M,
) -> Result<(WalkResult, M), FaultTolerantError> {
    simulate_observed(graph, starts, model, seed, limit, metrics, &mut |_| {})
}

/// [`simulate`], calling `observer` with the state before the first round and
/// after each round. The observer cannot change the run.
///
/// # Errors
///
/// As [`simulate`].
pub fn simulate_observed<M: Metrics>(
    graph: &PortGraph,
    starts: &[NodeId],
    model: &ModelAssumptions,
    seed: u64,
    limit: u64,
    mut metrics: M,
    observer: &mut dyn FnMut(&RoundView<'_>),
) -> Result<(WalkResult, M), FaultTolerantError> {
    preflight(graph, starts, model)?;
    let agents = starts.len();
    let faulty = if model.faults.is_crash() {
        model.faults.faulty_agents(agents, seed)
    } else {
        Vec::new()
    };
    let mut search = Search::new(graph, starts);
    let mut crashed = 0;
    let mut rounds = 0;
    search.observe(0, observer);
    let termination = loop {
        if search.pending() == 0 {
            break Termination::Completed;
        }
        if rounds >= limit {
            break Termination::RoundLimitReached { limit };
        }
        rounds += 1;
        metrics.macro_round();
        metrics.logical_rounds(RoundKind::Movement, 1);
        for agent in &faulty {
            let index = agent.index();
            if search.role[index] == Role::Honest
                && ccm_core::FaultModel::crash_round(*agent, seed) == rounds
            {
                search.crash(index);
                crashed += 1;
            }
        }
        if search.pending() > 0 {
            search.step(&mut metrics);
        }
        metrics.observe_state(search.pending(), 0, search.settled_count());
        search.observe(rounds, observer);
    };
    let result = WalkResult {
        termination,
        agents: (0..agents)
            .map(|index| WalkAgent {
                id: AgentId(u32::try_from(index).unwrap_or(u32::MAX)),
                node: search.position[index],
                settled: search.settled[index],
                role: search.role[index],
            })
            .collect(),
        rounds,
        faults: FaultReport {
            configured: faulty.len(),
            crashed,
            byzantine: 0,
        },
        peak_whiteboard_bits: 0,
        settled: search.settled_count(),
    };
    Ok((result, metrics))
}

impl<'g> Search<'g> {
    fn new(graph: &'g PortGraph, starts: &[NodeId]) -> Self {
        let agents = starts.len();
        Self {
            graph,
            position: starts.to_vec(),
            settled: vec![false; agents],
            role: vec![Role::Honest; agents],
            state: vec![NodeState::default(); agents],
            holder: vec![None; graph.node_count()],
            epoch: 0,
            phase: Phase::Forward { arrival: None },
        }
    }

    fn observe(&self, round: u64, observer: &mut dyn FnMut(&RoundView<'_>)) {
        observer(&RoundView {
            round,
            positions: &self.position,
            settled: &self.settled,
            roles: &self.role,
            boards: &[],
        });
    }

    /// Honest agents that are alive and not settled.
    fn pending(&self) -> usize {
        (0..self.position.len())
            .filter(|&agent| self.role[agent] == Role::Honest && !self.settled[agent])
            .count()
    }

    fn settled_count(&self) -> usize {
        self.settled.iter().filter(|&&settled| settled).count()
    }

    /// A crash: the agent halts in place. A settled agent takes its node's
    /// search state with it.
    fn crash(&mut self, agent: usize) {
        self.role[agent] = Role::Crashed;
        if self.settled[agent] {
            self.settled[agent] = false;
            let node = self.position[agent].index();
            if self.holder[node] == Some(agent) {
                self.holder[node] = None;
            }
        }
    }

    /// The lowest-ID agent of the group.
    fn leader(&self) -> Option<usize> {
        (0..self.position.len())
            .find(|&agent| self.role[agent] == Role::Honest && !self.settled[agent])
    }

    fn settle<M: Metrics>(&mut self, leader: usize, parent: Option<PortId>, metrics: &mut M) {
        self.settled[leader] = true;
        self.holder[self.position[leader].index()] = Some(leader);
        self.state[leader] = NodeState {
            epoch: self.epoch,
            parent,
            next: 0,
        };
        metrics.settlement();
    }

    /// One round of the group: handle the arrival, then take one edge.
    fn step<M: Metrics>(&mut self, metrics: &mut M) {
        let Some(leader) = self.leader() else { return };
        let node = self.position[leader];
        let here = self.holder[node.index()];
        let keeper = match (self.phase, here) {
            (Phase::Forward { arrival }, None) => {
                self.settle(leader, arrival, metrics);
                leader
            }
            (Phase::Forward { arrival }, Some(keeper)) => {
                if self.state[keeper].epoch == self.epoch {
                    let Some(back) = arrival else {
                        // The search's own root: explore it.
                        return self.explore(keeper, node, metrics);
                    };
                    // Already visited in this epoch: bounce back.
                    return self.move_group(node, back, Phase::Back, metrics);
                }
                // A settled agent of an older epoch: adopt its node.
                self.state[keeper] = NodeState {
                    epoch: self.epoch,
                    parent: arrival,
                    next: 0,
                };
                keeper
            }
            (Phase::Back, Some(keeper)) if self.state[keeper].epoch == self.epoch => keeper,
            (Phase::Back, here) => {
                // The state of this node was lost with a crash: this node
                // becomes the root of a new epoch.
                self.epoch += 1;
                if let Some(keeper) = here {
                    self.state[keeper] = NodeState {
                        epoch: self.epoch,
                        parent: None,
                        next: 0,
                    };
                    keeper
                } else {
                    self.settle(leader, None, metrics);
                    leader
                }
            }
        };
        if self.pending() == 0 {
            return;
        }
        self.explore(keeper, node, metrics);
    }

    /// Takes the next unexplored port of `node`, or goes back to the parent, or
    /// (at a root with agents left) starts a new epoch.
    fn explore<M: Metrics>(&mut self, keeper: usize, node: NodeId, metrics: &mut M) {
        let degree = self.graph.degree(node).unwrap_or(0);
        for _ in 0..2 {
            let state = &mut self.state[keeper];
            while state.next < degree && Some(PortId(state.next)) == state.parent {
                state.next += 1;
            }
            if state.next < degree {
                let port = PortId(state.next);
                state.next += 1;
                return self.move_group(node, port, Phase::Forward { arrival: None }, metrics);
            }
            if let Some(parent) = state.parent {
                return self.move_group(node, parent, Phase::Back, metrics);
            }
            // A root that has tried every port: a settled agent crashed
            // behind the search. Search again.
            self.epoch += 1;
            self.state[keeper] = NodeState {
                epoch: self.epoch,
                parent: None,
                next: 0,
            };
        }
    }

    /// Moves every unsettled agent through `port`. For a forward move the
    /// arrival port is the far end's port of the edge.
    fn move_group<M: Metrics>(
        &mut self,
        from: NodeId,
        port: PortId,
        phase: Phase,
        metrics: &mut M,
    ) {
        let Some(edge) = self.graph.traverse(from, port) else {
            return;
        };
        let mut moved: usize = 0;
        for agent in 0..self.position.len() {
            if self.role[agent] == Role::Honest && !self.settled[agent] {
                self.position[agent] = edge.neighbor;
                moved += 1;
            }
        }
        metrics.agent_moves(u64::try_from(moved).unwrap_or(u64::MAX));
        metrics.group_move(moved);
        self.phase = match phase {
            Phase::Forward { .. } => Phase::Forward {
                arrival: Some(edge.remote_port),
            },
            Phase::Back => {
                metrics.backtrack();
                Phase::Back
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccm_core::{ComplexityMetrics, NoMetrics};

    fn graph(nodes: usize, edges: &[(u32, u32)]) -> PortGraph {
        let pairs: Vec<(NodeId, NodeId)> =
            edges.iter().map(|&(a, b)| (NodeId(a), NodeId(b))).collect();
        PortGraph::from_undirected_edges(nodes, &pairs).unwrap()
    }

    fn path(nodes: u32) -> PortGraph {
        let edges: Vec<(u32, u32)> = (0..nodes - 1).map(|i| (i, i + 1)).collect();
        graph(nodes as usize, &edges)
    }

    fn crash_model(count: usize) -> ModelAssumptions {
        ModelAssumptions {
            faults: FaultModel::Crash { count },
            ..ModelAssumptions::default()
        }
    }

    fn rooted(agents: usize) -> Vec<NodeId> {
        vec![NodeId(0); agents]
    }

    /// Whether the honest, live agents sit alone on their nodes.
    fn honest_dispersed(result: &WalkResult) -> bool {
        let mut nodes: Vec<NodeId> = result
            .agents
            .iter()
            .filter(|agent| agent.role == Role::Honest)
            .map(|agent| agent.node)
            .collect();
        let total = nodes.len();
        nodes.sort_unstable();
        nodes.dedup();
        nodes.len() == total
            && result
                .agents
                .iter()
                .filter(|agent| agent.role == Role::Honest)
                .all(|agent| agent.settled)
    }

    #[test]
    fn fault_free_run_is_a_plain_dfs_dispersion() {
        let graph = path(6);
        let (result, metrics) = simulate(
            &graph,
            &rooted(6),
            &ModelAssumptions::default(),
            1,
            default_round_limit(&graph, 0),
            ComplexityMetrics::default(),
        )
        .unwrap();
        assert_eq!(result.termination, Termination::Completed);
        assert!(honest_dispersed(&result));
        assert_eq!(metrics.settlements, 6);
        assert_eq!(result.faults.crashed, 0);
    }

    #[test]
    fn single_agent_settles_at_once() {
        let graph = path(3);
        let (result, _) = simulate(
            &graph,
            &rooted(1),
            &ModelAssumptions::default(),
            1,
            10,
            NoMetrics,
        )
        .unwrap();
        assert_eq!(result.termination, Termination::Completed);
        assert_eq!(result.rounds, 1);
    }

    #[test]
    fn survivors_disperse_despite_crashes_on_many_graphs_and_seeds() {
        let graphs = [
            path(9),
            graph(
                8,
                &[
                    (0, 1),
                    (1, 2),
                    (2, 3),
                    (3, 4),
                    (4, 5),
                    (5, 6),
                    (6, 7),
                    (7, 0),
                    (0, 4),
                    (2, 6),
                ],
            ),
            graph(
                7,
                &[
                    (0, 1),
                    (0, 2),
                    (0, 3),
                    (1, 4),
                    (2, 5),
                    (3, 6),
                    (4, 5),
                    (5, 6),
                ],
            ),
        ];
        for graph in &graphs {
            let n = graph.node_count();
            for agents in 2..=n {
                for faults in 1..=agents {
                    for seed in 0..40 {
                        let model = crash_model(faults);
                        let (result, _) = simulate(
                            graph,
                            &rooted(agents),
                            &model,
                            seed,
                            default_round_limit(graph, faults),
                            NoMetrics,
                        )
                        .unwrap();
                        assert_eq!(
                            result.termination,
                            Termination::Completed,
                            "n={n} k={agents} f={faults} seed={seed}"
                        );
                        assert!(
                            honest_dispersed(&result),
                            "n={n} k={agents} f={faults} seed={seed}: {result:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_crash_behind_the_search_forces_a_restart_and_is_repaired() {
        // On a path the search runs straight down; crashing the agent settled
        // at the root loses the state the backtrack would need.
        let graph = path(12);
        let mut restarts_seen = false;
        for seed in 0..200 {
            let model = crash_model(3);
            let (result, metrics) = simulate(
                &graph,
                &rooted(12),
                &model,
                seed,
                default_round_limit(&graph, 3),
                ComplexityMetrics::default(),
            )
            .unwrap();
            assert_eq!(result.termination, Termination::Completed, "seed {seed}");
            assert!(honest_dispersed(&result), "seed {seed}");
            // Settling more often than agents survive means a crashed settler
            // was replaced.
            restarts_seen |= metrics.settlements > 12 - result.faults.crashed as u64;
        }
        assert!(restarts_seen, "no seed crashed a settled agent");
    }

    #[test]
    fn rounds_stay_within_the_documented_bound() {
        let graph = path(10);
        for seed in 0..60 {
            let model = crash_model(4);
            let limit = default_round_limit(&graph, 4);
            let (result, _) =
                simulate(&graph, &rooted(10), &model, seed, limit, NoMetrics).unwrap();
            assert_eq!(result.termination, Termination::Completed);
            assert!(result.rounds <= limit);
        }
    }

    #[test]
    fn every_agent_crashing_completes_with_nobody_left() {
        let graph = path(4);
        let model = crash_model(3);
        let (result, _) = simulate(&graph, &rooted(3), &model, 5, 200, NoMetrics).unwrap();
        assert_eq!(result.termination, Termination::Completed);
    }

    #[test]
    fn runs_are_deterministic() {
        let graph = path(8);
        let model = crash_model(2);
        let a = simulate(&graph, &rooted(8), &model, 9, 400, NoMetrics)
            .unwrap()
            .0;
        let b = simulate(&graph, &rooted(8), &model, 9, 400, NoMetrics)
            .unwrap()
            .0;
        assert_eq!(a, b);
    }

    #[test]
    fn preflight_refuses_what_the_paper_does_not_cover() {
        let graph = path(5);
        let ok = rooted(3);
        let base = ModelAssumptions::default();
        assert!(preflight(&graph, &ok, &base).is_ok());
        assert_eq!(
            preflight(&graph, &[NodeId(0), NodeId(1), NodeId(0)], &base),
            Err(FaultTolerantError::NotRooted)
        );
        assert_eq!(
            preflight(&graph, &rooted(6), &base),
            Err(FaultTolerantError::TooManyAgents {
                agents: 6,
                nodes: 5
            })
        );
        assert_eq!(
            preflight(&graph, &[], &base),
            Err(FaultTolerantError::NoAgents)
        );
        let byzantine = ModelAssumptions {
            faults: FaultModel::WeakByzantine { count: 1 },
            ..base
        };
        assert!(matches!(
            preflight(&graph, &ok, &byzantine),
            Err(FaultTolerantError::ByzantineFaults(_))
        ));
        let dynamic = ModelAssumptions {
            dynamics: EdgeDynamics::OneIntervalConnected,
            ..base
        };
        assert!(matches!(
            preflight(&graph, &ok, &dynamic),
            Err(FaultTolerantError::NotStatic(_))
        ));
        let silent = ModelAssumptions {
            communication: CommunicationModel::None,
            ..base
        };
        assert_eq!(
            preflight(&graph, &ok, &silent),
            Err(FaultTolerantError::NeedsCommunication)
        );
        let anonymous = ModelAssumptions {
            agent_ids: AgentIdModel::Anonymous,
            ..base
        };
        assert!(matches!(
            preflight(&graph, &ok, &anonymous),
            Err(FaultTolerantError::NeedsUniqueIds(_))
        ));
        let directed = ModelAssumptions {
            direction: EdgeDirection::Directed,
            ..base
        };
        assert_eq!(
            preflight(&graph, &ok, &directed),
            Err(FaultTolerantError::Directed)
        );
        assert!(matches!(
            preflight(&graph, &[NodeId(9)], &base),
            Err(FaultTolerantError::InvalidStart(_))
        ));
        // simulate refuses the same way, before any round.
        assert!(simulate(&graph, &ok, &byzantine, 1, 10, NoMetrics).is_err());
    }

    #[test]
    fn the_observer_sees_the_start_and_every_round() {
        let graph = path(5);
        let mut frames = Vec::new();
        let (result, _) = simulate_observed(
            &graph,
            &rooted(5),
            &ModelAssumptions::default(),
            1,
            100,
            NoMetrics,
            &mut |view| frames.push(view.round),
        )
        .unwrap();
        assert_eq!(frames.first(), Some(&0));
        assert_eq!(frames.last(), Some(&result.rounds));
        assert_eq!(frames.len() as u64, result.rounds + 1);
    }
}
