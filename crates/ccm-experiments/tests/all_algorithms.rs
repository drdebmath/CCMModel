//! Properties every algorithm must have, checked once for all six dispersion
//! and leader election runs, and for rendezvous and the BFS tree where they
//! apply. Leader election runs here in its rooted mode, `RootedDisp` first,
//! because these tests start every agent on one node; the BFS tree starts
//! dispersed, so it is checked apart.

mod common;

use ccm_algorithms::drop_and_freeze::DropStatus;
use ccm_algorithms::general_disp::GeneralRole;
use ccm_algorithms::help_by_scouts::HelpStatus;
use ccm_algorithms::p1tree::P1Status;
use ccm_algorithms::rooted_disp::RootedRole;
use ccm_core::{ComplexityMetrics, NodeId, PortAssignment, PortGraph, Termination};
use ccm_experiments::{generate_graph, GraphFamily, GraphSpec};
use ccm_trace::{FullTrace, NoTrace, Recorder};
use common::{graph, rooted};

/// Runs one algorithm with the given recorder and returns its final state,
/// rendered for comparison, and its metrics.
fn summary<R: Recorder>(
    algorithm: &str,
    g: &PortGraph,
    starts: &[NodeId],
    recorder: R,
) -> (String, ComplexityMetrics) {
    match algorithm {
        "drop_and_freeze" => {
            let mut metrics = ComplexityMetrics::default();
            let run = ccm_algorithms::drop_and_freeze::simulate_with(
                g,
                starts,
                1_000,
                &mut metrics,
                ccm_algorithms::drop_and_freeze::SharedRecorder::new(recorder),
            )
            .unwrap();
            (
                format!("{:?} {:?}", run.final_state, run.termination),
                metrics,
            )
        }
        "help_by_scouts" => {
            let (result, metrics, _) = ccm_algorithms::help_by_scouts::simulate(
                g,
                starts,
                1_000,
                ComplexityMetrics::default(),
                recorder,
            )
            .unwrap();
            (format!("{result:?}"), metrics)
        }
        "p1tree" => {
            let (result, metrics, _) = ccm_algorithms::p1tree::simulate(
                g,
                starts,
                1_000,
                ComplexityMetrics::default(),
                recorder,
            )
            .unwrap();
            (format!("{result:?}"), metrics)
        }
        "rooted_disp" => {
            let (result, metrics, _) = ccm_algorithms::rooted_disp::simulate(
                g,
                starts,
                1_000,
                ComplexityMetrics::default(),
                recorder,
            )
            .unwrap();
            (format!("{result:?}"), metrics)
        }
        "general_disp" => {
            let (result, metrics, _) = ccm_algorithms::general_disp::simulate(
                g,
                starts,
                1_000_000,
                ComplexityMetrics::default(),
                recorder,
            )
            .unwrap();
            // Events are kept only for a listening recorder; the rest must
            // not depend on it.
            let mut result = result;
            result.events.clear();
            result.roles.clear();
            (format!("{result:?}"), metrics)
        }
        "leader_election" => {
            let (result, metrics, _) = ccm_algorithms::leader_election::simulate(
                g,
                starts,
                1_000_000,
                ComplexityMetrics::default(),
                recorder,
            )
            .unwrap();
            (format!("{result:?}"), metrics)
        }
        "mis" => {
            let (result, metrics, _) = ccm_algorithms::mis::simulate(
                g,
                starts,
                1_000_000,
                ComplexityMetrics::default(),
                recorder,
            )
            .unwrap();
            (format!("{result:?}"), metrics)
        }
        "mis_general" => {
            let (result, metrics, _) = ccm_algorithms::mis_general::simulate(
                g,
                starts,
                1_000_000,
                ComplexityMetrics::default(),
                recorder,
            )
            .unwrap();
            (format!("{result:?}"), metrics)
        }
        other => unreachable!("unknown algorithm {other}"),
    }
}

const ALGORITHMS: [&str; 8] = [
    "drop_and_freeze",
    "help_by_scouts",
    "p1tree",
    "rooted_disp",
    "general_disp",
    "leader_election",
    "mis",
    "mis_general",
];

fn cases() -> Vec<PortGraph> {
    vec![
        graph(&[(0, 1), (1, 2), (2, 3)], 4),
        graph(&[(0, 1), (1, 2), (2, 3), (3, 0), (0, 2)], 4),
        graph(&[(0, 1), (0, 2), (1, 3), (1, 4)], 5),
    ]
}

