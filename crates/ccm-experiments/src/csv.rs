use crate::runner::{
    algorithm_kind, algorithm_label, scheduler_label, termination_label, time_unit, RunResult,
};
use ccm_core::{AgentOutput, Algorithm, MisColour};
use std::fmt::Write as _;

/// Stable tabular schema: exactly one row per independent simulation trial.
pub const CSV_HEADER: &str = "algorithm,algorithm_version,git_commit,graph_model,port_assignment,placement,nodes,edges,agents,seed,starts,completed,termination,rounds,macro_rounds,probe_rounds,movement_rounds,agent_moves,edge_traversals,port_probes,probe_out_traversals,probe_back_traversals,settlements,backtracks,group_moves,maximum_group_size,maximum_simultaneously_unsettled,maximum_tree_depth,peak_owned_nodes,scout_operations,vacates,chase_operations,follow_operations,retraces,peak_logical_memory_words,algorithm_kind,scheduler,time_unit,labels,memory_bits_per_agent\n";

/// Serializes rows without adding a filesystem or CSV-library dependency.
/// Values containing commas, quotes, or newlines are RFC-4180 escaped.
#[must_use]
pub fn results_to_csv(results: &[RunResult]) -> String {
    let mut output = String::with_capacity(CSV_HEADER.len() + results.len() * 256);
    output.push_str(CSV_HEADER);
    for result in results {
        let starts = result
            .starts
            .iter()
            .map(|node| node.0.to_string())
            .collect::<Vec<_>>()
            .join(";");
        let values = [
            algorithm_label(result.algorithm).to_owned(),
            result.algorithm_version.to_owned(),
            result.git_commit.to_owned(),
            result.graph_family.clone(),
            result.port_assignment.to_owned(),
            result.placement.clone(),
            result.nodes.to_string(),
            result.edges.to_string(),
            result.agents.to_string(),
            result.seed.to_string(),
            starts,
            result.completed().to_string(),
            termination_label(&result.termination).to_owned(),
            result.metrics.rounds.to_string(),
            result.metrics.macro_rounds.to_string(),
            result.metrics.probe_rounds.to_string(),
            result.metrics.movement_rounds.to_string(),
            result.metrics.agent_moves.to_string(),
            result.metrics.edge_traversals.to_string(),
            result.metrics.port_probes.to_string(),
            result.metrics.probe_out_traversals.to_string(),
            result.metrics.probe_back_traversals.to_string(),
            result.metrics.settlements.to_string(),
            result.metrics.backtracks.to_string(),
            result.metrics.group_moves.to_string(),
            result.metrics.maximum_group_size.to_string(),
            result.metrics.maximum_simultaneously_unsettled.to_string(),
            result.metrics.maximum_tree_depth.to_string(),
            result.metrics.peak_owned_nodes.to_string(),
            result.metrics.scout_operations.to_string(),
            result.metrics.vacates.to_string(),
            result.metrics.chase_operations.to_string(),
            result.metrics.follow_operations.to_string(),
            result.metrics.retraces.to_string(),
            result.metrics.peak_logical_memory_words.to_string(),
            algorithm_kind(result.algorithm).to_owned(),
            scheduler_label(result.scheduler),
            time_unit(result.scheduler).to_owned(),
            result
                .labels
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(";"),
            result
                .memory_bits_per_agent
                .map_or_else(String::new, |bits| bits.to_string()),
        ];
        for (index, value) in values.iter().enumerate() {
            if index != 0 {
                output.push(',');
            }
            write_csv_value(&mut output, value);
        }
        output.push('\n');
    }
    output
}

