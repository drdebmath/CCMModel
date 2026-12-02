//! `RandomWalkDisp`: the reference randomized algorithm. Every unsettled agent
//! takes a random walk and settles on the first node nobody has claimed.
//!
//! The algorithm is deliberately simple and is written against every
//! Mobility Matters assumption axis the model exposes, so each axis has one
//! algorithm that honours it:
//!
//! * **`algorithm: randomized`** — every random choice comes from the agent's
//!   own seeded [`AgentRng`] stream, so a run is reproducible from its seed.
//! * **`dynamics`, `direction`** — an agent moves only through edges present in
//!   the current round ([`ccm_core::EdgeDynamics::snapshot`]) and only along
//!   outgoing ports; a node with no present outgoing edge keeps its agents in
//!   place. When edges change, a walker also stays put with the probability of
//!   one of its choices (a lazy walk): a walker that must always move can be
//!   locked out of a node by the schedule, for instance on a bipartite graph
//!   whose edges alternate.
//! * **`faults`** — a crashed agent halts in place; a Byzantine agent wanders
//!   and claims, to every honest agent it meets, that its node is taken. Strong
//!   Byzantine agents also forge the lowest visible ID and corrupt the node's
//!   whiteboard. Dispersion is demanded of the honest agents only.
//! * **`communication`** — an agent sees the settled agents within the
//!   model's radius. With radius 0 (local) it sees its own node only and walks
//!   at random. With radius `H` (or global) it walks along a shortest path to
//!   the nearest node it sees unclaimed. With none it is blind and needs a
//!   whiteboard to learn that a node is taken.
//! * **`node-memory`** — with a whiteboard, the settling agent writes a claim
//!   bit, and agents on a node take turns, in agent order, reading and writing
//!   it atomically. This breaks every tie, even among anonymous agents.
//! * **`ids`** — without a whiteboard, agents that meet at an unclaimed node
//!   break the tie by the lowest visible ID. Among agents whose visible IDs are
//!   equal (homonymous or anonymous), each volunteers with probability `1/m`
//!   and the node is settled only when exactly one does.
//! * **`node-ids`** — with labelled nodes an agent remembers where each port it
//!   used led and which nodes it found claimed, and avoids walking back into
//!   them.
//! * **`count: any`** — with more agents than nodes, the run completes once
//!   every node is claimed; the surplus agents never settle.
//!
//! A run completes when every honest agent that has not crashed has settled,
//! or every node holds a settled agent. Nothing is promised in a model where
//! that cannot happen, for instance when a Byzantine agent corrupts the
//! whiteboards of too many nodes: the run then ends at its round limit.

use ccm_core::{
    agent_rng_streams, visible_agent_id, visible_node_id, AgentId, AgentIdModel, AgentRng,
    CommunicationModel, EdgeDirection, FaultModel, FaultReport, InvalidConfiguration,
    InvariantViolation, Metrics, ModelAssumptions, NodeId, PortGraph, PortId, RoundKind,
    Termination, Whiteboards,
};
use core::fmt;
use std::collections::{BTreeMap, BTreeSet};

/// What an agent is doing in the run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    /// Follows the algorithm.
    Honest,
    /// Has crashed and stays where it stopped.
    Crashed,
    /// Acts as a Byzantine agent from the first round.
    Byzantine,
}

/// One agent at the end of a run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WalkAgent {
    pub id: AgentId,
    pub node: NodeId,
    pub settled: bool,
    pub role: Role,
}

/// The outcome of a run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WalkResult {
    pub termination: Termination,
    pub agents: Vec<WalkAgent>,
    /// Rounds executed.
    pub rounds: u64,
    pub faults: FaultReport,
    /// The most whiteboard bits any node used; 0 without whiteboards.
    pub peak_whiteboard_bits: usize,
    /// Agents that settled, crashed ones that had settled included.
    pub settled: usize,
}

impl WalkResult {
    /// The nodes holding a settled agent, in node order.
    #[must_use]
    pub fn settled_nodes(&self) -> Vec<NodeId> {
        let mut nodes: Vec<NodeId> = self
            .agents
            .iter()
            .filter(|agent| agent.settled)
            .map(|agent| agent.node)
            .collect();
        nodes.sort_unstable();
        nodes
    }
}

