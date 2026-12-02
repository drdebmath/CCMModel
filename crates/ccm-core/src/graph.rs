use crate::{NodeId, PortId};
use core::fmt;

/// Whether edges are undirected (reciprocal local ports) or directed (separate
/// outgoing and incoming local ports).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum EdgeDirection {
    #[default]
    Undirected,
    Directed,
}

impl EdgeDirection {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Undirected => "undirected",
            Self::Directed => "directed",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PortEdge {
    pub neighbor: NodeId,
    pub remote_port: PortId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NodePorts {
    pub start: u32,
    pub len: u16,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PortGraph {
    nodes: Vec<NodePorts>,
    ports: Vec<PortEdge>,
    in_nodes: Vec<NodePorts>,
    in_ports: Vec<PortEdge>,
    direction: EdgeDirection,
    edge_count: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GraphError {
    TooManyNodes(usize),
    TooManyPorts(usize),
    DegreeTooLarge {
        node: NodeId,
        degree: usize,
    },
    InvalidNode {
        source: NodeId,
        neighbor: NodeId,
    },
    InvalidRemotePort {
        source: NodeId,
        local_port: PortId,
        edge: PortEdge,
    },
    NonReciprocal {
        source: NodeId,
        local_port: PortId,
        edge: PortEdge,
    },
    MismatchedTableCounts {
        out_nodes: usize,
        in_nodes: usize,
    },
    SelfLoop(NodeId),
    ParallelEdge {
        a: NodeId,
        b: NodeId,
    },
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GraphError {}

impl PortGraph {
    /// Builds an undirected graph from node-indexed local-port tables. The
    /// index in each inner vector is the local port and each value names the
    /// neighbor and its reciprocal port.
    ///
    /// # Errors
    ///
    /// Returns an error when IDs cannot represent the graph or any local port
    /// lacks the exact reciprocal mapping.
    pub fn from_port_tables(tables: Vec<Vec<PortEdge>>) -> Result<Self, GraphError> {
        let (nodes, ports) = pack_port_tables(tables)?;
        let edge_count = ports.len() / 2;
        let graph = Self {
            nodes,
            ports,
            in_nodes: Vec::new(),
            in_ports: Vec::new(),
            direction: EdgeDirection::Undirected,
            edge_count,
        };
        graph.validate()?;
        Ok(graph)
    }

    /// Builds a directed port-labelled graph from separate outgoing and
    /// incoming port tables.
    ///
    /// For every node `u` and out-port `p`, `out_tables[u][p] = (v, q)` means
    /// there is a directed edge `u -> v` leaving `u` on out-port `p` and
    /// entering `v` on in-port `q`, which must match `in_tables[v][q] = (u, p)`.
    ///
    /// # Errors
    ///
    /// Returns an error when table lengths mismatch, IDs overflow, or any
    /// out-port / in-port pair does not correspond bijectively.
    pub fn from_directed_port_tables(
        out_tables: Vec<Vec<PortEdge>>,
        in_tables: Vec<Vec<PortEdge>>,
    ) -> Result<Self, GraphError> {
        if out_tables.len() != in_tables.len() {
            return Err(GraphError::MismatchedTableCounts {
                out_nodes: out_tables.len(),
                in_nodes: in_tables.len(),
            });
        }
        let (nodes, ports) = pack_port_tables(out_tables)?;
        let (in_nodes, in_ports) = pack_port_tables(in_tables)?;
        let edge_count = ports.len();
        let graph = Self {
            nodes,
            ports,
            in_nodes,
            in_ports,
            direction: EdgeDirection::Directed,
            edge_count,
        };
        graph.validate()?;
        Ok(graph)
    }

    /// Builds a simple undirected graph with canonical ports ordered by
    /// neighboring node ID.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid node IDs, self-loops, parallel edges, or a
    /// graph too large for the dense ID and port domains.
    pub fn from_undirected_edges(
        node_count: usize,
        edges: &[(NodeId, NodeId)],
    ) -> Result<Self, GraphError> {
        if node_count > u32::MAX as usize {
            return Err(GraphError::TooManyNodes(node_count));
        }
        let mut neighbors = vec![Vec::<NodeId>::new(); node_count];
        for &(a, b) in edges {
            if a.index() >= node_count {
                return Err(GraphError::InvalidNode {
                    source: a,
                    neighbor: a,
                });
            }
            if b.index() >= node_count {
                return Err(GraphError::InvalidNode {
                    source: a,
                    neighbor: b,
                });
            }
            if a == b {
                return Err(GraphError::SelfLoop(a));
            }
            if neighbors[a.index()].contains(&b) {
                return Err(GraphError::ParallelEdge { a, b });
            }
            neighbors[a.index()].push(b);
            neighbors[b.index()].push(a);
        }
        for list in &mut neighbors {
            list.sort_unstable();
        }

        let mut tables = Vec::with_capacity(node_count);
        for (source, list) in neighbors.iter().enumerate() {
            if list.len() > u16::MAX as usize {
                return Err(GraphError::DegreeTooLarge {
                    node: NodeId(
                        u32::try_from(source).map_err(|_| GraphError::TooManyNodes(node_count))?,
                    ),
                    degree: list.len(),
                });
            }
            let source_id =
                NodeId(u32::try_from(source).map_err(|_| GraphError::TooManyNodes(node_count))?);
            let mut table = Vec::with_capacity(list.len());
            for &neighbor in list {
                let remote = neighbors[neighbor.index()]
                    .binary_search(&source_id)
                    .map_err(|_| GraphError::NonReciprocal {
                        source: source_id,
                        local_port: PortId(0),
                        edge: PortEdge {
                            neighbor,
                            remote_port: PortId(0),
                        },
                    })?;
                let remote_port =
                    u16::try_from(remote).map_err(|_| GraphError::DegreeTooLarge {
                        node: neighbor,
                        degree: neighbors[neighbor.index()].len(),
                    })?;
                table.push(PortEdge {
                    neighbor,
                    remote_port: PortId(remote_port),
                });
            }
            tables.push(table);
        }
        Self::from_port_tables(tables)
    }

    /// Builds a simple directed graph with canonical out-ports and in-ports
    /// ordered by remote node ID. Opposite arcs `(a, b)` and `(b, a)` are both
    /// permitted, while duplicate arcs `(a, b)` and self-loops `(a, a)` are
    /// rejected.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid node IDs, self-loops, duplicate arcs, or
    /// degree/domain overflow.
    pub fn from_directed_edges(
        node_count: usize,
        edges: &[(NodeId, NodeId)],
    ) -> Result<Self, GraphError> {
        if node_count > u32::MAX as usize {
            return Err(GraphError::TooManyNodes(node_count));
        }
        let mut out_neighbors = vec![Vec::<NodeId>::new(); node_count];
        let mut in_neighbors = vec![Vec::<NodeId>::new(); node_count];
        for &(a, b) in edges {
            if a.index() >= node_count {
                return Err(GraphError::InvalidNode {
                    source: a,
                    neighbor: a,
                });
            }
            if b.index() >= node_count {
                return Err(GraphError::InvalidNode {
                    source: a,
                    neighbor: b,
                });
            }
            if a == b {
                return Err(GraphError::SelfLoop(a));
            }
            if out_neighbors[a.index()].contains(&b) {
                return Err(GraphError::ParallelEdge { a, b });
            }
            out_neighbors[a.index()].push(b);
            in_neighbors[b.index()].push(a);
        }
        for list in &mut out_neighbors {
            list.sort_unstable();
        }
        for list in &mut in_neighbors {
            list.sort_unstable();
        }

        let mut out_tables = Vec::with_capacity(node_count);
        for (source, list) in out_neighbors.iter().enumerate() {
            let source_id =
                NodeId(u32::try_from(source).map_err(|_| GraphError::TooManyNodes(node_count))?);
            let mut table = Vec::with_capacity(list.len());
            for &neighbor in list {
                let remote = in_neighbors[neighbor.index()]
                    .binary_search(&source_id)
                    .map_err(|_| GraphError::NonReciprocal {
                        source: source_id,
                        local_port: PortId(0),
                        edge: PortEdge {
                            neighbor,
                            remote_port: PortId(0),
                        },
                    })?;
                let remote_port =
                    u16::try_from(remote).map_err(|_| GraphError::DegreeTooLarge {
                        node: neighbor,
                        degree: in_neighbors[neighbor.index()].len(),
                    })?;
                table.push(PortEdge {
                    neighbor,
                    remote_port: PortId(remote_port),
                });
            }
            out_tables.push(table);
        }

        let mut in_tables = Vec::with_capacity(node_count);
        for (dest, list) in in_neighbors.iter().enumerate() {
            let dest_id =
                NodeId(u32::try_from(dest).map_err(|_| GraphError::TooManyNodes(node_count))?);
            let mut table = Vec::with_capacity(list.len());
            for &source in list {
                let remote = out_neighbors[source.index()]
                    .binary_search(&dest_id)
                    .map_err(|_| GraphError::NonReciprocal {
                        source: dest_id,
                        local_port: PortId(0),
                        edge: PortEdge {
                            neighbor: source,
                            remote_port: PortId(0),
                        },
                    })?;
                let remote_port =
                    u16::try_from(remote).map_err(|_| GraphError::DegreeTooLarge {
                        node: source,
                        degree: out_neighbors[source.index()].len(),
                    })?;
                table.push(PortEdge {
                    neighbor: source,
                    remote_port: PortId(remote_port),
                });
            }
            in_tables.push(table);
        }

        Self::from_directed_port_tables(out_tables, in_tables)
    }

    #[must_use]
    pub const fn direction(&self) -> EdgeDirection {
        self.direction
    }

    #[must_use]
    pub const fn is_directed(&self) -> bool {
        matches!(self.direction, EdgeDirection::Directed)
    }

    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    #[must_use]
    pub const fn edge_count(&self) -> usize {
        self.edge_count
    }

    #[must_use]
    pub fn degree(&self, node: NodeId) -> Option<u16> {
        self.nodes.get(node.index()).map(|ports| ports.len)
    }

    #[must_use]
    pub fn out_degree(&self, node: NodeId) -> Option<u16> {
        self.degree(node)
    }

    #[must_use]
    pub fn in_degree(&self, node: NodeId) -> Option<u16> {
        match self.direction {
            EdgeDirection::Undirected => self.degree(node),
            EdgeDirection::Directed => self.in_nodes.get(node.index()).map(|ports| ports.len),
        }
    }

    /// Number of outgoing port slots over all nodes (twice the edge count for
    /// undirected graphs, the arc count for directed ones).
    #[must_use]
    pub fn slot_count(&self) -> usize {
        self.ports.len()
    }

    /// Dense index of the outgoing port `(node, port)` in `0..slot_count()`.
    #[must_use]
    pub fn port_slot(&self, node: NodeId, port: PortId) -> Option<usize> {
        let node_ports = self.nodes.get(node.index())?;
        (port.0 < node_ports.len).then(|| node_ports.start as usize + port.index())
    }

    #[must_use]
    pub fn traverse(&self, node: NodeId, port: PortId) -> Option<PortEdge> {
        let node_ports = self.nodes.get(node.index())?;
        if port.0 >= node_ports.len {
            return None;
        }
        self.ports
            .get(node_ports.start as usize + port.index())
            .copied()
    }

    /// Looks up the source node and outgoing port corresponding to an incoming
    /// port at `node`. For undirected graphs this is identical to [`Self::traverse`].
    #[must_use]
    pub fn traverse_in(&self, node: NodeId, in_port: PortId) -> Option<PortEdge> {
        match self.direction {
            EdgeDirection::Undirected => self.traverse(node, in_port),
            EdgeDirection::Directed => {
                let node_ports = self.in_nodes.get(node.index())?;
                if in_port.0 >= node_ports.len {
                    return None;
                }
                self.in_ports
                    .get(node_ports.start as usize + in_port.index())
                    .copied()
            }
        }
    }

    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn ports(&self, node: NodeId) -> impl ExactSizeIterator<Item = (PortId, PortEdge)> + '_ {
        let range = self.nodes.get(node.index()).map_or(0..0, |entry| {
            entry.start as usize..entry.start as usize + entry.len as usize
        });
        self.ports[range]
            .iter()
            .copied()
            .enumerate()
            .map(|(port, edge)| (PortId(port as u16), edge))
    }

    /// Iterates incoming ports at `node`. For undirected graphs this returns
    /// the same reciprocal ports as [`Self::ports`].
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn in_ports(&self, node: NodeId) -> impl ExactSizeIterator<Item = (PortId, PortEdge)> + '_ {
        let (table, slice) = match self.direction {
            EdgeDirection::Undirected => (&self.nodes, self.ports.as_slice()),
            EdgeDirection::Directed => (&self.in_nodes, self.in_ports.as_slice()),
        };
        let range = table.get(node.index()).map_or(0..0, |entry| {
            entry.start as usize..entry.start as usize + entry.len as usize
        });
        slice[range]
            .iter()
            .copied()
            .enumerate()
            .map(|(port, edge)| (PortId(port as u16), edge))
    }

    /// Whether every node can reach every other along the edges' direction
    /// (for an undirected graph, plain connectivity).
    #[must_use]
    pub fn is_strongly_connected(&self) -> bool {
        strongly_connected(self, None)
    }

    /// Whether the graph is connected when edge direction is ignored.
    #[must_use]
    pub fn is_weakly_connected(&self) -> bool {
        weakly_connected(self, None)
    }

    /// Checks ID validity and port consistency for every local port.
    ///
    /// For undirected graphs, every port must be exactly reciprocal. For
    /// directed graphs, every outgoing port must correspond bijectively to its
    /// destination's incoming port.
    ///
    /// # Errors
    ///
    /// Returns the first invalid node, remote port, or mismatched mapping.
    pub fn validate(&self) -> Result<(), GraphError> {
        match self.direction {
            EdgeDirection::Undirected => self.validate_undirected(),
            EdgeDirection::Directed => self.validate_directed(),
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn validate_undirected(&self) -> Result<(), GraphError> {
        for source_index in 0..self.nodes.len() {
            let source = NodeId(source_index as u32);
            for (local_port, edge) in self.ports(source) {
                if edge.neighbor.index() >= self.nodes.len() {
                    return Err(GraphError::InvalidNode {
                        source,
                        neighbor: edge.neighbor,
                    });
                }
                let Some(reverse) = self.traverse(edge.neighbor, edge.remote_port) else {
                    return Err(GraphError::InvalidRemotePort {
                        source,
                        local_port,
                        edge,
                    });
                };
                if reverse.neighbor != source || reverse.remote_port != local_port {
                    return Err(GraphError::NonReciprocal {
                        source,
                        local_port,
                        edge,
                    });
                }
            }
        }
        if self.ports.len() % 2 != 0 {
            let edge = self.ports.last().copied().unwrap_or(PortEdge {
                neighbor: NodeId(0),
                remote_port: PortId(0),
            });
            return Err(GraphError::NonReciprocal {
                source: NodeId(0),
                local_port: PortId(0),
                edge,
            });
        }
        Ok(())
    }

    #[allow(clippy::cast_possible_truncation)]
    fn validate_directed(&self) -> Result<(), GraphError> {
        if self.nodes.len() != self.in_nodes.len() {
            return Err(GraphError::MismatchedTableCounts {
                out_nodes: self.nodes.len(),
                in_nodes: self.in_nodes.len(),
            });
        }
        for source_index in 0..self.nodes.len() {
            let source = NodeId(source_index as u32);
            for (out_port, edge) in self.ports(source) {
                if edge.neighbor.index() >= self.nodes.len() {
                    return Err(GraphError::InvalidNode {
                        source,
                        neighbor: edge.neighbor,
                    });
                }
                let Some(incoming) = self.traverse_in(edge.neighbor, edge.remote_port) else {
                    return Err(GraphError::InvalidRemotePort {
                        source,
                        local_port: out_port,
                        edge,
                    });
                };
                if incoming.neighbor != source || incoming.remote_port != out_port {
                    return Err(GraphError::NonReciprocal {
                        source,
                        local_port: out_port,
                        edge,
                    });
                }
            }
        }
        for dest_index in 0..self.in_nodes.len() {
            let dest = NodeId(dest_index as u32);
            for (in_port, edge) in self.in_ports(dest) {
                if edge.neighbor.index() >= self.nodes.len() {
                    return Err(GraphError::InvalidNode {
                        source: dest,
                        neighbor: edge.neighbor,
                    });
                }
                let Some(outgoing) = self.traverse(edge.neighbor, edge.remote_port) else {
                    return Err(GraphError::InvalidRemotePort {
                        source: dest,
                        local_port: in_port,
                        edge,
                    });
                };
                if outgoing.neighbor != dest || outgoing.remote_port != in_port {
                    return Err(GraphError::NonReciprocal {
                        source: dest,
                        local_port: in_port,
                        edge,
                    });
                }
            }
        }
        Ok(())
    }
}

/// How edge availability changes over rounds.
///
/// Mobility Matters axis `dynamics`: `static`, `1-interval` and `temporal`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum EdgeDynamics {
    /// Every edge is present in every round.
    #[default]
    Static,
    /// A fresh, seeded subset of edges is present each round, always including
    /// a spanning tree, so the present graph is connected in every round
    /// (1-interval connectivity). For directed graphs the snapshot keeps an
    /// out-arborescence from node 0 and an in-arborescence to node 0, so every
    /// round is **strongly** connected, not just weakly: it needs a strongly
    /// connected base graph ([`EdgeDynamics::validate_graph`]).
    OneIntervalConnected,
    /// Every edge disappears for exactly one round in each window of `period`
    /// rounds, at a seeded phase of its own. `period` must be at least 2.
    /// Every edge recurs, so the graph is temporally connected, but it need
    /// not be connected in any single round.
    Periodic { period: u32 },
}

impl EdgeDynamics {
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Static => "static".to_owned(),
            Self::OneIntervalConnected => "1-interval".to_owned(),
            Self::Periodic { period } => format!("periodic:{period}"),
        }
    }

    /// Whether the edges ever change.
    #[must_use]
    pub const fn is_static(self) -> bool {
        matches!(self, Self::Static)
    }

    /// # Errors
    ///
    /// Returns [`crate::InvalidConfiguration::InvalidDynamics`] for a period
    /// below 2.
    pub fn validate(self) -> Result<(), crate::InvalidConfiguration> {
        match self {
            Self::Periodic { period } if period < 2 => {
                Err(crate::InvalidConfiguration::InvalidDynamics)
            }
            _ => Ok(()),
        }
    }

    /// Checks the dynamics against the graph they run on: `1-interval`
    /// promises a connected snapshot every round, which only a connected base
    /// graph (strongly connected, when directed) can give.
    ///
    /// # Errors
    ///
    /// Returns [`crate::InvalidConfiguration::NotStronglyConnected`] for
    /// `1-interval` on a base graph that is not connected.
    pub fn validate_graph(self, graph: &PortGraph) -> Result<(), crate::InvalidConfiguration> {
        if self == Self::OneIntervalConnected && !graph.is_strongly_connected() {
            return Err(crate::InvalidConfiguration::NotStronglyConnected);
        }
        Ok(())
    }

    /// The edges present in `round`, as a flag per outgoing port slot (see
    /// [`PortGraph::port_slot`]). The result depends only on the graph, the
    /// `seed` and the `round`, so any run is reproducible.
    #[must_use]
    pub fn snapshot(self, graph: &PortGraph, seed: u64, round: u64) -> Snapshot<'_> {
        let slots = graph.slot_count();
        let directed = graph.is_directed();
        let mut present = vec![true; slots];
        match self {
            Self::Static => {}
            Self::Periodic { period } => {
                let period = u64::from(period.max(2));
                for_each_slot(graph, |slot, key| {
                    let decision = if directed { slot as u64 } else { key };
                    let phase = mix(seed, 0x5045_5249, decision) % period;
                    present[slot] = (round + phase) % period != 0;
                });
            }
            Self::OneIntervalConnected if directed => {
                let core = strong_core(graph, seed, round);
                for_each_slot(graph, |slot, _| {
                    present[slot] = core.as_ref().map_or(true, |core| core[slot])
                        || mix(seed, round ^ 0x4F4E_4543, slot as u64) & 1 == 1;
                });
            }
            Self::OneIntervalConnected => {
                let mut pairs: Vec<(u64, u64)> = Vec::new();
                for_each_slot(graph, |_, key| pairs.push((mix(seed, round, key), key)));
                pairs.sort_unstable();
                pairs.dedup_by_key(|pair| pair.1);
                let mut components = DisjointSets::new(graph.node_count());
                let mut tree = std::collections::BTreeSet::new();
                for &(_, key) in &pairs {
                    let (low, high) = unpack_pair(key);
                    if components.union(low, high) {
                        tree.insert(key);
                    }
                }
                for_each_slot(graph, |slot, key| {
                    let decision = if directed { slot as u64 } else { key };
                    let keep =
                        tree.contains(&key) || mix(seed, round ^ 0x4F4E_4543, decision) & 1 == 1;
                    present[slot] = keep;
                });
            }
        }
        Snapshot { graph, present }
    }
}

/// The present edges of one round. Created by [`EdgeDynamics::snapshot`].
#[derive(Clone, Debug)]
pub struct Snapshot<'g> {
    graph: &'g PortGraph,
    present: Vec<bool>,
}

