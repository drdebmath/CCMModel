/* The worker is deliberately tiny: graph preparation is input plumbing, while
 * every state transition is executed by ccm-wasm (the native Rust adapter). */
let wasm = null;
let loadError = null;
let loadPromise = null;
let buildId = '';

async function load() {
  if (wasm || loadError) return wasm;
  if (!loadPromise) {
    loadPromise = (async () => {
      try {
        const manifestResponse = await fetch('./wasm/web/manifest.json', { cache: 'no-store' });
        if (!manifestResponse.ok) throw new Error(`WASM manifest returned ${manifestResponse.status}`);
        ({ buildId } = await manifestResponse.json());
        if (!buildId) throw new Error('WASM manifest has no build ID');
        const token = encodeURIComponent(buildId);
        const module = await import(`./wasm/web/ccm_wasm.js?v=${token}`);
        await module.default(`./wasm/web/ccm_wasm_bg.wasm?v=${token}`);
        wasm = module;
        // The page compares this with its own build, so a tab opened before a
        // deploy does not mis-read a newer engine's trace.
        self.postMessage({ type: 'ready', buildId });
        return wasm;
      } catch (error) {
        loadError = error;
        self.postMessage({ type: 'error', phase: 'load', message: 'The simulator could not load. Try reloading the page.' });
        return null;
      }
    })();
  }
  return loadPromise;
}

load();

// The UI's algorithm values, mapped to the adapter's selector; for RootedAsync
// the value names the schedule too. Anything unrecognised falls back to
// Drop-and-Freeze, as it always has.
function algorithmSelector(name) {
  switch (name) {
    case 'help': return wasm.AlgorithmSelector.HelpByScouts;
    case 'p1tree': return wasm.AlgorithmSelector.P1Tree;
    case 'rooted': return wasm.AlgorithmSelector.RootedDisp;
    case 'general': return wasm.AlgorithmSelector.GeneralDisp;
    case 'rooted_async': return wasm.AlgorithmSelector.RootedAsync;
    case 'rooted_async_random': return wasm.AlgorithmSelector.RootedAsyncRandom;
    case 'leader_election': return wasm.AlgorithmSelector.LeaderElection;
    case 'rendezvous': return wasm.AlgorithmSelector.Rendezvous;
    case 'mis': return wasm.AlgorithmSelector.Mis;
    case 'mis_general': return wasm.AlgorithmSelector.MisGeneral;
    case 'bfs_tree': return wasm.AlgorithmSelector.BfsTree;
    case 'leader_election_bfs': return wasm.AlgorithmSelector.LeaderElectionBfs;
    default: return wasm.AlgorithmSelector.DropAndFreeze;
  }
}