/// Why a run could not start.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WalkError {
    /// An assumption axis has an invalid value.
    Configuration(InvalidConfiguration),
    /// A start node is not in the graph.
    InvalidStart(NodeId),
    /// More agents than nodes without the `count: any` opt-in.
    TooManyAgents { agents: usize, nodes: usize },
    /// The graph's direction differs from the model's.
    DirectionMismatch {
        graph: EdgeDirection,
        model: EdgeDirection,
    },
    /// No communication and no whiteboard: an agent cannot learn that a node
    /// is taken.
    BlindAgents,
}

impl fmt::Display for WalkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration(error) => write!(f, "invalid assumption: {error:?}"),
            Self::InvalidStart(node) => write!(f, "start node {node:?} is not in the graph"),
            Self::TooManyAgents { agents, nodes } => write!(
                f,
                "{agents} agents on {nodes} nodes; pass --allow-crowded for count:any"
            ),
            Self::DirectionMismatch { graph, model } => write!(
                f,
                "the graph is {} but the model says {}",
                graph.label(),
                model.label()
            ),
            Self::BlindAgents => f.write_str(
                "random-walk-disp needs local communication or a whiteboard to tell that a node is taken",
            ),
        }
    }
}

impl std::error::Error for WalkError {}

/// Per-agent private memory under labelled nodes.
#[derive(Clone, Debug, Default)]
struct Memory {
    /// `(node, port) -> node reached`, for ports this agent has used.
    destination: BTreeMap<(u32, u16), u32>,
    /// Nodes this agent found claimed.
    claimed: BTreeSet<u32>,
}

struct Walk<'g> {
    graph: &'g PortGraph,
    model: ModelAssumptions,
    seed: u64,
    position: Vec<NodeId>,
    settled: Vec<bool>,
    role: Vec<Role>,
    rngs: Vec<AgentRng>,
    memory: Vec<Memory>,
    boards: Whiteboards,
    /// Whether a settled agent stands on the node.
    taken: Vec<bool>,
}

/// The state of a run after a round, for a caller that wants to replay it.
/// [`simulate_observed`] hands one to its observer before the first round and
/// after every round that changed something.
#[derive(Clone, Copy, Debug)]
pub struct RoundView<'a> {
    /// Rounds executed so far; `0` for the start.
    pub round: u64,
    pub positions: &'a [NodeId],
    pub settled: &'a [bool],
    pub roles: &'a [Role],
    /// Per node, only with whiteboards: `0` nothing written, `1` a claim
    /// written by the settled agent standing there, `2` a claim bit with no
    /// settled agent on the node, which only a Byzantine write leaves.
    /// Empty without whiteboards.
    pub boards: &'a [u8],
}

/// Runs the algorithm for at most `limit` rounds.
///
/// # Errors
///
/// Returns an error when the assumptions are invalid or contradict the graph,
/// or when the agents could not tell that a node is taken.
pub fn simulate<M: Metrics>(
    graph: &PortGraph,
    starts: &[NodeId],
    model: &ModelAssumptions,
    seed: u64,
    limit: u64,
    metrics: M,
) -> Result<(WalkResult, M), WalkError> {
    simulate_observed(graph, starts, model, seed, limit, metrics, &mut |_| {})
}

