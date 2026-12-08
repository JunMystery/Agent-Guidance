use super::idf::{analyze_query_terms, compute_query_downweight_factor};
use super::intent::{classify_intent, is_guidance_path, is_test_path, is_utility_path, SearchIntent};
use super::scorer::calculate_hit_score;
use rusqlite::Connection;

#[test]
fn test_intent_classification_logic_vs_guidance() {
    // 1. Logic intent signals
    assert_eq!(classify_intent("handle_search"), SearchIntent::Logic);
    assert_eq!(classify_intent("CodeGraphDb::open"), SearchIntent::Logic);
    assert_eq!(classify_intent("fn parse_ast() -> Result"), SearchIntent::Logic);
    assert_eq!(classify_intent("src/context/mod.rs"), SearchIntent::Logic);
    assert_eq!(classify_intent("SELECT * FROM symbols WHERE"), SearchIntent::Logic);

    // 2. Guidance intent signals
    assert_eq!(classify_intent("how to use task_pipeline"), SearchIntent::Guidance);
    assert_eq!(classify_intent("architecture rules and guidelines"), SearchIntent::Guidance);
    assert_eq!(classify_intent("workflow gate documentation"), SearchIntent::Guidance);
    assert_eq!(classify_intent("roadmap for v1.8.0"), SearchIntent::Guidance);
    assert_eq!(classify_intent("coding standards protocol"), SearchIntent::Guidance);

    // 3. Universal fallback
    assert_eq!(classify_intent("query"), SearchIntent::Universal);
}

