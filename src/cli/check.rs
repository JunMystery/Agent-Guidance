//! Standalone project-adaptive AST quality, cohesion & test-safety CI guard (`agent-guidance --check`).

use anyhow::Result;
use std::path::Path;

use crate::context::ast::{analyze_file_path_for_project, analyze_safety_path};
use crate::context::db::CodeGraphDb;
use crate::context::scanner::scan_project;

pub fn handle_check(args: &[String]) -> Result<bool> {
    let proj_path = super::project_flag(args)?;
    let strict = args.contains(&"--strict".to_string());

    let (blockers, advisories) = run_quality_check(&proj_path);
    println!("Agent Guidance Quality Check — {}", proj_path.display());
    println!("  Blocking findings: {}", blockers.len());
    println!("  Soft advisories:   {}", advisories.len());

    for b in &blockers {
        println!("{}", b);
    }
    for a in advisories.iter().take(20) {
        println!("{}", a);
    }
    if advisories.len() > 20 {
        println!("  ...and {} more advisory item(s).", advisories.len() - 20);
    }

    if !blockers.is_empty() || (strict && !advisories.is_empty()) {
        anyhow::bail!("Quality check failed with {} blocker(s) and {} advisory item(s)", blockers.len(), advisories.len());
    }
    Ok(true)
}

pub(crate) fn run_quality_check(proj_path: &Path) -> (Vec<String>, Vec<String>) {
    let db_path = proj_path.join(".agent-context").join("code_graph.db");
    let db = db_path
        .is_file()
        .then(|| CodeGraphDb::open_read_only(&db_path).ok())
        .flatten();
    let entries = scan_project(proj_path, 8);
    let mut blockers = Vec::new();
    let mut advisories = Vec::new();

    for entry in entries {
        if entry.file_type != "file" {
            continue;
        }
        let rel = entry.path.replace('\\', "/");
        if crate::mcp::tools::gate_exemptions::is_exempt_from_loc_limit(&rel) {
            continue;
        }
        let full = proj_path.join(&rel);
        if let Some(report) = analyze_safety_path(&full, &rel) {
            if let Some(blk) = report.format_blockers(&rel) {
                blockers.push(blk);
            }
            if let Some(adv) = report.format_advisories(&rel) {
                advisories.push(adv);
            }
        }
        if let Some(q) = analyze_file_path_for_project(proj_path, &full, &rel, db.as_ref(), "Auto")
            && let Some(adv) = q.format_advisory(&rel)
        {
            advisories.push(adv);
        }
    }
    (blockers, advisories)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_run_quality_check_on_clean_temp_project() {
        let dir = std::env::temp_dir().join(format!("ag_cli_check_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "pub fn ok() -> i32 { 1 }\n").unwrap();

        let (blockers, _) = run_quality_check(&dir);
        assert!(blockers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
