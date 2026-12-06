//! Maximal independent set by agents: DFS dispersion with a colouring scan.
//!
//! Implements Section 4.1 and Algorithm 2 of Chand, Molla and
//! Sivasubramaniam, *Run for Cover: Dominating Set via Mobile Agents*
//! (arXiv:2309.02200v1), on the DFS Traversal Protocol of its Section 3.1.
//! Theorem 2 of the paper is the statement that the black agents stand on a
//! maximal independent set. `docs/mis.md` gives the time model, the agreed
//! decisions and the memory table. Only the rooted start is implemented.
//!
//! # How it is simulated
//!
//! Every round is one commit through [`apply_move_intents`]. Where each agent
//! stands, its incoming port and its home live in an [`AgentStore`]. What an
//! agent remembers is its [`MisMemory`]. The variables that every walking agent
//! holds the same copy of (the state forward or backtrack, the port last used,
//! one bit for the colour of the node just left) are kept once by the
//! simulation, because the whole walking group moves and updates them
//! together. A scanner is vacated from its home while it is away, so the store
//! knows who is at home.
//!
//! Every decision reads only the agents standing on the node the deciding
//! agents are on. The store's indexes find those agents in O(1); they are
//! never used to learn about a node no deciding agent stands on.
//!
//! # Ports
//!
//! Ports are numbered from 0, as everywhere in this repository; the paper's
//! port `p` (from 1) is `PortId(p - 1)`. The paper's formula
//! `child <- (child + 1) mod delta` is used unchanged on these numbers.
//!
//! # Time
//!
//! The group crosses one edge per round. Settling is local computation and
//! costs no round (the `RootedDisp` convention). A scan costs two rounds per
//! port of the settled node: out and back. While the scanner is away the group
//! stands still at the node, so scanning the ports in ascending order changes
//! neither the outcome nor the number of rounds.

use ccm_core::{
    apply_move_intents, AgentId, AgentOutput, AgentState, AgentStatus, AgentStore, AgentStoreError,
    InvariantViolation, LogicalMemory, Metrics, MisColour, MoveIntent, NodeId, PortGraph, PortId,
    RoundKind, SchedulerError, Termination,
};
use ccm_trace::{Checkpoint, Phase, Recorder, SimulationEvent};
use core::fmt;

/// Words per agent in the repository's word model, from the paper's variable
/// list: ID, settled, state, parent, child, colour, the colour bit of the node
/// just left, and the scan cursor. Each is `O(log n)` bits;
/// [`memory_bits_per_agent`] gives the exact count.
pub const MEMORY_WORDS_PER_AGENT: u64 = 8;

/// The paper's three colours. White means not yet decided and is internal; it
/// is never an output.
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

/// What an agent remembers once it has settled.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MisMemory {
    /// The paper ID, `AgentId + 1`.
    pub id: u32,
    /// `settled`: false for a walker, true for a settler, for good.
    pub settled: bool,
    /// `parent`: the port at this settler's node leading to its DFS parent;
    /// `None` at the root and for a walker.
    pub parent: Option<PortId>,
    /// `child`: the last port the group took out of this settler's node;
    /// `None` for a walker.
    pub child: Option<PortId>,
    /// `colour`.
    pub colour: Colour,
}

/// One agent in the final state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MisAgent {
    pub node: NodeId,
    /// The node the agent settled on, or `None` if it had not settled.
    pub home: Option<NodeId>,
    pub memory: MisMemory,
    /// `None` until the run completes.
    pub output: Option<AgentOutput>,
}

/// Counts that belong to this algorithm and have no CSV column.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MisStats {
    /// `Δ`, for the memory table only: no agent knows it.
    pub max_degree: u16,
    /// Rounds in which the whole walking group crossed an edge.
    pub group_move_rounds: u64,
    /// Group moves in the forward state: to a new node, or onto a settled
    /// node that sent the group straight back.
    pub forward_moves: u64,
    /// Group moves back through the parent port of a settled node.
    pub backtracks: u64,
    /// Group moves back through the entry port after arriving forward on a
    /// settled node. Also counted as backtracks in `ComplexityMetrics`.
    pub bounces: u64,
    /// Scans run: the settlers whose parent was not black.
    pub scans: u64,
    /// Rounds spent scanning, out and back: `2 · scanned_degree_sum`.
    pub scan_rounds: u64,
    /// `Σ δ(v)` over the scanned nodes.
    pub scanned_degree_sum: u64,
    /// Settlers that turned grey at once because their parent was black.
    pub parent_black_shortcuts: u64,
    /// The bits an agent stores, from `docs/mis.md`'s table.
    pub memory_bits_per_agent: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MisResult {
    pub termination: Termination,
    pub root: NodeId,
    pub agents: Vec<MisAgent>,
    /// Rounds up to the one in which the last colour was fixed.
    pub rounds: u64,
    pub stats: MisStats,
}

