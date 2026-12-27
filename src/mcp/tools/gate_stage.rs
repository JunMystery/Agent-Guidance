use serde_json::Value;
use std::path::Path;

use crate::mcp::state::ServerState;
use crate::mcp::state::permissions::is_valid_architecture_pattern;
use super::gate_edit::is_exempt_from_loc_limit;
use super::helpers::resolve_architecture_pattern;

pub(crate) fn collect_post_edit_quality_advisories(
    proj_path: &Path,
    state: &ServerState,
) -> Vec<String> {
    let mut advisories = Vec::new();
    let db = crate::context::db::CodeGraphDb::open_for_project(proj_path).ok();
    let arch = state.active_architecture_pattern.as_deref().unwrap_or("Auto");
    let mut seen = std::collections::HashSet::new();
    for file_rel in state.modified_files.iter().chain(state.authorized_files.iter()) {
        if !seen.insert(file_rel) || is_exempt_from_loc_limit(file_rel) {
            continue;
        }
        let full = proj_path.join(file_rel);
        if let Some(report) = crate::context::ast::analyze_file_path_for_project(
            proj_path,
            &full,
            file_rel,
            db.as_ref(),
            arch,
        ) && let Some(adv) = report.format_advisory(file_rel)
        {
            advisories.push(adv);
        }
    }
    advisories
}

pub(crate) fn collect_post_edit_safety_findings(
    proj_path: &Path,
    state: &ServerState,
) -> (Vec<String>, Vec<String>) {
    let mut blockers = Vec::new();
    let mut advisories = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for file_rel in state.modified_files.iter().chain(state.authorized_files.iter()) {
        if !seen.insert(file_rel) || is_exempt_from_loc_limit(file_rel) {
            continue;
        }
        let full = proj_path.join(file_rel);
        if let Some(report) = crate::context::ast::analyze_safety_path(&full, file_rel) {
            if let Some(blk) = report.format_blockers(file_rel) {
                blockers.push(blk);
            }
            if let Some(adv) = report.format_advisories(file_rel) {
                advisories.push(adv);
            }
        }
    }
    (blockers, advisories)
}

fn extract_inline_rust_test_tail(src: &str) -> Option<&str> {
    let mut offset = 0;
    for line in src.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("#[cfg(test)]") || trimmed.starts_with("#[test]") {
            return Some(&src[offset..]);
        }
        offset += line.len();
    }
    None
}

pub(crate) fn collect_missing_test_advisory(
    proj_path: &Path,
    state: &ServerState,
) -> Option<String> {
    let modified_prod_sources: Vec<&String> = state
        .modified_files
        .iter()
        .filter(|f| !is_exempt_from_loc_limit(f) && !crate::context::ast::metrics::is_test_file_path(f))
        .collect();
    if modified_prod_sources.is_empty() {
        return None;
    }

    let has_test_file = state
        .modified_files
        .iter()
        .any(|f| crate::context::ast::metrics::is_test_file_path(f));
    let snap_dir = crate::mcp::snapshots::get_session_snapshot_dir(proj_path, &state.session_id);
    let has_inline_rust_tests = modified_prod_sources.iter().any(|f| {
        if !f.ends_with(".rs") {
            return false;
        }
        let Ok(curr) = std::fs::read_to_string(proj_path.join(f)) else {
            return false;
        };
        let Some(curr_tail) = extract_inline_rust_test_tail(&curr) else {
            return false;
        };
        let snap_path = snap_dir.join(f);
        if let Ok(orig) = std::fs::read_to_string(&snap_path) {
            extract_inline_rust_test_tail(&orig) != Some(curr_tail)
        } else {
            // Newly created Rust source containing inline tests.
            true
        }
    });
    if has_test_file || has_inline_rust_tests {
        return None;
    }

    Some(
        "- Test Coverage Advisory (Soft): Modified production source file(s) without test changes. Add/update focused tests for new logic or bug fixes (skip if pure refactor covered by existing tests)."
            .to_string(),
    )
}

