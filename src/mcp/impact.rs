use std::fs;
use std::path::Path;
use tracing::info;

use crate::context::db::CodeGraphDb;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone)]
pub struct RiskAssessment {
    pub risk_level: RiskLevel,
    pub dependent_count: usize,
    pub dependent_files: Vec<String>,
    pub warning: Option<String>,
}

/// Assess the architectural modification risk of a target file using CodeGraphDb.
/// - Low Risk: < 3 dependencies
/// - Medium Risk: 3 to 8 dependencies
/// - High Risk (Critical Hub): > 8 dependencies
pub fn assess_file_risk(proj_path: &Path, rel_path: &str) -> RiskAssessment {
    let db_path = proj_path.join(".agent-context").join("code_graph.db");
    let db_opt = if db_path.exists() {
        CodeGraphDb::open_read_only(&db_path).ok()
    } else {
        None
    };
    assess_file_risk_with_db(rel_path, db_opt.as_ref())
}

pub fn assess_file_risk_with_db(rel_path: &str, db_opt: Option<&CodeGraphDb>) -> RiskAssessment {
    let clean_rel = rel_path
        .trim()
        .trim_start_matches("./")
        .trim_start_matches(".\\")
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    if clean_rel.is_empty() {
        return RiskAssessment {
            risk_level: RiskLevel::Low,
            dependent_count: 0,
            dependent_files: Vec::new(),
            warning: None,
        };
    }

    if let Some(db) = db_opt {
        let count = db.count_incoming_dependencies(&clean_rel).unwrap_or(0);
        let files = if count >= 1 {
            db.get_incoming_dependent_files(&clean_rel, 10)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        if count > 8 {
            RiskAssessment {
                risk_level: RiskLevel::High,
                dependent_count: count,
                warning: Some(format!(
                    "CRITICAL HUB WARNING: File '{}' has {} incoming dependent modules (e.g. {}). Modifying this core file requires explicit justification and verification.",
                    clean_rel,
                    count,
                    if files.is_empty() { "—".to_string() } else { files.join(", ") }
                )),
                dependent_files: files,
            }
        } else if count >= 3 {
            RiskAssessment {
                risk_level: RiskLevel::Medium,
                dependent_count: count,
                warning: Some(format!(
                    "NOTICE: File '{}' is referenced by {} dependent modules ({}). Verify dependent files after editing.",
                    clean_rel,
                    count,
                    files.join(", ")
                )),
                dependent_files: files,
            }
        } else {
            RiskAssessment {
                risk_level: RiskLevel::Low,
                dependent_count: count,
                dependent_files: files,
                warning: None,
            }
        }
    } else {
        RiskAssessment {
            risk_level: RiskLevel::Low,
            dependent_count: 0,
            dependent_files: Vec::new(),
            warning: None,
        }
    }
}

/// Automatically ensures `.agent-context/` is added to `.gitignore` to prevent Git tracking of local metadata.
pub fn ensure_agent_context_gitignored(proj_path: &Path) {
    if !proj_path.exists() || !proj_path.is_dir() {
        return;
    }
    let gitignore_path = proj_path.join(".gitignore");
    if gitignore_path.exists() {
        if let Ok(content) = fs::read_to_string(&gitignore_path) {
            let already_ignored = content.lines().map(|l| l.trim()).any(|l| {
                matches!(
                    l,
                    ".agent-context"
                        | ".agent-context/"
                        | "/.agent-context"
                        | "/.agent-context/"
                        | ".agent-context/*"
                        | "/.agent-context/*"
                )
            });
            if !already_ignored {
                let mut updated = content;
                if !updated.ends_with('\n') && !updated.is_empty() {
                    updated.push('\n');
                }
                updated.push_str("\n# Agent Guidance local metadata & rollback snapshots\n.agent-context/\n");
                let _ = fs::write(&gitignore_path, updated);
                info!("Automatically added .agent-context/ to {:?}", gitignore_path);
            }
        }
    } else if proj_path.join(".git").exists() {
        let content = "# Agent Guidance local metadata & rollback snapshots\n.agent-context/\n";
        let _ = fs::write(&gitignore_path, content);
        info!("Created .gitignore with .agent-context/ in {:?}", proj_path);
    }
}

pub use super::snapshots::{
    create_file_snapshot,
    restore_session_snapshots,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ensure_agent_context_gitignored_append_and_create() {
        let base = std::env::temp_dir().join(format!("impact_gitignore_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let existing_dir = base.join("existing");
        let git_repo = base.join("git_repo");
        fs::create_dir_all(&existing_dir).unwrap();
        fs::create_dir_all(git_repo.join(".git")).unwrap();

        let gitignore = existing_dir.join(".gitignore");
        fs::write(&gitignore, "target/\n*.log\n").unwrap();
        ensure_agent_context_gitignored(&existing_dir);
        ensure_agent_context_gitignored(&existing_dir); // idempotent
        let content = fs::read_to_string(&gitignore).unwrap();
        assert!(content.contains("target/"));
        assert_eq!(content.matches(".agent-context/").count(), 1);

        ensure_agent_context_gitignored(&git_repo);
        let created = fs::read_to_string(git_repo.join(".gitignore")).unwrap();
        assert!(created.contains(".agent-context/"));

        let _ = fs::remove_dir_all(&base);
    }
}
