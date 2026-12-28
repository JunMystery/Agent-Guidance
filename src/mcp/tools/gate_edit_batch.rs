use std::path::Path;

use crate::context::db::CodeGraphDb;
use crate::mcp::state::ServerState;
use super::gate_edit_single::evaluate_single_file_auth_with_options;

pub(crate) fn handle_batch_authorize(
    proj_path: &Path,
    paths: &[String],
    justification: &str,
    arch_pattern: &str,
    allow_cross: bool,
    state: &mut ServerState,
) -> String {
    handle_batch_authorize_with_mode(
        proj_path,
        paths,
        justification,
        arch_pattern,
        allow_cross,
        state,
        false,
    )
}

pub(crate) fn handle_batch_authorize_with_mode(
    proj_path: &Path,
    paths: &[String],
    justification: &str,
    arch_pattern: &str,
    allow_cross: bool,
    state: &mut ServerState,
    is_plan_auto_auth: bool,
) -> String {
    if paths.is_empty() {
        return "# Edit Approval Gate Authorization\n\n- Status: BLOCKED (NO_FILES_SPECIFIED)\n\nError: `relative_paths` array is empty. Please provide at least one target file path.".to_string();
    }

    let db = CodeGraphDb::open_for_project(proj_path).ok();
    let mut passed_count = 0;
    let mut blocked_count = 0;
    let mut details = Vec::new();
    let mut co_change_tips = Vec::new();
    let mut quality_advisories = Vec::new();

    for rel_path in paths {
        let clean_path = rel_path.trim().replace('\\', "/");
        if clean_path.is_empty() {
            continue;
        }
        let outcome = evaluate_single_file_auth_with_options(
            proj_path,
            &clean_path,
            justification,
            arch_pattern,
            allow_cross,
            state,
            db.as_ref(),
            is_plan_auto_auth,
        );

        if outcome.is_passed {
            passed_count += 1;
            let new_tag = if outcome.is_new { " [NEW]" } else { "" };
            let note = outcome.warning.unwrap_or(outcome.snapshot_note);
            details.push(format!(
                "- `{}` ({}L, {:?}){} — {}",
                outcome.rel_path, outcome.target_loc, outcome.risk_level, new_tag, note
            ));
            if let Some(tip) = outcome.co_change_tip {
                co_change_tips.push(tip);
            }
            if let Some(adv) = outcome.quality_advisory {
                quality_advisories.push(adv);
            }
        } else {
            blocked_count += 1;
            details.push(format!(
                "- `{}` **BLOCKED** ({}L, {:?}) — {}",
                outcome.rel_path,
                outcome.target_loc,
                outcome.risk_level,
                outcome
                    .error_msg
                    .unwrap_or_else(|| "Validation failed".to_string())
            ));
            if !state.plan_approved {
                // Fast-Path revocation mid-batch stops authorizing remaining files.
                break;
            }
        }
    }

    if passed_count > 0 && state.plan_approved {
        state.edit_authorized = true;
        state.active_architecture_pattern = Some(arch_pattern.to_string());
    }

    let _ = state.auto_checkpoint(proj_path);

    let total = passed_count + blocked_count;
    let revoked_mid_batch = !state.plan_approved;
    let overall_status = if total == 0 {
        "BLOCKED (0/0 authorized)".to_string()
    } else if revoked_mid_batch {
        format!("BLOCKED (0/{} authorized — batch revoked)", total)
    } else if blocked_count == 0 {
        format!("PASSED ({}/{} authorized)", passed_count, total)
    } else if passed_count > 0 {
        format!(
            "PARTIAL_PASSED ({}/{} authorized, {} blocked)",
            passed_count, total, blocked_count
        )
    } else {
        format!("BLOCKED (0/{} authorized)", total)
    };

    let mut out = format!(
        "# Batch Edit Authorization Gate\n\nStatus: {} | Stage: {} | Pattern: {} | Plan Approved: {}\n{}\n",
        overall_status,
        state.workflow_stage,
        arch_pattern,
        state.plan_approved,
        details.join("\n")
    );

    if !quality_advisories.is_empty() {
        out.push_str("\n### Code Quality & Cohesion Advisories (Soft Limit)\n");
        out.push_str(&quality_advisories.join("\n"));
        out.push('\n');
    }

    if !co_change_tips.is_empty() {
        out.push_str("\n### Co-Change Coupling Alerts\n");
        for tip in co_change_tips {
            out.push_str(&format!("- {}\n", tip));
        }
    }

    let pending_related: Vec<&String> = state
        .impacted_related_files
        .iter()
        .filter(|f| !state.has_authorized_file(f) && !state.has_modified_file(f))
        .collect();
    if !pending_related.is_empty() {
        out.push_str("\n### Related Files to Inspect / Keep in Sync\n");
        for rf in pending_related.iter().take(12) {
            out.push_str(&format!("- `{}`\n", rf));
        }
    }

    out
}
