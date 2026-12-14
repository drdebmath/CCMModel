//! MIS by agents (Chand, Molla and Sivasubramaniam, arXiv:2309.02200v1,
//! Section 4.1, Theorem 2) tests: the black agents stand on a maximal
//! independent set, checked from the graph's own adjacency; one agent per
//! node; the round bound; the exact round identities; refusals; the round
//! limit; determinism and tracing; memory; locality of the scan; and an
//! independent reference implementation of the Section 3.1 cyclic DFS and the
//! colouring rule, compared with the simulator on every generated graph.
//!
//! There is deliberately no hand-trace test (decision D8): it waits for the
//! problem page's example graph.
//!
//! # The round bound (decision D7)
//!
//! The group's DFS walk crosses each non-tree edge at most 4 times (out, bounce
//! back, and the same from the other end) and each tree edge twice, so
//! `W <= 4(m - n + 1) + 2(n - 1) = 4m - 2n + 2`. The paper's Lemma 1 prints
//! `4m + 2n - 2`, which does not add its own two terms. Colouring adds, for
//! each of the `n - 1` settlers other than the root's that scans, `2 * delta(v)`
//! rounds (out and back through every port). Those degrees sum to at most
//! `2m - delta(root)`, so scanning adds at most `4m - 2 delta(root)`, and
//! `rounds <= 8m - 2n + 2 - 2 delta(root)`.

mod common;

use ccm_algorithms::mis::{
    memory_bits_per_agent, round_bound, simulate, MisError, MisResult, MEMORY_WORDS_PER_AGENT,
};
use ccm_core::{
    AgentOutput, AgentStatus, Algorithm, CommunicationModel, ComplexityMetrics, EdgeDirection,
    EdgeDynamics, FaultModel, MisColour, ModelAssumptions, NodeId, NodeMemoryModel, PortAssignment,
    PortGraph, PortId, SchedulerModel, Termination,
};
use ccm_experiments::{
    execute_one, generate_graph, preflight, prepare_run, BuiltinRunner, GraphFamily, GraphSpec,
    PlacementSpec, RunError, RunRequest,
};
use ccm_trace::{FullTrace, NoTrace, Phase, SimulationEvent, Trace};
use common::{graph, rooted};

fn node_at(index: usize) -> NodeId {
    NodeId(u32::try_from(index).unwrap())
}

fn run_from(g: &PortGraph, root: usize, limit: u64) -> MisResult {
    let starts = vec![node_at(root); g.node_count()];
    simulate(g, &starts, limit, ComplexityMetrics::default(), NoTrace)
        .unwrap()
        .0
}

fn traced(g: &PortGraph, root: usize) -> (MisResult, ComplexityMetrics, Trace) {
    let starts = vec![node_at(root); g.node_count()];
    let (result, metrics, recorder) = simulate(
        g,
        &starts,
        u64::MAX,
        ComplexityMetrics::default(),
        FullTrace::new(),
    )
    .unwrap();
    (result, metrics, recorder.into_trace())
}

fn max_degree(g: &PortGraph) -> u16 {
    (0..g.node_count())
        .map(|node| g.degree(node_at(node)).unwrap())
        .max()
        .unwrap_or(0)
}

/// The colour on each node, from the agents' outputs and positions only.
fn colour_map(result: &MisResult) -> Vec<Option<MisColour>> {
    let outputs = result.outputs().expect("a completed run has outputs");
    let mut at = vec![None; result.agents.len()];
    for (agent, output) in result.agents.iter().zip(outputs) {
        let AgentOutput::Mis { colour } = output else {
            panic!("MIS outputs a colour");
        };
        assert!(
            at[agent.node.index()].replace(colour).is_none(),
            "two agents on node {}",
            agent.node.0
        );
    }
    at
}

