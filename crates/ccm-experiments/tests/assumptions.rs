//! The Mobility Matters assumption axes S#13 to S#19 through the runner and
//! `RandomWalkDisp`, the reference algorithm written against all of them:
//! topology, temporal dynamics, direction, faults, communication and node
//! memory, agent and node IDs, the agent count, and seeded randomness.

use ccm_algorithms::random_walk_disp::{simulate, Role, WalkError, WalkResult};
use ccm_core::{
    AgentIdModel, Algorithm, CommunicationModel, ComplexityMetrics, EdgeDirection, EdgeDynamics,
    FaultModel, InvalidConfiguration, ModelAssumptions, NodeId, NodeIdModel, NodeMemoryModel,
    PortAssignment, PortGraph, SchedulerModel, Termination,
};
use ccm_experiments::{
    execute_one, generate_graph_with_direction, prepare_run, results_to_json, run_sweep_parallel,
    BuiltinRunner, GraphFamily, GraphSpec, PlacementSpec, RunError, RunRequest, RunResult,
    SweepSpec,
};
use std::collections::BTreeSet;

fn request(family: GraphFamily, nodes: usize, agents: usize, seed: u64) -> RunRequest {
    RunRequest {
        algorithm: Algorithm::RandomWalkDisp,
        graph: GraphSpec::new(family, nodes),
        port_assignment: PortAssignment::Random,
        placement: PlacementSpec::SingleNode { node: NodeId(0) },
        agents,
        seed,
        round_limit: None,
        scheduler: SchedulerModel::Synchronous,
        labels: Vec::new(),
        assumptions: ModelAssumptions::default(),
    }
}

fn under(
    model: ModelAssumptions,
    family: GraphFamily,
    nodes: usize,
    agents: usize,
    seed: u64,
) -> RunRequest {
    RunRequest {
        assumptions: model,
        ..request(family, nodes, agents, seed)
    }
}

/// A direct simulation, for the per-agent end state the runner's row drops.
fn walk(
    model: &ModelAssumptions,
    family: GraphFamily,
    nodes: usize,
    agents: usize,
    seed: u64,
) -> WalkResult {
    let graph = generate_graph_with_direction(
        &GraphSpec::new(family, nodes),
        PortAssignment::Random,
        seed,
        model.direction,
    )
    .unwrap();
    let starts = vec![NodeId(0); agents];
    simulate(
        &graph,
        &starts,
        model,
        seed,
        ccm_algorithms::random_walk_disp::default_round_limit(nodes),
        ComplexityMetrics::default(),
    )
    .unwrap()
    .0
}

fn run(request: RunRequest) -> RunResult {
    execute_one(&BuiltinRunner, request).expect("the run is accepted")
}

fn rejection(request: RunRequest) -> RunError {
    execute_one(&BuiltinRunner, request).expect_err("the run is refused")
}

/// Every honest agent that has not crashed has settled, and no node holds
/// two settled agents.
fn assert_dispersed(result: &WalkResult) {
    assert_eq!(result.termination, Termination::Completed, "{result:?}");
    let nodes: Vec<NodeId> = result
        .agents
        .iter()
        .filter(|agent| agent.settled)
        .map(|agent| agent.node)
        .collect();
    let distinct: BTreeSet<NodeId> = nodes.iter().copied().collect();
    assert_eq!(distinct.len(), nodes.len(), "two agents share a node");
    assert_eq!(result.settled_nodes().len(), nodes.len());
    for agent in &result.agents {
        if agent.role == Role::Byzantine {
            assert!(!agent.settled, "a Byzantine agent never settles");
        }
    }
}

// --- S#13: topology --------------------------------------------------------

#[test]
fn every_topology_disperses_rooted_and_scattered_agents() {
    let cases = [
        (GraphFamily::Path, 12),
        (GraphFamily::Cycle, 12),
        (GraphFamily::Star, 12),
        (GraphFamily::Complete, 10),
        (GraphFamily::Grid { columns: 4 }, 12),
        (GraphFamily::Tree { branching: 2 }, 12),
        (GraphFamily::Hypercube, 16),
        (GraphFamily::Bipartite { left: None }, 12),
        (GraphFamily::Bipartite { left: Some(3) }, 12),
        (GraphFamily::BalancedTree { branching: 2 }, 15),
        (GraphFamily::BalancedTree { branching: 3 }, 13),
        (GraphFamily::RandomTree, 12),
    ];
    for (family, nodes) in cases {
        for seed in 0..4 {
            for placement in [
                PlacementSpec::SingleNode { node: NodeId(0) },
                PlacementSpec::Dispersed,
                PlacementSpec::UniformRandom { distinct_nodes: 3 },
            ] {
                let label = format!(
                    "{} n={nodes} seed={seed} {}",
                    family.label(),
                    placement.label()
                );
                let mut base = request(family.clone(), nodes, nodes, seed);
                base.placement = placement;
                let result = run(base);
                assert!(result.completed(), "{label}");
                assert_eq!(result.nodes, nodes, "{label}");
                assert_eq!(result.metrics.settlements, nodes as u64, "{label}");
            }
        }
    }
}

