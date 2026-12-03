//! Database queries and 1-hop connected neighborhood expansion for the dashboard graph view.

use anyhow::Result;
use rusqlite::{Connection, types::ToSql};
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub use super::graph_contract::GraphQueryResult;

fn domain_sql_expr(alias: &str) -> String {
    format!(
        "substr(replace({a}.file_path, '\\', '/'), 1, \
         case when instr(replace({a}.file_path, '\\', '/'), '/') > 0 \
              then instr(replace({a}.file_path, '\\', '/'), '/') - 1 \
              else length({a}.file_path) end)",
        a = alias
    )
}

fn parse_node_row(row: &rusqlite::Row<'_>, has_rich: bool) -> rusqlite::Result<(String, serde_json::Value)> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let kind: String = row.get(2)?;
    let file: String = row.get(3)?;
    let parent: Option<String> = row.get(4)?;
    let s_line: usize = row.get(5)?;
    let e_line: usize = row.get(6)?;
    let deg: i64 = row.get(7).unwrap_or(0);
    let (lang, namespace, receiver) = if has_rich {
        let l_db: Option<String> = row.get(8)?;
        let ns: Option<String> = row.get(9)?;
        let rc: Option<String> = row.get(10)?;
        let l = l_db.filter(|s| s != "unknown").unwrap_or_else(|| {
            crate::context::ast::AstLanguage::from_path(&file).as_str().to_string()
        });
        (l, ns, rc)
    } else {
        (crate::context::ast::AstLanguage::from_path(&file).as_str().to_string(), None, None)
    };
    let loc = (e_line.saturating_sub(s_line) + 1) as i64;
    Ok((
        id.clone(),
        json!({
            "id": id,
            "label": name,
            "kind": kind,
            "file": file,
            "parent": parent,
            "lang": lang,
            "namespace": namespace,
            "receiver": receiver,
            "loc": loc,
            "deg": deg,
        }),
    ))
}

struct EdgeRecord {
    source: String,
    target: String,
    edge_type: String,
    weight: f64,
    confidence: f64,
    category: String,
    call_line: Option<usize>,
    is_cross_file: i64,
    is_cross_dir: i64,
}

fn query_edges_for_primary(
    conn: &Connection,
    primary_ids: &[String],
    closed_set_only: bool,
    has_rich_edge_cols: bool,
) -> Result<Vec<EdgeRecord>> {
    if primary_ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders: Vec<String> = (1..=primary_ids.len()).map(|i| format!("(?{})", i)).collect();
    let values_clause = placeholders.join(", ");
    let filter_op = if closed_set_only { "AND" } else { "OR" };
    let edge_cols = if has_rich_edge_cols {
        "e.confidence, e.category, e.call_line"
    } else {
        "1.0 as confidence, 'symbol' as category, NULL as call_line"
    };
    let dom1 = domain_sql_expr("s1");
    let dom2 = domain_sql_expr("s2");

    let sql = format!(
        "WITH primary_ids(id) AS (VALUES {values_clause})
         SELECT e.source_id, e.target_id, e.edge_type, e.weight, {edge_cols},
                CASE WHEN s1.file_path != s2.file_path THEN 1 ELSE 0 END AS is_cross_file,
                CASE WHEN {dom1} != {dom2} THEN 1 ELSE 0 END AS is_cross_dir
         FROM symbol_edges e
         JOIN symbols s1 ON s1.id = e.source_id
         JOIN symbols s2 ON s2.id = e.target_id
         WHERE e.edge_type NOT IN ('contains', 'member_of')
           AND s1.kind NOT IN ('package', 'module')
           AND s2.kind NOT IN ('package', 'module')
           AND (e.source_id IN (SELECT id FROM primary_ids)
                {filter_op} e.target_id IN (SELECT id FROM primary_ids))
         ORDER BY is_cross_dir DESC, is_cross_file DESC, e.weight DESC
         LIMIT 800"
    );

    let mut stmt = conn.prepare(&sql)?;
    let params: Vec<&dyn ToSql> = primary_ids.iter().map(|s| s as &dyn ToSql).collect();
    let rows = stmt.query_map(params.as_slice(), |row| {
        Ok(EdgeRecord {
            source: row.get(0)?,
            target: row.get(1)?,
            edge_type: row.get(2)?,
            weight: row.get(3)?,
            confidence: row.get(4).unwrap_or(1.0),
            category: row.get(5).unwrap_or_else(|_| "symbol".to_string()),
            call_line: row.get(6)?,
            is_cross_file: row.get(7).unwrap_or(0),
            is_cross_dir: row.get(8).unwrap_or(0),
        })
    })?;

    Ok(rows.filter_map(|r| r.ok()).collect())
}

