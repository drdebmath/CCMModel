//! Measurement of the parent pointers `GeneralDisp` leaves behind when k = n,
//! before the general-start MIS election is built on them.
//!
//! On every run: the agents end on distinct nodes; the final parent pointers
//! (settlers and waiting leaders alike) form a forest; each tree is connected.
//! Also measured, with ℓ the number of distinct start nodes: the number of
//! trees T, the diameter of the tree-adjacency graph, the eccentricity there
//! of the tree with the smallest root ID, and the tree depth.
//!
//! An election phase takes the smallest label at least one step in the
//! tree-adjacency graph, so ℓ phases are guaranteed to be enough when that
//! eccentricity is at most ℓ. A model of the phases (maximum-finding by ID
//! bits, rightmost first, immediate adoption, then the whole tree takes its
//! smallest label) also counts the phases each run really needs.
//!
//! `GeneralDisp`'s raw `memory.parent` of the last mover can be stale: a run
//! ends as soon as the configuration is legitimate, which can be right after
//! slot 11, before the leader that just moved records `parent` in slot 12. That
//! waiting leader still holds the pointer of the node it left. The pointers
//! measured here are completed with `GeneralAgent::unrecorded_pin`, the port
//! slot 12 would have written.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ccm_algorithms::general_disp::{simulate, GeneralResult, GeneralRole};
use ccm_core::{ComplexityMetrics, NodeId, PortAssignment, PortGraph, PortId, Termination};
use ccm_experiments::{generate_graph, place_agents, GraphFamily, GraphSpec, PlacementSpec};
use ccm_trace::NoTrace;

/// The families of `tests/mis.rs`.
fn families() -> Vec<GraphFamily> {
    vec![
        GraphFamily::Path,
        GraphFamily::Cycle,
        GraphFamily::Star,
        GraphFamily::Complete,
        GraphFamily::Tree { branching: 2 },
        GraphFamily::Tree { branching: 3 },
        GraphFamily::Grid { columns: 3 },
        GraphFamily::Grid { columns: 5 },
        GraphFamily::RandomConnected { extra_edges: 3 },
        GraphFamily::RandomConnected { extra_edges: 12 },
        GraphFamily::RandomBoundedDegree { max_degree: 3 },
        GraphFamily::RandomBoundedDegree { max_degree: 4 },
        GraphFamily::RandomTree,
        GraphFamily::Hypercube,
        GraphFamily::Bipartite { left: None },
        GraphFamily::Bipartite { left: Some(2) },
        GraphFamily::BalancedTree { branching: 2 },
        GraphFamily::BalancedTree { branching: 3 },
    ]
}

fn node_at(index: usize) -> NodeId {
    NodeId(u32::try_from(index).unwrap())
}

/// Agents = nodes. Each entry is a name and the placement.
fn placements(n: usize, seed: u64) -> Vec<(String, PlacementSpec)> {
    let mut list = vec![(
        "single".to_string(),
        PlacementSpec::SingleNode {
            node: node_at(usize::try_from(seed).unwrap() % n),
        },
    )];
    let counts: BTreeSet<usize> = [2, 3, 4, 6, n / 4, n / 2, n - 1, n]
        .into_iter()
        .filter(|&d| d >= 2 && d <= n)
        .collect();
    for distinct in counts {
        list.push((
            format!("uniform:{distinct}"),
            PlacementSpec::UniformRandom {
                distinct_nodes: distinct,
            },
        ));
    }
    let spread =
        |count: usize| -> Vec<NodeId> { (0..count).map(|i| node_at(i * n / count)).collect() };
    for count in [2, 3, 5, 8] {
        if count <= n {
            list.push((
                format!("clustered:spread{count}"),
                PlacementSpec::Clustered {
                    centers: spread(count),
                },
            ));
        }
    }
    list.push((
        "clustered:ends".to_string(),
        PlacementSpec::Clustered {
            centers: vec![node_at(0), node_at(n - 1)],
        },
    ));
    // Explicit: equal blocks, interleaved IDs, and one big group with singles.
    for count in [2, 3, 5] {
        if count > n {
            continue;
        }
        let centres = spread(count);
        list.push((
            format!("explicit:blocks{count}"),
            PlacementSpec::Explicit {
                nodes: (0..n).map(|a| centres[a * count / n]).collect(),
            },
        ));
        list.push((
            format!("explicit:blocks-reversed{count}"),
            PlacementSpec::Explicit {
                nodes: (0..n).map(|a| centres[count - 1 - a * count / n]).collect(),
            },
        ));
        list.push((
            format!("explicit:interleaved{count}"),
            PlacementSpec::Explicit {
                nodes: (0..n).map(|a| centres[a % count]).collect(),
            },
        ));
    }
    for singles in [1, 3, n / 3] {
        if singles == 0 || singles >= n {
            continue;
        }
        // Low IDs stand alone on the far nodes; the rest share node 0.
        list.push((
            format!("explicit:low-singles{singles}"),
            PlacementSpec::Explicit {
                nodes: (0..n)
                    .map(|a| node_at(if a < singles { n - 1 - a } else { 0 }))
                    .collect(),
            },
        ));
        list.push((
            format!("explicit:high-singles{singles}"),
            PlacementSpec::Explicit {
                nodes: (0..n)
                    .map(|a| node_at(if a >= n - singles { a } else { 0 }))
                    .collect(),
            },
        ));
    }
    list
}

