use super::*;
use std::fs;

#[path = "graph_test_fixtures.rs"]
pub(crate) mod graph_test_fixtures;

#[path = "graph_file_tests.rs"]
mod graph_file_tests;

#[path = "graph_function_tests.rs"]
mod graph_function_tests;

#[test]
fn test_parse_graph_query_cases() {
    let empty = parse_graph_query("");
    assert_eq!((empty.project, empty.view.as_str(), empty.file), (None, "symbols", None));

    let all = parse_graph_query("project=all&view=files");
    assert_eq!((all.project, all.view.as_str()), (None, "files"));

    let empty_proj = parse_graph_query("project=&view=symbols");
    assert_eq!(empty_proj.project, None);

    let q = parse_graph_query("project=e%3A%2Fmy%20repo&view=file_functions&file=src%2Fmain.rs");
    assert_eq!((q.project.as_deref(), q.view.as_str(), q.file.as_deref()), (Some("e:/my repo"), "file_functions", Some("src/main.rs")));

    let q_plus = parse_graph_query("project=C%3A%5CMy+Projects%5Cagent-guidance&view=files");
    assert_eq!((q_plus.project.as_deref(), q_plus.view.as_str()), (Some("C:\\My Projects\\agent-guidance"), "files"));

    let q_file_space = parse_graph_query("project=e%3A%2Fmy+repo&view=file_functions&file=src%2Fmy+file.rs");
    assert_eq!((q_file_space.project.as_deref(), q_file_space.file.as_deref()), (Some("e:/my repo"), Some("src/my file.rs")));
}

#[test]
fn test_query_graph_data_missing_success_and_view_dispatch() {
    let fake_path = Path::new("C:\\non_existent_graph_test_path_123");
    let res_missing = query_graph_data(fake_path).unwrap();
    assert_eq!((res_missing["graph_available"].as_bool(), res_missing["reason"].as_str()), (Some(false), Some("PROJECT_NOT_FOUND")));

    let temp_dir = std::env::temp_dir().join(format!("graph_test_ok_{}", std::process::id()));
    let _ = fs::remove_dir_all(&temp_dir);
    fs::create_dir_all(&temp_dir).unwrap();

    let res_nodb = query_graph_data(&temp_dir).unwrap();
    assert_eq!((res_nodb["graph_available"].as_bool(), res_nodb["reason"].as_str()), (Some(false), Some("GRAPH_NOT_INDEXED")));

    let context_dir = temp_dir.join(".agent-context");
    fs::create_dir_all(&context_dir).unwrap();
    let conn = rusqlite::Connection::open(context_dir.join("code_graph.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE symbols (id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL, file_path TEXT NOT NULL, parent TEXT, start_line INTEGER NOT NULL, end_line INTEGER NOT NULL, signature TEXT, language TEXT DEFAULT 'unknown', namespace TEXT, receiver TEXT);
         CREATE TABLE symbol_edges (source_id TEXT NOT NULL, target_id TEXT NOT NULL, edge_type TEXT NOT NULL, weight REAL DEFAULT 1.0, confidence REAL DEFAULT 1.0, category TEXT DEFAULT 'symbol', call_line INTEGER, PRIMARY KEY (source_id, target_id, edge_type));
         INSERT INTO symbols (id, name, kind, file_path, start_line, end_line) VALUES ('fn1', 'handle_request', 'function', 'src/main.rs', 10, 25), ('fn2', 'parse_data', 'function', 'src/parser.rs', 1, 15);
         INSERT INTO symbol_edges (source_id, target_id, edge_type, weight) VALUES ('fn1', 'fn2', 'calls', 1.0);",
    ).unwrap();
    drop(conn);

    let res = query_graph_data(&temp_dir).unwrap();
    assert_eq!((res["graph_available"].as_bool(), res["total_nodes"].as_i64(), res["total_edges"].as_i64()), (Some(true), Some(2), Some(1)));
    assert_eq!(res["nodes"][0]["label"], "handle_request");
    assert_eq!(res["nodes"][0]["loc"], 16);
    assert_eq!((res["edges"][0]["source"].as_str(), res["edges"][0]["target"].as_str(), res["edges"][0]["type"].as_str()), (Some("fn1"), Some("fn2"), Some("calls")));
    assert!(res["mermaid_dag"].as_str().unwrap().contains("graph TD"));
    let _ = fs::remove_dir_all(&temp_dir);

    let (guard, fconn) = graph_test_fixtures::create_test_project("view_dispatch");
    graph_test_fixtures::populate_test_topology(&fconn);
    drop(fconn);

    let res_files = query_graph_data_with_view(&guard.dir, "files", None).unwrap();
    assert_eq!((res_files["graph_available"].as_bool(), res_files["view"].as_str(), res_files["total_nodes"].as_i64()), (Some(true), Some("files"), Some(4)));

    let res_fns = query_graph_data_with_view(&guard.dir, "file_functions", Some("src/controller.rs")).unwrap();
    assert_eq!((res_fns["graph_available"].as_bool(), res_fns["view"].as_str(), res_fns["file"].as_str()), (Some(true), Some("file_functions"), Some("src/controller.rs")));
}
