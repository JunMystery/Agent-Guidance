//! Protocol rule drift checker & synchronizer (`agent-guidance --sync-rules`).

use anyhow::Result;
use std::path::Path;

pub fn handle_sync_rules(args: &[String]) -> Result<bool> {
    let proj_path = super::project_flag(args)?;
    let check_only = args.contains(&"--check".to_string());

    let agents = proj_path.join("AGENTS.md");
    if !agents.is_file() {
        println!("[INFO] No AGENTS.md found in {}", proj_path.display());
        return Ok(true);
    }
    let canonical = std::fs::read_to_string(&agents)?;
    let mut drifted_targets = Vec::new();
    for (rel, header) in [
        ("GEMINI.md", "# MANDATORY AGENT EXECUTION PROTOCOL (GEMINI / ANTIGRAVITY)"),
        ("CLAUDE.md", "# MANDATORY AGENT EXECUTION PROTOCOL (CLAUDE CODE)"),
    ] {
        let target = proj_path.join(rel);
        if target.is_file() && check_or_sync_pair(&canonical, &target, header, check_only)? {
            drifted_targets.push(rel);
        }
    }
    if !drifted_targets.is_empty() {
        if check_only {
            anyhow::bail!("Rule drift detected in: {}", drifted_targets.join(", "));
        }
        println!("[OK] Synced {} from AGENTS.md.", drifted_targets.join(", "));
    } else {
        println!("[OK] Protocol rule files are in sync with AGENTS.md.");
    }
    Ok(true)
}

fn replace_protocol_header(canonical_agents_md: &str, target_header: &str) -> String {
    let prefix = "# MANDATORY AGENT EXECUTION PROTOCOL";
    if let Some(pos) = canonical_agents_md.find(prefix) {
        let line_end = canonical_agents_md[pos..]
            .find('\n')
            .map(|offset| {
                let raw_end = pos + offset;
                if raw_end > pos && canonical_agents_md.as_bytes()[raw_end - 1] == b'\r' {
                    raw_end - 1
                } else {
                    raw_end
                }
            })
            .unwrap_or(canonical_agents_md.len());
        let mut out = String::with_capacity(canonical_agents_md.len() + target_header.len());
        out.push_str(&canonical_agents_md[..pos]);
        out.push_str(target_header);
        out.push_str(&canonical_agents_md[line_end..]);
        out
    } else {
        canonical_agents_md.to_string()
    }
}

pub(crate) fn check_or_sync_pair(
    canonical_agents_md: &str,
    target_path: &Path,
    target_header: &str,
    check_only: bool,
) -> Result<bool> {
    let normalized_body = replace_protocol_header(canonical_agents_md, target_header);
    let existing = std::fs::read_to_string(target_path)
        .map_err(|e| anyhow::anyhow!("Failed to read '{}': {}", target_path.display(), e))?;
    if existing.replace("\r\n", "\n").trim() == normalized_body.replace("\r\n", "\n").trim() {
        return Ok(false);
    }
    if !check_only {
        crate::mcp::state::persistence::atomic_write_file(target_path, normalized_body.as_bytes())?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rule_sync_drift_header_replace_and_read_error() {
        let dir = std::env::temp_dir().join(format!("ag_sync_rules_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gemini = dir.join("GEMINI.md");
        let canonical = "# MANDATORY AGENT EXECUTION PROTOCOL\n\n1. Rule one.\n";
        std::fs::write(&gemini, "stale rules").unwrap();

        let header = "# MANDATORY AGENT EXECUTION PROTOCOL (GEMINI / ANTIGRAVITY)";
        assert!(check_or_sync_pair(canonical, &gemini, header, true).unwrap());
        assert!(check_or_sync_pair(canonical, &gemini, header, false).unwrap());
        assert!(!check_or_sync_pair(canonical, &gemini, header, true).unwrap());

        let codex = "# MANDATORY AGENT EXECUTION PROTOCOL (CODEX)\r\n\r\n1. Rule.\r\n";
        let out = replace_protocol_header(codex, header);
        assert!(out.starts_with("# MANDATORY AGENT EXECUTION PROTOCOL (GEMINI / ANTIGRAVITY)\r\n"));
        assert!(!out.contains("(CODEX)"));

        let missing = dir.join("missing").join("GEMINI.md");
        assert!(check_or_sync_pair("# MANDATORY AGENT EXECUTION PROTOCOL\n", &missing, "# H", true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
