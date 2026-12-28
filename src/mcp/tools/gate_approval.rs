use serde_json::Value;
use std::path::Path;

use crate::mcp::state::ServerState;
use crate::mcp::state::permissions::is_valid_architecture_pattern;
use super::helpers::resolve_architecture_pattern;

#[cfg(test)]
pub(crate) use super::gate_verification::output_indicates_failure;
pub(crate) use super::gate_verification::handle_pass_verification;

fn validate_approval_not_question_response(user_msg: Option<&str>) -> Option<String> {
    if let Some(msg) = user_msg {
        let msg_trimmed = msg.trim();
        if msg_trimmed.starts_with("A1:")
            || msg_trimmed.starts_with("A:")
            || msg_trimmed.contains("\nA1:")
            || msg_trimmed.contains("\nA2:")
        {
            return Some("# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED | Error: QUESTION_RESPONSE_NOT_PLAN_APPROVAL: Answering an `ask_question` prompt (/grill-me) is design feedback, NOT plan approval. Synthesize decisions into `implementation_plan.md` (`RequestFeedback: true`) in a standalone turn and wait for explicit user approval (Proceed button).".to_string());
        }
    }

    None
}

fn format_checklist_note(state: &ServerState) -> String {
    if state.plan_checklist.is_empty() {
        return String::new();
    }
    let lock_suffix = state
        .plan_checklist_hash
        .as_deref()
        .filter(|h| !h.is_empty())
        .map(|h| format!(" [Lock: {}]", super::gate_plan_parser::short_lock_hash(h)))
        .unwrap_or_default();
    format!(
        "\nPlan Checklist Tracked: {} item(s) ({} pending).{}",
        state.plan_checklist.len(),
        state.pending_checklist_items().len(),
        lock_suffix
    )
}

fn lock_approved_plan(
    state: &mut ServerState,
    plan_analysis: &Option<(super::gate_plan_parser::PlanAnalysis, std::path::PathBuf)>,
) {
    if let Some((analysis, plan_path)) = plan_analysis {
        state.plan_artifact_path = Some(plan_path.to_string_lossy().to_string());
        state.plan_checklist = analysis.checklist_items.clone();
        state.followup_checklist = analysis.followup_items.clone();
        state.plan_checklist_hash = (!analysis.checklist_hash.is_empty())
            .then(|| analysis.checklist_hash.clone());
    } else {
        state.plan_artifact_path = None;
        state.plan_checklist.clear();
        state.followup_checklist.clear();
        state.plan_checklist_hash = None;
    }
}

