#!/usr/bin/env node
// Native CLI <-> WASM parity.
//
// The native `ccm` binary and the packaged WASM module (wasm/web, the package
// the page loads) are two builds of the same Rust algorithms. This script runs
// both on a deterministic matrix of cases and requires them to agree exactly on
// the outcome, the rounds, how many agents hold a settlement, and where every
// agent ended (so the occupancy of every node).
//
// For each case it asks `ccm graph` for the graph and the starts, runs
// `ccm run --json`, then hands the same graph, starts, seed, round limit and
// model to the WASM module. A refusal must be a refusal in both builds.
//
//   node scripts/check-wasm-parity.mjs
//
// Environment:
//   CCM_BIN   the native binary (default: target/release/ccm, built with
//             `cargo build --release -p ccm-cli` when it is missing)
//   CCM_WASM  the WASM package directory (default: wasm/web)
//
// Needs Node >= 18. Rebuild the package first with ./scripts/build-wasm.sh when
// the Rust sources changed, or the check fails on a stale module.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const PACKAGE = resolve(process.env.CCM_WASM ?? join(ROOT, "wasm/web"));

function nativeBinary() {
  if (process.env.CCM_BIN) return resolve(process.env.CCM_BIN);
  const target = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(ROOT, "target");
  const binary = join(target, "release", process.platform === "win32" ? "ccm.exe" : "ccm");
  if (!existsSync(binary)) {
    console.log("building the native binary (cargo build --release -p ccm-cli)…");
    execFileSync("cargo", ["build", "--release", "-p", "ccm-cli"], { cwd: ROOT, stdio: "inherit" });
  }
  return binary;
}
const CCM = nativeBinary();

const wasm = await import(pathToFileURL(join(PACKAGE, "ccm_wasm.js")).href);
wasm.initSync({ module: readFileSync(join(PACKAGE, "ccm_wasm_bg.wasm")) });

