# CCMModel

CCMModel is a deterministic research simulator and browser visualizer for six
mobile-agent dispersion algorithms:

- Drop-and-Freeze (legacy baseline);
- Help-by-Scouts (legacy baseline);
- P1Tree (`DFS_P1Tree`), from Pattanayak et al.;
- RootedAsync, the same paper's asynchronous algorithm, run agent by agent;
- RootedDisp, the rooted HEO-DFS of Sudo et al.;
- GeneralDisp, the general HEO-DFS of Sudo et al. with the Zombie method, for
  agents starting on any nodes.

The simulator also supports rendezvous of two labelled agents in a
tree, after Dessmark et al. (see [docs/rendezvous.md](docs/rendezvous.md)), and
a maximal independent set by agents from a rooted start, after Chand, Molla and
Sivasubramaniam (see [docs/mis.md](docs/mis.md)), and the same paper's arbitrary
start, `mis-general` (see [docs/mis-general.md](docs/mis-general.md)).

For [BFS tree construction](docs/bfs-tree.md), use `bfs-tree` with a known root or `leader-election-bfs` to elect one first. Both start with one agent per node (`--placement dispersed`). The [MIS algorithm](docs/mis.md) starts all agents at one node (`--placement single:0`). In all three modes, set the agent count equal to the node count, as for `mis-general`, which takes any placement.

Native experiments and browser playback execute the same authoritative
Rust algorithms. The repository is Rust end to end: simulation core, native
CLI, browser application, and development server. The production browser is client-only Rust/WebAssembly in a
Web Worker with Canvas 2D rendering—no Python, Pyodide, NetworkX, Cytoscape,
CDN, or application backend.

> Drop-and-Freeze and Help-by-Scouts are **legacy baselines**: they preserve the
> behavior of the historical Python files they replaced. Their names and
> transitions are not literal ports of the algorithms in Sudo et al.,
> *Near-linear Time Dispersion of Mobile Agents*. Read
> [the behavior specification](docs/behavior-spec.md) before relating empirical
> results to that paper's assumptions or theorems. CSV rows mark them with
> `algorithm_kind = legacy_baseline`.
>
> P1Tree is different in kind: it is written from Pattanayak et al., *Optimal
> Dispersion Under Asynchrony*, and implements that paper's Definition 1,
> Algorithm 2, the parallel probe (Section 4.2), vacating (Section 4.1) and
> retrace (Section 5.1). It is not yet the whole of `RootedAsync()`: it runs
> under the repository's synchronous scheduler, it takes a scout's empty-or-
> vacated conclusion from the ownership index rather than deriving it locally
> through rules (R1)-(R3), and it accepts only a rooted start. Its round counts
> are therefore not the paper's `O(k)` epoch bound. See
> [docs/p1tree.md](docs/p1tree.md).
>
> RootedDisp is also written from its paper: Section 3 and Algorithm 1 of Sudo
> et al., *Near-linear Time Dispersion of Mobile Agents*, the rooted HEO-DFS in
> which settlers found by a probe come back as helpers so the probers double.
> Every synchronous step is committed through `ccm_core::apply_move_intents`,
> and its `rounds` column counts the paper's time steps. It accepts only a rooted
> start. See [docs/rooted-disp.md](docs/rooted-disp.md) for the time model, the
> decisions taken where Algorithm 1 leaves a choice, and two worked traces.
>
> GeneralDisp is Section 4 and Algorithms 2–5 of the same paper. Agents may
> start on any nodes. Each group runs its own HEO-DFS in a twelve-slot unit, and
> beaten leaders become zombies that chase the stronger group. Its `rounds`
> column counts the paper's time steps, slots in which nobody moves included,
> and `ccm transitions` lists every role change and merge of a run. See
> [docs/general-disp.md](docs/general-disp.md) for the slot schedule, how its
> probing differs from RootedDisp, and two hand traces.

## Quick start: native research runs

Install stable Rust, then build the optimized CLI:

```sh
rustup target add wasm32-unknown-unknown
cargo build --release -p ccm-cli
```

Run one deterministic experiment and emit CSV:

```sh
./target/release/ccm run \
  --algorithm drop-and-freeze \
  --graph path --nodes 100 --agents 80 \
  --ports canonical --placement single:0 \
  --seed 42 --round-limit 10000
```