#[test]
fn test_path_role_tagging() {
    assert!(!is_guidance_path("src/main.rs"));
    assert!(!is_test_path("src/main.rs"));
    assert!(!is_utility_path("src/main.rs"));

    assert!(is_guidance_path("README.md"));
    assert!(is_guidance_path("docs/architecture.md"));
    assert!(is_guidance_path("skills/agent-guidance/SKILL.md"));

    assert!(is_test_path("tests/integration_tests.rs"));
    assert!(is_test_path("src/context/db_tests.rs"));
    assert!(is_test_path("src/scanner_test.rs"));
    assert!(is_test_path("tests/fixtures/sample.rs"));

    assert!(is_utility_path("src/utils/helpers.rs"));
    assert!(is_utility_path("src/common/format.rs"));
    assert!(is_utility_path("src/mcp/helpers.rs"));

    assert!(is_guidance_path("skills/godot-nodes-scenes/scripts/check_godot_project.py"));
    assert!(is_guidance_path("docs/guide.ts"));
    assert!(is_test_path("tests/e2e_test.rs"));
    assert!(is_test_path("test/unit.py"));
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
fn test_test_and_utility_fixture_penalty() {
    let query = "database connection pool";

    // Regular source file: neutral
    let s_regular = calculate_hit_score("src/db/connection.rs", 1.0, query, SearchIntent::Logic, 1.0);
    assert!((s_regular - 1.50).abs() < 1e-4);

    // Test file without 'test' in query: penalized by 0.40 (1.50 * 0.40 = 0.60)
    let s_test = calculate_hit_score("tests/db_test.rs", 1.0, query, SearchIntent::Logic, 1.0);
    assert!((s_test - 0.60).abs() < 1e-4);

    // Test file WITH 'test' in query: boosted by 1.20 (1.50 * 1.20 = 1.80)
    let s_test_explicit = calculate_hit_score("tests/db_test.rs", 1.0, "test database connection pool", SearchIntent::Logic, 1.0);
    assert!((s_test_explicit - 1.80).abs() < 1e-4);

    // Utility file without 'util' in query: penalized by 0.70 (1.50 * 0.70 = 1.05)
    let s_util = calculate_hit_score("src/utils/db_helpers.rs", 1.0, query, SearchIntent::Logic, 1.0);
    assert!((s_util - 1.05).abs() < 1e-4);
}

#[test]
fn test_intent_gating_boosts_and_penalties() {
    let query = "code guidelines";

    // 1. Guidance Intent: markdown boosted 2.5x, code penalized to 0.35x
    let s_md_guidance = calculate_hit_score("PROJECT-STANDARDS.md", 1.0, query, SearchIntent::Guidance, 1.0);
    assert_eq!(s_md_guidance, 2.50);

    let s_rs_guidance = calculate_hit_score("src/context/db.rs", 1.0, query, SearchIntent::Guidance, 1.0);
    assert_eq!(s_rs_guidance, 0.35);

    // 2. Logic Intent: code boosted 1.5x, markdown penalized to 0.20x
    let s_rs_logic = calculate_hit_score("src/context/db.rs", 1.0, "parse_ast", SearchIntent::Logic, 1.0);
    assert_eq!(s_rs_logic, 1.50);

    let s_md_logic = calculate_hit_score("PROJECT-STANDARDS.md", 1.0, "parse_ast", SearchIntent::Logic, 1.0);
    assert_eq!(s_md_logic, 0.20);
}

#[test]
fn test_execute_ranked_search_end_to_end() {
    use super::execute_ranked_search;
    use crate::context::db::CodeGraphDb;

    let temp_dir = std::env::temp_dir().join(format!("test_ranked_search_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let _ = std::fs::create_dir_all(&temp_dir);
    let db_path = temp_dir.join("test.db");
    let db = CodeGraphDb::open(&db_path).unwrap();

    // Insert 3 files: logic, test, and guidance
    db.upsert_file("src/router.rs", "h1", 100, 0).unwrap();
    db.upsert_file("tests/router_test.rs", "h2", 100, 0).unwrap();
    db.upsert_file("docs/routing_guide.md", "h3", 100, 0).unwrap();

    db.insert_symbol_full("s1", "handle_request", "function", "src/router.rs", None, 10, 20, Some("fn handle_request()"), Some("rust"), None, None).unwrap();
    db.insert_symbol_full("s2", "handle_request", "function", "tests/router_test.rs", None, 15, 25, Some("fn test_handle_request()"), Some("rust"), None, None).unwrap();
    db.insert_symbol_full("s3", "handle_request", "guide", "docs/routing_guide.md", None, 1, 30, Some("# handle_request guide"), Some("markdown"), None, None).unwrap();

    // 1. Query with Logic intent: src/router.rs must be #1, test and docs penalized
    let logic_res = execute_ranked_search(&db, "handle_request", Some("logic"), 5, |_| None);
    assert_eq!(logic_res.intent, SearchIntent::Logic);
    assert!(!logic_res.results.is_empty());
    assert_eq!(logic_res.results[0].path, "src/router.rs");

    // 2. Query with Guidance intent: docs/routing_guide.md must be #1
    let guide_res = execute_ranked_search(&db, "how to use handle_request", Some("guidance"), 5, |_| None);
    assert_eq!(guide_res.intent, SearchIntent::Guidance);
    assert!(!guide_res.results.is_empty());
    assert_eq!(guide_res.results[0].path, "docs/routing_guide.md");

    // 3. Query with explicit test in query: tests/router_test.rs penalty lifted and ranked #1
    let test_res = execute_ranked_search(&db, "test handle_request", Some("logic"), 5, |_| None);
    assert!(!test_res.results.is_empty());
    assert_eq!(test_res.results[0].path, "tests/router_test.rs");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_alias_no_reverse_substring_false_positive() {
    use crate::context::db::CodeGraphDb;

    let temp_dir = std::env::temp_dir().join(format!("test_alias_reverse_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let _ = std::fs::create_dir_all(&temp_dir);
    let db = CodeGraphDb::open(&temp_dir.join("test.db")).unwrap();

    db.upsert_alias("package", "app/Instrumented.kt", None, None).unwrap();

    // Query containing 'package' as substring must NOT match alias 'package'
    let hits = db.lookup_aliases("package com.example.project_beta", 5).unwrap();
    assert!(hits.is_empty(), "Reverse substring match should be prohibited");

    // Exact match must still work
    let exact = db.lookup_aliases("package", 5).unwrap();
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0].resolved_path, "app/Instrumented.kt");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_execute_ranked_search_bypasses_alias_on_code_query() {
    use super::execute_ranked_search;
    use crate::context::db::CodeGraphDb;

    let temp_dir = std::env::temp_dir().join(format!("test_code_bypass_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let _ = std::fs::create_dir_all(&temp_dir);
    let db = CodeGraphDb::open(&temp_dir.join("test.db")).unwrap();

    db.upsert_alias("@Composable", "app/FalseMatch.kt", None, None).unwrap();
    db.upsert_file("app/RealComponent.kt", "h1", 100, 0).unwrap();
    db.insert_symbol_full("s1", "MyButton", "function", "app/RealComponent.kt", None, 10, 20, Some("@Composable fun MyButton()"), Some("kotlin"), None, None).unwrap();

    // Searching '@Composable' has code punctuation '@' and must not return alias_cache
    let res = execute_ranked_search(&db, "@Composable", None, 5, |_| None);
    assert_ne!(res.source, "alias_cache", "Code queries must not short-circuit via alias cache");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_token_expansion_and_file_search_upgrade() {
    use super::execute_ranked_search;
    use super::token_expand::{analyze_query_tokens, strip_conversational_words};
    use crate::context::db::CodeGraphDb;

    // 1. Verify token expansion
    let exp1 = analyze_query_tokens("CodeGraphDb::search_files");
    assert_eq!(exp1.qualifier.as_deref(), Some("CodeGraphDb"));
    assert_eq!(exp1.symbol_name, "search_files");
    assert!(exp1.case_variants.contains(&"searchFiles".to_string()));

    let exp2 = analyze_query_tokens("pipeline.execute_stage");
    assert_eq!(exp2.qualifier.as_deref(), Some("pipeline"));
    assert_eq!(exp2.symbol_name, "execute_stage");

    let exp3 = analyze_query_tokens("guidanceFormat");
    assert_eq!(exp3.qualifier, None);
    assert!(exp3.case_variants.contains(&"guidance_format".to_string()));

    let stripped = strip_conversational_words("how to find handle_search in router");
    assert_eq!(stripped, "handle_search router");

    // 2. Verify file search + ranked search integration
    let temp_dir = std::env::temp_dir().join(format!("test_file_search_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let _ = std::fs::create_dir_all(&temp_dir);
    let db = CodeGraphDb::open(&temp_dir.join("test.db")).unwrap();

    db.upsert_file("src/context/db/file_search.rs", "h_fs", 100, 0).unwrap();
    db.insert_symbol_full("s_fs1", "search_files", "function", "src/context/db/file_search.rs", None, 12, 35, Some("pub fn search_files()"), Some("rust"), None, None).unwrap();

    // Direct file search
    let files = db.search_files("file_search.rs", 3).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "src/context/db/file_search.rs");
    assert!(!files[0].top_symbols.is_empty());

    // Execute ranked search for file
    let res_file = execute_ranked_search(&db, "file_search.rs", None, 5, |_| None);
    assert_eq!(res_file.results[0].source, "file_match");
    assert_eq!(res_file.results[0].path, "src/context/db/file_search.rs");
    assert!(res_file.results[0].snippet.as_ref().unwrap().contains("outline:"));

    // Case variant search: 'searchFiles' finds 'search_files'
    let res_sym = execute_ranked_search(&db, "searchFiles", None, 5, |_| None);
    assert!(!res_sym.results.is_empty());
    assert_eq!(res_sym.results[0].name, "search_files");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_vector_search_chunk_and_symbol_rich_metadata() {
    use super::execute_ranked_search;
    use crate::context::db::CodeGraphDb;

    let temp_dir = std::env::temp_dir().join(format!("test_vec_meta_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let _ = std::fs::create_dir_all(&temp_dir);
    let db = CodeGraphDb::open(&temp_dir.join("test.db")).unwrap();

    db.upsert_file("src/calc.rs", "h_calc", 100, 0).unwrap();
    db.insert_symbol_full("s_calc", "calc_vat", "function", "src/calc.rs", Some("Calc"), 10, 25, Some("fn calc_vat(amount: f64) -> f64"), Some("rust"), None, Some("self")).unwrap();

    let vec = vec![1.0f32, 0.0, 0.0, 0.0];
    db.store_symbol_vector("s_calc", &vec, "v1").unwrap();
    let chunk_id = db.insert_chunk("src/calc.rs", 10, 25, "hash_c", "pub fn calc_vat(amount: f64) -> f64 { amount * 0.1 }").unwrap();
    db.store_chunk_vector(chunk_id, &vec, "v1").unwrap();

    let sym_hits = db.vector_search_symbols(&vec, 5, 0.50).unwrap();
    assert_eq!(sym_hits.len(), 1);
    assert_eq!(sym_hits[0].parent.as_deref(), Some("Calc"));
    assert_eq!(sym_hits[0].receiver.as_deref(), Some("self"));

    let chunk_hits = db.vector_search_chunks(&vec, 5, 0.50).unwrap();
    assert_eq!(chunk_hits.len(), 1);
    assert!(chunk_hits[0].chunk_text.contains("amount * 0.1"));

    let qvec = vec.clone();
    let res = execute_ranked_search(&db, "compute taxes", None, 5, move |_| Some(qvec.clone()));
    assert!(!res.results.is_empty());
    assert!(res.results.iter().any(|r| r.source == "symbol_vector" || r.source == "content_vector"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_hybrid_rrf_nl_runs_vector_alongside_fts_and_boosts_corroborated_hits() {
    use super::execute_ranked_search;
    use crate::context::db::CodeGraphDb;

    let temp_dir = std::env::temp_dir().join(format!(
        "test_hybrid_rrf_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let _ = std::fs::create_dir_all(&temp_dir);
    let db = CodeGraphDb::open(&temp_dir.join("test.db")).unwrap();

    db.upsert_file("src/lexical_only.rs", "h1", 100, 0).unwrap();
    db.upsert_file("src/corroborated.rs", "h2", 100, 0).unwrap();
    db.upsert_file("src/semantic_only.rs", "h3", 100, 0).unwrap();

    db.insert_symbol_full(
        "s_lex",
        "authentication",
        "function",
        "src/lexical_only.rs",
        None,
        10,
        20,
        Some("fn authentication()"),
        Some("rust"),
        None,
        None,
    )
    .unwrap();
    db.insert_symbol_full(
        "s_corr",
        "authentication",
        "function",
        "src/corroborated.rs",
        None,
        10,
        20,
        Some("fn authentication()"),
        Some("rust"),
        None,
        None,
    )
    .unwrap();
    db.insert_symbol_full(
        "s_sem",
        "verify_jwt_session",
        "function",
        "src/semantic_only.rs",
        None,
        10,
        20,
        Some("fn verify_jwt_session()"),
        Some("rust"),
        None,
        None,
    )
    .unwrap();

    // High vector similarity for corroborated and semantic_only; orthogonal for lexical_only.
    db.store_symbol_vector("s_lex", &[0.0, 1.0, 0.0], "multilingual-e5-small")
        .unwrap();
    db.store_symbol_vector("s_corr", &[0.95, 0.0, 0.0], "multilingual-e5-small")
        .unwrap();
    db.store_symbol_vector("s_sem", &[0.90, 0.0, 0.0], "multilingual-e5-small")
        .unwrap();

    let res = execute_ranked_search(
        &db,
        "how to find authentication",
        Some("logic"),
        5,
        |_| Some(vec![1.0, 0.0, 0.0]),
    );

    assert_eq!(res.source, "hybrid_rrf");
    assert_eq!(res.results.len(), 3);
    assert_eq!(res.results[0].path, "src/corroborated.rs");
    assert_eq!(res.results[0].source, "hybrid_rrf");
    assert!(
        res.results.iter().any(|r| r.path == "src/semantic_only.rs"),
        "NL query must execute vector search even when FTS5 already matched"
    );
    assert!(res.results[0].score > res.results[1].score);

    drop(db);
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_code_query_still_bypasses_vector_when_strong_fts_hits_suffice() {
    use super::execute_ranked_search;
    use crate::context::db::CodeGraphDb;
    use std::sync::atomic::{AtomicBool, Ordering};

    let temp_dir = std::env::temp_dir().join(format!(
        "test_code_query_bypass_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let _ = std::fs::create_dir_all(&temp_dir);
    let db = CodeGraphDb::open(&temp_dir.join("test.db")).unwrap();

    db.upsert_file("src/alpha.rs", "h1", 100, 0).unwrap();
    db.upsert_file("src/beta.rs", "h2", 100, 0).unwrap();
    db.insert_symbol_full(
        "s1",
        "parse_token",
        "function",
        "src/alpha.rs",
        None,
        1,
        10,
        Some("fn parse_token()"),
        Some("rust"),
        None,
        None,
    )
    .unwrap();
    db.insert_symbol_full(
        "s2",
        "parse_token",
        "function",
        "src/beta.rs",
        None,
        1,
        10,
        Some("fn parse_token()"),
        Some("rust"),
        None,
        None,
    )
    .unwrap();

    let embed_called = AtomicBool::new(false);
    let res = execute_ranked_search(&db, "alpha::parse_token", Some("logic"), 2, |_| {
        embed_called.store(true, Ordering::SeqCst);
        Some(vec![1.0, 0.0])
    });

    assert_eq!(res.results.len(), 2);
    assert!(!embed_called.load(Ordering::SeqCst));

    drop(db);
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_rrf_normalized_scores_relaxed_or_and_model_isolation() {
    use super::execute_ranked_search_for_model;
    use crate::context::db::CodeGraphDb;

    let temp_dir = std::env::temp_dir().join(format!(
        "test_rrf_relaxed_iso_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db = CodeGraphDb::open(&temp_dir.join("test.db")).unwrap();

    db.upsert_file("src/auth.rs", "h1", 100, 0).unwrap();
    db.upsert_file("src/wrong_model.rs", "h2", 100, 0).unwrap();

    db.insert_symbol_full(
        "s_auth",
        "verify_jwt_token",
        "function",
        "src/auth.rs",
        None,
        10,
        25,
        Some("fn verify_jwt_token()"),
        Some("rust"),
        None,
        None,
    )
    .unwrap();
    db.insert_symbol_full(
        "s_wrong",
        "unrelated_handler",
        "function",
        "src/wrong_model.rs",
        None,
        1,
        10,
        Some("fn unrelated_handler()"),
        Some("rust"),
        None,
        None,
    )
    .unwrap();

    // Vector under active model aligns with s_auth; wrong-model vector has higher similarity but must be excluded.
    db.store_symbol_vector("s_auth", &[0.9, 0.0, 0.0], "snowflake-arctic-embed-s")
        .unwrap();
    db.store_symbol_vector("s_wrong", &[1.0, 0.0, 0.0], "legacy-other-model")
        .unwrap();

    // Query contains tokens ("middleware", "signer") absent from verify_jwt_token so strict AND returns empty
    // and relaxed OR fallback surfaces it alongside vector search -> corroborated hybrid_rrf hit.
    let res = execute_ranked_search_for_model(
        &db,
        "jwt middleware token signer",
        Some("universal"),
        5,
        Some("snowflake-arctic-embed-s"),
        |_| Some(vec![1.0, 0.0, 0.0]),
    );

    assert_eq!(res.source, "hybrid_rrf");
    assert_eq!(res.results.len(), 1);
    assert_eq!(res.results[0].path, "src/auth.rs");
    assert_eq!(res.results[0].source, "hybrid_rrf");
    assert!(
        res.results[0].score > 1.5,
        "Corroborated normalized RRF score must exceed 1.5, got {}",
        res.results[0].score
    );

    drop(db);
    let _ = std::fs::remove_dir_all(&temp_dir);
}
