/* The settings panel of the CCM Network Lab, as one list (kit/settings-kit.js draws it).
 *
 * Groups follow the axes of the Mobility Matters survey: the algorithm and its schedule, the topology and
 * the placement, the dynamics and direction of the graph, communication and node memory, agents, their
 * identifiers and faults, and timing. The classic algorithms are defined in one model (a static,
 * undirected graph, agents that talk only when they share a node, unique IDs, no faults); an axis they do
 * not vary is shown as a fixed row, so the assumption stays visible. `random_walk` (the reference
 * algorithm of the survey axes) varies them all; `fault_tolerant` (Pattanayak et al. 2021) and `dynamic`
 * (Kshemkalyani et al. 2020) are written for one model each and lock the axes it fixes.
 *
 * Every setting is sent to the Rust application (`on_setting`) as text under its key; the keys are the ones
 * the application reads (crates/ccm-web/src/lib.rs `read_config`, `read_model`). */

export const ALGORITHMS = [
  ["Dispersion", [
    ["drop", "Drop and Freeze"],
    ["help", "Help by Scouts"],
    ["p1tree", "P1Tree"],
    ["rooted", "RootedDisp"],
    ["rooted_async", "RootedAsync"],
    ["general", "GeneralDisp"],
  ]],
  ["Other tasks", [
    ["leader_election", "Leader election"],
    ["rendezvous", "Rendezvous (2 agents)"],
    ["mis", "MIS by agents"],
    ["mis_general", "MIS by agents (general start)"],
    ["bfs_tree", "BFS tree"],
    ["leader_election_bfs", "Leader election + BFS tree"],
  ]],
  ["Survey model", [
    ["random_walk", "Random walk dispersion"],
    ["fault_tolerant", "Crash-tolerant DFS dispersion"],
    ["dynamic", "Dynamic-graph dispersion"],
  ]],
];
export const ALGORITHM_KEYS = ALGORITHMS.flatMap(([, list]) => list.map(([key]) => key));
export const ALGORITHM_NAMES = Object.fromEntries(ALGORITHMS.flatMap(([, list]) => list));

/** Algorithms that start every agent at node 0. */
export const ROOTED_ONLY = ["help", "p1tree", "rooted", "rooted_async", "fault_tolerant", "mis"];

/** The BFS tree, from a known root (ID 1) or after leader election: one agent on every node. */
export const TREE_TASKS = ["bfs_tree", "leader_election_bfs"];

/** The algorithms written against the survey's assumption axes: they run through one engine and show the model panels. */
export const MODEL_ALGORITHMS = ["random_walk", "fault_tolerant", "dynamic"];

const FAMILIES = [
  ["path", "Path"], ["cycle", "Cycle"], ["star", "Star"], ["complete", "Complete"], ["tree", "Tree (k-ary)"],
  ["balanced_tree", "Perfect balanced tree"],
  ["grid", "Grid"], ["hypercube", "Hypercube"], ["bipartite", "Complete bipartite"],
  ["random", "Random connected"], ["random_tree", "Random tree"],
];
const TREES = ["path", "star", "tree", "balanced_tree", "random_tree"];
const PLACEMENTS = [
  ["rooted", "Rooted at node 0"], ["groups", "Seeded groups"], ["uniform", "Seeded start nodes"],
  ["click", "Click on the graph"], ["dispersed", "One agent per node"],
];

const walk = (v) => MODEL_ALGORITHMS.includes(v.algorithm);
const classic = (v) => !MODEL_ALGORITHMS.includes(v.algorithm);

