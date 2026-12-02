# CCMModel Feature, Assumption & Visual Plan

*Centralized master plan: `/Users/debasish/Research/lean-hub/builds/simulator-master-plan.md` · Visual design plan (Fable): `/Users/debasish/Research/lean-hub/builds/simulator-visual-design-plan.md`.*

## Current Status & Sync
- **Local vs `origin/main`:** Local (`ba7673c`) is 1 ahead and 84 behind `origin/main` (`0755cf0`, which already includes `RootedDisp`, `GeneralDisp`, `RootedAsync`, `LeaderElection`, `Rendezvous`, shared `ccm-algorithms`). Reconcile `ba7673c` against `origin/main`, fast-forward/rebase, and rebuild `target/release/ccm` (prereq **P3**).
- **Open PRs:** None.

## Target Structure Alignment
- Already follows the Rust workspace pattern (`ccm-core`, `ccm-algorithms`, `ccm-cli`, `ccm-wasm`, `ccm-web`, `ccm-experiments`).
- Add JSON output mode (`--format json`) to `ccm-cli` alongside CSV for richer MCP inspection (traces, per-agent states, rule firing).
- Vendor `web/kit/` from `LCMmodel` with `scripts/kit-check.mjs` + headless Chrome page checks in CI.

## Missing Mobility Matters Assumptions (`mobile-agents-on-graphs`)
Tracked as MCP `sim_tasks` (`simulator="ccm"`):
1. **`topology:grid,hypercube,bipartite,tree`** — Add native `Grid`, `Hypercube`, `Bipartite`, and `BalancedTree` to `ccm-core::GraphModel` & CLI.
2. **`dynamics:temporal,1-interval`** — Time-varying edge schedules (1-interval connected & general temporal graphs) in `ccm-core`.
3. **`direction:directed`** — Directed port-labelled graph support (separate in-ports & out-ports).
4. **`faults:crash,byzantine`** — Crash, weak-Byzantine, and strong-Byzantine agent faults in `ccm-core`.
5. **`communication:none,h-hop,global` & `node-memory:whiteboard`** — Configurable communication range (`none`, `local`, `h-hop`, `global`) and bounded per-node whiteboards.
6. **`ids:anonymous,homonymous`, `node-ids:labelled`, `count:any`** — Relax `agents <= nodes` for non-dispersion protocols, add anonymous/homonymous agent IDs and labelled nodes.
7. **`algorithm:randomized`** — Seeded per-agent RNG hooks for randomized graph protocols.

**Status (S#13–S#19 implemented):** `ccm-core` has `EdgeDynamics`/`Snapshot`, `EdgeDirection` (directed `PortGraph`), `FaultModel`/`FaultReport`, `CommunicationModel`, `NodeMemoryModel`/`Whiteboards`, `AgentIdModel`/`NodeIdModel`, `AgentRng`, and `ModelAssumptions` (all axes, default = classic model); `ccm-experiments` adds `GraphFamily::{Hypercube, Bipartite, BalancedTree}`, `generate_directed_graph` and `RunRequest.assumptions`; `ccm-algorithms::random_walk_disp` is the reference randomized algorithm honouring every axis; the other algorithms refuse non-default axes. `ccm-cli` flags: `--graph hypercube|bipartite[:L]|balanced-tree[:B]`, `--dynamics static|1-interval|periodic:K`, `--direction undirected|directed`, `--faults none|crash:F|weak-byzantine:F|strong-byzantine:F`, `--comm none|local|h-hop:H|global`, `--whiteboard none|bits:B`, `--agent-ids`, `--node-ids`, `--allow-crowded`, `--algorithm random-walk-disp`. The CSV schema is unchanged (frozen by the golden sweep); the axes and fault counts are in the `--json` output.

**Audit fixes (2 Dec 2026).** `random_walk_disp` completes a crowded run only when every non-crashed honest agent is settled and no node holds more than `ceil(k/n)` (a node counts its settlers locally, or in a whiteboard counter of `bit_length(ceil(k/n))` bits); a crashed settler drops its live claim (its whiteboard mark stays); weak and strong Byzantine agents differ without whiteboards (true ID versus forged lowest ID) and strong ones corrupt any whiteboard bit; `communication: none` senses occupancy (no whiteboard needed, `k = 1` runs); whiteboard turn order is visible ID, then each agent's own random ticket; `h-hop`/`global` relay only through nodes that host an agent, over edges present that round and in their direction. `1-interval` on a directed graph keeps a strongly connected snapshot (`Snapshot::is_strongly_connected`, `EdgeDynamics::validate_graph`). `Whiteboards::{write,read}_bits` refuse widths over 64 and overflowing ranges. Native graph/placement budgets (`MAX_NODES`, `MAX_EDGES`, `MAX_AGENTS`), `O(log deg)` reciprocal-port lookup, a shared `preflight` for `ccm validate` and `ccm run`, and browser parity: edge budget, capped replay that keeps the final frame, `random_walk` sweeps through `WalkSimulation` with replay off, an explicit round limit honoured, `balanced_tree` (perfect sizes) and `bipartiteLeft`, crowded exports re-import, and the comm halo follows the active snapshot.

## Visual Plan (Fable Tasks C1–C7, aligned to LCMmodel)
**Status (C1–C7 / S#47–S#52 implemented):** `web/kit/` is vendored from `LCMmodel` (SHA-256 parity checked by `scripts/kit-check.mjs`; tokens by `scripts/tokens-check.mjs`). `index.html` is the kit's canvas-first shell, `web/settings.js` is the declarative settings schema (Setup / Model / View, locks per algorithm), `web/app.js` wires settings, transport, inspector, 4-beat turn captions, shareable links, `?embed` + `mm:*` messages and the export menu to the Rust canvas, and `ccm-web` draws token-coloured marks for whiteboards, communication range, directed edges, absent edges, faults and identity models. Headless-Chrome checks: `scripts/ui-check.mjs`, `scripts/embed-check.mjs`, `scripts/responsive-check.mjs` (run in CI). `node scripts/serve.mjs` serves the repository without caching for local work.

- **C1–C2:** Vendor `web/kit/{tokens.css,icons.js}`, adopt `system → light → dark` (`ccm-theme`), recolour unsettled agents to `--s-idle` (blue, not red), adopt LCM toolbar + `#timeline` + unified shortcuts.
- **C3–C4:** Declarative `web/settings.js` via `settings-kit.js` grouped by Mobility Matters axes (with algorithm-locked fields); `#inspector` + per-turn 4-beat playback (`who / look / decide / move`).
- **C5–C7:** Shareable links, `?embed`, `mm:*` messages, export menu (`PNG/JSON/CSV/link/embed`); headless Chrome page checks (`C6`); visual marks for new graph axes (whiteboard badges, F2F brackets, directed arrowheads, temporal dotted edges + presence strip, fault glyphs).
