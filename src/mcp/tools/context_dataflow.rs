//! Handler for project_context(operation="data_flow") querying dataflow and dynamic dispatch links.

use rusqlite::Connection;
use std::path::Path;

fn escape_like_literal(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    escaped
}

pub fn handle_data_flow(project_path: &Path, query: &str, rel_path: Option<&str>) -> String {
    let query = query.trim();
    if query.is_empty() {
        return "Error: 'query' parameter is required for data_flow operation (pass a function, parameter, or variable name)".to_string();
    }
    let file_filter = rel_path
        .unwrap_or("")
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string();

    let db_path = project_path.join(".agent-context").join("code_graph.db");
    if !db_path.exists() {
        let _ = super::helpers::ensure_indexed(project_path);
    }
    if !db_path.exists() {
        return "No code graph index found. Run task_pipeline or project_context first to generate index.".to_string();
    }

    let db = match crate::context::db::CodeGraphDb::open_read_only(&db_path) {
        Ok(db) => db,
        Err(e) => return format!("Failed to open code graph database: {}", e),
    };
    let conn = &db.conn;

    let mut output = Vec::new();
    let scope_note = if file_filter.is_empty() {
        String::new()
    } else {
        format!(" in '{}'", file_filter)
    };
    output.push(format!("# Data Flow & Dispatch Analysis for '{}'{}", query, scope_note));
    output.push("- **Coverage**: `ast_only` (intra-procedural AST data-flow & explicit dispatch edges; Go duck-typing, runtime DI, and macros may be omitted)".to_string());

    let escaped = escape_like_literal(query);
    let exact_id_pat = format!("%::{}::%", escaped);
    let exact_id_tail = format!("%::{}", escaped);
    let sub_pattern = format!("%{}%", escaped);
    let file_pat = format!("%{}%", escape_like_literal(&file_filter));

    // Prefer exact symbol/variable/parameter matches before falling back to substring LIKE.
    let (forward_flows, fwd_fallback) = query_flows(conn, true, query, &exact_id_pat, &exact_id_tail, &sub_pattern, &file_filter, &file_pat);
    output.push(format!(
        "\n## Forward Data Flow (Sinks) [{}]{}",
        forward_flows.len(),
        if fwd_fallback && !forward_flows.is_empty() { " *(Fallback substring match)*" } else { "" }
    ));
    if forward_flows.is_empty() {
        output.push("- No outgoing data flow links recorded for this symbol or variable.".to_string());
    } else {
        for f in &forward_flows {
            output.push(format!(
                "- `{}` → `{}` (param: `{}` [arg #{}], L{}, type: `{}`) [conf: {:.2}]",
                f.source_variable, f.callee_id, f.target_parameter, f.arg_index, f.call_line, f.flow_type, f.confidence
            ));
        }
    }

    let (backward_flows, bwd_fallback) = query_flows(conn, false, query, &exact_id_pat, &exact_id_tail, &sub_pattern, &file_filter, &file_pat);
    output.push(format!(
        "\n## Backward Data Flow (Sources) [{}]{}",
        backward_flows.len(),
        if bwd_fallback && !backward_flows.is_empty() { " *(Fallback substring match)*" } else { "" }
    ));
    if backward_flows.is_empty() {
        output.push("- No incoming data flow links recorded for this target parameter.".to_string());
    } else {
        for b in &backward_flows {
            output.push(format!(
                "- `{}` passed `{}` to `{}` (param: `{}`, L{}) [conf: {:.2}]",
                b.caller_id, b.source_variable, b.callee_id, b.target_parameter, b.call_line, b.confidence
            ));
        }
    }

    let (dispatch_links, disp_fallback) = query_dispatch_links(conn, query, &exact_id_pat, &exact_id_tail, &sub_pattern, &file_filter, &file_pat);
    output.push(format!(
        "\n## Dynamic Dispatch & Trait Contracts [{}]{}",
        dispatch_links.len(),
        if disp_fallback && !dispatch_links.is_empty() { " *(Fallback substring match)*" } else { "" }
    ));
    if dispatch_links.is_empty() {
        output.push("- No dynamic dispatch or trait implementation edges registered.".to_string());
    } else {
        for d in &dispatch_links {
            output.push(format!(
                "- `{}` —[{}]→ `{}` [conf: {:.2}]",
                d.source, d.edge_type, d.target, d.confidence
            ));
        }
    }

    let body = output.join("\n");
    super::helpers::cap_output_bytes_preserving_footer(
        &body,
        "",
        super::helpers::MULTI_ITEM_MAX_BYTES,
        "narrow query or pass relative_path",
    )
}

struct FlowItem {
    caller_id: String,
    callee_id: String,
    source_variable: String,
    target_parameter: String,
    arg_index: usize,
    call_line: usize,
    flow_type: String,
    confidence: f64,
}

