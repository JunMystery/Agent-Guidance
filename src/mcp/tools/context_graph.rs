use serde_json::Value;
use std::path::Path;

use crate::context::graph_rag::{CommunityLevel, GraphRagEngine, GraphRagQueryMode};
use crate::mcp::state::ServerState;
use super::helpers::detect_project_architecture;

pub(crate) fn handle_architecture(proj_path: &Path, state: &mut ServerState) -> String {
    let arch_pattern = detect_project_architecture(proj_path);
    state.active_architecture_pattern = Some(arch_pattern.clone());
    let _ = ServerState::save_persisted_architecture(proj_path, &arch_pattern);

    let engine = GraphRagEngine::new(proj_path);
    let hierarchy = engine.load_or_build(&arch_pattern);

    let subsystems = if hierarchy.communities.is_empty() {
        "No communities indexed yet. Run `project_context(operation=\"reindex\")` to build hierarchy.".to_string()
    } else {
        hierarchy
            .get_by_level(CommunityLevel::MacroSubsystem)
            .iter()
            .map(|c| {
                format!(
                    "- **{}** (Layer: {}): {}",
                    c.summary.title, c.summary.layer, c.summary.description
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let mermaid_dag = engine.architecture_mermaid(&arch_pattern);

    let mut healing_report = String::new();
    if let Ok(db) = crate::context::db::CodeGraphDb::open_for_project(proj_path) {
        if let Ok(cycles) = crate::context::healing::detect_file_cycles(&db.conn)
            && !cycles.is_empty() {
                healing_report.push_str(&format!("\n\n### Architecture Healing Sentinel: {} Circular Dependencies Detected\n", cycles.len()));
                for (i, c) in cycles.iter().take(5).enumerate() {
                    healing_report.push_str(&format!("{}. {}\n", i + 1, c.join(" -> ")));
                }
            }
        if let Ok(orphans) = crate::context::healing::detect_orphan_symbols(&db.conn, 10)
            && !orphans.is_empty() {
                healing_report.push_str("\n\n### Architecture Healing Sentinel: Candidate Orphan Symbols\n");
                for o in orphans.iter().take(5) {
                    healing_report.push_str(&format!("- `{}` in `{}:L{}` ({})\n", o.name, o.file_path, o.line, o.kind));
                }
            }
    }

    format!(
        "# Project Architecture Analysis (GraphRAG)\n\n- Detected / Memorized Pattern: **{}**\n- Workspace Root: {}\n- Total Hierarchical Communities: {}\n- Persistence: Memorized in `.agent-context/architecture.json`\n\n### Core Community Subsystems:\n{}\n\n### Architecture Dependency DAG:\n```mermaid\n{}\n```{red}",
        arch_pattern,
        proj_path.display(),
        hierarchy.communities.len(),
        subsystems,
        mermaid_dag,
        red = healing_report
    )
}

pub(crate) fn handle_graph_rag(
    arguments: &Value,
    query: &str,
    proj_path: &Path,
) -> String {
    let mode_str = arguments
        .get("mode")
        .and_then(|m| m.as_str())
        .unwrap_or("drift");
    let mode = GraphRagQueryMode::from_str(mode_str);
    let arch_pattern = detect_project_architecture(proj_path);
    let engine = GraphRagEngine::new(proj_path);
    let blast_radius = if let Ok(dag) = engine.symbol_blast_radius_mermaid(query.trim()) {
        if dag.lines().count() > 2 {
            format!("\n\n### Dependency Flow & Blast Radius (Mermaid DAG):\n```mermaid\n{}\n```", dag)
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let body = match engine.query(query, mode, &arch_pattern) {
        Ok(res) => {
            format!(
                "# {}\n\nMode: {:?}\n\n{}{}",
                res.title,
                res.mode,
                res.sections.join("\n\n"),
                blast_radius
            )
        }
        Err(e) => format!("GraphRAG query error: {}", e),
    };
    super::helpers::cap_output_bytes_preserving_footer(
        &body,
        "",
        super::helpers::MULTI_ITEM_MAX_BYTES,
        "narrow query or switch mode",
    )
}

pub(crate) fn handle_reusable(
    proj_path: &Path,
    query: Option<&str>,
    state: &crate::mcp::state::ServerState,
) -> String {
    let engine = GraphRagEngine::new(proj_path);
    let body = match engine.analyze_reusability_for_query_cancellable(query, state.cancellation.as_deref()) {
        Ok(report) => report,
        Err(e) => format!("Reusability analysis error: {}", e),
    };
    super::helpers::cap_output_bytes_preserving_footer(
        &body,
        "",
        super::helpers::MULTI_ITEM_MAX_BYTES,
        "narrow query",
    )
}

fn parse_edge_limit(arguments: Option<&Value>) -> usize {
    arguments
        .and_then(|a| a.get("limit"))
        .and_then(|v| v.as_u64())
        .unwrap_or(20)
        .clamp(1, 200) as usize
}

fn format_dir_summary(files_with_counts: &[(String, usize)], total_items: usize, label: &str) -> String {
    if files_with_counts.is_empty() {
        return String::new();
    }
    let unique_files = files_with_counts.len();
    let mut dir_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (f, cnt) in files_with_counts {
        let norm = f.replace('\\', "/");
        let dir = norm.rsplit_once('/').map(|(d, _)| d).unwrap_or(".").to_string();
        *dir_counts.entry(dir).or_insert(0) += *cnt;
    }
    let mut dirs: Vec<(String, usize)> = dir_counts.into_iter().collect();
    dirs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let top: Vec<String> = dirs.into_iter().take(5).map(|(d, c)| format!("{} ({})", d, c)).collect();
    format!("- **Summary**: {} {} across {} files — top dirs: {}\n", total_items, label, unique_files, top.join(", "))
}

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

fn parse_symbol_and_path<'a>(query: &'a str, rel_path: Option<&'a str>) -> (&'a str, String) {
    let trimmed = query.trim();
    let (inferred_path, clean_sym) = if let Some((file, sym)) = trimmed.split_once('#') {
        (Some(file.trim()), sym.trim())
    } else {
        (None, trimmed)
    };
    let raw_file = rel_path.or(inferred_path).unwrap_or("").trim().replace('\\', "/");
    let clean_file = raw_file.trim_start_matches("./").trim_start_matches('/').to_string();
    (clean_sym, clean_file)
}

pub(crate) fn handle_callers(proj_path: &Path, query: &str, rel_path: Option<&str>, arguments: Option<&Value>) -> String {
    let (clean_sym, file_filter) = parse_symbol_and_path(query, rel_path);
    if clean_sym.is_empty() {
        return "Error: query symbol is required for callers operation.".to_string();
    }
    let limit = parse_edge_limit(arguments);
    let db = match crate::context::db::CodeGraphDb::open_for_project(proj_path) {
        Ok(db) => db,
        Err(e) => return format!("Failed to open code graph: {}", e),
    };

    let escaped_filter = escape_like_literal(&file_filter);
    let total_local: usize = db.conn.query_row(
        "SELECT COUNT(*) FROM symbol_edges e
         WHERE e.edge_type != 'contains'
           AND e.target_id IN (
               SELECT id FROM symbols
               WHERE (name = ?1 OR id = ?1)
                 AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')
           )",
        rusqlite::params![clean_sym, file_filter, escaped_filter],
        |row| row.get::<_, i64>(0),
    ).unwrap_or(0).max(0) as usize;

    let mut stmt = match db.conn.prepare(
        "SELECT s.name, s.file_path, s.start_line, e.edge_type, e.weight
         FROM symbol_edges e
         JOIN symbols s ON e.source_id = s.id
         WHERE e.edge_type != 'contains'
           AND e.target_id IN (
               SELECT id FROM symbols
               WHERE (name = ?1 OR id = ?1)
                 AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')
           )
         ORDER BY e.weight DESC
         LIMIT ?4"
    ) {
        Ok(s) => s,
        Err(e) => return format!("SQL error: {}", e),
    };

    let mut callers: Vec<String> = stmt
        .query_map(rusqlite::params![clean_sym, file_filter, escaped_filter, limit as i64], |row| {
            let name: String = row.get(0)?;
            let file: String = row.get(1)?;
            let line = row.get::<_, i64>(2)? as usize;
            let etype: String = row.get(3)?;
            let weight: f64 = row.get(4)?;
            Ok(format!("- `{}` in `{}:L{}` [{}, weight: {:.1}]", name, file, line, etype, weight))
        })
        .map(|iter| iter.filter_map(|r| r.ok()).collect())
        .unwrap_or_default();
    let local_shown = callers.len();

    // Milestone v1.9.0: Multi-Workspace Federated Callers
    if file_filter.is_empty() {
        let fed = crate::context::federation::federated_search_callers(proj_path, clean_sym, 20);
        for f in fed {
            if f.repo != "local" {
                callers.push(format!("- `{}` in `[repo:{}] {}:L{}` [{}]", f.symbol_name, f.repo, f.file_path, f.line, f.edge_type));
            }
        }
    }

    let summary_line = if total_local > local_shown {
        let mut file_counts: Vec<(String, usize)> = Vec::new();
        if let Ok(mut s_stmt) = db.conn.prepare(
            "SELECT s.file_path, COUNT(*) FROM symbol_edges e
             JOIN symbols s ON e.source_id = s.id
             WHERE e.edge_type != 'contains'
               AND e.target_id IN (
                   SELECT id FROM symbols
                   WHERE (name = ?1 OR id = ?1)
                     AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')
               )
             GROUP BY s.file_path",
        ) && let Ok(iter) = s_stmt.query_map(
            rusqlite::params![clean_sym, file_filter, escaped_filter],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?.max(0) as usize)),
        ) {
            file_counts = iter.filter_map(|r| r.ok()).collect();
        }
        format_dir_summary(&file_counts, total_local, "callers")
    } else {
        String::new()
    };

    let coverage = "- **Coverage**: `ast_only` (static AST symbol edges; Go implicit interface satisfaction, runtime DI, and macros may be omitted)";
    let body = if callers.is_empty() {
        format!("# Callers of '{}'\n\n{}\n\nNo incoming callers found in symbol graph.", clean_sym, coverage)
    } else if total_local > local_shown {
        format!(
            "# Callers of '{}' (Showing {} of {} local edges; pass `limit` up to 200)\n\n{}\n{}\n{}",
            clean_sym, local_shown, total_local, coverage, summary_line, callers.join("\n")
        )
    } else {
        format!("# Callers of '{}' (Found: {})\n\n{}\n\n{}", clean_sym, callers.len(), coverage, callers.join("\n"))
    };
    super::helpers::cap_output_bytes_preserving_footer(
        &body,
        "",
        super::helpers::EDGE_LIST_MAX_BYTES,
        "narrow query, pass relative_path, or lower limit",
    )
}

pub(crate) fn handle_callees(proj_path: &Path, query: &str, rel_path: Option<&str>, arguments: Option<&Value>) -> String {
    let (clean_sym, file_filter) = parse_symbol_and_path(query, rel_path);
    if clean_sym.is_empty() {
        return "Error: query symbol is required for callees operation.".to_string();
    }
    let limit = parse_edge_limit(arguments);
    let db = match crate::context::db::CodeGraphDb::open_for_project(proj_path) {
        Ok(db) => db,
        Err(e) => return format!("Failed to open code graph: {}", e),
    };

    let escaped_filter = escape_like_literal(&file_filter);
    let total_local: usize = db.conn.query_row(
        "SELECT COUNT(*) FROM symbol_edges e
         WHERE e.edge_type != 'contains'
           AND e.source_id IN (
               SELECT id FROM symbols
               WHERE (name = ?1 OR id = ?1)
                 AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')
           )",
        rusqlite::params![clean_sym, file_filter, escaped_filter],
        |row| row.get::<_, i64>(0),
    ).unwrap_or(0).max(0) as usize;

    let mut stmt = match db.conn.prepare(
        "SELECT s.name, s.file_path, s.start_line, e.edge_type, e.weight
         FROM symbol_edges e
         JOIN symbols s ON e.target_id = s.id
         WHERE e.edge_type != 'contains'
           AND e.source_id IN (
               SELECT id FROM symbols
               WHERE (name = ?1 OR id = ?1)
                 AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')
           )
         ORDER BY e.weight DESC
         LIMIT ?4"
    ) {
        Ok(s) => s,
        Err(e) => return format!("SQL error: {}", e),
    };

    let mut callees: Vec<String> = stmt
        .query_map(rusqlite::params![clean_sym, file_filter, escaped_filter, limit as i64], |row| {
            let name: String = row.get(0)?;
            let file: String = row.get(1)?;
            let line = row.get::<_, i64>(2)? as usize;
            let etype: String = row.get(3)?;
            let weight: f64 = row.get(4)?;
            Ok(format!("- `{}` in `{}:L{}` [{}, weight: {:.1}]", name, file, line, etype, weight))
        })
        .map(|iter| iter.filter_map(|r| r.ok()).collect())
        .unwrap_or_default();
    let local_shown = callees.len();

    // Milestone v1.9.0: Multi-Workspace Federated Callees
    if file_filter.is_empty() {
        let fed = crate::context::federation::federated_search_callees(proj_path, clean_sym, 20);
        for f in fed {
            if f.repo != "local" {
                callees.push(format!("- `{}` in `[repo:{}] {}:L{}` [{}]", f.symbol_name, f.repo, f.file_path, f.line, f.edge_type));
            }
        }
    }

    let coverage = "- **Coverage**: `ast_only` (static AST symbol edges; Go implicit interface satisfaction, runtime DI, and macros may be omitted)";
    let body = if callees.is_empty() {
        format!("# Callees of '{}'\n\n{}\n\nNo outgoing callees found in symbol graph.", clean_sym, coverage)
    } else if total_local > local_shown {
        format!(
            "# Callees of '{}' (Showing {} of {} local edges; pass `limit` up to 200)\n\n{}\n\n{}",
            clean_sym, local_shown, total_local, coverage, callees.join("\n")
        )
    } else {
        format!("# Callees of '{}' (Found: {})\n\n{}\n\n{}", clean_sym, callees.len(), coverage, callees.join("\n"))
    };
    super::helpers::cap_output_bytes_preserving_footer(
        &body,
        "",
        super::helpers::EDGE_LIST_MAX_BYTES,
        "narrow query, pass relative_path, or lower limit",
    )
}

pub(crate) fn handle_blast_radius(proj_path: &Path, query: &str, rel_path: Option<&str>) -> String {
    let (clean_sym, file_filter) = parse_symbol_and_path(query, rel_path);
    if clean_sym.is_empty() {
        if !file_filter.is_empty()
            && let Ok(db) = crate::context::db::CodeGraphDb::open_for_project(proj_path)
            && let Ok(mut stmt) = db.conn.prepare(
                "SELECT name, kind, start_line FROM symbols
                 WHERE (REPLACE(file_path, '\\', '/') = ?1 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?2 ESCAPE '\\')
                   AND kind IN ('function', 'method', 'class', 'struct', 'interface', 'trait', 'type')
                 ORDER BY start_line ASC LIMIT 12",
            )
        {
            let esc = escape_like_literal(&file_filter);
            let syms: Vec<String> = stmt
                .query_map(rusqlite::params![file_filter, esc], |r| {
                    Ok(format!(
                        "- `{}` ({}, L{})",
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?
                    ))
                })
                .map(|it| it.filter_map(|r| r.ok()).collect())
                .unwrap_or_default();
            if !syms.is_empty() {
                return format!(
                    "# Blast Radius Hint for '{}'\n\nPass `query=\"<symbol>\"` alongside `relative_path=\"{}\"`. Top indexed symbols:\n{}",
                    file_filter, file_filter, syms.join("\n")
                );
            }
        }
        return "Error: query symbol is required for blast_radius operation.".to_string();
    }

    let db = match crate::context::db::CodeGraphDb::open_for_project(proj_path) {
        Ok(db) => db,
        Err(e) => return format!("Failed to open code graph: {}", e),
    };

    let escaped_filter = escape_like_literal(&file_filter);
    let matched_count: i64 = db.conn.query_row(
        "SELECT COUNT(*) FROM symbols
         WHERE (name = ?1 OR id = ?1)
           AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')",
        rusqlite::params![clean_sym, file_filter, escaped_filter],
        |row| row.get(0),
    ).unwrap_or(0);

    if matched_count == 0 {
        let scope_note = if file_filter.is_empty() {
            String::new()
        } else {
            format!(" in '{}'", file_filter)
        };
        return format!(
            "# Blast Radius Impact Analysis for '{}'\n\nSymbol '{}' not found in code graph index{}. Run `project_context(operation=\"search\", query=\"{}\")` or `project_context(operation=\"reindex\")`.",
            clean_sym, clean_sym, scope_note, clean_sym
        );
    }

    let (upstream_count, upstream_call_sites): (usize, usize) = db.conn.query_row(
        "SELECT COUNT(DISTINCT e.source_id), COUNT(*) FROM symbol_edges e
         WHERE e.edge_type != 'contains'
           AND e.target_id IN (
               SELECT id FROM symbols
               WHERE (name = ?1 OR id = ?1)
                 AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')
           )",
        rusqlite::params![clean_sym, file_filter, escaped_filter],
        |row| Ok((row.get::<_, i64>(0)?.max(0) as usize, row.get::<_, i64>(1)?.max(0) as usize)),
    ).unwrap_or((0, 0));

    let (downstream_count, downstream_call_sites): (usize, usize) = db.conn.query_row(
        "SELECT COUNT(DISTINCT e.target_id), COUNT(*) FROM symbol_edges e
         WHERE e.edge_type != 'contains'
           AND e.source_id IN (
               SELECT id FROM symbols
               WHERE (name = ?1 OR id = ?1)
                 AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')
           )",
        rusqlite::params![clean_sym, file_filter, escaped_filter],
        |row| Ok((row.get::<_, i64>(0)?.max(0) as usize, row.get::<_, i64>(1)?.max(0) as usize)),
    ).unwrap_or((0, 0));

    let mut caller_names = Vec::new();
    if let Ok(mut in_stmt) = db.conn.prepare(
        "SELECT DISTINCT s.name FROM symbol_edges e
         JOIN symbols s ON e.source_id = s.id
         WHERE e.edge_type != 'contains'
           AND e.target_id IN (
               SELECT id FROM symbols
               WHERE (name = ?1 OR id = ?1)
                 AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')
           )
         LIMIT 10"
    )
        && let Ok(rows) = in_stmt.query_map(rusqlite::params![clean_sym, file_filter, escaped_filter], |r| r.get::<_, String>(0)) {
            caller_names = rows.flatten().collect();
        }

    let mut callee_names = Vec::new();
    if let Ok(mut out_stmt) = db.conn.prepare(
        "SELECT DISTINCT s.name FROM symbol_edges e
         JOIN symbols s ON e.target_id = s.id
         WHERE e.edge_type != 'contains'
           AND e.source_id IN (
               SELECT id FROM symbols
               WHERE (name = ?1 OR id = ?1)
                 AND (?2 = '' OR REPLACE(file_path, '\\', '/') = ?2 OR REPLACE(file_path, '\\', '/') LIKE '%' || ?3 ESCAPE '\\')
           )
         LIMIT 10"
    )
        && let Ok(rows) = out_stmt.query_map(rusqlite::params![clean_sym, file_filter, escaped_filter], |r| r.get::<_, String>(0)) {
            callee_names = rows.flatten().collect();
        }

    let dag = crate::context::graph_rag::mermaid::generate_blast_radius_mermaid(
        clean_sym,
        &caller_names,
        &callee_names,
    );
    let (risk_score, risk_level) =
        crate::context::graph_rag::subgraph_bundle::compute_blast_radius(upstream_count, downstream_count);

    let body = format!(
        "# Blast Radius Impact Analysis for '{}'\n\n- **Risk Level**: {} (Score: {:.1}/10)\n- **Coverage**: `ast_only` (static AST symbol edges; Go implicit interface satisfaction, runtime DI, and macros may be omitted)\n- **Direct Callers (Upstream Impact)**: {} unique symbol(s) | {} typed edge(s)\n- **Dependencies (Downstream Impact)**: {} unique symbol(s) | {} typed edge(s)\n\n### Dependency DAG (Mermaid):\n```mermaid\n{}\n```",
        clean_sym,
        risk_level,
        risk_score,
        upstream_count,
        upstream_call_sites,
        downstream_count,
        downstream_call_sites,
        if dag.trim().is_empty() { "graph TD\n    None" } else { dag.trim() }
    );
    super::helpers::cap_output_bytes_preserving_footer(
        &body,
        "",
        super::helpers::MULTI_ITEM_MAX_BYTES,
        "narrow query, pass relative_path, or inspect callers/callees",
    )
}
