//! BFS tree by agents: one layer per phase of `2Δ` rounds.
//!
//! From a dispersed start with a known root, the agents build a breadth-first
//! spanning tree: in phase `d` every agent of depth `d` visits its neighbours
//! one port at a time, and a visited agent with no depth takes depth `d + 1`
//! and the visitor's home as its parent. The method is the `O(DΔ)` one that
//! Chand, Kumar and Molla (arXiv:2506.19365) cite from their NETYS 2024 paper,
//! as the problem page states it. `docs/bfs-tree.md` gives the time model, the
//! agreed decisions and the hand trace that the tests reproduce round by round.
//!
//! # How it is simulated
//!
//! As in [`crate::leader_election`], every round is one commit through
//! [`apply_move_intents`], including the rounds of a phase in which nobody
//! moves. Where each agent stands, its incoming port and its home live in an
//! [`AgentStore`]; a visitor is vacated from its home while it is away, so the
//! store knows who is at home. What an agent remembers is its [`BfsMemory`]
//! and its child ports. The phase and round counters are the same for every
//! agent, because all of them start together and count the same rounds, so
//! the simulation keeps one copy of them.
//!
//! A visitor learns about a node only from the agents on the node it stands
//! on. The store's index finds the agent at home there in O(1); it is never
//! used to learn about a node no deciding agent stands on.
//!
//! # The root
//!
//! [`RootChoice::Known`] makes `AgentId(0)`, the agent with paper ID 1, the
//! root. [`RootChoice::Elected`] runs [`crate::leader_election`] first and the
//! elected leader starts the BFS in the next round. Both give the same root,
//! since the election elects the smallest ID.

use crate::leader_election::{self, ElectionError};
use ccm_core::{
    apply_move_intents, AgentId, AgentOutput, AgentState, AgentStatus, AgentStore, AgentStoreError,
    InvariantViolation, LogicalMemory, Metrics, MoveIntent, NodeId, PortGraph, PortId, RoundKind,
    SchedulerError, Termination,
};
use ccm_trace::{Checkpoint, Phase, Recorder, SimulationEvent};
use core::cmp::Reverse;
use core::fmt;

/// Words per agent in the repository's word model, besides its child ports:
/// ID, depth, parent port, `Δ`, the phase and the round in the phase. Each is
/// `O(log n)` bits. Every child port is one more word, counted as tree words;
/// [`memory_bits_per_agent`] gives the exact bits.
pub const MEMORY_WORDS_PER_AGENT: u64 = 6;

/// What an agent remembers besides its child ports and the shared counters.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BfsMemory {
    /// The paper ID, `AgentId + 1`.
    pub id: u32,
    /// Distance from the root, once known.
    pub depth: Option<u32>,
    /// The port at this agent's home leading to its parent's home; `None` at
    /// the root and before the agent has a depth.
    pub parent: Option<PortId>,
    /// How many child ports the agent has recorded.
    pub children: u16,
    /// Set at the end of the agent's own visiting phase, when its depth,
    /// parent and children are final.
    pub halted: bool,
}

/// Where the root comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RootChoice {
    /// The agent with paper ID 1, `AgentId(0)`, is the root.
    Known,
    /// Leader election runs first, and the elected leader is the root.
    Elected,
}

/// One agent in the final state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BfsAgent {
    pub node: NodeId,
    /// The node the agent started on.
    pub home: Option<NodeId>,
    pub memory: BfsMemory,
    /// Ports at the agent's home leading to its children, in the order they
    /// were recorded.
    pub child_ports: Vec<PortId>,
    /// The bits this agent stores, from `docs/bfs-tree.md`'s table.
    pub memory_bits: u64,
    /// `None` until the run completes.
    pub output: Option<AgentOutput>,
}

