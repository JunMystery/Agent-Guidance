use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::Duration;

use crate::mcp::state::ServerState;
use crate::mcp::tools::handle_tool_call;

static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn create_temp_dir() -> PathBuf {
    let id = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("ag_cache_test_{}_{}", std::process::id(), id));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

fn call_context(args: serde_json::Value, state: &mut ServerState) -> String {
    let res = handle_tool_call("project_context", args, state).expect("tool call succeeded");
    res["content"][0]["text"].as_str().unwrap_or("").to_string()
}

#[test]
fn test_ast_cache_hit_invalidation_authorize_and_slice_isolation() {
    let temp = create_temp_dir();
    let lib = temp.join("src/lib.rs");
    let cfg = temp.join("src/config.rs");
    let calc = temp.join("src/calc.rs");
    fs::write(&lib, "pub fn compute() -> i32 { 42 }").unwrap();
    fs::write(&cfg, "pub const V: i32 = 1;").unwrap();
    fs::write(&calc, "pub fn add() -> i32 { 1 }\npub fn sub() -> i32 { 2 }").unwrap();

    let mut state = ServerState::new();
    state.workspace_roots = vec![temp.to_string_lossy().to_string()];
    state.plan_approved = true;
    state.workflow_stage = "Build".to_string();
    let p = temp.to_string_lossy().to_string();

    // Hit within TTL + authorize runs fresh on cache hit
    let r1 = call_context(json!({ "operation": "read", "project_path": &p, "relative_path": "src/lib.rs" }), &mut state);
    assert!(r1.contains("pub fn compute") && !r1.contains("AST Response Cache Hit") && state.ast_cache.len() == 1);
    let r2 = call_context(json!({ "operation": "read", "project_path": &p, "relative_path": "src/lib.rs" }), &mut state);
    assert!(r2.contains("pub fn compute") && r2.contains("AST Response Cache Hit"));
    let r_auth = call_context(json!({ "operation": "read", "project_path": &p, "relative_path": "src/lib.rs", "authorize": true, "justification": "Refactor compute" }), &mut state);
    assert!(r_auth.contains("AST Response Cache Hit") && r_auth.contains("Direct Edit Authorization Report") && r_auth.contains("PASSED") && state.edit_authorized);

    // Different slices are isolated: r1 cached src/lib.rs; r_auth grants edit auth (invalidating src/lib.rs); calc#add and calc#sub are 2 distinct entries
    assert!(call_context(json!({ "operation": "read", "project_path": &p, "relative_path": "src/calc.rs", "target_symbol": "add" }), &mut state).contains("Target Symbol Extracted: 'add'"));
    let r_sub = call_context(json!({ "operation": "read", "project_path": &p, "relative_path": "src/calc.rs", "target_symbol": "sub" }), &mut state);
    assert!(r_sub.contains("Target Symbol Extracted: 'sub'") && !r_sub.contains("AST Response Cache Hit"));
    // r1 cached src/lib.rs; r_auth invalidated src/lib.rs after granting edit auth; calc#add and calc#sub are 2 distinct slice entries
    assert_eq!(state.ast_cache.len(), 2);

    // Invalidation via record_modified_file clears cache entry for src/calc.rs
    state.record_modified_file("src/calc.rs");
    assert_eq!(state.ast_cache.len(), 0);

    // Invalidation on mtime change
    assert!(call_context(json!({ "operation": "read", "project_path": &p, "relative_path": "src/config.rs" }), &mut state).contains("pub const V: i32 = 1;"));
    sleep(Duration::from_millis(50));
    fs::write(&cfg, "pub const V: i32 = 2;").unwrap();
    let r_cfg2 = call_context(json!({ "operation": "read", "project_path": &p, "relative_path": "src/config.rs" }), &mut state);
    assert!(r_cfg2.contains("pub const V: i32 = 2;") && !r_cfg2.contains("AST Response Cache Hit"));

    let _ = fs::remove_dir_all(&temp);
}
