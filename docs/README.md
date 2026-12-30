# Documentation

Start here.

## How the algorithms work

- **[The interactive flowcharts](https://drdebmath.github.io/CCMModel/docs.html)** —
  the same charts as a page you can pan and zoom, where clicking any box
  opens the source of the function it stands for. Served alongside the
  simulator; also reachable from either app page's header.
- **[algorithm-flowcharts.md](algorithm-flowcharts.md)** — one flowchart per
  algorithm, with the source of every function each chart names. The best place
  to start if you want to know what actually runs.
- [p1tree.md](p1tree.md) — P1Tree dispersion, implemented from Pattanayak,
  Kshemkalyani, Kumar, Molla and Sharma, *Optimal Dispersion Under Asynchrony*.
  What is implemented, what is not, and the two places where the pseudocode
  needs reading alongside the proofs.
- [2507.01298-optimal-dispersion-under-asynchrony/](2507.01298-optimal-dispersion-under-asynchrony/) — `RootedAsync`, the asynchronous
  algorithm of the same paper, with every agent acting only on what it can see
  at its node. How it is modelled, the eleven places the pseudocode needed
  repair (two found by the simulator checking itself), and measurements.
- [rooted-disp.md](rooted-disp.md) — RootedDisp, the rooted HEO-DFS of Sudo et
  al., *Near-linear Time Dispersion of Mobile Agents*: its time steps, the
  decisions taken where Algorithm 1 leaves a choice, and two worked traces.
- [general-disp.md](general-disp.md) — GeneralDisp, the general HEO-DFS with
  the Zombie method from the same paper (Section 4, Algorithms 2–5). Covers:
  - the twelve-slot schedule, groups and roles;
  - how its probing differs from RootedDisp;
  - the decisions taken where the pseudocode leaves a choice;
  - the two-group and three-group hand traces.
- [leader-election.md](leader-election.md) — leader election by agents from
  a dispersed start, after Kshemkalyani et al., *Agent-based Leader Election,
  MST, and Beyond*: the ID-bit schedule that simulates message passing, the
  decisions taken where the paper leaves a choice, the per-agent output it
  adds, and the problem page's example traced round by round.
- [rendezvous.md](rendezvous.md) — rendezvous of two labelled agents in a
  tree, after Dessmark, Fraigniaud, Kowalski and Pelc, *Deterministic Rendezvous
  in Graphs*: the first algorithm here that is not a dispersion. The schedule,
  the decisions, the exact round limit, the memory count and two hand traces.
- [mis.md](mis.md) — maximal independent set by agents from a rooted start,
  after Chand, Molla and Sivasubramaniam, *Run for Cover: Dominating Set via
  Mobile Agents*, Section 4.1: a DFS group settles one agent per node and each
  settler turns black or grey. The time model, the decisions taken where the
  paper leaves a choice, the memory table and the counters.
- [mis-general.md](mis-general.md) — the same set from an arbitrary start
  (Section 4.2 of that paper): `GeneralDisp`, a leader election over its trees,
  then one colouring DFS. The agreed decisions, the round bound and the memory
  table.
- [bfs-tree.md](bfs-tree.md) — a BFS tree built by agents that stand one per
  node, from a known root, one layer per phase of `2Δ` rounds. Where the method
  comes from, the decisions taken where the sources leave a choice, and the
  problem page's example as a round-by-round trace. Written before the code.
- [behavior-spec.md](behavior-spec.md) — Drop-and-Freeze and Help-by-Scouts,
  as they behaved in the Python implementation the Rust ports preserve.
  **Archival**: it cites files this repository no longer contains.

## How to read the numbers

- [complexity-metrics.md](complexity-metrics.md) — what each counter in the CSV
  means and what it does not. Read before quoting any of them. **Archival** in
  the same sense as above.
- [benchmarks.md](benchmarks.md) — the Python-versus-Rust runtime measurement
  that motivated the migration. **Archival**: the implementation it compared
  against has been removed, so it is no longer reproducible from this tree.

Wall-clock time is never a complexity result. The counters are.

## How the repository fits together

- [architecture.md](architecture.md) — crate boundaries and what each one owns.
- [simulation-model.md](simulation-model.md) — the model the core implements:
  ports, agents, rounds, termination.
- [migration.md](migration.md) — how this became a Rust-only repository, and
  which compatibility decisions were deliberate.

## A note on the diagrams

There are two versions of the flowcharts, and they are generated from the same
crates by different means.

`algorithm-flowcharts.md` uses [mermaid](https://mermaid.js.org) blocks. GitHub
renders them inline; the copy GitHub Pages serves does not, and shows the
diagram source as a code block instead. Read that one here on GitHub.

`docs.html` draws its own SVG against the application's theme tokens, so it
follows the light/dark toggle and needs no renderer at all. That is the one to
open in a browser.
