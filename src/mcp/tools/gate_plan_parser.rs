use serde_json::Value;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::mcp::state::ServerState;
use crate::mcp::state::types::PlanChecklistItem;
use crate::mcp::state::uri::parse_file_uri;
use crate::mcp::state::workspace::strip_verbatim_prefix;

#[derive(Debug, Clone, Default)]
pub(crate) struct PlanAnalysis {
    pub target_paths: Vec<String>,
    pub has_critique_section: bool,
    pub has_impact_section: bool,
    pub checklist_items: Vec<PlanChecklistItem>,
}

const KNOWN_EXTS: &[&str] = &[
    "rs", "js", "ts", "tsx", "jsx", "vue", "svelte", "py", "json", "toml", "md", "html", "css",
    "scss", "xml", "proto", "go", "java", "kt", "swift", "cs", "rb", "php", "c", "cpp", "h",
    "sql", "yaml", "yml", "sh", "ps1",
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

pub(crate) fn find_plan_artifact(
    proj_path: &Path,
    custom_path: Option<&str>,
    session_id: Option<&str>,
) -> Option<PathBuf> {
    if let Some(custom) = custom_path
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0') && !has_parent_dir_segment(s))
    {
        let p = PathBuf::from(custom);
        if is_markdown_plan_path(&p) {
            if p.is_absolute() {
                if let Ok(can_p) = p.canonicalize() {
                    let in_proj = proj_path
                        .canonicalize()
                        .map(|cp| can_p.starts_with(&cp))
                        .unwrap_or(false);
                    let in_brain = resolve_brain_dir()
                        .and_then(|b| b.canonicalize().ok())
                        .map(|cb| can_p.starts_with(&cb))
                        .unwrap_or(false);
                    if (in_proj || in_brain) && can_p.exists() {
                        return Some(strip_verbatim_prefix(&can_p));
                    }
                }
            } else if let Ok(rel) = super::helpers::validate_path(proj_path, custom)
                && rel.exists() {
                    return Some(strip_verbatim_prefix(&rel));
                }
        }
    }

    if let Some(sid) = session_id.filter(|s| !s.is_empty() && !s.starts_with("session_"))
        && let Some(brain_plan) = find_in_brain_dir(Some(sid)) {
            return Some(brain_plan);
        }

    for cand in &[proj_path.join("implementation_plan.md"), proj_path.join(".agent-context/implementation_plan.md")] {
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
    if let Some(sid) = session_id {
        let trimmed = sid.trim();
        if ServerState::is_valid_session_id(trimmed) {
            let plan = brain.join(trimmed).join("implementation_plan.md");
            if plan.exists() {
                return Some(plan);
            }
        }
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

fn parse_heading(line: &str) -> Option<(usize, String)> {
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

fn is_excluded_heading(lower: &str) -> bool {
    lower.contains("out of scope")
        || lower.contains("non-goal")
        || lower.contains("verification")
        || lower.contains("test plan")
        || lower.contains("excluded")
        || lower.contains("rollback")
}

fn is_target_heading(lower: &str) -> bool {
    lower.contains("proposed changes")
        || lower.contains("target file")
        || lower.contains("files to modify")
        || lower.contains("files to change")
        || lower.contains("files to create")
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

fn is_critique_heading(lower: &str) -> bool {
    [
        "critical", "critique", "trade-off", "tradeoff", "risk", "pushback",
        "phản biện", "rủi ro", "đánh đổi",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn is_impact_heading(lower: &str) -> bool {
    [
        "impact", "cross-feature", "dependent", "overlap", "blast radius",
        "ảnh hưởng", "liên quan", "chồng chéo", "phụ thuộc",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn parse_checklist_line(trimmed: &str) -> Option<PlanChecklistItem> {
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))?;
    let (done, text) = if let Some(t) = rest.strip_prefix("[ ] ") {
        (false, t)
    } else {
        let t = rest
            .strip_prefix("[x] ")
            .or_else(|| rest.strip_prefix("[X] "))?;
        (true, t)
    };
    let clean = text.trim();
    if clean.is_empty() {
        return None;
    }
    Some(PlanChecklistItem {
        text: clean.to_string(),
        done,
    })
}

fn update_fence_state(trimmed: &str, fence_marker: &mut Option<&str>) -> bool {
    if let Some(marker) = *fence_marker {
        if trimmed.starts_with(marker) {
            *fence_marker = None;
        }
        return true;
    }
    if trimmed.starts_with("```") {
        *fence_marker = Some("```");
        return true;
    }
    if trimmed.starts_with("~~~") {
        *fence_marker = Some("~~~");
        return true;
    }
    false
}

pub(crate) fn analyze_plan_content(content: &str, proj_path: &Path) -> PlanAnalysis {
    let mut analysis = PlanAnalysis {
        target_paths: extract_paths_from_plan_content(content, proj_path),
        ..Default::default()
    };
    let mut fence_marker: Option<&str> = None;
    let mut active_critique_level: Option<usize> = None;
    let mut active_impact_level: Option<usize> = None;
    let mut excluded_level: Option<usize> = None;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if update_fence_state(trimmed, &mut fence_marker) {
            continue;
        }
        if let Some((level, lower)) = parse_heading(trimmed) {
            if active_critique_level.is_some_and(|l| level <= l) {
                active_critique_level = None;
            }
            if active_impact_level.is_some_and(|l| level <= l) {
                active_impact_level = None;
            }
            if is_excluded_heading(&lower) {
                excluded_level = Some(level);
            } else if excluded_level.is_some_and(|l| level <= l) {
                excluded_level = None;
            }
            if is_critique_heading(&lower) {
                active_critique_level = Some(level);
            }
            if is_impact_heading(&lower) {
                active_impact_level = Some(level);
            }
            continue;
        }
        if !trimmed.is_empty() {
            if active_critique_level.is_some() {
                analysis.has_critique_section = true;
            }
            if active_impact_level.is_some() {
                analysis.has_impact_section = true;
            }
            if excluded_level.is_none()
                && let Some(item) = parse_checklist_line(trimmed)
            {
                analysis.checklist_items.push(item);
            }
        }
    }

    analysis
}

pub(crate) fn analyze_plan_artifact(
    proj_path: &Path,
    arguments: &Value,
    state: &ServerState,
) -> Option<(PlanAnalysis, PathBuf)> {
    let custom = arguments
        .get("artifact_path")
        .or_else(|| arguments.get("plan_path"))
        .and_then(|v| v.as_str());
    let found = find_plan_artifact(proj_path, custom, Some(&state.session_id))?;
    let content = fs::read_to_string(&found).ok()?;
    Some((analyze_plan_content(&content, proj_path), found))
}

pub(crate) fn sync_checklist_from_disk(state: &mut ServerState) {
    let Some(path_str) = state.plan_artifact_path.clone() else {
        return;
    };
    let path = Path::new(&path_str);
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let mut disk_items = Vec::new();
    let mut fence_marker: Option<&str> = None;
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if update_fence_state(trimmed, &mut fence_marker) {
            continue;
        }
        if let Some(item) = parse_checklist_line(trimmed) {
            disk_items.push(item);
        }
    }
    if disk_items.is_empty() {
        return;
    }
    if state.plan_checklist.is_empty() {
        state.plan_checklist = disk_items;
        return;
    }
    for disk_item in disk_items {
        if let Some(existing) = state
            .plan_checklist
            .iter_mut()
            .find(|e| e.text.eq_ignore_ascii_case(&disk_item.text))
        {
            if disk_item.done {
                existing.done = true;
            }
        } else {
            state.plan_checklist.push(disk_item);
        }
    }
}

pub(crate) fn apply_completed_items(state: &mut ServerState, arguments: &Value) {
    let Some(arr) = arguments.get("completed_items").and_then(|v| v.as_array()) else {
        return;
    };
    for raw in arr.iter().filter_map(|v| v.as_str()) {
        let needle = raw.trim().to_lowercase();
        if needle.is_empty() {
            continue;
        }
        for item in &mut state.plan_checklist {
            if item.text.to_lowercase().contains(&needle) {
                item.done = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
