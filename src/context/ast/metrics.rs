//! Static code quality, cohesion, and AST complexity analyzer.

use std::path::Path;

use crate::context::db::CodeGraphDb;
use crate::context::quality::topology::infer_split_recommendation;
use crate::context::quality::{
    resolve_file_thresholds, resolve_project_quality_profile, QualityThresholds, SplitRecommendation,
};

use super::cohesion::{analyze_cohesion, CohesionSummary};
use super::engine::AstEngine;
use super::metrics_heuristic::analyze_heuristic_functions;
use super::metrics_walker::collect_tier1_functions;
use super::types::AstLanguage;

#[allow(dead_code)]
pub const SOFT_FILE_LOC_LIMIT: usize = 300;
#[allow(dead_code)]
pub const MAX_FUNCTION_LOC: usize = 60;
#[allow(dead_code)]
pub const MAX_CYCLOMATIC: usize = 10;
#[allow(dead_code)]
pub const MAX_COGNITIVE: usize = 15;
#[allow(dead_code)]
pub const MAX_NESTING_DEPTH: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionMetrics {
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub loc: usize,
    pub cyclomatic: usize,
    pub cognitive: usize,
    pub max_nesting: usize,
}

impl FunctionMetrics {
    #[allow(dead_code)]
    pub fn is_flagged(&self) -> bool {
        self.is_flagged_with(&QualityThresholds::default())
    }

    pub fn is_flagged_with(&self, t: &QualityThresholds) -> bool {
        self.loc > t.max_fn_loc
            || self.cyclomatic > t.max_cyclomatic
            || self.cognitive > t.max_cognitive
            || self.max_nesting > t.max_nesting
    }

    fn severity_score(&self) -> usize {
        self.cognitive + self.cyclomatic + (self.loc / 4) + (self.max_nesting * 5)
    }
}

#[derive(Debug, Clone, Default)]
pub struct FileQualityReport {
    pub total_lines: usize,
    pub flagged_functions: Vec<FunctionMetrics>,
    #[allow(dead_code)]
    pub file_loc_exceeded: bool,
    pub should_warn_file_loc: bool,
    pub thresholds: QualityThresholds,
    pub cohesion: CohesionSummary,
    pub split_recommendation: Option<SplitRecommendation>,
}

impl FileQualityReport {
    pub fn has_warnings(&self) -> bool {
        self.should_warn_file_loc || !self.flagged_functions.is_empty()
    }

    pub fn format_advisory(&self, rel_path: &str) -> Option<String> {
        if !self.has_warnings() {
            return None;
        }
        let mut lines = Vec::new();
        if self.should_warn_file_loc {
            let mut detail = format!(
                "- Soft File LOC Notice: `{}` has **{} lines** (adaptive soft limit: {} lines [{}], extreme: {}). Cohesion: {} type(s), {} cluster(s), {} fn(s).",
                rel_path,
                self.total_lines,
                self.thresholds.soft_file_loc,
                self.thresholds.source_label,
                self.thresholds.extreme_file_loc,
                self.cohesion.type_count,
                self.cohesion.cluster_count,
                self.cohesion.fn_count
            );
            if !self.cohesion.suggested_extract_groups.is_empty() {
                detail.push_str(&format!(
                    " Distinct groups: {}.",
                    self.cohesion.suggested_extract_groups.join(", ")
                ));
            }
            if let Some(ref rec) = self.split_recommendation {
                detail.push_str(&format!(
                    " Repo convention `{}` -> split target `{}`",
                    rec.sibling_style, rec.suggested_target_pattern
                ));
                if let Some(ref comm) = rec.community_hint {
                    detail.push_str(&format!(" (Community: {})", comm));
                }
                detail.push('.');
            }
            lines.push(detail);
        }
        for fn_m in self.flagged_functions.iter().take(5) {
            lines.push(format!(
                "- Function `{}` (L{}-{}): {} LOC (target {}-{}, warn >{}), cyclomatic={} (<={}), cognitive={} (<={}), nesting={} (<={}). Consider extracting sub-steps into focused helpers.",
                fn_m.name,
                fn_m.start_line,
                fn_m.end_line,
                fn_m.loc,
                self.thresholds.target_fn_min,
                self.thresholds.target_fn_max,
                self.thresholds.max_fn_loc,
                fn_m.cyclomatic,
                self.thresholds.max_cyclomatic,
                fn_m.cognitive,
                self.thresholds.max_cognitive,
                fn_m.max_nesting,
                self.thresholds.max_nesting
            ));
        }
        if self.flagged_functions.len() > 5 {
            lines.push(format!(
                "- ...and {} more complex function(s) in `{}`.",
                self.flagged_functions.len() - 5,
                rel_path
            ));
        }
        Some(lines.join("\n"))
    }
}

