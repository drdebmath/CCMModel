//! Browser adapter for `RandomWalkDisp`, the reference algorithm that honours
//! every Mobility Matters assumption axis.
//!
//! The other algorithms replay a semantic trace. This one has no trace: the
//! adapter asks the algorithm to report its state after each round
//! ([`ccm_algorithms::random_walk_disp::simulate_observed`]) and packs the
//! rounds into dense typed arrays, one block per frame. It adds nothing to the
//! simulation: the frames are what the algorithm reports, and the run is the
//! one `simulate` returns for the same inputs.
//!
//! A frame is the state after a round. `present` records, per drawn edge, which
//! of its arcs the dynamics keep in the round the frame leads into.

use ccm_algorithms::random_walk_disp::{simulate_observed, Role, RoundView};
use ccm_core::{
    visible_agent_id, AgentId, AgentIdModel, CommunicationModel, EdgeDirection, EdgeDynamics,
    FaultModel, ModelAssumptions, NoMetrics, NodeId, NodeIdModel, NodeMemoryModel, PortGraph,
};
use wasm_bindgen::prelude::*;

/// Frames kept at most. A longer run is still run to its end: the frames after
/// the cap are neither built nor stored, except the last, which always shows
/// the end.
const MAX_FRAMES: usize = 20_000;

/// A `RandomWalkDisp` run, set up from the page's own graph.
#[wasm_bindgen]
pub struct WalkSimulation {
    graph: PortGraph,
    /// The edges as drawn, as `(from, to)`: the page's undirected pairs, or the
    /// arcs of an oriented family.
    drawn: Vec<(u32, u32)>,
    starts: Vec<NodeId>,
    model: ModelAssumptions,
    seed: u64,
    round_limit: u64,
    /// Whether the run keeps its frames. A sweep needs only the end state, so
    /// it turns replay off and gets the final frame alone.
    replay: bool,
    /// Which algorithm runs: `0` the random walk, `1` crash-tolerant DFS
    /// dispersion, `2` dynamic-graph dispersion. All three report the same
    /// frames, so the page replays them the same way.
    algorithm: u8,
}

#[wasm_bindgen]
impl WalkSimulation {
    /// `edges` holds `[a, b, ...]` pairs. Undirected, each is an edge. Directed,
    /// each is an arc `a -> b` when `oriented` (a cycle) and two arcs
    /// otherwise, which is how the native generator reads a family that has no
    /// natural orientation.
    ///
    /// # Errors
    ///
    /// Returns a message for a malformed or invalid graph.
    #[wasm_bindgen(constructor)]
    pub fn new(
        node_count: u32,
        edges: &[u32],
        starts: &[u32],
        directed: bool,
        oriented: bool,
        seed: u64,
        round_limit: u64,
    ) -> Result<WalkSimulation, JsValue> {
        Self::build(
            node_count,
            edges,
            starts,
            directed,
            oriented,
            seed,
            round_limit,
        )
        .map_err(|message| JsValue::from_str(&message))
    }

    /// `0` static, `1` 1-interval connected, `2` periodic with `arg` rounds.
    pub fn set_dynamics(&mut self, code: u8, arg: u32) {
        self.model.dynamics = match code {
            1 => EdgeDynamics::OneIntervalConnected,
            2 => EdgeDynamics::Periodic { period: arg },
            _ => EdgeDynamics::Static,
        };
    }

    /// `0` none, `1` crash, `2` weak Byzantine, `3` strong Byzantine, with
    /// `count` faulty agents.
    pub fn set_faults(&mut self, code: u8, count: u32) {
        let count = count as usize;
        self.model.faults = match code {
            1 => FaultModel::Crash { count },
            2 => FaultModel::WeakByzantine { count },
            3 => FaultModel::StrongByzantine { count },
            _ => FaultModel::None,
        };
    }

    /// `0` none, `1` local (face to face), `2` `hops` hops, `3` global.
    pub fn set_communication(&mut self, code: u8, hops: u32) {
        self.model.communication = match code {
            0 => CommunicationModel::None,
            2 => CommunicationModel::HHop(hops as usize),
            3 => CommunicationModel::Global,
            _ => CommunicationModel::Local,
        };
    }

    /// A whiteboard of `bits` bits on every node; `0` for none.
    pub fn set_whiteboard(&mut self, bits: u32) {
        self.model.node_memory = if bits == 0 {
            NodeMemoryModel::None
        } else {
            NodeMemoryModel::Whiteboard {
                max_bits: bits as usize,
            }
        };
    }

