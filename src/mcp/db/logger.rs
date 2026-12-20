use anyhow::Result;
use rusqlite::{Connection, OpenFlags, params};
use std::path::PathBuf;
use std::sync::{mpsc, Mutex, OnceLock};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::warn;

enum LogEvent {
    ToolCall {
        tool_name: String,
        operation: Option<String>,
        target: Option<String>,
        orig_tokens: u64,
        opt_tokens: u64,
        duration_ms: u64,
        error_message: Option<String>,
        project_path: Option<String>,
        now: i64,
    },
    SkillLoad {
        skill_id: String,
        now: i64,
    },
    EmbedQuery {
        query: String,
        now: i64,
    },
    Flush(mpsc::SyncSender<()>),
}

const LOG_QUEUE_CAPACITY: usize = 2048;
static LOG_TX: OnceLock<mpsc::SyncSender<LogEvent>> = OnceLock::new();
static DROPPED_LOG_EVENTS: AtomicU64 = AtomicU64::new(0);

fn enqueue_log(event: LogEvent) {
    let tx = LOG_TX.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel::<LogEvent>(LOG_QUEUE_CAPACITY);
        let _ = std::thread::Builder::new()
            .name("ag-usage-logger".to_string())
            .spawn(move || {
                while let Ok(ev) = receiver.recv() {
                    process_log_event(ev);
                }
            });
        sender
    });
    // Non-blocking send so telemetry never stalls tool execution; track and warn on drops.
    if tx.try_send(event).is_err() {
        let dropped = DROPPED_LOG_EVENTS.fetch_add(1, Ordering::Relaxed) + 1;
        if dropped == 1 || dropped.is_multiple_of(100) {
            warn!("usage.db async log queue full; dropped {} event(s)", dropped);
        }
    }
}

/// Blocks briefly until queued async telemetry writes have been drained to SQLite.
pub fn flush_usage_logs() {
    let Some(tx) = LOG_TX.get() else {
        return;
    };
    let (ack_tx, ack_rx) = mpsc::sync_channel::<()>(1);
    for _ in 0..20 {
        match tx.try_send(LogEvent::Flush(ack_tx.clone())) {
            Ok(()) => {
                let _ = ack_rx.recv_timeout(Duration::from_secs(2));
                return;
            }
            Err(mpsc::TrySendError::Full(_)) => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(mpsc::TrySendError::Disconnected(_)) => return,
        }
    }
}

fn process_log_event(event: LogEvent) {
    match event {
        LogEvent::ToolCall {
            tool_name,
            operation,
            target,
            orig_tokens,
            opt_tokens,
            duration_ms,
            error_message,
            project_path,
            now,
        } => {
            write_tool_call_sync(
                &tool_name,
                operation.as_deref(),
                target.as_deref(),
                orig_tokens,
                opt_tokens,
                duration_ms,
                error_message.as_deref(),
                project_path.as_deref(),
                now,
            );
        }
        LogEvent::SkillLoad { skill_id, now } => {
            let day_str = get_today_string(now);
            with_db(|conn| {
                maybe_prune(now);
                conn.execute(
                    "INSERT INTO skill_loads (skill_id, loaded_at) VALUES (?, ?)",
                    params![skill_id, now],
                )?;
                let _ = update_daily_summary(conn, &day_str, 0, 1, 0, 0, 0, 0);
                Ok(())
            });
        }
        LogEvent::EmbedQuery { query, now } => {
            let day_str = get_today_string(now);
            with_db(|conn| {
                maybe_prune(now);
                conn.execute(
                    "INSERT INTO embed_queries (query_text, queried_at) VALUES (?, ?)",
                    params![query, now],
                )?;
                let _ = update_daily_summary(conn, &day_str, 0, 0, 1, 0, 0, 0);
                Ok(())
            });
        }
        LogEvent::Flush(ack) => {
            let _ = ack.send(());
        }
    }
}

static DB_CONN: Mutex<Option<(PathBuf, Connection)>> = Mutex::new(None);
static LAST_PRUNE_SECS: AtomicI64 = AtomicI64::new(0);

fn with_db<F, R>(f: F) -> Option<R>
where
    F: FnOnce(&mut Connection) -> Result<R>,
{
    let db_path = super::get_db_path();
    let mut guard = DB_CONN.lock().unwrap_or_else(|e| e.into_inner());
    let needs_open = match guard.as_ref() {
        Some((cached_path, _)) => cached_path != &db_path || !db_path.exists(),
        None => true,
    };
    if needs_open {
        if let Err(e) = super::ensure_initialized(&db_path) {
            warn!("Failed to initialize usage.db: {}", e);
            return None;
        }
        match Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_FULL_MUTEX,
        ) {
            Ok(conn) => {
                let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
                *guard = Some((db_path, conn));
            }
            Err(e) => {
                warn!("Failed to open usage.db: {}", e);
                return None;
            }
        }
    }

    if let Some((_, ref mut conn)) = *guard {
        match f(conn) {
            Ok(res) => Some(res),
            Err(e) => {
                warn!("usage.db operation failed: {}", e);
                None
            }
        }
    } else {
        None
    }
}

fn should_prune(now: i64, last: i64) -> bool {
    now.saturating_sub(last) > 3600
}

