# MIS by agents

`ccm_algorithms::mis` computes a **maximal independent set** (MIS) of an
anonymous graph with `n` agents that start together on one node. The agents
walk the graph depth first, one settles on every new node, and each settler
fixes a colour: black agents stand on a maximal independent set, grey agents
each have a black neighbour. It follows Chand, Molla and Sivasubramaniam,
*Run for Cover: Dominating Set via Mobile Agents*
([arXiv:2309.02200v1](https://arxiv.org/abs/2309.02200v1)), Section 4.1 and
Algorithm 2, on the DFS Traversal Protocol of Section 3.1. Theorem 2 of the
paper states that the black set is an MIS.

> **Where it lives.** The algorithm is `crates/ccm-algorithms/src/mis.rs`. The
> CLI accepts `--algorithm mis`; CSV rows carry `mis` and
> `algorithm_kind = paper`. The JSON field `mis_colours` lists each agent’s colour in ID order. The browser view shows the walk and the scans.

Like leader election, the result is not only where the agents end: each agent
also has an **output**, here its colour. `AgentOutput::Mis { colour }` carries
it, with `MisColour::Black` and `MisColour::Grey`. White, the paper's third
colour, means "not yet decided", is internal, and is never an output.

## The model

- The graph is simple, connected, undirected and anonymous, with `n` nodes,
  `m` edges and maximum degree `Δ`. Ports are numbered from 0 (the paper
  counts from 1; paper port `p` is `PortId(p − 1)`).
- There are exactly `n` agents with distinct IDs. The agent with `AgentId` `i`
  has the paper ID `i + 1`. Agents communicate only with agents on their node.
  Nodes have no memory. Agents know no graph parameter.
- Time is synchronous, as in [rooted-disp.md](rooted-disp.md#the-model).
- **Start.** Rooted: every agent on one node, any node (CLI
  `--placement single` or `single:N`). The arbitrary start of the paper's
  Section 4.2 is a separate algorithm, [mis-general.md](mis-general.md).

## The walk (Section 3.1)

Each settled agent stores `parent`, the port it entered by, and `child`, the
last port the group took out of its node. The walking group holds the same
`state` (forward or backtrack) and the port last used.

At a node `w` the next port is `(p + 1) mod δ(w)`, where `p` is the last port
used at `w`. On a fresh forward arrival `p` is the entry port; on a backtrack
`p` is the `child` stored by the settler at `w`.

| The group arrives at `w` ... | It does |
| --- | --- |
| forward, `w` empty | The smallest ID in the group settles with `parent` = entry port. The next port is taken as above and stored as `child`. If it equals `parent`, the group backtracks through it; otherwise it goes forward. |
| forward, `w` settled | The node was visited. The group switches to backtrack and leaves by the entry port (a **bounce**). |
| backtrack, `w` settled | The next port is taken as above and stored as `child`. If it is not the settler's `parent`, the group goes forward through it; otherwise it stays in backtrack and leaves through `parent`. |

The root has no parent. The group leaves it by port 0 (the paper's "minimum
port, 1") and the root's settler stores `child = 0`. If the group has used every
port at the root and agents are still walking, the run stops with an internal
error (`MisError::RootExhausted`), as `RootedDisp` does.

Every port at a node is used in cyclic order from the one after the entry port,
once each, so every edge is crossed at most twice from each end.

## The colouring step (Algorithm 2)

When a settler `s` settles at `v`:

- the root's settler is black at once: no scan and no round;
- the group carries one bit, the colour of the settler on the node it just
  left (the settler's parent). If that is black, `s` turns grey at once and the
  group goes on in the next round;
- otherwise `s` alone visits **every** one of its `δ(v)` ports, in ascending
  port order, out and back: 2 rounds per port, `2·δ(v)` rounds in all, the
  parent's port included, with no early stop. `s` turns black if no visited
  neighbour holds a black agent, else grey. An empty neighbour counts as not
  black. The group waits at `v` until `s` is home and resumes the round after.

Nothing else moves during a scan, so scanning the ports in ascending order
changes neither the outcome nor the round count.

## Time model

| Step | Who moves | Rounds | Counter |
| --- | --- | --- | --- |
| Group crosses an edge, forward | the whole walking group | 1 | `movement_rounds`, `group_moves` |
| Group backtracks or bounces | the whole walking group | 1 | `movement_rounds`, `group_moves`, `backtracks` |
| Settling | none (local computation) | 0 | `settlements` |
| Scanner goes out through one port | the scanner | 1 | `probe_rounds`, `port_probes`, `probe_out_traversals` |
| Scanner comes back | the scanner | 1 | `probe_rounds`, `probe_back_traversals` |

The run ends in the round the last colour is fixed: the last scan's return
round, or the arrival round if the last settler's parent was black. For
`n = 1` the run takes 0 rounds and the one agent is black.

## Round bound

Section 3.1 bounds the walk by `4(m − n + 1) + 2(n − 1)`. **That is
`4m − 2n + 2`.** The paper's text writes `4m + 2n − 2`, which does not add its
own terms; this module uses the sum as written, `4m − 2n + 2`. Scanning adds
`2·δ(v)` for each non-root node `v`, at most `Σ 2δ(v) = 4m − 2δ(root)`.
`ccm_algorithms::mis::round_bound(graph, root)` returns

```
8m − 2n + 2 − 2·δ(root)
```

and the tests assert `rounds ≤` that bound on every graph family. The exact
identity `rounds = group_move_rounds + 2·Σ δ(v)` over the scanned nodes holds
in every run (`MisStats`). The runner's default round limit, when none is set,
is exactly this bound.

## Memory per agent

| Variable | Bits |
| --- | --- |
| ID | `⌊log₂ n⌋ + 1` |
| `settled` | 1 |
| `state` (forward or backtrack) | 1 |
| `parent` (a port, or none at the root) | `⌊log₂ Δ⌋ + 1` |
| `child` | `⌊log₂ Δ⌋ + 1` |
| `colour` (white, grey, black) | 2 |
| colour bit of the node just left | 1 |
| scan cursor (a port, out or back) | `⌊log₂ Δ⌋ + 1` and 1 |

`memory_bits_per_agent(n, Δ)` sums these, each width at least one bit. That is
`O(log n)` bits, as the paper states. The word model uses
`MEMORY_WORDS_PER_AGENT = 8` words per agent. The CSV `memory_bits_per_agent`
column is left empty, as for leader election.

## Agreed decisions

| # | Decision |
| --- | --- |
| D1 | Port order is cyclic, as Section 3.1 says: the next port is `(p + 1) mod δ`, with the formula unchanged on 0-based ports. When it equals the settler's parent port the group backtracks through it. The paper's "If child = ri.parent" is read as `r_{i+1}.parent`, the settler at `w`. The paper omits the backtrack else-branch; here the group stays in backtrack and leaves through `child`, which is the parent. |
| D2 | A forward arrival at an occupied node bounces the group back through the entry port, and the bounce counts as a backtrack. |
| D3 | The smallest ID among the walking group settles at an empty node, with `parent` = entry port. Settling costs no round. |
| D4 | The group remembers the colour of the settler on the node it left. Parent black: grey at once. Otherwise the new settler alone visits all `δ(v)` ports, `2·δ(v)` rounds. An empty neighbour is not black. |
| D5 | The smallest ID settles at the root and is black at once, with no scan and no round. |
| D6 | The run ends in the round the last colour is fixed. `n = 1` takes 0 rounds. |
| D7 | The bound is `4m − 2n + 2` for the walk (the paper's `4m + 2n − 2` mis-adds) plus `2·δ(v)` per scanned non-root node: rounds `≤ 8m − 2n + 2 − 2·δ(root)`. |
| D8 | No hand-trace test yet; it waits for the example graph of the problem page. |
| D9 | Names: `Algorithm::Mis`, `mis.rs`, CLI and CSV `mis`, `AgentOutput::Mis { colour: MisColour }`. Rooted only, on any node. |
| D10 | Memory is reported as in leader election: a words constant and a typed `memory_bits_per_agent`, matching the table above. |
| D11 | Counters follow `RootedDisp` and leader election: group steps are `movement_rounds`, scan steps `probe_rounds`, scan visits `port_probes`, a bounce is a backtrack, `settlements = n`. |
| D12 | The default round limit is exactly the bound above. |
| D13 | Refusals: non-classic assumption axes (generic runner refusal); in the module, an empty graph, no agents, agents ≠ nodes, a start outside the graph, a start that is not rooted, a disconnected graph. The runner passes the module's messages through `RunError::Message`. |
| D14 | `--json` adds an MIS-only `mis_colours` field. The CSV schema is unchanged. |
| D15 | The WASM parity script runs five MIS cases (path 12, grid:4 16, random-connected:9 20, tree:3 13, complete 8; agents = nodes, one start node), compares the colours, and has one agents ≠ nodes refusal whose message matches native exactly. |
| D16 | The trace has `Phase::ScanOut` and `Phase::ScanBack`, and reuses `TreeEdgeAdded`, which only the MIS playback decodes. Output colour codes on the page: 1 black, 0 grey, −1 undecided. New theme tokens `--n-mis-black` and `--n-mis-grey`, light and dark. |
| D17 | On the page MIS is under "Other tasks", the agent count is locked to the node count and the placement to node 0. It is not in the Compare panel and has no preset. The dashboard offers it, with one graph per point of `n` nodes and one agent per node. |
| D18 | The root `README.md` lists it, and `docs/README.md` links this note. `PLAN.md` and `architecture.md` are untouched. |

## Not implemented

- Section 3.2 (`PROCEDURE_MYN`) and Section 4.2 (the multi-source start) are
  not part of `mis`; [mis-general.md](mis-general.md) implements them.
- Section 5 (the approximation).
- The arbitrary start of Pattanayak et al. 2024, *Maximal Independent Set via
  Mobile Agents*.
- The minimal dominating set that the same walk yields (a spare task).
- Termination detection by the agents themselves: the simulator stops when the
  last colour is fixed.
- A hand trace of the problem page's example graph (pending).