/// Counts that belong to this algorithm and have no CSV column.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BfsStats {
    /// `Δ`, which every agent knows.
    pub max_degree: u16,
    /// Phases of `2Δ` rounds completed.
    pub phases: u64,
    /// Rounds of the BFS's own phases, idle rounds included.
    pub bfs_rounds: u64,
    /// Leader election's rounds with [`RootChoice::Elected`]; 0 otherwise.
    pub election_rounds: u64,
    /// Trips out to a neighbour and back.
    pub visits: u64,
    /// Visits after which the node's agent took a depth from this visitor.
    pub adoptions: u64,
    /// Adoptions with more than one visitor on the node in that round, which
    /// went to the smallest ID.
    pub same_round_ties: u64,
    /// Visits that found the node's agent at home with a depth already.
    pub visits_to_agents_with_depth: u64,
    /// Visits that found nobody at home: the node's agent was itself visiting.
    pub visits_while_away: u64,
    /// The most bits any agent stores.
    pub max_memory_bits_per_agent: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BfsResult {
    pub termination: Termination,
    pub root_choice: RootChoice,
    /// The root agent; `None` only when the round limit stopped leader
    /// election before it decided.
    pub root: Option<AgentId>,
    pub agents: Vec<BfsAgent>,
    /// All rounds: leader election's, if it ran, plus the BFS's.
    pub rounds: u64,
    pub stats: BfsStats,
}

impl BfsResult {
    /// Every agent's output in agent-ID order, once the run has completed.
    #[must_use]
    pub fn outputs(&self) -> Option<Vec<AgentOutput>> {
        self.agents.iter().map(|agent| agent.output).collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BfsError {
    EmptyGraph,
    NoAgents,
    /// The BFS needs exactly one agent per node.
    AgentCountMismatch {
        agents: usize,
        nodes: usize,
    },
    InvalidStart(NodeId),
    /// Two agents start on the same node.
    NotDispersed,
    /// The model assumes a connected graph.
    Disconnected,
    /// Leader election failed with [`RootChoice::Elected`].
    Election(ElectionError),
    Store(AgentStoreError),
    Scheduler(SchedulerError),
    Invariant(InvariantViolation),
}

impl fmt::Display for BfsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyGraph => f.write_str("the graph has no nodes"),
            Self::NoAgents => f.write_str("there are no agents"),
            Self::AgentCountMismatch { agents, nodes } => write!(
                f,
                "the BFS tree needs one agent per node: {agents} agents on {nodes} nodes"
            ),
            Self::InvalidStart(node) => write!(f, "start node {} is outside the graph", node.0),
            Self::NotDispersed => {
                f.write_str("the BFS tree starts dispersed, with one agent on each node")
            }
            Self::Disconnected => f.write_str("the graph is not connected"),
            Self::Election(error) => write!(f, "leader election failed: {error}"),
            Self::Store(error) => write!(f, "{error:?}"),
            Self::Scheduler(error) => write!(f, "{error:?}"),
            Self::Invariant(error) => write!(f, "{error:?}"),
        }
    }
}

impl std::error::Error for BfsError {}

impl From<AgentStoreError> for BfsError {
    fn from(value: AgentStoreError) -> Self {
        Self::Store(value)
    }
}

impl From<SchedulerError> for BfsError {
    fn from(value: SchedulerError) -> Self {
        Self::Scheduler(value)
    }
}

/// The BFS's length from a dispersed start: `(ecc + 1) · 2Δ` rounds, where
/// `ecc` is the distance from the root's home to the node farthest from it.
#[must_use]
pub fn schedule_rounds(root_eccentricity: u64, max_degree: u16) -> u64 {
    root_eccentricity
        .saturating_add(1)
        .saturating_mul(2 * u64::from(max_degree))
}

/// Bits needed to write `value`, at least one.
fn width(value: u64) -> u64 {
    u64::from(u64::BITS - value.leading_zeros()).max(1)
}

/// The bits an agent on a home of degree `degree` stores, as tabled in
/// `docs/bfs-tree.md`: its ID, its depth or none, and the phase take
/// `⌊log₂ n⌋ + 1` bits each; its parent port or none and `Δ` take
/// `⌈log₂ (Δ + 1)⌉` each; the round in the phase `⌈log₂ 2Δ⌉`; and its child
/// ports one bit per port of its home.
#[must_use]
pub fn memory_bits_per_agent(n: usize, max_degree: u16, degree: u16) -> u64 {
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    let delta = u64::from(max_degree);
    let b = width(n);
    3 * b + 2 * width(delta) + width((2 * delta).saturating_sub(1)) + u64::from(degree)
}

