//! Code Graph Vector Storage, Flat SIMD/SQ8 Cache & Top-K Search Engine.

mod cache;
mod queries;
mod simd;

pub(crate) use cache::{
    invalidate_all_tables_for_conn, invalidate_if_empty,
    push_bounded, scan_top_k_rowids, FlatVectorTable, MinScoredId,
};
pub use simd::{bytes_to_f32_vec, cosine_similarity};
#[cfg(test)]
pub use simd::{dot_similarity, dot_similarity_bytes};

#[cfg(test)]
pub type SymbolWithoutVectorRow = (String, String, String, String, Option<String>);
pub type SymbolWithContextRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);
pub type ChunkWithoutVectorRow = (i64, String, usize, usize, String);

#[derive(Debug, Clone)]
pub struct SymbolSearchResult {
    pub name: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: Option<usize>,
    pub signature: Option<String>,
    pub parent: Option<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub receiver: Option<String>,
    pub score: f32,
}

#[derive(Debug, Clone)]
pub struct ChunkSearchResult {
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub chunk_text: String,
    pub score: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::db::CodeGraphDb;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ag_vec_test_{}_{}_{}", label, std::process::id(), id));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_vector_search_topk_cache_invalidation_and_model_isolation() {
        let dir = unique_temp_dir("vec_lifecycle");
        let db = CodeGraphDb::open(&dir.join("code_graph.db")).unwrap();

        db.upsert_file("src/a.rs", "ha", 50, 1).unwrap();
        db.upsert_file("src/b.rs", "hb", 50, 1).unwrap();
        db.insert_symbol_full("s_a", "alpha", "function", "src/a.rs", None, 1, 5, None, Some("rust"), None, None).unwrap();
        db.store_symbol_vector("s_a", &[0.6, 0.8, 0.0, 0.0], "m1").unwrap();
        let chunk_a = db.insert_chunk("src/a.rs", 1, 5, "ca", "alpha chunk").unwrap();
        db.store_chunk_vector(chunk_a, &[0.6, 0.8, 0.0, 0.0], "m1").unwrap();

        let q = vec![1.0f32, 0.0, 0.0, 0.0];
        let initial = db.vector_search_symbols_for_model(&q, 1, 0.1, Some("m1")).unwrap();
        assert_eq!((initial.len(), initial[0].name.as_str()), (1, "alpha"));
        let _ = db.vector_search_chunks_for_model(&q, 5, 0.1, Some("m1")).unwrap();

        // Insert beta under m1 -> cache invalidates and beta wins
        db.insert_symbol_full("s_b", "beta", "function", "src/b.rs", None, 1, 5, None, Some("rust"), None, None).unwrap();
        db.store_symbol_vector("s_b", &[0.95, 0.1, 0.0, 0.0], "m1").unwrap();
        let chunk_b = db.insert_chunk("src/b.rs", 1, 5, "cb", "beta chunk").unwrap();
        db.store_chunk_vector(chunk_b, &[0.95, 0.1, 0.0, 0.0], "m1").unwrap();
        assert_eq!(db.vector_search_symbols_for_model(&q, 1, 0.1, Some("m1")).unwrap()[0].name, "beta");
        assert_eq!(db.vector_search_chunks_for_model(&q, 5, 0.1, Some("m1")).unwrap()[0].chunk_text, "beta chunk");

        // In-place update on same chunk_id invalidates cache
        db.store_chunk_vector(chunk_a, &[0.99, 0.01, 0.0, 0.0], "m1").unwrap();
        assert_eq!(db.vector_search_chunks_for_model(&q, 5, 0.1, Some("m1")).unwrap()[0].chunk_text, "alpha chunk");

        // Model version isolation & unembedded detection
        assert!(!db.has_unembedded_for_model("m1"));
        assert!(db.has_unembedded_for_model("m2"));
        db.store_symbol_vector("s_a", &[0.8, 0.0, 0.0, 0.0], "m2").unwrap();
        db.store_chunk_vector(chunk_a, &[0.75, 0.0, 0.0, 0.0], "m2").unwrap();
        let m2_syms = db.vector_search_symbols_for_model(&q, 5, 0.5, Some("m2")).unwrap();
        assert_eq!((m2_syms.len(), m2_syms[0].name.as_str()), (1, "alpha"));
        assert!(db.has_unembedded_for_model("m2"));
        db.store_symbol_vector("s_b", &[1.0, 0.0, 0.0, 0.0], "m2").unwrap();
        db.store_chunk_vector(chunk_b, &[0.99, 0.0, 0.0, 0.0], "m2").unwrap();
        assert!(!db.has_unembedded_for_model("m2"));
        let m2_after = db.vector_search_symbols_for_model(&q, 5, 0.5, Some("m2")).unwrap();
        assert_eq!((m2_after.len(), m2_after[0].name.as_str()), (2, "beta"));

        // Delete file b -> invalidates cache and removes beta from both m1 and m2
        db.delete_file("src/b.rs").unwrap();
        let after_del = db.vector_search_symbols_for_model(&q, 5, 0.1, Some("m2")).unwrap();
        assert_eq!((after_del.len(), after_del[0].name.as_str()), (1, "alpha"));

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_in_memory_dbs_never_collide_in_vector_cache() {
        let db1 = CodeGraphDb::open(std::path::Path::new(":memory:")).unwrap();
        let db2 = CodeGraphDb::open(std::path::Path::new(":memory:")).unwrap();
        db1.upsert_file("a.rs", "h1", 1, 0).unwrap();
        db1.insert_symbol_full("id1", "only_in_1", "function", "a.rs", None, 1, 1, None, None, None, None).unwrap();
        db1.store_symbol_vector("id1", &[1.0, 0.0], "m1").unwrap();
        let res2 = db2.vector_search_symbols_for_model(&[1.0, 0.0], 5, 0.1, Some("m1")).unwrap();
        assert!(res2.is_empty());
    }

