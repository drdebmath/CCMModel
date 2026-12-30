use crate::{InvalidConfiguration, ModelAssumptions};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Algorithm {
    DropAndFreeze,
    HelpByScouts,
    /// `DFS_P1Tree` dispersion, which builds a port-one tree.
    P1Tree,
    /// `RootedAsync`: the same paper's asynchronous algorithm, each agent
    /// acting only on what it sees at its own node.
    RootedAsync,
    /// `RootedDisp`, the rooted HEO-DFS of Sudo et al. (Section 3).
    RootedDisp,
    /// `GeneralDisp`, Sudo et al.'s HEO-DFS for any placement, with groups
    /// merged by the Zombie method (Section 4).
    GeneralDisp,
    /// Leader election by agents with the ID-bit schedule (Kshemkalyani et
    /// al., Section 2). Not a dispersion algorithm: it needs one agent per
    /// node, dispersed or rooted, and gives every agent an output.
    LeaderElection,
    /// Rendezvous of two labelled agents in a tree, Dessmark et al. 2006.
    /// Not a dispersion: the run ends when the agents meet.
    Rendezvous,
    /// A seeded random walk that settles each agent on the first unclaimed
    /// node it finds. The reference randomized algorithm, written against
    /// every assumption axis: dynamic and directed graphs, crash and
    /// Byzantine faults, bounded communication, whiteboards, anonymous or
    /// homonymous agents, labelled nodes, and more agents than nodes.
    RandomWalkDisp,
    /// Crash-tolerant DFS dispersion that restarts when a crash destroys the
    /// search state (Pattanayak, Sharma and Mandal, ICDCN 2021 Adjunct).
    /// Rooted, static, undirected, crash faults only.
    FaultTolerantDisp,
    /// Dispersion on 1-interval connected dynamic graphs with global
    /// communication and 1-neighbourhood knowledge (Kshemkalyani, Molla and
    /// Sharma, ICDCS 2020): one new node is occupied every round.
    DynamicDisp,
    /// Maximal independent set by agents, from a rooted start (Chand, Molla
    /// and Sivasubramaniam, Section 4.1, Algorithm 2). Not a dispersion
    /// algorithm: it also colours every agent black or grey.
    Mis,
    /// BFS tree by agents from a known root, one layer per phase of `2Δ`
    /// rounds (Chand et al.; `docs/bfs-tree.md`). Needs one agent per node,
    /// dispersed; the agent with ID 1 is the root.
    BfsTree,
    /// Leader election, then the BFS tree from the elected leader, in one run.
    LeaderElectionBfs,
    /// Maximal independent set by agents from an arbitrary start (Chand,
    /// Molla and Sivasubramaniam, Section 4.2): `GeneralDisp`, a leader
    /// election over its trees, then a colouring DFS. Needs one agent per
    /// node, placed anywhere.
    MisGeneral,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GraphModel {
    Path,
    Cycle,
    Star,
    Complete,
    RandomConnected {
        edges: usize,
    },
    /// A tree drawn uniformly among the labelled trees on `nodes` nodes.
    RandomTree,
    Explicit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PortAssignment {
    Canonical,
    Random,
    Adversarial,
    Explicit,
}

/// Where the agents start. `Dispersed` puts every agent on its own node, the
/// nodes chosen by the seed; with as many agents as nodes, every node holds
/// exactly one agent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StartingModel {
    SingleNode,
    UniformRandom { distinct_nodes: usize },
    Clustered { clusters: usize },
    Dispersed,
    Explicit,
}

/// Who is activated when. Every algorithm runs under `Synchronous`, where time
/// is counted in rounds. Only `RootedAsync` is written for the others, where it
/// is counted in epochs: the shortest intervals in which every agent completes
/// a cycle.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SchedulerModel {
    #[default]
    Synchronous,
    /// One agent at a time, in a random order drawn from the run's seed.
    Asynchronous,
    /// As `Asynchronous`, but `agent` is activated only every `period` steps.
    Starved { agent: u32, period: u32 },
    /// As `Asynchronous`, but each cycle's look and its write are separate
    /// steps, so other agents act in between.
    Interleaved,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExperimentConfig {
    pub algorithm: Algorithm,
    pub graph_model: GraphModel,
    pub port_assignment: PortAssignment,
    pub starting_model: StartingModel,
    pub scheduler_model: SchedulerModel,
    pub nodes: usize,
    pub agents: usize,
    pub seed: u64,
    pub round_limit: Option<u64>,
    pub assumptions: ModelAssumptions,
}

impl ExperimentConfig {
    /// Validates constraints shared by every algorithm adapter.
    ///
    /// # Errors
    ///
    /// Returns the first invalid graph size, agent count, or placement model.
    pub fn validate(&self) -> Result<(), InvalidConfiguration> {
        if self.nodes == 0 {
            return Err(InvalidConfiguration::EmptyGraph);
        }
        self.assumptions.validate(self.agents)?;
        if self.agents > self.nodes && !self.assumptions.allow_crowded {
            return Err(InvalidConfiguration::TooManyAgents {
                agents: self.agents,
                nodes: self.nodes,
            });
        }
        match self.starting_model {
            StartingModel::UniformRandom { distinct_nodes }
                if distinct_nodes == 0 || distinct_nodes > self.nodes =>
            {
                Err(InvalidConfiguration::InvalidPlacement)
            }
            StartingModel::Clustered { clusters } if clusters == 0 || clusters > self.nodes => {
                Err(InvalidConfiguration::InvalidPlacement)
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ExperimentConfig {
        ExperimentConfig {
            algorithm: Algorithm::DropAndFreeze,
            graph_model: GraphModel::Path,
            port_assignment: PortAssignment::Canonical,
            starting_model: StartingModel::SingleNode,
            scheduler_model: SchedulerModel::Synchronous,
            nodes: 4,
            agents: 3,
            seed: 42,
            round_limit: None,
            assumptions: ModelAssumptions::default(),
        }
    }

    #[test]
    fn rejects_more_agents_than_nodes() {
        let mut value = config();
        value.agents = 5;
        assert!(matches!(
            value.validate(),
            Err(InvalidConfiguration::TooManyAgents { .. })
        ));
    }

    #[test]
    fn any_count_is_an_explicit_opt_in() {
        let mut value = config();
        value.agents = 9;
        value.assumptions.allow_crowded = true;
        assert_eq!(value.validate(), Ok(()));
        value.assumptions.allow_crowded = false;
        assert!(value.validate().is_err());
    }

    #[test]
    fn invalid_axes_are_reported() {
        use crate::{CommunicationModel, EdgeDynamics, FaultModel, NodeMemoryModel};
        let mut value = config();
        value.assumptions.dynamics = EdgeDynamics::Periodic { period: 1 };
        assert_eq!(value.validate(), Err(InvalidConfiguration::InvalidDynamics));
        value.assumptions = ModelAssumptions {
            faults: FaultModel::Crash { count: 9 },
            ..ModelAssumptions::default()
        };
        assert_eq!(value.validate(), Err(InvalidConfiguration::InvalidFaults));
        value.assumptions = ModelAssumptions {
            communication: CommunicationModel::HHop(0),
            ..ModelAssumptions::default()
        };
        assert_eq!(
            value.validate(),
            Err(InvalidConfiguration::InvalidCommunication)
        );
        value.assumptions = ModelAssumptions {
            node_memory: NodeMemoryModel::Whiteboard { max_bits: 0 },
            ..ModelAssumptions::default()
        };
        assert_eq!(
            value.validate(),
            Err(InvalidConfiguration::InvalidNodeMemory)
        );
    }
}
