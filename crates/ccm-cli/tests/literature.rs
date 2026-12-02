//! `ccm` flags for the two literature algorithms and the `graph` command the
//! WASM parity check relies on.

use std::process::{Command, Output};

fn ccm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ccm"))
        .args(args)
        .output()
        .expect("the ccm binary runs")
}

fn stdout(output: &Output) -> String {
    assert!(
        output.status.success(),
        "ccm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).expect("UTF-8 output")
}

fn refusal(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(2), "ccm should have refused");
    String::from_utf8(output.stderr.clone()).expect("UTF-8 error")
}

#[test]
fn fault_tolerant_disp_runs_with_crashes_and_reports_the_end_state() {
    let json = stdout(&ccm(&[
        "run",
        "--algorithm",
        "fault-tolerant-disp",
        "--graph",
        "random-connected:4",
        "--nodes",
        "12",
        "--agents",
        "10",
        "--faults",
        "crash:3",
        "--seed",
        "7",
        "--json",
    ]));
    assert!(json.contains("\"algorithm\":\"fault_tolerant_disp\""));
    assert!(json.contains("\"completed\":true"));
    assert!(json.contains("\"faults_crashed\":3"));
    assert!(json.contains("\"settled_agents\":7"));
    assert!(json.contains("\"final_positions\":["));
}

#[test]
fn dynamic_disp_runs_on_a_one_interval_graph_with_global_communication() {
    let json = stdout(&ccm(&[
        "run",
        "--algorithm",
        "dynamic-disp",
        "--graph",
        "cycle",
        "--nodes",
        "9",
        "--agents",
        "9",
        "--dynamics",
        "1-interval",
        "--comm",
        "global",
        "--node-ids",
        "labelled",
        "--json",
    ]));
    assert!(json.contains("\"algorithm\":\"dynamic_disp\""));
    assert!(json.contains("\"completed\":true"));
    assert!(json.contains("\"rounds\":8,"));
    assert!(json.contains("\"settled_agents\":9"));
}

#[test]
fn both_validate_and_refuse_through_the_same_preflight() {
    let valid = stdout(&ccm(&[
        "validate",
        "--algorithm",
        "fault-tolerant-disp",
        "--faults",
        "crash:2",
        "--agents",
        "4",
    ]));
    assert!(valid.starts_with("valid"));
    let local = ccm(&[
        "validate",
        "--algorithm",
        "dynamic-disp",
        "--dynamics",
        "1-interval",
        "--node-ids",
        "labelled",
        "--agents",
        "5",
    ]);
    assert!(refusal(&local).contains("global communication"));
    let byzantine = ccm(&[
        "run",
        "--algorithm",
        "fault-tolerant-disp",
        "--faults",
        "strong-byzantine:1",
    ]);
    assert!(refusal(&byzantine).contains("crash faults only"));
}

#[test]
fn graph_prints_the_graph_and_starts_of_a_run() {
    let json = stdout(&ccm(&[
        "graph", "--graph", "path", "--nodes", "4", "--agents", "2",
    ]));
    assert_eq!(
        json.trim(),
        r#"{"nodes":4,"directed":false,"edges":[[0,1],[1,2],[2,3]],"starts":[0,0]}"#
    );
    let directed = stdout(&ccm(&[
        "graph",
        "--graph",
        "cycle",
        "--nodes",
        "3",
        "--agents",
        "1",
        "--direction",
        "directed",
    ]));
    assert!(directed.contains("\"directed\":true"));
}
