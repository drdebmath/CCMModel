//! Golden-file check: a fixed sweep over every algorithm must reproduce
//! `tests/golden/sweep.csv` byte for byte. Rooted runs of every dispersion
//! algorithm come first, then a multi-start comparison of the algorithms
//! defined for scattered starts on identical inputs, then leader election
//! with one agent per node, dispersed and rooted, then MIS and rendezvous, then the
//! BFS tree from a known root and after leader election, then MIS from an
//! arbitrary start.
//!
//! A refactor passes only if it changes no result and no metric. A change that
//! is meant to alter behaviour regenerates the file in the same commit, with
//! `CCM_UPDATE_GOLDEN=1 cargo test -p ccm-experiments --test golden`, so the
//! difference is reviewed rather than discovered.

use ccm_core::{Algorithm, NodeId, PortAssignment, SchedulerModel};
use ccm_experiments::{
    results_to_csv, run_sweep_parallel, BuiltinRunner, GraphFamily, GraphSpec, PlacementSpec,
    RunRequest, SweepSpec,
};
use std::path::PathBuf;

/// Every algorithm under the synchronous scheduler, and `RootedAsync` also
/// under a random one, so its asynchronous behaviour is pinned too.
const RUNS: [(Algorithm, SchedulerModel); 7] = [
    (Algorithm::DropAndFreeze, SchedulerModel::Synchronous),
    (Algorithm::HelpByScouts, SchedulerModel::Synchronous),
    (Algorithm::P1Tree, SchedulerModel::Synchronous),
    (Algorithm::RootedAsync, SchedulerModel::Synchronous),
    (Algorithm::RootedAsync, SchedulerModel::Asynchronous),
    (Algorithm::RootedDisp, SchedulerModel::Synchronous),
    (Algorithm::GeneralDisp, SchedulerModel::Synchronous),
];

/// Algorithms the runner accepts with agents on several nodes.
const MULTI_START: [Algorithm; 2] = [Algorithm::DropAndFreeze, Algorithm::GeneralDisp];

const FAMILIES: [GraphFamily; 8] = [
    GraphFamily::Path,
    GraphFamily::Cycle,
    GraphFamily::Star,
    GraphFamily::Complete,
    GraphFamily::Tree { branching: 2 },
    GraphFamily::Grid { columns: 4 },
    GraphFamily::RandomConnected { extra_edges: 6 },
    GraphFamily::RandomBoundedDegree { max_degree: 4 },
];

const PORTS: [PortAssignment; 3] = [
    PortAssignment::Canonical,
    PortAssignment::Random,
    PortAssignment::Adversarial,
];

