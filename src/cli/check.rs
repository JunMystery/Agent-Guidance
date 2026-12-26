//! Standalone project-adaptive AST quality, cohesion & test-safety CI guard (`agent-guidance --check`).

use anyhow::Result;
use std::path::Path;

use crate::context::ast::{analyze_file_path_for_project, analyze_safety_path};
use crate::context::db::CodeGraphDb;
use crate::context::quality::config::{is_ignored_arch_path, load_project_config};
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
    let ignore_dirs = load_project_config(proj_path).effective_arch_ignore_dirs();
    let entries = scan_project(proj_path, 8);
    let mut blockers = Vec::new();
    let mut advisories = Vec::new();

    for entry in entries {
        if entry.file_type != "file" {
            continue;
        }
        let rel = entry.path.replace('\\', "/");
        if is_ignored_arch_path(&rel, &ignore_dirs)
            || crate::mcp::tools::gate_exemptions::is_exempt_from_loc_limit(&rel)
        {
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
            advisories.push(format!("[{}]\n{}", rel, adv));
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

    #[test]
    fn test_run_quality_check_skips_ignored_skills_dir() {
        let dir = std::env::temp_dir().join(format!(
            "ag_cli_check_ignore_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("skills/vendor")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let deep_fn = "pub fn deep(x: i32) -> i32 {\n    if x > 0 {\n        if x > 1 {\n            if x > 2 {\n                if x > 3 {\n                    if x > 4 {\n                        return 5;\n                    }\n                }\n            }\n        }\n    }\n    0\n}\n";
        std::fs::write(dir.join("skills/vendor/script.rs"), deep_fn).unwrap();
        std::fs::write(dir.join("src/lib.rs"), deep_fn).unwrap();

        let (blockers, advisories) = run_quality_check(&dir);
        assert!(blockers.is_empty());
        assert!(advisories.iter().any(|a| a.contains("src/lib.rs")), "expected src/lib.rs advisory, got: {advisories:?}");
        assert!(!advisories.iter().any(|a| a.contains("skills/")), "skills/ should be ignored, got: {advisories:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
