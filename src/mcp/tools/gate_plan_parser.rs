use serde_json::Value;
use sha2::{Digest, Sha256};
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
    pub checklist_hash: String,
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

    analysis.checklist_hash = compute_checklist_hash(&analysis.checklist_items);
    analysis
}

pub(crate) fn short_lock_hash(hash: &str) -> String {
    hash.chars().take(12).collect()
}

pub(crate) fn compute_checklist_hash(items: &[PlanChecklistItem]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut hasher = Sha256::new();
    hasher.update(items.len().to_string().as_bytes());
    hasher.update(b"\0");
    for item in items {
        hasher.update(item.text.trim().to_lowercase().as_bytes());
        hasher.update(b"\0");
    }
    super::gate_failure::hex_digest(&hasher.finalize())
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

fn format_checklist_mismatch(
    expected: &[PlanChecklistItem],
    actual: &[PlanChecklistItem],
    expected_hash: &str,
    actual_hash: &str,
) -> String {
    let missing: Vec<&str> = expected
        .iter()
        .filter(|e| {
            let e_norm = e.text.trim().to_lowercase();
            !actual.iter().any(|a| a.text.trim().to_lowercase() == e_norm)
        })
        .map(|e| e.text.as_str())
        .take(6)
        .collect();
    let altered: Vec<&str> = actual
        .iter()
        .filter(|a| {
            let a_norm = a.text.trim().to_lowercase();
            !expected.iter().any(|e| e.text.trim().to_lowercase() == a_norm)
        })
        .map(|a| a.text.as_str())
        .take(6)
        .collect();
    let exp_short = short_lock_hash(expected_hash);
    let act_short = if actual_hash.is_empty() {
        "empty".to_string()
    } else {
        short_lock_hash(actual_hash)
    };
    let mut msg = format!(
        "Approved plan checklist hash mismatch (Expected Lock: `{}`, Actual: `{}`).",
        exp_short, act_short
    );
    if !missing.is_empty() {
        msg.push_str(&format!("\n- Missing/Reworded: {}", missing.join("; ")));
    }
    if !altered.is_empty() {
        msg.push_str(&format!("\n- Added/Altered: {}", altered.join("; ")));
    }
    if missing.is_empty() && altered.is_empty() {
        msg.push_str("\n- Checklist item ordering was changed on disk.");
    }
    msg
}

pub(crate) fn verify_and_sync_plan_from_disk(
    state: &mut ServerState,
    proj_path: &Path,
) -> Result<(), String> {
    let Some(path_str) = state.plan_artifact_path.clone() else {
        return Ok(());
    };
    let has_lock = state
        .plan_checklist_hash
        .as_deref()
        .is_some_and(|h| !h.is_empty());
    let path = Path::new(&path_str);
    let content = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(_) if has_lock => {
            return Err(format!(
                "Approved plan artifact `{}` is missing or unreadable on disk. Restore it or re-approve an updated plan with `workflow_gate(action=\"approve_plan\", user_confirmed=true)`.",
                path_str
            ));
        }
        Err(_) => return Ok(()),
    };
    let disk = analyze_plan_content(&content, proj_path);
    if let Some(expected_hash) = state
        .plan_checklist_hash
        .as_deref()
        .filter(|h| !h.is_empty())
        && disk.checklist_hash != expected_hash
    {
        return Err(format_checklist_mismatch(
            &state.plan_checklist,
            &disk.checklist_items,
            expected_hash,
            &disk.checklist_hash,
        ));
    }
    if state.plan_checklist.is_empty() {
        state.plan_checklist = disk.checklist_items;
        return Ok(());
    }
    let same_positions = state.plan_checklist.len() == disk.checklist_items.len()
        && state
            .plan_checklist
            .iter()
            .zip(&disk.checklist_items)
            .all(|(e, d)| e.text.trim().to_lowercase() == d.text.trim().to_lowercase());
    if same_positions {
        for (existing, disk_item) in state.plan_checklist.iter_mut().zip(&disk.checklist_items) {
            existing.done = disk_item.done;
        }
        return Ok(());
    }
    for existing in &mut state.plan_checklist {
        let e_norm = existing.text.trim().to_lowercase();
        if let Some(disk_item) = disk
            .checklist_items
            .iter()
            .find(|d| d.text.trim().to_lowercase() == e_norm)
        {
            existing.done = disk_item.done;
        }
    }
    Ok(())
}

pub(crate) fn apply_completed_items(state: &mut ServerState, arguments: &Value) {
    // Disk is the single source of truth when a plan artifact is tracked.
    if state.plan_artifact_path.is_some() {
        return;
    }
    let Some(arr) = arguments.get("completed_items").and_then(|v| v.as_array()) else {
        return;
    };
    for raw in arr.iter().filter_map(|v| v.as_str()) {
        let needle = raw.trim().to_lowercase();
        if needle.is_empty() {
            continue;
        }
        let exact_matches: Vec<usize> = state
            .plan_checklist
            .iter()
            .enumerate()
            .filter(|(_, item)| item.text.trim().to_lowercase() == needle)
            .map(|(i, _)| i)
            .collect();
        if !exact_matches.is_empty() {
            for idx in exact_matches {
                state.plan_checklist[idx].done = true;
            }
            continue;
        }
        if needle.chars().count() < 4 {
            continue;
        }
        let partial_matches: Vec<usize> = state
            .plan_checklist
            .iter()
            .enumerate()
            .filter(|(_, item)| item.text.to_lowercase().contains(&needle))
            .map(|(i, _)| i)
            .collect();
        if partial_matches.len() == 1 {
            state.plan_checklist[partial_matches[0]].done = true;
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
}
