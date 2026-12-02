//! What the canvas draws for the assumption axes, and for the turn being
//! played: directed arrowheads, edges that are absent in a round, whiteboard
//! badges, crashed and Byzantine agents, the communication marks, the four
//! beats of a turn and the selection.
//!
//! Every colour is a design token read through [`Theme`]; a mark that has a
//! meaning in another simulator (a fault, a multiplicity) has the same colour
//! there.

use super::{Frame, Graph, ModelConfig, Theme};
use js_sys::Array;
use std::collections::{BTreeSet, VecDeque};
use std::f64::consts::TAU;
use web_sys::CanvasRenderingContext2d;

/// Whether the family's edges have a natural direction when the graph is
/// directed: the cycle is read round, every other family has both arcs.
pub(crate) fn oriented(family: &str) -> bool {
    family == "cycle"
}

/// The colour of an edge between two points drawn once.
fn dash(context: &CanvasRenderingContext2d, on: f64, off: f64) {
    let pattern = if on > 0.0 {
        Array::of2(&on.into(), &off.into())
    } else {
        Array::new()
    };
    let _ = context.set_line_dash(&pattern);
}

/// The point at `t` of a quadratic curve from `a` to `b` bowed by `bow`
/// pixels (positive to the left of `a` to `b`), and the direction there.
fn curve_point(a: (f64, f64), b: (f64, f64), bow: f64, t: f64) -> ((f64, f64), (f64, f64)) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy).max(1.0);
    let normal = (-dy / length, dx / length);
    let control = (
        (a.0 + b.0) / 2.0 + normal.0 * bow * 2.0,
        (a.1 + b.1) / 2.0 + normal.1 * bow * 2.0,
    );
    let u = 1.0 - t;
    let point = (
        u * u * a.0 + 2.0 * u * t * control.0 + t * t * b.0,
        u * u * a.1 + 2.0 * u * t * control.1 + t * t * b.1,
    );
    let tangent = (
        2.0 * u * (control.0 - a.0) + 2.0 * t * (b.0 - control.0),
        2.0 * u * (control.1 - a.1) + 2.0 * t * (b.1 - control.1),
    );
    (point, tangent)
}

fn arrowhead(context: &CanvasRenderingContext2d, at: (f64, f64), tangent: (f64, f64), size: f64) {
    let length = tangent.0.hypot(tangent.1).max(1e-6);
    let (ux, uy) = (tangent.0 / length, tangent.1 / length);
    context.begin_path();
    context.move_to(at.0 + ux * size, at.1 + uy * size);
    context.line_to(
        at.0 - ux * size - uy * size * 0.6,
        at.1 - uy * size + ux * size * 0.6,
    );
    context.line_to(
        at.0 - ux * size + uy * size * 0.6,
        at.1 - uy * size - ux * size * 0.6,
    );
    context.close_path();
    context.fill();
}

/// One arc `a -> b`: a straight or bowed line, with an arrowhead at 70 % of
/// its length when the graph is directed. `present` false draws it dotted and
/// faint, the picture of an edge the dynamics removed in this round.
#[allow(clippy::too_many_arguments)]
fn draw_arc(
    context: &CanvasRenderingContext2d,
    a: (f64, f64),
    b: (f64, f64),
    bow: f64,
    present: bool,
    arrow: bool,
    colour: &str,
    width: f64,
) {
    context.set_stroke_style_str(colour);
    context.set_fill_style_str(colour);
    context.set_line_width(width);
    context.set_global_alpha(if present { 1.0 } else { 0.35 });
    if present {
        dash(context, 0.0, 0.0);
    } else {
        dash(context, 2.0, 3.0);
    }
    context.begin_path();
    context.move_to(a.0, a.1);
    if bow == 0.0 {
        context.line_to(b.0, b.1);
    } else {
        let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy).max(1.0);
        context.quadratic_curve_to(
            mid.0 - dy / length * bow * 2.0,
            mid.1 + dx / length * bow * 2.0,
            b.0,
            b.1,
        );
    }
    context.stroke();
    dash(context, 0.0, 0.0);
    if arrow {
        let (at, tangent) = curve_point(a, b, bow, 0.7);
        context.set_line_width(1.0);
        arrowhead(context, at, tangent, 4.5);
    }
    context.set_global_alpha(1.0);
}