Run a Cartesian sweep in parallel; output order remains deterministic:

```sh
./target/release/ccm sweep \
  --algorithm help-by-scouts \
  --graph tree:2 \
  --nodes 100,200,400 --agents 50,100 \
  --seeds 1,2,3,4,5 --ports adversarial \
  --placement single:0 --workers 8 > results.csv
```

Available graph families are `path`, `cycle`, `star`, `complete`,
`tree[:branching]`, `grid[:columns]`, `random-connected:extra-edges`, and
`random-bounded:max-degree`. Port policies are `canonical`, `random`, and
`adversarial`; the library also accepts explicit reciprocal port tables.
The browser additionally offers a seeded `random` connected graph built from
a random spanning tree plus reproducible extra edges.
Placements are rooted (`single[:node]`), `uniform:K`, `clustered:n,n`, or
`explicit:n,n`.

For archival runs, compile the commit into every result row:

```sh
CCM_GIT_COMMIT="$(git rev-parse HEAD)" cargo build --release -p ccm-cli
```

CSV contains one row per run with full configuration, starts, termination,
logical rounds, traversals, probes, settlements, algorithm-specific counters,
maxima, and logical memory. Wall-clock runtime is never substituted for an
algorithmic complexity counter. See [experiments/README.md](experiments/README.md)
and [docs/complexity-metrics.md](docs/complexity-metrics.md).

## Quick start: browser visualization

Install the bindings generator version pinned by `ccm-wasm`, build the package,
and serve the repository:

```sh
cargo install wasm-bindgen-cli --version 0.2.100 --locked
./scripts/build-wasm.sh
cargo run -p ccm-serve
```

Open <http://127.0.0.1:8000>. The UI supports all four algorithms, deterministic
graphs and placement, full/off/bounded traces, run/cancel, timeline playback,
filters, canonical local port labels, node tooltips with agent positions,
JSON import/export, responsive controls, and light/dark themes. Random graphs
use a deterministic spring layout that is cached across playback frames.
Port badges are drawn for sparse views where they remain legible; the complete
canonical `port→neighbor` table is always available in each node tooltip. Imported
executions are validated for graph and agent-state invariants before rendering.
Full tracing is for small simulations. The UI automatically uses bounded trace
and reduced visual detail for large cases; 10,000 agents is an upper-bound
engineering mode, not the normal playback target.

`scripts/build-wasm.sh` replaces the single package in `wasm/web` and writes a
content-derived `manifest.json`. The page and worker load both generated modules
and their `.wasm` binaries with that build ID, preventing mixed cached builds
without accumulating manually numbered package directories.

## Dashboard

[`dashboard.html`](dashboard.html), linked from the simulator's header, answers a
different question from the simulator: not what one execution looks like, but how
the cost of dispersion grows. Pick one algorithm and a cost counter — rounds,
agent moves or port probes — give an agent range and a set of graph classes, and
it runs one traced-off simulation per (class, agent count) pair in the worker and
plots one line per class, with a table of the same numbers and a CSV export.

Every agent starts at node 0, so the classes are compared on the same placement;
P1Tree requires that rooted start in any case. A run that hits its round limit
did not disperse, so its point is drawn hollow and its table cell marked: that
number is a floor, not a cost.

`ccm-serve` is a dependency-free static file server in this workspace. The page
loads ES modules, spawns a Web Worker, and instantiates WASM, none of which work
from `file://`, so the app has to be served over HTTP; `ccm-serve` makes that a
`cargo run` rather than a second toolchain. It binds loopback only and is a
development tool, not a production server. Use `--port` and `--root` to change
where it listens and what it serves.

## Tests and verification

Run the complete Rust suite and strict lints:

```sh
cargo fmt --all --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo check -p ccm-wasm --target wasm32-unknown-unknown
cargo check -p ccm-web --target wasm32-unknown-unknown
```

CI runs exactly these on every push and pull request, and additionally rebuilds
`wasm/web` and fails if the result differs from what is committed. That check
matters because GitHub Pages serves the committed package directly: without it,
a forgotten `./scripts/build-wasm.sh` ships stale code with no error anywhere.

## Engineering benchmark

