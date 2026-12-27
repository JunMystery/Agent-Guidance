use std::path::{Component, Path, PathBuf};

use crate::mcp::state::ServerState;
use crate::mcp::state::uri::parse_file_uri;
use crate::mcp::state::workspace::strip_verbatim_prefix;

pub(crate) use super::gate_plan_checklist::*;

const KNOWN_EXTS: &[&str] = &[
    "rs", "js", "mjs", "cjs", "ts", "mts", "cts", "tsx", "jsx", "vue", "svelte", "py", "json", "toml", "md", "html", "css",
    "scss", "xml", "proto", "go", "java", "kt", "swift", "cs", "rb", "php", "dart", "c", "cc",
    "cpp", "h", "hpp", "sql", "yaml", "yml", "sh", "ps1",
];

fn is_markdown_plan_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown"))
        .unwrap_or(false)
}

fn resolve_brain_dir() -> Option<PathBuf> {
    match std::env::var("AGY_BRAIN_DIR") {
        Ok(custom) if !custom.trim().is_empty() => Some(PathBuf::from(custom)),
        _ => Some(dirs::home_dir()?.join(".gemini").join("antigravity").join("brain")),
    }
}

fn has_parent_dir_segment(s: &str) -> bool {
    Path::new(s)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
        || s.replace('\\', "/").split('/').any(|seg| seg == "..")
}

/// Checks whether a plan artifact path stays within `allowed_roots` or `AGY_BRAIN_DIR`
/// (rejecting NUL bytes and `..` traversal segments).
pub(crate) fn is_allowed_plan_artifact_path(allowed_roots: &[&Path], candidate: &Path) -> bool {
    use crate::mcp::state::workspace::{canonicalize_or_normalize, path_starts_with_platform};
    let raw = candidate.to_string_lossy();
    if raw.contains('\0') || has_parent_dir_segment(&raw) {
        return false;
    }
    if !candidate.is_absolute() {
        return true;
    }
    let can_p = canonicalize_or_normalize(candidate);
    let in_roots = allowed_roots
        .iter()
        .any(|root| path_starts_with_platform(&can_p, &canonicalize_or_normalize(root)));
    let in_brain = resolve_brain_dir()
        .map(|b| path_starts_with_platform(&can_p, &canonicalize_or_normalize(&b)))
        .unwrap_or(false);
    in_roots || in_brain
}

pub(crate) fn find_plan_artifact(
    proj_path: &Path,
    custom_path: Option<&str>,
    session_id: Option<&str>,
) -> Option<PathBuf> {
    if let Some(custom) = custom_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if custom.contains('\0') || has_parent_dir_segment(custom) {
            return None;
        }
        let p = PathBuf::from(custom);
        if is_markdown_plan_path(&p) {
            if p.is_absolute() {
                if let Ok(can_p) = p.canonicalize()
                    && can_p.exists()
                    && is_allowed_plan_artifact_path(&[proj_path], &can_p)
                {
                    return Some(strip_verbatim_prefix(&can_p));
                }
            } else if let Ok(rel) = super::helpers::validate_path(proj_path, custom)
                && rel.exists()
            {
                return Some(strip_verbatim_prefix(&rel));
            }
        }
        // Explicit `artifact_path` must not silently fall back to a stale default plan.
        return None;
    }

    if let Some(sid) = session_id.filter(|s| !s.is_empty() && !s.starts_with("session_"))
        && let Some(brain_plan) = find_in_brain_dir(Some(sid)) {
            return Some(brain_plan);
        }

    for cand in &[
        proj_path.join("implementation_plan.md"),
        proj_path.join(".agent-context/implementation_plan.md"),
        proj_path.join("tasks/plan.md"),
    ] {
        if cand.exists() {
            return Some(cand.clone());
        }
    }

    find_in_brain_dir(session_id)
}