/// Serializes rows as a JSON array without external dependencies.
#[must_use]
#[allow(clippy::too_many_lines)] // one flat serializer: splitting it would only scatter the field list
pub fn results_to_json(results: &[RunResult]) -> String {
    let mut output = String::with_capacity(results.len() * 512 + 2);
    output.push('[');
    for (index, result) in results.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        output.push('{');
        write_json_str_field(
            &mut output,
            "algorithm",
            algorithm_label(result.algorithm),
            true,
        );
        write_json_str_field(
            &mut output,
            "algorithm_version",
            result.algorithm_version,
            false,
        );
        write_json_str_field(&mut output, "git_commit", result.git_commit, false);
        write_json_str_field(&mut output, "graph_model", &result.graph_family, false);
        write_json_str_field(
            &mut output,
            "port_assignment",
            result.port_assignment,
            false,
        );
        write_json_str_field(&mut output, "placement", &result.placement, false);
        write_json_num_field(&mut output, "nodes", result.nodes);
        write_json_num_field(&mut output, "edges", result.edges);
        write_json_num_field(&mut output, "agents", result.agents);
        write_json_num_field(&mut output, "seed", result.seed);
        output.push_str(",\"starts\":[");
        for (i, node) in result.starts.iter().enumerate() {
            if i != 0 {
                output.push(',');
            }
            output.push_str(&node.0.to_string());
        }
        output.push(']');
        output.push_str(",\"completed\":");
        output.push_str(if result.completed() { "true" } else { "false" });
        write_json_str_field(
            &mut output,
            "termination",
            termination_label(&result.termination),
            false,
        );
        write_json_num_field(&mut output, "rounds", result.metrics.rounds);
        write_json_num_field(&mut output, "macro_rounds", result.metrics.macro_rounds);
        write_json_num_field(&mut output, "probe_rounds", result.metrics.probe_rounds);
        write_json_num_field(
            &mut output,
            "movement_rounds",
            result.metrics.movement_rounds,
        );
        write_json_num_field(&mut output, "agent_moves", result.metrics.agent_moves);
        write_json_num_field(
            &mut output,
            "edge_traversals",
            result.metrics.edge_traversals,
        );
        write_json_num_field(&mut output, "port_probes", result.metrics.port_probes);
        write_json_num_field(&mut output, "settlements", result.metrics.settlements);
        write_json_num_field(&mut output, "backtracks", result.metrics.backtracks);
        write_json_num_field(
            &mut output,
            "peak_logical_memory_words",
            result.metrics.peak_logical_memory_words,
        );
        write_json_str_field(
            &mut output,
            "algorithm_kind",
            algorithm_kind(result.algorithm),
            false,
        );
        write_json_str_field(
            &mut output,
            "scheduler",
            &scheduler_label(result.scheduler),
            false,
        );
        write_json_str_field(&mut output, "time_unit", time_unit(result.scheduler), false);
        output.push_str(",\"labels\":[");
        for (i, label) in result.labels.iter().enumerate() {
            if i != 0 {
                output.push(',');
            }
            output.push_str(&label.to_string());
        }
        output.push(']');
        output.push_str(",\"final_positions\":");
        match &result.final_positions {
            Some(positions) => {
                output.push('[');
                for (i, node) in positions.iter().enumerate() {
                    if i != 0 {
                        output.push(',');
                    }
                    output.push_str(&node.0.to_string());
                }
                output.push(']');
            }
            None => output.push_str("null"),
        }
        output.push_str(",\"settled_agents\":");
        match result.settled_agents {
            Some(count) => output.push_str(&count.to_string()),
            None => output.push_str("null"),
        }
        output.push_str(",\"memory_bits_per_agent\":");
        match result.memory_bits_per_agent {
            Some(bits) => output.push_str(&bits.to_string()),
            None => output.push_str("null"),
        }
        // The assumption axes and fault counts live in the JSON only: the CSV
        // schema is frozen by the golden sweep.
        let model = &result.assumptions;
        write_json_str_field(&mut output, "dynamics", &model.dynamics.label(), false);
        write_json_str_field(&mut output, "direction", model.direction.label(), false);
        write_json_str_field(&mut output, "faults", &model.faults.label(), false);
        write_json_str_field(
            &mut output,
            "communication",
            &model.communication.label(),
            false,
        );
        write_json_str_field(
            &mut output,
            "node_memory",
            &model.node_memory.label(),
            false,
        );
        write_json_str_field(&mut output, "agent_ids", model.agent_ids.label(), false);
        write_json_str_field(&mut output, "node_ids", model.node_ids.label(), false);
        output.push_str(",\"allow_crowded\":");
        output.push_str(if model.allow_crowded { "true" } else { "false" });
        write_json_num_field(
            &mut output,
            "faults_configured",
            result.fault_report.configured,
        );
        write_json_num_field(&mut output, "faults_crashed", result.fault_report.crashed);
        write_json_num_field(
            &mut output,
            "faults_byzantine",
            result.fault_report.byzantine,
        );
        output.push_str(",\"peak_whiteboard_bits\":");
        match result.peak_whiteboard_bits {
            Some(bits) => output.push_str(&bits.to_string()),
            None => output.push_str("null"),
        }
        if matches!(
            result.algorithm,
            Algorithm::BfsTree | Algorithm::LeaderElectionBfs
        ) {
            output.push_str(",\"bfs_tree\":");
            if let Some(outputs) = &result.outputs {
                output.push('[');
                for (i, entry) in outputs.iter().enumerate() {
                    if i != 0 {
                        output.push(',');
                    }
                    if let AgentOutput::BfsTree {
                        depth,
                        parent,
                        children,
                    } = entry
                    {
                        let port = parent.map_or(-1, |p| i32::from(p.0));
                        write!(output, "[{depth},{port},{children}]").expect("writing to a String");
                    } else {
                        output.push_str("null");
                    }
                }
                output.push(']');
            } else {
                output.push_str("null");
            }
        }
        // MIS only: each agent's colour in agent-ID order. Written for no other
        // algorithm, so their JSON is unchanged.
        if matches!(result.algorithm, Algorithm::Mis | Algorithm::MisGeneral) {
            output.push_str(",\"mis_colours\":");
            match &result.outputs {
                Some(outputs) => {
                    output.push('[');
                    for (i, agent_output) in outputs.iter().enumerate() {
                        if i != 0 {
                            output.push(',');
                        }
                        output.push_str(match agent_output {
                            AgentOutput::Mis {
                                colour: MisColour::Black,
                            } => "\"black\"",
                            AgentOutput::Mis {
                                colour: MisColour::Grey,
                            } => "\"grey\"",
                            AgentOutput::BfsTree { .. } | AgentOutput::Leader { .. } => "null",
                        });
                    }
                    output.push(']');
                }
                None => output.push_str("null"),
            }
        }
        output.push('}');
    }
    output.push_str("]\n");
    output
}

