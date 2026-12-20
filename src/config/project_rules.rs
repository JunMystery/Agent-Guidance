use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::schema::ToolRulesConfig;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static PROJECT_RULES_GEN: AtomicU64 = AtomicU64::new(1);

pub fn project_rules_generation() -> u64 {
    PROJECT_RULES_GEN.load(Ordering::Acquire)
}

pub const TOOL_RULES_FILE: &str = "tool_rules.toml";
pub const AGENT_CONTEXT_DIR: &str = ".agent-context";

pub fn get_project_rules_path(project_path: &Path) -> PathBuf {
    project_path.join(AGENT_CONTEXT_DIR).join(TOOL_RULES_FILE)
}

pub fn load_project_rules(project_path: &Path) -> Option<ToolRulesConfig> {
    let path = get_project_rules_path(project_path);
    if !path.is_file() {
        return None;
    }
    let content = match fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("Failed to read project rules {}: {}", path.display(), e);
            return None;
        }
    };
    match toml::from_str::<ToolRulesConfig>(&content) {
        Ok(cfg) => Some(cfg),
        Err(e) => {
            tracing::warn!("Ignoring invalid project rules {}: {}", path.display(), e);
            None
        }
    }
}

pub fn save_project_rules(project_path: &Path, config: &ToolRulesConfig) -> Result<()> {
    let dir = project_path.join(AGENT_CONTEXT_DIR);
    if !dir.exists() {
        fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create directory: {}", dir.display()))?;
    }
    let path = dir.join(TOOL_RULES_FILE);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!("{}.{}.{}.tmp", TOOL_RULES_FILE, std::process::id(), seq));
    let toml_str = toml::to_string_pretty(config)
        .context("Failed to serialize project tool rules to TOML")?;
    fs::write(&tmp_path, toml_str)
        .with_context(|| format!("Failed to write temp project rules: {}", tmp_path.display()))?;
    fs::rename(&tmp_path, &path)
        .with_context(|| format!("Failed to commit project rules: {}", path.display()))?;
    PROJECT_RULES_GEN.fetch_add(1, Ordering::Release);
    Ok(())
}

pub fn delete_project_rules(project_path: &Path) -> Result<bool> {
    let path = get_project_rules_path(project_path);
    if path.is_file() {
        fs::remove_file(&path)
            .with_context(|| format!("Failed to delete project rules: {}", path.display()))?;
        PROJECT_RULES_GEN.fetch_add(1, Ordering::Release);
        Ok(true)
    } else {
        Ok(false)
    }
}
