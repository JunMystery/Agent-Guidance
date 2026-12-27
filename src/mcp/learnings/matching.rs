use anyhow::Result;
use std::fs;
use std::path::{Component, Path, PathBuf};
use tracing::info;

use crate::mcp::state::ServerState;
use super::{LearningItem, parse_learnings_file, handoff_file_path, write_file_atomically};

/// Default cosine similarity threshold calibrated for `Snowflake/snowflake-arctic-embed-s`.
pub const DEFAULT_LEARNINGS_SIMILARITY_THRESHOLD: f32 = 0.65;

/// Matches category keywords when ML embeddings are offline.
pub fn match_category_keywords(items: &[LearningItem], task: &str, limit: usize) -> Vec<String> {
    if limit == 0 || items.is_empty() {
        return Vec::new();
    }
    let task_lower = task.to_lowercase();
    let mut target_categories: Vec<&str> = Vec::new();

    if task_lower.contains("test")
        || task_lower.contains("cargo test")
        || task_lower.contains("bench")
        || task_lower.contains("mock")
        || task_lower.contains("build")
        || task_lower.contains("lint")
        || task_lower.contains("clippy")
    {
        target_categories.push("build_test");
    }
    if task_lower.contains("arch")
        || task_lower.contains("pattern")
        || task_lower.contains("layer")
        || task_lower.contains("module")
        || task_lower.contains("structure")
    {
        target_categories.push("architecture");
        target_categories.push("arch");
    }
    if task_lower.contains("env")
        || task_lower.contains("path")
        || task_lower.contains("config")
        || task_lower.contains("setup")
    {
        target_categories.push("environment");
        target_categories.push("env");
    }
    if task_lower.contains("domain")
        || task_lower.contains("logic")
        || task_lower.contains("business")
        || task_lower.contains("rule")
    {
        target_categories.push("domain_rule");
        target_categories.push("domain");
    }
    if task_lower.contains("error")
        || task_lower.contains("bug")
        || task_lower.contains("fail")
        || task_lower.contains("panic")
        || task_lower.contains("fix")
        || task_lower.contains("gotcha")
    {
        target_categories.push("general");
        target_categories.push("gotcha");
    }

    if target_categories.is_empty() {
        return Vec::new();
    }

    let mut pinned_matched: Vec<&LearningItem> = Vec::new();
    let mut transient_matched: Vec<&LearningItem> = Vec::new();
    for item in items.iter().rev() {
        let cat_lower = item.category.to_lowercase();
        if target_categories.iter().any(|c| *c == cat_lower) {
            if item.is_pinned {
                pinned_matched.push(item);
            } else {
                transient_matched.push(item);
            }
        }
    }

    pinned_matched
        .into_iter()
        .chain(transient_matched)
        .take(limit)
        .map(|i| {
            let cat_label = if i.is_pinned {
                format!("PINNED:{}", i.category)
            } else {
                i.category.clone()
            };
            format!("- [{}] {}", cat_label, i.content)
        })
        .collect()
}

