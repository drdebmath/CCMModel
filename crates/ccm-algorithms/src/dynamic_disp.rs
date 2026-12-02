//! `DynamicDisp`: dispersion on a 1-interval connected dynamic graph with
//! global communication and 1-neighbourhood knowledge, one new node per round.
//!
//! **Literature.** Kshemkalyani, Molla and Sharma, *Efficient Dispersion of
//! Mobile Robots on Dynamic Graphs*, ICDCS 2020, doi 10.1109/ICDCS47774.2020.00100.
//! Mobility Matters lists it under variant `dynamic-global` of problem
//! `dispersion`: with global communication plus 1-neighbourhood knowledge the
//! problem is solvable on 1-interval connected graphs in `Theta(k)` rounds and
//! `Theta(log k)` bits, while with only local communication it is impossible
//! for `k >= 5`, even with 1-neighbourhood knowledge and unbounded memory.
//! Without 1-neighbourhood knowledge it is impossible for `k >= 3` even with
//! global communication. The paper's pseudocode was not available while
//! writing this module: the settings, the guarantee and the impossibility
//! preconditions are the paper's (as recorded in the catalogue), and the move
//! rule below is this module's own realisation of the progress argument, not a
//! transcription of the paper.
//!
//! # The model it is written for (enforced by [`preflight`])
//!
//! * **global communication**: every agent knows every agent's node and ID;
//! * **1-neighbourhood knowledge** (`node-ids: labelled`): an agent knows the
//!   labels of the nodes at the far end of its node's edges that are present
//!   this round, so all agents together know every present edge that touches
//!   an occupied node;
//! * a **static or 1-interval connected** undirected graph, connected in every
//!   round (a periodic graph can be disconnected in every round, and is
//!   refused);
//! * unique agent IDs, no faults, `k <= n`, any initial placement.
//!
//! # The algorithm
//!
//! Every round all agents compute the same plan from what they all know. If
//! every node holds at most one agent, nobody moves. Otherwise search the
//! present edges from the nodes holding two or more agents, through occupied
//! nodes only, until the first empty node `w` is met, at the smallest
//! distance, breaking ties by node and port order. Because the round's graph is
//! connected and some node is crowded while some node is empty, the search
//! succeeds. Along the path `p0, p1, ..., pt, w` from a crowded node `p0`,
//! every `p_i` sends one agent to `p_{i+1}` (the highest ID at `p0`, the lone
//! agent at `p1..pt`: an interior node is never crowded, or the search would
//! have started there). Each interior node loses one agent and gains one, `p0`
//! keeps at least one, and `w` gains one: **the set of occupied nodes grows by
//! exactly one every round and never shrinks**. So dispersion is reached in
//! `k - (initially occupied nodes) <= k - 1` rounds whatever the adversary
//! does, which matches the `Omega(k)` lower bound the paper proves on a tree
//! of constant dynamic diameter.

use crate::random_walk_disp::{Role, RoundView, WalkAgent, WalkResult};
use ccm_core::{
    AgentId, AgentIdModel, CommunicationModel, EdgeDirection, EdgeDynamics, FaultModel,
    FaultReport, InvalidConfiguration, Metrics, ModelAssumptions, NodeId, NodeIdModel, PortGraph,
    PortId, RoundKind, Termination,
};
use core::fmt;
use std::collections::VecDeque;

/// Why a run could not start.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DynamicError {
    /// An assumption axis has an invalid value.
    Configuration(InvalidConfiguration),
    /// A start node is not in the graph.
    InvalidStart(NodeId),
    /// A run needs at least one agent.
    NoAgents,
    /// More agents than nodes.
    TooManyAgents { agents: usize, nodes: usize },
    /// The graph or the model is directed.
    Directed,
    /// The base graph is not connected, so no round can be.
    NotConnected,
    /// Edges change in a way that does not keep every round connected.
    NotConnectedEveryRound(EdgeDynamics),
    /// Only global communication makes the problem solvable.
    NeedsGlobalCommunication(CommunicationModel),
    /// Without 1-neighbourhood knowledge the problem is impossible for `k >= 3`.
    NeedsNeighbourhoodKnowledge,
    /// Agents are told apart by their IDs.
    NeedsUniqueIds(AgentIdModel),
    /// The algorithm has no guarantee when agents fail.
    Faults(FaultModel),
}