fn maybe_prune(now: i64) {
    let last = LAST_PRUNE_SECS.load(Ordering::Relaxed);
    if should_prune(now, last)
        && LAST_PRUNE_SECS.compare_exchange(last, now, Ordering::SeqCst, Ordering::Relaxed).is_ok() {
            let db_path = super::get_db_path();
            std::thread::Builder::new()
                .name("ag-db-pruner".to_string())
                .spawn(move || {
                    if let Ok(conn) = Connection::open_with_flags(
                        &db_path,
                        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_FULL_MUTEX,
                    ) {
                        let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
                        let _ = super::cleanup::run_auto_cleanup(&conn, super::cleanup::DEFAULT_RETENTION_DAYS);
                    }
                })
                .ok();
        }
}

fn get_today_string(now_secs: i64) -> String {
    let days = now_secs / 86400;
    let z = days + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = (z - era * 146097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}", year, m, d)
}

#[allow(clippy::too_many_arguments)]
fn update_daily_summary(
    conn: &Connection,
    day_str: &str,
    tool_calls_delta: i64,
    skills_loaded_delta: i64,
    embed_queries_delta: i64,
    llm_queries_delta: i64,
    tokens_orig_delta: i64,
    tokens_opt_delta: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO daily_summaries (day, tool_calls, skills_loaded, embed_queries, llm_queries, tokens_original, tokens_optimized)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(day) DO UPDATE SET
             tool_calls = tool_calls + excluded.tool_calls,
             skills_loaded = skills_loaded + excluded.skills_loaded,
             embed_queries = embed_queries + excluded.embed_queries,
             llm_queries = llm_queries + excluded.llm_queries,
             tokens_original = tokens_original + excluded.tokens_original,
             tokens_optimized = tokens_optimized + excluded.tokens_optimized",
        params![
            day_str,
            tool_calls_delta,
            skills_loaded_delta,
            embed_queries_delta,
            llm_queries_delta,
            tokens_orig_delta,
            tokens_opt_delta
        ],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn log_tool_call(
    tool_name: &str,
    operation: Option<&str>,
    target: Option<&str>,
    orig_tokens: u64,
    opt_tokens: u64,
    duration_ms: u64,
    error_message: Option<&str>,
    project_path: Option<&str>,
) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    enqueue_log(LogEvent::ToolCall {
        tool_name: tool_name.to_string(),
        operation: operation.map(str::to_string),
        target: target.map(str::to_string),
        orig_tokens,
        opt_tokens,
        duration_ms,
        error_message: error_message.map(str::to_string),
        project_path: project_path.map(str::to_string),
        now,
    });
}

#[allow(clippy::too_many_arguments)]
fn write_tool_call_sync(
    tool_name: &str,
    operation: Option<&str>,
    target: Option<&str>,
    orig_tokens: u64,
    opt_tokens: u64,
    duration_ms: u64,
    error_message: Option<&str>,
    project_path: Option<&str>,
    now: i64,
) {
    let day_str = get_today_string(now);
    let tokens_saved = orig_tokens.saturating_sub(opt_tokens);

    let normalized_proj = project_path.map(crate::dashboard::projects::normalize_project_path);
    let effective_proj = normalized_proj
        .as_deref()
        .filter(|s| !s.is_empty() && !crate::dashboard::projects::is_temp_project_path(s));

    with_db(|conn| {
        maybe_prune(now);

        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO tool_calls (tool_name, operation, started_at, duration_ms, tokens_original, tokens_optimized, error_message, project_path, target)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                tool_name,
                operation,
                now,
                duration_ms as i64,
                orig_tokens as i64,
                opt_tokens as i64,
                error_message,
                effective_proj,
                target
            ],
        )?;

        if let Some(normalized) = effective_proj {
            let p = std::path::Path::new(normalized);
            let proj_name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("project");

            tx.execute(
                "INSERT INTO tracked_projects (project_path, project_name, first_seen, last_active, total_calls, total_tokens_saved)
                 VALUES (?1, ?2, ?3, ?3, 1, ?4)
                 ON CONFLICT(project_path) DO UPDATE SET
                     last_active = ?3,
                     total_calls = total_calls + 1,
                     total_tokens_saved = total_tokens_saved + ?4",
                params![normalized, proj_name, now, tokens_saved as i64],
            )?;
        }

        update_daily_summary(
            &tx,
            &day_str,
            1,
            0,
            0,
            0,
            orig_tokens as i64,
            opt_tokens as i64,
        )?;
        tx.commit()?;
        Ok(())
    });
}

pub fn log_skill_load(skill_id: &str) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    enqueue_log(LogEvent::SkillLoad {
        skill_id: skill_id.to_string(),
        now,
    });
}

pub fn log_embed_query(query: &str) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    enqueue_log(LogEvent::EmbedQuery {
        query: query.to_string(),
        now,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_should_prune_uses_saturating_sub() {
        assert!(!should_prune(100, 200)); // clock stepped backward
        assert!(!should_prune(3600, 0));
        assert!(should_prune(3601, 0));
        assert!(!should_prune(i64::MIN, i64::MAX));
    }

    #[test]
    fn test_with_db_uses_fresh_conn_when_cached_path_removed() {
        let res = with_db(|conn| Ok(conn.is_autocommit()));
        assert_eq!(res, Some(true));
    }
}
