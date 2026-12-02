//! The two literature algorithms for the new assumption axes, through the
//! runner: crash-tolerant DFS dispersion (Pattanayak, Sharma and Mandal,
//! ICDCN 2021 Adjunct) and dynamic-graph dispersion with global communication
//! (Kshemkalyani, Molla and Sharma, ICDCS 2020).

use ccm_core::{
    AgentIdModel, Algorithm, CommunicationModel, EdgeDynamics, FaultModel, ModelAssumptions,
    NodeId, NodeIdModel, PortAssignment, SchedulerModel,
};
use ccm_experiments::{
    execute_one, BuiltinRunner, GraphFamily, GraphSpec, PlacementSpec, RunError, RunRequest,
    RunResult,
};
use std::collections::BTreeSet;

fn request(
    algorithm: Algorithm,
    family: GraphFamily,
    nodes: usize,
    agents: usize,
    seed: u64,
    model: ModelAssumptions,
) -> RunRequest {
    RunRequest {
        algorithm,
        graph: GraphSpec::new(family, nodes),
        port_assignment: PortAssignment::Random,
        placement: PlacementSpec::SingleNode { node: NodeId(0) },
        agents,
        seed,
        round_limit: None,
        scheduler: SchedulerModel::Synchronous,
        labels: Vec::new(),
        assumptions: model,
    }
}

fn crash(count: usize) -> ModelAssumptions {
    ModelAssumptions {
        faults: FaultModel::Crash { count },
        ..ModelAssumptions::default()
    }
}

fn dynamic(dynamics: EdgeDynamics) -> ModelAssumptions {
    ModelAssumptions {
        dynamics,
        communication: CommunicationModel::Global,
        node_ids: NodeIdModel::Labelled,
        ..ModelAssumptions::default()
    }
}