struct Forest {
    trees: usize,
    diameter: usize,
    /// Eccentricity of the tree with the smallest root ID.
    eccentricity: usize,
    depth: usize,
    waiting: usize,
    waiting_with_parent: usize,
    /// Election phases until every label is the smallest root ID, by the model.
    phases: usize,
}

fn disperse(g: &PortGraph, starts: &[NodeId], limit: u64) -> Result<GeneralResult, String> {
    simulate(g, starts, limit, ComplexityMetrics::default(), NoTrace)
        .map(|(result, _, _)| result)
        .map_err(|error| format!("1: {error:?}"))
}

/// The number of election phases until every agent holds the label of r*.
/// Agent `i` has ID `i + 1`, and `root[i]` is the root of its tree.
fn phases_needed(g: &PortGraph, agent_on: &[usize], node_of: &[NodeId], root: &[usize]) -> usize {
    let count = root.len();
    let bits = usize::BITS - count.leading_zeros();
    let smallest = *root.iter().min().unwrap();
    let degree: Vec<u16> = node_of.iter().map(|&v| g.degree(v).unwrap()).collect();
    let max_degree = degree.iter().copied().max().unwrap();
    let mut label: Vec<usize> = root.to_vec();
    let mut phases = 0;
    while label.iter().any(|&l| l != smallest) {
        for bit in 0..bits {
            let visits = |a: usize| ((a + 1) >> bit) & 1 == 1;
            for port in 0..max_degree {
                // Everything read in one round, then written.
                let before = label.clone();
                for a in (0..count).filter(|&a| visits(a) && port < degree[a]) {
                    let edge = g.traverse(node_of[a], PortId(port)).unwrap();
                    let host = agent_on[edge.neighbor.index()];
                    if !visits(host) || port >= degree[host] {
                        label[a] = label[a].min(before[host]);
                        label[host] = label[host].min(before[a]);
                    }
                }
            }
        }
        let mut tree = vec![usize::MAX; count];
        for a in 0..count {
            tree[root[a]] = tree[root[a]].min(label[a]);
        }
        for a in 0..count {
            label[a] = tree[root[a]];
        }
        phases += 1;
        assert!(phases <= count, "labels stopped spreading");
    }
    phases
}

