use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use serde_json::json;

use crate::context::db::CodeGraphDb;
use crate::context::graph_rag::build_subgraph_bundle;
use crate::mcp::state::ServerState;
use crate::mcp::tools::context_bundle::handle_subgraph_bundle;

static BUNDLE_TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestProjectGuard {
    dir: std::path::PathBuf,
}

impl Drop for TestProjectGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn create_mock_project() -> (TestProjectGuard, CodeGraphDb) {
    let id = BUNDLE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("bundle_test_{}_{}", std::process::id(), id));
    let _ = fs::remove_dir_all(&temp_dir);
    let ctx_dir = temp_dir.join(".agent-context");
    fs::create_dir_all(&ctx_dir).unwrap();

    let src_dir = temp_dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();

    let controller_code = "use crate::service;\n\npub fn handle_req() {\n    let res = service::process_data();\n    println!(\"{:?}\", res);\n}\n";
    fs::write(src_dir.join("controller.rs"), controller_code).unwrap();

    let service_code = "use crate::repo;\n\npub fn process_data() -> bool {\n    let valid = true;\n    if valid {\n        repo::save_record();\n    }\n    valid\n}\n";
    fs::write(src_dir.join("service.rs"), service_code).unwrap();

    let repo_code = "pub fn save_record() {\n    println!(\"saving\");\n}\n";
    fs::write(src_dir.join("repo.rs"), repo_code).unwrap();

    let db = CodeGraphDb::open_for_project(&temp_dir).unwrap();
    db.conn.execute_batch(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at)
        VALUES ('src/controller.rs', 'hash1', 100, 1, 1),
               ('src/service.rs', 'hash2', 100, 1, 1),
               ('src/repo.rs', 'hash3', 100, 1, 1);
        INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature)
        VALUES ('fn_ctrl', 'handle_req', 'function', 'src/controller.rs', 3, 6, 'pub fn handle_req()'),
               ('fn_srv', 'process_data', 'function', 'src/service.rs', 3, 9, 'pub fn process_data() -> bool'),
               ('fn_repo', 'save_record', 'function', 'src/repo.rs', 1, 3, 'pub fn save_record()');
        INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, call_line)
        VALUES ('fn_ctrl', 'fn_srv', 'calls', 1.0, 4),
               ('fn_srv', 'fn_repo', 'calls', 1.0, 6);"
    ).unwrap();

    (TestProjectGuard { dir: temp_dir }, db)
}