fn find_in_brain_dir(session_id: Option<&str>) -> Option<PathBuf> {
    let brain = resolve_brain_dir()?;
    if !brain.is_dir() {
        return None;
    }
    if let Some(trimmed) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
        if ServerState::is_valid_session_id(trimmed) {
            let plan = brain.join(trimmed).join("implementation_plan.md");
            if plan.exists() {
                return Some(plan);
            }
        }
        return None;
    }
    if let Ok(cid) = std::env::var("AGY_CONVERSATION_ID").or_else(|_| std::env::var("AGY_SESSION_ID")) {
        let trimmed = cid.trim();
        if ServerState::is_valid_session_id(trimmed) {
            let plan = brain.join(trimmed).join("implementation_plan.md");
            if plan.exists() {
                return Some(plan);
            }
        }
    }
    None
}

pub(super) fn parse_heading(line: &str) -> Option<(usize, String)> {
    let level = line.bytes().take_while(|&b| b == b'#').count();
    if level == 0 {
        return None;
    }
    let rest = &line[level..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    Some((level, rest.trim().to_lowercase()))
}

pub(super) fn is_checklist_excluded_heading(lower: &str) -> bool {
    lower.contains("out of scope")
        || lower.contains("non-goal")
        || lower.contains("excluded")
        || lower.contains("rollback")
}

fn is_excluded_heading(lower: &str) -> bool {
    is_checklist_excluded_heading(lower)
        || lower.contains("verification")
        || lower.contains("test plan")
}

fn is_target_heading(lower: &str) -> bool {
    lower.contains("proposed changes")
        || lower.contains("target file")
        || lower.contains("files to modify")
        || lower.contains("files to change")
        || lower.contains("files to create")
        || lower.contains("files to update")
        || lower.contains("files to edit")
        || lower.contains("affected files")
        || lower.contains("planned changes")
        || lower.contains("file changes")
        || lower.contains("edit plan")
        || lower.contains("user review required")
        || lower.contains("architecture design")
        || lower.contains("implementation plan")
}

pub(crate) fn extract_paths_from_plan_content(content: &str, proj_path: &Path) -> Vec<String> {
    let mut results = Vec::new();
    let mut in_target = false;
    let mut target_level: Option<usize> = None;
    let mut excluded_level: Option<usize> = None;
    let mut saw_heading = false;
    let mut fence_marker: Option<&str> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if let Some(marker) = fence_marker {
            if line.starts_with(marker) {
                fence_marker = None;
            }
            continue;
        }
        if line.starts_with("```") {
            fence_marker = Some("```");
            continue;
        }
        if line.starts_with("~~~") {
            fence_marker = Some("~~~");
            continue;
        }

        if let Some((level, lower)) = parse_heading(line) {
            saw_heading = true;
            if is_excluded_heading(&lower) {
                in_target = false;
                target_level = None;
                excluded_level = Some(level);
            } else if excluded_level.is_some_and(|ex| level > ex) {
                in_target = false;
            } else if is_target_heading(&lower) {
                in_target = true;
                target_level = Some(level);
                excluded_level = None;
            } else if target_level.is_some_and(|tl| level > tl) && in_target {
                excluded_level = None;
            } else {
                in_target = false;
                target_level = None;
                excluded_level = None;
            }
            continue;
        }

        let allow_line = in_target
            || (!saw_heading
                && (line.starts_with('|') || line.starts_with('-') || line.starts_with('*')));
        if allow_line {
            extract_candidates_from_line(line, proj_path, &mut results, in_target);
        }
    }
    results
}

