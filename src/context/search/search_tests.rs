use super::idf::{analyze_query_terms, compute_query_downweight_factor};
use super::intent::{classify_intent, is_guidance_path, is_test_path, is_utility_path, SearchIntent};
use super::scorer::calculate_hit_score;
use rusqlite::Connection;

#[test]
fn test_intent_path_roles_fixture_penalty_and_gating() {
    for q in ["handle_search", "CodeGraphDb::open", "fn parse_ast() -> Result", "src/context/mod.rs", "SELECT * FROM symbols WHERE"] {
        assert_eq!(classify_intent(q), SearchIntent::Logic, "q={q}");
    }
    for q in ["how to use task_pipeline", "architecture rules and guidelines", "workflow gate documentation", "roadmap for v1.8.0", "coding standards protocol"] {
        assert_eq!(classify_intent(q), SearchIntent::Guidance, "q={q}");
    }
    assert_eq!(classify_intent("query"), SearchIntent::Universal);

    assert!(!is_guidance_path("src/main.rs") && !is_test_path("src/main.rs") && !is_utility_path("src/main.rs"));
    for p in ["README.md", "docs/architecture.md", "skills/agent-guidance/SKILL.md", "skills/godot-nodes-scenes/scripts/check_godot_project.py", "docs/guide.ts"] {
        assert!(is_guidance_path(p), "guidance={p}");
    }
    for p in ["tests/integration_tests.rs", "src/context/db_tests.rs", "src/scanner_test.rs", "tests/fixtures/sample.rs", "tests/e2e_test.rs", "test/unit.py"] {
        assert!(is_test_path(p), "test={p}");
    }
    for p in ["src/utils/helpers.rs", "src/common/format.rs", "src/mcp/helpers.rs"] {
        assert!(is_utility_path(p), "util={p}");
    }

    let q = "database connection pool";
    assert!((calculate_hit_score("src/db/connection.rs", 1.0, q, SearchIntent::Logic, 1.0) - 1.50).abs() < 1e-4);
    assert!((calculate_hit_score("tests/db_test.rs", 1.0, q, SearchIntent::Logic, 1.0) - 0.60).abs() < 1e-4);
    assert!((calculate_hit_score("tests/db_test.rs", 1.0, "test database connection pool", SearchIntent::Logic, 1.0) - 1.80).abs() < 1e-4);
    assert!((calculate_hit_score("src/utils/db_helpers.rs", 1.0, q, SearchIntent::Logic, 1.0) - 1.05).abs() < 1e-4);

    assert_eq!(calculate_hit_score("PROJECT-STANDARDS.md", 1.0, "code guidelines", SearchIntent::Guidance, 1.0), 2.50);
    assert_eq!(calculate_hit_score("src/context/db.rs", 1.0, "code guidelines", SearchIntent::Guidance, 1.0), 0.35);
    assert_eq!(calculate_hit_score("src/context/db.rs", 1.0, "parse_ast", SearchIntent::Logic, 1.0), 1.50);
    assert_eq!(calculate_hit_score("PROJECT-STANDARDS.md", 1.0, "parse_ast", SearchIntent::Logic, 1.0), 0.20);
}