/// Retrieves the top `limit` relevant project learnings using hybrid scoring (semantic vector + recency),
/// falling back to category keyword matching when offline, or returning empty in Strict Context mode.
pub fn get_semantic_relevant_learnings(
    proj_path: &Path,
    task: &str,
    limit: usize,
    threshold: f32,
) -> Vec<String> {
    let items = parse_learnings_file(proj_path);
    if items.is_empty() || task.trim().is_empty() || limit == 0 {
        return Vec::new();
    }

    let total = items.len();

    // Tier 1: Try ML Embeddings Vector Search (remote GPU worker in remote mode, else local model)
    let texts: Vec<String> = items
        .iter()
        .map(|item| format!("{}: {}", item.category, item.content))
        .collect();
    let text_refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
    let embed_pair: Option<(Vec<f32>, Vec<Vec<f32>>)> = if crate::config::is_remote_mode() {
        let client = crate::client::default_client();
        client.embed_texts(&[task], "query").ok().and_then(|(_, mut qv)| {
            let task_vec = qv.pop()?;
            let (_, item_vecs) = client.embed_texts(&text_refs, "passage").ok()?;
            Some((task_vec, item_vecs))
        })
    } else {
        crate::ml::embeddings::try_cached_model().and_then(|model| {
            let task_vec = model.embed_text(task, Some("query")).ok()?;
            let item_vecs = model.embed_batch(&text_refs, Some("passage"), 32).ok()?;
            Some((task_vec, item_vecs))
        })
    };

    if let Some((task_vec, item_vecs)) = embed_pair
        && item_vecs.len() == items.len()
    {
        let mut scored: Vec<(bool, f32, &LearningItem)> = Vec::with_capacity(items.len());

        for (idx, (item, item_vec)) in items.iter().zip(item_vecs.iter()).enumerate() {
            let sim = crate::ml::embeddings::cosine_similarity(&task_vec, item_vec);
            let recency_weight = (idx + 1) as f32 / total as f32;
            let pin_boost = if item.is_pinned { 0.15 } else { 0.0 };
            let hybrid_score = 0.8 * sim + 0.2 * recency_weight + pin_boost;

            if sim >= threshold {
                scored.push((item.is_pinned, hybrid_score, item));
            }
        }

        if !scored.is_empty() {
            scored.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
            });
            return scored
                .into_iter()
                .take(limit)
                .map(|(_, _, i)| {
                    let cat_label = if i.is_pinned {
                        format!("PINNED:{}", i.category)
                    } else {
                        i.category.clone()
                    };
                    format!("- [{}] {}", cat_label, i.content)
                })
                .collect();
        } else {
            // Strict Context: no items met threshold
            return Vec::new();
        }
    }

    // Tier 2: Category Keyword Matching Fallback (when ML offline / weights unavailable)
    let keyword_results = match_category_keywords(&items, task, limit);
    if !keyword_results.is_empty() {
        return keyword_results;
    }

    // Tier 3: Strict Context empty return
    Vec::new()
}

/// Computes multiset line delta (additions, deletions) between two texts, handling duplicate lines.
pub fn compute_line_delta(original: &str, current: &str) -> (usize, usize) {
    use std::collections::HashMap;
    let mut orig_counts: HashMap<&str, usize> = HashMap::new();
    for line in original.lines() {
        *orig_counts.entry(line).or_insert(0) += 1;
    }

    let mut additions = 0usize;
    for line in current.lines() {
        if let Some(cnt) = orig_counts.get_mut(line)
            && *cnt > 0
        {
            *cnt -= 1;
            continue;
        }
        additions += 1;
    }
    let deletions: usize = orig_counts.values().sum();
    (additions, deletions)
}

fn resolve_snapshot_file(proj_path: &Path, snapshots_dir: &Path, file: &str) -> Option<PathBuf> {
    let trimmed = file.trim();
    if trimmed.is_empty() || trimmed.contains("..") {
        return None;
    }
    let candidate = Path::new(trimmed);
    let rel = if candidate.is_absolute() {
        let can_proj = proj_path.canonicalize().ok();
        candidate
            .strip_prefix(proj_path)
            .ok()
            .or_else(|| can_proj.as_ref().and_then(|cp| candidate.strip_prefix(cp).ok()))
            .map(Path::to_path_buf)
            .or_else(|| {
                let can_cand = candidate.canonicalize().ok()?;
                can_cand
                    .strip_prefix(can_proj.as_ref()?)
                    .ok()
                    .map(Path::to_path_buf)
            })?
    } else {
        candidate.to_path_buf()
    };

    if rel.as_os_str().is_empty()
        || !rel.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }

    let snap_file = snapshots_dir.join(&rel);
    if snap_file.is_file() {
        Some(snap_file)
    } else {
        None
    }
}

/// Promotes any authorized files that were modified, newly created, or deleted since their
/// pre-edit session snapshot into `state.modified_files` so diff, handoff, test advisories,
/// and co-change tracking stay accurate.
pub fn promote_snapshot_changed_files(proj_path: &Path, state: &mut ServerState) {
    if state.authorized_files.is_empty() {
        return;
    }
    let snapshots_dir = crate::mcp::snapshots::get_session_snapshot_dir(proj_path, &state.session_id);
    let authorized = state.authorized_files.clone();
    for file in authorized {
        if state.has_modified_file(&file) {
            continue;
        }
        let Ok(curr_path) = crate::mcp::tools::validate_path(proj_path, &file) else {
            continue;
        };
        let snap_opt = resolve_snapshot_file(proj_path, &snapshots_dir, &file);
        match (snap_opt, curr_path.is_file()) {
            (Some(snap_path), true) => {
                if let (Ok(orig), Ok(curr)) = (fs::read(&snap_path), fs::read(&curr_path))
                    && orig != curr
                {
                    state.record_modified_file(&file);
                }
            }
            (Some(_), false) | (None, true) => {
                // Deleted tracked file or newly created file without a pre-edit snapshot.
                state.record_modified_file(&file);
            }
            (None, false) => {}
        }
    }
}

