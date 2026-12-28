use std::path::Path;

use crate::context::db::CodeGraphDb;
use crate::mcp::impact::{assess_file_risk_with_db, create_file_snapshot, RiskLevel};
use crate::mcp::state::ServerState;
use super::gate_edit::is_exempt_from_loc_limit;
use super::gate_edit_modularity::validate_new_file_modularity_in_project;
use super::helpers::validate_path_scoped_normalized;

#[derive(Debug, Clone)]
pub(crate) struct SingleFileAuthOutcome {
    pub rel_path: String,
    pub is_passed: bool,
    pub is_new: bool,
    pub target_loc: usize,
    pub risk_level: RiskLevel,
    pub dependent_count: usize,
    pub error_msg: Option<String>,
    pub warning: Option<String>,
    pub snapshot_note: String,
    pub co_change_tip: Option<String>,
    pub quality_advisory: Option<String>,
    pub related_files: Vec<String>,
}

pub(crate) fn collect_related_files_for_paths(
    proj_path: &Path,
    paths: &[String],
) -> Vec<String> {
    let Some(db) = CodeGraphDb::open_for_project(proj_path).ok() else {
        return Vec::new();
    };
    let mut related = Vec::new();
    for raw in paths {
        let norm = raw
            .trim()
            .trim_start_matches("./")
            .trim_start_matches(".\\")
            .trim_start_matches(['/', '\\'])
            .replace('\\', "/");
        if norm.is_empty() {
            continue;
        }
        let impact = assess_file_risk_with_db(&norm, Some(&db));
        for dep in impact.dependent_files {
            if !related.contains(&dep) {
                related.push(dep);
            }
        }
        if let Ok(coupled) = crate::context::co_change::predict_coupled_files(
            &db.conn,
            std::slice::from_ref(&norm),
            3,
            0.5,
        ) {
            for item in coupled {
                if !related.contains(&item.coupled_with) {
                    related.push(item.coupled_with);
                }
            }
        }
    }
    related
}

pub(crate) fn evaluate_single_file_auth(
    proj_path: &Path,
    rel_path: &str,
    justification: &str,
    arch_pattern: &str,
    allow_cross: bool,
    state: &mut ServerState,
) -> SingleFileAuthOutcome {
    let db = CodeGraphDb::open_for_project(proj_path).ok();
    evaluate_single_file_auth_with_db(
        proj_path,
        rel_path,
        justification,
        arch_pattern,
        allow_cross,
        state,
        db.as_ref(),
    )
}

fn evaluate_new_file_reuse_gate(
    proj_path: &Path,
    norm_rel_path: &str,
    state: &ServerState,
    db: Option<&CodeGraphDb>,
) -> Result<Option<String>, String> {
    if crate::context::ast::metrics::is_test_file_path(norm_rel_path) {
        return Ok(None);
    }
    let Some(db_ref) = db else {
        return Ok(None);
    };
    let candidates = crate::context::graph_rag::reuse_guard::find_reuse_candidates_for_new_file(
        db_ref,
        norm_rel_path,
    );
    if candidates.is_empty() {
        return Ok(None);
    }
    let any_inspected = crate::context::graph_rag::reuse_guard::has_inspected_any_candidate(
        &candidates,
        &state.inspected_files,
    );
    let require_reuse = crate::context::quality::config::load_project_config(proj_path)
        .effective_require_reuse_justification();
    if require_reuse && !any_inspected {
        return Err(crate::context::graph_rag::reuse_guard::format_uninspected_block(
            norm_rel_path,
            &candidates,
        ));
    }
    Ok(Some(
        crate::context::graph_rag::reuse_guard::format_reuse_reminder(
            norm_rel_path,
            &candidates,
            any_inspected,
        ),
    ))
}

