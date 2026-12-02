use crate::DeterministicRng;
use core::fmt;

macro_rules! dense_id {
    ($name:ident, $inner:ty) => {
        #[derive(Clone, Copy, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
        #[repr(transparent)]
        pub struct $name(pub $inner);

        impl $name {
            #[must_use]
            pub const fn index(self) -> usize {
                self.0 as usize
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }
    };
}

dense_id!(AgentId, u32);
dense_id!(NodeId, u32);
dense_id!(PortId, u16);

/// Visibility of agent identifiers to other agents.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AgentIdModel {
    /// Every agent exposes a globally unique identifier.
    #[default]
    Unique,
    /// Agents expose identifiers drawn from a smaller shared label space, so
    /// distinct agents may share the same visible label.
    Homonymous,
    /// Agents carry no visible identifier.
    Anonymous,
}

impl AgentIdModel {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Unique => "unique",
            Self::Homonymous => "homonymous",
            Self::Anonymous => "anonymous",
        }
    }
}

/// Visibility of node identifiers to agents visiting a node.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NodeIdModel {
    /// Nodes have no visible identifiers; agents see only degree and local ports.
    #[default]
    Anonymous,
    /// Nodes expose their unique [`NodeId`] label to visiting agents.
    Labelled,
}

impl NodeIdModel {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Anonymous => "anonymous",
            Self::Labelled => "labelled",
        }
    }
}

/// Computes the externally visible identifier for `agent` under `model`.
///
/// Under [`AgentIdModel::Homonymous`], identifiers are deterministically mapped
/// into `max(1, agent_count / 2)` buckets from `seed`, ensuring label reuse
/// whenever `agent_count >= 2`.
#[must_use]
pub fn visible_agent_id(
    agent: AgentId,
    model: AgentIdModel,
    agent_count: usize,
    seed: u64,
) -> Option<u32> {
    match model {
        AgentIdModel::Unique => Some(agent.0),
        AgentIdModel::Anonymous => None,
        AgentIdModel::Homonymous => {
            let buckets = (agent_count / 2).max(1);
            let mixed = seed ^ u64::from(agent.0).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut rng = DeterministicRng::new(mixed);
            let label = rng.index(buckets).unwrap_or(0);
            u32::try_from(label).ok()
        }
    }
}

/// Computes the visible node label under `model`.
#[must_use]
pub const fn visible_node_id(node: NodeId, model: NodeIdModel) -> Option<NodeId> {
    match model {
        NodeIdModel::Anonymous => None,
        NodeIdModel::Labelled => Some(node),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_agent_ids_respect_model() {
        assert_eq!(
            visible_agent_id(AgentId(3), AgentIdModel::Unique, 6, 42),
            Some(3)
        );
        assert_eq!(
            visible_agent_id(AgentId(3), AgentIdModel::Anonymous, 6, 42),
            None
        );
        let homonymous: Vec<u32> = (0..6)
            .map(|id| visible_agent_id(AgentId(id), AgentIdModel::Homonymous, 6, 42).unwrap())
            .collect();
        assert!(homonymous.iter().all(|&label| label < 3));
        // Pigeonhole principle: 6 agents into 3 buckets guarantees collisions.
        let distinct: std::collections::BTreeSet<u32> = homonymous.into_iter().collect();
        assert!(distinct.len() <= 3);
    }

    #[test]
    fn visible_node_ids_respect_model() {
        assert_eq!(visible_node_id(NodeId(4), NodeIdModel::Anonymous), None);
        assert_eq!(
            visible_node_id(NodeId(4), NodeIdModel::Labelled),
            Some(NodeId(4))
        );
    }
}