/// Generates a comprehensive markdown modification summary for the active session.
pub fn generate_session_diff_summary(proj_path: &Path, state: &ServerState) -> String {
    if state.modified_files.is_empty() {
        return format!(
            "# Session Modification Summary\n\n- Active Session ID: `{}`\n- Total Files Modified: 0\n\n*No files have been modified in this session yet.*",
            state.session_id
        );
    }

    let mut table = String::from("| File Path | Impact Risk | Snapshot Available | Lines Delta |\n| :--- | :---: | :---: | :---: |\n");
    let snapshots_dir = crate::mcp::snapshots::get_session_snapshot_dir(proj_path, &state.session_id);

    for file in &state.modified_files {
        let impact = crate::mcp::impact::assess_file_risk(proj_path, file);
        let snap_file = resolve_snapshot_file(proj_path, &snapshots_dir, file);
        let snap_str = if snap_file.is_some() { "Yes" } else { "No" };

        let curr_content = match crate::mcp::tools::validate_path(proj_path, file) {
            Ok(curr_file_path) => fs::read_to_string(&curr_file_path).unwrap_or_default(),
            Err(_) => String::new(),
        };

        let delta_str = if let Some(ref snap_path) = snap_file {
            let orig_content = fs::read_to_string(snap_path).unwrap_or_default();
            let (adds, dels) = compute_line_delta(&orig_content, &curr_content);
            format!("+{} / -{}", adds, dels)
        } else {
            let lines = curr_content.lines().count();
            format!("+{} / -0", lines)
        };

        table.push_str(&format!(
            "| `{}` | {:?} | {} | {} |\n",
            file, impact.risk_level, snap_str, delta_str
        ));
    }

    format!(
        "# Session Modification Summary\n\n- Active Session ID: `{}`\n- Total Files Modified: {}\n\n{}\n**Handoff Command**: Call `session_continuity(operation=\"handoff\", next_action=\"...\")` to conclude session.",
        state.session_id,
        state.modified_files.len(),
        table
    )
}

/// Writes and returns a concise Cross-Agent Handoff Summary document.
pub fn write_handoff_summary(proj_path: &Path, state: &ServerState, next_action: &str) -> Result<String> {
    let handoff_path = handoff_file_path(proj_path);

    let next_step = if next_action.trim().is_empty() {
        "Inspect recent changes via `project_context(operation=\"read\")` and continue task execution."
    } else {
        next_action.trim()
    };

    let modified_section = if state.modified_files.is_empty() {
        "None (No files modified during this session).".to_string()
    } else {
        let mut table = String::from("| File Path | Impact Risk | Snapshot Available |\n| :--- | :---: | :---: |\n");
        let snapshots_dir = crate::mcp::snapshots::get_session_snapshot_dir(proj_path, &state.session_id);
        for file in &state.modified_files {
            let impact = crate::mcp::impact::assess_file_risk(proj_path, file);
            let has_snap = if resolve_snapshot_file(proj_path, &snapshots_dir, file).is_some() {
                "Yes"
            } else {
                "No"
            };
            table.push_str(&format!("| `{}` | {:?} | {} |\n", file, impact.risk_level, has_snap));
        }
        table
    };

    let pending_items = state.pending_checklist_items();
    let plan_section = if state.plan_artifact_path.is_some() || !pending_items.is_empty() {
        let artifact = state.plan_artifact_path.as_deref().unwrap_or("(in-memory)");
        let lock = state
            .plan_checklist_hash
            .as_deref()
            .filter(|h| !h.is_empty())
            .map(|h| format!("`{}`", crate::mcp::tools::gate_plan_parser::short_lock_hash(h)))
            .unwrap_or_else(|| "none".to_string());
        let list = if pending_items.is_empty() {
            "All tracked checklist items completed.".to_string()
        } else {
            pending_items
                .iter()
                .map(|t| format!("- [ ] {}", t))
                .collect::<Vec<_>>()
                .join("\n")
        };
        format!(
            "\n\n## Plan Tracking\n- Artifact: `{}`\n- Checklist Lock: {}\n- Pending Items ({}):\n{}",
            artifact,
            lock,
            pending_items.len(),
            list
        )
    } else {
        String::new()
    };

    let impacted_section = if !state.impacted_related_files.is_empty() {
        format!(
            "\n\n## Impacted Related Files\n{}",
            state
                .impacted_related_files
                .iter()
                .take(15)
                .map(|f| format!("- `{}`", f))
                .collect::<Vec<_>>()
                .join("\n")
        )
    } else {
        String::new()
    };

    let summary = format!(
        "# Cross-Agent Handoff Protocol\n\n- Active Session ID: `{}`\n- Workflow Stage: `{}` (Plan Approved: {})\n- Active Architecture Pattern: `{}`\n- Total Tool Calls: {}\n\n## Modified Files in This Session:\n{}\n\n## Target Goal / Intent:\n{}{}{}\n\n## Next Action for Incoming Agent:\n{}\n\n---\n*Written to `.agent-context/handoff.md` for zero-delay multi-IDE handoff.*",
        state.session_id,
        state.workflow_stage,
        state.plan_approved,
        state.active_architecture_pattern.as_deref().unwrap_or("Auto"),
        state.tool_calls,
        modified_section,
        state.user_intent_summary.as_deref().unwrap_or("Active development task in progress."),
        plan_section,
        impacted_section,
        next_step
    );

    write_file_atomically(&handoff_path, &summary)?;
    info!("Saved cross-agent handoff summary to `.agent-context/handoff.md`");
    Ok(summary)
}