/// Runs the BFS with caller-supplied metrics and recorder.
///
/// The agents start one per node. With [`RootChoice::Elected`] leader
/// election runs first. `round_limit` bounds all rounds together. Reaching it
/// returns the partial state as [`Termination::RoundLimitReached`], with no
/// outputs.
///
/// # Errors
///
/// Returns an error for an empty graph, no agents, a number of agents other
/// than the number of nodes, a start outside the graph, two agents on one
/// node, a graph that is not connected, a failed election, or a broken
/// invariant.
pub fn simulate<M: Metrics, R: Recorder>(
    graph: &PortGraph,
    starts: &[NodeId],
    root_choice: RootChoice,
    round_limit: u64,
    metrics: M,
    recorder: R,
) -> Result<(BfsResult, M, R), BfsError> {
    let nodes = graph.node_count();
    if nodes == 0 {
        return Err(BfsError::EmptyGraph);
    }
    if starts.is_empty() {
        return Err(BfsError::NoAgents);
    }
    if starts.len() != nodes {
        return Err(BfsError::AgentCountMismatch {
            agents: starts.len(),
            nodes,
        });
    }
    if let Some(&outside) = starts.iter().find(|node| node.index() >= nodes) {
        return Err(BfsError::InvalidStart(outside));
    }
    let mut seen = vec![false; nodes];
    if starts
        .iter()
        .any(|node| std::mem::replace(&mut seen[node.index()], true))
    {
        return Err(BfsError::NotDispersed);
    }
    if !connected(graph) {
        return Err(BfsError::Disconnected);
    }
    match root_choice {
        RootChoice::Known => Bfs::new(
            graph,
            starts,
            RootChoice::Known,
            AgentId(0),
            0,
            round_limit,
            metrics,
            recorder,
        )?
        .run(),
        RootChoice::Elected => elect_then_build(graph, starts, round_limit, metrics, recorder),
    }
}

/// Leader election first, then the BFS from the elected leader, in the next
/// round. If the round limit stops the election, the result has no root and
/// no outputs.
fn elect_then_build<M: Metrics, R: Recorder>(
    graph: &PortGraph,
    starts: &[NodeId],
    round_limit: u64,
    metrics: M,
    recorder: R,
) -> Result<(BfsResult, M, R), BfsError> {
    let nodes = graph.node_count();
    let root_choice = RootChoice::Elected;
    let (election, metrics, recorder) =
        leader_election::simulate(graph, starts, round_limit, metrics, recorder)
            .map_err(BfsError::Election)?;
    if election.termination != Termination::Completed {
        let delta = max_degree(graph);
        let agents = election
            .agents
            .iter()
            .enumerate()
            .map(|(index, agent)| BfsAgent {
                node: agent.node,
                home: agent.home,
                memory: BfsMemory {
                    id: paper_id(index),
                    ..BfsMemory::default()
                },
                child_ports: Vec::new(),
                memory_bits: memory_bits_per_agent(
                    nodes,
                    delta,
                    graph.degree(starts[index]).unwrap_or(0),
                ),
                output: None,
            })
            .collect();
        let result = BfsResult {
            termination: election.termination,
            root_choice,
            root: None,
            agents,
            rounds: election.rounds,
            stats: BfsStats {
                max_degree: delta,
                election_rounds: election.rounds,
                ..BfsStats::default()
            },
        };
        return Ok((result, metrics, recorder));
    }
    let mut leaders = election
        .agents
        .iter()
        .enumerate()
        .filter(|(_, agent)| agent.memory.is_leader)
        .map(|(index, _)| agent_id(index));
    let root = leaders
        .next()
        .ok_or(broken(InvariantViolation::InvalidParent))?;
    if leaders.next().is_some() {
        return Err(broken(InvariantViolation::InvalidParent));
    }
    Bfs::new(
        graph,
        starts,
        RootChoice::Elected,
        root,
        election.rounds,
        round_limit,
        metrics,
        recorder,
    )?
    .run()
}