/// The graph's edges, as the frame shows them.
///
/// Undirected, an edge is one line. Directed, an arc of an oriented family is
/// one line with an arrowhead, and the two arcs of any other edge are two
/// curves bowed to either side. An arc the frame's `present` flags mark absent
/// is dotted at 35 %; an edge an agent crossed to reach this frame is drawn in
/// the active colour.
pub(crate) fn draw_edges(
    context: &CanvasRenderingContext2d,
    graph: &Graph,
    points: &[(f64, f64)],
    frame: &Frame,
    crossed: &BTreeSet<(usize, usize)>,
    model: &ModelConfig,
    tokens: &Theme,
) {
    let width = if graph.node_count > 800 { 0.55 } else { 1.0 };
    let directed = model.directed();
    let one_way = directed && oriented(&graph.family);
    for (index, edge) in graph.edges.chunks_exact(2).enumerate() {
        let (a, b) = (edge[0] as usize, edge[1] as usize);
        let (Some(&pa), Some(&pb)) = (points.get(a), points.get(b)) else {
            continue;
        };
        let flags = frame.present.get(index).copied().unwrap_or(3);
        let used = crossed.contains(&(a.min(b), a.max(b)));
        let colour = if used { &tokens.accent } else { &tokens.edge };
        let line = if used { 3.0 } else { width };
        if !directed {
            let present = flags & 3 != 0;
            draw_arc(context, pa, pb, 0.0, present, false, colour, line);
        } else if one_way {
            draw_arc(context, pa, pb, 0.0, flags & 1 != 0, true, colour, line);
        } else {
            draw_arc(context, pa, pb, 7.0, flags & 1 != 0, true, colour, line);
            draw_arc(context, pb, pa, 7.0, flags & 2 != 0, true, colour, line);
        }
    }
}

/// The edges agents crossed between two frames, as sorted node pairs.
pub(crate) fn crossed_edges(before: Option<&Frame>, frame: &Frame) -> BTreeSet<(usize, usize)> {
    let mut crossed = BTreeSet::new();
    let Some(before) = before else {
        return crossed;
    };
    for (agent, &now) in frame.positions.iter().enumerate() {
        if let Some(&was) = before.positions.get(agent) {
            if was != now {
                crossed.insert((was.min(now) as usize, was.max(now) as usize));
            }
        }
    }
    crossed
}

/// The edges an agent can use to look further, as outgoing arcs per node, for
/// the round a frame leads into. `present` holds the frame's per-edge flags
/// (bit 0: the edge's first arc is there; bit 1: its reverse arc); an empty
/// slice, or a missing entry, means static edges, all present. Undirected, an
/// edge joins both ends when present. Directed, each arc points one way:
/// `one_way` families (the cycle) have only the first arc, others both.
fn active_arcs(graph: &Graph, present: &[u8], directed: bool, one_way: bool) -> Vec<Vec<usize>> {
    let mut arcs = vec![Vec::new(); graph.node_count];
    for (index, edge) in graph.edges.chunks_exact(2).enumerate() {
        let (a, b) = (edge[0] as usize, edge[1] as usize);
        if a >= graph.node_count || b >= graph.node_count {
            continue;
        }
        let flags = present.get(index).copied().unwrap_or(3);
        if !directed {
            if flags & 3 != 0 {
                arcs[a].push(b);
                arcs[b].push(a);
            }
        } else {
            if flags & 1 != 0 {
                arcs[a].push(b);
            }
            if !one_way && flags & 2 != 0 {
                arcs[b].push(a);
            }
        }
    }
    arcs
}

/// Nodes within `hops` active hops of `from`: a walk over the edges present
/// in the round the frame leads into, each followed in its direction. An edge
/// that is absent that round, or points the other way, cuts the walk there,
/// exactly as it cuts what an agent can see.
pub(crate) fn within_hops(
    graph: &Graph,
    from: usize,
    hops: usize,
    present: &[u8],
    directed: bool,
    one_way: bool,
) -> Vec<usize> {
    let arcs = active_arcs(graph, present, directed, one_way);
    let mut seen = vec![usize::MAX; graph.node_count];
    let mut queue = VecDeque::new();
    if from < graph.node_count {
        seen[from] = 0;
        queue.push_back(from);
    }
    while let Some(node) = queue.pop_front() {
        if seen[node] >= hops {
            continue;
        }
        for &next in &arcs[node] {
            if seen[next] == usize::MAX {
                seen[next] = seen[node] + 1;
                queue.push_back(next);
            }
        }
    }
    (0..graph.node_count)
        .filter(|&node| seen[node] != usize::MAX)
        .collect()
}

