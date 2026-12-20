use super::cache::ensure_cache_tables;
use rusqlite::Connection;

#[test]
fn test_sqlite_cache_table_creation() {
    let conn = Connection::open_in_memory().unwrap();
    ensure_cache_tables(&conn).unwrap();

    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name='remote_skill_cache'")
        .unwrap();
    let exists = stmt.exists([]).unwrap();
    assert!(exists);
}