#[test]
fn invalid_topology_sizes_are_refused_before_the_run() {
    for (family, nodes) in [
        (GraphFamily::Hypercube, 12),
        (GraphFamily::BalancedTree { branching: 2 }, 10),
        (GraphFamily::Bipartite { left: Some(9) }, 9),
    ] {
        assert!(
            matches!(
                execute_one(&BuiltinRunner, request(family, nodes, 2, 1)),
                Err(RunError::Graph(_))
            ),
            "nodes {nodes}"
        );
    }
}

// --- S#14: dynamics --------------------------------------------------------

#[test]
fn dynamic_graphs_still_disperse() {
    for dynamics in [
        EdgeDynamics::Static,
        EdgeDynamics::OneIntervalConnected,
        EdgeDynamics::Periodic { period: 2 },
        EdgeDynamics::Periodic { period: 5 },
    ] {
        let model = ModelAssumptions {
            dynamics,
            ..ModelAssumptions::default()
        };
        for (family, nodes) in [
            (GraphFamily::Path, 10),
            (GraphFamily::Cycle, 10),
            (GraphFamily::Grid { columns: 3 }, 12),
            (GraphFamily::Complete, 8),
            (GraphFamily::Hypercube, 8),
        ] {
            for seed in 0..5 {
                let result = walk(&model, family.clone(), nodes, nodes, seed);
                assert_dispersed(&result);
                assert_eq!(result.settled, nodes, "{dynamics:?} {family:?} seed {seed}");
            }
        }
    }
}

/// With a single edge that is absent one round in two, the second agent cannot
/// leave before the first round the edge is present, and so cannot settle
/// before the round after. A walker is lazy under dynamics, so it may also
/// wait on a present edge, but across seeds it sometimes leaves at once.
#[test]
fn agents_wait_for_an_absent_edge() {
    let graph = PortGraph::from_undirected_edges(2, &[(NodeId(0), NodeId(1))]).unwrap();
    let dynamics = EdgeDynamics::Periodic { period: 2 };
    let model = ModelAssumptions {
        dynamics,
        ..ModelAssumptions::default()
    };
    let mut waited = 0;
    let mut prompt = 0;
    for seed in 0..64 {
        let first_present = (1..100)
            .find(|&round| {
                dynamics
                    .snapshot(&graph, seed, round)
                    .is_present(NodeId(0), ccm_core::PortId(0))
            })
            .unwrap();
        waited += first_present - 1;
        let (result, _) = simulate(
            &graph,
            &[NodeId(0), NodeId(0)],
            &model,
            seed,
            100,
            ComplexityMetrics::default(),
        )
        .unwrap();
        assert_eq!(result.termination, Termination::Completed);
        assert!(
            result.rounds > first_present,
            "seed {seed}: it crossed an absent edge"
        );
        prompt += usize::from(result.rounds == first_present + 1);
        assert_eq!(result.settled_nodes(), vec![NodeId(0), NodeId(1)]);
    }
    assert!(waited > 0, "some seed must start with the edge absent");
    assert!(
        prompt > 0,
        "some seed must cross as soon as the edge appears"
    );
}

#[test]
fn an_isolated_agent_stays_put_when_no_edge_is_present() {
    // Node 0 has one edge and it is absent in round 1 for some phases; the run
    // must neither panic nor move anyone through a missing edge.
    let graph = PortGraph::from_undirected_edges(2, &[(NodeId(0), NodeId(1))]).unwrap();
    let model = ModelAssumptions {
        dynamics: EdgeDynamics::Periodic { period: 2 },
        ..ModelAssumptions::default()
    };
    for seed in 0..16 {
        let (result, metrics) = simulate(
            &graph,
            &[NodeId(0), NodeId(0)],
            &model,
            seed,
            1,
            ComplexityMetrics::default(),
        )
        .unwrap();
        // After one round, only the agent that settled at node 0 and possibly
        // the walker have acted; moves never exceed the present edge count.
        assert!(metrics.agent_moves <= 1);
        assert_eq!(result.rounds, 1);
    }
}

