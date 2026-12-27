//! Unit tests for batched embedder and content-addressable cache.

#[cfg(test)]
mod tests {
    use crate::context::db::CodeGraphDb;
    use crate::context::indexer::compute_hash;
    use crate::context::indexer::embedder::{
        active_embedding_model_version, embed_chunks_batched, embed_chunks_batched_with_model,
        embed_symbols_batched, embed_symbols_batched_with_model, format_chunk_passage,
        format_symbol_passage, format_symbol_passage_enriched, split_identifier_words,
        CHUNK_PASSAGE_MAX_CHARS, DEFAULT_EMBEDDING_MODEL_VERSION,
    };

    #[test]
    fn test_passage_formatting_and_1500_char_cap() {
        assert_eq!(CHUNK_PASSAGE_MAX_CHARS, 1500);
        assert_eq!(
            format_symbol_passage("function", "src/lib.rs", "execute", Some("pub fn execute()"), None, None),
            "function in src/lib.rs — pub fn execute()"
        );
        assert_eq!(
            format_symbol_passage("function", "src/lib.rs", "execute", Some("pub fn execute()"), Some(""), Some("  ")),
            "function in src/lib.rs — pub fn execute()"
        );
        let enriched = format_symbol_passage("method", "src/engine.rs", "run", Some("pub fn run(&self)"), Some("Engine"), Some("&self"));
        assert!(enriched.contains("Engine") && enriched.contains("&self") && enriched.contains("pub fn run(&self)"));

        let long_text = format!("{}{}{}", "a".repeat(1400), "b".repeat(200), "c".repeat(200));
        let expected_passage = format_chunk_passage("src/long.rs", 1, 50, &long_text);
        let expected_prefix = "code in src/long.rs lines 1-50: ";
        assert_eq!(expected_passage.chars().count(), expected_prefix.chars().count() + 1500);
        assert!(expected_passage.ends_with(&"b".repeat(100)));
        assert_eq!(split_identifier_words("HTTPServer"), "http server");
        assert_eq!(split_identifier_words("parseJSONData"), "parse json data");
        assert_eq!(split_identifier_words("validate_plan_item"), "validate plan item");
        assert_eq!(split_identifier_words("v2Base"), "v2 base");
        assert_eq!(split_identifier_words("oauth2Token"), "oauth2 token");
        assert_eq!(split_identifier_words("http2"), "http2");
        let rich = format_symbol_passage_enriched(
            "function",
            "src/http.rs",
            "parseJSONData",
            Some("pub fn parseJSONData(buf: &[u8])"),
            None,
            None,
            Some("Parses UTF-8 JSON payloads."),
            &["decode".to_string(), "validate".to_string()],
        );
        assert!(rich.contains("terms: parse json data"));
        assert!(rich.contains("doc: Parses UTF-8 JSON payloads."));
        assert!(rich.contains("calls: decode, validate"));
    }

