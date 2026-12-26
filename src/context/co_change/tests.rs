use super::*;
use rusqlite::Connection;

fn setup_test_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE co_change_edges (
            file_a TEXT NOT NULL,
            file_b TEXT NOT NULL,
            co_change_count INTEGER DEFAULT 1,
            last_changed_at INTEGER NOT NULL,
            confidence REAL DEFAULT 0.5,
            PRIMARY KEY (file_a, file_b)
        );
        CREATE INDEX idx_co_change_fa ON co_change_edges(file_a);
        CREATE INDEX idx_co_change_fb ON co_change_edges(file_b);"
    ).unwrap();
    conn
}

#[test]
fn test_co_change_normalize_record_session_and_predict() {
    assert_eq!(normalize_file_pair("src/b.rs", "src/a.rs"), Some(("src/a.rs".into(), "src/b.rs".into())));
    assert_eq!(normalize_file_pair("src/a.rs", "src/b.rs"), Some(("src/a.rs".into(), "src/b.rs".into())));
    assert_eq!(normalize_file_pair("\\src\\a.rs", "/src/b.rs"), Some(("src/a.rs".into(), "src/b.rs".into())));
    assert_eq!(normalize_file_pair("src/a.rs", "src/a.rs"), None);
    assert_eq!(normalize_file_pair("", "src/a.rs"), None);

    let conn = setup_test_db();
    assert!(record_co_change(&conn, "src/auth.rs", "tests/auth_tests.rs").unwrap());
    assert!(record_co_change(&conn, "tests/auth_tests.rs", "src/auth.rs").unwrap());
    let (count, conf): (usize, f64) = conn.query_row(
        "SELECT co_change_count, confidence FROM co_change_edges WHERE file_a = 'src/auth.rs' AND file_b = 'tests/auth_tests.rs'",
        [],
        |r| Ok((r.get::<_, i64>(0)? as usize, r.get(1)?)),
    ).unwrap();
    assert_eq!(count, 2);
    assert!((conf - 0.7).abs() < 1e-4);

    let session_files = vec!["src/model.rs".to_string(), "src/service.rs".to_string(), "tests/service_tests.rs".to_string()];
    assert_eq!(record_session_co_changes(&conn, &session_files).unwrap(), 3);

    record_co_change(&conn, "src/handler.rs", "tests/handler_tests.rs").unwrap();
    record_co_change(&conn, "src/handler.rs", "tests/handler_tests.rs").unwrap();
    let warnings = predict_coupled_files(&conn, &["src/handler.rs".to_string()], 1, 0.5).unwrap();
    assert_eq!(warnings.len(), 1);
    assert_eq!((warnings[0].file.as_str(), warnings[0].coupled_with.as_str(), warnings[0].co_change_count), ("tests/handler_tests.rs", "src/handler.rs", 2));
    assert!(predict_coupled_files(&conn, &["src/handler.rs".to_string(), "tests/handler_tests.rs".to_string()], 1, 0.5).unwrap().is_empty());
}
