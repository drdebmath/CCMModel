//! End-to-end checks of the `ccm` flags for the assumption axes S#13 to S#19:
//! `--graph hypercube|bipartite|balanced-tree`, `--dynamics`, `--direction`,
//! `--faults`, `--comm`, `--whiteboard`, `--agent-ids`, `--node-ids`,
//! `--allow-crowded` and `--algorithm random-walk-disp`.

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

fn stderr_of_failure(output: &Output) -> String {
    assert!(!output.status.success(), "ccm should have refused the run");
    assert_eq!(output.status.code(), Some(2));
    String::from_utf8(output.stderr.clone()).expect("UTF-8 error")
}

/// `ccm run --algorithm random-walk-disp --json` with extra arguments.
fn walk(extra: &[&str]) -> Output {
    let mut args = vec!["run", "--algorithm", "random-walk-disp", "--json"];
    args.extend_from_slice(extra);
    ccm(&args)
}

/// The text of a scalar JSON field of the first row.
fn field(json: &str, key: &str) -> String {
    let marker = format!("\"{key}\":");
    let start = json
        .find(&marker)
        .unwrap_or_else(|| panic!("no {key} in {json}"))
        + marker.len();
    let rest = &json[start..];
    let end = rest.find([',', '}']).expect("field ends");
    rest[..end].trim_matches('"').to_owned()
}

fn completed(json: &str) -> bool {
    field(json, "completed") == "true"
}

// --- S#13: topology --------------------------------------------------------

#[test]
fn hypercube_bipartite_and_balanced_tree_graphs_run() {
    let cases: [(&[&str], &str, &str, &str); 6] = [
        (
            &["--graph", "hypercube", "--nodes", "16", "--agents", "8"],
            "hypercube",
            "16",
            "32",
        ),
        (
            &["--graph", "hypercube", "--nodes", "1", "--agents", "1"],
            "hypercube",
            "1",
            "0",
        ),
        (
            &["--graph", "bipartite", "--nodes", "8", "--agents", "5"],
            "bipartite",
            "8",
            "16",
        ),
        (
            &["--graph", "bipartite:2", "--nodes", "9", "--agents", "5"],
            "bipartite:2",
            "9",
            "14",
        ),
        (
            &["--graph", "balanced-tree", "--nodes", "15", "--agents", "9"],
            "balanced-tree:2",
            "15",
            "14",
        ),
        (
            &[
                "--graph",
                "balanced-tree:3",
                "--nodes",
                "13",
                "--agents",
                "9",
            ],
            "balanced-tree:3",
            "13",
            "12",
        ),
    ];
    for (args, model, nodes, edges) in cases {
        let json = stdout(&walk(args));
        assert_eq!(field(&json, "graph_model"), model, "{args:?}");
        assert_eq!(field(&json, "nodes"), nodes, "{args:?}");
        assert_eq!(field(&json, "edges"), edges, "{args:?}");
        assert!(completed(&json), "{args:?}: {json}");
    }
}

#[test]
fn the_new_graphs_also_run_the_classic_algorithms_and_validate() {
    for graph in ["hypercube", "bipartite", "balanced-tree"] {
        let nodes = if graph == "balanced-tree" { "15" } else { "16" };
        let text = stdout(&ccm(&[
            "run",
            "--algorithm",
            "drop-and-freeze",
            "--graph",
            graph,
            "--nodes",
            nodes,
            "--agents",
            "6",
        ]));
        assert!(text.contains(",true,completed,"), "{graph}: {text}");
        let valid = stdout(&ccm(&[
            "validate", "--graph", graph, "--nodes", nodes, "--agents", "3",
        ]));
        assert!(valid.starts_with("valid graph="), "{valid}");
    }
}