fn sweep_csv() -> String {
    let mut results = Vec::new();
    for (algorithm, scheduler) in RUNS {
        for family in FAMILIES {
            for port_assignment in PORTS {
                let base = RunRequest {
                    algorithm,
                    graph: GraphSpec::new(family.clone(), 12),
                    port_assignment,
                    placement: PlacementSpec::SingleNode { node: NodeId(0) },
                    agents: 6,
                    seed: 1,
                    round_limit: None,
                    scheduler,
                    labels: Vec::new(),
                    assumptions: ccm_core::ModelAssumptions::default(),
                };
                let spec = SweepSpec::new(base)
                    .with_node_counts(vec![12, 40])
                    .with_agent_counts(vec![6, 12])
                    .with_seeds(vec![1, 2, 3]);
                for result in run_sweep_parallel(&BuiltinRunner, &spec, 4) {
                    let mut result = result.expect("every golden configuration runs");
                    // The build commit is not a simulation result.
                    result.git_commit = "unknown";
                    results.push(result);
                }
            }
        }
    }
    // Multi-start comparison: the same graphs, seeds and starts for each.
    let placements = [
        PlacementSpec::UniformRandom { distinct_nodes: 3 },
        PlacementSpec::Clustered {
            centers: vec![NodeId(0), NodeId(7)],
        },
    ];
    for algorithm in MULTI_START {
        for family in FAMILIES {
            for port_assignment in PORTS {
                for placement in &placements {
                    let base = RunRequest {
                        algorithm,
                        graph: GraphSpec::new(family.clone(), 12),
                        port_assignment,
                        placement: placement.clone(),
                        agents: 6,
                        seed: 1,
                        round_limit: None,
                        scheduler: SchedulerModel::Synchronous,
                        labels: Vec::new(),
                        assumptions: ccm_core::ModelAssumptions::default(),
                    };
                    let spec = SweepSpec::new(base)
                        .with_node_counts(vec![12, 40])
                        .with_agent_counts(vec![6, 12])
                        .with_seeds(vec![1, 2, 3]);
                    for result in run_sweep_parallel(&BuiltinRunner, &spec, 4) {
                        let mut result = result.expect("every golden configuration runs");
                        result.git_commit = "unknown";
                        results.push(result);
                    }
                }
            }
        }
    }
    // Leader election needs as many agents as nodes, so each node count is
    // its own sweep.
    let placements = [
        PlacementSpec::Dispersed,
        PlacementSpec::SingleNode { node: NodeId(0) },
    ];
    for family in FAMILIES {
        for port_assignment in PORTS {
            for placement in &placements {
                for nodes in [12, 40] {
                    let base = RunRequest {
                        algorithm: Algorithm::LeaderElection,
                        graph: GraphSpec::new(family.clone(), nodes),
                        port_assignment,
                        placement: placement.clone(),
                        agents: nodes,
                        seed: 1,
                        round_limit: None,
                        scheduler: SchedulerModel::Synchronous,
                        labels: Vec::new(),
                        assumptions: ccm_core::ModelAssumptions::default(),
                    };
                    let spec = SweepSpec::new(base).with_seeds(vec![1, 2, 3]);
                    for result in run_sweep_parallel(&BuiltinRunner, &spec, 4) {
                        let mut result = result.expect("every golden configuration runs");
                        result.git_commit = "unknown";
                        results.push(result);
                    }
                }
            }
        }
    }
    results.extend(rendezvous_rows());
    results.extend(mis_rows());
    results.extend(bfs_tree_rows());
    results.extend(mis_general_rows());
    results_to_csv(&results)
}

/// Rendezvous on the tree families, from the two ends of the node range,
/// with the default labels 1 and 2 and with 5 and 12.
fn rendezvous_rows() -> Vec<ccm_experiments::RunResult> {
    const TREES: [GraphFamily; 4] = [
        GraphFamily::Path,
        GraphFamily::Star,
        GraphFamily::Tree { branching: 2 },
        GraphFamily::RandomTree,
    ];
    let mut results = Vec::new();
    for family in TREES {
        for port_assignment in PORTS {
            for labels in [Vec::new(), vec![5, 12]] {
                for nodes in [12, 40] {
                    let base = RunRequest {
                        algorithm: Algorithm::Rendezvous,
                        graph: GraphSpec::new(family.clone(), nodes),
                        port_assignment,
                        placement: PlacementSpec::Explicit {
                            nodes: vec![NodeId(0), NodeId(u32::try_from(nodes - 1).unwrap())],
                        },
                        agents: 2,
                        seed: 1,
                        round_limit: None,
                        scheduler: SchedulerModel::Synchronous,
                        labels: labels.clone(),
                        assumptions: ccm_core::ModelAssumptions::default(),
                    };
                    let spec = SweepSpec::new(base).with_seeds(vec![1, 2, 3]);
                    for result in run_sweep_parallel(&BuiltinRunner, &spec, 4) {
                        let mut result = result.expect("every golden configuration runs");
                        result.git_commit = "unknown";
                        results.push(result);
                    }
                }
            }
        }
    }
    results
}

/// MIS by agents: one agent per node, all on node 0 (its rooted start).
fn mis_rows() -> Vec<ccm_experiments::RunResult> {
    let mut results = Vec::new();
    for family in FAMILIES {
        for port_assignment in PORTS {
            for nodes in [12, 40] {
                let base = RunRequest {
                    algorithm: Algorithm::Mis,
                    graph: GraphSpec::new(family.clone(), nodes),
                    port_assignment,
                    placement: PlacementSpec::SingleNode { node: NodeId(0) },
                    agents: nodes,
                    seed: 1,
                    round_limit: None,
                    scheduler: SchedulerModel::Synchronous,
                    labels: Vec::new(),
                    assumptions: ccm_core::ModelAssumptions::default(),
                };
                let spec = SweepSpec::new(base).with_seeds(vec![1, 2, 3]);
                for result in run_sweep_parallel(&BuiltinRunner, &spec, 4) {
                    let mut result = result.expect("every golden configuration runs");
                    result.git_commit = "unknown";
                    results.push(result);
                }
            }
        }
    }
    results
}