#[test]
fn periodic_period_below_two_is_invalid() {
    let model = ModelAssumptions {
        dynamics: EdgeDynamics::Periodic { period: 1 },
        ..ModelAssumptions::default()
    };
    assert_eq!(
        prepare_run(under(model, GraphFamily::Path, 4, 2, 1)),
        Err(RunError::InvalidConfiguration(
            InvalidConfiguration::InvalidDynamics
        ))
    );
}

// --- S#15: direction -------------------------------------------------------

#[test]
fn directed_graphs_disperse_and_cycles_only_go_one_way() {
    let model = ModelAssumptions {
        direction: EdgeDirection::Directed,
        ..ModelAssumptions::default()
    };
    // One out-port per node, so the walk is forced: agent i settles in round
    // i + 1 and the run takes exactly as many rounds as there are agents.
    for nodes in [3, 7, 12] {
        let result = walk(&model, GraphFamily::Cycle, nodes, nodes, 5);
        assert_dispersed(&result);
        assert_eq!(result.rounds, nodes as u64);
        for agent in &result.agents {
            assert_eq!(agent.node.index(), agent.id.index());
        }
    }
    for (family, nodes) in [
        (GraphFamily::Path, 9),
        (GraphFamily::Star, 9),
        (GraphFamily::Complete, 7),
        (GraphFamily::Hypercube, 8),
        (GraphFamily::Grid { columns: 3 }, 9),
    ] {
        for seed in 0..4 {
            assert_dispersed(&walk(&model, family.clone(), nodes, nodes, seed));
        }
    }
}

#[test]
fn the_graph_direction_must_match_the_model() {
    let undirected = generate_graph_with_direction(
        &GraphSpec::new(GraphFamily::Cycle, 5),
        PortAssignment::Canonical,
        1,
        EdgeDirection::Undirected,
    )
    .unwrap();
    let directed = ModelAssumptions {
        direction: EdgeDirection::Directed,
        ..ModelAssumptions::default()
    };
    let starts = vec![NodeId(0); 3];
    assert_eq!(
        simulate(
            &undirected,
            &starts,
            &directed,
            1,
            100,
            ComplexityMetrics::default()
        )
        .unwrap_err(),
        WalkError::DirectionMismatch {
            graph: EdgeDirection::Undirected,
            model: EdgeDirection::Directed
        }
    );
    let digraph = generate_graph_with_direction(
        &GraphSpec::new(GraphFamily::Cycle, 5),
        PortAssignment::Canonical,
        1,
        EdgeDirection::Directed,
    )
    .unwrap();
    assert!(simulate(
        &digraph,
        &starts,
        &ModelAssumptions::default(),
        1,
        100,
        ComplexityMetrics::default()
    )
    .is_err());
}

#[test]
fn directed_and_dynamic_together() {
    let model = ModelAssumptions {
        direction: EdgeDirection::Directed,
        dynamics: EdgeDynamics::OneIntervalConnected,
        ..ModelAssumptions::default()
    };
    for seed in 0..4 {
        assert_dispersed(&walk(&model, GraphFamily::Complete, 8, 8, seed));
    }
    let row = run(under(model, GraphFamily::Complete, 8, 8, 2));
    assert!(row.completed());
    assert_eq!(
        row.edges,
        8 * 7,
        "a directed complete graph has n(n-1) arcs"
    );
}

// --- S#16: faults ----------------------------------------------------------

#[test]
fn crash_faults_stop_agents_and_are_counted() {
    for count in 1..=3 {
        for seed in 0..6 {
            let model = ModelAssumptions {
                faults: FaultModel::Crash { count },
                ..ModelAssumptions::default()
            };
            let result = walk(&model, GraphFamily::Complete, 10, 8, seed);
            assert_eq!(
                result.termination,
                Termination::Completed,
                "crash:{count} seed {seed}"
            );
            assert_eq!(result.faults.configured, count);
            assert_eq!(result.faults.byzantine, 0);
            let crashed = result
                .agents
                .iter()
                .filter(|a| a.role == Role::Crashed)
                .count();
            assert_eq!(result.faults.crashed, crashed);
            assert!(crashed <= count);
            // The faulty agents are the ones the model designates.
            let designated = model.faults.faulty_agents(8, seed);
            for agent in result.agents.iter().filter(|a| a.role == Role::Crashed) {
                assert!(designated.contains(&agent.id));
            }
            // Dispersion is demanded of the surviving agents.
            for agent in result.agents.iter().filter(|a| a.role == Role::Honest) {
                assert!(agent.settled);
            }
            assert_dispersed(&result);
        }
    }
}

