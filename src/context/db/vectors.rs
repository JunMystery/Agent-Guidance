use anyhow::Result;
use rayon::prelude::*;
use rusqlite::{params, params_from_iter, Connection};
use std::collections::{BinaryHeap, HashMap};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use super::CodeGraphDb;

const MAX_CACHED_TABLES: usize = 32;
const PHASE2_BIND_CHUNK_SIZE: usize = 500;
const PARALLEL_VECTOR_SCAN_THRESHOLD: usize = 4_096;
const PARALLEL_SCAN_CHUNK: usize = 1_024;

#[derive(Clone, Debug)]
pub(crate) struct FlatVectorTable {
    pub(crate) dim: usize,
    row_count: i64,
    max_rowid: i64,
    sum_rowid: i64,
    data_version: i64,
    pub(crate) rowids: Vec<i64>,
    pub(crate) vectors: Vec<f32>,
}

impl FlatVectorTable {
    pub(crate) fn get_vector(&self, rowid: i64) -> Option<Vec<f32>> {
        let idx = self.rowids.binary_search(&rowid).ok()?;
        let start = idx * self.dim;
        let end = start + self.dim;
        self.vectors.get(start..end).map(|s| s.to_vec())
    }
}

#[derive(Clone, Copy, Debug)]
struct TableStats {
    row_count: i64,
    max_rowid: i64,
    sum_rowid: i64,
    data_version: i64,
}

impl TableStats {
    fn matches(&self, table: &FlatVectorTable) -> bool {
        self.row_count == table.row_count
            && self.max_rowid == table.max_rowid
            && self.sum_rowid == table.sum_rowid
            && self.data_version == table.data_version
    }
}

#[derive(Clone, Debug)]
pub(crate) struct MinScoredId<Id> {
    pub(crate) score: f32,
    pub(crate) id: Id,
}

impl<Id: Ord> PartialEq for MinScoredId<Id> {
    fn eq(&self, other: &Self) -> bool {
        self.score.to_bits() == other.score.to_bits() && self.id == other.id
    }
}

impl<Id: Ord> Eq for MinScoredId<Id> {}

impl<Id: Ord> PartialOrd for MinScoredId<Id> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<Id: Ord> Ord for MinScoredId<Id> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .score
            .total_cmp(&self.score)
            .then_with(|| other.id.cmp(&self.id))
    }
}

#[inline]
pub(crate) fn push_bounded<Id: Ord>(
    heap: &mut BinaryHeap<MinScoredId<Id>>,
    top_k: usize,
    score: f32,
    id: Id,
) {
    if top_k == 0 || score.is_nan() {
        return;
    }
    let candidate = MinScoredId { score, id };
    if heap.len() < top_k {
        heap.push(candidate);
    } else if let Some(min_top) = heap.peek()
        && candidate < *min_top
    {
        heap.pop();
        heap.push(candidate);
    }
}

type VectorCacheMap = HashMap<(String, &'static str, Option<String>), Arc<FlatVectorTable>>;
pub(crate) type TopKScanResult = (Vec<(i64, f32)>, Option<Arc<FlatVectorTable>>);
pub type SymbolWithoutVectorRow = (String, String, String, String, Option<String>);
pub type SymbolWithContextRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);
pub type ChunkWithoutVectorRow = (i64, String, usize, usize, String);