/// The BFS tree, from a known root and after leader election, with one agent
/// per node, dispersed. Each node count is its own sweep, as for leader
/// election.
fn bfs_tree_rows() -> Vec<ccm_experiments::RunResult> {
    let mut results = Vec::new();
    for algorithm in [Algorithm::BfsTree, Algorithm::LeaderElectionBfs] {
        for family in FAMILIES {
            for port_assignment in PORTS {
                for nodes in [12, 40] {
                    let base = RunRequest {
                        algorithm,
                        graph: GraphSpec::new(family.clone(), nodes),
                        port_assignment,
                        placement: PlacementSpec::Dispersed,
                        agents: nodes,
                        seed: 1,
                        round_limit: None,
                        scheduler: SchedulerModel::Synchronous,
                        labels: Vec::new(),
                        assumptions: ccm_core::ModelAssumptions::default(),
                    };
                    let spec = SweepSpec::new(base).with_seeds(vec![1, 2, 3]);
                    for result in run_sweep_parallel(&BuiltinRunner, &spec, 4) {
                        let mut result = result.expect("every golden configuration runs");
                        result.git_commit = "unknown";
                        results.push(result);
                    }
                }
            }
        }
    }
    results
}

/// MIS by agents from an arbitrary start: one agent per node, clustered and
/// uniform, on a few families.
fn mis_general_rows() -> Vec<ccm_experiments::RunResult> {
    const FEW: [GraphFamily; 4] = [
        GraphFamily::Path,
        GraphFamily::Star,
        GraphFamily::Grid { columns: 4 },
        GraphFamily::RandomConnected { extra_edges: 6 },
    ];
    let placements = [
        PlacementSpec::Clustered {
            centers: vec![NodeId(0), NodeId(7)],
        },
        PlacementSpec::UniformRandom { distinct_nodes: 3 },
    ];
    let mut results = Vec::new();
    for family in FEW {
        for port_assignment in PORTS {
            for placement in &placements {
                for nodes in [8, 12] {
                    let base = RunRequest {
                        algorithm: Algorithm::MisGeneral,
                        graph: GraphSpec::new(family.clone(), nodes),
                        port_assignment,
                        placement: placement.clone(),
                        agents: nodes,
                        seed: 1,
                        round_limit: None,
                        scheduler: SchedulerModel::Synchronous,
                        labels: Vec::new(),
                        assumptions: ccm_core::ModelAssumptions::default(),
                    };
                    let spec = SweepSpec::new(base).with_seeds(vec![1, 2, 3]);
                    for result in run_sweep_parallel(&BuiltinRunner, &spec, 4) {
                        let mut result = result.expect("every golden configuration runs");
                        result.git_commit = "unknown";
                        results.push(result);
                    }
                }
            }
        }
    }
    results
}

#[test]
fn sweep_matches_the_golden_file() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/sweep.csv");
    let actual = sweep_csv();
    if std::env::var_os("CCM_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &actual).expect("golden file is writable");
        return;
    }
    // A Windows checkout may convert the file to CRLF; the rows are what count.
    let expected = std::fs::read_to_string(&path)
        .expect("tests/golden/sweep.csv exists; regenerate it with CCM_UPDATE_GOLDEN=1")
        .replace("\r\n", "\n");
    if actual != expected {
        let line = actual
            .lines()
            .zip(expected.lines())
            .position(|(a, e)| a != e)
            .map_or_else(
                || "a missing or extra row".to_owned(),
                |i| format!("line {}", i + 1),
            );
        panic!(
            "sweep output differs from tests/golden/sweep.csv at {line}. If the change is \
             intended, regenerate with CCM_UPDATE_GOLDEN=1 and commit the new file."
        );
    }
}