#[test]
fn a_crashed_agent_halts_where_it_crashed() {
    // Rooted on a path, an agent that crashes at the start of round `c` has
    // moved at most `c - 1` steps from the root, and stays there.
    let model = ModelAssumptions {
        faults: FaultModel::Crash { count: 3 },
        ..ModelAssumptions::default()
    };
    let mut halted = 0;
    for seed in 0..30 {
        let graph = generate_graph_with_direction(
            &GraphSpec::new(GraphFamily::Path, 40),
            PortAssignment::Canonical,
            seed,
            EdgeDirection::Undirected,
        )
        .unwrap();
        let starts = vec![NodeId(0); 6];
        let (short, _) = simulate(
            &graph,
            &starts,
            &model,
            seed,
            60,
            ComplexityMetrics::default(),
        )
        .unwrap();
        let (long, _) = simulate(
            &graph,
            &starts,
            &model,
            seed,
            6000,
            ComplexityMetrics::default(),
        )
        .unwrap();
        assert_eq!(short.termination, Termination::Completed);
        assert_eq!(short.agents, long.agents);
        for agent in short.agents.iter().filter(|a| a.role == Role::Crashed) {
            let round = FaultModel::crash_round(agent.id, seed);
            if !agent.settled {
                assert!((agent.node.index() as u64) < round, "seed {seed} {agent:?}");
                halted += 1;
            }
        }
        assert_dispersed(&short);
    }
    assert!(halted > 0, "some crashed agent must have been unsettled");
}

#[test]
fn byzantine_agents_never_settle_and_honest_agents_still_disperse() {
    for faults in [
        FaultModel::WeakByzantine { count: 2 },
        FaultModel::StrongByzantine { count: 2 },
    ] {
        for ids in [
            AgentIdModel::Unique,
            AgentIdModel::Homonymous,
            AgentIdModel::Anonymous,
        ] {
            for seed in 0..5 {
                let model = ModelAssumptions {
                    faults,
                    agent_ids: ids,
                    ..ModelAssumptions::default()
                };
                let result = walk(&model, GraphFamily::Complete, 12, 8, seed);
                assert_eq!(result.faults.configured, 2);
                assert_eq!(result.faults.byzantine, 2);
                assert_eq!(result.faults.crashed, 0);
                assert_eq!(
                    result
                        .agents
                        .iter()
                        .filter(|a| a.role == Role::Byzantine)
                        .count(),
                    2
                );
                assert_dispersed(&result);
                assert_eq!(result.settled, 6, "only the six honest agents settle");
            }
        }
    }
}

#[test]
fn strong_byzantine_agents_corrupt_whiteboards_without_breaking_the_invariants() {
    for seed in 0..5 {
        let model = ModelAssumptions {
            faults: FaultModel::StrongByzantine { count: 1 },
            node_memory: NodeMemoryModel::Whiteboard { max_bits: 1 },
            ..ModelAssumptions::default()
        };
        let graph = generate_graph_with_direction(
            &GraphSpec::new(GraphFamily::Complete, 10),
            PortAssignment::Random,
            seed,
            EdgeDirection::Undirected,
        )
        .unwrap();
        let (result, _) = simulate(
            &graph,
            &[NodeId(0); 4],
            &model,
            seed,
            400,
            ComplexityMetrics::default(),
        )
        .unwrap();
        assert!(matches!(
            result.termination,
            Termination::Completed | Termination::RoundLimitReached { .. }
        ));
        assert_eq!(result.faults.byzantine, 1);
        let nodes = result.settled_nodes();
        assert_eq!(nodes.len(), nodes.iter().collect::<BTreeSet<_>>().len());
    }
}

#[test]
fn fault_counts_reach_the_run_result_and_its_json() {
    let model = ModelAssumptions {
        faults: FaultModel::Crash { count: 2 },
        ..ModelAssumptions::default()
    };
    let row = run(under(model, GraphFamily::Complete, 9, 6, 11));
    assert_eq!(row.fault_report.configured, 2);
    assert!(row.fault_report.crashed <= 2);
    assert_eq!(row.assumptions.faults, FaultModel::Crash { count: 2 });
    let json = results_to_json(&[row]);
    assert!(json.contains("\"faults\":\"crash:2\""));
    assert!(json.contains("\"faults_configured\":2"));

    let byzantine = ModelAssumptions {
        faults: FaultModel::WeakByzantine { count: 3 },
        ..ModelAssumptions::default()
    };
    let row = run(under(byzantine, GraphFamily::Complete, 9, 6, 11));
    assert_eq!(row.fault_report.byzantine, 3);
    assert!(results_to_json(&[row]).contains("\"faults_byzantine\":3"));
}