On the recorded Apple Silicon environment, rooted path cases with `n = k`
showed median speedups of 16.89×–26.78× for Drop-and-Freeze and
1,109.85×–5,176.19× for Help-by-Scouts at sizes 25–100. Every sample had an
equal final-position checksum. The legacy path necessarily recorded full
snapshot history while optimized Rust uses `NoTrace`; this was a research
throughput comparison, not an algorithmic-complexity result or equal-tracing
microbenchmark. Method, dispersion, caveats, and raw CSV are in
[docs/benchmarks.md](docs/benchmarks.md).

This measurement is archival. The Python implementation it compared against has
been removed from the repository, so it is no longer reproducible from this
tree; it is retained as the record of why the migration was undertaken.

## Workspace map

- `ccm-core`: dense IDs, reciprocal port graph, deterministic RNG, indexes,
  termination, metrics, and scheduler primitives.
- `ccm-algorithms`: the six algorithms, one module each:
  `drop_and_freeze`, `help_by_scouts`, `p1tree` (P1Tree dispersion, from
  Pattanayak et al.; see [docs/p1tree.md](docs/p1tree.md)), `rooted_async`
  (the same paper's asynchronous `RootedAsync`, agent by agent; see
  [docs/2507.01298-optimal-dispersion-under-asynchrony/](docs/2507.01298-optimal-dispersion-under-asynchrony/)),
  `rooted_disp` (RootedDisp, from Sudo et al.; see
  [docs/rooted-disp.md](docs/rooted-disp.md)), `general_disp` (GeneralDisp,
  from Sudo et al.; see [docs/general-disp.md](docs/general-disp.md)) and
  `rendezvous` (two agents meeting in a tree, from Dessmark et al.; see
  [docs/rendezvous.md](docs/rendezvous.md)) and `mis` (a maximal independent
  set by agents, from Chand et al.; see [docs/mis.md](docs/mis.md)) with its
  arbitrary start `mis_general` (see [docs/mis-general.md](docs/mis-general.md)). Their tests live in
  `ccm-experiments/tests`.

All documentation is indexed in [docs/README.md](docs/README.md). For how each
algorithm actually runs, [`docs.html`](docs.html) — linked from either app
page's header — has the six flowcharts as a page you can pan and zoom, where
clicking a box opens the source of the function it stands for. The same charts
in markdown are in [docs/algorithm-flowcharts.md](docs/algorithm-flowcharts.md)
has a flowchart per algorithm with the code of every function it names, pulled
from the crates so the two cannot drift. Read the flowcharts on GitHub: the copy
GitHub Pages serves does not render mermaid, and shows the diagram source
instead.
- `ccm-trace`: shared `NoTrace`, `FullTrace`, and deterministic bounded trace.
- `ccm-experiments`: graph/port/placement families and parallel sweeps.
- `ccm-cli`: native CSV command line.
- `ccm-compat`: validated typed import/export for the historical five-slot JSON
  mismatch.
- `ccm-wasm`: typed bindings and compact versioned binary render stream.
- `ccm-web`: Rust/web-sys controls, trace decoding, playback, import/export,
  responsive behavior, and Canvas 2D renderer.
- `index.html`, `web/` (vendored `kit/`, `settings.js`, `app.js`, `ccm.css`):
  the simulator's page, built on the shared Mobility Matters kit; `app.css` styles
  the dashboard and flowchart pages; `main.js` is the manifest-aware
  generated-module bootstrap and `worker.js` is the narrow, typed-array
  worker/WASM bridge. `node scripts/serve.mjs` serves it locally without caching;
  `scripts/{kit,tokens}-check.mjs` and `scripts/{ui,embed,responsive}-check.mjs`
  (headless Chrome) check the page.

See [architecture](docs/architecture.md),
[simulation model](docs/simulation-model.md), and
[migration notes](docs/migration.md) for the boundaries and compatibility
decisions.

## Known semantic limitation

The preserved Help-by-Scouts reference behavior is rooted. Its historical
multi-start path currently fails, and Rust intentionally records that case as
a parity test instead of silently inventing new semantics. The runner, the CLI
and the simulator therefore refuse Help-by-Scouts on a scattered placement, as
they refuse P1Tree and RootedDisp. For agents that start on several nodes, use
GeneralDisp, the separately specified general-dispersion algorithm
([docs/general-disp.md](docs/general-disp.md)).

## License

MIT
