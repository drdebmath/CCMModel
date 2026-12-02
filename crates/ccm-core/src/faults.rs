use crate::{AgentId, DeterministicRng, InvalidConfiguration};

/// Which agents fail, and how (Mobility Matters axis `faults`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FaultModel {
    /// Every agent follows the algorithm.
    #[default]
    None,
    /// `count` agents halt for good at a seeded round, in place.
    Crash { count: usize },
    /// `count` agents behave arbitrarily but cannot lie about their identity:
    /// they wander at random and claim to be settled.
    WeakByzantine { count: usize },
    /// As `WeakByzantine`, and the agents may also forge a visible identifier
    /// and corrupt the whiteboard of the node they stand on.
    StrongByzantine { count: usize },
}

/// How many faulty agents a run had and what became of them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FaultReport {
    /// Agents the fault model designated as faulty.
    pub configured: usize,
    /// Agents that crashed before the run ended.
    pub crashed: usize,
    /// Agents that acted as Byzantine.
    pub byzantine: usize,
}

impl FaultModel {
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::None => "none".to_owned(),
            Self::Crash { count } => format!("crash:{count}"),
            Self::WeakByzantine { count } => format!("weak-byzantine:{count}"),
            Self::StrongByzantine { count } => format!("strong-byzantine:{count}"),
        }
    }

    /// The number of faulty agents.
    #[must_use]
    pub const fn count(self) -> usize {
        match self {
            Self::None => 0,
            Self::Crash { count }
            | Self::WeakByzantine { count }
            | Self::StrongByzantine { count } => count,
        }
    }

    #[must_use]
    pub const fn is_crash(self) -> bool {
        matches!(self, Self::Crash { .. })
    }

    #[must_use]
    pub const fn is_byzantine(self) -> bool {
        matches!(
            self,
            Self::WeakByzantine { .. } | Self::StrongByzantine { .. }
        )
    }

    /// # Errors
    ///
    /// Returns [`InvalidConfiguration::InvalidFaults`] when more agents are
    /// faulty than exist, or a fault model names no faulty agent.
    pub fn validate(self, agents: usize) -> Result<(), InvalidConfiguration> {
        let count = self.count();
        if count > agents || (self != Self::None && count == 0) {
            return Err(InvalidConfiguration::InvalidFaults);
        }
        Ok(())
    }

    /// The faulty agents among `agents`, in ID order. Which agents they are
    /// depends on `seed` alone, so a run is reproducible.
    #[must_use]
    pub fn faulty_agents(self, agents: usize, seed: u64) -> Vec<AgentId> {
        let count = self.count().min(agents);
        if count == 0 {
            return Vec::new();
        }
        let mut ids: Vec<u32> = (0..agents)
            .map(|id| u32::try_from(id).unwrap_or(u32::MAX))
            .collect();
        DeterministicRng::new(seed ^ 0xFA17_5EED_0000_0001).shuffle(&mut ids);
        ids.truncate(count);
        ids.sort_unstable();
        ids.into_iter().map(AgentId).collect()
    }

    /// The round, from 1 to 4, at which `agent` crashes under a crash model.
    #[must_use]
    pub fn crash_round(agent: AgentId, seed: u64) -> u64 {
        let mixed = seed ^ u64::from(agent.0).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ 0xC4A5;
        1 + DeterministicRng::new(mixed).next_u64() % 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_counts_and_validation() {
        assert_eq!(FaultModel::None.label(), "none");
        assert_eq!(FaultModel::Crash { count: 2 }.label(), "crash:2");
        assert_eq!(
            FaultModel::WeakByzantine { count: 1 }.label(),
            "weak-byzantine:1"
        );
        assert_eq!(
            FaultModel::StrongByzantine { count: 3 }.label(),
            "strong-byzantine:3"
        );
        assert_eq!(FaultModel::None.count(), 0);
        assert!(FaultModel::Crash { count: 1 }.is_crash());
        assert!(FaultModel::StrongByzantine { count: 1 }.is_byzantine());
        assert!(!FaultModel::Crash { count: 1 }.is_byzantine());
        assert!(FaultModel::None.validate(0).is_ok());
        assert!(FaultModel::Crash { count: 3 }.validate(3).is_ok());
        assert_eq!(
            FaultModel::Crash { count: 4 }.validate(3),
            Err(InvalidConfiguration::InvalidFaults)
        );
        assert_eq!(
            FaultModel::WeakByzantine { count: 0 }.validate(3),
            Err(InvalidConfiguration::InvalidFaults)
        );
    }

    #[test]
    fn faulty_agents_are_seeded_distinct_and_sorted() {
        let model = FaultModel::Crash { count: 3 };
        let first = model.faulty_agents(10, 5);
        assert_eq!(first, model.faulty_agents(10, 5));
        assert_eq!(first.len(), 3);
        assert!(first.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(first.iter().all(|agent| agent.0 < 10));
        let others: std::collections::BTreeSet<Vec<AgentId>> =
            (0..20).map(|seed| model.faulty_agents(10, seed)).collect();
        assert!(others.len() > 1, "the faulty set must depend on the seed");
        assert!(FaultModel::None.faulty_agents(10, 5).is_empty());
        assert_eq!(FaultModel::Crash { count: 99 }.faulty_agents(4, 1).len(), 4);
    }

    #[test]
    fn crash_rounds_are_early_and_reproducible() {
        for agent in 0..20 {
            let round = FaultModel::crash_round(AgentId(agent), 9);
            assert!((1..=4).contains(&round));
            assert_eq!(round, FaultModel::crash_round(AgentId(agent), 9));
        }
    }
}