impl Snapshot<'_> {
    /// Whether the outgoing port `(node, port)` has its edge in this round.
    #[must_use]
    pub fn is_present(&self, node: NodeId, port: PortId) -> bool {
        self.graph
            .port_slot(node, port)
            .is_some_and(|slot| self.present[slot])
    }

    /// Like [`PortGraph::traverse`], but `None` when the edge is absent.
    #[must_use]
    pub fn traverse(&self, node: NodeId, port: PortId) -> Option<PortEdge> {
        if self.is_present(node, port) {
            self.graph.traverse(node, port)
        } else {
            None
        }
    }

    /// The outgoing ports of `node` whose edges are present, in port order.
    #[must_use]
    pub fn present_ports(&self, node: NodeId) -> Vec<PortId> {
        self.graph
            .ports(node)
            .map(|(port, _)| port)
            .filter(|&port| self.is_present(node, port))
            .collect()
    }

    /// Number of present outgoing port slots.
    #[must_use]
    pub fn present_slots(&self) -> usize {
        self.present.iter().filter(|&&flag| flag).count()
    }

    /// Whether the present edges connect every node, ignoring direction.
    #[must_use]
    pub fn is_weakly_connected(&self) -> bool {
        weakly_connected(self.graph, Some(&self.present))
    }

    /// Whether every node can reach every other along the present edges, in
    /// their direction. This is what `1-interval` promises on a directed graph.
    #[must_use]
    pub fn is_strongly_connected(&self) -> bool {
        strongly_connected(self.graph, Some(&self.present))
    }
}

