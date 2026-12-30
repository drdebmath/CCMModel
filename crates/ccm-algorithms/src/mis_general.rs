//! Maximal independent set by agents from an arbitrary start.
//!
//! Implements Section 4.2 (multi-source) of Chand, Molla and Sivasubramaniam,
//! *Run for Cover: Dominating Set via Mobile Agents* (arXiv:2309.02200v1), with
//! `PROCEDURE_MYN` of its Section 3.2, the DFS of Section 3.1 and the colouring
//! rule of Section 4.1. `docs/mis-general.md` gives the time model, the agreed
//! decisions (G1–G22), the bound and the memory table.
//!
//! # Phases
//!
//! 1. Dispersion by [`crate::general_disp`] (substituted for the paper's
//!    reference 13), whose parent pointers form a forest.
//! 2. An initial downcast: every agent learns its tree root's ID.
//! 3. `ℓ` election phases, `ℓ` the number of start nodes: MYN between
//!    neighbours, an upcast to the roots and a downcast from them.
//! 4. The root `r*` of the smallest label walks the graph depth first once,
//!    and every agent fixes its colour on the first visit.
//!
//! # How it is simulated
//!
//! Every round is one commit through [`apply_move_intents`], idle rounds
//! included. Where each agent stands, its incoming port and its home live in an
//! [`AgentStore`]; an agent away from home is vacated, so the store knows who
//! is at home. What an agent remembers is its [`MisGeneralMemory`] and the
//! knowledge `n`, `Δ` and `ℓ`. The stage and round counters are the same for
//! every agent, so the simulation keeps one copy. `r*`'s own walking state
//! (the direction and the colour of the node just left) lives in the walk.
//!
//! A deciding agent reads only the agents on the node it stands on.

use crate::general_disp::{self, GeneralError, GeneralResult};
use crate::leader_election::id_bits;
use ccm_core::{
    apply_move_intents, AgentId, AgentOutput, AgentState, AgentStatus, AgentStore, AgentStoreError,
    InvariantViolation, LogicalMemory, Metrics, MisColour, MoveIntent, NodeId, PortGraph, PortId,
    RoundKind, SchedulerError, Termination,
};
use ccm_trace::{Checkpoint, Phase, Recorder, SimulationEvent};
use core::fmt;

/// Words per agent for this module's own variables (decision G21), one per row
/// of the table in `docs/mis-general.md`. `GeneralDisp`'s words are reported by
/// `GeneralDisp` itself.
pub const MEMORY_WORDS_PER_AGENT: u64 = 17;

/// The paper's three colours. White is internal and never an output.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Colour {
    #[default]
    White,
    Grey,
    Black,
}

impl Colour {
    /// The output colour, or `None` while the agent is still white.
    #[must_use]
    pub const fn output(self) -> Option<MisColour> {
        match self {
            Self::White => None,
            Self::Grey => Some(MisColour::Grey),
            Self::Black => Some(MisColour::Black),
        }
    }
}

/// What an agent remembers after dispersion.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MisGeneralMemory {
    /// The paper ID, `AgentId + 1`.
    pub id: u32,
    /// The port at this agent's home to its parent: `GeneralDisp`'s tree until
    /// `r*`'s DFS rewrites it; `None` at a root.
    pub parent: Option<PortId>,
    /// Section 3.1's `treelabel`: the smallest root ID heard of.
    pub label: u32,
    /// Visited by `r*`'s new DFS.
    pub visited: bool,
    /// The last port `r*` took out of this agent's node.
    pub child: Option<PortId>,
    pub colour: Colour,
}

/// One agent in the final state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MisGeneralAgent {
    pub node: NodeId,
    /// The node the agent dispersed to, or `None` if the round limit stopped
    /// `GeneralDisp` before it had one.
    pub home: Option<NodeId>,
    pub memory: MisGeneralMemory,
    /// `None` until the run completes.
    pub output: Option<AgentOutput>,
}

/// Counts that belong to this algorithm and have no CSV column. In a completed
/// run `rounds` is `dispersion + init + myn + cast + walk + scan`; a run stopped
/// by the round limit may leave out the rounds of the stage it stopped in.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MisGeneralStats {
    /// `ℓ`, the number of distinct start nodes, which every agent knows.
    pub distinct_starts: usize,
    /// `b = ⌊log₂ n⌋ + 1`.
    pub id_bits: u32,
    /// `Δ`, which every agent knows.
    pub max_degree: u16,
    /// `T_disp`: `GeneralDisp`'s steps.
    pub dispersion_rounds: u64,
    /// `T_init`: the initial label downcast, `(n − 1) · 4b`.
    pub init_rounds: u64,
    /// MYN rounds of all phases, `ℓ · b · 2Δ`.
    pub myn_rounds: u64,
    /// Upcast and downcast rounds of all phases, `ℓ · 2 · (n − 1) · 4b`.
    pub cast_rounds: u64,
    /// `T_walk`: `r*`'s DFS moves.
    pub walk_rounds: u64,
    /// `T_scan`: `2 · scanned_degree_sum`.
    pub scan_rounds: u64,
    /// Election phases completed.
    pub phases: u64,
    /// Trips out and back in MYN and the casts.
    pub visits: u64,
    /// Trips that found an agent at home.
    pub meetings: u64,
    /// `r*`'s moves in the forward state.
    pub forward_moves: u64,
    /// `r*`'s moves back through a parent port.
    pub backtracks: u64,
    /// `r*`'s returns after arriving forward on a visited node. Also counted as
    /// backtracks in `ComplexityMetrics`.
    pub bounces: u64,
    /// Agents that scanned: those whose DFS parent was not black.
    pub scans: u64,
    /// `Σ δ(v)` over the scanned nodes.
    pub scanned_degree_sum: u64,
    /// Agents that turned grey at once because their parent was black.
    pub parent_black_shortcuts: u64,
    /// `r*`, once elected.
    pub leader: Option<AgentId>,
    /// The bits an agent stores, from `docs/mis-general.md`'s table.
    pub memory_bits_per_agent: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MisGeneralResult {
    pub termination: Termination,
    pub agents: Vec<MisGeneralAgent>,
    pub rounds: u64,
    pub stats: MisGeneralStats,
}