pub(crate) fn is_proposal_or_review_stage(stage: &str) -> bool {
    matches!(
        crate::mcp::state::types::WorkflowStage::parse(stage),
        Some(crate::mcp::state::types::WorkflowStage::Proposal)
    )
}

pub(crate) fn check_proposal_exit_gates(
    action: &str,
    target_stage: &str,
    proj_path: &Path,
    state: &mut ServerState,
    arguments: Option<&Value>,
) -> Result<String, String> {
    if !is_proposal_or_review_stage(target_stage) {
        return Ok(String::new());
    }

    let require_completion = crate::context::quality::config::load_project_config(proj_path)
        .effective_require_plan_completion();
    if require_completion {
        if let Err(reason) =
            super::gate_plan_parser::verify_and_sync_plan_from_disk(state, proj_path)
        {
            let _ = state.auto_checkpoint(proj_path);
            return Err(format!(
                "# Workflow Gate: [{}]\n\nStatus: BLOCKED (PLAN_TAMPERED)\n\n{}\n\nRestore the approved checklist items in `implementation_plan.md`, or re-approve the updated plan with `workflow_gate(action=\"approve_plan\", user_confirmed=true)` (or set `[workflow] require_plan_completion = false` in `.agent-guidance.toml`).",
                action, reason
            ));
        }
    } else {
        let _ = super::gate_plan_parser::verify_and_sync_plan_from_disk(state, proj_path);
    }
    if let Some(args) = arguments {
        super::gate_plan_parser::apply_completed_items(state, args);
    }

    if require_completion {
        let pending = state.pending_checklist_items();
        if !pending.is_empty() {
            let _ = state.auto_checkpoint(proj_path);
            let items_list = pending
                .iter()
                .map(|t| format!("- [ ] {}", t))
                .collect::<Vec<_>>()
                .join("\n");
            let complete_hint = if state.plan_artifact_path.is_some() {
                "Finish all items and mark them `[x]` in `implementation_plan.md`"
            } else {
                "Finish all items (or pass `completed_items`)"
            };
            return Err(format!(
                "# Workflow Gate: [{}]\n\nStatus: BLOCKED (PLAN_INCOMPLETE)\n\n{} approved plan checklist item(s) remain incomplete before advancing to `{}`:\n{}\n\n{}, or set `[workflow] require_plan_completion = false` in `.agent-guidance.toml`.",
                action,
                pending.len(),
                target_stage,
                items_list,
                complete_hint
            ));
        }
    }

    let (safety_blockers, safety_advisories) = collect_post_edit_safety_findings(proj_path, state);
    if !safety_blockers.is_empty() {
        return Err(format!(
            "# Workflow Gate: [{}]\n\nStatus: BLOCKED (TEST_SAFETY_VIOLATION)\n\nResolve blocking test-safety violations before advancing to `{}`:\n{}\n\nUse `patch.object`/exact imported module path, or add `# test-safety-allow: mock-namespace` only if explicitly verified.",
            action,
            target_stage,
            safety_blockers.join("\n")
        ));
    }

    let has_code_edits = state
        .modified_files
        .iter()
        .chain(state.authorized_files.iter())
        .any(|f| !is_exempt_from_loc_limit(f));
    if (state.verification_command.is_some() || has_code_edits) && !state.verification_passed {
        let cmd_desc = state
            .verification_command
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("modified non-exempt code files");
        return Err(format!(
            "# Workflow Gate: [{}]\n\nStatus: BLOCKED (VERIFICATION_NOT_PASSED)\n\nVerification contract (`{}`) has not been confirmed as passing. Run verification and call `workflow_gate(action=\"pass_verification\")` before advancing to `{}`.",
            action,
            cmd_desc,
            target_stage
        ));
    }

    crate::mcp::learnings::matching::promote_snapshot_changed_files(proj_path, state);
    let advisories = collect_post_edit_quality_advisories(proj_path, state);
    let mut out = String::new();
    if !advisories.is_empty() {
        out.push_str(&format!(
            "\n\n## Post-Edit Quality & Complexity Advisory (Soft Limit)\n{}\n- Tip: Run your language static linter (e.g. cargo clippy, eslint, ruff, golangci-lint) alongside unit tests.",
            advisories.join("\n")
        ));
    }
    if !safety_advisories.is_empty() {
        out.push_str(&format!(
            "\n\n## Test-Safety & Data-Boundary Advisories\n{}",
            safety_advisories.join("\n")
        ));
    }
    if let Some(test_adv) = collect_missing_test_advisory(proj_path, state) {
        out.push_str(&format!("\n\n## Test Coverage Advisory\n{}", test_adv));
    }
    let mut touched = Vec::new();
    let mut seen_touched = std::collections::HashSet::new();
    for f in state.modified_files.iter().chain(state.authorized_files.iter()) {
        if seen_touched.insert(crate::context::graph_rag::reuse_guard::normalize_cmp(f)) {
            touched.push(f.clone());
        }
    }
    if !touched.is_empty() && proj_path.join(".agent-context").join("code_graph.db").is_file() {
        let _ = crate::context::indexer::invalidator::sync_dirty_files(proj_path, &touched);
    }
    let reuse_advs = crate::context::graph_rag::reuse_guard::collect_post_edit_reuse_advisories(
        proj_path,
        &touched,
    );
    if !reuse_advs.is_empty() {
        out.push_str(&format!(
            "\n\n## Reuse & Duplicate Logic Advisory\n{}",
            reuse_advs.join("\n")
        ));
    }
    Ok(out)
}