#[test]
fn the_same_input_gives_the_same_result() {
    for algorithm in ALGORITHMS {
        for g in cases() {
            let starts = rooted(g.node_count());
            let first = summary(algorithm, &g, &starts, NoTrace);
            let second = summary(algorithm, &g, &starts, NoTrace);
            assert_eq!(first, second, "{algorithm}");
        }
    }
}

/// Where each agent ended, whether it settled, and the home it claims. A
/// Drop-and-Freeze agent never leaves the node it settles at, so its node is
/// its home.
#[allow(clippy::too_many_lines)]
fn final_placement(
    algorithm: &str,
    g: &PortGraph,
    starts: &[NodeId],
) -> (Termination, Vec<(NodeId, bool, Option<NodeId>)>) {
    const LIMIT: u64 = 1_000_000;
    match algorithm {
        "drop_and_freeze" => {
            let result = ccm_algorithms::drop_and_freeze::simulate(g, starts, LIMIT).unwrap();
            let agents = result.final_state.agents.iter().map(|agent| {
                let settled = agent.status == DropStatus::Settled;
                (agent.node, settled, settled.then_some(agent.node))
            });
            (result.termination, agents.collect())
        }
        "help_by_scouts" => {
            let (result, _, _) = ccm_algorithms::help_by_scouts::simulate(
                g,
                starts,
                LIMIT,
                ComplexityMetrics::default(),
                NoTrace,
            )
            .unwrap();
            let agents = result
                .agents
                .iter()
                .map(|agent| (agent.node, agent.status == HelpStatus::Settled, agent.home));
            (result.termination, agents.collect())
        }
        "p1tree" => {
            let (result, _, _) = ccm_algorithms::p1tree::simulate(
                g,
                starts,
                LIMIT,
                ComplexityMetrics::default(),
                NoTrace,
            )
            .unwrap();
            let agents = result
                .agents
                .iter()
                .map(|agent| (agent.node, agent.status == P1Status::Settled, agent.home));
            (result.termination, agents.collect())
        }
        "rooted_disp" => {
            let (result, _, _) = ccm_algorithms::rooted_disp::simulate(
                g,
                starts,
                LIMIT,
                ComplexityMetrics::default(),
                NoTrace,
            )
            .unwrap();
            let agents = result
                .agents
                .iter()
                .map(|agent| (agent.node, agent.role == RootedRole::Settler, agent.home));
            (result.termination, agents.collect())
        }
        "general_disp" => {
            let (result, _, _) = ccm_algorithms::general_disp::simulate(
                g,
                starts,
                LIMIT,
                ComplexityMetrics::default(),
                NoTrace,
            )
            .unwrap();
            // GeneralDisp's last leader does not settle: it waits alone on its
            // node (Section 4.1), which therefore counts as its home here.
            let agents = result.agents.iter().map(|agent| match agent.role {
                GeneralRole::Settler => (agent.node, true, agent.home),
                GeneralRole::WaitingLeader => (agent.node, true, Some(agent.node)),
                _ => (agent.node, false, agent.home),
            });
            (result.termination, agents.collect())
        }
        "leader_election" => {
            let (result, _, _) = ccm_algorithms::leader_election::simulate(
                g,
                starts,
                LIMIT,
                ComplexityMetrics::default(),
                NoTrace,
            )
            .unwrap();
            let agents = result
                .agents
                .iter()
                .map(|agent| (agent.node, agent.home.is_some(), agent.home));
            (result.termination, agents.collect())
        }
        "mis" => {
            let (result, _, _) = ccm_algorithms::mis::simulate(
                g,
                starts,
                LIMIT,
                ComplexityMetrics::default(),
                NoTrace,
            )
            .unwrap();
            let agents = result
                .agents
                .iter()
                .map(|agent| (agent.node, agent.home.is_some(), agent.home));
            (result.termination, agents.collect())
        }
        "mis_general" => {
            let (result, _, _) = ccm_algorithms::mis_general::simulate(
                g,
                starts,
                LIMIT,
                ComplexityMetrics::default(),
                NoTrace,
            )
            .unwrap();
            let agents = result
                .agents
                .iter()
                .map(|agent| (agent.node, agent.home.is_some(), agent.home));
            (result.termination, agents.collect())
        }
        other => unreachable!("unknown algorithm {other}"),
    }
}

