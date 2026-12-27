use serde_json::Value;
use crate::catalog::language_detector::detect_language_fast;
use crate::catalog::store::load_all_skills;
use crate::config::current_config;
use crate::mcp::state::ServerState;
use crate::optimizer::compressor::{compress_markdown, estimate_tokens};
use super::{detect_project_path, ensure_not_cancelled};
pub(crate) use super::skills_gate::clean_skill_identifier;
use super::skills_gate::check_confirmation_gate;
use super::skills_resolver::resolve_skill;

pub(crate) fn handle(
    arguments: Value,
    state: &mut ServerState,
) -> Result<String, (i32, String)> {
    ensure_not_cancelled(state)?;
    let requested_skills: Vec<String> = {
        let val = arguments
            .get("skills")
            .or_else(|| arguments.get("skill"))
            .or_else(|| arguments.get("name"))
            .or_else(|| arguments.get("skill_name"))
            .or_else(|| arguments.get("identifier"));
        if let Some(arr) = val.and_then(|v| v.as_array()) {
            arr.iter().filter_map(|v| v.as_str().map(String::from)).collect()
        } else if let Some(s) = val.and_then(|v| v.as_str()) {
            vec![s.to_string()]
        } else {
            vec![]
        }
    };

    let parse_bool = |val: Option<&Value>| -> bool {
        val.and_then(|v| {
            v.as_bool().or_else(|| {
                v.as_str().map(|s| {
                    let l = s.trim().to_lowercase();
                    matches!(l.as_str(), "true" | "1" | "yes" | "confirmed" | "approved")
                })
            })
        }).unwrap_or(false)
    };

    let user_confirmed = parse_bool(arguments.get("user_confirmed").or_else(|| arguments.get("confirmed")));
    let autonomous = parse_bool(arguments.get("autonomous"));
    let user_msg = arguments.get("user_message").and_then(|u| u.as_str());
    let user_msg_approved = user_msg.map(ServerState::is_approval_message).unwrap_or(false);

    let proposals = std::mem::take(&mut state.pending_skill_proposals);

    let is_skip = |s: &str| -> bool {
        let l = s.trim().to_lowercase();
        matches!(l.as_str(), "none" | "skip" | "no skills" | "none of the above" | "n/a" | "cancel" | "no" | "[]")
    };
    let active_skills: Vec<String> = requested_skills.into_iter().filter(|s| !is_skip(s)).collect();

    let proj_path_arg = arguments
        .get("project_path")
        .and_then(|p| p.as_str())
        .unwrap_or(".");
    let proj_path = detect_project_path(proj_path_arg, state);
    let (auto_select_skills, _) =
        super::micro_rules::resolve_auto_select_skills(proj_path.to_str());
    let is_confirmed = user_confirmed || autonomous || user_msg_approved || auto_select_skills;

    if let Some(gate_block) = check_confirmation_gate(&active_skills, is_confirmed, &proposals, &proj_path, state) {
        return Ok(gate_block);
    }

    let task_arg = arguments
        .get("task")
        .and_then(|t| t.as_str())
        .unwrap_or("");
    let task_to_use = if !task_arg.trim().is_empty() {
        task_arg.trim()
    } else {
        state.active_task.as_deref().unwrap_or("")
    };

    let stage_next_step = match state.workflow_stage.as_str() {
        "Build" => "-> NEXT STEP: Proceed with implementation. Use `project_context(operation=\"read\")` for bounded reads and `workflow_gate(action=\"authorize_edit\", ...)` before editing files.",
        "Fix" => "-> NEXT STEP: Isolate the root cause via `project_context` and authorize targeted edits via `workflow_gate(action=\"authorize_edit\", ...)`.",
        "Test_Recheck" => "-> NEXT STEP: Run empirical tests and static linters via `guidance(operation=\"verify\", ...)`.",
        _ => "-> NEXT STEP: If codebase inspection is needed, use `project_context(operation=\"search\" | \"read\")`. Otherwise, answer directly or proceed to task planning.",
    };

    let resp = if active_skills.is_empty() {
        format!(
            "# Skill Selection\n\nNo skills selected. Proceeding directly to task execution.\n\n{}",
            stage_next_step
        )
    } else {
        let all_skills = load_all_skills(&proj_path);
        const SELECT_SKILLS_TOTAL_TOKEN_BUDGET: usize = 2400;
        let mut loaded_sections = Vec::new();
        let mut budget_skipped = Vec::new();
        let mut loaded_tokens: usize = 0;
        let mut not_found = Vec::new();
        let mut raw_token_acc: usize = 0;

        let cfg = current_config();
        let is_remote = cfg.server.is_remote();
        let client = if is_remote { Some(crate::client::default_client()) } else { None };

        for raw_req in &active_skills {
            let clean_name = clean_skill_identifier(raw_req);
            if clean_name.is_empty() {
                not_found.push(raw_req.clone());
                continue;
            }
            let mut resolved_content: Option<(String, String, String, usize)> = None;

            if let Some(ref c) = client {
                match c.slice_skill(&clean_name, task_to_use) {
                    Ok(slice_res) if !slice_res.content.trim().is_empty() => {
                        let raw_tokens = estimate_tokens(&slice_res.content, false);
                        let capped = crate::catalog::slicing::truncate_markdown_to_token_budget(
                            &slice_res.content,
                            crate::catalog::slicing::SLICE_TOKEN_BUDGET,
                        );
                        resolved_content = Some((
                            clean_name.clone(),
                            capped,
                            " [Remote ML Worker]".to_string(),
                            raw_tokens,
                        ));
                    }
                    Ok(_) => {
                        tracing::warn!("Remote slice returned empty content for {}; fallback to local", clean_name);
                    }
                    Err(e) => {
                        tracing::warn!("Remote slice failed for {}: {}; fallback to local", clean_name, e);
                    }
                }
            }

            if resolved_content.is_none()
                && let Some((canonical_name, content, tag_str)) = resolve_skill(raw_req, &proposals, &all_skills, &proj_path) {
                    let raw_tokens = estimate_tokens(&content, false);
                    let processed = if !task_to_use.is_empty() && !content.is_empty() {
                        crate::catalog::slicing::slice_skill_markdown(&content, task_to_use, 5)
                    } else if !content.is_empty() {
                        let clean = crate::catalog::slicing::strip_yaml_frontmatter(&content);
                        let comp = compress_markdown(clean);
                        crate::catalog::slicing::truncate_markdown_to_token_budget(
                            &comp,
                            crate::catalog::slicing::SLICE_TOKEN_BUDGET,
                        )
                    } else {
                        "*Content empty or unavailable*".to_string()
                    };
                    resolved_content = Some((canonical_name, processed, tag_str.to_string(), raw_tokens));
                }

            if let Some((canonical_name, processed, tag_str, raw_tokens)) = resolved_content {
                let skill_tokens = estimate_tokens(&processed, false);
                if !loaded_sections.is_empty()
                    && loaded_tokens + skill_tokens > SELECT_SKILLS_TOTAL_TOKEN_BUDGET
                {
                    budget_skipped.push(canonical_name);
                    continue;
                }
                crate::mcp::db::log_skill_load(&canonical_name);
                crate::ml::skill_analytics::record_skill_usage(&proj_path, &canonical_name);
                loaded_tokens += skill_tokens;
                raw_token_acc += raw_tokens;
                loaded_sections.push(format!("### Skill: {}{}\n{}", canonical_name, tag_str, processed));
            } else {
                not_found.push(raw_req.clone());
            }
        }

        let profile = detect_language_fast(&proj_path, task_to_use);
        let safety_rules = crate::catalog::slicing::get_language_safety_rules(&profile);

        let mut resp = if loaded_sections.is_empty() {
            format!(
                "# Skill Selection (0 Loaded)\n\nNo requested skills were loaded.\n\n## Language Safety Rules\n{}",
                safety_rules
            )
        } else {
            format!(
                "# Skill Selection Confirmed ({})\n\nLoaded Skills Content:\n\n{}\n\n## Language Safety Rules\n{}",
                loaded_sections.len(),
                loaded_sections.join("\n\n---\n\n"),
                safety_rules
            )
        };

        if !budget_skipped.is_empty() {
            resp.push_str(&format!(
                "\n\nSkills skipped (exceeded {} total token budget per call; call `guidance(operation=\"get\", identifier=\"<skill>\")` without `task` for full content):\n{}",
                SELECT_SKILLS_TOTAL_TOKEN_BUDGET,
                budget_skipped.iter().map(|n| format!("- {}", n)).collect::<Vec<_>>().join("\n")
            ));
        }

        if !not_found.is_empty() {
            resp.push_str(&format!(
                "\n\nSkills not found:\n{}",
                not_found.iter().map(|n| format!("- {}", n)).collect::<Vec<_>>().join("\n")
            ));
        }

        resp.push_str("\n\n");
        resp.push_str(stage_next_step);

        let opt_tokens = estimate_tokens(&resp, false);
        let orig_tokens = raw_token_acc.max(opt_tokens);
        state.last_raw_baseline_tokens = Some(orig_tokens as u64);

        resp
    };
    Ok(resp)
}

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;