pub(crate) fn handle_set_stage(
    state: &mut ServerState,
    stage_target: Option<&str>,
    proj_path: &Path,
    arguments: &Value,
) -> String {
    if let Some(target) = stage_target {
        let post_edit_advisory =
            match check_proposal_exit_gates("set_stage", target, proj_path, state, Some(arguments))
            {
                Ok(adv) => adv,
                Err(blocked_msg) => return blocked_msg,
            };
        match state.set_stage(target) {
            Ok(new_stage) => {
                let _ = state.auto_checkpoint(proj_path);
                format!(
                    "# Workflow Gate: [set_stage]\n\nStatus: PASSED | Stage Changed To: {} | Plan Approved: {} | Fix Attempts: {}{}",
                    new_stage, state.plan_approved, state.fix_attempts, post_edit_advisory
                )
            }
            Err(err_msg) => {
                let _ = state.auto_checkpoint(proj_path);
                format!(
                    "# Workflow Gate: [set_stage]\n\nStatus: BLOCKED | Error: {}. Present `implementation_plan.md` (`RequestFeedback: true`) and call `workflow_gate(action=\"approve_plan\", user_confirmed=true)` once the user approves.",
                    err_msg
                )
            }
        }
    } else {
        "# Workflow Gate: [set_stage]\n\nStatus: BLOCKED | Error: target_stage argument is required for set_stage action.".to_string()
    }
}