#[test]
fn test_dynamic_idf_ubiquitous_term_penalty() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE files (path TEXT PRIMARY KEY, content_hash TEXT, size INTEGER, modified_at INTEGER, indexed_at INTEGER);
         CREATE TABLE symbols (id TEXT PRIMARY KEY, name TEXT, kind TEXT, file_path TEXT, parent TEXT, start_line INTEGER, end_line INTEGER, signature TEXT, language TEXT, namespace TEXT, receiver TEXT);"
    ).unwrap();

    // Insert 10 distinct files
    for i in 1..=10 {
        let fpath = format!("src/file_{}.rs", i);
        conn.execute("INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 100, 0, 0)", rusqlite::params![fpath]).unwrap();
    }

    // Insert 'config' in 6 files (60% > 30% threshold -> ubiquitous)
    for i in 1..=6 {
        let fpath = format!("src/file_{}.rs", i);
        conn.execute("INSERT INTO symbols (id, name, kind, file_path, start_line, end_line) VALUES (?1, 'config', 'struct', ?2, 1, 10)",
            rusqlite::params![format!("s{}", i), fpath]).unwrap();
    }

    // Insert 'unique_parser' in only 1 file (10% < 30% -> specific)
    conn.execute("INSERT INTO symbols (id, name, kind, file_path, start_line, end_line) VALUES ('s_uniq', 'unique_parser', 'function', 'src/file_1.rs', 20, 30)", []).unwrap();

    let term_weights = analyze_query_terms(&conn, "config unique_parser");
    assert_eq!(term_weights.len(), 2);

    let config_weight = term_weights.iter().find(|t| t.term == "config").unwrap();
    assert!(config_weight.is_ubiquitous);
    assert_eq!(config_weight.multiplier, 0.25);

    let unique_weight = term_weights.iter().find(|t| t.term == "unique_parser").unwrap();
    assert!(!unique_weight.is_ubiquitous);
    assert_eq!(unique_weight.multiplier, 1.0);

    // Multi-term query with one ubiquitous term should not penalize whole query down to 0.25
    let factor = compute_query_downweight_factor(&term_weights);
    assert!(factor > 0.50);

    // Query with only ubiquitous term is penalized
    let ubi_only = analyze_query_terms(&conn, "config");
    let ubi_factor = compute_query_downweight_factor(&ubi_only);
    assert_eq!(ubi_factor, 0.25);
}