#[allow(clippy::too_many_arguments)]
fn query_flows(
    conn: &Connection,
    forward: bool,
    exact: &str,
    exact_id_pat: &str,
    exact_id_tail: &str,
    sub_pattern: &str,
    file_filter: &str,
    file_pat: &str,
) -> (Vec<FlowItem>, bool) {
    let (id_col, var_col) = if forward {
        ("caller_symbol_id", "source_variable")
    } else {
        ("callee_symbol_id", "target_parameter")
    };
    let exact_sql = format!(
        "SELECT caller_symbol_id, callee_symbol_id, source_variable, target_parameter, arg_index, call_line, flow_type, confidence
         FROM data_flow_edges
         WHERE ({id_col} = ?1 OR {id_col} LIKE ?2 ESCAPE '\\' OR {id_col} LIKE ?3 ESCAPE '\\' OR {var_col} = ?1)
           AND (?4 = '' OR REPLACE({id_col}, '\\', '/') LIKE ?5 ESCAPE '\\')
         ORDER BY call_line ASC LIMIT 40"
    );
    let exact_rows = run_flow_query(conn, &exact_sql, rusqlite::params![exact, exact_id_pat, exact_id_tail, file_filter, file_pat]);
    if !exact_rows.is_empty() {
        return (exact_rows, false);
    }
    let sub_sql = format!(
        "SELECT caller_symbol_id, callee_symbol_id, source_variable, target_parameter, arg_index, call_line, flow_type, confidence
         FROM data_flow_edges
         WHERE ({id_col} LIKE ?1 ESCAPE '\\' OR {var_col} LIKE ?1 ESCAPE '\\')
           AND (?2 = '' OR REPLACE({id_col}, '\\', '/') LIKE ?3 ESCAPE '\\')
         ORDER BY call_line ASC LIMIT 40"
    );
    (run_flow_query(conn, &sub_sql, rusqlite::params![sub_pattern, file_filter, file_pat]), true)
}

fn run_flow_query(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Vec<FlowItem> {
    let mut items = Vec::new();
    if let Ok(mut stmt) = conn.prepare(sql)
        && let Ok(rows) = stmt.query_map(params, |row| {
            Ok(FlowItem {
                caller_id: row.get(0)?,
                callee_id: row.get(1)?,
                source_variable: row.get(2)?,
                target_parameter: row.get(3)?,
                arg_index: row.get::<_, i64>(4)? as usize,
                call_line: row.get::<_, i64>(5)? as usize,
                flow_type: row.get(6)?,
                confidence: row.get(7)?,
            })
        })
    {
        for r in rows.flatten() {
            items.push(r);
        }
    }
    items
}

struct DispatchItem {
    source: String,
    target: String,
    edge_type: String,
    confidence: f64,
}

fn query_dispatch_links(
    conn: &Connection,
    exact: &str,
    exact_id_pat: &str,
    exact_id_tail: &str,
    sub_pattern: &str,
    file_filter: &str,
    file_pat: &str,
) -> (Vec<DispatchItem>, bool) {
    let exact_sql = "SELECT source_id, target_id, edge_type, confidence
               FROM symbol_edges
               WHERE (source_id = ?1 OR target_id = ?1
                      OR source_id LIKE ?2 ESCAPE '\\' OR target_id LIKE ?2 ESCAPE '\\'
                      OR source_id LIKE ?3 ESCAPE '\\' OR target_id LIKE ?3 ESCAPE '\\')
                 AND (?4 = '' OR REPLACE(source_id, '\\', '/') LIKE ?5 ESCAPE '\\' OR REPLACE(target_id, '\\', '/') LIKE ?5 ESCAPE '\\')
                 AND edge_type IN ('implements_trait', 'implements_method', 'dynamic_dispatch')
               ORDER BY weight DESC LIMIT 30";
    let exact_rows = run_dispatch_query(conn, exact_sql, rusqlite::params![exact, exact_id_pat, exact_id_tail, file_filter, file_pat]);
    if !exact_rows.is_empty() {
        return (exact_rows, false);
    }
    let sub_sql = "SELECT source_id, target_id, edge_type, confidence
               FROM symbol_edges
               WHERE (source_id LIKE ?1 ESCAPE '\\' OR target_id LIKE ?1 ESCAPE '\\')
                 AND (?2 = '' OR REPLACE(source_id, '\\', '/') LIKE ?3 ESCAPE '\\' OR REPLACE(target_id, '\\', '/') LIKE ?3 ESCAPE '\\')
                 AND edge_type IN ('implements_trait', 'implements_method', 'dynamic_dispatch')
               ORDER BY weight DESC LIMIT 30";
    (run_dispatch_query(conn, sub_sql, rusqlite::params![sub_pattern, file_filter, file_pat]), true)
}

fn run_dispatch_query(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Vec<DispatchItem> {
    let mut items = Vec::new();
    if let Ok(mut stmt) = conn.prepare(sql)
        && let Ok(rows) = stmt.query_map(params, |row| {
            Ok(DispatchItem {
                source: row.get(0)?,
                target: row.get(1)?,
                edge_type: row.get(2)?,
                confidence: row.get(3)?,
            })
        })
    {
        for r in rows.flatten() {
            items.push(r);
        }
    }
    items
}
