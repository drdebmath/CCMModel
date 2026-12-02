//! The Mobility Matters assumption axes that go beyond a static, undirected,
//! fault-free graph with co-located face-to-face communication.

use crate::{
    AgentIdModel, EdgeDirection, EdgeDynamics, FaultModel, InvalidConfiguration, NodeId,
    NodeIdModel,
};

/// How far an agent can see other agents (axis `communication`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CommunicationModel {
    /// Agents learn nothing about other agents.
    None,
    /// Agents see the agents on their own node (face to face).
    #[default]
    Local,
    /// Agents also see the agents on every node within `H` hops, `H >= 1`.
    HHop(usize),
    /// Agents see every agent.
    Global,
}

impl CommunicationModel {
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::None => "none".to_owned(),
            Self::Local => "local".to_owned(),
            Self::HHop(hops) => format!("h-hop:{hops}"),
            Self::Global => "global".to_owned(),
        }
    }

    /// The visibility radius in hops: `None` for no communication, `0` for
    /// the own node and `usize::MAX` for everything.
    #[must_use]
    pub const fn radius(self) -> Option<usize> {
        match self {
            Self::None => None,
            Self::Local => Some(0),
            Self::HHop(hops) => Some(hops),
            Self::Global => Some(usize::MAX),
        }
    }

    /// # Errors
    ///
    /// Returns [`InvalidConfiguration::InvalidCommunication`] for `HHop(0)`.
    pub const fn validate(self) -> Result<(), InvalidConfiguration> {
        match self {
            Self::HHop(0) => Err(InvalidConfiguration::InvalidCommunication),
            _ => Ok(()),
        }
    }
}

/// Storage on the nodes themselves (axis `node-memory`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NodeMemoryModel {
    /// Nodes store nothing; only agents carry memory.
    #[default]
    None,
    /// Each node has a whiteboard of at most `max_bits` bits (`>= 1`) that
    /// agents on the node read and write one at a time.
    Whiteboard { max_bits: usize },
}

impl NodeMemoryModel {
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::None => "none".to_owned(),
            Self::Whiteboard { max_bits } => format!("whiteboard:{max_bits}"),
        }
    }

    /// Bits per node; `0` without whiteboards.
    #[must_use]
    pub const fn max_bits(self) -> usize {
        match self {
            Self::None => 0,
            Self::Whiteboard { max_bits } => max_bits,
        }
    }

    #[must_use]
    pub const fn has_whiteboard(self) -> bool {
        matches!(self, Self::Whiteboard { .. })
    }

    /// # Errors
    ///
    /// Returns [`InvalidConfiguration::InvalidNodeMemory`] for a whiteboard of
    /// zero bits.
    pub const fn validate(self) -> Result<(), InvalidConfiguration> {
        match self {
            Self::Whiteboard { max_bits: 0 } => Err(InvalidConfiguration::InvalidNodeMemory),
            _ => Ok(()),
        }
    }
}

/// A write that a whiteboard cannot take.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WhiteboardError {
    /// The run has no whiteboards.
    Absent,
    /// The node does not exist.
    UnknownNode(NodeId),
    /// The write reaches past the whiteboard's size bound.
    CapacityExceeded {
        node: NodeId,
        bit: usize,
        max_bits: usize,
    },
    /// A bulk access is wider than the 64 bits of one integer.
    WidthTooLarge { width: usize },
}

impl core::fmt::Display for WhiteboardError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for WhiteboardError {}

/// Bounded per-node bit storage. Reads and writes are atomic, so agents that
/// act on a node in turn see each other's writes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Whiteboards {
    max_bits: usize,
    cells: Vec<Vec<u64>>,
    used_bits: Vec<usize>,
}

impl Whiteboards {
    /// One whiteboard of `max_bits` bits for each of `nodes` nodes; with
    /// `max_bits == 0` there are none, and every write fails.
    #[must_use]
    pub fn new(nodes: usize, max_bits: usize) -> Self {
        Self {
            max_bits,
            cells: vec![Vec::new(); nodes],
            used_bits: vec![0; nodes],
        }
    }

