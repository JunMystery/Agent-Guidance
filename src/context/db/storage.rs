use anyhow::Result;
use rusqlite::params;
use std::time::{SystemTime, UNIX_EPOCH};

use super::CodeGraphDb;
use super::{escape_like_literal, sanitize_fts5_query};

impl CodeGraphDb {
    #[cfg(test)]
    pub fn get_file_content_hash(&self, path: &str) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare_cached("SELECT content_hash FROM files WHERE path = ?")?;
        let mut rows = stmt.query(params![path])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row.get(0)?))
        } else {
            Ok(None)
        }
    }

    pub fn get_file_metadata(&self, path: &str) -> Result<Option<(String, u64, i64)>> {
        let mut stmt = self.conn.prepare_cached("SELECT content_hash, size, modified_at FROM files WHERE path = ?")?;
        let mut rows = stmt.query(params![path])?;
        if let Some(row) = rows.next()? {
            Ok(Some((row.get(0)?, row.get::<_, i64>(1)? as u64, row.get(2)?)))
        } else {
            Ok(None)
        }
    }

    pub fn upsert_file(&self, path: &str, content_hash: &str, size: u64, modified_at: i64) -> Result<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;

        self.conn.execute(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(path) DO UPDATE SET
                content_hash = ?2,
                size = ?3,
                modified_at = ?4,
                indexed_at = ?5",
            params![path, content_hash, size as i64, modified_at, now],
        )?;
        Ok(())
    }

    pub fn get_incoming_edge_files(&self, target_file: &str) -> Result<Vec<String>> {
        let lower = format!("{}::", target_file);
        let upper = format!("{}:;", target_file);
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT source_id, origin_file FROM symbol_edges
             WHERE (target_id >= ?1 AND target_id < ?2)
                OR (source_id >= ?1 AND source_id < ?2 AND origin_file IS NOT NULL)",
        )?;
        let rows = stmt.query_map(params![lower, upper], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        let mut seen = std::collections::HashSet::new();
        let mut files = Vec::new();
        for (src_id, origin_file) in rows.flatten() {
            if let Some(file) = src_id.split("::").next()
                && !file.is_empty()
                && file != target_file
                && seen.insert(file.to_string())
            {
                files.push(file.to_string());
            }
            if let Some(origin) = origin_file
                && !origin.is_empty()
                && origin != target_file
                && seen.insert(origin.clone())
            {
                files.push(origin);
            }
        }
        Ok(files)
    }

    pub fn clear_file_data(&self, file_path: &str) -> Result<()> {
        // Cascade will automatically clear symbols, symbol_edges, symbol_vectors, content_chunks, chunk_vectors
        self.conn.execute("DELETE FROM symbols WHERE file_path = ?", params![file_path])?;
        self.conn.execute("DELETE FROM content_chunks WHERE file_path = ?", params![file_path])?;
        if let Ok(mut origin_stmt) = self
            .conn
            .prepare_cached("DELETE FROM symbol_edges WHERE origin_file = ?1")
            && let Err(e) = origin_stmt.execute(params![file_path])
        {
            tracing::warn!(file = %file_path, error = %e, "failed to clear origin_file symbol_edges");
        }
        // Indexed half-open BINARY range deletes (`;` == `:` + 1 in ASCII) matching `clear_file_edges`.
        let lower = format!("{}::", file_path);
        let upper = format!("{}:;", file_path);
        let mut df_caller = self.conn.prepare_cached(
            "DELETE FROM data_flow_edges WHERE caller_symbol_id >= ?1 AND caller_symbol_id < ?2",
        )?;
        if let Err(e) = df_caller.execute(params![lower, upper]) {
            tracing::warn!(file = %file_path, error = %e, "failed to clear caller data_flow_edges");
        }
        let mut df_callee = self.conn.prepare_cached(
            "DELETE FROM data_flow_edges WHERE callee_symbol_id >= ?1 AND callee_symbol_id < ?2",
        )?;
        if let Err(e) = df_callee.execute(params![lower, upper]) {
            tracing::warn!(file = %file_path, error = %e, "failed to clear callee data_flow_edges");
        }
        super::vectors::invalidate_all_tables_for_conn(&self.conn);
        Ok(())
    }

    pub fn delete_file(&self, file_path: &str) -> Result<()> {
        let _ = self.clear_file_data(file_path);
        self.conn.execute("DELETE FROM files WHERE path = ?", params![file_path])?;
        Ok(())
    }

    pub fn delete_file_or_dir_prefix(&self, file_or_dir_path: &str) -> Result<usize> {
        let mut removed = 0usize;
        let clean = file_or_dir_path.trim().trim_end_matches('/');
        if clean.is_empty() {
            return Ok(0);
        }
        let exact_changes = {
            let _ = self.clear_file_data(clean);
            self.conn.execute("DELETE FROM files WHERE path = ?", params![clean])?
        };
        removed += exact_changes;

        let dir_prefix = format!("{}/%", escape_like_literal(clean));
        let mut stmt = self
            .conn
            .prepare_cached("SELECT path FROM files WHERE path LIKE ?1 ESCAPE '\\'")?;
        let child_paths: Vec<String> = stmt
            .query_map(params![dir_prefix], |r| r.get(0))?
            .filter_map(|r| r.ok())
            .collect();
        for child in child_paths {
            if self.delete_file(&child).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn prune_orphaned_files(&self, project_path: &std::path::Path) -> Result<usize> {
        let mut stmt = self.conn.prepare_cached("SELECT path FROM files")?;
        let recorded_paths: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .filter_map(|r| r.ok())
            .collect();

        let mut pruned = 0;
        for path in recorded_paths {
            if (crate::context::exclusion::is_excluded_path(&path) || !project_path.join(&path).exists())
                && self.delete_file(&path).is_ok()
            {
                pruned += 1;
            }
        }

        if pruned > 0 {
            let _ = self.conn.execute_batch(
                "PRAGMA incremental_vacuum;
                 PRAGMA wal_checkpoint(PASSIVE);",
            );
        }

        Ok(pruned)
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg(test)]
    pub fn insert_symbol(
        &self, id: &str, name: &str, kind: &str, file_path: &str,
        parent: Option<&str>, start_line: usize, end_line: usize, signature: Option<&str>,
    ) -> Result<()> {
        self.insert_symbol_full(id, name, kind, file_path, parent, start_line, end_line, signature, None, None, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_symbol_full(
        &self, id: &str, name: &str, kind: &str, file_path: &str,
        parent: Option<&str>, start_line: usize, end_line: usize, signature: Option<&str>,
        language: Option<&str>, namespace: Option<&str>, receiver: Option<&str>,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line, signature, language, namespace, receiver)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                kind = excluded.kind,
                file_path = excluded.file_path,
                parent = excluded.parent,
                start_line = excluded.start_line,
                end_line = excluded.end_line,
                signature = excluded.signature,
                language = excluded.language,
                namespace = excluded.namespace,
                receiver = excluded.receiver",
            params![id, name, kind, file_path, parent, start_line as i64, end_line as i64, signature, language.unwrap_or("unknown"), namespace, receiver],
        )?;
        Ok(())
    }

    pub fn set_symbol_doc_comment(&self, id: &str, doc_comment: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE symbols SET doc_comment = ?1 WHERE id = ?2",
            params![doc_comment, id],
        )?;
        Ok(())
    }

    pub fn set_symbol_abstract(&self, id: &str, is_abstract: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE symbols SET is_abstract = ?1 WHERE id = ?2",
            params![if is_abstract { 1i64 } else { 0i64 }, id],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub fn insert_edge(&self, source_id: &str, target_id: &str, edge_type: &str, weight: f64) -> Result<()> {
        self.insert_edge_full(source_id, target_id, edge_type, weight, 1.0, "symbol", None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_edge_full(
        &self, source_id: &str, target_id: &str, edge_type: &str,
        weight: f64, confidence: f64, category: &str, call_line: Option<usize>,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category, call_line)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![source_id, target_id, edge_type, weight, confidence, category, call_line.map(|l| l as i64)],
        )?;
        Ok(())
    }

    pub fn insert_chunk(
        &self,
        file_path: &str,
        start_line: usize,
        end_line: usize,
        content_hash: &str,
        chunk_text: &str,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO content_chunks (file_path, start_line, end_line, content_hash, chunk_text)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                file_path,
                start_line as i64,
                end_line as i64,
                content_hash,
                chunk_text
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    fn search_content_with_fts(
        &self,
        safe_query: &str,
        limit: usize,
    ) -> Result<Vec<(String, usize, usize, String)>> {
        if safe_query.is_empty() {
            return Ok(Vec::new());
        }

        let mut stmt = self.conn.prepare_cached(
            "SELECT c.file_path, c.start_line, c.end_line, snippet(content_fts, 1, '»', '«', '...', 15)
             FROM content_chunks c
             JOIN content_fts f ON c.id = f.rowid
             WHERE content_fts MATCH ?
             ORDER BY bm25(content_fts)
             LIMIT ?",
        )?;

        let rows = stmt.query_map(params![safe_query, limit as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)? as usize,
                row.get::<_, i64>(2)? as usize,
                row.get::<_, String>(3)?,
            ))
        })?;

        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    pub fn search_content_fts(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<(String, usize, usize, String)>> {
        let safe_query = sanitize_fts5_query(query);
        self.search_content_with_fts(&safe_query, limit)
    }

    pub fn search_content_fts_relaxed(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<(String, usize, usize, String)>> {
        let safe_query = super::sanitize_fts5_or_query(query);
        self.search_content_with_fts(&safe_query, limit)
    }

    pub fn search_related_symbols(&self, symbol_name: &str) -> Result<Vec<(String, String, String)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s1.name, e.edge_type, s2.name
             FROM symbol_edges e
             JOIN symbols s1 ON e.source_id = s1.id
             JOIN symbols s2 ON e.target_id = s2.id
             WHERE s1.name LIKE ?1 ESCAPE '\\' OR s2.name LIKE ?1 ESCAPE '\\'
             LIMIT 20",
        )?;

        let pattern = format!("%{}%", escape_like_literal(symbol_name.trim()));
        let rows = stmt.query_map(params![pattern], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;

        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    /// Count incoming dependencies for a specific file (how many other files import or call symbols in this file)
    pub fn count_incoming_dependencies(&self, file_path: &str) -> Result<usize> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT COUNT(DISTINCT s1.file_path)
             FROM symbol_edges e
             JOIN symbols s1 ON e.source_id = s1.id
             JOIN symbols s2 ON e.target_id = s2.id
             WHERE s2.file_path = ?1 AND s1.file_path != ?1",
        )?;
        let count: i64 = stmt.query_row(params![file_path], |r| r.get(0))?;
        Ok(count as usize)
    }

    /// Get list of other files that depend on symbols defined in this file
    pub fn get_incoming_dependent_files(&self, file_path: &str, limit: usize) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT s1.file_path
             FROM symbol_edges e
             JOIN symbols s1 ON e.source_id = s1.id
             JOIN symbols s2 ON e.target_id = s2.id
             WHERE s2.file_path = ?1 AND s1.file_path != ?1
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![file_path, limit as i64], |r| r.get(0))?;
        let mut files = Vec::new();
        for r in rows {
            files.push(r?);
        }
        Ok(files)
    }

    /// Retrieve precomputed embedding from content-addressable cache
    #[cfg(test)]
    pub fn get_cached_embedding(&self, passage_hash: &str) -> Result<Option<Vec<f32>>> {
        let mut stmt = self.conn.prepare_cached("SELECT vector FROM embedding_cache WHERE passage_hash = ?")?;
        let mut rows = stmt.query(params![passage_hash])?;
        if let Some(row) = rows.next()? {
            let bytes: Vec<u8> = row.get(0)?;
            Ok(Some(super::bytes_to_f32_vec(&bytes)))
        } else {
            Ok(None)
        }
    }

    /// Retrieve precomputed embedding from content-addressable cache for a specific model version
    pub fn get_cached_embedding_for_model(
        &self,
        passage_hash: &str,
        model_version: &str,
    ) -> Result<Option<Vec<f32>>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT vector FROM embedding_cache WHERE passage_hash = ?1 AND model_version = ?2",
        )?;
        let mut rows = stmt.query(params![passage_hash, model_version])?;
        if let Some(row) = rows.next()? {
            let bytes: Vec<u8> = row.get(0)?;
            Ok(Some(super::bytes_to_f32_vec(&bytes)))
        } else {
            Ok(None)
        }
    }

    /// Store computed embedding into content-addressable cache
    pub fn store_cached_embedding(&self, passage_hash: &str, vector: &[f32], model_version: &str) -> Result<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let bytes: Vec<u8> = vector.iter().flat_map(|f| f.to_le_bytes()).collect();
        self.conn.execute(
            "INSERT OR REPLACE INTO embedding_cache (passage_hash, vector, model_version, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![passage_hash, bytes, model_version, now],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db_path(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "storage_test_{}_{}_{:?}",
            label,
            std::process::id(),
            std::thread::current().id()
        ))
    }

    #[test]
    fn test_upsert_symbol_preserves_fts5_integrity_and_edges() {
        let dir = temp_db_path("fts_upsert");
        let _ = std::fs::remove_dir_all(&dir);
        let db = CodeGraphDb::open(&dir.join("graph.db")).unwrap();

        db.upsert_file("src/a.rs", "h1", 10, 1).unwrap();
        db.insert_symbol("src/a.rs::fn::caller::L1", "caller", "function", "src/a.rs", None, 1, 5, Some("fn caller()")).unwrap();
        db.insert_symbol("src/a.rs::fn::target::L10", "target", "function", "src/a.rs", None, 10, 15, Some("fn target()")).unwrap();
        db.insert_edge("src/a.rs::fn::caller::L1", "src/a.rs::fn::target::L10", "calls", 1.0).unwrap();

        // Re-inserting existing symbol id must update in place without corrupting FTS5 or cascading edge deletion
        db.insert_symbol("src/a.rs::fn::target::L10", "target_renamed", "function", "src/a.rs", None, 10, 20, Some("fn target_renamed()")).unwrap();

        db.conn
            .execute("INSERT INTO symbols_fts(symbols_fts) VALUES('integrity-check')", [])
            .expect("symbols_fts integrity check must pass after symbol upsert");

        let related = db.search_related_symbols("target_renamed").unwrap();
        assert_eq!(related.len(), 1);
        assert_eq!(related[0].0, "caller");
        assert_eq!(related[0].2, "target_renamed");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_like_wildcards_are_escaped_in_clear_and_search() {
        let dir = temp_db_path("like_escape");
        let _ = std::fs::remove_dir_all(&dir);
        let db = CodeGraphDb::open(&dir.join("graph.db")).unwrap();

        db.upsert_file("src/a_b.rs", "h1", 10, 1).unwrap();
        db.upsert_file("src/axb.rs", "h2", 10, 1).unwrap();

        db.insert_symbol("src/a_b.rs::fn::foo_bar::L1", "foo_bar", "function", "src/a_b.rs", None, 1, 5, None).unwrap();
        db.insert_symbol("src/axb.rs::fn::fooXbar::L1", "fooXbar", "function", "src/axb.rs", None, 1, 5, None).unwrap();
        db.insert_symbol("src/axb.rs::fn::sink::L10", "sink", "function", "src/axb.rs", None, 10, 15, None).unwrap();

        db.insert_edge("src/a_b.rs::fn::foo_bar::L1", "src/axb.rs::fn::sink::L10", "calls", 1.0).unwrap();
        db.insert_edge("src/axb.rs::fn::fooXbar::L1", "src/axb.rs::fn::sink::L10", "calls", 1.0).unwrap();

        db.conn.execute(
            "INSERT INTO data_flow_edges (caller_symbol_id, callee_symbol_id, source_variable, target_parameter, arg_index, call_line)
             VALUES (?1, ?2, 'x', 'y', 0, 2)",
            params!["src/axb.rs::fn::fooXbar::L1", "src/axb.rs::fn::sink::L10"],
        ).unwrap();

        // Searching with '_' must NOT match 'fooXbar'
        let matches = db.search_related_symbols("foo_bar").unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].0, "foo_bar");

        // Clearing 'src/a_b.rs' must NOT delete data_flow_edges for 'src/axb.rs'
        db.clear_file_data("src/a_b.rs").unwrap();
        let remaining: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM data_flow_edges", [], |r| r.get(0))
            .unwrap();
        assert_eq!(remaining, 1);

        // Escaped LIKE in semantic edges and aliases: '_' must not match arbitrary char.
        db.upsert_semantic_edge("foo_bar", "sink", "rel", None, 0.9, "test").unwrap();
        db.upsert_semantic_edge("fooXbar", "sink", "rel", None, 0.9, "test").unwrap();
        let sem = db.query_semantic_edges_for_symbol("foo_bar").unwrap();
        assert_eq!(sem.len(), 1);
        assert_eq!(sem[0].source_symbol, "foo_bar");

        db.upsert_alias("foo_bar", "src/a_b.rs", Some("foo_bar"), Some(1)).unwrap();
        db.upsert_alias("fooXbar", "src/axb.rs", Some("fooXbar"), Some(1)).unwrap();
        let aliases = db.lookup_aliases("foo_bar", 10).unwrap();
        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases[0].resolved_path, "src/a_b.rs");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_delete_file_or_dir_prefix_purges_nested_without_sibling_collision() {
        let dir = temp_db_path("dir_prefix_delete");
        let _ = std::fs::remove_dir_all(&dir);
        let db = CodeGraphDb::open(&dir.join("graph.db")).unwrap();

        db.upsert_file("src/feature/a.rs", "h1", 10, 1).unwrap();
        db.upsert_file("src/feature/sub/b.rs", "h2", 10, 1).unwrap();
        db.upsert_file("src/feature_other/c.rs", "h3", 10, 1).unwrap();

        let removed = db.delete_file_or_dir_prefix("src/feature").unwrap();
        assert_eq!(removed, 2);
        assert!(db.get_file_metadata("src/feature/a.rs").unwrap().is_none());
        assert!(db.get_file_metadata("src/feature/sub/b.rs").unwrap().is_none());
        assert!(db.get_file_metadata("src/feature_other/c.rs").unwrap().is_some());

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
