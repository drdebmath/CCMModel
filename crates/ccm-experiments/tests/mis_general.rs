//! MIS by agents from an arbitrary start (Chand, Molla and Sivasubramaniam,
//! arXiv:2309.02200v1, Section 4.2) over a corpus of graphs, ports, seeds and
//! placements. The expectations are the paper's and the agreed decisions of
//! `docs/mis-general.md` (G1-G22).
//!
//! On every run of the corpus:
//! - the black agents stand on a maximal independent set, checked from the
//!   graph's adjacency and the agents' positions and colours, and `r*` is black;
//! - every node holds one agent, on its own home, `r*` included (G20);
//! - the rounds are exactly the documented sum, within `round_bound` with
//!   `r*`'s degree and within the runner's default limit (G11, G22);
//! - `r*` is the root with the smallest ID in `GeneralDisp`'s completed forest
//!   and every agent holds its label (G4, G5, G17, G19);
//! - the colours equal those of the rooted `mis` run from `r*`'s node (G16).
//!
//! Debug builds run a thinner corpus than `cargo test --release`.
//!
//! There is deliberately no hand-trace test (G16).

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};

use ccm_algorithms::general_disp;
use ccm_algorithms::mis;
use ccm_algorithms::mis_general::{
    memory_bits_per_agent, round_bound, simulate, MisGeneralError, MisGeneralResult,
    MEMORY_WORDS_PER_AGENT,
};
use ccm_core::{
    AgentOutput, Algorithm, CommunicationModel, ComplexityMetrics, EdgeDirection, EdgeDynamics,
    FaultModel, MisColour, ModelAssumptions, NoMetrics, NodeId, NodeMemoryModel, PortAssignment,
    PortGraph, PortId, SchedulerModel, Termination,
};
use ccm_experiments::{
    default_round_limit, execute_one, generate_graph, mis_general_round_limit, place_agents,
    preflight, prepare_run, BuiltinRunner, GraphFamily, GraphSpec, PlacementSpec, PreparedRun,
    RunError, RunRequest, SimulationRunner,
};
use ccm_trace::{FullTrace, NoTrace, Phase, SimulationEvent};
use common::graph;

fn node_at(index: usize) -> NodeId {
    NodeId(u32::try_from(index).unwrap())
}

fn wide(value: usize) -> u64 {
    u64::try_from(value).unwrap()
}

/// The families of `tests/mis.rs`.
fn families() -> Vec<GraphFamily> {
    vec![
        GraphFamily::Path,
        GraphFamily::Cycle,
        GraphFamily::Star,
        GraphFamily::Complete,
        GraphFamily::Tree { branching: 2 },
        GraphFamily::Tree { branching: 3 },
        GraphFamily::Grid { columns: 3 },
        GraphFamily::Grid { columns: 5 },
        GraphFamily::RandomConnected { extra_edges: 3 },
        GraphFamily::RandomConnected { extra_edges: 12 },
        GraphFamily::RandomBoundedDegree { max_degree: 3 },
        GraphFamily::RandomBoundedDegree { max_degree: 4 },
        GraphFamily::RandomTree,
        GraphFamily::Hypercube,
        GraphFamily::Bipartite { left: None },
        GraphFamily::Bipartite { left: Some(2) },
        GraphFamily::BalancedTree { branching: 2 },
        GraphFamily::BalancedTree { branching: 3 },
    ]
}

const ASSIGNMENTS: [PortAssignment; 3] = [
    PortAssignment::Canonical,
    PortAssignment::Random,
    PortAssignment::Adversarial,
];