export const SCHEMA = {
  TABS: [["setup", "Setup"], ["model", "Model"], ["view", "View"]],
  GROUPS: [
    { id: "topology", label: "Topology & placement", tab: "setup",
      describe: (v) => `${v.agents} agent${v.agents === 1 ? "" : "s"} on a ${v.family.replace("_", " ")} of ${v.nodes} node${v.nodes === 1 ? "" : "s"}.` },
    { id: "run", label: "Run & trace", tab: "setup", open: false },
    { id: "dynamics", label: "Dynamics & direction", tab: "model", showIf: walk },
    { id: "comm", label: "Communication & node memory", tab: "model", showIf: walk },
    { id: "identity", label: "Agents, IDs & faults", tab: "model", showIf: walk },
    { id: "timing", label: "Timing", tab: "model" },
    { id: "assumptions", label: "Model assumptions", tab: "model", showIf: classic,
      describe: () => "This algorithm is defined in the classic model. Choose Random walk dispersion, Crash-tolerant DFS dispersion or Dynamic-graph dispersion to vary these axes." },
    { id: "view", label: "Show on the canvas", tab: "view" },
    { id: "playback", label: "Playback", tab: "view" },
  ],
  SETTINGS: [
    /* ------------------------------------------------ topology & placement */
    { key: "family", group: "topology", label: "Graph", kind: "select", value: "path",
      options: (v) => (v.algorithm === "rendezvous" ? FAMILIES.filter(([k]) => TREES.includes(k)) : FAMILIES),
      hint: "The family of graphs the agents live on. Rendezvous runs on trees only." },
    { key: "nodes", group: "topology", label: "Nodes", kind: "log", min: 1, max: 10000, step: 1, value: 26,
      hint: "How many nodes the graph has. A hypercube needs a power of two." },
    { key: "gridColumns", group: "topology", parent: "family", label: "Grid columns", kind: "range", min: 1, max: 200, step: 1, value: 5,
      showIf: (v) => v.family === "grid" },
    { key: "treeBranching", group: "topology", parent: "family", label: "Tree branching", kind: "range", min: 2, max: 16, step: 1, value: 2,
      hint: "Children per node. A perfect balanced tree needs 1 + b + b\u00b2 + \u2026 nodes, as ccm --graph balanced-tree.",
      showIf: (v) => v.family === "tree" || v.family === "balanced_tree" },
    { key: "bipartiteLeft", group: "topology", parent: "family", label: "Left side", kind: "range", min: 0, max: 200, step: 1, value: 0,
      hint: "Nodes on the left of the complete bipartite graph. 0 splits the nodes as evenly as possible, as ccm --graph bipartite; a number is ccm --graph bipartite:LEFT.",
      showIf: (v) => v.family === "bipartite" },
    { key: "placement", group: "topology", label: "Initial placement", kind: "select", value: "rooted",
      options: (v) => (v.algorithm === "leader_election" ? PLACEMENTS.filter(([k]) => k === "rooted" || k === "dispersed")
        : TREE_TASKS.includes(v.algorithm) ? PLACEMENTS.filter(([k]) => k === "dispersed") : PLACEMENTS),
      enabledBy: () => true, // so that lifting an algorithm's lock (`freeze`) enables the control again
      hint: "Where the agents start. Most algorithms of the papers start every agent at node 0." },
    { key: "agents", group: "topology", label: "Agents", kind: "log", min: 1, max: 10000, step: 1, value: 5,
      enabledBy: () => true,
      hint: "How many agents. Leader election and the BFS tree put one on every node, MIS starts all agents on one node, and rendezvous runs two." },
    { key: "groups", group: "topology", parent: "placement", label: "Groups", kind: "range", min: 1, max: 64, step: 1, value: 3,
      hint: "Agents are dealt round-robin onto this many seeded nodes.", showIf: (v) => v.placement === "groups" },
    { key: "startNodes", group: "topology", parent: "placement", label: "Start nodes", kind: "range", min: 1, max: 64, step: 1, value: 3,
      hint: "Each agent starts on one of this many seeded nodes, as ccm run --placement uniform:K with the same seed.",
      showIf: (v) => v.placement === "uniform" },
    { key: "labels", group: "topology", label: "Labels", kind: "line", value: "1, 3", placeholder: "two different whole numbers",
      hint: "Rendezvous: the two agents' labels, whole numbers of at least 1. Each agent knows only its own.",
      showIf: (v) => v.algorithm === "rendezvous" },
    { key: "seed", group: "topology", label: "Random seed", kind: "number", min: 0, max: 4294967295, step: 1, value: 42, dice: "Random seed",
      hint: "Seeds the graph, the placement, the schedule and every random choice." },

    /* -------------------------------------------------------- run & trace */
    { key: "roundLimit", group: "run", label: "Round limit", kind: "log", min: 1, max: 1000000, step: 1, value: 500,
      hint: "The run stops here if it has not finished. Some algorithms and models raise it to fit." },
    { key: "traceMode", group: "run", label: "Trace", kind: "select", value: "full",
      options: [["off", "Off, fastest"], ["full", "Full, for playback"], ["bounded", "Bounded, capped"]] },
    { key: "traceLimit", group: "run", parent: "traceMode", label: "Max records", kind: "number", min: 0, max: 1000000, step: 1, value: 600,
      showIf: (v) => v.traceMode !== "off" },
    { key: "sampleEvery", group: "run", parent: "traceMode", label: "Sample every", kind: "number", min: 1, max: 1000000, step: 1, value: 4,
      showIf: (v) => v.traceMode === "bounded" },

    /* ----------------------------------------------- dynamics & direction */
    { key: "dynamics", group: "dynamics", label: "Graph over time", kind: "select", value: "static",
      options: (v) => [["static", "Static"], ["1-interval", "1-interval connected"], ["periodic", "Periodic"]]
        .filter(([k]) => v.algorithm === "dynamic" ? k !== "periodic" : v.algorithm !== "fault_tolerant" || k === "static"),
      hint: "Static: every edge is always there. 1-interval connected: each round the adversary may remove edges, but the graph stays connected. Periodic: every edge has its own period." },
    { key: "period", group: "dynamics", parent: "dynamics", label: "Period", kind: "range", min: 2, max: 20, step: 1, value: 3,
      hint: "Rounds in one cycle of a periodic edge.", showIf: (v) => v.dynamics === "periodic" },
    { key: "direction", group: "dynamics", label: "Edge direction", kind: "select", value: "undirected",
      options: [["undirected", "Undirected"], ["directed", "Directed"]],
      hint: "Directed: an edge can be crossed one way only. A cycle becomes a one-way ring; every other graph keeps both directions as separate arcs." },

    /* ---------------------------------- communication & node memory */
    { key: "comm", group: "comm", label: "Communication", kind: "select", value: "local",
      options: [["none", "None: whiteboards only"], ["local", "Face to face"], ["h-hop", "Within h hops"], ["global", "Global"]],
      hint: "Whom an agent sees when it looks: nobody, the agents on its own node, the agents within h hops, or every agent." },
    { key: "hops", group: "comm", parent: "comm", label: "Hops (h)", kind: "range", min: 1, max: 8, step: 1, value: 2,
      showIf: (v) => v.comm === "h-hop" },
    { key: "whiteboard", group: "comm", label: "Node memory", kind: "select", value: "none",
      options: [["none", "No whiteboards"], ["bits", "Whiteboard on every node"]],
      hint: "A whiteboard is memory the node itself holds, which every agent on it can read and write. A settled agent's claim is written there." },
    { key: "whiteboardBits", group: "comm", parent: "whiteboard", label: "Bits per node", kind: "range", min: 1, max: 16, step: 1, value: 1,
      showIf: (v) => v.whiteboard !== "none" },
    { key: "nodeIds", group: "comm", label: "Node identifiers", kind: "select", value: "anonymous",
      options: [["anonymous", "Anonymous: only ports"], ["labelled", "Labelled"]],
      hint: "Anonymous: an agent sees the ports of a node, not its name." },

    /* ------------------------------------------------ agents, IDs, faults */
    { key: "agentIds", group: "identity", label: "Agent identifiers", kind: "select", value: "unique",
      options: [["unique", "Unique"], ["homonymous", "Homonymous: shared"], ["anonymous", "Anonymous: none"]],
      hint: "Unique: every agent has its own number. Homonymous: agents share numbers. Anonymous: they have none." },
    { key: "faults", group: "identity", label: "Faults", kind: "select", value: "none",
      options: (v) => [["none", "None"], ["crash", "Crash"], ["weak-byzantine", "Weak Byzantine"], ["strong-byzantine", "Strong Byzantine"]]
        .filter(([k]) => v.algorithm === "fault_tolerant" ? k === "none" || k === "crash" : v.algorithm !== "dynamic" || k === "none"),
      hint: "A crashed agent halts for good where it stands. A Byzantine agent wanders and claims every node it passes is taken." },
    { key: "faultCount", group: "identity", parent: "faults", label: "Faulty agents", kind: "range", min: 1, max: 20, step: 1, value: 1,
      showIf: (v) => v.faults !== "none" },
    { key: "crowded", group: "identity", label: "More agents than nodes", kind: "switch", value: false,
      hint: "Allow more agents than nodes: every node then ends holding one, and the rest wait on top." },

    /* ------------------------------------------------------------- timing */
    { key: "schedule", group: "timing", label: "Schedule", kind: "select", value: "sync",
      options: [["sync", "Synchronous (rounds)"], ["async", "Asynchronous (epochs)"]],
      hint: "RootedAsync only. Synchronous runs every agent once a round; asynchronous runs them in a random order drawn from the seed and counts epochs.",
      showIf: (v) => v.algorithm === "rooted_async" },
    { key: "timing", group: "timing", label: "Scheduler", kind: "fixed", value: "rounds", local: true, text: "Fully synchronous rounds",
      hint: "Fixed: all agents act in every round." },

    /* ------------------------------------------- classic model, fixed rows */
    { key: "assumeGraph", group: "assumptions", label: "Graph over time", kind: "fixed", value: "static", local: true, text: "Static", hint: "Fixed: the graph never changes." },
    { key: "assumeDirection", group: "assumptions", label: "Edge direction", kind: "fixed", value: "undirected", local: true, text: "Undirected", hint: "Fixed: every edge is two-way." },
    { key: "assumeComm", group: "assumptions", label: "Communication", kind: "fixed", value: "local", local: true, text: "Face to face", hint: "Fixed: agents on one node can talk." },
    { key: "assumeMemory", group: "assumptions", label: "Node memory", kind: "fixed", value: "none", local: true, text: "None", hint: "Fixed: nodes hold no memory; agents carry it." },
    { key: "assumeIds", group: "assumptions", label: "Agent identifiers", kind: "fixed", value: "unique", local: true, text: "Unique", hint: "Fixed: every agent has its own ID." },
    { key: "assumeFaults", group: "assumptions", label: "Faults", kind: "fixed", value: "none", local: true, text: "None", hint: "Fixed: no agent fails." },

    /* ----------------------------------------------------------------- view */
    { key: "showEdges", group: "view", label: "Edges", kind: "switch", value: true, local: true },
    { key: "showPorts", group: "view", parent: "showEdges", label: "Port labels", kind: "switch", value: true, local: true,
      hint: "Hidden automatically when the graph is too dense to read them." },
    { key: "showAgents", group: "view", label: "Agents", kind: "switch", value: true, local: true },
    { key: "showSettled", group: "view", parent: "showAgents", label: "Settled", kind: "switch", value: true, local: true },
    { key: "showUnsettled", group: "view", parent: "showAgents", label: "Unsettled", kind: "switch", value: true, local: true },
    { key: "showScout", group: "view", parent: "showAgents", label: "Scouts, helpers, waiting", kind: "switch", value: true, local: true },
    { key: "skipStill", group: "playback", label: "Skip still steps", kind: "switch", value: true, local: true,
      hint: "Play only the steps in which an agent moves, and the last step of each wait." },
  ],
};

export const SETTINGS = SCHEMA.SETTINGS;
/** Short names for settings, in links and `mm:set` messages. */
export const ALIASES = { n: "nodes", k: "agents", graph: "family", rounds: "roundLimit" };