#[test]
fn faults_are_reproducible_and_validated() {
    let model = ModelAssumptions {
        faults: FaultModel::Crash { count: 2 },
        ..ModelAssumptions::default()
    };
    let first = run(under(model, GraphFamily::Hypercube, 16, 10, 8));
    assert_eq!(first, run(under(model, GraphFamily::Hypercube, 16, 10, 8)));
    let too_many = ModelAssumptions {
        faults: FaultModel::Crash { count: 11 },
        ..ModelAssumptions::default()
    };
    assert_eq!(
        prepare_run(under(too_many, GraphFamily::Hypercube, 16, 10, 8)),
        Err(RunError::InvalidConfiguration(
            InvalidConfiguration::InvalidFaults
        ))
    );
}

// --- S#17: communication and node memory ----------------------------------

fn total_moves(model: &ModelAssumptions, family: &GraphFamily, nodes: usize, agents: usize) -> u64 {
    (0..20)
        .map(|seed| {
            let row = run(under(*model, family.clone(), nodes, agents, seed));
            assert!(row.completed());
            row.metrics.agent_moves
        })
        .sum()
}

#[test]
fn seeing_further_means_fewer_wasted_moves() {
    let with = |communication| ModelAssumptions {
        communication,
        ..ModelAssumptions::default()
    };
    let local = total_moves(
        &with(CommunicationModel::Local),
        &GraphFamily::Cycle,
        30,
        15,
    );
    let near = total_moves(
        &with(CommunicationModel::HHop(2)),
        &GraphFamily::Cycle,
        30,
        15,
    );
    let far = total_moves(
        &with(CommunicationModel::HHop(6)),
        &GraphFamily::Cycle,
        30,
        15,
    );
    let global = total_moves(
        &with(CommunicationModel::Global),
        &GraphFamily::Cycle,
        30,
        15,
    );
    assert!(near < local, "h-hop:2 {near} vs local {local}");
    assert!(far <= near, "h-hop:6 {far} vs h-hop:2 {near}");
    assert!(global <= far, "global {global} vs h-hop:6 {far}");
    // Seeing everything, each agent walks straight to the nearest free node.
    assert!(global < local / 3, "global {global} vs local {local}");
}

#[test]
fn every_communication_radius_disperses_on_every_family() {
    for communication in [
        CommunicationModel::Local,
        CommunicationModel::HHop(1),
        CommunicationModel::HHop(3),
        CommunicationModel::Global,
    ] {
        let model = ModelAssumptions {
            communication,
            ..ModelAssumptions::default()
        };
        for (family, nodes) in [
            (GraphFamily::Path, 10),
            (GraphFamily::Grid { columns: 3 }, 9),
            (GraphFamily::Hypercube, 8),
            (GraphFamily::Bipartite { left: None }, 8),
        ] {
            for seed in 0..3 {
                assert_dispersed(&walk(&model, family.clone(), nodes, nodes, seed));
            }
        }
    }
}

#[test]
fn communication_also_works_on_dynamic_and_directed_graphs() {
    let model = ModelAssumptions {
        communication: CommunicationModel::Global,
        dynamics: EdgeDynamics::OneIntervalConnected,
        direction: EdgeDirection::Directed,
        ..ModelAssumptions::default()
    };
    for seed in 0..3 {
        assert_dispersed(&walk(&model, GraphFamily::Hypercube, 8, 8, seed));
    }
}