// ------------------------------------------------------------------ the matrix
// `model` is the assumption axes. It becomes native flags and WASM setters from
// this one object, so the two sides cannot be given different models.
const NONE = {};
const CASES = [
  // The classic algorithms.
  { name: "rooted-disp path", algorithm: "rooted-disp", graph: "path", nodes: 12, agents: 8, placement: "single" },
  { name: "rooted-disp grid", algorithm: "rooted-disp", graph: "grid:4", nodes: 16, agents: 16, placement: "single" },
  { name: "rooted-disp random", algorithm: "rooted-disp", graph: "random-connected:9", nodes: 24, agents: 15, placement: "single" },
  { name: "general-disp clustered", algorithm: "general-disp", graph: "grid:4", nodes: 20, agents: 12, placement: "clustered:0,9,17" },
  { name: "general-disp uniform", algorithm: "general-disp", graph: "random-connected:6", nodes: 18, agents: 10, placement: "uniform:4" },
  { name: "general-disp tree", algorithm: "general-disp", graph: "tree:3", nodes: 13, agents: 9, placement: "clustered:0,5" },

  // The randomized reference algorithm, axis by axis and combined.
  { name: "random-walk baseline", algorithm: "random-walk-disp", graph: "grid:4", nodes: 16, agents: 9, placement: "single" },
  { name: "random-walk crowded", algorithm: "random-walk-disp", graph: "path", nodes: 6, agents: 14, placement: "single", model: { crowded: true } },
  { name: "random-walk directed ring", algorithm: "random-walk-disp", graph: "cycle", nodes: 10, agents: 6, placement: "single", model: { directed: true } },
  { name: "random-walk 1-interval", algorithm: "random-walk-disp", graph: "cycle", nodes: 12, agents: 5, placement: "single", model: { dynamics: "1-interval" } },
  { name: "random-walk periodic", algorithm: "random-walk-disp", graph: "grid:3", nodes: 9, agents: 5, placement: "single", model: { dynamics: "periodic", period: 3 } },
  { name: "random-walk crash faults", algorithm: "random-walk-disp", graph: "complete", nodes: 8, agents: 6, placement: "single", model: { faults: "crash", faultCount: 2 } },
  { name: "random-walk weak byzantine + whiteboard", algorithm: "random-walk-disp", graph: "complete", nodes: 9, agents: 6, placement: "single", model: { faults: "weak-byzantine", faultCount: 1, whiteboard: 3 } },
  { name: "random-walk strong byzantine + whiteboard", algorithm: "random-walk-disp", graph: "complete", nodes: 9, agents: 6, placement: "single", model: { faults: "strong-byzantine", faultCount: 1, whiteboard: 4 } },
  { name: "random-walk whiteboard", algorithm: "random-walk-disp", graph: "grid:5", nodes: 20, agents: 8, placement: "single", model: { whiteboard: 1 } },
  { name: "random-walk h-hop sight", algorithm: "random-walk-disp", graph: "path", nodes: 14, agents: 5, placement: "single", model: { comm: "h-hop", hops: 2 } },
  { name: "random-walk anonymous, no talk", algorithm: "random-walk-disp", graph: "cycle", nodes: 8, agents: 4, placement: "single", model: { comm: "none", agentIds: "anonymous" } },
  { name: "random-walk crowded + directed + 1-interval + faults + whiteboard", algorithm: "random-walk-disp", graph: "cycle", nodes: 8, agents: 12, placement: "single",
    model: { crowded: true, directed: true, dynamics: "1-interval", faults: "crash", faultCount: 2, whiteboard: 4 } },

  // Crash-tolerant DFS dispersion (Pattanayak, Sharma and Mandal, ICDCN 2021 Adjunct).
  { name: "fault-tolerant fault-free", algorithm: "fault-tolerant-disp", graph: "grid:3", nodes: 9, agents: 9, placement: "single" },
  { name: "fault-tolerant path crashes", algorithm: "fault-tolerant-disp", graph: "path", nodes: 14, agents: 12, placement: "single", model: { faults: "crash", faultCount: 3 } },
  { name: "fault-tolerant grid crashes", algorithm: "fault-tolerant-disp", graph: "grid:4", nodes: 16, agents: 10, placement: "single", model: { faults: "crash", faultCount: 4 } },
  { name: "fault-tolerant random crashes", algorithm: "fault-tolerant-disp", graph: "random-connected:8", nodes: 20, agents: 14, placement: "single", model: { faults: "crash", faultCount: 5 } },

  // Dynamic-graph dispersion (Kshemkalyani, Molla and Sharma, ICDCS 2020).
  { name: "dynamic-disp rooted ring", algorithm: "dynamic-disp", graph: "cycle", nodes: 12, agents: 12, placement: "single", model: DYNAMIC({ dynamics: "1-interval" }) },
  { name: "dynamic-disp static path", algorithm: "dynamic-disp", graph: "path", nodes: 10, agents: 7, placement: "single", model: DYNAMIC({}) },
  { name: "dynamic-disp scattered", algorithm: "dynamic-disp", graph: "random-connected:7", nodes: 18, agents: 14, placement: "clustered:0,6,12", model: DYNAMIC({ dynamics: "1-interval" }) },
  { name: "dynamic-disp grid", algorithm: "dynamic-disp", graph: "grid:4", nodes: 16, agents: 13, placement: "uniform:3", model: DYNAMIC({ dynamics: "1-interval" }) },

  // MIS by agents (Chand, Molla and Sivasubramaniam, Section 4.1): one agent per node, all on one node.
  { name: "BFS path", algorithm: "bfs-tree", graph: "path", nodes: 12, agents: 12, placement: "dispersed" },
  { name: "BFS after election", algorithm: "leader-election-bfs", graph: "grid:4", nodes: 16, agents: 16, placement: "dispersed" },
  { name: "mis path", algorithm: "mis", graph: "path", nodes: 12, agents: 12, placement: "single" },
  { name: "mis grid", algorithm: "mis", graph: "grid:4", nodes: 16, agents: 16, placement: "single" },
  { name: "mis random", algorithm: "mis", graph: "random-connected:9", nodes: 20, agents: 20, placement: "single" },
  { name: "mis tree", algorithm: "mis", graph: "tree:3", nodes: 13, agents: 13, placement: "single" },
  { name: "mis complete", algorithm: "mis", graph: "complete", nodes: 8, agents: 8, placement: "single" },

  // MIS by agents from an arbitrary start (Section 4.2): one agent per node, any placement.
  { name: "mis-general clustered", algorithm: "mis-general", graph: "grid:4", nodes: 12, agents: 12, placement: "clustered:0,11" },
  { name: "mis-general uniform", algorithm: "mis-general", graph: "random-connected:6", nodes: 10, agents: 10, placement: "uniform:4" },
  { name: "mis-general single", algorithm: "mis-general", graph: "path", nodes: 8, agents: 8, placement: "single" },
  { name: "mis-general dispersed", algorithm: "mis-general", graph: "tree:3", nodes: 9, agents: 9, placement: "dispersed" },
  { name: "mis-general explicit", algorithm: "mis-general", graph: "star", nodes: 6, agents: 6, placement: "explicit:1,1,2,2,3,5" },

  // Refusals: both builds must refuse the same preconditions.
  { name: "refusal: mis with fewer agents than nodes", algorithm: "mis", graph: "path", nodes: 12, agents: 5, placement: "single", refused: "needs one agent per node" },
  { name: "refusal: mis-general with fewer agents than nodes", algorithm: "mis-general", graph: "path", nodes: 12, agents: 5, placement: "single", refused: "needs one agent per node" },
  { name: "refusal: fault-tolerant under byzantine", algorithm: "fault-tolerant-disp", graph: "cycle", nodes: 8, agents: 4, placement: "single", model: { faults: "weak-byzantine", faultCount: 1 }, refused: "crash faults only" },
  { name: "refusal: fault-tolerant on a dynamic graph", algorithm: "fault-tolerant-disp", graph: "cycle", nodes: 8, agents: 4, placement: "single", model: { dynamics: "1-interval" }, refused: "static" },
  { name: "refusal: dynamic-disp with local communication", algorithm: "dynamic-disp", graph: "cycle", nodes: 8, agents: 6, placement: "single", model: { dynamics: "1-interval", nodeIds: "labelled" }, refused: "global communication" },
  { name: "refusal: dynamic-disp on anonymous nodes", algorithm: "dynamic-disp", graph: "cycle", nodes: 8, agents: 6, placement: "single", model: { dynamics: "1-interval", comm: "global" }, refused: "1-neighbourhood knowledge" },
  { name: "refusal: dynamic-disp on a periodic graph", algorithm: "dynamic-disp", graph: "cycle", nodes: 8, agents: 6, placement: "single", model: { dynamics: "periodic", period: 3, comm: "global", nodeIds: "labelled" }, refused: "connected in every round" },
];
function DYNAMIC(extra) {
  return { comm: "global", nodeIds: "labelled", ...extra };
}
const SEEDS = [1, 7, 42, 2026];
const ROUND_LIMIT = 20000;

