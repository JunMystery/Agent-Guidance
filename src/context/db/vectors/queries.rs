//! SQLite vector persistence and two-phase metadata hydration queries.

use anyhow::Result;
use rusqlite::{params, params_from_iter};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

fn dedup_bounded_files(files: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for file in files {
        let clean = file.trim();
        if !clean.is_empty() && seen.insert(clean) {
            unique.push(clean.to_string());
            if unique.len() >= PHASE2_BIND_CHUNK_SIZE {
                break;
            }
        }
    }
    unique
}

use crate::context::db::{CodeGraphDb, PHASE2_BIND_CHUNK_SIZE};
use super::cache::{invalidate_table_cache, scan_top_k_rowids};
use super::{
    ChunkSearchResult, ChunkWithoutVectorRow, SymbolSearchResult, SymbolWithContextRow,
};
#[cfg(test)]
use super::SymbolWithoutVectorRow;

impl CodeGraphDb {
    #[cfg(test)]
    pub fn store_symbol_vector(&self, symbol_id: &str, vector: &[f32], model_version: &str) -> Result<()> {
        self.store_symbol_vector_no_invalidate(symbol_id, vector, model_version)?;
        invalidate_table_cache(&self.conn, "symbol_vectors");
        Ok(())
    }

    pub fn store_symbol_vector_no_invalidate(
        &self,
        symbol_id: &str,
        vector: &[f32],
        model_version: &str,
    ) -> Result<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let bytes: Vec<u8> = vector.iter().flat_map(|f| f.to_le_bytes()).collect();
        let mut stmt = self.conn.prepare_cached(
            "INSERT OR REPLACE INTO symbol_vectors (symbol_id, vector, model_version, created_at)
             VALUES (?1, ?2, ?3, ?4)",
        )?;
        stmt.execute(params![symbol_id, bytes, model_version, now])?;
        Ok(())
    }

    #[cfg(test)]
    pub fn store_chunk_vector(&self, chunk_id: i64, vector: &[f32], model_version: &str) -> Result<()> {
        self.store_chunk_vector_no_invalidate(chunk_id, vector, model_version)?;
        invalidate_table_cache(&self.conn, "chunk_vectors");
        Ok(())
    }

    pub fn store_chunk_vector_no_invalidate(
        &self,
        chunk_id: i64,
        vector: &[f32],
        model_version: &str,
    ) -> Result<()> {
        let bytes: Vec<u8> = vector.iter().flat_map(|f| f.to_le_bytes()).collect();
        let mut stmt = self.conn.prepare_cached(
            "INSERT OR REPLACE INTO chunk_vectors (chunk_id, vector, model_version)
             VALUES (?1, ?2, ?3)",
        )?;
        stmt.execute(params![chunk_id, bytes, model_version])?;
        Ok(())
    }

    /// Returns up to `per_symbol_limit` unique callee leaf names per symbol ID.
    pub fn get_top_callees_for_symbols(
        &self,
        symbol_ids: &[&str],
        per_symbol_limit: usize,
    ) -> Result<HashMap<String, Vec<String>>> {
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        if symbol_ids.is_empty() || per_symbol_limit == 0 {
            return Ok(out);
        }
        for chunk in symbol_ids.chunks(PHASE2_BIND_CHUNK_SIZE) {
            let placeholders = (1..=chunk.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT source_id, target_id
                 FROM symbol_edges
                 WHERE source_id IN ({placeholders})
                   AND edge_type IN ('calls', 'dynamic_dispatch')
                 ORDER BY confidence DESC, weight DESC"
            );
            let mut stmt = self.conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter().copied()), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for r in rows {
                let (src, tgt) = r?;
                let list = out.entry(src).or_default();
                if list.len() >= per_symbol_limit {
                    continue;
                }
                let parts: Vec<&str> = tgt.split("::").collect();
                let leaf = if parts.len() >= 3 {
                    parts[2]
                } else {
                    parts.last().copied().unwrap_or(&tgt)
                }
                .trim();
                if !leaf.is_empty() && !list.iter().any(|existing| existing == leaf) {
                    list.push(leaf.to_string());
                }
            }
        }
        Ok(out)
    }

    /// Deletes symbol/chunk vectors belonging to stale embedding models once the active model works.
    pub fn purge_stale_model_vectors(&self, active_model_version: &str) -> Result<usize> {
        let has_stale: i64 = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM symbol_vectors WHERE model_version != ?1 LIMIT 1)
                 OR EXISTS(SELECT 1 FROM chunk_vectors WHERE model_version != ?1 LIMIT 1)",
            params![active_model_version],
            |row| row.get(0),
        )?;
        if has_stale == 0 {
            return Ok(0);
        }
        let del_syms = self.conn.execute(
            "DELETE FROM symbol_vectors WHERE model_version != ?1",
            params![active_model_version],
        )?;
        let del_chunks = self.conn.execute(
            "DELETE FROM chunk_vectors WHERE model_version != ?1",
            params![active_model_version],
        )?;
        if del_syms > 0 {
            invalidate_table_cache(&self.conn, "symbol_vectors");
        }
        if del_chunks > 0 {
            invalidate_table_cache(&self.conn, "chunk_vectors");
        }
        Ok(del_syms + del_chunks)
    }

    pub fn invalidate_vector_cache(&self, table_name: &'static str) {
        invalidate_table_cache(&self.conn, table_name);
    }

    #[cfg(test)]
    pub fn get_symbols_without_vectors(&self, limit: usize) -> Result<Vec<SymbolWithoutVectorRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id, s.name, s.kind, s.file_path, s.signature
             FROM symbols s
             LEFT JOIN symbol_vectors v ON s.id = v.symbol_id
             WHERE v.symbol_id IS NULL
             LIMIT ?",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn get_symbols_without_vectors_with_context(
        &self,
        limit: usize,
    ) -> Result<Vec<SymbolWithContextRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id, s.name, s.kind, s.file_path, s.signature, s.parent, s.receiver, s.doc_comment
             FROM symbols s
             LEFT JOIN symbol_vectors v ON s.id = v.symbol_id
             WHERE v.symbol_id IS NULL
             LIMIT ?",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn get_chunks_without_vectors(&self, limit: usize) -> Result<Vec<ChunkWithoutVectorRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT c.id, c.file_path, c.start_line, c.end_line, c.chunk_text
             FROM content_chunks c
             LEFT JOIN chunk_vectors v ON c.id = v.chunk_id
             WHERE v.chunk_id IS NULL
             LIMIT ?",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, i64>(2)? as usize,
                row.get::<_, i64>(3)? as usize,
                row.get(4)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn get_symbols_without_vectors_for_model(
        &self,
        limit: usize,
        model_version: &str,
    ) -> Result<Vec<SymbolWithContextRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id, s.name, s.kind, s.file_path, s.signature, s.parent, s.receiver, s.doc_comment
             FROM symbols s
             LEFT JOIN symbol_vectors v ON s.id = v.symbol_id
             LEFT JOIN files f ON s.file_path = f.path
             WHERE v.symbol_id IS NULL OR v.model_version != ?1
             ORDER BY COALESCE(f.indexed_at, 0) DESC, COALESCE(f.modified_at, 0) DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![model_version, limit as i64], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn get_symbols_without_vectors_for_files(
        &self,
        files: &[String],
        limit: usize,
        model_version: &str,
    ) -> Result<Vec<SymbolWithContextRow>> {
        let unique = dedup_bounded_files(files);
        if unique.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let placeholders = (0..unique.len())
            .map(|i| format!("?{}", i + 2))
            .collect::<Vec<_>>()
            .join(", ");
        let limit_idx = unique.len() + 2;
        let sql = format!(
            "SELECT s.id, s.name, s.kind, s.file_path, s.signature, s.parent, s.receiver, s.doc_comment
             FROM symbols s
             LEFT JOIN symbol_vectors v ON s.id = v.symbol_id
             LEFT JOIN files f ON s.file_path = f.path
             WHERE s.file_path IN ({placeholders})
               AND (v.symbol_id IS NULL OR v.model_version != ?1)
             ORDER BY COALESCE(f.indexed_at, 0) DESC, COALESCE(f.modified_at, 0) DESC
             LIMIT ?{limit_idx}"
        );
        let mut params_vec = Vec::with_capacity(unique.len() + 2);
        params_vec.push(rusqlite::types::Value::from(model_version.to_string()));
        for file in unique {
            params_vec.push(rusqlite::types::Value::from(file));
        }
        params_vec.push(rusqlite::types::Value::from(limit as i64));
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params_from_iter(params_vec), |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn get_chunks_without_vectors_for_model(
        &self,
        limit: usize,
        model_version: &str,
    ) -> Result<Vec<ChunkWithoutVectorRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT c.id, c.file_path, c.start_line, c.end_line, c.chunk_text
             FROM content_chunks c
             LEFT JOIN chunk_vectors v ON c.id = v.chunk_id
             LEFT JOIN files f ON c.file_path = f.path
             WHERE v.chunk_id IS NULL OR v.model_version != ?1
             ORDER BY COALESCE(f.indexed_at, 0) DESC, COALESCE(f.modified_at, 0) DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![model_version, limit as i64], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, i64>(2)? as usize,
                row.get::<_, i64>(3)? as usize,
                row.get(4)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn get_chunks_without_vectors_for_files(
        &self,
        files: &[String],
        limit: usize,
        model_version: &str,
    ) -> Result<Vec<ChunkWithoutVectorRow>> {
        let unique = dedup_bounded_files(files);
        if unique.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let placeholders = (0..unique.len())
            .map(|i| format!("?{}", i + 2))
            .collect::<Vec<_>>()
            .join(", ");
        let limit_idx = unique.len() + 2;
        let sql = format!(
            "SELECT c.id, c.file_path, c.start_line, c.end_line, c.chunk_text
             FROM content_chunks c
             LEFT JOIN chunk_vectors v ON c.id = v.chunk_id
             LEFT JOIN files f ON c.file_path = f.path
             WHERE c.file_path IN ({placeholders})
               AND (v.chunk_id IS NULL OR v.model_version != ?1)
             ORDER BY COALESCE(f.indexed_at, 0) DESC, COALESCE(f.modified_at, 0) DESC
             LIMIT ?{limit_idx}"
        );
        let mut params_vec = Vec::with_capacity(unique.len() + 2);
        params_vec.push(rusqlite::types::Value::from(model_version.to_string()));
        for file in unique {
            params_vec.push(rusqlite::types::Value::from(file));
        }
        params_vec.push(rusqlite::types::Value::from(limit as i64));
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params_from_iter(params_vec), |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, i64>(2)? as usize,
                row.get::<_, i64>(3)? as usize,
                row.get(4)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn has_unembedded_for_model(&self, model_version: &str) -> bool {
        let missing_syms: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM symbols s
                    LEFT JOIN symbol_vectors v ON s.id = v.symbol_id
                    WHERE v.symbol_id IS NULL OR v.model_version != ?1
                    LIMIT 1
                )",
                params![model_version],
                |r| r.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false);
        if missing_syms {
            return true;
        }
        self.conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM content_chunks c
                    LEFT JOIN chunk_vectors v ON c.id = v.chunk_id
                    WHERE v.chunk_id IS NULL OR v.model_version != ?1
                    LIMIT 1
                )",
                params![model_version],
                |r| r.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false)
    }

    #[cfg(test)]
    pub fn vector_search_symbols(
        &self,
        query_vector: &[f32],
        top_k: usize,
        threshold: f32,
    ) -> Result<Vec<SymbolSearchResult>> {
        self.vector_search_symbols_for_model(query_vector, top_k, threshold, None)
    }

    pub fn vector_search_symbols_for_model(
        &self,
        query_vector: &[f32],
        top_k: usize,
        threshold: f32,
        model_version: Option<&str>,
    ) -> Result<Vec<SymbolSearchResult>> {
        if query_vector.is_empty() || top_k == 0 {
            return Ok(Vec::new());
        }
        let (winners, _) = scan_top_k_rowids(
            &self.conn,
            "symbol_vectors",
            query_vector,
            top_k,
            threshold,
            true,
            model_version,
        )?;
        if winners.is_empty() {
            return Ok(Vec::new());
        }
        let score_by_rowid: HashMap<i64, f32> = winners.iter().copied().collect();
        let winner_ids: Vec<i64> = winners.iter().map(|(id, _)| *id).collect();
        let mut matches = Vec::with_capacity(winner_ids.len());
        for chunk in winner_ids.chunks(PHASE2_BIND_CHUNK_SIZE) {
            let placeholders = (1..=chunk.len()).map(|i| format!("?{}", i)).collect::<Vec<_>>().join(", ");
            let sql = format!(
                "SELECT v.rowid, s.name, s.file_path, s.start_line, s.end_line, s.signature, s.parent, s.receiver
                 FROM symbol_vectors v
                 JOIN symbols s ON v.symbol_id = s.id
                 WHERE v.rowid IN ({})",
                placeholders
            );
            let mut stmt = self.conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)? as usize,
                    row.get::<_, Option<i64>>(4)?.map(|l| l as usize),
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            })?;
            for r in rows {
                let (rowid, name, file_path, start_line, end_line, signature, parent, receiver) = r?;
                if let Some(&score) = score_by_rowid.get(&rowid) {
                    matches.push(SymbolSearchResult {
                        name, file_path, start_line, end_line, signature, parent, receiver, score,
                    });
                }
            }
        }
        matches.sort_by(|a, b| b.score.total_cmp(&a.score));
        matches.truncate(top_k);
        Ok(matches)
    }

    #[cfg(test)]
    pub fn vector_search_chunks(
        &self,
        query_vector: &[f32],
        top_k: usize,
        threshold: f32,
    ) -> Result<Vec<ChunkSearchResult>> {
        self.vector_search_chunks_for_model(query_vector, top_k, threshold, None)
    }

    pub fn vector_search_chunks_for_model(
        &self,
        query_vector: &[f32],
        top_k: usize,
        threshold: f32,
        model_version: Option<&str>,
    ) -> Result<Vec<ChunkSearchResult>> {
        if query_vector.is_empty() || top_k == 0 {
            return Ok(Vec::new());
        }
        let (winners, _) = scan_top_k_rowids(
            &self.conn,
            "chunk_vectors",
            query_vector,
            top_k,
            threshold,
            true,
            model_version,
        )?;
        if winners.is_empty() {
            return Ok(Vec::new());
        }
        let score_by_id: HashMap<i64, f32> = winners.iter().copied().collect();
        let winner_ids: Vec<i64> = winners.iter().map(|(id, _)| *id).collect();
        let mut matches = Vec::with_capacity(winner_ids.len());
        for chunk in winner_ids.chunks(PHASE2_BIND_CHUNK_SIZE) {
            let placeholders = (1..=chunk.len()).map(|i| format!("?{}", i)).collect::<Vec<_>>().join(", ");
            let sql = format!(
                "SELECT c.id, c.file_path, c.start_line, c.end_line, c.chunk_text
                 FROM content_chunks c
                 WHERE c.id IN ({})",
                placeholders
            );
            let mut stmt = self.conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? as usize,
                    row.get::<_, i64>(3)? as usize,
                    row.get::<_, String>(4)?,
                ))
            })?;
            for r in rows {
                let (chunk_id, file_path, start_line, end_line, chunk_text) = r?;
                if let Some(&score) = score_by_id.get(&chunk_id) {
                    matches.push(ChunkSearchResult {
                        file_path, start_line, end_line, chunk_text, score,
                    });
                }
            }
        }
        matches.sort_by(|a, b| b.score.total_cmp(&a.score));
        matches.truncate(top_k);
        Ok(matches)
    }
}