impl fmt::Display for DynamicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration(error) => write!(f, "invalid assumption: {error:?}"),
            Self::InvalidStart(node) => write!(f, "start node {node:?} is not in the graph"),
            Self::NoAgents => f.write_str("a run needs at least one agent"),
            Self::TooManyAgents { agents, nodes } => write!(
                f,
                "dynamic-disp disperses at most one agent per node: {agents} agents on {nodes} nodes"
            ),
            Self::Directed => f.write_str("dynamic-disp needs an undirected graph"),
            Self::NotConnected => f.write_str("dynamic-disp needs a connected graph"),
            Self::NotConnectedEveryRound(dynamics) => write!(
                f,
                "dynamic-disp needs a graph that is connected in every round (static or \
                 1-interval), not {}: dispersion is impossible for k >= 3 on graphs that are \
                 only connected over time",
                dynamics.label()
            ),
            Self::NeedsGlobalCommunication(comm) => write!(
                f,
                "dynamic-disp needs global communication, not {}: with local communication \
                 dispersion on 1-interval connected graphs is impossible for k >= 5 \
                 (Kshemkalyani, Molla, Sharma 2020)",
                comm.label()
            ),
            Self::NeedsNeighbourhoodKnowledge => f.write_str(
                "dynamic-disp needs 1-neighbourhood knowledge (--node-ids labelled): without it \
                 dispersion is impossible for k >= 3 even with global communication",
            ),
            Self::NeedsUniqueIds(model) => write!(
                f,
                "dynamic-disp needs unique agent IDs, not {} ones",
                model.label()
            ),
            Self::Faults(model) => write!(
                f,
                "dynamic-disp is analysed without faults; it has no guarantee under {}",
                model.label()
            ),
        }
    }
}

impl std::error::Error for DynamicError {}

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
) -> Result<(), DynamicError> {
    let nodes = graph.node_count();
    let agents = starts.len();
    if agents == 0 {
        return Err(DynamicError::NoAgents);
    }
    model
        .validate(agents)
        .map_err(DynamicError::Configuration)?;
    if let Some(&bad) = starts.iter().find(|node| node.index() >= nodes) {
        return Err(DynamicError::InvalidStart(bad));
    }
    if agents > nodes {
        return Err(DynamicError::TooManyAgents { agents, nodes });
    }
    if model.direction == EdgeDirection::Directed || graph.is_directed() {
        return Err(DynamicError::Directed);
    }
    if !graph.is_weakly_connected() {
        return Err(DynamicError::NotConnected);
    }
    if matches!(model.dynamics, EdgeDynamics::Periodic { .. }) {
        return Err(DynamicError::NotConnectedEveryRound(model.dynamics));
    }
    if model.communication != CommunicationModel::Global {
        return Err(DynamicError::NeedsGlobalCommunication(model.communication));
    }
    if model.node_ids != NodeIdModel::Labelled {
        return Err(DynamicError::NeedsNeighbourhoodKnowledge);
    }
    if model.agent_ids != AgentIdModel::Unique {
        return Err(DynamicError::NeedsUniqueIds(model.agent_ids));
    }
    if model.faults != FaultModel::None {
        return Err(DynamicError::Faults(model.faults));
    }
    Ok(())
}

