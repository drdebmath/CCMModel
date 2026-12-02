#![allow(clippy::cast_possible_truncation)]

use ccm_core::{
    DeterministicRng, EdgeDirection, GraphError, NodeId, PortAssignment, PortEdge, PortGraph,
    PortId,
};
use core::fmt;
use std::collections::BTreeSet;

/// Structured graph families used by native experiments.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GraphFamily {
    Path,
    Cycle,
    Star,
    Complete,
    Tree {
        branching: usize,
    },
    /// A rectangular grid prefix. `columns` controls the width; the final row
    /// may be partial when `nodes` is not a multiple of the width.
    Grid {
        columns: usize,
    },
    /// A seeded connected graph formed from a random spanning tree plus the
    /// requested number of distinct non-tree edges.
    RandomConnected {
        extra_edges: usize,
    },
    /// A seeded connected graph whose degree never exceeds `max_degree`.
    RandomBoundedDegree {
        max_degree: usize,
    },
    /// A seeded tree drawn uniformly among the labelled trees on `nodes`
    /// nodes, from a random Prüfer sequence.
    RandomTree,
    /// The `d`-dimensional hypercube: `nodes` must be `2^d`, and nodes differ
    /// in one bit of their ID exactly when they are adjacent.
    Hypercube,
    /// The complete bipartite graph `K_{a,b}` with `a + b = nodes`. `left` is
    /// `a`, the nodes `0..a`; `None` splits the nodes as evenly as possible.
    Bipartite {
        left: Option<usize>,
    },
    /// A perfect `branching`-ary tree: every internal node has exactly
    /// `branching` children and every leaf has the same depth, so `nodes` must
    /// be `1 + b + b^2 + ... + b^h`. `branching` is at least 2. Unlike
    /// [`GraphFamily::Tree`], which fills the last level partially, any other
    /// size is refused.
    BalancedTree {
        branching: usize,
    },
}

impl GraphFamily {
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Path => "path".to_owned(),
            Self::Cycle => "cycle".to_owned(),
            Self::Star => "star".to_owned(),
            Self::Complete => "complete".to_owned(),
            Self::Tree { branching } => format!("tree:{branching}"),
            Self::Grid { columns } => format!("grid:{columns}"),
            Self::RandomConnected { extra_edges } => {
                format!("random-connected:{extra_edges}")
            }
            Self::RandomBoundedDegree { max_degree } => {
                format!("random-bounded:{max_degree}")
            }
            Self::RandomTree => "random-tree".to_owned(),
            Self::Hypercube => "hypercube".to_owned(),
            Self::Bipartite { left: None } => "bipartite".to_owned(),
            Self::Bipartite { left: Some(left) } => format!("bipartite:{left}"),
            Self::BalancedTree { branching } => format!("balanced-tree:{branching}"),
        }
    }
}

/// A graph family plus its size and, optionally, explicit local port tables.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GraphSpec {
    pub family: GraphFamily,
    pub nodes: usize,
    pub explicit_ports: Option<Vec<Vec<PortEdge>>>,
}

impl GraphSpec {
    #[must_use]
    pub const fn new(family: GraphFamily, nodes: usize) -> Self {
        Self {
            family,
            nodes,
            explicit_ports: None,
        }
    }

    #[must_use]
    pub fn with_explicit_ports(mut self, ports: Vec<Vec<PortEdge>>) -> Self {
        self.explicit_ports = Some(ports);
        self
    }

    #[must_use]
    pub fn label(&self) -> String {
        self.family.label()
    }

    /// Checks the node and edge budgets before anything is allocated, so a
    /// request for a huge dense graph is refused rather than attempted.
    ///
    /// # Errors
    ///
    /// Returns [`GraphGenerationError::OverBudget`] when the graph would have
    /// more than [`MAX_NODES`] nodes or [`MAX_EDGES`] edges.
    pub fn check_budget(&self) -> Result<(), GraphGenerationError> {
        if self.nodes > MAX_NODES {
            return Err(GraphGenerationError::OverBudget {
                family: self.family.label(),
                resource: "nodes",
                requested: self.nodes as u128,
                limit: MAX_NODES as u128,
            });
        }
        let edges = self.family.edge_bound(self.nodes);
        if edges > u128::from(MAX_EDGES) {
            return Err(GraphGenerationError::OverBudget {
                family: self.family.label(),
                resource: "edges",
                requested: edges,
                limit: u128::from(MAX_EDGES),
            });
        }
        Ok(())
    }
}

/// The most nodes a native graph may have.
pub const MAX_NODES: usize = 1_000_000;

/// The most edges a native graph may have. A dense family such as `Complete`
/// reaches this at a few thousand nodes; the port tables of a graph at the
/// limit hold about 20 million entries.
pub const MAX_EDGES: u64 = 10_000_000;