/// Validates plan artifact presence, critique/impact sections, and checklist before plan approval.
pub(crate) fn validate_plan_for_approval(
    action: &str,
    proj_path: &Path,
    arguments: &Value,
    state: &ServerState,
) -> Result<Option<(super::gate_plan_parser::PlanAnalysis, std::path::PathBuf)>, String> {
    let cfg = crate::context::quality::config::load_project_config(proj_path);
    let require_critique = cfg.effective_require_plan_critique();
    let require_completion = cfg.effective_require_plan_completion();
    let explicit_artifact = arguments
        .get("artifact_path")
        .or_else(|| arguments.get("plan_path"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let plan_analysis =
        super::gate_plan_parser::analyze_plan_artifact(proj_path, arguments, state);

    let Some((ref analysis, ref plan_path)) = plan_analysis else {
        if explicit_artifact.is_some() {
            return Err(format!(
                "# Workflow Gate: [{}]\n\nStatus: BLOCKED (PLAN_ARTIFACT_NOT_FOUND)\n\nSpecified `artifact_path` (`{}`) could not be found or read inside the workspace/brain directory.",
                action,
                explicit_artifact.unwrap_or("")
            ));
        }
        return Ok(None);
    };

    let mut missing = Vec::new();
    if require_critique {
        if !analysis.has_critique_section {
            missing.push("Critical Challenge / Trade-offs (e.g. `## Critical Challenge & Trade-offs` with concrete risks/alternatives)");
        }
        if !analysis.has_impact_section {
            missing.push("Cross-Feature Impact Analysis (e.g. `## Cross-Feature Impact Analysis` naming affected modules/callers)");
        }
        if analysis.touches_source_code && !analysis.has_edge_cases_section {
            missing.push("Edge Cases & Failure Modes (e.g. `## Edge Cases & Failure Modes` covering boundary/error/state cases for touched functions)");
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "# Workflow Gate: [{}]\n\nStatus: BLOCKED (PLAN_CRITIQUE_REQUIRED)\n- Plan Artifact: `{}`\n- Missing/Empty Section(s): {}\n\nAdd concrete non-placeholder content under the missing section(s) before presenting/approving this plan (or set `[workflow] require_plan_critique = false` in `.agent-guidance.toml`).",
            action,
            plan_path.display(),
            missing.join("; ")
        ));
    }
    if require_completion && analysis.checklist_items.is_empty() {
        return Err(format!(
            "# Workflow Gate: [{}]\n\nStatus: BLOCKED (PLAN_CHECKLIST_REQUIRED)\n- Plan Artifact: `{}`\n\nInclude at least one `- [ ]` checklist item so completion can be hash-locked and enforced (or set `[workflow] require_plan_completion = false` in `.agent-guidance.toml`).",
            action,
            plan_path.display()
        ));
    }
    Ok(plan_analysis)
}

fn format_missing_plan_warning(
    proj_path: &Path,
    state: &ServerState,
) -> String {
    if state.plan_artifact_path.is_some() || state.is_fast_path {
        return String::new();
    }
    let require_critique = crate::context::quality::config::load_project_config(proj_path)
        .effective_require_plan_critique();
    if require_critique {
        "\nWarning: No plan artifact found (`implementation_plan.md`, `.agent-context/implementation_plan.md`, or `tasks/plan.md`). Pass `artifact_path` to enforce critique and checklist hash-locking.".to_string()
    } else {
        String::new()
    }
}

pub(crate) fn handle_validate_plan(
    arguments: &Value,
    state: &ServerState,
    proj_path: &Path,
) -> String {
    match validate_plan_for_approval("validate_plan", proj_path, arguments, state) {
        Ok(Some((analysis, plan_path))) => format!(
            "# Workflow Gate: [validate_plan]\n\nStatus: PASSED | Plan Artifact: `{}`\n- Target Files Discovered: {}\n- Checklist Items: {}\n- Lock Preview: `{}`\n- Ready to present to user (`RequestFeedback: true`).",
            plan_path.display(),
            analysis.target_paths.len(),
            analysis.checklist_items.len(),
            super::gate_plan_parser::short_lock_hash(&analysis.checklist_hash)
        ),
        Ok(None) => "# Workflow Gate: [validate_plan]\n\nStatus: BLOCKED (PLAN_ARTIFACT_NOT_FOUND)\n\nNo plan artifact found (`implementation_plan.md`, `.agent-context/implementation_plan.md`, or `tasks/plan.md`). Pass `artifact_path` to validate before presenting to the user.".to_string(),
        Err(blocked) => blocked,
    }
}

pub(crate) fn batch_header_status(batch_report: &str) -> &'static str {
    if batch_report.contains("Status: BLOCKED (0/") {
        "BLOCKED"
    } else if batch_report.contains("Status: PARTIAL_PASSED (") {
        "PARTIAL_PASSED"
    } else {
        "PASSED"
    }
}