/// What an agent standing on `from` can look at: `hops` active hops of the
/// round `frame` leads into, over the edges `frame` marks present and in the
/// direction `model` gives them.
pub(crate) struct Look<'a> {
    pub from: usize,
    pub hops: usize,
    pub frame: &'a Frame,
    pub model: &'a ModelConfig,
}

/// A translucent accent halo over the nodes within `look.hops` active hops of
/// `look.from`: what an agent that can see that far can see.
pub(crate) fn draw_halo(
    context: &CanvasRenderingContext2d,
    graph: &Graph,
    points: &[(f64, f64)],
    look: &Look<'_>,
    radius: f64,
    tokens: &Theme,
) {
    let Look {
        from,
        hops,
        frame,
        model,
    } = *look;
    context.set_fill_style_str(&tokens.accent_weak);
    context.set_stroke_style_str(&tokens.accent);
    context.set_line_width(1.0);
    context.set_global_alpha(0.9);
    dash(context, 3.0, 3.0);
    let directed = model.directed();
    let one_way = directed && oriented(&graph.family);
    for node in within_hops(graph, from, hops, &frame.present, directed, one_way) {
        if let Some(point) = points.get(node) {
            context.begin_path();
            let _ = context.arc(point.0, point.1, radius + 7.0, 0.0, TAU);
            context.fill();
            if node != from {
                context.stroke();
            }
        }
    }
    dash(context, 0.0, 0.0);
    context.set_global_alpha(1.0);
}

/// A short accent bracket joining the agents standing together: face-to-face
/// communication drawn for the look beat.
pub(crate) fn draw_bracket(
    context: &CanvasRenderingContext2d,
    members: &[(f64, f64)],
    tokens: &Theme,
) {
    if members.len() < 2 {
        return;
    }
    context.set_stroke_style_str(&tokens.accent);
    context.set_line_width(2.0);
    context.set_line_cap("round");
    context.begin_path();
    context.move_to(members[0].0, members[0].1);
    for member in &members[1..] {
        context.line_to(member.0, member.1);
    }
    context.stroke();
    context.set_line_cap("butt");
}

/// The whiteboard badge of a node: a small square at its upper right with the
/// count of records on it, `surface` filled with a strong border. `flash`
/// fills it in the accent weak tone for a record just written; a record
/// nobody settled for (a Byzantine write) has a Byzantine border and a bar on
/// its left edge.
pub(crate) fn draw_whiteboard(
    context: &CanvasRenderingContext2d,
    at: (f64, f64),
    radius: f64,
    state: u8,
    flash: bool,
    tokens: &Theme,
) {
    let size = 11.0;
    let (x, y) = (at.0 + radius * 0.75, at.1 - radius * 0.75 - size);
    context.set_global_alpha(if state == 0 { 0.55 } else { 1.0 });
    context.set_fill_style_str(&tokens.surface);
    context.fill_rect(x, y, size, size);
    if flash {
        context.set_fill_style_str(&tokens.accent_weak);
        context.fill_rect(x, y, size, size);
    }
    context.set_stroke_style_str(if state == 2 {
        &tokens.byzantine
    } else {
        &tokens.border
    });
    context.set_line_width(1.0);
    context.stroke_rect(x + 0.5, y + 0.5, size - 1.0, size - 1.0);
    if state == 2 {
        context.set_fill_style_str(&tokens.byzantine);
        context.fill_rect(x, y, 2.0, size);
    }
    context.set_fill_style_str(&tokens.text);
    context.set_font("bold 8px ui-monospace, SFMono-Regular, Menlo, monospace");
    context.set_text_align("center");
    context.set_text_baseline("middle");
    let _ = context.fill_text(
        if state == 0 { "0" } else { "1" },
        x + size / 2.0 + 0.5,
        y + size / 2.0 + 0.5,
    );
    context.set_global_alpha(1.0);
}

/// A crashed agent's cross, over its disc.
pub(crate) fn draw_cross(
    context: &CanvasRenderingContext2d,
    at: (f64, f64),
    r: f64,
    tokens: &Theme,
) {
    context.set_stroke_style_str(&tokens.text);
    context.set_line_width(1.6);
    let reach = r + 1.5;
    context.begin_path();
    context.move_to(at.0 - reach, at.1 - reach);
    context.line_to(at.0 + reach, at.1 + reach);
    context.move_to(at.0 + reach, at.1 - reach);
    context.line_to(at.0 - reach, at.1 + reach);
    context.stroke();
}