#[test]
fn impossible_graph_sizes_and_parameters_are_refused() {
    for args in [
        ["--graph", "hypercube", "--nodes", "12", "--agents", "2"],
        ["--graph", "balanced-tree", "--nodes", "10", "--agents", "2"],
        ["--graph", "bipartite:9", "--nodes", "9", "--agents", "2"],
        [
            "--graph",
            "balanced-tree:1",
            "--nodes",
            "3",
            "--agents",
            "2",
        ],
    ] {
        let error = stderr_of_failure(&walk(&args));
        assert!(error.contains("Graph("), "{args:?}: {error}");
    }
    let error = stderr_of_failure(&walk(&["--graph", "bipartite:x"]));
    assert!(error.contains("invalid value"), "{error}");
}

#[test]
fn grid_and_tree_keep_their_flags() {
    let json = stdout(&walk(&[
        "--graph", "grid:4", "--nodes", "12", "--agents", "6",
    ]));
    assert_eq!(field(&json, "graph_model"), "grid:4");
    assert_eq!(field(&json, "edges"), "17");
    let json = stdout(&walk(&[
        "--graph", "tree:3", "--nodes", "10", "--agents", "5",
    ]));
    assert_eq!(field(&json, "graph_model"), "tree:3");
}

// --- S#14: dynamics --------------------------------------------------------

#[test]
fn dynamics_flag_selects_static_one_interval_and_periodic_edges() {
    for (flag, label) in [
        ("static", "static"),
        ("1-interval", "1-interval"),
        ("periodic:3", "periodic:3"),
    ] {
        let json = stdout(&walk(&[
            "--graph",
            "grid:3",
            "--nodes",
            "12",
            "--agents",
            "8",
            "--dynamics",
            flag,
        ]));
        assert_eq!(field(&json, "dynamics"), label);
        assert!(completed(&json), "{flag}: {json}");
    }
}

#[test]
fn dynamics_change_the_run_and_are_reproducible() {
    let run = |dynamics: &str| {
        stdout(&walk(&[
            "--graph",
            "cycle",
            "--nodes",
            "16",
            "--agents",
            "16",
            "--dynamics",
            dynamics,
            "--seed",
            "5",
        ]))
    };
    assert_eq!(run("periodic:2"), run("periodic:2"));
    assert_eq!(run("1-interval"), run("1-interval"));
    assert_ne!(run("static"), run("periodic:2"));
}

#[test]
fn bad_dynamics_are_refused() {
    for bad in [
        "periodic:1",
        "periodic:0",
        "periodic:x",
        "temporal",
        "periodic",
    ] {
        let error = stderr_of_failure(&walk(&["--dynamics", bad]));
        assert!(!error.is_empty(), "{bad}");
    }
    let error = stderr_of_failure(&walk(&["--dynamics", "periodic:1"]));
    assert!(error.contains("at least 2"), "{error}");
}

// --- S#15: direction -------------------------------------------------------

#[test]
fn direction_flag_builds_directed_graphs() {
    let json = stdout(&walk(&[
        "--graph",
        "cycle",
        "--nodes",
        "9",
        "--agents",
        "9",
        "--direction",
        "directed",
    ]));
    assert_eq!(field(&json, "direction"), "directed");
    assert_eq!(
        field(&json, "edges"),
        "9",
        "a directed cycle has one arc per node"
    );
    assert_eq!(field(&json, "rounds"), "9");
    assert!(completed(&json));

    let json = stdout(&walk(&[
        "--graph",
        "complete",
        "--nodes",
        "6",
        "--agents",
        "6",
        "--direction",
        "directed",
    ]));
    assert_eq!(
        field(&json, "edges"),
        "30",
        "both arcs of each of the 15 edges"
    );
    assert!(completed(&json));

    let json = stdout(&walk(&[
        "--graph",
        "path",
        "--nodes",
        "6",
        "--agents",
        "3",
        "--direction",
        "undirected",
    ]));
    assert_eq!(field(&json, "direction"), "undirected");
    assert_eq!(field(&json, "edges"), "5");
}

