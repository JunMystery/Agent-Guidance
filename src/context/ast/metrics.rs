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

fn has_pascal_test_suffix(raw_file_name: &str) -> bool {
    let Some((stem, ext)) = raw_file_name.rsplit_once('.') else {
        return false;
    };
    let ext_low = ext.to_ascii_lowercase();
    matches!(ext_low.as_str(), "java" | "cs" | "kt" | "php" | "swift")
        && (stem.ends_with("Test") || stem.ends_with("Tests"))
}

/// Returns true for dedicated test files so long linear test cases do not trigger function-size noise.
pub fn is_test_file_path(rel_path: &str) -> bool {
    let normalized = rel_path.trim().replace('\\', "/");
    let raw_file_name = Path::new(&normalized)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let lower = normalized.to_lowercase();
    let file_name = raw_file_name.to_lowercase();
    lower.starts_with("tests/")
        || lower.starts_with("test/")
        || lower.starts_with("spec/")
        || lower.starts_with("__tests__/")
        || lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/spec/")
        || lower.contains("/__tests__/")
        || lower.ends_with("_test.rs")
        || lower.ends_with("_tests.rs")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".test.tsx")
        || lower.ends_with(".spec.tsx")
        || lower.ends_with(".test.js")
        || lower.ends_with(".spec.js")
        || lower.ends_with(".test.jsx")
        || lower.ends_with(".spec.jsx")
        || lower.ends_with("_test.go")
        || lower.ends_with("_test.py")
        || lower.ends_with("_test.dart")
        || lower.ends_with("_test.rb")
        || lower.ends_with("_spec.rb")
        || lower.ends_with("_test.c")
        || lower.ends_with("_test.cc")
        || lower.ends_with("_test.cpp")
        || has_pascal_test_suffix(raw_file_name)
        || (file_name.starts_with("test_") && file_name.ends_with(".py"))
}

pub fn analyze_file_content_for_project(
    proj_path: &Path,
    content: &str,
    rel_path: &str,
    db: Option<&CodeGraphDb>,
    arch_pattern: &str,
) -> FileQualityReport {
    if crate::mcp::tools::gate_exemptions::is_exempt_from_loc_limit(rel_path)
        || is_test_file_path(rel_path)
    {
        return FileQualityReport::default();
    }
    let lang = AstLanguage::from_path(rel_path);
    let profile = resolve_project_quality_profile(proj_path, db);
    let thresholds = resolve_file_thresholds(&profile, rel_path, lang);
    let split_rec = infer_split_recommendation(proj_path, rel_path, db, arch_pattern);
    analyze_file_quality_with_thresholds(content, rel_path, thresholds, Some(split_rec))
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
    Some(analyze_file_content_for_project(
        proj_path,
        &content,
        rel_path,
        db,
        arch_pattern,
    ))
}

#[cfg(test)]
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
    flagged.sort_by_key(|b| std::cmp::Reverse(b.severity_score()));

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