/// Properties 1 to 3 from the final result and the graph's own ports.
#[allow(clippy::too_many_lines)]
fn forest_of(g: &PortGraph, result: &GeneralResult) -> Result<Forest, String> {
    let n = g.node_count();
    if result.termination != Termination::Completed {
        return Err(format!("1: terminated with {:?}", result.termination));
    }

    // 1. Dispersion.
    let mut agent_on: Vec<Option<usize>> = vec![None; n];
    let (mut waiting, mut waiting_with_parent) = (0, 0);
    for (index, agent) in result.agents.iter().enumerate() {
        match agent.role {
            GeneralRole::Settler if agent.home == Some(agent.node) => {}
            GeneralRole::WaitingLeader => {
                waiting += 1;
                waiting_with_parent += usize::from(agent.memory.parent.is_some());
            }
            role => return Err(format!("1: agent {index} ends as {role:?}")),
        }
        if let Some(other) = agent_on[agent.node.index()].replace(index) {
            return Err(format!(
                "1: agents {other} and {index} share node {}",
                agent.node.0
            ));
        }
    }

    // 2. Forest: map each parent port to the parent agent, then walk up.
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(result.agents.len());
    for (index, agent) in result.agents.iter().enumerate() {
        parent.push(match agent.unrecorded_pin.or(agent.memory.parent) {
            None => None,
            Some(port) => {
                let edge = g
                    .traverse(agent.node, port)
                    .ok_or_else(|| format!("2: agent {index} has bad parent port {}", port.0))?;
                Some(
                    agent_on[edge.neighbor.index()]
                        .ok_or_else(|| format!("2: agent {index} points at an empty node"))?,
                )
            }
        });
    }
    let mut root = vec![0; parent.len()];
    let mut depth = 0;
    for (start, root_of_start) in root.iter_mut().enumerate() {
        let (mut at, mut steps) = (start, 0);
        while let Some(up) = parent[at] {
            at = up;
            steps += 1;
            if steps >= parent.len() {
                let chain: Vec<String> = std::iter::successors(Some(start), |&a| parent[a])
                    .take(12)
                    .map(|a| format!("{a}@{}", result.agents[a].node.0))
                    .collect();
                return Err(format!("2: parent cycle, chain (agent@node) {chain:?}"));
            }
        }
        *root_of_start = at;
        depth = depth.max(steps);
    }

    // 3. Each tree is connected in the graph.
    let roots: BTreeSet<usize> = root.iter().copied().collect();
    let tree_of_root: BTreeMap<usize, usize> =
        roots.iter().enumerate().map(|(t, &r)| (r, t)).collect();
    let trees = roots.len();
    let mut tree_at = vec![0; n];
    for (index, agent) in result.agents.iter().enumerate() {
        tree_at[agent.node.index()] = tree_of_root[&root[index]];
    }
    let mut seen = vec![false; n];
    let mut components = vec![0; trees];
    for first in 0..n {
        if seen[first] {
            continue;
        }
        let tree = tree_at[first];
        components[tree] += 1;
        seen[first] = true;
        let mut queue = vec![first];
        while let Some(v) = queue.pop() {
            for (_, edge) in g.ports(node_at(v)) {
                let w = edge.neighbor.index();
                if !seen[w] && tree_at[w] == tree {
                    seen[w] = true;
                    queue.push(w);
                }
            }
        }
    }
    if let Some(tree) = components.iter().position(|&c| c != 1) {
        return Err(format!(
            "3: tree {tree} has {} components",
            components[tree]
        ));
    }

    // 4. Tree adjacency. Trees are numbered by root ID, so tree 0 is r*'s.
    let mut adjacent = vec![BTreeSet::new(); trees];
    for v in 0..n {
        for (_, edge) in g.ports(node_at(v)) {
            let (a, b) = (tree_at[v], tree_at[edge.neighbor.index()]);
            if a != b {
                adjacent[a].insert(b);
                adjacent[b].insert(a);
            }
        }
    }
    let eccentricity_from = |source: usize| {
        let mut distance = vec![usize::MAX; trees];
        distance[source] = 0;
        let mut queue = VecDeque::from([source]);
        let mut far = 0;
        while let Some(a) = queue.pop_front() {
            far = distance[a];
            for &b in &adjacent[a] {
                if distance[b] == usize::MAX {
                    distance[b] = distance[a] + 1;
                    queue.push_back(b);
                }
            }
        }
        assert!(
            distance.iter().all(|&d| d != usize::MAX),
            "the graph is connected"
        );
        far
    };
    let node_of: Vec<NodeId> = result.agents.iter().map(|a| a.node).collect();
    let agent_on: Vec<usize> = agent_on.into_iter().map(Option::unwrap).collect();
    Ok(Forest {
        phases: phases_needed(g, &agent_on, &node_of, &root),
        trees,
        diameter: (0..trees).map(eccentricity_from).max().unwrap_or(0),
        eccentricity: eccentricity_from(0),
        depth,
        waiting,
        waiting_with_parent,
    })
}

/// The largest value of one measure and the first run that reached it.
struct Worst<T> {
    value: Option<T>,
    case: String,
}

impl<T: PartialOrd + Copy + std::fmt::Debug> Worst<T> {
    fn new() -> Self {
        Self {
            value: None,
            case: String::new(),
        }
    }