impl MisResult {
    /// Every agent's output in agent-ID order, once the run has completed.
    #[must_use]
    pub fn outputs(&self) -> Option<Vec<AgentOutput>> {
        self.agents.iter().map(|agent| agent.output).collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MisError {
    EmptyGraph,
    NoAgents,
    /// The algorithm needs exactly one agent per node.
    AgentCountMismatch {
        agents: usize,
        nodes: usize,
    },
    InvalidStart(NodeId),
    /// Section 4.1 places every agent on one node. The arbitrary start is a
    /// different algorithm, which this module does not implement.
    NonRootedStart,
    /// The model assumes a connected graph.
    Disconnected,
    /// The group came back to the root with every port used and agents left:
    /// the root's component has fewer nodes than there are agents.
    RootExhausted,
    Store(AgentStoreError),
    Scheduler(SchedulerError),
    Invariant(InvariantViolation),
}

impl fmt::Display for MisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyGraph => f.write_str("the graph has no nodes"),
            Self::NoAgents => f.write_str("there are no agents"),
            Self::AgentCountMismatch { agents, nodes } => write!(
                f,
                "MIS by agents needs one agent per node: {agents} agents on {nodes} nodes"
            ),
            Self::InvalidStart(node) => write!(f, "start node {} is outside the graph", node.0),
            Self::NonRootedStart => f.write_str(
                "MIS by agents needs a rooted start: every agent must begin on the same node.",
            ),
            Self::Disconnected => f.write_str("the graph is not connected"),
            Self::RootExhausted => f.write_str(
                "the group used every port at the root with agents left: fewer nodes than agents",
            ),
            Self::Store(error) => write!(f, "{error:?}"),
            Self::Scheduler(error) => write!(f, "{error:?}"),
            Self::Invariant(error) => write!(f, "{error:?}"),
        }
    }
}

impl std::error::Error for MisError {}

impl From<AgentStoreError> for MisError {
    fn from(value: AgentStoreError) -> Self {
        Self::Store(value)
    }
}

impl From<SchedulerError> for MisError {
    fn from(value: SchedulerError) -> Self {
        Self::Scheduler(value)
    }
}

/// The round bound the tests assert, for a group that starts on `root`:
/// `8m − 2n + 2 − 2·δ(root)`.
///
/// Section 3.1 of the paper bounds the DFS by `4(m − n + 1) + 2(n − 1)`, which
/// is `4m − 2n + 2` (the paper's text says `4m + 2n − 2`, which does not add
/// its own terms). Each of the `n − 1` settlers other than the root's scans at
/// most all its ports at 2 rounds each, and those degrees sum to `2m − δ(root)`,
/// so scanning adds at most `4m − 2δ(root)`.
#[must_use]
pub fn round_bound(graph: &PortGraph, root: NodeId) -> u64 {
    let n = u64::try_from(graph.node_count()).unwrap_or(u64::MAX);
    let m = u64::try_from(graph.edge_count()).unwrap_or(u64::MAX);
    let root_degree = u64::from(graph.degree(root).unwrap_or(0));
    8u64.saturating_mul(m)
        .saturating_add(2)
        .saturating_sub(2u64.saturating_mul(n))
        .saturating_sub(2 * root_degree)
}

/// Bits needed to write `value`, at least one.
fn width(value: u64) -> u64 {
    u64::from(u64::BITS - value.leading_zeros()).max(1)
}

/// The bits an agent stores, as tabled in `docs/mis.md`: the ID takes
/// `width(n)` bits; `settled`, `state` and the colour-bit of the node just left
/// one each; `parent` (or none) and `child` `width(Δ)` each; `colour` two; the
/// scan cursor `width(Δ)` plus one bit for out or back.
#[must_use]
pub fn memory_bits_per_agent(n: usize, max_degree: u16) -> u64 {
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    let ports = width(u64::from(max_degree));
    width(n) + 1 + 1 + ports + ports + 2 + 1 + ports + 1
}

