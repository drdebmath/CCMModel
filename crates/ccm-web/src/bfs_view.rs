//! What the simulator page shows for the BFS tree: the tree edges drawn thick
//! as agents adopt their parents, each agent's depth beside its node, a ring
//! round the root, and one note per frame naming the phase, the port and who
//! adopted whom. With leader election first, the election's own notes and
//! drawing come before the tree's.
//!
//! Nothing here simulates. Depths and parents come from the engine's trace
//! (each tree edge as it is added) and, for the final frame, from the agents'
//! outputs; the schedule only places a round in its phase, from `Δ` and where
//! the BFS started. See `docs/bfs-tree.md`.

use crate::{ElectionSchedule, Frame, Graph};
use web_sys::CanvasRenderingContext2d;

/// Above this many nodes the depth labels would overlap; hover for them.
const MAX_DEPTH_LABELS: usize = 60;

/// Whether `algorithm` is one of the two BFS-tree algorithms.
#[must_use]
pub fn is_bfs(algorithm: &str) -> bool {
    matches!(algorithm, "bfs_tree" | "leader_election_bfs")
}

/// Whether the engine's outputs are the BFS tree's: three entries per agent
/// (depth, parent port or -1, children), where leader election gives one.
#[must_use]
pub fn has_tree_outputs(outputs: &[i32], agents: usize) -> bool {
    agents > 0 && outputs.len() == 3 * agents
}

/// The phases of `2Δ` rounds, starting after `offset` rounds of leader
/// election (0 from a known root).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BfsSchedule {
    pub max_degree: usize,
    pub offset: u64,
}

impl BfsSchedule {
    /// Where round `step` falls: its phase (from 0), the port, and whether it
    /// is an out round. `None` before the BFS starts.
    #[must_use]
    pub fn position(&self, step: u64) -> Option<(u64, u64, bool)> {
        let phase_len = 2 * self.max_degree as u64;
        if step <= self.offset || phase_len == 0 {
            return None;
        }
        let round = step - self.offset - 1;
        let within = round % phase_len;
        Some((round / phase_len, within / 2, within % 2 == 0))
    }
}

/// One note per frame. `election` is the schedule of the leader election that
/// ran first, if any; its rounds get the election's own notes.
#[must_use]
pub fn notes(
    frames: &[Frame],
    schedule: BfsSchedule,
    election: Option<ElectionSchedule>,
) -> Vec<String> {
    frames
        .iter()
        .map(|frame| match election {
            Some(election) if frame.step <= schedule.offset => {
                crate::election_note(frame, election)
            }
            _ => note(frame, schedule),
        })
        .collect()
}

fn note(frame: &Frame, schedule: BfsSchedule) -> String {
    let mut parts = Vec::new();
    match schedule.position(frame.step) {
        None => parts.push(if schedule.offset == 0 {
            "Start \u{b7} one agent per node; the root, ID 1, has depth 0".to_owned()
        } else {
            "Leader election is over; the leader, ID 1, starts the BFS with depth 0".to_owned()
        }),
        Some((phase, port, out)) => {
            parts.push(format!(
                "Round {} \u{b7} phase {phase} \u{b7} port {port} {}",
                frame.step,
                if out { "out" } else { "back" }
            ));
            let visiting: Vec<usize> = (0..frame.positions.len())
                .filter(|&agent| depth(frame, agent) == Some(phase as i32))
                .collect();
            if visiting.is_empty() {
                parts.push("nobody has this depth".to_owned());
            } else {
                parts.push(format!(
                    "depth-{phase} agents visit: {}",
                    crate::id_list(&visiting, 8)
                ));
            }
            let last = !out && port + 1 == schedule.max_degree as u64;
            if last && !visiting.is_empty() {
                parts.push("they halt, their children known".to_owned());
            }
        }
    }
    if !frame.adoptions.is_empty() {
        let adopted: Vec<String> = frame
            .adoptions
            .iter()
            .take(6)
            .map(|&(parent, child)| {
                format!(
                    "ID {} takes depth {}, parent ID {}",
                    child + 1,
                    depth(frame, child as usize).unwrap_or(0),
                    parent + 1
                )
            })
            .collect();
        let more = frame.adoptions.len().saturating_sub(adopted.len());
        parts.push(if more > 0 {
            format!("{} and {more} more", adopted.join(", "))
        } else {
            adopted.join(", ")
        });
    }
    parts.join(" \u{b7} ")
}

/// An agent's depth in this frame. The root, agent 0, has depth 0 from the
/// start; the others have none until they are adopted.
pub(crate) fn depth(frame: &Frame, agent: usize) -> Option<i32> {
    match frame.depths.get(agent) {
        Some(&depth) if depth >= 0 => Some(depth),
        Some(_) => None,
        None => (agent == 0).then_some(0),
    }
}

/// Each agent's depth and its parent's node, from the engine's outputs:
/// three entries per agent, the parent given as a port at the agent's home,
/// numbered as the page numbers ports.
#[must_use]
pub fn tree_from_outputs(outputs: &[i32], homes: &[i32], graph: &Graph) -> (Vec<i32>, Vec<i32>) {
    let neighbors = crate::sorted_neighbors(graph);
    let mut depths = Vec::with_capacity(outputs.len() / 3);
    let mut parents = Vec::with_capacity(outputs.len() / 3);
    for (agent, entry) in outputs.chunks_exact(3).enumerate() {
        depths.push(entry[0]);
        let parent = usize::try_from(entry[1]).ok().and_then(|port| {
            let home = usize::try_from(*homes.get(agent)?).ok()?;
            neighbors.get(home)?.get(port).copied()
        });
        parents.push(parent.map_or(-1, |node| node as i32));
    }
    (depths, parents)
}

