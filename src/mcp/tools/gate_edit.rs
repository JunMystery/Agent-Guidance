use serde_json::Value;

use crate::mcp::state::ServerState;
use crate::mcp::state::permissions::is_valid_architecture_pattern;
use super::gate_edit_batch::handle_batch_authorize;
use super::gate_edit_single::evaluate_single_file_auth;
pub use super::gate_exemptions::is_exempt_from_loc_limit;
use super::helpers::{
    detect_project_path_with_targets, resolve_architecture_pattern,
    validate_path_scoped_normalized,
};

pub(crate) fn extract_target_paths(arguments: &Value) -> Vec<String> {
    if let Some(arr) = arguments
        .get("relative_paths")
        .or_else(|| arguments.get("files"))
        .and_then(|v| v.as_array())
    {
        return arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(s) = arguments
        .get("relative_path")
        .or_else(|| arguments.get("file_path"))
        .or_else(|| arguments.get("path"))
        .and_then(|v| v.as_str())
    {
        let trimmed = s.trim();
        if trimmed.contains(',') {
            return trimmed
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect();
        }
        if !trimmed.is_empty() {
            return vec![trimmed.to_string()];
        }
    }
    Vec::new()
}

pub(crate) fn enforce_edit_boundaries(
    proj_path: &std::path::Path,
    paths: &[String],
    allow_cross: bool,
    state: &mut ServerState,
) -> Option<String> {
    if let Some(blocked_msg) = super::helpers_path::check_cross_workspace_guard(
        proj_path,
        paths,
        state,
        allow_cross,
    ) {
        return Some(blocked_msg);
    }

    if state.is_fast_path {
        let mut projected = state.fast_path_files.clone();
        for p in paths {
            let norm = validate_path_scoped_normalized(proj_path, p, allow_cross)
                .map(|(_, rel)| rel)
                .unwrap_or_else(|_| {
                    p.trim()
                        .trim_start_matches("./")
                        .trim_start_matches(".\\")
                        .trim_start_matches(['/', '\\'])
                        .replace('\\', "/")
                });
            if !norm.is_empty() && !ServerState::contains_normalized_path(&projected, &norm) {
                projected.push(norm);
            }
        }
        let mut code_count = 0;
        let mut test_count = 0;
        let mut doc_count = 0;
        for f in &projected {
            if is_exempt_from_loc_limit(f) {
                doc_count += 1;
            } else if crate::context::ast::metrics::is_test_file_path(f) {
                test_count += 1;
            } else {
                code_count += 1;
            }
        }
        if code_count > 1 || test_count > 1 || doc_count > 3 {
            state.revoke_fast_path();
            let _ = state.auto_checkpoint(proj_path);
            return Some(format!(
                "# Edit Approval Gate: BLOCKED (FAST_PATH_BOUNDARY_EXCEEDED)\n\n\
                - Status: BLOCKED\n\
                - Reason: Fast-Path Exemption is strictly limited to at most 1 code file, 1 paired test file, and up to 3 doc/config files (attempted {} code file(s), {} test file(s), {} doc file(s)).\n\n\
                **Action Required**: Fast-Path has been revoked and workflow reset to `Plan`. You must formulate a complete `implementation_plan.md` (`RequestFeedback: true`) and obtain explicit user approval before proceeding with multi-file modifications.",
                code_count, test_count, doc_count
            ));
        }
    }

    None
}

pub(crate) fn handle_authorize_edit(
    arguments: &Value,
    state: &mut ServerState,
) -> String {
    let paths = extract_target_paths(arguments);
    let proj_path_arg = arguments
        .get("project_path")
        .and_then(|p| p.as_str())
        .unwrap_or(".");
    let proj_path = detect_project_path_with_targets(proj_path_arg, &paths, state);
    let justification = arguments
        .get("justification")
        .and_then(|j| j.as_str())
        .unwrap_or("");
    let raw_arch = arguments
        .get("architecture_pattern")
        .and_then(|a| a.as_str())
        .unwrap_or("Auto");

    if paths.is_empty() {
        return format!(
            "# Edit Approval Gate Authorization\n\nStatus: BLOCKED (RELATIVE_PATH_REQUIRED) | Project: {} | Arch: '{}'\nError: RELATIVE_PATH_REQUIRED: Pass `relative_path` or `relative_paths=[...]` (needed for cohesion check, impact guard, and rollback snapshot).",
            proj_path.display(),
            if raw_arch.trim().is_empty() { "Auto" } else { raw_arch.trim() }
        );
    }

    let allow_cross = arguments
        .get("allow_cross_workspace")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    if let Some(blocked_msg) = enforce_edit_boundaries(&proj_path, &paths, allow_cross, state) {
        return blocked_msg;
    }

    if !allow_cross
        && let Some(ref prev) = state.project_path
        && (state.plan_approved || state.workflow_stage != "Context")
    {
        use crate::mcp::state::workspace::{canonicalize_or_normalize, path_starts_with_platform};
        let can_prev = canonicalize_or_normalize(std::path::Path::new(prev));
        let can_new = canonicalize_or_normalize(&proj_path);
        let same_project = path_starts_with_platform(&can_prev, &can_new)
            && path_starts_with_platform(&can_new, &can_prev);
        if !same_project {
            return format!(
                "# Edit Approval Gate Authorization\n\n- Status: BLOCKED (WORKFLOW_STAGE_BLOCKED)\n- Active Project: `{}`\n- Target Project: `{}`\n\nError: WORKFLOW_STAGE_BLOCKED: Active session is bound to `{}`. Call `task_pipeline(project_path=\"{}\")` before authorizing edits in another project (previous task state preserved).",
                prev,
                proj_path.display(),
                prev,
                proj_path.display()
            );
        }
    }

    // Zero-Turn Predictive Transition: if plan approved and in Plan stage, auto-advance to Build
    if state.plan_approved && state.workflow_stage == "Plan" {
        let _ = state.set_stage("Build");
    }

    if !matches!(state.workflow_stage.as_str(), "Build" | "Fix") || !state.plan_approved {
        return format!(
            "# Edit Approval Gate Authorization\n\n- Status: BLOCKED\n- Project Path: {}\n- Active Stage: {}\n- Plan Approved: {}\n\nError: WORKFLOW_STAGE_BLOCKED: Edits require Build or Fix stage and plan_approved=true. After explicit user approval, invoke `workflow_gate(action=\"approve_plan\", user_confirmed=true)`.",
            proj_path.display(),
            state.workflow_stage,
            state.plan_approved
        );
    }

    let arch_pattern = resolve_architecture_pattern(raw_arch, &proj_path, state);
    state.update_project_path(&proj_path);

    if !is_valid_architecture_pattern(&arch_pattern) {
        return format!(
            "# Edit Approval Gate Authorization\n\n- Status: BLOCKED (ORCHESTRATION MANDATE VIOLATION)\n- Project Path: {}\n- Declared Architecture: '{}'\n\nError: ARCHITECTURE_GATE_BLOCKED: Trigger IDE/CLI `ask_question` tool to let user choose a valid `architecture_pattern` ('Clean_Architecture', 'Layered_Architecture', 'Package_By_Feature', 'Orchestrator', 'CLI_Pipeline', 'Flat_Library', or 'Auto'), then re-invoke `workflow_gate(action=\"authorize_edit\", ...) `.",
            proj_path.display(),
            if arch_pattern.is_empty() { "NONE" } else { &arch_pattern }
        );
    }

    let is_batch = arguments.get("relative_paths").is_some()
        || arguments.get("files").is_some()
        || paths.len() > 1;

    if is_batch {
        return handle_batch_authorize(&proj_path, &paths, justification, &arch_pattern, allow_cross, state);
    }

    // Single file authorization flow
    let rel_path = &paths[0];
    let outcome = evaluate_single_file_auth(
        &proj_path,
        rel_path,
        justification,
        &arch_pattern,
        allow_cross,
        state,
    );

    if !outcome.is_passed {
        return outcome.error_msg.unwrap_or_else(|| {
            format!(
                "# Edit Approval Gate Authorization\n\n- Status: BLOCKED\n- File: `{}`\n\nValidation failed.",
                rel_path
            )
        });
    }

    state.edit_authorized = true;
    state.active_architecture_pattern = Some(arch_pattern.clone());
    let _ = state.auto_checkpoint(&proj_path);

    let is_exempt = is_exempt_from_loc_limit(&outcome.rel_path);
    let mut resp = format!(
        "# Edit Approval Gate Authorization\n\nStatus: PASSED | Target: `{}`{} | Risk: {:?} (Deps: {}) | Stage: {} | Plan Approved: true | {} Architecture",
        outcome.rel_path,
        if outcome.is_new { " [NEW FILE]" } else { "" },
        outcome.risk_level,
        outcome.dependent_count,
        state.workflow_stage,
        arch_pattern
    );

    if outcome.is_new && !is_exempt {
        let db = crate::context::db::CodeGraphDb::open_for_project(&proj_path).ok();
        let profile = crate::context::quality::resolve_project_quality_profile(&proj_path, db.as_ref());
        let lang = crate::context::ast::AstLanguage::from_path(&outcome.rel_path);
        let eff = crate::context::quality::resolve_file_thresholds(&profile, &outcome.rel_path, lang);
        let split_rec = crate::context::quality::topology::infer_split_recommendation(
            &proj_path,
            &outcome.rel_path,
            db.as_ref(),
            &arch_pattern,
        );
        resp.push_str(&format!(
            "\n\n[Quality Target ({}): ~{} LOC soft | fns {}-{} LOC (warn >{}), cyc <={}, cog <={}, nest <={} | convention: {}]",
            eff.source_label,
            eff.soft_file_loc,
            eff.target_fn_min,
            eff.target_fn_max,
            eff.max_fn_loc,
            eff.max_cyclomatic,
            eff.max_cognitive,
            eff.max_nesting,
            split_rec.sibling_style
        ));
    }

    if let Some(adv) = outcome.quality_advisory {
        resp.push_str(&format!("\n\n### Code Quality & Cohesion Advisory (Soft Limit)\n{}", adv));
    }

    if let Some(warn) = outcome.warning {
        resp.push_str(&format!("\n\n**Impact Guard**: {}", warn));
    }

    if let Some(tip) = outcome.co_change_tip {
        resp.push_str(&format!(
            "\n\n> [!TIP] **Co-Change Coupling Alert**: {}",
            tip
        ));
    }

    let pending_related: Vec<&String> = outcome
        .related_files
        .iter()
        .filter(|f| !state.has_authorized_file(f) && !state.has_modified_file(f))
        .collect();
    if !pending_related.is_empty() {
        resp.push_str("\n\n### Related Files to Inspect / Keep in Sync\n");
        for rf in pending_related.iter().take(10) {
            resp.push_str(&format!("- `{}`\n", rf));
        }
    }

    resp
}