fn extract_candidates_from_line(line: &str, proj_path: &Path, res: &mut Vec<String>, in_target: bool) {
    let parts: Vec<&str> = line.split('`').collect();
    for (idx, part) in parts.iter().enumerate() {
        if idx % 2 == 1 {
            // Only paired backtick spans (or last odd if line has odd number of backticks)
            if idx + 1 < parts.len() {
                sanitize_and_push(part, proj_path, res);
            }
        } else if in_target {
            // Also extract plain path tokens outside backticks under target sections
            for raw_tok in part.split_whitespace() {
                if raw_tok.contains("](") || raw_tok.contains("://") {
                    continue;
                }
                let trimmed = raw_tok.trim_matches(|c: char| {
                    matches!(c, '\'' | '"' | '(' | ')' | '[' | ']' | ',' | ';' | ':' | '|')
                });
                if trimmed.contains('/') || trimmed.contains('\\') {
                    sanitize_and_push(trimmed, proj_path, res);
                }
            }
        }
    }
    let mut start = 0;
    while let Some(open_p) = line[start..].find("](") {
        let idx = start + open_p + 2;
        if let Some(close_p) = line[idx..].find(')') {
            sanitize_and_push(&line[idx..idx + close_p], proj_path, res);
            start = idx + close_p + 1;
        } else {
            break;
        }
    }
}