#[test]
fn directed_graphs_work_with_every_port_assignment_and_dynamics() {
    for ports in ["canonical", "random", "adversarial"] {
        let json = stdout(&walk(&[
            "--graph",
            "hypercube",
            "--nodes",
            "8",
            "--agents",
            "8",
            "--direction",
            "directed",
            "--ports",
            ports,
            "--dynamics",
            "1-interval",
        ]));
        assert!(completed(&json), "{ports}: {json}");
    }
    let error = stderr_of_failure(&walk(&["--direction", "sideways"]));
    assert!(error.contains("unknown direction"), "{error}");
}

// --- S#16: faults ----------------------------------------------------------

#[test]
fn faults_flag_records_crash_and_byzantine_counts() {
    let json = stdout(&walk(&[
        "--graph", "complete", "--nodes", "10", "--agents", "8", "--faults", "crash:2",
    ]));
    assert_eq!(field(&json, "faults"), "crash:2");
    assert_eq!(field(&json, "faults_configured"), "2");
    assert!(field(&json, "faults_crashed").parse::<u32>().unwrap() <= 2);
    assert_eq!(field(&json, "faults_byzantine"), "0");
    assert!(completed(&json));

    for (flag, label) in [
        ("weak-byzantine:2", "weak-byzantine:2"),
        ("strong-byzantine:2", "strong-byzantine:2"),
    ] {
        let json = stdout(&walk(&[
            "--graph", "complete", "--nodes", "12", "--agents", "8", "--faults", flag,
        ]));
        assert_eq!(field(&json, "faults"), label);
        assert_eq!(field(&json, "faults_configured"), "2");
        assert_eq!(field(&json, "faults_byzantine"), "2");
        assert_eq!(field(&json, "faults_crashed"), "0");
        assert_eq!(
            field(&json, "settlements"),
            "6",
            "only honest agents settle"
        );
        assert!(completed(&json), "{flag}: {json}");
    }

    let json = stdout(&walk(&["--faults", "none"]));
    assert_eq!(field(&json, "faults"), "none");
    assert_eq!(field(&json, "faults_configured"), "0");
}

#[test]
fn invalid_faults_are_refused() {
    for bad in [
        "crash:0",
        "crash",
        "byzantine:1",
        "crash:x",
        "weak-byzantine:0",
    ] {
        assert!(
            !stderr_of_failure(&walk(&["--faults", bad])).is_empty(),
            "{bad}"
        );
    }
    let error = stderr_of_failure(&walk(&["--agents", "4", "--faults", "crash:9"]));
    assert!(error.contains("InvalidFaults"), "{error}");
}

// --- S#17: communication and whiteboards ----------------------------------

#[test]
fn comm_flag_selects_the_communication_radius() {
    for (flag, label) in [
        ("local", "local"),
        ("h-hop:2", "h-hop:2"),
        ("global", "global"),
    ] {
        let json = stdout(&walk(&[
            "--graph", "cycle", "--nodes", "20", "--agents", "10", "--comm", flag,
        ]));
        assert_eq!(field(&json, "communication"), label);
        assert!(completed(&json), "{flag}: {json}");
    }
    let moves = |flag: &str| -> u64 {
        field(
            &stdout(&walk(&[
                "--graph", "cycle", "--nodes", "30", "--agents", "15", "--comm", flag,
            ])),
            "agent_moves",
        )
        .parse()
        .unwrap()
    };
    assert!(moves("global") < moves("local"));
    assert!(moves("h-hop:3") < moves("local"));
}

#[test]
fn whiteboard_flag_works_with_silent_agents() {
    let json = stdout(&walk(&[
        "--graph",
        "complete",
        "--nodes",
        "8",
        "--agents",
        "8",
        "--comm",
        "none",
        "--whiteboard",
        "bits:4",
    ]));
    assert_eq!(field(&json, "communication"), "none");
    assert_eq!(field(&json, "node_memory"), "whiteboard:4");
    assert_eq!(field(&json, "peak_whiteboard_bits"), "1");
    assert!(completed(&json));

    let json = stdout(&walk(&["--whiteboard", "none"]));
    assert_eq!(field(&json, "node_memory"), "none");
    assert_eq!(field(&json, "peak_whiteboard_bits"), "null");

    // Without a whiteboard, silent agents still sense occupancy and settle.
    let json = stdout(&walk(&["--comm", "none", "--agents", "1"]));
    assert_eq!(field(&json, "communication"), "none");
    assert!(completed(&json), "{json}");
    // They cannot count settlers, so a crowded node is refused.
    let error = stderr_of_failure(&walk(&[
        "--comm",
        "none",
        "--nodes",
        "4",
        "--agents",
        "9",
        "--allow-crowded",
    ]));
    assert!(error.contains("count"), "{error}");
}

