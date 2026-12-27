use serde_json::Value;

use crate::context::cache::project_snapshot;
use crate::mcp::state::ServerState;
use super::{detect_project_architecture, detect_project_path, ensure_indexed, ensure_not_cancelled};
pub use super::pipeline_fast_path::infer_or_normalize_phase;
use super::pipeline_fast_path::{
    build_fast_path_response, is_continuation_task, is_minor_task, is_read_only_inspection_task,
};

pub(crate) fn handle(
    arguments: Value,
    state: &mut ServerState,
) -> Result<String, (i32, String)> {
    ensure_not_cancelled(state)?;
    let raw_task = arguments
        .get("task")
        .and_then(|t| t.as_str())
        .unwrap_or("general task");
    let task = if raw_task.trim().is_empty() {
        "general task"
    } else {
        raw_task.trim()
    };
    let proj_path_arg = arguments
        .get("project_path")
        .and_then(|p| p.as_str())
        .unwrap_or(".");
    let proj_path = detect_project_path(proj_path_arg, state);
    if !state.workspace_roots.is_empty() && !state.is_path_inside_workspace(&proj_path) {
        tracing::warn!(
            "Rejected out-of-workspace project_path '{}' (workspace_roots: {:?})",
            proj_path.display(),
            state.workspace_roots
        );
        return Err((
            -32602,
            format!(
                "Project path '{}' is outside active workspace roots ({:?}).",
                proj_path.display(),
                state.workspace_roots
            ),
        ));
    }
    state.update_project_path(&proj_path);
    state.priority_gate_pass();
    if state.workflow_stage == "Context" {
        state.workflow_stage = "Plan".to_string();
    }

    let task_intent = super::guidance_intent::analyze_query_intent(task, &[]);
    let norm_task = task.to_lowercase().replace('-', "_");
    let is_gen_ui_task = task_intent.slash_commands.iter().any(|c| c == "generative_ui")
        || task_intent.mentioned_skills.iter().any(|s| s == "generative_ui")
        || crate::catalog::language_detector::contains_word(&norm_task, "generative_ui");

    // Optional parent_conversation_id plan delegation for multi-agent edit subagents
    let parent_conv_raw = arguments
        .get("parent_conversation_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(parent_id) = parent_conv_raw {
        if !ServerState::is_valid_session_id(parent_id) {
            return Err((
                -32602,
                format!(
                    "Invalid parent_conversation_id '{}': must contain only safe identifier characters.",
                    parent_id
                ),
            ));
        }
        if !is_gen_ui_task && !is_minor_task(task, &arguments) {
            match crate::mcp::state::sessions::SessionRegistry::global()
                .find_live_parent(parent_id, &proj_path)
            {
                Some((true, false, parent_arch)) => {
                    let _ = ensure_indexed(&proj_path);
                    let arch = parent_arch.unwrap_or_else(|| detect_project_architecture(&proj_path));
                    state.reset_for_new_task();
                    state.priority_gate_pass();
                    state.update_project_path(&proj_path);
                    state.workflow_stage = "Build".to_string();
                    state.plan_approved = true;
                    state.is_fast_path = false;
                    state.delegated_from_parent = Some(parent_id.to_string());
                    state.active_architecture_pattern = Some(arch.clone());
                    state.user_intent_summary = Some(task.to_string());
                    state.active_task = Some(task.to_string());
                    state.active_phase = Some("build".to_string());
                    state.push_recent_task(task);
                    let _ = state.save_to_dir(&proj_path);
                    return Ok(format!(
                        "# Task Pipeline Activated [Delegated From Parent `{}`]\n\n\
                        Task: {} | Workspace: `{}` | Stage: `Build` (`plan_approved: true`, `Pattern: {}`)\n\
                        Inherited parent plan approval. Authorize assigned files via `workflow_gate(action=\"authorize_edit\", relative_paths=[...])` and pass verification with `exit_code=0`.",
                        parent_id,
                        task,
                        proj_path.display(),
                        arch
                    ));
                }
                _ => {
                    return Ok(format!(
                        "# Task Pipeline: BLOCKED (PARENT_PLAN_NOT_APPROVED)\n\n\
                        Status: BLOCKED (PARENT_PLAN_NOT_APPROVED)\n\n\
                        Parent session `{}` does not have an approved non-fast-path plan for `{}`. Ensure the parent runs `workflow_gate(action=\"approve_plan\", user_confirmed=true)` first.",
                        parent_id,
                        proj_path.display()
                    ));
                }
            }
        }
    }

    // Fast-Path Exemption for Minor Tasks (typos, comments, docs, single-file patches)
    if !is_gen_ui_task && is_minor_task(task, &arguments) {
        let pending = state.pending_checklist_items();
        if state.plan_approved && !state.is_fast_path && !pending.is_empty() {
            let items = pending
                .iter()
                .map(|t| format!("- [ ] {}", t))
                .collect::<Vec<_>>()
                .join("\n");
            return Ok(format!(
                "# Task Pipeline: BLOCKED (PLAN_INCOMPLETE)\n\nStatus: BLOCKED (PLAN_INCOMPLETE)\n\nAn approved plan still has {} pending checklist item(s):\n{}\n\nComplete or explicitly cancel the active plan (`workflow_gate(action=\"set_stage\", target_stage=\"Plan\")`) before starting a Minor Task Fast-Path.",
                pending.len(),
                items
            ));
        }
        let _ = ensure_indexed(&proj_path);
        let detected_arch = detect_project_architecture(&proj_path);
        let target_paths = super::gate_edit::extract_target_paths(&arguments);
        let continuing_fast_path = state.is_fast_path
            && state.user_intent_summary.as_deref() == Some(task);

        state.priority_gate_pass();
        if !continuing_fast_path {
            // Preserve existing fast_path_files quota across repeated fast-path calls to prevent slicing multi-file edits.
            let prev_fp_files = if state.is_fast_path {
                state.fast_path_files.clone()
            } else {
                Vec::new()
            };
            state.reset_for_new_task();
            state.fast_path_files = prev_fp_files;
        }
        state.workflow_stage = "Build".to_string();
        state.plan_approved = true;
        state.is_fast_path = true;
        state.active_architecture_pattern = Some(detected_arch.clone());
        state.user_intent_summary = Some(task.to_string());
        state.active_task = Some(task.to_string());
        state.active_phase = Some("build".to_string());
        state.push_recent_task(task);

        let mut fast_resp = build_fast_path_response(task, &proj_path);
        if !target_paths.is_empty() {
            if let Some(blocked_msg) =
                super::gate_edit::enforce_edit_boundaries(&proj_path, &target_paths, false, state)
            {
                let _ = state.save_to_dir(&proj_path);
                return Ok(blocked_msg);
            }
            let batch_report = super::gate_edit_batch::handle_batch_authorize(
                &proj_path,
                &target_paths,
                task,
                &detected_arch,
                false,
                state,
            );
            let _ = state.save_to_dir(&proj_path);
            if batch_report.contains("Status: BLOCKED (")
                || batch_report.contains("FAST_PATH_HIGH_RISK_BLOCKED")
                || !state.plan_approved
            {
                return Ok(batch_report);
            }
            fast_resp.push_str(&format!("\n\n{}", batch_report));
            return Ok(fast_resp);
        }

        let _ = state.save_to_dir(&proj_path);
        return Ok(fast_resp);
    }

    let raw_phase = arguments
        .get("phase")
        .and_then(|p| p.as_str());
    let (mut phase, mut display_phase) = match raw_phase {
        Some("plan") | None => {
            let inferred = infer_or_normalize_phase(raw_phase, task);
            let disp = inferred.clone();
            (inferred, disp)
        }
        Some(explicit) => {
            let normalized = infer_or_normalize_phase(raw_phase, task);
            (normalized, explicit.to_string())
        }
    };

    // Record active phase and auto-reset approval state when starting a new planning phase
    let is_same_task = state.user_intent_summary.as_deref() == Some(task);
    let preserve_active_plan = state.plan_approved
        && matches!(state.workflow_stage.as_str(), "Build" | "Fix" | "Test_Recheck")
        && !state.pending_checklist_items().is_empty()
        && (is_same_task || is_continuation_task(task));
    if (!is_same_task && !preserve_active_plan)
        || (state.is_fast_path && raw_phase == Some("plan"))
        || (phase == "plan"
            && !preserve_active_plan
            && state.workflow_stage != "Build"
            && state.workflow_stage != "Test_Recheck")
    {
        state.reset_for_new_task();
        state.active_phase = Some(phase.clone());
        state.user_intent_summary = Some(task.to_string());
        state.active_task = Some(task.to_string());
        state.push_recent_task(task);
        tracing::info!(
            "Reset workflow stage to 'Plan' and plan_approved to false for new task pipeline execution."
        );
    } else if preserve_active_plan {
        if let Some(prev_phase) = state.active_phase.clone() {
            phase = prev_phase.clone();
            display_phase = prev_phase;
        }
        state.push_recent_task(task);
    } else {
        state.active_phase = Some(phase.clone());
        if (phase == "build" || phase == "fix" || phase == "refactor")
            && state.plan_approved
            && !matches!(state.workflow_stage.as_str(), "Fix" | "Test_Recheck")
        {
            state.workflow_stage = "Build".to_string();
        }
        state.user_intent_summary = Some(task.to_string());
        state.active_task = Some(task.to_string());
        state.push_recent_task(task);
    }
    let effective_task = if preserve_active_plan {
        state
            .active_task
            .as_deref()
            .or(state.user_intent_summary.as_deref())
            .unwrap_or(task)
            .to_string()
    } else {
        task.to_string()
    };

    // Fast-path file count: use existing code_graph.db count if present, else snapshot
    let file_count = {
        let db_path = proj_path.join(".agent-context").join("code_graph.db");
        if db_path.exists() {
            if let Ok(db) = crate::context::db::CodeGraphDb::open_read_only(&db_path) {
                db.conn
                    .query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))
                    .map(|c| c as usize)
                    .unwrap_or(0)
            } else {
                0
            }
        } else {
            0
        }
    };
    let file_count = if file_count > 0 {
        file_count
    } else {
        project_snapshot(&proj_path).files.len()
    };
    ensure_not_cancelled(state)?;
    let _ = ensure_indexed(&proj_path);

    let detected_arch = detect_project_architecture(&proj_path);
    state.active_architecture_pattern = Some(detected_arch.clone());

    // Keep Planning & Critique mandates visible whenever Plan approval is still required,
    // even when task keyword inference picked "build"/"fix"/"refactor".
    let rules_phase = if state.workflow_stage == "Plan" && !state.plan_approved {
        "plan"
    } else {
        phase.as_str()
    };
    let core_rules_checklist = crate::catalog::rules::get_phase_rules(rules_phase);

    let dynamic_blueprint = crate::catalog::blueprint::generate_dynamic_blueprint(&proj_path, &effective_task, &detected_arch);
    let relevant_learnings = crate::mcp::learnings::get_semantic_relevant_learnings(
        &proj_path,
        &effective_task,
        3,
        crate::mcp::learnings::DEFAULT_LEARNINGS_SIMILARITY_THRESHOLD,
    );

    let learnings_section = if relevant_learnings.is_empty() {
        String::new()
    } else {
        format!("\n\n## Project Memorized Learnings\n{}", relevant_learnings.join("\n"))
    };

    let blueprint_section = if dynamic_blueprint.trim().is_empty() {
        String::new()
    } else {
        format!("\n{}", dynamic_blueprint.trim_end())
    };

    let (auto_select_on, _) = super::micro_rules::resolve_auto_select_skills(proj_path.to_str());
    let should_bundle_skills = matches!(raw_phase, None | Some("plan"));
    let skip_readonly_skills =
        is_read_only_inspection_task(&effective_task) && task_intent.mentioned_skills.is_empty();
    let skills_section = if should_bundle_skills && !skip_readonly_skills {
        match super::guidance_search::handle_search(&arguments, &effective_task, state) {
            Ok(out) => {
                if auto_select_on && out.contains("SKILL_AUTO_SELECT:") {
                    let chosen: Vec<String> = state
                        .pending_skill_proposals
                        .iter()
                        .filter(|(name, _, score)| {
                            *score >= 0.75 || task_intent.mentioned_skills.iter().any(|m| m == name)
                        })
                        .take(2)
                        .map(|(name, _, _)| name.clone())
                        .collect();
                    let saved_proposals = std::mem::take(&mut state.pending_skill_proposals);
                    if chosen.is_empty() {
                        String::new()
                    } else {
                        state.pending_skill_proposals = saved_proposals;
                        let sel_args = serde_json::json!({
                            "skills": chosen,
                            "task": effective_task,
                            "project_path": proj_path.to_str().unwrap_or("."),
                            "autonomous": true
                        });
                        match super::skills::handle(sel_args, state) {
                            Ok(loaded) => {
                                state.pending_skill_proposals.clear();
                                format!("\n\n### Auto-Loaded Skills ({})\n{}", chosen.join(", "), loaded)
                            }
                            Err(_) => {
                                state.pending_skill_proposals.clear();
                                String::new()
                            }
                        }
                    }
                } else {
                    format!("\n\n{}", out)
                }
            }
            Err(_) => String::new(),
        }
    } else if should_bundle_skills && skip_readonly_skills {
        state.pending_skill_proposals.clear();
        "\n\n> Read-only inspection detected; skipped skill proposal (call `guidance(operation=\"search\")` explicitly if domain guidance is needed).".to_string()
    } else {
        String::new()
    };

    let next_step_prompt = if !skills_section.is_empty() {
        if skills_section.contains("SKILL_AUTO_SELECT:")
            || skills_section.contains("SKILL_PROPOSAL: MANDATORY USER INTERACTION REQUIRED")
            || skills_section.contains("-> NEXT STEP:")
        {
            ""
        } else {
            "-> NEXT STEP: Skill discovery complete. Proceed to planning or `project_context`."
        }
    } else if state.workflow_stage == "Plan" && !state.plan_approved {
        "-> NEXT STEP: Critique trade-offs/impact, run `validate_plan`, present `implementation_plan.md`, await approval."
    } else if phase == "plan" {
        "-> NEXT STEP: Call `guidance(operation=\"search\", query=\"...\")`; follow its `SKILL_AUTO_SELECT` (auto-pick) or `SKILL_PROPOSAL` (ask_question) directive."
    } else if phase == "build" || phase == "fix" || phase == "refactor" {
        "-> NEXT STEP: Inspect via `project_context`; authorize edits via `workflow_gate(action=\"authorize_edit\", ...)`."
    } else if phase == "test" {
        "-> NEXT STEP: Verify via `guidance(operation=\"verify\", verification_command=\"...\", expected_output_keyword=\"...\")`."
    } else if phase == "review" {
        "-> NEXT STEP: Inspect changes via `project_context(operation=\"read\")` and run static linters."
    } else {
        "-> NEXT STEP: Inspect via `project_context` or proceed to planning."
    };

    let indexing_suffix = if crate::context::graph_rag::jit_sync::is_indexing(&proj_path) {
        ", indexing"
    } else {
        ""
    };

    let trailing_next = if next_step_prompt.is_empty() {
        String::new()
    } else {
        format!("\n\n{}", next_step_prompt)
    };
    state.last_raw_baseline_tokens = Some(800);
    let _ = state.save_to_dir(&proj_path);
    Ok(format!(
        "# Task Pipeline Activated\n\nTask: {} | Active Phase: {} | Project: {} ({} files{}) | Priority Gate: PASSED{}{}\n\n## Architecture Guidance\nPattern: {}\n\n{}{}{}",
        effective_task,
        display_phase,
        proj_path.display(),
        file_count,
        indexing_suffix,
        learnings_section,
        blueprint_section,
        detected_arch,
        core_rules_checklist,
        skills_section,
        trailing_next
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_infer_or_normalize_phase() {
        assert_eq!(infer_or_normalize_phase(Some("implement"), "any task"), "build");
        assert_eq!(infer_or_normalize_phase(Some("debug"), "any task"), "fix");
        assert_eq!(infer_or_normalize_phase(Some("verify"), "any task"), "test");
        assert_eq!(infer_or_normalize_phase(Some("audit"), "any task"), "review");

        // Explicit phase="plan" is honored strictly even when task mentions fix/error/audit
        assert_eq!(infer_or_normalize_phase(Some("plan"), "Fix crash on startup"), "plan");
        assert_eq!(infer_or_normalize_phase(Some("plan"), "Code review for security audit"), "plan");

        // Auto inference from task applies when phase is omitted (None)
        assert_eq!(infer_or_normalize_phase(None, "Fix crash on startup"), "fix");
        assert_eq!(infer_or_normalize_phase(None, "Sửa lỗi crash"), "fix");
        assert_eq!(infer_or_normalize_phase(None, "Write unit test for auth"), "test");
        assert_eq!(infer_or_normalize_phase(None, "Code review for security"), "review");
        assert_eq!(infer_or_normalize_phase(None, "Refactor scanner into sub-modules"), "refactor");
        assert_eq!(infer_or_normalize_phase(None, "Triển khai tính năng mới"), "build");

        // Explicit plan in task preserves plan
        assert_eq!(infer_or_normalize_phase(None, "Lên kế hoạch sửa lỗi crash"), "plan");
        assert_eq!(infer_or_normalize_phase(None, "Design architecture for payment"), "plan");
        assert_eq!(infer_or_normalize_phase(None, "general planning task"), "plan");
    }

    #[test]
    fn test_task_pipeline_bundles_skill_discovery() {
        let temp_dir = std::env::temp_dir().join(format!("pipeline_bundle_test_{}", std::process::id()));
        let skill_dir = temp_dir.join(".agents").join("skills").join("sql-safety");
        let _ = std::fs::create_dir_all(&skill_dir);
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: sql-safety\ndescription: SQL safety rules.\n---\n# SQL Safety\nUse parameterized queries.\n",
        ).unwrap();

        // Auto Skill Selection ON (default): exact mention inline-loads skill and clears pending proposals.
        let mut state = ServerState::new();
        let out = handle(
            serde_json::json!({
                "task": "Use sql-safety to fix SQL queries",
                "project_path": temp_dir.to_str().unwrap(),
                "phase": "plan"
            }),
            &mut state,
        ).unwrap();
        assert!(
            out.contains("Auto-Loaded Skills (") || out.contains("Skill Search Results"),
            "got: {out}"
        );
        assert!(out.contains("sql-safety"));
        assert!(!out.contains("SKILL_AUTO_SELECT:"));
        assert!(state.pending_skill_proposals.is_empty());
        assert!(!out.contains("Call `guidance(operation=\"search\""));

        // Auto Skill Selection ON with 0 high-confidence/mentioned hits clears pending proposals without SKILL_AUTO_SELECT.
        let mut state_no_hit = ServerState::new();
        let out_no_hit = handle(
            serde_json::json!({
                "task": "Adjust spacing constants in table header layout",
                "project_path": temp_dir.to_str().unwrap(),
                "phase": "plan"
            }),
            &mut state_no_hit,
        ).unwrap();
        assert!(!out_no_hit.contains("SKILL_AUTO_SELECT:"), "must not emit SKILL_AUTO_SELECT: {out_no_hit}");
        assert!(state_no_hit.pending_skill_proposals.is_empty(), "must clear pending proposals on 0 hits");

        // Auto Skill Selection OFF: keeps SKILL_PROPOSAL interactive flow.
        let ctx_dir = temp_dir.join(".agent-context");
        std::fs::create_dir_all(&ctx_dir).unwrap();
        std::fs::write(ctx_dir.join("tool_rules.toml"), "auto_select_skills = false\n").unwrap();
        let mut state_off = ServerState::new();
        let out_off = handle(
            serde_json::json!({
                "task": "Use sql-safety to fix SQL queries",
                "project_path": temp_dir.to_str().unwrap(),
                "phase": "plan"
            }),
            &mut state_off,
        ).unwrap();
        let _ = std::fs::remove_dir_all(&temp_dir);
        assert!(out_off.contains("SKILL_PROPOSAL"), "expected SKILL_PROPOSAL when auto-select OFF, got: {out_off}");

        let ro_dir = std::env::temp_dir().join(format!("pipeline_ro_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ro_dir);
        std::fs::create_dir_all(&ro_dir).unwrap();
        let ro_out = handle(
            serde_json::json!({
                "task": "Read-only trace of JWTMiddleware data flow without editing",
                "project_path": ro_dir.to_str().unwrap(),
                "phase": "plan"
            }),
            &mut ServerState::new(),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&ro_dir);
        assert!(ro_out.contains("Active Phase: plan"), "explicit plan hijacked: {ro_out}");
        assert!(ro_out.contains("skipped skill proposal"), "read-only skill noise not suppressed: {ro_out}");
    }

    #[test]
    fn test_pipeline_project_switch_reset_and_approval_flow() {
        let base = std::env::temp_dir().join(format!("ag_pipe_flows_{}", std::process::id()));
        let (repo_a, repo_b) = (base.join("repo_a"), base.join("repo_b"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&repo_a).unwrap();
        std::fs::create_dir_all(&repo_b).unwrap();

        // 1. Project switch does not leak had_prior_plan_turn
        let mut s_sw = ServerState::new();
        handle(serde_json::json!({ "task": "Plan feature A", "project_path": repo_a.to_str().unwrap(), "phase": "plan" }), &mut s_sw).unwrap();
        assert_eq!(s_sw.workflow_stage, "Plan");
        handle(serde_json::json!({ "task": "ok", "project_path": repo_b.to_str().unwrap(), "phase": "plan" }), &mut s_sw).unwrap();
        assert!(!s_sw.plan_approved && s_sw.workflow_stage == "Plan");

        // 2. New task with build/implement phase resets prior state
        let mut s_rst = ServerState::new();
        s_rst.update_project_path(&repo_a);
        s_rst.workflow_stage = "Build".to_string();
        s_rst.plan_approved = true;
        s_rst.edit_authorized = true;
        s_rst.is_fast_path = true;
        s_rst.verification_passed = true;
        s_rst.user_intent_summary = Some("Old task".to_string());
        s_rst.queue_deferred_authorization(&["src/old.rs".to_string()]);
        s_rst.pending_skill_proposals = vec![("old-skill".to_string(), "old-skill/SKILL.md".to_string(), 0.9)];
        handle(serde_json::json!({ "task": "Implement brand new billing service", "project_path": repo_a.to_str().unwrap(), "phase": "implement" }), &mut s_rst).unwrap();
        assert_eq!(s_rst.workflow_stage, "Plan");
        assert!(!s_rst.plan_approved && !s_rst.edit_authorized && !s_rst.is_fast_path && !s_rst.verification_passed);
        assert!(s_rst.deferred_authorized_paths.is_empty() && s_rst.pending_skill_proposals.is_empty());

        // 3. Approval-like task text does not auto-approve plan; explicit workflow_gate(approve_plan) is required
        let mut s_app = ServerState::new();
        s_app.update_project_path(&repo_b);
        s_app.workflow_stage = "Plan".to_string();
        s_app.user_intent_summary = Some("Build payment webhook".to_string());
        s_app.active_task = Some("Build payment webhook".to_string());
        let out = handle(serde_json::json!({ "task": "Proceed", "project_path": repo_b.to_str().unwrap(), "phase": "plan" }), &mut s_app).unwrap();
        assert_eq!(s_app.workflow_stage, "Plan");
        assert!(!s_app.plan_approved && !out.contains("Active Phase: build"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_pipeline_rejects_out_of_workspace_project_path() {
        let base = std::env::temp_dir().join(format!("ag_pipe_oow_{}", std::process::id()));
        let repo_a = base.join("repo_a");
        let repo_b = base.join("repo_b");
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(&repo_a);
        let _ = std::fs::create_dir_all(&repo_b);

        let mut state = ServerState::new();
        state.workspace_roots = vec![repo_a.to_string_lossy().to_string()];

        let err = handle(
            serde_json::json!({
                "task": "Inspect foreign repo",
                "project_path": repo_b.to_str().unwrap()
            }),
            &mut state,
        )
        .unwrap_err();
        assert_eq!(err.0, -32602);
        assert!(err.1.contains("outside active workspace roots"));

        let _ = std::fs::remove_dir_all(&base);
    }
}