/// Whether every node can be reached from node 0. A check on the input, made
/// before the run; no agent uses it.
fn connected(graph: &PortGraph) -> bool {
    let nodes = graph.node_count();
    let mut reached = vec![false; nodes];
    let mut queue = vec![NodeId(0)];
    reached[0] = true;
    let mut count = 1;
    while let Some(node) = queue.pop() {
        for (_, edge) in graph.ports(node) {
            if !reached[edge.neighbor.index()] {
                reached[edge.neighbor.index()] = true;
                count += 1;
                queue.push(edge.neighbor);
            }
        }
    }
    count == nodes
}

fn max_degree(graph: &PortGraph) -> u16 {
    (0..graph.node_count())
        .filter_map(|node| graph.degree(node_id(node)))
        .max()
        .unwrap_or(0)
}

fn agent_id(index: usize) -> AgentId {
    AgentId(u32::try_from(index).expect("AgentStore bounds the agent count by u32"))
}

fn node_id(index: usize) -> NodeId {
    NodeId(u32::try_from(index).expect("PortGraph bounds the node count by u32"))
}

fn paper_id(index: usize) -> u32 {
    u32::try_from(index + 1).expect("AgentStore bounds the agent count by u32")
}

const fn broken(violation: InvariantViolation) -> BfsError {
    BfsError::Invariant(violation)
}

/// Why the run stopped early.
enum Halt {
    Limit,
    Error(BfsError),
}

impl From<BfsError> for Halt {
    fn from(value: BfsError) -> Self {
        Self::Error(value)
    }
}

impl From<AgentStoreError> for Halt {
    fn from(value: AgentStoreError) -> Self {
        Self::Error(value.into())
    }
}

impl From<SchedulerError> for Halt {
    fn from(value: SchedulerError) -> Self {
        Self::Error(value.into())
    }
}

struct Bfs<'g, M, R> {
    graph: &'g PortGraph,
    store: AgentStore,
    memory: Vec<BfsMemory>,
    children: Vec<Vec<PortId>>,
    /// The degree of each agent's home: the ports it visits through.
    degrees: Vec<u16>,
    root_choice: RootChoice,
    root: AgentId,
    delta: u16,
    round_limit: u64,
    /// All rounds so far, leader election's included.
    rounds: u64,
    stats: BfsStats,
    metrics: M,
    recorder: R,
    /// Whether the last committed round moved anyone, so that some agent may
    /// still hold an incoming port.
    pins_set: bool,
    // Scratch buffers reused across rounds.
    intents: Vec<MoveIntent>,
    visitors: Vec<AgentId>,
    /// `(host, visitor)` for each visitor that found a depthless agent at home.
    candidates: Vec<(AgentId, AgentId)>,
    events: Vec<SimulationEvent>,
}