/// `n` agents on `n` nodes: `l = 1`, clustered, uniform, dispersed (`l = n`)
/// and explicit patterns. Each entry is a name and the placement.
fn placements(n: usize, seed: u64) -> Vec<(String, PlacementSpec)> {
    let mut list = vec![(
        "single".to_string(),
        PlacementSpec::SingleNode {
            node: node_at(usize::try_from(seed).unwrap() % n),
        },
    )];
    if n == 1 {
        return list;
    }
    list.push(("dispersed".to_string(), PlacementSpec::Dispersed));
    let counts: BTreeSet<usize> = [2, 3, 6, n / 2, n]
        .into_iter()
        .filter(|&d| d >= 2 && d <= n)
        .collect();
    for distinct in counts {
        list.push((
            format!("uniform:{distinct}"),
            PlacementSpec::UniformRandom {
                distinct_nodes: distinct,
            },
        ));
    }
    let spread =
        |count: usize| -> Vec<NodeId> { (0..count).map(|i| node_at(i * n / count)).collect() };
    for count in [2, 3, 5] {
        if count <= n {
            list.push((
                format!("clustered:spread{count}"),
                PlacementSpec::Clustered {
                    centers: spread(count),
                },
            ));
        }
    }
    let mut explicit = |name: String, nodes: Vec<NodeId>| {
        list.push((name, PlacementSpec::Explicit { nodes }));
    };
    explicit("explicit:identity".into(), (0..n).map(node_at).collect());
    explicit(
        "explicit:reversed".into(),
        (0..n).rev().map(node_at).collect(),
    );
    for count in [2, 3, 5] {
        if count > n {
            continue;
        }
        let centres = spread(count);
        explicit(
            format!("explicit:blocks{count}"),
            (0..n).map(|a| centres[a * count / n]).collect(),
        );
        explicit(
            format!("explicit:interleaved{count}"),
            (0..n).map(|a| centres[a % count]).collect(),
        );
    }
    for singles in [1, 3, n / 3] {
        if singles == 0 || singles >= n {
            continue;
        }
        // Low IDs stand alone on the far nodes; the rest share node 0.
        explicit(
            format!("explicit:low-singles{singles}"),
            (0..n)
                .map(|a| node_at(if a < singles { n - 1 - a } else { 0 }))
                .collect(),
        );
        explicit(
            format!("explicit:high-singles{singles}"),
            (0..n)
                .map(|a| node_at(if a >= n - singles { a } else { 0 }))
                .collect(),
        );
    }
    list
}

/// One input of the corpus.
struct Case {
    family: GraphFamily,
    n: usize,
    assignment: PortAssignment,
    seed: u64,
    name: String,
    placement: PlacementSpec,
}

impl Case {
    fn label(&self) -> String {
        format!(
            "{} n={} {:?} seed {} {}",
            self.family.label(),
            self.n,
            self.assignment,
            self.seed,
            self.name
        )
    }

    fn graph(&self) -> Option<PortGraph> {
        let spec = GraphSpec::new(self.family.clone(), self.n);
        generate_graph(&spec, self.assignment, self.seed).ok()
    }

    fn starts(&self) -> Vec<NodeId> {
        place_agents(self.n, self.n, &self.placement, self.seed).unwrap()
    }

    fn request(&self) -> RunRequest {
        RunRequest {
            algorithm: Algorithm::MisGeneral,
            graph: GraphSpec::new(self.family.clone(), self.n),
            port_assignment: self.assignment,
            placement: self.placement.clone(),
            agents: self.n,
            seed: self.seed,
            round_limit: None,
            scheduler: SchedulerModel::Synchronous,
            labels: Vec::new(),
            assumptions: ModelAssumptions::default(),
        }
    }
}

/// Every case with `n` in `sizes`, `seeds(n)` seeds and every `stride`-th
/// placement, the offset rotating so that all placements are used.
fn cases_over(
    families: &[GraphFamily],
    sizes: &[usize],
    seeds: impl Fn(usize) -> u64,
    stride: impl Fn(usize) -> usize,
) -> Vec<Case> {
    let mut out = Vec::new();
    let mut offset = 0;
    for family in families {
        for &n in sizes {
            for assignment in ASSIGNMENTS {
                for seed in 1..=seeds(n) {
                    let spec = GraphSpec::new(family.clone(), n);
                    // Sizes a family refuses are skipped.
                    if generate_graph(&spec, assignment, seed).is_err() {
                        break;
                    }
                    let step = stride(n);
                    offset += 1;
                    for (name, placement) in placements(n, seed)
                        .into_iter()
                        .skip(offset % step)
                        .step_by(step)
                    {
                        out.push(Case {
                            family: family.clone(),
                            n,
                            assignment,
                            seed,
                            name,
                            placement,
                        });
                    }
                }
            }
        }
    }
    out
}

fn corpus() -> Vec<Case> {
    let full = !cfg!(debug_assertions);
    let sizes = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 16, 21, 31, 32, 40, 64,
    ];
    let mut out = cases_over(
        &families(),
        &sizes,
        |n| match (full, n) {
            (true, 0..=8) => 20,
            (true, 9..=16) => 8,
            (true, 17..=32) | (false, 0..=8) => 2,
            _ => 1,
        },
        |n| match (full, n) {
            (_, 0..=8) | (true, 9..=32) => 1,
            (true, _) => 4,
            (false, 9..=16) => 2,
            (false, 17..=32) => 6,
            (false, _) => 24,
        },
    );
    let large = [
        GraphFamily::Path,
        GraphFamily::RandomTree,
        GraphFamily::Complete,
        GraphFamily::RandomConnected { extra_edges: 12 },
    ];
    // The dense graphs cost the most; debug builds keep the first two.
    out.extend(cases_over(
        &large[..if full { large.len() } else { 2 }],
        &[100, 120],
        |_| 1,
        |_| if full { 6 } else { 24 },
    ));
    out
}