/// [`simulate`], calling `observer` with the state before the first round and
/// after each round, so a run can be replayed frame by frame. The observer
/// cannot change the run: the result is the one `simulate` returns.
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
) -> Result<(WalkResult, M), WalkError> {
    let nodes = graph.node_count();
    let agents = starts.len();
    model.validate(agents).map_err(WalkError::Configuration)?;
    if let Some(&bad) = starts.iter().find(|node| node.index() >= nodes) {
        return Err(WalkError::InvalidStart(bad));
    }
    if agents > nodes && !model.allow_crowded {
        return Err(WalkError::TooManyAgents { agents, nodes });
    }
    if graph.direction() != model.direction {
        return Err(WalkError::DirectionMismatch {
            graph: graph.direction(),
            model: model.direction,
        });
    }
    if model.communication == CommunicationModel::None && !model.node_memory.has_whiteboard() {
        return Err(WalkError::BlindAgents);
    }

    let faulty = model.faults.faulty_agents(agents, seed);
    let mut walk = Walk {
        graph,
        model: *model,
        seed,
        position: starts.to_vec(),
        settled: vec![false; agents],
        role: vec![Role::Honest; agents],
        rngs: agent_rng_streams(seed, agents),
        memory: vec![Memory::default(); agents],
        boards: Whiteboards::for_model(nodes, model.node_memory),
        taken: vec![false; nodes],
    };
    if model.faults.is_byzantine() {
        for agent in &faulty {
            walk.role[agent.index()] = Role::Byzantine;
        }
    }

    let mut crashed = 0;
    let mut rounds = 0;
    walk.observe(0, observer);
    let termination = loop {
        if walk.finished() {
            break Termination::Completed;
        }
        if rounds >= limit {
            break Termination::RoundLimitReached { limit };
        }
        rounds += 1;
        metrics.macro_round();
        metrics.logical_rounds(RoundKind::Movement, 1);
        if model.faults.is_crash() {
            for agent in &faulty {
                let index = agent.index();
                if walk.role[index] == Role::Honest
                    && FaultModel::crash_round(*agent, seed) == rounds
                {
                    walk.role[index] = Role::Crashed;
                    crashed += 1;
                }
            }
        }
        if let Err(violation) = walk.settle_phase(&mut metrics) {
            break Termination::InvariantViolation(violation);
        }
        metrics.observe_state(walk.pending(), 0, walk.settled_count());
        if walk.finished() {
            walk.observe(rounds, observer);
            break Termination::Completed;
        }
        walk.move_phase(rounds, &mut metrics);
        walk.observe(rounds, observer);
    };

    let result = WalkResult {
        termination,
        agents: (0..agents)
            .map(|index| WalkAgent {
                id: AgentId(u32::try_from(index).unwrap_or(u32::MAX)),
                node: walk.position[index],
                settled: walk.settled[index],
                role: walk.role[index],
            })
            .collect(),
        rounds,
        faults: FaultReport {
            configured: faulty.len(),
            crashed,
            byzantine: if model.faults.is_byzantine() {
                faulty.len()
            } else {
                0
            },
        },
        peak_whiteboard_bits: walk.boards.peak_used_bits(),
        settled: walk.settled_count(),
    };
    Ok((result, metrics))
}