#[test]
fn silent_agents_sense_occupancy_and_need_no_whiteboard() {
    // No communication, no whiteboard: an agent still senses whether another
    // agent shares its node, and settles when it is alone.
    let silent = ModelAssumptions {
        communication: CommunicationModel::None,
        ..ModelAssumptions::default()
    };
    for seed in 0..4 {
        // A single agent settles at once instead of being refused.
        let lone = walk(&silent, GraphFamily::Complete, 6, 1, seed);
        assert_dispersed(&lone);
        assert_eq!(lone.rounds, 1, "a lone agent senses nobody and settles");
        assert_eq!(lone.settled, 1);
        for (family, nodes) in [
            (GraphFamily::Complete, 8),
            (GraphFamily::Path, 8),
            (GraphFamily::Hypercube, 8),
        ] {
            let result = walk(&silent, family, nodes, nodes / 2, seed);
            assert_dispersed(&result);
            assert_eq!(result.settled, nodes / 2);
        }
    }
    // Sensing occupancy cannot count, so a crowded node cannot be filled.
    let crowded = ModelAssumptions {
        allow_crowded: true,
        ..silent
    };
    let error = rejection(under(crowded, GraphFamily::Complete, 4, 9, 1));
    assert!(
        matches!(error, RunError::Message(ref text) if text.contains("count")),
        "{error:?}"
    );

    let boards = ModelAssumptions {
        communication: CommunicationModel::None,
        node_memory: NodeMemoryModel::Whiteboard { max_bits: 1 },
        ..ModelAssumptions::default()
    };
    for (family, nodes) in [
        (GraphFamily::Complete, 8),
        (GraphFamily::Path, 8),
        (GraphFamily::Hypercube, 8),
    ] {
        for seed in 0..4 {
            let result = walk(&boards, family.clone(), nodes, nodes, seed);
            assert_dispersed(&result);
            assert_eq!(result.peak_whiteboard_bits, 1, "one claim bit per node");
        }
    }
    let row = run(under(boards, GraphFamily::Complete, 8, 8, 2));
    assert_eq!(row.peak_whiteboard_bits, Some(1));
    assert!(results_to_json(&[row]).contains("\"peak_whiteboard_bits\":1"));
    assert!(results_to_json(&[run(request(GraphFamily::Path, 4, 2, 1))])
        .contains("\"peak_whiteboard_bits\":null"));
}

#[test]
fn whiteboards_break_ties_even_between_anonymous_agents() {
    let model = ModelAssumptions {
        agent_ids: AgentIdModel::Anonymous,
        node_memory: NodeMemoryModel::Whiteboard { max_bits: 8 },
        ..ModelAssumptions::default()
    };
    for seed in 0..6 {
        let result = walk(&model, GraphFamily::Star, 9, 9, seed);
        assert_dispersed(&result);
        assert_eq!(result.peak_whiteboard_bits, 1);
    }
}

#[test]
fn invalid_communication_and_whiteboards_are_refused() {
    let hops = ModelAssumptions {
        communication: CommunicationModel::HHop(0),
        ..ModelAssumptions::default()
    };
    assert_eq!(
        prepare_run(under(hops, GraphFamily::Path, 4, 2, 1)),
        Err(RunError::InvalidConfiguration(
            InvalidConfiguration::InvalidCommunication
        ))
    );
    let board = ModelAssumptions {
        node_memory: NodeMemoryModel::Whiteboard { max_bits: 0 },
        ..ModelAssumptions::default()
    };
    assert_eq!(
        prepare_run(under(board, GraphFamily::Path, 4, 2, 1)),
        Err(RunError::InvalidConfiguration(
            InvalidConfiguration::InvalidNodeMemory
        ))
    );
}

// --- S#18: IDs and the agent count ----------------------------------------

#[test]
fn anonymous_and_homonymous_agents_still_disperse_without_whiteboards() {
    for ids in [
        AgentIdModel::Unique,
        AgentIdModel::Homonymous,
        AgentIdModel::Anonymous,
    ] {
        let model = ModelAssumptions {
            agent_ids: ids,
            ..ModelAssumptions::default()
        };
        for (family, nodes) in [
            (GraphFamily::Complete, 8),
            (GraphFamily::Star, 8),
            (GraphFamily::Hypercube, 8),
        ] {
            for seed in 0..5 {
                let result = walk(&model, family.clone(), nodes, nodes, seed);
                assert_dispersed(&result);
                assert_eq!(result.settled, nodes, "{ids:?} {family:?} seed {seed}");
            }
        }
    }
}

#[test]
fn unique_ids_settle_deterministically_but_anonymous_agents_need_luck() {
    // Unique IDs: the lowest ID settles the root at once, so one agent
    // settles per round on a path where every node is reached.
    let unique = walk(&ModelAssumptions::default(), GraphFamily::Complete, 6, 6, 1);
    assert_eq!(unique.termination, Termination::Completed);
    let anonymous = ModelAssumptions {
        agent_ids: AgentIdModel::Anonymous,
        ..ModelAssumptions::default()
    };
    // Anonymous agents on one node each volunteer with probability 1/m, so
    // the run is seeded randomness rather than a fixed order: it differs
    // across seeds.
    let rounds: BTreeSet<u64> = (0..12)
        .map(|seed| walk(&anonymous, GraphFamily::Complete, 6, 6, seed).rounds)
        .collect();
    assert!(rounds.len() > 1, "{rounds:?}");
}