    /// Agent IDs: `0` unique, `1` homonymous, `2` anonymous. Node IDs: `0`
    /// anonymous, `1` labelled.
    pub fn set_ids(&mut self, agents: u8, nodes: u8) {
        self.model.agent_ids = match agents {
            1 => AgentIdModel::Homonymous,
            2 => AgentIdModel::Anonymous,
            _ => AgentIdModel::Unique,
        };
        self.model.node_ids = if nodes == 1 {
            NodeIdModel::Labelled
        } else {
            NodeIdModel::Anonymous
        };
    }

    /// Whether the run keeps its frames for replay (the default). Off, the run
    /// keeps only its final frame, with the same rounds, moves and result: what
    /// a sweep of many runs needs.
    pub fn set_replay(&mut self, on: bool) {
        self.replay = on;
    }

    /// `0` random walk (the default), `1` `FaultTolerantDisp`, `2`
    /// `DynamicDisp`. The model axes set before `run` are the model the chosen
    /// algorithm checks its preconditions against.
    pub fn set_algorithm(&mut self, code: u8) {
        self.algorithm = code;
    }

    /// Whether more agents than nodes are allowed (axis `count: any`).
    pub fn set_allow_crowded(&mut self, allow: bool) {
        self.model.allow_crowded = allow;
    }

    /// Runs once and returns every frame.
    ///
    /// # Errors
    ///
    /// Returns the algorithm's message when the assumptions are invalid or
    /// contradict the graph.
    pub fn run(&self) -> Result<WalkOutput, JsValue> {
        self.run_frames()
            .map_err(|message| JsValue::from_str(&message))
    }
}

impl WalkSimulation {
    fn build(
        node_count: u32,
        edges: &[u32],
        starts: &[u32],
        directed: bool,
        oriented: bool,
        seed: u64,
        round_limit: u64,
    ) -> Result<Self, String> {
        if edges.len() % 2 != 0 {
            return Err("edges must contain source/destination pairs".to_owned());
        }
        let drawn: Vec<(u32, u32)> = edges.chunks_exact(2).map(|p| (p[0], p[1])).collect();
        let pairs: Vec<(NodeId, NodeId)> =
            drawn.iter().map(|&(a, b)| (NodeId(a), NodeId(b))).collect();
        let graph = if directed {
            let mut arcs = pairs.clone();
            if !oriented {
                arcs.extend(pairs.iter().map(|&(a, b)| (b, a)));
            }
            PortGraph::from_directed_edges(node_count as usize, &arcs)
        } else {
            PortGraph::from_undirected_edges(node_count as usize, &pairs)
        }
        .map_err(|error| error.to_string())?;
        let model = ModelAssumptions {
            direction: if directed {
                EdgeDirection::Directed
            } else {
                EdgeDirection::Undirected
            },
            ..ModelAssumptions::default()
        };
        Ok(Self {
            graph,
            drawn,
            starts: starts.iter().copied().map(NodeId).collect(),
            model,
            seed,
            round_limit,
            replay: true,
            algorithm: 0,
        })
    }

    fn run_frames(&self) -> Result<WalkOutput, String> {
        self.run_frames_capped(if self.replay { MAX_FRAMES } else { 1 })
    }

