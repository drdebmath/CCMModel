//! What the simulator page shows for MIS by agents from an arbitrary start:
//! one note per frame naming the phase (`GeneralDisp`'s dispersion, the initial
//! label pass, phase `k` of `l` with its MYN, upcast and downcast, then `r*`'s
//! DFS with the scans), each agent's label above its home, a ring round `r*`,
//! and the black and grey fills and DFS tree of `mis`.
//!
//! Nothing here simulates. Labels, colours, tree edges and `r*` come from the
//! engine's trace; the schedule only places a round of the election in its
//! phase. See `docs/mis-general.md`.

use crate::{general, graph_max_degree, Frame, Graph};
use web_sys::CanvasRenderingContext2d;

/// The algorithm's settings key.
pub const KEY: &str = "mis_general";

/// Above this many nodes the labels would overlap; only `r*` keeps its own.
const MAX_LABELS: usize = 60;

/// How far above a node's centre its label sits, past the radius.
const LABEL_LIFT: f64 = 30.0;

/// The election's rounds: the initial downcast of `(n - 1) * 4b`, then `l`
/// phases of MYN (`b * 2 * delta`), upcast and downcast (`(n - 1) * 4b` each),
/// starting after `offset` rounds of dispersion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Schedule {
    pub agents: usize,
    pub max_degree: usize,
    /// `l`, the number of distinct start nodes.
    pub phases: usize,
    pub offset: u64,
}

/// Where a round of the election falls. Windows, phases and bits count from 1,
/// ports from 0.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Position {
    Init {
        window: u64,
    },
    Myn {
        phase: u64,
        bit: u32,
        port: u64,
        out: bool,
    },
    Up {
        phase: u64,
        window: u64,
    },
    Down {
        phase: u64,
        window: u64,
    },
}

impl Schedule {
    /// `b`, the bits of every ID.
    #[must_use]
    pub const fn bits(&self) -> u32 {
        usize::BITS - self.agents.leading_zeros()
    }

    /// `None` outside the election.
    #[must_use]
    pub fn position(&self, step: u64) -> Option<Position> {
        let round = step.checked_sub(self.offset + 1)?;
        let window = 4 * u64::from(self.bits());
        let cast = self.agents.saturating_sub(1) as u64 * window;
        if round < cast {
            return Some(Position::Init {
                window: round / window + 1,
            });
        }
        let block = 2 * self.max_degree as u64;
        let myn = u64::from(self.bits()) * block;
        let length = myn + 2 * cast;
        let round = round - cast;
        if length == 0 || round / length >= self.phases as u64 {
            return None;
        }
        let (phase, within) = (round / length + 1, round % length);
        Some(if within < myn {
            Position::Myn {
                phase,
                bit: (within / block) as u32 + 1,
                port: (within % block) / 2,
                out: within % 2 == 0,
            }
        } else if within < myn + cast {
            Position::Up {
                phase,
                window: (within - myn) / window + 1,
            }
        } else {
            Position::Down {
                phase,
                window: (within - myn - cast) / window + 1,
            }
        })
    }
}

/// The schedule of a run, read off its trace: the election starts with the
/// first downcast round, which `GeneralDisp` never records. A truncated trace
/// may have lost that round, so it gets no schedule.
#[must_use]
pub fn schedule(
    frames: &[Frame],
    graph: &Graph,
    starts: &[u32],
    truncated: bool,
) -> Option<Schedule> {
    if truncated {
        return None;
    }
    let first = frames
        .iter()
        .find(|frame| frame.phase == Some(crate::PHASE_CAST_DOWN))?;
    let mut distinct: Vec<u32> = starts.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    Some(Schedule {
        agents: graph.node_count,
        max_degree: graph_max_degree(graph),
        phases: distinct.len(),
        offset: first.step.saturating_sub(1),
    })
}

/// The agent the frame shows as `r*`: on its DFS it is the one away from home
/// in a movement round. Colours are only decided from the DFS on, which tells
/// its movement rounds from `GeneralDisp`'s.
#[must_use]
pub fn walking_leader(frame: &Frame) -> Option<usize> {
    if frame.phase != Some(crate::PHASE_MOVEMENT) || frame.colours.is_empty() {
        return None;
    }
    let mut away = frame
        .statuses
        .iter()
        .enumerate()
        .filter(|&(_, &status)| status == 2);
    match (away.next(), away.next()) {
        (Some((agent, _)), None) => Some(agent),
        _ => None,
    }
}

/// `r*` once the trace has shown it walking.
fn leader(frame: &Frame) -> Option<usize> {
    frame
        .leaders
        .first()
        .and_then(|&leader| usize::try_from(leader).ok())
}