fn sanitize_and_push(raw: &str, proj_path: &Path, results: &mut Vec<String>) {
    let mut cleaned = raw
        .trim()
        .trim_matches(|c| matches!(c, '\'' | '"' | '(' | ')' | '[' | ']'))
        .to_string();
    if cleaned.is_empty() || cleaned.contains('\0') {
        return;
    }

    if let Some(pos) = cleaned.find(['#', '?']) {
        cleaned.truncate(pos);
    }
    if let Some(pos) = cleaned.find(" (") {
        cleaned.truncate(pos);
    }
    cleaned = cleaned.trim().to_string();
    // Strip trailing `:12`, `:12-30`, `:L12`, `:L12-L30`, or `:12:5` line suffixes (preserve Windows drive `C:`).
    if let Some(colon) = cleaned.rfind(':')
        && colon > 1
    {
        let suffix = cleaned[colon + 1..].trim();
        let is_line_spec = !suffix.is_empty()
            && suffix
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'L' | b'l' | b'-' | b':'))
            && suffix.bytes().any(|b| b.is_ascii_digit());
        if is_line_spec {
            let prefix = &cleaned[..colon];
            let cut = prefix
                .rfind(':')
                .filter(|&p2| {
                    p2 > 1
                        && prefix[p2 + 1..]
                            .bytes()
                            .all(|b| b.is_ascii_digit() || matches!(b, b'L' | b'l'))
                        && prefix[p2 + 1..].bytes().any(|b| b.is_ascii_digit())
                })
                .unwrap_or(colon);
            cleaned.truncate(cut);
        }
    }

    if cleaned
        .as_bytes()
        .get(..7)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"file://"))
    {
        cleaned = parse_file_uri(&cleaned);
    }

    let mut stripped = cleaned
        .trim()
        .trim_start_matches(r"\\?\")
        .trim_start_matches("//?/");

    let bytes = stripped.as_bytes();
    if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        stripped = &stripped[1..];
    }

    if stripped.is_empty()
        || stripped.contains(' ')
        || stripped.contains('\n')
        || stripped.contains('*')
        || stripped.contains('\0')
    {
        return;
    }

    let norm = stripped.replace('\\', "/");
    if norm.starts_with("http://") || norm.starts_with("https://") || norm.contains("://") {
        return;
    }

    let proj_raw = proj_path.to_string_lossy();
    let proj_norm = proj_raw
        .trim_start_matches(r"\\?\")
        .trim_start_matches("//?/")
        .replace('\\', "/");
    let proj_trimmed = proj_norm.trim_end_matches('/');

    let candidate_raw = if !proj_trimmed.is_empty()
        && norm
            .get(..proj_trimmed.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(proj_trimmed))
    {
        let rest = &norm[proj_trimmed.len()..];
        if rest.is_empty() {
            String::new()
        } else if let Some(after_slash) = rest.strip_prefix('/') {
            after_slash.to_string()
        } else {
            norm
        }
    } else {
        norm
    };

    let candidate = candidate_raw.trim_start_matches("./").to_string();
    if candidate.is_empty()
        || candidate == "implementation_plan.md"
        || has_parent_dir_segment(&candidate)
    {
        return;
    }

    let ext = match Path::new(&candidate).extension().and_then(|e| e.to_str()) {
        Some(e) => e.to_lowercase(),
        None => return,
    };
    if !KNOWN_EXTS.contains(&ext.as_str()) {
        return;
    }

    // Avoid auto-authorizing prose tokens like `next.js` / `vue.js` / `node.js`
    // as [NEW FILE] unless the path has a directory separator or exists on disk.
    if !candidate.contains('/') && !proj_path.join(&candidate).exists() {
        return;
    }

    if !results.contains(&candidate) {
        results.push(candidate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::state::types::PlanChecklistItem;
    use std::fs;

    #[test]
    fn test_analyze_plan_content_critique_impact_and_checklists() {
        let proj = Path::new(".");
        let md = r#"
# Plan
## Phản biện và đánh đổi
- Avoid breaking legacy sessions

## Ảnh hưởng liên quan
- Check callers of ServerState

## Checklist
- [ ] First task
- [x] Already done
## Out of Scope
- [ ] Ignored out of scope
```markdown
## Critical Challenge
- [ ] Ignored inside fence
```
"#;
        let parsed = analyze_plan_content(md, proj);
        assert!(parsed.has_critique_section);
        assert!(parsed.has_impact_section);
        assert_eq!(parsed.checklist_items.len(), 2);
        assert!(!parsed.checklist_items[0].done);
        assert_eq!(parsed.checklist_items[0].text, "First task");
        assert!(parsed.checklist_items[1].done);

        let empty_headings = "## Critical Challenge\n\n## Cross-Feature Impact\n\n## Proposed Changes\n- `src/a.rs`\n";
        let empty_parsed = analyze_plan_content(empty_headings, proj);
        assert!(!empty_parsed.has_critique_section);
        assert!(!empty_parsed.has_impact_section);
        let dart_cpp_plan = "## Proposed Changes\n- `lib/payments/stripe_gateway.dart`\n- `include/pay/stripe.hpp`\n";
        let ext_paths = extract_paths_from_plan_content(dart_cpp_plan, proj);
        assert!(ext_paths.contains(&"lib/payments/stripe_gateway.dart".to_string()));
        assert!(ext_paths.contains(&"include/pay/stripe.hpp".to_string()));

        // Placeholders and shared single-line risk&impact headings are rejected;
        // checklist items under Verification/Test Plan are preserved.
        let placeholder = "## Critical Challenge & Trade-offs\n- N/A\n---\n## Cross-Feature Impact\n<!-- none -->\nTBD\n## Verification Plan\n- [ ] Run cargo test\n";
        let ph = analyze_plan_content(placeholder, proj);
        assert!(!ph.has_critique_section);
        assert!(!ph.has_impact_section);
        assert_eq!(ph.checklist_items.len(), 1);
        assert_eq!(ph.checklist_items[0].text, "Run cargo test");

        let single_shared = "## Risk & Impact\n- Low risk.\n";
        let ss = analyze_plan_content(single_shared, proj);
        assert!(!ss.has_critique_section && !ss.has_impact_section);

        let generic_heading = "## Critical Bug Fix\nFixed crash.\n## Files Related\n- `src/a.rs`\n";
        let gh = analyze_plan_content(generic_heading, proj);
        assert!(!gh.has_critique_section && !gh.has_impact_section);

        // Inline trailing HTML comment must NOT discard substantive content; pure comment line still ignored.
        let inline_comment = "## Critical Challenge & Trade-offs\n- Preserve legacy state <!-- ref: state.rs -->\n## Cross-Feature Impact\n<!-- only comment -->\n- Review callers of save() <!-- note -->\n";
        let ic = analyze_plan_content(inline_comment, proj);
        assert!(ic.has_critique_section && ic.has_impact_section);

        // Explicit missing/invalid artifact_path must NOT fall back to an existing default plan.
        let fb_dir = std::env::temp_dir().join(format!("ag_explicit_plan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&fb_dir);
        fs::create_dir_all(&fb_dir).unwrap();
        fs::write(fb_dir.join("implementation_plan.md"), "# Default\n").unwrap();
        assert!(find_plan_artifact(&fb_dir, Some("missing_plan.md"), None).is_none());
        assert!(find_plan_artifact(&fb_dir, Some("../escape.md"), None).is_none());
        assert!(find_plan_artifact(&fb_dir, Some("notes.txt"), None).is_none());
        assert!(find_plan_artifact(&fb_dir, None, None).is_some());
        let _ = fs::remove_dir_all(&fb_dir);

        // `find_in_brain_dir` must NOT leak parent AGY_CONVERSATION_ID when session_id is non-empty.
        let brain_dir = std::env::temp_dir().join(format!("ag_brain_iso_{}", std::process::id()));
        let parent_dir = brain_dir.join("parent-conv");
        let _ = fs::remove_dir_all(&brain_dir);
        fs::create_dir_all(&parent_dir).unwrap();
        fs::write(parent_dir.join("implementation_plan.md"), "# Parent Plan\n").unwrap();
        let prev_brain = std::env::var("AGY_BRAIN_DIR").ok();
        let prev_cid = std::env::var("AGY_CONVERSATION_ID").ok();
        // SAFETY: isolated unit test restoring env vars immediately after assertion.
        unsafe {
            std::env::set_var("AGY_BRAIN_DIR", &brain_dir);
            std::env::set_var("AGY_CONVERSATION_ID", "parent-conv");
        }
        let leaked = find_in_brain_dir(Some("session_child_1"));
        let fallback_when_empty = find_in_brain_dir(None);
        unsafe {
            match prev_brain {
                Some(v) => std::env::set_var("AGY_BRAIN_DIR", v),
                None => std::env::remove_var("AGY_BRAIN_DIR"),
            }
            match prev_cid {
                Some(v) => std::env::set_var("AGY_CONVERSATION_ID", v),
                None => std::env::remove_var("AGY_CONVERSATION_ID"),
            }
        }
        assert!(leaked.is_none(), "non-empty session_id must not fall back to AGY_CONVERSATION_ID");
        assert!(fallback_when_empty.is_some());
        let _ = fs::remove_dir_all(&brain_dir);
    }

    #[test]
    fn test_checklist_hash_stability_and_completed_items_rules() {
        let items_a = vec![
            PlanChecklistItem { text: "Task Alpha".into(), done: false },
            PlanChecklistItem { text: "Task Beta".into(), done: false },
        ];
        let items_a_checked = vec![
            PlanChecklistItem { text: "Task Alpha".into(), done: true },
            PlanChecklistItem { text: "Task Beta".into(), done: true },
        ];
        let items_reordered = vec![
            PlanChecklistItem { text: "Task Beta".into(), done: false },
            PlanChecklistItem { text: "Task Alpha".into(), done: false },
        ];
        let items_deleted = vec![PlanChecklistItem { text: "Task Alpha".into(), done: false }];
        assert_eq!(compute_checklist_hash(&items_a), compute_checklist_hash(&items_a_checked));
        assert_ne!(compute_checklist_hash(&items_a), compute_checklist_hash(&items_reordered));
        assert_ne!(compute_checklist_hash(&items_a), compute_checklist_hash(&items_deleted));

        // When a disk plan artifact is tracked, completed_items is ignored.
        let mut s_disk = ServerState::new();
        s_disk.plan_artifact_path = Some("implementation_plan.md".into());
        s_disk.plan_checklist = items_a.clone();
        apply_completed_items(&mut s_disk, &serde_json::json!({ "completed_items": ["Task Alpha"] }));
        assert!(!s_disk.plan_checklist[0].done);

        // Without a disk artifact: reject <4-char wildcards and ambiguous substrings.
        let mut s_mem = ServerState::new();
        s_mem.plan_checklist = items_a;
        apply_completed_items(&mut s_mem, &serde_json::json!({ "completed_items": ["a", "Task"] }));
        assert!(s_mem.plan_checklist.iter().all(|i| !i.done));
        apply_completed_items(&mut s_mem, &serde_json::json!({ "completed_items": ["Beta"] }));
        assert!(!s_mem.plan_checklist[0].done && s_mem.plan_checklist[1].done);

        // Unicode case folding (Vietnamese) + duplicate-item positional sync
        let vi_upper = vec![PlanChecklistItem { text: "Sửa Lỗi".into(), done: false }];
        let vi_lower = vec![PlanChecklistItem { text: "sửa lỗi".into(), done: true }];
        assert_eq!(compute_checklist_hash(&vi_upper), compute_checklist_hash(&vi_lower));

        let dup_dir = std::env::temp_dir().join(format!("ag_dup_chk_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dup_dir);
        fs::create_dir_all(&dup_dir).unwrap();
        let dup_plan = dup_dir.join("implementation_plan.md");
        let dup_md = "# Plan\n## Checklist\n- [x] Sửa lỗi\n- [ ] Sửa lỗi\n";
        fs::write(&dup_plan, dup_md).unwrap();
        let parsed = analyze_plan_content(dup_md, &dup_dir);
        let mut s_dup = ServerState::new();
        s_dup.plan_artifact_path = Some(dup_plan.to_string_lossy().to_string());
        s_dup.plan_checklist = vec![
            PlanChecklistItem { text: "Sửa lỗi".into(), done: false },
            PlanChecklistItem { text: "Sửa lỗi".into(), done: false },
        ];
        s_dup.plan_checklist_hash = Some(parsed.checklist_hash);
        verify_and_sync_plan_from_disk(&mut s_dup, &dup_dir).unwrap();
        assert!(s_dup.plan_checklist[0].done);
        assert!(!s_dup.plan_checklist[1].done);
        let _ = fs::remove_dir_all(&dup_dir);
    }

    #[test]
    fn test_verify_and_sync_plan_resolves_relative_path_against_project() {
        let proj = std::env::temp_dir().join(format!("ag_rel_plan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&proj);
        fs::create_dir_all(&proj).unwrap();
        let md = "# Plan\n## Checklist\n- [x] Relative task\n";
        fs::write(proj.join("custom_plan.md"), md).unwrap();
        let parsed = analyze_plan_content(md, &proj);
        let mut s = ServerState::new();
        s.plan_artifact_path = Some("custom_plan.md".into());
        s.plan_checklist = vec![PlanChecklistItem {
            text: "Relative task".into(),
            done: false,
        }];
        s.plan_checklist_hash = Some(parsed.checklist_hash);
        verify_and_sync_plan_from_disk(&mut s, &proj).unwrap();
        assert!(s.plan_checklist[0].done);
        let _ = fs::remove_dir_all(&proj);
    }

    #[test]
    fn test_extract_paths_supports_extra_headings_and_line_suffixes() {
        let proj = Path::new(".");
        let md = "\
# Plan
## Affected Files
- `src/app.js:12-30`
- `src/util.js:L45`
- `src/mod.rs:10:5`
- `src/other.ts (lines 1-20)`
- `tests/app.test.mjs`
";
        let paths = extract_paths_from_plan_content(md, proj);
        assert_eq!(
            paths,
            vec!["src/app.js", "src/util.js", "src/mod.rs", "src/other.ts", "tests/app.test.mjs"]
        );
    }
}