impl GraphFamily {
    /// An upper bound on the number of edges of this family on `nodes` nodes,
    /// computed without building anything. Parameters are used as given, so a
    /// huge `extra_edges`, `max_degree` or partition is bounded by what a
    /// simple graph on `nodes` nodes can hold.
    #[must_use]
    pub fn edge_bound(&self, nodes: usize) -> u128 {
        let n = nodes as u128;
        let simple = n * n.saturating_sub(1) / 2;
        let tree = n.saturating_sub(1);
        let bound = match self {
            Self::Path
            | Self::Star
            | Self::Tree { .. }
            | Self::RandomTree
            | Self::BalancedTree { .. } => tree,
            Self::Cycle => n,
            Self::Complete => simple,
            Self::Grid { .. } => 2 * n,
            Self::RandomConnected { extra_edges } => tree.saturating_add(*extra_edges as u128),
            Self::RandomBoundedDegree { max_degree } => {
                (n * (*max_degree as u128).min(n.saturating_sub(1)) / 2).max(tree)
            }
            Self::Hypercube => {
                if nodes.is_power_of_two() {
                    n * u128::from(nodes.trailing_zeros()) / 2
                } else {
                    0
                }
            }
            Self::Bipartite { left } => {
                let left = left.unwrap_or(nodes / 2) as u128;
                left.min(n) * n.saturating_sub(left)
            }
        };
        bound.min(simple.max(tree))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GraphGenerationError {
    InvalidSize {
        family: String,
        nodes: usize,
    },
    InvalidParameter {
        family: String,
        parameter: usize,
    },
    ExplicitPortsMissing,
    /// Explicit port tables describe undirected graphs only.
    ExplicitDirectedPorts,
    ExplicitPortsSize {
        expected: usize,
        actual: usize,
    },
    /// The graph would be bigger than the node or edge budget.
    OverBudget {
        family: String,
        resource: &'static str,
        requested: u128,
        limit: u128,
    },
    Core(GraphError),
}

impl fmt::Display for GraphGenerationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GraphGenerationError {}

impl From<GraphError> for GraphGenerationError {
    fn from(value: GraphError) -> Self {
        Self::Core(value)
    }
}

/// Generates a deterministic port graph for a structured family.
///
/// Canonical ports are ordered by neighboring node ID.  Random and
/// adversarial assignments retain the same undirected graph while changing
/// both endpoint-local port orders.  Explicit assignments are accepted only
/// when the caller supplies reciprocal tables on `GraphSpec`.
/// Generates a deterministic graph and port assignment.
///
/// # Errors
///
/// Returns an error for an invalid family size, explicit table, degree, or
/// port-domain overflow.
///
/// # Panics
///
/// Panics only if the internally constructed undirected adjacency loses its
/// reciprocal entry, which indicates an implementation defect.
pub fn generate_graph(
    spec: &GraphSpec,
    assignment: PortAssignment,
    seed: u64,
) -> Result<PortGraph, GraphGenerationError> {
    if assignment == PortAssignment::Explicit {
        let tables = spec
            .explicit_ports
            .as_ref()
            .ok_or(GraphGenerationError::ExplicitPortsMissing)?;
        if tables.len() != spec.nodes {
            return Err(GraphGenerationError::ExplicitPortsSize {
                expected: spec.nodes,
                actual: tables.len(),
            });
        }
        return PortGraph::from_port_tables(tables.clone()).map_err(Into::into);
    }

    spec.check_budget()?;
    let edges = family_edges(&spec.family, spec.nodes, seed)?;
    let mut adjacency = vec![Vec::new(); spec.nodes];
    for &(a, b) in &edges {
        adjacency[a.index()].push(b);
        adjacency[b.index()].push(a);
    }
    for neighbors in &mut adjacency {
        neighbors.sort_unstable();
    }

    let mut rng = DeterministicRng::new(seed);
    if assignment == PortAssignment::Random {
        for neighbors in &mut adjacency {
            rng.shuffle(neighbors);
        }
    } else if assignment == PortAssignment::Adversarial {
        for neighbors in &mut adjacency {
            neighbors.reverse();
        }
    }

    // The port at each neighbour that leads back, by binary search over a
    // sorted copy of its list: O(log deg) per edge instead of a scan.
    let index = PortIndex::new(&adjacency);
    let mut ports = vec![Vec::<PortEdge>::new(); spec.nodes];
    for (source, neighbors) in adjacency.iter().enumerate() {
        let source_id = NodeId(source as u32);
        ports[source].reserve(neighbors.len());
        for &neighbor in neighbors {
            let remote = index
                .port_of(neighbor.index(), source_id)
                .expect("undirected edge must have a reciprocal adjacency entry");
            ports[source].push(PortEdge {
                neighbor,
                remote_port: PortId(remote),
            });
        }
    }
    PortGraph::from_port_tables(ports).map_err(Into::into)
}

/// Generates a deterministic directed port-labelled graph for a structured
/// family: separate out-ports and in-ports at every node.
///
/// A cycle is oriented one way round, so every node has one out-port and one
/// in-port. Every other family keeps both arcs of each of its edges, which
/// leaves the graph strongly connected but gives each arc its own out-port at
/// its tail and in-port at its head. Canonical ports are ordered by the
/// neighbour's ID; random and adversarial assignments reorder the out-ports
/// and the in-ports of each node independently.
///
/// # Errors
///
/// Returns an error for an invalid family size, degree overflow, or explicit
/// port tables (which describe undirected graphs only).
///
/// # Panics
///
/// Panics only if the internally built adjacency loses an entry, which would
/// be an implementation defect.
pub fn generate_directed_graph(
    spec: &GraphSpec,
    assignment: PortAssignment,
    seed: u64,
) -> Result<PortGraph, GraphGenerationError> {
    if assignment == PortAssignment::Explicit {
        return Err(GraphGenerationError::ExplicitDirectedPorts);
    }
    spec.check_budget()?;
    let nodes = spec.nodes;
    let edges = family_edges(&spec.family, nodes, seed)?;
    let mut out_adjacency = vec![Vec::new(); nodes];
    let mut in_adjacency = vec![Vec::new(); nodes];
    let oriented = matches!(spec.family, GraphFamily::Cycle);
    for &(a, b) in &edges {
        out_adjacency[a.index()].push(b);
        in_adjacency[b.index()].push(a);
        if !oriented {
            out_adjacency[b.index()].push(a);
            in_adjacency[a.index()].push(b);
        }
    }
    let mut rng = DeterministicRng::new(seed);
    for list in out_adjacency.iter_mut().chain(in_adjacency.iter_mut()) {
        list.sort_unstable();
        match assignment {
            PortAssignment::Random => rng.shuffle(list),
            PortAssignment::Adversarial => list.reverse(),
            _ => {}
        }
    }
    let out_index = PortIndex::new(&out_adjacency);
    let in_index = PortIndex::new(&in_adjacency);
    let mut out_tables = vec![Vec::<PortEdge>::new(); nodes];
    let mut in_tables = vec![Vec::<PortEdge>::new(); nodes];
    for source in 0..nodes {
        let source_id = NodeId(source as u32);
        for &target in &out_adjacency[source] {
            let port = in_index
                .port_of(target.index(), source_id)
                .expect("every arc is listed at both of its ends");
            out_tables[source].push(PortEdge {
                neighbor: target,
                remote_port: PortId(port),
            });
        }
        for &origin in &in_adjacency[source] {
            let port = out_index
                .port_of(origin.index(), source_id)
                .expect("every arc is listed at both of its ends");
            in_tables[source].push(PortEdge {
                neighbor: origin,
                remote_port: PortId(port),
            });
        }
    }
    PortGraph::from_directed_port_tables(out_tables, in_tables).map_err(Into::into)
}

/// Generates the graph in the given direction: [`generate_graph`] for
/// undirected edges, [`generate_directed_graph`] for directed ones.
///
/// # Errors
///
/// As the generator for the chosen direction.
pub fn generate_graph_with_direction(
    spec: &GraphSpec,
    assignment: PortAssignment,
    seed: u64,
    direction: EdgeDirection,
) -> Result<PortGraph, GraphGenerationError> {
    match direction {
        EdgeDirection::Undirected => generate_graph(spec, assignment, seed),
        EdgeDirection::Directed => generate_directed_graph(spec, assignment, seed),
    }
}

/// Per node, its neighbours sorted by node ID with the local port of each, so
/// the port that leads to a given neighbour is found by binary search.
struct PortIndex {
    sorted: Vec<Vec<(u32, u16)>>,
}

impl PortIndex {
    /// `adjacency[node]` lists the neighbours in port order.
    fn new(adjacency: &[Vec<NodeId>]) -> Self {
        let sorted = adjacency
            .iter()
            .map(|neighbors| {
                let mut list: Vec<(u32, u16)> = neighbors
                    .iter()
                    .enumerate()
                    .map(|(port, neighbor)| (neighbor.0, port as u16))
                    .collect();
                list.sort_unstable();
                list
            })
            .collect();
        Self { sorted }
    }

    /// The local port of `node` that leads to `neighbor`.
    fn port_of(&self, node: usize, neighbor: NodeId) -> Option<u16> {
        let list = &self.sorted[node];
        list.binary_search_by_key(&neighbor.0, |&(id, _)| id)
            .ok()
            .map(|at| list[at].1)
    }
}

fn family_edges(
    family: &GraphFamily,
    nodes: usize,
    seed: u64,
) -> Result<Vec<(NodeId, NodeId)>, GraphGenerationError> {
    let family_name = family.label();
    let mut edges = Vec::new();
    match family {
        GraphFamily::Path => {
            for node in 0..nodes.saturating_sub(1) {
                edges.push((NodeId(node as u32), NodeId((node + 1) as u32)));
            }
        }
        GraphFamily::Cycle => {
            if nodes < 3 {
                return Err(GraphGenerationError::InvalidSize {
                    family: family_name,
                    nodes,
                });
            }
            for node in 0..nodes {
                edges.push((NodeId(node as u32), NodeId(((node + 1) % nodes) as u32)));
            }
        }
        GraphFamily::Star => {
            for node in 1..nodes {
                edges.push((NodeId(0), NodeId(node as u32)));
            }
        }
        GraphFamily::Complete => {
            for left in 0..nodes {
                for right in (left + 1)..nodes {
                    edges.push((NodeId(left as u32), NodeId(right as u32)));
                }
            }
        }
        GraphFamily::Tree { branching } => {
            if *branching == 0 {
                return Err(GraphGenerationError::InvalidParameter {
                    family: family_name,
                    parameter: *branching,
                });
            }
            for child in 1..nodes {
                let parent = (child - 1) / branching;
                edges.push((NodeId(parent as u32), NodeId(child as u32)));
            }
        }
        GraphFamily::Grid { columns } => {
            if *columns == 0 {
                return Err(GraphGenerationError::InvalidParameter {
                    family: family_name,
                    parameter: *columns,
                });
            }
            for node in 0..nodes {
                let column = node % columns;
                if column + 1 < *columns && node + 1 < nodes {
                    edges.push((NodeId(node as u32), NodeId((node + 1) as u32)));
                }
                if node + columns < nodes {
                    edges.push((NodeId(node as u32), NodeId((node + columns) as u32)));
                }
            }
        }
        GraphFamily::RandomConnected { extra_edges } => {
            edges = random_connected_edges(nodes, *extra_edges, seed);
        }
        GraphFamily::RandomBoundedDegree { max_degree } => {
            if *max_degree == 0 || (*max_degree == 1 && nodes > 2) {
                return Err(GraphGenerationError::InvalidParameter {
                    family: family_name,
                    parameter: *max_degree,
                });
            }
            edges = random_bounded_edges(nodes, *max_degree, seed);
        }
        GraphFamily::RandomTree => {
            edges = random_tree_edges(nodes, seed);
        }
        GraphFamily::Hypercube => edges = hypercube_edges(nodes, family_name)?,
        GraphFamily::Bipartite { left } => edges = bipartite_edges(nodes, *left, family_name)?,
        GraphFamily::BalancedTree { branching } => {
            edges = balanced_tree_edges(nodes, *branching, family_name)?;
        }
    }
    Ok(edges)
}

fn hypercube_edges(
    nodes: usize,
    family: String,
) -> Result<Vec<(NodeId, NodeId)>, GraphGenerationError> {
    if nodes == 0 || !nodes.is_power_of_two() {
        return Err(GraphGenerationError::InvalidSize { family, nodes });
    }
    let mut edges = Vec::new();
    for node in 0..nodes {
        for bit in 0..nodes.trailing_zeros() {
            let neighbor = node ^ (1 << bit);
            if node < neighbor {
                edges.push((NodeId(node as u32), NodeId(neighbor as u32)));
            }
        }
    }
    Ok(edges)
}

fn bipartite_edges(
    nodes: usize,
    left: Option<usize>,
    family: String,
) -> Result<Vec<(NodeId, NodeId)>, GraphGenerationError> {
    if nodes < 2 {
        return Err(GraphGenerationError::InvalidSize { family, nodes });
    }
    let left = left.unwrap_or(nodes / 2);
    if left == 0 || left >= nodes {
        return Err(GraphGenerationError::InvalidParameter {
            family,
            parameter: left,
        });
    }
    let mut edges = Vec::with_capacity(left * (nodes - left));
    for a in 0..left {
        for b in left..nodes {
            edges.push((NodeId(a as u32), NodeId(b as u32)));
        }
    }
    Ok(edges)
}

fn balanced_tree_edges(
    nodes: usize,
    branching: usize,
    family: String,
) -> Result<Vec<(NodeId, NodeId)>, GraphGenerationError> {
    if branching < 2 {
        return Err(GraphGenerationError::InvalidParameter {
            family,
            parameter: branching,
        });
    }
    if !is_perfect_tree_size(nodes, branching) {
        return Err(GraphGenerationError::InvalidSize { family, nodes });
    }
    Ok((1..nodes)
        .map(|child| {
            (
                NodeId(((child - 1) / branching) as u32),
                NodeId(child as u32),
            )
        })
        .collect())
}

/// Whether `nodes == 1 + b + b^2 + ... + b^h` for some `h >= 0`.
fn is_perfect_tree_size(nodes: usize, branching: usize) -> bool {
    let mut total = 1_usize;
    let mut level = 1_usize;
    while total < nodes {
        let Some(next) = level.checked_mul(branching) else {
            return false;
        };
        level = next;
        let Some(sum) = total.checked_add(level) else {
            return false;
        };
        total = sum;
    }
    total == nodes
}

/// A uniformly random labelled tree: decode a random Prüfer sequence of
/// length `nodes − 2`. Every node appears in the sequence one time fewer than
/// its degree, so the shapes range from paths to stars.
fn random_tree_edges(nodes: usize, seed: u64) -> Vec<(NodeId, NodeId)> {
    if nodes < 2 {
        return Vec::new();
    }
    let mut rng = DeterministicRng::new(seed);
    let sequence: Vec<usize> = (0..nodes - 2)
        .map(|_| rng.index(nodes).expect("the tree has nodes"))
        .collect();
    let mut degree = vec![1_usize; nodes];
    for &node in &sequence {
        degree[node] += 1;
    }
    // The smallest leaf is joined to each sequence entry in turn.
    let mut leaves: BTreeSet<usize> = (0..nodes).filter(|&node| degree[node] == 1).collect();
    let mut edges = Vec::with_capacity(nodes - 1);
    for &node in &sequence {
        let leaf = leaves
            .pop_first()
            .expect("a Prüfer sequence always leaves a leaf");
        edges.push((leaf.min(node), leaf.max(node)));
        degree[node] -= 1;
        if degree[node] == 1 {
            leaves.insert(node);
        }
    }
    let last = leaves.pop_first().expect("two leaves remain");
    let other = leaves.pop_first().expect("two leaves remain");
    edges.push((last, other));
    edges
        .into_iter()
        .map(|(left, right)| (NodeId(left as u32), NodeId(right as u32)))
        .collect()
}

fn random_connected_edges(nodes: usize, extra_edges: usize, seed: u64) -> Vec<(NodeId, NodeId)> {
    let mut rng = DeterministicRng::new(seed);
    let mut edges = BTreeSet::new();
    for node in 1..nodes {
        let parent = rng
            .index(node)
            .expect("a non-root node has a parent candidate");
        edges.insert((parent, node));
    }
    let maximum = nodes.saturating_mul(nodes.saturating_sub(1)) / 2;
    let target = edges.len().saturating_add(extra_edges).min(maximum);
    let mut attempts = 0_usize;
    let attempt_limit = maximum.saturating_mul(8).max(32);
    while edges.len() < target && attempts < attempt_limit {
        attempts = attempts.saturating_add(1);
        let Some(left) = rng.index(nodes) else { break };
        let Some(right) = rng.index(nodes) else { break };
        if left != right {
            edges.insert((left.min(right), left.max(right)));
        }
    }
    // A deterministic fallback guarantees the exact requested density even
    // when random sampling repeatedly hits existing edges.
    if edges.len() < target {
        'outer: for left in 0..nodes {
            for right in (left + 1)..nodes {
                edges.insert((left, right));
                if edges.len() == target {
                    break 'outer;
                }
            }
        }
    }
    edges
        .into_iter()
        .map(|(left, right)| (NodeId(left as u32), NodeId(right as u32)))
        .collect()
}

fn random_bounded_edges(nodes: usize, max_degree: usize, seed: u64) -> Vec<(NodeId, NodeId)> {
    if nodes < 2 {
        return Vec::new();
    }
    let mut rng = DeterministicRng::new(seed);
    let mut degrees = vec![0_usize; nodes];
    let mut edges = BTreeSet::new();
    for node in 1..nodes {
        let candidates: Vec<usize> = (0..node)
            .filter(|&candidate| degrees[candidate] < max_degree)
            .collect();
        let selected = rng
            .index(candidates.len())
            .map_or(node - 1, |index| candidates[index]);
        edges.insert((selected, node));
        degrees[selected] = degrees[selected].saturating_add(1);
        degrees[node] = degrees[node].saturating_add(1);
    }
    let target = nodes
        .saturating_mul(max_degree)
        .checked_div(2)
        .unwrap_or(0)
        .max(edges.len());
    let attempt_limit = nodes.saturating_mul(max_degree).saturating_mul(16).max(32);
    for _ in 0..attempt_limit {
        if edges.len() >= target {
            break;
        }
        let Some(left) = rng.index(nodes) else { break };
        let Some(right) = rng.index(nodes) else { break };
        if left == right || degrees[left] >= max_degree || degrees[right] >= max_degree {
            continue;
        }
        let edge = (left.min(right), left.max(right));
        if edges.insert(edge) {
            degrees[left] += 1;
            degrees[right] += 1;
        }
    }
    edges
        .into_iter()
        .map(|(left, right)| (NodeId(left as u32), NodeId(right as u32)))
        .collect()
}

/// The edges of `graph` as `(from, to)` pairs, sorted by `(from, to)`: each
/// undirected edge once with `from < to`, each directed arc as it is. Building
/// a graph from them with `PortGraph::from_undirected_edges` (or
/// `from_directed_edges`) gives back a canonical-port graph, which is how a
/// caller outside this crate, such as the browser adapter, reproduces the
/// graph of a native run.
#[must_use]
pub fn edge_list(graph: &PortGraph) -> Vec<(u32, u32)> {
    let mut edges = Vec::with_capacity(graph.slot_count());
    for node in 0..graph.node_count() {
        let from = NodeId(node as u32);
        for (_, edge) in graph.ports(from) {
            if graph.is_directed() || from < edge.neighbor {
                edges.push((from.0, edge.neighbor.0));
            }
        }
    }
    edges.sort_unstable();
    edges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_list_rebuilds_the_canonical_graph() {
        let families = [
            (GraphFamily::Path, 7),
            (GraphFamily::Cycle, 8),
            (GraphFamily::Star, 6),
            (GraphFamily::Complete, 5),
            (GraphFamily::Tree { branching: 2 }, 9),
            (GraphFamily::Grid { columns: 3 }, 9),
            (GraphFamily::RandomConnected { extra_edges: 4 }, 10),
            (GraphFamily::RandomTree, 9),
            (GraphFamily::Hypercube, 8),
        ];
        for (family, nodes) in families {
            let spec = GraphSpec::new(family.clone(), nodes);
            let graph = generate_graph(&spec, PortAssignment::Canonical, 42).unwrap();
            let pairs: Vec<(NodeId, NodeId)> = edge_list(&graph)
                .into_iter()
                .map(|(a, b)| (NodeId(a), NodeId(b)))
                .collect();
            let rebuilt = PortGraph::from_undirected_edges(nodes, &pairs).unwrap();
            assert_eq!(rebuilt, graph, "{family:?}");
            let directed = generate_directed_graph(&spec, PortAssignment::Canonical, 42).unwrap();
            let arcs: Vec<(NodeId, NodeId)> = edge_list(&directed)
                .into_iter()
                .map(|(a, b)| (NodeId(a), NodeId(b)))
                .collect();
            let rebuilt = PortGraph::from_directed_edges(nodes, &arcs).unwrap();
            assert_eq!(rebuilt, directed, "directed {family:?}");
        }
    }

    #[test]
    fn structured_families_have_expected_sizes() {
        let cases = [
            (GraphFamily::Path, 5, 4),
            (GraphFamily::Cycle, 5, 5),
            (GraphFamily::Star, 5, 4),
            (GraphFamily::Complete, 5, 10),
            (GraphFamily::Tree { branching: 2 }, 5, 4),
            (GraphFamily::Grid { columns: 3 }, 9, 12),
            (GraphFamily::RandomConnected { extra_edges: 3 }, 5, 7),
        ];
        for (family, nodes, edges) in cases {
            let graph = generate_graph(
                &GraphSpec::new(family, nodes),
                PortAssignment::Canonical,
                42,
            )
            .unwrap();
            assert_eq!(graph.node_count(), nodes);
            assert_eq!(graph.edge_count(), edges);
            graph.validate().unwrap();
        }
    }

    #[test]
    fn random_bounded_family_is_reproducible_connected_and_bounded() {
        let spec = GraphSpec::new(GraphFamily::RandomBoundedDegree { max_degree: 3 }, 40);
        let first = generate_graph(&spec, PortAssignment::Random, 71).unwrap();
        let second = generate_graph(&spec, PortAssignment::Random, 71).unwrap();
        assert_eq!(first, second);
        assert!((0..first.node_count()).all(|node| first
            .degree(NodeId(node as u32))
            .is_some_and(|degree| degree <= 3)));
        assert!(first.edge_count() >= first.node_count() - 1);
    }

    #[test]
    fn random_trees_are_trees_of_many_shapes() {
        let mut max_degrees = BTreeSet::new();
        for nodes in 1..40 {
            for seed in 0..20 {
                let spec = GraphSpec::new(GraphFamily::RandomTree, nodes);
                let graph = generate_graph(&spec, PortAssignment::Random, seed).unwrap();
                assert_eq!(
                    graph,
                    generate_graph(&spec, PortAssignment::Random, seed).unwrap()
                );
                assert_eq!(graph.node_count(), nodes);
                assert_eq!(graph.edge_count(), nodes.saturating_sub(1));
                graph.validate().unwrap();
                // Connected: a search from node 0 reaches every node.
                let mut seen = vec![false; nodes];
                let mut stack = vec![0_usize];
                if nodes > 0 {
                    seen[0] = true;
                }
                while let Some(node) = stack.pop() {
                    let id = NodeId(node as u32);
                    for port in 0..graph.degree(id).unwrap() {
                        let next = graph.traverse(id, PortId(port)).unwrap().neighbor.index();
                        if !seen[next] {
                            seen[next] = true;
                            stack.push(next);
                        }
                    }
                }
                assert!(seen.iter().all(|&reached| reached) || nodes == 0);
                let max = (0..nodes)
                    .map(|node| graph.degree(NodeId(node as u32)).unwrap())
                    .max();
                max_degrees.insert(max);
            }
        }
        // Not one fixed shape: paths, stars and everything between.
        assert!(max_degrees.len() > 4, "{max_degrees:?}");
    }

    #[test]
    fn random_ports_are_seeded_and_reciprocal() {
        let spec = GraphSpec::new(GraphFamily::Complete, 6);
        let first = generate_graph(&spec, PortAssignment::Random, 7).unwrap();
        let second = generate_graph(&spec, PortAssignment::Random, 7).unwrap();
        assert_eq!(first, second);
        first.validate().unwrap();
    }

    #[test]
    fn cycle_rejects_duplicate_edge_size() {
        let result = generate_graph(
            &GraphSpec::new(GraphFamily::Cycle, 2),
            PortAssignment::Canonical,
            0,
        );
        assert!(matches!(
            result,
            Err(GraphGenerationError::InvalidSize { .. })
        ));
    }

    fn spec(family: GraphFamily, nodes: usize) -> GraphSpec {
        GraphSpec::new(family, nodes)
    }

    fn degrees(graph: &PortGraph) -> Vec<u16> {
        (0..graph.node_count())
            .map(|node| graph.degree(NodeId(node as u32)).unwrap())
            .collect()
    }

    #[test]
    fn hypercube_has_dimension_regular_bit_flip_edges() {
        for dimension in 0..6_u32 {
            let nodes = 1_usize << dimension;
            let graph = generate_graph(
                &spec(GraphFamily::Hypercube, nodes),
                PortAssignment::Canonical,
                1,
            )
            .unwrap();
            graph.validate().unwrap();
            assert_eq!(graph.node_count(), nodes);
            assert_eq!(graph.edge_count(), nodes * dimension as usize / 2);
            assert!(degrees(&graph).iter().all(|&d| u32::from(d) == dimension));
            for node in 0..nodes {
                for (_, edge) in graph.ports(NodeId(node as u32)) {
                    assert_eq!((node ^ edge.neighbor.index()).count_ones(), 1);
                }
            }
        }
        for bad in [0, 3, 6, 12] {
            assert!(matches!(
                generate_graph(
                    &spec(GraphFamily::Hypercube, bad),
                    PortAssignment::Canonical,
                    1
                ),
                Err(GraphGenerationError::InvalidSize { .. })
            ));
        }
        assert_eq!(GraphFamily::Hypercube.label(), "hypercube");
    }

    #[test]
    fn bipartite_is_complete_between_its_sides() {
        let graph = generate_graph(
            &spec(GraphFamily::Bipartite { left: Some(2) }, 7),
            PortAssignment::Canonical,
            1,
        )
        .unwrap();
        graph.validate().unwrap();
        assert_eq!(graph.edge_count(), 2 * 5);
        assert_eq!(degrees(&graph), vec![5, 5, 2, 2, 2, 2, 2]);
        for node in 0..7 {
            for (_, edge) in graph.ports(NodeId(node)) {
                assert_ne!(node < 2, edge.neighbor.index() < 2, "edges cross the sides");
            }
        }
        let even = generate_graph(
            &spec(GraphFamily::Bipartite { left: None }, 8),
            PortAssignment::Random,
            4,
        )
        .unwrap();
        assert_eq!(even.edge_count(), 16);
        let odd = generate_graph(
            &spec(GraphFamily::Bipartite { left: None }, 5),
            PortAssignment::Random,
            4,
        )
        .unwrap();
        assert_eq!(odd.edge_count(), 6);
        for (family, nodes) in [
            (GraphFamily::Bipartite { left: Some(0) }, 4),
            (GraphFamily::Bipartite { left: Some(4) }, 4),
        ] {
            assert!(matches!(
                generate_graph(&spec(family, nodes), PortAssignment::Canonical, 1),
                Err(GraphGenerationError::InvalidParameter { .. })
            ));
        }
        assert!(generate_graph(
            &spec(GraphFamily::Bipartite { left: None }, 1),
            PortAssignment::Canonical,
            1
        )
        .is_err());
        assert_eq!(GraphFamily::Bipartite { left: None }.label(), "bipartite");
        assert_eq!(
            GraphFamily::Bipartite { left: Some(3) }.label(),
            "bipartite:3"
        );
    }

    #[test]
    fn balanced_tree_is_perfect() {
        let graph = generate_graph(
            &spec(GraphFamily::BalancedTree { branching: 3 }, 13),
            PortAssignment::Canonical,
            1,
        )
        .unwrap();
        graph.validate().unwrap();
        assert_eq!(graph.edge_count(), 12);
        // The root has 3 children, the 3 inner nodes have 3 children and a
        // parent, the 9 leaves have a parent only.
        let mut counts = degrees(&graph);
        counts.sort_unstable();
        assert_eq!(counts, [1, 1, 1, 1, 1, 1, 1, 1, 1, 3, 4, 4, 4]);
        for size in [1, 3, 7, 15, 31] {
            assert!(generate_graph(
                &spec(GraphFamily::BalancedTree { branching: 2 }, size),
                PortAssignment::Random,
                2
            )
            .is_ok());
        }
        for size in [2, 4, 5, 6, 8, 14] {
            assert!(matches!(
                generate_graph(
                    &spec(GraphFamily::BalancedTree { branching: 2 }, size),
                    PortAssignment::Canonical,
                    1
                ),
                Err(GraphGenerationError::InvalidSize { .. })
            ));
        }
        assert!(matches!(
            generate_graph(
                &spec(GraphFamily::BalancedTree { branching: 1 }, 3),
                PortAssignment::Canonical,
                1
            ),
            Err(GraphGenerationError::InvalidParameter { .. })
        ));
        // The existing heap-shaped Tree still accepts a partial last level.
        assert!(generate_graph(
            &spec(GraphFamily::Tree { branching: 2 }, 6),
            PortAssignment::Canonical,
            1
        )
        .is_ok());
        assert_eq!(
            GraphFamily::BalancedTree { branching: 2 }.label(),
            "balanced-tree:2"
        );
    }

    #[test]
    fn existing_grid_and_tree_families_are_unchanged() {
        let grid = generate_graph(
            &spec(GraphFamily::Grid { columns: 4 }, 12),
            PortAssignment::Canonical,
            1,
        )
        .unwrap();
        assert_eq!(grid.edge_count(), 17);
        let tree = generate_graph(
            &spec(GraphFamily::Tree { branching: 2 }, 7),
            PortAssignment::Canonical,
            1,
        )
        .unwrap();
        assert_eq!(tree.edge_count(), 6);
    }

    #[test]
    fn directed_cycle_is_oriented_one_way() {
        let graph =
            generate_directed_graph(&spec(GraphFamily::Cycle, 5), PortAssignment::Canonical, 1)
                .unwrap();
        graph.validate().unwrap();
        assert!(graph.is_directed());
        assert_eq!(graph.edge_count(), 5);
        for node in 0..5_u32 {
            assert_eq!(graph.out_degree(NodeId(node)), Some(1));
            assert_eq!(graph.in_degree(NodeId(node)), Some(1));
            let edge = graph.traverse(NodeId(node), PortId(0)).unwrap();
            assert_eq!(edge.neighbor, NodeId((node + 1) % 5));
        }
    }

    #[test]
    fn other_directed_families_keep_both_arcs_with_separate_ports() {
        for assignment in [
            PortAssignment::Canonical,
            PortAssignment::Random,
            PortAssignment::Adversarial,
        ] {
            for family in [
                GraphFamily::Path,
                GraphFamily::Star,
                GraphFamily::Complete,
                GraphFamily::Hypercube,
                GraphFamily::Tree { branching: 2 },
            ] {
                let nodes = 8;
                let undirected =
                    generate_graph(&spec(family.clone(), nodes), assignment, 3).unwrap();
                let directed =
                    generate_directed_graph(&spec(family, nodes), assignment, 3).unwrap();
                directed.validate().unwrap();
                assert!(directed.is_directed());
                assert_eq!(directed.edge_count(), 2 * undirected.edge_count());
                for node in 0..nodes as u32 {
                    let id = NodeId(node);
                    assert_eq!(directed.out_degree(id), undirected.degree(id));
                    assert_eq!(directed.in_degree(id), undirected.degree(id));
                    // The arc u -> v is matched by the arc v -> u.
                    for (_, edge) in directed.ports(id) {
                        assert!(directed
                            .ports(edge.neighbor)
                            .any(|(_, back)| back.neighbor == id));
                    }
                }
            }
        }
    }

    #[test]
    fn directed_generation_is_reproducible_and_refuses_explicit_tables() {
        let family = spec(GraphFamily::Complete, 6);
        let first = generate_directed_graph(&family, PortAssignment::Random, 9).unwrap();
        assert_eq!(
            first,
            generate_directed_graph(&family, PortAssignment::Random, 9).unwrap()
        );
        assert_eq!(
            generate_directed_graph(&family, PortAssignment::Explicit, 9),
            Err(GraphGenerationError::ExplicitDirectedPorts)
        );
        let via_direction = generate_graph_with_direction(
            &family,
            PortAssignment::Random,
            9,
            EdgeDirection::Directed,
        )
        .unwrap();
        assert_eq!(first, via_direction);
        let undirected = generate_graph_with_direction(
            &family,
            PortAssignment::Random,
            9,
            EdgeDirection::Undirected,
        )
        .unwrap();
        assert!(!undirected.is_directed());
    }

    #[test]
    fn dense_requests_are_refused_before_anything_is_allocated() {
        // A complete graph on a million nodes has 5 * 10^11 edges: refused
        // with an error, not attempted.
        let huge = spec(GraphFamily::Complete, 1_000_000);
        assert!(matches!(
            generate_graph(&huge, PortAssignment::Canonical, 0),
            Err(GraphGenerationError::OverBudget {
                resource: "edges",
                ..
            })
        ));
        assert!(matches!(
            generate_directed_graph(&huge, PortAssignment::Canonical, 0),
            Err(GraphGenerationError::OverBudget { .. })
        ));
        assert!(matches!(
            generate_graph(
                &spec(GraphFamily::Path, MAX_NODES + 1),
                PortAssignment::Canonical,
                0
            ),
            Err(GraphGenerationError::OverBudget {
                resource: "nodes",
                ..
            })
        ));
        // Parameters cannot dodge the guard either.
        for family in [
            GraphFamily::Bipartite { left: Some(50_000) },
            GraphFamily::RandomConnected {
                extra_edges: usize::MAX,
            },
            GraphFamily::RandomBoundedDegree {
                max_degree: usize::MAX,
            },
        ] {
            assert!(
                matches!(
                    generate_graph(&spec(family.clone(), 100_000), PortAssignment::Random, 1),
                    Err(GraphGenerationError::OverBudget { .. })
                ),
                "{family:?}"
            );
        }
        // Sparse graphs of the same size are fine, and the bound is tight for
        // the dense ones just under the limit.
        assert!(spec(GraphFamily::Path, 50_000).check_budget().is_ok());
        assert!(spec(GraphFamily::Complete, 4_000).check_budget().is_ok());
        assert!(spec(GraphFamily::Complete, 4_700).check_budget().is_err());
        assert_eq!(GraphFamily::Complete.edge_bound(10), 45);
        assert_eq!(GraphFamily::Bipartite { left: None }.edge_bound(10), 25);
        assert_eq!(GraphFamily::Hypercube.edge_bound(8), 12);
        assert_eq!(GraphFamily::Hypercube.edge_bound(7), 0);
    }

    #[test]
    fn reciprocal_ports_stay_exact_under_every_assignment() {
        for assignment in [
            PortAssignment::Canonical,
            PortAssignment::Random,
            PortAssignment::Adversarial,
        ] {
            for family in [
                GraphFamily::Complete,
                GraphFamily::Grid { columns: 4 },
                GraphFamily::RandomConnected { extra_edges: 20 },
                GraphFamily::Star,
            ] {
                for direction in [EdgeDirection::Undirected, EdgeDirection::Directed] {
                    let graph = generate_graph_with_direction(
                        &spec(family.clone(), 24),
                        assignment,
                        7,
                        direction,
                    )
                    .unwrap();
                    graph.validate().unwrap();
                }
            }
        }
        // A dense graph that the old per-edge linear search made quadratic in
        // the degree builds at once.
        let graph = generate_graph(
            &spec(GraphFamily::Complete, 1_500),
            PortAssignment::Random,
            3,
        )
        .unwrap();
        assert_eq!(graph.edge_count(), 1_500 * 1_499 / 2);
    }
}
