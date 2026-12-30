//! The flowcharts, as data. Both `docs.html` and `docs/algorithm-flowcharts.md`
//! are generated from this file, so the two can no longer disagree.
//!
//! Nodes carry grid coordinates rather than being laid out automatically. A
//! solver would have to be told where to put things anyway to read well at this
//! size, and placing them by hand keeps the diagrams stable: adding a node does
//! not shuffle the rest.
//!
//! Every chart is the control flow as implemented, checked against the code it
//! names: where the implementation departs from a paper, the chart shows what
//! the code does and the notes say why. Text fields accept a little inline
//! Markdown: `code`, **bold** and [links](url).

/// What a box means, which decides its shape: an oval for a start or a finish,
/// a rectangle for a step, a diamond for a question, and a dashed box for a
/// helper called from the step beside it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shape {
    /// Where the chart starts.
    Entry,
    /// A step. Usually a function.
    Step,
    /// A question; the arrows leaving it are its answers.
    Decision,
    /// How a run ends.
    Terminal,
    /// A helper called from the step beside it.
    Aside,
}

pub struct Node {
    pub id: &'static str,
    /// What the step does, in plain words.
    pub title: &'static str,
    /// The function or expression behind it, shown under the title.
    pub sub: &'static str,
    pub col: f64,
    pub row: f64,
    pub shape: Shape,
    /// Function whose source the page shows for this box. The name must exist
    /// in the chart's source file; `name@2` picks the second definition of that
    /// name (a method sharing its name with a free function, say).
    pub func: Option<&'static str>,
    /// What happens here, for the detail panel.
    pub desc: &'static str,
}

/// How an edge gets from one box to another.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    /// Straight down, straight across, or across and then down (or up) into
    /// the target: whichever the positions call for.
    Auto,
    /// Down out of the source, across, and into the top of the target.
    Elbow,
    /// Out of the source's side, along a lane just beside the two boxes, and
    /// into the target's side. Negative goes left; the size separates lanes.
    Around(i32),
    /// As `Around`, but along a lane outside the whole chart, so the loop-back
    /// crosses nothing.
    Outer(i32),
}

pub struct Edge {
    pub from: &'static str,
    pub to: &'static str,
    pub label: Option<&'static str>,
    pub route: Route,
    /// Drawn dashed: a call rather than a step in the flow.
    pub aside: bool,
}

/// Background bands that group the steps of a chart into phases.
pub enum Lanes {
    /// Horizontal bands: (label, first row, last row).
    Rows(&'static [(&'static str, f64, f64)]),
    /// Vertical bands: (label, first column, last column).
    Cols(&'static [(&'static str, f64, f64)]),
}

pub struct Chart {
    pub id: &'static str,
    pub title: &'static str,
    /// One line for the chart list.
    pub short: &'static str,
    pub crate_name: &'static str,
    pub source: &'static str,
    /// Introduction, one paragraph per entry; an entry starting with "- " is a
    /// list item.
    pub intro: &'static [&'static str],
    /// Points worth knowing that the boxes do not show.
    pub notes: &'static [&'static str],
    pub lanes: Lanes,
    pub nodes: &'static [Node],
    pub edges: &'static [Edge],
}

const fn node(
    id: &'static str,
    title: &'static str,
    sub: &'static str,
    (col, row): (f64, f64),
    shape: Shape,
    func: Option<&'static str>,
    desc: &'static str,
) -> Node {
    Node {
        id,
        title,
        sub,
        col,
        row,
        shape,
        func,
        desc,
    }
}

const fn e(
    from: &'static str,
    to: &'static str,
    label: Option<&'static str>,
    route: Route,
) -> Edge {
    Edge {
        from,
        to,
        label,
        route,
        aside: false,
    }
}

const fn aside(from: &'static str, to: &'static str, label: Option<&'static str>) -> Edge {
    Edge {
        from,
        to,
        label,
        route: Route::Auto,
        aside: true,
    }
}

use Route::{Around, Auto, Elbow, Outer};
use Shape::{Aside, Decision, Entry, Step, Terminal};