/// Theorem 2, checked from the graph: independence, maximality, one agent on
/// every node, every agent settled at home with a decided colour, the root agent
/// (smallest ID) black.
fn assert_mis(g: &PortGraph, root: usize, result: &MisResult, case: &str) {
    assert_eq!(result.termination, Termination::Completed, "{case}");
    let n = g.node_count();
    assert_eq!(result.agents.len(), n, "{case}");
    for (index, agent) in result.agents.iter().enumerate() {
        assert!(agent.memory.settled, "{case}: agent {index} unsettled");
        assert_eq!(agent.home, Some(agent.node), "{case}: agent {index}");
        assert!(agent.output.is_some(), "{case}: agent {index}");
    }
    let at = colour_map(result);
    // Colour map has exactly one decided colour per node.
    let colours: Vec<MisColour> = at
        .iter()
        .enumerate()
        .map(|(node, colour)| colour.unwrap_or_else(|| panic!("{case}: node {node} is empty")))
        .collect();
    assert_eq!(
        colours[root],
        MisColour::Black,
        "{case}: the root agent is black"
    );
    assert_eq!(result.agents[0].node, node_at(root), "{case}");
    assert_eq!(
        result.agents[0].output,
        Some(AgentOutput::Mis {
            colour: MisColour::Black
        }),
        "{case}"
    );
    assert!(colours.contains(&MisColour::Black), "{case}: empty set");
    for node in 0..n {
        let neighbours: Vec<MisColour> = g
            .ports(node_at(node))
            .map(|(_, edge)| colours[edge.neighbor.index()])
            .collect();
        match colours[node] {
            MisColour::Black => assert!(
                !neighbours.contains(&MisColour::Black),
                "{case}: black node {node} has a black neighbour"
            ),
            MisColour::Grey => assert!(
                neighbours.contains(&MisColour::Black),
                "{case}: grey node {node} has no black neighbour"
            ),
        }
    }
}

/// The identities and bounds that hold on every completed run.
fn assert_counts(g: &PortGraph, root: usize, result: &MisResult, case: &str) {
    let n = u64::try_from(g.node_count()).unwrap();
    let m = u64::try_from(g.edge_count()).unwrap();
    let s = result.stats;
    assert_eq!(result.rounds, s.group_move_rounds + s.scan_rounds, "{case}");
    assert_eq!(s.scan_rounds, 2 * s.scanned_degree_sum, "{case}");
    assert!(s.group_move_rounds <= 4 * m + 2 - 2 * n, "{case}: walk");
    let bound = round_bound(g, node_at(root));
    assert_eq!(
        bound,
        8 * m + 2 - 2 * n - 2 * u64::from(g.degree(node_at(root)).unwrap()),
        "{case}"
    );
    assert!(
        result.rounds <= bound,
        "{case}: {} > {bound}",
        result.rounds
    );
}

// ---- The independent reference: Section 3.1 cyclic DFS + the colouring rule.

/// What the reference computes: each node's colour (true = black) and the
/// rounds, from the paper's text and decisions D1 to D6 alone.
struct Reference {
    black: Vec<bool>,
    rounds: u64,
}

fn reference(g: &PortGraph, root: usize) -> Reference {
    let n = g.node_count();
    let mut settled = vec![false; n];
    let mut black = vec![false; n];
    let mut parent: Vec<Option<u16>> = vec![None; n];
    let mut child = vec![0u16; n];
    let mut rounds = 0u64;
    settled[root] = true;
    black[root] = true;
    let mut left = n - 1;
    if left == 0 {
        return Reference { black, rounds };
    }
    let mut at = root;
    let mut exit = 0u16;
    // 0 forward, 1 backtrack, 2 bounce (backtrack right after a forward arrival).
    let mut mode = 0u8;
    loop {
        let came_from_black = black[at];
        let edge = g.traverse(node_at(at), PortId(exit)).unwrap();
        let (w, entry) = (edge.neighbor.index(), edge.remote_port.0);
        rounds += 1;
        let deg = g.degree(node_at(w)).unwrap();
        if settled[w] {
            if mode == 0 {
                // Bounce through the entry port.
                at = w;
                exit = entry;
                mode = 2;
                continue;
            }
            let last = child[w];
            assert!(
                !(parent[w].is_none() && last + 1 >= deg),
                "reference: the root ran out of ports"
            );
            let next = (last + 1) % deg;
            child[w] = next;
            mode = u8::from(Some(next) == parent[w]);
            exit = next;
            at = w;
        } else {
            assert_eq!(mode, 0, "reference: backtrack onto an empty node");
            settled[w] = true;
            parent[w] = Some(entry);
            if came_from_black {
                black[w] = false;
            } else {
                rounds += 2 * u64::from(deg);
                black[w] = !g
                    .ports(node_at(w))
                    .any(|(_, e)| settled[e.neighbor.index()] && black[e.neighbor.index()]);
            }
            left -= 1;
            if left == 0 {
                return Reference { black, rounds };
            }
            let next = (entry + 1) % deg;
            child[w] = next;
            mode = u8::from(next == entry);
            exit = next;
            at = w;
        }
    }
}

