    use super::*;

    #[test]
    fn test_sanitize_fts5_query() {
        let input = "fn_test OR NOT * NEAR 'quote'";
        assert_eq!(sanitize_fts5_query(input), "\"fn_test\" \"quote\"");
    }

    #[test]
    fn test_code_graph_db_aliases_symbols_chunks_vectors_and_semantic_edges() -> Result<()> {
        let temp_dir = std::env::temp_dir().join(format!("ag_db_all_{}_{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir)?;
        let db = CodeGraphDb::open(&temp_dir.join("test_code_graph.db"))?;

        // Aliases: learn, lookup, substring, hit bump, decay
        assert!(db.lookup_aliases("đăng nhập", 5)?.is_empty());
        db.upsert_alias("đăng nhập", "src/auth/service.rs", Some("AuthenticationService"), Some(42))?;
        let hits = db.lookup_aliases("đăng nhập", 5)?;
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].resolved_path.as_str(), hits[0].resolved_symbol.as_deref(), hits[0].resolved_line, hits[0].hit_count), ("src/auth/service.rs", Some("AuthenticationService"), Some(42), 1));
        assert!((hits[0].confidence - 0.8).abs() < f64::EPSILON);
        assert_eq!(db.lookup_aliases("tính năng đăng nhập", 5)?.len(), 1);
        db.upsert_alias("đăng nhập", "src/auth/service.rs", Some("AuthenticationService"), Some(42))?;
        let bumped = db.lookup_aliases("đăng nhập", 5)?;
        assert_eq!(bumped[0].hit_count, 2);
        assert!((bumped[0].confidence - 0.85).abs() < 1e-5);
        db.conn.execute(
            "INSERT INTO aliases (alias_term, resolved_path, resolved_symbol, resolved_line, hit_count, confidence, created_at, last_used_at)
             VALUES ('old_term', 'src/old.rs', 'OldStruct', 10, 1, 0.8, 1000, 1000)",
            [],
        )?;
        assert_eq!(db.decay_aliases()?, 1);
        assert!(db.lookup_aliases("old_term", 5)?.is_empty());

        // Files, symbols, edges, chunks, FTS, clear_file_data
        db.upsert_file("src/main.rs", "hash123", 500, 1000)?;
        assert_eq!(db.get_file_content_hash("src/main.rs")?, Some("hash123".to_string()));
        db.insert_symbol("src/main.rs::fn::main::L1", "main", "function", "src/main.rs", None, 1, 10, Some("fn main()"))?;
        db.insert_symbol("src/main.rs::fn::helper::L12", "helper", "function", "src/main.rs", None, 12, 20, Some("fn helper()"))?;
        assert_eq!(db.search_symbols("main", 5)?[0].1, "main");
        db.insert_edge("src/main.rs::fn::main::L1", "src/main.rs::fn::helper::L12", "calls", 1.0)?;
        let related = db.search_related_symbols("main")?;
        assert_eq!((related[0].0.as_str(), related[0].1.as_str(), related[0].2.as_str()), ("main", "calls", "helper"));
        let chunk_id = db.insert_chunk("src/main.rs", 1, 15, "chunkhash1", "fn main() {\n    let timeout = Duration::from_secs(30);\n    helper();\n}")?;
        assert!(chunk_id > 0);
        let fts_hits = db.search_content_fts("timeout", 5)?;
        assert_eq!((fts_hits[0].0.as_str(), fts_hits[0].1, fts_hits[0].2), ("src/main.rs", 1, 15));
        db.clear_file_data("src/main.rs")?;
        assert!(db.search_symbols("main", 5)?.is_empty() && db.search_content_fts("timeout", 5)?.is_empty());

        // Vectors
        db.upsert_file("src/auth.rs", "h1", 100, 100)?;
        db.insert_symbol("src/auth.rs::fn::login::L1", "login", "function", "src/auth.rs", None, 1, 10, Some("fn login()"))?;
        let vec_data = vec![1.0, 0.0, 0.0, 0.0];
        db.store_symbol_vector("src/auth.rs::fn::login::L1", &vec_data, "v1")?;
        let vhits = db.vector_search_symbols(&vec_data, 5, 0.9)?;
        assert_eq!(vhits.len(), 1);
        assert_eq!(vhits[0].name, "login");
        assert!((vhits[0].score - 1.0).abs() < 1e-5);
        let auth_chunk = db.insert_chunk("src/auth.rs", 1, 10, "ch1", "fn login() { ... }")?;
        db.store_chunk_vector(auth_chunk, &vec_data, "v1")?;
        assert_eq!(db.vector_search_chunks(&vec_data, 5, 0.9)?[0].file_path, "src/auth.rs");

        // Semantic edges & domain summaries
        db.upsert_semantic_edge("src/auth/service.rs::login", "src/payment/stripe.rs::charge", "business_flow", Some("Triggers payment check after successful login"), 0.95, "agent")?;
        let sedges = db.query_semantic_edges_for_symbol("login")?;
        assert_eq!((sedges[0].relation_type.as_str(), sedges[0].target_symbol.as_str()), ("business_flow", "src/payment/stripe.rs::charge"));
        assert!((sedges[0].confidence - 0.95).abs() < 1e-5);
        db.upsert_domain_summary("src/auth", "Authentication Domain", "Handles JWT issuing, OAuth2 login and session token rotation", Some("auth,jwt,security"), "agent")?;
        let dhits = db.search_domain_summaries_fts("token rotation", 5)?;
        assert_eq!((dhits[0].module_path.as_str(), dhits[0].title.as_str()), ("src/auth", "Authentication Domain"));

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
        Ok(())
    }

    #[test]
    fn test_legacy_symbols_fts_migrates_to_doc_comment_and_indexes_docs() -> Result<()> {
        let temp_dir = std::env::temp_dir().join(format!(
            "ag_db_legacy_fts_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir)?;
        let db_path = temp_dir.join("legacy.db");

        {
            let conn = rusqlite::Connection::open(&db_path)?;
            conn.execute_batch(
                "CREATE TABLE files (path TEXT PRIMARY KEY, content_hash TEXT NOT NULL, size INTEGER NOT NULL, modified_at INTEGER NOT NULL, indexed_at INTEGER NOT NULL);
                 CREATE TABLE symbols (id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL, file_path TEXT NOT NULL, parent TEXT, start_line INTEGER NOT NULL, end_line INTEGER NOT NULL, signature TEXT);
                 CREATE VIRTUAL TABLE symbols_fts USING fts5(name, kind, signature, content='symbols', content_rowid='rowid');
                 INSERT INTO files VALUES ('src/legacy.rs', 'h', 10, 1, 1);
                 INSERT INTO symbols VALUES ('src/legacy.rs::fn::old_fn::L1', 'old_fn', 'function', 'src/legacy.rs', NULL, 1, 5, 'fn old_fn()');",
            )?;
        }

        let db = CodeGraphDb::open(&db_path)?;
        assert_eq!(db.search_symbols("old_fn", 5)?[0].1, "old_fn");
        db.set_symbol_doc_comment("src/legacy.rs::fn::old_fn::L1", "handles idempotent invoice reconciliation")?;
        let doc_hits = db.search_symbols("reconciliation", 5)?;
        assert_eq!(doc_hits.len(), 1);
        assert_eq!(doc_hits[0].1, "old_fn");

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
        Ok(())
    }