/// The round limit used when a request sets none: the algorithm needs at most
/// `k - 1` rounds, so `k + 8` is already slack.
#[must_use]
pub fn default_round_limit(agents: usize) -> u64 {
    u64::try_from(agents).unwrap_or(u64::MAX).saturating_add(8)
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
) -> Result<(WalkResult, M), DynamicError> {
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
) -> Result<(WalkResult, M), DynamicError> {
    preflight(graph, starts, model)?;
    let agents = starts.len();
    let mut position = starts.to_vec();
    let mut occupied = occupancy(graph.node_count(), &position);
    let roles = vec![Role::Honest; agents];
    let mut rounds = 0;
    let mut settled = alone(&position, &occupied);
    observe(0, &position, &settled, &roles, observer);
    let termination = loop {
        if occupied.iter().all(|&count| count <= 1) {
            break Termination::Completed;
        }
        if rounds >= limit {
            break Termination::RoundLimitReached { limit };
        }
        rounds += 1;
        metrics.macro_round();
        metrics.logical_rounds(RoundKind::Movement, 1);
        let snapshot = model.dynamics.snapshot(graph, seed, rounds);
        let path = augmenting_path(graph, &snapshot, &occupied);
        // Everyone computed the same path; the movers go together.
        let mut moves: Vec<(usize, NodeId)> = Vec::new();
        for &(node, port) in &path {
            let Some(edge) = snapshot.traverse(node, port) else {
                continue;
            };
            // At the crowded start the highest ID leaves; elsewhere the node
            // holds a single agent.
            if let Some(agent) = (0..agents).rev().find(|&agent| position[agent] == node) {
                moves.push((agent, edge.neighbor));
            }
        }
        metrics.agent_moves(moves.len() as u64);
        for (agent, to) in moves {
            position[agent] = to;
        }
        occupied = occupancy(graph.node_count(), &position);
        settled = alone(&position, &occupied);
        metrics.observe_state(
            occupied.iter().map(|&c| c.saturating_sub(1)).sum(),
            0,
            occupied.iter().filter(|&&c| c == 1).count(),
        );
        observe(rounds, &position, &settled, &roles, observer);
    };
    for _ in 0..settled.iter().filter(|&&s| s).count() {
        metrics.settlement();
    }
    let result = WalkResult {
        termination,
        agents: (0..agents)
            .map(|index| WalkAgent {
                id: AgentId(u32::try_from(index).unwrap_or(u32::MAX)),
                node: position[index],
                settled: settled[index],
                role: Role::Honest,
            })
            .collect(),
        rounds,
        faults: FaultReport::default(),
        peak_whiteboard_bits: 0,
        settled: settled.iter().filter(|&&s| s).count(),
    };
    Ok((result, metrics))
}