// Which WASM engine runs an algorithm: the trace engine, or the engine for the
// assumption axes (code = WalkSimulation.set_algorithm).
const ENGINE = {
  "rooted-disp": { trace: "RootedDisp" },
  "general-disp": { trace: "GeneralDisp" },
  "bfs-tree": { trace: "BfsTree" },
  "leader-election-bfs": { trace: "LeaderElectionBfs" },
  "mis": { trace: "Mis" },
  "mis-general": { trace: "MisGeneral" },
  "random-walk-disp": { walk: 0 },
  "fault-tolerant-disp": { walk: 1 },
  "dynamic-disp": { walk: 2 },
};

// ---------------------------------------------------------------- native side
function cliModelFlags(model = NONE) {
  const flags = [];
  if (model.dynamics === "periodic") flags.push("--dynamics", `periodic:${model.period ?? 3}`);
  else if (model.dynamics) flags.push("--dynamics", model.dynamics);
  if (model.directed) flags.push("--direction", "directed");
  if (model.faults) flags.push("--faults", `${model.faults}:${model.faultCount ?? 1}`);
  if (model.comm === "h-hop") flags.push("--comm", `h-hop:${model.hops ?? 2}`);
  else if (model.comm) flags.push("--comm", model.comm);
  if (model.whiteboard) flags.push("--whiteboard", `bits:${model.whiteboard}`);
  if (model.agentIds) flags.push("--agent-ids", model.agentIds);
  if (model.nodeIds) flags.push("--node-ids", model.nodeIds);
  if (model.crowded) flags.push("--allow-crowded");
  return flags;
}