impl Walk<'_> {
    fn nodes(&self) -> usize {
        self.graph.node_count()
    }

    /// Hands the state after `round` rounds to `observer`.
    fn observe(&self, round: u64, observer: &mut dyn FnMut(&RoundView<'_>)) {
        let boards: Vec<u8> = if self.model.node_memory.has_whiteboard() {
            (0..self.nodes())
                .map(|node| {
                    let id = NodeId(u32::try_from(node).unwrap_or(u32::MAX));
                    match (self.boards.read_bit(id, 0), self.taken[node]) {
                        (Some(true), true) => 1,
                        (Some(true), false) => 2,
                        _ => 0,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        observer(&RoundView {
            round,
            positions: &self.position,
            settled: &self.settled,
            roles: &self.role,
            boards: &boards,
        });
    }

    /// Honest agents that are still alive and not settled.
    fn pending(&self) -> usize {
        (0..self.position.len())
            .filter(|&agent| self.role[agent] == Role::Honest && !self.settled[agent])
            .count()
    }

    fn settled_count(&self) -> usize {
        self.settled.iter().filter(|&&flag| flag).count()
    }

    fn finished(&self) -> bool {
        self.pending() == 0 || self.settled_count() == self.nodes()
    }

    /// Byzantine agents on each node.
    fn byzantine_at(&self) -> Vec<usize> {
        let mut counts = vec![0; self.nodes()];
        for (agent, node) in self.position.iter().enumerate() {
            if self.role[agent] == Role::Byzantine {
                counts[node.index()] += 1;
            }
        }
        counts
    }

    fn strong(&self) -> bool {
        matches!(self.model.faults, FaultModel::StrongByzantine { .. })
    }

    fn settle_phase<M: Metrics>(&mut self, metrics: &mut M) -> Result<(), InvariantViolation> {
        let byzantine = self.byzantine_at();
        let mut candidates: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for agent in 0..self.position.len() {
            if self.role[agent] == Role::Honest && !self.settled[agent] {
                candidates
                    .entry(self.position[agent].index())
                    .or_default()
                    .push(agent);
            }
        }
        let boards = self.model.node_memory.has_whiteboard();
        let labelled = visible_node_id(NodeId(0), self.model.node_ids).is_some();
        for (node, group) in candidates {
            let id = NodeId(u32::try_from(node).unwrap_or(u32::MAX));
            let claimed = if boards {
                self.boards.read_bit(id, 0) == Some(true)
            } else {
                self.taken[node] || byzantine[node] > 0
            };
            if claimed {
                if labelled {
                    for &agent in &group {
                        self.memory[agent].claimed.insert(id.0);
                    }
                }
                continue;
            }
            let winner = if boards {
                // Agents take turns on the whiteboard: the first one wins.
                group.first().copied()
            } else {
                self.volunteer(&group, byzantine[node])
            };
            if let Some(agent) = winner {
                if self.taken[node] {
                    return Err(InvariantViolation::DuplicateHome);
                }
                self.settled[agent] = true;
                self.taken[node] = true;
                if boards {
                    // The size bound was checked to admit one bit.
                    let _ = self.boards.write_bit(id, 0, true);
                }
                metrics.settlement();
            }
        }
        if boards && self.strong() {
            for (agent, node) in self.position.iter().enumerate() {
                if self.role[agent] == Role::Byzantine {
                    let _ = self.boards.write_bit(*node, 0, true);
                }
            }
        }
        Ok(())
    }

    /// The agent that settles among `group`, face to face and without a
    /// whiteboard, if any.
    fn volunteer(&mut self, group: &[usize], byzantine_here: usize) -> Option<usize> {
        let model = self.model.agent_ids;
        let agents = self.position.len();
        let visible = |agent: usize| {
            visible_agent_id(
                AgentId(u32::try_from(agent).unwrap_or(u32::MAX)),
                model,
                agents,
                self.seed,
            )
        };
        // A strong Byzantine agent forges the lowest visible ID, when IDs show.
        let forged = (self.strong() && byzantine_here > 0 && model != AgentIdModel::Anonymous)
            .then_some(0_u32);
        let lowest = group
            .iter()
            .map(|&agent| visible(agent))
            .chain(forged.map(Some))
            .min()?;
        let class: Vec<usize> = group
            .iter()
            .copied()
            .filter(|&agent| visible(agent) == lowest)
            .collect();
        let rivals = if forged.is_some() && lowest == forged {
            byzantine_here
        } else {
            0
        };
        let size = class.len() + rivals;
        let mut volunteers = Vec::new();
        for agent in class {
            if self.rngs[agent].index(size) == Some(0) {
                volunteers.push(agent);
            }
        }
        match volunteers.as_slice() {
            [only] => Some(*only),
            _ => None,
        }
    }

    fn move_phase<M: Metrics>(&mut self, round: u64, metrics: &mut M) {
        let snapshot = self.model.dynamics.snapshot(self.graph, self.seed, round);
        let byzantine = self.byzantine_at();
        let claimed: Vec<bool> = (0..self.nodes())
            .map(|node| self.taken[node] || byzantine[node] > 0)
            .collect();
        let labelled = visible_node_id(NodeId(0), self.model.node_ids).is_some();
        let mut moves = Vec::new();
        for agent in 0..self.position.len() {
            let walking = match self.role[agent] {
                Role::Crashed => false,
                Role::Byzantine => true,
                Role::Honest => !self.settled[agent],
            };
            if !walking {
                continue;
            }
            let node = self.position[agent];
            let ports = snapshot.present_ports(node);
            if ports.is_empty() {
                continue;
            }
            let lazy = usize::from(!self.model.dynamics.is_static());
            let port = if self.role[agent] == Role::Byzantine {
                self.rngs[agent]
                    .index(ports.len() + lazy)
                    .and_then(|pick| ports.get(pick).copied())
            } else {
                self.honest_port(agent, node, &ports, &claimed)
            };
            if let Some(port) = port {
                if let Some(edge) = self.graph.traverse(node, port) {
                    moves.push((agent, node, port, edge.neighbor));
                }
            }
        }
        metrics.agent_moves(moves.len() as u64);
        for (agent, from, port, to) in moves {
            self.position[agent] = to;
            if labelled && self.role[agent] == Role::Honest {
                self.memory[agent]
                    .destination
                    .insert((from.0, port.0), to.0);
            }
        }
    }

    fn honest_port(
        &mut self,
        agent: usize,
        node: NodeId,
        ports: &[PortId],
        claimed: &[bool],
    ) -> Option<PortId> {
        if let Some(radius) = self.model.communication.radius() {
            if radius >= 1 {
                let toward = self.toward_unclaimed(node, ports, claimed, radius);
                if !toward.is_empty() {
                    let pick = self.rngs[agent].index(toward.len())?;
                    return Some(toward[pick]);
                }
            }
        }
        let memory = &self.memory[agent];
        let fresh: Vec<PortId> = ports
            .iter()
            .copied()
            .filter(|port| {
                !matches!(
                    memory.destination.get(&(node.0, port.0)),
                    Some(destination) if memory.claimed.contains(destination)
                )
            })
            .collect();
        let choices = if fresh.is_empty() { ports } else { &fresh };
        let lazy = usize::from(!self.model.dynamics.is_static());
        let pick = self.rngs[agent].index(choices.len() + lazy)?;
        choices.get(pick).copied()
    }

    /// The present outgoing ports of `node` that start a shortest path to the
    /// nearest node within `radius` hops that looks unclaimed. Empty when there
    /// is none.
    fn toward_unclaimed(
        &self,
        node: NodeId,
        present: &[PortId],
        claimed: &[bool],
        radius: usize,
    ) -> Vec<PortId> {
        let nodes = self.nodes();
        let mut distance = vec![usize::MAX; nodes];
        let mut first: Vec<Vec<PortId>> = vec![Vec::new(); nodes];
        distance[node.index()] = 0;
        let mut queue = std::collections::VecDeque::new();
        let mut best = usize::MAX;
        for &port in present {
            if let Some(edge) = self.graph.traverse(node, port) {
                let next = edge.neighbor.index();
                if distance[next] == usize::MAX {
                    distance[next] = 1;
                    queue.push_back(edge.neighbor);
                    if !claimed[next] {
                        best = best.min(1);
                    }
                }
                if distance[next] == 1 && !first[next].contains(&port) {
                    first[next].push(port);
                }
            }
        }
        while let Some(current) = queue.pop_front() {
            let depth = distance[current.index()];
            if depth >= radius || depth >= best {
                continue;
            }
            for (_, edge) in self.graph.ports(current) {
                let next = edge.neighbor.index();
                if distance[next] == usize::MAX {
                    distance[next] = depth + 1;
                    queue.push_back(edge.neighbor);
                    if !claimed[next] {
                        best = best.min(depth + 1);
                    }
                }
                if distance[next] == depth + 1 {
                    let inherited = first[current.index()].clone();
                    for port in inherited {
                        if !first[next].contains(&port) {
                            first[next].push(port);
                        }
                    }
                }
            }
        }
        if best == usize::MAX || best > radius {
            return Vec::new();
        }
        let mut ports: Vec<PortId> = (0..nodes)
            .filter(|&target| distance[target] == best && !claimed[target])
            .flat_map(|target| first[target].iter().copied())
            .collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    }
}

/// The round limit used when a request sets none: random walks need roughly
/// the cover time of the graph, `O(n^2)` rounds on the graphs used here.
#[must_use]
pub fn default_round_limit(nodes: usize) -> u64 {
    let n = u64::try_from(nodes.max(1)).unwrap_or(u64::MAX);
    64_u64
        .saturating_mul(n)
        .saturating_mul(n)
        .saturating_add(1000)
}