/// The dispersion property itself: every run ends with each agent settled,
/// standing on its own home, and no node holding more than one agent.
#[test]
fn every_run_ends_with_at_most_one_agent_per_node() {
    let families = [
        GraphFamily::Path,
        GraphFamily::Cycle,
        GraphFamily::Star,
        GraphFamily::Complete,
        GraphFamily::Tree { branching: 3 },
        GraphFamily::Grid { columns: 3 },
        GraphFamily::RandomConnected { extra_edges: 8 },
        GraphFamily::RandomBoundedDegree { max_degree: 3 },
    ];
    let ports = [
        PortAssignment::Canonical,
        PortAssignment::Random,
        PortAssignment::Adversarial,
    ];
    let nodes = 10;
    for algorithm in ALGORITHMS {
        for family in &families {
            for assignment in ports {
                for seed in 0..3 {
                    let g =
                        generate_graph(&GraphSpec::new(family.clone(), nodes), assignment, seed)
                            .unwrap();
                    for agents in [4, nodes] {
                        // Leader election and both MIS need one agent per node.
                        let per_node = ["leader_election", "mis", "mis_general"];
                        if per_node.contains(&algorithm) && agents != nodes {
                            continue;
                        }
                        let case = format!(
                            "{algorithm} on {} with {assignment:?} ports, seed {seed}, \
                             {agents} agents",
                            family.label()
                        );
                        let (termination, placed) = final_placement(algorithm, &g, &rooted(agents));
                        assert_eq!(termination, Termination::Completed, "{case}");
                        let mut occupied = vec![false; nodes];
                        for (index, &(node, settled, home)) in placed.iter().enumerate() {
                            assert!(settled, "{case}: agent {index} never settled");
                            assert_eq!(home, Some(node), "{case}: agent {index} is not home");
                            assert!(
                                !occupied[node.index()],
                                "{case}: node {} holds two agents",
                                node.0
                            );
                            occupied[node.index()] = true;
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn tracing_does_not_change_results_or_metrics() {
    for algorithm in ALGORITHMS {
        for g in cases() {
            let starts = rooted(g.node_count());
            let plain = summary(algorithm, &g, &starts, NoTrace);
            let traced = summary(algorithm, &g, &starts, FullTrace::new());
            assert_eq!(plain, traced, "{algorithm}");
        }
    }
}

/// Rendezvous is not a dispersion, so it is checked apart from the four
/// above: the same input gives the same result, and tracing changes nothing.
#[test]
fn rendezvous_is_deterministic_and_unchanged_by_tracing() {
    let trees = [
        graph(&[(0, 1), (1, 2), (2, 3)], 4),
        graph(&[(0, 1), (0, 2), (1, 3), (1, 4)], 5),
    ];
    for g in trees {
        let starts = [NodeId(0), NodeId(3)];
        let run = |traced: bool| {
            let limit = 1_000;
            let labels = [2, 9];
            if traced {
                let (result, metrics, _) = ccm_algorithms::rendezvous::simulate(
                    &g,
                    &starts,
                    &labels,
                    limit,
                    ComplexityMetrics::default(),
                    FullTrace::new(),
                )
                .unwrap();
                (result, metrics)
            } else {
                let (result, metrics, _) = ccm_algorithms::rendezvous::simulate(
                    &g,
                    &starts,
                    &labels,
                    limit,
                    ComplexityMetrics::default(),
                    NoTrace,
                )
                .unwrap();
                (result, metrics)
            }
        };
        assert_eq!(run(false), run(false));
        assert_eq!(run(false), run(true));
    }
}

/// The BFS tree is not a dispersion either, and starts one agent per node, so
/// it too is checked apart: the same input gives the same result, traced or
/// not, in both root modes.
#[test]
fn bfs_tree_is_deterministic_and_unchanged_by_tracing() {
    use ccm_algorithms::bfs_tree::{simulate, RootChoice};
    for g in cases() {
        let starts: Vec<NodeId> = (0..g.node_count())
            .rev()
            .map(|node| NodeId(u32::try_from(node).unwrap()))
            .collect();
        for root in [RootChoice::Known, RootChoice::Elected] {
            let run = |traced: bool| {
                if traced {
                    let (result, metrics, _) = simulate(
                        &g,
                        &starts,
                        root,
                        1_000_000,
                        ComplexityMetrics::default(),
                        FullTrace::new(),
                    )
                    .unwrap();
                    (result, metrics)
                } else {
                    let (result, metrics, _) = simulate(
                        &g,
                        &starts,
                        root,
                        1_000_000,
                        ComplexityMetrics::default(),
                        NoTrace,
                    )
                    .unwrap();
                    (result, metrics)
                }
            };
            assert_eq!(run(false), run(false), "{root:?}");
            assert_eq!(run(false), run(true), "{root:?}");
            assert_eq!(run(false).0.termination, Termination::Completed);
        }
    }
}
