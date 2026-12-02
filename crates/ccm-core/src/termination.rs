#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InvalidConfiguration {
    EmptyGraph,
    TooManyAgents {
        agents: usize,
        nodes: usize,
    },
    InvalidPlacement,
    InvalidPortGraph,
    InvalidDynamics,
    InvalidFaults,
    InvalidCommunication,
    InvalidNodeMemory,
    /// `1-interval` dynamics need a base graph that is connected (strongly, when
    /// directed): no choice of edges could keep a disconnected graph connected.
    NotStronglyConnected,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InvariantViolation {
    InvalidAgentNode,
    AgentCountChanged,
    DuplicateHome,
    InvalidParent,
    InvalidTraversal,
    OwnershipIndexMismatch,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Termination {
    Completed,
    RoundLimitReached { limit: u64 },
    InvalidConfiguration(InvalidConfiguration),
    Cancelled,
    InvariantViolation(InvariantViolation),
}