fn observe(
    round: u64,
    position: &[NodeId],
    settled: &[bool],
    roles: &[Role],
    observer: &mut dyn FnMut(&RoundView<'_>),
) {
    observer(&RoundView {
        round,
        positions: position,
        settled,
        roles,
        boards: &[],
    });
}

fn occupancy(nodes: usize, position: &[NodeId]) -> Vec<usize> {
    let mut count = vec![0; nodes];
    for node in position {
        count[node.index()] += 1;
    }
    count
}

/// An agent counts as settled while it stands alone on its node.
fn alone(position: &[NodeId], occupied: &[usize]) -> Vec<bool> {
    position
        .iter()
        .map(|node| occupied[node.index()] == 1)
        .collect()
}

/// The shortest path, through occupied nodes, from a crowded node to an empty
/// one over this round's present edges: for each node on the path but the
/// last, the port it sends one agent through. Empty only when no empty node is
/// reachable, which a connected round never allows while some node is crowded.
///
/// Every edge it looks at touches an occupied node, so it uses exactly what
/// global communication plus 1-neighbourhood knowledge gives the agents.
fn augmenting_path(
    graph: &PortGraph,
    snapshot: &ccm_core::Snapshot<'_>,
    occupied: &[usize],
) -> Vec<(NodeId, PortId)> {
    let nodes = graph.node_count();
    // For each reached node: the node and port it was reached through.
    let mut via: Vec<Option<(NodeId, PortId)>> = vec![None; nodes];
    let mut seen = vec![false; nodes];
    let mut queue = VecDeque::new();
    for node in 0..nodes {
        if occupied[node] >= 2 {
            seen[node] = true;
            queue.push_back(NodeId(u32::try_from(node).unwrap_or(u32::MAX)));
        }
    }
    while let Some(node) = queue.pop_front() {
        for port in snapshot.present_ports(node) {
            let Some(edge) = snapshot.traverse(node, port) else {
                continue;
            };
            let next = edge.neighbor;
            if seen[next.index()] {
                continue;
            }
            seen[next.index()] = true;
            via[next.index()] = Some((node, port));
            if occupied[next.index()] == 0 {
                let mut path = Vec::new();
                let mut at = next;
                while let Some((from, through)) = via[at.index()] {
                    path.push((from, through));
                    at = from;
                }
                path.reverse();
                return path;
            }
            queue.push_back(next);
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccm_core::{ComplexityMetrics, NoMetrics};

    fn model() -> ModelAssumptions {
        ModelAssumptions {
            dynamics: EdgeDynamics::OneIntervalConnected,
            communication: CommunicationModel::Global,
            node_ids: NodeIdModel::Labelled,
            ..ModelAssumptions::default()
        }
    }

    fn graph(nodes: usize, edges: &[(u32, u32)]) -> PortGraph {
        let pairs: Vec<(NodeId, NodeId)> =
            edges.iter().map(|&(a, b)| (NodeId(a), NodeId(b))).collect();
        PortGraph::from_undirected_edges(nodes, &pairs).unwrap()
    }

    fn path(nodes: u32) -> PortGraph {
        let edges: Vec<(u32, u32)> = (0..nodes - 1).map(|i| (i, i + 1)).collect();
        graph(nodes as usize, &edges)
    }

    fn complete(nodes: u32) -> PortGraph {
        let mut edges = Vec::new();
        for a in 0..nodes {
            for b in a + 1..nodes {
                edges.push((a, b));
            }
        }
        graph(nodes as usize, &edges)
    }

    fn dispersed(result: &WalkResult) -> bool {
        let mut nodes: Vec<NodeId> = result.agents.iter().map(|agent| agent.node).collect();
        nodes.sort_unstable();
        nodes.dedup();
        nodes.len() == result.agents.len()
    }

    #[test]
    fn rooted_dispersion_takes_exactly_k_minus_one_rounds() {
        for (graph, agents) in [(path(9), 9), (complete(7), 7), (path(12), 5)] {
            for seed in 0..30 {
                let (result, metrics) = simulate(
                    &graph,
                    &vec![NodeId(0); agents],
                    &model(),
                    seed,
                    default_round_limit(agents),
                    ComplexityMetrics::default(),
                )
                .unwrap();
                assert_eq!(result.termination, Termination::Completed);
                assert!(dispersed(&result));
                assert_eq!(result.rounds, agents as u64 - 1, "seed {seed}");
                assert_eq!(result.settled, agents);
                assert_eq!(metrics.agent_moves, metrics.edge_traversals);
            }
        }
    }

    #[test]
    fn occupied_nodes_grow_by_one_every_round_whatever_the_adversary_does() {
        let graph = graph(
            9,
            &[
                (0, 1),
                (1, 2),
                (2, 3),
                (3, 4),
                (4, 5),
                (5, 6),
                (6, 7),
                (7, 8),
                (8, 0),
                (0, 4),
                (2, 6),
                (1, 7),
            ],
        );
        for seed in 0..40 {
            let starts: Vec<NodeId> = [0, 0, 0, 3, 3, 5, 5, 5, 8].map(NodeId).to_vec();
            let mut occupied_counts = Vec::new();
            let (result, _) = simulate_observed(
                &graph,
                &starts,
                &model(),
                seed,
                50,
                NoMetrics,
                &mut |view| {
                    let mut nodes: Vec<u32> = view.positions.iter().map(|n| n.0).collect();
                    nodes.sort_unstable();
                    nodes.dedup();
                    occupied_counts.push(nodes.len());
                },
            )
            .unwrap();
            assert_eq!(result.termination, Termination::Completed);
            assert!(dispersed(&result));
            assert!(occupied_counts.windows(2).all(|w| w[1] == w[0] + 1));
            assert_eq!(result.rounds, 9 - occupied_counts[0] as u64);
        }
    }

    #[test]
    fn static_graphs_are_covered_too() {
        let mut model = model();
        model.dynamics = EdgeDynamics::Static;
        let (result, _) = simulate(&path(8), &[NodeId(3); 8], &model, 1, 50, NoMetrics).unwrap();
        assert_eq!(result.termination, Termination::Completed);
        assert!(dispersed(&result));
    }

    #[test]
    fn an_already_dispersed_start_needs_no_round() {
        let graph = path(4);
        let starts = [NodeId(0), NodeId(1), NodeId(3)];
        let (result, _) = simulate(&graph, &starts, &model(), 1, 10, NoMetrics).unwrap();
        assert_eq!(result.rounds, 0);
        assert_eq!(result.termination, Termination::Completed);
    }

    #[test]
    fn runs_are_deterministic() {
        let graph = path(10);
        let a = simulate(&graph, &[NodeId(0); 10], &model(), 3, 50, NoMetrics)
            .unwrap()
            .0;
        let b = simulate(&graph, &[NodeId(0); 10], &model(), 3, 50, NoMetrics)
            .unwrap()
            .0;
        assert_eq!(a, b);
    }

    #[test]
    fn a_tight_round_limit_is_reported() {
        let (result, _) = simulate(&path(8), &[NodeId(0); 8], &model(), 1, 3, NoMetrics).unwrap();
        assert_eq!(
            result.termination,
            Termination::RoundLimitReached { limit: 3 }
        );
    }

    #[test]
    fn preflight_refuses_the_models_the_paper_proves_impossible() {
        let graph = path(5);
        let starts = [NodeId(0); 3];
        assert!(preflight(&graph, &starts, &model()).is_ok());
        let local = ModelAssumptions {
            communication: CommunicationModel::Local,
            ..model()
        };
        assert!(matches!(
            preflight(&graph, &starts, &local),
            Err(DynamicError::NeedsGlobalCommunication(_))
        ));
        let hhop = ModelAssumptions {
            communication: CommunicationModel::HHop(2),
            ..model()
        };
        assert!(matches!(
            preflight(&graph, &starts, &hhop),
            Err(DynamicError::NeedsGlobalCommunication(_))
        ));
        let blind = ModelAssumptions {
            node_ids: NodeIdModel::Anonymous,
            ..model()
        };
        assert_eq!(
            preflight(&graph, &starts, &blind),
            Err(DynamicError::NeedsNeighbourhoodKnowledge)
        );
        let periodic = ModelAssumptions {
            dynamics: EdgeDynamics::Periodic { period: 3 },
            ..model()
        };
        assert!(matches!(
            preflight(&graph, &starts, &periodic),
            Err(DynamicError::NotConnectedEveryRound(_))
        ));
        let crash = ModelAssumptions {
            faults: FaultModel::Crash { count: 1 },
            ..model()
        };
        assert!(matches!(
            preflight(&graph, &starts, &crash),
            Err(DynamicError::Faults(_))
        ));
        let anonymous = ModelAssumptions {
            agent_ids: AgentIdModel::Anonymous,
            ..model()
        };
        assert!(matches!(
            preflight(&graph, &starts, &anonymous),
            Err(DynamicError::NeedsUniqueIds(_))
        ));
        let directed = ModelAssumptions {
            direction: EdgeDirection::Directed,
            ..model()
        };
        assert_eq!(
            preflight(&graph, &starts, &directed),
            Err(DynamicError::Directed)
        );
        assert_eq!(
            preflight(&graph, &[NodeId(0); 6], &model()),
            Err(DynamicError::TooManyAgents {
                agents: 6,
                nodes: 5
            })
        );
        assert_eq!(
            preflight(&graph, &[], &model()),
            Err(DynamicError::NoAgents)
        );
        assert!(matches!(
            preflight(&graph, &[NodeId(8)], &model()),
            Err(DynamicError::InvalidStart(_))
        ));
        let split = graph_two_components();
        assert_eq!(
            preflight(&split, &[NodeId(0)], &model()),
            Err(DynamicError::NotConnected)
        );
        // simulate refuses the same way, before any round.
        assert!(simulate(&graph, &starts, &local, 1, 10, NoMetrics).is_err());
    }

    fn graph_two_components() -> PortGraph {
        graph(4, &[(0, 1), (2, 3)])
    }
}
