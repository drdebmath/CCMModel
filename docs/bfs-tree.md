# BFS tree by agents

With `--json`, both BFS modes report `bfs_tree` in agent order. Each entry is `[depth, parent port, child count]`, with −1 for the root’s parent port. The field is null until all agents have decided.

`ccm_algorithms::bfs_tree` builds a breadth-first spanning tree with `n`
agents that stand one per node on an anonymous graph, from a known root, one
layer per **phase**. The problem page is
[BFS tree by agents](https://drdebmath.github.io/mobility-matters/problem/bfs-agents/)
on Mobility Matters, and this document is written from its algorithm and its
animation.

> **Where it lives.** The algorithm is `crates/ccm-algorithms/src/bfs_tree.rs`
> and its tests `crates/ccm-experiments/tests/bfs_tree.rs`. It reuses the
> dispersed start, the per-agent output and the elected leader that leader
> election added ([leader-election.md](leader-election.md)). The CLI accepts
> `--algorithm bfs-tree`, with ID 1 as the root, and
> `--algorithm leader-election-bfs`, which elects the root first; CSV rows carry
> `bfs_tree` or `leader_election_bfs`, `algorithm_kind = paper`, and the
> largest agent's bits in `memory_bits_per_agent`. The browser view shows the adopted edges and depths.

## Sources

The task names Chand, Kumar and Molla, *Computing Tree Structures in Anonymous
Graphs via Mobile Agents* ([arXiv:2506.19365](https://arxiv.org/abs/2506.19365)).
That paper's own BFS with a known root is a different algorithm, Algorithm 7,
which takes `O(m log λ)` rounds (Lemma 5.2; `λ` is the largest agent ID). The
`O(DΔ)` method used here is one it cites, from the same group's earlier
*Agent-driven BFS tree in anonymous graphs with applications* (NETYS 2024),
and describes in two sentences: "each level took `O(Δ)` rounds", and each agent
stores "a constant number of level-numbers, parent, ID, Δ". The NETYS paper is
not openly available, so the procedure below is the problem page's four steps
and its animation. Where neither says enough, the choice was agreed and is
recorded under [Agreed decisions](#agreed-decisions).

Algorithm 7 is not implemented. Neither is the paper's version without a known
root, which first builds an MST to choose one (Theorem 5.4).

## The model

From Section 2 of arXiv:2506.19365 and the problem page:

- The graph is simple, connected, undirected and anonymous, with `n` nodes and
  maximum degree `Δ`. Each node `v` labels its edges with local ports
  `0 … δ_v − 1`, as in the paper and everywhere in this repository. Nodes have
  no memory.
- There are `n` agents with distinct IDs. Agents communicate only with agents
  on the same node.
- Agents know `Δ`. They do not know the diameter `D`.
- Time is synchronous. In one **round** every agent sees the ID and state of
  each agent on its node and the port it arrived through, updates its own
  memory, and then either stays or moves along one edge. This is the step model
  of RootedDisp and leader election.
- **Start.** Dispersed: one agent per node, and that node is the agent's
  **home**. One agent, the **root**, is known: it starts with depth 0.

## The root

IDs follow leader election: agent `i` has the paper ID `i + 1`, so IDs are
`1 … n`. There are two modes.

- **Known root.** The root is the agent with ID 1, `AgentId(0)`. That is the
  agent leader election would elect, so both modes build the same tree.
- **Leader election, then BFS.** Leader election runs to its end, and the agent
  that finds itself the leader starts the BFS as the root in the next round.
  Every agent knows when the election ends, since it runs a number of rounds
  every agent can compute from `n` and `Δ`; in this mode the agents know `n`
  as well, because the election needs it. Total rounds are the election's plus
  the BFS's.

## One run

1. **Memory.** The root starts with depth 0; every other agent with no depth.
   Every agent's parent is none and its set of children empty.
2. **Phases.** Phase `d` (`d = 0, 1, …`) is the `2Δ` rounds
   `2Δd + 1 … 2Δ(d + 1)`. Its round `2j + 1` (`j = 0 … Δ − 1`) is an **out**
   round and its round `2j + 2` a **back** round:
   - an agent of depth `d` whose home has a port `j` leaves home through port
     `j` in the out round, and goes back through the port it arrived by in the
     back round. This is a **visit**;
   - every other agent stays home.
3. **Meeting.** At the start of the back round a visitor looks at the node it
   is visiting. The node's own agent is there unless it is itself visiting
   elsewhere this phase, which only an agent of depth `d` does. Other visitors
   are recognised by their depth `d` and ignored.
4. **Adoption.** If the node's own agent is at home and has no depth, it takes
   depth `d + 1`, its parent port is the port the visitor arrived through, and
   the visitor's home is its parent. If several visitors are there in that
   round, the one with the smallest ID is the parent. A visitor sees who is on
   the node, so it knows at once whether it is the parent; if it is, it records
   port `j` as a **child port**.
5. **First visit wins.** An agent that already has a depth ignores later
   visits, in this phase or any later one.
6. **The end.** An agent of depth `d` has visited every neighbour by the end of
   phase `d`, so its depth, parent and children are final and it halts.

Steps 3–5 involve no movement and take no round.

Why the depths are right: only depth-`d` agents move in phase `d`, and an agent
with no depth never leaves home, so every visit that could give a depth finds
the node's agent at home. A node at distance `d + 1` from the root has a
neighbour at distance `d`, which visits it in phase `d`; a node at distance
`d + 2` or more has no neighbour of depth `d`. So an agent takes depth `d + 1`
exactly when its distance from the root is `d + 1`, and following parents from
any agent reaches the root along a shortest path.

Two neighbours of the same depth may visit each other's homes in the same out
round. Both are away, so neither meets anyone. That changes nothing: both
already have a depth. The worked example has two such crossings.

## Time model

| Round of a phase | Who moves | Counted in |
| --- | --- | --- |
| out, `2j + 1` | every agent of depth `d` with a port `j`, through port `j` | `probe_rounds` |
| back, `2j + 2` | the same agents, back through their arrival port | `probe_rounds` |

As in leader election, **every round of a phase is counted, including rounds in
which nobody moves**: an agent counts rounds to know which phase it is in, and
the page charges `2Δ` rounds per phase.

The last agents to get a depth are those farthest from the root, at distance
`ecc`, the root's eccentricity. They visit in phase `ecc`, find nothing new and
halt, and the run ends. So a run from a dispersed start with a known root takes
exactly

```
T = (ecc + 1) · 2Δ  rounds,   ecc ≤ D,
```

which is the page's `O(DΔ)` with the constant written out:
`T ≤ 2Δ (D + 1)`. The tests check the exact count. The phase in which nobody
gets a depth, phase `ecc`, is the one the animation calls "Final: no new
depth".

`n = 1` is a single agent with no neighbours: `Δ = 0`, no rounds, and the
agent is the root of a one-node tree.

## Agreed decisions

Agreed on 20 November 2026.

| # | Decision | Agreed choice |
| --- | --- | --- |
| 1 | Two visitors reach a node without depth in **different** rounds of a phase | First visit wins. Visitors arriving in the **same** round are settled by the page's rule, the smallest ID. Every visitor sees who is there, so it knows at once whether it got the child. Waiting for the end of the phase would mean a further visit to tell the parent, more than the page's `2Δ` rounds per phase. In the animation, D takes depth 2 the moment agent 4 visits. |
| 2 | How agents know the BFS is finished | Each agent halts at the end of its own visiting phase, when its output is final. That is decided locally. The run ends at `(ecc + 1) · 2Δ` rounds, the animation's 18 on its example. The root does not learn when the whole tree is done; the NETYS paper adds a report to the root for that, and its mechanism is not published openly. |
| 3 | Children and memory | An agent stores its child ports as one bit per port of its home. Memory is reported as measured, `O(log n + Δ)` bits; see [Memory](#memory). |
| 4 | Order of work | This document first; the algorithm after PR #11 (leader election) is merged, since it needs the dispersed start, the per-agent output and the elected root. In known-root mode the root is the agent with ID 1. |
| 5 | Port order of the visits | `0, 1, …, δ − 1`, one per out round, as in leader election. The animation's visits follow its nodes' neighbours in order, which are canonical ports on nodes A–E = 0–4. |
| 6 | CSV schema | Unchanged, as for RootedDisp and leader election. The tree is on the typed result, the trace and the WASM output; the largest agent's memory goes in the existing `memory_bits_per_agent` column. |
| 7 | The two root modes in the CLI and the page | Two algorithms, agreed on 26 November 2026: `bfs-tree` (root ID 1) and `leader-election-bfs` (leader election first, then the BFS in one run), each with its own CSV label so sweeps can compare them. |

## Memory

What an agent keeps:

| Field | Bits |
| --- | --- |
| ID | `⌊log₂ n⌋ + 1` |
| depth, or none | `⌊log₂ n⌋ + 1` (a depth is at most `n − 1`) |
| parent port, or none | `⌈log₂ (Δ + 1)⌉` |
| child ports | `δ_v ≤ Δ`, one bit per port of its home |
| round counter within the phase, and the phase | `⌈log₂ 2Δ⌉ + ⌊log₂ n⌋ + 1` |
| `Δ` | `⌈log₂ (Δ + 1)⌉` |

That is `O(log n + Δ)` bits. Everything except the child ports is `O(log n)`
bits, which matches the NETYS paper's description and the `O(log n)` on the
problem page. The page also asks for each agent to know its children, and an
agent can have up to `Δ` of them, so storing them takes up to `Δ` bits. The
implementation reports each agent's measured bits on the typed result.

**For Sam:** is the `O(log n)` bound meant for depth and parent only, with the
children left implicit (as in arXiv:2506.19365's Algorithm 7, which stores no
child pointers)? Or should an agent store its children in some `O(log n)`
form? Until then the children are stored and the memory reported honestly.

## Per-agent output

Every agent ends knowing its depth, its parent port (none at the root) and its
child ports. The leaves are the agents with no child ports.

The per-agent output that leader election added gains a variant,
`AgentOutput::BfsTree { depth, parent, children }`, where `children` is how
many child ports the agent has. The ports themselves are on the typed result
(`BfsAgent::child_ports`), and each tree edge is in the trace as a
`TreeEdgeAdded` event with the ports at both ends, recorded in the round of the
adoption. An agent's output is recorded when it halts, at the end of its own
phase.

## Worked example

The problem page's animation. Nodes A–E are 0–4 here, and the edges are A–B,
A–C, B–C, B–D, C–E and D–E:

```
    B ──── D
   /│      │
  A │      │
   \│      │
    C ──── E
```

Δ = 3 (at B and C), so a phase is 6 rounds. The animation places agent 1 at A
(the root), 4 at B, 2 at C, 5 at D and 3 at E, an explicit placement
`0, 2, 4, 1, 3` in `AgentId` order. It shows no port numbers; its visits follow
canonical ports:

| Node | port 0 | port 1 | port 2 |
| --- | --- | --- | --- |
| A | B | C | — |
| B | A | C | D |
| C | A | B | E |
| D | B | E | — |
| E | C | D | — |

Round by round (`a: X→Y` is agent `a` stepping from X to Y):

| Round | Phase | | Moves | At the start of the back round |
| --- | --- | --- | --- | --- |
| 1 | 0 | out, port 0 | 1: A→B | |
| 2 | 0 | back | | 1 at B: agent 4 takes depth 1, parent A; A's child port 0 |
| 3 | 0 | out, port 1 | 1: A→C | |
| 4 | 0 | back | | 1 at C: agent 2 takes depth 1, parent A; A's child port 1 |
| 5–6 | 0 | port 2 | nobody (A has 2 ports) | |
| 7 | 1 | out, port 0 | 4: B→A, 2: C→A | |
| 8 | 1 | back | | 4 and 2 at A: agent 1 already has depth 0 |
| 9 | 1 | out, port 1 | 4: B→C, 2: C→B | |
| 10 | 1 | back | | they crossed: B's and C's agents are both away, no meeting |
| 11 | 1 | out, port 2 | 4: B→D, 2: C→E | |
| 12 | 1 | back | | 4 at D: agent 5 takes depth 2, parent B; 2 at E: agent 3 takes depth 2, parent C |
| 13 | 2 | out, port 0 | 5: D→B, 3: E→C | |
| 14 | 2 | back | | agents 4 and 2 already have depth 1 |
| 15 | 2 | out, port 1 | 5: D→E, 3: E→D | |
| 16 | 2 | back | | they crossed: no meeting |
| 17–18 | 2 | port 2 | nobody (D and E have 2 ports) | |

Agent 1 (depth 0) halts after round 6, agents 4 and 2 (depth 1) after round 12,
and agents 5 and 3 (depth 2) after round 18. The run takes 18 rounds,
`(ecc + 1) · 2Δ = 3 · 6`, and ends with:

| Agent | Home | Depth | Parent port | Child ports |
| --- | --- | --- | --- | --- |
| 1 | A | 0 | none | 0 (B), 1 (C) |
| 4 | B | 1 | 0 (A) | 2 (D) |
| 2 | C | 1 | 0 (A) | 2 (E) |
| 5 | D | 2 | 0 (B) | none |
| 3 | E | 2 | 0 (C) | none |

The tree edges are A–B, A–C, B–D and C–E, the animation's thick edges, and its
captions match phase for phase: "Phase 1: depth-1 agents 4, 2 visit",
"Phase 2: depth-2 agents 5, 3 visit". This example becomes the first test.

### The tie rule on a square

The example has no node that two visitors could claim. A square A–B–C–D–A with
the root, agent 1, at A, agent 3 at B, agent 4 at C and agent 2 at D shows both
cases. Phase 0 gives B and D depth 1.

- **Same round.** With canonical ports (B: 0→A, 1→C; D: 0→A, 1→C), agents 3
  and 2 both step to C in round 7. Agent 4 takes depth 2 with parent D, the
  smaller ID, and agent 2 records the child.
- **Different rounds.** If B's port 0 leads to C instead (B: 0→C, 1→A), agent 3
  reaches C in round 5, a round before agent 2 does. Agent 4 takes parent B;
  when agent 2 arrives in round 7, C already has a depth. The larger ID wins
  because it came first.

Either way agent 4's depth is 2; only the parent differs, and both are BFS
trees.

## Tests

From the task:

- Every agent's depth equals its shortest-path distance from the root, checked
  against a plain BFS in the test.
- Following parents always reaches the root; each parent's child port leads to
  an agent whose parent port leads back, and there are `n − 1` child records.
- Rounds equal `(ecc + 1) · 2Δ` exactly, so they are within `2Δ (D + 1)`, on
  every graph family, many sizes, seeds and port assignments.
- A visit that gives a depth always finds the node's agent at home.
- Leader election then BFS in one go: the root is the elected leader, and the
  rounds are the election's plus the BFS's.
- The worked example above, round by round, and both cases of the tie rule.

## What is not implemented

- The version without a known root (MST first; Theorem 5.4 of
  arXiv:2506.19365), and that paper's `O(m log λ)` Algorithm 7.
- The root learning that the whole tree is complete (decision 2).
- A rooted start. The task starts dispersed; a rooted start would first
  disperse, as leader election's rooted mode does with RootedDisp.
- Fewer agents than nodes.