    #[test]
    fn test_dot_similarity_bytes_matches_dot_similarity() {
        let a: Vec<f32> = (0..387).map(|i| (i as f32 * 0.013).sin()).collect();
        let b: Vec<f32> = (0..387).map(|i| (i as f32 * 0.021).cos()).collect();
        let bytes: Vec<u8> = b.iter().flat_map(|f| f.to_le_bytes()).collect();
        assert!((dot_similarity(&a, &b) - dot_similarity_bytes(&a, &bytes)).abs() < 1e-4);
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
            sq8_data: Vec::new(),
            sq8_scales: Vec::new(),
        };
        let query = vec![1.0, 0.2, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let parallel = cache::scan_flat_table_top_k(&flat, &query, 10, 0.1, false);
        let seq_heap = cache::scan_flat_chunk_top_k(&flat, 0, count, &query, 10, 0.1, false);
        let mut sequential: Vec<(i64, f32)> = seq_heap.into_iter().map(|e| (e.id, e.score)).collect();
        sequential.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
        assert_eq!(parallel.len(), 10);
        assert_eq!(parallel, sequential);

        let tied = FlatVectorTable {
            dim: 4,
            row_count: count as i64,
            max_rowid: count as i64,
            sum_rowid: (count * (count + 1) / 2) as i64,
            data_version: 1,
            rowids: (1..=count as i64).collect(),
            vectors: vec![0.5; count * 4],
            sq8_data: Vec::new(),
            sq8_scales: Vec::new(),
        };
        let tied_par = cache::scan_flat_table_top_k(&tied, &[1.0, 0.0, 0.0, 0.0], 5, 0.1, false);
        assert_eq!(
            tied_par.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![5000, 4999, 4998, 4997, 4996]
        );
    }

    fn flat_with_sq8(rowids: Vec<i64>, vectors: Vec<f32>, dim: usize) -> FlatVectorTable {
        let mut sq8_data = Vec::with_capacity(vectors.len());
        let sq8_scales: Vec<f32> = vectors
            .chunks(dim)
            .map(|row| simd::quantize_row_sq8_into(row, &mut sq8_data))
            .collect();
        let n = rowids.len() as i64;
        FlatVectorTable {
            dim,
            row_count: n,
            max_rowid: n,
            sum_rowid: 0,
            data_version: 1,
            rowids,
            vectors,
            sq8_data,
            sq8_scales,
        }
    }

    #[test]
    fn test_sq8_shortlist_scan_matches_exact_f32_scan() {
        let count = 5_000usize;
        let dim = 8usize;
        let rowids: Vec<i64> = (1..=count as i64).collect();
        let query = vec![0.9f32, 0.1, -0.2, 0.3, 0.0, 0.5, -0.1, 0.2];
        // Background noise plus 10 planted, well-separated winners spread across parallel chunks.
        let vectors: Vec<f32> = (0..count)
            .flat_map(|i| {
                let q = query.clone();
                (0..dim).map(move |d| {
                    if i % 500 == 7 {
                        q[d] * (1.0 + i as f32 / count as f32)
                    } else {
                        ((((i * 31 + d * 7) % 997) as f32 / 997.0) - 0.5) * 0.2
                    }
                })
            })
            .collect();
        let sq8 = flat_with_sq8(rowids, vectors, dim);
        let mut exact = sq8.clone();
        exact.sq8_data.clear();
        exact.sq8_scales.clear();

        let with_sq8 = cache::scan_flat_table_top_k(&sq8, &query, 10, 0.0, false);
        let without = cache::scan_flat_table_top_k(&exact, &query, 10, 0.0, false);
        assert_eq!(with_sq8.len(), 10);
        assert_eq!(with_sq8, without, "SQ8 shortlist + exact re-score must keep exact scores/order");

        // min_score is applied on exact scores after the SQ8 shortlist.
        let top_score = without[0].1;
        let strict = cache::scan_flat_table_top_k(&sq8, &query, 10, top_score, false);
        assert!(strict.is_empty());
        let inclusive = cache::scan_flat_table_top_k(&sq8, &query, 10, top_score, true);
        assert_eq!(inclusive.first().map(|r| r.0), Some(without[0].0));
    }

    #[test]
    fn test_sq8_scan_skips_dim_mismatch_and_non_finite_rows() {
        let dim = 4usize;
        let vectors = vec![
            1.0, 0.0, 0.0, 0.0, //
            f32::NAN, 0.9, 0.0, 0.0, //
            0.5, f32::INFINITY, 0.0, 0.0, //
            0.8, 0.1, 0.0, 0.0,
        ];
        let flat = flat_with_sq8(vec![1, 2, 3, 4], vectors, dim);
        assert!(cache::scan_flat_table_top_k(&flat, &[1.0, 0.0, 0.0], 3, 0.0, false).is_empty());
        let res = cache::scan_flat_table_top_k(&flat, &[1.0, 0.0, 0.0, 0.0], 3, 0.0, false);
        assert!(res.iter().all(|(_, s)| s.is_finite()));
        assert_eq!(res.iter().map(|r| r.0).collect::<Vec<_>>(), vec![1, 4]);
    }
}