impl<'g, M: Metrics, R: Recorder> Bfs<'g, M, R> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        graph: &'g PortGraph,
        homes: &[NodeId],
        root_choice: RootChoice,
        root: AgentId,
        rounds: u64,
        round_limit: u64,
        metrics: M,
        recorder: R,
    ) -> Result<Self, BfsError> {
        let n = homes.len();
        let mut store = AgentStore::new(graph.node_count(), homes)?;
        for (index, &home) in homes.iter().enumerate() {
            store.mark_settled(agent_id(index), home)?;
        }
        let mut memory: Vec<BfsMemory> = (0..n)
            .map(|index| BfsMemory {
                id: paper_id(index),
                ..BfsMemory::default()
            })
            .collect();
        memory[root.index()].depth = Some(0);
        let degrees = homes
            .iter()
            .map(|&home| graph.degree(home).unwrap_or(0))
            .collect();
        let delta = max_degree(graph);
        Ok(Self {
            graph,
            store,
            memory,
            children: vec![Vec::new(); n],
            degrees,
            root_choice,
            root,
            delta,
            round_limit,
            rounds,
            stats: BfsStats {
                max_degree: delta,
                election_rounds: rounds,
                ..BfsStats::default()
            },
            metrics,
            recorder,
            pins_set: false,
            intents: Vec::with_capacity(n),
            visitors: Vec::with_capacity(n),
            candidates: Vec::with_capacity(n),
            events: Vec::new(),
        })
    }

    fn run(mut self) -> Result<(BfsResult, M, R), BfsError> {
        let n = self.memory.len();
        let agents = u64::try_from(n).unwrap_or(u64::MAX);
        self.metrics.observe_memory(LogicalMemory {
            agent_state_words: MEMORY_WORDS_PER_AGENT.saturating_mul(agents),
            ..LogicalMemory::default()
        });
        self.metrics.observe_state(0, 0, n);
        if self.root_choice == RootChoice::Known {
            self.record(Phase::Other);
        }

        let termination = match self.build() {
            Ok(()) => {
                self.validate_final()?;
                Termination::Completed
            }
            Err(Halt::Limit) => Termination::RoundLimitReached {
                limit: self.round_limit,
            },
            Err(Halt::Error(error)) => return Err(error),
        };
        let tree_words: u64 = self.memory.iter().map(|m| u64::from(m.children)).sum();
        self.metrics.observe_memory(LogicalMemory {
            agent_state_words: MEMORY_WORDS_PER_AGENT.saturating_mul(agents),
            tree_words,
            ..LogicalMemory::default()
        });
        let mut agents_out = Vec::with_capacity(n);
        for index in 0..n {
            let state = *self.state(agent_id(index));
            let memory = self.memory[index];
            let memory_bits = memory_bits_per_agent(n, self.delta, self.degrees[index]);
            self.stats.max_memory_bits_per_agent =
                self.stats.max_memory_bits_per_agent.max(memory_bits);
            agents_out.push(BfsAgent {
                node: state.node,
                home: state.home,
                memory,
                child_ports: std::mem::take(&mut self.children[index]),
                memory_bits,
                output: (termination == Termination::Completed).then(|| output(memory)),
            });
        }
        Ok((
            BfsResult {
                termination,
                root_choice: self.root_choice,
                root: Some(self.root),
                agents: agents_out,
                rounds: self.rounds,
                stats: self.stats,
            },
            self.metrics,
            self.recorder,
        ))
    }

    /// Phase after phase until the agents of the last depth have visited and
    /// halted.
    fn build(&mut self) -> Result<(), Halt> {
        if self.delta == 0 {
            // A single agent: no neighbours and no rounds; it is the root.
            let root = self.root;
            self.halt(&[root]);
            self.record(Phase::Other);
            return Ok(());
        }
        for depth in 0.. {
            // The agents of this depth visit; most ports first, so that the
            // visitors of round j are a prefix of the list.
            self.visitors.clear();
            for index in 0..self.memory.len() {
                if self.memory[index].depth == Some(depth) {
                    self.visitors.push(agent_id(index));
                }
            }
            if self.visitors.is_empty() {
                break;
            }
            let degrees = &self.degrees;
            self.visitors
                .sort_unstable_by_key(|agent| (Reverse(degrees[agent.index()]), *agent));
            for j in 0..self.delta {
                let count = self
                    .visitors
                    .partition_point(|agent| self.degrees[agent.index()] > j);
                self.visit_out(PortId(j), count)?;
                self.visit_back(depth, PortId(j), count, j + 1 == self.delta)?;
            }
            self.stats.phases += 1;
            self.metrics.macro_round();
            let deepest = self
                .memory
                .iter()
                .filter_map(|memory| memory.depth)
                .max()
                .unwrap_or(0);
            let undecided = self.memory.iter().filter(|m| m.depth.is_none()).count();
            self.metrics.observe_state(
                undecided,
                usize::try_from(deepest).unwrap_or(usize::MAX),
                self.memory.len(),
            );
        }
        Ok(())
    }

    /// An out round: the first `count` visitors leave home through `port`.
    fn visit_out(&mut self, port: PortId, count: usize) -> Result<(), Halt> {
        self.check_limit()?;
        self.intents.clear();
        for index in 0..count {
            let agent = self.visitors[index];
            let home = self.store.vacate_home(agent)?;
            self.intents.push(MoveIntent {
                agent,
                from: home,
                port,
            });
            if self.recorder.enabled() {
                self.events.push(SimulationEvent::AgentStateChanged {
                    agent,
                    from: AgentStatus::Settled,
                    to: AgentStatus::SettledScout,
                });
            }
        }
        self.commit(RoundKind::ProbeOut)?;
        for _ in 0..count {
            self.metrics.port_probe();
            self.metrics.probe_out_traversal();
        }
        self.stats.visits += u64::try_from(count).unwrap_or(u64::MAX);
        self.record(Phase::VisitOut);
        Ok(())
    }

    /// A back round: each visitor looks at the node it stands on. A depthless
    /// agent at home there takes depth `depth + 1`, with the smallest visitor
    /// of this round as its parent. Then the visitors go back through the port
    /// they arrived by. At the end of the phase they halt.
    fn visit_back(
        &mut self,
        depth: u32,
        port: PortId,
        count: usize,
        last_of_phase: bool,
    ) -> Result<(), Halt> {
        self.check_limit()?;
        self.intents.clear();
        self.candidates.clear();
        for index in 0..count {
            let visitor = self.visitors[index];
            let state = *self.state(visitor);
            let node = state.node;
            match self.store.settled_agent_at(node) {
                Some(host) => {
                    // Only depth-d agents leave home in phase d, so the agent
                    // settled here is the node's own agent. Checked, never
                    // assumed.
                    let host_state = self.state(host);
                    if host_state.node != node || host_state.home != Some(node) {
                        return Err(broken(InvariantViolation::InvalidAgentNode).into());
                    }
                    if self.memory[host.index()].depth.is_none() {
                        self.candidates.push((host, visitor));
                    } else {
                        self.stats.visits_to_agents_with_depth += 1;
                    }
                }
                // The node's agent is itself visiting: it has depth d already.
                None => self.stats.visits_while_away += 1,
            }
            let back = state
                .arrival_port
                .ok_or(broken(InvariantViolation::InvalidTraversal))?;
            self.intents.push(MoveIntent {
                agent: visitor,
                from: node,
                port: back,
            });
        }
        self.adopt(depth, port)?;
        self.commit(RoundKind::ProbeBack)?;
        for index in 0..count {
            let visitor = self.visitors[index];
            let state = *self.state(visitor);
            if state.home != Some(state.node) {
                return Err(broken(InvariantViolation::InvalidTraversal).into());
            }
            self.store.return_home(visitor)?;
            self.metrics.probe_back_traversal();
            if self.recorder.enabled() {
                self.events.push(SimulationEvent::AgentStateChanged {
                    agent: visitor,
                    from: AgentStatus::SettledScout,
                    to: AgentStatus::Settled,
                });
            }
        }
        if last_of_phase {
            let visitors = std::mem::take(&mut self.visitors);
            self.halt(&visitors);
            self.visitors = visitors;
        }
        self.record(Phase::VisitBack);
        Ok(())
    }

    /// Each depthless host found this round takes depth `depth + 1` and the
    /// smallest visitor on its node as its parent (decision 1: the first visit
    /// wins, and within a round the smallest ID). The parent records `port`,
    /// the port it left home through, as a child port. Every visitor sees who
    /// is on the node, so each knows at once whether it was chosen.
    fn adopt(&mut self, depth: u32, port: PortId) -> Result<(), Halt> {
        if self.candidates.is_empty() {
            return Ok(());
        }
        self.candidates.sort_unstable();
        let mut index = 0;
        while index < self.candidates.len() {
            let (host, parent) = self.candidates[index];
            let mut end = index + 1;
            while end < self.candidates.len() && self.candidates[end].0 == host {
                end += 1;
            }
            if end - index > 1 {
                self.stats.same_round_ties += 1;
            }
            index = end;

            let parent_state = *self.state(parent);
            let child_node = parent_state.node;
            let parent_node = parent_state
                .home
                .ok_or(broken(InvariantViolation::InvalidParent))?;
            let child_port = parent_state
                .arrival_port
                .ok_or(broken(InvariantViolation::InvalidTraversal))?;
            let host_memory = &mut self.memory[host.index()];
            host_memory.depth = Some(depth + 1);
            host_memory.parent = Some(child_port);
            self.children[parent.index()].push(port);
            let parent_memory = &mut self.memory[parent.index()];
            parent_memory.children = parent_memory.children.saturating_add(1);
            self.stats.adoptions += 1;
            if self.recorder.enabled() {
                self.events.push(SimulationEvent::TreeEdgeAdded {
                    parent,
                    child: host,
                    parent_node,
                    child_node,
                    parent_port: Some(port),
                    child_port: Some(child_port),
                });
            }
        }
        Ok(())
    }

    /// The agents in `agents` have visited every neighbour: their output is
    /// final and they halt (decision 2).
    fn halt(&mut self, agents: &[AgentId]) {
        for &agent in agents {
            let memory = &mut self.memory[agent.index()];
            memory.halted = true;
            let decided = output(*memory);
            if self.recorder.enabled() {
                self.events.push(SimulationEvent::OutputDecided {
                    agent,
                    output: decided,
                });
            }
        }
    }

    fn check_limit(&self) -> Result<(), Halt> {
        if self.rounds >= self.round_limit {
            Err(Halt::Limit)
        } else {
            Ok(())
        }
    }

    /// One synchronous round: the moves in `self.intents`, possibly none, are
    /// validated and committed together, and the round is counted.
    fn commit(&mut self, kind: RoundKind) -> Result<(), Halt> {
        if self.intents.is_empty() {
            // Nobody moves. Incoming ports still become ⊥, as in every round.
            if self.pins_set {
                self.store.begin_step();
                self.pins_set = false;
            }
        } else {
            apply_move_intents(
                self.graph,
                &mut self.store,
                &mut self.intents,
                &mut self.metrics,
            )?;
            self.pins_set = true;
        }
        self.rounds += 1;
        self.stats.bfs_rounds += 1;
        self.metrics.logical_rounds(kind, 1);
        if self.recorder.enabled() {
            for index in 0..self.intents.len() {
                let intent = self.intents[index];
                let state = *self.state(intent.agent);
                self.events.push(SimulationEvent::AgentMoved {
                    agent: intent.agent,
                    from: intent.from,
                    to: state.node,
                    out_port: intent.port,
                    in_port: state.arrival_port,
                });
            }
        }
        Ok(())
    }

    /// Records the end of a round: its phase and events, then a checkpoint,
    /// when a recorder is listening.
    fn record(&mut self, phase: Phase) {
        if !self.recorder.enabled() {
            self.events.clear();
            return;
        }
        let step = self.rounds;
        self.recorder
            .record_event(step, SimulationEvent::PhaseStarted { phase });
        for event in self.events.drain(..) {
            self.recorder.record_event(step, event);
        }
        let agents = self.store.len();
        let checkpoint = Checkpoint {
            step,
            agent_nodes: (0..agents).map(|i| self.state(agent_id(i)).node).collect(),
            agent_statuses: (0..agents)
                .map(|i| self.state(agent_id(i)).status)
                .collect(),
            home_nodes: (0..agents).map(|i| self.state(agent_id(i)).home).collect(),
            settled_agents: (0..self.graph.node_count())
                .map(|n| self.store.settled_agent_at(node_id(n)))
                .collect(),
            transit_from: Vec::new(),
        };
        self.recorder.record_checkpoint(checkpoint);
    }

    fn state(&self, agent: AgentId) -> &AgentState {
        self.store
            .get(agent)
            .expect("every agent ID comes from the store")
    }

    /// The end of the run: every agent is at home, settled, with a depth, and
    /// halted; the child records number `n − 1`.
    fn validate_final(&self) -> Result<(), BfsError> {
        for index in 0..self.store.len() {
            let agent = agent_id(index);
            let state = self.state(agent);
            if state.status != AgentStatus::Settled
                || state.home != Some(state.node)
                || self.store.settled_agent_at(state.node) != Some(agent)
            {
                return Err(broken(InvariantViolation::OwnershipIndexMismatch));
            }
            let memory = self.memory[index];
            if memory.depth.is_none() || !memory.halted {
                return Err(broken(InvariantViolation::InvalidParent));
            }
        }
        let records: usize = self.children.iter().map(Vec::len).sum();
        if records + 1 != self.store.len() {
            return Err(broken(InvariantViolation::InvalidParent));
        }
        Ok(())
    }
}

fn output(memory: BfsMemory) -> AgentOutput {
    AgentOutput::BfsTree {
        depth: memory.depth.unwrap_or(0),
        parent: memory.parent,
        children: memory.children,
    }
}
