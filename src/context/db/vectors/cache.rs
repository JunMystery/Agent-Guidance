//! Bounded flat vector cache & parallel Top-K scan engine.

use anyhow::Result;
use rayon::prelude::*;
use rusqlite::{params, Connection};
use std::collections::{BinaryHeap, HashMap};
use std::sync::{Arc, OnceLock, RwLock};

use super::simd::{dot_similarity, dot_similarity_bytes, quantize_row_sq8_into, sq8_dot_f32};

const MAX_CACHED_TABLES: usize = 32;
const PARALLEL_VECTOR_SCAN_THRESHOLD: usize = 4_096;
const PARALLEL_SCAN_CHUNK: usize = 1_024;
const SQ8_SHORTLIST_MULTIPLIER: usize = 3;

#[derive(Clone, Debug)]
pub(crate) struct FlatVectorTable {
    pub(crate) dim: usize,
    pub(crate) row_count: i64,
    pub(crate) max_rowid: i64,
    pub(crate) sum_rowid: i64,
    pub(crate) data_version: i64,
    pub(crate) rowids: Vec<i64>,
    pub(crate) vectors: Vec<f32>,
    /// Contiguous flat SQ8 buffer (`rowids.len() * dim` bytes) + per-row scale (`rowids.len()` floats).
    /// Replaces per-row heap `Vec<i8>` allocations with 2 contiguous allocations.
    pub(crate) sq8_data: Vec<i8>,
    pub(crate) sq8_scales: Vec<f32>,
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

/// Memoized `std::fs::canonicalize` for DB paths: avoids one filesystem syscall per vector
/// search / `store_*_vector` call (hot path during batch embedding).
fn canonical_db_path(file: String) -> String {
    static CANON: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    let map = CANON.get_or_init(|| RwLock::new(HashMap::new()));
    if let Some(hit) = map.read().unwrap_or_else(|e| e.into_inner()).get(&file) {
        return hit.clone();
    }
    let Ok(canonical) = std::fs::canonicalize(&file).map(|p| p.to_string_lossy().into_owned()) else {
        // Not cached on failure (file may not exist yet); fall back to the raw path.
        return file;
    };
    let mut guard = map.write().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_CACHED_TABLES * 4 {
        guard.clear();
    }
    guard.insert(file, canonical.clone());
    canonical
}

fn get_db_cache_key(conn: &Connection) -> Option<String> {
    let mut stmt = conn.prepare_cached("PRAGMA database_list").ok()?;
    let mut rows = stmt.query([]).ok()?;
    while let Ok(Some(row)) = rows.next() {
        let name: String = row.get(1).ok()?;
        if name == "main" {
            let file: String = row.get(2).ok()?;
            if file.is_empty() || file == ":memory:" {
                return None;
            }
            return Some(canonical_db_path(file));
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
            sq8_data: Vec::new(),
            sq8_scales: Vec::new(),
        });
        insert_into_cache(cache_key, Arc::clone(&empty));
        return Ok(Some(empty));
    }

    let (sql, param_val) = match model_version {
        Some(mv) => (
            format!("SELECT rowid, vector FROM {} WHERE model_version = ?1 ORDER BY rowid ASC", table_name),
            Some(mv),
        ),
        None => (format!("SELECT rowid, vector FROM {} ORDER BY rowid ASC", table_name), None),
    };
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = if let Some(mv) = param_val {
        stmt.query(params![mv])?
    } else {
        stmt.query([])?
    };

    let mut dim: Option<usize> = None;
    let est = stats.row_count.max(0) as usize;
    let mut rowids = Vec::with_capacity(est);
    let mut vectors = Vec::new();
    let mut sq8_data = Vec::new();
    let mut sq8_scales = Vec::new();
    let build_sq8 = est >= PARALLEL_VECTOR_SCAN_THRESHOLD;