function cliArgs(c, seed) {
  return [
    "--algorithm", c.algorithm, "--graph", c.graph, "--nodes", String(c.nodes), "--agents", String(c.agents),
    "--placement", c.placement, "--seed", String(seed), "--round-limit", String(ROUND_LIMIT), ...cliModelFlags(c.model),
  ];
}

function ccm(command, args) {
  const done = spawnSync(CCM, [command, ...args], { encoding: "utf8" });
  return { ok: done.status === 0, stdout: done.stdout, stderr: done.stderr };
}

// ------------------------------------------------------------------ WASM side
function flatten(pairs) {
  return Uint32Array.from(pairs.flat());
}

function applyModel(simulation, model = NONE) {
  const dynamics = { static: 0, "1-interval": 1, periodic: 2 }[model.dynamics ?? "static"];
  simulation.set_dynamics(dynamics, model.period ?? 3);
  const faults = { none: 0, crash: 1, "weak-byzantine": 2, "strong-byzantine": 3 }[model.faults ?? "none"];
  simulation.set_faults(faults, model.faultCount ?? 1);
  const comm = { none: 0, local: 1, "h-hop": 2, global: 3 }[model.comm ?? "local"];
  simulation.set_communication(comm, model.hops ?? 2);
  simulation.set_whiteboard(model.whiteboard ?? 0);
  const ids = { unique: 0, homonymous: 1, anonymous: 2 }[model.agentIds ?? "unique"];
  simulation.set_ids(ids, model.nodeIds === "labelled" ? 1 : 0);
  simulation.set_allow_crowded(Boolean(model.crowded));
}

/** The WASM end state of a case, in the shape `nativeState` reads from the CLI. */
function wasmState(c, graph, seed) {
  const engine = ENGINE[c.algorithm];
  const starts = Uint32Array.from(graph.starts);
  const edges = flatten(graph.edges);
  if (engine.trace) {
    const simulation = new wasm.WasmSimulation(
      graph.nodes, edges, starts, wasm.AlgorithmSelector[engine.trace], wasm.TraceMode.Off, BigInt(ROUND_LIMIT), 0, 1,
    );
    try {
      const output = simulation.run();
      try {
        const statuses = [...output.statuses()];
        const state = {
          completed: output.termination_code() === 0,
          rounds: Number(output.rounds()),
          // A settler, or a helper (a settler away from home); an explorer is not settled.
          settled: statuses.filter((status) => status !== 1).length,
          positions: [...output.positions()],
        };
        if (c.algorithm.endsWith("bfs-tree") || c.algorithm === "leader-election-bfs") state.tree = [...output.outputs()];
        // MIS: each agent's colour (1 black, 0 grey, -1 undecided), as the CLI's mis_colours names them.
        if (c.algorithm === "mis" || c.algorithm === "mis-general") state.colours = [...output.outputs()].map((code) => (code === 1 ? "black" : code === 0 ? "grey" : null));
        return state;
      } finally {
        output.free();
      }
    } finally {
      simulation.free();
    }
  }
  const simulation = new wasm.WalkSimulation(
    graph.nodes, edges, starts, graph.directed, graph.directed, BigInt(seed), BigInt(ROUND_LIMIT),
  );
  try {
    simulation.set_algorithm(engine.walk);
    applyModel(simulation, c.model);
    simulation.set_replay(false);
    const output = simulation.run();
    try {
      const agents = output.agents();
      const last = output.frames() - 1;
      return {
        completed: output.termination_code() === 0,
        rounds: Number(output.rounds()),
        settled: output.settled(),
        positions: [...output.positions().slice(last * agents, (last + 1) * agents)],
      };
    } finally {
      output.free();
    }
  } finally {
    simulation.free();
  }
}