impl MisGeneralResult {
    /// Every agent's output in agent-ID order, once the run has completed.
    #[must_use]
    pub fn outputs(&self) -> Option<Vec<AgentOutput>> {
        self.agents.iter().map(|agent| agent.output).collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MisGeneralError {
    EmptyGraph,
    NoAgents,
    /// The algorithm needs exactly one agent per node.
    AgentCountMismatch {
        agents: usize,
        nodes: usize,
    },
    InvalidStart(NodeId),
    /// The model assumes a connected graph.
    Disconnected,
    /// The labels still differed after the `ℓ` phases.
    NotConverged {
        phases: usize,
    },
    Dispersion(GeneralError),
    Store(AgentStoreError),
    Scheduler(SchedulerError),
    Invariant(InvariantViolation),
}

impl fmt::Display for MisGeneralError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyGraph => f.write_str("the graph has no nodes"),
            Self::NoAgents => f.write_str("there are no agents"),
            Self::AgentCountMismatch { agents, nodes } => write!(
                f,
                "MIS by agents (general start) needs one agent per node: {agents} agents on {nodes} nodes"
            ),
            Self::InvalidStart(node) => write!(f, "start node {} is outside the graph", node.0),
            Self::Disconnected => f.write_str("the graph is not connected"),
            Self::NotConverged { phases } => {
                write!(f, "the tree labels did not agree after {phases} phases")
            }
            Self::Dispersion(error) => write!(f, "GeneralDisp failed: {error}"),
            Self::Store(error) => write!(f, "{error:?}"),
            Self::Scheduler(error) => write!(f, "{error:?}"),
            Self::Invariant(error) => write!(f, "{error:?}"),
        }
    }
}

impl std::error::Error for MisGeneralError {}

impl From<AgentStoreError> for MisGeneralError {
    fn from(value: AgentStoreError) -> Self {
        Self::Store(value)
    }
}

impl From<SchedulerError> for MisGeneralError {
    fn from(value: SchedulerError) -> Self {
        Self::Scheduler(value)
    }
}

/// The round bound (decisions G11 and G20):
///
/// ```text
/// T_disp + (n − 1)·4b + ℓ·(b·2Δ + 2·(n − 1)·4b) + (4m − 2n + 2) + (4m − 2·δ(r*))
/// ```
///
/// `root_degree` is `δ(r*)`. A smaller value, such as the graph's minimum
/// degree (decision G22), gives a bound that holds for any root.
#[must_use]
pub fn round_bound(
    graph: &PortGraph,
    distinct_starts: usize,
    dispersion_rounds: u64,
    root_degree: u16,
) -> u64 {
    let wide = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
    let n = wide(graph.node_count());
    let m = wide(graph.edge_count());
    let b = u64::from(id_bits(graph.node_count()));
    let delta = u64::from(max_degree(graph));
    let cast = n.saturating_sub(1).saturating_mul(4 * b);
    let phase = (2 * b * delta).saturating_add(cast.saturating_mul(2));
    let walk = 4u64
        .saturating_mul(m)
        .saturating_add(2)
        .saturating_sub(2u64.saturating_mul(n));
    let scan = 4u64
        .saturating_mul(m)
        .saturating_sub(2 * u64::from(root_degree));
    dispersion_rounds
        .saturating_add(cast)
        .saturating_add(wide(distinct_starts).saturating_mul(phase))
        .saturating_add(walk)
        .saturating_add(scan)
}

/// Bits needed to write `value`, at least one.
fn width(value: u64) -> u64 {
    u64::from(u64::BITS - value.leading_zeros()).max(1)
}

/// The bits an agent stores for this module's own variables, as tabled in
/// `docs/mis-general.md`.
#[must_use]
pub fn memory_bits_per_agent(n: usize, max_degree: u16) -> u64 {
    let b = u64::from(id_bits(n));
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    let delta = u64::from(max_degree);
    let w_n = width(n);
    let port = width(delta);
    // ID, n, Δ, ℓ, label, parent, child.
    w_n + w_n + port + w_n + w_n + port + port
        // Phase, stage, step in the stage, round in the step.
        + w_n + 3 + w_n + width((2 * delta).max(4 * b).saturating_sub(1))
        // Colour, visited, direction, colour left, leader flag, coloured count.
        + 2 + 1 + 1 + 1 + 1 + w_n
}