pub(crate) fn handle_approve_plan(
    arguments: &Value,
    state: &mut ServerState,
    user_confirmed: bool,
    user_msg: Option<&str>,
    proj_path: &Path,
) -> String {
    let was_fast_path = state.is_fast_path;
    let was_approved = state.plan_approved;
    let revoke_fast_path_on_block = |s: &mut ServerState| {
        if was_fast_path {
            s.revoke_fast_path();
        }
    };

    if let Some(blocked) = validate_approval_not_question_response(user_msg) {
        if was_fast_path {
            revoke_fast_path_on_block(state);
        } else {
            state.plan_approved = false;
        }
        if was_fast_path || was_approved {
            let _ = state.auto_checkpoint(proj_path);
        }
        return blocked;
    }

    if user_msg.is_some_and(ServerState::is_negated_message) {
        if was_fast_path {
            revoke_fast_path_on_block(state);
        } else {
            state.plan_approved = false;
        }
        if was_fast_path || was_approved {
            let _ = state.auto_checkpoint(proj_path);
        }
        if user_confirmed || was_approved {
            return "# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED | Error: USER_APPROVAL_NEGATED: Explicit negation detected in `user_message`. `user_confirmed=true` cannot override user rejection or pause.".to_string();
        }
    }

    let msg_approves = user_msg.map(ServerState::is_approval_message).unwrap_or(false);
    if !user_confirmed && !msg_approves && (!state.plan_approved || state.is_fast_path) {
        return "# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED | Error: USER_APPROVAL_REQUIRED: Plan approval cannot be self-granted by AI agents. You MUST present `implementation_plan.md` (`RequestFeedback: true`) in a standalone turn and wait for the user to explicitly click 'Proceed' or send an approval message. Never use `ask_question` answers as a substitute for plan approval.".to_string();
    }

    let has_explicit_arch = arguments.get("architecture_pattern").is_some();
    let raw_arch = arguments
        .get("architecture_pattern")
        .and_then(|a| a.as_str())
        .unwrap_or("Auto");
    let raw_arch_trimmed = raw_arch.trim();
    let raw_arch_is_auto = raw_arch_trimmed.is_empty()
        || raw_arch_trimmed.eq_ignore_ascii_case("auto")
        || raw_arch_trimmed.eq_ignore_ascii_case("none");

    let mut paths = super::gate_edit::extract_target_paths(arguments);
    for dp in &state.deferred_authorized_paths {
        if !paths.contains(dp) {
            paths.push(dp.clone());
        }
    }

    let allow_cross = arguments
        .get("allow_cross_workspace")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    if has_explicit_arch && !raw_arch_is_auto && !is_valid_architecture_pattern(raw_arch_trimmed) {
        revoke_fast_path_on_block(state);
        if was_fast_path {
            let _ = state.auto_checkpoint(proj_path);
        }
        return format!(
            "# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED (ARCHITECTURE_GATE_BLOCKED)\n- Declared Architecture: '{}'\n\nError: ARCHITECTURE_GATE_BLOCKED: Invalid `architecture_pattern`. Allowed: 'Clean_Architecture', 'Layered_Architecture', 'Package_By_Feature', 'Orchestrator', 'CLI_Pipeline', 'Flat_Library', or 'Auto'.",
            raw_arch_trimmed
        );
    }

    // Check cross-workspace boundary before resolving/persisting architecture.json or reading plans.
    if let Some(blocked_msg) = super::helpers_path::check_cross_workspace_guard(
        proj_path,
        &paths,
        state,
        allow_cross,
    ) {
        revoke_fast_path_on_block(state);
        if was_fast_path {
            let _ = state.auto_checkpoint(proj_path);
        }
        return blocked_msg;
    }

    let plan_analysis = match validate_plan_for_approval("approve_plan", proj_path, arguments, state) {
        Ok(res) => res,
        Err(blocked) => {
            revoke_fast_path_on_block(state);
            state.plan_approved = false;
            let _ = state.auto_checkpoint(proj_path);
            return blocked;
        }
    };

    let arch_pattern = resolve_architecture_pattern(raw_arch, proj_path, state);
    let (auto_paths, plan_source) = match &plan_analysis {
        Some((analysis, path)) => (analysis.target_paths.clone(), Some(path.clone())),
        None => (Vec::new(), None),
    };
    let mut auto_count = 0;
    for ap in auto_paths {
        if !paths.contains(&ap) {
            paths.push(ap);
            auto_count += 1;
        }
    }

    if (has_explicit_arch || !paths.is_empty()) && !is_valid_architecture_pattern(&arch_pattern) {
        revoke_fast_path_on_block(state);
        if was_fast_path {
            let _ = state.auto_checkpoint(proj_path);
        }
        return format!(
            "# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED (ARCHITECTURE_GATE_BLOCKED)\n- Declared Architecture: '{}'\n\nError: ARCHITECTURE_GATE_BLOCKED: Invalid `architecture_pattern`. Allowed: 'Clean_Architecture', 'Layered_Architecture', 'Package_By_Feature', 'Orchestrator', 'CLI_Pipeline', 'Flat_Library', or 'Auto'.",
            if arch_pattern.is_empty() { "NONE" } else { &arch_pattern }
        );
    }

    if !paths.is_empty() {
        if auto_count > 0
            && let Some(blocked_msg) = super::helpers_path::check_cross_workspace_guard(
                proj_path,
                &paths,
                state,
                allow_cross,
            )
        {
            revoke_fast_path_on_block(state);
            if was_fast_path {
                let _ = state.auto_checkpoint(proj_path);
            }
            return blocked_msg;
        }

        state.approve_plan();
        state.clear_deferred_authorized_paths();
        lock_approved_plan(state, &plan_analysis);
        let related_on_approve =
            super::gate_edit_single::collect_related_files_for_paths(proj_path, &paths);
        state.record_impacted_related_files(&related_on_approve);
        let _ = state.set_stage("Build");
        let justification = arguments
            .get("justification")
            .and_then(|j| j.as_str())
            .unwrap_or("Pre-authorized during implementation plan approval");

        let batch_report = super::gate_edit_batch::handle_batch_authorize_with_mode(
            proj_path,
            &paths,
            justification,
            &arch_pattern,
            allow_cross,
            state,
            true,
        );
        let header_status = batch_header_status(&batch_report);

        let auto_note = if auto_count > 0 {
            format!(
                "\nPlan Artifact Auto-Auth: {} file(s) automatically discovered from `{}`.",
                auto_count,
                plan_source
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "implementation_plan.md".to_string())
            )
        } else {
            String::new()
        };
        let checklist_note = format_checklist_note(state);
        let missing_plan_note = format_missing_plan_warning(proj_path, state);

        return format!(
            "# Workflow Gate: [approve_plan & pre-authorized]\n\nStatus: {} | Plan Approved: true | Stage: {}\nBatch Pre-Authorization: {} file(s) processed.{}{}{}\n\n{}",
            header_status,
            state.workflow_stage,
            paths.len(),
            auto_note,
            checklist_note,
            missing_plan_note,
            batch_report
        );
    }

    state.approve_plan();
    state.clear_deferred_authorized_paths();
    lock_approved_plan(state, &plan_analysis);
    let _ = state.set_stage("Build");
    if has_explicit_arch && is_valid_architecture_pattern(&arch_pattern) {
        state.active_architecture_pattern = Some(arch_pattern);
    }
    let _ = state.auto_checkpoint(proj_path);
    let checklist_note = format_checklist_note(state);
    let missing_plan_note = format_missing_plan_warning(proj_path, state);
    format!(
        "# Workflow Gate: [approve_plan]\n\nStatus: PASSED | Plan Approved: true | Stage: {}{}{}",
        state.workflow_stage, checklist_note, missing_plan_note
    )
}