fn slot_present(present: Option<&[bool]>, slot: usize) -> bool {
    present.map_or(true, |flags| flags[slot])
}

fn weakly_connected(graph: &PortGraph, present: Option<&[bool]>) -> bool {
    let nodes = graph.node_count();
    if nodes <= 1 {
        return true;
    }
    let mut components = DisjointSets::new(nodes);
    let mut joined = 1;
    for source in 0..nodes {
        let id = NodeId(u32::try_from(source).unwrap_or(u32::MAX));
        for (port, edge) in graph.ports(id) {
            let on = graph
                .port_slot(id, port)
                .is_some_and(|slot| slot_present(present, slot));
            if on && components.union(source, edge.neighbor.index()) {
                joined += 1;
            }
        }
    }
    joined == nodes
}

/// Whether every node is reached from node 0 along present arcs, followed
/// forward or backward.
fn reaches_all(graph: &PortGraph, present: Option<&[bool]>, forward: bool) -> bool {
    let nodes = graph.node_count();
    if nodes <= 1 {
        return true;
    }
    let mut seen = vec![false; nodes];
    seen[0] = true;
    let mut reached = 1;
    let mut queue = std::collections::VecDeque::from([NodeId(0)]);
    while let Some(node) = queue.pop_front() {
        let arcs: Vec<(NodeId, Option<usize>)> = if forward {
            graph
                .ports(node)
                .map(|(port, edge)| (edge.neighbor, graph.port_slot(node, port)))
                .collect()
        } else {
            graph
                .in_ports(node)
                .map(|(_, edge)| {
                    (
                        edge.neighbor,
                        graph.port_slot(edge.neighbor, edge.remote_port),
                    )
                })
                .collect()
        };
        for (other, slot) in arcs {
            if slot.is_some_and(|slot| slot_present(present, slot)) && !seen[other.index()] {
                seen[other.index()] = true;
                reached += 1;
                queue.push_back(other);
            }
        }
    }
    reached == nodes
}