    /// Whiteboards as the node-memory model prescribes.
    #[must_use]
    pub fn for_model(nodes: usize, model: NodeMemoryModel) -> Self {
        Self::new(nodes, model.max_bits())
    }

    #[must_use]
    pub const fn max_bits(&self) -> usize {
        self.max_bits
    }

    /// Writes one bit.
    ///
    /// # Errors
    ///
    /// Fails when there are no whiteboards, the node is unknown, or `bit` is
    /// at or past the size bound.
    pub fn write_bit(
        &mut self,
        node: NodeId,
        bit: usize,
        value: bool,
    ) -> Result<(), WhiteboardError> {
        if self.max_bits == 0 {
            return Err(WhiteboardError::Absent);
        }
        if node.index() >= self.cells.len() {
            return Err(WhiteboardError::UnknownNode(node));
        }
        if bit >= self.max_bits {
            return Err(WhiteboardError::CapacityExceeded {
                node,
                bit,
                max_bits: self.max_bits,
            });
        }
        let cell = &mut self.cells[node.index()];
        let word = bit / 64;
        if cell.len() <= word {
            cell.resize(word + 1, 0);
        }
        if value {
            cell[word] |= 1 << (bit % 64);
        } else {
            cell[word] &= !(1 << (bit % 64));
        }
        self.used_bits[node.index()] = self.used_bits[node.index()].max(bit + 1);
        Ok(())
    }

    /// Reads one bit; `None` for an unknown node or a bit past the bound. A
    /// bit never written reads `false`.
    #[must_use]
    pub fn read_bit(&self, node: NodeId, bit: usize) -> Option<bool> {
        if bit >= self.max_bits {
            return None;
        }
        let cell = self.cells.get(node.index())?;
        Some(
            cell.get(bit / 64)
                .is_some_and(|word| word >> (bit % 64) & 1 == 1),
        )
    }

    /// Writes the low `width` bits of `value` at `offset`, least significant
    /// first.
    ///
    /// # Errors
    ///
    /// Fails, writing nothing, when there are no whiteboards, `width` exceeds
    /// 64, the node is unknown, or `offset + width` overflows or reaches past
    /// the size bound.
    pub fn write_bits(
        &mut self,
        node: NodeId,
        offset: usize,
        value: u64,
        width: usize,
    ) -> Result<(), WhiteboardError> {
        if self.max_bits == 0 {
            return Err(WhiteboardError::Absent);
        }
        if width > 64 {
            return Err(WhiteboardError::WidthTooLarge { width });
        }
        if node.index() >= self.cells.len() {
            return Err(WhiteboardError::UnknownNode(node));
        }
        match offset.checked_add(width) {
            Some(end) if end <= self.max_bits => {}
            end => {
                return Err(WhiteboardError::CapacityExceeded {
                    node,
                    bit: end.map_or(usize::MAX, |end| end - 1),
                    max_bits: self.max_bits,
                });
            }
        }
        for index in 0..width {
            self.write_bit(node, offset + index, value >> index & 1 == 1)?;
        }
        Ok(())
    }

    /// Bits `offset..offset + width` as an integer; `None` for an unknown
    /// node, a `width` above 64, or a range that overflows or reaches past the
    /// size bound.
    #[must_use]
    pub fn read_bits(&self, node: NodeId, offset: usize, width: usize) -> Option<u64> {
        if width > 64 || node.index() >= self.cells.len() {
            return None;
        }
        if offset.checked_add(width)? > self.max_bits {
            return None;
        }
        let mut value = 0_u64;
        for index in 0..width {
            if self.read_bit(node, offset + index)? {
                value |= 1 << index;
            }
        }
        Some(value)
    }

    /// One past the highest bit ever written on `node`.
    #[must_use]
    pub fn used_bits(&self, node: NodeId) -> usize {
        self.used_bits.get(node.index()).copied().unwrap_or(0)
    }