/// Executes balanced cross-domain sampling and 1-hop edge expansion for Symbol Graph.
pub fn load_connected_graph_data(conn: &Connection, max_nodes: usize) -> Result<GraphQueryResult> {
    let primary_limit = (max_nodes * 2 / 3).max(120);
    let has_rich_cols = conn.prepare("SELECT language, namespace, receiver FROM symbols LIMIT 0").is_ok();
    let has_rich_edge_cols = conn.prepare("SELECT confidence, category, call_line FROM symbol_edges LIMIT 0").is_ok();

    let node_cols = if has_rich_cols { "s.language, s.namespace, s.receiver" } else { "NULL as language, NULL as namespace, NULL as receiver" };
    let select_rich = if has_rich_cols { "language, namespace, receiver" } else { "NULL, NULL, NULL" };
    let dom1 = domain_sql_expr("s1");
    let dom2 = domain_sql_expr("s2");
    let dom_s = domain_sql_expr("s");

    // 1. Rank real AST symbols across top-level domains, prioritizing cross-folder & cross-file behavioral calls
    let primary_sql = format!(
        "WITH behav AS (
            SELECT e.source_id, e.target_id,
                   CASE WHEN s1.file_path != s2.file_path THEN 1 ELSE 0 END AS is_cross_file,
                   CASE WHEN {dom1} != {dom2} THEN 1 ELSE 0 END AS is_cross_dir
            FROM symbol_edges e
            JOIN symbols s1 ON s1.id = e.source_id
            JOIN symbols s2 ON s2.id = e.target_id
            WHERE e.edge_type NOT IN ('contains', 'member_of')
              AND s1.kind NOT IN ('package', 'module')
              AND s2.kind NOT IN ('package', 'module')
        ),
        node_stats AS (
            SELECT id, COUNT(*) AS degree, SUM(is_cross_file) AS cross_file_deg, SUM(is_cross_dir) AS cross_dir_deg
            FROM (
                SELECT source_id AS id, is_cross_file, is_cross_dir FROM behav
                UNION ALL
                SELECT target_id AS id, is_cross_file, is_cross_dir FROM behav
            )
            GROUP BY id
        ),
        ranked_symbols AS (
            SELECT s.id, s.name, s.kind, s.file_path, s.parent, s.start_line, s.end_line,
                   {node_cols},
                   COALESCE(st.degree, 0) AS degree,
                   COALESCE(st.cross_file_deg, 0) AS cross_file_deg,
                   COALESCE(st.cross_dir_deg, 0) AS cross_dir_deg,
                   ROW_NUMBER() OVER (
                       PARTITION BY {dom_s}
                       ORDER BY COALESCE(st.cross_dir_deg, 0) DESC,
                                COALESCE(st.cross_file_deg, 0) DESC,
                                COALESCE(st.degree, 0) DESC,
                                (s.end_line - s.start_line) DESC,
                                s.id ASC
                   ) AS rank_in_domain
            FROM symbols s
            LEFT JOIN node_stats st ON st.id = s.id
            WHERE s.kind NOT IN ('package', 'module')
        )
        SELECT id, name, kind, file_path, parent, start_line, end_line, degree, {select_rich}
        FROM ranked_symbols
        WHERE rank_in_domain <= 35
        ORDER BY cross_dir_deg DESC, cross_file_deg DESC, degree DESC, (end_line - start_line) DESC, id ASC
        LIMIT ?1"
    );

    let mut node_map = HashMap::new();
    let mut primary_ids = Vec::new();
    let mut stmt = conn.prepare(&primary_sql)?;
    let rows = stmt.query_map([primary_limit], |row| parse_node_row(row, has_rich_cols))?;
    for (id, val) in rows.filter_map(|res| res.ok()) {
        primary_ids.push(id.clone());
        node_map.insert(id, val);
    }

    // 2. Fetch closed-set edges first, then 1-hop expansion edges prioritized by cross-folder connectivity
    let mut candidate_edges = query_edges_for_primary(conn, &primary_ids, true, has_rich_edge_cols)?;
    let expansion_edges = query_edges_for_primary(conn, &primary_ids, false, has_rich_edge_cols)?;
    candidate_edges.extend(expansion_edges);

    let mut neighbor_scores: HashMap<String, (i64, i64, i64)> = HashMap::new();
    for er in &candidate_edges {
        if !node_map.contains_key(&er.source) {
            let entry = neighbor_scores.entry(er.source.clone()).or_insert((0, 0, 0));
            entry.0 += er.is_cross_dir;
            entry.1 += er.is_cross_file;
            entry.2 += 1;
        }
        if !node_map.contains_key(&er.target) {
            let entry = neighbor_scores.entry(er.target.clone()).or_insert((0, 0, 0));
            entry.0 += er.is_cross_dir;
            entry.1 += er.is_cross_file;
            entry.2 += 1;
        }
    }

    // 3. Deterministically hydrate highest-value neighbors up to max_nodes budget
    let remaining_budget = max_nodes.saturating_sub(node_map.len());
    if remaining_budget > 0 && !neighbor_scores.is_empty() {
        let mut ranked_neighbors: Vec<(String, (i64, i64, i64))> = neighbor_scores.into_iter().collect();
        ranked_neighbors.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let hyd_cols = if has_rich_cols { "s.language, s.namespace, s.receiver" } else { "NULL, NULL, NULL" };
        let n_sql = format!(
            "SELECT s.id, s.name, s.kind, s.file_path, s.parent, s.start_line, s.end_line,
                    (SELECT COUNT(*) FROM symbol_edges e
                     WHERE (e.source_id = s.id OR e.target_id = s.id)
                       AND e.edge_type NOT IN ('contains', 'member_of')) as degree,
                    {hyd_cols}
             FROM symbols s
             WHERE s.id = ?1 AND s.kind NOT IN ('package', 'module')"
        );
        let mut n_stmt = conn.prepare(&n_sql)?;

        for (nid, _) in ranked_neighbors.into_iter().take(remaining_budget) {
            if let Ok(mut q) = n_stmt.query([&nid]) {
                if let Ok(Some(row)) = q.next() {
                    if let Ok((id, val)) = parse_node_row(&row, has_rich_cols) {
                        node_map.insert(id, val);
                    }
                }
            }
        }
    }

    // 4. Deduplicated closed-set edge filtering
    let mut seen_edges = HashSet::new();
    let mut edges = Vec::new();
    for er in candidate_edges {
        if node_map.contains_key(&er.source)
            && node_map.contains_key(&er.target)
            && seen_edges.insert((er.source.clone(), er.target.clone(), er.edge_type.clone()))
        {
            edges.push(json!({
                "source": er.source,
                "target": er.target,
                "type": er.edge_type,
                "weight": er.weight,
                "confidence": er.confidence,
                "category": er.category,
                "call_line": er.call_line,
                "origin": "ast",
                "dashed": false,
            }));
        }
    }

    let mut sorted_nodes: Vec<serde_json::Value> = node_map.into_values().collect();
    sorted_nodes.sort_by(|a, b| {
        let (deg_b, deg_a) = (b.get("deg").and_then(|v| v.as_i64()).unwrap_or(0), a.get("deg").and_then(|v| v.as_i64()).unwrap_or(0));
        let (loc_b, loc_a) = (b.get("loc").and_then(|v| v.as_i64()).unwrap_or(0), a.get("loc").and_then(|v| v.as_i64()).unwrap_or(0));
        deg_b.cmp(&deg_a).then_with(|| loc_b.cmp(&loc_a))
    });

    Ok(GraphQueryResult {
        nodes: sorted_nodes,
        edges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_edge_sql_selects_high_degree_hubs_from_late_domain() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE symbols (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                file_path TEXT NOT NULL,
                parent TEXT,
                start_line INTEGER NOT NULL,
                end_line INTEGER NOT NULL
            );
            CREATE TABLE symbol_edges (
                source_id TEXT NOT NULL,
                target_id TEXT NOT NULL,
                edge_type TEXT NOT NULL,
                weight REAL NOT NULL
            );",
        )
        .unwrap();

        for d in 0..4 {
            for i in 0..35 {
                let id = format!("d{d}_{i}");
                let name = format!("fn_{d}_{i}");
                let file_path = format!("d{d:02}/mod.rs");
                conn.execute(
                    "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line)
                     VALUES (?1, ?2, 'function', ?3, NULL, 1, 10)",
                    rusqlite::params![id, name, file_path],
                )
                .unwrap();
            }
        }

        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line)
             VALUES ('hub_a', 'hub_a', 'function', 'z_hub/core.rs', NULL, 1, 50)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line)
             VALUES ('hub_b', 'hub_b', 'function', 'z_hub/core.rs', NULL, 51, 100)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight)
             VALUES ('hub_a', 'hub_b', 'calls', 1.0)",
            [],
        )
        .unwrap();

        for i in 0..8 {
            let sat_id = format!("sat_{i}");
            conn.execute(
                "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line)
                 VALUES (?1, ?1, 'function', 'z_hub/sat.rs', NULL, 1, 10)",
                rusqlite::params![sat_id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight)
                 VALUES ('hub_a', ?1, 'calls', 0.8)",
                rusqlite::params![sat_id],
            )
            .unwrap();
        }

        let result = load_connected_graph_data(&conn, 150).unwrap();
        let has_hub_edge = result
            .edges
            .iter()
            .any(|e| e["source"] == "hub_a" && e["target"] == "hub_b");
        assert!(
            has_hub_edge,
            "edge_sql must order selected primary nodes by degree DESC so late-domain hubs keep their edges"
        );
        assert_eq!(result.edges.len(), 9);
    }

    #[test]
    fn test_symbol_graph_excludes_structural_edges_and_prioritizes_cross_folder_calls() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE symbols (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                file_path TEXT NOT NULL,
                parent TEXT,
                start_line INTEGER NOT NULL,
                end_line INTEGER NOT NULL
            );
            CREATE TABLE symbol_edges (
                source_id TEXT NOT NULL,
                target_id TEXT NOT NULL,
                edge_type TEXT NOT NULL,
                weight REAL NOT NULL
            );",
        )
        .unwrap();

        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line)
             VALUES ('mod_a', 'core.go', 'module', 'pkg_a/core.go', NULL, 1, 200)",
            [],
        )
        .unwrap();

        for i in 0..30 {
            let fn_id = format!("pkg_a_fn_{i}");
            conn.execute(
                "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line)
                 VALUES (?1, ?1, 'function', 'pkg_a/core.go', NULL, 10, 20)",
                rusqlite::params![fn_id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight)
                 VALUES ('mod_a', ?1, 'contains', 1.0)",
                rusqlite::params![fn_id],
            )
            .unwrap();
        }

        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line)
             VALUES ('pkg_b_target', 'Verify', 'function', 'pkg_b/auth.go', NULL, 1, 30)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight)
             VALUES ('pkg_a_fn_0', 'pkg_b_target', 'calls', 1.0)",
            [],
        )
        .unwrap();

        let result = load_connected_graph_data(&conn, 150).unwrap();
        assert!(!result.nodes.iter().any(|n| n["kind"] == "module"), "module pseudo-nodes must be excluded");
        assert!(
            result.edges.iter().all(|e| e["type"] != "contains" && e["type"] != "member_of"),
            "structural contains/member_of edges must be excluded"
        );
        assert!(
            result.edges.iter().any(|e| e["source"] == "pkg_a_fn_0" && e["target"] == "pkg_b_target"),
            "cross-folder behavioral calls edge must be retained"
        );
    }
}