#[test]
fn node_labels_let_agents_avoid_known_claimed_nodes() {
    let anonymous = ModelAssumptions::default();
    let labelled = ModelAssumptions {
        node_ids: NodeIdModel::Labelled,
        ..ModelAssumptions::default()
    };
    let moves = |model: &ModelAssumptions| -> u64 {
        (0..20)
            .map(|seed| {
                let row = run(under(*model, GraphFamily::Path, 30, 15, seed));
                assert!(row.completed());
                row.metrics.agent_moves
            })
            .sum()
    };
    let without = moves(&anonymous);
    let with = moves(&labelled);
    assert!(with < without, "labelled {with} vs anonymous {without}");
    for seed in 0..3 {
        assert_dispersed(&walk(
            &labelled,
            GraphFamily::Grid { columns: 4 },
            12,
            12,
            seed,
        ));
    }
    let row = run(under(labelled, GraphFamily::Path, 6, 4, 1));
    assert_eq!(row.assumptions.node_ids, NodeIdModel::Labelled);
    assert!(results_to_json(&[row]).contains("\"node_ids\":\"labelled\""));
}

#[test]
fn more_agents_than_nodes_is_an_explicit_opt_in() {
    // Refused by default, whatever the algorithm.
    assert_eq!(
        prepare_run(request(GraphFamily::Complete, 6, 9, 1)),
        Err(RunError::InvalidConfiguration(
            InvalidConfiguration::TooManyAgents {
                agents: 9,
                nodes: 6
            }
        ))
    );
    let crowded = ModelAssumptions {
        allow_crowded: true,
        ..ModelAssumptions::default()
    };
    for (family, nodes) in [
        (GraphFamily::Complete, 6),
        (GraphFamily::Star, 7),
        (GraphFamily::Path, 6),
        (GraphFamily::Hypercube, 8),
    ] {
        for seed in 0..4 {
            let agents = 2 * nodes + 1;
            let result = walk(&crowded, family.clone(), nodes, agents, seed);
            assert_eq!(result.termination, Termination::Completed);
            // Every agent settles, and none of them piles up: no node holds
            // more than ceil(k / n).
            assert_eq!(result.settled, agents);
            assert!(result.agents.iter().all(|agent| agent.settled));
            let bound = agents.div_ceil(nodes);
            let mut held = vec![0_usize; nodes];
            for agent in &result.agents {
                held[agent.node.index()] += 1;
            }
            assert!(held.iter().all(|&count| count <= bound), "{held:?}");
        }
    }
    let row = run(under(crowded, GraphFamily::Complete, 6, 9, 1));
    assert!(row.completed());
    assert_eq!(row.agents, 9);
    assert_eq!(row.metrics.settlements, 9);
    assert!(results_to_json(&[row]).contains("\"allow_crowded\":true"));
}

#[test]
fn the_crowded_opt_in_is_refused_by_the_dispersion_algorithms() {
    let crowded = ModelAssumptions {
        allow_crowded: true,
        ..ModelAssumptions::default()
    };
    for algorithm in [
        Algorithm::DropAndFreeze,
        Algorithm::RootedDisp,
        Algorithm::GeneralDisp,
        Algorithm::P1Tree,
    ] {
        let mut crowded_request = under(crowded, GraphFamily::Complete, 6, 9, 1);
        crowded_request.algorithm = algorithm;
        assert!(
            matches!(rejection(crowded_request), RunError::Message(ref text) if text.contains("count")),
            "{algorithm:?}"
        );
    }
    // Without the opt-in, k <= n validation is untouched.
    let mut plain = request(GraphFamily::Complete, 6, 7, 1);
    plain.algorithm = Algorithm::RootedDisp;
    assert!(matches!(
        rejection(plain),
        RunError::InvalidConfiguration(_)
    ));
    let direct = simulate(
        &generate_graph_with_direction(
            &GraphSpec::new(GraphFamily::Complete, 4),
            PortAssignment::Canonical,
            1,
            EdgeDirection::Undirected,
        )
        .unwrap(),
        &[NodeId(0); 5],
        &ModelAssumptions::default(),
        1,
        10,
        ComplexityMetrics::default(),
    );
    assert_eq!(
        direct.unwrap_err(),
        WalkError::TooManyAgents {
            agents: 5,
            nodes: 4
        }
    );
}

// --- S#19: randomized algorithm -------------------------------------------

