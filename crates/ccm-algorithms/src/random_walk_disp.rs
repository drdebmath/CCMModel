//! `RandomWalkDisp`: the reference randomized algorithm. Every unsettled agent
//! takes a random walk and settles on the first node that still has room.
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
//!   whose edges alternate. Under `1-interval` dynamics on a directed graph
//!   every round stays *strongly* connected.
//! * **`faults`** — a crashed agent halts in place and stops advertising: if it
//!   had settled, its live claim is gone (a whiteboard it wrote keeps its
//!   mark, which is physical evidence). A Byzantine agent wanders and
//!   advertises its node as taken, a false claim. In a face-to-face exchange a
//!   *weak* Byzantine agent always shows its own true ID, so it blocks a
//!   settlement only when that ID would win the exchange anyway. A *strong*
//!   Byzantine agent forges the lowest ID, so it blocks whenever IDs show, and
//!   it also corrupts arbitrary bits of the node's whiteboard. Dispersion is
//!   demanded of the honest agents only.
//! * **`communication`** — with none, agents cannot talk: they only sense
//!   whether another agent shares their node, and they settle when alone. With
//!   local communication an agent sees the settled agents on its node. With
//!   radius `H` (or global) it also sees which adjacent nodes look claimed, and
//!   it can ask the agents within `H` *active* hops about their own
//!   neighbourhoods. Every hop follows an edge that is present this round and
//!   points the right way, and information travels only through agents: a
//!   chain of nodes that each host an agent relays what its agents see, so an
//!   agent learns of a free node beside the chain, never of a path across
//!   ground nobody stands on.
//! * **`node-memory`** — with a whiteboard, the settling agent increments a
//!   claim counter, and agents on a node take turns reading and writing it
//!   atomically. This breaks every tie, even among anonymous agents: the turn
//!   order is the visible ID, then each agent's own random ticket, never the
//!   hidden dense index.
//! * **`ids`** — without a whiteboard, agents that meet at a node with room
//!   break the tie by the lowest visible ID. Among agents whose visible IDs are
//!   equal (homonymous or anonymous), each volunteers with probability `1/m`
//!   and the node is settled only when exactly one does.
//! * **`node-ids`** — with labelled nodes an agent remembers where each port it
//!   used led and which nodes it found full, and avoids walking back into them.
//! * **`count: any`** — with more agents than nodes, a node takes up to
//!   `ceil(k / n)` settled agents, so surplus agents settle in the nodes that
//!   are still below that bound. Counting settlers needs either local
//!   communication or a whiteboard with room for the counter.
//!
//! A run completes when every honest agent that has not crashed has settled,
//! with at most `ceil(k / n)` honest agents on any node (one when `k <= n`).
//! Nothing is promised in a model where that cannot happen, for instance when
//! a Byzantine agent corrupts the whiteboards of too many nodes: the run then
//! ends at its round limit.

use ccm_core::{
    agent_rng_streams, visible_agent_id, visible_node_id, AgentId, AgentIdModel, AgentRng,
    CommunicationModel, EdgeDirection, FaultModel, FaultReport, InvalidConfiguration,
    InvariantViolation, Metrics, ModelAssumptions, NodeId, PortGraph, PortId, RoundKind, Snapshot,
    Termination, Whiteboards,
};
use core::fmt;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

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
    /// Whether the agent holds a live settlement. A crashed agent holds none,
    /// even if it had settled before it crashed.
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
    /// Agents holding a live settlement at the end.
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
    /// A run needs at least one agent.
    NoAgents,
    /// More agents than nodes without the `count: any` opt-in.
    TooManyAgents { agents: usize, nodes: usize },
    /// The graph's direction differs from the model's.
    DirectionMismatch {
        graph: EdgeDirection,
        model: EdgeDirection,
    },
    /// More agents than nodes, with a whiteboard too small for the counter
    /// that says how many agents a node holds.
    WhiteboardTooSmall { needed: usize, available: usize },
    /// More agents than nodes, with no communication and no whiteboard: an
    /// agent could sense that a node is occupied but not how many settled
    /// there.
    CrowdedNeedsCounting,
}

impl fmt::Display for WalkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration(error) => write!(f, "invalid assumption: {error:?}"),
            Self::InvalidStart(node) => write!(f, "start node {node:?} is not in the graph"),
            Self::NoAgents => f.write_str("a run needs at least one agent"),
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
            Self::WhiteboardTooSmall { needed, available } => write!(
                f,
                "more agents than nodes needs a whiteboard of at least {needed} bits to count \
                 the agents on a node, but it has {available}"
            ),
            Self::CrowdedNeedsCounting => f.write_str(
                "more agents than nodes needs local communication or a whiteboard to count \
                 the agents on a node",
            ),
        }
    }
}

impl std::error::Error for WalkError {}