pub(crate) fn handle_advance(
    arguments: &Value,
    state: &mut ServerState,
    proj_path: &Path,
) -> String {
    let target_stage = arguments
        .get("target_stage")
        .or_else(|| arguments.get("stage"))
        .and_then(|t| t.as_str())
        .unwrap_or("Build");

    let post_edit_advisory = match check_proposal_exit_gates(
        "advance",
        target_stage,
        proj_path,
        state,
        Some(arguments),
    ) {
        Ok(adv) => adv,
        Err(blocked_msg) => return blocked_msg,
    };

    let has_explicit_arch = arguments.get("architecture_pattern").is_some();
    let raw_arch = arguments
        .get("architecture_pattern")
        .and_then(|a| a.as_str())
        .unwrap_or("Auto");
    let raw_arch_trimmed = raw_arch.trim();
    let raw_arch_is_auto = raw_arch_trimmed.is_empty()
        || raw_arch_trimmed.eq_ignore_ascii_case("auto")
        || raw_arch_trimmed.eq_ignore_ascii_case("none");
    let risk_level = arguments
        .get("risk_level")
        .and_then(|r| r.as_str())
        .unwrap_or("LOW");

    let norm_target = target_stage.trim().to_ascii_lowercase();
    let will_be_edit_stage = matches!(norm_target.as_str(), "build" | "fix");

    let mut paths = super::gate_edit::extract_target_paths(arguments);
    if will_be_edit_stage {
        for dp in &state.deferred_authorized_paths {
            if !paths.contains(dp) {
                paths.push(dp.clone());
            }
        }
    }

    if has_explicit_arch && !raw_arch_is_auto && !is_valid_architecture_pattern(raw_arch_trimmed) {
        return format!(
            "# Workflow Gate: [advance]\n\nStatus: BLOCKED (ARCHITECTURE_GATE_BLOCKED)\n- Declared Architecture: '{}'\n\nError: ARCHITECTURE_GATE_BLOCKED: Invalid `architecture_pattern`. Allowed: 'Clean_Architecture', 'Layered_Architecture', 'Package_By_Feature', 'Orchestrator', 'CLI_Pipeline', 'Flat_Library', or 'Auto'.",
            raw_arch_trimmed
        );
    }

    let allow_cross = arguments
        .get("allow_cross_workspace")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    if !paths.is_empty()
        && will_be_edit_stage
        && state.plan_approved
        && let Some(blocked_msg) = super::gate_edit::enforce_edit_boundaries(
            proj_path,
            &paths,
            allow_cross,
            state,
        )
    {
        if !state.plan_approved {
            let _ = state.auto_checkpoint(proj_path);
        }
        return blocked_msg;
    }

    let arch_pattern = resolve_architecture_pattern(raw_arch, proj_path, state);
    if (has_explicit_arch || (will_be_edit_stage && !paths.is_empty()))
        && !is_valid_architecture_pattern(&arch_pattern)
    {
        return format!(
            "# Workflow Gate: [advance]\n\nStatus: BLOCKED (ARCHITECTURE_GATE_BLOCKED)\n- Declared Architecture: '{}'\n\nError: ARCHITECTURE_GATE_BLOCKED: Invalid `architecture_pattern`. Allowed: 'Clean_Architecture', 'Layered_Architecture', 'Package_By_Feature', 'Orchestrator', 'CLI_Pipeline', 'Flat_Library', or 'Auto'.",
            if arch_pattern.is_empty() { "NONE" } else { &arch_pattern }
        );
    }

    if is_proposal_or_review_stage(target_stage)
        && state.workflow_stage == "Proposal"
        && state.verification_passed
        && state.pending_checklist_items().is_empty()
    {
        return format!(
            "# Workflow Gate: [advance]\n\nProposal (already verified and advanced; idempotent)\n- Edit Authorized: {}\n- Architecture Pattern: {}{}",
            state.edit_authorized,
            state
                .active_architecture_pattern
                .as_deref()
                .unwrap_or("NONE"),
            post_edit_advisory
        );
    }

    state.last_risk_level = Some(risk_level.to_string());
    let stage_res = state.set_stage(target_stage);

    if is_valid_architecture_pattern(&arch_pattern)
        && matches!(state.workflow_stage.as_str(), "Build" | "Fix")
        && state.plan_approved
    {
        state.active_architecture_pattern = Some(arch_pattern.clone());
    }

    match stage_res {
        Ok(msg) => {
            if !paths.is_empty()
                && matches!(state.workflow_stage.as_str(), "Build" | "Fix")
                && state.plan_approved
            {
                state.clear_deferred_authorized_paths();
                let related_on_advance =
                    super::gate_edit_single::collect_related_files_for_paths(proj_path, &paths);
                state.record_impacted_related_files(&related_on_advance);
                let justification = arguments
                    .get("justification")
                    .and_then(|j| j.as_str())
                    .unwrap_or("Pre-authorized during stage advance");
                let batch_report = super::gate_edit_batch::handle_batch_authorize(
                    proj_path,
                    &paths,
                    justification,
                    &arch_pattern,
                    allow_cross,
                    state,
                );
                let header_status = super::gate_approval::batch_header_status(&batch_report);
                format!(
                    "# Workflow Gate: [advance & pre-authorized]\n\nStatus: {} | Stage: {}\n- Edit Authorized: {}\n- Architecture Pattern: {}\nBatch Pre-Authorization: {} file(s) processed.\n\n{}{}",
                    header_status,
                    msg,
                    state.edit_authorized,
                    arch_pattern,
                    paths.len(),
                    batch_report,
                    post_edit_advisory
                )
            } else {
                let _ = state.auto_checkpoint(proj_path);
                format!(
                    "# Workflow Gate: [advance]\n\n{}\n- Edit Authorized: {}\n- Architecture Pattern: {}{}",
                    msg,
                    state.edit_authorized,
                    state
                        .active_architecture_pattern
                        .as_deref()
                        .unwrap_or("NONE"),
                    post_edit_advisory
                )
            }
        }
        Err(err) => format!("# Workflow Gate: [advance]\n\nError: {}", err),
    }
}