/// `GeneralDisp`'s result on the same input, with its forest completed (G17).
struct Dispersal {
    steps: u64,
    nodes: Vec<NodeId>,
    /// The parent agent of each agent; `None` at a root.
    parent: Vec<Option<usize>>,
}

fn dispersal(g: &PortGraph, starts: &[NodeId]) -> Dispersal {
    let (result, _, _) =
        general_disp::simulate(g, starts, u64::MAX, ComplexityMetrics::default(), NoTrace).unwrap();
    assert_eq!(result.termination, Termination::Completed);
    let nodes: Vec<NodeId> = result.agents.iter().map(|a| a.node).collect();
    let mut agent_on = vec![usize::MAX; g.node_count()];
    for (index, node) in nodes.iter().enumerate() {
        agent_on[node.index()] = index;
    }
    let parent_port: Vec<Option<PortId>> = result
        .agents
        .iter()
        .map(|a| a.unrecorded_pin.or(a.memory.parent))
        .collect();
    let parent = parent_port
        .iter()
        .zip(&nodes)
        .map(|(port, &node)| port.map(|p| agent_on[g.traverse(node, p).unwrap().neighbor.index()]))
        .collect();
    Dispersal {
        steps: result.steps,
        nodes,
        parent,
    }
}

fn run(g: &PortGraph, starts: &[NodeId], limit: u64) -> (MisGeneralResult, ComplexityMetrics) {
    let (result, metrics, _) =
        simulate(g, starts, limit, ComplexityMetrics::default(), NoTrace).unwrap();
    (result, metrics)
}

/// Theorem 2 from the graph: the colour of each node, taken from the agents'
/// positions and outputs only, is a maximal independent set.
fn assert_mis(g: &PortGraph, result: &MisGeneralResult, case: &str) -> Vec<MisColour> {
    let outputs = result.outputs().expect("a completed run has outputs");
    let mut at = vec![None; g.node_count()];
    for (agent, output) in result.agents.iter().zip(outputs) {
        let AgentOutput::Mis { colour } = output else {
            panic!("{case}: MIS outputs a colour");
        };
        assert!(
            at[agent.node.index()].replace(colour).is_none(),
            "{case}: two agents on node {}",
            agent.node.0
        );
    }
    let colours: Vec<MisColour> = at
        .into_iter()
        .enumerate()
        .map(|(node, c)| c.unwrap_or_else(|| panic!("{case}: node {node} undecided")))
        .collect();
    for (node, &colour) in colours.iter().enumerate() {
        let black_neighbour = g
            .ports(node_at(node))
            .any(|(_, e)| colours[e.neighbor.index()] == MisColour::Black);
        assert_eq!(
            colour == MisColour::Grey,
            black_neighbour,
            "{case}: node {node} is {colour:?}"
        );
    }
    colours
}