/// A Byzantine agent's second outline.
pub(crate) fn draw_double_outline(
    context: &CanvasRenderingContext2d,
    at: (f64, f64),
    r: f64,
    tokens: &Theme,
) {
    context.set_stroke_style_str(&tokens.byzantine);
    context.set_line_width(1.4);
    context.begin_path();
    let _ = context.arc(at.0, at.1, r + 3.0, 0.0, TAU);
    context.stroke();
}

/// The count badge of a node holding more agents than are drawn one by one.
pub(crate) fn draw_count_badge(
    context: &CanvasRenderingContext2d,
    at: (f64, f64),
    radius: f64,
    count: usize,
    tokens: &Theme,
) {
    let (x, y) = (at.0 + radius * 0.9, at.1 + radius * 0.9 + 5.0);
    context.set_fill_style_str(&tokens.multiplicity);
    context.begin_path();
    let _ = context.arc(x, y, 7.5, 0.0, TAU);
    context.fill();
    context.set_fill_style_str(&tokens.canvas);
    context.set_font("bold 9px ui-monospace, SFMono-Regular, Menlo, monospace");
    context.set_text_align("center");
    context.set_text_baseline("middle");
    let _ = context.fill_text(&count.to_string(), x, y + 0.5);
}

/// A label with a halo of the canvas colour, so it reads over an edge.
pub(crate) fn draw_label(
    context: &CanvasRenderingContext2d,
    text: &str,
    at: (f64, f64),
    colour: &str,
    tokens: &Theme,
) {
    context.set_line_width(3.0);
    context.set_stroke_style_str(&tokens.canvas);
    context.set_line_join("round");
    let _ = context.stroke_text(text, at.0, at.1);
    context.set_fill_style_str(colour);
    let _ = context.fill_text(text, at.0, at.1);
}

/// The selection: an accent ring on the agent or the node, and the node's
/// ports as accent lines to its neighbours.
pub(crate) fn draw_selection(
    context: &CanvasRenderingContext2d,
    at: (f64, f64),
    r: f64,
    neighbours: &[(f64, f64)],
    tokens: &Theme,
) {
    context.set_stroke_style_str(&tokens.accent);
    context.set_line_width(1.2);
    context.set_global_alpha(0.6);
    dash(context, 2.0, 3.0);
    for neighbour in neighbours {
        context.begin_path();
        context.move_to(at.0, at.1);
        context.line_to(neighbour.0, neighbour.1);
        context.stroke();
        context.begin_path();
        let _ = context.arc(neighbour.0, neighbour.1, 11.0, 0.0, TAU);
        context.stroke();
    }
    dash(context, 0.0, 0.0);
    context.set_global_alpha(1.0);
    context.set_line_width(2.0);
    context.begin_path();
    let _ = context.arc(at.0, at.1, r, 0.0, TAU);
    context.stroke();
}

/// Beat 1, who: a ring on an acting agent.
pub(crate) fn draw_actor(
    context: &CanvasRenderingContext2d,
    at: (f64, f64),
    r: f64,
    tokens: &Theme,
) {
    context.set_stroke_style_str(&tokens.accent);
    context.set_line_width(2.5);
    context.begin_path();
    let _ = context.arc(at.0, at.1, r + 4.0, 0.0, TAU);
    context.stroke();
}

/// Beat 3, decide: the dashed line from an agent to the node it will move to.
pub(crate) fn draw_intent(
    context: &CanvasRenderingContext2d,
    from: (f64, f64),
    to: (f64, f64),
    port: Option<usize>,
    tokens: &Theme,
) {
    context.set_stroke_style_str(&tokens.accent);
    context.set_fill_style_str(&tokens.accent);
    context.set_line_width(2.0);
    dash(context, 5.0, 4.0);
    context.begin_path();
    context.move_to(from.0, from.1);
    context.line_to(to.0, to.1);
    context.stroke();
    dash(context, 0.0, 0.0);
    arrowhead(context, to, (to.0 - from.0, to.1 - from.1), 5.0);
    if let Some(port) = port {
        context.set_font("bold 10px ui-monospace, SFMono-Regular, Menlo, monospace");
        context.set_text_align("center");
        context.set_text_baseline("middle");
        draw_label(
            context,
            &format!("port {port}"),
            ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0 - 9.0),
            &tokens.accent,
            tokens,
        );
    }
}

