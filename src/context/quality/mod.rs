//! Project-adaptive AST quality thresholds, read-budget policy, and repository topology inference.

use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::context::ast::AstLanguage;
use crate::context::db::CodeGraphDb;

pub mod calibration;
pub mod config;
pub mod topology;

#[cfg(test)]
mod tests;

pub const DEFAULT_READ_CAP: usize = 400;
pub const DEFAULT_MAX_SYMBOL_READ_CAP: usize = 800;
pub const DEFAULT_CLUSTER_LINE_BUDGET: usize = 1600;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReadBudgetConfig {
    pub default_read_cap: usize,
    pub max_symbol_read_cap: usize,
    pub cluster_line_budget: usize,
}

impl Default for ReadBudgetConfig {
    fn default() -> Self {
        Self {
            default_read_cap: DEFAULT_READ_CAP,
            max_symbol_read_cap: DEFAULT_MAX_SYMBOL_READ_CAP,
            cluster_line_budget: DEFAULT_CLUSTER_LINE_BUDGET,
        }
    }
}

impl ReadBudgetConfig {
    pub fn clamped(self) -> Self {
        let default_cap = self.default_read_cap.clamp(100, 1500);
        let max_sym = self.max_symbol_read_cap.clamp(default_cap, 2000);
        let cluster = self.cluster_line_budget.clamp(default_cap, 4000);
        Self {
            default_read_cap: default_cap,
            max_symbol_read_cap: max_sym,
            cluster_line_budget: cluster,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QualityThresholds {
    pub soft_file_loc: usize,
    pub extreme_file_loc: usize,
    pub max_fn_loc: usize,
    pub target_fn_min: usize,
    pub target_fn_max: usize,
    pub max_cyclomatic: usize,
    pub max_cognitive: usize,
    pub max_nesting: usize,
    pub source_label: String,
}

impl Default for QualityThresholds {
    fn default() -> Self {
        Self {
            soft_file_loc: 300,
            extreme_file_loc: 450,
            max_fn_loc: 60,
            target_fn_min: 15,
            target_fn_max: 40,
            max_cyclomatic: 10,
            max_cognitive: 15,
            max_nesting: 4,
            source_label: "default".to_string(),
        }
    }
}

impl QualityThresholds {
    pub fn normalize_derived(mut self) -> Self {
        self.soft_file_loc = self.soft_file_loc.clamp(120, 1500);
        self.extreme_file_loc = self.extreme_file_loc.max(self.soft_file_loc);
        self.max_fn_loc = self.max_fn_loc.clamp(25, 200);
        self.target_fn_max = ((self.max_fn_loc * 2) / 3).clamp(25, 60);
        self.target_fn_min = self.target_fn_min.min(self.target_fn_max);
        self.max_cyclomatic = self.max_cyclomatic.clamp(5, 40);
        self.max_cognitive = self.max_cognitive.clamp(8, 60);
        self.max_nesting = self.max_nesting.clamp(2, 10);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileRole {
    UiComponent,
    RouterOrDispatch,
    SchemaOrTypes,
    Entrypoint,
    ServiceOrLogic,
    Standard,
}

impl FileRole {
    pub fn as_config_key(&self) -> &'static str {
        match self {
            FileRole::UiComponent => "ui_component",
            FileRole::RouterOrDispatch => "router_or_dispatch",
            FileRole::SchemaOrTypes => "schema_or_types",
            FileRole::Entrypoint => "entrypoint",
            FileRole::ServiceOrLogic => "service_or_logic",
            FileRole::Standard => "standard",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            FileRole::UiComponent => "UiComponent",
            FileRole::RouterOrDispatch => "RouterOrDispatch",
            FileRole::SchemaOrTypes => "SchemaOrTypes",
            FileRole::Entrypoint => "Entrypoint",
            FileRole::ServiceOrLogic => "ServiceOrLogic",
            FileRole::Standard => "Standard",
        }
    }

    pub fn loc_multiplier_pct(&self) -> usize {
        match self {
            FileRole::UiComponent => 125,
            FileRole::RouterOrDispatch => 115,
            FileRole::SchemaOrTypes => 130,
            FileRole::Entrypoint => 110,
            FileRole::ServiceOrLogic | FileRole::Standard => 100,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectQualityProfile {
    pub base: QualityThresholds,
    pub read_budget: ReadBudgetConfig,
    pub indexed_source_files: usize,
    pub calibrated: bool,
    pub top_source_dirs: Vec<String>,
    pub config_overrides: config::ProjectQualityFileConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitRecommendation {
    pub parent_dir: String,
    pub sibling_style: String,
    pub suggested_target_pattern: String,
    pub community_hint: Option<String>,
}

pub(crate) fn normalize_rel_path(rel_path: &str) -> String {
    let mut s = rel_path.trim().replace('\\', "/");
    while let Some(stripped) = s.strip_prefix("./") {
        s = stripped.to_string();
    }
    s.trim_start_matches('/').to_string()
}

pub fn classify_file_role(rel_path: &str, lang: AstLanguage) -> FileRole {
    let norm = normalize_rel_path(rel_path).to_lowercase();
    let file_name = Path::new(&norm).file_name().and_then(|n| n.to_str()).unwrap_or("");
    let stem = Path::new(&norm).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let segments: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    let dir_segments = &segments[..segments.len().saturating_sub(1)];

    if matches!(lang, AstLanguage::Tsx | AstLanguage::Vue | AstLanguage::Svelte | AstLanguage::Astro)
        || norm.ends_with(".jsx")
        || dir_segments.iter().any(|s| matches!(*s, "components" | "views" | "screens" | "pages" | "ui" | "widgets" | "render"))
    {
        return FileRole::UiComponent;
    }

    if matches!(file_name, "main.rs" | "lib.rs" | "mod.rs" | "index.ts" | "index.js" | "main.go" | "main.py" | "__init__.py" | "app.py") {
        return FileRole::Entrypoint;
    }

    let has_kw = |kws: &[&str]| {
        kws.iter().any(|kw| stem.contains(kw) || dir_segments.iter().any(|s| s.contains(kw)))
    };
    let has_word_kw = |kws: &[&str]| {
        kws.iter().any(|kw| {
            stem == *kw
                || stem.split(['_', '-', '.']).any(|t| t == *kw)
                || dir_segments
                    .iter()
                    .any(|s| *s == *kw || s.split(['_', '-', '.']).any(|t| t == *kw))
        })
    };
    if has_kw(&["router", "routes", "dispatch", "handler", "controller"])
        || has_word_kw(&["cli"])
    {
        return FileRole::RouterOrDispatch;
    }
    if has_kw(&["schema", "types", "models", "entities", "dto", "contract", "protocol"]) {
        return FileRole::SchemaOrTypes;
    }
    if dir_segments.iter().any(|s| matches!(*s, "service" | "services" | "usecase" | "usecases" | "domain" | "core")) {
        return FileRole::ServiceOrLogic;
    }
    FileRole::Standard
}

pub fn resolve_read_budget(proj_path: &Path) -> ReadBudgetConfig {
    let cfg = config::load_project_config(proj_path);
    apply_read_config(ReadBudgetConfig::default(), &cfg.read)
}

fn apply_read_config(mut base: ReadBudgetConfig, r: &config::ReadSectionConfig) -> ReadBudgetConfig {
    if let Some(v) = r.default_read_cap { base.default_read_cap = v; }
    if let Some(v) = r.max_symbol_read_cap { base.max_symbol_read_cap = v; }
    if let Some(v) = r.cluster_line_budget { base.cluster_line_budget = v; }
    base.clamped()
}

pub fn resolve_project_quality_profile(proj_path: &Path, db: Option<&CodeGraphDb>) -> ProjectQualityProfile {
    let file_cfg = config::load_project_config(proj_path);
    let read_budget = apply_read_config(ReadBudgetConfig::default(), &file_cfg.read);
    let db_stamp = db.map(|d| db_stats(Some(d)));
    let (db_files, db_max_idx) = db_stamp.unwrap_or((0, 0));
    let cfg_mtime = config::config_mtime_secs(proj_path);

    let calibration = if let Some(cached) = config::load_cached_calibration(proj_path, db_stamp, cfg_mtime) {
        cached
    } else {
        let cal = calibration::calibrate_from_db(db);
        let top_dirs = topology::detect_real_top_dirs(proj_path, db);
        let res = config::CachedCalibration {
            db_file_count: db_files,
            db_max_indexed_at: db_max_idx,
            config_mtime_secs: cfg_mtime,
            soft_file_loc: cal.soft_file_loc,
            max_fn_loc: cal.max_fn_loc,
            indexed_source_files: cal.indexed_source_files,
            calibrated: cal.calibrated,
            source_label: cal.source_label,
            top_source_dirs: top_dirs,
        };
        let has_agent_ctx = proj_path.join(".agent-context").is_dir();
        let has_db_file = proj_path.join(".agent-context").join("code_graph.db").is_file();
        if db.is_some() || (has_agent_ctx && !has_db_file) {
            let _ = config::save_cached_calibration(proj_path, &res);
        }
        res
    };

    let mut base = QualityThresholds {
        soft_file_loc: calibration.soft_file_loc,
        extreme_file_loc: (calibration.soft_file_loc * 3) / 2,
        max_fn_loc: calibration.max_fn_loc,
        source_label: calibration.source_label.clone(),
        ..QualityThresholds::default()
    };

    let has_global = config::apply_threshold_overrides(&mut base, &file_cfg.quality.as_overrides());
    if has_global {
        base.source_label = ".agent-guidance.toml".to_string();
    }
    base = base.normalize_derived();

    ProjectQualityProfile {
        base,
        read_budget,
        indexed_source_files: calibration.indexed_source_files,
        calibrated: calibration.calibrated,
        top_source_dirs: calibration.top_source_dirs,
        config_overrides: file_cfg,
    }
}

pub fn resolve_file_thresholds(
    profile: &ProjectQualityProfile,
    rel_path: &str,
    lang: AstLanguage,
) -> QualityThresholds {
    let mut t = profile.base.clone();
    let global_file_pinned = profile.config_overrides.quality.soft_file_loc.is_some();
    let global_fn_pinned = profile.config_overrides.quality.max_fn_loc.is_some();
    let mut extreme_pinned = profile.config_overrides.quality.extreme_file_loc.is_some();

    if !profile.calibrated {
        let (cold_file, cold_fn, label) = calibration::cold_start_for_language(lang);
        if !global_file_pinned {
            t.soft_file_loc = cold_file;
        }
        if !global_fn_pinned {
            t.max_fn_loc = cold_fn;
        }
        if !global_file_pinned && !global_fn_pinned {
            t.source_label = label.to_string();
        }
    }

    let role = classify_file_role(rel_path, lang);
    let role_cfg = profile.config_overrides.quality.roles.get(role.as_config_key());
    let role_file_pinned = role_cfg.and_then(|r| r.soft_file_loc).is_some();

    if !global_file_pinned && !role_file_pinned && role.loc_multiplier_pct() != 100 {
        t.soft_file_loc = (t.soft_file_loc * role.loc_multiplier_pct()) / 100;
        t.source_label = format!("{} × {}", t.source_label, role.display_name());
    }

    if let Some(rc) = role_cfg
        && config::apply_threshold_overrides(&mut t, rc)
    {
        if rc.extreme_file_loc.is_some() {
            extreme_pinned = true;
        } else if rc.soft_file_loc.is_some() {
            extreme_pinned = false;
        }
        t.source_label = format!(".agent-guidance.toml [role:{}]", role.as_config_key());
    }

    let norm_path = normalize_rel_path(rel_path);
    for rule in &profile.config_overrides.quality.overrides {
        if config::glob_match(&rule.glob, &norm_path)
            && config::apply_threshold_overrides(&mut t, &rule.thresholds)
        {
            if rule.thresholds.extreme_file_loc.is_some() {
                extreme_pinned = true;
            } else if rule.thresholds.soft_file_loc.is_some() {
                extreme_pinned = false;
            }
            t.source_label = format!(".agent-guidance.toml [{}]", rule.glob);
        }
    }

    if !extreme_pinned {
        t.extreme_file_loc = (t.soft_file_loc * 3) / 2;
    }
    t.normalize_derived()
}

fn db_stats(db: Option<&CodeGraphDb>) -> (usize, i64) {
    let Some(db_ref) = db else {
        return (0, 0);
    };
    db_ref
        .conn
        .query_row(
            "SELECT COUNT(*), COALESCE(MAX(indexed_at), 0) FROM files",
            [],
            |r| Ok((r.get::<_, i64>(0).unwrap_or(0) as usize, r.get::<_, i64>(1).unwrap_or(0))),
        )
        .unwrap_or((0, 0))
}