fn refusal(request: RunRequest) -> String {
    match execute_one(&BuiltinRunner, request) {
        Err(RunError::Message(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn distinct(result: &RunResult) -> usize {
    result
        .final_positions
        .as_ref()
        .expect("the run reports where agents ended")
        .iter()
        .collect::<BTreeSet<_>>()
        .len()
}

#[test]
fn fault_tolerant_survivors_end_on_distinct_nodes() {
    let families = [
        (GraphFamily::Path, 14),
        (GraphFamily::Cycle, 12),
        (GraphFamily::Grid { columns: 4 }, 16),
        (GraphFamily::RandomConnected { extra_edges: 5 }, 14),
    ];
    for (family, nodes) in families {
        for seed in 0..25 {
            let agents = nodes - 2;
            let row = execute_one(
                &BuiltinRunner,
                request(
                    Algorithm::FaultTolerantDisp,
                    family.clone(),
                    nodes,
                    agents,
                    seed,
                    crash(3),
                ),
            )
            .unwrap();
            assert!(row.completed(), "{family:?} seed {seed}: {row:?}");
            // Crashed agents stay where they halted, so count the honest ones:
            // everyone that is still settled stands alone.
            let settled = row.settled_agents.unwrap();
            assert_eq!(settled, agents - row.fault_report.crashed);
            let positions = row.final_positions.as_ref().unwrap();
            assert_eq!(positions.len(), agents);
            assert!(distinct(&row) >= settled);
        }
    }
}

#[test]
fn fault_tolerant_without_faults_matches_a_plain_dfs_dispersion() {
    let row = execute_one(
        &BuiltinRunner,
        request(
            Algorithm::FaultTolerantDisp,
            GraphFamily::Grid { columns: 3 },
            9,
            9,
            1,
            ModelAssumptions::default(),
        ),
    )
    .unwrap();
    assert!(row.completed());
    assert_eq!(distinct(&row), 9);
    assert_eq!(row.metrics.settlements, 9);
}

#[test]
fn fault_tolerant_refuses_what_it_is_not_written_for() {
    let base = |model: ModelAssumptions| {
        request(
            Algorithm::FaultTolerantDisp,
            GraphFamily::Cycle,
            10,
            5,
            1,
            model,
        )
    };
    let byzantine = ModelAssumptions {
        faults: FaultModel::WeakByzantine { count: 1 },
        ..ModelAssumptions::default()
    };
    assert!(refusal(base(byzantine)).contains("crash faults only"));
    let dynamics = ModelAssumptions {
        dynamics: EdgeDynamics::OneIntervalConnected,
        ..ModelAssumptions::default()
    };
    assert!(refusal(base(dynamics)).contains("static"));
    let silent = ModelAssumptions {
        communication: CommunicationModel::None,
        ..ModelAssumptions::default()
    };
    assert!(refusal(base(silent)).contains("face to face"));
    let anonymous = ModelAssumptions {
        agent_ids: AgentIdModel::Anonymous,
        ..ModelAssumptions::default()
    };
    assert!(refusal(base(anonymous)).contains("unique agent IDs"));
    let mut scattered = base(ModelAssumptions::default());
    scattered.placement = PlacementSpec::Dispersed;
    assert!(matches!(
        execute_one(&BuiltinRunner, scattered),
        Err(RunError::RequiresRootedStart { .. })
    ));
}

#[test]
fn dynamic_disp_takes_k_minus_one_rounds_from_a_rooted_start() {
    for (family, nodes) in [
        (GraphFamily::Path, 12),
        (GraphFamily::Cycle, 11),
        (GraphFamily::Complete, 8),
        (GraphFamily::RandomConnected { extra_edges: 6 }, 13),
    ] {
        for seed in 0..20 {
            for dynamics in [EdgeDynamics::Static, EdgeDynamics::OneIntervalConnected] {
                let agents = nodes;
                let row = execute_one(
                    &BuiltinRunner,
                    request(
                        Algorithm::DynamicDisp,
                        family.clone(),
                        nodes,
                        agents,
                        seed,
                        dynamic(dynamics),
                    ),
                )
                .unwrap();
                assert!(row.completed(), "{family:?} {dynamics:?} seed {seed}");
                assert_eq!(row.metrics.rounds, agents as u64 - 1);
                assert_eq!(distinct(&row), agents);
                assert_eq!(row.settled_agents, Some(agents));
            }
        }
    }
}

#[test]
fn dynamic_disp_from_scattered_starts_gains_one_node_a_round() {
    let mut scattered = request(
        Algorithm::DynamicDisp,
        GraphFamily::Cycle,
        12,
        9,
        4,
        dynamic(EdgeDynamics::OneIntervalConnected),
    );
    scattered.placement = PlacementSpec::Clustered {
        centers: vec![NodeId(0), NodeId(4), NodeId(8)],
    };
    let row = execute_one(&BuiltinRunner, scattered).unwrap();
    let occupied_at_start = row.starts.iter().collect::<BTreeSet<_>>().len() as u64;
    assert!(row.completed());
    assert_eq!(row.metrics.rounds, 9 - occupied_at_start);
}

#[test]
fn dynamic_disp_refuses_the_models_the_paper_rules_out() {
    let base = |model: ModelAssumptions| {
        request(Algorithm::DynamicDisp, GraphFamily::Cycle, 10, 6, 1, model)
    };
    let local = ModelAssumptions {
        communication: CommunicationModel::Local,
        ..dynamic(EdgeDynamics::OneIntervalConnected)
    };
    assert!(refusal(base(local)).contains("global communication"));
    let blind = ModelAssumptions {
        node_ids: NodeIdModel::Anonymous,
        ..dynamic(EdgeDynamics::OneIntervalConnected)
    };
    assert!(refusal(base(blind)).contains("1-neighbourhood knowledge"));
    let periodic = dynamic(EdgeDynamics::Periodic { period: 3 });
    assert!(refusal(base(periodic)).contains("connected in every round"));
    let faulty = ModelAssumptions {
        faults: FaultModel::Crash { count: 1 },
        ..dynamic(EdgeDynamics::OneIntervalConnected)
    };
    assert!(refusal(base(faulty)).contains("without faults"));
    // The classic model is not this algorithm's model either.
    assert!(refusal(base(ModelAssumptions::default())).contains("global communication"));
}

#[test]
fn the_existing_algorithms_still_refuse_non_default_models() {
    let row = execute_one(
        &BuiltinRunner,
        request(Algorithm::RootedDisp, GraphFamily::Path, 6, 4, 1, crash(1)),
    );
    match row {
        Err(RunError::Message(message)) => {
            assert!(message.contains("fault-tolerant-disp"), "{message}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}
