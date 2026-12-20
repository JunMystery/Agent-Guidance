//! Unit tests for query_file_graph_data.

use super::graph_test_fixtures::{create_test_project, populate_test_topology};
use crate::dashboard::graph_file_query::query_file_graph_data;

#[test]
fn test_file_graph_topology_nodes_self_calls_weights_and_cycles() {
    let (guard_empty, conn_empty) = create_test_project("empty_db");
    let empty_res = query_file_graph_data(&conn_empty, &guard_empty.dir).unwrap();
    assert_eq!(empty_res.total_nodes, 0);
    assert_eq!(empty_res.total_edges, 0);

    let (guard, conn) = create_test_project("file_topo");
    populate_test_topology(&conn);
    let res = query_file_graph_data(&conn, &guard.dir).unwrap();

    // Nodes calculation
    assert_eq!(res.total_nodes, 4);
    let ctrl = res.nodes.iter().find(|n| n.path == "src/controller.rs").unwrap();
    assert_eq!((ctrl.total_symbols, ctrl.loc, ctrl.out_degree, ctrl.in_degree), (3, 70, 1, 1));
    let svc = res.nodes.iter().find(|n| n.path == "src/service.rs").unwrap();
    assert_eq!((svc.total_symbols, svc.loc, svc.out_degree, svc.in_degree), (1, 40, 1, 1));
    let util = res.nodes.iter().find(|n| n.path == "src/util.rs").unwrap();
    assert_eq!((util.total_symbols, util.loc, util.out_degree, util.in_degree), (1, 10, 0, 0));

    // Self-calls exclusion
    assert_eq!(res.edges.iter().filter(|e| e.source == e.target).count(), 0, "Self edges must be strictly excluded");
    assert!(res.edges.iter().find(|e| e.source == "src/controller.rs" && e.target == "src/controller.rs").is_none());

    // Edge weight & aggregated calls
    let edge = res.edges.iter().find(|e| e.source == "src/controller.rs" && e.target == "src/service.rs").unwrap();
    assert_eq!(edge.weight, 2.0);
    assert_eq!(edge.calls.len(), 2);
    let call1 = edge.calls.iter().find(|c| c.source_func == "handle_request").unwrap();
    assert_eq!((call1.target_func.as_str(), call1.caller.as_str(), call1.callee.as_str(), call1.call_line), ("process_data", "handle_request", "process_data", Some(20)));
    let call2 = edge.calls.iter().find(|c| c.source_func == "validate_input").unwrap();
    assert_eq!((call2.target_func.as_str(), call2.call_line), ("process_data", Some(42)));

    // Cyclic dependencies
    assert_eq!(res.total_edges, 3);
    assert!(res.edges.iter().any(|e| e.source == "src/controller.rs" && e.target == "src/service.rs"));
    assert!(res.edges.iter().any(|e| e.source == "src/service.rs" && e.target == "src/repository.rs"));
    assert!(res.edges.iter().any(|e| e.source == "src/repository.rs" && e.target == "src/controller.rs"));
}