    fn take(&mut self, value: T, case: &str) {
        if self.value.map_or(true, |old| value > old) {
            self.value = Some(value);
            case.clone_into(&mut self.case);
        }
    }

    fn print(&self, name: &str) {
        println!("  max {name} = {:?} at {}", self.value, self.case);
    }
}

#[derive(Default)]
struct Histogram(BTreeMap<i64, usize>);

impl Histogram {
    fn add(&mut self, value: i64) {
        *self.0.entry(value).or_default() += 1;
    }
}

fn signed(a: usize, b: usize) -> i64 {
    i64::try_from(a).unwrap() - i64::try_from(b).unwrap()
}

#[allow(clippy::cast_precision_loss)]
fn ratio(a: usize, b: usize) -> f64 {
    a as f64 / b as f64
}

struct Stats {
    runs: usize,
    failures: Vec<String>,
    failed_runs: [usize; 3],
    trees_over_l: Vec<f64>,
    more_trees_than_l: usize,
    diameter_excess: Histogram,
    eccentricity_excess: Histogram,
    diameter_over: usize,
    eccentricity_over: usize,
    not_enough: Vec<String>,
    not_enough_count: usize,
    waiting: usize,
    waiting_with_parent: usize,
    worst_trees: Worst<f64>,
    worst_tree_count: Worst<usize>,
    worst_diameter: Worst<i64>,
    worst_eccentricity: Worst<i64>,
    worst_eccentricity_ratio: Worst<f64>,
    worst_depth: Worst<f64>,
    worst_phases: Worst<i64>,
    phases_over_l: usize,
}

impl Stats {
    fn new() -> Self {
        Self {
            runs: 0,
            failures: Vec::new(),
            failed_runs: [0; 3],
            trees_over_l: Vec::new(),
            more_trees_than_l: 0,
            diameter_excess: Histogram::default(),
            eccentricity_excess: Histogram::default(),
            diameter_over: 0,
            eccentricity_over: 0,
            not_enough: Vec::new(),
            not_enough_count: 0,
            waiting: 0,
            waiting_with_parent: 0,
            worst_trees: Worst::new(),
            worst_tree_count: Worst::new(),
            worst_diameter: Worst::new(),
            worst_eccentricity: Worst::new(),
            worst_eccentricity_ratio: Worst::new(),
            worst_depth: Worst::new(),
            worst_phases: Worst::new(),
            phases_over_l: 0,
        }
    }

    fn run(
        &mut self,
        g: &PortGraph,
        starts: &[NodeId],
        forest: Result<Forest, String>,
        case: &str,
    ) {
        self.runs += 1;
        let l = starts.iter().collect::<BTreeSet<_>>().len();
        let n = g.node_count();
        let forest = match forest {
            Ok(forest) => forest,
            Err(error) => {
                let property = usize::from(error.as_bytes()[0] - b'1');
                self.failed_runs[property] += 1;
                if self.failures.len() < 20 {
                    let ids: Vec<u32> = starts.iter().map(|s| s.0).collect();
                    self.failures
                        .push(format!("{case}, l={l}, starts {ids:?}: {error}"));
                }
                return;
            }
        };
        let case = format!(
            "{case}, l={l}, T={}, D_T={}, ecc={}, depth={}, phases={}",
            forest.trees, forest.diameter, forest.eccentricity, forest.depth, forest.phases
        );
        self.phases_over_l += usize::from(forest.phases > l);
        self.worst_phases.take(signed(forest.phases, l), &case);
        self.trees_over_l.push(ratio(forest.trees, l));
        self.more_trees_than_l += usize::from(forest.trees > l);
        self.worst_trees.take(ratio(forest.trees, l), &case);
        self.worst_tree_count.take(forest.trees, &case);
        let diameter = signed(forest.diameter, l - 1);
        let eccentricity = signed(forest.eccentricity, l - 1);
        self.diameter_excess.add(diameter);
        self.eccentricity_excess.add(eccentricity);
        self.diameter_over += usize::from(diameter > 0);
        self.eccentricity_over += usize::from(eccentricity > 0);
        self.worst_diameter.take(diameter, &case);
        self.worst_eccentricity.take(eccentricity, &case);
        self.worst_eccentricity_ratio
            .take(ratio(forest.eccentricity, l), &case);
        if forest.eccentricity > l {
            self.not_enough_count += 1;
            if self.not_enough.len() < 10 {
                let ids: Vec<u32> = starts.iter().map(|s| s.0).collect();
                self.not_enough.push(format!("{case}, starts {ids:?}"));
            }
        }
        if n > 1 {
            self.worst_depth.take(ratio(forest.depth, n - 1), &case);
        }
        self.waiting += forest.waiting;
        self.waiting_with_parent += forest.waiting_with_parent;
    }