/// Every property of one completed run. Returns rounds / bound.
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
fn check(case: &Case, g: &PortGraph) -> f64 {
    let label = case.label();
    let starts = case.starts();
    let (result, metrics) = run(g, &starts, u64::MAX);
    assert_eq!(result.termination, Termination::Completed, "{label}");
    let colours = assert_mis(g, &result, &label);

    let n = g.node_count();
    let forest = dispersal(g, &starts);
    let l = starts.iter().collect::<BTreeSet<_>>().len();

    // Leader and labels.
    let leader = (0..n).find(|&a| forest.parent[a].is_none()).unwrap();
    let paper_id = u32::try_from(leader + 1).unwrap();
    assert_eq!(
        result.stats.leader.map(|a| a.0 as usize),
        Some(leader),
        "{label}: r*"
    );
    for (index, agent) in result.agents.iter().enumerate() {
        assert_eq!(agent.memory.label, paper_id, "{label}: agent {index}");
        assert_eq!(agent.home, Some(agent.node), "{label}: agent {index}");
        assert_eq!(
            agent.node, forest.nodes[index],
            "{label}: agent {index} moved home"
        );
    }
    let root = result.agents[leader].node;
    assert_eq!(colours[root.index()], MisColour::Black, "{label}: r*");

    // The rewritten pointers form a spanning tree rooted at r*.
    let mut agent_on = vec![0; n];
    for (index, agent) in result.agents.iter().enumerate() {
        agent_on[agent.node.index()] = index;
    }
    let up = |a: usize| -> Option<usize> {
        let agent = &result.agents[a];
        agent
            .memory
            .parent
            .map(|p| agent_on[g.traverse(agent.node, p).unwrap().neighbor.index()])
    };
    for start in 0..n {
        let (mut at, mut steps) = (start, 0);
        while let Some(next) = up(at) {
            at = next;
            steps += 1;
            assert!(steps < n, "{label}: parent cycle from agent {start}");
        }
        assert_eq!(at, leader, "{label}: agent {start} is not under r*");
    }

    // Rounds, term by term. A node scans unless its DFS parent is black.
    let m = wide(g.edge_count());
    let order = wide(n);
    let b = u64::from(usize::BITS - n.leading_zeros());
    let delta = (0..n)
        .map(|v| u64::from(g.degree(node_at(v)).unwrap()))
        .max()
        .unwrap();
    let scanned: u64 = (0..n)
        .filter(|&a| {
            up(a).is_some_and(|p| colours[result.agents[p].node.index()] == MisColour::Grey)
        })
        .map(|a| u64::from(g.degree(result.agents[a].node).unwrap()))
        .sum();
    let init = (order - 1) * 4 * b;
    let myn = wide(l) * b * 2 * delta;
    let casts = wide(l) * 2 * (order - 1) * 4 * b;
    let walk = 4 * m + 2 - 2 * order;
    let s = result.stats;
    assert_eq!(s.distinct_starts, l, "{label}");
    assert_eq!(s.phases, wide(l), "{label}");
    assert_eq!(s.dispersion_rounds, forest.steps, "{label}: T_disp");
    assert_eq!(s.init_rounds, init, "{label}");
    assert_eq!(s.myn_rounds, myn, "{label}");
    assert_eq!(s.cast_rounds, casts, "{label}");
    assert_eq!(s.walk_rounds, walk, "{label}: the DFS");
    assert_eq!(s.scanned_degree_sum, scanned, "{label}");
    assert_eq!(s.scan_rounds, 2 * scanned, "{label}");
    assert_eq!(
        result.rounds,
        forest.steps + init + myn + casts + walk + 2 * scanned,
        "{label}: total"
    );
    assert_eq!(metrics.rounds, result.rounds, "{label}");
    assert_eq!(metrics.settlements, order, "{label}");
    assert_eq!(
        metrics.peak_logical_memory_words,
        14.max(MEMORY_WORDS_PER_AGENT) * order,
        "{label}: max(14, 17)·n"
    );

    // The bound with r*'s degree, and the default limit with the least one.
    let degree = g.degree(root).unwrap();
    let bound = round_bound(g, l, forest.steps, degree);
    assert_eq!(
        bound,
        forest.steps + init + myn + casts + walk + (4 * m - 2 * u64::from(degree)),
        "{label}: the documented formula"
    );
    assert!(
        result.rounds <= bound,
        "{label}: {} > {bound}",
        result.rounds
    );
    assert!(
        forest.steps <= default_round_limit(Algorithm::GeneralDisp, n),
        "{label}: GeneralDisp above its default limit"
    );
    let prepared = PreparedRun {
        request: case.request(),
        graph: g.clone(),
        starts: starts.clone(),
    };
    let limit = mis_general_round_limit(&prepared);
    assert!(
        result.rounds <= limit,
        "{label}: {} above the default limit {limit}",
        result.rounds
    );

    // The oracle: the rooted algorithm from r*'s node.
    let (rooted, _, _) = mis::simulate(
        g,
        &vec![root; n],
        u64::MAX,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .unwrap();
    let outputs = rooted.outputs().unwrap();
    for (agent, output) in rooted.agents.iter().zip(outputs) {
        assert_eq!(
            output,
            AgentOutput::Mis {
                colour: colours[agent.node.index()]
            },
            "{label}: node {} differs from mis rooted at {}",
            agent.node.0,
            root.0
        );
    }

    if bound == 0 {
        0.0
    } else {
        #[allow(clippy::cast_precision_loss)]
        {
            result.rounds as f64 / bound as f64
        }
    }
}

#[test]
fn every_run_of_the_corpus_gives_a_mis_within_the_bound() {
    let cases = corpus();
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    let worst = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut worst = (0.0f64, String::new());
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(case) = cases.get(index) else {
                            return worst;
                        };
                        let g = case.graph().unwrap();
                        let ratio = check(case, &g);
                        if ratio > worst.0 {
                            worst = (ratio, case.label());
                        }
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
    });
    let families: BTreeSet<String> = cases.iter().map(|c| c.family.label()).collect();
    let largest = cases.iter().map(|c| c.n).max().unwrap();
    println!(
        "{} runs, {} families, n up to {largest}; max rounds/bound = {:.6} at {}",
        cases.len(),
        families.len(),
        worst.0,
        worst.1
    );
    assert!(cases.len() > 10_000, "only {} runs", cases.len());
    assert!(families.len() >= 16, "{families:?}");
    assert_eq!(largest, 120);
}

