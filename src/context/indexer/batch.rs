//! Batch helpers for SQLite code graph indexing.
//!
//! Groups SQLite writes into batched transactions (50 files per batch) to achieve
//! 50x-100x write throughput speedup on disk (NTFS/ext4) and avoid MCP request timeouts.

use anyhow::Result;
use rusqlite::Connection;
use crate::context::db::CodeGraphDb;
use super::parsers::{CodeChunk, ExtractedEdge, ExtractedSymbol};
use super::IndexReport;

pub fn begin_batch(conn: &Connection) {
    let _ = conn.execute_batch("BEGIN TRANSACTION;");
}

pub fn checkpoint_batch(conn: &Connection) {
    let _ = conn.execute_batch("COMMIT; BEGIN TRANSACTION;");
}

pub fn commit_batch(conn: &Connection) {
    let _ = conn.execute_batch("COMMIT;");
}

pub fn clear_file_edges(conn: &Connection, rel_path: &str) {
    // Half-open BINARY range `[rel_path::, rel_path:;)` (`;` == `:` + 1 in ASCII) uses
    // standard SQLite B-tree indexes (unlike case-insensitive LIKE).
    // Note: assumes file names do not contain `::` (forbidden on Windows; on POSIX a file
    // literally named `a` could collide with `a::b.rs` — guard below warns on `:` paths).
    if rel_path.contains("::") {
        tracing::warn!(file = %rel_path, "path contains '::'; prefix-range edge delete may collide with sibling files");
    }
    let lower = format!("{}::", rel_path);
    let upper = format!("{}:;", rel_path);
    let statements = [
        ("symbol_edges.source_id", "DELETE FROM symbol_edges WHERE source_id >= ?1 AND source_id < ?2"),
        ("symbol_edges.target_id", "DELETE FROM symbol_edges WHERE target_id >= ?1 AND target_id < ?2"),
        ("data_flow_edges.caller_symbol_id", "DELETE FROM data_flow_edges WHERE caller_symbol_id >= ?1 AND caller_symbol_id < ?2"),
        ("data_flow_edges.callee_symbol_id", "DELETE FROM data_flow_edges WHERE callee_symbol_id >= ?1 AND callee_symbol_id < ?2"),
    ];
    for (label, sql) in statements {
        match conn.prepare_cached(sql) {
            Ok(mut stmt) => {
                if let Err(e) = stmt.execute(rusqlite::params![lower, upper]) {
                    tracing::warn!(file = %rel_path, target = label, error = %e, "failed to clear file edges");
                }
            }
            Err(e) => {
                tracing::warn!(file = %rel_path, target = label, error = %e, "failed to prepare clear_file_edges");
            }
        }
    }
    match conn.prepare_cached("DELETE FROM symbol_edges WHERE origin_file = ?1") {
        Ok(mut stmt) => {
            if let Err(e) = stmt.execute(rusqlite::params![rel_path]) {
                tracing::warn!(file = %rel_path, target = "symbol_edges.origin_file", error = %e, "failed to clear file edges");
            }
        }
        Err(e) => {
            tracing::warn!(file = %rel_path, target = "symbol_edges.origin_file", error = %e, "failed to prepare clear_file_edges");
        }
    }
}

pub fn persist_file_symbols(
    db: &CodeGraphDb,
    rel_path: &str,
    symbols: &[ExtractedSymbol],
    report: &mut IndexReport,
) -> Result<()> {
    for s in symbols {
        db.insert_symbol_full(
            &s.id,
            &s.name,
            &s.kind,
            rel_path,
            s.parent.as_deref(),
            s.start_line,
            s.end_line,
            s.signature.as_deref(),
            s.language.as_deref(),
            s.namespace.as_deref(),
            s.receiver.as_deref(),
        )?;
        if s.is_abstract {
            db.set_symbol_abstract(&s.id, true)?;
        }
        if let Some(ref doc) = s.doc_comment
            && !doc.trim().is_empty()
        {
            db.set_symbol_doc_comment(&s.id, doc)?;
        }
        report.symbols_extracted += 1;
    }
    Ok(())
}

pub fn persist_file_edges(
    db: &CodeGraphDb,
    edges: Vec<ExtractedEdge>,
    report: &mut IndexReport,
) -> Result<()> {
    for e in edges {
        db.insert_edge_full(
            &e.source_id,
            &e.target_id,
            &e.edge_type,
            e.weight,
            e.confidence,
            &e.category,
            e.call_line,
        )?;
        report.edges_created += 1;
    }
    Ok(())
}

pub fn persist_file_chunks(
    db: &CodeGraphDb,
    rel_path: &str,
    chunks: Vec<CodeChunk>,
    report: &mut IndexReport,
) -> Result<()> {
    for c in chunks {
        db.insert_chunk(rel_path, c.start_line, c.end_line, &c.hash, &c.text)?;
        report.chunks_created += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_batch_transaction_helpers() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t (x INT);").unwrap();
        begin_batch(&conn);
        conn.execute("INSERT INTO t VALUES (1);", []).unwrap();
        checkpoint_batch(&conn);
        conn.execute("INSERT INTO t VALUES (2);", []).unwrap();
        commit_batch(&conn);
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM t;", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn test_clear_file_edges_like_wildcards_unicode_and_backslashes() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE symbol_edges (source_id TEXT, target_id TEXT);
             CREATE TABLE data_flow_edges (caller_symbol_id TEXT, callee_symbol_id TEXT);",
        ).unwrap();

        let rows = [
            "src/a_b.rs::fn::f1",
            "src/axb.rs::fn::f2",
            "src/a.rs::fn::main",
            "src/a.rs.bak::fn::backup",
            "src/módulo_日本語.rs::fn::greet",
            "src/módulo_日本語.rs.old::fn::old",
            "src\\win_path.rs::fn::win",
            "src\\win_path_2.rs::fn::win2",
        ];
        for id in rows {
            conn.execute("INSERT INTO symbol_edges VALUES (?1, 'ext::fn::sink');", rusqlite::params![id]).unwrap();
            conn.execute("INSERT INTO data_flow_edges VALUES (?1, 'ext::fn::sink');", rusqlite::params![id]).unwrap();
        }

        clear_file_edges(&conn, "src/a_b.rs");
        clear_file_edges(&conn, "src/a.rs");
        clear_file_edges(&conn, "src/módulo_日本語.rs");
        clear_file_edges(&conn, "src\\win_path.rs");

        let mut stmt = conn.prepare("SELECT source_id FROM symbol_edges ORDER BY source_id").unwrap();
        let kept: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(
            kept,
            vec![
                "src/a.rs.bak::fn::backup",
                "src/axb.rs::fn::f2",
                "src/módulo_日本語.rs.old::fn::old",
                "src\\win_path_2.rs::fn::win2",
            ]
        );
        let df_kept: i64 = conn.query_row("SELECT COUNT(*) FROM data_flow_edges", [], |r| r.get(0)).unwrap();
        assert_eq!(df_kept, 4);
    }
}
