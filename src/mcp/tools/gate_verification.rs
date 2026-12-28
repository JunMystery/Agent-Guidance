use serde_json::Value;
use std::path::Path;

use crate::mcp::state::ServerState;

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
    let prev_sig = state.last_failure_signature.clone();
    let cur_sig = fp.signature_hash.clone();
    let (repeat_count, files_unchanged) = state.record_failure_signature(
        fp.signature_hash,
        fp.summary.clone(),
        fp.files_hash,
    );
    let max_attempts = state.effective_max_fix_attempts();
    let max_distinct = state.effective_max_distinct_failures().max(max_attempts);
    let total_sig_failures: u32 = state.failure_signature_counts.values().sum();
    let is_oscillating = repeat_count >= 2
        && total_sig_failures >= max_attempts
        && prev_sig
            .as_deref()
            .is_some_and(|prev| prev != cur_sig.as_str());
    // Keep `fix_attempts` owned solely by `set_stage("Fix")`; `pass_verification` enforces
    // repeated-signature / A->B->A oscillation ceiling at `max_attempts` (3) and distinct ceiling at `max_distinct` (5).
    if repeat_count >= max_attempts || is_oscillating || total_sig_failures >= max_distinct {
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
            "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (CIRCUIT_BREAKER_TRIPPED) | Repeated Failure: {}/{} | Total Failures: {}/{}\n- Signature: `{}`\n- Workspace State: {}\n\nCircuit breaker tripped (repeated/oscillation failure or distinct verification failure ceiling reached). Stage reset to `Ask_Revise`, `plan_approved=false`, and file leases released. Inspect diffs with `session_continuity(operation=\"diff\")`, revert with `workflow_gate(action=\"rollback\")`, or ask the user before continuing.",
            repeat_count, max_attempts, total_sig_failures, max_distinct, fp.summary, file_note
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

fn is_runtime_error_line(trimmed: &str) -> bool {
    if trimmed.starts_with("TypeError:")
        || trimmed.starts_with("SyntaxError:")
        || trimmed.starts_with("panicked at")
    {
        return true;
    }
    trimmed.starts_with("thread '") && trimmed.contains("' panicked at")
}

pub(crate) fn output_indicates_failure(output: &str) -> bool {
    if output.contains("error[E") || output.contains("Traceback (most recent call last):") {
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

        if is_runtime_error_line(trimmed) {
            return true;
        }

        let lower = trimmed.to_lowercase();
        // Zero-test outputs (`0 passed`, `no tests ran`, etc.; not `10 passed`).
        for needle in [
            "0 passed",
            "0 tests passed",
            "no tests ran",
            "collected 0 items",
            "ran 0 tests",
            "0 specs",
        ] {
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

        // `failures:` / `errors:` unless explicitly zero (`failures: 0`, `errors: 0`)
        for label in ["failures:", "errors:"] {
            let mut fl_pos = 0;
            while let Some(idx) = lower[fl_pos..].find(label) {
                let abs = fl_pos + idx;
                let end = abs + label.len();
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
        .filter(|f| !state.has_authorized_file(f) && !state.has_modified_file(f))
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
    let require_completion = crate::context::quality::config::load_project_config(proj_path)
        .effective_require_plan_completion();
    let tamper_warning =
        super::gate_plan_parser::verify_and_sync_plan_from_disk(state, proj_path).err();
    if let Some(ref reason) = tamper_warning
        && require_completion
    {
        state.verification_passed = false;
        let _ = state.auto_checkpoint(proj_path);
        return format!(
            "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (PLAN_TAMPERED)\n\n{}\n\nRestore the approved checklist items in `implementation_plan.md`, or re-approve the updated plan with `workflow_gate(action=\"approve_plan\", user_confirmed=true)`.",
            reason
        );
    }
    super::gate_plan_parser::apply_completed_items(state, arguments);

    // Optional inline verification contract registration (runs exact same TEST_SAFETY_VIOLATION guard).
    let inline_cmd = arguments.get("verification_command").and_then(|v| v.as_str());
    let inline_kw = arguments.get("expected_output_keyword").and_then(|v| v.as_str());
    if inline_cmd.is_some() || inline_kw.is_some() {
        if let Err(blocked) = super::guidance_verify::register_verification_contract(
            proj_path,
            inline_cmd,
            inline_kw,
            state,
        ) {
            return blocked;
        }
        // If only verification_command was passed (no keyword), record command so exit_code is enforced.
        if let Some(cmd) = inline_cmd.map(str::trim).filter(|s| !s.is_empty())
            && inline_kw.map(str::trim).unwrap_or("").is_empty()
            && state.verification_command.is_none()
        {
            state.verification_command = Some(cmd.to_string());
        }
    }

    let output = arguments
        .get("verification_output")
        .or_else(|| arguments.get("command_output"))
        .and_then(|v| v.as_str());

    let mut exit_code_val: Option<i64> = None;
    let raw_exit_arg = arguments.get("exit_code").filter(|v| !v.is_null());
    if let Some(exit_val) = raw_exit_arg {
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
    } else if state.verification_command.is_some() {
        state.verification_passed = false;
        let _ = state.auto_checkpoint(proj_path);
        return "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (VERIFICATION_EXIT_CODE_MISSING)\n\nExplicit integer `exit_code` is required when a verification contract is registered.".to_string();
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
    } else if (state.verification_command.is_some()
        || state
            .modified_files
            .iter()
            .chain(state.authorized_files.iter())
            .any(|f| !super::gate_edit::is_exempt_from_loc_limit(f)))
        && output.map(|actual| actual.trim().is_empty()).unwrap_or(true)
    {
        state.verification_passed = false;
        let _ = state.auto_checkpoint(proj_path);
        return "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (VERIFICATION_OUTPUT_MISSING)\n\nNon-empty `verification_output` is required when a verification contract is registered or non-exempt code files were authorized/modified.".to_string();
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

    let justification = arguments.get("justification").and_then(|v| v.as_str());
    let integrity_advisories = match check_test_integrity_against_snapshots(proj_path, state, justification) {
        Ok(advs) => advs,
        Err(reason) => {
            state.verification_passed = false;
            let _ = state.auto_checkpoint(proj_path);
            return format!(
                "# Workflow Gate: [pass_verification]\n\nStatus: BLOCKED (TEST_INTEGRITY_VIOLATION)\n\n{}\n\nRestore skipped/ignored tests, or pass an explicit `justification` (>= 10 chars) if disabling a test is intentional.",
                reason
            );
        }
    };

    state.verification_passed = true;
    state.fix_attempts = 0;
    state.clear_failure_tracking();
    let _ = state.auto_checkpoint(proj_path);
    let pending_related: Vec<&String> = state
        .impacted_related_files
        .iter()
        .filter(|f| !state.has_authorized_file(f) && !state.has_modified_file(f))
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
    let pending_plan_count = state.pending_checklist_items().len();
    let status_label = if pending_plan_count > 0 && require_completion {
        format!("PARTIAL_PASSED (PLAN_INCOMPLETE: {} remaining)", pending_plan_count)
    } else {
        "PASSED".to_string()
    };
    let auto_advance = arguments
        .get("auto_advance")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let safety_blockers_clear =
        super::gate_stage::collect_post_edit_safety_findings(proj_path, state)
            .0
            .is_empty();
    let auto_advanced = if auto_advance
        && state.plan_approved
        && pending_plan_count == 0
        && tamper_warning.is_none()
        && safety_blockers_clear
    {
        state.workflow_stage = "Proposal".to_string();
        crate::mcp::state::locks::release_session_leases(&state.session_id);
        let _ = state.auto_checkpoint(proj_path);
        true
    } else {
        false
    };

    let plan_note = if let Some(warning) = tamper_warning {
        format!(
            "\n\n### Plan Checklist Tamper Warning (`PLAN_TAMPERED`)\n{}",
            warning
        )
    } else if auto_advanced {
        "\n\nStage auto-advanced to `Proposal` (leases released; explicit `advance(target_stage=\"Proposal\")` remains idempotent).".to_string()
    } else if pending_plan_count == 0 {
        "\n\n-> NEXT STEP: Call `workflow_gate(action=\"advance\", target_stage=\"Proposal\")` to run final exit gates before reporting completion.".to_string()
    } else {
        let pending_plan = state.pending_checklist_items();
        let mark_hint = if state.plan_artifact_path.is_some() {
            "Do NOT stop early. Continue and mark `[x]` in the plan file before advancing to Proposal/Review:"
        } else {
            "Do NOT stop early. Complete remaining items (or pass `completed_items`) before advancing to Proposal/Review:"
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
    let integrity_note = if integrity_advisories.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n### Test Integrity Advisory\n{}",
            integrity_advisories.join("\n")
        )
    };
    format!(
        "# Workflow Gate: [pass_verification]\n\nStatus: {} | Plan Approved: {} | Stage: {} | Verification Passed: true | Fix Attempts: 0\n\nVerification passed and recorded in session checkpoint.{}{}{}",
        status_label, state.plan_approved, state.workflow_stage, related_note, integrity_note, plan_note
    )
}

fn count_skip_directives(content: &str) -> usize {
    use std::sync::OnceLock;
    static SKIP_RE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    let Some(re) = SKIP_RE
        .get_or_init(|| {
            regex::Regex::new(
                r"(?i)#\[ignore\b|@(?:pytest\.mark|unittest)\.skip\b|\b(?:xit|xdescribe|xtest)\s*\(|\bt\.skip(?:f|now)?\s*\(|\.skip\s*\(",
            )
            .ok()
        })
        .as_ref()
    else {
        return 0;
    };
    content
        .lines()
        .filter(|raw| {
            let t = raw.trim();
            !t.is_empty() && !t.starts_with("//") && (!t.starts_with('#') || t.starts_with("#["))
        })
        .map(|raw| re.find_iter(raw).count())
        .sum()
}

fn count_assertion_markers(content: &str) -> usize {
    const MARKERS: &[&str] = &["assert", "expect(", "t.error", "t.fatal"];
    content
        .lines()
        .map(|raw| {
            let low = raw.trim().to_ascii_lowercase();
            if low.starts_with("//") || low.starts_with('#') {
                0
            } else {
                MARKERS.iter().filter(|m| low.contains(**m)).count()
            }
        })
        .sum()
}

fn check_test_integrity_against_snapshots(
    proj_path: &Path,
    state: &ServerState,
    justification: Option<&str>,
) -> Result<Vec<String>, String> {
    let snap_dir = crate::mcp::snapshots::get_session_snapshot_dir(proj_path, &state.session_id);
    let has_justification = justification.map(str::trim).is_some_and(|j| j.len() >= 10);
    let mut seen = std::collections::HashSet::new();
    let mut advisories = Vec::new();
    let mut violations = Vec::new();

    for rel in state.modified_files.iter().chain(state.authorized_files.iter()) {
        let norm = rel.replace('\\', "/");
        let is_test_path = crate::context::ast::metrics::is_test_file_path(&norm);
        if !seen.insert(norm.clone()) || (!is_test_path && !norm.ends_with(".rs")) {
            continue;
        }
        let snap_path = snap_dir.join(&norm);
        let cur_path = proj_path.join(&norm);
        let (Ok(before), Ok(after)) = (
            std::fs::read_to_string(&snap_path),
            std::fs::read_to_string(&cur_path),
        ) else {
            continue;
        };
        if !is_test_path
            && !before.contains("#[test]")
            && !after.contains("#[test]")
            && !before.contains("#[cfg(test)]")
            && !after.contains("#[cfg(test)]")
        {
            continue;
        }
        let before_skips = count_skip_directives(&before);
        let after_skips = count_skip_directives(&after);
        if after_skips > before_skips && !has_justification {
            violations.push(format!(
                "- `{}` added {} new skip/ignore directive(s) ({} -> {}).",
                norm,
                after_skips - before_skips,
                before_skips,
                after_skips
            ));
        }
        let before_asserts = count_assertion_markers(&before);
        let after_asserts = count_assertion_markers(&after);
        if before_asserts > 0 && after_asserts == 0 {
            advisories.push(format!(
                "- `{}` dropped from {} assertion marker(s) to 0; confirm coverage was moved intentionally.",
                norm, before_asserts
            ));
        }
    }
    if !violations.is_empty() {
        return Err(format!(
            "Newly added test skip/ignore directives detected without justification:\n{}",
            violations.join("\n")
        ));
    }
    Ok(advisories)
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

    #[test]
    fn test_output_indicates_failure_anchors_runtime_errors_to_line_start() {
        assert!(!output_indicates_failure(
            "INFO handling TypeError: retryable edge test ok"
        ));
        assert!(!output_indicates_failure(
            "DEBUG note: panicked at test helper docs"
        ));
        assert!(!output_indicates_failure(
            "PASS parser handles SyntaxError: message"
        ));
        assert!(output_indicates_failure("TypeError: Cannot read properties"));
        assert!(output_indicates_failure("  SyntaxError: Unexpected token"));
        assert!(output_indicates_failure("panicked at src/main.rs:10:5:"));
        assert!(output_indicates_failure(
            "thread 'worker' panicked at 'boom', src/lib.rs:3:1"
        ));
    }

    #[test]
    fn test_pass_verification_requires_exit_code_and_checks_test_integrity() {
        let dir = std::env::temp_dir().join(format!(
            "ag_verify_int_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        let test_file = dir.join("tests/sample.test.js");
        std::fs::write(&test_file, "test('a', () => { assert.equal(1, 1); });\n").unwrap();

        let mut state = ServerState::new();
        state.verification_command = Some("node --test".to_string());
        state.expected_output_keyword = Some("pass".to_string());
        let missing_exit = handle_pass_verification(
            &serde_json::json!({ "verification_output": "pass 1" }),
            &mut state,
            &dir,
        );
        assert!(missing_exit.contains("VERIFICATION_EXIT_CODE_MISSING"), "got: {missing_exit}");

        crate::mcp::snapshots::create_file_snapshot(&dir, "tests/sample.test.js", &state.session_id).unwrap();
        state.record_modified_file("tests/sample.test.js");
        std::fs::write(&test_file, "test.skip('a', () => { assert.equal(1, 1); });\n").unwrap();
        let skipped = handle_pass_verification(
            &serde_json::json!({ "exit_code": 0, "verification_output": "pass 1" }),
            &mut state,
            &dir,
        );
        assert!(skipped.contains("TEST_INTEGRITY_VIOLATION"), "got: {skipped}");
        assert!(skipped.contains("(0 -> 1)"), "expected exact 0 -> 1 skip count, got: {skipped}");

        let allowed = handle_pass_verification(
            &serde_json::json!({ "exit_code": 0, "verification_output": "pass 1", "justification": "Temporarily skipped pending upstream fix" }),
            &mut state,
            &dir,
        );
        assert!(allowed.contains("Status: PASSED"), "got: {allowed}");

        std::fs::write(&test_file, "test('a', () => { /* empty */ });\n").unwrap();
        let zero_assert = handle_pass_verification(
            &serde_json::json!({ "exit_code": 0, "verification_output": "pass 1" }),
            &mut state,
            &dir,
        );
        assert!(zero_assert.contains("Status: PASSED") && zero_assert.contains("assertion marker"), "got: {zero_assert}");

        // Inline Rust #[cfg(test)] inside src/lib.rs must also be checked for newly added #[ignore]
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let lib_rs = dir.join("src/lib.rs");
        std::fs::write(&lib_rs, "pub fn f() {}\n#[cfg(test)]\nmod t { #[test] fn ok() { assert_eq!(1, 1); } }\n").unwrap();
        crate::mcp::snapshots::create_file_snapshot(&dir, "src/lib.rs", &state.session_id).unwrap();
        state.record_modified_file("src/lib.rs");
        std::fs::write(&lib_rs, "pub fn f() {}\n#[cfg(test)]\nmod t { #[test] #[ignore(\"skip\")] fn ok() { assert_eq!(1, 1); } }\n").unwrap();
        let inline_skip = handle_pass_verification(
            &serde_json::json!({ "exit_code": 0, "verification_output": "pass 1" }),
            &mut state,
            &dir,
        );
        assert!(inline_skip.contains("TEST_INTEGRITY_VIOLATION") && inline_skip.contains("src/lib.rs"), "got: {inline_skip}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_distinct_failures_trip_at_five_not_three() {
        let dir = std::env::temp_dir().join(format!(
            "ag_verify_distinct_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut state = ServerState::new();
        for i in 1..=4 {
            let res = record_verification_failure(
                &mut state,
                &dir,
                Some(&format!("ERROR: distinct_case_{i} failed")),
                Some(1),
                "failed",
            );
            assert!(res.is_ok(), "distinct failure {i} must not trip early: {res:?}");
        }
        let fifth = record_verification_failure(
            &mut state,
            &dir,
            Some("ERROR: distinct_case_5 failed"),
            Some(1),
            "failed",
        );
        assert!(fifth.is_err() && fifth.unwrap_err().contains("Total Failures: 5/5"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_inline_verify_safety_block_and_safe_auto_advance() {
        let dir = std::env::temp_dir().join(format!(
            "ag_verify_inline_adv_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut state = ServerState::new();
        state.plan_approved = true;
        state.workflow_stage = "Build".to_string();

        // Inline command with prod target is blocked by TEST_SAFETY_VIOLATION.
        let blocked = handle_pass_verification(
            &serde_json::json!({
                "verification_command": "NODE_ENV=production npm test",
                "expected_output_keyword": "pass",
                "exit_code": 0,
                "verification_output": "pass 1"
            }),
            &mut state,
            &dir,
        );
        assert!(blocked.contains("TEST_SAFETY_VIOLATION"), "got: {blocked}");
        assert!(!state.verification_passed);
        assert_eq!(state.workflow_stage, "Build");

        // Safe inline contract passes and auto-advances to Proposal when checklist is empty and 0 blockers.
        let ok = handle_pass_verification(
            &serde_json::json!({
                "verification_command": "cargo test --lib",
                "expected_output_keyword": "test result: ok",
                "exit_code": 0,
                "verification_output": "test result: ok. 5 passed; 0 failed"
            }),
            &mut state,
            &dir,
        );
        assert!(ok.contains("Status: PASSED"), "got: {ok}");
        assert!(ok.contains("auto-advanced to `Proposal`"), "got: {ok}");
        assert_eq!(state.workflow_stage, "Proposal");

        // Explicit advance(Proposal) remains idempotent.
        let idem = super::super::gate_stage::handle_advance(
            &serde_json::json!({ "target_stage": "Proposal", "project_path": dir.to_str().unwrap() }),
            &mut state,
            &dir,
        );
        assert!(idem.contains("Proposal") && idem.contains("idempotent"), "got: {idem}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_count_skip_directives_no_double_counting() {
        let single_cases = [
            "test.skip('a', () => {});",
            "it.skip('a', () => {});",
            "describe.skip('suite', () => {});",
            "xit('a', () => {});",
            "xdescribe('s', () => {});",
            "xtest('t', () => {});",
            "#[ignore]",
            "#[ignore = \"slow\"]",
            "@pytest.mark.skip",
            "@pytest.mark.skip(reason=\"flaky\")",
            "@unittest.skip(\"legacy\")",
            "t.Skip(\"not ready\")",
            "t.Skipf(\"skip %s\", name)",
            "t.SkipNow()",
        ];
        for line in single_cases {
            assert_eq!(count_skip_directives(line), 1, "expected 1 for: {line}");
        }
        assert_eq!(count_skip_directives("// test.skip('commented', () => {});"), 0);
        assert_eq!(count_skip_directives("# @pytest.mark.skip commented"), 0);
        assert_eq!(count_skip_directives("test.skip('a', fn); it.skip('b', fn);"), 2);
    }
}