pub static CHARTS: &[Chart] = &[
    // ------------------------------------------------------------------ Drop
    Chart {
        id: "drop",
        title: "Drop and Freeze (legacy baseline)",
        short: "A DFS whose tree is held by the settled agents",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/drop_and_freeze.rs",
        intro: &[
            "Three phases per round, over the agents standing on each node. Unsettled agents \
             fan out one per port to look at a neighbour, come back carrying one bit — does it \
             have a settled agent — and then one of them settles where nobody has while the rest \
             move on together through a port a probe reported empty. When every port has been \
             tried the group backtracks through the settled agent's parent port, so the walk is a \
             DFS whose tree is held by the settled agents.",
            "It is meant for agents that all start on **one node**: from there, with no more \
             agents than nodes, it always finishes. The code also accepts agents on several start \
             nodes (as the Python reference did), but then a group can get stuck for good — see \
             the notes.",
            "`canonicalize_ports` is a compatibility decision rather than an algorithmic one: \
             the Python reference replaced any supplied local port labels with canonical \
             sorted-neighbour ones, so this port does too. It means Drop-and-Freeze ignores the \
             port assignment the experiment asked for.",
        ],
        notes: &[
            "**Several start nodes can stall the run.** \"Empty\" is read during the probe, and \
             a start node's agent only settles later in the same round. So a group can move \
             into another group's start node just as it becomes owned. Nobody settles there for \
             this group, so it has no parent port to go back by: once that node's ports are used \
             up, the group stays for good, and the run ends at the round limit with empty nodes \
             left. Example: tree 0–1, 0–2, 1–3 with agents starting on 0, 0, 0 and 2 — two \
             agents settle, two are stuck on node 2. The Python reference behaves the same way.",
            "No empty port does not always mean backtrack: the group stays and probes again \
             next round whenever ports remain after the cursor that this round's probers \
             (counting an agent that just settled) did not cover.",
            "\"Empty\" is read during the probe. In the same round a group standing on that \
             neighbour may settle one of its agents there, so a group can move into a node that \
             has just become owned.",
            "`validate_state` runs before the first round and after each of the three phases; \
             the chart shows it once. A bad input, a failed traversal or a broken invariant \
             returns an error instead of a result.",
            "Round limit: the rounds run as `1..=round_limit`. A run that settles in exactly the \
             last round still ends Completed.",
        ],
        lanes: Lanes::Rows(&[
            ("Set up", 0.0, 1.0),
            ("Stop?", 2.0, 3.0),
            ("Probe", 4.0, 5.0),
            ("Settle and move (at each node)", 6.0, 9.0),
            ("Check", 10.0, 10.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run Drop and Freeze",
                "simulate_with()",
                (0.0, 0.0),
                Entry,
                Some("simulate_with"),
                "Checks the input (every start node is in the graph, the agent count fits a \
                 u32), relabels the ports, puts every agent unsettled on its start node, then runs \
                 rounds until every agent is settled or the round limit is used up. It does not \
                 check that there are no more agents than nodes; with more, the run can only end \
                 at the round limit.",
            ),
            node(
                "canon",
                "Relabel the ports",
                "canonicalize_ports()",
                (0.0, 1.0),
                Step,
                Some("canonicalize_ports"),
                "Rebuilds the graph with canonical port numbers — each node's neighbours in \
                 sorted order — as the Python reference's `_init_ports` did. So sweeping \
                 `--ports` changes nothing for this algorithm.",
            ),
            node(
                "settled",
                "Every agent settled?",
                "all_settled()",
                (0.0, 2.0),
                Decision,
                Some("all_settled"),
                "Asked before the first round and after every round.",
            ),
            node(
                "done",
                "Completed",
                "Termination::Completed",
                (-1.2, 2.0),
                Terminal,
                None,
                "Every agent is settled, one per node.",
            ),
            node(
                "limit",
                "Rounds left?",
                "round <= round_limit",
                (0.0, 3.0),
                Decision,
                Some("simulate_with"),
                "The rounds run as `for round in 1..=round_limit`. With the limit used up and \
                 agents still unsettled, the run stops and returns its partial state.",
            ),
            node(
                "capped",
                "Round limit reached",
                "Termination::RoundLimitReached",
                (-1.2, 3.0),
                Terminal,
                None,
                "The run stopped at the round limit before every agent settled; the result \
                 holds the state at that moment.",
            ),
            node(
                "pout",
                "Probe out",
                "probe_out()",
                (0.0, 4.0),
                Step,
                Some("probe_out"),
                "At every node with unsettled agents, the agents (lowest ID first) are paired \
                 with the ports from the settled agent's cursor on (from the first port if \
                 nobody has settled here) and each walks to its neighbour. Only as many probe as there \
                 are ports left; the rest wait. A lone agent on a node nobody owns does not \
                 probe: it will settle there.",
            ),
            node(
                "ports",
                "Fixed port order",
                "ordered_ports()",
                (1.25, 4.0),
                Aside,
                Some("ordered_ports"),
                "Sorts a node's ports by a fixed key: first the ports other than 0 whose far end \
                 is port 0, then port 0, then the rest. The cursor is an index into this list, \
                 in both `probe_out` and `move_out`.",
            ),
            node(
                "pback",
                "Probe back",
                "probe_back()",
                (0.0, 5.0),
                Step,
                Some("probe_back"),
                "Each prober notes one bit — does the neighbour have a settled agent? — and \
                 walks back to the node it came from.",
            ),
            node(
                "settle",
                "Settle one where nobody has",
                "move_out()",
                (0.0, 6.0),
                Step,
                Some("move_out"),
                "At each node that has movers but no settled agent, the lowest-ID mover settles. \
                 Its parent port is the port its group last came in by, which is the way the \
                 group will later backtrack; on a start node there is none.",
            ),
            node(
                "movers",
                "Anyone left to move?",
                "!movers.is_empty()",
                (0.0, 7.0),
                Decision,
                Some("move_out"),
                "If the only agent here has just settled, this node is done for the round.",
            ),
            node(
                "found",
                "Empty port after the cursor?",
                "chosen.is_some()",
                (0.0, 8.0),
                Decision,
                Some("move_out"),
                "From this round's probe reports, the first port reported empty, in fixed port \
                 order, at or after the settled agent's cursor.",
            ),
            node(
                "move",
                "Move the rest through it",
                "move_out()",
                (0.0, 9.0),
                Step,
                Some("move_out"),
                "The remaining unsettled agents move together through that port, and the cursor \
                 moves past it.",
            ),
            node(
                "count",
                "Count the ports probed",
                "scouts_for_count()",
                (1.25, 7.0),
                Aside,
                Some("scouts_for_count"),
                "How many distinct ports this node's agents probed this round, including the \
                 agent that has just settled. It is how far the cursor moves; it is not the size \
                 of the group.",
            ),
            node(
                "more",
                "Untried ports left?",
                "next_port_to_try < ports",
                (1.25, 8.0),
                Decision,
                Some("move_out"),
                "No empty port was reported, so the cursor moves on by the number of ports just \
                 probed. If ports remain beyond it, there is still somewhere to look.",
            ),
            node(
                "wait",
                "Stay, probe more next round",
                "",
                (1.25, 9.0),
                Step,
                Some("move_out"),
                "The group does not move this round; in the next one its agents probe the ports \
                 beyond the cursor.",
            ),
            node(
                "parent",
                "Parent port?",
                "parent_port.is_some()",
                (2.5, 8.0),
                Decision,
                Some("move_out"),
                "Every port has been tried. A node where an agent settled after its group \
                 arrived has a parent port; a start node does not.",
            ),
            node(
                "back",
                "Backtrack by the parent port",
                "move_out()",
                (2.5, 9.0),
                Step,
                Some("move_out"),
                "The group leaves through the settled agent's parent port, the port its group \
                 came in by.",
            ),
            node(
                "stuck",
                "Stuck here for good",
                "",
                (3.75, 9.0),
                Step,
                Some("move_out"),
                "No port left to try and no parent to return to: the group stays, and since the \
                 cursor is at the end it never probes again. With one start node and no more \
                 agents than nodes this is never reached. It is reached when there are more agents \
                 than nodes, or with several start nodes (see the notes).",
            ),
            node(
                "valid",
                "Check invariants",
                "validate_state()",
                (0.0, 10.0),
                Step,
                Some("validate_state"),
                "Runs before the first round and after each of the three phases — it is shown \
                 once here. A broken invariant stops the run with an error.",
            ),
        ],
        edges: &[
            e("start", "canon", None, Auto),
            e("canon", "settled", None, Auto),
            e("settled", "done", Some("yes"), Auto),
            e("settled", "limit", Some("no"), Auto),
            e("limit", "capped", Some("no"), Auto),
            e("limit", "pout", Some("yes"), Auto),
            e("pout", "pback", None, Auto),
            e("pback", "settle", None, Auto),
            e("settle", "movers", None, Auto),
            e("movers", "found", Some("yes"), Auto),
            e("movers", "valid", Some("no"), Around(-1)),
            e("found", "move", Some("yes"), Auto),
            e("found", "more", Some("no"), Auto),
            e("more", "wait", Some("yes"), Auto),
            e("more", "parent", Some("no"), Auto),
            e("parent", "back", Some("yes"), Auto),
            e("parent", "stuck", Some("no"), Auto),
            e("move", "valid", None, Auto),
            e("wait", "valid", None, Elbow),
            e("back", "valid", None, Elbow),
            e("stuck", "valid", None, Elbow),
            e("valid", "settled", Some("next round"), Outer(1)),
            aside("pout", "ports", Some("port order")),
            aside("more", "count", Some("ports probed")),
        ],
    },
    // ------------------------------------------------------------------ Help
    Chart {
        id: "help",
        title: "Help by Scouts (legacy baseline)",
        short: "A DFS where settled agents help probe",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/help_by_scouts.rs",
        intro: &[
            "Also a DFS, but settled agents help. A settled agent whose node can spare it \
             vacates and travels with the group as a scout, so more agents share the probing \
             of a node's ports. When nobody is left unsettled, the scouts walk the tree depth \
             first and each drops back onto its own node when the group reaches it, so the run \
             ends with one settled agent on each occupied node.",
            "Like the Python reference it is rooted: placements on several start nodes are not \
             supported (a test records the reference's failure on them).",
        ],
        notes: &[
            "The order inside a step matters: `can_vacate` reads the node type that \
             `update_node_type` has just set from the probe reports.",
            "An owner that vacates joins this step's move and the next step's probe — not the \
             probe already done.",
            "Only when `can_vacate` says the owner stays can it have released the parent \
             node's owner — the root's included — into the group.",
            "A scout is not always out until the retrace: if the group comes back to its node \
             and it may no longer leave, it settles back in there.",
            "Every step spends logical rounds through `tick()`, and so does each move of the \
             retrace; the first one \
             past the limit ends the run as RoundLimitReached. Backtracking at the root is an \
             error (`MissingParent`).",
        ],
        lanes: Lanes::Cols(&[("Going home", -1.4, -1.4), ("Exploring", 0.0, 1.35)]),
        nodes: &[
            node(
                "start",
                "Run Help by Scouts",
                "run()",
                (0.0, 0.0),
                Entry,
                Some("run"),
                "Runs the main loop. If it returns normally, `validate_final` checks the result \
                 and the run is Completed; if any step went past the round limit, the run ends \
                 as RoundLimitReached with its partial state.",
            ),
            node(
                "trans",
                "Main loop",
                "run_transitions()",
                (0.0, 1.0),
                Step,
                Some("run_transitions"),
                "One DFS step at the head's node per pass, while any agent is unsettled. The \
                 head is the first active agent.",
            ),
            node(
                "capped",
                "Round limit reached",
                "Termination::RoundLimitReached",
                (1.35, 1.0),
                Terminal,
                None,
                "Every step — and each move of the retrace — spends logical rounds through \
                 `tick()`. The \
                 first one past the limit raises `RoundLimit`, which `run()` turns into this \
                 result with the state at that moment.",
            ),
            node(
                "left",
                "Any agent unsettled?",
                "unsettled.any()",
                (0.0, 2.0),
                Decision,
                Some("run_transitions"),
                "The loop condition. Once nobody is unsettled, the scouts go home.",
            ),
            node(
                "owned",
                "Head's node has an owner?",
                "physical_settler()",
                (0.0, 3.0),
                Decision,
                Some("physical_settler"),
                "A settled agent on the node, or its owner travelling as a scout, counts as the \
                 owner. Without one, an agent has to settle here first.",
            ),
            node(
                "settle",
                "Highest ID settles here",
                "settle()",
                (0.0, 4.0),
                Step,
                Some("run_transitions"),
                "The highest-ID unsettled agent on the node settles and makes it its home; its \
                 parent is the previous node's owner.",
            ),
            node(
                "more",
                "Anyone still unsettled?",
                "unsettled.any()",
                (0.0, 5.0),
                Decision,
                Some("run_transitions"),
                "If that settled the last unsettled agent, the step ends here — no probe, no \
                 move — and the scouts go home.",
            ),
            node(
                "probe",
                "Probe ports in parallel",
                "parallel_probe()",
                (0.0, 6.0),
                Step,
                Some("parallel_probe"),
                "The active agents — the unsettled ones plus the scouts — probe the node's ports \
                 except the parent port, one port per agent per batch; a batch costs two rounds. \
                 The best-ranked report gives the next port, if there is one.",
            ),
            node(
                "etype",
                "Classify the edge",
                "edge_type()",
                (1.35, 5.62),
                Aside,
                Some("edge_type"),
                "Where port 0 is: at both ends (one-one), only at the far end (other-one), only \
                 at this end (one-other), or at neither (other-other).",
            ),
            node(
                "rank",
                "Rank the reports",
                "candidate_rank()",
                (1.35, 6.38),
                Aside,
                Some("candidate_rank"),
                "Unvisited neighbours first, then partially visited ones reached on their port \
                 0; then by edge type and port. Anything else ranks 99 and is never chosen.",
            ),
            node(
                "update",
                "Update this node's type",
                "update_node_type()",
                (0.0, 7.0),
                Step,
                Some("update_node_type"),
                "From the reports: no unvisited neighbour makes it fully visited. Otherwise it is \
                 partially visited when its parent edge and every edge to an unvisited neighbour \
                 are other-other, and visited if not; the root, which has no parent edge, is \
                 then always visited.",
            ),
            node(
                "vacate",
                "Can the owner leave?",
                "can_vacate()",
                (0.0, 8.0),
                Decision,
                Some("can_vacate"),
                "Checked in this order. The root's owner: no. A visited owner, or a fully visited \
                 one nobody leans on: it steps over port 0 and back, and the answer is yes if an \
                 owner is there (that owner is marked as leaned on). A partially visited owner: \
                 yes. Otherwise no — but if this node hangs off its parent's port 0, the owner \
                 walks to the parent and releases the parent's owner (the root's too) into the \
                 group, unless someone already leans on it.",
            ),
            node(
                "pool",
                "Owner joins the scouts",
                "vacated = true",
                (1.35, 8.0),
                Step,
                Some("run_transitions"),
                "The owner travels with the group from this step's move on, and probes with it \
                 from the next step. It goes home in the retrace, or earlier if the group comes \
                 back to its node and it may no longer leave.",
            ),
            node(
                "found",
                "Did the probe find a port?",
                "next_port",
                (0.0, 9.0),
                Decision,
                Some("run_transitions"),
                "The answer `parallel_probe` gave before the node type was updated.",
            ),
            node(
                "fwd",
                "Move the group forward",
                "move_group()",
                (0.0, 10.0),
                Step,
                Some("run_transitions"),
                "All active agents, scouts included, move through the chosen port. A partially \
                 visited node entered on its port 0 is reconfigured: its parent becomes this \
                 node and it becomes visited.",
            ),
            node(
                "back",
                "Backtrack to the parent",
                "move_group(parent_port)",
                (1.35, 9.0),
                Step,
                Some("run_transitions"),
                "Nowhere new to go: the group returns through the owner's parent port. At the \
                 root there is none, which is an error.",
            ),
            node(
                "retrace",
                "Walk the tree, scouts go home",
                "retrace()",
                (-1.4, 5.0),
                Step,
                Some("retrace"),
                "A depth-first walk over the tree, starting where the scouts are. At every node \
                 it reaches, `settle_vacated_at` drops that node's owner if it is travelling; the \
                 walk stops when no scout is left.",
            ),
            node(
                "final",
                "Check: one agent per home",
                "validate_final()",
                (-1.4, 6.0),
                Step,
                Some("validate_final"),
                "Every agent must be settled on its own home, with no two agents on one node; \
                 otherwise the run returns an error.",
            ),
            node(
                "done",
                "Completed",
                "Termination::Completed",
                (-1.4, 7.0),
                Terminal,
                None,
                "Dispersed: one settled agent per occupied node.",
            ),
        ],
        edges: &[
            e("start", "trans", None, Auto),
            e("start", "capped", Some("tick() past the limit"), Auto),
            e("trans", "left", None, Auto),
            e("left", "retrace", Some("no"), Auto),
            e("left", "owned", Some("yes"), Auto),
            e("owned", "settle", Some("no"), Auto),
            e("owned", "probe", Some("yes"), Around(-1)),
            e("settle", "more", None, Auto),
            e("more", "probe", Some("yes"), Auto),
            e("more", "retrace", Some("no"), Auto),
            e("probe", "update", None, Auto),
            e("update", "vacate", None, Auto),
            e("vacate", "pool", Some("yes"), Auto),
            e("vacate", "found", Some("no"), Auto),
            e("pool", "found", None, Elbow),
            e("found", "fwd", Some("yes"), Auto),
            e("found", "back", Some("no"), Auto),
            e("fwd", "left", Some("next step"), Outer(2)),
            e("back", "left", Some("next step"), Outer(1)),
            e("retrace", "final", None, Auto),
            e("final", "done", None, Auto),
            aside("probe", "etype", Some("classify")),
            aside("probe", "rank", Some("rank")),
        ],
    },
    // ---------------------------------------------------------------- P1Tree
    Chart {
        id: "p1tree",
        title: "P1Tree",
        short: "A DFS that builds a port-one tree",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/p1tree.rs",
        intro: &[
            "`DFS_P1Tree` from Pattanayak, Kshemkalyani, Kumar, Molla and Sharma, *Optimal \
             Dispersion Under Asynchrony*. A DFS that builds a **port-one tree**: in a finished \
             tree every vertex has an incident tree edge carrying port 1 at one of its ends. Among the \
             ports probed so far, edges are preferred `tp1 > t11 ~ t1q > tpq`; a node that would \
             be left without a port-1 tree edge is parked as `partiallyVisited` until its port-1 \
             neighbour comes to claim it.",
            "Two details carry the `O(k)` bound, and losing either makes the cost scale with the \
             graph instead of with the agents:",
            "- `neighbourhood_search` **stops at the first batch that finds somewhere to go**. \
             Remark 1 bounds the search by the agent count, not the degree: at most `k` nodes \
             are ever occupied, so when the degree allows, an empty neighbour turns up within \
             the first `k-1` probed ports at the root and `k-2` elsewhere.",
            "- `traverse` **stops at dispersion**. Section 5: \"the process continues until no \
             unsettled agents remain\". The tree at that moment need not yet be a P1Tree — a \
             parked node may still hold a `tpq` parent edge — and that is fine, because \
             dispersion is the goal.",
        ],
        notes: &[
            "Because the search stops at the first batch that finds something, the edge \
             preference only applies among the ports probed so far: a port-1 edge on a port not \
             yet probed can lose to an earlier batch's choice.",
            "A node reached by a `tpq` edge is parked only when its next choice would be another \
             `tpq` edge or it has no candidate at all; if a port-1 edge turns up among the ports \
             probed, it advances instead.",
            "After a move, `apply_can_vacate` and `apply_parent_vacate` both look at the node \
             just left: it is the new node's parent.",
            "A leaf (no ports but the parent's) or a search with nobody to probe skips the \
             probe steps: the search returns nothing and the node goes straight to the \
             \"none, all probed\" branch.",
            "\"Every agent settled?\" is the stop rule of `simulate()` (`Stop::AtDispersion`). \
             `simulate_with_stop` with `Stop::AtFullTree` runs on instead, and its only \
             Completed exit is the root being popped (it can still stop at the round limit).",
        ],
        lanes: Lanes::Rows(&[
            ("Start", 0.0, 2.0),
            ("Each pass", 3.0, 4.0),
            ("Parallel probe", 5.0, 9.0),
            ("Choose", 10.0, 11.0),
            ("Move on or back", 12.0, 14.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run P1Tree",
                "run()",
                (0.0, 0.0),
                Entry,
                Some("run"),
                "Settles the root, runs the DFS loop, and when it ends Completed walks the \
                 scouts home.",
            ),
            node(
                "root",
                "Highest ID settles at the root",
                "settle_highest_at(root)",
                (0.0, 1.0),
                Step,
                Some("settle_highest_at"),
                "Section 4: the highest-ID agent present settles; `run` then marks the root \
                 visited.",
            ),
            node(
                "trav",
                "DFS loop",
                "traverse()",
                (0.0, 2.0),
                Step,
                Some("traverse"),
                "Algorithm 2's `while` loop, with the stack held by the parent pointers of the \
                 settled agents. Each pass starts here.",
            ),
            node(
                "disp",
                "Every agent settled?",
                "note_dispersion()",
                (0.0, 3.0),
                Decision,
                Some("traverse"),
                "At the start of each pass: once no agent is unsettled, the current step is noted as \
                 the dispersion step, and under `Stop::AtDispersion` the loop ends Completed.",
            ),
            node(
                "limit",
                "Rounds left?",
                "rounds < round_limit",
                (0.0, 4.0),
                Decision,
                None,
                "Checked at the start of every pass, after the dispersion check. It counts DFS \
                 passes, not logical rounds.",
            ),
            node(
                "capped",
                "Round limit reached",
                "Termination::RoundLimitReached",
                (1.45, 4.0),
                Terminal,
                None,
                "The loop stopped at the round limit. No retrace runs, so scouts stay where \
                 they are.",
            ),
            node(
                "search",
                "Search the neighbourhood",
                "neighbourhood_search()",
                (0.0, 5.0),
                Step,
                Some("neighbourhood_search"),
                "Section 4.2's parallel probe of the head's ports, skipping the parent port, in \
                 batches. With no such port, or nobody to probe, it returns at once with nothing \
                 found.",
            ),
            node(
                "party",
                "Gather the scouts",
                "probe_party()",
                (0.0, 6.0),
                Step,
                Some("probe_party"),
                "The travelling agents — unsettled ones and scouts. With nobody travelling, the \
                 node's own settled agent probes for itself. Done once per search.",
            ),
            node(
                "out",
                "Step out to the next batch",
                "ports.chunks(scouts)",
                (0.0, 7.0),
                Step,
                Some("neighbourhood_search"),
                "The scouts take one port each and step out together; the batch is two rounds, \
                 out and back.",
            ),
            node(
                "state",
                "Read each neighbour",
                "state_of() / probe_detour()",
                (0.0, 8.0),
                Step,
                Some("probe_detour"),
                "Rules (R1)–(R3): somebody home, or arrived on port 1, answers at once; \
                 otherwise the scout walks on to the port-1 neighbour, and sometimes once more, \
                 before it can tell empty from vacated.",
            ),
            node(
                "choose",
                "Found somewhere to go?",
                "choose_next_edge()",
                (0.0, 9.0),
                Decision,
                Some("choose_next_edge"),
                "The highest-priority edge so far to a node the head may enter: an unvisited \
                 node (if anyone is left to settle there), or a partially visited one reached on \
                 its port 1. After each batch: found ends the search; nothing yet tries the next \
                 batch.",
            ),
            node(
                "defer",
                "Would this break port 1?",
                "must_defer()",
                (1.45, 10.0),
                Decision,
                Some("must_defer"),
                "Algorithm 2, line 21: the chosen edge and the parent edge are both `tpq`, and \
                 this node has no port-1 tree edge to fall back on.",
            ),
            node(
                "await",
                "Still needs a port-1 edge?",
                "awaits_port_one()",
                (-1.45, 10.0),
                Decision,
                Some("awaits_port_one"),
                "Reached through a `tpq` edge and no tree edge here carries port 1 yet. Claim 3: \
                 such a node is parked, so its port-1 neighbour can reach it later.",
            ),
            node(
                "partial",
                "Park: partially visited",
                "PartiallyVisited",
                (0.0, 11.0),
                Step,
                None,
                "Waits for its port-1 neighbour to come and reconfigure it.",
            ),
            node(
                "full",
                "Done here: fully visited",
                "FullyVisited",
                (-1.45, 11.0),
                Step,
                None,
                "No candidate edge left and a port-1 tree edge in place (the root never waits for \
                 one).",
            ),
            node(
                "advance",
                "Move to the chosen node",
                "advance()",
                (1.45, 11.0),
                Step,
                Some("advance"),
                "The travelling group, unsettled agents and vacated scouts, moves through the \
                 chosen port and the head follows.",
            ),
            node(
                "vacate",
                "Owner may leave as a scout",
                "apply_can_vacate()",
                (0.0, 12.0),
                Step,
                Some("apply_can_vacate"),
                "Algorithm 3 on a node just parked or finished: the root never vacates (V1), a \
                 fully visited node vacates unless a neighbour leans on it (V3), a partially \
                 visited one always (V4). A vacated owner travels as a scout and probes with \
                 the group.",
            ),
            node(
                "backtrack",
                "Back to the parent",
                "backtrack()",
                (0.0, 13.0),
                Step,
                Some("backtrack"),
                "The head and the unsettled agents return through the parent port.",
            ),
            node(
                "popped",
                "Root popped?",
                "!backtrack()",
                (0.0, 14.0),
                Decision,
                Some("backtrack"),
                "At the root there is no parent: the stack is empty and the DFS ends Completed.",
            ),
            node(
                "settle",
                "Settle there, or reconfigure",
                "settle_highest_at()",
                (1.45, 12.0),
                Step,
                Some("advance"),
                "An unvisited node gets its highest-ID agent and becomes visited. A partially \
                 visited one is reconfigured (rule D4): this port-1 edge replaces its `tpq` \
                 parent edge, and it becomes visited.",
            ),
            node(
                "parent",
                "Record the tree edge",
                "set_parent()",
                (1.45, 13.0),
                Step,
                Some("set_parent"),
                "Stores the new parent pointer and marks both ends as having a port-1 tree edge \
                 when this edge carries port 1.",
            ),
            node(
                "release",
                "Release scouts",
                "apply_*_vacate()",
                (1.45, 14.0),
                Step,
                Some("apply_parent_vacate"),
                "Both checks look at the node just left (the new node's parent). Under V2 it \
                 vacates if its port-1 neighbour is occupied; failing that, under V5, if the edge \
                 just taken leaves it by its port 1 and nothing already leans on it.",
            ),
            node(
                "retrace",
                "Walk the scouts home",
                "retrace()",
                (-1.45, 3.0),
                Step,
                Some("retrace"),
                "Section 5.1: from wherever the head finished, the scouts take a depth-first \
                 tour of the tree, one edge per round, and each is dropped as it reaches its \
                 home; it stops when none is left, after at most 2(k - 1) moves.",
            ),
            node(
                "done",
                "Completed",
                "Termination::Completed",
                (-1.45, 4.0),
                Terminal,
                None,
                "Dispersed, with every scout back on its own node (the graph is assumed connected, as in the paper).",
            ),
        ],
        edges: &[
            e("start", "root", None, Auto),
            e("root", "trav", None, Auto),
            e("trav", "disp", None, Auto),
            e("disp", "retrace", Some("yes (AtDispersion)"), Auto),
            e("disp", "limit", Some("no"), Auto),
            e("limit", "capped", Some("no"), Auto),
            e("limit", "search", Some("yes"), Auto),
            e("search", "party", None, Auto),
            e("party", "out", None, Auto),
            e("out", "state", None, Auto),
            e("state", "choose", None, Auto),
            e("choose", "out", Some("not yet, ports left"), Around(1)),
            e("choose", "defer", Some("found"), Elbow),
            e("choose", "await", Some("none, all probed"), Elbow),
            e("defer", "partial", Some("yes"), Elbow),
            e("defer", "advance", Some("no"), Auto),
            e("await", "partial", Some("yes"), Elbow),
            e("await", "full", Some("no"), Auto),
            e("partial", "vacate", None, Auto),
            e("full", "vacate", None, Elbow),
            e("vacate", "backtrack", None, Auto),
            e("backtrack", "popped", None, Auto),
            e("popped", "retrace", Some("yes"), Outer(-1)),
            e("popped", "trav", Some("no, next pass"), Outer(-2)),
            e("advance", "settle", None, Auto),
            e("settle", "parent", None, Auto),
            e("parent", "release", None, Auto),
            e("release", "trav", Some("next pass"), Outer(1)),
            e("retrace", "done", None, Auto),
        ],
    },
    // ----------------------------------------------------------- RootedAsync
    Chart {
        id: "rootedasync",
        title: "RootedAsync",
        short: "The P1Tree DFS run agent by agent, under any schedule",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/rooted_async/lead.rs",
        intro: &[
            "`RootedAsync` from Pattanayak, Kshemkalyani, Kumar, Molla and Sharma, *Optimal \
             Dispersion Under Asynchrony*, Sections 4–5 and Algorithms 2–6: the P1Tree DFS run \
             **agent by agent**. One activation is one Communicate-Compute-Move cycle: the agent \
             reads the agents at its own node, writes its own memory and at most one other's, \
             and leaves along at most one port. Under the interleaved schedule the read and the \
             write are separate steps, with other agents acting in between.",
            "One agent **leads**. It settles the highest unsettled ID at each new node, sends \
             the group out in probe batches, concludes each probe by rules R1–R3c from what the \
             group remembers, and decides the next edge and who vacates; members carry out its \
             numbered commands. When nobody is left unsettled the lead role passes to a scout \
             and the scouts walk the tree home. The [gap and trace \
             note](2507.01298-optimal-dispersion-under-asynchrony/gap-and-trace-note.md) has the \
             model, the eleven repairs to the pseudocode, and the validation.",
        ],
        notes: &[
            "No decision reads the simulator's ownership index. The simulator checks every \
             probe's conclusion, every settle and every arrival against the truth, and stops \
             the run on any disagreement (`LocalViewDisagrees`, `WrongHead`, \
             `NodeClaimedTwice`, `SettledAwayFromHome`).",
            "Under `Interleaved`, a commit that would write over memory someone else changed \
             since its look fails the run as `WriteConflict`; it never happens in the sweeps.",
            "At a node of degree at least `k - 1`, `plan_probe` takes Algorithm 5's shortcut: \
             probe enough ports for every unsettled agent to find an empty neighbour, and \
             scatter them there.",
            "Every vacate needs an occupied node within two port-1 hops, which is then barred \
             from vacating (repair 11), so R3b and R3c-i never misread a vacated node as empty.",
            "Rooted only: a placement that is not all on one node is refused with \
             `NonRootedStart`. The run stops at the epoch limit as RoundLimitReached.",
        ],
        lanes: Lanes::Rows(&[
            ("Schedule", 0.0, 2.0),
            ("One cycle", 3.0, 4.0),
            ("The lead's step", 5.0, 12.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run RootedAsync",
                "simulate()",
                (0.0, 0.0),
                Entry,
                Some("mod.rs:simulate"),
                "Checks the input (a non-empty graph, no more agents than nodes, every agent on \
                 one node), gives agent 0 the lead, and runs the chosen schedule.",
            ),
            node(
                "sched",
                "Which schedule?",
                "Schedule",
                (0.0, 1.0),
                Decision,
                None,
                "Synchronous rounds, a random order with atomic cycles, or the random order with \
                 each cycle's look and write apart. Time is counted in epochs: the shortest \
                 intervals in which every agent completes a cycle.",
            ),
            node(
                "sync",
                "Every agent, one round",
                "run_synchronous()",
                (-1.5, 2.0),
                Step,
                Some("run.rs:run_synchronous"),
                "Every agent acts on the state the round began with; the writes land together, \
                 and two writes to one agent are an error.",
            ),
            node(
                "rand",
                "One agent at a time",
                "run_asynchronous()",
                (0.0, 2.0),
                Step,
                Some("run.rs:run_asynchronous"),
                "A seeded random order, each cycle atomic. A moving agent is on the edge, seen at \
                 neither end, until its next activation lands it.",
            ),
            node(
                "inter",
                "Look now, write later",
                "run_interleaved()",
                (1.5, 2.0),
                Step,
                Some("run.rs:run_interleaved"),
                "The paper's ASYNC in full: a look reads and computes, and a later commit writes \
                 and leaves, with any number of other agents' steps in between.",
            ),
            node(
                "act",
                "One agent's cycle",
                "activate()",
                (0.0, 3.0),
                Step,
                Some("agent.rs:activate"),
                "Reads only the agents at this node, and dispatches on the agent's own task.",
            ),
            node(
                "task",
                "Lead, or a task?",
                "memory.task",
                (0.0, 4.0),
                Decision,
                None,
                "The lead runs the DFS; a waiting member follows its commands; a scout or an \
                 errand walks one hop.",
            ),
            node(
                "follow",
                "Carry out the newest command",
                "follow()",
                (1.6, 5.0),
                Step,
                Some("agent.rs:follow"),
                "Rank, probe a port, collect, move, or scatter, once per command number.",
            ),
            node(
                "probe",
                "One hop of a probe",
                "probe_step()",
                (1.6, 6.0),
                Step,
                Some("agent.rs:probe_step"),
                "R1–R3: who is home at the neighbour, and if nobody, its port-1 neighbour and \
                 once more if needed; then the walk back.",
            ),
            node(
                "errand",
                "A vacate excursion",
                "errand_step()",
                (1.6, 7.0),
                Step,
                Some("agent.rs:errand_step"),
                "V2–V5: the owner walks the port-1 chain to find an occupied anchor, marks it, and \
                 comes back with the answer.",
            ),
            node(
                "arrive",
                "Settle, or reconfigure",
                "arrive()",
                (0.0, 5.0),
                Step,
                Some("arrive"),
                "At a new node the highest unsettled ID settles; at a partiallyVisited node \
                 reached by its port 1, rule D4 swaps in the port-1 parent edge.",
            ),
            node(
                "left",
                "Anyone unsettled?",
                "lead.unsettled",
                (0.0, 6.0),
                Decision,
                None,
                "Once the last agent settles, the construction is done and the walk home \
                 begins.",
            ),
            node(
                "plan",
                "Plan the probes",
                "plan_probe()",
                (0.0, 7.0),
                Step,
                Some("plan_probe"),
                "Every port but the parent's, in batches of the group's size; or the scatter \
                 shortcut at a node of degree at least k − 1.",
            ),
            node(
                "batch",
                "Conclude each probe",
                "finish_batch()",
                (0.0, 8.0),
                Step,
                Some("finish_batch"),
                "Once every scout is back, resolves each probe from the group's memory and keeps \
                 the best eligible edge, by (priority, port).",
            ),
            node(
                "resolve",
                "Rules R1–R3c",
                "resolve()",
                (1.6, 8.0),
                Aside,
                Some("probe.rs:resolve"),
                "Occupied, empty, or vacated: a vacated node is recognised by the group member \
                 whose stored port-1 neighbour is the one the scout saw.",
            ),
            node(
                "more",
                "Ports left to probe?",
                "next_batch_or_decide()",
                (0.0, 9.0),
                Decision,
                None,
                "Another batch while ports remain; then the decision.",
            ),
            node(
                "decide",
                "Choose the next edge",
                "decide()",
                (0.0, 10.0),
                Step,
                Some("decide"),
                "Classifies the head (visited, partiallyVisited or fullyVisited), picks forward \
                 or back as Algorithm 2 does, and the vacate rule to try.",
            ),
            node(
                "vacate",
                "Who vacates",
                "errand_done()",
                (0.0, 11.0),
                Step,
                Some("errand_done"),
                "Reads the owner's errand result: anchored, two hops, refused, or the parent \
                 joining under V5.",
            ),
            node(
                "move",
                "The group moves",
                "begin_move()",
                (0.0, 12.0),
                Step,
                Some("begin_move"),
                "Issues the move; every member leaves through the port and the lead goes last, \
                 so no member loses sight of the command.",
            ),
            node(
                "retrace",
                "Lead passes to a scout",
                "begin_retrace()",
                (-1.5, 6.0),
                Step,
                Some("begin_retrace"),
                "Algorithm 6 begins: the lowest-ID travelling scout takes the lead.",
            ),
            node(
                "rstep",
                "Next node home",
                "retrace_step()",
                (-1.5, 7.0),
                Step,
                Some("retrace_step"),
                "A local post-order walk using each node's stored child, sibling and parent \
                 links; a scout steps off at its own home.",
            ),
            node(
                "travel",
                "Scouts still travelling?",
                "group",
                (-1.5, 8.0),
                Decision,
                None,
                "The walk ends when the last scout is home.",
            ),
            node(
                "done",
                "Completed",
                "Termination::Completed",
                (-1.5, 9.0),
                Terminal,
                None,
                "Every agent settled and standing on its own node.",
            ),
        ],
        edges: &[
            e("start", "sched", None, Auto),
            e("sched", "sync", Some("synchronous"), Auto),
            e("sched", "rand", Some("random"), Auto),
            e("sched", "inter", Some("interleaved"), Auto),
            e("sync", "act", None, Auto),
            e("rand", "act", None, Auto),
            e("inter", "act", None, Auto),
            e("act", "task", None, Auto),
            e("task", "arrive", Some("lead"), Auto),
            e("task", "follow", Some("member, waiting"), Auto),
            e("task", "probe", Some("probing"), Around(2)),
            e("task", "errand", Some("on an errand"), Around(3)),
            e("arrive", "left", None, Auto),
            e("left", "retrace", Some("no"), Auto),
            e("left", "plan", Some("yes"), Auto),
            e("plan", "batch", None, Auto),
            e("batch", "more", None, Auto),
            e("more", "batch", Some("yes"), Around(1)),
            e("more", "decide", Some("no"), Auto),
            e("decide", "vacate", None, Auto),
            e("vacate", "move", None, Auto),
            e("move", "arrive", Some("next node"), Around(-1)),
            e("retrace", "rstep", None, Auto),
            e("rstep", "travel", None, Auto),
            e("travel", "rstep", Some("yes"), Around(-1)),
            e("travel", "done", Some("no"), Auto),
            aside("batch", "resolve", Some("rules")),
        ],
    },
    // ------------------------------------------------------------ RootedDisp
    Chart {
        id: "rooteddisp",
        title: "RootedDisp",
        short: "The rooted HEO-DFS: probers double each pass",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/rooted_disp.rs",
        intro: &[
            "`RootedDisp` from Sudo, Shibata, Nakamura, Kim and Masuzawa, *Near-linear Time \
             Dispersion of Mobile Agents*, Section 3 and Algorithm 1: the rooted HEO-DFS. The \
             agent with the largest ID leads a depth-first search, and the smallest-ID explorer \
             settles at each node it reaches. Every box that moves agents is exactly one \
             synchronous step, committed through `apply_move_intents`; settling takes none. \
             [rooted-disp.md](rooted-disp.md) has the time model, the decisions taken where \
             Algorithm 1 leaves a choice, and two worked traces.",
            "What makes the search fast is `probe_pass`. Every agent at the node except its \
             settler takes one port; a settler found at home comes back as a **helper** and \
             probes in the next pass too, so the probers double until one finds an unsettled \
             neighbour: `O(log τ)` passes per probe and `O(k log τ)` steps in all. `probe` \
             resets `next` and `checked` on every call, so no cursor survives from an earlier \
             visit.",
        ],
        notes: &[
            "Rooted only: every agent must start on one node. Any other placement is refused \
             with `NonRootedStart` before the first step.",
            "Two choices Algorithm 1 leaves open (rooted-disp.md, decisions 1 and 2): the \
             helpers walk home in a step of their own, taken only when there are helpers; and \
             probers take ports in ascending ID, the smallest unsettled port winning.",
            "A retreat at the root would mean the root's component has fewer nodes than agents; \
             the run returns `RootExhausted` instead of looping.",
            "Round limit: `commit` checks it before every step, so a run can stop between the \
             passes of a probe and returns its partial state as RoundLimitReached.",
        ],
        lanes: Lanes::Rows(&[
            ("Start", 0.0, 1.0),
            ("Each move", 2.0, 3.0),
            ("Probe()", 4.0, 7.0),
            ("Move on or back", 8.0, 9.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run RootedDisp",
                "simulate()",
                (0.0, 0.0),
                Entry,
                Some("simulate"),
                "Checks the input (a non-empty graph, no more agents than nodes, every agent on \
                 the same start node) and builds the agent store.",
            ),
            node(
                "root",
                "Smallest ID settles at the root",
                "run(), line 1",
                (0.0, 1.0),
                Step,
                Some("run"),
                "The first explorer, the smallest ID, becomes the root's settler with no parent. \
                 It takes no step.",
            ),
            node(
                "loop",
                "Search until the leader settles",
                "disperse()",
                (0.0, 2.0),
                Step,
                Some("disperse"),
                "Lines 2–11: probe, then move forward or back, until `a_max` (the largest ID) \
                 has settled.",
            ),
            node(
                "leader",
                "Leader settled?",
                "a_max.settled",
                (0.0, 3.0),
                Decision,
                None,
                "The leader settles last, when it is the only explorer left, so this is also \
                 \"every agent settled\".",
            ),
            node(
                "done",
                "Completed",
                "Termination::Completed",
                (-1.5, 3.0),
                Terminal,
                None,
                "Every agent settled on its own node; `validate_final` confirms it.",
            ),
            node(
                "probe",
                "Probe the current node",
                "probe(), lines 12–14",
                (0.0, 4.0),
                Step,
                Some("probe"),
                "Resets the settler's `next` and `checked`, then runs passes until a port is \
                 found or every port has been checked.",
            ),
            node(
                "pass",
                "One pass: out and back",
                "probe_pass(), lines 16–21",
                (0.0, 5.0),
                Step,
                Some("probe_pass"),
                "Every agent at the node but its settler takes one of the next ports, in \
                 ascending ID. Two steps: out, then back, each bringing the settler it found. An \
                 agent that found nobody reports its port as unsettled.",
            ),
            node(
                "commit",
                "One synchronous step",
                "commit()",
                (-1.3, 5.0),
                Aside,
                Some("commit"),
                "Validates and applies every move of the step together, after checking the \
                 round limit.",
            ),
            node(
                "found",
                "Unsettled port, or all checked?",
                "next / checked",
                (0.0, 6.0),
                Decision,
                None,
                "With neither, every prober brought a helper back, so twice as many agents probe \
                 the next ports.",
            ),
            node(
                "home",
                "Helpers walk home",
                "helpers_home(), line 22",
                (0.0, 7.0),
                Step,
                Some("helpers_home"),
                "Each helper leaves through the port it arrived by, which leads home. One step, \
                 taken only when there are helpers.",
            ),
            node(
                "next",
                "Unsettled neighbour?",
                "ψ(w).next",
                (0.0, 8.0),
                Decision,
                None,
                "`next` holds the smallest port to an unsettled neighbour, or nothing when every \
                 neighbour is settled.",
            ),
            node(
                "fwd",
                "Move forward; smallest settles",
                "forward(), lines 6–9",
                (-0.8, 9.0),
                Step,
                Some("forward"),
                "All explorers move through `next` in one step; the smallest ID among them \
                 settles there with `parent` set to the leader's incoming port.",
            ),
            node(
                "bwd",
                "Move back to the parent",
                "backward(), line 11",
                (0.8, 9.0),
                Step,
                Some("backward"),
                "All explorers move through the settler's `parent` port in one step.",
            ),
        ],
        edges: &[
            e("start", "root", None, Auto),
            e("root", "loop", None, Auto),
            e("loop", "leader", None, Auto),
            e("leader", "done", Some("yes"), Auto),
            e("leader", "probe", Some("no"), Auto),
            e("probe", "pass", None, Auto),
            e("pass", "found", None, Auto),
            e("found", "pass", Some("no: twice the probers"), Around(1)),
            e("found", "home", Some("yes"), Auto),
            e("home", "next", None, Auto),
            e("next", "fwd", Some("yes"), Auto),
            e("next", "bwd", Some("no"), Auto),
            e("fwd", "leader", Some("next step"), Around(-2)),
            e("bwd", "probe", Some("probe the parent"), Around(2)),
            aside("pass", "commit", Some("each step")),
        ],
    },
    // ------------------------------------------------------- Leader election
    Chart {
        id: "leader-election",
        title: "Leader election",
        short: "Agents simulate message passing by visiting on an ID-bit schedule",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/leader_election.rs",
        intro: &[
            "Leader election by agents from Kshemkalyani, Kumar, Molla and Sharma, *Agent-based \
             Leader Election, MST, and Beyond*, Section 2 (Lemma 4, Theorem 1). Not a dispersion: \
             the agents stand one per node, each with an ID from 1 to n, and simulate a \
             message-passing algorithm in which every node sends the smallest ID it has seen. \
             [leader-election.md](leader-election.md) has the model, the decisions taken where \
             the paper leaves a choice, and the problem page's example round by round.",
            "IDs are written in `b = ⌊log₂ n⌋ + 1` bits and read from the left. Block `i` of a \
             simulated round is `2Δ` rounds: an agent whose bit `i` is 1 visits its neighbours \
             port by port, out and back, and one whose bit is 0 stays home. Two neighbours \
             differ in some bit, so one visits the other at home in every simulated round. After \
             `n − 1` simulated rounds, exactly `(n − 1) · b · 2Δ` rounds, every agent knows the \
             smallest ID.",
        ],
        notes: &[
            "Every round of the schedule is committed, also those in which nobody moves: the \
             agents keep in step only by counting rounds, and Lemma 4 charges `2Δ` per block.",
            "A visitor takes a message only from the agent at home whose current bit is 0. That \
             agent never leaves in the block, so it is the node's own agent; other visitors on \
             the node are ignored. The code checks it rather than assumes it.",
            "Received minima wait in `received` until the simulated round ends \
             (leader-election.md, decision 2), so the run is a faithful simulation of \
             synchronous message passing.",
            "From a rooted start `RootedDisp` disperses the agents first and the election \
             starts in the next round. Any other placement, a number of agents other than n, \
             or a graph that is not connected is refused before the first round.",
            "Round limit: checked before every round; a run stopped early has no outputs.",
        ],
        lanes: Lanes::Rows(&[
            ("Start", 0.0, 2.0),
            ("The schedule", 3.0, 8.0),
            ("Decide", 9.0, 10.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run the election",
                "simulate()",
                (0.0, 0.0),
                Entry,
                Some("simulate"),
                "Checks the input: n agents on a connected graph of n nodes, either one per node \
                 or all on one node.",
            ),
            node(
                "rooted",
                "All on one node?",
                "starts",
                (0.0, 1.0),
                Decision,
                None,
                "A dispersed start goes straight to the election; a rooted one is dispersed by \
                 RootedDisp first.",
            ),
            node(
                "disperse",
                "RootedDisp disperses them",
                "rooted_disp::simulate()",
                (1.6, 1.0),
                Step,
                None,
                "The rooted HEO-DFS; each agent's home is the node it settled on, and the \
                 election starts in the round after it completes.",
            ),
            node(
                "homes",
                "Each agent at its home",
                "Election::new()",
                (0.0, 2.0),
                Step,
                Some("new"),
                "Agent `i` gets the ID `i + 1`, and `min = received = ID`. Every agent stands on \
                 its home.",
            ),
            node(
                "schedule",
                "n − 1 simulated rounds of b blocks",
                "elect()",
                (0.0, 3.0),
                Step,
                Some("elect"),
                "In block `i` the visitors are the agents whose bit `i` is 1, sorted so that \
                 those with a port `j` come first.",
            ),
            node(
                "out",
                "Out: bit-1 agents leave by port j",
                "visit_out()",
                (0.0, 4.0),
                Step,
                Some("visit_out"),
                "Each visitor that has a port `j` is vacated from its home and crosses it. One \
                 round.",
            ),
            node(
                "commit",
                "One synchronous round",
                "commit()",
                (-1.5, 4.0),
                Aside,
                Some("commit"),
                "Applies every move of the round together, possibly none, and counts the round.",
            ),
            node(
                "back",
                "Back: meet the agent at home",
                "visit_back()",
                (0.0, 5.0),
                Step,
                Some("visit_back"),
                "Each visitor looks at its node; if the agent at home has bit 0 they swap their \
                 `min`. Then it returns through the port it arrived by. One round.",
            ),
            node(
                "exchange",
                "Swap smallest IDs",
                "exchange()",
                (-1.5, 5.0),
                Aside,
                Some("exchange"),
                "Each sends the `min` it held at the start of the simulated round; what it \
                 receives goes into `received`.",
            ),
            node(
                "roundend",
                "End of the simulated round?",
                "last port, last block",
                (0.0, 6.0),
                Decision,
                None,
                "After the back round of port `Δ − 1` in block `b`.",
            ),
            node(
                "apply",
                "Every min takes what it received",
                "end_simulated_round()",
                (0.0, 7.0),
                Step,
                Some("end_simulated_round"),
                "`min ← received` for every agent: local computation, no round.",
            ),
            node(
                "more",
                "n − 1 simulated rounds done?",
                "simulated_rounds",
                (0.0, 8.0),
                Decision,
                None,
                "Agents do not know the diameter, so they always run `n − 1 ≥ D`.",
            ),
            node(
                "decide",
                "Leader: min = own ID",
                "decide()",
                (0.0, 9.0),
                Step,
                Some("decide"),
                "Every agent outputs whether it is the leader and the leader's ID, its `min`.",
            ),
            node(
                "done",
                "Completed",
                "Termination::Completed",
                (0.0, 10.0),
                Terminal,
                None,
                "Every agent is home, exactly one says it is the leader, and every output names \
                 ID 1.",
            ),
        ],
        edges: &[
            e("start", "rooted", None, Auto),
            e("rooted", "disperse", Some("yes"), Auto),
            e("rooted", "homes", Some("no"), Auto),
            e("disperse", "homes", None, Elbow),
            e("homes", "schedule", None, Auto),
            e("schedule", "out", None, Auto),
            e("out", "back", None, Auto),
            e("back", "roundend", None, Auto),
            e("roundend", "out", Some("no: next port or block"), Around(1)),
            e("roundend", "apply", Some("yes"), Auto),
            e("apply", "more", None, Auto),
            e("more", "out", Some("no: next simulated round"), Around(2)),
            e("more", "decide", Some("yes"), Auto),
            e("decide", "done", None, Auto),
            aside("out", "commit", Some("each round")),
            aside("back", "exchange", Some("bit-0 host")),
        ],
    },
    // ----------------------------------------------------------- GeneralDisp
    Chart {
        id: "generaldisp",
        title: "GeneralDisp",
        short: "The general HEO-DFS: groups, zombies and twelve-slot units",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/general_disp.rs",
        intro: &[
            "`GeneralDisp` from the same paper, Section 4 and Algorithms 2–5: the general \
             HEO-DFS with the Zombie method. Agents may start on any nodes. Every group of \
             co-located agents, labelled `(level, leader)`, runs its own HEO-DFS. When two groups \
             meet, the weaker leader becomes a **zombie** that chases the stronger group until \
             that group's leader settles it. [general-disp.md](general-disp.md) has the slot \
             table, the decisions taken where the pseudocode leaves a choice, and two hand \
             traces.",
            "Time runs in units of twelve slots. Each slot is one step, committed through \
             `apply_move_intents` even when nobody moves. One probing pass fits in a unit: \
             recruited settlers walk over through `help`, everyone at the node except its \
             settler probes one port, and the probers double each pass.",
        ],
        notes: &[
            "Any placement: no start is refused. A probe counts a node as visited only if its \
             settler belongs to the probing leader's own group.",
            "Termination is detected by the simulator, not the agents: the run ends at the \
             first legitimate configuration, as the paper allows in this setting \
             (general-disp.md, decision 6).",
            "Round limit: checked before every step; the runner's default for GeneralDisp is \
             480·k·(⌈log₂ k⌉ + 1)².",
        ],
        lanes: Lanes::Rows(&[
            ("Start", 0.0, 1.0),
            ("Meet and settle", 2.0, 3.0),
            ("Probe", 4.0, 9.0),
            ("Chase", 10.0, 10.0),
            ("Move", 11.0, 12.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run GeneralDisp",
                "simulate()",
                (0.0, 0.0),
                Entry,
                Some("simulate"),
                "Checks the input (a non-empty graph, no more agents than nodes, every start \
                 inside the graph) and builds the agent store. Any placement is allowed.",
            ),
            node(
                "legit",
                "Legitimate configuration?",
                "legitimate()",
                (0.0, 1.0),
                Decision,
                Some("legitimate"),
                "Checked before every step: every agent on its own node, no zombie, every \
                 settler home and not asked to help, and no prober out. From there no agent \
                 moves again.",
            ),
            node(
                "done",
                "Completed",
                "Termination::Completed",
                (-1.5, 1.0),
                Terminal,
                None,
                "The simulator detects the legitimate configuration; the agents themselves do \
                 not.",
            ),
            node(
                "s1",
                "Weaker leaders become zombies",
                "slot 1 · slot1_election()",
                (0.0, 2.0),
                Step,
                Some("slot1_election"),
                "Each leader compares its group (level, leader) with the strongest leader or \
                 settler on its node; a beaten leader becomes a zombie of the stronger group.",
            ),
            node(
                "s2",
                "Settle, take over, level up",
                "slot 2 · slot2_settle()",
                (0.0, 3.0),
                Step,
                Some("slot2_settle"),
                "A leader with company settles its smallest zombie on an unsettled node, or \
                 takes over a weaker group's settler. Meeting a zombie of its own level raises \
                 its level. Then it starts or continues a probe.",
            ),
            node(
                "s3",
                "Helpers walk over",
                "slot 3 · slot3_helpers_go()",
                (0.0, 4.0),
                Step,
                Some("slot3_helpers_go"),
                "Settlers recruited in the last pass walk from home to the probing leader's \
                 node through their help port.",
            ),
            node(
                "s4",
                "Check the helpers",
                "slot 4 · slot4_check()",
                (0.0, 5.0),
                Step,
                Some("slot4_check"),
                "A recruited helper that did not arrive marks its port as leading out of the \
                 territory; helpers of a weaker group go home for good; the probe ends if a \
                 port was found or every port is checked.",
            ),
            node(
                "s5",
                "Finish a probe",
                "slot 5 · slot5_finish()",
                (0.0, 6.0),
                Step,
                Some("slot5_finish"),
                "A finished probe sends its helpers home and marks the settler done.",
            ),
            node(
                "s6",
                "Probers go out",
                "slot 6 · slot6_probe_out()",
                (0.0, 7.0),
                Step,
                Some("slot6_probe_out"),
                "Everyone at the node except its settler takes one unchecked port: the leader, \
                 its zombies and the helpers, so the probers double each pass.",
            ),
            node(
                "commit",
                "Commit one step",
                "commit()",
                (-1.5, 7.0),
                Aside,
                Some("commit"),
                "Every slot's moves are validated and applied together; a slot in which nobody \
                 moves is still one step.",
            ),
            node(
                "s7",
                "Probers come back",
                "slot 7 · slot7_probe_back()",
                (0.0, 8.0),
                Step,
                Some("slot7_probe_back"),
                "Each prober returns. One that found a settler of the leader's own group \
                 recruits it as a helper; another group's settler counts as unvisited.",
            ),
            node(
                "s8",
                "Tally the pass",
                "slot 8 · slot8_tally()",
                (0.0, 9.0),
                Step,
                Some("slot8_tally"),
                "The smallest port whose prober found no same-group settler becomes next; \
                 checked advances; helpers walk home.",
            ),
            node(
                "chase",
                "Zombies chase",
                "slots 9–10 · chase()",
                (0.0, 10.0),
                Step,
                Some("chase"),
                "Zombies away from a leader follow their settler's next port: weak zombies in \
                 both slots, strong ones only in slot 10.",
            ),
            node(
                "s11",
                "Move forward or back",
                "slot 11 · slot11_move()",
                (0.0, 11.0),
                Step,
                Some("slot11_move"),
                "When the probe is done, the leader and its zombies move through next, or back \
                 to the parent if no port was found.",
            ),
            node(
                "s12",
                "Remember the way back",
                "slot 12 · slot12_parent()",
                (0.0, 12.0),
                Step,
                Some("slot12_parent"),
                "Leaders that moved record their incoming port as the parent and start a fresh \
                 probe.",
            ),
        ],
        edges: &[
            e("start", "legit", None, Auto),
            e("legit", "done", Some("yes"), Auto),
            e("legit", "s1", Some("no"), Auto),
            e("s1", "s2", None, Auto),
            e("s2", "s3", None, Auto),
            e("s3", "s4", None, Auto),
            e("s4", "s5", None, Auto),
            e("s5", "s6", None, Auto),
            e("s6", "s7", None, Auto),
            e("s7", "s8", None, Auto),
            e("s8", "chase", None, Auto),
            e("chase", "s11", None, Auto),
            e("s11", "s12", None, Auto),
            e("s12", "legit", Some("next step"), Outer(2)),
            aside("s6", "commit", Some("each slot")),
        ],
    },
    // ------------------------------------------------------------ Rendezvous
    Chart {
        id: "rendezvous",
        title: "Rendezvous",
        short: "Two labelled agents meet in a tree: explore on a 1, wait on a 0",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/rendezvous.rs",
        intro: &[
            "Rendezvous of two agents with different labels in a tree, after Dessmark, \
             Fraigniaud, Kowalski and Pelc, *Deterministic Rendezvous in Graphs* (2006), with \
             both agents starting in the same round. Not a dispersion: the run ends when both \
             agents stand on one node at the end of a round. Every round is one call to \
             `apply_move_intents`, and each agent decides from its own `Walker` and the degree \
             of the node it stands on. [rendezvous.md](rendezvous.md) has the time model, the \
             decisions and the hand traces.",
            "An agent first explores the tree by the basic walk (leave by the port after the \
             one it came in by) and returns: `2(n − 1)` rounds, one **block**. Its string is \
             its label in binary with every bit doubled and `01` appended. It then spends one \
             block per symbol: exploring again on a 1, waiting at its start node on a 0. Two \
             labels' strings differ before the shorter one ends, at a symbol that is 1 for one \
             agent and 0 for the other, and in that block the explorer's walk passes the waiting \
             agent.",
        ],
        notes: &[
            "The first tour cannot be counted, since the agent does not know `n` yet. It keeps \
             the stack of ports leading back up the tree, and stops when the stack is empty and \
             it entered its start node by the last port. The count is the block length, and the \
             stack is dropped.",
            "Crossing inside an edge is not a meeting: only positions at the end of a round \
             are compared.",
            "Trees only: anything else is refused with `NotATree` before the first round. So \
             are equal or zero labels, a count of agents other than two, and two agents on one \
             start node.",
            "After its string ends an agent waits at its start node. The agents always meet \
             before that, so the run stops with `NeverMet` if both strings end, which would mean \
             the simulation is wrong.",
        ],
        lanes: Lanes::Rows(&[
            ("Start", 0.0, 1.0),
            ("Each round", 2.0, 5.0),
            ("Stop?", 6.0, 7.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run the rendezvous",
                "simulate()",
                (0.0, 0.0),
                Entry,
                Some("simulate"),
                "Takes the tree, the two start nodes, the two labels and the round limit.",
            ),
            node(
                "check",
                "A tree, two agents, two labels?",
                "Simulation::new()",
                (0.0, 1.0),
                Step,
                Some("new@2"),
                "Refuses anything outside the model: not a tree, not two agents, equal or zero \
                 labels, or both agents on one node.",
            ),
            node(
                "round",
                "One synchronous round",
                "round()",
                (0.0, 2.0),
                Step,
                Some("round"),
                "Each agent picks its move from its own memory and its node's degree; then both \
                 moves are committed together.",
            ),
            node(
                "decide",
                "Explore or wait?",
                "Walker::activity()",
                (0.0, 3.0),
                Decision,
                Some("activity"),
                "The first tour explores. After it, block `b` explores if symbol `b` of the \
                 agent's string is 1, and waits if it is 0 or the string has ended.",
            ),
            node(
                "symbol",
                "Symbol of the string",
                "symbol()",
                (1.5, 3.0),
                Aside,
                Some("symbol"),
                "Computed from the label when it is needed: the bits doubled, then `0 1`. The \
                 string is never stored.",
            ),
            node(
                "port",
                "Leave by the next port",
                "Walker::next_port()",
                (-0.8, 4.0),
                Step,
                Some("next_port"),
                "Port 0 at the start of a tour, otherwise the port after the one the agent came \
                 in by, modulo the degree.",
            ),
            node(
                "stay",
                "Stay at the start node",
                "no move",
                (0.8, 4.0),
                Step,
                None,
                "A waiting agent makes no move this round.",
            ),
            node(
                "memory",
                "Count the round; next block?",
                "Walker::end_round()",
                (0.0, 5.0),
                Step,
                Some("end_round"),
                "Records the entry port and counts the round. In the first tour it pushes or pops \
                 the port stack, and learns the block length when it is home by its last port. \
                 A block ends after that many rounds.",
            ),
            node(
                "begin",
                "Start the next block",
                "Walker::begin()",
                (1.5, 5.0),
                Aside,
                Some("begin"),
                "Resets the round counter and the entry port, and moves to the next symbol, or \
                 to waiting for good once the string has ended.",
            ),
            node(
                "met",
                "Both on one node?",
                "run()",
                (0.0, 6.0),
                Decision,
                Some("run"),
                "Compares the two agents' nodes at the end of the round. Crossing inside an edge \
                 leaves them on different nodes.",
            ),
            node(
                "done",
                "Met",
                "Termination::Completed",
                (-1.5, 6.0),
                Terminal,
                None,
                "Reports the meeting round, its node and its block.",
            ),
            node(
                "limit",
                "Round limit reached?",
                "rounds ≥ round_limit",
                (0.0, 7.0),
                Decision,
                None,
                "Checked before every round.",
            ),
            node(
                "stopped",
                "Stopped",
                "RoundLimitReached",
                (-1.5, 7.0),
                Terminal,
                None,
                "Returns the state so far, with no meeting.",
            ),
        ],
        edges: &[
            e("start", "check", None, Auto),
            e("check", "round", None, Auto),
            e("round", "decide", None, Auto),
            aside("decide", "symbol", Some("symbol b")),
            e("decide", "port", Some("explore"), Auto),
            e("decide", "stay", Some("wait"), Auto),
            e("port", "memory", None, Auto),
            e("stay", "memory", None, Auto),
            aside("memory", "begin", Some("block over")),
            e("memory", "met", None, Auto),
            e("met", "done", Some("yes"), Auto),
            e("met", "limit", Some("no"), Auto),
            e("limit", "stopped", Some("yes"), Auto),
            e("limit", "round", Some("no: next round"), Outer(1)),
        ],
    },
    // ------------------------------------------------------------------- MIS
    Chart {
        id: "mis",
        title: "MIS by agents",
        short: "A DFS group settles one agent per node; each settler turns black or grey",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/mis.rs",
        intro: &[
            "Maximal independent set by agents from a rooted start, from Chand, Molla and \
             Sivasubramaniam, *Run for Cover: Dominating Set via Mobile Agents*, Section 4.1 \
             (Algorithm 2, Theorem 2) on the DFS Traversal Protocol of Section 3.1. Not a \
             dispersion: it also colours the agents, and the black ones stand on a maximal \
             independent set. There are `n` agents on a connected graph of `n` nodes, all on one \
             node. [mis.md](mis.md) has the time model, the decisions taken where the paper \
             leaves a choice and the counters.",
            "The group walks the graph depth-first, taking ports in cyclic order. On an empty \
             node the smallest ID in the group settles. If the node it just left holds a black \
             agent, the settler turns grey at once. Otherwise it visits every neighbour alone, \
             out and back, two rounds per port, while the group waits, and turns black if none \
             of them holds a black agent, else grey. The root's agent is black from the start.",
        ],
        notes: &[
            "The group carries one bit, the colour of the settled agent at the node it left, so \
             a parent's colour costs no round. A scan visits every port, the parent's included, \
             with no early stop.",
            "Arriving forward on a settled node, the group goes straight back through the port \
             it came by (a bounce, counted as a backtrack). Settling takes no round.",
            "The run ends in the round the last colour is fixed. The round limit is checked \
             before every round, and `round_bound` is `8m − 2n + 2 − 2·δ(root)`; the paper's \
             Lemma 1 text says `4m + 2n − 2` for the walk, which does not add its own terms.",
            "Refused before the first round: no agents, a number of agents other than `n`, a start \
             outside the graph, agents on more than one node, and a graph that is not connected.",
        ],
        lanes: Lanes::Rows(&[
            ("Start", 0.0, 2.0),
            ("The walk", 3.0, 5.0),
            ("Colour", 6.0, 8.0),
            ("Stop?", 9.0, 9.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run MIS by agents",
                "simulate()",
                (0.0, 0.0),
                Entry,
                Some("simulate"),
                "Takes the graph, the start nodes and the round limit.",
            ),
            node(
                "check",
                "n agents on one node, graph connected?",
                "connected()",
                (0.0, 1.0),
                Step,
                Some("connected"),
                "Refuses anything outside the model before the first round. The connectivity \
                 check is on the input only: no agent uses it.",
            ),
            node(
                "root",
                "Smallest ID settles at the root, black",
                "Simulation::run()",
                (0.0, 2.0),
                Step,
                Some("run"),
                "Algorithm 2: the root's agent is black at once, with no scan and no round.",
            ),
            node(
                "walk",
                "Group leaves by the next port",
                "walk()",
                (0.0, 3.0),
                Step,
                Some("walk"),
                "Section 3.1 with cyclic ports: the next port is `(p + 1) mod δ`, `p` the port \
                 last used there. At the root it starts at port 0. When the next port is the \
                 settler's parent port, the group backtracks through it.",
            ),
            node(
                "move",
                "One synchronous round: the whole group crosses",
                "move_group()",
                (-1.7, 3.0),
                Aside,
                Some("move_group"),
                "Commits the group's move through `apply_move_intents`, one round.",
            ),
            node(
                "limit",
                "Round limit reached?",
                "check_limit()",
                (1.7, 3.0),
                Aside,
                Some("check_limit"),
                "Checked before every round, the group's and the scanner's.",
            ),
            node(
                "stopped",
                "Stopped",
                "RoundLimitReached",
                (3.2, 3.0),
                Terminal,
                None,
                "Returns the state so far, with no outputs.",
            ),
            node(
                "arrive",
                "Node empty?",
                "walk()",
                (0.0, 4.0),
                Decision,
                Some("walk"),
                "An empty node, reached forward, gets a settler. A settled node either sends the \
                 group straight back or, on a backtrack, hands it the next port.",
            ),
            node(
                "bounce",
                "Settled node: turn back or take its next port",
                "walk()",
                (1.7, 4.0),
                Step,
                Some("walk"),
                "Forward arrival: exit through the entry port (a bounce). Backtrack arrival: the \
                 settler's `child` is advanced and the group resumes.",
            ),
            node(
                "settle",
                "Smallest ID of the group settles",
                "settle()",
                (0.0, 5.0),
                Step,
                Some("settle"),
                "Local computation, no round. The settler keeps the entry port as its `parent`.",
            ),
            node(
                "pblack",
                "Parent black?",
                "walk()",
                (0.0, 6.0),
                Decision,
                Some("walk"),
                "Read from the one bit the group carries: the colour of the settler at the node \
                 it just left.",
            ),
            node(
                "grey",
                "Grey at once",
                "fix_colour()",
                (-1.7, 6.0),
                Step,
                Some("fix_colour"),
                "Algorithm 2, lines 9-10. The colour is announced as the agent's output.",
            ),
            node(
                "scan",
                "Scan every port, out and back",
                "scan()",
                (0.0, 7.0),
                Step,
                Some("scan"),
                "Algorithm 2, lines 11-12: the settler alone visits ports `0 … δ − 1`, two rounds \
                 each, `2δ` in all, while the group waits.",
            ),
            node(
                "round",
                "One scan round: only the scanner moves",
                "scan_round()",
                (-1.7, 7.0),
                Aside,
                Some("scan_round"),
                "Commits the scanner's move, one round: out through the port, then back by the \
                 port it arrived by.",
            ),
            node(
                "colour",
                "Black if no neighbour is black, else grey",
                "fix_colour()",
                (0.0, 8.0),
                Step,
                Some("fix_colour"),
                "Fixed in the round the scanner is home. An empty neighbour counts as not black.",
            ),
            node(
                "done",
                "All n agents coloured?",
                "walk()",
                (0.0, 9.0),
                Decision,
                Some("walk"),
                "The run ends in the round the last colour is fixed.",
            ),
            node(
                "completed",
                "Completed",
                "validate_final()",
                (-1.7, 9.0),
                Terminal,
                Some("validate_final"),
                "Checks that every agent is settled at home with a colour and that the parents \
                 form the walk's tree. The black agents are a maximal independent set.",
            ),
        ],
        edges: &[
            e("start", "check", None, Auto),
            e("check", "root", None, Auto),
            e("root", "walk", None, Auto),
            aside("walk", "move", Some("each crossing")),
            aside("walk", "limit", Some("before every round")),
            e("limit", "stopped", Some("yes"), Auto),
            e("walk", "arrive", None, Auto),
            e("arrive", "settle", Some("yes"), Auto),
            e("arrive", "bounce", Some("no"), Auto),
            e("bounce", "walk", Some("next port"), Around(2)),
            e("settle", "pblack", None, Auto),
            e("pblack", "grey", Some("yes"), Auto),
            e("pblack", "scan", Some("no"), Auto),
            aside("scan", "round", Some("2 per port")),
            e("scan", "colour", None, Auto),
            e("grey", "done", None, Around(-2)),
            e("colour", "done", None, Auto),
            e("done", "completed", Some("yes"), Auto),
            e("done", "walk", Some("no: next port"), Outer(1)),
        ],
    },
    // ------------------------------------------------- MIS, arbitrary start
    Chart {
        id: "mis-general",
        title: "MIS by agents, general start",
        short: "GeneralDisp, a leader election over its trees, then one colouring DFS",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/mis_general.rs",
        intro: &[
            "Maximal independent set by agents from an arbitrary start, from Chand, Molla and \
             Sivasubramaniam, *Run for Cover: Dominating Set via Mobile Agents*, Section 4.2, \
             with `PROCEDURE_MYN` of Section 3.2. There are `n` agents on a connected graph of \
             `n` nodes, started on any nodes. [mis-general.md](mis-general.md) has the time \
             model, the agreed decisions, the round bound and the memory table.",
            "`GeneralDisp` puts one agent on every node and leaves a forest of parent ports. \
             Every agent learns its tree root's ID; then, `ℓ` times (`ℓ` the number of start \
             nodes), neighbours exchange labels and each tree carries the smallest up to its \
             root and back down. The root `r*` of the smallest label walks the graph once, \
             depth first, and every agent fixes its colour on the first visit.",
        ],
        notes: &[
            "`GeneralDisp` is a substitution for the paper's dispersion, and that `ℓ` phases \
             suffice after it is measured, not proved.",
            "A label moves one tree edge by ID-bit visits: a hop window has a sub-slot for every \
             bit and value, so a child and its parent meet once in each window.",
            "An empty neighbour in a scan can only be `r*`'s home, and counts as black.",
            "Refused before the first round: no agents, a number of agents other than `n`, a start \
             outside the graph and a graph that is not connected.",
        ],
        lanes: Lanes::Rows(&[
            ("Disperse", 0.0, 2.0),
            ("Elect", 3.0, 7.0),
            ("Walk and colour", 8.0, 12.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run MIS from any start",
                "simulate()",
                (0.0, 0.0),
                Entry,
                Some("simulate"),
                "Checks the input, then runs `GeneralDisp` to its end.",
            ),
            node(
                "check",
                "n agents, graph connected?",
                "connected()",
                (1.7, 0.0),
                Aside,
                Some("connected"),
                "A check on the input only: no agent uses it.",
            ),
            node(
                "disperse",
                "GeneralDisp: one agent per node",
                "general_disp::simulate()",
                (0.0, 1.0),
                Step,
                Some("simulate"),
                "Its parent pointers form a forest.",
            ),
            node(
                "handoff",
                "Hand-off: homes and parent ports",
                "hand_off()",
                (0.0, 2.0),
                Step,
                Some("hand_off"),
                "No round. A waiting leader counts as its node's agent, and a leader whose last \
                 move was not recorded takes its arrival port as its parent.",
            ),
            node(
                "init",
                "Every agent learns its root's ID",
                "cast()",
                (0.0, 3.0),
                Step,
                Some("elect"),
                "The initial downcast: `n − 1` hop windows.",
            ),
            node(
                "myn",
                "Neighbours take the smaller label",
                "meet_your_neighbours()",
                (0.0, 4.0),
                Step,
                Some("meet_your_neighbours"),
                "`b` blocks of `2Δ` rounds, ID bits rightmost first: an agent whose bit is 1 \
                 visits its ports in order.",
            ),
            node(
                "up",
                "Upcast: the smallest label to the root",
                "cast()",
                (0.0, 5.0),
                Step,
                Some("cast"),
                "`n − 1` hop windows of `4b` rounds; children visit their parents.",
            ),
            node(
                "down",
                "Downcast: the root's label to the tree",
                "cast()",
                (0.0, 6.0),
                Step,
                Some("cast"),
                "The same windows; the visiting child takes the parent's label.",
            ),
            node(
                "visit",
                "Two rounds: out, exchange, back",
                "visit()",
                (-1.7, 5.0),
                Aside,
                Some("visit"),
                "Commits the visitors' moves through `apply_move_intents`. They meet only the \
                 agent at home.",
            ),
            node(
                "phases",
                "ℓ phases done?",
                "elect()",
                (0.0, 7.0),
                Decision,
                Some("elect"),
                "Agents know `ℓ`. After the last phase, `r*` is the root whose ID is the label.",
            ),
            node(
                "walk",
                "r* leaves by the next port",
                "walk()",
                (0.0, 8.0),
                Step,
                Some("walk"),
                "`r*` is black at once, and walks by the cyclic port rule, rewriting parent ports.",
            ),
            node(
                "step",
                "One round: r* crosses an edge",
                "step()",
                (-1.7, 8.0),
                Aside,
                Some("step"),
                "One synchronous round.",
            ),
            node(
                "limit",
                "Round limit reached?",
                "check_limit()",
                (1.7, 8.0),
                Aside,
                Some("check_limit"),
                "Checked before every round after dispersion.",
            ),
            node(
                "pblack",
                "First visit: parent black?",
                "walk()",
                (0.0, 9.0),
                Decision,
                Some("walk"),
                "Read from the colour `r*` carries from the node it just left.",
            ),
            node(
                "grey",
                "Grey at once",
                "fix_colour()",
                (-1.7, 10.0),
                Step,
                Some("fix_colour"),
                "No scan.",
            ),
            node(
                "scan",
                "Scan every port; black if none is black",
                "scan()",
                (0.0, 10.0),
                Step,
                Some("scan"),
                "The node's agent visits all its ports while `r*` waits.",
            ),
            node(
                "home",
                "r* home, every root port used?",
                "walk()",
                (0.0, 11.0),
                Decision,
                Some("walk"),
                "The DFS is complete when `r*` is back with nothing left to try.",
            ),
            node(
                "completed",
                "Completed",
                "validate_final()",
                (0.0, 12.0),
                Terminal,
                Some("validate_final"),
                "Every agent is home with a colour. The black agents are a maximal independent \
                 set.",
            ),
        ],
        edges: &[
            aside("start", "check", Some("first")),
            e("start", "disperse", None, Auto),
            e("disperse", "handoff", None, Auto),
            e("handoff", "init", None, Auto),
            e("init", "myn", None, Auto),
            e("myn", "up", None, Auto),
            e("up", "down", None, Auto),
            aside("up", "visit", Some("per sub-slot")),
            e("down", "phases", None, Auto),
            e("phases", "myn", Some("no"), Around(2)),
            e("phases", "walk", Some("yes"), Auto),
            aside("walk", "step", Some("each crossing")),
            aside("walk", "limit", Some("before every round")),
            e("walk", "pblack", None, Auto),
            e("pblack", "grey", Some("yes"), Auto),
            e("pblack", "scan", Some("no"), Auto),
            e("grey", "home", None, Around(-2)),
            e("scan", "home", None, Auto),
            e("home", "completed", Some("yes"), Auto),
            e("home", "walk", Some("no"), Outer(1)),
        ],
    },
    // ------------------------------------------------------ Fault-tolerant DFS
    Chart {
        id: "fault-tolerant",
        title: "FaultTolerantDisp",
        short: "Crash-tolerant DFS dispersion: restart the search when a crash destroys its state",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/fault_tolerant_disp.rs",
        intro: &[
            "Crash-tolerant dispersion by a depth-first search that restarts, after Pattanayak, \
             Sharma and Mandal, *Dispersion of Mobile Robots Tolerating Faults* (ICDCN 2021 \
             Adjunct). Mobility Matters lists it as the first crash-tolerant dispersion on \
             arbitrary graphs: a rooted start, up to `f ≤ k` crashes, `O(f · min(m, kΔ))` rounds \
             and `O(log(k + Δ))` bits per agent. The paper's pseudocode was not available: the \
             rules here are this repository's reading of the catalogue entry (a DFS that restarts \
             whenever the agent carrying the traversal state crashes).",
            "The unsettled agents walk as one group. The lowest-ID agent settles on every node \
             that holds no settled agent, and keeps that node's search state: the **epoch** of \
             its last visit, the port to its DFS parent and the next port to try. Backtracking \
             into a node whose settled agent crashed finds the state gone; that node becomes the \
             root of a new epoch, whose search adopts every settled node it meets and settles the \
             group on the rest.",
        ],
        notes: &[
            "`preflight` refuses what the algorithm has no guarantee for: Byzantine faults, a \
             dynamic or directed graph, no face-to-face communication, agents that are not \
             uniquely identified, and any start that is not rooted.",
            "Crashes happen in the first rounds, so a run has at most `f + 2` epochs, each walking \
             every edge at most twice: `default_round_limit` is that bound.",
        ],
        lanes: Lanes::Rows(&[
            ("Start", 0.0, 1.0),
            ("Each round", 2.0, 6.0),
            ("Stop?", 7.0, 8.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run the search",
                "simulate_observed()",
                (0.0, 0.0),
                Entry,
                Some("simulate_observed"),
                "Takes the graph, the start nodes, the model, the seed and the round limit, and \
                 reports the state before the first round and after every round.",
            ),
            node(
                "check",
                "Is it the paper's model?",
                "preflight()",
                (0.0, 1.0),
                Step,
                Some("preflight"),
                "Refuses a start that is not rooted, more agents than nodes, Byzantine faults, a \
                 non-static or directed graph, no communication and non-unique IDs, before any \
                 round runs.",
            ),
            node(
                "round",
                "One round",
                "simulate_observed()",
                (0.0, 2.0),
                Step,
                Some("simulate_observed"),
                "Counts the round, applies this round's crashes, then lets the group act once.",
            ),
            node(
                "crash",
                "Crashes of this round",
                "Search::crash()",
                (1.8, 2.0),
                Aside,
                Some("crash"),
                "A crashed agent halts where it stands. A settled one takes its node's search \
                 state with it.",
            ),
            node(
                "step",
                "Where did the group arrive?",
                "Search::step()",
                (0.0, 3.0),
                Decision,
                Some("step"),
                "Forward onto a node with no settled agent: settle. Forward onto a node of an \
                 older epoch: adopt it. Forward onto a node already visited this epoch: go back. \
                 Back into a node whose state is gone: start a new epoch there.",
            ),
            node(
                "settle",
                "Settle (or adopt) this node",
                "Search::settle()",
                (-1.8, 4.0),
                Step,
                Some("settle"),
                "The lowest-ID unsettled agent settles and records the epoch, the parent port and \
                 the next port to try. An adopted node rewrites those three values.",
            ),
            node(
                "restart",
                "State lost: new epoch",
                "epoch += 1",
                (1.8, 4.0),
                Step,
                None,
                "Backtracking into a node with no live settled agent means a crash destroyed the \
                 search state. This node becomes the root of a fresh search.",
            ),
            node(
                "explore",
                "Next port, back, or new epoch",
                "Search::explore()",
                (0.0, 5.0),
                Step,
                Some("explore"),
                "Takes the next port that is not the parent's. With every port tried it goes back \
                 to the parent, and a root that has tried them all while agents are still \
                 unsettled starts a new epoch.",
            ),
            node(
                "move",
                "Move the group",
                "Search::move_group()",
                (0.0, 6.0),
                Step,
                Some("move_group"),
                "Every unsettled agent crosses the edge together. A forward move records the \
                 arrival port; a move back is a backtrack.",
            ),
            node(
                "done",
                "Every live agent settled?",
                "pending() == 0",
                (0.0, 7.0),
                Decision,
                None,
                "Checked before every round. Crashed agents no longer count.",
            ),
            node(
                "completed",
                "Dispersed",
                "Termination::Completed",
                (-1.8, 7.0),
                Terminal,
                None,
                "The surviving agents stand alone on their nodes.",
            ),
            node(
                "limit",
                "Round limit reached?",
                "rounds ≥ limit",
                (0.0, 8.0),
                Decision,
                None,
                "Checked before every round.",
            ),
            node(
                "stopped",
                "Stopped",
                "RoundLimitReached",
                (-1.8, 8.0),
                Terminal,
                None,
                "Returns the state so far.",
            ),
        ],
        edges: &[
            e("start", "check", None, Auto),
            e("check", "round", None, Auto),
            aside("round", "crash", Some("crash round")),
            e("round", "step", None, Auto),
            e("step", "settle", Some("forward, new node"), Auto),
            e("step", "restart", Some("back, state lost"), Auto),
            e("step", "explore", Some("otherwise"), Auto),
            e("settle", "explore", None, Elbow),
            e("restart", "explore", None, Elbow),
            e("explore", "move", None, Auto),
            e("move", "done", None, Auto),
            e("done", "completed", Some("yes"), Auto),
            e("done", "limit", Some("no"), Auto),
            e("limit", "stopped", Some("yes"), Auto),
            e("limit", "round", Some("no: next round"), Outer(1)),
        ],
    },
    // ------------------------------------------------------- Dynamic dispersion
    Chart {
        id: "dynamic",
        title: "DynamicDisp",
        short: "Dispersion on a 1-interval connected graph: one new node per round",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/dynamic_disp.rs",
        intro: &[
            "Dispersion on a 1-interval connected dynamic graph with global communication and \
             1-neighbourhood knowledge, after Kshemkalyani, Molla and Sharma, *Efficient \
             Dispersion of Mobile Robots on Dynamic Graphs* (ICDCS 2020). Mobility Matters lists \
             it as solvable in `Θ(k)` rounds with `Θ(log k)` bits, and impossible with only local \
             communication for `k ≥ 5`. The paper's pseudocode was not available: the model and \
             the guarantee are the paper's, the move rule is this repository's own realisation of \
             the progress argument.",
            "Every round all agents compute the same plan. From the nodes holding two or more \
             agents they search the round's present edges, through occupied nodes only, for the \
             nearest empty node. Along that path each node sends one agent forward: every node \
             stays occupied and the empty node fills, so the occupied set grows by exactly one \
             each round and dispersion takes at most `k − 1` rounds.",
        ],
        notes: &[
            "`preflight` refuses the models the paper proves impossible or does not cover: local \
             or h-hop communication, anonymous nodes (no 1-neighbourhood knowledge), a periodic \
             graph that need not be connected in any round, faults, and directed graphs.",
        ],
        lanes: Lanes::Rows(&[
            ("Start", 0.0, 1.0),
            ("Each round", 2.0, 5.0),
            ("Stop?", 6.0, 7.0),
        ]),
        nodes: &[
            node(
                "start",
                "Run the dispersion",
                "simulate_observed()",
                (0.0, 0.0),
                Entry,
                Some("simulate_observed"),
                "Takes the graph, the start nodes, the model, the seed and the round limit.",
            ),
            node(
                "check",
                "Is it the paper's model?",
                "preflight()",
                (0.0, 1.0),
                Step,
                Some("preflight"),
                "Refuses local communication, anonymous nodes, a periodic graph, faults and \
                 directed graphs before any round runs.",
            ),
            node(
                "done",
                "Every node holds at most one agent?",
                "occupied ≤ 1",
                (0.0, 2.0),
                Decision,
                None,
                "Checked before every round: a dispersed configuration stays as it is.",
            ),
            node(
                "completed",
                "Dispersed",
                "Termination::Completed",
                (-1.8, 2.0),
                Terminal,
                None,
                "No agent moves again.",
            ),
            node(
                "snapshot",
                "This round's edges",
                "EdgeDynamics::snapshot()",
                (0.0, 3.0),
                Step,
                None,
                "The adversary's choice for this round, always connected.",
            ),
            node(
                "path",
                "Nearest empty node",
                "augmenting_path()",
                (0.0, 4.0),
                Step,
                Some("augmenting_path"),
                "A breadth-first search from the crowded nodes through occupied nodes, over \
                 present edges, to the first empty node: the path every agent computes alike.",
            ),
            node(
                "move",
                "Each node on the path sends one agent",
                "simulate_observed()",
                (0.0, 5.0),
                Step,
                Some("simulate_observed"),
                "The highest ID leaves the crowded start, a lone agent leaves each node after it. \
                 All move together, so every node stays occupied and the empty one fills.",
            ),
            node(
                "limit",
                "Round limit reached?",
                "rounds ≥ limit",
                (0.0, 6.0),
                Decision,
                None,
                "Checked before every round; `k − 1` rounds always suffice.",
            ),
            node(
                "stopped",
                "Stopped",
                "RoundLimitReached",
                (-1.8, 6.0),
                Terminal,
                None,
                "Returns the state so far.",
            ),
        ],
        edges: &[
            e("start", "check", None, Auto),
            e("check", "done", None, Auto),
            e("done", "completed", Some("yes"), Auto),
            e("done", "snapshot", Some("no"), Auto),
            e("snapshot", "path", None, Auto),
            e("path", "move", None, Auto),
            e("move", "limit", None, Auto),
            e("limit", "stopped", Some("yes"), Auto),
            e("limit", "done", Some("no: next round"), Outer(1)),
        ],
    },
    // -------------------------------------------------------------- BFS tree
    Chart {
        id: "bfs-tree",
        title: "BFS tree",
        short: "One layer per phase: depth-d agents visit, depthless agents take depth d + 1",
        crate_name: "ccm-algorithms",
        source: "crates/ccm-algorithms/src/bfs_tree.rs",
        intro: &[
            "A breadth-first spanning tree built by agents that stand one per node, from a known \
             root: the `O(DΔ)` method that Chand, Kumar and Molla (arXiv:2506.19365) cite from \
             their NETYS 2024 paper, as the problem page states it. Not a dispersion: the result \
             is an output for every agent, its depth, its parent port and its children. \
             [bfs-tree.md](bfs-tree.md) has the model, the decisions taken where the sources \
             leave a choice, and the problem page's example round by round.",
            "Phase `d` is `2Δ` rounds. In its round `2j + 1` every agent of depth `d` with a \
             port `j` leaves home through it, and in round `2j + 2` comes back. A visited agent \
             with no depth takes depth `d + 1` and the visitor's home as its parent. An agent \
             halts at the end of its own phase, so the run takes exactly `(ecc + 1) · 2Δ` \
             rounds, `ecc` being the root's distance to the farthest node.",
        ],
        notes: &[
            "Every round of a phase is committed, also those in which nobody moves: the agents \
             keep in step only by counting rounds.",
            "The first visit wins (bfs-tree.md, decision 1): a host that already has a depth \
             ignores later visitors, and visitors that arrive in the same round go to the \
             smallest ID. Each visitor sees who is on the node, so it knows at once whether it \
             got the child.",
            "Only depth-`d` agents leave home in phase `d`, so a visit that can give a depth \
             always finds the node's own agent at home. Two depth-`d` neighbours that visit each \
             other's homes in the same round meet nobody, which changes nothing: both already \
             have a depth.",
            "With leader election first, `leader_election::simulate()` runs to its end and the \
             elected leader, ID 1, starts the BFS in the next round. A placement other than one \
             agent per node, or a graph that is not connected, is refused before the first round.",
            "Round limit: checked before every round; a run stopped early has no outputs.",
        ],
        lanes: Lanes::Rows(&[
            ("Start", 0.0, 2.0),
            ("Phases", 3.0, 8.0),
            ("End", 9.0, 10.0),
        ]),
        nodes: &[
            node(
                "start",
                "Build the tree",
                "simulate()",
                (0.0, 0.0),
                Entry,
                Some("simulate"),
                "Checks the input: n agents, one on each node of a connected graph.",
            ),
            node(
                "elected",
                "Leader election first?",
                "RootChoice",
                (0.0, 1.0),
                Decision,
                None,
                "Known: the agent with ID 1 is the root. Elected: leader election picks it first.",
            ),
            node(
                "elect",
                "Elect the root",
                "elect_then_build()",
                (1.6, 1.0),
                Step,
                Some("elect_then_build"),
                "Runs leader election to its end; the agent that finds itself the leader is the \
                 root, and the BFS starts in the next round.",
            ),
            node(
                "homes",
                "Each agent at its home; the root has depth 0",
                "Bfs::new()",
                (0.0, 2.0),
                Step,
                Some("new"),
                "Agent `i` has the ID `i + 1`. Every agent but the root starts with no depth, no \
                 parent and no children.",
            ),
            node(
                "phase",
                "Phase d: the depth-d agents visit",
                "build()",
                (0.0, 3.0),
                Step,
                Some("build"),
                "The visitors are the agents of depth `d`, sorted so that those with a port `j` \
                 come first.",
            ),
            node(
                "out",
                "Out: depth-d agents leave by port j",
                "visit_out()",
                (0.0, 4.0),
                Step,
                Some("visit_out"),
                "Each visitor that has a port `j` is vacated from its home and crosses it. One \
                 round.",
            ),
            node(
                "commit",
                "One synchronous round",
                "commit()",
                (-1.5, 4.0),
                Aside,
                Some("commit"),
                "Applies every move of the round together, possibly none, and counts the round.",
            ),
            node(
                "back",
                "Back: look at the node, then return",
                "visit_back()",
                (0.0, 5.0),
                Step,
                Some("visit_back"),
                "Each visitor looks at the node it stands on, then returns through the port it \
                 arrived by. One round.",
            ),
            node(
                "adopt",
                "Depthless host takes depth d + 1",
                "adopt()",
                (-1.5, 5.0),
                Aside,
                Some("adopt"),
                "Its parent port is the port the visitor came in by; the smallest visitor of the \
                 round is the parent and records port `j` as a child port.",
            ),
            node(
                "phaseend",
                "Last port of the phase?",
                "j = Δ − 1",
                (0.0, 6.0),
                Decision,
                None,
                "After the back round of port `Δ − 1`.",
            ),
            node(
                "halt",
                "The depth-d agents halt",
                "halt()",
                (0.0, 7.0),
                Step,
                Some("halt"),
                "They have visited every neighbour, so their depth, parent and children are \
                 final: each outputs them.",
            ),
            node(
                "more",
                "Any agent of depth d + 1?",
                "visitors",
                (0.0, 8.0),
                Decision,
                None,
                "If none, every agent has halted: the run took `(ecc + 1) · 2Δ` rounds.",
            ),
            node(
                "validate",
                "Every agent home, with a depth",
                "validate_final()",
                (0.0, 9.0),
                Step,
                Some("validate_final"),
                "Checks that every agent is settled at home, has a depth and has halted, and that \
                 there are `n − 1` child records.",
            ),
            node(
                "done",
                "Completed",
                "Termination::Completed",
                (0.0, 10.0),
                Terminal,
                None,
                "Every agent knows its depth, its parent port and its child ports.",
            ),
        ],
        edges: &[
            e("start", "elected", None, Auto),
            e("elected", "elect", Some("yes"), Auto),
            e("elected", "homes", Some("no"), Auto),
            e("elect", "homes", None, Elbow),
            e("homes", "phase", None, Auto),
            e("phase", "out", None, Auto),
            e("out", "back", None, Auto),
            e("back", "phaseend", None, Auto),
            e("phaseend", "out", Some("no: next port"), Around(1)),
            e("phaseend", "halt", Some("yes"), Auto),
            e("halt", "more", None, Auto),
            e("more", "phase", Some("yes: next phase"), Around(2)),
            e("more", "validate", Some("no"), Auto),
            e("validate", "done", None, Auto),
            aside("out", "commit", Some("each round")),
            aside("back", "adopt", Some("depthless host")),
        ],
    },
];
