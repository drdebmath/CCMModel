#![allow(clippy::cast_possible_truncation)]

use ccm_core::{DeterministicRng, NodeId};
use core::fmt;

/// Initial-placement families.  A placement vector is always returned in
/// dense agent-ID order, so it is independent of map/set iteration order.
///
/// `Dispersed` puts every agent on its own node: the first `agents` nodes of a
/// permutation drawn from the seed. With as many agents as nodes, every node
/// holds exactly one agent. With more agents than nodes (a crowded run) it
/// deals the agents round-robin onto that permutation, so every node holds
/// `floor(k / n)` or `ceil(k / n)` agents, as the browser does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlacementSpec {
    SingleNode { node: NodeId },
    UniformRandom { distinct_nodes: usize },
    Clustered { centers: Vec<NodeId> },
    Dispersed,
    Explicit { nodes: Vec<NodeId> },
}

impl PlacementSpec {
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::SingleNode { node } => format!("single:{}", node.0),
            Self::UniformRandom { distinct_nodes } => format!("uniform:{distinct_nodes}"),
            Self::Clustered { centers } => format!(
                "clustered:{}",
                centers
                    .iter()
                    .map(|node| node.0.to_string())
                    .collect::<Vec<_>>()
                    .join(";")
            ),
            Self::Dispersed => "dispersed".to_owned(),
            Self::Explicit { nodes } => format!(
                "explicit:{}",
                nodes
                    .iter()
                    .map(|node| node.0.to_string())
                    .collect::<Vec<_>>()
                    .join(";")
            ),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlacementError {
    EmptyGraph,
    /// More agents than the placement budget allows.
    TooManyAgents {
        agents: usize,
        limit: usize,
    },
    InvalidNode(NodeId),
    InvalidDistinctNodeCount {
        requested: usize,
        available: usize,
    },
    EmptyCluster,
    AgentCountMismatch {
        expected: usize,
        actual: usize,
    },
}

impl fmt::Display for PlacementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for PlacementError {}

/// The most agents a placement may hold.
pub const MAX_AGENTS: usize = 10_000_000;

/// Deterministically places `agents` using only the supplied seed.
/// Produces a deterministic dense starting-node vector.
///
/// # Errors
///
/// Returns an error when a requested node, distinct-node count, cluster set,
/// or explicit agent count is invalid.
///
/// # Panics
///
/// Panics only if deterministic selection is attempted from a candidate set
/// already validated as non-empty.
pub fn place_agents(
    node_count: usize,
    agents: usize,
    placement: &PlacementSpec,
    seed: u64,
) -> Result<Vec<NodeId>, PlacementError> {
    if agents > MAX_AGENTS {
        return Err(PlacementError::TooManyAgents {
            agents,
            limit: MAX_AGENTS,
        });
    }
    if node_count == 0 {
        return if agents == 0 {
            Ok(Vec::new())
        } else {
            Err(PlacementError::EmptyGraph)
        };
    }

    match placement {
        PlacementSpec::SingleNode { node } => {
            validate_node(*node, node_count)?;
            Ok(vec![*node; agents])
        }
        PlacementSpec::UniformRandom { distinct_nodes } => {
            if *distinct_nodes == 0 || *distinct_nodes > node_count {
                return Err(PlacementError::InvalidDistinctNodeCount {
                    requested: *distinct_nodes,
                    available: node_count,
                });
            }
            let mut candidates: Vec<NodeId> = (0..node_count).map(|n| NodeId(n as u32)).collect();
            let mut rng = DeterministicRng::new(seed);
            rng.shuffle(&mut candidates);
            candidates.truncate(*distinct_nodes);
            Ok((0..agents)
                .map(|_| {
                    candidates[rng
                        .index(candidates.len())
                        .expect("non-empty candidate set")]
                })
                .collect())
        }
        PlacementSpec::Clustered { centers } => {
            if centers.is_empty() {
                return Err(PlacementError::EmptyCluster);
            }
            for &node in centers {
                validate_node(node, node_count)?;
            }
            let mut rng = DeterministicRng::new(seed);
            Ok((0..agents)
                .map(|_| centers[rng.index(centers.len()).expect("non-empty cluster")])
                .collect())
        }
        PlacementSpec::Dispersed => {
            let mut nodes: Vec<NodeId> = (0..node_count).map(|n| NodeId(n as u32)).collect();
            DeterministicRng::new(seed).shuffle(&mut nodes);
            // Up to one agent per node, then round-robin when crowded.
            Ok((0..agents).map(|agent| nodes[agent % node_count]).collect())
        }
        PlacementSpec::Explicit { nodes } => {
            if nodes.len() != agents {
                return Err(PlacementError::AgentCountMismatch {
                    expected: agents,
                    actual: nodes.len(),
                });
            }
            for &node in nodes {
                validate_node(node, node_count)?;
            }
            Ok(nodes.clone())
        }
    }
}

fn validate_node(node: NodeId, node_count: usize) -> Result<(), PlacementError> {
    if node.index() >= node_count {
        Err(PlacementError::InvalidNode(node))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_and_explicit_placements_preserve_agent_order() {
        assert_eq!(
            place_agents(4, 3, &PlacementSpec::SingleNode { node: NodeId(2) }, 0).unwrap(),
            vec![NodeId(2), NodeId(2), NodeId(2)]
        );
        assert_eq!(
            place_agents(
                4,
                3,
                &PlacementSpec::Explicit {
                    nodes: vec![NodeId(3), NodeId(1), NodeId(0)]
                },
                0
            )
            .unwrap(),
            vec![NodeId(3), NodeId(1), NodeId(0)]
        );
    }

    #[test]
    fn uniform_random_is_reproducible_and_uses_requested_pool() {
        let placement = PlacementSpec::UniformRandom { distinct_nodes: 3 };
        let first = place_agents(8, 40, &placement, 91).unwrap();
        let second = place_agents(8, 40, &placement, 91).unwrap();
        assert_eq!(first, second);
        assert!(first.iter().all(|node| node.index() < 8));
        assert!(
            first
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                <= 3
        );
    }

    #[test]
    fn dispersed_puts_every_agent_on_its_own_node() {
        for nodes in 1..=12 {
            for agents in 0..=nodes {
                for seed in 0..5 {
                    let first =
                        place_agents(nodes, agents, &PlacementSpec::Dispersed, seed).unwrap();
                    let second =
                        place_agents(nodes, agents, &PlacementSpec::Dispersed, seed).unwrap();
                    assert_eq!(first, second);
                    assert_eq!(first.len(), agents);
                    assert!(first.iter().all(|node| node.index() < nodes));
                    let distinct: std::collections::BTreeSet<_> = first.iter().collect();
                    assert_eq!(distinct.len(), agents, "{nodes} nodes, seed {seed}");
                }
            }
        }
        assert_eq!(PlacementSpec::Dispersed.label(), "dispersed");
        // Crowded: more agents than nodes deal round-robin, so no node holds
        // more than ceil(k / n) and none holds fewer than floor(k / n).
        for (nodes, agents) in [(3, 4), (3, 7), (2, 5), (5, 5)] {
            let starts = place_agents(nodes, agents, &PlacementSpec::Dispersed, 9).unwrap();
            assert_eq!(starts.len(), agents);
            let mut held = vec![0_usize; nodes];
            for node in &starts {
                held[node.index()] += 1;
            }
            assert!(held
                .iter()
                .all(|&count| count == agents / nodes || count == agents.div_ceil(nodes)));
        }
    }

    #[test]
    fn a_placement_over_the_agent_budget_is_refused_before_allocating() {
        assert_eq!(
            place_agents(
                4,
                usize::MAX,
                &PlacementSpec::SingleNode { node: NodeId(0) },
                0
            ),
            Err(PlacementError::TooManyAgents {
                agents: usize::MAX,
                limit: MAX_AGENTS
            })
        );
        assert!(place_agents(4, MAX_AGENTS + 1, &PlacementSpec::Dispersed, 0).is_err());
    }

    #[test]
    fn invalid_explicit_and_clustered_inputs_are_rejected() {
        assert!(matches!(
            place_agents(
                3,
                2,
                &PlacementSpec::Explicit {
                    nodes: vec![NodeId(0)]
                },
                0
            ),
            Err(PlacementError::AgentCountMismatch { .. })
        ));
        assert!(matches!(
            place_agents(3, 2, &PlacementSpec::Clustered { centers: vec![] }, 0),
            Err(PlacementError::EmptyCluster)
        ));
    }
}