fn insert_into_cache(
    cache_key: (String, &'static str, Option<String>),
    table: Arc<FlatVectorTable>,
) {
    let mut guard = vector_cache().write().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_CACHED_TABLES
        && !guard.contains_key(&cache_key)
        && let Some(evict_key) = guard.keys().next().cloned()
    {
        guard.remove(&evict_key);
    }
    guard.insert(cache_key, table);
}

fn vector_cache() -> &'static RwLock<VectorCacheMap> {
    static CACHE: OnceLock<RwLock<VectorCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn get_db_cache_key(conn: &Connection) -> Option<String> {
    let mut stmt = conn.prepare("PRAGMA database_list").ok()?;
    let mut rows = stmt.query([]).ok()?;
    while let Ok(Some(row)) = rows.next() {
        let name: String = row.get(1).ok()?;
        if name == "main" {
            let file: String = row.get(2).ok()?;
            if file.is_empty() || file == ":memory:" {
                return None;
            }
            let canonical = std::fs::canonicalize(&file)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or(file);
            return Some(canonical);
        }
    }
    None
}

fn query_table_stats(
    conn: &Connection,
    table_name: &'static str,
    model_version: Option<&str>,
) -> Result<TableStats> {
    let data_version: i64 = conn.query_row("PRAGMA data_version", [], |r| r.get(0))?;
    let (row_count, max_rowid, sum_rowid): (i64, i64, i64) = match model_version {
        Some(mv) => {
            let sql = format!(
                "SELECT COUNT(*), COALESCE(MAX(rowid), 0), COALESCE(SUM(rowid), 0) FROM {} WHERE model_version = ?1",
                table_name
            );
            conn.query_row(&sql, params![mv], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        }
        None => {
            let sql = format!(
                "SELECT COUNT(*), COALESCE(MAX(rowid), 0), COALESCE(SUM(rowid), 0) FROM {}",
                table_name
            );
            conn.query_row(&sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        }
    };
    Ok(TableStats {
        row_count,
        max_rowid,
        sum_rowid,
        data_version,
    })
}

pub(crate) fn invalidate_table_cache(conn: &Connection, table_name: &'static str) {
    if let Some(db_key) = get_db_cache_key(conn) {
        let mut guard = vector_cache().write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|(k_db, k_tbl, _), _| !(k_db == &db_key && *k_tbl == table_name));
    }
}

pub(crate) fn invalidate_all_tables_for_conn(conn: &Connection) {
    if let Some(db_key) = get_db_cache_key(conn) {
        let mut guard = vector_cache().write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|(k_db, k_tbl, _), _| {
            !(k_db == &db_key && (*k_tbl == "symbol_vectors" || *k_tbl == "chunk_vectors"))
        });
    }
}

pub(crate) fn invalidate_if_empty(conn: &Connection) {
    let Some(db_key) = get_db_cache_key(conn) else {
        return;
    };
    let sym_empty = conn
        .query_row("SELECT COUNT(*) FROM symbol_vectors", [], |r| r.get::<_, i64>(0))
        .map(|c| c == 0)
        .unwrap_or(false);
    let chunk_empty = conn
        .query_row("SELECT COUNT(*) FROM chunk_vectors", [], |r| r.get::<_, i64>(0))
        .map(|c| c == 0)
        .unwrap_or(false);

    if sym_empty || chunk_empty {
        let mut guard = vector_cache().write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|(k_db, k_tbl, _), _| {
            !((sym_empty && k_db == &db_key && *k_tbl == "symbol_vectors")
                || (chunk_empty && k_db == &db_key && *k_tbl == "chunk_vectors"))
        });
    }
}

pub(crate) fn load_or_refresh_flat_cache(
    conn: &Connection,
    table_name: &'static str,
    model_version: Option<&str>,
) -> Result<Option<Arc<FlatVectorTable>>> {
    let Some(db_key) = get_db_cache_key(conn) else {
        return Ok(None);
    };

    let stats = query_table_stats(conn, table_name, model_version)?;
    let cache_key = (db_key, table_name, model_version.map(str::to_string));

    {
        let guard = vector_cache().read().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.get(&cache_key)
            && stats.matches(existing)
        {
            return Ok(Some(Arc::clone(existing)));
        }
    }

    if stats.row_count == 0 {
        let empty = Arc::new(FlatVectorTable {
            dim: 0,
            row_count: stats.row_count,
            max_rowid: stats.max_rowid,
            sum_rowid: stats.sum_rowid,
            data_version: stats.data_version,
            rowids: Vec::new(),
            vectors: Vec::new(),
        });
        insert_into_cache(cache_key, Arc::clone(&empty));
        return Ok(Some(empty));
    }

    let (sql, param_val) = match model_version {
        Some(mv) => (
            format!(
                "SELECT rowid, vector FROM {} WHERE model_version = ?1 ORDER BY rowid ASC",
                table_name
            ),
            Some(mv),
        ),
        None => (
            format!("SELECT rowid, vector FROM {} ORDER BY rowid ASC", table_name),
            None,
        ),
    };
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = if let Some(mv) = param_val {
        stmt.query(params![mv])?
    } else {
        stmt.query([])?
    };

    let mut dim: Option<usize> = None;
    let mut rowids = Vec::with_capacity(stats.row_count.max(0) as usize);
    let mut vectors = Vec::new();

    while let Some(row) = rows.next()? {
        let rowid: i64 = row.get(0)?;
        let blob: Vec<u8> = row.get(1)?;
        if blob.is_empty() || !blob.len().is_multiple_of(4) {
            continue;
        }
        let vec_len = blob.len() / 4;
        match dim {
            None => {
                dim = Some(vec_len);
                vectors.reserve(stats.row_count.max(0) as usize * vec_len);
            }
            Some(expected) if expected != vec_len => {
                return Ok(None);
            }
            _ => {}
        }
        rowids.push(rowid);
        let (chunks, _) = blob.as_chunks::<4>();
        vectors.extend(chunks.iter().map(|&c| f32::from_le_bytes(c)));
    }

    let built = Arc::new(FlatVectorTable {
        dim: dim.unwrap_or(0),
        row_count: stats.row_count,
        max_rowid: stats.max_rowid,
        sum_rowid: stats.sum_rowid,
        data_version: stats.data_version,
        rowids,
        vectors,
    });

    insert_into_cache(cache_key, Arc::clone(&built));
    Ok(Some(built))
}