/// Runs the algorithm with caller-supplied metrics and recorder.
///
/// `round_limit` bounds all rounds together. Reaching it returns the partial
/// state as [`Termination::RoundLimitReached`], with no outputs.
///
/// # Errors
///
/// Returns an error for an empty graph, no agents, a number of agents other
/// than the number of nodes, a start outside the graph, a graph that is not
/// connected, labels that have not agreed after `ℓ` phases, a failed
/// dispersion, or a broken invariant.
pub fn simulate<M: Metrics, R: Recorder>(
    graph: &PortGraph,
    starts: &[NodeId],
    round_limit: u64,
    metrics: M,
    recorder: R,
) -> Result<(MisGeneralResult, M, R), MisGeneralError> {
    let nodes = graph.node_count();
    if nodes == 0 {
        return Err(MisGeneralError::EmptyGraph);
    }
    if starts.is_empty() {
        return Err(MisGeneralError::NoAgents);
    }
    if starts.len() != nodes {
        return Err(MisGeneralError::AgentCountMismatch {
            agents: starts.len(),
            nodes,
        });
    }
    if let Some(&outside) = starts.iter().find(|node| node.index() >= nodes) {
        return Err(MisGeneralError::InvalidStart(outside));
    }
    if !connected(graph) {
        return Err(MisGeneralError::Disconnected);
    }
    let mut occupied = vec![false; nodes];
    let distinct_starts = starts
        .iter()
        .filter(|node| !std::mem::replace(&mut occupied[node.index()], true))
        .count();
    let delta = max_degree(graph);
    let mut tally = MisGeneralStats {
        distinct_starts,
        id_bits: id_bits(nodes),
        max_degree: delta,
        memory_bits_per_agent: memory_bits_per_agent(nodes, delta),
        ..MisGeneralStats::default()
    };

    // Section 4.2: dispersion first, by GeneralDisp (decision G2).
    let (dispersal, mut metrics, recorder) =
        general_disp::simulate(graph, starts, round_limit, metrics, recorder)
            .map_err(MisGeneralError::Dispersion)?;
    tally.dispersion_rounds = dispersal.steps;
    if dispersal.termination != Termination::Completed {
        let agents = dispersal
            .agents
            .iter()
            .enumerate()
            .map(|(index, agent)| MisGeneralAgent {
                node: agent.node,
                home: agent.home,
                memory: MisGeneralMemory {
                    id: paper_id(index),
                    label: paper_id(index),
                    ..MisGeneralMemory::default()
                },
                output: None,
            })
            .collect();
        let result = MisGeneralResult {
            termination: dispersal.termination,
            agents,
            rounds: dispersal.steps,
            stats: tally,
        };
        return Ok((result, metrics, recorder));
    }

    let (store, memory, events) = hand_off(graph, &dispersal, &mut metrics, recorder.enabled())?;
    Simulation {
        graph,
        store,
        memory,
        round_limit,
        rounds: dispersal.steps,
        stats: tally,
        metrics,
        recorder,
        intents: Vec::with_capacity(nodes),
        visitors: Vec::with_capacity(nodes),
        events,
        max_depth: 0,
    }
    .run()
}

/// Section 4.2's step from dispersion to the election (decisions G3 and G4):
/// every agent's node is its home, a waiting leader's too, and `GeneralDisp`'s
/// parent pointers are the forest. Local computation, no round.
fn hand_off<M: Metrics>(
    graph: &PortGraph,
    dispersal: &GeneralResult,
    metrics: &mut M,
    traced: bool,
) -> Result<HandOff, MisGeneralError> {
    let nodes = graph.node_count();
    let homes: Vec<NodeId> = dispersal.agents.iter().map(|agent| agent.node).collect();
    let mut store = AgentStore::new(nodes, &homes)?;
    let mut events = Vec::new();
    let mut memory = Vec::with_capacity(nodes);
    for (index, agent) in dispersal.agents.iter().enumerate() {
        store.mark_settled(agent_id(index), agent.node)?;
        if !agent.memory.settled {
            // A final waiting leader becomes its node's agent.
            metrics.settlement();
            if traced {
                events.push(SimulationEvent::AgentSettled {
                    agent: agent_id(index),
                    node: agent.node,
                });
            }
        }
        // Decision (user-approved), G17: a leader whose last move GeneralDisp's
        // slot 12 did not record takes the port it arrived by.
        let parent = agent.unrecorded_pin.or(agent.memory.parent);
        if parent.is_some_and(|port| graph.traverse(agent.node, port).is_none()) {
            return Err(broken(InvariantViolation::InvalidParent));
        }
        memory.push(MisGeneralMemory {
            id: paper_id(index),
            parent,
            label: paper_id(index),
            ..MisGeneralMemory::default()
        });
    }
    Ok((store, memory, events))
}

/// The agents' homes, memory and pending trace events at the hand-off.
type HandOff = (AgentStore, Vec<MisGeneralMemory>, Vec<SimulationEvent>);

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

const fn broken(violation: InvariantViolation) -> MisGeneralError {
    MisGeneralError::Invariant(violation)
}

/// Why the run stopped early.
enum Halt {
    Limit,
    Error(MisGeneralError),
}

impl From<MisGeneralError> for Halt {
    fn from(value: MisGeneralError) -> Self {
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

/// What a visit is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Visit {
    /// MYN: both sides take the smaller label.
    Meet,
    /// The child gives its parent its label.
    Up,
    /// The child takes its parent's label.
    Down,
}

/// How `r*` crosses an edge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Crossing {
    Forward,
    Backtrack,
    /// Backtrack after arriving forward on a visited node.
    Bounce,
}