#[test]
fn test_subgraph_bundle_queries_budget_slashes_and_exact_path() {
    let (guard, db) = create_mock_project();
    let mut state = ServerState::new();

    // Target not found + malformed '#' query
    assert!(build_subgraph_bundle(&guard.dir, "non_existent_symbol", None, 250).unwrap().is_none());
    assert!(build_subgraph_bundle(&guard.dir, "#", None, 250).unwrap().is_none());
    let mcp_nf = handle_subgraph_bundle(&json!({}), &guard.dir, "non_existent_symbol", &mut state);
    assert!(mcp_nf.contains("No symbol named `non_existent_symbol` found"));

    // Full flow + symbol alias + string loc_budget coercion
    let bundle = build_subgraph_bundle(&guard.dir, "process_data", None, 250).unwrap().expect("bundle should exist");
    assert_eq!((bundle.target.name.as_str(), bundle.target.file_path.as_str()), ("process_data", "src/service.rs"));
    assert!(bundle.target_snippet.is_some());
    assert_eq!((bundle.callers.len(), bundle.callees.len(), bundle.total_callers_count, bundle.total_callees_count), (1, 1, 1, 1));
    assert_eq!((bundle.callers[0].symbol_name.as_str(), bundle.callers[0].call_line), ("handle_req", 4));
    assert_eq!(bundle.callees[0].symbol_name, "save_record");
    assert!(bundle.callers[0].snippet.is_some() && bundle.callees[0].snippet.is_some());
    assert!(bundle.total_loc <= 250);

    let mcp_res = handle_subgraph_bundle(&json!({"loc_budget": 200, "symbol": "process_data"}), &guard.dir, "process_data", &mut state);
    for needle in ["Multi-File Subgraph Bundle: `process_data`", "Target Implementation", "Immediate Callers", "handle_req", "Immediate Dependencies", "save_record"] {
        assert!(mcp_res.contains(needle), "missing {needle:?} in {mcp_res}");
    }
    assert!(handle_subgraph_bundle(&json!({"loc_budget": "120"}), &guard.dir, "process_data", &mut state).contains("Packed LOC"));

    // Budget cap + leading slash
    assert!(build_subgraph_bundle(&guard.dir, "process_data", None, 50).unwrap().unwrap().total_loc <= 50);
    assert_eq!(build_subgraph_bundle(&guard.dir, "process_data", Some("/src/service.rs"), 250).unwrap().unwrap().target.name, "process_data");

    // Zero/stale lines guard + ignores non-call edges & self-recursion
    let full_path = guard.dir.join("src/service.rs");
    assert!(crate::context::graph_rag::bundle_snippet_extractor::extract_symbol_body(&full_path, "src/service.rs", 3, 9, 0).is_none());
    assert!(crate::context::graph_rag::bundle_snippet_extractor::extract_symbol_body(&full_path, "src/service.rs", 999, 1005, 10).is_none());
    assert!(crate::context::graph_rag::bundle_snippet_extractor::extract_call_site(&full_path, "src/service.rs", 999, 3).is_none());
    db.conn.execute_batch(
        "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight) VALUES ('fn_ctrl', 'fn_srv', 'contains', 1.0);
         INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, call_line) VALUES ('fn_srv', 'fn_srv', 'calls', 1.0, 7);"
    ).unwrap();
    let scoped = build_subgraph_bundle(&guard.dir, "src/service.rs#process_data", None, 250).unwrap().unwrap();
    assert_eq!((scoped.callers.len(), scoped.total_callers_count), (1, 1));
    assert!(scoped.callees.iter().all(|c| c.symbol_name != "process_data"));
    assert!(scoped.callers.iter().all(|c| c.symbol_name != "process_data"));

    // Cross-platform slashes in DB
    db.conn.execute_batch(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src\\win_service.rs', 'hash_win', 100, 1, 1);
         INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES ('fn_win', 'run_win_task', 'function', 'src\\win_service.rs', 1, 3, 'pub fn run_win_task()');"
    ).unwrap();
    fs::write(guard.dir.join("src").join("win_service.rs"), "pub fn run_win_task() {\n    println!(\"win\");\n}\n").unwrap();
    assert_eq!(build_subgraph_bundle(&guard.dir, "run_win_task", Some("src/win_service.rs"), 250).unwrap().unwrap().target.name, "run_win_task");
    assert_eq!(build_subgraph_bundle(&guard.dir, "run_win_task", Some("src\\win_service.rs"), 250).unwrap().unwrap().target.name, "run_win_task");

    // Exact path priority over longer LIKE match
    db.conn.execute_batch(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/domain/service.rs', 'hash_dom', 200, 1, 1);
         INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES ('fn_dom', 'process_data', 'function', 'src/domain/service.rs', 1, 50, 'pub fn process_data()');"
    ).unwrap();
    let exact = build_subgraph_bundle(&guard.dir, "process_data", Some("src/service.rs"), 250).unwrap().unwrap();
    assert_eq!(exact.target.file_path, "src/service.rs");
}

#[test]
fn test_bundle_snippet_extractor_safety_and_formatting() {
    let base = std::path::Path::new("/workspace/project");
    let safe = crate::context::graph_rag::bundle_snippet_extractor::build_safe_path(base, "../../etc/passwd");
    assert!(!safe.to_string_lossy().contains(".."));
    assert!(safe.ends_with("etc/passwd") || safe.ends_with("etc\\passwd"));

    let (guard, _db) = create_mock_project();
    let full_path = guard.dir.join("src/service.rs");
    let snip = crate::context::graph_rag::bundle_snippet_extractor::extract_symbol_body(&full_path, "src/service.rs", 3, 10, 3).unwrap();
    let formatted = snip.format_with_line_numbers();
    assert!(formatted.contains("// ... ["));
    for line in formatted.lines() {
        if line.contains("// ... [") {
            assert!(!line.starts_with("L"));
        }
    }

    let long_file = guard.dir.join("src").join("long_line.rs");
    fs::write(&long_file, format!("pub fn long_fn() {{ let x = \"{}\"; }}", "a".repeat(400))).unwrap();
    let long_snip = crate::context::graph_rag::bundle_snippet_extractor::extract_symbol_body(&long_file, "src/long_line.rs", 1, 1, 10).unwrap();
    assert_eq!(long_snip.lines.len(), 1);
    assert!(long_snip.lines[0].len() <= 300 && long_snip.lines[0].ends_with("..."));
}

