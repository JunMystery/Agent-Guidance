//! Project `.agent-guidance.toml` config parser, glob matcher, and calibration cache.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

use super::QualityThresholds;

pub const PROJECT_CONFIG_FILE: &str = ".agent-guidance.toml";
const QUALITY_CACHE_FILE: &str = "quality_profile.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectQualityFileConfig {
    pub quality: QualitySectionConfig,
    pub read: ReadSectionConfig,
    pub ml: MlSectionConfig,
    pub exclusions: ExclusionsSectionConfig,
    pub workflow: WorkflowSectionConfig,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ExclusionsSectionConfig {
    /// Top-level or relative directory prefixes ignored during architecture/GraphRAG community building.
    /// When empty, defaults to excluding top-level `skills/` asset catalogs.
    pub ignore_dirs: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkflowSectionConfig {
    /// Maximum consecutive fix attempts before circuit breaker resets to Ask_Revise (default: 3).
    pub max_fix_attempts: Option<u32>,
    /// Maximum distinct verification/fix failures before circuit breaker resets to Ask_Revise (default: 5).
    pub max_distinct_failures: Option<u32>,
    /// Require critique and cross-feature impact sections when approving a plan artifact (default: true).
    pub require_plan_critique: Option<bool>,
    /// Require all checklist items in the approved plan artifact to be completed before Proposal/Review (default: true).
    pub require_plan_completion: Option<bool>,
    /// Opt-in: block creating new files matching existing abstractions until at least one candidate is inspected (default: false — advisory reminder only).
    pub require_reuse_justification: Option<bool>,
}

impl ProjectQualityFileConfig {
    pub fn effective_arch_ignore_dirs(&self) -> Vec<String> {
        if !self.exclusions.ignore_dirs.is_empty() {
            return self
                .exclusions
                .ignore_dirs
                .iter()
                .map(|d| d.trim().replace('\\', "/").trim_matches('/').to_ascii_lowercase())
                .filter(|d| !d.is_empty())
                .collect();
        }
        vec!["skills".to_string()]
    }

    pub fn effective_max_fix_attempts(&self) -> u32 {
        self.workflow.max_fix_attempts.unwrap_or(3).clamp(1, 10)
    }

    pub fn effective_max_distinct_failures(&self) -> u32 {
        if let Some(v) = self.workflow.max_distinct_failures {
            v.clamp(1, 20)
        } else if let Some(m) = self.workflow.max_fix_attempts {
            m.clamp(1, 20)
        } else {
            5
        }
    }

    pub fn effective_require_plan_critique(&self) -> bool {
        self.workflow.require_plan_critique.unwrap_or(true)
    }

    pub fn effective_require_plan_completion(&self) -> bool {
        self.workflow.require_plan_completion.unwrap_or(true)
    }

    pub fn effective_require_reuse_justification(&self) -> bool {
        self.workflow.require_reuse_justification.unwrap_or(false)
    }
}

pub fn is_ignored_arch_path(rel_path: &str, ignore_dirs: &[String]) -> bool {
    let norm = super::normalize_rel_path(rel_path).to_ascii_lowercase();
    ignore_dirs.iter().any(|dir| {
        let d = dir.trim().replace('\\', "/").trim_matches('/').to_ascii_lowercase();
        !d.is_empty() && (norm == d || norm.starts_with(&format!("{}/", d)))
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MlSectionConfig {
    pub code_embedding_path: Option<String>,
    pub code_embedding_repo: Option<String>,
    pub code_embedding_prefix: Option<bool>,
    pub code_embedding_pooling: Option<String>,
    pub code_embedding_max_length: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThresholdOverrides {
    pub soft_file_loc: Option<usize>,
    pub extreme_file_loc: Option<usize>,
    pub max_fn_loc: Option<usize>,
    pub max_cyclomatic: Option<usize>,
    pub max_cognitive: Option<usize>,
    pub max_nesting: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobThresholdOverride {
    pub glob: String,
    #[serde(flatten)]
    pub thresholds: ThresholdOverrides,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QualitySectionConfig {
    pub soft_file_loc: Option<usize>,
    pub extreme_file_loc: Option<usize>,
    pub max_fn_loc: Option<usize>,
    pub max_cyclomatic: Option<usize>,
    pub max_cognitive: Option<usize>,
    pub max_nesting: Option<usize>,
    pub roles: HashMap<String, ThresholdOverrides>,
    pub overrides: Vec<GlobThresholdOverride>,
}

impl QualitySectionConfig {
    pub fn as_overrides(&self) -> ThresholdOverrides {
        ThresholdOverrides {
            soft_file_loc: self.soft_file_loc,
            extreme_file_loc: self.extreme_file_loc,
            max_fn_loc: self.max_fn_loc,
            max_cyclomatic: self.max_cyclomatic,
            max_cognitive: self.max_cognitive,
            max_nesting: self.max_nesting,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadSectionConfig {
    pub default_read_cap: Option<usize>,
    pub max_symbol_read_cap: Option<usize>,
    pub cluster_line_budget: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedCalibration {
    pub db_file_count: usize,
    pub db_max_indexed_at: i64,
    pub config_mtime_secs: u64,
    pub soft_file_loc: usize,
    pub max_fn_loc: usize,
    pub indexed_source_files: usize,
    pub calibrated: bool,
    pub source_label: String,
    pub top_source_dirs: Vec<String>,
}

pub fn load_project_config(proj_path: &Path) -> ProjectQualityFileConfig {
    let path = proj_path.join(PROJECT_CONFIG_FILE);
    if !path.is_file() {
        return ProjectQualityFileConfig::default();
    }
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return ProjectQualityFileConfig::default();
    };
    match toml::from_str::<ProjectQualityFileConfig>(&raw) {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::warn!("Failed to parse {:?}: {} (using defaults)", path, e);
            ProjectQualityFileConfig::default()
        }
    }
}

pub fn config_mtime_secs(proj_path: &Path) -> u64 {
    let path = proj_path.join(PROJECT_CONFIG_FILE);
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn apply_threshold_overrides(target: &mut QualityThresholds, ov: &ThresholdOverrides) -> bool {
    let mut changed = false;
    if let Some(v) = ov.soft_file_loc { target.soft_file_loc = v; changed = true; }
    if let Some(v) = ov.extreme_file_loc { target.extreme_file_loc = v; changed = true; }
    if let Some(v) = ov.max_fn_loc { target.max_fn_loc = v; changed = true; }
    if let Some(v) = ov.max_cyclomatic { target.max_cyclomatic = v; changed = true; }
    if let Some(v) = ov.max_cognitive { target.max_cognitive = v; changed = true; }
    if let Some(v) = ov.max_nesting { target.max_nesting = v; changed = true; }
    changed
}

pub fn load_cached_calibration(
    proj_path: &Path,
    db_stamp: Option<(usize, i64)>,
    config_mtime_secs: u64,
) -> Option<CachedCalibration> {
    let path = proj_path.join(".agent-context").join(QUALITY_CACHE_FILE);
    let raw = std::fs::read_to_string(path).ok()?;
    let cached: CachedCalibration = serde_json::from_str(&raw).ok()?;
    match db_stamp {
        Some((db_file_count, db_max_indexed_at)) => (cached.config_mtime_secs == config_mtime_secs
            && cached.db_file_count == db_file_count
            && cached.db_max_indexed_at == db_max_indexed_at)
            .then_some(cached),
        None => {
            let has_db_file = proj_path.join(".agent-context").join("code_graph.db").is_file();
            if has_db_file {
                Some(cached)
            } else {
                (cached.config_mtime_secs == config_mtime_secs && cached.db_file_count == 0)
                    .then_some(cached)
            }
        }
    }
}

pub fn save_cached_calibration(proj_path: &Path, cached: &CachedCalibration) -> Result<(), String> {
    let path = proj_path.join(".agent-context").join(QUALITY_CACHE_FILE);
    let bytes = serde_json::to_vec_pretty(cached).map_err(|e| e.to_string())?;
    crate::mcp::state::persistence::atomic_write_file(&path, &bytes).map_err(|e| e.to_string())
}

/// Segment-aware glob matching supporting `*`, `**`, and `?` on `/` paths in O(P * S) time.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let p_clean = super::normalize_rel_path(pattern);
    let s_clean = super::normalize_rel_path(path);
    if p_clean.is_empty() {
        return false;
    }
    let tokens = tokenize_glob(&p_clean);
    let s: Vec<char> = s_clean.chars().collect();
    let m = s.len();
    let mut cur = vec![false; m + 1];
    cur[0] = true;

    for tok in tokens {
        let mut next = vec![false; m + 1];
        match tok {
            GlobToken::DoubleStarSlash => {
                let mut active = false;
                for j in 0..=m {
                    if cur[j] {
                        active = true;
                        next[j] = true;
                    }
                    if active && j < m && s[j] == '/' {
                        next[j + 1] = true;
                    }
                }
            }
            GlobToken::DoubleStar => {
                let mut active = false;
                for j in 0..=m {
                    if cur[j] {
                        active = true;
                    }
                    if active {
                        next[j] = true;
                    }
                }
            }
            GlobToken::Star => {
                for j in 0..=m {
                    if cur[j] {
                        next[j] = true;
                    }
                    if next[j] && j < m && s[j] != '/' {
                        next[j + 1] = true;
                    }
                }
            }
            GlobToken::Question => {
                for j in 0..m {
                    if cur[j] && s[j] != '/' {
                        next[j + 1] = true;
                    }
                }
            }
            GlobToken::Char(c) => {
                for j in 0..m {
                    if cur[j] && s[j] == c {
                        next[j + 1] = true;
                    }
                }
            }
        }
        cur = next;
    }

    cur[m]
}

enum GlobToken {
    DoubleStarSlash,
    DoubleStar,
    Star,
    Question,
    Char(char),
}

fn tokenize_glob(pattern: &str) -> Vec<GlobToken> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            while i + 1 < chars.len() && chars[i + 1] == '*' {
                i += 1;
            }
            if i + 1 < chars.len() && chars[i + 1] == '/' {
                tokens.push(GlobToken::DoubleStarSlash);
                i += 2;
            } else {
                tokens.push(GlobToken::DoubleStar);
                i += 1;
            }
        } else if chars[i] == '*' {
            tokens.push(GlobToken::Star);
            i += 1;
        } else if chars[i] == '?' {
            tokens.push(GlobToken::Question);
            i += 1;
        } else {
            tokens.push(GlobToken::Char(chars[i]));
            i += 1;
        }
    }
    tokens
}
