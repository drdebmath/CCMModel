//! Native experiment planning and execution around the pure `ccm-core` model.
//!
//! This crate owns graph-family generation, deterministic placements, sweep
//! expansion, CSV result rows, and independent-run scheduling.  Algorithm
//! implementations plug in through [`SimulationRunner`]; no algorithm is
//! duplicated here.

mod csv;
mod graphs;
mod placements;
mod runner;
mod sweep;
mod transitions;

pub use csv::{results_to_csv, results_to_json, CSV_HEADER};
pub use graphs::{
    edge_list, generate_directed_graph, generate_graph, generate_graph_with_direction, GraphFamily,
    GraphGenerationError, GraphSpec, MAX_EDGES, MAX_NODES,
};
pub use placements::{place_agents, PlacementError, PlacementSpec, MAX_AGENTS};
pub use runner::{
    bfs_tree_round_limit, check_placement, default_round_limit, execute_many_parallel, execute_one,
    leader_election_round_limit, mis_general_round_limit, preflight, prepare_run,
    requires_rooted_start, rooted_async_schedule, BuiltinRunner, PreparedRun, RunError, RunRequest,
    RunResult, SimulationRunner,
};
pub use sweep::{expand_sweep, run_sweep_parallel, SweepSpec};
pub use transitions::{
    general_disp_transitions, transitions_to_csv, RoleTransition, TransitionTrace,
    TRANSITIONS_HEADER,
};