    #[test]
    fn test_embedder_cache_isolation_enriched_chunk_cap_and_explicit_model() {
        let temp_dir = std::env::temp_dir().join(format!("test_embedder_all_{}_{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();

        // Storage & retrieval
        db.store_cached_embedding("dummy_hash_12345", &[0.1, 0.2, 0.3, 0.4], "test-model").unwrap();
        let loaded = db.get_cached_embedding("dummy_hash_12345").unwrap().unwrap();
        assert!(loaded.len() == 4 && (loaded[0] - 0.1).abs() < 1e-5 && (loaded[3] - 0.4).abs() < 1e-5);

        // Model version isolation rejects legacy entry; default version hits
        let sym_passage = "function in src/lib.rs — pub fn execute()";
        let sym_hash = compute_hash(sym_passage);
        db.store_cached_embedding(&sym_hash, &[0.1, 0.2, 0.3, 0.4], "legacy-model-v0").unwrap();
        assert!(db.get_cached_embedding_for_model(&sym_hash, DEFAULT_EMBEDDING_MODEL_VERSION).unwrap().is_none());
        assert!(db.get_cached_embedding_for_model(&sym_hash, "legacy-model-v0").unwrap().is_some());
        assert!(db.get_cached_embedding(&sym_hash).unwrap().is_some());

        db.upsert_file("src/lib.rs", "h1", 100, 1000).unwrap();
        db.insert_symbol("src/lib.rs::function::execute::L10", "execute", "function", "src/lib.rs", None, 10, 20, Some("pub fn execute()")).unwrap();
        assert_eq!(embed_symbols_batched(&db, 10, 32).unwrap(), 0, "must not reuse legacy-model-v0");

        db.store_cached_embedding(&sym_hash, &[0.5, 0.6, 0.7, 0.8], DEFAULT_EMBEDDING_MODEL_VERSION).unwrap();
        assert_eq!(embed_symbols_batched(&db, 10, 32).unwrap(), 1);
        assert!(db.get_symbols_without_vectors(10).unwrap().is_empty());

        // Enriched passage with parent + receiver
        let enriched = format_symbol_passage("method", "src/engine.rs", "run", Some("pub fn run(&self)"), Some("Engine"), Some("&self"));
        db.store_cached_embedding(&compute_hash(&enriched), &[1.0, 0.0, 0.0], DEFAULT_EMBEDDING_MODEL_VERSION).unwrap();
        db.upsert_file("src/engine.rs", "he", 100, 1000).unwrap();
        db.insert_symbol_full("src/engine.rs::method::run::L5", "run", "method", "src/engine.rs", Some("Engine"), 5, 15, Some("pub fn run(&self)"), Some("rust"), None, Some("&self")).unwrap();
        assert_eq!(embed_symbols_batched(&db, 10, 32).unwrap(), 1);

        // Chunk 1500-char cap cache hit
        let long_text = format!("{}{}{}", "a".repeat(1400), "b".repeat(200), "c".repeat(200));
        let chunk_passage = format_chunk_passage("src/long.rs", 1, 50, &long_text);
        db.store_cached_embedding(&compute_hash(&chunk_passage), &[0.25, 0.75, 0.0, 0.0], DEFAULT_EMBEDDING_MODEL_VERSION).unwrap();
        db.upsert_file("src/long.rs", "h_long", 2000, 1000).unwrap();
        db.insert_chunk("src/long.rs", 1, 50, "chunk_hash", &long_text).unwrap();
        assert_eq!(embed_chunks_batched(&db, 10, 32).unwrap(), 1);
        assert!(db.get_chunks_without_vectors(10).unwrap().is_empty());

        // Explicit non-default model version + reselect on model mismatch
        let custom_model = "custom-onnx-v2";
        assert!(!active_embedding_model_version().is_empty() && custom_model != DEFAULT_EMBEDDING_MODEL_VERSION);
        db.upsert_file("src/custom.rs", "hc", 100, 1000).unwrap();
        db.insert_symbol("src/custom.rs::fn::run::L1", "run", "function", "src/custom.rs", None, 1, 5, Some("fn run()")).unwrap();
        let cid = db.insert_chunk("src/custom.rs", 1, 5, "ch_c", "fn run() {}").unwrap();
        db.store_cached_embedding(&compute_hash(&format_symbol_passage("function", "src/custom.rs", "run", Some("fn run()"), None, None)), &[1.0, 0.0], custom_model).unwrap();
        db.store_cached_embedding(&compute_hash(&format_chunk_passage("src/custom.rs", 1, 5, "fn run() {}")), &[0.0, 1.0], custom_model).unwrap();
        assert_eq!(embed_symbols_batched(&db, 10, 32).unwrap(), 0);
        assert_eq!(embed_symbols_batched_with_model(&db, 10, 32, custom_model).unwrap(), 1);
        assert_eq!(embed_chunks_batched_with_model(&db, 10, 32, custom_model).unwrap(), 1);
        let stored_sym_ver: String = db.conn.query_row("SELECT model_version FROM symbol_vectors WHERE symbol_id = 'src/custom.rs::fn::run::L1'", [], |r| r.get(0)).unwrap();
        let stored_chunk_ver: String = db.conn.query_row("SELECT model_version FROM chunk_vectors WHERE chunk_id = ?1", rusqlite::params![cid], |r| r.get(0)).unwrap();
        assert_eq!((stored_sym_ver.as_str(), stored_chunk_ver.as_str()), (custom_model, custom_model));
        assert_eq!(db.get_symbols_without_vectors_for_model(10, "jina-code-int8").unwrap().len(), 3);
        assert_eq!(db.get_chunks_without_vectors_for_model(10, "jina-code-int8").unwrap().len(), 2);
        assert_eq!(db.purge_stale_model_vectors(custom_model).unwrap(), 3);
        assert_eq!(db.purge_stale_model_vectors(custom_model).unwrap(), 0);

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_priority_file_embedding_and_recency_ordering() {
        let temp_dir = std::env::temp_dir().join(format!(
            "test_priority_embed_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();

        let model = "priority-test-model";
        db.upsert_file("src/old.rs", "h_old", 10, 100).unwrap();
        db.insert_symbol("src/old.rs::fn::old_fn::L1", "old_fn", "function", "src/old.rs", None, 1, 5, Some("fn old_fn()")).unwrap();
        db.insert_chunk("src/old.rs", 1, 5, "ch_old", "fn old_fn() {}").unwrap();

        std::thread::sleep(std::time::Duration::from_millis(5));
        db.upsert_file("src/new.rs", "h_new", 10, 200).unwrap();
        db.insert_symbol("src/new.rs::fn::new_fn::L1", "new_fn", "function", "src/new.rs", None, 1, 5, Some("fn new_fn()")).unwrap();
        db.insert_chunk("src/new.rs", 1, 5, "ch_new", "fn new_fn() {}").unwrap();

        // Recency ordering returns newest file first.
        let ordered_syms = db.get_symbols_without_vectors_for_model(10, model).unwrap();
        assert_eq!(ordered_syms[0].3, "src/new.rs");
        let ordered_chunks = db.get_chunks_without_vectors_for_model(10, model).unwrap();
        assert_eq!(ordered_chunks[0].1, "src/new.rs");

        // Cache vectors for both files, then embed only the priority file.
        for (file, name) in [("src/old.rs", "old_fn"), ("src/new.rs", "new_fn")] {
            let sig = format!("fn {}()", name);
            db.store_cached_embedding(
                &compute_hash(&format_symbol_passage("function", file, name, Some(&sig), None, None)),
                &[1.0, 0.0],
                model,
            )
            .unwrap();
            let text = format!("fn {}() {{}}", name);
            db.store_cached_embedding(
                &compute_hash(&format_chunk_passage(file, 1, 5, &text)),
                &[0.0, 1.0],
                model,
            )
            .unwrap();
        }

        let embedded = crate::context::indexer::embedder::embed_priority_files_with_model(
            &db,
            &["src/new.rs".to_string()],
            32,
            model,
        )
        .unwrap();
        assert_eq!(embedded, 2);

        let remaining_syms = db.get_symbols_without_vectors_for_model(10, model).unwrap();
        assert_eq!(remaining_syms.len(), 1);
        assert_eq!(remaining_syms[0].3, "src/old.rs");
        let remaining_chunks = db.get_chunks_without_vectors_for_model(10, model).unwrap();
        assert_eq!(remaining_chunks.len(), 1);
        assert_eq!(remaining_chunks[0].1, "src/old.rs");

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_invalidate_on_drop_clears_cache_even_on_early_return() {
        let temp_dir = std::env::temp_dir().join(format!(
            "test_inv_drop_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let db = CodeGraphDb::open(&temp_dir.join("code_graph.db")).unwrap();

        let model = "drop-guard-model";
        db.upsert_file("src/a.rs", "ha", 10, 100).unwrap();
        db.insert_symbol("src/a.rs::fn::f1::L1", "f1", "function", "src/a.rs", None, 1, 5, Some("fn f1()")).unwrap();
        db.store_symbol_vector("src/a.rs::fn::f1::L1", &[1.0, 0.0], model).unwrap();
        // Prime flat vector cache on disk-backed DB
        let initial = db.vector_search_symbols_for_model(&[1.0, 0.0], 5, 0.1, Some(model)).unwrap();
        assert_eq!(initial.len(), 1);

        // Insert a second symbol with cached vector and replace f1 without direct invalidation;
        // embed_symbol_rows drops InvalidateOnDrop before returning on cache-hit/error paths.
        db.insert_symbol("src/a.rs::fn::f2::L10", "f2", "function", "src/a.rs", None, 10, 15, Some("fn f2()")).unwrap();
        db.store_cached_embedding(
            &compute_hash(&format_symbol_passage("function", "src/a.rs", "f2", Some("fn f2()"), None, None)),
            &[0.9, 0.0],
            model,
        )
        .unwrap();
        let _ = embed_symbols_batched_with_model(&db, 10, 32, model).unwrap();
        let after = db.vector_search_symbols_for_model(&[1.0, 0.0], 5, 0.1, Some(model)).unwrap();
        assert_eq!(after.len(), 2, "flat vector cache must reflect newly written symbol");

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