/// The most settled agents a node takes: one, or `ceil(k / n)` when there are
/// more agents than nodes.
fn node_capacity(agents: usize, nodes: usize) -> usize {
    if agents > nodes {
        agents.div_ceil(nodes.max(1))
    } else {
        1
    }
}

/// Bits of the claim counter a whiteboard needs to count up to `capacity`.
fn counter_width(capacity: usize) -> usize {
    (usize::BITS - capacity.leading_zeros()) as usize
}

/// Checks a run's inputs without starting it: the same checks `simulate` makes
/// first, so a caller can refuse a run before it commits to one.
///
/// # Errors
///
/// Returns an error when the assumptions are invalid or contradict the graph
/// or the agent count.
pub fn preflight(
    graph: &PortGraph,
    starts: &[NodeId],
    model: &ModelAssumptions,
) -> Result<(), WalkError> {
    let nodes = graph.node_count();
    let agents = starts.len();
    if agents == 0 {
        return Err(WalkError::NoAgents);
    }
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
    model
        .dynamics
        .validate_graph(graph)
        .map_err(WalkError::Configuration)?;
    let capacity = node_capacity(agents, nodes);
    if capacity > 1 {
        if model.node_memory.has_whiteboard() {
            let needed = counter_width(capacity);
            if needed > model.node_memory.max_bits() {
                return Err(WalkError::WhiteboardTooSmall {
                    needed,
                    available: model.node_memory.max_bits(),
                });
            }
        } else if model.communication == CommunicationModel::None {
            return Err(WalkError::CrowdedNeedsCounting);
        }
    }
    Ok(())
}

/// Per-agent private memory under labelled nodes.
#[derive(Clone, Debug, Default)]
struct Memory {
    /// `(node, port) -> node reached`, for ports this agent has used.
    destination: BTreeMap<(u32, u16), u32>,
    /// Nodes this agent found full.
    claimed: BTreeSet<u32>,
}

struct Walk<'g> {
    graph: &'g PortGraph,
    model: ModelAssumptions,
    seed: u64,
    position: Vec<NodeId>,
    /// Whether the agent holds a live settlement.
    settled: Vec<bool>,
    role: Vec<Role>,
    rngs: Vec<AgentRng>,
    memory: Vec<Memory>,
    boards: Whiteboards,
    /// Live honest settled agents standing on each node.
    held: Vec<usize>,
    /// The most settled agents a node takes.
    capacity: usize,
    /// Bits of a whiteboard's claim counter.
    width: usize,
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
    /// written by a settled agent standing there, `2` a claim with no settled
    /// agent on the node, which a Byzantine write or a crashed settler leaves.
    /// Empty without whiteboards.
    pub boards: &'a [u8],
}

/// Runs the algorithm for at most `limit` rounds.
///
/// # Errors
///
/// Returns an error when the assumptions are invalid or contradict the graph,
/// or when the agents could not count the agents on a crowded node.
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
    preflight(graph, starts, model)?;
    let agents = starts.len();
    let faulty = model.faults.faulty_agents(agents, seed);
    let mut walk = Walk::new(graph, starts, model, seed);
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
                    walk.crash(index);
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

impl<'g> Walk<'g> {
    fn new(graph: &'g PortGraph, starts: &[NodeId], model: &ModelAssumptions, seed: u64) -> Self {
        let nodes = graph.node_count();
        let agents = starts.len();
        let capacity = node_capacity(agents, nodes);
        Self {
            graph,
            model: *model,
            seed,
            position: starts.to_vec(),
            settled: vec![false; agents],
            role: vec![Role::Honest; agents],
            rngs: agent_rng_streams(seed, agents),
            memory: vec![Memory::default(); agents],
            boards: Whiteboards::for_model(nodes, model.node_memory),
            held: vec![0; nodes],
            capacity,
            width: counter_width(capacity),
        }
    }

    fn nodes(&self) -> usize {
        self.graph.node_count()
    }

    fn node_id(node: usize) -> NodeId {
        NodeId(u32::try_from(node).unwrap_or(u32::MAX))
    }

    /// The claim counter on `node`'s whiteboard: how many settlements the
    /// node has recorded (whoever wrote them).
    fn counter(&self, node: NodeId) -> usize {
        self.boards
            .read_bits(node, 0, self.width)
            .map_or(0, |value| usize::try_from(value).unwrap_or(usize::MAX))
    }

