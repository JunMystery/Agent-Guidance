use rusqlite::Connection;
use std::fs;
use std::path::PathBuf;

fn temp_dir_for_test(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("ag_test_df_{}_{}_{}", name, std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros()));
    let _ = fs::remove_dir_all(&p);
    p
}

fn insert_test_file(conn: &Connection, path: &str) {
    conn.execute(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
        rusqlite::params![path],
    ).unwrap();
}

#[allow(clippy::too_many_arguments)]
fn insert_test_symbol(conn: &Connection, id: &str, name: &str, kind: &str, path: &str, parent: Option<&str>, start: usize, end: usize) {
    conn.execute(
        "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![id, name, kind, path, parent, start as i64, end as i64, format!("sig {}", name)],
    ).unwrap();
}

#[test]
fn test_dataflow_param_alias_ts_arrow_nested_and_mcp_query() {
    let dir = temp_dir_for_test("df_all");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();

    fs::write(src_dir.join("callee.rs"), "pub fn verify_token(target_token: &str, flag: bool) -> bool {\n    !target_token.is_empty()\n}\n").unwrap();
    fs::write(src_dir.join("caller.rs"), "pub fn handle_request(auth_token: &str) -> bool {\n    let secret_alias = auth_token;\n    verify_token(secret_alias, true)\n}\n").unwrap();
    fs::write(src_dir.join("app.ts"), "export const submitData = (payload: string) => {\n    dispatchAction(payload);\n};\nexport function outerFunc(x: string) {\n    function innerFunc(y: string) { sink(y); }\n    innerFunc(x);\n}\n").unwrap();
    fs::write(src_dir.join("api.ts"), "export function dispatchAction(actionPayload: string) {}\nexport function sink(sinkVal: string) {}\n").unwrap();

    {
        let mut db = crate::context::db::CodeGraphDb::open_for_project(&dir).unwrap();
        for f in ["src/callee.rs", "src/caller.rs", "src/app.ts", "src/api.ts", "src/auth.rs", "src/api.rs"] {
            insert_test_file(&db.conn, f);
        }
        insert_test_symbol(&db.conn, "src/callee.rs::function::verify_token::L1", "verify_token", "function", "src/callee.rs", None, 1, 3);
        insert_test_symbol(&db.conn, "src/caller.rs::function::handle_request::L1", "handle_request", "function", "src/caller.rs", None, 1, 4);
        insert_test_symbol(&db.conn, "src/app.ts::function::submitData::L1", "submitData", "function", "src/app.ts", None, 1, 3);
        insert_test_symbol(&db.conn, "src/app.ts::function::outerFunc::L4", "outerFunc", "function", "src/app.ts", None, 4, 7);
        insert_test_symbol(&db.conn, "src/app.ts::function::innerFunc::L5", "innerFunc", "function", "src/app.ts", Some("outerFunc"), 5, 5);
        insert_test_symbol(&db.conn, "src/api.ts::function::dispatchAction::L1", "dispatchAction", "function", "src/api.ts", None, 1, 1);
        insert_test_symbol(&db.conn, "src/api.ts::function::sink::L2", "sink", "function", "src/api.ts", None, 2, 2);
        insert_test_symbol(&db.conn, "src/auth.rs::function::login::L1", "login", "function", "src/auth.rs", None, 1, 5);
        insert_test_symbol(&db.conn, "src/api.rs::function::dispatch::L1", "dispatch", "function", "src/api.rs", None, 1, 5);

        let _ = crate::context::indexer::cross_edges::resolve_all_cross_edges(&mut db.conn, &dir).unwrap();
        let mut stmt = db.conn.prepare("SELECT caller_symbol_id, source_variable, target_parameter, arg_index FROM data_flow_edges").unwrap();
        let rows: Vec<(String, String, String, usize)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? as usize))).unwrap().flatten().collect();

        assert!(rows.iter().any(|(_, s, t, idx)| s == "auth_token" && t == "target_token" && *idx == 0), "Rust alias flow missing: {rows:?}");
        assert!(rows.iter().any(|(c, s, _, _)| c.contains("submitData") && s == "payload"), "TS arrow flow missing: {rows:?}");
        assert!(!rows.iter().any(|(c, s, _, _)| c.contains("outerFunc") && s == "y"), "Nested param 'y' leaked into outerFunc: {rows:?}");

        db.conn.execute(
            "INSERT INTO data_flow_edges (caller_symbol_id, callee_symbol_id, source_variable, target_parameter, arg_index, call_line, flow_type, confidence)
             VALUES ('src/auth.rs::function::login::L1', 'src/api.rs::function::dispatch::L1', 'raw_password', 'cred', 0, 3, 'alias_flow', 0.95)",
            [],
        ).unwrap();
    }

    let fwd = crate::mcp::tools::context_dataflow::handle_data_flow(&dir, "raw_password", None);
    assert!(fwd.contains("# Data Flow & Dispatch Analysis for 'raw_password'") && fwd.contains("Forward Data Flow (Sinks)") && fwd.contains("cred") && fwd.contains("dispatch") && fwd.contains("`ast_only`"), "got: {fwd}");
    let bwd = crate::mcp::tools::context_dataflow::handle_data_flow(&dir, "cred", None);
    assert!(bwd.contains("Backward Data Flow (Sources)") && bwd.contains("login") && bwd.contains("raw_password"));

    // Non-param/alias/field expression uses "expr" instead of "direct_param"
    let expr_src = "pub fn f() { g(compute_val()); }\n";
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_rust::LANGUAGE.into()).unwrap();
    let tree = parser.parse(expr_src, None).unwrap();
    let extracted = crate::context::ast::dataflow_walker::extract_dataflow(
        tree.root_node(),
        expr_src.as_bytes(),
        crate::context::ast::types::AstLanguage::Rust,
    );
    assert!(
        extracted.iter().any(|(fn_name, _, args)| fn_name == "f" && args.iter().any(|a| a.callee_name == "g" && a.flow_type == "expr")),
        "expected expr flow_type: {extracted:?}"
    );

    // Exact match excludes substring noise like `wrapHtml` when querying `Wrap`
    {
        let db = crate::context::db::CodeGraphDb::open_for_project(&dir).unwrap();
        insert_test_file(&db.conn, "src/mw.rs");
        insert_test_file(&db.conn, "src/html.rs");
        insert_test_symbol(&db.conn, "src/mw.rs::method::Wrap::L10", "Wrap", "method", "src/mw.rs", None, 10, 20);
        insert_test_symbol(&db.conn, "src/mw.rs::function::next::L20", "next", "function", "src/mw.rs", None, 20, 25);
        insert_test_symbol(&db.conn, "src/html.rs::function::wrapHtml::L5", "wrapHtml", "function", "src/html.rs", None, 5, 10);
        insert_test_symbol(&db.conn, "src/html.rs::function::escape::L8", "escape", "function", "src/html.rs", None, 8, 12);
        db.conn.execute(
            "INSERT INTO data_flow_edges (caller_symbol_id, callee_symbol_id, source_variable, target_parameter, arg_index, call_line, flow_type, confidence)
             VALUES ('src/mw.rs::method::Wrap::L10', 'src/mw.rs::function::next::L20', 'req', 'r', 0, 12, 'direct_param', 0.95),
                    ('src/html.rs::function::wrapHtml::L5', 'src/html.rs::function::escape::L8', 'raw', 's', 0, 6, 'direct_param', 0.95)",
            [],
        ).unwrap();
    }
    let exact_wrap = crate::mcp::tools::context_dataflow::handle_data_flow(&dir, "Wrap", None);
    assert!(exact_wrap.contains("src/mw.rs::function::next::L20") && exact_wrap.contains("`req`"), "got: {exact_wrap}");
    assert!(!exact_wrap.contains("wrapHtml") && !exact_wrap.contains("Fallback substring match"), "substring noise leaked: {exact_wrap}");
    let scoped_wrap = crate::mcp::tools::context_dataflow::handle_data_flow(&dir, "Wrap", Some("src/mw.rs"));
    assert!(scoped_wrap.contains("in 'src/mw.rs'") && scoped_wrap.contains("src/mw.rs::function::next::L20"), "got: {scoped_wrap}");

    let _ = fs::remove_dir_all(&dir);
}
