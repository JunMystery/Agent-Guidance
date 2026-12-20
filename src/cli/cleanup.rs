use anyhow::Result;

#[cfg(test)]
fn parse_retention_days(args: &[String]) -> i64 {
    args.iter()
        .position(|a| a == "--retention-days")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(crate::mcp::db::cleanup::DEFAULT_RETENTION_DAYS)
        .max(1)
}

fn parse_retention_days_strict(args: &[String]) -> Result<i64> {
    match super::flag_value(args, &["--retention-days"])? {
        Some(raw) => raw
            .parse::<i64>()
            .map(|v| v.max(1))
            .map_err(|e| anyhow::anyhow!("Invalid --retention-days '{}': {}", raw, e)),
        None => Ok(crate::mcp::db::cleanup::DEFAULT_RETENTION_DAYS),
    }
}

pub fn handle_cleanup(args: &[String]) -> Result<bool> {
    let db_path = crate::mcp::db::get_db_path();

    let retention = parse_retention_days_strict(args)?;

    let conn = rusqlite::Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_FULL_MUTEX,
    )?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));

    let summary = crate::mcp::db::run_auto_cleanup(&conn, retention)?;
    let db_bytes = crate::mcp::db::get_db_size_bytes();

    let proj_path = super::project_flag(args)?;
    let pruned_snaps = if proj_path.exists() {
        crate::mcp::snapshots::cleanup_stale_snapshots(&proj_path, retention, 20)
    } else {
        0
    };

    println!("[OK] Auto-Cleanup & Database Vacuum Completed:");
    println!("  - Tool calls pruned: {}", summary.tool_calls_pruned);
    println!("  - Skill loads pruned: {}", summary.skill_loads_pruned);
    println!("  - Queries pruned: {}", summary.embed_queries_pruned + summary.llm_queries_pruned);
    println!("  - Daily summaries pruned: {}", summary.daily_summaries_pruned);
    println!("  - Dead projects pruned: {}", summary.dead_projects_pruned);
    if pruned_snaps > 0 {
        println!("  - Stale project snapshots pruned: {}", pruned_snaps);
    }
    if summary.lru_tool_calls_pruned > 0 {
        println!("  - LRU cap pruned: {}", summary.lru_tool_calls_pruned);
    }
    println!("  - Current DB size on disk: {:.2} MB", db_bytes as f64 / (1024.0 * 1024.0));
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{parse_retention_days, parse_retention_days_strict};

    #[test]
    fn test_parse_retention_days_clamping_and_strict_errors() {
        for (raw, expected) in [("0", 1), ("-10", 1), ("14", 14)] {
            let args = vec!["--retention-days".to_string(), raw.to_string()];
            assert_eq!(parse_retention_days(&args), expected, "raw={raw}");
        }

        assert!(parse_retention_days_strict(&["--retention-days".to_string()]).is_err());
        assert!(parse_retention_days_strict(&["--retention-days".to_string(), "--project".to_string()]).is_err());
        assert!(parse_retention_days_strict(&["--retention-days".to_string(), "abc".to_string()]).is_err());
        assert_eq!(
            parse_retention_days_strict(&["--retention-days".to_string(), "-5".to_string()]).unwrap(),
            1
        );
    }
}