/// Small inputs for the tests that run each case several times.
fn small_cases(max: usize) -> Vec<Case> {
    let sizes: Vec<usize> = [1, 2, 3, 4, 5, 7, 8, 9, 12, 13, 16]
        .into_iter()
        .filter(|&n| n <= max)
        .collect();
    cases_over(&families(), &sizes, |_| 1, |_| 1)
}

#[test]
fn the_runner_completes_with_the_default_limit_and_agrees() {
    let cases = small_cases(9);
    assert!(cases.len() > 1_000);
    for case in cases {
        let label = case.label();
        let done = execute_one(&BuiltinRunner, case.request()).unwrap();
        assert_eq!(done.termination, Termination::Completed, "{label}");
        let g = case.graph().unwrap();
        let (direct, metrics) = run(&g, &case.starts(), u64::MAX);
        assert_eq!(done.outputs, direct.outputs(), "{label}");
        assert_eq!(done.metrics, metrics, "{label}");
    }
}

#[test]
fn a_round_limit_below_the_need_gives_no_outputs() {
    for case in small_cases(8) {
        let label = case.label();
        let g = case.graph().unwrap();
        let starts = case.starts();
        let (full, _) = run(&g, &starts, u64::MAX);
        let (exact, _) = run(&g, &starts, full.rounds);
        assert_eq!(exact, full, "{label}: exactly enough");
        if full.rounds == 0 {
            continue;
        }
        let disp = full.stats.dispersion_rounds;
        let limits = [
            0,
            disp.saturating_sub(1),
            disp,
            (disp + 1).min(full.rounds - 1),
            full.rounds - 1,
        ];
        for limit in limits.into_iter().filter(|&l| l < full.rounds) {
            let (cut, metrics) = run(&g, &starts, limit);
            assert_eq!(
                cut.termination,
                Termination::RoundLimitReached { limit },
                "{label}: limit {limit}"
            );
            assert_eq!(cut.rounds, limit, "{label}");
            assert_eq!(metrics.rounds, limit, "{label}");
            assert_eq!(cut.outputs(), None, "{label}");
            assert!(cut.agents.iter().all(|a| a.output.is_none()), "{label}");
        }
        let mut request = case.request();
        request.round_limit = Some(full.rounds - 1);
        let cut = execute_one(&BuiltinRunner, request).unwrap();
        assert!(!cut.completed(), "{label}");
        assert_eq!(cut.outputs, None, "{label}");
    }
}

#[test]
fn a_run_is_deterministic_under_every_recorder_and_metrics() {
    for case in small_cases(9) {
        let label = case.label();
        let g = case.graph().unwrap();
        let starts = case.starts();
        let plain = run(&g, &starts, u64::MAX);
        assert_eq!(plain, run(&g, &starts, u64::MAX), "{label}: two runs");
        let (traced, metrics, recorder) = simulate(
            &g,
            &starts,
            u64::MAX,
            ComplexityMetrics::default(),
            FullTrace::new(),
        )
        .unwrap();
        assert_eq!(plain, (traced, metrics), "{label}: tracing");
        let (bare, _, _) = simulate(&g, &starts, u64::MAX, NoMetrics, NoTrace).unwrap();
        assert_eq!(plain.0, bare, "{label}: without metrics");
        let steps: Vec<u64> = recorder
            .into_trace()
            .checkpoints
            .iter()
            .map(|c| c.step)
            .collect();
        // One node gives no round: the run's start and its one decision are
        // both at step 0.
        if case.n > 1 {
            assert_eq!(steps, (0..=bare.rounds).collect::<Vec<_>>(), "{label}");
        } else {
            assert!(steps.iter().all(|&step| step == 0), "{label}: {steps:?}");
        }
    }
}