    /// Runs once, keeping at most `cap` frames: the first `cap - 1`, then the
    /// final state. Frames in between are never packed (no snapshot, no array
    /// growth): the observer only copies the newest state into one reusable
    /// buffer, so the end of a long run is kept without storing its middle.
    fn run_frames_capped(&self, cap: usize) -> Result<WalkOutput, String> {
        let cap = cap.max(1);
        let agents = self.starts.len();
        let mut out = WalkOutput {
            agents: agents as u32,
            nodes: self.graph.node_count() as u32,
            edges: self.drawn.len() as u32,
            ..WalkOutput::default()
        };
        let mut previous: Option<Vec<u32>> = None;
        let mut tail = Tail::default();
        let mut dropped = false;
        let mut observe = |view: &RoundView<'_>| {
            let now: Vec<u32> = view.positions.iter().map(|n| n.0).collect();
            if let Some(before) = &previous {
                out.moves += before.iter().zip(&now).filter(|(a, b)| a != b).count() as u64;
            }
            previous = Some(now);
            if (out.frames as usize) < cap - 1 {
                out.push(self, view);
            } else {
                dropped |= tail.round.is_some();
                tail.keep(view);
            }
        };
        let (graph, starts, model) = (&self.graph, &self.starts, &self.model);
        let (seed, limit) = (self.seed, self.round_limit);
        let (result, _) = match self.algorithm {
            1 => ccm_algorithms::fault_tolerant_disp::simulate_observed(
                graph,
                starts,
                model,
                seed,
                limit,
                NoMetrics,
                &mut observe,
            )
            .map_err(|error| error.to_string())?,
            2 => ccm_algorithms::dynamic_disp::simulate_observed(
                graph,
                starts,
                model,
                seed,
                limit,
                NoMetrics,
                &mut observe,
            )
            .map_err(|error| error.to_string())?,
            _ => simulate_observed(graph, starts, model, seed, limit, NoMetrics, &mut observe)
                .map_err(|error| error.to_string())?,
        };
        if let Some(view) = tail.view() {
            out.push(self, &view);
        }
        out.truncated = dropped;
        out.termination = crate::termination_code(&result.termination);
        out.rounds = result.rounds;
        out.settled = result.settled as u32;
        out.peak_whiteboard_bits = result.peak_whiteboard_bits as u32;
        out.crashed = result.faults.crashed as u32;
        out.byzantine = result.faults.byzantine as u32;
        out.visible_ids = (0..agents)
            .map(|agent| {
                visible_agent_id(
                    AgentId(u32::try_from(agent).unwrap_or(u32::MAX)),
                    self.model.agent_ids,
                    agents,
                    self.seed,
                )
                .map_or(-1, |id| i32::try_from(id).unwrap_or(i32::MAX))
            })
            .collect();
        Ok(out)
    }
}

/// The newest state a capped run has seen, copied into buffers that are reused
/// from one round to the next.
#[derive(Default)]
struct Tail {
    round: Option<u64>,
    positions: Vec<NodeId>,
    settled: Vec<bool>,
    roles: Vec<Role>,
    boards: Vec<u8>,
}

impl Tail {
    fn keep(&mut self, view: &RoundView<'_>) {
        self.round = Some(view.round);
        self.positions.clear();
        self.positions.extend_from_slice(view.positions);
        self.settled.clear();
        self.settled.extend_from_slice(view.settled);
        self.roles.clear();
        self.roles.extend_from_slice(view.roles);
        self.boards.clear();
        self.boards.extend_from_slice(view.boards);
    }

    fn view(&self) -> Option<RoundView<'_>> {
        Some(RoundView {
            round: self.round?,
            positions: &self.positions,
            settled: &self.settled,
            roles: &self.roles,
            boards: &self.boards,
        })
    }
}

/// Every frame of one run, in dense arrays: frame `f`, agent `a` is entry
/// `f * agents + a`; frame `f`, node `n` is `f * nodes + n`; frame `f`, drawn
/// edge `e` is `f * edges + e`.
#[wasm_bindgen]
#[derive(Clone, Debug, Default)]
pub struct WalkOutput {
    agents: u32,
    nodes: u32,
    edges: u32,
    frames: u32,
    positions: Vec<u32>,
    /// `0` settled, `1` unsettled.
    statuses: Vec<u8>,
    /// `0` honest, `1` crashed, `2` Byzantine.
    roles: Vec<u8>,
    /// See `RoundView::boards`; empty without whiteboards.
    boards: Vec<u8>,
    /// Bit 0: the edge's first arc is present; bit 1: its reverse arc is
    /// present. Empty for static edges.
    present: Vec<u8>,
    visible_ids: Vec<i32>,
    rounds_at: Vec<u32>,
    termination: u8,
    rounds: u64,
    moves: u64,
    settled: u32,
    peak_whiteboard_bits: u32,
    crashed: u32,
    byzantine: u32,
    truncated: bool,
}

impl WalkOutput {
    fn push(&mut self, sim: &WalkSimulation, view: &RoundView<'_>) {
        self.frames += 1;
        self.rounds_at
            .push(u32::try_from(view.round).unwrap_or(u32::MAX));
        self.positions.extend(view.positions.iter().map(|n| n.0));
        self.statuses
            .extend(view.settled.iter().map(|&s| u8::from(!s)));
        self.roles.extend(view.roles.iter().map(|role| match role {
            Role::Honest => 0,
            Role::Crashed => 1,
            Role::Byzantine => 2,
        }));
        self.boards.extend_from_slice(view.boards);
        if !sim.model.dynamics.is_static() {
            // The frame leads into round `round + 1`.
            let snapshot = sim
                .model
                .dynamics
                .snapshot(&sim.graph, sim.seed, view.round + 1);
            let arc = |from: u32, to: u32| -> u8 {
                sim.graph
                    .ports(NodeId(from))
                    .find(|(_, edge)| edge.neighbor.0 == to)
                    .map_or(0, |(port, _)| {
                        u8::from(snapshot.is_present(NodeId(from), port))
                    })
            };
            for &(a, b) in &sim.drawn {
                self.present.push(arc(a, b) | (arc(b, a) << 1));
            }
        }
    }
}