/// A faint ring that stays on a node an agent started from.
pub(crate) fn draw_start_ring(
    context: &CanvasRenderingContext2d,
    at: (f64, f64),
    radius: f64,
    tokens: &Theme,
) {
    context.set_stroke_style_str(&tokens.home);
    context.set_global_alpha(0.45);
    context.set_line_width(3.0);
    context.begin_path();
    let _ = context.arc(at.0, at.1, radius + 3.0, 0.0, TAU);
    context.stroke();
    context.set_global_alpha(1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(edges: &[u32], nodes: usize) -> Graph {
        Graph {
            family: "random".into(),
            node_count: nodes,
            edges: edges.to_vec(),
            grid_columns: 5,
            tree_branching: 2,
        }
    }

    #[test]
    fn only_the_cycle_is_oriented() {
        assert!(oriented("cycle"));
        for family in ["path", "star", "tree", "grid", "hypercube", "bipartite"] {
            assert!(!oriented(family));
        }
    }

    #[test]
    fn the_halo_reaches_h_hops_in_either_direction_on_static_edges() {
        let path = graph(&[0, 1, 1, 2, 2, 3, 3, 4], 5);
        assert_eq!(within_hops(&path, 2, 0, &[], false, false), vec![2]);
        assert_eq!(within_hops(&path, 2, 1, &[], false, false), vec![1, 2, 3]);
        assert_eq!(within_hops(&path, 0, 2, &[], false, false), vec![0, 1, 2]);
        assert_eq!(within_hops(&path, 2, 9, &[], false, false).len(), 5);
    }

    #[test]
    fn the_halo_stops_at_an_edge_absent_this_round() {
        let path = graph(&[0, 1, 1, 2, 2, 3, 3, 4], 5);
        // Edge 1-2 (index 1) is absent in the round the frame leads into: the
        // halo of node 0 reaches node 1 and no further, though the full graph
        // would carry it to node 3 in three hops.
        let present = [3, 0, 3, 3];
        assert_eq!(within_hops(&path, 0, 3, &present, false, false), vec![0, 1]);
        assert_eq!(
            within_hops(&path, 4, 3, &present, false, false),
            vec![2, 3, 4]
        );
        assert_eq!(
            within_hops(&path, 0, 3, &[], false, false),
            vec![0, 1, 2, 3]
        );
    }

    #[test]
    fn the_halo_follows_arcs_in_their_direction() {
        // A directed ring 0 -> 1 -> 2 -> 3 -> 0, the arcs of an oriented family.
        let ring = graph(&[0, 1, 1, 2, 2, 3, 3, 0], 4);
        assert_eq!(within_hops(&ring, 0, 2, &[], true, true), vec![0, 1, 2]);
        assert_eq!(within_hops(&ring, 2, 1, &[], true, true), vec![2, 3]);
        // The same edges, both arcs each: the walk goes either way.
        assert_eq!(within_hops(&ring, 0, 1, &[], true, false), vec![0, 1, 3]);
        // With the reverse arcs absent that round it is one way again.
        let present = [1, 1, 1, 1];
        assert_eq!(within_hops(&ring, 0, 1, &present, true, false), vec![0, 1]);
        // And an absent forward arc cuts the oriented ring.
        let present = [0, 1, 1, 1];
        assert_eq!(within_hops(&ring, 0, 3, &present, true, true), vec![0]);
    }

    #[test]
    fn crossed_edges_are_the_moves_between_two_frames() {
        let before = Frame {
            positions: vec![0, 2, 5],
            ..Frame::default()
        };
        let after = Frame {
            positions: vec![1, 2, 4],
            ..Frame::default()
        };
        let crossed = crossed_edges(Some(&before), &after);
        assert_eq!(crossed.len(), 2);
        assert!(crossed.contains(&(0, 1)) && crossed.contains(&(4, 5)));
        assert!(crossed_edges(None, &after).is_empty());
    }

    #[test]
    fn a_curve_leaves_its_ends_and_bows_to_one_side() {
        let (start, _) = curve_point((0.0, 0.0), (10.0, 0.0), 4.0, 0.0);
        let (end, _) = curve_point((0.0, 0.0), (10.0, 0.0), 4.0, 1.0);
        assert!((start.0).abs() < 1e-9 && (end.0 - 10.0).abs() < 1e-9);
        let (mid, tangent) = curve_point((0.0, 0.0), (10.0, 0.0), 4.0, 0.5);
        assert!(mid.1 > 0.0, "bowed to the left of a to b");
        assert!(tangent.0 > 0.0);
        let (back, _) = curve_point((10.0, 0.0), (0.0, 0.0), 4.0, 0.5);
        assert!(back.1 < 0.0, "the opposite arc bows the other way");
    }
}