#[test]
fn invalid_comm_and_whiteboard_values_are_refused() {
    for args in [
        ["--comm", "h-hop:0"],
        ["--comm", "h-hop"],
        ["--comm", "radio"],
        ["--whiteboard", "bits:0"],
        ["--whiteboard", "bits"],
        ["--whiteboard", "tape"],
    ] {
        assert!(!stderr_of_failure(&walk(&args)).is_empty(), "{args:?}");
    }
}

// --- S#18: IDs and count ---------------------------------------------------

#[test]
fn id_flags_select_the_visibility_models() {
    for (ids, nodes) in [
        ("unique", "anonymous"),
        ("homonymous", "anonymous"),
        ("anonymous", "labelled"),
    ] {
        let json = stdout(&walk(&[
            "--graph",
            "complete",
            "--nodes",
            "8",
            "--agents",
            "8",
            "--agent-ids",
            ids,
            "--node-ids",
            nodes,
        ]));
        assert_eq!(field(&json, "agent_ids"), ids);
        assert_eq!(field(&json, "node_ids"), nodes);
        assert!(completed(&json), "{ids}/{nodes}: {json}");
    }
    assert!(stderr_of_failure(&walk(&["--agent-ids", "secret"])).contains("unknown agent ids"));
    assert!(stderr_of_failure(&walk(&["--node-ids", "secret"])).contains("unknown node ids"));
}

#[test]
fn allow_crowded_opts_into_more_agents_than_nodes() {
    let refused = stderr_of_failure(&walk(&[
        "--graph", "complete", "--nodes", "6", "--agents", "9",
    ]));
    assert!(refused.contains("TooManyAgents"), "{refused}");

    let json = stdout(&walk(&[
        "--graph",
        "complete",
        "--nodes",
        "6",
        "--agents",
        "9",
        "--allow-crowded",
    ]));
    assert_eq!(field(&json, "agents"), "9");
    assert_eq!(field(&json, "settlements"), "9");
    assert_eq!(field(&json, "allow_crowded"), "true");
    assert!(completed(&json));

    // The default keeps k <= n for every algorithm, with or without the flag
    // on an algorithm that cannot run crowded.
    let error = stderr_of_failure(&ccm(&[
        "run",
        "--algorithm",
        "rooted-disp",
        "--graph",
        "complete",
        "--nodes",
        "6",
        "--agents",
        "9",
        "--allow-crowded",
    ]));
    assert!(error.contains("classic model"), "{error}");
    let error = stderr_of_failure(&ccm(&[
        "run",
        "--algorithm",
        "rooted-disp",
        "--graph",
        "complete",
        "--nodes",
        "6",
        "--agents",
        "9",
    ]));
    assert!(error.contains("TooManyAgents"), "{error}");
}

// --- S#19: randomized algorithm -------------------------------------------

#[test]
fn random_walk_disp_is_seeded_and_selectable_by_name() {
    for name in ["random-walk-disp", "random_walk_disp", "random-walk"] {
        let json = stdout(&ccm(&[
            "run",
            "--algorithm",
            name,
            "--json",
            "--graph",
            "grid:4",
            "--nodes",
            "12",
            "--agents",
            "8",
        ]));
        assert_eq!(field(&json, "algorithm"), "random_walk_disp");
        assert_eq!(field(&json, "algorithm_kind"), "reference");
        assert!(completed(&json));
    }
    let run = |seed: &str| {
        stdout(&walk(&[
            "--graph", "grid:5", "--nodes", "25", "--agents", "20", "--seed", seed,
        ]))
    };
    assert_eq!(run("3"), run("3"));
    let moves: std::collections::BTreeSet<String> = (0..8)
        .map(|seed| field(&run(&seed.to_string()), "agent_moves"))
        .collect();
    assert!(moves.len() > 2, "{moves:?}");
}