    /// Hands the state after `round` rounds to `observer`.
    fn observe(&self, round: u64, observer: &mut dyn FnMut(&RoundView<'_>)) {
        let boards: Vec<u8> = if self.model.node_memory.has_whiteboard() {
            (0..self.nodes())
                .map(
                    |node| match (self.counter(Self::node_id(node)) > 0, self.held[node] > 0) {
                        (true, true) => 1,
                        (true, false) => 2,
                        _ => 0,
                    },
                )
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

    /// A crash: the agent halts in place and stops advertising. A settled
    /// agent gives up its live claim; a whiteboard mark it wrote stays.
    fn crash(&mut self, agent: usize) {
        self.role[agent] = Role::Crashed;
        if self.settled[agent] {
            self.settled[agent] = false;
            let node = self.position[agent].index();
            self.held[node] = self.held[node].saturating_sub(1);
        }
    }

    /// Honest agents that are still alive and not settled.
    fn pending(&self) -> usize {
        (0..self.position.len())
            .filter(|&agent| self.role[agent] == Role::Honest && !self.settled[agent])
            .count()
    }

    /// Live honest settled agents.
    fn settled_count(&self) -> usize {
        self.settled.iter().filter(|&&flag| flag).count()
    }

    /// Every honest agent that has not crashed is settled, and no node holds
    /// more than its capacity: one agent, or `ceil(k / n)` when crowded.
    fn finished(&self) -> bool {
        self.pending() == 0 && self.held.iter().all(|&held| held <= self.capacity)
    }

    /// Byzantine agents on each node.
    fn byzantine_at(&self) -> Vec<Vec<usize>> {
        let mut at = vec![Vec::new(); self.nodes()];
        for (agent, node) in self.position.iter().enumerate() {
            if self.role[agent] == Role::Byzantine {
                at[node.index()].push(agent);
            }
        }
        at
    }

    /// Every agent on each node, whatever it is doing: what an agent that
    /// cannot communicate still senses.
    fn agents_at(&self) -> Vec<usize> {
        let mut counts = vec![0; self.nodes()];
        for node in &self.position {
            counts[node.index()] += 1;
        }
        counts
    }

    fn strong(&self) -> bool {
        matches!(self.model.faults, FaultModel::StrongByzantine { .. })
    }

    fn silent(&self) -> bool {
        self.model.communication == CommunicationModel::None
    }

    fn visible(&self, agent: usize) -> Option<u32> {
        visible_agent_id(
            AgentId(u32::try_from(agent).unwrap_or(u32::MAX)),
            self.model.agent_ids,
            self.position.len(),
            self.seed,
        )
    }

    fn settle_phase<M: Metrics>(&mut self, metrics: &mut M) -> Result<(), InvariantViolation> {
        let byzantine = self.byzantine_at();
        let present = self.agents_at();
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
        let silent = self.silent();
        let labelled = visible_node_id(NodeId(0), self.model.node_ids).is_some();
        for (node, group) in candidates {
            let id = Self::node_id(node);
            let full = if boards {
                self.counter(id) >= self.capacity
            } else if silent {
                // No exchange: all an agent senses is whether another agent
                // shares its node. Only a lone agent settles.
                present[node] > 1
            } else {
                self.held[node] >= self.capacity
            };
            if full {
                // A silent agent cannot tell a settled agent from a walker, so
                // it learns nothing about the node.
                if labelled && (boards || !silent) {
                    for &agent in &group {
                        self.memory[agent].claimed.insert(id.0);
                    }
                }
                continue;
            }
            let winners = if boards {
                self.take_turns(&group)
            } else if silent {
                group
            } else {
                self.contest(&group, &byzantine[node]).into_iter().collect()
            };
            for agent in winners {
                if boards && self.counter(id) >= self.capacity {
                    break;
                }
                if self.held[node] >= self.capacity {
                    return Err(InvariantViolation::DuplicateHome);
                }
                self.settled[agent] = true;
                self.held[node] += 1;
                if boards {
                    // The size bound was checked to admit the counter.
                    let next = u64::try_from(self.counter(id) + 1).unwrap_or(u64::MAX);
                    let _ = self.boards.write_bits(id, 0, next, self.width);
                }
                metrics.settlement();
            }
        }
        if boards && self.strong() {
            self.corrupt_boards();
        }
        Ok(())
    }

    /// A strong Byzantine agent sets arbitrary bits of the whiteboard it
    /// stands next to: half the time one of the counter bits, which can make a
    /// node look full, otherwise any bit at all. It can only raise a counter,
    /// so it can waste room but not make a taken node look free.
    fn corrupt_boards(&mut self) {
        let max_bits = self.model.node_memory.max_bits();
        for agent in 0..self.position.len() {
            if self.role[agent] != Role::Byzantine {
                continue;
            }
            let span = if self.rngs[agent].coin_flip() {
                self.width
            } else {
                max_bits
            };
            if let Some(bit) = self.rngs[agent].index(span) {
                let _ = self.boards.write_bit(self.position[agent], bit, true);
            }
        }
    }

    /// The order agents on one node take their turn at the whiteboard: by
    /// visible ID, then by a ticket from each agent's own random stream. A
    /// hidden agent index never breaks a tie between agents that look alike.
    fn take_turns(&mut self, group: &[usize]) -> Vec<usize> {
        let unique = self.model.agent_ids == AgentIdModel::Unique;
        let mut order: Vec<(Option<u32>, u64, usize)> = group
            .iter()
            .map(|&agent| {
                let ticket = if unique || group.len() == 1 {
                    0
                } else {
                    self.rngs[agent].next_u64()
                };
                (self.visible(agent), ticket, agent)
            })
            .collect();
        order.sort_unstable();
        order.into_iter().map(|(_, _, agent)| agent).collect()
    }

    /// The agent that settles among `group`, face to face and without a
    /// whiteboard, if any. Every agent on the node, Byzantine ones too, shows
    /// an ID and the lowest one wins the exchange.
    ///
    /// A weak Byzantine agent shows its own true ID. A strong one forges the
    /// lowest ID there is, when IDs show at all. An agent that wins the
    /// exchange and is Byzantine never settles, so the node stays free for the
    /// round.
    fn contest(&mut self, group: &[usize], byzantine: &[usize]) -> Option<usize> {
        let forged = self.strong() && self.model.agent_ids != AgentIdModel::Anonymous;
        let shown: Vec<Option<u32>> = byzantine
            .iter()
            .map(|&agent| if forged { Some(0) } else { self.visible(agent) })
            .collect();
        let lowest = group
            .iter()
            .map(|&agent| self.visible(agent))
            .chain(shown.iter().copied())
            .min()?;
        let class: Vec<usize> = group
            .iter()
            .copied()
            .filter(|&agent| self.visible(agent) == lowest)
            .collect();
        let rivals = shown.iter().filter(|&&id| id == lowest).count();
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
        let present = self.agents_at();
        let claimed: Vec<bool> = (0..self.nodes())
            .map(|node| self.held[node] >= self.capacity || !byzantine[node].is_empty())
            .collect();
        // Nodes with an honest agent alive, which relays what it sees.
        let mut hosts = vec![false; self.nodes()];
        for (agent, node) in self.position.iter().enumerate() {
            if self.role[agent] == Role::Honest {
                hosts[node.index()] = true;
            }
        }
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
            } else if self.silent()
                && !self.model.node_memory.has_whiteboard()
                && present[node.index()] > 1
                && self.rngs[agent].coin_flip()
            {
                // Two silent agents that meet each sense the other and would
                // otherwise move off together for good: each stays on a coin
                // flip, which splits them.
                None
            } else {
                self.honest_port(agent, node, &ports, &snapshot, &claimed, &hosts)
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
        snapshot: &Snapshot<'_>,
        claimed: &[bool],
        hosts: &[bool],
    ) -> Option<PortId> {
        if let Some(radius) = self.model.communication.radius() {
            if radius >= 1 {
                let toward = self.toward_unclaimed(snapshot, node, radius, claimed, hosts);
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

    /// The present outgoing ports of `node` that start a shortest relayed path
    /// to the nearest unclaimed node within `radius` hops. Empty when none is
    /// in range.
    ///
    /// Every hop follows an arc the `snapshot` has present this round, in its
    /// direction. A node's neighbours are known to the walker only when the
    /// walker is there itself, or when an agent stands on the node to report
    /// what it sees: `hosts` marks those nodes. The search therefore never
    /// crosses a node nobody stands on, and a free node is found only beside a
    /// chain of occupied ones, not by reading the hidden graph.
    fn toward_unclaimed(
        &self,
        snapshot: &Snapshot<'_>,
        node: NodeId,
        radius: usize,
        claimed: &[bool],
        hosts: &[bool],
    ) -> Vec<PortId> {
        let nodes = self.nodes();
        let mut depth = vec![usize::MAX; nodes];
        let mut first: Vec<Vec<PortId>> = vec![Vec::new(); nodes];
        depth[node.index()] = 0;
        let mut queue = VecDeque::from([node]);
        let mut best = usize::MAX;
        while let Some(current) = queue.pop_front() {
            let here = depth[current.index()];
            if here >= radius || here >= best || (here > 0 && !hosts[current.index()]) {
                continue;
            }
            for port in snapshot.present_ports(current) {
                let Some(edge) = snapshot.traverse(current, port) else {
                    continue;
                };
                let next = edge.neighbor.index();
                if depth[next] == usize::MAX {
                    depth[next] = here + 1;
                    queue.push_back(edge.neighbor);
                    if !claimed[next] {
                        best = best.min(here + 1);
                    }
                }
                if depth[next] == here + 1 {
                    let inherited = if here == 0 {
                        vec![port]
                    } else {
                        first[current.index()].clone()
                    };
                    for start in inherited {
                        if !first[next].contains(&start) {
                            first[next].push(start);
                        }
                    }
                }
            }
        }
        if best == usize::MAX || best > radius {
            return Vec::new();
        }
        let mut ports: Vec<PortId> = (0..nodes)
            .filter(|&target| depth[target] == best && !claimed[target])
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

#[cfg(test)]
mod tests {
    use super::*;
    use ccm_core::{EdgeDynamics, NoMetrics, NodeMemoryModel};

    fn path(nodes: u32) -> PortGraph {
        let edges: Vec<(NodeId, NodeId)> = (0..nodes.saturating_sub(1))
            .map(|node| (NodeId(node), NodeId(node + 1)))
            .collect();
        PortGraph::from_undirected_edges(nodes as usize, &edges).unwrap()
    }

    fn complete(nodes: u32) -> PortGraph {
        let mut edges = Vec::new();
        for a in 0..nodes {
            for b in a + 1..nodes {
                edges.push((NodeId(a), NodeId(b)));
            }
        }
        PortGraph::from_undirected_edges(nodes as usize, &edges).unwrap()
    }

    fn crowded() -> ModelAssumptions {
        ModelAssumptions {
            allow_crowded: true,
            ..ModelAssumptions::default()
        }
    }

    fn occupancy(result: &WalkResult, nodes: usize) -> Vec<usize> {
        let mut held = vec![0; nodes];
        for agent in result.agents.iter().filter(|agent| agent.settled) {
            held[agent.node.index()] += 1;
        }
        held
    }

    #[test]
    fn crowded_run_balances_five_agents_on_two_nodes() {
        // 5 agents on 2 nodes: no node may take more than ceil(5 / 2) = 3, and
        // every agent must settle. The run used to complete at [1, 4] with
        // four agents still piled on one node, because one settler per node
        // already looked like every node being claimed.
        let graph = path(2);
        for seed in 0..20 {
            let (result, _) =
                simulate(&graph, &[NodeId(0); 5], &crowded(), seed, 10_000, NoMetrics).unwrap();
            assert_eq!(result.termination, Termination::Completed, "seed {seed}");
            assert_eq!(result.settled, 5, "every agent settles, seed {seed}");
            let mut held = occupancy(&result, 2);
            held.sort_unstable();
            assert_eq!(held, vec![2, 3], "seed {seed}");
        }
    }

    #[test]
    fn crowded_completion_needs_every_agent_settled() {
        let graph = path(2);
        let mut walk = Walk::new(&graph, &[NodeId(0); 5], &crowded(), 0);
        assert_eq!(walk.capacity, 3);
        // One settler on each node is not completion while three agents wait.
        for (agent, node) in [(0, 0), (1, 1)] {
            walk.position[agent] = NodeId(node);
            walk.settled[agent] = true;
            walk.held[node as usize] += 1;
        }
        assert_eq!(walk.settled_count(), 2);
        assert!(!walk.finished(), "three honest agents are still unplaced");
        for agent in 2..5 {
            walk.settled[agent] = true;
        }
        walk.held = vec![1, 4];
        assert!(
            !walk.finished(),
            "a node past ceil(k / n) is not completion"
        );
        walk.held = vec![3, 2];
        assert!(walk.finished());
    }

    #[test]
    fn crowded_counting_needs_communication_or_room_on_the_whiteboard() {
        let graph = path(2);
        let starts = [NodeId(0); 5];
        let silent = ModelAssumptions {
            communication: CommunicationModel::None,
            ..crowded()
        };
        assert_eq!(
            preflight(&graph, &starts, &silent),
            Err(WalkError::CrowdedNeedsCounting)
        );
        // The counter up to 3 needs 2 bits.
        let small = ModelAssumptions {
            node_memory: NodeMemoryModel::Whiteboard { max_bits: 1 },
            ..crowded()
        };
        assert_eq!(
            preflight(&graph, &starts, &small),
            Err(WalkError::WhiteboardTooSmall {
                needed: 2,
                available: 1
            })
        );
        let roomy = ModelAssumptions {
            communication: CommunicationModel::None,
            node_memory: NodeMemoryModel::Whiteboard { max_bits: 2 },
            ..crowded()
        };
        let (result, _) = simulate(&graph, &starts, &roomy, 3, 10_000, NoMetrics).unwrap();
        assert_eq!(result.termination, Termination::Completed);
        let mut held = occupancy(&result, 2);
        held.sort_unstable();
        assert_eq!(held, vec![2, 3]);
        assert_eq!(result.peak_whiteboard_bits, 2);
    }

    #[test]
    fn a_crashed_settler_stops_advertising_its_claim() {
        let graph = path(3);
        let mut walk = Walk::new(&graph, &[NodeId(0); 3], &ModelAssumptions::default(), 0);
        walk.settle_phase(&mut NoMetrics).unwrap();
        assert!(walk.settled[0], "the lowest ID settles the root");
        assert_eq!(walk.held, vec![1, 0, 0]);
        walk.crash(0);
        assert_eq!(walk.role[0], Role::Crashed);
        assert!(!walk.settled[0], "a crashed agent holds no live settlement");
        assert_eq!(walk.held, vec![0, 0, 0], "and no node looks claimed by it");
        assert_eq!(walk.settled_count(), 0);
        // Face to face, with no whiteboard, nothing marks the node: a later
        // arrival settles there.
        walk.settle_phase(&mut NoMetrics).unwrap();
        assert!(walk.settled[1], "agent 1 settles on the vacated node");
        assert_eq!(walk.held, vec![1, 0, 0]);
    }

    #[test]
    fn a_crashed_settlers_whiteboard_mark_stays_as_evidence() {
        let graph = path(3);
        let model = ModelAssumptions {
            node_memory: NodeMemoryModel::Whiteboard { max_bits: 1 },
            ..ModelAssumptions::default()
        };
        let mut walk = Walk::new(&graph, &[NodeId(0); 3], &model, 0);
        walk.settle_phase(&mut NoMetrics).unwrap();
        assert_eq!(walk.counter(NodeId(0)), 1);
        walk.crash(0);
        assert_eq!(walk.held, vec![0, 0, 0], "the live claim is gone");
        assert_eq!(walk.counter(NodeId(0)), 1, "the board keeps its mark");
        walk.settle_phase(&mut NoMetrics).unwrap();
        assert!(
            !walk.settled[1] && !walk.settled[2],
            "agents read the mark and do not settle on the node"
        );
        let mut frames = Vec::new();
        walk.observe(1, &mut |view| frames.push(view.boards.to_vec()));
        assert_eq!(frames[0], vec![2, 0, 0], "a claim with no settler on it");
    }

    #[test]
    fn a_crash_after_settling_on_a_three_node_path_at_seed_zero() {
        // Seed 0 makes agent 0 faulty, and it crashes in round 3, after it
        // settled the root in round 1.
        let graph = path(3);
        let model = ModelAssumptions {
            faults: FaultModel::Crash { count: 1 },
            ..ModelAssumptions::default()
        };
        assert_eq!(model.faults.faulty_agents(3, 0), vec![AgentId(0)]);
        assert_eq!(FaultModel::crash_round(AgentId(0), 0), 3);
        let mut crash_frame = None;
        let (result, _) = simulate_observed(
            &graph,
            &[NodeId(0); 3],
            &model,
            0,
            1000,
            NoMetrics,
            &mut |view| {
                if view.round == 2 {
                    assert!(view.settled[0], "settled before it crashes");
                    assert_eq!(view.roles[0], Role::Honest);
                }
                if view.round == 3 && crash_frame.is_none() {
                    crash_frame = Some((view.roles[0], view.settled[0]));
                }
            },
        )
        .unwrap();
        assert_eq!(result.termination, Termination::Completed);
        assert_eq!(result.faults.crashed, 1);
        assert_eq!(crash_frame, Some((Role::Crashed, false)));
        let crashed = result.agents[0];
        assert_eq!(crashed.role, Role::Crashed);
        assert!(!crashed.settled, "the crashed agent holds no settlement");
        assert_eq!(result.settled, 2, "only the two honest agents count");
        assert!(result.agents[1].settled && result.agents[2].settled);
        assert_ne!(result.agents[1].node, result.agents[2].node);
    }

    /// Agents `1` and `2` start together with a Byzantine agent `3` on node 0;
    /// agent `0` waits alone on node 3. Returns whether agent 1 settled in the
    /// first round.
    fn first_round_settles(faults: impl Fn(usize) -> FaultModel, ids: AgentIdModel) -> bool {
        let graph = complete(4);
        let starts = [NodeId(3), NodeId(0), NodeId(0), NodeId(0)];
        // A seed that makes agent 3, the highest ID, the faulty one.
        let seed = (0..200)
            .find(|&seed| faults(1).faulty_agents(4, seed) == vec![AgentId(3)])
            .expect("some seed picks agent 3");
        let model = ModelAssumptions {
            faults: faults(1),
            agent_ids: ids,
            ..ModelAssumptions::default()
        };
        let (result, _) = simulate(&graph, &starts, &model, seed, 1, NoMetrics).unwrap();
        assert_eq!(result.agents[3].role, Role::Byzantine);
        result.agents[1].settled
    }

    #[test]
    fn weak_byzantine_shows_its_true_id_and_strong_forges_the_lowest() {
        let weak = |count| FaultModel::WeakByzantine { count };
        let strong = |count| FaultModel::StrongByzantine { count };
        // Face to face, no whiteboard. The Byzantine agent has the highest ID.
        // A weak one shows it, loses the exchange, and agent 1 settles at once.
        assert!(first_round_settles(weak, AgentIdModel::Unique));
        // A strong one forges ID 0 and wins the exchange it never settles from,
        // so agent 1 is held back.
        assert!(!first_round_settles(strong, AgentIdModel::Unique));
    }

    #[test]
    fn weak_byzantine_blocks_only_when_its_own_id_is_the_lowest() {
        // Same node, but now the Byzantine agent has the lowest ID, 0: showing
        // its true ID wins the exchange, so even a weak one holds the node.
        let graph = complete(4);
        let starts = [NodeId(0), NodeId(0), NodeId(0), NodeId(3)];
        let faults = FaultModel::WeakByzantine { count: 1 };
        let seed = (0..200)
            .find(|&seed| faults.faulty_agents(4, seed) == vec![AgentId(0)])
            .unwrap();
        let model = ModelAssumptions {
            faults,
            ..ModelAssumptions::default()
        };
        let (result, _) = simulate(&graph, &starts, &model, seed, 1, NoMetrics).unwrap();
        assert!(!result.agents[1].settled && !result.agents[2].settled);
    }

    #[test]
    fn strong_byzantine_corrupts_bits_beyond_bit_zero_and_weak_does_not() {
        let graph = complete(6);
        let board = NodeMemoryModel::Whiteboard { max_bits: 16 };
        let peak = |faults, seed| {
            let model = ModelAssumptions {
                faults,
                node_memory: board,
                ..ModelAssumptions::default()
            };
            let (result, _) =
                simulate(&graph, &[NodeId(0); 3], &model, seed, 200, NoMetrics).unwrap();
            result.peak_whiteboard_bits
        };
        let mut strong_wide = 0;
        for seed in 0..8 {
            assert_eq!(
                peak(FaultModel::WeakByzantine { count: 1 }, seed),
                1,
                "a weak Byzantine agent never writes a whiteboard, seed {seed}"
            );
            if peak(FaultModel::StrongByzantine { count: 1 }, seed) > 1 {
                strong_wide += 1;
            }
        }
        assert!(strong_wide > 0, "a strong one writes bits other than bit 0");
    }

    #[test]
    fn a_lone_silent_agent_settles_and_no_agents_are_refused() {
        let graph = path(3);
        let silent = ModelAssumptions {
            communication: CommunicationModel::None,
            ..ModelAssumptions::default()
        };
        let (result, _) = simulate(&graph, &[NodeId(1)], &silent, 4, 100, NoMetrics).unwrap();
        assert_eq!(result.termination, Termination::Completed);
        assert_eq!(result.rounds, 1);
        assert_eq!(result.settled, 1);
        assert_eq!(
            simulate(&graph, &[], &silent, 4, 100, NoMetrics).map(|_| ()),
            Err(WalkError::NoAgents)
        );
    }

    #[test]
    fn silent_agents_split_up_and_each_settles_alone() {
        let graph = complete(5);
        let silent = ModelAssumptions {
            communication: CommunicationModel::None,
            ..ModelAssumptions::default()
        };
        for seed in 0..10 {
            let (result, _) =
                simulate(&graph, &[NodeId(0); 4], &silent, seed, 10_000, NoMetrics).unwrap();
            assert_eq!(result.termination, Termination::Completed, "seed {seed}");
            assert_eq!(result.settled_nodes().len(), 4);
        }
    }

    #[test]
    fn whiteboard_turns_follow_visible_ids_and_not_the_hidden_index() {
        let graph = complete(3);
        let first_settler = |ids: AgentIdModel, seed: u64| {
            let model = ModelAssumptions {
                agent_ids: ids,
                node_memory: NodeMemoryModel::Whiteboard { max_bits: 1 },
                ..ModelAssumptions::default()
            };
            let mut first = None;
            simulate_observed(
                &graph,
                &[NodeId(0); 2],
                &model,
                seed,
                1,
                NoMetrics,
                &mut |view| {
                    if view.round == 1 {
                        first = view.settled.iter().position(|&flag| flag);
                    }
                },
            )
            .unwrap();
            first
        };
        // Unique IDs give a fixed order: the lowest visible ID goes first.
        assert!((0..20).all(|seed| first_settler(AgentIdModel::Unique, seed) == Some(0)));
        // Anonymous agents draw their own tickets, so either one can go first.
        let firsts: BTreeSet<Option<usize>> = (0..40)
            .map(|seed| first_settler(AgentIdModel::Anonymous, seed))
            .collect();
        assert_eq!(firsts, BTreeSet::from([Some(0), Some(1)]));
    }

    /// A walk on a path with every node hosting an agent and nothing claimed.
    fn probe(graph: &PortGraph) -> Walk<'_> {
        Walk::new(
            graph,
            &[NodeId(0)],
            &ModelAssumptions {
                communication: CommunicationModel::Global,
                ..ModelAssumptions::default()
            },
            1,
        )
    }

    #[test]
    fn communication_relays_only_through_nodes_that_host_an_agent() {
        let graph = path(4);
        let walk = probe(&graph);
        let snapshot = EdgeDynamics::Static.snapshot(&graph, 1, 1);
        let mut claimed = vec![false; 4];
        claimed[0] = true;
        claimed[1] = true;
        // Node 1 is claimed and hosts an agent, which reports node 2 as free:
        // the walker on node 0 learns to go through port 0.
        let hosts = [true, true, false, false];
        let toward = walk.toward_unclaimed(&snapshot, NodeId(0), usize::MAX, &claimed, &hosts);
        assert_eq!(toward, vec![PortId(0)]);
        // Nobody stands on node 1 (a false claim from elsewhere, say): nothing
        // tells the walker what lies beyond, so no path is leaked.
        let hosts = [true, false, false, false];
        assert!(walk
            .toward_unclaimed(&snapshot, NodeId(0), usize::MAX, &claimed, &hosts)
            .is_empty());
        // The free node is out of range: two hops, one allowed.
        claimed[2] = true;
        let hosts = [true, true, true, false];
        assert!(walk
            .toward_unclaimed(&snapshot, NodeId(0), 2, &claimed, &hosts)
            .is_empty());
        assert_eq!(
            walk.toward_unclaimed(&snapshot, NodeId(0), 3, &claimed, &hosts),
            vec![PortId(0)]
        );
    }

    #[test]
    fn communication_hops_follow_only_edges_present_this_round() {
        let graph = path(4);
        let walk = probe(&graph);
        let mut claimed = vec![true, true, true, false];
        claimed[3] = false;
        let hosts = [true, true, true, false];
        let dynamics = EdgeDynamics::Periodic { period: 2 };
        // Find a round in which the middle edge 1-2 is absent but 0-1 is
        // present: the second hop of the walk is cut, though the full graph
        // would offer a path.
        let (cut, snapshot) = (1..40)
            .map(|round| (round, dynamics.snapshot(&graph, 5, round)))
            .find(|(_, snapshot)| {
                snapshot.is_present(NodeId(0), PortId(0))
                    && !snapshot.is_present(NodeId(1), PortId(1))
            })
            .expect("some round cuts the middle edge");
        assert!(
            walk.toward_unclaimed(&snapshot, NodeId(0), usize::MAX, &claimed, &hosts)
                .is_empty(),
            "round {cut}"
        );
        // And with every edge present the same search succeeds.
        let all = EdgeDynamics::Static.snapshot(&graph, 5, 1);
        assert_eq!(
            walk.toward_unclaimed(&all, NodeId(0), usize::MAX, &claimed, &hosts),
            vec![PortId(0)]
        );
    }

    #[test]
    fn communication_hops_respect_edge_direction() {
        // 0 -> 1 -> 2, one way. A walker on node 2 has no way back, so what
        // lies behind it is out of reach however many hops it may ask.
        let graph =
            PortGraph::from_directed_edges(3, &[(NodeId(0), NodeId(1)), (NodeId(1), NodeId(2))])
                .unwrap();
        let model = ModelAssumptions {
            communication: CommunicationModel::Global,
            direction: EdgeDirection::Directed,
            ..ModelAssumptions::default()
        };
        let walk = Walk::new(&graph, &[NodeId(2)], &model, 1);
        let snapshot = EdgeDynamics::Static.snapshot(&graph, 1, 1);
        let claimed = [false, true, true];
        let hosts = [false, true, true];
        assert!(walk
            .toward_unclaimed(&snapshot, NodeId(2), usize::MAX, &claimed, &hosts)
            .is_empty());
        let forward = [true, true, true];
        let walk = Walk::new(&graph, &[NodeId(0)], &model, 1);
        let claimed = [true, true, false];
        assert_eq!(
            walk.toward_unclaimed(&snapshot, NodeId(0), usize::MAX, &claimed, &forward),
            vec![PortId(0)]
        );
    }

    #[test]
    fn one_interval_dynamics_need_a_strongly_connected_directed_graph() {
        let one_way =
            PortGraph::from_directed_edges(3, &[(NodeId(0), NodeId(1)), (NodeId(1), NodeId(2))])
                .unwrap();
        let model = ModelAssumptions {
            dynamics: EdgeDynamics::OneIntervalConnected,
            direction: EdgeDirection::Directed,
            ..ModelAssumptions::default()
        };
        assert_eq!(
            preflight(&one_way, &[NodeId(0)], &model),
            Err(WalkError::Configuration(
                InvalidConfiguration::NotStronglyConnected
            ))
        );
        // A directed 3-cycle at seed 42 stays strongly connected every round,
        // so the run goes through.
        let cycle = PortGraph::from_directed_edges(
            3,
            &[
                (NodeId(0), NodeId(1)),
                (NodeId(1), NodeId(2)),
                (NodeId(2), NodeId(0)),
            ],
        )
        .unwrap();
        let (result, _) = simulate(&cycle, &[NodeId(0); 3], &model, 42, 1000, NoMetrics).unwrap();
        assert_eq!(result.termination, Termination::Completed);
    }
}