#[test]
fn runs_are_reproducible_from_the_seed_and_vary_across_seeds() {
    let model = ModelAssumptions {
        communication: CommunicationModel::HHop(2),
        dynamics: EdgeDynamics::OneIntervalConnected,
        faults: FaultModel::Crash { count: 1 },
        ..ModelAssumptions::default()
    };
    let first = run(under(model, GraphFamily::Grid { columns: 5 }, 25, 20, 33));
    assert_eq!(
        first,
        run(under(model, GraphFamily::Grid { columns: 5 }, 25, 20, 33))
    );
    let moves: BTreeSet<u64> = (0..10)
        .map(|seed| {
            run(under(
                ModelAssumptions::default(),
                GraphFamily::Grid { columns: 5 },
                25,
                20,
                seed,
            ))
            .metrics
            .agent_moves
        })
        .collect();
    assert!(
        moves.len() > 3,
        "randomized runs must differ by seed: {moves:?}"
    );
}

#[test]
fn the_randomized_walk_is_a_reference_algorithm() {
    let row = run(request(GraphFamily::Cycle, 8, 4, 2));
    assert_eq!(row.algorithm, Algorithm::RandomWalkDisp);
    assert!(row.completed());
    assert_eq!(row.metrics.settlements, 4);
    assert_eq!(row.metrics.rounds, row.metrics.macro_rounds);
    assert!(results_to_json(&[row]).contains("\"algorithm\":\"random_walk_disp\""));
}

#[test]
fn a_round_limit_ends_the_walk_early() {
    let mut limited = request(GraphFamily::Path, 40, 40, 1);
    limited.round_limit = Some(2);
    let row = run(limited);
    assert_eq!(row.termination, Termination::RoundLimitReached { limit: 2 });
    assert_eq!(row.metrics.rounds, 2);
}

#[test]
fn the_walk_runs_only_under_the_synchronous_scheduler() {
    let mut asynchronous = request(GraphFamily::Path, 6, 3, 1);
    asynchronous.scheduler = SchedulerModel::Asynchronous;
    assert!(matches!(rejection(asynchronous), RunError::Message(_)));
}

#[test]
fn sweeps_of_assumption_runs_are_order_stable_across_workers() {
    let model = ModelAssumptions {
        faults: FaultModel::WeakByzantine { count: 1 },
        communication: CommunicationModel::HHop(1),
        ..ModelAssumptions::default()
    };
    let spec = SweepSpec::new(under(model, GraphFamily::Hypercube, 16, 8, 1))
        .with_agent_counts(vec![4, 8])
        .with_seeds(vec![1, 2, 3]);
    let one = run_sweep_parallel(&BuiltinRunner, &spec, 1);
    let four = run_sweep_parallel(&BuiltinRunner, &spec, 4);
    assert_eq!(one, four);
    assert_eq!(one.len(), 6);
    assert!(one.iter().all(|row| row.as_ref().unwrap().completed()));
}

// --- the classic algorithms keep their model ------------------------------

#[test]
fn classic_algorithms_refuse_every_non_default_axis() {
    let cases = [
        ModelAssumptions {
            dynamics: EdgeDynamics::OneIntervalConnected,
            ..ModelAssumptions::default()
        },
        ModelAssumptions {
            direction: EdgeDirection::Directed,
            ..ModelAssumptions::default()
        },
        ModelAssumptions {
            faults: FaultModel::Crash { count: 1 },
            ..ModelAssumptions::default()
        },
        ModelAssumptions {
            communication: CommunicationModel::Global,
            ..ModelAssumptions::default()
        },
        ModelAssumptions {
            node_memory: NodeMemoryModel::Whiteboard { max_bits: 2 },
            ..ModelAssumptions::default()
        },
        ModelAssumptions {
            agent_ids: AgentIdModel::Anonymous,
            ..ModelAssumptions::default()
        },
        ModelAssumptions {
            node_ids: NodeIdModel::Labelled,
            ..ModelAssumptions::default()
        },
    ];
    for model in cases {
        for algorithm in [Algorithm::DropAndFreeze, Algorithm::RootedDisp] {
            let mut classic = under(model, GraphFamily::Complete, 8, 4, 1);
            classic.algorithm = algorithm;
            assert!(
                matches!(rejection(classic), RunError::Message(ref text) if text.contains("classic model")),
                "{algorithm:?} {model:?}"
            );
        }
    }
    // The default model still runs them, on the new topologies too.
    for family in [
        GraphFamily::Hypercube,
        GraphFamily::Bipartite { left: None },
        GraphFamily::BalancedTree { branching: 2 },
    ] {
        let nodes = match family {
            GraphFamily::Hypercube => 16,
            GraphFamily::BalancedTree { .. } => 15,
            _ => 8,
        };
        let mut classic = request(family, nodes, 4, 1);
        classic.algorithm = Algorithm::DropAndFreeze;
        assert!(run(classic).completed());
    }
}
