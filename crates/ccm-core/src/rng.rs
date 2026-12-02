use crate::{AgentId, PortId};

/// Repository-owned deterministic RNG. `SplitMix64` is small, reproducible on
/// every target, and sufficient for graph/placement generation. Its exact
/// output is part of fixture metadata once explicit instances are persisted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeterministicRng {
    state: u64,
}

impl DeterministicRng {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[must_use]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    #[must_use]
    pub fn index(&mut self, upper_exclusive: usize) -> Option<usize> {
        if upper_exclusive == 0 {
            return None;
        }
        let upper = upper_exclusive as u64;
        let threshold = upper.wrapping_neg() % upper;
        loop {
            let value = self.next_u64();
            if value >= threshold {
                return usize::try_from(value % upper).ok();
            }
        }
    }

    pub fn shuffle<T>(&mut self, values: &mut [T]) {
        for end in (1..values.len()).rev() {
            let Some(selected) = self.index(end + 1) else {
                unreachable!("shuffle range is non-empty and fits usize")
            };
            values.swap(end, selected);
        }
    }
}

/// Deterministic seeded per-agent RNG stream for randomized graph protocols.
///
/// Each agent receives an independent `SplitMix64` stream derived from the run
/// seed and its dense [`AgentId`], ensuring identical behavior across native
/// CLI and WASM builds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgentRng {
    agent: AgentId,
    rng: DeterministicRng,
}

impl AgentRng {
    /// Creates a decorrelated deterministic stream for `agent` under `run_seed`.
    #[must_use]
    pub fn new(run_seed: u64, agent: AgentId) -> Self {
        let mut mixer = DeterministicRng::new(
            run_seed
                ^ u64::from(agent.0)
                    .wrapping_add(1)
                    .wrapping_mul(0x9E37_79B9_7F4A_7C15),
        );
        let derived = mixer.next_u64();
        Self {
            agent,
            rng: DeterministicRng::new(derived),
        }
    }

    #[must_use]
    pub const fn agent(&self) -> AgentId {
        self.agent
    }

    #[must_use]
    pub fn next_u64(&mut self) -> u64 {
        self.rng.next_u64()
    }

    #[must_use]
    pub fn index(&mut self, upper_exclusive: usize) -> Option<usize> {
        self.rng.index(upper_exclusive)
    }

    #[must_use]
    pub fn coin_flip(&mut self) -> bool {
        (self.rng.next_u64() & 1) == 1
    }

    #[must_use]
    pub fn choose_port(&mut self, degree: u16) -> Option<PortId> {
        let idx = self.rng.index(usize::from(degree))?;
        u16::try_from(idx).ok().map(PortId)
    }

    pub fn shuffle<T>(&mut self, values: &mut [T]) {
        self.rng.shuffle(values);
    }
}

/// Allocates one deterministic [`AgentRng`] stream per agent in `0..agent_count`.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn agent_rng_streams(run_seed: u64, agent_count: usize) -> Vec<AgentRng> {
    (0..agent_count)
        .map(|id| AgentRng::new(run_seed, AgentId(id as u32)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_is_reproducible() {
        let mut first = DeterministicRng::new(42);
        let mut second = DeterministicRng::new(42);
        for _ in 0..100 {
            assert_eq!(first.next_u64(), second.next_u64());
        }
    }

    #[test]
    fn agent_rng_streams_are_reproducible_and_decorrelated() {
        let mut first = agent_rng_streams(77, 4);
        let mut second = agent_rng_streams(77, 4);
        assert_eq!(first, second);
        let draws_a: Vec<u64> = first.iter_mut().map(AgentRng::next_u64).collect();
        let draws_b: Vec<u64> = second.iter_mut().map(AgentRng::next_u64).collect();
        assert_eq!(draws_a, draws_b);
        let unique: std::collections::BTreeSet<u64> = draws_a.into_iter().collect();
        assert_eq!(unique.len(), 4);
        assert!(first[0].choose_port(0).is_none());
        let port = first[0].choose_port(5).unwrap();
        assert!(port.0 < 5);
    }
}
