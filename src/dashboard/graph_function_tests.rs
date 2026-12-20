//! Unit tests for query_file_functions_data.

use super::graph_test_fixtures::{create_test_project, populate_test_topology};
use crate::dashboard::graph_function_query::query_file_functions_data;

#[test]
fn test_file_functions_retrieval_edges_external_empty_and_all() {
    let (guard, conn) = create_test_project("fn_all_in_one");
    populate_test_topology(&conn);

    // Internal functions, edge classification, external nodes
    let res = query_file_functions_data(&conn, &guard.dir, "src/controller.rs").unwrap();
    let internal: Vec<_> = res.nodes.iter().filter(|n| !n.is_external).collect();
    assert_eq!(internal.len(), 3);
    assert!(internal.iter().any(|n| n.name == "handle_request" && n.scope == "internal" && n.in_degree == 1 && n.out_degree == 2));
    assert!(internal.iter().any(|n| n.name == "validate_input" && n.scope == "internal" && n.in_degree == 1 && n.out_degree == 1));
    assert!(internal.iter().any(|n| n.name == "ReqContext" && n.kind == "struct" && n.in_degree == 0 && n.out_degree == 0));

    let internal_edges: Vec<_> = res.edges.iter().filter(|e| e.direction == "internal").collect();
    assert_eq!(internal_edges.len(), 1);
    assert_eq!(internal_edges[0].source, "src/controller.rs::handle_request");
    assert_eq!(internal_edges[0].target, "src/controller.rs::validate_input");

    let outgoing_edges: Vec<_> = res.edges.iter().filter(|e| e.direction == "outgoing").collect();
    assert_eq!(outgoing_edges.len(), 2);
    assert!(outgoing_edges.iter().all(|e| e.target == "src/service.rs::process_data"));

    let incoming_edges: Vec<_> = res.edges.iter().filter(|e| e.direction == "incoming").collect();
    assert_eq!(incoming_edges.len(), 1);
    assert_eq!(incoming_edges[0].source, "src/repository.rs::query_db");
    assert_eq!(incoming_edges[0].target, "src/controller.rs::handle_request");

    let external: Vec<_> = res.nodes.iter().filter(|n| n.is_external).collect();
    assert_eq!(external.len(), 2);
    assert_eq!(external.iter().find(|n| n.file_path == "src/service.rs").unwrap().name, "process_data");
    assert_eq!(external.iter().find(|n| n.file_path == "src/repository.rs").unwrap().name, "query_db");

    // Non-existent file
    let empty_res = query_file_functions_data(&conn, &guard.dir, "src/non_existent.rs").unwrap();
    assert_eq!((empty_res.total_nodes, empty_res.total_edges), (0, 0));

    // 'all' view
    let all_res = query_file_functions_data(&conn, &guard.dir, "all").unwrap();
    assert_eq!(all_res.file, "all");
    assert!(all_res.total_nodes > 0 && all_res.total_edges > 0);
    assert!(all_res.edges.iter().all(|e| e.direction == "outgoing"));
}
