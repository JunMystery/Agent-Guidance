use super::*;
use rusqlite::Connection;

fn setup_test_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE tool_calls (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tool_name TEXT NOT NULL,
            operation TEXT,
            started_at INTEGER NOT NULL,
            duration_ms INTEGER,
            tokens_original INTEGER DEFAULT 0,
            tokens_optimized INTEGER DEFAULT 0,
            error_message TEXT,
            project_path TEXT,
            target TEXT
        );
        CREATE TABLE skill_loads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            skill_id TEXT NOT NULL,
            loaded_at INTEGER NOT NULL
        );
        CREATE TABLE embed_queries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            query_text TEXT NOT NULL,
            queried_at INTEGER NOT NULL
        );
        CREATE TABLE dashboard_daily_rollups (
            day TEXT NOT NULL,
            project_path TEXT NOT NULL,
            tool_name TEXT NOT NULL,
            operation TEXT NOT NULL,
            phase TEXT NOT NULL,
            calls INTEGER NOT NULL DEFAULT 0,
            tokens_original INTEGER NOT NULL DEFAULT 0,
            tokens_optimized INTEGER NOT NULL DEFAULT 0,
            total_duration_ms INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (day, project_path, tool_name, operation, phase)
        );
        CREATE TABLE daily_skill_rollups (
            day TEXT NOT NULL,
            project_path TEXT NOT NULL,
            skill_id TEXT NOT NULL,
            calls INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (day, project_path, skill_id)
        );"
    ).unwrap();
    conn
}

#[test]
fn test_stats_aggregates_hourly_phase_gov_and_timeframe_summary() {
    let conn = setup_test_db();
    let now = 1773187200;
    conn.execute(
        "INSERT INTO tool_calls (tool_name, operation, started_at, duration_ms, tokens_original, tokens_optimized, project_path)
         VALUES ('project_context', 'read', ?1, 120, 1000, 200, 'test_proj')",
        [now],
    ).unwrap();
    conn.execute("INSERT INTO tool_calls (tool_name, operation, started_at, target) VALUES ('task_pipeline', 'plan', ?1, '')", [now]).unwrap();
    conn.execute("INSERT INTO tool_calls (tool_name, operation, started_at, target) VALUES ('task_pipeline', 'debug', ?1, '')", [now]).unwrap();
    conn.execute("INSERT INTO tool_calls (tool_name, operation, started_at, target) VALUES ('workflow_gate', 'authorize_edit', ?1, 'src/main.rs')", [now]).unwrap();
    conn.execute("INSERT INTO tool_calls (tool_name, operation, started_at, target) VALUES ('guidance', 'verify', ?1, '')", [now]).unwrap();
    conn.execute("INSERT INTO tool_calls (tool_name, operation, started_at, target) VALUES ('workflow_gate', 'advance', ?1, 'Review')", [now]).unwrap();
    conn.execute(
        "INSERT INTO dashboard_daily_rollups (day, project_path, tool_name, operation, phase, calls, tokens_original, tokens_optimized, total_duration_ms)
         VALUES ('2026-03-01', 'test_proj', 'project_context', 'read', 'build', 2, 2000, 400, 200)",
        [],
    ).unwrap();

    // Hourly savings
    let res = crate::dashboard::stats_chart_query::query_adaptive_savings(&conn, now, "past_24h", false, "", "");
    assert_eq!(res.len(), 24);
    let last = &res[23];
    assert_eq!((last["is_current"].as_bool(), last["calls"].as_i64(), last["avg_duration_ms"].as_i64(), last["tokens_optimized"].as_i64(), last["optimized"].as_i64()), (Some(true), Some(6), Some(120), Some(200), Some(200)));
    assert!(last["timestamp"].is_number());
    assert_eq!((res[0]["is_current"].as_bool(), res[0]["calls"].as_i64()), (Some(false), Some(0)));

    // Phase and gov lifecycle cadence (day 2026-03-01 is before cutoff = now - 3600)
    let (phases, gov) = query_phase_and_gov(&conn, now - 3600, false, "", "");
    assert_eq!((phases["plan"].as_i64(), phases["fix"].as_i64(), phases["build"].as_i64(), phases["test"].as_i64(), phases["review"].as_i64()), (Some(1), Some(1), Some(1), Some(1), Some(1)));
    assert_eq!((gov["edits_authorized"].as_i64(), gov["verifications_passed"].as_i64(), gov["stages_transitioned"].as_i64()), (Some(1), Some(1), Some(1)));

    // Timeframe summary precision (6 raw + 2 rollup = 8 calls)
    let summary = query_timeframe_summary(&conn, 0, false, "", "");
    assert_eq!((summary["tool_calls"].as_i64(), summary["tokens_original"].as_i64(), summary["tokens_optimized"].as_i64(), summary["token_savings"].as_i64()), (Some(8), Some(3000), Some(600), Some(2400)));
}
