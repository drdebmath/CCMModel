# MIS by agents, general start

`ccm_algorithms::mis_general` computes a **maximal independent set** (MIS) of an
anonymous graph with `n` agents that start on any nodes. It follows Chand, Molla
and Sivasubramaniam, *Run for Cover: Dominating Set via Mobile Agents*
([arXiv:2309.02200v1](https://arxiv.org/abs/2309.02200v1)), Section 4.2, with
`PROCEDURE_MYN` of Section 3.2, the DFS of Section 3.1 and the colouring rule of
Section 4.1. The rooted start is a separate algorithm, [mis.md](mis.md).

> **Where it lives.** The algorithm is
> `crates/ccm-algorithms/src/mis_general.rs`. The CLI accepts
> `--algorithm mis-general`; CSV rows carry `mis_general` and
> `algorithm_kind = paper`. The JSON field `mis_colours` lists each agent's
> colour in ID order. The browser adapter is selector 12, and the page's view is
> `crates/ccm-web/src/mis_general_view.rs`, under "Other tasks".

## The model

- The graph is simple, connected, undirected and anonymous, with `n` nodes,
  `m` edges and maximum degree `Δ`. Ports are numbered from 0.
- There are exactly `n` agents with distinct IDs. The agent with `AgentId` `i`
  has the paper ID `i + 1`, written in `b = ⌊log₂ n⌋ + 1` bits. Agents
  communicate only with agents on their node. Nodes have no memory.
- **Knowledge.** Agents know `n`, `Δ` and `ℓ`, the number of distinct start
  nodes.
- Time is synchronous.
- **Start.** Any placement: `single`, `clustered`, `uniform`, `explicit` or
  `dispersed`.

## Phases

1. **Dispersion.** [GeneralDisp](general-disp.md) places one agent on every
   node. Its parent pointers form a forest.
2. **Hand-off** (no round). Every agent's node is its home; a leader still
   waiting counts as its node's agent. GeneralDisp stops at the first
   legitimate configuration, which can be right after its slot 11, before the
   leader that just moved records `parent` in slot 12. That leader takes the
   port it arrived by (`GeneralAgent::unrecorded_pin`).
3. **Initial downcast.** Every agent learns the ID of its tree's root, its
   `treelabel`.
4. **`ℓ` election phases**, each:
   - **MYN**: `b` blocks of `2Δ` rounds, ID bits rightmost first. An agent whose
     bit is 1 visits its ports in ascending order, out and back, and stays home
     for ports it does not have. It exchanges labels with the agent at home on
     the node it visits, and both take the smaller.
   - **Upcast**: `n − 1` hop windows. A window has a sub-slot for each ID bit,
     rightmost first, and value 1 then 0; the agents whose bit has that value
     visit their parent, out and back. The parent takes the child's label if it
     is smaller. Roots never visit. A child and its parent differ in some bit,
     so every child meets its parent at home at least once in each window.
   - **Downcast**: the same windows; the visiting child takes the parent's
     label.
5. **One DFS by `r*`**, the root whose ID is the smallest label. It walks by the
   cyclic port rule of [mis.md](mis.md#the-walk-section-31), rewrites each
   agent's parent pointer on the first visit and has it fix its colour. `r*` is
   black at once. An agent whose parent is black is grey at once; any other
   visits all its ports and is black if it finds no black neighbour. The only
   empty node is `r*`'s home, so an empty neighbour counts as black. The run
   ends when `r*` is home with every port there used.

A meeting uses the labels held at the start of the round.

## Time model

| Phase | Who moves | Rounds | Counter | Trace phase |
| --- | --- | --- | --- | --- |
| Dispersion | as GeneralDisp | `T_disp` | as GeneralDisp | GeneralDisp's |
| Initial downcast | agents with a parent | `(n − 1)·4b` | `probe_rounds`, `port_probes` | `CastDown` |
| MYN, per phase | agents whose bit is 1 | `b·2Δ` | `probe_rounds`, `port_probes` | `VisitOut`, `VisitBack` |
| Upcast, per phase | children whose bit has the sub-slot's value | `(n − 1)·4b` | `probe_rounds`, `port_probes` | `CastUp` |
| Downcast, per phase | the same | `(n − 1)·4b` | `probe_rounds`, `port_probes` | `CastDown` |
| DFS | `r*` | `4m − 2n + 2` | `movement_rounds`, `group_moves`, `backtracks` | `Movement` |
| Scans | one agent at a time, `r*` waits | `2·Σ δ(v)` | `probe_rounds`, `port_probes` | `ScanOut`, `ScanBack` |

Every round of a window or block counts, whether or not anyone moves. With
`n = 1` the run takes 0 rounds and the agent is black.

## Round bound

```
rounds ≤ T_disp + (n − 1)·4b + ℓ·(b·2Δ + 2·(n − 1)·4b) + (4m − 2n + 2) + (4m − 2·δ(r*))
```

- `T_disp` is GeneralDisp's own step count on the same input.
- The initial downcast and each phase have fixed lengths.
- The DFS crosses each of the `n − 1` tree edges twice and each of the
  `m − n + 1` other edges four times, `4m − 2n + 2` moves in every completed run.
- Each agent but `r*` scans at most once, at 2 rounds per port:
  at most `Σ 2δ(v) = 4m − 2δ(r*)`.

`mis_general::round_bound(graph, ℓ, T_disp, δ)` evaluates it, and
`MisGeneralStats` holds every term, so that the tests check each one. The
runner's default round limit uses GeneralDisp's default limit for `T_disp` and
the graph's minimum degree for `δ(r*)`, which is not known before the run.

The paper states `O(ℓ∆ log(λ) + nℓ + m)`. This implementation's election is
`O(ℓ·(Δ + n)·log n)`: moving a label one tree edge by ID-bit visits costs `4b`
rounds, not 1. Its dispersion time is GeneralDisp's, not the `O(m)` of the
paper's reference.

## Memory per agent

The table covers this module's own variables. `w(x)` is the number of bits
needed to write `x`, at least one.

| Variable | Bits |
| --- | --- |
| ID | `w(n)` |
| `n` (known) | `w(n)` |
| `Δ` (known) | `w(Δ)` |
| `ℓ` (known) | `w(n)` |
| `treelabel` | `w(n)` |
| `parent` (a port, or none at a root) | `w(Δ)` |
| `child` | `w(Δ)` |
| phase counter | `w(n)` |
| stage (downcast, MYN, upcast, DFS, scan) | 3 |
| step in the stage (MYN block or hop window) | `w(n)` |
| round in the step | `w(max(2Δ, 4b) − 1)` |
| colour (white, grey, black) | 2 |
| visited by the new DFS | 1 |
| DFS state (forward or backtrack) | 1 |
| colour bit of the node just left | 1 |
| leader flag | 1 |
| coloured count (`r*`) | `w(n)` |

The colour's fourth value, unused by white, grey and black, marks a scanning
agent that has seen a black neighbour, so the scan needs no extra row.
`memory_bits_per_agent(n, Δ)` sums these, which is `O(log n)` bits. The word
model uses one word per row, `MEMORY_WORDS_PER_AGENT = 17`. The CSV column
`peak_logical_memory_words` shows the larger of GeneralDisp's `14·n` and this
module's `17·n`. The CSV `memory_bits_per_agent` column is left empty.

## Departures from the paper

Page numbers are those of arXiv:2309.02200v1.

| # | The paper (Section 4.2) | This implementation | Effect | Decision |
| --- | --- | --- | --- | --- |
| 1 | Disperses with Kshemkalyani and Sharma, reference 13, in `O(m)` rounds (p. 12). | Disperses with `GeneralDisp`, `O(k log k · log τ)` steps. | Dispersion is slower on sparse graphs and faster on dense ones, and leaves a different forest. A run spends 2–17% of its rounds dispersing at 256 nodes, so the election dominates either way. | G2, G17 |
| 2 | Every agent waits `cn∆` rounds from the start before the election (p. 12). | The election starts in the round after `GeneralDisp` completes, found by the simulator. | No constant `c` covers `GeneralDisp`; agents do not detect the end of dispersion themselves. | G3 |
| 3 | A tree's `treelabel` is the ID of its smallest agent (p. 12). | A tree's label is its root's ID, learned by an initial downcast. | One more cast, `(n − 1)·4b` rounds; a unique leader is still elected. | G5 |
| 4 | `r*` is the agent holding the minimum `treelabel` (p. 12). | `r*` is the root of the tree with the smallest label. | The leader, and so which MIS results, can differ from the paper's; the MIS equals rooted `mis` started at `r*`'s node. | G5 |
| 5 | Leaves send labels to the root along parent pointers, the root waits `O(n)` rounds (p. 12); how agents that stay on their nodes carry a label is not given. | A label crosses one tree edge per hop window of ID-bit visits, `n − 1` windows of `4b` rounds per cast. | A cast costs `O(n log n)`, not `O(n)`: the election is `O(ℓ·(Δ + n)·log n)`. | G8 |
| 6 | `r*` first builds a new DFS, then the agents are coloured along it (pp. 12–13). | One walk rewrites the pointers and colours as it goes. | Fewer rounds; the same colouring rule, so the same colours. | G9, G20 |
| 7 | An agent scans its neighbours for a black agent (p. 13). | An empty neighbour counts as black. | A fix: the only empty node is `r*`'s home, and `r*` is black. Without this a neighbour of that node could turn black and the set would not be independent. | G9 |
| 8 | IDs in `[0, n^c]`, of `λ` bits (Theorem 3). | IDs `1..n`, of `b = ⌊log₂ n⌋ + 1` bits. | `λ = b`, so MYN takes `b·2Δ` rounds per phase. | model |

The paper leaves open how agents know `ℓ` (G6, G19), how MYN meetings exchange
labels (G7), and the colouring details, taken from the rooted version
([mis.md](mis.md), D4); this implementation fixes each as its decision says.

## Agreed decisions

| # | Decision |
| --- | --- |
| G1 | A new algorithm: `Algorithm::MisGeneral`, `mis_general.rs`, CLI `mis-general`, CSV and settings key `mis_general`, kind `paper`, WASM selector 12, parity engine `mis-general`. The rooted `mis` is unchanged. The output is `AgentOutput::Mis`. |
| G2 | **Substitution.** The paper disperses with Kshemkalyani and Sharma (OPODIS 2021), its reference 13. This uses the repository's `GeneralDisp` (Sudo et al.), with `k = n`. |
| G3 | The election starts in the round after GeneralDisp completes. **Simplification:** the paper's wait of `cn∆` rounds is not used, since no constant `c` covers GeneralDisp on low-degree graphs. A final waiting leader counts as its node's agent. |
| G4 | The trees are GeneralDisp's final parent-pointer forest; an agent with no parent is a root. |
| G5 | **Departure:** a tree's label is its root's ID, learned by an initial downcast, not its smallest agent's ID. `r*` is the root of the tree with the smallest final label. |
| G6 | Agents know `ℓ` and run exactly `ℓ` phases; they also know `n` and `Δ`. Labels that differ after `ℓ` phases are an error. |
| G7 | Each phase is MYN, upcast, downcast. MYN reads `b` bits rightmost first, `2Δ` rounds per bit; an exchange is with the agent at home only, and a lower label is adopted at once. Meetings in one round use the labels from its start. Any agent at home counts, including a bit-1 agent with no port for that round. |
| G8 | Upcast and downcast are ID-bit visits to the parent: `n − 1` hop windows of `4b` rounds each. |
| G9 | **Departure:** `r*` walks one DFS from its node that colours as it goes, not a DFS and then a colouring pass, with the rooted version's port rule. `r*` is black at once; a black parent gives grey at once; otherwise the agent alone visits all its ports. **Fix to the paper:** an empty neighbour counts as black. It can only be `r*`'s home, and without this the set would not be independent. |
| G10 | `k` must equal `n`; any placement, `ℓ = 1` (the full pipeline) to `ℓ = n`. Refused: an empty graph, no agents, `k ≠ n`, a start outside the graph, a disconnected graph, and non-classic assumption axes (the runner's preflight). Module messages pass through `RunError::Message`. |
| G11 | The bound above, asserted term by term; it is also the default round limit, with GeneralDisp's default limit for `T_disp`. |
| G12 | The trace keeps GeneralDisp's phases, uses `VisitOut`/`VisitBack` for MYN, adds `CastUp` and `CastDown`, and uses `Movement`, `ScanOut` and `ScanBack` for the DFS. It reuses the message, minimum and tree-edge events; no new event or output kind. |
| G13 | Counters: dispersion as GeneralDisp; MYN, casts and scans as `probe_rounds` and `port_probes`; the DFS as `movement_rounds` and `backtracks`, a bounce counting as a backtrack; `settlements = n`, each final waiting leader counted at the hand-off. A typed `memory_bits_per_agent` with the table above. |
| G14 | `--json` writes `mis_colours` for these rows too; the CSV schema is unchanged, and golden rows are appended after the existing ones. |
| G15 | In the browser: a simulator page with its own view module, under "Other tasks", agents locked to nodes, placement free, a caption per phase and `r*` marked. Not in the dashboard or Compare, and no preset. |
| G16 | No hand-trace test. Tests check the MIS from the graph, one agent per node, the bound, the leader, agreement of labels, determinism, the round limit, refusals and the memory table, with `mis` rooted at `r*`'s node as a reference for the colours. |
| G17 | The last mover's parent pointer is completed at the hand-off from its arrival port. GeneralDisp's behaviour is unchanged. |
| G18 | `tests/mis_general_forest.rs` asserts the completed pointers. |
| G19 | Exactly `ℓ` phases. That `ℓ` phases suffice after GeneralDisp is **measured, not proved**: over the corpus of `tests/mis_general_forest.rs` the smallest label's tree is never more than `ℓ` trees from another. Some runs need all `ℓ`. |
| G20 | `r*` completes the whole DFS: the run ends when it is back home with every port there used, so every node ends with one agent. |
| G21 | Memory covers only this module's own variables; the CSV column shows the larger of GeneralDisp's words and these. |
| G22 | The default round limit uses the graph's minimum degree in place of `δ(r*)`. |

## Not implemented

- Section 5 of the paper (the approximation).
- The arbitrary start of Pattanayak et al. 2024, *Maximal Independent Set via
  Mobile Agents*.
- Termination detection by the agents themselves: GeneralDisp's end is found by
  the simulator ([general-disp.md](general-disp.md)).
- A hand trace (G16).
