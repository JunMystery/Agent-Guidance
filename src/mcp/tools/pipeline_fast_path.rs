//! Minor Task Fast-Path Exemption analyzer and payload generator.
//! Detects minor tasks (typos, comments, docs, single-file patches) to bypass
//! skill proposal and plan approval ceremonies, auto-advancing to Build stage.

use std::path::Path;
use serde_json::Value;

use crate::catalog::language_detector::contains_word;

fn contains_any_word(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| contains_word(haystack, needle))
}

pub fn infer_or_normalize_phase(raw_phase: Option<&str>, task: &str) -> String {
    let raw = raw_phase.unwrap_or("").trim().to_lowercase();
    match raw.as_str() {
        "plan" | "planning" => return "plan".to_string(),
        "build" | "implement" | "code" | "create" => return "build".to_string(),
        "test" | "verify" | "test_recheck" | "testing" => return "test".to_string(),
        "debug" | "fix" | "bugfix" | "patch" => return "fix".to_string(),
        "review" | "audit" | "proposal" => return "review".to_string(),
        "refactor" | "decompose" => return "refactor".to_string(),
        _ => {}
    }

    let task_lower = task.trim().to_lowercase();
    if contains_any_word(
        &task_lower,
        &["plan", "planning", "kế hoạch", "design", "thiết kế", "architecture", "kiến trúc"],
    ) {
        return "plan".to_string();
    }

    if contains_any_word(
        &task_lower,
        &[
            "fix", "fixed", "fixing", "bug", "bugs", "bugfix", "crash",
            "sửa lỗi", "khắc phục", "vấn đề", "error", "errors", "issue", "issues",
        ],
    ) {
        return "fix".to_string();
    }

    if contains_any_word(
        &task_lower,
        &["test", "tests", "testing", "kiểm thử", "verify", "assert", "kiem thu"],
    ) {
        return "test".to_string();
    }

    if contains_any_word(
        &task_lower,
        &["review", "audit", "đánh giá", "soát code", "soát lỗi"],
    ) {
        return "review".to_string();
    }

    if contains_any_word(
        &task_lower,
        &["refactor", "refactoring", "tách file", "decompose", "clean up", "cleanup", "tối ưu", "tái cấu trúc"],
    ) {
        return "refactor".to_string();
    }

    if contains_any_word(
        &task_lower,
        &["build", "implement", "triển khai", "phát triển"],
    ) {
        return "build".to_string();
    }

    if !raw.is_empty() {
        raw
    } else {
        "plan".to_string()
    }
}