#[cfg(test)]
mod matching_tests {
    use super::*;

    #[test]
    fn test_session_diff_and_handoff_resolve_real_snapshots() {
        let temp_dir = std::env::temp_dir().join(format!(
            "ag_matching_snap_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        let src_dir = temp_dir.join("src");
        fs::create_dir_all(&src_dir).unwrap();

        let rel_path = "src/example.rs";
        let file_path = temp_dir.join(rel_path);
        fs::write(&file_path, "line 1\nline 2\nline 3\n").unwrap();

        let mut state = ServerState::new();
        state.session_id = "sess.pass7:test".to_string();
        let created =
            crate::mcp::snapshots::create_file_snapshot(&temp_dir, rel_path, &state.session_id)
                .unwrap();
        assert!(created);

        fs::write(&file_path, "line 1\nline 2 edited\nline 3\nline 4\n").unwrap();
        state.record_modified_file(rel_path);
        state.record_modified_file("../escape.rs");

        let diff_summary = generate_session_diff_summary(&temp_dir, &state);
        assert!(
            diff_summary.contains("| `src/example.rs` |") && diff_summary.contains("| Yes | +2 / -1 |"),
            "Expected snapshot Yes and +2 / -1 delta, got:\n{}",
            diff_summary
        );
        assert!(
            diff_summary.contains("| `../escape.rs` |") && diff_summary.contains("| No |"),
            "Expected traversal path to report No snapshot, got:\n{}",
            diff_summary
        );

        let handoff = write_handoff_summary(&temp_dir, &state, "Continue Pass 7").unwrap();
        assert!(
            handoff.contains("| `src/example.rs` |") && handoff.contains("| Yes |"),
            "Expected handoff summary to find snapshot, got:\n{}",
            handoff
        );
        assert!(handoff_file_path(&temp_dir).is_file());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_parse_learnings_non_ascii_header_no_panic() {
        let temp_dir = std::env::temp_dir().join(format!(
            "ag_learnings_utf8_header_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        let learnings_path = super::super::learnings_file_path(&temp_dir);
        let content = "## [pinned:arch]\n- Keep modules cohesive\n## [\u{00df}123456]\n- Safe non-ascii header\n## [a\u{00e9}\u{00e9}\u{00e9}\u{00e9}]\n- Multi-byte boundary test\n";
        write_file_atomically(&learnings_path, content).unwrap();

        let items = parse_learnings_file(&temp_dir);
        assert_eq!(items.len(), 3);
        assert!(items[0].is_pinned);
        assert_eq!(items[0].category, "arch");
        assert!(!items[1].is_pinned);
        assert_eq!(items[1].category, "\u{00df}123456");
        assert!(!items[2].is_pinned);

        let _ = fs::remove_dir_all(&temp_dir);
    }
}