fn scan_flat_chunk_top_k(
    flat: &FlatVectorTable,
    start: usize,
    end: usize,
    query_vector: &[f32],
    top_k: usize,
    min_score: f32,
    inclusive_min: bool,
) -> BinaryHeap<MinScoredId<i64>> {
    let mut heap: BinaryHeap<MinScoredId<i64>> = BinaryHeap::with_capacity(top_k.min(1024));
    for idx in start..end {
        let rowid = flat.rowids[idx];
        let offset = idx * flat.dim;
        let vec_slice = &flat.vectors[offset..offset + flat.dim];
        let score = dot_similarity(query_vector, vec_slice);
        let passes = if inclusive_min {
            score >= min_score
        } else {
            score > min_score
        };
        if passes {
            push_bounded(&mut heap, top_k, score, rowid);
        }
    }
    heap
}

fn scan_flat_table_top_k(
    flat: &FlatVectorTable,
    query_vector: &[f32],
    top_k: usize,
    min_score: f32,
    inclusive_min: bool,
) -> Vec<(i64, f32)> {
    if flat.dim != query_vector.len() || flat.dim == 0 || flat.rowids.is_empty() {
        return Vec::new();
    }
    let n = flat.rowids.len();
    let merged_heap = if n < PARALLEL_VECTOR_SCAN_THRESHOLD {
        scan_flat_chunk_top_k(flat, 0, n, query_vector, top_k, min_score, inclusive_min)
    } else {
        let num_chunks = n.div_ceil(PARALLEL_SCAN_CHUNK);
        let chunk_heaps: Vec<BinaryHeap<MinScoredId<i64>>> = (0..num_chunks)
            .into_par_iter()
            .map(|c| {
                let start = c * PARALLEL_SCAN_CHUNK;
                let end = (start + PARALLEL_SCAN_CHUNK).min(n);
                scan_flat_chunk_top_k(flat, start, end, query_vector, top_k, min_score, inclusive_min)
            })
            .collect();
        let mut merged: BinaryHeap<MinScoredId<i64>> = BinaryHeap::with_capacity(top_k.min(1024));
        for chunk_heap in chunk_heaps {
            for item in chunk_heap {
                push_bounded(&mut merged, top_k, item.score, item.id);
            }
        }
        merged
    };
    let mut winners: Vec<(i64, f32)> = merged_heap.into_iter().map(|e| (e.id, e.score)).collect();
    winners.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    winners
}

pub(crate) fn scan_top_k_rowids(
    conn: &Connection,
    table_name: &'static str,
    query_vector: &[f32],
    top_k: usize,
    min_score: f32,
    inclusive_min: bool,
    model_version: Option<&str>,
) -> Result<TopKScanResult> {
    if query_vector.is_empty() || top_k == 0 {
        return Ok((Vec::new(), None));
    }

    if let Some(flat) = load_or_refresh_flat_cache(conn, table_name, model_version)? {
        let winners = scan_flat_table_top_k(&flat, query_vector, top_k, min_score, inclusive_min);
        return Ok((winners, Some(flat)));
    }

    let mut heap: BinaryHeap<MinScoredId<i64>> = BinaryHeap::with_capacity(top_k.min(1024));
    let passes = |score: f32| -> bool {
        if inclusive_min {
            score >= min_score
        } else {
            score > min_score
        }
    };

    // Fallback for in-memory or non-uniform-dimension databases: 2-phase SQLite scan with O(K) heap.
    let (sql, param_val) = match model_version {
        Some(mv) => (
            format!("SELECT rowid, vector FROM {} WHERE model_version = ?1", table_name),
            Some(mv),
        ),
        None => (format!("SELECT rowid, vector FROM {}", table_name), None),
    };
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = if let Some(mv) = param_val {
        stmt.query(params![mv])?
    } else {
        stmt.query([])?
    };
    while let Some(row) = rows.next()? {
        let rowid: i64 = row.get(0)?;
        let blob: Vec<u8> = row.get(1)?;
        let score = dot_similarity_bytes(query_vector, &blob);
        if passes(score) {
            push_bounded(&mut heap, top_k, score, rowid);
        }
    }

    let mut winners: Vec<(i64, f32)> = heap.into_iter().map(|e| (e.id, e.score)).collect();
    winners.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    Ok((winners, None))
}