pub(crate) fn handle_set_architecture(
    arguments: &Value,
    state: &mut ServerState,
    proj_path: &Path,
) -> String {
    let raw_arch = arguments
        .get("architecture_pattern")
        .or_else(|| arguments.get("pattern"))
        .and_then(|a| a.as_str())
        .unwrap_or("Auto");
    let arch_pattern = resolve_architecture_pattern(raw_arch, proj_path, state);
    if !is_valid_architecture_pattern(&arch_pattern) {
        return format!(
            "# Architecture Pattern Locked\n\n- Status: BLOCKED (ARCHITECTURE_GATE_BLOCKED)\n- Declared Architecture: '{}'\n\nError: ARCHITECTURE_GATE_BLOCKED: Invalid `architecture_pattern`. Allowed: 'Clean_Architecture', 'Layered_Architecture', 'Package_By_Feature', 'Orchestrator', 'CLI_Pipeline', 'Flat_Library', or 'Auto'.",
            if arch_pattern.is_empty() { "NONE" } else { &arch_pattern }
        );
    }
    state.update_project_path(proj_path);
    state.active_architecture_pattern = Some(arch_pattern.clone());
    let _ = ServerState::save_persisted_architecture(proj_path, &arch_pattern);
    let _ = state.auto_checkpoint(proj_path);
    format!(
        "# Architecture Pattern Locked\n\n- Project: {}\n- Confirmed Architecture: {}\n- Persistence: Saved to `.agent-context/architecture.json`\n\nPattern memorized for all workflow stages and future sessions.",
        proj_path.display(),
        arch_pattern
    )
}

pub(crate) fn handle_rollback(
    state: &mut ServerState,
    proj_path: &Path,
) -> String {
    match crate::mcp::impact::restore_session_snapshots(proj_path, &state.session_id) {
        Ok(restored) => {
            if restored.is_empty() {
                format!(
                    "# Rollback Guard: [rollback]\n\nNo snapshot files found for session '{}'. No changes were reverted.",
                    state.session_id
                )
            } else {
                for f in &restored {
                    state.ast_cache.invalidate_file(f);
                }
                let _ = crate::context::indexer::invalidator::sync_dirty_files(proj_path, &restored);
                let _ = state.drain_dirty_files();
                state.verification_passed = false;
                state.edit_authorized = false;
                state.fix_attempts = 0;
                if !state.is_fast_path {
                    state.fast_path_files.clear();
                }
                state.clear_failure_tracking();
                state.modified_files.clear();
                state.authorized_files.clear();
                crate::mcp::state::locks::release_session_leases(&state.session_id);
                let _ = state.auto_checkpoint(proj_path);
                format!(
                    "# Rollback Guard: [rollback] SUCCESS\n\nSuccessfully restored {} file(s) to their pre-edit state for session '{}':\n\n{}",
                    restored.len(),
                    state.session_id,
                    restored.iter().map(|f| format!("- `{}`", f)).collect::<Vec<_>>().join("\n")
                )
            }
        }
        Err(e) => format!("# Rollback Guard: [rollback] ERROR\n\nFailed to restore session snapshots: {}", e),
    }
}