    while let Some(row) = rows.next()? {
        let rowid: i64 = row.get(0)?;
        let blob = row.get_ref(1)?.as_blob()?;
        if blob.is_empty() || !blob.len().is_multiple_of(4) {
            continue;
        }
        let vec_len = blob.len() / 4;
        match dim {
            None => {
                dim = Some(vec_len);
                vectors.reserve(est * vec_len);
                if build_sq8 {
                    sq8_data.reserve(est * vec_len);
                    sq8_scales.reserve(est);
                }
            }
            Some(expected) if expected != vec_len => return Ok(None),
            _ => {}
        }
        let start = vectors.len();
        let (chunks, _) = blob.as_chunks::<4>();
        vectors.extend(chunks.iter().map(|&c| f32::from_le_bytes(c)));
        if build_sq8 {
            let scale = quantize_row_sq8_into(&vectors[start..], &mut sq8_data);
            sq8_scales.push(scale);
        }
        rowids.push(rowid);
    }

    let built = Arc::new(FlatVectorTable {
        dim: dim.unwrap_or(0),
        row_count: stats.row_count,
        max_rowid: stats.max_rowid,
        sum_rowid: stats.sum_rowid,
        data_version: stats.data_version,
        rowids,
        vectors,
        sq8_data,
        sq8_scales,
    });
    insert_into_cache(cache_key, Arc::clone(&built));
    Ok(Some(built))
}

pub(crate) fn scan_flat_chunk_top_k(
    flat: &FlatVectorTable,
    start: usize,
    end: usize,
    query_vector: &[f32],
    top_k: usize,
    min_score: f32,
    inclusive_min: bool,
) -> BinaryHeap<MinScoredId<i64>> {
    let use_sq8 = flat.sq8_scales.len() == flat.rowids.len()
        && flat.sq8_data.len() == flat.rowids.len() * flat.dim
        && !flat.sq8_scales.is_empty();
    let shortlist_k = if use_sq8 { top_k.saturating_mul(SQ8_SHORTLIST_MULTIPLIER).max(top_k) } else { top_k };
    let mut heap: BinaryHeap<MinScoredId<i64>> = BinaryHeap::with_capacity(shortlist_k.min(1024));
    for idx in start..end {
        let rowid = flat.rowids[idx];
        let offset = idx * flat.dim;
        let vec_slice = &flat.vectors[offset..offset + flat.dim];
        let score = if use_sq8 {
            sq8_dot_f32(
                query_vector,
                &flat.sq8_data[offset..offset + flat.dim],
                flat.sq8_scales[idx],
            )
        } else {
            dot_similarity(query_vector, vec_slice)
        };
        let passes = if use_sq8 {
            true
        } else if inclusive_min {
            score >= min_score
        } else {
            score > min_score
        };
        if passes {
            let id = if use_sq8 { idx as i64 } else { rowid };
            push_bounded(&mut heap, shortlist_k, score, id);
        }
    }
    if !use_sq8 {
        return heap;
    }
    // Exact f32 re-score of SQ8 shortlist to preserve full recall & score fidelity.
    let mut exact: BinaryHeap<MinScoredId<i64>> = BinaryHeap::with_capacity(top_k.min(1024));
    for item in heap {
        let idx = item.id as usize;
        let offset = idx * flat.dim;
        let score = dot_similarity(query_vector, &flat.vectors[offset..offset + flat.dim]);
        let passes = if inclusive_min { score >= min_score } else { score > min_score };
        if passes {
            push_bounded(&mut exact, top_k, score, flat.rowids[idx]);
        }
    }
    exact
}

pub(crate) fn scan_flat_table_top_k(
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
        if inclusive_min { score >= min_score } else { score > min_score }
    };

    let (sql, param_val) = match model_version {
        Some(mv) => (
            format!("SELECT rowid, vector FROM {} WHERE model_version = ?1", table_name),
            Some(mv),
        ),
        None => (format!("SELECT rowid, vector FROM {}", table_name), None),
    };
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = if let Some(mv) = param_val {
        stmt.query(params![mv])?
    } else {
        stmt.query([])?
    };
    while let Some(row) = rows.next()? {
        let rowid: i64 = row.get(0)?;
        let blob = row.get_ref(1)?.as_blob()?;
        let score = dot_similarity_bytes(query_vector, blob);
        if passes(score) {
            push_bounded(&mut heap, top_k, score, rowid);
        }
    }

    let mut winners: Vec<(i64, f32)> = heap.into_iter().map(|e| (e.id, e.score)).collect();
    winners.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    Ok((winners, None))
}
