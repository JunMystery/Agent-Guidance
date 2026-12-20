use super::*;
use rusqlite::Connection;

fn setup_test_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE symbols (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            file_path TEXT NOT NULL,
            start_line INTEGER DEFAULT 1
        );
        CREATE TABLE symbol_edges (
            source_id TEXT NOT NULL,
            target_id TEXT NOT NULL,
            edge_type TEXT NOT NULL,
            PRIMARY KEY (source_id, target_id, edge_type)
        );"
    ).unwrap();
    conn
}

#[test]
fn test_detect_file_cycles_and_orphan_symbols() {
    // Cycle: A -> B -> C -> A
    let conn_cyc = setup_test_db();
    conn_cyc.execute_batch(
        "INSERT INTO symbols (id, name, kind, file_path) VALUES
            ('s_a', 'fn_a', 'function', 'src/a.rs'),
            ('s_b', 'fn_b', 'function', 'src/b.rs'),
            ('s_c', 'fn_c', 'function', 'src/c.rs');
         INSERT INTO symbol_edges (source_id, target_id, edge_type) VALUES
            ('s_a', 's_b', 'calls'), ('s_b', 's_c', 'calls'), ('s_c', 's_a', 'calls');"
    ).unwrap();
    assert_eq!(detect_file_cycles(&conn_cyc).unwrap(), vec![vec!["src/a.rs", "src/b.rs", "src/c.rs"]]);

    // DAG without cycle + orphan symbol
    let conn_dag = setup_test_db();
    conn_dag.execute_batch(
        "INSERT INTO symbols (id, name, kind, file_path, start_line) VALUES
            ('s_a', 'fn_a', 'function', 'src/a.rs', 10),
            ('s_b', 'fn_b', 'function', 'src/b.rs', 20),
            ('s_c', 'fn_c', 'function', 'src/c.rs', 30),
            ('s_orphan', 'dead_utility_function', 'function', 'src/legacy.rs', 35);
         INSERT INTO symbol_edges (source_id, target_id, edge_type) VALUES
            ('s_a', 's_b', 'calls'), ('s_b', 's_c', 'calls');"
    ).unwrap();
    assert!(detect_file_cycles(&conn_dag).unwrap().is_empty());
    let orphans = detect_orphan_symbols(&conn_dag, 10).unwrap();
    assert_eq!(orphans.len(), 1);
    assert_eq!((orphans[0].name.as_str(), orphans[0].file_path.as_str(), orphans[0].line), ("dead_utility_function", "src/legacy.rs", 35));
}