#[wasm_bindgen]
impl WalkOutput {
    #[must_use]
    pub fn frames(&self) -> u32 {
        self.frames
    }
    #[must_use]
    pub fn positions(&self) -> js_sys::Uint32Array {
        js_sys::Uint32Array::from(self.positions.as_slice())
    }
    #[must_use]
    pub fn statuses(&self) -> js_sys::Uint8Array {
        js_sys::Uint8Array::from(self.statuses.as_slice())
    }
    #[must_use]
    pub fn roles(&self) -> js_sys::Uint8Array {
        js_sys::Uint8Array::from(self.roles.as_slice())
    }
    #[must_use]
    pub fn boards(&self) -> js_sys::Uint8Array {
        js_sys::Uint8Array::from(self.boards.as_slice())
    }
    #[must_use]
    pub fn present(&self) -> js_sys::Uint8Array {
        js_sys::Uint8Array::from(self.present.as_slice())
    }
    /// Each frame's round number.
    #[must_use]
    pub fn rounds_at(&self) -> js_sys::Uint32Array {
        js_sys::Uint32Array::from(self.rounds_at.as_slice())
    }
    /// The ID each agent shows to the others, `-1` for none.
    #[must_use]
    pub fn visible_ids(&self) -> js_sys::Int32Array {
        js_sys::Int32Array::from(self.visible_ids.as_slice())
    }
    #[must_use]
    pub fn termination_code(&self) -> u8 {
        self.termination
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
    pub fn settled(&self) -> u32 {
        self.settled
    }
    #[must_use]
    pub fn peak_whiteboard_bits(&self) -> u32 {
        self.peak_whiteboard_bits
    }
    #[must_use]
    pub fn crashed(&self) -> u32 {
        self.crashed
    }
    #[must_use]
    pub fn byzantine(&self) -> u32 {
        self.byzantine
    }
    /// Whether frames in the middle of a very long run were dropped.
    #[must_use]
    pub fn truncated(&self) -> bool {
        self.truncated
    }
    #[must_use]
    pub fn agents(&self) -> u32 {
        self.agents
    }
    #[must_use]
    pub fn nodes(&self) -> u32 {
        self.nodes
    }
    #[must_use]
    pub fn edges(&self) -> u32 {
        self.edges
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(n: u32) -> Vec<u32> {
        (0..n).flat_map(|i| [i, (i + 1) % n]).collect()
    }

    fn walk(directed: bool) -> WalkSimulation {
        WalkSimulation::build(8, &ring(8), &[0, 0, 0], directed, true, 7, 5_000).expect("graph")
    }

    #[test]
    fn a_default_run_ends_dispersed_with_one_frame_per_round() {
        let out = walk(false).run_frames().expect("run");
        assert_eq!(out.termination, 0);
        assert_eq!(u64::from(out.frames), out.rounds + 1);
        assert_eq!(out.positions.len(), out.frames as usize * 3);
        let mut nodes = out.positions[out.positions.len() - 3..].to_vec();
        nodes.sort_unstable();
        nodes.dedup();
        assert_eq!(nodes.len(), 3, "agents share a node");
        assert!(out.present.is_empty(), "static edges are not recorded");
        assert!(out.boards.is_empty());
    }

    #[test]
    fn the_frames_are_the_run_the_core_returns() {
        let sim = walk(false);
        let out = sim.run_frames().expect("run");
        let (core, _) = ccm_algorithms::random_walk_disp::simulate(
            &sim.graph,
            &sim.starts,
            &sim.model,
            sim.seed,
            sim.round_limit,
            NoMetrics,
        )
        .expect("core run");
        assert_eq!(out.rounds, core.rounds);
        let last = &out.positions[out.positions.len() - 3..];
        let expected: Vec<u32> = core.agents.iter().map(|a| a.node.0).collect();
        assert_eq!(last, expected.as_slice());
        assert!(out.moves > 0);
    }

    #[test]
    fn temporal_edges_and_whiteboards_are_recorded_per_frame() {
        let mut sim = walk(false);
        sim.set_dynamics(2, 3);
        sim.set_whiteboard(1);
        let out = sim.run_frames().expect("run");
        assert_eq!(out.present.len(), out.frames as usize * 8);
        assert!(out.present.contains(&0), "some edge is absent");
        assert_eq!(out.boards.len(), out.frames as usize * 8);
        let last = &out.boards[out.boards.len() - 8..];
        assert_eq!(last.iter().filter(|&&b| b == 1).count(), 3);
    }

    #[test]
    fn crashed_and_byzantine_agents_are_marked() {
        let mut sim = walk(false);
        sim.set_faults(1, 1);
        let out = sim.run_frames().expect("run");
        assert_eq!(out.crashed, 1);
        assert!(out.roles.contains(&1));
        let mut sim = walk(false);
        sim.set_faults(3, 1);
        sim.set_whiteboard(1);
        let out = sim.run_frames().expect("run");
        assert_eq!(out.byzantine, 1);
        assert!(out.roles.iter().all(|&r| r == 0 || r == 2));
    }

    #[test]
    fn a_directed_oriented_cycle_has_one_arc_per_edge() {
        let mut sim = walk(true);
        sim.set_dynamics(1, 0);
        let out = sim.run_frames().expect("run");
        assert_eq!(out.termination, 0);
        // The reverse arc of an oriented edge never exists.
        assert!(out.present.iter().all(|&p| p & 2 == 0));
    }

    #[test]
    fn silent_agents_without_a_whiteboard_still_run() {
        // They sense occupancy, which is enough to settle when alone.
        let mut sim = walk(false);
        sim.set_communication(0, 0);
        let out = sim.run_frames().expect("run");
        assert_eq!(out.termination, 0);
        assert_eq!(out.settled, 3);
    }

    #[test]
    fn a_capped_run_keeps_its_first_frames_and_its_last() {
        let sim =
            WalkSimulation::build(60, &ring(60), &[0; 40], false, true, 3, 200_000).expect("graph");
        let full = sim.run_frames_capped(usize::MAX).expect("run");
        assert!(full.frames > 12, "the run is long enough to cap");
        assert!(!full.truncated);
        let capped = sim.run_frames_capped(10).expect("run");
        assert_eq!(capped.frames, 10);
        assert!(capped.truncated);
        // The cap changes what is kept, not the run.
        assert_eq!(capped.rounds, full.rounds);
        assert_eq!(capped.moves, full.moves);
        assert_eq!(capped.settled, full.settled);
        assert_eq!(capped.termination, full.termination);
        // The first nine frames are the run's own, and the last is its end.
        let agents = 40;
        assert_eq!(capped.positions[..9 * agents], full.positions[..9 * agents]);
        assert_eq!(
            capped.positions[9 * agents..],
            full.positions[full.positions.len() - agents..]
        );
        assert_eq!(
            capped.statuses[9 * agents..],
            full.statuses[full.statuses.len() - agents..]
        );
        assert_eq!(capped.rounds_at.last(), full.rounds_at.last());
        assert_eq!(
            capped.rounds_at.last().copied(),
            u32::try_from(capped.rounds).ok()
        );
        // A run that fits exactly is not truncated and keeps every frame.
        let exact = sim.run_frames_capped(full.frames as usize).expect("run");
        assert_eq!(exact.frames, full.frames);
        assert!(!exact.truncated);
        assert_eq!(exact.positions, full.positions);
        // The default cap is never exceeded.
        assert!(full.frames as usize <= MAX_FRAMES);
    }

    #[test]
    fn a_run_without_replay_keeps_only_its_final_frame() {
        let mut sim = walk(false);
        let full = sim.run_frames().expect("run");
        sim.set_replay(false);
        let lean = sim.run_frames().expect("run");
        assert_eq!(lean.frames, 1);
        assert_eq!(lean.rounds, full.rounds);
        assert_eq!(lean.moves, full.moves);
        assert_eq!(lean.termination, full.termination);
        assert_eq!(lean.settled, full.settled);
        let agents = 3;
        assert_eq!(
            lean.positions,
            full.positions[full.positions.len() - agents..]
        );
        assert_eq!(lean.rounds_at.last(), full.rounds_at.last());
    }

    #[test]
    fn dropped_frames_are_not_built() {
        // With edges that change, every kept frame carries a snapshot; a cap
        // of 5 means only 5 are ever built, however long the run.
        let mut sim =
            WalkSimulation::build(60, &ring(60), &[0; 40], false, true, 3, 200_000).expect("graph");
        sim.set_dynamics(2, 3);
        let capped = sim.run_frames_capped(5).expect("run");
        assert_eq!(capped.frames, 5);
        assert_eq!(capped.present.len(), 5 * 60);
        assert_eq!(capped.rounds_at.len(), 5);
    }
}