impl CodeGraphDb {
    pub fn store_symbol_vector(&self, symbol_id: &str, vector: &[f32], model_version: &str) -> Result<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;

        let bytes: Vec<u8> = vector.iter().flat_map(|f| f.to_le_bytes()).collect();

        self.conn.execute(
            "INSERT OR REPLACE INTO symbol_vectors (symbol_id, vector, model_version, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![symbol_id, bytes, model_version, now],
        )?;
        invalidate_table_cache(&self.conn, "symbol_vectors");
        Ok(())
    }

    pub fn store_chunk_vector(&self, chunk_id: i64, vector: &[f32], model_version: &str) -> Result<()> {
        let bytes: Vec<u8> = vector.iter().flat_map(|f| f.to_le_bytes()).collect();

        self.conn.execute(
            "INSERT OR REPLACE INTO chunk_vectors (chunk_id, vector, model_version)
             VALUES (?1, ?2, ?3)",
            params![chunk_id, bytes, model_version],
        )?;
        invalidate_table_cache(&self.conn, "chunk_vectors");
        Ok(())
    }

    #[allow(dead_code)]
    pub fn get_symbols_without_vectors(&self, limit: usize) -> Result<Vec<SymbolWithoutVectorRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.name, s.kind, s.file_path, s.signature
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
            ))
        })?;

        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    pub fn get_symbols_without_vectors_with_context(
        &self,
        limit: usize,
    ) -> Result<Vec<SymbolWithContextRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.name, s.kind, s.file_path, s.signature, s.parent, s.receiver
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
            ))
        })?;

        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    pub fn get_chunks_without_vectors(&self, limit: usize) -> Result<Vec<ChunkWithoutVectorRow>> {
        let mut stmt = self.conn.prepare(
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

        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    pub fn get_symbols_without_vectors_for_model(
        &self,
        limit: usize,
        model_version: &str,
    ) -> Result<Vec<SymbolWithContextRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.name, s.kind, s.file_path, s.signature, s.parent, s.receiver
             FROM symbols s
             LEFT JOIN symbol_vectors v ON s.id = v.symbol_id
             WHERE v.symbol_id IS NULL OR v.model_version != ?1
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
            ))
        })?;
        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    pub fn get_chunks_without_vectors_for_model(
        &self,
        limit: usize,
        model_version: &str,
    ) -> Result<Vec<ChunkWithoutVectorRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.file_path, c.start_line, c.end_line, c.chunk_text
             FROM content_chunks c
             LEFT JOIN chunk_vectors v ON c.id = v.chunk_id
             WHERE v.chunk_id IS NULL OR v.model_version != ?1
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
        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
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

    #[allow(dead_code)]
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

        // Phase 1: Scan ONLY (rowid, vector) via flat cache or SQLite into a bounded min-heap.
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

        // Phase 2: Hydrate full symbol metadata ONLY for <= top_k winning rowids.
        let mut matches = Vec::with_capacity(winner_ids.len());
        for chunk in winner_ids.chunks(PHASE2_BIND_CHUNK_SIZE) {
            let placeholders = (1..=chunk.len())
                .map(|i| format!("?{}", i))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT v.rowid, s.name, s.kind, s.file_path, s.start_line, s.end_line, s.signature, s.parent, s.receiver
                 FROM symbol_vectors v
                 JOIN symbols s ON v.symbol_id = s.id
                 WHERE v.rowid IN ({})",
                placeholders
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |row| {
                let rowid: i64 = row.get(0)?;
                let name: String = row.get(1)?;
                let kind: String = row.get(2)?;
                let file_path: String = row.get(3)?;
                let start_line = row.get::<_, i64>(4)? as usize;
                let end_line = row.get::<_, Option<i64>>(5)?.map(|l| l as usize);
                let signature: Option<String> = row.get(6)?;
                let parent: Option<String> = row.get(7)?;
                let receiver: Option<String> = row.get(8)?;
                Ok((rowid, name, kind, file_path, start_line, end_line, signature, parent, receiver))
            })?;

            for r in rows {
                let (rowid, name, kind, file_path, start_line, end_line, signature, parent, receiver) = r?;
                if let Some(&score) = score_by_rowid.get(&rowid) {
                    matches.push(SymbolSearchResult {
                        name,
                        kind,
                        file_path,
                        start_line,
                        end_line,
                        signature,
                        parent,
                        receiver,
                        score,
                    });
                }
            }
        }

        matches.sort_by(|a, b| b.score.total_cmp(&a.score));
        matches.truncate(top_k);
        Ok(matches)
    }

    #[allow(dead_code)]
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

        // Phase 1: Scan ONLY (chunk_id/rowid, vector) via flat cache or SQLite into a bounded min-heap.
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

        // Phase 2: Hydrate chunk text and line metadata ONLY for <= top_k winning chunk_ids.
        let mut matches = Vec::with_capacity(winner_ids.len());
        for chunk in winner_ids.chunks(PHASE2_BIND_CHUNK_SIZE) {
            let placeholders = (1..=chunk.len())
                .map(|i| format!("?{}", i))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT c.id, c.file_path, c.start_line, c.end_line, c.chunk_text
                 FROM content_chunks c
                 WHERE c.id IN ({})",
                placeholders
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |row| {
                let chunk_id: i64 = row.get(0)?;
                let file_path: String = row.get(1)?;
                let start_line = row.get::<_, i64>(2)? as usize;
                let end_line = row.get::<_, i64>(3)? as usize;
                let chunk_text: String = row.get(4)?;
                Ok((chunk_id, file_path, start_line, end_line, chunk_text))
            })?;

            for r in rows {
                let (chunk_id, file_path, start_line, end_line, chunk_text) = r?;
                if let Some(&score) = score_by_id.get(&chunk_id) {
                    matches.push(ChunkSearchResult {
                        file_path,
                        start_line,
                        end_line,
                        chunk_text,
                        score,
                    });
                }
            }
        }

        matches.sort_by(|a, b| b.score.total_cmp(&a.score));
        matches.truncate(top_k);
        Ok(matches)
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct SymbolSearchResult {
    pub name: String,
    pub kind: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: Option<usize>,
    pub signature: Option<String>,
    pub parent: Option<String>,
    pub receiver: Option<String>,
    pub score: f32,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ChunkSearchResult {
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub chunk_text: String,
    pub score: f32,
}

pub fn bytes_to_f32_vec(bytes: &[u8]) -> Vec<f32> {
    let (chunks, _) = bytes.as_chunks::<4>();
    chunks.iter().map(|&chunk| f32::from_le_bytes(chunk)).collect()
}

/// Computes dot product over two f32 slices using 4-way unrolled accumulation.
#[inline]
pub fn dot_similarity(v1: &[f32], v2: &[f32]) -> f32 {
    if v1.len() != v2.len() || v1.is_empty() {
        return 0.0;
    }
    let mut acc0 = 0.0f32;
    let mut acc1 = 0.0f32;
    let mut acc2 = 0.0f32;
    let mut acc3 = 0.0f32;
    let (chunks1, rem1) = v1.as_chunks::<4>();
    let (chunks2, rem2) = v2.as_chunks::<4>();
    for (a, b) in chunks1.iter().zip(chunks2.iter()) {
        acc0 += a[0] * b[0];
        acc1 += a[1] * b[1];
        acc2 += a[2] * b[2];
        acc3 += a[3] * b[3];
    }
    let mut rem = 0.0f32;
    for (&a, &b) in rem1.iter().zip(rem2.iter()) {
        rem += a * b;
    }
    (acc0 + acc1) + (acc2 + acc3) + rem
}

/// Computes dot product directly over raw little-endian f32 byte slice without heap allocation.
#[inline]
pub fn dot_similarity_bytes(v1: &[f32], bytes: &[u8]) -> f32 {
    if v1.len() * 4 != bytes.len() || v1.is_empty() {
        return 0.0;
    }
    let (chunks, _) = bytes.as_chunks::<4>();
    v1.iter()
        .zip(chunks.iter().map(|&c| f32::from_le_bytes(c)))
        .map(|(a, b)| a * b)
        .sum()
}

pub fn cosine_similarity(v1: &[f32], v2: &[f32]) -> f32 {
    if v1.len() != v2.len() || v1.is_empty() {
        return 0.0;
    }
    let dot: f32 = v1.iter().zip(v2.iter()).map(|(a, b)| a * b).sum();
    let norm1: f32 = v1.iter().map(|a| a * a).sum::<f32>().sqrt();
    let norm2: f32 = v2.iter().map(|b| b * b).sum::<f32>().sqrt();
    if norm1 == 0.0 || norm2 == 0.0 {
        return 0.0;
    }
    dot / (norm1 * norm2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "vectors_test_{}_{}_{}_{:?}",
            label,
            std::process::id(),
            id,
            std::thread::current().id()
        ))
    }

    #[test]
    fn test_vector_search_symbols_and_chunks_bounded_top_k() {
        let dir = unique_temp_dir("bounded_topk");
        let _ = std::fs::remove_dir_all(&dir);
        let db = CodeGraphDb::open(&dir.join("graph.db")).unwrap();

        db.upsert_file("src/lib.rs", "h1", 100, 1).unwrap();
        for i in 0..8 {
            let sym_id = format!("src/lib.rs::fn::f{}::L{}", i, i * 10 + 1);
            let name = format!("func_{}", i);
            db.insert_symbol_full(
                &sym_id,
                &name,
                "function",
                "src/lib.rs",
                Some("Engine"),
                i * 10 + 1,
                i * 10 + 8,
                Some(&format!("fn {}()", name)),
                Some("rust"),
                None,
                Some("&self"),
            )
            .unwrap();

            let primary = (i as f32 + 1.0) * 0.1;
            let vec = vec![primary, 1.0 - primary, 0.0];
            db.store_symbol_vector(&sym_id, &vec, "multilingual-e5-small")
                .unwrap();

            let chunk_id = db
                .insert_chunk(
                    "src/lib.rs",
                    i * 10 + 1,
                    i * 10 + 8,
                    &format!("ch_{}", i),
                    &format!("chunk body number {}", i),
                )
                .unwrap();
            db.store_chunk_vector(chunk_id, &vec, "multilingual-e5-small")
                .unwrap();
        }

        let query = vec![1.0, 0.0, 0.0];
        let sym_hits = db.vector_search_symbols(&query, 3, 0.35).unwrap();
        assert_eq!(sym_hits.len(), 3);
        assert_eq!(sym_hits[0].name, "func_7");
        assert_eq!(sym_hits[1].name, "func_6");
        assert_eq!(sym_hits[2].name, "func_5");
        assert_eq!(sym_hits[0].parent.as_deref(), Some("Engine"));
        assert_eq!(sym_hits[0].receiver.as_deref(), Some("&self"));

        let chunk_hits = db.vector_search_chunks(&query, 3, 0.35).unwrap();
        assert_eq!(chunk_hits.len(), 3);
        assert!(chunk_hits[0].chunk_text.contains("chunk body number 7"));
        assert!(chunk_hits[1].chunk_text.contains("chunk body number 6"));
        assert!(chunk_hits[2].chunk_text.contains("chunk body number 5"));

        assert!(db.vector_search_symbols(&query, 0, 0.1).unwrap().is_empty());
        assert!(db.vector_search_chunks(&[], 3, 0.1).unwrap().is_empty());

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_flat_vector_cache_invalidation_on_insert_update_and_delete() {
        let dir = unique_temp_dir("cache_invalidation");
        let _ = std::fs::remove_dir_all(&dir);
        let db = CodeGraphDb::open(&dir.join("graph.db")).unwrap();

        db.upsert_file("src/a.rs", "ha", 50, 1).unwrap();
        db.upsert_file("src/b.rs", "hb", 50, 1).unwrap();

        db.insert_symbol("src/a.rs::fn::alpha::L1", "alpha", "function", "src/a.rs", None, 1, 5, None)
            .unwrap();
        db.store_symbol_vector("src/a.rs::fn::alpha::L1", &[0.6, 0.8, 0.0], "m1")
            .unwrap();
        let chunk_a = db.insert_chunk("src/a.rs", 1, 5, "ca", "alpha chunk").unwrap();
        db.store_chunk_vector(chunk_a, &[0.6, 0.8, 0.0], "m1").unwrap();

        let query = vec![1.0, 0.0, 0.0];
        // Populate and hit cache
        let initial_syms = db.vector_search_symbols(&query, 5, 0.1).unwrap();
        assert_eq!(initial_syms.len(), 1);
        assert_eq!(initial_syms[0].name, "alpha");
        let _ = db.vector_search_chunks(&query, 5, 0.1).unwrap();

        // Insert higher-scoring symbol + chunk -> must invalidate flat cache
        db.insert_symbol("src/b.rs::fn::beta::L1", "beta", "function", "src/b.rs", None, 1, 5, None)
            .unwrap();
        db.store_symbol_vector("src/b.rs::fn::beta::L1", &[0.95, 0.1, 0.0], "m1")
            .unwrap();
        let chunk_b = db.insert_chunk("src/b.rs", 1, 5, "cb", "beta chunk").unwrap();
        db.store_chunk_vector(chunk_b, &[0.95, 0.1, 0.0], "m1").unwrap();

        let after_insert_syms = db.vector_search_symbols(&query, 5, 0.1).unwrap();
        assert_eq!(after_insert_syms.len(), 2);
        assert_eq!(after_insert_syms[0].name, "beta");

        let after_insert_chunks = db.vector_search_chunks(&query, 5, 0.1).unwrap();
        assert_eq!(after_insert_chunks.len(), 2);
        assert_eq!(after_insert_chunks[0].chunk_text, "beta chunk");

        // In-place update on same chunk_id (same rowid/count) must invalidate cache
        db.store_chunk_vector(chunk_a, &[0.99, 0.01, 0.0], "m1").unwrap();
        let after_replace_chunks = db.vector_search_chunks(&query, 5, 0.1).unwrap();
        assert_eq!(after_replace_chunks[0].chunk_text, "alpha chunk");

        // Delete file b -> must invalidate cache and remove beta
        db.delete_file("src/b.rs").unwrap();
        let after_delete_syms = db.vector_search_symbols(&query, 5, 0.1).unwrap();
        assert_eq!(after_delete_syms.len(), 1);
        assert_eq!(after_delete_syms[0].name, "alpha");

        let after_delete_chunks = db.vector_search_chunks(&query, 5, 0.1).unwrap();
        assert_eq!(after_delete_chunks.len(), 1);
        assert_eq!(after_delete_chunks[0].chunk_text, "alpha chunk");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_in_memory_dbs_never_collide_in_vector_cache() {
        let conn1 = Connection::open_in_memory().unwrap();
        let conn2 = Connection::open_in_memory().unwrap();
        let mut db1 = CodeGraphDb { conn: conn1 };
        let mut db2 = CodeGraphDb { conn: conn2 };
        db1.init_schema().unwrap();
        db2.init_schema().unwrap();

        db1.upsert_file("src/one.rs", "h1", 10, 1).unwrap();
        db1.insert_symbol("s1", "only_in_db1", "function", "src/one.rs", None, 1, 2, None)
            .unwrap();
        db1.store_symbol_vector("s1", &[1.0, 0.0], "m1").unwrap();

        db2.upsert_file("src/two.rs", "h2", 10, 1).unwrap();
        db2.insert_symbol("s2", "only_in_db2", "function", "src/two.rs", None, 1, 2, None)
            .unwrap();
        db2.store_symbol_vector("s2", &[1.0, 0.0], "m1").unwrap();

        let res1 = db1.vector_search_symbols(&[1.0, 0.0], 5, 0.5).unwrap();
        let res2 = db2.vector_search_symbols(&[1.0, 0.0], 5, 0.5).unwrap();
        assert_eq!(res1.len(), 1);
        assert_eq!(res1[0].name, "only_in_db1");
        assert_eq!(res2.len(), 1);
        assert_eq!(res2[0].name, "only_in_db2");
    }

    #[test]
    fn test_parallel_and_sequential_vector_scan_parity() {
        let count = 5_000usize;
        let dim = 10usize;
        let mut rowids = Vec::with_capacity(count);
        let mut vectors = Vec::with_capacity(count * dim);
        for i in 0..count {
            rowids.push((i + 1) as i64);
            let primary = ((i * 37) % 5_000) as f32 / 5_000.0;
            vectors.push(primary);
            for d in 1..dim {
                vectors.push(((i + d) % 13) as f32 * 0.01);
            }
        }
        let flat = FlatVectorTable {
            dim,
            row_count: count as i64,
            max_rowid: count as i64,
            sum_rowid: (count * (count + 1) / 2) as i64,
            data_version: 1,
            rowids,
            vectors,
        };
        let query = vec![1.0, 0.2, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let parallel = scan_flat_table_top_k(&flat, &query, 10, 0.1, false);
        let seq_heap = scan_flat_chunk_top_k(&flat, 0, count, &query, 10, 0.1, false);
        let mut sequential: Vec<(i64, f32)> = seq_heap.into_iter().map(|e| (e.id, e.score)).collect();
        sequential.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
        assert_eq!(parallel.len(), 10);
        assert_eq!(parallel, sequential);

        // Identical scores across chunks must also match deterministically (highest rowids win)
        let tied = FlatVectorTable {
            dim: 4,
            row_count: count as i64,
            max_rowid: count as i64,
            sum_rowid: (count * (count + 1) / 2) as i64,
            data_version: 1,
            rowids: (1..=count as i64).collect(),
            vectors: vec![0.5; count * 4],
        };
        let tied_par = scan_flat_table_top_k(&tied, &[1.0, 0.0, 0.0, 0.0], 5, 0.1, false);
        let tied_seq_heap = scan_flat_chunk_top_k(&tied, 0, count, &[1.0, 0.0, 0.0, 0.0], 5, 0.1, false);
        let mut tied_seq: Vec<(i64, f32)> = tied_seq_heap.into_iter().map(|e| (e.id, e.score)).collect();
        tied_seq.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
        assert_eq!(tied_par, tied_seq);
        assert_eq!(
            tied_par.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![5000, 4999, 4998, 4997, 4996]
        );
    }

    #[test]
    fn test_vector_search_isolates_by_model_version_and_detects_unembedded() {
        let dir = unique_temp_dir("model_iso");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = CodeGraphDb::open(&dir.join("code_graph.db")).unwrap();

        db.upsert_file("src/a.rs", "h1", 10, 1).unwrap();
        db.upsert_file("src/b.rs", "h2", 10, 1).unwrap();
        db.insert_symbol("s_a", "sym_model_a", "function", "src/a.rs", None, 1, 5, None)
            .unwrap();
        db.insert_symbol("s_b", "sym_model_b", "function", "src/b.rs", None, 1, 5, None)
            .unwrap();

        // Store two 4-dim vectors with different model_version values; model-b has higher similarity.
        db.store_symbol_vector("s_a", &[0.8, 0.0, 0.0, 0.0], "model-a").unwrap();
        db.store_symbol_vector("s_b", &[1.0, 0.0, 0.0, 0.0], "model-b").unwrap();

        let cid_a = db.insert_chunk("src/a.rs", 1, 5, "ca", "chunk a").unwrap();
        let cid_b = db.insert_chunk("src/b.rs", 1, 5, "cb", "chunk b").unwrap();
        db.store_chunk_vector(cid_a, &[0.75, 0.0, 0.0, 0.0], "model-a").unwrap();
        db.store_chunk_vector(cid_b, &[0.99, 0.0, 0.0, 0.0], "model-b").unwrap();

        let q = vec![1.0f32, 0.0, 0.0, 0.0];
        let syms_a = db.vector_search_symbols_for_model(&q, 5, 0.5, Some("model-a")).unwrap();
        assert_eq!(syms_a.len(), 1);
        assert_eq!(syms_a[0].name, "sym_model_a");

        let chunks_a = db.vector_search_chunks_for_model(&q, 5, 0.5, Some("model-a")).unwrap();
        assert_eq!(chunks_a.len(), 1);
        assert_eq!(chunks_a[0].chunk_text, "chunk a");

        // Unembedded detection spots rows stored under another model version.
        assert!(db.has_unembedded_for_model("model-a"));

        // Upgrading remaining rows to model-a clears unembedded status and surfaces both.
        db.store_symbol_vector("s_b", &[1.0, 0.0, 0.0, 0.0], "model-a").unwrap();
        db.store_chunk_vector(cid_b, &[0.99, 0.0, 0.0, 0.0], "model-a").unwrap();
        assert!(!db.has_unembedded_for_model("model-a"));

        let syms_a_after = db.vector_search_symbols_for_model(&q, 5, 0.5, Some("model-a")).unwrap();
        assert_eq!(syms_a_after.len(), 2);
        assert_eq!(syms_a_after[0].name, "sym_model_b");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