function wasmRefusal(c, graph, seed) {
  try {
    wasmState(c, graph, seed);
    return null;
  } catch (error) {
    return String(error?.message ?? error);
  }
}

// ------------------------------------------------------------------- the check
function occupancy(positions, nodes) {
  const counts = new Array(nodes).fill(0);
  for (const node of positions) counts[node] += 1;
  return counts;
}

let failures = 0;
let compared = 0;
function fail(label, detail) {
  failures += 1;
  console.error(`FAIL ${label}: ${detail}`);
}

for (const c of CASES) {
  for (const seed of SEEDS) {
    const label = `${c.name} (seed ${seed})`;
    const args = cliArgs(c, seed);
    const graphRun = ccm("graph", args);
    if (!graphRun.ok) { fail(label, `ccm graph failed: ${graphRun.stderr.trim()}`); continue; }
    const graph = JSON.parse(graphRun.stdout);
    const run = ccm("run", [...args, "--json"]);

    if (c.refused) {
      const wasmMessage = wasmRefusal(c, graph, seed);
      if (run.ok) fail(label, "the native build ran a case it should refuse");
      else if (!run.stderr.includes(c.refused)) fail(label, `native refusal lacks "${c.refused}": ${run.stderr.trim()}`);
      else if (wasmMessage === null) fail(label, "the WASM build ran a case it should refuse");
      else if (!wasmMessage.includes(c.refused)) fail(label, `WASM refusal lacks "${c.refused}": ${wasmMessage}`);
      else if (!run.stderr.includes(wasmMessage)) fail(label, `refusals differ: native "${run.stderr.trim()}" vs WASM "${wasmMessage}"`);
      compared += 1;
      continue;
    }

    if (!run.ok) { fail(label, `ccm run failed: ${run.stderr.trim()}`); continue; }
    const native = JSON.parse(run.stdout)[0];
    if (!native.final_positions) { fail(label, "the native run reports no final positions"); continue; }
    const mine = wasmState(c, graph, seed);
    const theirs = {
      completed: native.completed,
      rounds: native.rounds,
      settled: native.settled_agents,
      positions: native.final_positions,
    };
    const same = (field, a, b) => {
      if (JSON.stringify(a) !== JSON.stringify(b)) fail(label, `${field}: native ${JSON.stringify(a)} vs WASM ${JSON.stringify(b)}`);
    };
    same("outcome", theirs.completed, mine.completed);
    same("rounds", theirs.rounds, mine.rounds);
    same("settlements", theirs.settled, mine.settled);
    same("final positions", theirs.positions, mine.positions);
    same("node occupancies", occupancy(theirs.positions, graph.nodes), occupancy(mine.positions, graph.nodes));
    if (mine.tree) same("BFS depth, parent port and child count", native.bfs_tree?.flat(), mine.tree);
    if (c.algorithm === "mis" || c.algorithm === "mis-general") same("colours", native.mis_colours, mine.colours);
    compared += 1;
  }
}

const total = CASES.length * SEEDS.length;
if (failures > 0) {
  console.error(`\nparity FAILED: ${failures} mismatch(es) across ${compared}/${total} case runs`);
  process.exit(1);
}
console.log(`native CLI and WASM agree on all ${compared} case runs (${CASES.length} cases x ${SEEDS.length} seeds)`);
