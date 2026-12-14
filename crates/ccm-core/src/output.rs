use crate::{AgentId, PortId};

/// What one agent outputs at the end of a run.
///
/// Dispersion algorithms have no output: their result is where the agents
/// stand. Algorithms that compute something about the graph, such as a
/// leader, give every agent an output, and each such algorithm adds its own
/// variant here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentOutput {
    /// Leader election: whether this agent is the leader, and the agent it
    /// learnt is the leader.
    Leader { is_leader: bool, leader: AgentId },
    /// BFS tree: this agent's distance from the root, the port at its home
    /// leading to its parent (`None` at the root), and how many children it
    /// has. The child ports themselves are on the algorithm's typed result
    /// and, as tree edges, in its trace.
    BfsTree {
        depth: u32,
        parent: Option<PortId>,
        children: u16,
    },
    /// Maximal independent set: the colour this agent fixed. The black agents
    /// stand on a maximal independent set.
    Mis { colour: MisColour },
}

/// The colour an agent outputs in the MIS algorithm. The paper's third colour,
/// white, is internal ("not yet decided") and is never an output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MisColour {
    /// In the independent set.
    Black,
    /// Not in the set; has a black neighbour.
    Grey,
}
