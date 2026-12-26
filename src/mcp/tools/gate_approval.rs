use serde_json::Value;
use std::path::Path;

use crate::mcp::state::ServerState;
use crate::mcp::state::permissions::is_valid_architecture_pattern;
use super::helpers::resolve_architecture_pattern;

pub(crate) fn validate_approval_not_question_response(
    user_msg: Option<&str>,
    justification: &str,
) -> Option<String> {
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

    let just_lower = justification.to_lowercase();
    if just_lower.contains("chọn phương án")
        || just_lower.contains("chọn đáp án")
        || just_lower.contains("ask_question")
        || just_lower.contains("trả lời câu hỏi")
        || just_lower.contains("answered question")
        || just_lower.contains("question choice")
        || just_lower.contains("selected option")
    {
        let has_explicit_approval = user_msg
            .map(|m| {
                let m_lower = m.to_lowercase();
                m_lower.contains("proceed")
                    || m_lower.contains("approved")
                    || m_lower.contains("duyệt")
                    || m_lower.contains("đồng ý")
                    || m_lower.contains("chấp nhận")
            })
            .unwrap_or(false);

        if !has_explicit_approval {
            return Some("# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED | Error: QUESTION_CHOICE_NOT_PLAN_APPROVAL: Answering an `ask_question` prompt (/grill-me) is design clarification, NOT plan approval. Present `implementation_plan.md` (`RequestFeedback: true`) in a standalone turn (without calling ask_question) and wait for the user to explicitly click 'Proceed' or send plan approval.".to_string());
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
        state.plan_checklist_hash = (!analysis.checklist_hash.is_empty())
            .then(|| analysis.checklist_hash.clone());
    } else {
        state.plan_artifact_path = None;
        state.plan_checklist.clear();
        state.plan_checklist_hash = None;
    }
}

fn record_verification_failure(
    state: &mut ServerState,
    proj_path: &Path,
    output: Option<&str>,
    exit_code: Option<i64>,
    fallback_reason: &str,
) -> Result<String, String> {
    let fp = super::gate_failure::fingerprint_failure(
        output,
        exit_code,
        fallback_reason,
        proj_path,
        state,
    );
    let has_tracked_files = !fp.files_hash.is_empty();
    let (repeat_count, files_unchanged) = state.record_failure_signature(
        fp.signature_hash,
        fp.summary.clone(),
        fp.files_hash,
    );
    let max_attempts = state.effective_max_fix_attempts();
    if repeat_count >= max_attempts {
        let file_note = if !has_tracked_files {
            "No tracked code edits recorded between attempts."
        } else if files_unchanged {
            "Tracked files unchanged since previous failed attempt."
        } else {
            "Tracked files changed, but the same failure persisted."
        };
        state.trip_circuit_breaker();
        let _ = state.auto_checkpoint(proj_path);
        return Err(format!(
            "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (CIRCUIT_BREAKER_TRIPPED) | Repeated Failure: {}/{}\n- Signature: `{}`\n- Workspace State: {}\n\nSame failure repeated {} times (including oscillation loops). Stage reset to `Ask_Revise`, `plan_approved=false`, and file leases released. Inspect diffs with `session_continuity(operation=\"diff\")`, revert with `workflow_gate(action=\"rollback\")`, or ask the user before continuing.",
            repeat_count, max_attempts, fp.summary, file_note, repeat_count
        ));
    }
    let _ = state.auto_checkpoint(proj_path);
    let unchanged_note = if files_unchanged {
        " (files unchanged since last failure)"
    } else {
        ""
    };
    Ok(format!(
        "\n- Repeated Failure Count: {}/{} (`{}`){}",
        repeat_count, max_attempts, fp.summary, unchanged_note
    ))
}

pub(crate) fn handle_approve_plan(
    arguments: &Value,
    state: &mut ServerState,
    user_confirmed: bool,
    user_msg: Option<&str>,
    proj_path: &Path,
) -> String {
    let justification = arguments
        .get("justification")
        .and_then(|j| j.as_str())
        .unwrap_or("");

    if let Some(blocked) = validate_approval_not_question_response(user_msg, justification) {
        state.plan_approved = false;
        return blocked;
    }

    if user_msg.is_some_and(ServerState::is_negated_message) {
        if user_confirmed || state.plan_approved {
            state.plan_approved = false;
            return "# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED | Error: USER_APPROVAL_NEGATED: Explicit negation detected in `user_message`. `user_confirmed=true` cannot override user rejection or pause.".to_string();
        }
        state.plan_approved = false;
    }

    let msg_approves = user_msg.map(ServerState::is_approval_message).unwrap_or(false);
    if !user_confirmed && !msg_approves && !state.plan_approved {
        return "# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED | Error: USER_APPROVAL_REQUIRED: Plan approval cannot be self-granted by AI agents. You MUST present `implementation_plan.md` (`RequestFeedback: true`) in a standalone turn and wait for the user to explicitly click 'Proceed' or send an approval message. Never use `ask_question` answers as a substitute for plan approval.".to_string();
    }

    let has_explicit_arch = arguments.get("architecture_pattern").is_some();
    let raw_arch = arguments
        .get("architecture_pattern")
        .and_then(|a| a.as_str())
        .unwrap_or("Auto");
    let arch_pattern = resolve_architecture_pattern(raw_arch, proj_path, state);
    if (has_explicit_arch || !state.deferred_authorized_paths.is_empty())
        && !is_valid_architecture_pattern(&arch_pattern)
    {
        return format!(
            "# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED (ARCHITECTURE_GATE_BLOCKED)\n- Declared Architecture: '{}'\n\nError: ARCHITECTURE_GATE_BLOCKED: Invalid `architecture_pattern`. Allowed: 'Clean_Architecture', 'Layered_Architecture', 'Package_By_Feature', 'Orchestrator', 'CLI_Pipeline', 'Flat_Library', or 'Auto'.",
            if arch_pattern.is_empty() { "NONE" } else { &arch_pattern }
        );
    }

    let mut paths = super::gate_edit::extract_target_paths(arguments);
    for dp in &state.deferred_authorized_paths {
        if !paths.contains(dp) {
            paths.push(dp.clone());
        }
    }

    let plan_analysis =
        super::gate_plan_parser::analyze_plan_artifact(proj_path, arguments, state);
    if let Some((ref analysis, ref plan_path)) = plan_analysis
        && crate::context::quality::config::load_project_config(proj_path)
            .effective_require_plan_critique()
        && (!analysis.has_critique_section || !analysis.has_impact_section)
    {
        let mut missing = Vec::new();
        if !analysis.has_critique_section {
            missing.push("Critical Challenge / Trade-offs (e.g. `## Critical Challenge & Trade-offs`)");
        }
        if !analysis.has_impact_section {
            missing.push("Cross-Feature Impact Analysis (e.g. `## Cross-Feature Impact Analysis`)");
        }
        state.plan_approved = false;
        let _ = state.auto_checkpoint(proj_path);
        return format!(
            "# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED (PLAN_CRITIQUE_REQUIRED)\n- Plan Artifact: `{}`\n- Missing Section(s): {}\n\nAdd concrete content under the missing section(s) before approving this plan (or set `[workflow] require_plan_critique = false` in `.agent-guidance.toml`).",
            plan_path.display(),
            missing.join("; ")
        );
    }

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

    if !paths.is_empty() {
        if !is_valid_architecture_pattern(&arch_pattern) {
            return format!(
                "# Workflow Gate: [approve_plan]\n\nStatus: BLOCKED (ARCHITECTURE_GATE_BLOCKED)\n- Declared Architecture: '{}'\n\nError: ARCHITECTURE_GATE_BLOCKED: Invalid `architecture_pattern`.",
                if arch_pattern.is_empty() { "NONE" } else { &arch_pattern }
            );
        }

        let allow_cross = arguments
            .get("allow_cross_workspace")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if let Some(blocked_msg) = super::helpers_path::check_cross_workspace_guard(
            proj_path,
            &paths,
            state,
            allow_cross,
        ) {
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

        let batch_report = super::gate_edit_batch::handle_batch_authorize(
            proj_path,
            &paths,
            justification,
            &arch_pattern,
            allow_cross,
            state,
        );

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

        return format!(
            "# Workflow Gate: [approve_plan & pre-authorized]\n\nStatus: PASSED | Plan Approved: true | Stage: {}\nBatch Pre-Authorization: {} file(s) processed.{}{}\n\n{}",
            state.workflow_stage,
            paths.len(),
            auto_note,
            checklist_note,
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
    format!(
        "# Workflow Gate: [approve_plan]\n\nStatus: PASSED | Plan Approved: true | Stage: {}{}",
        state.workflow_stage, checklist_note
    )
}

fn has_ascii_word_boundary(haystack: &str, start: usize, end: usize) -> bool {
    let before_ok = haystack[..start]
        .chars()
        .next_back()
        .map(|c| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(true);
    let after_ok = haystack[end..]
        .chars()
        .next()
        .map(|c| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(true);
    before_ok && after_ok
}

fn is_zero_count_negated(lower: &str, kw_start: usize, kw_end: usize) -> bool {
    let prefix = lower[..kw_start].trim_end();
    if prefix.ends_with("0")
        && prefix
            .strip_suffix('0')
            .and_then(|s| s.chars().next_back())
            .is_none_or(|c| !c.is_ascii_digit())
    {
        return true;
    }
    if let Some(before_tests) = prefix.strip_suffix("tests") {
        let bt = before_tests.trim_end();
        if bt.ends_with('0')
            && bt
                .strip_suffix('0')
                .and_then(|s| s.chars().next_back())
                .is_none_or(|c| !c.is_ascii_digit())
        {
            return true;
        }
    }
    for neg in ["no", "not", "without", "never"] {
        if let Some(before) = prefix.strip_suffix(neg)
            && before
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
        {
            return true;
        }
    }
    let suffix = lower[kw_end..].trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '=');
    suffix.starts_with('0')
        && suffix
            .as_bytes()
            .get(1)
            .is_none_or(|b| !b.is_ascii_digit())
}

pub(crate) fn output_indicates_failure(output: &str) -> bool {
    if output.contains("error[E") {
        return true;
    }
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Passing cargo test line (e.g. `test my_failed_case ... ok`) is not a failure.
        if trimmed.starts_with("test ") && trimmed.ends_with("... ok") {
            continue;
        }

        // Case-sensitive `FAIL ` / `FAIL:` / `FAIL\t`
        let mut f_pos = 0;
        while let Some(idx) = trimmed[f_pos..].find("FAIL") {
            let abs = f_pos + idx;
            let after = abs + 4;
            let before_ok = trimmed[..abs]
                .chars()
                .next_back()
                .is_none_or(|c| c.is_whitespace() || c == '[' || c == '(');
            let next_ch = trimmed[after..].chars().next();
            if before_ok && matches!(next_ch, Some(' ' | '\t' | ':')) {
                return true;
            }
            f_pos = after;
        }

        let lower = trimmed.to_lowercase();
        // `0 passed` / `0 tests passed` (not `10 passed`).
        // Note: `test_fix_stage_edit_auth_unknown_action_arch_validation_and_cache_invalidation`
        // intentionally rejects `"test result: ok. 0 passed; 0 failed"` as zero-test verification.
        for needle in ["0 passed", "0 tests passed"] {
            let mut pos = 0;
            while let Some(idx) = lower[pos..].find(needle) {
                let abs = pos + idx;
                let end = abs + needle.len();
                if has_ascii_word_boundary(&lower, abs, end) {
                    let prefix = lower[..abs].trim_end();
                    if !prefix.ends_with("not") {
                        return true;
                    }
                }
                pos = end;
            }
        }

        // `failures:` unless explicitly zero (`failures: 0`)
        let mut fl_pos = 0;
        while let Some(idx) = lower[fl_pos..].find("failures:") {
            let abs = fl_pos + idx;
            let end = abs + "failures:".len();
            let before_ok = lower[..abs]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
            if before_ok {
                let rest = lower[end..].trim_start();
                let is_zero = rest.starts_with('0')
                    && rest.as_bytes().get(1).is_none_or(|b| !b.is_ascii_digit());
                if !is_zero {
                    return true;
                }
            }
            fl_pos = end;
        }

        // `failed` unless negated / zero count
        let mut fd_pos = 0;
        while let Some(idx) = lower[fd_pos..].find("failed") {
            let abs = fd_pos + idx;
            let end = abs + "failed".len();
            if has_ascii_word_boundary(&lower, abs, end) && !is_zero_count_negated(&lower, abs, end)
            {
                return true;
            }
            fd_pos = end;
        }
    }
    false
}

fn format_self_repair_directive(state: &ServerState) -> String {
    let pending: Vec<&String> = state
        .impacted_related_files
        .iter()
        .filter(|f| !state.authorized_files.contains(*f) && !state.modified_files.contains(*f))
        .take(8)
        .collect();
    if pending.is_empty() {
        return "\n\n**Self-Repair Directive**: Trace the root cause across failing files and their callers/dependents, authorize & fix all affected files together, and re-run verification until green before reporting back.".to_string();
    }
    let list = pending
        .iter()
        .map(|f| format!("`{}`", f))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "\n\n**Self-Repair Directive**: Inspect the failing files and related dependent/co-change files ({}), authorize & fix all affected files together, and re-run verification until green before reporting back.",
        list
    )
}

pub(crate) fn handle_pass_verification(
    arguments: &Value,
    state: &mut ServerState,
    proj_path: &Path,
) -> String {
    let tamper_warning =
        super::gate_plan_parser::verify_and_sync_plan_from_disk(state, proj_path).err();
    super::gate_plan_parser::apply_completed_items(state, arguments);

    let output = arguments
        .get("verification_output")
        .or_else(|| arguments.get("command_output"))
        .and_then(|v| v.as_str());

    let mut exit_code_val: Option<i64> = None;
    if let Some(exit_val) = arguments.get("exit_code").filter(|v| !v.is_null()) {
        let Some(code) = exit_val.as_i64() else {
            state.verification_passed = false;
            let _ = state.auto_checkpoint(proj_path);
            return "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (VERIFICATION_EXIT_CODE_INVALID)\n\n`exit_code` must be an integer.".to_string();
        };
        exit_code_val = Some(code);
        if code != 0 {
            state.verification_passed = false;
            let streak_note = match record_verification_failure(
                state,
                proj_path,
                output,
                Some(code),
                "exit_code_nonzero",
            ) {
                Ok(n) => n,
                Err(breaker) => return breaker,
            };
            return format!(
                "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (VERIFICATION_EXIT_CODE_NONZERO) | Exit Code: {}{}\n\nVerification command exited with non-zero status. Fix failing checks and re-run verification before calling `pass_verification`.{}",
                code,
                streak_note,
                format_self_repair_directive(state)
            );
        }
    }

    if let Some(expected_kw) = state
        .expected_output_keyword
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string)
    {
        let matched = output.map(|actual| actual.contains(&expected_kw)).unwrap_or(false);
        if !matched {
            state.verification_passed = false;
            let fallback = format!("keyword_missing:{}", expected_kw);
            let streak_note = match record_verification_failure(
                state,
                proj_path,
                output,
                exit_code_val,
                &fallback,
            ) {
                Ok(n) => n,
                Err(breaker) => return breaker,
            };
            return format!(
                "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (VERIFICATION_KEYWORD_MISSING) | Expected Keyword: `{}`{}\n\nVerification output was missing or did not match the registered contract keyword.",
                expected_kw, streak_note
            );
        }
    } else if state.verification_command.is_some()
        && output.map(|actual| actual.trim().is_empty()).unwrap_or(true)
    {
        state.verification_passed = false;
        let _ = state.auto_checkpoint(proj_path);
        return "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (VERIFICATION_OUTPUT_MISSING)\n\nVerification command is registered, so non-empty `verification_output` is required to confirm passing verification.".to_string();
    }

    if let Some(actual) = output
        && output_indicates_failure(actual)
    {
        state.verification_passed = false;
        let streak_note = match record_verification_failure(
            state,
            proj_path,
            Some(actual),
            exit_code_val,
            "output_failed",
        ) {
            Ok(n) => n,
            Err(breaker) => return breaker,
        };
        return format!(
            "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (VERIFICATION_OUTPUT_FAILED){}\n\nVerification output contains failure indicators (`0 passed`, `failed`, `failures:`, `error[E`, or `FAIL`). Fix the failing checks and re-run verification before calling `pass_verification`.{}",
            streak_note,
            format_self_repair_directive(state)
        );
    }

    state.verification_passed = true;
    state.fix_attempts = 0;
    state.clear_failure_tracking();
    let _ = state.auto_checkpoint(proj_path);
    let pending_related: Vec<&String> = state
        .impacted_related_files
        .iter()
        .filter(|f| !state.authorized_files.contains(*f) && !state.modified_files.contains(*f))
        .take(10)
        .collect();
    let related_note = if pending_related.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n### Impacted Related Files Review\nConfirm these dependent/co-change files remain compatible before finishing:\n{}",
            pending_related
                .iter()
                .map(|f| format!("- `{}`", f))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    let pending_plan = state.pending_checklist_items();
    let plan_note = if let Some(warning) = tamper_warning {
        format!(
            "\n\n### Plan Checklist Tamper Warning (`PLAN_TAMPERED`)\n{}",
            warning
        )
    } else if pending_plan.is_empty() {
        String::new()
    } else {
        let mark_hint = if state.plan_artifact_path.is_some() {
            "Complete and mark `[x]` in `implementation_plan.md` before exiting to Proposal/Review:"
        } else {
            "Complete remaining items (or pass `completed_items`) before exiting to Proposal/Review:"
        };
        format!(
            "\n\n### Pending Plan Checklist ({})\n{}\n{}",
            pending_plan.len(),
            mark_hint,
            pending_plan
                .iter()
                .map(|t| format!("- [ ] {}", t))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    format!(
        "# Workflow Gate: [pass_verification]\n\nStatus: PASSED | Plan Approved: {} | Stage: {} | Verification Passed: true | Fix Attempts: 0\n\nVerification passed and recorded in session checkpoint.{}{}",
        state.plan_approved, state.workflow_stage, related_note, plan_note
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pass_verification_blocks_nonzero_exit_code() {
        let dir = std::env::temp_dir().join(format!(
            "ag_verify_exit_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let mut state = ServerState::new();
        let out = handle_pass_verification(
            &serde_json::json!({ "exit_code": 1, "verification_output": "test result: ok" }),
            &mut state,
            &dir,
        );
        assert!(out.contains("VERIFICATION_EXIT_CODE_NONZERO"));
        assert!(!state.verification_passed);

        let bad = handle_pass_verification(
            &serde_json::json!({ "exit_code": "1", "verification_output": "test result: ok" }),
            &mut state,
            &dir,
        );
        assert!(bad.contains("VERIFICATION_EXIT_CODE_INVALID"));
        assert!(!state.verification_passed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_output_indicates_failure_rejects_zero_passed_variants() {
        assert!(output_indicates_failure(
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
        ));
        assert!(output_indicates_failure(
            "test result: FAILED. 0 passed; 1 failed; 0 ignored"
        ));
        assert!(output_indicates_failure(
            "0 passed; 0 ignored; 0 filtered out"
        ));
        assert!(!output_indicates_failure(
            "test result: ok. 1 passed; 0 failed; 0 ignored"
        ));
    }
}
