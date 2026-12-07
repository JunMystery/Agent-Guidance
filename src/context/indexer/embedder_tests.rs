//! Unit tests for batched embedder and content-addressable cache.

#[cfg(test)]
mod tests {
    use crate::context::db::CodeGraphDb;
    use crate::context::indexer::compute_hash;
    use crate::context::indexer::embedder::embed_symbols_batched;

    #[test]
    fn test_cached_embedding_storage_and_retrieval() {
        let temp_dir = std::env::temp_dir().join("test_embedder_cache");
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();
        let dummy_vec = vec![0.1f32, 0.2, 0.3, 0.4];
        let p_hash = "dummy_hash_12345";

        db.store_cached_embedding(p_hash, &dummy_vec, "test-model").unwrap();

        let loaded = db.get_cached_embedding(p_hash).unwrap();
        assert!(loaded.is_some());
        let v = loaded.unwrap();
        assert_eq!(v.len(), 4);
        assert!((v[0] - 0.1).abs() < 1e-5);
        assert!((v[3] - 0.4).abs() < 1e-5);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_embed_symbols_cache_hit_bypasses_model() {
        let temp_dir = std::env::temp_dir().join("test_embedder_hit");
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();
        let dummy_vec = vec![0.5f32, 0.6, 0.7, 0.8];

        let passage = "function in src/lib.rs — pub fn execute()";
        let p_hash = compute_hash(passage);
        db.store_cached_embedding(&p_hash, &dummy_vec, "snowflake-arctic-embed-s").unwrap();

        db.upsert_file("src/lib.rs", "dummy_file_hash", 100, 1000).unwrap();
        db.insert_symbol(
            "src/lib.rs::function::execute::L10",
            "execute",
            "function",
            "src/lib.rs",
            None,
            10,
            20,
            Some("pub fn execute()"),
        ).unwrap();

        // Even with no cached neural model in memory, cache hit resolves the vector!
        let count = embed_symbols_batched(&db, 10, 32).unwrap();
        assert_eq!(count, 1);

        // Verify that symbol_vectors now contains the precomputed vector
        let unindexed = db.get_symbols_without_vectors(10).unwrap();
        assert!(unindexed.is_empty());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_model_version_isolation_in_embedding_cache() {
        use crate::context::indexer::embedder::DEFAULT_EMBEDDING_MODEL_VERSION;

        let temp_dir = std::env::temp_dir().join(format!(
            "test_embedder_model_iso_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();
        let passage = "function in src/lib.rs — pub fn execute()";
        let p_hash = compute_hash(passage);
        let old_vec = vec![0.1f32, 0.2, 0.3, 0.4];

        db.store_cached_embedding(&p_hash, &old_vec, "legacy-model-v0")
            .unwrap();

        // Version-aware lookup rejects mismatched model_version
        assert!(db
            .get_cached_embedding_for_model(&p_hash, DEFAULT_EMBEDDING_MODEL_VERSION)
            .unwrap()
            .is_none());
        assert!(db
            .get_cached_embedding_for_model(&p_hash, "legacy-model-v0")
            .unwrap()
            .is_some());

        // Legacy unversioned getter still works for backwards compatibility
        assert!(db.get_cached_embedding(&p_hash).unwrap().is_some());

        // embed_symbols_batched must NOT reuse legacy-model-v0 entry
        db.upsert_file("src/lib.rs", "h1", 100, 1000).unwrap();
        db.insert_symbol(
            "src/lib.rs::function::execute::L10",
            "execute",
            "function",
            "src/lib.rs",
            None,
            10,
            20,
            Some("pub fn execute()"),
        )
        .unwrap();

        let count = embed_symbols_batched(&db, 10, 32).unwrap();
        assert_eq!(count, 0);

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_embed_chunks_batched_uses_1500_char_cap() {
        use crate::context::indexer::embedder::{
            embed_chunks_batched, format_chunk_passage, CHUNK_PASSAGE_MAX_CHARS,
            DEFAULT_EMBEDDING_MODEL_VERSION,
        };

        assert_eq!(CHUNK_PASSAGE_MAX_CHARS, 1500);

        let temp_dir = std::env::temp_dir().join(format!(
            "test_embedder_chunk_1500_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();
        db.upsert_file("src/long.rs", "h_long", 2000, 1000).unwrap();

        let long_text = format!("{}{}{}", "a".repeat(1400), "b".repeat(200), "c".repeat(200));
        assert_eq!(long_text.chars().count(), 1800);

        let expected_passage = format_chunk_passage("src/long.rs", 1, 50, &long_text);
        let expected_prefix = "code in src/long.rs lines 1-50: ";
        assert_eq!(
            expected_passage.chars().count(),
            expected_prefix.chars().count() + 1500
        );
        assert!(expected_passage.ends_with(&"b".repeat(100)));

        let p_hash = compute_hash(&expected_passage);
        let dummy_vec = vec![0.25f32, 0.75, 0.0, 0.0];
        db.store_cached_embedding(&p_hash, &dummy_vec, DEFAULT_EMBEDDING_MODEL_VERSION)
            .unwrap();

        db.insert_chunk("src/long.rs", 1, 50, "chunk_hash", &long_text)
            .unwrap();

        let embedded = embed_chunks_batched(&db, 10, 32).unwrap();
        assert_eq!(embedded, 1);
        assert!(db.get_chunks_without_vectors(10).unwrap().is_empty());

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_embed_symbols_enriched_passage_with_parent_and_receiver() {
        use crate::context::indexer::embedder::{
            format_symbol_passage, DEFAULT_EMBEDDING_MODEL_VERSION,
        };

        assert_eq!(
            format_symbol_passage("function", "src/lib.rs", "execute", Some("pub fn execute()"), None, None),
            "function in src/lib.rs — pub fn execute()"
        );
        assert_eq!(
            format_symbol_passage("function", "src/lib.rs", "execute", Some("pub fn execute()"), Some(""), Some("  ")),
            "function in src/lib.rs — pub fn execute()"
        );

        let enriched = format_symbol_passage(
            "method",
            "src/engine.rs",
            "run",
            Some("pub fn run(&self)"),
            Some("Engine"),
            Some("&self"),
        );
        assert!(enriched.contains("Engine"));
        assert!(enriched.contains("&self"));
        assert!(enriched.contains("pub fn run(&self)"));

        let temp_dir = std::env::temp_dir().join(format!(
            "test_embedder_enriched_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();
        let p_hash = compute_hash(&enriched);
        db.store_cached_embedding(&p_hash, &[1.0, 0.0, 0.0], DEFAULT_EMBEDDING_MODEL_VERSION)
            .unwrap();

        db.upsert_file("src/engine.rs", "he", 100, 1000).unwrap();
        db.insert_symbol_full(
            "src/engine.rs::method::run::L5",
            "run",
            "method",
            "src/engine.rs",
            Some("Engine"),
            5,
            15,
            Some("pub fn run(&self)"),
            Some("rust"),
            None,
            Some("&self"),
        )
        .unwrap();

        let count = embed_symbols_batched(&db, 10, 32).unwrap();
        assert_eq!(count, 1);
        assert!(db.get_symbols_without_vectors(10).unwrap().is_empty());

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_embed_batches_with_explicit_non_default_model_version() {
        use crate::context::indexer::embedder::{
            active_embedding_model_version, embed_chunks_batched_with_model,
            embed_symbols_batched_with_model, format_chunk_passage, format_symbol_passage,
            DEFAULT_EMBEDDING_MODEL_VERSION,
        };

        let temp_dir = std::env::temp_dir().join(format!(
            "test_embedder_explicit_model_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();
        let custom_model = "custom-onnx-v2";
        assert!(!active_embedding_model_version().is_empty());

        db.upsert_file("src/custom.rs", "hc", 100, 1000).unwrap();
        db.insert_symbol(
            "src/custom.rs::fn::run::L1",
            "run",
            "function",
            "src/custom.rs",
            None,
            1,
            5,
            Some("fn run()"),
        )
        .unwrap();
        let cid = db
            .insert_chunk("src/custom.rs", 1, 5, "ch_c", "fn run() {}")
            .unwrap();

        let sym_passage = format_symbol_passage("function", "src/custom.rs", "run", Some("fn run()"), None, None);
        let chunk_passage = format_chunk_passage("src/custom.rs", 1, 5, "fn run() {}");
        db.store_cached_embedding(&compute_hash(&sym_passage), &[1.0, 0.0], custom_model)
            .unwrap();
        db.store_cached_embedding(&compute_hash(&chunk_passage), &[0.0, 1.0], custom_model)
            .unwrap();

        // Default model version should NOT match custom_model cache entries
        assert_eq!(embed_symbols_batched(&db, 10, 32).unwrap(), 0);
        // Explicit non-default model version resolves both symbol and chunk from cache
        assert_ne!(custom_model, DEFAULT_EMBEDDING_MODEL_VERSION);
        assert_eq!(embed_symbols_batched_with_model(&db, 10, 32, custom_model).unwrap(), 1);
        assert_eq!(embed_chunks_batched_with_model(&db, 10, 32, custom_model).unwrap(), 1);
        assert!(db.get_symbols_without_vectors(10).unwrap().is_empty());
        assert!(db.get_chunks_without_vectors(10).unwrap().is_empty());

        let stored_sym_ver: String = db
            .conn
            .query_row(
                "SELECT model_version FROM symbol_vectors WHERE symbol_id = 'src/custom.rs::fn::run::L1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let stored_chunk_ver: String = db
            .conn
            .query_row(
                "SELECT model_version FROM chunk_vectors WHERE chunk_id = ?1",
                rusqlite::params![cid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored_sym_ver, custom_model);
        assert_eq!(stored_chunk_ver, custom_model);

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_get_vectors_for_model_reselects_mismatched_model_version() {
        let temp_dir = std::env::temp_dir().join(format!(
            "test_embedder_reembed_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();
        db.upsert_file("src/a.rs", "h1", 50, 1000).unwrap();
        db.insert_symbol("src/a.rs::fn::alpha::L1", "alpha", "function", "src/a.rs", None, 1, 5, Some("fn alpha()")).unwrap();
        let cid = db.insert_chunk("src/a.rs", 1, 5, "ch1", "fn alpha() {}").unwrap();

        db.store_symbol_vector("src/a.rs::fn::alpha::L1", &[1.0, 0.0], "multilingual-e5-small").unwrap();
        db.store_chunk_vector(cid, &[0.0, 1.0], "multilingual-e5-small").unwrap();

        assert!(db.get_symbols_without_vectors_for_model(10, "multilingual-e5-small").unwrap().is_empty());
        assert!(db.get_chunks_without_vectors_for_model(10, "multilingual-e5-small").unwrap().is_empty());

        assert_eq!(db.get_symbols_without_vectors_for_model(10, "jina-code-int8").unwrap().len(), 1);
        assert_eq!(db.get_chunks_without_vectors_for_model(10, "jina-code-int8").unwrap().len(), 1);

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