/// Runs the algorithm with caller-supplied metrics and recorder.
///
/// `round_limit` bounds the rounds. Reaching it returns the partial state as
/// [`Termination::RoundLimitReached`], with no outputs.
///
/// # Errors
///
/// Returns an error for an empty graph, no agents, a number of agents other
/// than the number of nodes, a start outside the graph, a placement that is
/// not rooted, a graph that is not connected, or a broken invariant.
pub fn simulate<M: Metrics, R: Recorder>(
    graph: &PortGraph,
    starts: &[NodeId],
    round_limit: u64,
    metrics: M,
    recorder: R,
) -> Result<(MisResult, M, R), MisError> {
    let nodes = graph.node_count();
    if nodes == 0 {
        return Err(MisError::EmptyGraph);
    }
    let Some(&root) = starts.first() else {
        return Err(MisError::NoAgents);
    };
    if starts.len() != nodes {
        return Err(MisError::AgentCountMismatch {
            agents: starts.len(),
            nodes,
        });
    }
    if let Some(&outside) = starts.iter().find(|node| node.index() >= nodes) {
        return Err(MisError::InvalidStart(outside));
    }
    if starts.iter().any(|&node| node != root) {
        return Err(MisError::NonRootedStart);
    }
    if !connected(graph) {
        return Err(MisError::Disconnected);
    }
    Simulation::new(graph, starts, root, round_limit, metrics, recorder)?.run()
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

const fn broken(violation: InvariantViolation) -> MisError {
    MisError::Invariant(violation)
}

/// Why the run stopped early.
enum Halt {
    Limit,
    Error(MisError),
}

impl From<MisError> for Halt {
    fn from(value: MisError) -> Self {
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

/// How the group crosses an edge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Crossing {
    /// State forward: out of a settled node through an untried port.
    Forward,
    /// State backtrack: back through the parent port.
    Backtrack,
    /// State backtrack after arriving forward on a settled node.
    Bounce,
}

struct Simulation<'g, M, R> {
    graph: &'g PortGraph,
    store: AgentStore,
    memory: Vec<MisMemory>,
    root: NodeId,
    /// The walking agents, ascending by ID. They all stand on `group_node`.
    group: Vec<AgentId>,
    group_node: NodeId,
    /// DFS depth of each settled node, for `maximum_tree_depth`.
    depth: Vec<usize>,
    max_depth: usize,
    settled_count: usize,
    round_limit: u64,
    rounds: u64,
    stats: MisStats,
    metrics: M,
    recorder: R,
    // Scratch buffers reused across rounds.
    intents: Vec<MoveIntent>,
    events: Vec<SimulationEvent>,
}

impl<'g, M: Metrics, R: Recorder> Simulation<'g, M, R> {
    fn new(
        graph: &'g PortGraph,
        starts: &[NodeId],
        root: NodeId,
        round_limit: u64,
        metrics: M,
        recorder: R,
    ) -> Result<Self, MisError> {
        let count = starts.len();
        let store = AgentStore::new(graph.node_count(), starts)?;
        let memory = (0..count)
            .map(|index| MisMemory {
                id: paper_id(index),
                ..MisMemory::default()
            })
            .collect();
        let delta = max_degree(graph);
        Ok(Self {
            graph,
            store,
            memory,
            root,
            group: (0..count).map(agent_id).collect(),
            group_node: root,
            depth: vec![0; graph.node_count()],
            max_depth: 0,
            settled_count: 0,
            round_limit,
            rounds: 0,
            stats: MisStats {
                max_degree: delta,
                memory_bits_per_agent: memory_bits_per_agent(count, delta),
                ..MisStats::default()
            },
            metrics,
            recorder,
            intents: Vec::with_capacity(count),
            events: Vec::new(),
        })
    }

    fn run(mut self) -> Result<(MisResult, M, R), MisError> {
        // Section 4.1: the smallest ID settles at the root and is black at
        // once. No scan and no round (decision D5).
        let first = self.group.remove(0);
        self.settle(first, self.root, None);
        self.fix_colour(first, Colour::Black);
        let agents = u64::try_from(self.memory.len()).unwrap_or(u64::MAX);
        self.metrics.observe_memory(LogicalMemory {
            agent_state_words: MEMORY_WORDS_PER_AGENT.saturating_mul(agents),
            ..LogicalMemory::default()
        });
        self.record(Phase::Other);

        let termination = match self.walk() {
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
        let agents = (0..self.store.len())
            .map(|index| {
                let state = self.state(agent_id(index));
                let memory = self.memory[index];
                MisAgent {
                    node: state.node,
                    home: state.home,
                    memory,
                    output: if completed {
                        memory
                            .colour
                            .output()
                            .map(|colour| AgentOutput::Mis { colour })
                    } else {
                        None
                    },
                }
            })
            .collect();
        Ok((
            MisResult {
                termination,
                root: self.root,
                agents,
                rounds: self.rounds,
                stats: self.stats,
            },
            self.metrics,
            self.recorder,
        ))
    }

    /// The DFS Traversal Protocol of Section 3.1 with Algorithm 2's colouring
    /// step, until the last walker has settled and fixed its colour.
    fn walk(&mut self) -> Result<(), Halt> {
        if self.group.is_empty() {
            return Ok(());
        }
        // Section 3.1: the group leaves the root through the minimum port,
        // the paper's 1, which is port 0 here. The root's settler records it.
        let root_settler = self.settler_at(self.root)?;
        self.memory[root_settler.index()].child = Some(PortId(0));
        let mut exit = PortId(0);
        let mut crossing = Crossing::Forward;
        loop {
            let from = self.group_node;
            // Algorithm 2, line 9: the group carries one bit, the colour of
            // the settler at the node it leaves. Read there, at no cost
            // (decision D4).
            let parent_is_black =
                self.memory[self.settler_at(from)?.index()].colour == Colour::Black;
            self.move_group(from, exit, crossing)?;
            let w = self.group_node;
            let entry = self
                .state(self.group[0])
                .arrival_port
                .ok_or(broken(InvariantViolation::InvalidTraversal))?;
            let degree = self.graph.degree(w).unwrap_or(0);

            match self.store.settled_agent_at(w) {
                None => {
                    // Section 3.1, forward, w empty. Only a forward crossing
                    // can end on an empty node.
                    if crossing != Crossing::Forward {
                        return Err(broken(InvariantViolation::InvalidTraversal).into());
                    }
                    let parent_settler = self.settler_at(from)?;
                    let newcomer = self.group.remove(0);
                    self.depth[w.index()] = self.depth[from.index()] + 1;
                    self.settle(newcomer, w, Some(entry));
                    if self.recorder.enabled() {
                        self.events.push(SimulationEvent::TreeEdgeAdded {
                            parent: parent_settler,
                            child: newcomer,
                            parent_node: from,
                            child_node: w,
                            parent_port: Some(exit),
                            child_port: Some(entry),
                        });
                    }
                    if parent_is_black {
                        // Algorithm 2, lines 9-10: grey at once.
                        self.stats.parent_black_shortcuts += 1;
                        self.fix_colour(newcomer, Colour::Grey);
                        self.record(Phase::Movement);
                    } else {
                        // Algorithm 2, lines 11-12: the settler visits every
                        // neighbour while the group waits here.
                        self.record(Phase::Movement);
                        self.scan(newcomer, w, degree)?;
                    }
                    if self.group.is_empty() {
                        // The last colour is fixed: the run is over.
                        return Ok(());
                    }
                    // Section 3.1: child <- (child + 1) mod delta, with the
                    // entry port as the port last used. The settler stores it.
                    let next = PortId((entry.0 + 1) % degree);
                    self.memory[newcomer.index()].child = Some(next);
                    crossing = if next == entry {
                        // Every port at w has been used: backtrack.
                        Crossing::Backtrack
                    } else {
                        Crossing::Forward
                    };
                    exit = next;
                }
                Some(settler) => {
                    if crossing == Crossing::Forward {
                        // Section 3.1, forward, w non-empty: the node was
                        // visited, so the group turns back through the port
                        // it came by (decision D2).
                        crossing = Crossing::Bounce;
                        exit = entry;
                        self.record(Phase::Movement);
                        continue;
                    }
                    // Section 3.1, backtrack: child <- (child + 1) mod delta,
                    // where child is the port last used here, kept by the
                    // settler. The settler stores the new value.
                    let last = self.memory[settler.index()]
                        .child
                        .ok_or(broken(InvariantViolation::InvalidTraversal))?;
                    let parent = self.memory[settler.index()].parent;
                    if parent.is_none() && last.0 + 1 >= degree {
                        // The root has no parent port to stop at; it has used
                        // every port and agents remain.
                        return Err(MisError::RootExhausted.into());
                    }
                    let next = PortId((last.0 + 1) % degree);
                    self.memory[settler.index()].child = Some(next);
                    crossing = if Some(next) == parent {
                        // No port left but the parent's: stay in backtrack and
                        // exit through it (the paper's missing else-branch).
                        Crossing::Backtrack
                    } else {
                        Crossing::Forward
                    };
                    exit = next;
                    self.record(Phase::Movement);
                }
            }
        }
    }

    /// One round: the whole group leaves `from` through `port`.
    fn move_group(&mut self, from: NodeId, port: PortId, crossing: Crossing) -> Result<(), Halt> {
        self.check_limit()?;
        self.intents.clear();
        for index in 0..self.group.len() {
            self.intents.push(MoveIntent {
                agent: self.group[index],
                from,
                port,
            });
        }
        apply_move_intents(
            self.graph,
            &mut self.store,
            &mut self.intents,
            &mut self.metrics,
        )?;
        self.rounds += 1;
        self.metrics.logical_rounds(RoundKind::Movement, 1);
        self.metrics.group_move(self.group.len());
        self.stats.group_move_rounds += 1;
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
        self.group_node = self.state(self.group[0]).node;
        if self.recorder.enabled() {
            self.events.push(SimulationEvent::GroupMoved {
                agents: self.group.clone(),
                from,
                to: self.group_node,
                out_port: port,
            });
        }
        Ok(())
    }

    /// Algorithm 2, line 12: `scanner`, just settled at `v`, visits every one
    /// of its `degree` ports in ascending order, out and back, and turns black
    /// if none of the neighbours holds a black agent, else grey. It visits all
    /// ports, the parent's included, with no early stop (decision D4).
    fn scan(&mut self, scanner: AgentId, v: NodeId, degree: u16) -> Result<(), Halt> {
        self.stats.scans += 1;
        self.stats.scanned_degree_sum += u64::from(degree);
        let mut saw_black = false;
        for port in 0..degree {
            // Out round: the scanner leaves its home through `port`.
            self.check_limit()?;
            let home = self.store.vacate_home(scanner)?;
            if self.recorder.enabled() {
                self.events.push(SimulationEvent::AgentStateChanged {
                    agent: scanner,
                    from: AgentStatus::Settled,
                    to: AgentStatus::SettledScout,
                });
            }
            self.scan_round(scanner, home, PortId(port), RoundKind::ProbeOut)?;
            self.metrics.port_probe();
            self.metrics.probe_out_traversal();
            self.record(Phase::ScanOut);

            // The scanner looks at the agents on the node it stands on. An
            // empty neighbour counts as not black.
            let neighbour = self.state(scanner).node;
            if let Some(other) = self.store.settled_agent_at(neighbour) {
                if self.memory[other.index()].colour == Colour::Black {
                    saw_black = true;
                }
            }

            // Back round: through the port it arrived by, to its home.
            self.check_limit()?;
            let back = self
                .state(scanner)
                .arrival_port
                .ok_or(broken(InvariantViolation::InvalidTraversal))?;
            self.scan_round(scanner, neighbour, back, RoundKind::ProbeBack)?;
            if self.state(scanner).node != v {
                return Err(broken(InvariantViolation::InvalidTraversal).into());
            }
            self.store.return_home(scanner)?;
            self.metrics.probe_back_traversal();
            if self.recorder.enabled() {
                self.events.push(SimulationEvent::AgentStateChanged {
                    agent: scanner,
                    from: AgentStatus::SettledScout,
                    to: AgentStatus::Settled,
                });
            }
            if port + 1 == degree {
                // The colour is fixed in the round the scanner is home.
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

    /// One scan round: only the scanner moves.
    fn scan_round(
        &mut self,
        scanner: AgentId,
        from: NodeId,
        port: PortId,
        kind: RoundKind,
    ) -> Result<(), Halt> {
        self.intents.clear();
        self.intents.push(MoveIntent {
            agent: scanner,
            from,
            port,
        });
        apply_move_intents(
            self.graph,
            &mut self.store,
            &mut self.intents,
            &mut self.metrics,
        )?;
        self.rounds += 1;
        self.stats.scan_rounds += 1;
        self.metrics.logical_rounds(kind, 1);
        if self.recorder.enabled() {
            let state = *self.state(scanner);
            self.events.push(SimulationEvent::AgentMoved {
                agent: scanner,
                from,
                to: state.node,
                out_port: port,
                in_port: state.arrival_port,
            });
        }
        Ok(())
    }

    /// Makes `agent` a settler at `node` for good. Settling is local
    /// computation and takes no round (decision D3).
    fn settle(&mut self, agent: AgentId, node: NodeId, parent: Option<PortId>) {
        self.store
            .mark_settled(agent, node)
            .expect("the group stands on an empty node and the agent is unsettled");
        let memory = &mut self.memory[agent.index()];
        memory.settled = true;
        memory.parent = parent;
        self.settled_count += 1;
        self.max_depth = self.max_depth.max(self.depth[node.index()]);
        self.metrics.settlement();
        if self.recorder.enabled() {
            self.events
                .push(SimulationEvent::AgentSettled { agent, node });
        }
    }

    /// Fixes an agent's colour for good and announces it as its output.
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

    fn check_limit(&self) -> Result<(), Halt> {
        if self.rounds >= self.round_limit {
            Err(Halt::Limit)
        } else {
            Ok(())
        }
    }

    /// Records the end of a round: observed maxima, then the round's phase,
    /// events and a checkpoint when a recorder is listening.
    fn record(&mut self, phase: Phase) {
        self.metrics
            .observe_state(self.group.len(), self.max_depth, self.settled_count);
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

    /// The settler standing on `node`, which every node the group stands on
    /// has when it departs.
    fn settler_at(&self, node: NodeId) -> Result<AgentId, MisError> {
        self.store
            .settled_agent_at(node)
            .ok_or(broken(InvariantViolation::OwnershipIndexMismatch))
    }

    /// Every agent settled on its own node, none away, none white, and the
    /// parents form the walk's tree.
    fn validate_final(&self) -> Result<(), MisError> {
        if !self.group.is_empty() {
            return Err(broken(InvariantViolation::InvalidAgentNode));
        }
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
            let valid = if state.node == self.root {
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
    use ccm_trace::NoTrace;

    fn graph(nodes: usize, edges: &[(u32, u32)]) -> PortGraph {
        let pairs: Vec<_> = edges.iter().map(|&(a, b)| (NodeId(a), NodeId(b))).collect();
        PortGraph::from_undirected_edges(nodes, &pairs).unwrap()
    }

    fn path(n: u32) -> PortGraph {
        let edges: Vec<_> = (1..n).map(|i| (i - 1, i)).collect();
        graph(n as usize, &edges)
    }

    fn cycle(n: u32) -> PortGraph {
        let mut edges: Vec<_> = (1..n).map(|i| (i - 1, i)).collect();
        edges.push((n - 1, 0));
        graph(n as usize, &edges)
    }

    fn complete(n: u32) -> PortGraph {
        let mut edges = Vec::new();
        for a in 0..n {
            for b in a + 1..n {
                edges.push((a, b));
            }
        }
        graph(n as usize, &edges)
    }

    fn star(n: u32) -> PortGraph {
        let edges: Vec<_> = (1..n).map(|i| (0, i)).collect();
        graph(n as usize, &edges)
    }

    /// A connected graph from a fixed generator: a random tree plus extras.
    fn scrambled(n: u32, extra: u32, seed: u32) -> PortGraph {
        let mut state = u64::from(seed)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let mut next = move |bound: u32| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u32::try_from((state >> 33) % u64::from(bound)).unwrap()
        };
        let mut edges: Vec<(u32, u32)> = (1..n).map(|i| (next(i), i)).collect();
        for _ in 0..extra {
            let (a, b) = (next(n), next(n));
            let pair = (a.min(b), a.max(b));
            if a != b && !edges.contains(&pair) && !edges.contains(&(pair.1, pair.0)) {
                edges.push(pair);
            }
        }
        graph(n as usize, &edges)
    }

    fn run(graph: &PortGraph, root: u32, limit: u64) -> MisResult {
        let n = graph.node_count();
        let starts = vec![NodeId(root); n];
        simulate(graph, &starts, limit, ComplexityMetrics::default(), NoTrace)
            .unwrap()
            .0
    }

    fn colours(result: &MisResult) -> Vec<(NodeId, Colour)> {
        result
            .agents
            .iter()
            .map(|agent| (agent.node, agent.memory.colour))
            .collect()
    }

    /// The two properties, checked from the graph and the final positions.
    fn assert_mis(graph: &PortGraph, result: &MisResult, case: &str) {
        let n = graph.node_count();
        let mut at = vec![None; n];
        for (node, colour) in colours(result) {
            assert!(
                at[node.index()].replace(colour).is_none(),
                "{case}: dispersion"
            );
        }
        for node in 0..n {
            let colour = at[node].expect("every node holds an agent");
            let neighbours: Vec<_> = graph
                .ports(node_id(node))
                .map(|(_, edge)| at[edge.neighbor.index()].unwrap())
                .collect();
            match colour {
                Colour::Black => assert!(
                    !neighbours.contains(&Colour::Black),
                    "{case}: node {node} is black next to a black node"
                ),
                Colour::Grey => assert!(
                    neighbours.contains(&Colour::Black),
                    "{case}: grey node {node} has no black neighbour"
                ),
                Colour::White => panic!("{case}: a white agent at the end"),
            }
        }
    }

    fn families() -> Vec<(String, PortGraph)> {
        let mut all = vec![
            ("path".into(), path(12)),
            ("cycle".into(), cycle(11)),
            ("complete".into(), complete(8)),
            ("star".into(), star(9)),
        ];
        for seed in 1..=20 {
            all.push((
                format!("scrambled-{seed}"),
                scrambled(10 + seed * 2, seed * 3, seed),
            ));
        }
        all
    }

    #[test]
    fn the_black_agents_are_a_maximal_independent_set_within_the_bound() {
        for (name, graph) in families() {
            for root in [0, u32::try_from(graph.node_count()).unwrap() - 1] {
                let case = format!("{name} root {root}");
                let bound = round_bound(&graph, NodeId(root));
                let result = run(&graph, root, bound);
                assert_eq!(result.termination, Termination::Completed, "{case}");
                assert_mis(&graph, &result, &case);
                assert!(
                    result.rounds <= bound,
                    "{case}: {} > {bound}",
                    result.rounds
                );
                let s = result.stats;
                assert_eq!(result.rounds, s.group_move_rounds + s.scan_rounds, "{case}");
                assert_eq!(s.scan_rounds, 2 * s.scanned_degree_sum, "{case}");
                assert_eq!(
                    s.group_move_rounds,
                    s.forward_moves + s.backtracks + s.bounces,
                    "{case}"
                );
                let n = u64::try_from(graph.node_count()).unwrap();
                assert_eq!(s.scans + s.parent_black_shortcuts, n - 1, "{case}");
                let m = u64::try_from(graph.edge_count()).unwrap();
                assert!(s.group_move_rounds <= 4 * m + 2 - 2 * n, "{case}");
            }
        }
    }

    #[test]
    fn the_root_is_black_and_scanned_degrees_match_the_colours() {
        let graph = scrambled(14, 9, 5);
        let result = run(&graph, 3, round_bound(&graph, NodeId(3)));
        assert_eq!(result.agents[0].node, NodeId(3));
        assert_eq!(result.agents[0].memory.colour, Colour::Black);
        assert_eq!(result.agents[0].memory.parent, None);
        // An agent is scanned exactly when its parent is not black.
        let mut expected = 0;
        for agent in &result.agents[1..] {
            let port = agent.memory.parent.unwrap();
            let parent = graph.traverse(agent.node, port).unwrap().neighbor;
            let parent_colour = result
                .agents
                .iter()
                .find(|a| a.node == parent)
                .unwrap()
                .memory
                .colour;
            if parent_colour != Colour::Black {
                expected += u64::from(graph.degree(agent.node).unwrap());
            }
        }
        assert_eq!(result.stats.scanned_degree_sum, expected);
    }

    #[test]
    fn a_single_node_takes_no_rounds_and_is_black() {
        let graph = graph(1, &[]);
        let result = run(&graph, 0, 0);
        assert_eq!(result.termination, Termination::Completed);
        assert_eq!(result.rounds, 0);
        assert_eq!(
            result.outputs(),
            Some(vec![AgentOutput::Mis {
                colour: MisColour::Black
            }])
        );
        assert_eq!(round_bound(&graph, NodeId(0)), 0);
    }

    #[test]
    fn a_path_from_one_end_alternates_black_and_grey() {
        // 0 black; 1 grey at once (black parent); 2 scans and finds no black
        // neighbour (1 is grey, 3 empty): black; and so on.
        let result = run(&path(5), 0, 100);
        let by_agent: Vec<_> = result
            .agents
            .iter()
            .map(|agent| agent.memory.colour)
            .collect();
        assert_eq!(
            by_agent,
            [
                Colour::Black,
                Colour::Grey,
                Colour::Black,
                Colour::Grey,
                Colour::Black
            ]
        );
    }

    #[test]
    fn a_non_tree_edge_bounces_the_group_and_costs_four_moves() {
        // A triangle 0-1-2 with a pendant 3 on node 0. The walk settles 1 then
        // 2, whose cyclic next port leads back to the settled root: a bounce.
        // Node 3 is the last to settle.
        let graph = graph(4, &[(0, 1), (1, 2), (0, 2), (0, 3)]);
        let result = run(&graph, 0, 100);
        assert_eq!(result.termination, Termination::Completed);
        assert!(result.stats.bounces >= 1);
        assert_mis(&graph, &result, "triangle with a pendant");
        let m = 4;
        let n = 4;
        assert!(result.stats.group_move_rounds <= 4 * m + 2 - 2 * n);
    }

    #[test]
    fn a_round_limit_returns_the_partial_state_without_outputs() {
        let graph = path(6);
        let result = run(&graph, 0, 3);
        assert_eq!(
            result.termination,
            Termination::RoundLimitReached { limit: 3 }
        );
        assert_eq!(result.rounds, 3);
        assert_eq!(result.outputs(), None);
    }

    #[test]
    fn a_run_is_deterministic_and_metrics_do_not_change_it() {
        let graph = scrambled(20, 14, 9);
        let a = run(&graph, 4, 10_000);
        let b = run(&graph, 4, 10_000);
        assert_eq!(a, b);
        let (c, _, _) = simulate(&graph, &[NodeId(4); 20], 10_000, NoMetrics, NoTrace).unwrap();
        assert_eq!(a, c);
    }

    #[test]
    fn the_counters_follow_the_rooted_disp_mapping() {
        let graph = scrambled(16, 10, 2);
        let starts = vec![NodeId(0); 16];
        let (result, metrics, _) = simulate(
            &graph,
            &starts,
            round_bound(&graph, NodeId(0)),
            ComplexityMetrics::default(),
            NoTrace,
        )
        .unwrap();
        let s = result.stats;
        assert_eq!(metrics.rounds, result.rounds);
        assert_eq!(metrics.movement_rounds, s.group_move_rounds);
        assert_eq!(metrics.probe_rounds, s.scan_rounds);
        assert_eq!(metrics.port_probes, s.scanned_degree_sum);
        assert_eq!(metrics.probe_out_traversals, s.scanned_degree_sum);
        assert_eq!(metrics.probe_back_traversals, s.scanned_degree_sum);
        assert_eq!(metrics.backtracks, s.backtracks + s.bounces);
        assert_eq!(metrics.settlements, 16);
        assert_eq!(
            metrics.peak_logical_memory_words,
            MEMORY_WORDS_PER_AGENT * 16
        );
    }

    #[test]
    fn the_bound_formula_is_eight_m_minus_two_n_plus_two_minus_two_root_degree() {
        let graph = complete(5);
        // m = 10, n = 5, delta(root) = 4: 80 - 10 + 2 - 8.
        assert_eq!(round_bound(&graph, NodeId(0)), 64);
        let graph = star(6);
        // m = 5, n = 6; the hub has degree 5, a leaf degree 1.
        assert_eq!(round_bound(&graph, NodeId(0)), 40 - 12 + 2 - 10);
        assert_eq!(round_bound(&graph, NodeId(1)), 40 - 12 + 2 - 2);
    }

    #[test]
    fn memory_bits_follow_the_table() {
        // n = 12 -> 4 bits; delta = 5 -> 3 bits: 4 + 1 + 1 + 3 + 3 + 2 + 1 + 3 + 1.
        assert_eq!(memory_bits_per_agent(12, 5), 19);
        assert_eq!(
            memory_bits_per_agent(1, 0),
            1 + 1 + 1 + 1 + 1 + 2 + 1 + 1 + 1
        );
    }

    #[test]
    fn invalid_inputs_are_refused() {
        let graph = path(4);
        let run = |starts: &[NodeId]| {
            simulate(&graph, starts, 100, NoMetrics, NoTrace)
                .err()
                .unwrap()
        };
        assert_eq!(run(&[]), MisError::NoAgents);
        assert_eq!(
            run(&[NodeId(0); 3]),
            MisError::AgentCountMismatch {
                agents: 3,
                nodes: 4
            }
        );
        assert_eq!(
            run(&[NodeId(0); 5]),
            MisError::AgentCountMismatch {
                agents: 5,
                nodes: 4
            }
        );
        assert_eq!(run(&[NodeId(9); 4]), MisError::InvalidStart(NodeId(9)));
        assert_eq!(
            run(&[NodeId(0), NodeId(1), NodeId(2), NodeId(3)]),
            MisError::NonRootedStart
        );
        let split = self::graph(4, &[(0, 1), (2, 3)]);
        assert_eq!(
            simulate(&split, &[NodeId(0); 4], 100, NoMetrics, NoTrace)
                .err()
                .unwrap(),
            MisError::Disconnected
        );
        let empty = PortGraph::from_undirected_edges(0, &[]).unwrap();
        assert_eq!(
            simulate(&empty, &[NodeId(0)], 100, NoMetrics, NoTrace)
                .err()
                .unwrap(),
            MisError::EmptyGraph
        );
        assert!(MisError::NonRootedStart.to_string().contains("rooted"));
    }
}