#[test]
fn test_subgraph_bundle_lists_omitted_callers_without_snippets() {
    let (guard, db) = create_mock_project();
    for i in 1..=6 {
        let id = format!("fn_extra_{i}");
        let name = format!("extra_caller_{i}");
        db.conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, 'function', 'src/controller.rs', 3, 6, 'fn()')",
            rusqlite::params![id, name],
        ).unwrap();
        db.conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, call_line) VALUES (?1, 'fn_srv', 'calls', 0.5, 4)",
            rusqlite::params![id],
        ).unwrap();
    }
    let mut state = ServerState::new();
    let out = handle_subgraph_bundle(&json!({}), &guard.dir, "process_data", &mut state);
    assert!(out.contains("Showing 5 of 7 total calls"), "got: {out}");
    assert!(out.contains("Additional callers (no snippet)"), "got: {out}");

    // dynamic_dispatch edge is included with explicit edge_type
    db.conn.execute(
        "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES ('fn_dyn', 'dyn_caller', 'function', 'src/controller.rs', 3, 6, 'fn()')",
        [],
    ).unwrap();
    db.conn.execute(
        "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, call_line) VALUES ('fn_dyn', 'fn_srv', 'dynamic_dispatch', 1.0, 5)",
        [],
    ).unwrap();
    let dyn_bundle = build_subgraph_bundle(&guard.dir, "process_data", None, 250).unwrap().unwrap();
    assert!(
        dyn_bundle.callers.iter().any(|c| c.symbol_name == "dyn_caller" && c.edge_type == "dynamic_dispatch")
            || dyn_bundle.omitted_callers.iter().any(|c| c.symbol_name == "dyn_caller"),
        "expected dynamic_dispatch caller in bundle"
    );
    let dyn_out = handle_subgraph_bundle(&json!({}), &guard.dir, "process_data", &mut state);
    assert!(dyn_out.contains("dyn_caller") && (dyn_out.contains("dynamic_dispatch") || dyn_out.contains("Additional callers")), "expected dynamic_dispatch caller in: {dyn_out}");
}

#[test]
fn test_subgraph_bundle_capped_at_8kb_preserving_utf8_fences_and_footer() {
    let (guard, db) = create_mock_project();
    let long_body: String = (0..180)
        .map(|i| format!("    let item_{i} = \"Dữ liệu kiểm tra số {i} — tiếng Việt ổn định\";\n"))
        .collect();
    let big_service = format!(
        "pub fn big_target() -> bool {{\n{}    true\n}}\n",
        long_body
    );
    let end_line = big_service.lines().count();
    fs::write(guard.dir.join("src/big_service.rs"), &big_service).unwrap();
    db.conn.execute(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/big_service.rs', 'hash_big', 15000, 1, 1)",
        [],
    ).unwrap();
    db.conn.execute(
        "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES ('fn_big', 'big_target', 'function', 'src/big_service.rs', 1, ?1, 'pub fn big_target() -> bool')",
        rusqlite::params![end_line as i64],
    ).unwrap();

    let mut state = ServerState::new();
    state.priority_gate_pass();
    state.plan_approved = true;
    state.workflow_stage = "Build".to_string();

    let out = handle_subgraph_bundle(
        &json!({ "loc_budget": 1000, "authorize": true }),
        &guard.dir,
        "big_target",
        &mut state,
    );
    assert!(
        out.len() <= crate::mcp::tools::context_bundle::SUBGRAPH_BUNDLE_MAX_BYTES,
        "subgraph_bundle exceeded 8 KB cap: {} bytes",
        out.len()
    );
    assert!(out.contains("Output capped at 8 KB"), "missing 8 KB cap notice:\n{out}");
    assert!(out.contains("Authorize") || out.contains("Batch Edit Authorization") || out.contains("PASSED"), "auth footer missing:\n{out}");
    let fence_count = out.lines().filter(|l| l.trim_start().starts_with("```")).count();
    assert_eq!(fence_count % 2, 0, "unclosed markdown code fence:\n{out}");
}