fn strongly_connected(graph: &PortGraph, present: Option<&[bool]>) -> bool {
    reaches_all(graph, present, true) && reaches_all(graph, present, false)
}

/// A seeded out-arborescence from node 0 and in-arborescence to node 0 over
/// the arcs of `graph`, as a flag per outgoing slot. Their union strongly
/// connects every node. `None` when the graph is not strongly connected, so no
/// such pair of trees spans it.
fn strong_core(graph: &PortGraph, seed: u64, round: u64) -> Option<Vec<bool>> {
    let nodes = graph.node_count();
    let mut keep = vec![false; graph.slot_count()];
    if nodes <= 1 {
        return Some(keep);
    }
    for forward in [true, false] {
        let mut visited = vec![false; nodes];
        visited[0] = true;
        let mut reached = 1;
        let mut queue = std::collections::VecDeque::from([NodeId(0)]);
        while let Some(node) = queue.pop_front() {
            // (priority, slot, node on the other end of the arc), lowest first.
            let mut arcs: Vec<(u64, usize, NodeId)> = if forward {
                graph
                    .ports(node)
                    .filter_map(|(port, edge)| {
                        graph
                            .port_slot(node, port)
                            .map(|slot| (mix(seed, round, slot as u64), slot, edge.neighbor))
                    })
                    .collect()
            } else {
                graph
                    .in_ports(node)
                    .filter_map(|(_, edge)| {
                        graph
                            .port_slot(edge.neighbor, edge.remote_port)
                            .map(|slot| (mix(seed, round, slot as u64), slot, edge.neighbor))
                    })
                    .collect()
            };
            arcs.sort_unstable();
            for (_, slot, other) in arcs {
                if !visited[other.index()] {
                    visited[other.index()] = true;
                    reached += 1;
                    keep[slot] = true;
                    queue.push_back(other);
                }
            }
        }
        if reached != nodes {
            return None;
        }
    }
    Some(keep)
}