/// Detects whether a task qualifies for Minor Task Fast-Path Exemption.
pub fn is_minor_task(task: &str, arguments: &Value) -> bool {
    let norm_task = task.trim().to_lowercase().replace('-', "_");
    if contains_word(&norm_task, "generative_ui") {
        return false;
    }

    let t = task.trim().to_lowercase();
    if t.is_empty() {
        return false;
    }

    // 1. Negative guardrails always win — even over explicit `is_minor: true`.
    let negative_keywords = [
        "refactor", "refactoring", "redesign", "rewrite", "rewriting",
        "migrate", "migration", "migrating", "architecture", "architectural",
        "breaking change", "schema change", "database", "security audit",
        "performance overhaul", "re-architect",
    ];
    if contains_any_word(&t, &negative_keywords) {
        return false;
    }

    // 2. Explicit argument flag (after negative guardrails)
    if arguments
        .get("is_minor")
        .or_else(|| arguments.get("fast_path"))
        .or_else(|| arguments.get("minor"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return true;
    }

    // 3. Heuristic fast-path rejects tasks pairing doc keywords with major implementation verbs.
    let major_verbs = [
        "implement", "build", "create", "integrate", "webhook", "oauth", "billing",
        "deploy", "auth", "bug", "bugs", "commit", "push", "tag", "release",
        "benchmark", "ci", "cd", "triển khai", "xây dựng", "tích hợp",
    ];
    if contains_any_word(&t, &major_verbs) {
        return false;
    }

    // 4. Positive keyword heuristics (multilingual EN + VI)
    let positive_keywords = [
        "typo", "spelling", "fix spelling", "fix comment", "update comment",
        "update docs", "update readme", "fix doc", "fix docs",
        "update documentation", "fix documentation", "edit documentation",
        "changelog", "rename variable", "fix grammar", "clean comment",
        "sửa lỗi chính tả", "cập nhật docs", "cập nhật tài liệu", "sửa comment",
        "sửa chú thích", "sửa readme", "sửa typo", "chỉnh tài liệu",
    ];
    contains_any_word(&t, &positive_keywords)
}

/// Detects strictly read-only inspection/tracing queries so Turn 1 skips noisy skill proposals.
pub fn is_read_only_inspection_task(task: &str) -> bool {
    let t = task.trim().to_lowercase();
    if t.is_empty() {
        return false;
    }
    let has_readonly_marker = contains_any_word(
        &t,
        &[
            "read-only", "read only", "without editing", "inspect", "trace",
            "blast radius", "who calls", "find callers", "list callers", "data flow",
            "explain", "how does", "where is", "summarize", "locate", "find all",
            "list", "overview", "understand", "show me",
            "chỉ đọc", "không sửa", "giải thích", "ở đâu", "tìm tất cả",
        ],
    );
    if !has_readonly_marker {
        return false;
    }
    let has_action_verb = contains_any_word(
        &t,
        &[
            "fix", "implement", "build", "create", "add", "refactor", "migrate",
            "write", "edit", "update", "delete", "optimize", "security", "audit",
            "vulnerability", "exploit", "test", "tests", "sửa", "triển khai", "thêm", "xóa",
        ],
    );
    !has_action_verb
}

/// Detects short continuation/resume prompts so an active approved plan is not wiped.
pub fn is_continuation_task(task: &str) -> bool {
    let t = task.trim().to_lowercase();
    if t.is_empty() || t.split_whitespace().count() > 8 {
        return false;
    }
    contains_any_word(
        &t,
        &[
            "continue", "resume", "keep going", "next item", "next step", "carry on",
            "tiếp tục", "làm tiếp", "tiếp", "bước tiếp",
        ],
    )
}

/// Generates the concise, actionable fast-path activation response.
pub fn build_fast_path_response(task: &str, proj_path: &Path) -> String {
    format!(
        "# Task Pipeline Activated [Minor Task Fast-Path Exemption]\n\n\
        Task: {} | Workspace: `{}` | Stage: `Build` (`plan_approved: true`, `is_fast_path: true`)\n\
        Bypassed: skill proposal & plan file. Authorize via `project_context(read, authorize=true)` or `workflow_gate(authorize_edit)` (max 1 code, 1 paired test, and up to 3 doc/config files, project-adaptive soft cohesion; verify code edits).\n",
        task,
        proj_path.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_is_minor_task_cases() {
        for (task, args, expected) in [
            ("complex feature", json!({"is_minor": true}), true),
            ("complex feature", json!({"fast_path": true}), true),
            ("complex feature", json!({"minor": true}), true),
            ("Fix typo in README.md", json!({}), true),
            ("Update docs for clustered read", json!({}), true),
            ("sửa lỗi chính tả trong file config", json!({}), true),
            ("rename variable foo to bar", json!({}), true),
            ("Fix typo and refactor database schema", json!({}), false),
            ("Update docs and rewrite architecture", json!({}), false),
            ("Refactor database schema", json!({"is_minor": true}), false),
            ("Implement OAuth2 billing webhook and update docs", json!({}), false),
            ("Fix remaining bugs, benchmark, update docs, commit and push CI/CD", json!({}), false),
            ("Update docs and tag release v2.1.4", json!({}), false),
        ] {
            assert_eq!(is_minor_task(task, &args), expected, "task={task:?} args={args}");
        }
        assert!(is_continuation_task("continue"));
        assert!(is_continuation_task("tiếp tục làm checklist"));
        assert!(!is_continuation_task("Build a completely new billing dashboard service"));
        assert!(is_read_only_inspection_task("Read-only trace of JWTMiddleware data flow"));
        assert!(is_read_only_inspection_task("Find callers and blast radius of helper without editing"));
        assert!(is_read_only_inspection_task("How does the request router authenticate tokens"));
        assert!(!is_read_only_inspection_task("Inspect and fix JWT authentication middleware"));
        assert!(!is_read_only_inspection_task("Read-only security vulnerability audit of auth"));
        assert!(!is_read_only_inspection_task("Overview of security audit findings"));
    }
}