// ---- The graphs.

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

/// `(case, graph, root)` over families, sizes, port assignments, seeds, roots.
/// Sizes a family refuses (hypercube not a power of two, and so on) are skipped.
fn cases() -> Vec<(String, PortGraph, usize)> {
    let assignments = [
        PortAssignment::Canonical,
        PortAssignment::Random,
        PortAssignment::Adversarial,
    ];
    let sizes = [
        2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 16, 21, 31, 32, 40, 64, 121, 200,
    ];
    let mut out = Vec::new();
    for family in families() {
        for &nodes in &sizes {
            let seeds: u64 = match nodes {
                0..=16 => 30,
                17..=64 => 8,
                _ => 2,
            };
            for assignment in assignments {
                // The canonical and adversarial ports depend on the seed only
                // through the graph itself, so a few seeds are enough.
                let seeds = if assignment == PortAssignment::Random {
                    seeds
                } else {
                    seeds.min(3)
                };
                for seed in 1..=seeds {
                    let Ok(g) =
                        generate_graph(&GraphSpec::new(family.clone(), nodes), assignment, seed)
                    else {
                        break;
                    };
                    let mut roots = vec![0, nodes / 2, nodes - 1];
                    roots.dedup();
                    // Every root on the smallest graphs.
                    if nodes <= 5 {
                        roots = (0..nodes).collect();
                    }
                    for root in roots {
                        out.push((
                            format!(
                                "{} n={nodes} {assignment:?} seed {seed} root {root}",
                                family.label()
                            ),
                            g.clone(),
                            root,
                        ));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn black_agents_are_a_maximal_independent_set_within_the_bound() {
    let all = cases();
    assert!(all.len() > 5_000, "only {} runs generated", all.len());
    let mut worst = 0.0f64;
    let mut worst_case = String::new();
    let mut families_seen = std::collections::BTreeSet::new();
    for (case, g, root) in &all {
        let bound = round_bound(g, node_at(*root));
        // The limit is the bound itself: the run must finish within it.
        let result = run_from(g, *root, bound);
        assert_mis(g, *root, &result, case);
        assert_counts(g, *root, &result, case);
        families_seen.insert(case.split(' ').next().unwrap().to_owned());
        if bound > 0 {
            #[allow(clippy::cast_precision_loss)]
            let ratio = result.rounds as f64 / bound as f64;
            if ratio > worst {
                worst = ratio;
                worst_case = case.clone();
            }
        }
    }
    println!(
        "{} runs; max rounds/bound = {worst:.4} at {worst_case}",
        all.len()
    );
    assert!(families_seen.len() >= 16, "{families_seen:?}");
    assert!(worst <= 1.0);
}

#[test]
fn the_simulator_agrees_with_an_independent_cyclic_dfs_and_colouring() {
    let mut runs = 0;
    for (case, g, root) in cases() {
        let expected = reference(&g, root);
        let result = run_from(&g, root, u64::MAX);
        assert_eq!(result.rounds, expected.rounds, "{case}: rounds");
        let at = colour_map(&result);
        for (node, black) in expected.black.iter().enumerate() {
            assert_eq!(
                at[node] == Some(MisColour::Black),
                *black,
                "{case}: colour of node {node}"
            );
        }
        runs += 1;
    }
    assert!(runs > 5_000);
}

#[test]
fn a_single_node_takes_no_rounds_and_is_black() {
    let g = graph(&[], 1);
    let result = run_from(&g, 0, 0);
    assert_eq!(result.termination, Termination::Completed);
    assert_eq!(result.rounds, 0);
    assert_eq!(result.agents.len(), 1);
    assert_eq!(
        result.outputs(),
        Some(vec![AgentOutput::Mis {
            colour: MisColour::Black
        }])
    );
    assert_mis(&g, 0, &result, "one node");
    assert_eq!(reference(&g, 0).rounds, 0);
}

#[test]
fn two_nodes_give_one_black_and_one_grey() {
    // The root is black; the other is grey at once (black parent): one round.
    let g = graph(&[(0, 1)], 2);
    for root in [0, 1] {
        let result = run_from(&g, root, 10);
        assert_mis(&g, root, &result, "an edge");
        assert_eq!(result.rounds, 1);
        assert_eq!(result.stats.scan_rounds, 0);
    }
}

#[test]
fn input_the_model_does_not_cover_is_refused() {
    let path = graph(&[(0, 1), (1, 2), (2, 3)], 4);
    let reject = |g: &PortGraph, starts: &[NodeId]| {
        simulate(g, starts, u64::MAX, ComplexityMetrics::default(), NoTrace).unwrap_err()
    };
    assert_eq!(reject(&path, &[]), MisError::NoAgents);
    // k < n and k > n.
    assert_eq!(
        reject(&path, &rooted(3)),
        MisError::AgentCountMismatch {
            agents: 3,
            nodes: 4
        }
    );
    assert_eq!(
        reject(&path, &rooted(5)),
        MisError::AgentCountMismatch {
            agents: 5,
            nodes: 4
        }
    );
    assert_eq!(
        reject(&path, &rooted(1)),
        MisError::AgentCountMismatch {
            agents: 1,
            nodes: 4
        }
    );
    // A scattered placement.
    assert_eq!(
        reject(&path, &[NodeId(0), NodeId(1), NodeId(2), NodeId(3)]),
        MisError::NonRootedStart
    );
    assert_eq!(
        reject(&path, &[NodeId(0), NodeId(0), NodeId(0), NodeId(1)]),
        MisError::NonRootedStart
    );
    // A start outside the graph.
    assert_eq!(
        reject(&path, &[NodeId(7); 4]),
        MisError::InvalidStart(NodeId(7))
    );
    // A disconnected graph (explicit edge list).
    let split = graph(&[(0, 1), (2, 3)], 4);
    assert_eq!(reject(&split, &rooted(4)), MisError::Disconnected);
    let isolated = graph(&[(0, 1)], 3);
    assert_eq!(reject(&isolated, &rooted(3)), MisError::Disconnected);
    // No nodes.
    let empty = PortGraph::from_undirected_edges(0, &[]).unwrap();
    assert_eq!(reject(&empty, &[NodeId(0)]), MisError::EmptyGraph);
    assert!(MisError::AgentCountMismatch {
        agents: 3,
        nodes: 4
    }
    .to_string()
    .contains("one agent per node"));
}

#[test]
fn a_round_limit_below_the_need_gives_no_outputs() {
    for (case, g, root) in cases().into_iter().filter(|(_, g, _)| g.node_count() <= 13) {
        let full = run_from(&g, root, u64::MAX);
        let needed = full.rounds;
        // Exactly enough completes.
        let exact = run_from(&g, root, needed);
        assert_eq!(exact.termination, Termination::Completed, "{case}");
        assert_eq!(exact.rounds, needed, "{case}");
        // One short, and zero, do not.
        for limit in [needed - 1, needed / 2, 0] {
            let cut = run_from(&g, root, limit);
            assert_eq!(
                cut.termination,
                Termination::RoundLimitReached { limit },
                "{case}: limit {limit}"
            );
            assert_eq!(cut.rounds, limit, "{case}");
            assert!(cut.outputs().is_none(), "{case}");
        }
    }
}

#[test]
fn a_run_is_deterministic_and_tracing_changes_nothing() {
    for (case, g, root) in cases().into_iter().filter(|(_, g, _)| g.node_count() <= 21) {
        let a = run_from(&g, root, u64::MAX);
        let b = run_from(&g, root, u64::MAX);
        assert_eq!(a, b, "{case}: two runs differ");
        let (c, metrics, trace) = traced(&g, root);
        assert_eq!(a, c, "{case}: tracing changed the result");
        let plain = simulate(
            &g,
            &vec![node_at(root); g.node_count()],
            u64::MAX,
            ComplexityMetrics::default(),
            NoTrace,
        )
        .unwrap()
        .1;
        assert_eq!(plain, metrics, "{case}: tracing changed the metrics");
        // The trace is as long as the run: one checkpoint at the start and
        // one after every round.
        assert_eq!(
            trace.checkpoints.last().map(|c| c.step),
            Some(a.rounds),
            "{case}"
        );
    }
}

#[test]
fn the_counters_follow_the_documented_mapping() {
    for (case, g, root) in cases().into_iter().filter(|(_, g, _)| g.node_count() <= 32) {
        let (result, metrics, _) = simulate(
            &g,
            &vec![node_at(root); g.node_count()],
            u64::MAX,
            ComplexityMetrics::default(),
            NoTrace,
        )
        .unwrap();
        let s = result.stats;
        let n = u64::try_from(g.node_count()).unwrap();
        assert_eq!(metrics.rounds, result.rounds, "{case}");
        assert_eq!(metrics.movement_rounds, s.group_move_rounds, "{case}");
        assert_eq!(metrics.probe_rounds, s.scan_rounds, "{case}");
        assert_eq!(metrics.port_probes, s.scanned_degree_sum, "{case}");
        assert_eq!(metrics.settlements, n, "{case}");
        assert_eq!(metrics.backtracks, s.backtracks + s.bounces, "{case}");
        assert_eq!(
            s.group_move_rounds,
            s.forward_moves + s.backtracks + s.bounces,
            "{case}"
        );
        assert_eq!(s.scans + s.parent_black_shortcuts, n - 1, "{case}");
        assert_eq!(
            metrics.peak_logical_memory_words,
            MEMORY_WORDS_PER_AGENT * n,
            "{case}"
        );
        assert_eq!(
            s.memory_bits_per_agent,
            memory_bits_per_agent(g.node_count(), max_degree(&g)),
            "{case}"
        );
        assert_eq!(s.max_degree, max_degree(&g), "{case}");
    }
}

#[test]
fn memory_follows_the_bit_table_in_the_write_up() {
    // Table: ID width(n); settled 1; state 1; parent width(Δ); child width(Δ);
    // colour 2; colour bit 1; scan cursor width(Δ) + 1; widths are >= 1.
    // n = 12 (4 bits), Δ = 5 (3 bits): 4+1+1+3+3+2+1+3+1.
    assert_eq!(memory_bits_per_agent(12, 5), 19);
    // n = 1, Δ = 0: every width is one bit: 1+1+1+1+1+2+1+1+1.
    assert_eq!(memory_bits_per_agent(1, 0), 10);
    // n = 2, Δ = 1: width(2) = 2, width(1) = 1: 2+1+1+1+1+2+1+1+1.
    assert_eq!(memory_bits_per_agent(2, 1), 11);
    // n = 200 (8 bits), Δ = 199 (8 bits): 8+1+1+8+8+2+1+8+1.
    assert_eq!(memory_bits_per_agent(200, 199), 38);
    // n = 16 (5 bits), Δ = 4 (3 bits): 5+1+1+3+3+2+1+3+1.
    assert_eq!(memory_bits_per_agent(16, 4), 20);
    // O(log n): never more than 9 (width(n) + 1) bits, since Δ < n.
    for n in 2..=300usize {
        let bits = memory_bits_per_agent(n, u16::try_from(n - 1).unwrap());
        let width = u64::from(usize::BITS - n.leading_zeros());
        assert!(bits <= 9 * (width + 1), "{n}");
    }
}

#[test]
fn the_round_bound_formula_matches_its_derivation() {
    // K5: m = 10, n = 5, δ(root) = 4: 80 - 10 + 2 - 8.
    let k5 = generate_graph(
        &GraphSpec::new(GraphFamily::Complete, 5),
        PortAssignment::Canonical,
        1,
    )
    .unwrap();
    assert_eq!(round_bound(&k5, NodeId(0)), 64);
    // Star on 6 nodes: m = 5, n = 6.
    let star = generate_graph(
        &GraphSpec::new(GraphFamily::Star, 6),
        PortAssignment::Canonical,
        1,
    )
    .unwrap();
    let hub = (0..6)
        .find(|&i| star.degree(node_at(i)) == Some(5))
        .unwrap();
    assert_eq!(round_bound(&star, node_at(hub)), 40 - 12 + 2 - 10);
    let leaf = (0..6).find(|&i| i != hub).unwrap();
    assert_eq!(round_bound(&star, node_at(leaf)), 40 - 12 + 2 - 2);
}

/// The scan is local: when the scanner arrives it stands on a node whose settled
/// agent, if any, is at home; while it is away it is the only agent away from
/// home; the walking group stands still on the scanned node throughout.
#[test]
fn a_scan_meets_only_settlers_at_home_and_only_the_scanner_is_away() {
    let mut scan_outs = 0u64;
    let mut scan_backs = 0u64;
    for (case, g, root) in cases().into_iter().filter(|(_, g, _)| g.node_count() <= 16) {
        let (result, _, trace) = traced(&g, root);
        let phases: Vec<Phase> = trace
            .events
            .iter()
            .filter_map(|event| match event.event {
                SimulationEvent::PhaseStarted { phase } => Some(phase),
                _ => None,
            })
            .collect();
        assert_eq!(phases.len(), trace.checkpoints.len(), "{case}");
        let mut previous_walkers: Option<NodeId> = None;
        let mut out_count = 0u64;
        for (index, (phase, checkpoint)) in phases.iter().zip(&trace.checkpoints).enumerate() {
            assert_eq!(checkpoint.step, trace.checkpoints[index].step, "{case}");
            let away: Vec<usize> = (0..checkpoint.agent_nodes.len())
                .filter(|&a| {
                    checkpoint.home_nodes[a].is_some()
                        && checkpoint.home_nodes[a] != Some(checkpoint.agent_nodes[a])
                })
                .collect();
            let walkers: Vec<usize> = (0..checkpoint.agent_nodes.len())
                .filter(|&a| checkpoint.home_nodes[a].is_none())
                .collect();
            let walker_nodes: std::collections::BTreeSet<NodeId> =
                walkers.iter().map(|&a| checkpoint.agent_nodes[a]).collect();
            assert!(walker_nodes.len() <= 1, "{case}: the group is split");
            match phase {
                Phase::ScanOut => {
                    scan_outs += 1;
                    out_count += 1;
                    assert_eq!(away.len(), 1, "{case}: only the scanner is away");
                    let scanner = away[0];
                    assert_eq!(
                        checkpoint.agent_statuses[scanner],
                        AgentStatus::SettledScout,
                        "{case}"
                    );
                    let at = checkpoint.agent_nodes[scanner];
                    // Arrived on a neighbour of its home, through a real port.
                    let home = checkpoint.home_nodes[scanner].unwrap();
                    assert!(
                        g.ports(home).any(|(_, e)| e.neighbor == at),
                        "{case}: not adjacent"
                    );
                    // The settled agent there, if any, is at home.
                    if let Some(host) = checkpoint.settled_agents[at.index()] {
                        let h = host.index();
                        assert_eq!(checkpoint.agent_nodes[h], at, "{case}");
                        assert_eq!(checkpoint.home_nodes[h], Some(at), "{case}");
                        assert_eq!(checkpoint.agent_statuses[h], AgentStatus::Settled, "{case}");
                    }
                    // The group waits where it was.
                    assert_eq!(
                        walker_nodes.iter().next().copied(),
                        previous_walkers.or_else(|| walker_nodes.iter().next().copied()),
                        "{case}: the group moved during a scan"
                    );
                    // The scanner's own home is empty while it is away.
                    assert_eq!(checkpoint.settled_agents[home.index()], None, "{case}");
                }
                Phase::ScanBack => {
                    scan_backs += 1;
                    assert!(away.is_empty(), "{case}: nobody is away after a scan round");
                }
                _ => {
                    assert!(away.is_empty(), "{case}: an agent away outside a scan");
                }
            }
            if matches!(phase, Phase::ScanOut | Phase::ScanBack) {
                // walkers stay on the scanned node
            } else {
                previous_walkers = walker_nodes.iter().next().copied();
            }
            if matches!(phase, Phase::ScanBack) {
                assert!(out_count > 0, "{case}");
            }
        }
        let _ = result;
    }
    assert!(scan_outs > 1_000 && scan_outs == scan_backs);
}

#[test]
fn each_scan_visits_every_port_of_the_scanned_node_in_order() {
    // In the trace a scan is 2·δ(v) AgentMoved events, out through ports
    // 0, 1, ..., δ-1 in turn, each followed by the way back.
    for (case, g, root) in cases().into_iter().filter(|(_, g, _)| g.node_count() <= 10) {
        let (result, _, trace) = traced(&g, root);
        let outs: Vec<u16> = trace
            .events
            .iter()
            .filter_map(|e| match e.event {
                SimulationEvent::AgentMoved {
                    out_port,
                    in_port: Some(_),
                    ..
                } => Some(out_port.0),
                _ => None,
            })
            .collect();
        // Out and back both appear as AgentMoved: 2 per port visit.
        assert_eq!(
            u64::try_from(outs.len()).unwrap(),
            result.stats.scan_rounds,
            "{case}"
        );
        // Every even-indexed move is an out move; within a scan the out ports
        // ascend from 0 (a new scan restarts at 0).
        let mut expected = 0u16;
        for out in outs.iter().step_by(2) {
            if *out == 0 {
                expected = 0;
            }
            assert_eq!(*out, expected, "{case}");
            expected += 1;
        }
    }
}

fn request(placement: PlacementSpec, agents: usize) -> RunRequest {
    RunRequest {
        algorithm: Algorithm::Mis,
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
fn the_runner_carries_the_colours_and_refuses_what_the_module_refuses() {
    for node in [0u32, 5, 11] {
        let done = execute_one(
            &BuiltinRunner,
            request(PlacementSpec::SingleNode { node: NodeId(node) }, 12),
        )
        .unwrap();
        assert!(done.completed());
        let prepared = prepare_run(request(
            PlacementSpec::SingleNode { node: NodeId(node) },
            12,
        ))
        .unwrap();
        let direct = run_from(&prepared.graph, node as usize, u64::MAX);
        assert_eq!(done.outputs, direct.outputs());
        assert_eq!(done.metrics.rounds, direct.rounds);
        // With no limit set the limit is the bound, and the run fits.
        assert!(done.metrics.rounds <= round_bound(&prepared.graph, NodeId(node)));
        assert_mis(&prepared.graph, node as usize, &direct, "runner");
    }

    // Explicit round limit too small: not completed, no outputs.
    let mut small = request(PlacementSpec::SingleNode { node: NodeId(0) }, 12);
    small.round_limit = Some(2);
    let cut = execute_one(&BuiltinRunner, small).unwrap();
    assert!(!cut.completed());
    assert_eq!(cut.outputs, None);

    // Scattered placements.
    for placement in [
        PlacementSpec::Dispersed,
        PlacementSpec::Clustered {
            centers: vec![NodeId(0), NodeId(11)],
        },
    ] {
        assert_eq!(
            execute_one(&BuiltinRunner, request(placement, 12)),
            Err(RunError::Message(MisError::NonRootedStart.to_string()))
        );
    }
    // k < n: the module's own refusal, passed through unchanged.
    for agents in [1, 6, 11] {
        let outcome = execute_one(
            &BuiltinRunner,
            request(PlacementSpec::SingleNode { node: NodeId(0) }, agents),
        );
        assert_eq!(
            outcome,
            Err(RunError::Message(
                MisError::AgentCountMismatch { agents, nodes: 12 }.to_string()
            )),
            "{agents} agents"
        );
    }
    // k > n: the runner's generic crowding check refuses it first, since the
    // `count: any` axis is off (and MIS is refused under it anyway).
    let outcome = execute_one(
        &BuiltinRunner,
        request(PlacementSpec::SingleNode { node: NodeId(0) }, 13),
    );
    assert!(outcome.is_err(), "{outcome:?}");
}

#[test]
#[allow(clippy::too_many_lines)]
fn preflight_refuses_every_axis_the_algorithm_does_not_support() {
    let at_root = || request(PlacementSpec::SingleNode { node: NodeId(0) }, 12);
    let prepared = prepare_run(at_root()).unwrap();
    assert_eq!(preflight(&prepared), Ok(()));

    let default = ModelAssumptions::default();
    let axes: Vec<(&str, ModelAssumptions)> = vec![
        (
            "dynamics",
            ModelAssumptions {
                dynamics: EdgeDynamics::OneIntervalConnected,
                ..default
            },
        ),
        (
            "dynamics",
            ModelAssumptions {
                dynamics: EdgeDynamics::Periodic { period: 3 },
                ..default
            },
        ),
        (
            "direction",
            ModelAssumptions {
                direction: EdgeDirection::Directed,
                ..default
            },
        ),
        (
            "faults",
            ModelAssumptions {
                faults: FaultModel::Crash { count: 1 },
                ..default
            },
        ),
        (
            "faults",
            ModelAssumptions {
                faults: FaultModel::WeakByzantine { count: 1 },
                ..default
            },
        ),
        (
            "faults",
            ModelAssumptions {
                faults: FaultModel::StrongByzantine { count: 1 },
                ..default
            },
        ),
        (
            "communication",
            ModelAssumptions {
                communication: CommunicationModel::None,
                ..default
            },
        ),
        (
            "communication",
            ModelAssumptions {
                communication: CommunicationModel::HHop(2),
                ..default
            },
        ),
        (
            "communication",
            ModelAssumptions {
                communication: CommunicationModel::Global,
                ..default
            },
        ),
        (
            "node-memory",
            ModelAssumptions {
                node_memory: NodeMemoryModel::Whiteboard { max_bits: 8 },
                ..default
            },
        ),
        (
            "ids",
            ModelAssumptions {
                agent_ids: ccm_core::AgentIdModel::Anonymous,
                ..default
            },
        ),
        (
            "ids",
            ModelAssumptions {
                agent_ids: ccm_core::AgentIdModel::Homonymous,
                ..default
            },
        ),
        (
            "node-ids",
            ModelAssumptions {
                node_ids: ccm_core::NodeIdModel::Labelled,
                ..default
            },
        ),
        (
            "count",
            ModelAssumptions {
                allow_crowded: true,
                ..default
            },
        ),
    ];
    for (axis, model) in axes {
        let mut r = at_root();
        r.assumptions = model;
        let outcome = prepare_run(r).and_then(|p| preflight(&p));
        match outcome {
            Err(RunError::Message(text)) => {
                assert!(
                    text.contains("classic model") && text.contains(axis),
                    "{axis}: {text}"
                );
            }
            // A directed graph may be refused already while it is built.
            Err(_) if axis == "direction" => {}
            other => panic!("{axis}: expected a refusal, got {other:?}"),
        }
    }
    for scheduler in [
        SchedulerModel::Asynchronous,
        SchedulerModel::Interleaved,
        SchedulerModel::Starved {
            agent: 0,
            period: 2,
        },
    ] {
        let mut r = at_root();
        r.scheduler = scheduler;
        let prepared = prepare_run(r).unwrap();
        assert!(
            matches!(preflight(&prepared), Err(RunError::Message(text)) if text.contains("synchronous")),
            "{scheduler:?}"
        );
    }
    // The placement refusals also come out of preflight.
    for (placement, agents) in [
        (PlacementSpec::Dispersed, 12),
        (PlacementSpec::SingleNode { node: NodeId(0) }, 7),
    ] {
        let prepared = prepare_run(request(placement, agents)).unwrap();
        assert!(matches!(preflight(&prepared), Err(RunError::Message(_))));
    }
}