/// Calls `visit(slot, pair_key)` for every outgoing slot, where `pair_key`
/// names the unordered node pair the slot connects.
fn for_each_slot(graph: &PortGraph, mut visit: impl FnMut(usize, u64)) {
    for source in 0..graph.node_count() {
        let id = NodeId(u32::try_from(source).unwrap_or(u32::MAX));
        for (port, edge) in graph.ports(id) {
            let (low, high) = if source <= edge.neighbor.index() {
                (source as u64, edge.neighbor.index() as u64)
            } else {
                (edge.neighbor.index() as u64, source as u64)
            };
            if let Some(slot) = graph.port_slot(id, port) {
                visit(slot, (low << 32) | high);
            }
        }
    }
}

fn unpack_pair(key: u64) -> (usize, usize) {
    ((key >> 32) as usize, (key & 0xFFFF_FFFF) as usize)
}

fn mix(seed: u64, a: u64, b: u64) -> u64 {
    crate::DeterministicRng::new(seed ^ a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.rotate_left(17))
        .next_u64()
}

struct DisjointSets {
    parent: Vec<usize>,
}

impl DisjointSets {
    fn new(count: usize) -> Self {
        Self {
            parent: (0..count).collect(),
        }
    }

    fn find(&mut self, mut node: usize) -> usize {
        while self.parent[node] != node {
            self.parent[node] = self.parent[self.parent[node]];
            node = self.parent[node];
        }
        node
    }