self.onmessage = async ({ data }) => {
  if (data.type === 'ping') {
    if (!wasm) await load();
    self.postMessage({ type: wasm ? 'ready' : 'error', message: loadError?.message, buildId });
    return;
  }
  if (data.type === 'sweep') {
    if (!wasm) await load();
    if (!wasm) return;
    // The dashboard asks for many small runs at once. Looping here keeps the
    // main thread free and avoids a postMessage round trip per data point.
    try {
      const results = [];
      for (let i = 0; i < data.jobs.length; i++) {
        const job = data.jobs[i];
        // A job may name its own algorithm; the schedule comparison does.
        const name = job.algorithm ?? data.algorithm;
        if (name in WALK_ALGORITHMS) {
          // The survey-model algorithms are not Drop-and-Freeze: they run
          // through their own engine, with replay off because a sweep keeps
          // only the end state.
          results.push(sweepWalk(job, i, name));
          if ((i + 1) % 8 === 0 || i + 1 === data.jobs.length) {
            self.postMessage({ type: 'sweep-progress', done: i + 1, total: data.jobs.length });
          }
          continue;
        }
        const algorithm = algorithmSelector(name);
        const simulation = new wasm.WasmSimulation(
          job.nodeCount, new Uint32Array(job.edges), new Uint32Array(job.starts),
          algorithm, wasm.TraceMode.Off, BigInt(job.roundLimit), 0, 1,
        );
        try {
          simulation.set_schedule_seed(BigInt(job.seed ?? i));
          const output = simulation.run();
          try {
            results.push({
              rounds: Number(output.rounds()),
              moves: Number(output.moves()),
              probes: Number(output.probes()),
              completed: output.termination_code() === 0,
              positions: output.positions(),
            });
          } finally {
            output.free();
          }
        } finally {
          simulation.free();
        }
        if ((i + 1) % 8 === 0 || i + 1 === data.jobs.length) {
          self.postMessage({ type: 'sweep-progress', done: i + 1, total: data.jobs.length });
        }
      }
      self.postMessage({ type: 'sweep-result', results });
    } catch (error) {
      self.postMessage({ type: 'error', phase: 'sweep', message: error?.message || String(error) });
    }
    return;
  }
  if (data.type === 'compare') {
    if (!wasm) await load();
    if (!wasm) return;
    // Every algorithm runs on the same graph, port labels and starts, so the
    // rows differ only by algorithm. One failing algorithm is reported in its
    // own row rather than losing the others.
    const results = [];
    const transfer = [];
    for (let i = 0; i < data.algorithms.length; i++) {
      const name = data.algorithms[i];
      self.postMessage({ type: 'progress', message: `Comparing: ${i + 1} of ${data.algorithms.length}…` });
      try {
        const result = runOne(name, data);
        results.push({ algorithm: name, result });
        transfer.push(...transferables(result));
      } catch (error) {
        results.push({ algorithm: name, error: error?.message || String(error) });
      }
    }
    self.postMessage({ type: 'compare-result', results }, transfer);
    return;
  }
  if (data.type !== 'run') return;
  if (!wasm) await load();
  if (!wasm) return;
  try {
    self.postMessage({ type: 'progress', value: 0, message: 'Starting the simulation…' });
    const result = runOne(data.algorithm, data);
    self.postMessage({ type: 'progress', value: 1, message: 'Simulation complete.' });
    self.postMessage({ type: 'result', result }, transferables(result));
  } catch (error) {
    self.postMessage({ type: 'error', phase: 'run', message: error?.message || String(error) });
  }
};

// One simulation on the prepared inputs in `data`, as typed arrays the main
// thread reads without copying.
function runOne(name, data) {
  if (name in WALK_ALGORITHMS) return runWalk(data, name);
  const traceMode = data.traceMode === 'full'
    ? wasm.TraceMode.Full
    : data.traceMode === 'bounded' ? wasm.TraceMode.Bounded : wasm.TraceMode.Off;
  const simulation = new wasm.WasmSimulation(
    data.nodeCount, new Uint32Array(data.edges), new Uint32Array(data.starts),
    algorithmSelector(name), traceMode, BigInt(data.roundLimit), data.maxTraceRecords, data.sampleEvery,
  );
  try {
    // Seeds the asynchronous order of RootedAsync; other algorithms ignore it.
    simulation.set_schedule_seed(BigInt(data.scheduleSeed ?? 0));
    // Rendezvous labels; other algorithms ignore them.
    if (data.labels) simulation.set_labels(new Uint32Array(data.labels));
    const output = simulation.run();
    // Freed even when a read throws, so a failed run does not leak WASM memory.
    try {
      return {
        positions: output.positions(),
        statuses: output.statuses(),
        homes: output.homes(),
        terminationCode: output.termination_code(),
        rounds: Number(output.rounds()), moves: Number(output.moves()), probes: Number(output.probes()),
        renderRecordCount: output.render_record_count(),
        renderTruncated: output.render_truncated(),
        renderBytes: output.render_bytes(),
        meetingNode: output.meeting_node(),
        meetingRound: Number(output.meeting_round()),
        blockLen: Number(output.block_len()),
        roundBound: Number(output.round_bound()),
        memoryBits: Number(output.memory_bits()),
        groupBytes: output.group_bytes(),
        // Leader election: each agent's leader. MIS: each agent's colour (1 black, 0 grey, -1 undecided). Empty for dispersion.
        outputs: output.outputs(),
      };
    } finally {
      output.free();
    }
  } finally {
    simulation.free();
  }
}