/// Where agent `agent`'s home is drawn.
fn home_point<'p>(frame: &Frame, points: &'p [(f64, f64)], agent: usize) -> Option<&'p (f64, f64)> {
    frame
        .homes
        .get(agent)
        .and_then(|&home| usize::try_from(home).ok())
        .and_then(|home| points.get(home))
}

/// The tree so far, under the agents: a thick edge in `color` from each
/// adopted agent's home to its parent's.
pub fn draw_edges(
    context: &CanvasRenderingContext2d,
    frame: &Frame,
    points: &[(f64, f64)],
    color: &str,
) {
    if frame.parents.is_empty() {
        return;
    }
    context.set_stroke_style_str(color);
    context.set_line_width(4.0);
    context.begin_path();
    for (agent, &parent) in frame.parents.iter().enumerate() {
        let to = usize::try_from(parent)
            .ok()
            .and_then(|node| points.get(node));
        if let (Some(a), Some(b)) = (home_point(frame, points, agent), to) {
            context.move_to(a.0, a.1);
            context.line_to(b.0, b.1);
        }
    }
    context.stroke();
}

/// How far above a node's centre its depth label sits, past the radius: clear
/// of the port chips of an edge that leaves the node upwards.
const LABEL_LIFT: f64 = 30.0;

/// Over the agents: a ring in the held colour round the root's home, and `d=`
/// and the depth above each node that has one, on a halo of the canvas colour
/// so that it reads over an edge.
pub(crate) fn draw_labels(
    context: &CanvasRenderingContext2d,
    frame: &Frame,
    points: &[(f64, f64)],
    radius: f64,
    tokens: &crate::Theme,
) {
    let home_point = |agent: usize| home_point(frame, points, agent);
    if let Some(point) = home_point(0) {
        context.set_stroke_style_str(&tokens.held);
        context.set_line_width(4.0);
        context.begin_path();
        let _ = context.arc(point.0, point.1, radius + 7.0, 0.0, std::f64::consts::TAU);
        context.stroke();
    }

    // On a crowded graph only the root keeps its label.
    let crowded = points.len() > MAX_DEPTH_LABELS;
    context.set_font(crate::PORT_FONT);
    context.set_text_align("center");
    context.set_text_baseline("middle");
    for agent in 0..frame.homes.len() {
        if crowded && agent != 0 {
            continue;
        }
        let (Some(point), Some(depth)) = (home_point(agent), depth(frame, agent)) else {
            continue;
        };
        let label = if agent == 0 {
            format!("d={depth} \u{b7} root")
        } else {
            format!("d={depth}")
        };
        let at = (point.0, point.1 - radius - LABEL_LIFT);
        crate::scene::draw_label(context, &label, at, &tokens.text, tokens);
    }
}

/// The sentence after a BFS-tree run: how deep the tree is, or why there is
/// no tree to show.
#[must_use]
pub fn summary(outputs: &[i32], agents: usize) -> String {
    if !has_tree_outputs(outputs, agents) {
        return "The run stopped before the agents finished, so there is no tree yet; \
                raise the round limit."
            .to_owned();
    }
    let height = outputs
        .chunks_exact(3)
        .map(|entry| entry[0])
        .max()
        .unwrap_or(0);
    let leaves = outputs
        .chunks_exact(3)
        .filter(|entry| entry[2] == 0)
        .count();
    format!(
        "BFS tree from ID 1: depth {height}, {leaves} leaves, {} tree edges; every agent \
         knows its depth, its parent port and its children.",
        agents.saturating_sub(1)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_fall_in_phases_of_two_delta() {
        let schedule = BfsSchedule {
            max_degree: 3,
            offset: 0,
        };
        assert_eq!(schedule.position(0), None);
        assert_eq!(schedule.position(1), Some((0, 0, true)));
        assert_eq!(schedule.position(6), Some((0, 2, false)));
        assert_eq!(schedule.position(7), Some((1, 0, true)));
        assert_eq!(schedule.position(18), Some((2, 2, false)));
        let after_election = BfsSchedule {
            max_degree: 3,
            offset: 72,
        };
        assert_eq!(after_election.position(72), None);
        assert_eq!(after_election.position(73), Some((0, 0, true)));
    }

    #[test]
    fn the_final_tree_comes_from_the_outputs() {
        // The problem page's graph, A–E = 0–4, ID 1 at A, 2 at C, 3 at E,
        // 4 at B, 5 at D.
        let graph = Graph {
            family: "explicit".to_owned(),
            node_count: 5,
            edges: vec![0, 1, 0, 2, 1, 2, 1, 3, 2, 4, 3, 4],
            grid_columns: 1,
            tree_branching: 2,
        };
        let outputs = [0, -1, 2, 1, 0, 1, 2, 0, 0, 1, 0, 1, 2, 0, 0];
        assert!(has_tree_outputs(&outputs, 5));
        assert!(!has_tree_outputs(&outputs[..5], 5));
        let (depths, parents) = tree_from_outputs(&outputs, &[0, 2, 4, 1, 3], &graph);
        assert_eq!(depths, vec![0, 1, 2, 1, 2]);
        // C → A, E → C, B → A, D → B.
        assert_eq!(parents, vec![-1, 0, 2, 0, 1]);
    }

    #[test]
    fn the_summary_names_the_depth_and_leaves() {
        let outputs = [0, -1, 2, 1, 0, 1, 2, 0, 0, 1, 0, 1, 2, 0, 0];
        assert_eq!(
            summary(&outputs, 5),
            "BFS tree from ID 1: depth 2, 2 leaves, 4 tree edges; every agent knows its \
             depth, its parent port and its children."
        );
        assert!(summary(&[], 5).starts_with("The run stopped"));
    }
}
