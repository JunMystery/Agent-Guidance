use anyhow::Result;
use rusqlite::params_from_iter;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;

use super::vectors::{
    bytes_to_f32_vec, push_bounded, scan_top_k_rowids, FlatVectorTable, MinScoredId,
};
use super::CodeGraphDb;

const PHASE2_BIND_CHUNK_SIZE: usize = 500;
const CONTEXT_VECTOR_MIN_SCORE: f32 = 0.05;

impl CodeGraphDb {
    /// Fetches the top-K context vectors (from symbols and chunks) closest to the query vector.
    #[allow(dead_code)]
    pub fn fetch_top_context_vectors(&self, query_vector: &[f32], top_k: usize) -> Result<Vec<Vec<f32>>> {
        self.fetch_top_context_vectors_for_model(query_vector, top_k, None)
    }

    /// Fetches the top-K context vectors matching an optional `model_version` filter.
    pub fn fetch_top_context_vectors_for_model(
        &self,
        query_vector: &[f32],
        top_k: usize,
        model_version: Option<&str>,
    ) -> Result<Vec<Vec<f32>>> {
        if query_vector.is_empty() || top_k == 0 {
            return Ok(Vec::new());
        }

        // Phase 1: Bounded min-heap over (table_tag, rowid) from flat cache or (rowid, vector) scan.
        let mut combined_heap: BinaryHeap<MinScoredId<(u8, i64)>> =
            BinaryHeap::with_capacity(top_k.min(1024));

        let sym_cache: Option<Arc<FlatVectorTable>> = match scan_top_k_rowids(
            &self.conn,
            "symbol_vectors",
            query_vector,
            top_k,
            CONTEXT_VECTOR_MIN_SCORE,
            false,
            model_version,
        ) {
            Ok((winners, cache)) => {
                for (rowid, score) in winners {
                    push_bounded(&mut combined_heap, top_k, score, (0, rowid));
                }
                cache
            }
            Err(_) => None,
        };

        let chunk_cache: Option<Arc<FlatVectorTable>> = match scan_top_k_rowids(
            &self.conn,
            "chunk_vectors",
            query_vector,
            top_k,
            CONTEXT_VECTOR_MIN_SCORE,
            false,
            model_version,
        ) {
            Ok((winners, cache)) => {
                for (rowid, score) in winners {
                    push_bounded(&mut combined_heap, top_k, score, (1, rowid));
                }
                cache
            }
            Err(_) => None,
        };

        if combined_heap.is_empty() {
            return Ok(Vec::new());
        }

        let mut winners: Vec<(u8, i64, f32)> = combined_heap
            .into_iter()
            .map(|e| (e.id.0, e.id.1, e.score))
            .collect();
        winners.sort_by(|a, b| b.2.total_cmp(&a.2));

        // Phase 2: Hydrate ONLY the <= top_k winning vectors (zero SQLite reads on cache hit).
        let mut sym_miss_ids = Vec::new();
        let mut chunk_miss_ids = Vec::new();
        let mut resolved: Vec<Option<Vec<f32>>> = vec![None; winners.len()];

        for (idx, &(tag, rowid, _)) in winners.iter().enumerate() {
            let cached_vec = match tag {
                0 => sym_cache.as_ref().and_then(|c| c.get_vector(rowid)),
                1 => chunk_cache.as_ref().and_then(|c| c.get_vector(rowid)),
                _ => None,
            };
            if let Some(v) = cached_vec {
                resolved[idx] = Some(v);
            } else if tag == 0 {
                sym_miss_ids.push(rowid);
            } else {
                chunk_miss_ids.push(rowid);
            }
        }

        let sym_fetched = self.fetch_vectors_by_rowids("symbol_vectors", &sym_miss_ids)?;
        let chunk_fetched = self.fetch_vectors_by_rowids("chunk_vectors", &chunk_miss_ids)?;

        let mut out = Vec::with_capacity(winners.len());
        for (idx, &(tag, rowid, _)) in winners.iter().enumerate() {
            if let Some(v) = resolved[idx].take() {
                out.push(v);
            } else if tag == 0 {
                if let Some(v) = sym_fetched.get(&rowid) {
                    out.push(v.clone());
                }
            } else if let Some(v) = chunk_fetched.get(&rowid) {
                out.push(v.clone());
            }
        }

        Ok(out)
    }

