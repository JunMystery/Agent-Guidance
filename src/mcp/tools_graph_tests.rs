use serde_json::json;
use crate::context::db::CodeGraphDb;
use crate::mcp::state::ServerState;
use crate::mcp::tools::handle_tool_call;

#[test]
fn test_project_context_graph_queries_and_semantic_enrichment() {
    let temp_dir = std::env::temp_dir().join(format!("ag_graph_mcp_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();

    {
        let db = CodeGraphDb::open_for_project(&temp_dir).unwrap();
        db.conn.execute_batch(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES
             ('src/a.rs', 'hash1', 100, 100, 100),
             ('src/b.rs', 'hash2', 100, 100, 100),
             ('src/handler.rs', 'hash3', 100, 100, 100);"
        ).unwrap();
        db.insert_symbol("src/a.rs::function::run::L10", "run", "function", "src/a.rs", None, 10, 20, None).unwrap();
        db.insert_symbol("src/b.rs::function::helper::L20", "helper", "function", "src/b.rs", None, 20, 30, None).unwrap();
        db.insert_edge("src/a.rs::function::run::L10", "src/b.rs::function::helper::L20", "calls", 1.0).unwrap();

        db.insert_symbol("src/handler.rs::handle_req::L10", "handle_req", "function", "src/handler.rs", Some("pub fn handle_req()"), 10, 25, None).unwrap();
        db.insert_symbol("src/handler.rs::validate::L30", "validate", "function", "src/handler.rs", Some("fn validate()"), 30, 40, None).unwrap();
        db.insert_edge("src/handler.rs::handle_req::L10", "src/handler.rs::validate::L30", "calls", 1.0).unwrap();
        db.conn.execute(
            "INSERT INTO content_chunks (file_path, start_line, end_line, content_hash, chunk_text) VALUES ('src/handler.rs', 10, 25, 'hash3', 'pub fn handle_req() { validate(); }')",
            [],
        ).unwrap();

        let hierarchy = crate::context::graph_rag::CommunityHierarchy::new("test", "Clean_Architecture");
        let nb = crate::context::graph_rag::fetch_symbol_neighborhood(&db, &hierarchy, "handle_req").unwrap().unwrap();
        assert_eq!((nb.name.as_str(), nb.callees.len(), nb.callees[0].name.as_str()), ("handle_req", 1, "validate"));
        assert!(nb.code_excerpt.unwrap().contains("pub fn handle_req()") && nb.mermaid_dag.contains("handle_req"));
    }

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();
    let p = temp_dir.to_str().unwrap();

    let callers = handle_tool_call("project_context", json!({ "operation": "callers", "query": "helper", "project_path": p }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(callers.contains("# Callers of 'helper'") && callers.contains("run") && callers.contains("src/a.rs:L10"));

    let callees = handle_tool_call("project_context", json!({ "operation": "callees", "query": "run", "project_path": p }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(callees.contains("# Callees of 'run'") && callees.contains("helper") && callees.contains("src/b.rs:L20"));

    let blast = handle_tool_call("project_context", json!({ "operation": "blast_radius", "query": "helper", "project_path": p }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(blast.contains("# Blast Radius Impact Analysis for 'helper'") && blast.contains("Direct Callers"));

    let enrich = handle_tool_call(
        "project_context",
        json!({
            "operation": "enrich_graph",
            "project_path": p,
            "edges": [{ "source": "auth::login", "target": "billing::process_invoice", "relation": "triggers_workflow", "description": "Auto creates invoice on business user login", "confidence": 0.92 }],
            "summaries": [{ "module_path": "src/billing", "title": "Billing Core", "summary": "Handles invoice calculation and payment gateway dispatch", "tags": "billing,invoice,payment" }]
        }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(enrich.contains("Semantic Edges Added/Updated: 1") && enrich.contains("Domain Summaries Added/Updated: 1"));

    let qtext = handle_tool_call("project_context", json!({ "operation": "semantic_query", "project_path": p, "query": "billing" }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(qtext.contains("Billing Core") && qtext.contains("triggers_workflow"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_full_index_creates_symbol_edges() {
    let temp_dir = std::env::temp_dir().join(format!("ag_full_index_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let _ = std::fs::create_dir_all(temp_dir.join("src"));
    std::fs::write(
        temp_dir.join("src/lib.rs"),
        "pub fn foo() { bar(); }\npub fn bar() {}\n",
    ).unwrap();

    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&temp_dir).unwrap();
    let report = indexer.full_index().unwrap();
    assert!(report.symbols_extracted > 0, "Symbols extracted must be > 0");
    assert!(report.edges_created > 0, "Edges created must be > 0, got {}", report.edges_created);

    let engine = crate::context::graph_rag::GraphRagEngine::new(&temp_dir);
    let hierarchy = engine.build_or_update("Clean_Architecture").unwrap();
    assert!(!hierarchy.communities.is_empty(), "Communities must be > 0, got {}", hierarchy.communities.len());

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_blast_radius_disambiguates_relative_path_and_reports_missing_symbol() {
    let temp_dir = std::env::temp_dir().join(format!("ag_blast_disambig_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    std::fs::write(
        temp_dir.join("src/a.rs"),
        "pub fn process() {}\npub fn c1() { process(); }\npub fn c2() { process(); }\n",
    )
    .unwrap();
    std::fs::write(temp_dir.join("src/b.rs"), "pub fn process() {}\n").unwrap();

    let mut state = ServerState::new();
    let _ = handle_tool_call(
        "project_context",
        json!({
            "operation": "reindex",
            "project_path": temp_dir.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    // 1. Missing symbol reports not-found instead of LOW (1.0/10)
    let missing = handle_tool_call(
        "project_context",
        json!({
            "operation": "blast_radius",
            "project_path": temp_dir.to_str().unwrap(),
            "query": "nonexistent_symbol_xyz"
        }),
        &mut state,
    )
    .unwrap();
    let m_text = missing["content"][0]["text"].as_str().unwrap();
    assert!(m_text.contains("not found"), "Got: {}", m_text);
    assert!(!m_text.contains("LOW"), "Missing symbol must not report LOW: {}", m_text);

    // 2. Disambiguate same-named symbol via relative_path
    let br_a = handle_tool_call(
        "project_context",
        json!({
            "operation": "blast_radius",
            "project_path": temp_dir.to_str().unwrap(),
            "query": "process",
            "relative_path": "src/a.rs"
        }),
        &mut state,
    )
    .unwrap();
    let a_text = br_a["content"][0]["text"].as_str().unwrap();
    assert!(a_text.contains("c1") && a_text.contains("c2"), "Expected c1 and c2 callers for src/a.rs, got: {}", a_text);
    assert!(a_text.contains("MEDIUM"), "Expected MEDIUM risk for src/a.rs, got: {}", a_text);

    let br_b = handle_tool_call(
        "project_context",
        json!({
            "operation": "blast_radius",
            "project_path": temp_dir.to_str().unwrap(),
            "query": "process",
            "relative_path": "src/b.rs"
        }),
        &mut state,
    )
    .unwrap();
    let b_text = br_b["content"][0]["text"].as_str().unwrap();
    assert!(!b_text.contains("c1") && !b_text.contains("c2"), "src/b.rs must not include src/a.rs callers: {}", b_text);
    assert!(b_text.contains("LOW"), "Got: {}", b_text);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_v214_callers_contains_filter_tree_scope_and_references_precision() {
    let temp_dir = std::env::temp_dir().join(format!("ag_v214_graph_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("pkg/sub")).unwrap();
    std::fs::write(temp_dir.join("pkg/sub/a.go"), "package sub\nfunc Wrap() {}\nfunc use1() { Wrap() }\nfunc use2() { Wrap() }\n").unwrap();
    std::fs::write(temp_dir.join("pkg/sub/style.css"), ".x { flex-wrap: wrap; }\n").unwrap();
    std::fs::write(temp_dir.join("pkg/other.go"), "package pkg\nfunc wrapHtml() {}\n").unwrap();

    {
        let db = CodeGraphDb::open_for_project(&temp_dir).unwrap();
        db.conn.execute_batch(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES
             ('pkg/sub/a.go', 'h1', 10, 1, 1),
             ('pkg/sub/style.css', 'h2', 10, 1, 1),
             ('pkg/other.go', 'h3', 10, 1, 1);
             INSERT INTO symbols (id, name, kind, file_path, start_line, end_line) VALUES
             ('pkg/sub/a.go::fn::Wrap', 'Wrap', 'function', 'pkg/sub/a.go', 2, 2),
             ('pkg/sub/a.go::fn::use1', 'use1', 'function', 'pkg/sub/a.go', 3, 3),
             ('pkg/sub/a.go::fn::use2', 'use2', 'function', 'pkg/sub/a.go', 4, 4),
             ('pkg/sub/a.go::mod', 'a.go', 'module', 'pkg/sub/a.go', 1, 4);
             INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, call_line) VALUES
             ('pkg/sub/a.go::mod', 'pkg/sub/a.go::fn::Wrap', 'contains', 1.0, NULL),
             ('pkg/sub/a.go::fn::use1', 'pkg/sub/a.go::fn::Wrap', 'calls', 1.0, 3),
             ('pkg/sub/a.go::fn::use2', 'pkg/sub/a.go::fn::Wrap', 'calls', 1.0, 4);
             INSERT INTO content_chunks (file_path, start_line, end_line, content_hash, chunk_text) VALUES
             ('pkg/sub/a.go', 1, 3, 'h1', 'package sub func Wrap() {} func use1() { Wrap(); }'),
             ('pkg/sub/style.css', 1, 1, 'h2', '.x { flex-wrap: wrap; }'),
             ('pkg/other.go', 1, 2, 'h3', 'package pkg func wrapHtml() {}');"
        ).unwrap();
    }

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();
    let p = temp_dir.to_str().unwrap();

    // callers excludes `contains` edge, labels coverage, and reports truncation header
    let c_text = handle_tool_call("project_context", json!({ "operation": "callers", "query": "Wrap", "project_path": p, "limit": 1 }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(c_text.contains("Showing 1 of 2 local edges") && !c_text.contains("[contains]") && c_text.contains("`ast_only`"), "got: {c_text}");

    // blast_radius reports unique symbols, coverage, and typed non-contains edges (schema enforces UNIQUE(source_id, target_id, edge_type))
    let b_text = handle_tool_call("project_context", json!({ "operation": "blast_radius", "query": "Wrap", "project_path": p }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(b_text.contains("2 unique symbol(s) | 2 typed edge(s)") && b_text.contains("`ast_only`"), "got: {b_text}");

    // tree honors relative_path and blocks traversal
    let t_text = handle_tool_call("project_context", json!({ "operation": "tree", "project_path": p, "relative_path": "pkg/sub" }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(t_text.contains("pkg/sub/a.go") && !t_text.contains("pkg/other.go"), "got: {t_text}");
    let t_sec = handle_tool_call("project_context", json!({ "operation": "tree", "project_path": p, "relative_path": "../../etc" }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(t_sec.contains("Security Error"), "got: {t_sec}");

    // references scans all lines in chunk, labels coverage, enforces word boundaries & exact case, filters CSS wrap noise
    let r_text = handle_tool_call("project_context", json!({ "operation": "references", "project_path": p, "query": "Wrap" }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(r_text.contains("pkg/sub/a.go:L2") && r_text.contains("pkg/sub/a.go:L3") && r_text.contains("`fts_scan`"), "missing lines/coverage: {r_text}");
    assert!(!r_text.contains("flex-wrap") && !r_text.contains("wrapHtml"), "noise leaked: {r_text}");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_callers_and_references_default_top_20_with_summary() {
    let temp_dir = std::env::temp_dir().join(format!("ag_fanin_top20_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src/mod_a")).unwrap();
    std::fs::create_dir_all(temp_dir.join("src/mod_b")).unwrap();
    std::fs::write(temp_dir.join("src/core.rs"), "pub fn target_fn() {}\n").unwrap();
    for i in 1..=25 {
        let dir = if i <= 15 { "src/mod_a" } else { "src/mod_b" };
        let f = format!("{dir}/f_{i}.rs");
        let body = format!("use crate::core::target_fn;\npub fn c_{i}() {{ target_fn(); }}\n");
        std::fs::write(temp_dir.join(&f), &body).unwrap();
    }
    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&temp_dir).unwrap();
    indexer.full_index().unwrap();

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();
    let p = temp_dir.to_str().unwrap();

    let c_def = handle_tool_call("project_context", json!({ "operation": "callers", "query": "target_fn", "project_path": p }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(c_def.contains("Showing 20 of 25 local edges") && c_def.contains("Summary") && c_def.contains("src/mod_a"), "got: {c_def}");

    let c_all = handle_tool_call("project_context", json!({ "operation": "callers", "query": "target_fn", "project_path": p, "limit": 200 }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(c_all.contains("(Found: 25)") && !c_all.contains("Showing 20 of 25"), "got: {c_all}");

    let r_def = handle_tool_call("project_context", json!({ "operation": "references", "query": "target_fn", "project_path": p }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(r_def.contains("Showing 20 of ") && r_def.contains("Summary") && r_def.contains("src/mod_a"), "got: {r_def}");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_edge_list_limit_200_capped_at_8kb() {
    let temp_dir = std::env::temp_dir().join(format!("ag_edge_cap_8kb_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let long_dir = "src/very_deep_feature_module/submodule_with_long_name/handlers_layer";
    std::fs::create_dir_all(temp_dir.join(long_dir)).unwrap();
    std::fs::write(temp_dir.join("src/core.rs"), "pub fn hot_target_helper() {}\n").unwrap();
    let db = CodeGraphDb::open_for_project(&temp_dir).unwrap();
    db.conn.execute(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/core.rs', 'h', 10, 1, 1)",
        [],
    ).unwrap();
    db.insert_symbol("src/core.rs::fn::hot_target_helper", "hot_target_helper", "function", "src/core.rs", None, 1, 1, None).unwrap();
    for i in 0..180 {
        let f = format!("{long_dir}/caller_service_implementation_file_{i}.rs");
        let sym = format!("invoke_hot_target_helper_from_handler_{i}");
        let id = format!("{f}::fn::{sym}");
        db.conn.execute(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 10, 1, 1)",
            rusqlite::params![&f],
        ).unwrap();
        db.insert_symbol(&id, &sym, "function", &f, None, 10, 20, None).unwrap();
        db.insert_edge(&id, "src/core.rs::fn::hot_target_helper", "calls", 1.0).unwrap();
        db.conn.execute(
            "INSERT INTO content_chunks (file_path, start_line, end_line, content_hash, chunk_text) VALUES (?1, 10, 12, 'h', ?2)",
            rusqlite::params![&f, format!("pub fn {sym}() {{ hot_target_helper(); }}")],
        ).unwrap();
        std::fs::write(temp_dir.join(&f), format!("pub fn {sym}() {{ hot_target_helper(); }}\n")).unwrap();
    }
    drop(db);

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();
    let p = temp_dir.to_str().unwrap();

    // Deliver the one-time project_context micro-rule banner beforehand so steady-state
    // tool responses reflect the handler's exact 8 KB cap.
    let _ = handle_tool_call("project_context", json!({ "operation": "tree", "project_path": p }), &mut state).unwrap();

    let callers = handle_tool_call(
        "project_context",
        json!({ "operation": "callers", "query": "hot_target_helper", "project_path": p, "limit": 200 }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(callers.len() <= crate::mcp::tools::EDGE_LIST_MAX_BYTES, "callers len={}", callers.len());
    assert!(callers.contains("[ag: Output capped at 8 KB"), "got: {callers}");
    assert!(callers.contains("# Callers of 'hot_target_helper'"), "header missing");

    let refs = handle_tool_call(
        "project_context",
        json!({ "operation": "references", "query": "hot_target_helper", "project_path": p, "limit": 200 }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(refs.len() <= crate::mcp::tools::EDGE_LIST_MAX_BYTES, "refs len={}", refs.len());
    assert!(refs.contains("[ag: Output capped at 8 KB"), "got: {refs}");
    assert!(refs.contains("# Symbol References for 'hot_target_helper'"), "header missing");

    let _ = std::fs::remove_dir_all(&temp_dir);
}