// RandomWalkDisp, the reference algorithm for the assumption axes. It has no
// trace to decode: the engine reports every round's state in dense arrays,
// which the page turns into frames.
// The algorithms the walk engine runs, by the code `WalkSimulation.set_algorithm` takes: the random walk,
// crash-tolerant DFS dispersion (Pattanayak et al. 2021) and dynamic-graph dispersion (Kshemkalyani et al. 2020).
const WALK_ALGORITHMS = { random_walk: 0, fault_tolerant: 1, dynamic: 2 };

function applyModel(simulation, model, name) {
  simulation.set_algorithm(WALK_ALGORITHMS[name] ?? 0);
  simulation.set_dynamics(model.dynamics ?? 0, model.period ?? 3);
  simulation.set_faults(model.faults ?? 0, model.faultCount ?? 1);
  simulation.set_communication(model.comm ?? 1, model.hops ?? 2);
  simulation.set_whiteboard(model.whiteboard ?? 0);
  simulation.set_ids(model.agentIds ?? 0, model.nodeIds ?? 0);
  simulation.set_allow_crowded(Boolean(model.crowded));
}

// One point of a sweep under RandomWalkDisp: the end state and the totals, with
// no frames kept.
function sweepWalk(job, index, name) {
  const model = job.model ?? {};
  const simulation = new wasm.WalkSimulation(
    job.nodeCount, new Uint32Array(job.edges), new Uint32Array(job.starts),
    Boolean(model.directed), Boolean(model.oriented), BigInt(job.seed ?? index), BigInt(job.roundLimit),
  );
  try {
    applyModel(simulation, model, name);
    simulation.set_replay(false);
    const output = simulation.run();
    try {
      return {
        rounds: Number(output.rounds()),
        moves: Number(output.moves()),
        probes: 0,
        completed: output.termination_code() === 0,
        positions: output.positions(),
      };
    } finally {
      output.free();
    }
  } finally {
    simulation.free();
  }
}

function runWalk(data, name) {
  const model = data.model ?? {};
  const simulation = new wasm.WalkSimulation(
    data.nodeCount, new Uint32Array(data.edges), new Uint32Array(data.starts),
    Boolean(model.directed), Boolean(model.oriented), BigInt(data.scheduleSeed ?? 0), BigInt(data.roundLimit),
  );
  try {
    applyModel(simulation, model, name);
    const output = simulation.run();
    try {
      const frames = output.frames();
      const positions = output.positions();
      const statuses = output.statuses();
      const agents = output.agents();
      const last = Math.max(0, frames - 1);
      return {
        positions: positions.slice(last * agents, (last + 1) * agents),
        statuses: statuses.slice(last * agents, (last + 1) * agents),
        homes: new Int32Array(agents).fill(-1),
        terminationCode: output.termination_code(),
        rounds: Number(output.rounds()), moves: Number(output.moves()), probes: 0,
        renderRecordCount: frames,
        renderTruncated: output.truncated(),
        renderBytes: new Uint8Array(0),
        meetingNode: -1, meetingRound: 0, blockLen: 0, roundBound: 0, memoryBits: 0,
        groupBytes: new Uint8Array(0),
        outputs: new Int32Array(0),
        walk: {
          frames, agents, nodes: output.nodes(), edges: output.edges(),
          positions, statuses, roles: output.roles(), boards: output.boards(), present: output.present(),
          roundsAt: output.rounds_at(), visibleIds: output.visible_ids(),
        },
      };
    } finally {
      output.free();
    }
  } finally {
    simulation.free();
  }
}

function transferables(result) {
  const buffers = [result.positions.buffer, result.statuses.buffer, result.homes.buffer, result.renderBytes.buffer, result.groupBytes.buffer, result.outputs.buffer];
  if (result.walk) {
    for (const array of Object.values(result.walk)) if (ArrayBuffer.isView(array)) buffers.push(array.buffer);
  }
  return buffers;
}