/// What one round after dispersion should look like, from decisions G7 to G9.
enum Expected {
    /// The agents away from home, each with the node it is on.
    Away(Phase, BTreeMap<usize, NodeId>),
    /// The DFS and the scans, whose order depends on the walk.
    Walk,
}

/// The initial downcast, then `l` times MYN, upcast and downcast.
fn election_schedule(g: &PortGraph, forest: &Dispersal, l: usize) -> Vec<Expected> {
    let n = g.node_count();
    let b = usize::BITS - n.leading_zeros();
    let delta = (0..n).map(|v| g.degree(node_at(v)).unwrap()).max().unwrap();
    let bit = |agent: usize, index: u32| ((agent + 1) >> index) & 1 == 1;
    let trip = |phase_out, phase_back, away: BTreeMap<usize, NodeId>, out: &mut Vec<Expected>| {
        out.push(Expected::Away(phase_out, away));
        out.push(Expected::Away(phase_back, BTreeMap::new()));
    };
    let cast = |phase: Phase, out: &mut Vec<Expected>| {
        for _ in 1..n {
            for index in 0..b {
                for value in [true, false] {
                    let away = (0..n)
                        .filter(|&a| bit(a, index) == value)
                        .filter_map(|a| forest.parent[a].map(|p| (a, forest.nodes[p])))
                        .collect();
                    trip(phase, phase, away, out);
                }
            }
        }
    };
    let mut out = Vec::new();
    cast(Phase::CastDown, &mut out);
    for _ in 0..l {
        for index in 0..b {
            for port in 0..delta {
                let away = (0..n)
                    .filter(|&a| bit(a, index))
                    .filter_map(|a| {
                        g.traverse(forest.nodes[a], PortId(port))
                            .map(|edge| (a, edge.neighbor))
                    })
                    .collect();
                trip(Phase::VisitOut, Phase::VisitBack, away, &mut out);
            }
        }
        cast(Phase::CastUp, &mut out);
        cast(Phase::CastDown, &mut out);
    }
    out
}

/// Every meeting is local: in MYN each away agent is on a neighbour of its home
/// by the block's port, in the casts on its parent's node; during the walk only
/// `r*` and the one scanner are ever away.
#[test]
#[allow(clippy::too_many_lines)]
fn each_round_after_dispersion_follows_the_schedule_and_is_local() {
    let mut scans = 0u64;
    let mut election_rounds = 0u64;
    for case in small_cases(8).into_iter().filter(|c| c.n > 1) {
        let label = case.label();
        let g = case.graph().unwrap();
        let starts = case.starts();
        let forest = dispersal(&g, &starts);
        let (result, _, recorder) =
            simulate(&g, &starts, u64::MAX, NoMetrics, FullTrace::new()).unwrap();
        let trace = recorder.into_trace();
        let mut phases = BTreeMap::new();
        for event in &trace.events {
            if let SimulationEvent::PhaseStarted { phase } = event.event {
                phases.insert(event.step, phase);
            }
        }
        let l = starts.iter().collect::<BTreeSet<_>>().len();
        let mut schedule = election_schedule(&g, &forest, l);
        let elected = schedule.len();
        election_rounds += wide(elected);
        assert_eq!(
            wide(elected),
            result.stats.init_rounds + result.stats.myn_rounds + result.stats.cast_rounds,
            "{label}"
        );
        schedule.extend(
            (0..result.stats.walk_rounds + result.stats.scan_rounds).map(|_| Expected::Walk),
        );
        let leader = result.stats.leader.unwrap().0 as usize;
        let root = forest.nodes[leader];
        let first = usize::try_from(forest.steps).unwrap() + 1;
        assert_eq!(trace.checkpoints.len(), first + schedule.len(), "{label}");
        let mut leader_at = root;
        for (checkpoint, expected) in trace.checkpoints[first..].iter().zip(&schedule) {
            let step = checkpoint.step;
            let phase = phases[&step];
            let away: BTreeMap<usize, NodeId> = (0..g.node_count())
                .filter(|&a| checkpoint.agent_nodes[a] != forest.nodes[a])
                .map(|a| (a, checkpoint.agent_nodes[a]))
                .collect();
            for (a, home) in checkpoint.home_nodes.iter().enumerate() {
                assert_eq!(*home, Some(forest.nodes[a]), "{label} step {step}");
            }
            match expected {
                Expected::Away(wanted, who) => {
                    assert_eq!(phase, *wanted, "{label} step {step}");
                    assert_eq!(&away, who, "{label} step {step}: {phase:?}");
                }
                Expected::Walk => {
                    let at = checkpoint.agent_nodes[leader];
                    match phase {
                        Phase::Movement => {
                            assert!(away.keys().all(|&a| a == leader), "{label} step {step}");
                            leader_at = at;
                        }
                        Phase::ScanOut => {
                            scans += 1;
                            assert_eq!(at, leader_at, "{label} step {step}: r* waits");
                            let others: Vec<usize> =
                                away.keys().copied().filter(|&a| a != leader).collect();
                            assert_eq!(others.len(), 1, "{label} step {step}");
                            let scanner = others[0];
                            let home = forest.nodes[scanner];
                            assert_eq!(home, at, "{label} step {step}: r* is at its home");
                            assert!(
                                g.ports(home)
                                    .any(|(_, e)| e.neighbor == checkpoint.agent_nodes[scanner]),
                                "{label} step {step}"
                            );
                        }
                        Phase::ScanBack => {
                            assert_eq!(at, leader_at, "{label} step {step}: r* waits");
                            assert!(away.keys().all(|&a| a == leader), "{label} step {step}");
                        }
                        other => panic!("{label} step {step}: {other:?} during the walk"),
                    }
                }
            }
        }
    }
    assert!(scans > 1_000 && election_rounds > 100_000);
}