/// One note per frame; all the frames of a round share one.
#[must_use]
pub fn notes(frames: &[Frame], graph: &Graph, schedule: Option<Schedule>) -> Vec<String> {
    let mut notes = vec![String::new(); frames.len()];
    let mut start = 0;
    while start < frames.len() {
        let step = frames[start].step;
        let mut end = start;
        while end + 1 < frames.len() && frames[end + 1].step == step {
            end += 1;
        }
        let before = start.checked_sub(1).map(|index| &frames[index]);
        let note = note(&frames[start..=end], before, graph, schedule);
        for slot in &mut notes[start..=end] {
            slot.clone_from(&note);
        }
        start = end + 1;
    }
    notes
}

fn note(
    group: &[Frame],
    before: Option<&Frame>,
    graph: &Graph,
    schedule: Option<Schedule>,
) -> String {
    let last = &group[group.len() - 1];
    let step = last.step;
    if step == 0 && before.is_none() {
        return "Start \u{b7} one agent per node in number, on the chosen start nodes".to_owned();
    }
    let phase = group.iter().find_map(|frame| frame.phase);
    let position = schedule.and_then(|schedule| schedule.position(step));
    let mut parts = vec![format!("Round {step}")];
    match phase {
        Some(crate::PHASE_VISIT_OUT | crate::PHASE_VISIT_BACK) => match position {
            Some(Position::Myn {
                phase,
                bit,
                port,
                out,
            }) => {
                let phases = schedule.map_or(0, |schedule| schedule.phases);
                parts.push(format!(
                    "phase {phase} of {phases} \u{b7} MYN, bit {bit} from the right \u{b7} port {port} {}",
                    if out { "out" } else { "back" }
                ));
            }
            _ => parts.push("MYN between neighbours".to_owned()),
        },
        Some(crate::PHASE_CAST_UP | crate::PHASE_CAST_DOWN) => {
            let windows = graph.node_count.saturating_sub(1);
            let phases = schedule.map_or(0, |schedule| schedule.phases);
            parts.push(match position {
                Some(Position::Init { window }) => {
                    format!("initial label pass down the trees \u{b7} hop {window} of {windows}")
                }
                Some(Position::Up { phase, window }) => {
                    format!(
                        "phase {phase} of {phases} \u{b7} upcast \u{b7} hop {window} of {windows}"
                    )
                }
                Some(Position::Down { phase, window }) => format!(
                    "phase {phase} of {phases} \u{b7} downcast \u{b7} hop {window} of {windows}"
                ),
                _ if phase == Some(crate::PHASE_CAST_UP) => "upcast".to_owned(),
                _ => "label pass down the trees".to_owned(),
            });
        }
        _ if !last.colours.is_empty() => {
            walk_note(&mut parts, group, before, graph);
        }
        Some(code) => parts.push(format!(
            "GeneralDisp dispersion \u{b7} {}",
            crate::phase_name(code)
        )),
        None => {}
    }
    if !last.meetings.is_empty() {
        let met: Vec<String> = last
            .meetings
            .iter()
            .take(6)
            .map(|&(visitor, host)| format!("ID {} meets ID {}", visitor + 1, host + 1))
            .collect();
        let more = last.meetings.len().saturating_sub(met.len());
        parts.push(if more > 0 {
            format!("{} and {more} more", met.join(", "))
        } else {
            met.join(", ")
        });
    }
    parts.join(" \u{b7} ")
}

/// `r*`'s DFS: where it walks, who scans which port, who turns which colour.
fn walk_note(parts: &mut Vec<String>, group: &[Frame], before: Option<&Frame>, graph: &Graph) {
    let last = &group[group.len() - 1];
    let phase = group.iter().find_map(|frame| frame.phase);
    parts.push("DFS by r*".to_owned());
    if let Some((agent, port)) = group.iter().find_map(|frame| frame.scan) {
        let home = last.homes.get(agent as usize).copied().unwrap_or(-1);
        let degree = u32::try_from(home).map_or(0, |home| crate::node_degree(graph, home));
        parts.push(format!(
            "ID {} scans port {port} (port {} of {degree}), {}",
            agent + 1,
            u64::from(port) + 1,
            if phase == Some(crate::PHASE_SCAN_BACK) {
                "back"
            } else {
                "out"
            }
        ));
    } else if let Some(agent) = leader(last).filter(|_| phase.is_some()) {
        if let Some(node) = last.positions.get(agent) {
            parts.push(format!("r* (ID {}) is at node {node}", agent + 1));
        }
    }
    for (agent, &code) in last.colours.iter().enumerate() {
        let known = before
            .and_then(|frame| frame.colours.get(agent))
            .copied()
            .unwrap_or(-1);
        if code >= 0 && known < 0 {
            parts.push(format!(
                "ID {} turns {}",
                agent + 1,
                if code == 1 { "black" } else { "grey" }
            ));
        }
    }
}