pub(crate) fn evaluate_single_file_auth_with_db(
    proj_path: &Path,
    rel_path: &str,
    justification: &str,
    arch_pattern: &str,
    allow_cross: bool,
    state: &mut ServerState,
    db: Option<&CodeGraphDb>,
) -> SingleFileAuthOutcome {
    evaluate_single_file_auth_with_options(
        proj_path,
        rel_path,
        justification,
        arch_pattern,
        allow_cross,
        state,
        db,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_single_file_auth_with_options(
    proj_path: &Path,
    rel_path: &str,
    justification: &str,
    arch_pattern: &str,
    allow_cross: bool,
    state: &mut ServerState,
    db: Option<&CodeGraphDb>,
    is_plan_auto_auth: bool,
) -> SingleFileAuthOutcome {
    let mut outcome = SingleFileAuthOutcome {
        rel_path: rel_path.to_string(),
        is_passed: false,
        is_new: false,
        target_loc: 0,
        risk_level: RiskLevel::Low,
        dependent_count: 0,
        error_msg: None,
        warning: None,
        snapshot_note: "No snapshot".to_string(),
        co_change_tip: None,
        quality_advisory: None,
        related_files: Vec::new(),
    };

    let (full_target_path, norm_rel_path) =
        match validate_path_scoped_normalized(proj_path, rel_path, allow_cross) {
            Ok(pair) => pair,
            Err(err_msg) => {
                outcome.error_msg = Some(format!("PATH_TRAVERSAL_PROHIBITED: {}", err_msg));
                return outcome;
            }
        };

    if norm_rel_path.is_empty() {
        outcome.error_msg = Some("RELATIVE_PATH_REQUIRED: Target file path cannot resolve to workspace root.".to_string());
        return outcome;
    }

    outcome.rel_path = norm_rel_path.clone();

    let impact = assess_file_risk_with_db(&norm_rel_path, db);
    outcome.risk_level = impact.risk_level.clone();
    outcome.dependent_count = impact.dependent_count;
    outcome.related_files = impact.dependent_files;
    outcome.warning = impact.warning;

    let file_exists = full_target_path.exists();
    let cached_content = if file_exists && full_target_path.is_file() {
        std::fs::read_to_string(&full_target_path).ok()
    } else {
        None
    };
    outcome.is_new = !file_exists;
    outcome.target_loc = cached_content
        .as_deref()
        .map(|s| s.lines().count())
        .unwrap_or(0);

    let is_exempt = is_exempt_from_loc_limit(&norm_rel_path);
    if outcome.is_new && !is_exempt {
        let mod_adv = validate_new_file_modularity_in_project(
            proj_path,
            &norm_rel_path,
            justification,
            db,
        );
        let reuse_adv = match evaluate_new_file_reuse_gate(
            proj_path,
            &norm_rel_path,
            state,
            db,
        ) {
            Ok(adv) => adv,
            Err(block_msg) => {
                outcome.error_msg = Some(block_msg);
                return outcome;
            }
        };
        outcome.quality_advisory = match (mod_adv, reuse_adv) {
            (Some(a), Some(b)) => Some(format!("{}\n{}", a, b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
    } else if !outcome.is_new
        && !is_exempt
        && let Some(content) = cached_content.as_deref()
    {
        let ast_adv = crate::context::ast::metrics::analyze_file_content_for_project(
            proj_path,
            content,
            &norm_rel_path,
            db,
            arch_pattern,
        )
        .format_advisory(&norm_rel_path);
        let safety_adv = crate::context::ast::test_safety::analyze_file_safety(content, &norm_rel_path)
            .format_all(&norm_rel_path);
        outcome.quality_advisory = match (ast_adv, safety_adv) {
            (Some(a), Some(b)) => Some(format!("{}\n{}", a, b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
    }

    if state.is_fast_path && impact.risk_level == RiskLevel::High {
        state.revoke_fast_path();
        let _ = state.auto_checkpoint(proj_path);
        outcome.error_msg = Some(format!(
            "FAST_PATH_HIGH_RISK_BLOCKED: `{}` is a High Risk hub ({} dependents) and cannot use Minor Task Fast-Path. Write an `implementation_plan.md` with critique and impact analysis and obtain user approval.",
            norm_rel_path, impact.dependent_count
        ));
        return outcome;
    }

    if impact.risk_level == RiskLevel::High
        && (justification.trim().len() < 10 || justification == "No justification provided")
    {
        outcome.error_msg = Some(format!(
            "HIGH_RISK_JUSTIFICATION_REQUIRED: Critical Hub (>8 callers). Justification explaining test mitigation required for `{}`.",
            norm_rel_path
        ));
        return outcome;
    }

    if let Err((owner, remaining_secs)) = crate::mcp::state::locks::acquire_file_lease_with_options(
        proj_path,
        &norm_rel_path,
        &state.session_id,
        crate::mcp::state::locks::DEFAULT_LEASE_TTL,
        is_plan_auto_auth,
        state.delegated_from_parent.as_deref(),
    ) {
        outcome.error_msg = Some(format!(
            "CONCURRENT_EDIT_CONFLICT: `{}` is leased by session `{}` ({}s remaining). Wait or coordinate before editing.",
            norm_rel_path, owner, remaining_secs
        ));
        return outcome;
    }

    // Success path: Record authorized file (not yet confirmed modified), invalidate prior verification, take snapshot, and check coupling
    state.record_authorized_file(&norm_rel_path);
    if state.is_fast_path {
        state.record_fast_path_file(&norm_rel_path);
    }
    state.verification_passed = false;
    outcome.snapshot_note = match create_file_snapshot(proj_path, &norm_rel_path, &state.session_id)
    {
        Ok(true) => "Snapshot created".to_string(),
        Ok(false) => {
            if outcome.is_new {
                "New file (no snapshot needed)".to_string()
            } else {
                "Snapshot skipped or already exists".to_string()
            }
        }
        Err(e) => format!("Snapshot error ({})", e),
    };
    outcome.is_passed = true;

    if let Some(db_ref) = db
        && let Ok(coupled) = crate::context::co_change::predict_coupled_files(
            &db_ref.conn,
            std::slice::from_ref(&norm_rel_path),
            3,
            0.5,
        )
    {
        for item in &coupled {
            if !outcome.related_files.contains(&item.coupled_with) {
                outcome.related_files.push(item.coupled_with.clone());
            }
        }
        if let Some(top) = coupled.iter().find(|c| c.confidence >= 0.6) {
            let cross_dir = Path::new(&top.coupled_with).parent() != Path::new(&top.file).parent();
            let domain_hint = if cross_dir {
                " Cross-directory co-change detected: consider colocating files serving the same domain/use case to narrow change blast radius."
            } else {
                ""
            };
            outcome.co_change_tip = Some(format!(
                "Historically `{}` is modified together with `{}` ({} co-changes, {:.0}% confidence).{}",
                top.coupled_with, top.file, top.co_change_count, top.confidence * 100.0, domain_hint
            ));
        }
    }

    state.record_impacted_related_files(&outcome.related_files);

    outcome
}