#[test]
fn a_single_node_takes_no_rounds_and_is_black() {
    let g = graph(&[], 1);
    let (result, _) = run(&g, &[NodeId(0)], 0);
    assert_eq!(result.termination, Termination::Completed);
    assert_eq!(result.rounds, 0);
    assert_eq!(assert_mis(&g, &result, "one node"), vec![MisColour::Black]);
}

fn grid_request(placement: PlacementSpec, agents: usize) -> RunRequest {
    RunRequest {
        algorithm: Algorithm::MisGeneral,
        graph: GraphSpec::new(GraphFamily::Grid { columns: 4 }, 12),
        port_assignment: PortAssignment::Random,
        placement,
        agents,
        seed: 5,
        round_limit: None,
        scheduler: SchedulerModel::Synchronous,
        labels: Vec::new(),
        assumptions: ModelAssumptions::default(),
    }
}

#[test]
fn input_the_model_does_not_cover_is_refused() {
    let path = graph(&[(0, 1), (1, 2), (2, 3)], 4);
    let reject = |g: &PortGraph, starts: &[NodeId]| {
        simulate(g, starts, u64::MAX, NoMetrics, NoTrace).expect_err("refused")
    };
    assert_eq!(reject(&path, &[]), MisGeneralError::NoAgents);
    for agents in [1, 3, 5] {
        assert_eq!(
            reject(&path, &vec![NodeId(0); agents]),
            MisGeneralError::AgentCountMismatch { agents, nodes: 4 }
        );
    }
    assert_eq!(
        reject(&path, &[NodeId(0), NodeId(1), NodeId(2), NodeId(4)]),
        MisGeneralError::InvalidStart(NodeId(4))
    );
    let split = graph(&[(0, 1), (2, 3)], 4);
    let isolated = graph(&[(0, 1)], 3);
    for starts in [vec![NodeId(0); 4], (0..4).map(NodeId).collect()] {
        assert_eq!(reject(&split, &starts), MisGeneralError::Disconnected);
    }
    assert_eq!(
        reject(&isolated, &[NodeId(0); 3]),
        MisGeneralError::Disconnected
    );
    let empty = PortGraph::from_undirected_edges(0, &[]).unwrap();
    assert_eq!(reject(&empty, &[NodeId(0)]), MisGeneralError::EmptyGraph);
    assert_eq!(reject(&empty, &[]), MisGeneralError::EmptyGraph);

    // The runner passes the module's messages through unchanged.
    for agents in [1, 6, 11] {
        let outcome = execute_one(
            &BuiltinRunner,
            grid_request(PlacementSpec::Dispersed, agents),
        );
        assert_eq!(
            outcome,
            Err(RunError::Message(
                MisGeneralError::AgentCountMismatch { agents, nodes: 12 }.to_string()
            ))
        );
    }
    // More agents than nodes is stopped by the generic crowding check first.
    let crowded = execute_one(&BuiltinRunner, grid_request(PlacementSpec::Dispersed, 13));
    assert!(
        matches!(crowded, Err(RunError::InvalidConfiguration(_))),
        "{crowded:?}"
    );
    // Graphs the generators cannot make, handed to the runner directly.
    for (g, starts, error) in [
        (split, vec![NodeId(0); 4], MisGeneralError::Disconnected),
        (empty, Vec::new(), MisGeneralError::EmptyGraph),
    ] {
        let prepared = PreparedRun {
            request: grid_request(PlacementSpec::Dispersed, starts.len()),
            graph: g,
            starts,
        };
        // An empty graph with no agents is refused for having no nodes.
        assert_eq!(
            BuiltinRunner.run(&prepared),
            Err(RunError::Message(error.to_string()))
        );
    }
}