#[test]
fn test_file_graph_empirical_stress_weights_and_distinct_degrees() {
    // 10 internal calls -> zero self edges
    let (guard1, conn1) = create_test_project("stress_10_self_calls");
    conn1.execute(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/monolith.rs', 'h1', 500, 100, 100)",
        [],
    ).unwrap();
    for i in 0..=10 {
        conn1.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line) VALUES (?1, ?2, 'function', 'src/monolith.rs', ?3, ?4)",
            rusqlite::params![format!("m::fn{}", i), format!("fn{}", i), i * 10, i * 10 + 5],
        ).unwrap();
    }
    for i in 0..10 {
        conn1.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, call_line) VALUES (?1, ?2, 'calls', 1.0, ?3)",
            rusqlite::params![format!("m::fn{}", i), format!("m::fn{}", i + 1), i * 10 + 2],
        ).unwrap();
    }
    let res1 = query_file_graph_data(&conn1, &guard1.dir).unwrap();
    assert_eq!(res1.total_edges, 0, "All 10 internal calls must be strictly excluded");
    let mono_node = res1.nodes.iter().find(|n| n.path == "src/monolith.rs").unwrap();
    assert_eq!((mono_node.total_symbols, mono_node.in_degree, mono_node.out_degree), (11, 0, 0));

    // 3 calls aggregation
    let (guard2, conn2) = create_test_project("edge_weights_3_calls");
    conn2.execute_batch(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES
            ('src/caller.rs', 'h1', 300, 100, 100),
            ('src/callee.rs', 'h2', 300, 100, 100);
         INSERT INTO symbols (id, name, kind, file_path, start_line, end_line) VALUES
            ('c::f1', 'f1', 'function', 'src/caller.rs', 10, 20),
            ('c::f2', 'f2', 'function', 'src/caller.rs', 30, 40),
            ('c::f3', 'f3', 'function', 'src/caller.rs', 50, 60),
            ('t::g1', 'g1', 'function', 'src/callee.rs', 10, 20),
            ('t::g2', 'g2', 'function', 'src/callee.rs', 30, 40),
            ('t::g3', 'g3', 'function', 'src/callee.rs', 50, 60);
         INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, call_line) VALUES
            ('c::f1', 't::g1', 'calls', 1.0, 15),
            ('c::f2', 't::g2', 'calls', 1.0, 35),
            ('c::f3', 't::g3', 'calls', 1.0, 55);",
    ).unwrap();
    let res2 = query_file_graph_data(&conn2, &guard2.dir).unwrap();
    assert_eq!(res2.total_edges, 1);
    assert_eq!(res2.edges[0].weight, 3.0);
    assert_eq!(res2.edges[0].calls.len(), 3);
    let funcs: Vec<(&str, &str)> = res2.edges[0].calls.iter().map(|c| (c.source_func.as_str(), c.target_func.as_str())).collect();
    assert!(funcs.contains(&("f1", "g1")) && funcs.contains(&("f2", "g2")) && funcs.contains(&("f3", "g3")));

    // Distinct connected files degrees
    let (guard3, conn3) = create_test_project("node_metrics_distinct");
    conn3.execute_batch(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES
            ('src/a.rs', 'ha', 500, 100, 100),
            ('src/b.rs', 'hb', 500, 100, 100),
            ('src/c.rs', 'hc', 500, 100, 100),
            ('src/d.rs', 'hd', 500, 100, 100),
            ('src/e.rs', 'he', 500, 100, 100);
         INSERT INTO symbols (id, name, kind, file_path, start_line, end_line) VALUES
            ('a::f1', 'f1', 'function', 'src/a.rs', 10, 20),
            ('a::f2', 'f2', 'function', 'src/a.rs', 30, 40),
            ('b::f1', 'f1', 'function', 'src/b.rs', 10, 20),
            ('b::f2', 'f2', 'function', 'src/b.rs', 30, 40),
            ('c::f1', 'f1', 'function', 'src/c.rs', 10, 20),
            ('d::f1', 'f1', 'function', 'src/d.rs', 10, 20),
            ('d::f2', 'f2', 'function', 'src/d.rs', 30, 40),
            ('e::f1', 'f1', 'function', 'src/e.rs', 10, 20);
         INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, call_line) VALUES
            ('a::f1', 'b::f1', 'calls', 1.0, 15),
            ('a::f2', 'b::f2', 'calls', 1.0, 35),
            ('a::f1', 'c::f1', 'calls', 1.0, 18),
            ('d::f1', 'a::f1', 'calls', 1.0, 12),
            ('d::f2', 'a::f2', 'calls', 1.0, 32),
            ('e::f1', 'a::f1', 'calls', 1.0, 14);",
    ).unwrap();
    let res3 = query_file_graph_data(&conn3, &guard3.dir).unwrap();
    let node_a = res3.nodes.iter().find(|n| n.path == "src/a.rs").unwrap();
    assert_eq!((node_a.out_degree, node_a.in_degree), (2, 2));
    let node_b = res3.nodes.iter().find(|n| n.path == "src/b.rs").unwrap();
    assert_eq!((node_b.in_degree, node_b.out_degree), (1, 0));
    let edge_ab = res3.edges.iter().find(|e| e.source == "src/a.rs" && e.target == "src/b.rs").unwrap();
    assert_eq!((edge_ab.weight, edge_ab.calls.len()), (2.0, 2));
}