    fn fetch_vectors_by_rowids(
        &self,
        table_name: &'static str,
        rowids: &[i64],
    ) -> Result<HashMap<i64, Vec<f32>>> {
        let mut map = HashMap::with_capacity(rowids.len());
        if rowids.is_empty() {
            return Ok(map);
        }

        for chunk in rowids.chunks(PHASE2_BIND_CHUNK_SIZE) {
            let placeholders = (1..=chunk.len())
                .map(|i| format!("?{}", i))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT rowid, vector FROM {} WHERE rowid IN ({})",
                table_name, placeholders
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |row| {
                let rowid: i64 = row.get(0)?;
                let blob: Vec<u8> = row.get(1)?;
                Ok((rowid, blob))
            })?;
            for r in rows {
                let (rowid, blob) = r?;
                map.insert(rowid, bytes_to_f32_vec(&blob));
            }
        }

        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "context_vec_test_{}_{}_{}_{:?}",
            label,
            std::process::id(),
            id,
            std::thread::current().id()
        ))
    }

    #[test]
    fn test_fetch_top_context_vectors_empty_db() {
        let dir = unique_temp_dir("empty");
        let _ = std::fs::create_dir_all(&dir);
        let db_file = dir.join("test.db");
        let db = CodeGraphDb::open(&db_file).unwrap();

        let qv = vec![1.0, 0.0, 0.0];
        let res = db.fetch_top_context_vectors(&qv, 5).unwrap();
        assert!(res.is_empty());
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_fetch_top_context_vectors_populated() {
        let dir = unique_temp_dir("pop");
        let _ = std::fs::create_dir_all(&dir);
        let db_file = dir.join("test.db");
        let db = CodeGraphDb::open(&db_file).unwrap();
        db.conn.execute("PRAGMA foreign_keys = OFF", []).unwrap();

        let v1 = vec![1.0, 0.0, 0.0];
        let v2 = vec![0.0, 1.0, 0.0];
        db.store_symbol_vector("sym_1", &v1, "model-1").unwrap();
        db.store_chunk_vector(101, &v2, "model-1").unwrap();

        let qv = vec![0.9, 0.1, 0.0];
        let res = db.fetch_top_context_vectors(&qv, 2).unwrap();
        assert_eq!(res.len(), 2);
        assert_eq!(res[0], v1);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_fetch_top_context_vectors_bounded_top_k_and_cache_invalidation() {
        let dir = unique_temp_dir("bounded_inval");
        let _ = std::fs::create_dir_all(&dir);
        let db = CodeGraphDb::open(&dir.join("test.db")).unwrap();

        db.upsert_file("src/a.rs", "ha", 10, 1).unwrap();
        for i in 0..5 {
            let sid = format!("src/a.rs::fn::s{}::L{}", i, i + 1);
            db.insert_symbol(&sid, &format!("s{}", i), "function", "src/a.rs", None, i + 1, i + 2, None)
                .unwrap();
            let s = 0.2 + (i as f32) * 0.15;
            db.store_symbol_vector(&sid, &[s, 0.0, 0.0], "m1").unwrap();

            let cid = db.insert_chunk("src/a.rs", i + 1, i + 2, &format!("c{}", i), "code").unwrap();
            db.store_chunk_vector(cid, &[s + 0.05, 0.0, 0.0], "m1").unwrap();
        }
        // Below 0.05 threshold must be excluded
        db.insert_symbol("src/a.rs::fn::low::L99", "low", "function", "src/a.rs", None, 99, 100, None)
            .unwrap();
        db.store_symbol_vector("src/a.rs::fn::low::L99", &[0.04, 0.0, 0.0], "m1")
            .unwrap();

        let qv = vec![1.0, 0.0, 0.0];
        let top4 = db.fetch_top_context_vectors(&qv, 4).unwrap();
        assert_eq!(top4.len(), 4);
        assert!((top4[0][0] - 0.85).abs() < 1e-5);
        assert!((top4[1][0] - 0.80).abs() < 1e-5);
        assert!((top4[2][0] - 0.70).abs() < 1e-5);
        assert!((top4[3][0] - 0.65).abs() < 1e-5);

        // Insert a brand-new winner in file b -> cache invalidates automatically
        db.upsert_file("src/b.rs", "hb", 10, 1).unwrap();
        db.insert_symbol("src/b.rs::fn::top::L1", "top", "function", "src/b.rs", None, 1, 2, None)
            .unwrap();
        db.store_symbol_vector("src/b.rs::fn::top::L1", &[0.99, 0.0, 0.0], "m1")
            .unwrap();

        let top4_after_insert = db.fetch_top_context_vectors(&qv, 4).unwrap();
        assert!((top4_after_insert[0][0] - 0.99).abs() < 1e-5);

        // Delete file b -> cache invalidates and reverts
        db.delete_file("src/b.rs").unwrap();
        let top4_after_delete = db.fetch_top_context_vectors(&qv, 4).unwrap();
        assert!((top4_after_delete[0][0] - 0.85).abs() < 1e-5);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