pub(crate) fn handle_check(state: &ServerState) -> String {
    let status_str = if state.workflow_stage == "Build" && !state.plan_approved {
        "BLOCKED"
    } else {
        "PASSED"
    };
    let mut resp = format!(
        "# Workflow Gate: [check]\n\nStatus: {} | Plan Approved: {} | Stage: {} | Fix Attempts: {}",
        status_str, state.plan_approved, state.workflow_stage, state.fix_attempts
    );
    if !state.plan_checklist.is_empty() {
        resp.push_str(&format!(
            " | Pending Plan Items: {}",
            state.pending_checklist_items().len()
        ));
    }
    if let Some(lock) = state.plan_checklist_hash.as_deref().filter(|h| !h.is_empty()) {
        resp.push_str(&format!(" | Plan Lock: {}", super::gate_plan_parser::short_lock_hash(lock)));
    }
    let repeated = state.max_repeated_failure_count();
    if repeated > 0 {
        resp.push_str(&format!(
            " | Max Repeated Failure: {}/{}",
            repeated,
            state.effective_max_fix_attempts()
        ));
    }
    if state.workflow_stage == "Build" && !state.plan_approved {
        resp.push_str("\n\nPlan approval required before editing code. If user approved via GUI/chat, invoke workflow_gate with user_confirmed=true (or ask_question if interactive approval needed).");
    }
    if state.workflow_stage == "Test_Recheck" {
        resp.push_str("\n\n**ANTI-HALLUCINATION ENFORCER ACTIVE**: Re-read the original user prompt & verify all requested features against real build/test outputs before declaring task complete.");
    }
    resp
}

pub(crate) fn handle_status(state: &ServerState) -> String {
    let edit_allowed = state.is_edit_allowed();
    let max_attempts = state.effective_max_fix_attempts();
    let mut resp = format!(
        "# Workflow Stage Status\n\n- Active Stage: {}\n- Plan Approved: {}\n- Fix Attempts: {}/{}\n- Edit Authorized: {}",
        state.workflow_stage, state.plan_approved, state.fix_attempts, max_attempts, edit_allowed
    );
    let repeated = state.max_repeated_failure_count();
    if repeated > 0 {
        resp.push_str(&format!("\n- Max Repeated Failure: {}/{}", repeated, max_attempts));
    }
    if let Some(lock) = state.plan_checklist_hash.as_deref().filter(|h| !h.is_empty()) {
        resp.push_str(&format!("\n- Plan Lock: `{}`", super::gate_plan_parser::short_lock_hash(lock)));
    }
    resp
}
