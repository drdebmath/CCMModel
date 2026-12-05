//! BFS tree by agents tests: the problem page's example traced round by round
//! as in `docs/bfs-tree.md`, both cases of the tie rule, the task's properties
//! (depths are shortest-path distances, parents reach the root, parent and
//! child records agree, the round count), that a visit which gives a depth
//! always finds the agent at home, leader election then BFS in one run, and
//! rejected input.

mod common;

use ccm_algorithms::bfs_tree::{
    memory_bits_per_agent, schedule_rounds, simulate, BfsError, BfsResult, RootChoice,
    MEMORY_WORDS_PER_AGENT,
};
use ccm_algorithms::leader_election;
use ccm_core::{
    AgentId, AgentOutput, AgentStatus, Algorithm, ComplexityMetrics, NodeId, PortAssignment,
    PortEdge, PortGraph, PortId, SchedulerModel, Termination,
};
use ccm_experiments::{
    bfs_tree_round_limit, execute_one, generate_graph, place_agents, prepare_run, BuiltinRunner,
    GraphFamily, GraphSpec, PlacementSpec, RunError, RunRequest,
};
use ccm_trace::{FullTrace, NoTrace, Phase, SimulationEvent, Trace};
use common::graph;
use std::collections::BTreeSet;

fn run(g: &PortGraph, starts: &[NodeId], root: RootChoice) -> (BfsResult, ComplexityMetrics) {
    let (result, metrics, _) = simulate(
        g,
        starts,
        root,
        u64::MAX,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .unwrap();
    (result, metrics)
}

fn traced(g: &PortGraph, starts: &[NodeId]) -> (BfsResult, ComplexityMetrics, Trace) {
    let (result, metrics, recorder) = simulate(
        g,
        starts,
        RootChoice::Known,
        u64::MAX,
        ComplexityMetrics::default(),
        FullTrace::new(),
    )
    .unwrap();
    (result, metrics, recorder.into_trace())
}

/// The problem page's graph: A–E are nodes 0–4, edges A–B, A–C, B–C, B–D,
/// C–E and D–E, canonical ports.
fn page_graph() -> PortGraph {
    graph(&[(0, 1), (0, 2), (1, 2), (1, 3), (2, 4), (3, 4)], 5)
}

/// The animation's agents: ID 1 at A, 2 at C, 3 at E, 4 at B, 5 at D, in
/// `AgentId` order (ID = `AgentId` + 1).
fn page_starts() -> Vec<NodeId> {
    [0, 2, 4, 1, 3].map(NodeId).to_vec()
}

fn max_degree(g: &PortGraph) -> u16 {
    (0..g.node_count())
        .map(|node| g.degree(node_at(node)).unwrap())
        .max()
        .unwrap_or(0)
}

fn node_at(index: usize) -> NodeId {
    NodeId(u32::try_from(index).unwrap())
}

/// Shortest-path distances from `source`, by a plain BFS.
fn distances(g: &PortGraph, source: NodeId) -> Vec<u64> {
    let mut distance = vec![u64::MAX; g.node_count()];
    distance[source.index()] = 0;
    let mut queue = std::collections::VecDeque::from([source]);
    while let Some(node) = queue.pop_front() {
        for (_, edge) in g.ports(node) {
            if distance[edge.neighbor.index()] == u64::MAX {
                distance[edge.neighbor.index()] = distance[node.index()] + 1;
                queue.push_back(edge.neighbor);
            }
        }
    }
    distance
}

fn diameter(g: &PortGraph) -> u64 {
    (0..g.node_count())
        .map(|node| distances(g, node_at(node)).into_iter().max().unwrap())
        .max()
        .unwrap()
}

/// `(agent, out port)` of every move made in round `step`.
fn moves_at(trace: &Trace, step: u64) -> Vec<(u32, u16)> {
    let mut moves: Vec<_> = trace
        .events
        .iter()
        .filter(|event| event.step == step)
        .filter_map(|event| match event.event {
            SimulationEvent::AgentMoved {
                agent, out_port, ..
            } => Some((agent.0, out_port.0)),
            _ => None,
        })
        .collect();
    moves.sort_unstable();
    moves
}

/// `(round, parent, child, parent's port, child's port)` of every adoption.
fn adoptions(trace: &Trace) -> Vec<(u64, u32, u32, u16, u16)> {
    trace
        .events
        .iter()
        .filter_map(|event| match event.event {
            SimulationEvent::TreeEdgeAdded {
                parent,
                child,
                parent_port,
                child_port,
                ..
            } => Some((
                event.step,
                parent.0,
                child.0,
                parent_port.unwrap().0,
                child_port.unwrap().0,
            )),
            _ => None,
        })
        .collect()
}

/// `(round, agent)` of every output decision, that is, every agent halting.
fn halts(trace: &Trace) -> Vec<(u64, u32)> {
    let mut halts: Vec<_> = trace
        .events
        .iter()
        .filter_map(|event| match event.event {
            SimulationEvent::OutputDecided { agent, .. } => Some((event.step, agent.0)),
            _ => None,
        })
        .collect();
    halts.sort_unstable();
    halts
}

/// The task's checks on a completed run from `starts`, root `AgentId(0)`:
/// every depth is the distance from the root's home, following parents
/// reaches the root, each child port leads to an agent whose parent port leads
/// back, there are `n − 1` child records, the outputs match the memory, and
/// the run took exactly `(ecc + 1) · 2Δ` rounds of its own.
fn assert_bfs_tree(g: &PortGraph, starts: &[NodeId], result: &BfsResult, case: &str) {
    assert_eq!(result.termination, Termination::Completed, "{case}");
    let n = g.node_count();
    let root = result.root.expect("a completed run has a root");
    assert_eq!(root, AgentId(0), "{case}: the root is the smallest ID");
    let root_home = starts[root.index()];
    let distance = distances(g, root_home);
    let agent_at: Vec<usize> = {
        let mut at = vec![usize::MAX; n];
        for (agent, home) in starts.iter().enumerate() {
            at[home.index()] = agent;
        }
        at
    };
    let mut records = 0;
    for (index, agent) in result.agents.iter().enumerate() {
        let home = starts[index];
        assert_eq!(agent.home, Some(home), "{case}: agent {index}");
        assert_eq!(agent.node, home, "{case}: agent {index} ends at home");
        let memory = agent.memory;
        assert!(memory.halted, "{case}: agent {index} halted");
        let depth = u64::from(memory.depth.expect("every agent has a depth"));
        assert_eq!(depth, distance[home.index()], "{case}: agent {index} depth");
        assert_eq!(
            agent.output,
            Some(AgentOutput::BfsTree {
                depth: memory.depth.unwrap(),
                parent: memory.parent,
                children: memory.children,
            }),
            "{case}: agent {index} output"
        );
        assert_eq!(
            usize::from(memory.children),
            agent.child_ports.len(),
            "{case}: agent {index} child count"
        );
        if index == root.index() {
            assert_eq!(memory.parent, None, "{case}: the root has no parent");
        } else {
            // The parent is one step closer to the root.
            let parent_port = memory.parent.expect("every other agent has a parent");
            let edge = g.traverse(home, parent_port).unwrap();
            assert_eq!(
                distance[edge.neighbor.index()] + 1,
                depth,
                "{case}: agent {index}'s parent is one layer up"
            );
            // And that parent recorded the way back as a child port.
            let parent = &result.agents[agent_at[edge.neighbor.index()]];
            assert!(
                parent.child_ports.contains(&edge.remote_port),
                "{case}: agent {index}'s parent records it"
            );
        }
        for &port in &agent.child_ports {
            let edge = g.traverse(home, port).unwrap();
            let child = &result.agents[agent_at[edge.neighbor.index()]];
            assert_eq!(
                child.memory.parent,
                Some(edge.remote_port),
                "{case}: agent {index}'s child points back"
            );
            records += 1;
        }
    }
    assert_eq!(records, n - 1, "{case}: n − 1 tree edges");

    let ecc = distance.iter().copied().max().unwrap();
    let delta = max_degree(g);
    assert_eq!(
        result.stats.bfs_rounds,
        schedule_rounds(ecc, delta),
        "{case}: (ecc + 1) · 2Δ rounds"
    );
    // The task's bound, with the constant written out: 2Δ (D + 1).
    assert!(
        result.stats.bfs_rounds <= 2 * u64::from(delta) * (diameter(g) + 1),
        "{case}: within 2Δ (D + 1)"
    );
}

#[test]
fn the_problem_pages_example_round_by_round() {
    let g = page_graph();
    let starts = page_starts();
    let (result, metrics, trace) = traced(&g, &starts);
    assert_bfs_tree(&g, &starts, &result, "page example");

    // Δ = 3: three phases of 6 rounds.
    assert_eq!(result.stats.max_degree, 3);
    assert_eq!(result.rounds, 18);
    assert_eq!(result.stats.phases, 3);

    // Phase 0: agent 0 (ID 1) at A visits B, then C; port 2 is idle.
    assert_eq!(moves_at(&trace, 1), vec![(0, 0)]);
    assert_eq!(moves_at(&trace, 3), vec![(0, 1)]);
    assert!(moves_at(&trace, 5).is_empty());
    assert!(moves_at(&trace, 6).is_empty());
    // Phase 1: agents 3 (ID 4, at B) and 1 (ID 2, at C) visit A, each
    // other's nodes, then D and E.
    assert_eq!(moves_at(&trace, 7), vec![(1, 0), (3, 0)]);
    assert_eq!(moves_at(&trace, 9), vec![(1, 1), (3, 1)]);
    assert_eq!(moves_at(&trace, 11), vec![(1, 2), (3, 2)]);
    // Phase 2: agents 4 (ID 5, at D) and 2 (ID 3, at E) find nothing new.
    assert_eq!(moves_at(&trace, 13), vec![(2, 0), (4, 0)]);
    assert_eq!(moves_at(&trace, 15), vec![(2, 1), (4, 1)]);
    assert!(moves_at(&trace, 17).is_empty());

    // Who adopted whom, when, through which ports.
    assert_eq!(
        adoptions(&trace),
        vec![
            (2, 0, 3, 0, 0),  // round 2: B's agent (ID 4) takes parent A
            (4, 0, 1, 1, 0),  // round 4: C's agent (ID 2) takes parent A
            (12, 1, 2, 2, 0), // round 12: E's agent (ID 3) takes parent C
            (12, 3, 4, 2, 0), // round 12: D's agent (ID 5) takes parent B
        ]
    );
    // Rounds 10 and 16 are the crossings: both nodes' agents are away.
    assert_eq!(result.stats.visits_while_away, 4);
    // Rounds 8 and 14 find agents that already have a depth.
    assert_eq!(result.stats.visits_to_agents_with_depth, 4);
    assert_eq!(result.stats.adoptions, 4);
    assert_eq!(result.stats.same_round_ties, 0);
    assert_eq!(result.stats.visits, 2 + 6 + 4);

    // Each agent halts at the end of its own phase.
    assert_eq!(
        halts(&trace),
        vec![(6, 0), (12, 1), (12, 3), (18, 2), (18, 4)]
    );

    // The table at the end of the trace in the write-up.
    let depths: Vec<_> = result.agents.iter().map(|a| a.memory.depth).collect();
    assert_eq!(depths, [Some(0), Some(1), Some(2), Some(1), Some(2)]);
    let parents: Vec<_> = result.agents.iter().map(|a| a.memory.parent).collect();
    assert_eq!(
        parents,
        [
            None,
            Some(PortId(0)),
            Some(PortId(0)),
            Some(PortId(0)),
            Some(PortId(0))
        ]
    );
    let children: Vec<_> = result
        .agents
        .iter()
        .map(|a| a.child_ports.iter().map(|p| p.0).collect::<Vec<_>>())
        .collect();
    assert_eq!(children, [vec![0, 1], vec![2], vec![], vec![2], vec![]]);

    // Every round is an out or back round, idle ones included.
    assert_eq!(metrics.probe_rounds, 18);
    assert_eq!(metrics.agent_moves, 2 * 12);
    assert_eq!(metrics.macro_rounds, 3);
    let phases: Vec<_> = trace
        .events
        .iter()
        .filter_map(|event| match event.event {
            SimulationEvent::PhaseStarted { phase } => Some(phase),
            _ => None,
        })
        .collect();
    assert_eq!(phases[0], Phase::Other);
    assert_eq!(phases.len(), 1 + 18);
}

/// The square A–B–C–D–A (nodes 0–3) with ID 1 at A, ID 3 at B, ID 4 at C and
/// ID 2 at D: in `AgentId` order, agent 0 at A, agent 1 at D, agent 2 at B and
/// agent 3 at C.
fn square_starts() -> Vec<NodeId> {
    [0, 3, 1, 2].map(NodeId).to_vec()
}

#[test]
fn the_tie_rule_on_a_square_same_round() {
    // Canonical ports: B: 0→A, 1→C; D: 0→A, 1→C.
    let g = graph(&[(0, 1), (0, 3), (1, 2), (2, 3)], 4);
    let starts = square_starts();
    let (result, _, trace) = traced(&g, &starts);
    assert_bfs_tree(&g, &starts, &result, "square, same round");
    // Agents 1 (ID 2, at D) and 2 (ID 3, at B) both reach C in round 7; C's
    // agent takes the smaller ID, D, as its parent.
    assert_eq!(moves_at(&trace, 7), vec![(1, 1), (2, 1)]);
    assert!(adoptions(&trace).contains(&(8, 1, 3, 1, 1)));
    assert_eq!(result.stats.same_round_ties, 1);
    assert_eq!(result.rounds, 12);
}

#[test]
fn the_tie_rule_on_a_square_different_rounds() {
    // B's port 0 leads to C instead, so agent 2 (ID 3, at B) reaches C a
    // round before agent 1 (ID 2, at D) and wins although its ID is larger.
    let edge = |n: u32, p: u16| PortEdge {
        neighbor: NodeId(n),
        remote_port: PortId(p),
    };
    let g = PortGraph::from_port_tables(vec![
        vec![edge(1, 1), edge(3, 0)], // A: 0→B, 1→D
        vec![edge(2, 0), edge(0, 0)], // B: 0→C, 1→A
        vec![edge(1, 0), edge(3, 1)], // C: 0→B, 1→D
        vec![edge(0, 1), edge(2, 1)], // D: 0→A, 1→C
    ])
    .unwrap();
    let starts = square_starts();
    let (result, _, trace) = traced(&g, &starts);
    assert_bfs_tree(&g, &starts, &result, "square, different rounds");
    assert_eq!(moves_at(&trace, 5), vec![(1, 0), (2, 0)]);
    assert!(adoptions(&trace).contains(&(6, 2, 3, 0, 0)));
    // In round 7 agent 1 reaches C, which already has a depth.
    assert_eq!(moves_at(&trace, 7), vec![(1, 1), (2, 1)]);
    assert_eq!(result.stats.same_round_ties, 0);
    assert_eq!(result.agents[3].memory.parent, Some(PortId(0)));
}

fn dispersed_cases() -> Vec<(String, PortGraph, Vec<NodeId>)> {
    let families = [
        GraphFamily::Path,
        GraphFamily::Cycle,
        GraphFamily::Star,
        GraphFamily::Complete,
        GraphFamily::Tree { branching: 2 },
        GraphFamily::Tree { branching: 3 },
        GraphFamily::Grid { columns: 3 },
        GraphFamily::Grid { columns: 5 },
        GraphFamily::RandomConnected { extra_edges: 6 },
        GraphFamily::RandomBoundedDegree { max_degree: 3 },
    ];
    let assignments = [
        PortAssignment::Canonical,
        PortAssignment::Random,
        PortAssignment::Adversarial,
    ];
    let mut sizes: Vec<(usize, u64)> = (2..=24).map(|n| (n, 3)).collect();
    sizes.extend([(32, 2), (50, 2), (64, 1), (100, 1), (128, 1), (200, 1)]);
    let mut cases = Vec::new();
    for family in &families {
        for &(nodes, seeds) in &sizes {
            for &assignment in &assignments {
                if nodes >= 100 && assignment != PortAssignment::Random {
                    continue;
                }
                for seed in 0..seeds {
                    let Ok(g) =
                        generate_graph(&GraphSpec::new(family.clone(), nodes), assignment, seed)
                    else {
                        continue;
                    };
                    let starts = place_agents(nodes, nodes, &PlacementSpec::Dispersed, seed)
                        .expect("n agents fit on n nodes");
                    let case = format!(
                        "{} with {nodes} nodes, {assignment:?} ports, seed {seed}",
                        family.label()
                    );
                    cases.push((case, g, starts));
                }
            }
        }
    }
    cases
}

#[test]
fn depths_are_distances_and_parents_and_children_agree() {
    let cases = dispersed_cases();
    assert!(cases.len() > 1_000, "only {} cases generated", cases.len());
    for (case, g, starts) in &cases {
        let (result, metrics) = run(g, starts, RootChoice::Known);
        assert_bfs_tree(g, starts, &result, case);
        assert_eq!(result.rounds, result.stats.bfs_rounds, "{case}");
        assert_eq!(metrics.probe_rounds, result.rounds, "{case}");
        let edges = u64::try_from(g.node_count() - 1).unwrap();
        assert_eq!(result.stats.adoptions, edges, "{case}");
    }
}

#[test]
fn a_visit_that_gives_a_depth_finds_the_agent_at_home() {
    // Checked on the trace: at every adoption the child stands on its own
    // node, settled, and no agent ever moves before it has a depth.
    for (case, g, starts) in dispersed_cases().iter().step_by(7) {
        let (_, _, trace) = traced(g, starts);
        let mut with_depth = BTreeSet::from([0_u32]);
        let checkpoint_at = |step: u64| {
            trace
                .checkpoints
                .iter()
                .rev()
                .find(|checkpoint| checkpoint.step == step)
                .expect("every round records a checkpoint")
        };
        for event in &trace.events {
            match event.event {
                SimulationEvent::AgentMoved { agent, .. } => {
                    assert!(
                        with_depth.contains(&agent.0),
                        "{case}: agent {} moved without a depth",
                        agent.0
                    );
                }
                SimulationEvent::TreeEdgeAdded {
                    child, child_node, ..
                } => {
                    let checkpoint = checkpoint_at(event.step);
                    assert_eq!(checkpoint.agent_nodes[child.index()], child_node, "{case}");
                    assert_eq!(
                        checkpoint.home_nodes[child.index()],
                        Some(child_node),
                        "{case}"
                    );
                    assert_eq!(
                        checkpoint.agent_statuses[child.index()],
                        AgentStatus::Settled,
                        "{case}"
                    );
                    with_depth.insert(child.0);
                }
                _ => {}
            }
        }
    }
}

#[test]
fn leader_election_then_bfs_in_one_run() {
    for (case, g, starts) in dispersed_cases().iter().step_by(11) {
        let (elected, metrics) = run(g, starts, RootChoice::Elected);
        let (known, _) = run(g, starts, RootChoice::Known);
        assert_bfs_tree(g, starts, &elected, case);
        // The election picks the smallest ID, so the tree is the same.
        assert_eq!(elected.agents, known.agents, "{case}");
        let n = g.node_count();
        let election = leader_election::schedule_rounds(n, max_degree(g));
        assert_eq!(elected.stats.election_rounds, election, "{case}");
        assert_eq!(
            elected.rounds,
            election + known.stats.bfs_rounds,
            "{case}: the election's rounds plus the BFS's"
        );
        assert_eq!(metrics.probe_rounds, elected.rounds, "{case}");
    }
}

#[test]
fn the_elected_mode_records_the_election_then_the_tree() {
    let g = page_graph();
    let starts = page_starts();
    let (result, _, recorder) = simulate(
        &g,
        &starts,
        RootChoice::Elected,
        u64::MAX,
        ComplexityMetrics::default(),
        FullTrace::new(),
    )
    .unwrap();
    let trace = recorder.into_trace();
    let election = leader_election::schedule_rounds(5, 3);
    assert_eq!(result.rounds, election + 18);
    // The BFS's adoptions come after the election's last round, shifted by it.
    let steps: Vec<_> = adoptions(&trace).iter().map(|a| a.0).collect();
    assert_eq!(
        steps,
        vec![election + 2, election + 4, election + 12, election + 12]
    );
    // Leader-election outputs come first, then the BFS's.
    let kinds: Vec<_> = trace
        .events
        .iter()
        .filter_map(|event| match event.event {
            SimulationEvent::OutputDecided { output, .. } => {
                Some(matches!(output, AgentOutput::BfsTree { .. }))
            }
            _ => None,
        })
        .collect();
    assert_eq!(kinds, [[false; 5], [true; 5]].concat());
}

#[test]
fn tracing_does_not_change_the_result_or_the_metrics() {
    for (case, g, starts) in dispersed_cases().iter().step_by(13) {
        let (plain, plain_metrics) = run(g, starts, RootChoice::Known);
        let (traced_result, traced_metrics, _) = traced(g, starts);
        assert_eq!(plain, traced_result, "{case}");
        assert_eq!(plain_metrics, traced_metrics, "{case}");
    }
}

#[test]
fn a_single_agent_is_the_root_of_a_one_node_tree_in_no_rounds() {
    let g = PortGraph::from_undirected_edges(1, &[]).unwrap();
    for root in [RootChoice::Known, RootChoice::Elected] {
        let (result, _) = run(&g, &[NodeId(0)], root);
        assert_eq!(result.termination, Termination::Completed);
        assert_eq!(result.rounds, 0);
        assert_eq!(
            result.outputs(),
            Some(vec![AgentOutput::BfsTree {
                depth: 0,
                parent: None,
                children: 0,
            }])
        );
    }
}

#[test]
fn the_round_limit_stops_the_run_without_outputs() {
    let g = page_graph();
    let starts = page_starts();
    for limit in [0, 1, 7, 17] {
        let (result, _, _) = simulate(
            &g,
            &starts,
            RootChoice::Known,
            limit,
            ComplexityMetrics::default(),
            NoTrace,
        )
        .unwrap();
        assert_eq!(
            result.termination,
            Termination::RoundLimitReached { limit },
            "limit {limit}"
        );
        assert_eq!(result.rounds, limit);
        assert_eq!(result.outputs(), None);
    }
    // A limit inside the election stops before any BFS round.
    let (result, _, _) = simulate(
        &g,
        &starts,
        RootChoice::Elected,
        5,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .unwrap();
    assert_eq!(
        result.termination,
        Termination::RoundLimitReached { limit: 5 }
    );
    assert_eq!(result.root, None);
    assert_eq!(result.stats.bfs_rounds, 0);
}

#[test]
fn input_the_model_does_not_cover_is_rejected() {
    let g = page_graph();
    let reject = |starts: &[NodeId]| {
        simulate(
            &g,
            starts,
            RootChoice::Known,
            u64::MAX,
            ComplexityMetrics::default(),
            NoTrace,
        )
        .unwrap_err()
    };
    assert_eq!(reject(&[]), BfsError::NoAgents);
    assert_eq!(
        reject(&[NodeId(0), NodeId(1)]),
        BfsError::AgentCountMismatch {
            agents: 2,
            nodes: 5
        }
    );
    assert_eq!(
        reject(&[0, 1, 2, 3, 9].map(NodeId)),
        BfsError::InvalidStart(NodeId(9))
    );
    assert_eq!(reject(&[0, 1, 2, 3, 3].map(NodeId)), BfsError::NotDispersed);
    let split = graph(&[(0, 1), (2, 3)], 4);
    let error = simulate(
        &split,
        &[0, 1, 2, 3].map(NodeId),
        RootChoice::Known,
        u64::MAX,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .unwrap_err();
    assert_eq!(error, BfsError::Disconnected);
    let empty = PortGraph::from_undirected_edges(0, &[]).unwrap();
    let error = simulate(
        &empty,
        &[],
        RootChoice::Known,
        u64::MAX,
        ComplexityMetrics::default(),
        NoTrace,
    )
    .unwrap_err();
    assert_eq!(error, BfsError::EmptyGraph);
    assert_eq!(
        BfsError::NotDispersed.to_string(),
        "the BFS tree starts dispersed, with one agent on each node"
    );
}

#[test]
fn memory_follows_the_table_in_the_write_up() {
    // n = 5, Δ = 3: ID, depth and phase 3 bits each; parent port and Δ 2 bits
    // each; the round in the phase (0..6) 3 bits; then one bit per port.
    let (result, metrics) = run(&page_graph(), &page_starts(), RootChoice::Known);
    let fixed = 3 * 3 + 2 * 2 + 3;
    let bits: Vec<_> = result.agents.iter().map(|a| a.memory_bits).collect();
    // Homes A, C, E, B, D have degrees 2, 3, 2, 3, 2.
    assert_eq!(
        bits,
        [fixed + 2, fixed + 3, fixed + 2, fixed + 3, fixed + 2]
    );
    assert_eq!(result.stats.max_memory_bits_per_agent, fixed + 3);
    assert_eq!(memory_bits_per_agent(5, 3, 3), fixed + 3);
    // The word model: six words per agent, plus one per child port.
    assert_eq!(
        metrics.peak_logical_memory_words,
        5 * MEMORY_WORDS_PER_AGENT + 4
    );
}

fn request(algorithm: Algorithm, placement: PlacementSpec, agents: usize) -> RunRequest {
    RunRequest {
        algorithm,
        graph: GraphSpec::new(GraphFamily::Grid { columns: 4 }, 12),
        port_assignment: PortAssignment::Random,
        placement,
        agents,
        seed: 5,
        round_limit: None,
        scheduler: SchedulerModel::Synchronous,
        labels: Vec::new(),
        assumptions: ccm_core::ModelAssumptions::default(),
    }
}

/// Through the runner: both modes complete with the same per-agent outputs,
/// the memory column holds the largest agent's bits, the default limit covers
/// the run, and other starts are refused before the run.
#[test]
fn the_runner_carries_the_outputs_and_refuses_other_starts() {
    let known = execute_one(
        &BuiltinRunner,
        request(Algorithm::BfsTree, PlacementSpec::Dispersed, 12),
    )
    .unwrap();
    assert!(known.completed());
    let outputs = known.outputs.as_ref().expect("the BFS tree has outputs");
    assert_eq!(outputs.len(), 12);
    let roots = outputs
        .iter()
        .filter(|output| matches!(output, AgentOutput::BfsTree { parent: None, .. }))
        .count();
    assert_eq!(roots, 1, "exactly one agent has no parent");
    assert!(matches!(
        outputs[0],
        AgentOutput::BfsTree {
            depth: 0,
            parent: None,
            ..
        }
    ));
    // A 4 × 3 grid has Δ = 4: the largest agent stores 4 child-port bits.
    assert_eq!(
        known.memory_bits_per_agent,
        Some(memory_bits_per_agent(12, 4, 4))
    );
    let prepared = prepare_run(request(Algorithm::BfsTree, PlacementSpec::Dispersed, 12)).unwrap();
    assert!(known.metrics.rounds <= bfs_tree_round_limit(&prepared));

    let elected = execute_one(
        &BuiltinRunner,
        request(Algorithm::LeaderElectionBfs, PlacementSpec::Dispersed, 12),
    )
    .unwrap();
    assert!(elected.completed());
    assert_eq!(elected.outputs, known.outputs);
    assert_eq!(
        elected.metrics.rounds,
        known.metrics.rounds + leader_election::schedule_rounds(12, 4)
    );

    for algorithm in [Algorithm::BfsTree, Algorithm::LeaderElectionBfs] {
        for (placement, agents) in [
            (PlacementSpec::Dispersed, 6),
            (PlacementSpec::SingleNode { node: NodeId(0) }, 12),
        ] {
            let label = placement.label();
            assert_eq!(
                execute_one(&BuiltinRunner, request(algorithm, placement, agents)),
                Err(RunError::RequiresDispersedStart {
                    algorithm,
                    placement: label,
                    agents,
                    nodes: 12,
                })
            );
        }
    }
}

/// The BFS tree is written for the classic model: the runner refuses it under
/// any other value of an assumption axis, before the run, and still runs it
/// under the default.
#[test]
fn the_runner_refuses_a_model_other_than_the_classic_one() {
    use ccm_core::{
        AgentIdModel, CommunicationModel, EdgeDirection, EdgeDynamics, FaultModel,
        ModelAssumptions, NodeIdModel, NodeMemoryModel,
    };
    let default = ModelAssumptions::default();
    let models = [
        ModelAssumptions {
            dynamics: EdgeDynamics::OneIntervalConnected,
            ..default
        },
        ModelAssumptions {
            direction: EdgeDirection::Directed,
            ..default
        },
        ModelAssumptions {
            faults: FaultModel::Crash { count: 1 },
            ..default
        },
        ModelAssumptions {
            communication: CommunicationModel::Global,
            ..default
        },
        ModelAssumptions {
            node_memory: NodeMemoryModel::Whiteboard { max_bits: 2 },
            ..default
        },
        ModelAssumptions {
            agent_ids: AgentIdModel::Anonymous,
            ..default
        },
        ModelAssumptions {
            node_ids: NodeIdModel::Labelled,
            ..default
        },
    ];
    for algorithm in [Algorithm::BfsTree, Algorithm::LeaderElectionBfs] {
        for model in models {
            let request = RunRequest {
                assumptions: model,
                ..request(algorithm, PlacementSpec::Dispersed, 12)
            };
            let refusal = execute_one(&BuiltinRunner, request).unwrap_err();
            assert!(
                matches!(refusal, RunError::Message(ref text) if text.contains("classic model")),
                "{algorithm:?} {model:?}: {refusal:?}"
            );
        }
        let classic = execute_one(
            &BuiltinRunner,
            request(algorithm, PlacementSpec::Dispersed, 12),
        );
        assert!(classic.unwrap().completed(), "{algorithm:?}");
    }
}