    /// The largest [`Self::used_bits`] over all nodes.
    #[must_use]
    pub fn peak_used_bits(&self) -> usize {
        self.used_bits.iter().copied().max().unwrap_or(0)
    }
}

/// Every assumption axis beyond the placement and the scheduler. The default
/// is the model the existing algorithms are written for: a static, undirected
/// graph, no faults, face-to-face communication, no whiteboards, unique agent
/// IDs, anonymous nodes and at most one agent per node.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ModelAssumptions {
    pub dynamics: EdgeDynamics,
    pub direction: EdgeDirection,
    pub faults: FaultModel,
    pub communication: CommunicationModel,
    pub node_memory: NodeMemoryModel,
    pub agent_ids: AgentIdModel,
    pub node_ids: NodeIdModel,
    /// Axis `count: any`. Without it, more agents than nodes is refused.
    pub allow_crowded: bool,
}

impl ModelAssumptions {
    /// Whether every axis has its default value.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Names the axes that differ from the default, for error messages.
    #[must_use]
    pub fn non_default_axes(&self) -> Vec<&'static str> {
        let default = Self::default();
        let mut axes = Vec::new();
        for (name, differs) in [
            ("dynamics", self.dynamics != default.dynamics),
            ("direction", self.direction != default.direction),
            ("faults", self.faults != default.faults),
            ("communication", self.communication != default.communication),
            ("node-memory", self.node_memory != default.node_memory),
            ("ids", self.agent_ids != default.agent_ids),
            ("node-ids", self.node_ids != default.node_ids),
            ("count", self.allow_crowded),
        ] {
            if differs {
                axes.push(name);
            }
        }
        axes
    }

    /// Checks each axis against the number of `agents`.
    ///
    /// # Errors
    ///
    /// Returns the first axis whose value is invalid.
    pub fn validate(&self, agents: usize) -> Result<(), InvalidConfiguration> {
        self.dynamics.validate()?;
        self.faults.validate(agents)?;
        self.communication.validate()?;
        self.node_memory.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_model_is_the_classic_one() {
        let model = ModelAssumptions::default();
        assert!(model.is_default());
        assert!(model.non_default_axes().is_empty());
        assert_eq!(model.communication.radius(), Some(0));
        assert!(model.validate(5).is_ok());
    }

    #[test]
    fn non_default_axes_are_named() {
        let model = ModelAssumptions {
            faults: FaultModel::Crash { count: 1 },
            allow_crowded: true,
            ..ModelAssumptions::default()
        };
        assert!(!model.is_default());
        assert_eq!(model.non_default_axes(), vec!["faults", "count"]);
    }

    #[test]
    fn communication_radius_and_labels() {
        assert_eq!(CommunicationModel::None.radius(), None);
        assert_eq!(CommunicationModel::Local.radius(), Some(0));
        assert_eq!(CommunicationModel::HHop(3).radius(), Some(3));
        assert_eq!(CommunicationModel::Global.radius(), Some(usize::MAX));
        assert_eq!(CommunicationModel::HHop(3).label(), "h-hop:3");
        assert_eq!(CommunicationModel::None.label(), "none");
        assert_eq!(CommunicationModel::Global.label(), "global");
        assert_eq!(
            CommunicationModel::HHop(0).validate(),
            Err(InvalidConfiguration::InvalidCommunication)
        );
    }

    #[test]
    fn node_memory_validation_and_labels() {
        assert_eq!(NodeMemoryModel::None.max_bits(), 0);
        assert_eq!(NodeMemoryModel::Whiteboard { max_bits: 8 }.max_bits(), 8);
        assert_eq!(
            NodeMemoryModel::Whiteboard { max_bits: 8 }.label(),
            "whiteboard:8"
        );
        assert!(NodeMemoryModel::Whiteboard { max_bits: 8 }.has_whiteboard());
        assert_eq!(
            NodeMemoryModel::Whiteboard { max_bits: 0 }.validate(),
            Err(InvalidConfiguration::InvalidNodeMemory)
        );
    }

    #[test]
    fn whiteboards_are_bounded_per_node_state() {
        let mut boards = Whiteboards::new(3, 10);
        assert_eq!(boards.read_bit(NodeId(0), 3), Some(false));
        boards.write_bit(NodeId(0), 3, true).unwrap();
        assert_eq!(boards.read_bit(NodeId(0), 3), Some(true));
        // Other nodes' boards are independent.
        assert_eq!(boards.read_bit(NodeId(1), 3), Some(false));
        assert_eq!(boards.used_bits(NodeId(0)), 4);
        boards.write_bit(NodeId(0), 3, false).unwrap();
        assert_eq!(boards.read_bit(NodeId(0), 3), Some(false));
        assert_eq!(
            boards.write_bit(NodeId(0), 10, true),
            Err(WhiteboardError::CapacityExceeded {
                node: NodeId(0),
                bit: 10,
                max_bits: 10
            })
        );
        assert_eq!(
            boards.write_bit(NodeId(7), 0, true),
            Err(WhiteboardError::UnknownNode(NodeId(7)))
        );
        assert_eq!(boards.read_bit(NodeId(0), 10), None);
        boards.write_bits(NodeId(2), 2, 0b101, 3).unwrap();
        assert_eq!(boards.read_bits(NodeId(2), 2, 3), Some(0b101));
        assert_eq!(boards.peak_used_bits(), 5);
        assert!(boards.write_bits(NodeId(2), 8, 0b111, 3).is_err());
        assert_eq!(
            boards.read_bits(NodeId(2), 8, 2),
            Some(0),
            "nothing was written"
        );
    }

    #[test]
    fn bulk_whiteboard_access_rejects_wide_and_overflowing_ranges() {
        let mut boards = Whiteboards::new(2, 200);
        // 65 bits do not fit one integer: refused, not truncated.
        assert_eq!(
            boards.write_bits(NodeId(0), 0, u64::MAX, 65),
            Err(WhiteboardError::WidthTooLarge { width: 65 })
        );
        assert_eq!(boards.read_bits(NodeId(0), 0, 65), None);
        assert_eq!(boards.peak_used_bits(), 0, "nothing was written");
        // A full 64 bits is fine.
        boards.write_bits(NodeId(0), 10, u64::MAX, 64).unwrap();
        assert_eq!(boards.read_bits(NodeId(0), 10, 64), Some(u64::MAX));
        // `offset + width` overflows `usize`: an error, never a panic or wrap.
        assert!(matches!(
            boards.write_bits(NodeId(0), usize::MAX, 1, 2),
            Err(WhiteboardError::CapacityExceeded { .. })
        ));
        assert_eq!(boards.read_bits(NodeId(0), usize::MAX, 2), None);
        assert_eq!(boards.read_bits(NodeId(0), usize::MAX, 64), None);
        // The bound is checked against the whole range before any bit moves.
        assert!(boards.write_bits(NodeId(1), 199, 0b11, 2).is_err());
        assert_eq!(boards.read_bit(NodeId(1), 199), Some(false));
        // An unknown node is refused, for reads and writes.
        assert_eq!(
            boards.write_bits(NodeId(9), 0, 1, 1),
            Err(WhiteboardError::UnknownNode(NodeId(9)))
        );
        assert_eq!(boards.read_bits(NodeId(9), 0, 1), None);
    }

    #[test]
    fn whiteboards_without_memory_refuse_writes() {
        let mut boards = Whiteboards::for_model(2, NodeMemoryModel::None);
        assert_eq!(
            boards.write_bit(NodeId(0), 0, true),
            Err(WhiteboardError::Absent)
        );
        assert_eq!(boards.read_bit(NodeId(0), 0), None);
        assert_eq!(boards.peak_used_bits(), 0);
        let wide = Whiteboards::for_model(1, NodeMemoryModel::Whiteboard { max_bits: 200 });
        assert_eq!(wide.max_bits(), 200);
    }
}