#[test]
fn random_walk_disp_csv_keeps_the_frozen_header() {
    let text = stdout(&ccm(&[
        "run",
        "--algorithm",
        "random-walk-disp",
        "--graph",
        "hypercube",
        "--nodes",
        "8",
        "--agents",
        "4",
    ]));
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let row: Vec<&str> = lines.next().unwrap().split(',').collect();
    assert_eq!(header.len(), 40);
    assert_eq!(header.len(), row.len());
    assert_eq!(header[34], "peak_logical_memory_words");
    assert_eq!(header[39], "memory_bits_per_agent");
    assert_eq!(row[0], "random_walk_disp");
    assert_eq!(row[11], "true");
}

#[test]
fn sweep_runs_the_randomized_walk_across_seeds() {
    let text = stdout(&ccm(&[
        "sweep",
        "--algorithm",
        "random-walk-disp",
        "--graph",
        "hypercube",
        "--nodes",
        "8,16",
        "--agents",
        "4",
        "--seed",
        "1,2,3",
        "--workers",
        "2",
        "--faults",
        "crash:1",
        "--comm",
        "h-hop:2",
    ]));
    assert_eq!(text.lines().count(), 1 + 6);
    assert!(text
        .lines()
        .skip(1)
        .all(|row| row.contains(",true,completed,")));
}

#[test]
fn classic_algorithms_are_untouched_by_the_new_defaults() {
    let text = stdout(&ccm(&[
        "run",
        "--algorithm",
        "rooted-disp",
        "--graph",
        "star",
        "--nodes",
        "9",
        "--agents",
        "9",
    ]));
    assert!(text.contains(",true,completed,"), "{text}");
    for flag in [
        ["--dynamics", "1-interval"],
        ["--direction", "directed"],
        ["--faults", "crash:1"],
        ["--comm", "global"],
        ["--whiteboard", "bits:2"],
        ["--agent-ids", "anonymous"],
        ["--node-ids", "labelled"],
    ] {
        let mut args = vec![
            "run",
            "--algorithm",
            "drop-and-freeze",
            "--graph",
            "complete",
        ];
        args.extend_from_slice(&flag);
        let error = stderr_of_failure(&ccm(&args));
        assert!(error.contains("classic model"), "{flag:?}: {error}");
    }
}

#[test]
fn mis_is_refused_under_every_non_default_axis() {
    for flag in [
        ["--dynamics", "1-interval"],
        ["--direction", "directed"],
        ["--faults", "crash:1"],
        ["--comm", "global"],
        ["--whiteboard", "bits:2"],
        ["--agent-ids", "anonymous"],
        ["--node-ids", "labelled"],
    ] {
        let mut args = vec![
            "run",
            "--algorithm",
            "mis",
            "--graph",
            "complete",
            "--nodes",
            "6",
            "--agents",
            "6",
            "--placement",
            "single",
        ];
        args.extend_from_slice(&flag);
        let error = stderr_of_failure(&ccm(&args));
        assert!(error.contains("classic model"), "{flag:?}: {error}");
    }
}

#[test]
fn mis_general_is_refused_under_every_non_default_axis() {
    for flag in [
        ["--dynamics", "1-interval"],
        ["--direction", "directed"],
        ["--faults", "crash:1"],
        ["--comm", "global"],
        ["--whiteboard", "bits:2"],
        ["--agent-ids", "anonymous"],
        ["--node-ids", "labelled"],
    ] {
        let mut args = vec![
            "run",
            "--algorithm",
            "mis-general",
            "--graph",
            "complete",
            "--nodes",
            "6",
            "--agents",
            "6",
        ];
        args.extend_from_slice(&flag);
        let error = stderr_of_failure(&ccm(&args));
        assert!(error.contains("classic model"), "{flag:?}: {error}");
    }
}

