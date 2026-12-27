use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

use crate::mcp::state::ServerState;
use crate::mcp::state::types::PlanChecklistItem;

use super::gate_plan_parser::{
    extract_paths_from_plan_content, find_plan_artifact, is_allowed_plan_artifact_path,
    is_checklist_excluded_heading, parse_heading,
};

#[derive(Debug, Clone, Default)]
pub(crate) struct PlanAnalysis {
    pub target_paths: Vec<String>,
    pub has_critique_section: bool,
    pub has_impact_section: bool,
    pub has_edge_cases_section: bool,
    pub touches_source_code: bool,
    pub checklist_items: Vec<PlanChecklistItem>,
    pub followup_items: Vec<PlanChecklistItem>,
    pub checklist_hash: String,
}

fn is_edge_cases_heading(lower: &str) -> bool {
    [
        "edge case",
        "failure mode",
        "boundary case",
        "function case",
        "function scenario",
        "scenarios",
        "trường hợp biên",
        "tình huống lỗi",
        "case biên",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn plan_touches_source_code(target_paths: &[String]) -> bool {
    target_paths.iter().any(|p| {
        !super::gate_exemptions::is_exempt_from_loc_limit(p)
            && !crate::context::ast::metrics::is_test_file_path(p)
    })
}

fn is_followup_heading(lower: &str) -> bool {
    [
        "discovered follow-ups",
        "discovered followups",
        "discovered follow-up",
        "follow-up items",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn is_critique_heading(lower: &str) -> bool {
    [
        "critical challenge", "critique", "trade-off", "tradeoff", "pushback",
        "risks & trade-offs", "risks and trade-offs", "key risks", "phản biện", "đánh đổi",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn is_impact_heading(lower: &str) -> bool {
    [
        "cross-feature impact", "impact analysis", "cross-feature", "dependent", "overlap",
        "blast radius", "ảnh hưởng", "chồng chéo", "phụ thuộc",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn strip_inline_html_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn is_substantive_plan_line(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }
    let without_comments = strip_inline_html_comments(trimmed);
    let trimmed = without_comments.trim();
    if trimmed.is_empty() {
        return false;
    }
    let body = trimmed
        .trim_start_matches(['-', '*', '+', '>', ' '])
        .trim_start_matches("[ ]")
        .trim_start_matches("[x]")
        .trim_start_matches("[X]")
        .trim();
    if body.is_empty() || body.chars().all(|c| matches!(c, '-' | '_' | '=' | '*' | '|' | ':' | ' ')) {
        return false;
    }
    let norm = body.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '`' | '*')).to_ascii_lowercase();
    !matches!(norm.as_str(), "n/a" | "na" | "none" | "tbd" | "todo" | "nil" | "không có" | "khong co")
        && norm.chars().any(|c| c.is_alphanumeric())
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
    let mut active_edge_cases_level: Option<usize> = None;
    let mut active_followup_level: Option<usize> = None;
    let mut excluded_level: Option<usize> = None;
    let mut critique_chars = 0usize;
    let mut impact_chars = 0usize;
    let mut edge_cases_chars = 0usize;
    let mut critique_lines = 0usize;
    let mut impact_lines = 0usize;
    let mut edge_cases_lines = 0usize;
    let mut shared_only_line = false;
    let mut shared_edge_only_line = false;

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
            if active_edge_cases_level.is_some_and(|l| level <= l) {
                active_edge_cases_level = None;
            }
            if active_followup_level.is_some_and(|l| level <= l) {
                active_followup_level = None;
            }
            if is_checklist_excluded_heading(&lower) {
                excluded_level = Some(level);
            } else if excluded_level.is_some_and(|l| level <= l) {
                excluded_level = None;
            }
            if is_followup_heading(&lower) {
                active_followup_level = Some(level);
            }
            if is_critique_heading(&lower) {
                active_critique_level = Some(level);
            }
            if is_impact_heading(&lower) {
                active_impact_level = Some(level);
            }
            if is_edge_cases_heading(&lower) {
                active_edge_cases_level = Some(level);
            }
            continue;
        }
        if !trimmed.is_empty() {
            if is_substantive_plan_line(trimmed) {
                let len = trimmed.chars().filter(|c| c.is_alphanumeric()).count();
                let in_c = active_critique_level.is_some();
                let in_i = active_impact_level.is_some();
                let in_e = active_edge_cases_level.is_some();
                if in_c {
                    critique_chars += len;
                    critique_lines += 1;
                }
                if in_i {
                    impact_chars += len;
                    impact_lines += 1;
                }
                if in_e {
                    edge_cases_chars += len;
                    edge_cases_lines += 1;
                }
                if in_c && in_i {
                    shared_only_line = true;
                }
                if in_e && (in_c || in_i) {
                    shared_edge_only_line = true;
                }
            }
            if excluded_level.is_none()
                && let Some(item) = parse_checklist_line(trimmed)
            {
                if active_followup_level.is_some() {
                    analysis.followup_items.push(item);
                } else {
                    analysis.checklist_items.push(item);
                }
            }
        }
    }

    let min_chars = 10usize;
    let both_single_shared = shared_only_line && critique_lines == 1 && impact_lines == 1 && critique_chars < 20;
    let edge_single_shared = shared_edge_only_line
        && edge_cases_lines == 1
        && (critique_lines == 1 || impact_lines == 1)
        && edge_cases_chars < 20;
    analysis.touches_source_code = plan_touches_source_code(&analysis.target_paths);
    analysis.has_critique_section = critique_chars >= min_chars && !both_single_shared;
    analysis.has_impact_section = impact_chars >= min_chars && !both_single_shared;
    analysis.has_edge_cases_section = edge_cases_chars >= min_chars && !edge_single_shared;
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
    let resolved_path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        proj_path.join(path)
    };
    let allowed_roots: Vec<&Path> = if !state.workspace_roots.is_empty() {
        state.workspace_roots.iter().map(Path::new).collect()
    } else {
        vec![proj_path]
    };
    if !is_allowed_plan_artifact_path(&allowed_roots, &resolved_path) {
        return if has_lock {
            Err(format!(
                "Approved plan artifact `{}` is outside the active workspace/brain directory. Restore it or re-approve an updated plan with `workflow_gate(action=\"approve_plan\", user_confirmed=true)`.",
                path_str
            ))
        } else {
            Ok(())
        };
    }
    let content = match fs::read_to_string(&resolved_path) {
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
    } else {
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
        } else {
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
        }
    }
    sync_append_only_followups(&mut state.followup_checklist, &disk.followup_items)?;
    Ok(())
}

fn sync_append_only_followups(
    state_followups: &mut Vec<PlanChecklistItem>,
    disk_followups: &[PlanChecklistItem],
) -> Result<(), String> {
    let missing: Vec<&str> = state_followups
        .iter()
        .filter(|e| {
            let norm = e.text.trim().to_lowercase();
            !disk_followups
                .iter()
                .any(|d| d.text.trim().to_lowercase() == norm)
        })
        .map(|e| e.text.as_str())
        .take(6)
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "Discovered Follow-ups section is append-only; previously recorded follow-up item(s) were removed or altered: {}",
            missing.join("; ")
        ));
    }
    for existing in state_followups.iter_mut() {
        let norm = existing.text.trim().to_lowercase();
        if let Some(disk_item) = disk_followups
            .iter()
            .find(|d| d.text.trim().to_lowercase() == norm)
        {
            existing.done = disk_item.done;
        }
    }
    for disk_item in disk_followups {
        let norm = disk_item.text.trim().to_lowercase();
        if !state_followups
            .iter()
            .any(|e| e.text.trim().to_lowercase() == norm)
        {
            state_followups.push(disk_item.clone());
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