/// Returns true for dedicated test files so long linear test cases do not trigger function-size noise.
pub fn is_test_file_path(rel_path: &str) -> bool {
    let lower = rel_path.trim().replace('\\', "/").to_lowercase();
    let file_name = Path::new(&lower)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    lower.starts_with("tests/")
        || lower.contains("/tests/")
        || lower.contains("/src/test/")
        || lower.contains("/__tests__/")
        || lower.ends_with("_test.rs")
        || lower.ends_with("_tests.rs")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".test.tsx")
        || lower.ends_with(".spec.tsx")
        || lower.ends_with(".test.js")
        || lower.ends_with(".spec.js")
        || lower.ends_with("_test.go")
        || lower.ends_with("_test.py")
        || lower.ends_with("_test.c")
        || lower.ends_with("_test.cc")
        || lower.ends_with("_test.cpp")
        || file_name.ends_with("test.java")
        || file_name.ends_with("tests.java")
        || file_name.ends_with("test.cs")
        || file_name.ends_with("tests.cs")
        || (file_name.starts_with("test_") && file_name.ends_with(".py"))
}

#[allow(dead_code)]
pub fn analyze_file_path(full_path: &Path, rel_path: &str) -> Option<FileQualityReport> {
    if !full_path.exists() || !full_path.is_file() {
        return None;
    }
    let content = std::fs::read_to_string(full_path).ok()?;
    Some(analyze_file_quality(&content, rel_path))
}

pub fn analyze_file_path_for_project(
    proj_path: &Path,
    full_path: &Path,
    rel_path: &str,
    db: Option<&CodeGraphDb>,
    arch_pattern: &str,
) -> Option<FileQualityReport> {
    if !full_path.exists() || !full_path.is_file() {
        return None;
    }
    if crate::mcp::tools::gate_exemptions::is_exempt_from_loc_limit(rel_path)
        || is_test_file_path(rel_path)
    {
        return Some(FileQualityReport::default());
    }
    let content = std::fs::read_to_string(full_path).ok()?;
    let lang = AstLanguage::from_path(rel_path);
    let profile = resolve_project_quality_profile(proj_path, db);
    let thresholds = resolve_file_thresholds(&profile, rel_path, lang);
    let split_rec = infer_split_recommendation(proj_path, rel_path, db, arch_pattern);
    Some(analyze_file_quality_with_thresholds(
        &content,
        rel_path,
        thresholds,
        Some(split_rec),
    ))
}

#[allow(dead_code)]
pub fn analyze_file_quality(content: &str, rel_path: &str) -> FileQualityReport {
    analyze_file_quality_with_thresholds(content, rel_path, QualityThresholds::default(), None)
}

pub fn analyze_file_quality_with_thresholds(
    content: &str,
    rel_path: &str,
    thresholds: QualityThresholds,
    split_recommendation: Option<SplitRecommendation>,
) -> FileQualityReport {
    if crate::mcp::tools::gate_exemptions::is_exempt_from_loc_limit(rel_path)
        || is_test_file_path(rel_path)
    {
        return FileQualityReport {
            thresholds,
            ..FileQualityReport::default()
        };
    }

    let total_lines = content.lines().count();
    let lang = AstLanguage::from_path(rel_path);
    let functions = if lang.is_tier1() {
        AstEngine::parse(content, lang)
            .map(|tree| collect_tier1_functions(tree.root_node(), content.as_bytes()))
            .unwrap_or_default()
    } else if lang.is_supported() {
        analyze_heuristic_functions(content, lang)
    } else {
        Vec::new()
    };

    let cohesion = analyze_cohesion(content, lang, &functions);
    let mut flagged: Vec<FunctionMetrics> = functions
        .into_iter()
        .filter(|f| f.is_flagged_with(&thresholds))
        .collect();
    flagged.sort_by(|a, b| b.severity_score().cmp(&a.severity_score()));

    let file_loc_exceeded = total_lines > thresholds.soft_file_loc;
    let should_warn_file_loc = file_loc_exceeded
        && (!cohesion.looks_cohesive
            || !flagged.is_empty()
            || total_lines > thresholds.extreme_file_loc);

    FileQualityReport {
        total_lines,
        flagged_functions: flagged,
        file_loc_exceeded,
        should_warn_file_loc,
        thresholds,
        cohesion,
        split_recommendation,
    }
}