struct Simulation<'g, M, R> {
    graph: &'g PortGraph,
    store: AgentStore,
    memory: Vec<MisGeneralMemory>,
    round_limit: u64,
    /// All rounds so far, `GeneralDisp`'s included.
    rounds: u64,
    stats: MisGeneralStats,
    metrics: M,
    recorder: R,
    // Scratch buffers reused across rounds.
    intents: Vec<MoveIntent>,
    visitors: Vec<AgentId>,
    events: Vec<SimulationEvent>,
    /// Depth of the new DFS tree, for `maximum_tree_depth`.
    max_depth: usize,
}

impl<M: Metrics, R: Recorder> Simulation<'_, M, R> {
    fn run(mut self) -> Result<(MisGeneralResult, M, R), MisGeneralError> {
        let n = self.memory.len();
        let agents = u64::try_from(n).unwrap_or(u64::MAX);
        self.metrics.observe_memory(LogicalMemory {
            agent_state_words: MEMORY_WORDS_PER_AGENT.saturating_mul(agents),
            ..LogicalMemory::default()
        });
        self.metrics.observe_state(0, 0, n);

        let termination = match self.elect().and_then(|leader| self.walk(leader)) {
            Ok(()) => {
                self.validate_final()?;
                Termination::Completed
            }
            Err(Halt::Limit) => Termination::RoundLimitReached {
                limit: self.round_limit,
            },
            Err(Halt::Error(error)) => return Err(error),
        };
        let completed = termination == Termination::Completed;
        let agents = (0..n)
            .map(|index| {
                let state = self.state(agent_id(index));
                let memory = self.memory[index];
                MisGeneralAgent {
                    node: state.node,
                    home: state.home,
                    memory,
                    output: memory
                        .colour
                        .output()
                        .filter(|_| completed)
                        .map(|colour| AgentOutput::Mis { colour }),
                }
            })
            .collect();
        Ok((
            MisGeneralResult {
                termination,
                agents,
                rounds: self.rounds,
                stats: self.stats,
            },
            self.metrics,
            self.recorder,
        ))
    }

    /// Section 4.2's leader election: the initial downcast (decisions G5, G8),
    /// then `ℓ` phases of MYN, upcast and downcast (decisions G6, G7). Returns
    /// `r*`.
    fn elect(&mut self) -> Result<AgentId, Halt> {
        let before = self.rounds;
        self.cast(Visit::Down)?;
        self.stats.init_rounds = self.rounds - before;

        for _ in 0..self.stats.distinct_starts {
            let before = self.rounds;
            self.meet_your_neighbours()?;
            self.stats.myn_rounds += self.rounds - before;
            let before = self.rounds;
            self.cast(Visit::Up)?;
            self.cast(Visit::Down)?;
            self.stats.cast_rounds += self.rounds - before;
            self.stats.phases += 1;
        }

        // A check made by the simulator: no agent can see it.
        let label = self.memory[0].label;
        if self.memory.iter().any(|memory| memory.label != label) {
            return Err(MisGeneralError::NotConverged {
                phases: self.stats.distinct_starts,
            }
            .into());
        }
        // r* is the root whose ID is the label (decision G5).
        let leader = AgentId(label - 1);
        if self.memory[leader.index()].parent.is_some() {
            return Err(broken(InvariantViolation::InvalidParent).into());
        }
        self.stats.leader = Some(leader);
        Ok(leader)
    }

    /// Section 3.2, Algorithm 1: `b` blocks, rightmost bit first. In a block an
    /// agent whose bit is 1 visits its ports in ascending order, out and back,
    /// and stays home for ports it does not have (decision G7).
    fn meet_your_neighbours(&mut self) -> Result<(), Halt> {
        for bit in 0..self.stats.id_bits {
            for port in 0..self.stats.max_degree {
                self.visitors.clear();
                for index in 0..self.memory.len() {
                    let agent = agent_id(index);
                    let home = self.state(agent).node;
                    if self.bit(agent, bit) && port < self.graph.degree(home).unwrap_or(0) {
                        self.visitors.push(agent);
                    }
                }
                self.visit(Visit::Meet, |_| PortId(port))?;
            }
        }
        Ok(())
    }

    /// Section 4.2's up-casting or down-casting (decision G8): `n − 1` hop
    /// windows. A window has a sub-slot for every ID bit, rightmost first, and
    /// value 1 then 0, in which the agents whose bit has that value visit their
    /// parent, out and back. Roots never visit.
    fn cast(&mut self, kind: Visit) -> Result<(), Halt> {
        for _ in 1..self.memory.len() {
            for bit in 0..self.stats.id_bits {
                for value in [true, false] {
                    self.visitors.clear();
                    for index in 0..self.memory.len() {
                        let agent = agent_id(index);
                        if self.memory[index].parent.is_some() && self.bit(agent, bit) == value {
                            self.visitors.push(agent);
                        }
                    }
                    self.visit(kind, |memory| {
                        memory.parent.expect("only agents with a parent visit")
                    })?;
                }
            }
        }
        Ok(())
    }

    /// Two rounds: each of `self.visitors` leaves home through its port, meets
    /// the agent at home there if there is one, and comes back. The labels
    /// exchanged are those held at the start of the round.
    fn visit(
        &mut self,
        kind: Visit,
        port: impl Fn(&MisGeneralMemory) -> PortId,
    ) -> Result<(), Halt> {
        let (out_phase, back_phase) = match kind {
            Visit::Meet => (Phase::VisitOut, Phase::VisitBack),
            Visit::Up => (Phase::CastUp, Phase::CastUp),
            Visit::Down => (Phase::CastDown, Phase::CastDown),
        };

        // Out round.
        self.check_limit()?;
        self.intents.clear();
        for index in 0..self.visitors.len() {
            let agent = self.visitors[index];
            let home = self.store.vacate_home(agent)?;
            self.intents.push(MoveIntent {
                agent,
                from: home,
                port: port(&self.memory[agent.index()]),
            });
            self.changed(agent, AgentStatus::Settled, AgentStatus::SettledScout);
        }
        self.commit(RoundKind::ProbeOut)?;
        for _ in 0..self.visitors.len() {
            self.metrics.port_probe();
            self.metrics.probe_out_traversal();
        }
        self.stats.visits += u64::try_from(self.visitors.len()).unwrap_or(u64::MAX);
        self.record(out_phase);

        // Back round.
        self.check_limit()?;
        self.intents.clear();
        let mut meetings = Vec::new();
        for index in 0..self.visitors.len() {
            let visitor = self.visitors[index];
            let state = *self.state(visitor);
            if let Some(host) = self.store.settled_agent_at(state.node) {
                meetings.push((
                    visitor,
                    host,
                    state.node,
                    self.memory[visitor.index()].label,
                    self.memory[host.index()].label,
                ));
            }
            self.intents.push(MoveIntent {
                agent: visitor,
                from: state.node,
                port: state
                    .arrival_port
                    .ok_or(broken(InvariantViolation::InvalidTraversal))?,
            });
        }
        for (visitor, host, node, of_visitor, of_host) in meetings {
            self.stats.meetings += 1;
            if self.recorder.enabled() {
                self.events.push(SimulationEvent::MessageExchanged {
                    visitor,
                    host,
                    node,
                });
            }
            match kind {
                Visit::Meet => {
                    self.lower(visitor, of_host);
                    self.lower(host, of_visitor);
                }
                Visit::Up => self.lower(host, of_visitor),
                Visit::Down => self.set_label(visitor, of_host),
            }
        }
        self.commit(RoundKind::ProbeBack)?;
        for index in 0..self.visitors.len() {
            let visitor = self.visitors[index];
            let state = *self.state(visitor);
            if state.home != Some(state.node) {
                return Err(broken(InvariantViolation::InvalidTraversal).into());
            }
            self.store.return_home(visitor)?;
            self.metrics.probe_back_traversal();
            self.changed(visitor, AgentStatus::SettledScout, AgentStatus::Settled);
        }
        self.record(back_phase);
        Ok(())
    }

    /// Adopts `label` if it is lower.
    fn lower(&mut self, agent: AgentId, label: u32) {
        if label < self.memory[agent.index()].label {
            self.set_label(agent, label);
        }
    }

    fn set_label(&mut self, agent: AgentId, label: u32) {
        if self.memory[agent.index()].label != label {
            self.memory[agent.index()].label = label;
            if self.recorder.enabled() {
                self.events.push(SimulationEvent::MinimumChanged {
                    agent,
                    min: AgentId(label - 1),
                });
            }
        }
    }

    /// Bit `index` of `agent`'s ID, counting from the rightmost.
    fn bit(&self, agent: AgentId, index: u32) -> bool {
        (self.memory[agent.index()].id >> index) & 1 == 1
    }

    /// Section 4.2's new DFS from `r*`'s node, by `r*` alone, with the
    /// colouring of Section 4.1, in one pass (decision G9). It runs until `r*`
    /// is back home with every port there used (decision G20).
    fn walk(&mut self, leader: AgentId) -> Result<(), Halt> {
        let n = self.memory.len();
        let root = self.state(leader).node;
        // Section 4.2: r* colours itself black at once.
        self.memory[leader.index()].visited = true;
        self.fix_colour(leader, Colour::Black);
        if n == 1 {
            self.record(Phase::Other);
            return Ok(());
        }
        self.store.vacate_home(leader)?;
        self.changed(leader, AgentStatus::Settled, AgentStatus::SettledScout);

        // How many agents are coloured, and DFS depths for the metrics.
        let mut coloured = 1;
        let mut depth = vec![0; n];
        // Section 3.1 with Section 4.1 (decisions D1 and D2 of `docs/mis.md`):
        // the root is left through port 0.
        self.memory[leader.index()].child = Some(PortId(0));
        let mut exit = PortId(0);
        let mut crossing = Crossing::Forward;
        loop {
            let from = self.state(leader).node;
            // r* carries the colour of the agent at the node it leaves; at the
            // root that is its own.
            let from_agent = if from == root {
                leader
            } else {
                self.agent_at(from)?
            };
            let parent_is_black = self.memory[from_agent.index()].colour == Colour::Black;
            self.step(leader, from, exit, crossing)?;
            let state = *self.state(leader);
            let w = state.node;
            let entry = state
                .arrival_port
                .ok_or(broken(InvariantViolation::InvalidTraversal))?;
            let degree = self.graph.degree(w).unwrap_or(0);

            // The one empty node is r*'s own home, the root.
            let settler = match self.store.settled_agent_at(w) {
                Some(settler) => settler,
                None if w == root => leader,
                None => return Err(broken(InvariantViolation::OwnershipIndexMismatch).into()),
            };

            if !self.memory[settler.index()].visited {
                // First arrival at w: a forward move.
                if crossing != Crossing::Forward {
                    return Err(broken(InvariantViolation::InvalidTraversal).into());
                }
                depth[w.index()] = depth[from.index()] + 1;
                self.max_depth = self.max_depth.max(depth[w.index()]);
                // Section 4.2: r* rewrites the parent pointer.
                self.memory[settler.index()].visited = true;
                self.memory[settler.index()].parent = Some(entry);
                if self.recorder.enabled() {
                    self.events.push(SimulationEvent::TreeEdgeAdded {
                        parent: from_agent,
                        child: settler,
                        parent_node: from,
                        child_node: w,
                        parent_port: Some(exit),
                        child_port: Some(entry),
                    });
                }
                if parent_is_black {
                    // Algorithm 2, lines 9-10: grey at once.
                    self.stats.parent_black_shortcuts += 1;
                    self.fix_colour(settler, Colour::Grey);
                    self.record(Phase::Movement);
                } else {
                    self.record(Phase::Movement);
                    self.scan(settler, w, root, degree)?;
                }
                coloured += 1;
                let next = PortId((entry.0 + 1) % degree);
                self.memory[settler.index()].child = Some(next);
                crossing = if next == entry {
                    Crossing::Backtrack
                } else {
                    Crossing::Forward
                };
                exit = next;
            } else if crossing == Crossing::Forward {
                // A visited node: bounce back.
                crossing = Crossing::Bounce;
                exit = entry;
                self.record(Phase::Movement);
            } else {
                let last = self.memory[settler.index()]
                    .child
                    .ok_or(broken(InvariantViolation::InvalidTraversal))?;
                // The root's parent pointer is None and stays so.
                let parent = self.memory[settler.index()].parent;
                if settler == leader && last.0 + 1 >= degree {
                    // Decision (user-approved), G20: every root port has been
                    // tried, so the DFS is complete and r* is home.
                    self.store.return_home(leader)?;
                    self.changed(leader, AgentStatus::SettledScout, AgentStatus::Settled);
                    self.record(Phase::Movement);
                    // r* knows n.
                    if coloured != n {
                        return Err(broken(InvariantViolation::InvalidAgentNode).into());
                    }
                    return Ok(());
                }
                let next = PortId((last.0 + 1) % degree);
                self.memory[settler.index()].child = Some(next);
                crossing = if Some(next) == parent {
                    Crossing::Backtrack
                } else {
                    Crossing::Forward
                };
                exit = next;
                self.record(Phase::Movement);
            }
        }
    }

    /// One walk round: `r*` leaves `from` through `port`.
    fn step(
        &mut self,
        leader: AgentId,
        from: NodeId,
        port: PortId,
        crossing: Crossing,
    ) -> Result<(), Halt> {
        self.check_limit()?;
        self.intents.clear();
        self.intents.push(MoveIntent {
            agent: leader,
            from,
            port,
        });
        self.commit(RoundKind::Movement)?;
        self.stats.walk_rounds += 1;
        self.metrics.group_move(1);
        match crossing {
            Crossing::Forward => self.stats.forward_moves += 1,
            Crossing::Backtrack => {
                self.stats.backtracks += 1;
                self.metrics.backtrack();
            }
            Crossing::Bounce => {
                self.stats.bounces += 1;
                self.metrics.backtrack();
            }
        }
        Ok(())
    }

    /// Section 4.2: `scanner`, on its home `v`, visits all its ports in
    /// ascending order while `r*` waits, and turns black if it finds no black
    /// neighbour, else grey.
    fn scan(&mut self, scanner: AgentId, v: NodeId, root: NodeId, degree: u16) -> Result<(), Halt> {
        self.stats.scans += 1;
        self.stats.scanned_degree_sum += u64::from(degree);
        let mut saw_black = false;
        for port in 0..degree {
            self.check_limit()?;
            let home = self.store.vacate_home(scanner)?;
            self.changed(scanner, AgentStatus::Settled, AgentStatus::SettledScout);
            self.intents.clear();
            self.intents.push(MoveIntent {
                agent: scanner,
                from: home,
                port: PortId(port),
            });
            self.commit(RoundKind::ProbeOut)?;
            self.stats.scan_rounds += 1;
            self.metrics.port_probe();
            self.metrics.probe_out_traversal();
            self.record(Phase::ScanOut);

            let state = *self.state(scanner);
            let neighbour = state.node;
            saw_black |= match self.store.settled_agent_at(neighbour) {
                Some(other) => self.memory[other.index()].colour == Colour::Black,
                // Decision (user-approved), G9: an empty neighbour can only be
                // r*'s home, and r* is black.
                None if neighbour == root => true,
                None => return Err(broken(InvariantViolation::OwnershipIndexMismatch).into()),
            };

            self.check_limit()?;
            self.intents.clear();
            self.intents.push(MoveIntent {
                agent: scanner,
                from: neighbour,
                port: state
                    .arrival_port
                    .ok_or(broken(InvariantViolation::InvalidTraversal))?,
            });
            self.commit(RoundKind::ProbeBack)?;
            self.stats.scan_rounds += 1;
            if self.state(scanner).node != v {
                return Err(broken(InvariantViolation::InvalidTraversal).into());
            }
            self.store.return_home(scanner)?;
            self.metrics.probe_back_traversal();
            self.changed(scanner, AgentStatus::SettledScout, AgentStatus::Settled);
            if port + 1 == degree {
                let colour = if saw_black {
                    Colour::Grey
                } else {
                    Colour::Black
                };
                self.fix_colour(scanner, colour);
            }
            self.record(Phase::ScanBack);
        }
        Ok(())
    }

    fn fix_colour(&mut self, agent: AgentId, colour: Colour) {
        self.memory[agent.index()].colour = colour;
        if let Some(output) = colour.output() {
            if self.recorder.enabled() {
                self.events.push(SimulationEvent::OutputDecided {
                    agent,
                    output: AgentOutput::Mis { colour: output },
                });
            }
        }
    }

    fn changed(&mut self, agent: AgentId, from: AgentStatus, to: AgentStatus) {
        if self.recorder.enabled() {
            self.events
                .push(SimulationEvent::AgentStateChanged { agent, from, to });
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
        apply_move_intents(
            self.graph,
            &mut self.store,
            &mut self.intents,
            &mut self.metrics,
        )?;
        self.rounds += 1;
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

    /// Records the end of a round: observed maxima, then the round's phase,
    /// events and a checkpoint when a recorder is listening.
    fn record(&mut self, phase: Phase) {
        self.metrics
            .observe_state(0, self.max_depth, self.memory.len());
        if !self.recorder.enabled() {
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

    fn agent_at(&self, node: NodeId) -> Result<AgentId, MisGeneralError> {
        self.store
            .settled_agent_at(node)
            .ok_or(broken(InvariantViolation::OwnershipIndexMismatch))
    }

    /// Every agent on its own home and coloured, and the parents point along
    /// edges, with `r*` the only root.
    fn validate_final(&self) -> Result<(), MisGeneralError> {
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
            if memory.colour == Colour::White {
                return Err(broken(InvariantViolation::InvalidAgentNode));
            }
            let valid = if self.stats.leader == Some(agent) {
                memory.parent.is_none()
            } else {
                memory
                    .parent
                    .is_some_and(|port| self.graph.traverse(state.node, port).is_some())
            };
            if !valid {
                return Err(broken(InvariantViolation::InvalidParent));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccm_core::{ComplexityMetrics, NoMetrics};
    use ccm_trace::{FullTrace, NoTrace};

    fn graph(nodes: usize, edges: &[(u32, u32)]) -> PortGraph {
        let pairs: Vec<_> = edges.iter().map(|&(a, b)| (NodeId(a), NodeId(b))).collect();
        PortGraph::from_undirected_edges(nodes, &pairs).unwrap()
    }

    fn path(n: u32) -> PortGraph {
        let edges: Vec<_> = (1..n).map(|i| (i - 1, i)).collect();
        graph(n as usize, &edges)
    }

    fn run(graph: &PortGraph, starts: &[NodeId], limit: u64) -> MisGeneralResult {
        simulate(graph, starts, limit, ComplexityMetrics::default(), NoTrace)
            .unwrap()
            .0
    }

    fn dispersed(n: u32) -> Vec<NodeId> {
        (0..n).map(NodeId).collect()
    }

    fn check(graph: &PortGraph, result: &MisGeneralResult) {
        assert_eq!(result.termination, Termination::Completed);
        let nodes = graph.node_count();
        let mut at = vec![None; nodes];
        for agent in &result.agents {
            assert!(at[agent.node.index()]
                .replace(agent.memory.colour)
                .is_none());
        }
        for node in 0..nodes {
            let colour = at[node].unwrap();
            let black_neighbour = graph
                .ports(node_id(node))
                .any(|(_, edge)| at[edge.neighbor.index()] == Some(Colour::Black));
            assert_eq!(colour == Colour::Black, !black_neighbour, "node {node}");
        }
        let counts = result.stats;
        let (order, edges) = (nodes as u64, graph.edge_count() as u64);
        let bits = u64::from(counts.id_bits);
        let phases = counts.distinct_starts as u64;
        assert_eq!(counts.init_rounds, (order - 1) * 4 * bits);
        assert_eq!(
            counts.myn_rounds,
            phases * bits * 2 * u64::from(counts.max_degree)
        );
        assert_eq!(counts.cast_rounds, phases * 2 * (order - 1) * 4 * bits);
        assert_eq!(counts.walk_rounds, 4 * edges + 2 - 2 * order);
        assert_eq!(
            counts.walk_rounds,
            counts.forward_moves + counts.backtracks + counts.bounces
        );
        assert_eq!(counts.scan_rounds, 2 * counts.scanned_degree_sum);
        assert_eq!(counts.scans + counts.parent_black_shortcuts, order - 1);
        assert_eq!(
            result.rounds,
            counts.dispersion_rounds
                + counts.init_rounds
                + counts.myn_rounds
                + counts.cast_rounds
                + counts.walk_rounds
                + counts.scan_rounds
        );
        let leader = counts.leader.unwrap();
        let degree = graph.degree(result.agents[leader.index()].node).unwrap();
        assert!(
            result.rounds
                <= round_bound(
                    graph,
                    counts.distinct_starts,
                    counts.dispersion_rounds,
                    degree
                )
        );
        assert!(result
            .agents
            .iter()
            .all(|agent| agent.memory.label == leader.0 + 1));
    }

    #[test]
    fn dispersed_clustered_and_single_starts_give_a_mis() {
        let graph = graph(6, &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 0), (1, 4)]);
        for starts in [
            dispersed(6),
            vec![NodeId(2); 6],
            [0, 0, 3, 3, 5, 5].map(NodeId).to_vec(),
        ] {
            let result = run(&graph, &starts, 1_000_000);
            check(&graph, &result);
        }
    }

    #[test]
    fn a_single_node_takes_no_rounds_and_is_black() {
        let graph = graph(1, &[]);
        let result = run(&graph, &[NodeId(0)], 0);
        assert_eq!(result.termination, Termination::Completed);
        assert_eq!(result.rounds, 0);
        assert_eq!(
            result.outputs(),
            Some(vec![AgentOutput::Mis {
                colour: MisColour::Black
            }])
        );
        assert_eq!(round_bound(&graph, 1, 0, 0), 0);
    }

    #[test]
    fn the_bound_and_memory_formulas() {
        // Path of 4: n = 4, m = 3, b = 3, delta = 2.
        let graph = path(4);
        let cast = 3 * 12;
        assert_eq!(
            round_bound(&graph, 2, 100, 1),
            100 + cast + 2 * (12 + 2 * cast) + 6 + 10
        );
        // n = 12 -> 4 bits, delta = 5 -> 3 bits, b = 4: the round counter
        // covers max(10, 16) = 16 values.
        assert_eq!(
            memory_bits_per_agent(12, 5),
            7 * 4 + 3 * 3 + 3 + 4 + 2 + 1 + 1 + 1 + 1
        );
    }

    #[test]
    fn a_round_limit_gives_no_outputs_in_any_stage() {
        let graph = path(5);
        let starts = vec![NodeId(0); 5];
        let full = run(&graph, &starts, 1_000_000);
        for limit in [
            1,
            full.stats.dispersion_rounds,
            full.stats.dispersion_rounds + 1,
            full.rounds - 1,
        ] {
            let result = run(&graph, &starts, limit);
            assert_eq!(result.termination, Termination::RoundLimitReached { limit });
            assert_eq!(result.rounds, limit);
            assert_eq!(result.outputs(), None);
        }
        assert_eq!(run(&graph, &starts, full.rounds), full);
    }

    #[test]
    fn metrics_and_determinism() {
        let graph = path(6);
        let starts = [0, 0, 0, 5, 5, 5].map(NodeId);
        let (result, metrics, _) = simulate(
            &graph,
            &starts,
            1_000_000,
            ComplexityMetrics::default(),
            NoTrace,
        )
        .unwrap();
        assert_eq!(metrics.rounds, result.rounds);
        assert_eq!(metrics.settlements, 6);
        assert_eq!(
            metrics.peak_logical_memory_words,
            MEMORY_WORDS_PER_AGENT * 6
        );
        let (again, _, _) = simulate(&graph, &starts, 1_000_000, NoMetrics, NoTrace).unwrap();
        assert_eq!(result, again);
    }

    #[test]
    fn a_trace_has_one_checkpoint_per_round_and_changes_nothing() {
        let graph = path(5);
        let starts = [0, 0, 4, 4, 4].map(NodeId);
        let (result, _, recorder) =
            simulate(&graph, &starts, 1_000_000, NoMetrics, FullTrace::new()).unwrap();
        assert_eq!(result, run(&graph, &starts, 1_000_000));
        let trace = recorder.into_trace();
        let steps: Vec<u64> = trace.checkpoints.iter().map(|c| c.step).collect();
        assert_eq!(steps, (0..=result.rounds).collect::<Vec<_>>());
        for phase in [Phase::VisitOut, Phase::CastUp, Phase::CastDown] {
            assert!(trace
                .events
                .iter()
                .any(|e| e.event == SimulationEvent::PhaseStarted { phase }));
        }
    }

    #[test]
    fn invalid_inputs_are_refused() {
        let graph = path(4);
        let refusal = |starts: &[NodeId]| {
            simulate(&graph, starts, 100, NoMetrics, NoTrace)
                .err()
                .unwrap()
        };
        assert_eq!(refusal(&[]), MisGeneralError::NoAgents);
        assert_eq!(
            refusal(&[NodeId(0); 3]),
            MisGeneralError::AgentCountMismatch {
                agents: 3,
                nodes: 4
            }
        );
        assert_eq!(
            refusal(&[NodeId(9); 4]),
            MisGeneralError::InvalidStart(NodeId(9))
        );
        let split = self::graph(4, &[(0, 1), (2, 3)]);
        assert_eq!(
            simulate(&split, &[NodeId(0); 4], 100, NoMetrics, NoTrace)
                .err()
                .unwrap(),
            MisGeneralError::Disconnected
        );
        let empty = PortGraph::from_undirected_edges(0, &[]).unwrap();
        assert_eq!(
            simulate(&empty, &[NodeId(0)], 100, NoMetrics, NoTrace)
                .err()
                .unwrap(),
            MisGeneralError::EmptyGraph
        );
    }
}