    /// Joins the sets of `a` and `b`; `true` when they were apart.
    fn union(&mut self, a: usize, b: usize) -> bool {
        let (root_a, root_b) = (self.find(a), self.find(b));
        if root_a == root_b {
            return false;
        }
        self.parent[root_a] = root_b;
        true
    }
}

fn pack_port_tables(
    tables: Vec<Vec<PortEdge>>,
) -> Result<(Vec<NodePorts>, Vec<PortEdge>), GraphError> {
    if tables.len() > u32::MAX as usize {
        return Err(GraphError::TooManyNodes(tables.len()));
    }
    let mut nodes = Vec::with_capacity(tables.len());
    let total_ports = tables.iter().map(Vec::len).sum();
    if total_ports > u32::MAX as usize {
        return Err(GraphError::TooManyPorts(total_ports));
    }
    let mut ports = Vec::with_capacity(total_ports);
    for (index, table) in tables.into_iter().enumerate() {
        if table.len() > u16::MAX as usize {
            return Err(GraphError::DegreeTooLarge {
                node: NodeId(
                    u32::try_from(index).map_err(|_| GraphError::TooManyNodes(index + 1))?,
                ),
                degree: table.len(),
            });
        }
        nodes.push(NodePorts {
            start: u32::try_from(ports.len()).map_err(|_| GraphError::TooManyPorts(total_ports))?,
            len: u16::try_from(table.len()).map_err(|_| GraphError::DegreeTooLarge {
                node: NodeId(u32::try_from(index).unwrap_or(u32::MAX)),
                degree: table.len(),
            })?,
        });
        ports.extend(table);
    }
    Ok((nodes, ports))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_path_has_reciprocal_ports() {
        let graph =
            PortGraph::from_undirected_edges(3, &[(NodeId(0), NodeId(1)), (NodeId(1), NodeId(2))])
                .unwrap();
        assert_eq!(graph.direction(), EdgeDirection::Undirected);
        assert!(!graph.is_directed());
        assert_eq!(graph.edge_count(), 2);
        assert_eq!(
            graph.traverse(NodeId(0), PortId(0)).unwrap().neighbor,
            NodeId(1)
        );
        let middle_to_end = graph.traverse(NodeId(1), PortId(1)).unwrap();
        assert_eq!(
            middle_to_end,
            PortEdge {
                neighbor: NodeId(2),
                remote_port: PortId(0)
            }
        );
        graph.validate().unwrap();
    }

    #[test]
    fn rejects_nonreciprocal_table() {
        let error = PortGraph::from_port_tables(vec![
            vec![PortEdge {
                neighbor: NodeId(1),
                remote_port: PortId(0),
            }],
            vec![PortEdge {
                neighbor: NodeId(1),
                remote_port: PortId(0),
            }],
        ])
        .unwrap_err();
        assert!(matches!(error, GraphError::NonReciprocal { .. }));
    }

    #[test]
    fn directed_cycle_has_independent_in_and_out_ports() {
        let graph = PortGraph::from_directed_edges(
            3,
            &[
                (NodeId(0), NodeId(1)),
                (NodeId(1), NodeId(2)),
                (NodeId(2), NodeId(0)),
            ],
        )
        .unwrap();
        assert_eq!(graph.direction(), EdgeDirection::Directed);
        assert!(graph.is_directed());
        assert_eq!(graph.edge_count(), 3);
        assert_eq!(graph.out_degree(NodeId(0)), Some(1));
        assert_eq!(graph.in_degree(NodeId(0)), Some(1));
        assert_eq!(
            graph.traverse(NodeId(0), PortId(0)),
            Some(PortEdge {
                neighbor: NodeId(1),
                remote_port: PortId(0),
            })
        );
        assert_eq!(
            graph.traverse_in(NodeId(0), PortId(0)),
            Some(PortEdge {
                neighbor: NodeId(2),
                remote_port: PortId(0),
            })
        );
        graph.validate().unwrap();
    }

    #[test]
    fn directed_graph_allows_asymmetric_degrees_and_rejects_mismatched_in_ports() {
        let graph =
            PortGraph::from_directed_edges(3, &[(NodeId(0), NodeId(1)), (NodeId(0), NodeId(2))])
                .unwrap();
        assert_eq!(graph.out_degree(NodeId(0)), Some(2));
        assert_eq!(graph.in_degree(NodeId(0)), Some(0));
        assert_eq!(graph.out_degree(NodeId(1)), Some(0));
        assert_eq!(graph.in_degree(NodeId(1)), Some(1));

        let bad = PortGraph::from_directed_port_tables(
            vec![
                vec![PortEdge {
                    neighbor: NodeId(1),
                    remote_port: PortId(0),
                }],
                vec![],
            ],
            vec![vec![], vec![]],
        )
        .unwrap_err();
        assert!(matches!(bad, GraphError::InvalidRemotePort { .. }));
    }

    fn ring(nodes: u32) -> PortGraph {
        let edges: Vec<_> = (0..nodes)
            .map(|n| (NodeId(n), NodeId((n + 1) % nodes)))
            .collect();
        PortGraph::from_undirected_edges(nodes as usize, &edges).unwrap()
    }

    #[test]
    fn static_dynamics_keep_every_edge() {
        let graph = ring(6);
        for round in 0..5 {
            let snapshot = EdgeDynamics::Static.snapshot(&graph, 3, round);
            assert_eq!(snapshot.present_slots(), graph.slot_count());
            assert!(snapshot.is_weakly_connected());
            assert_eq!(
                snapshot.traverse(NodeId(0), PortId(0)),
                graph.traverse(NodeId(0), PortId(0))
            );
        }
        assert!(EdgeDynamics::Static.is_static());
        assert_eq!(EdgeDynamics::Static.label(), "static");
    }

    #[test]
    fn one_interval_snapshots_are_connected_symmetric_and_varying() {
        let nodes = 12;
        let mut edges: Vec<_> = (0..nodes)
            .map(|n| (NodeId(n), NodeId((n + 1) % nodes)))
            .collect();
        for n in 0..nodes {
            edges.push((NodeId(n), NodeId((n + 5) % nodes)));
        }
        edges.sort_unstable();
        edges.dedup_by(|a, b| (a.0.min(a.1), a.0.max(a.1)) == (b.0.min(b.1), b.0.max(b.1)));
        let graph = PortGraph::from_undirected_edges(nodes as usize, &edges).unwrap();
        let mut distinct = std::collections::BTreeSet::new();
        for seed in 0..4 {
            for round in 0..40 {
                let snapshot = EdgeDynamics::OneIntervalConnected.snapshot(&graph, seed, round);
                assert!(snapshot.is_weakly_connected(), "seed {seed} round {round}");
                // An undirected edge is present from both of its ends.
                for source in 0..nodes {
                    for (port, edge) in graph.ports(NodeId(source)) {
                        assert_eq!(
                            snapshot.is_present(NodeId(source), port),
                            snapshot.is_present(edge.neighbor, edge.remote_port)
                        );
                    }
                }
                // Reproducible from graph, seed and round alone.
                let again = EdgeDynamics::OneIntervalConnected.snapshot(&graph, seed, round);
                assert_eq!(snapshot.present, again.present);
                distinct.insert(snapshot.present.clone());
            }
        }
        assert!(distinct.len() > 20, "edges must change over rounds");
        assert_eq!(EdgeDynamics::OneIntervalConnected.label(), "1-interval");
    }

    #[test]
    fn one_interval_on_a_tree_keeps_every_edge() {
        // A tree's only spanning tree is itself.
        let graph = PortGraph::from_undirected_edges(
            4,
            &[
                (NodeId(0), NodeId(1)),
                (NodeId(1), NodeId(2)),
                (NodeId(1), NodeId(3)),
            ],
        )
        .unwrap();
        for round in 0..10 {
            let snapshot = EdgeDynamics::OneIntervalConnected.snapshot(&graph, 1, round);
            assert_eq!(snapshot.present_slots(), graph.slot_count());
        }
    }

    #[test]
    fn periodic_edges_vanish_once_per_period_and_recur() {
        let graph = ring(8);
        let dynamics = EdgeDynamics::Periodic { period: 4 };
        assert_eq!(dynamics.label(), "periodic:4");
        assert!(dynamics.validate().is_ok());
        for source in 0..8 {
            let id = NodeId(source);
            for (port, edge) in graph.ports(id) {
                let pattern: Vec<bool> = (0..12)
                    .map(|round| dynamics.snapshot(&graph, 7, round).is_present(id, port))
                    .collect();
                // Missing exactly once in every window of four rounds.
                for window in pattern.chunks(4) {
                    assert_eq!(window.iter().filter(|&&flag| !flag).count(), 1);
                }
                // Periodic with the period.
                assert_eq!(pattern[..8], pattern[4..]);
                // The reverse direction follows the same schedule.
                let reverse: Vec<bool> = (0..12)
                    .map(|round| {
                        dynamics
                            .snapshot(&graph, 7, round)
                            .is_present(edge.neighbor, edge.remote_port)
                    })
                    .collect();
                assert_eq!(pattern, reverse);
            }
        }
    }

    #[test]
    fn absent_edges_cannot_be_traversed() {
        let graph = ring(5);
        let dynamics = EdgeDynamics::Periodic { period: 2 };
        let mut absent = 0;
        let mut present = 0;
        for round in 0..2 {
            let snapshot = dynamics.snapshot(&graph, 1, round);
            for (port, edge) in graph.ports(NodeId(0)) {
                match snapshot.traverse(NodeId(0), port) {
                    Some(found) => {
                        assert_eq!(found, edge);
                        present += 1;
                    }
                    None => absent += 1,
                }
            }
            assert_eq!(
                snapshot.present_ports(NodeId(0)).len(),
                graph.degree(NodeId(0)).unwrap() as usize
                    - (0..2)
                        .filter(|&p| !snapshot.is_present(NodeId(0), PortId(p)))
                        .count()
            );
        }
        assert_eq!(absent, 2);
        assert_eq!(present, 2);
        assert!(EdgeDynamics::Periodic { period: 1 }.validate().is_err());
        assert!(EdgeDynamics::Periodic { period: 0 }.validate().is_err());
        assert_eq!(
            graph.port_slot(NodeId(0), PortId(9)),
            None,
            "unknown ports have no slot"
        );
        assert!(!dynamics
            .snapshot(&graph, 1, 0)
            .is_present(NodeId(0), PortId(9)));
    }

    #[test]
    fn dynamics_apply_to_directed_graphs() {
        let graph = PortGraph::from_directed_edges(
            4,
            &[
                (NodeId(0), NodeId(1)),
                (NodeId(1), NodeId(2)),
                (NodeId(2), NodeId(3)),
                (NodeId(3), NodeId(0)),
                (NodeId(0), NodeId(2)),
            ],
        )
        .unwrap();
        for round in 0..30 {
            let snapshot = EdgeDynamics::OneIntervalConnected.snapshot(&graph, 2, round);
            assert!(
                snapshot.is_weakly_connected(),
                "weakly connected in round {round}"
            );
        }
        let periodic = EdgeDynamics::Periodic { period: 3 };
        let present: usize = (0..3)
            .map(|r| periodic.snapshot(&graph, 2, r).present_slots())
            .sum();
        assert_eq!(present, 3 * graph.slot_count() - graph.slot_count());
    }

    #[test]
    fn directed_one_interval_stays_strongly_connected() {
        // A directed 3-cycle: every arc is a bridge, so every arc must stay.
        let cycle = PortGraph::from_directed_edges(
            3,
            &[
                (NodeId(0), NodeId(1)),
                (NodeId(1), NodeId(2)),
                (NodeId(2), NodeId(0)),
            ],
        )
        .unwrap();
        assert!(cycle.is_strongly_connected());
        assert!(EdgeDynamics::OneIntervalConnected
            .validate_graph(&cycle)
            .is_ok());
        for round in 0..200 {
            let snapshot = EdgeDynamics::OneIntervalConnected.snapshot(&cycle, 42, round);
            assert!(snapshot.is_strongly_connected(), "round {round}");
            assert_eq!(snapshot.present_slots(), 3, "round {round}");
        }
        // A graph with chords: arcs vary, strong connectivity never breaks.
        let chorded = PortGraph::from_directed_edges(
            5,
            &[
                (NodeId(0), NodeId(1)),
                (NodeId(1), NodeId(2)),
                (NodeId(2), NodeId(3)),
                (NodeId(3), NodeId(4)),
                (NodeId(4), NodeId(0)),
                (NodeId(0), NodeId(2)),
                (NodeId(2), NodeId(0)),
                (NodeId(1), NodeId(4)),
                (NodeId(3), NodeId(1)),
            ],
        )
        .unwrap();
        let mut counts = std::collections::BTreeSet::new();
        for seed in [0, 42, 7] {
            for round in 0..200 {
                let snapshot = EdgeDynamics::OneIntervalConnected.snapshot(&chorded, seed, round);
                assert!(
                    snapshot.is_strongly_connected(),
                    "seed {seed} round {round}"
                );
                counts.insert(snapshot.present_slots());
            }
        }
        assert!(counts.len() > 1, "the snapshots vary");
    }

    #[test]
    fn weak_connectivity_is_not_strong_connectivity() {
        // 0 -> 1 -> 2 is weakly but not strongly connected.
        let path =
            PortGraph::from_directed_edges(3, &[(NodeId(0), NodeId(1)), (NodeId(1), NodeId(2))])
                .unwrap();
        assert!(path.is_weakly_connected());
        assert!(!path.is_strongly_connected());
        assert_eq!(
            EdgeDynamics::OneIntervalConnected.validate_graph(&path),
            Err(crate::InvalidConfiguration::NotStronglyConnected)
        );
        assert!(EdgeDynamics::Static.validate_graph(&path).is_ok());
        let undirected = PortGraph::from_undirected_edges(3, &[(NodeId(0), NodeId(1))]).unwrap();
        assert!(!undirected.is_weakly_connected());
        assert!(EdgeDynamics::OneIntervalConnected
            .validate_graph(&undirected)
            .is_err());
    }
}