fn write_json_str_field(output: &mut String, key: &str, value: &str, first: bool) {
    if !first {
        output.push(',');
    }
    output.push('"');
    output.push_str(key);
    output.push_str("\":\"");
    for ch in value.chars() {
        match ch {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            c => output.push(c),
        }
    }
    output.push('"');
}

fn write_json_num_field<T: std::fmt::Display>(output: &mut String, key: &str, value: T) {
    output.push_str(",\"");
    output.push_str(key);
    output.push_str("\":");
    output.push_str(&value.to_string());
}

fn write_csv_value(output: &mut String, value: &str) {
    if value
        .chars()
        .any(|character| matches!(character, ',' | '"' | '\n' | '\r'))
    {
        output.push('"');
        output.push_str(&value.replace('"', "\"\""));
        output.push('"');
    } else {
        output.push_str(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccm_core::{Algorithm, ComplexityMetrics, NodeId, SchedulerModel, Termination};

    fn result(algorithm: Algorithm) -> RunResult {
        RunResult {
            algorithm,
            algorithm_version: "0.1.0",
            git_commit: "test-commit",
            graph_family: "path".to_owned(),
            port_assignment: "canonical",
            placement: "single:0".to_owned(),
            nodes: 3,
            edges: 2,
            agents: 3,
            seed: 4,
            starts: vec![NodeId(0), NodeId(0), NodeId(0)],
            termination: Termination::Completed,
            metrics: ComplexityMetrics::default(),
            scheduler: SchedulerModel::Synchronous,
            outputs: None,
            labels: Vec::new(),
            memory_bits_per_agent: None,
            assumptions: ccm_core::ModelAssumptions::default(),
            fault_report: ccm_core::FaultReport::default(),
            peak_whiteboard_bits: None,
            final_positions: None,
            settled_agents: None,
        }
    }

    #[test]
    fn json_carries_the_final_state_when_a_run_reports_it() {
        let mut row = result(Algorithm::RootedDisp);
        assert!(results_to_json(&[row.clone()])
            .contains("\"final_positions\":null,\"settled_agents\":null"));
        row.final_positions = Some(vec![NodeId(2), NodeId(0), NodeId(1)]);
        row.settled_agents = Some(3);
        assert!(
            results_to_json(&[row]).contains("\"final_positions\":[2,0,1],\"settled_agents\":3")
        );
    }

    #[test]
    fn csv_has_header_and_one_row_per_result() {
        let row = result(Algorithm::DropAndFreeze);
        let csv = results_to_csv(&[row.clone(), row]);
        assert_eq!(csv.lines().count(), 3);
        assert!(csv.starts_with(CSV_HEADER.trim_end()));
        assert!(csv.contains(
            "drop_and_freeze,0.1.0,test-commit,path,canonical,single:0,3,2,3,4,0;0;0,true,completed"
        ));
    }

    fn column(name: &str) -> usize {
        CSV_HEADER
            .trim_end()
            .split(',')
            .position(|column| column == name)
            .unwrap_or_else(|| panic!("no {name} column"))
    }

    fn cell(row: &RunResult, name: &str) -> String {
        let csv = results_to_csv(std::slice::from_ref(row));
        let cells: Vec<String> = csv
            .lines()
            .nth(1)
            .unwrap()
            .split(',')
            .map(str::to_owned)
            .collect();
        assert_eq!(cells.len(), CSV_HEADER.trim_end().split(',').count());
        cells[column(name)].clone()
    }

    /// New columns are appended, so every older column keeps its position.
    #[test]
    fn columns_are_only_ever_appended() {
        assert_eq!(column("peak_logical_memory_words"), 34);
        assert_eq!(column("algorithm_kind"), 35);
        assert_eq!(column("scheduler"), 36);
        assert_eq!(column("time_unit"), 37);
        assert_eq!(column("labels"), 38);
        assert_eq!(column("memory_bits_per_agent"), 39);
    }

    #[test]
    fn algorithm_kind_marks_legacy_baselines() {
        for (algorithm, kind) in [
            (Algorithm::DropAndFreeze, "legacy_baseline"),
            (Algorithm::HelpByScouts, "legacy_baseline"),
            (Algorithm::P1Tree, "paper"),
            (Algorithm::RootedAsync, "paper"),
            (Algorithm::RootedDisp, "paper"),
            (Algorithm::GeneralDisp, "paper"),
            (Algorithm::LeaderElection, "paper"),
            (Algorithm::Rendezvous, "paper"),
            (Algorithm::RandomWalkDisp, "reference"),
            (Algorithm::FaultTolerantDisp, "paper"),
            (Algorithm::DynamicDisp, "paper"),
            (Algorithm::Mis, "paper"),
            (Algorithm::BfsTree, "paper"),
            (Algorithm::LeaderElectionBfs, "paper"),
            (Algorithm::MisGeneral, "paper"),
        ] {
            assert_eq!(
                cell(&result(algorithm), "algorithm_kind"),
                kind,
                "{algorithm:?}"
            );
        }
    }

    /// Rounds and epochs are not comparable, so each row says which it holds.
    #[test]
    fn every_row_names_its_scheduler_and_time_unit() {
        let mut row = result(Algorithm::RootedAsync);
        for (scheduler, label, unit) in [
            (SchedulerModel::Synchronous, "synchronous", "round"),
            (SchedulerModel::Asynchronous, "asynchronous", "epoch"),
            (SchedulerModel::Interleaved, "interleaved", "epoch"),
            (
                SchedulerModel::Starved {
                    agent: 2,
                    period: 9,
                },
                "starved:2:9",
                "epoch",
            ),
        ] {
            row.scheduler = scheduler;
            assert_eq!(cell(&row, "scheduler"), label);
            assert_eq!(cell(&row, "time_unit"), unit);
        }
    }

    #[test]
    fn json_records_every_assumption_axis_and_the_fault_counts() {
        use ccm_core::{
            AgentIdModel, CommunicationModel, EdgeDirection, EdgeDynamics, FaultModel, FaultReport,
            ModelAssumptions, NodeIdModel, NodeMemoryModel,
        };
        let mut row = result(Algorithm::RandomWalkDisp);
        let classic = results_to_json(std::slice::from_ref(&row));
        for fragment in [
            "\"dynamics\":\"static\"",
            "\"direction\":\"undirected\"",
            "\"faults\":\"none\"",
            "\"communication\":\"local\"",
            "\"node_memory\":\"none\"",
            "\"agent_ids\":\"unique\"",
            "\"node_ids\":\"anonymous\"",
            "\"allow_crowded\":false",
            "\"faults_configured\":0",
            "\"peak_whiteboard_bits\":null",
        ] {
            assert!(classic.contains(fragment), "{fragment} in {classic}");
        }
        row.assumptions = ModelAssumptions {
            dynamics: EdgeDynamics::Periodic { period: 3 },
            direction: EdgeDirection::Directed,
            faults: FaultModel::StrongByzantine { count: 2 },
            communication: CommunicationModel::HHop(2),
            node_memory: NodeMemoryModel::Whiteboard { max_bits: 4 },
            agent_ids: AgentIdModel::Homonymous,
            node_ids: NodeIdModel::Labelled,
            allow_crowded: true,
        };
        row.fault_report = FaultReport {
            configured: 2,
            crashed: 0,
            byzantine: 2,
        };
        row.peak_whiteboard_bits = Some(1);
        let json = results_to_json(&[row]);
        for fragment in [
            "\"dynamics\":\"periodic:3\"",
            "\"direction\":\"directed\"",
            "\"faults\":\"strong-byzantine:2\"",
            "\"communication\":\"h-hop:2\"",
            "\"node_memory\":\"whiteboard:4\"",
            "\"agent_ids\":\"homonymous\"",
            "\"node_ids\":\"labelled\"",
            "\"allow_crowded\":true",
            "\"faults_configured\":2",
            "\"faults_crashed\":0",
            "\"faults_byzantine\":2",
            "\"peak_whiteboard_bits\":1",
        ] {
            assert!(json.contains(fragment), "{fragment} in {json}");
        }
    }

    /// The CSV schema does not change with the assumption axes.
    #[test]
    fn csv_ignores_the_assumption_axes() {
        let mut row = result(Algorithm::RandomWalkDisp);
        let before = results_to_csv(std::slice::from_ref(&row));
        row.assumptions.allow_crowded = true;
        row.fault_report.crashed = 3;
        assert_eq!(before, results_to_csv(&[row]));
        assert_eq!(CSV_HEADER.trim_end().split(',').count(), 40);
    }
}