    fn print(&mut self) {
        self.trees_over_l.sort_by(f64::total_cmp);
        let at = |percent: usize| {
            self.trees_over_l
                .get((self.trees_over_l.len().saturating_sub(1)) * percent / 100)
                .copied()
        };
        println!("runs: {}", self.runs);
        println!("failed runs for properties 1, 2, 3: {:?}", self.failed_runs);
        for failure in &self.failures {
            println!("  FAIL {failure}");
        }
        println!(
            "T/l percentiles 50/90/99/100: {:?} {:?} {:?} {:?}; runs with T > l: {}",
            at(50),
            at(90),
            at(99),
            at(100),
            self.more_trees_than_l
        );
        println!("D_T - (l-1) histogram: {:?}", self.diameter_excess.0);
        println!("ecc - (l-1) histogram: {:?}", self.eccentricity_excess.0);
        println!(
            "runs with D_T > l-1: {}; with ecc > l-1: {}; with ecc > l (l phases NOT enough): {}",
            self.diameter_over, self.eccentricity_over, self.not_enough_count
        );
        for case in &self.not_enough {
            println!("  NOT ENOUGH {case}");
        }
        println!(
            "waiting leaders: {}, of which with a parent: {}",
            self.waiting, self.waiting_with_parent
        );
        self.worst_trees.print("T/l");
        self.worst_tree_count.print("T");
        self.worst_diameter.print("D_T - (l-1)");
        self.worst_eccentricity.print("ecc - (l-1)");
        self.worst_eccentricity_ratio.print("ecc/l");
        self.worst_depth.print("depth/(n-1)");
        self.worst_phases.print("modelled phases - l");
        println!(
            "runs the model says need more than l phases: {}",
            self.phases_over_l
        );
    }
}

/// The whole corpus. Debug builds use fewer seeds and stop at 32 nodes; the
/// full corpus is `cargo test --release`.
fn measure() -> Stats {
    let assignments = [
        PortAssignment::Canonical,
        PortAssignment::Random,
        PortAssignment::Adversarial,
    ];
    let sizes = [
        4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 16, 21, 31, 32, 40, 64, 85, 120,
    ];
    let mut tally = Stats::new();
    for family in families() {
        for &n in &sizes {
            if cfg!(debug_assertions) && n > 32 {
                continue;
            }
            let mut seeds: u64 = match n {
                0..=16 => 20,
                17..=40 => 8,
                _ => 3,
            };
            if cfg!(debug_assertions) {
                seeds = seeds.div_ceil(8);
            }
            for assignment in assignments {
                for seed in 1..=seeds {
                    // Sizes a family refuses are skipped.
                    let Ok(g) =
                        generate_graph(&GraphSpec::new(family.clone(), n), assignment, seed)
                    else {
                        break;
                    };
                    for (name, placement) in placements(n, seed) {
                        let starts = place_agents(n, n, &placement, seed).unwrap();
                        let case =
                            format!("{} n={n} {assignment:?} seed {seed} {name}", family.label());
                        let forest =
                            disperse(&g, &starts, 10_000_000).and_then(|r| forest_of(&g, &r));
                        tally.run(&g, &starts, forest, &case);
                    }
                }
            }
        }
    }
    tally.print();
    tally
}

#[test]
fn the_completed_parent_pointers_form_a_forest_of_connected_trees() {
    let stats = measure();
    assert!(stats.runs > 10_000, "only {} runs", stats.runs);
    assert_eq!(
        stats.failed_runs, [0; 3],
        "of {} runs, first failures: {:#?}",
        stats.runs, stats.failures
    );
    // l phases are enough: no tree is more than l trees from the one with the
    // smallest root, and no two trees are more than l apart.
    assert_eq!(
        stats.not_enough_count, 0,
        "first cases: {:#?}",
        stats.not_enough
    );
    assert_eq!(stats.phases_over_l, 0);
    assert!(
        stats.worst_diameter.value <= Some(1),
        "D_T exceeds l at {}",
        stats.worst_diameter.case
    );
}