// --- the combined smoke runs ----------------------------------------------

#[test]
fn every_axis_can_be_combined_in_one_run() {
    let json = stdout(&walk(&[
        "--graph",
        "hypercube",
        "--nodes",
        "16",
        "--agents",
        "10",
        "--ports",
        "random",
        "--placement",
        "uniform:3",
        "--seed",
        "11",
        "--dynamics",
        "1-interval",
        "--direction",
        "directed",
        "--faults",
        "weak-byzantine:1",
        "--comm",
        "h-hop:2",
        "--whiteboard",
        "bits:2",
        "--agent-ids",
        "homonymous",
        "--node-ids",
        "labelled",
    ]));
    assert_eq!(field(&json, "dynamics"), "1-interval");
    assert_eq!(field(&json, "direction"), "directed");
    assert_eq!(field(&json, "faults"), "weak-byzantine:1");
    assert_eq!(field(&json, "communication"), "h-hop:2");
    assert_eq!(field(&json, "node_memory"), "whiteboard:2");
    assert_eq!(field(&json, "agent_ids"), "homonymous");
    assert_eq!(field(&json, "node_ids"), "labelled");
    assert_eq!(field(&json, "faults_byzantine"), "1");
    assert!(completed(&json), "{json}");
}

#[test]
fn smoke_runs_from_the_task_description() {
    for args in [
        &["--graph", "hypercube", "--nodes", "16", "--agents", "8"][..],
        &["--faults", "crash:1", "--agents", "6"],
        &["--comm", "h-hop:2", "--agents", "6"],
        &[
            "--graph",
            "hypercube",
            "--nodes",
            "16",
            "--agents",
            "8",
            "--faults",
            "crash:1",
            "--comm",
            "h-hop:2",
        ],
    ] {
        let json = stdout(&walk(args));
        assert!(
            json.starts_with("[{") && json.trim_end().ends_with("}]"),
            "{json}"
        );
        assert!(completed(&json), "{args:?}: {json}");
    }
}

// --- validate and run make the same preflight ------------------------------

#[test]
fn validate_refuses_what_run_refuses() {
    // Each request is one `ccm run` rejects in its preflight, before any
    // simulation; `ccm validate` must reject it too, with the same message.
    let cases: [&[&str]; 4] = [
        // A classic algorithm under a non-default axis.
        &["--algorithm", "rooted-disp", "--faults", "crash:1"],
        // A rooted-only algorithm under a scattered placement.
        &["--algorithm", "p1tree", "--placement", "dispersed"],
        // A non-synchronous scheduler for an algorithm that is synchronous.
        &[
            "--algorithm",
            "drop-and-freeze",
            "--scheduler",
            "asynchronous",
        ],
        // Crowded and silent: the agents cannot count a crowded node.
        &[
            "--algorithm",
            "random-walk-disp",
            "--comm",
            "none",
            "--nodes",
            "4",
            "--agents",
            "9",
            "--allow-crowded",
        ],
    ];
    for extra in cases {
        let mut run_args = vec!["run"];
        run_args.extend_from_slice(extra);
        let mut validate_args = vec!["validate"];
        validate_args.extend_from_slice(extra);
        let run_error = stderr_of_failure(&ccm(&run_args));
        let validate_error = stderr_of_failure(&ccm(&validate_args));
        assert_eq!(run_error, validate_error, "{extra:?}");
    }
    // And a request that runs also validates.
    let ok = [
        "--algorithm",
        "random-walk-disp",
        "--comm",
        "none",
        "--agents",
        "1",
    ];
    let mut args = vec!["validate"];
    args.extend_from_slice(&ok);
    assert!(stdout(&ccm(&args)).starts_with("valid "));
}