#[test]
fn test_ranked_search_alias_token_expand_and_vector_metadata() {
    use super::execute_ranked_search;
    use super::token_expand::{analyze_query_tokens, strip_conversational_words};
    use crate::context::db::CodeGraphDb;

    let exp1 = analyze_query_tokens("CodeGraphDb::search_files");
    assert_eq!(exp1.qualifier.as_deref(), Some("CodeGraphDb"));
    assert_eq!(exp1.symbol_name, "search_files");
    assert!(exp1.case_variants.contains(&"searchFiles".to_string()));
    let exp2 = analyze_query_tokens("pipeline.execute_stage");
    assert_eq!((exp2.qualifier.as_deref(), exp2.symbol_name.as_str()), (Some("pipeline"), "execute_stage"));
    let exp3 = analyze_query_tokens("guidanceFormat");
    assert!(exp3.qualifier.is_none() && exp3.case_variants.contains(&"guidance_format".to_string()));
    assert_eq!(strip_conversational_words("how to find handle_search in router"), "handle_search router");

    let temp_dir = std::env::temp_dir().join(format!("test_ranked_all_{}_{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db = CodeGraphDb::open(&temp_dir.join("test.db")).unwrap();

    // Alias reverse-substring & code-query bypass
    db.upsert_alias("package", "app/Instrumented.kt", None, None).unwrap();
    assert!(db.lookup_aliases("package com.example.project_beta", 5).unwrap().is_empty());
    assert_eq!(db.lookup_aliases("package", 5).unwrap()[0].resolved_path, "app/Instrumented.kt");
    db.upsert_alias("@Composable", "app/FalseMatch.kt", None, None).unwrap();
    db.upsert_file("app/RealComponent.kt", "h1", 100, 0).unwrap();
    db.insert_symbol_full("s_comp", "MyButton", "function", "app/RealComponent.kt", None, 10, 20, Some("@Composable fun MyButton()"), Some("kotlin"), None, None).unwrap();
    assert_ne!(execute_ranked_search(&db, "@Composable", None, 5, |_| None).source, "alias_cache");

    // End-to-end intent ranking
    db.upsert_file("src/router.rs", "h1", 100, 0).unwrap();
    db.upsert_file("tests/router_test.rs", "h2", 100, 0).unwrap();
    db.upsert_file("docs/routing_guide.md", "h3", 100, 0).unwrap();
    db.insert_symbol_full("s1", "handle_request", "function", "src/router.rs", None, 10, 20, Some("fn handle_request()"), Some("rust"), None, None).unwrap();
    db.insert_symbol_full("s2", "handle_request", "function", "tests/router_test.rs", None, 15, 25, Some("fn test_handle_request()"), Some("rust"), None, None).unwrap();
    db.insert_symbol_full("s3", "handle_request", "guide", "docs/routing_guide.md", None, 1, 30, Some("# handle_request guide"), Some("markdown"), None, None).unwrap();
    let logic_res = execute_ranked_search(&db, "handle_request", Some("logic"), 5, |_| None);
    assert!(logic_res.intent == SearchIntent::Logic && logic_res.results[0].path == "src/router.rs");
    let guide_res = execute_ranked_search(&db, "how to use handle_request", Some("guidance"), 5, |_| None);
    assert!(guide_res.intent == SearchIntent::Guidance && guide_res.results[0].path == "docs/routing_guide.md");
    assert_eq!(execute_ranked_search(&db, "test handle_request", Some("logic"), 5, |_| None).results[0].path, "tests/router_test.rs");

    // File search & case variant search
    db.upsert_file("src/context/db/file_search.rs", "h_fs", 100, 0).unwrap();
    db.insert_symbol_full("s_fs1", "search_files", "function", "src/context/db/file_search.rs", None, 12, 35, Some("pub fn search_files()"), Some("rust"), None, None).unwrap();
    let files = db.search_files("file_search.rs", 3).unwrap();
    assert!(files.len() == 1 && files[0].path == "src/context/db/file_search.rs" && !files[0].top_symbols.is_empty());
    let res_file = execute_ranked_search(&db, "file_search.rs", None, 5, |_| None);
    assert!(res_file.results[0].source == "file_match" && res_file.results[0].snippet.as_ref().unwrap().contains("outline:"));
    assert_eq!(execute_ranked_search(&db, "searchFiles", None, 5, |_| None).results[0].name, "search_files");

    // Vector search chunk & symbol rich metadata
    db.upsert_file("src/calc.rs", "h_calc", 100, 0).unwrap();
    db.insert_symbol_full("s_calc", "calc_vat", "function", "src/calc.rs", Some("Calc"), 10, 25, Some("fn calc_vat(amount: f64) -> f64"), Some("rust"), None, Some("self")).unwrap();
    let vec = vec![1.0f32, 0.0, 0.0, 0.0];
    db.store_symbol_vector("s_calc", &vec, "v1").unwrap();
    let chunk_id = db.insert_chunk("src/calc.rs", 10, 25, "hash_c", "pub fn calc_vat(amount: f64) -> f64 { amount * 0.1 }").unwrap();
    db.store_chunk_vector(chunk_id, &vec, "v1").unwrap();
    let sym_hits = db.vector_search_symbols(&vec, 5, 0.50).unwrap();
    assert_eq!((sym_hits.len(), sym_hits[0].parent.as_deref(), sym_hits[0].receiver.as_deref()), (1, Some("Calc"), Some("self")));
    assert!(db.vector_search_chunks(&vec, 5, 0.50).unwrap()[0].chunk_text.contains("amount * 0.1"));
    let qvec = vec.clone();
    let vres = execute_ranked_search(&db, "compute taxes", None, 5, move |_| Some(qvec.clone()));
    assert!(vres.results.iter().any(|r| r.source == "symbol_vector" || r.source == "content_vector"));

    drop(db);
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_hybrid_rrf_nl_code_bypass_and_model_isolation() {
    use super::{execute_ranked_search, execute_ranked_search_for_model};
    use crate::context::db::CodeGraphDb;
    use std::sync::atomic::{AtomicBool, Ordering};

    let temp_dir = std::env::temp_dir().join(format!("test_hybrid_rrf_all_{}_{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db = CodeGraphDb::open(&temp_dir.join("test.db")).unwrap();

    for f in ["src/lexical_only.rs", "src/corroborated.rs", "src/semantic_only.rs", "src/alpha.rs", "src/beta.rs", "src/auth.rs", "src/wrong_model.rs"] {
        db.upsert_file(f, "h", 100, 0).unwrap();
    }
    db.insert_symbol_full("s_lex", "authentication", "function", "src/lexical_only.rs", None, 10, 20, Some("fn authentication()"), Some("rust"), None, None).unwrap();
    db.insert_symbol_full("s_corr", "authentication", "function", "src/corroborated.rs", None, 10, 20, Some("fn authentication()"), Some("rust"), None, None).unwrap();
    db.insert_symbol_full("s_sem", "verify_jwt_session", "function", "src/semantic_only.rs", None, 10, 20, Some("fn verify_jwt_session()"), Some("rust"), None, None).unwrap();
    db.store_symbol_vector("s_lex", &[0.0, 1.0, 0.0], "multilingual-e5-small").unwrap();
    db.store_symbol_vector("s_corr", &[0.95, 0.0, 0.0], "multilingual-e5-small").unwrap();
    db.store_symbol_vector("s_sem", &[0.90, 0.0, 0.0], "multilingual-e5-small").unwrap();

    let res = execute_ranked_search(&db, "how to find authentication", Some("logic"), 5, |_| Some(vec![1.0, 0.0, 0.0]));
    assert_eq!((res.source, res.results.len(), res.results[0].path.as_str(), res.results[0].source), ("hybrid_rrf", 3, "src/corroborated.rs", "hybrid_rrf"));
    assert!(res.results.iter().any(|r| r.path == "src/semantic_only.rs") && res.results[0].score > res.results[1].score);

    // Code query bypasses vector search when strong FTS hits suffice
    db.insert_symbol_full("s1", "parse_token", "function", "src/alpha.rs", None, 1, 10, Some("fn parse_token()"), Some("rust"), None, None).unwrap();
    db.insert_symbol_full("s2", "parse_token", "function", "src/beta.rs", None, 1, 10, Some("fn parse_token()"), Some("rust"), None, None).unwrap();
    let embed_called = AtomicBool::new(false);
    let code_res = execute_ranked_search(&db, "alpha::parse_token", Some("logic"), 2, |_| {
        embed_called.store(true, Ordering::SeqCst);
        Some(vec![1.0, 0.0])
    });
    assert!(code_res.results.len() == 2 && !embed_called.load(Ordering::SeqCst));

    // Normalized RRF score + relaxed OR + active model isolation (fresh DB so earlier symbols don't match OR tokens)
    let iso_db = CodeGraphDb::open(&temp_dir.join("iso.db")).unwrap();
    iso_db.upsert_file("src/auth.rs", "h1", 100, 0).unwrap();
    iso_db.upsert_file("src/wrong_model.rs", "h2", 100, 0).unwrap();
    iso_db.insert_symbol_full("s_auth", "verify_jwt_token", "function", "src/auth.rs", None, 10, 25, Some("fn verify_jwt_token()"), Some("rust"), None, None).unwrap();
    iso_db.insert_symbol_full("s_wrong", "unrelated_handler", "function", "src/wrong_model.rs", None, 1, 10, Some("fn unrelated_handler()"), Some("rust"), None, None).unwrap();
    iso_db.store_symbol_vector("s_auth", &[0.9, 0.0, 0.0], "snowflake-arctic-embed-s").unwrap();
    iso_db.store_symbol_vector("s_wrong", &[1.0, 0.0, 0.0], "legacy-other-model").unwrap();
    let iso_res = execute_ranked_search_for_model(&iso_db, "jwt middleware token signer", Some("universal"), 5, Some("snowflake-arctic-embed-s"), |_| Some(vec![1.0, 0.0, 0.0]));
    assert_eq!((iso_res.source, iso_res.results.len(), iso_res.results[0].path.as_str(), iso_res.results[0].source), ("hybrid_rrf", 1, "src/auth.rs", "hybrid_rrf"));
    assert!(iso_res.results[0].score > 1.5, "got {}", iso_res.results[0].score);
    assert!(iso_res.top_raw_vector_score.is_some_and(|s| (s - 0.9).abs() < 1e-4));

    // Overlapping symbol + chunk lines fuse into one hybrid_rrf entry; low raw vector score preserved
    let overlap_db = CodeGraphDb::open(&temp_dir.join("overlap.db")).unwrap();
    overlap_db.upsert_file("src/pay.rs", "hp", 100, 0).unwrap();
    overlap_db
        .insert_symbol_full("s_pay", "charge_card", "function", "src/pay.rs", None, 10, 30, Some("fn charge_card()"), Some("rust"), None, None)
        .unwrap();
    let cid = overlap_db
        .insert_chunk("src/pay.rs", 8, 28, "h_chunk", "billing helper charge_card flow")
        .unwrap();
    overlap_db.store_chunk_vector(cid, &[0.46, 0.0, 0.0], "m1").unwrap();
    let overlap_res = execute_ranked_search_for_model(&overlap_db, "billing flow", Some("universal"), 5, Some("m1"), |_| Some(vec![1.0, 0.0, 0.0]));
    assert_eq!(overlap_res.results.len(), 1, "overlapping symbol & chunk must fuse: {:?}", overlap_res.results);
    assert!(overlap_res.top_raw_vector_score.is_some_and(|s| (0.42..0.65).contains(&s)));
    // Verify FTS symbol (L10) + chunk vector (L8-28) fused cleanly into hybrid_rrf
    let fused_sym_chunk = execute_ranked_search_for_model(&overlap_db, "charge_card", Some("universal"), 5, Some("m1"), |_| Some(vec![1.0, 0.0, 0.0]));
    assert_eq!(fused_sym_chunk.results.len(), 1, "expected 1 fused entry: {:?}", fused_sym_chunk.results);
    assert_eq!(fused_sym_chunk.results[0].source, "hybrid_rrf");
    assert_eq!(fused_sym_chunk.results[0].line, 10);
    drop(overlap_db);
    drop(iso_db);

    drop(db);
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_code_rerank_logit_shift_guards_positive_and_noise() {
    use super::compute_code_rerank_logit_shift;

    // Non-negative max logit leaves positive-regime (e.g. Int8) scoring untouched.
    assert_eq!(compute_code_rerank_logit_shift(&[1.2, -3.4, -7.8]), 0.0);
    assert_eq!(compute_code_rerank_logit_shift(&[0.0, -2.5]), 0.0);

    // All-negative separated logits shift max to 0.0.
    let shift = compute_code_rerank_logit_shift(&[-4.0, -6.5, -8.97]);
    assert!((shift - (-4.0)).abs() < 1e-6, "got {shift}");

    // Narrow spread (< 1.0) is treated as noise.
    assert_eq!(compute_code_rerank_logit_shift(&[-5.0, -5.4, -5.9]), 0.0);

    // Empty, single, and non-finite inputs safely return 0.0.
    assert_eq!(compute_code_rerank_logit_shift(&[]), 0.0);
    assert_eq!(compute_code_rerank_logit_shift(&[-3.0]), 0.0);
    assert_eq!(compute_code_rerank_logit_shift(&[f32::NAN, -3.0]), 0.0);
    assert_eq!(compute_code_rerank_logit_shift(&[f32::NEG_INFINITY, -3.0]), 0.0);
    let finite_shift = compute_code_rerank_logit_shift(&[f32::NAN, -3.5, -6.0, f32::INFINITY]);
    assert!((finite_shift - (-3.5)).abs() < 1e-6, "got {finite_shift}");
}