#[test]
fn preflight_refuses_every_axis_the_algorithm_does_not_support() {
    let base = grid_request(PlacementSpec::Dispersed, 12);
    assert_eq!(preflight(&prepare_run(base.clone()).unwrap()), Ok(()));
    let classic = ModelAssumptions::default;
    let mut axes = Vec::new();
    let mut with = |change: &dyn Fn(&mut ModelAssumptions)| {
        let mut model = classic();
        change(&mut model);
        axes.push(model);
    };
    with(&|m| m.dynamics = EdgeDynamics::OneIntervalConnected);
    with(&|m| m.dynamics = EdgeDynamics::Periodic { period: 3 });
    with(&|m| m.direction = EdgeDirection::Directed);
    with(&|m| m.faults = FaultModel::Crash { count: 1 });
    with(&|m| m.faults = FaultModel::WeakByzantine { count: 1 });
    with(&|m| m.faults = FaultModel::StrongByzantine { count: 1 });
    with(&|m| m.communication = CommunicationModel::None);
    with(&|m| m.communication = CommunicationModel::HHop(2));
    with(&|m| m.communication = CommunicationModel::Global);
    with(&|m| m.node_memory = NodeMemoryModel::Whiteboard { max_bits: 8 });
    with(&|m| m.agent_ids = ccm_core::AgentIdModel::Anonymous);
    with(&|m| m.agent_ids = ccm_core::AgentIdModel::Homonymous);
    with(&|m| m.node_ids = ccm_core::NodeIdModel::Labelled);
    with(&|m| m.allow_crowded = true);
    for model in axes {
        // The graph is prepared under the classic model, so that the refusal
        // is preflight's own and not a generator's.
        let mut prepared = prepare_run(base.clone()).unwrap();
        prepared.request.assumptions = model;
        assert!(preflight(&prepared).is_err(), "{model:?}");
    }
    for scheduler in [
        SchedulerModel::Asynchronous,
        SchedulerModel::Interleaved,
        SchedulerModel::Starved {
            agent: 0,
            period: 3,
        },
    ] {
        let mut prepared = prepare_run(base.clone()).unwrap();
        prepared.request.scheduler = scheduler;
        assert!(preflight(&prepared).is_err(), "{scheduler:?}");
    }
}

#[test]
fn memory_follows_the_bit_table_in_the_write_up() {
    // docs/mis-general.md: seven rows of w(n) (ID, n, l, label, phase, step,
    // count), three of w(Δ) (Δ, parent, child), stage 3, colour 2, four single
    // bits, and w(max(2Δ, 4b) − 1) for the round in the step. `n = 0` never
    // reaches `simulate`, but the public function must not underflow.
    let table = [
        // (n, Δ, bits)
        (0, 0, 7 + 3 + 9 + 1),
        (1, 0, 7 + 3 + 9 + 2),
        (7, 6, 7 * 3 + 3 * 3 + 9 + 4),
        (8, 7, 7 * 4 + 3 * 3 + 9 + 4),
        (12, 5, 7 * 4 + 3 * 3 + 9 + 4),
        (16, 4, 7 * 5 + 3 * 3 + 9 + 5),
        (64, 63, 7 * 7 + 3 * 6 + 9 + 7),
        (120, 119, 7 * 7 + 3 * 7 + 9 + 8),
    ];
    for (n, delta, bits) in table {
        assert_eq!(memory_bits_per_agent(n, delta), bits, "n={n} Δ={delta}");
    }
    assert_eq!(MEMORY_WORDS_PER_AGENT, 17);
    let complete = generate_graph(
        &GraphSpec::new(GraphFamily::Complete, 8),
        PortAssignment::Canonical,
        1,
    )
    .unwrap();
    let (result, metrics) = run(&complete, &[NodeId(0); 8], u64::MAX);
    assert_eq!(result.stats.memory_bits_per_agent, 50);
    assert_eq!(metrics.peak_logical_memory_words, 17 * 8);
}
