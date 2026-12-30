//! The CCM algorithms, one module each, plus [`common`] for the
//! port-1 vocabulary they share.
//!
//! `drop_and_freeze` and `help_by_scouts` are legacy baselines that preserve
//! historical behaviour. `p1tree`, `rooted_async`, `rooted_disp` and
//! `general_disp` are written from their papers: `p1tree` as a centralised,
//! synchronous construction, `rooted_async` agent by agent under any schedule.
//! `leader_election` is not a dispersion algorithm: it starts from a dispersed
//! placement (or disperses with `rooted_disp` first) and gives every agent an
//! output. `rendezvous` is not a dispersion either: two labelled agents meet in
//! a tree (Dessmark et al.). `mis` is neither: rooted DFS dispersion in which
//! every agent also fixes a colour, the black agents being a maximal
//! independent set (Chand et al.). `mis_general` is the same paper's arbitrary
//! start: `general_disp`, a leader election over its trees, then one colouring
//! DFS. BFS constructs a tree from a known or elected root. Every module is a self-contained, deterministic
//! simulation over a `ccm_core::PortGraph`. Tests live in `ccm-experiments/tests`.

pub mod bfs_tree;
pub mod common;
pub mod drop_and_freeze;
pub mod dynamic_disp;
pub mod fault_tolerant_disp;
pub mod general_disp;
pub mod help_by_scouts;
pub mod leader_election;
pub mod mis;
pub mod mis_general;
pub mod p1tree;
pub mod random_walk_disp;
pub mod rendezvous;
pub mod rooted_async;
pub mod rooted_disp;

/// Version of the algorithm implementations, recorded in every experiment row.
pub const ALGORITHM_VERSION: &str = env!("CARGO_PKG_VERSION");