/// Over the agents: a ring round `r*`'s home, and above each home the smallest
/// root ID its agent has heard of. Nothing before the first label changes.
pub(crate) fn draw_labels(
    context: &CanvasRenderingContext2d,
    frame: &Frame,
    points: &[(f64, f64)],
    radius: f64,
    tokens: &crate::Theme,
) {
    let home_point = |agent: usize| {
        frame
            .homes
            .get(agent)
            .and_then(|&home| usize::try_from(home).ok())
            .and_then(|home| points.get(home))
    };
    let leader = leader(frame);
    if let Some(point) = leader.and_then(home_point) {
        context.set_stroke_style_str(&tokens.held);
        context.set_line_width(4.0);
        context.begin_path();
        let _ = context.arc(point.0, point.1, radius + 7.0, 0.0, std::f64::consts::TAU);
        context.stroke();
    }
    let crowded = points.len() > MAX_LABELS;
    context.set_font(crate::PORT_FONT);
    context.set_text_align("center");
    context.set_text_baseline("middle");
    for agent in 0..frame.homes.len() {
        let is_leader = leader == Some(agent);
        if crowded && !is_leader {
            continue;
        }
        let Some(point) = home_point(agent) else {
            continue;
        };
        let label = frame.minimums.get(agent).map(|&min| min + 1);
        let text = match (label, is_leader) {
            (Some(label), true) => format!("r* \u{b7} L={label}"),
            (Some(label), false) => format!("L={label}"),
            (None, true) => "r*".to_owned(),
            (None, false) => continue,
        };
        let at = (point.0, point.1 - radius - LABEL_LIFT);
        crate::scene::draw_label(context, &text, at, &tokens.text, tokens);
    }
}

/// The sentence after a run: how many agents are black and grey, or why there
/// are no colours to show.
#[must_use]
pub fn summary(outputs: &[i32]) -> String {
    if outputs.is_empty() || outputs.iter().any(|&colour| colour < 0) {
        return "The run stopped before every agent had a colour; raise the round limit."
            .to_owned();
    }
    let black = outputs.iter().filter(|&&colour| colour == 1).count();
    format!(
        "{black} black and {} grey: the black agents stand on a maximal independent set.",
        outputs.len() - black
    )
}

/// The default round limit, `ccm_experiments::mis_general_round_limit` for the
/// page's graph: `T_disp + (n - 1) * 4b + l * (b * 2 * delta + 2 * (n - 1) * 4b)
/// + (4m - 2n + 2) + (4m - 2 * min degree)`, with `GeneralDisp`'s default limit
/// for `T_disp`.
#[must_use]
pub(crate) fn round_bound(graph: &Graph, starts: &[u32]) -> u64 {
    let n = graph.node_count as u64;
    let m = (graph.edges.len() / 2) as u64;
    let mut degree = vec![0_u64; graph.node_count];
    for &node in &graph.edges {
        if let Some(count) = degree.get_mut(node as usize) {
            *count += 1;
        }
    }
    let min_degree = degree.iter().copied().min().unwrap_or(0);
    let max_degree = degree.iter().copied().max().unwrap_or(0);
    let mut distinct: Vec<u32> = starts.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    let b = u64::from(usize::BITS - graph.node_count.leading_zeros());
    let cast = n.saturating_sub(1).saturating_mul(4 * b);
    let phase = (2 * b * max_degree).saturating_add(cast.saturating_mul(2));
    general::round_limit(graph.node_count)
        .saturating_add(cast)
        .saturating_add((distinct.len() as u64).saturating_mul(phase))
        .saturating_add((4 * m + 2).saturating_sub(2 * n))
        .saturating_add((4 * m).saturating_sub(2 * min_degree))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(nodes: usize) -> Graph {
        Graph {
            family: "path".to_owned(),
            node_count: nodes,
            edges: (1..nodes as u32).flat_map(|v| [v - 1, v]).collect(),
            grid_columns: 1,
            tree_branching: 2,
        }
    }

    #[test]
    fn the_round_bound_is_the_runners_formula() {
        // n = 5, m = 4, b = 3, delta = 2, min degree 1, l = 2.
        let t_disp = 480 * 5 * 16;
        assert_eq!(
            round_bound(&path(5), &[0, 0, 4, 4, 0]),
            t_disp + 48 + 2 * (12 + 96) + 8 + 14
        );
    }

    #[test]
    fn election_rounds_fall_in_their_phases() {
        // n = 3: b = 2, windows of 8, casts of 16; delta = 2: MYN of 8; a
        // phase is 40 rounds.
        let schedule = Schedule {
            agents: 3,
            max_degree: 2,
            phases: 2,
            offset: 10,
        };
        assert_eq!(schedule.position(10), None);
        assert_eq!(schedule.position(11), Some(Position::Init { window: 1 }));
        assert_eq!(schedule.position(26), Some(Position::Init { window: 2 }));
        assert_eq!(
            schedule.position(27),
            Some(Position::Myn {
                phase: 1,
                bit: 1,
                port: 0,
                out: true
            })
        );
        assert_eq!(
            schedule.position(35),
            Some(Position::Up {
                phase: 1,
                window: 1
            })
        );
        assert_eq!(
            schedule.position(106),
            Some(Position::Down {
                phase: 2,
                window: 2
            })
        );
        assert_eq!(schedule.position(107), None);
    }
}
