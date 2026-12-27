use super::*;

#[test]
fn test_workflow_gate_auth_approval_zero_turn_and_new_file() {
    let temp_dir = std::env::temp_dir().join(format!("ag_gate_core_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    let core_file = temp_dir.join("src/core.rs");
    std::fs::write(&core_file, "pub struct CoreConfig;\n").unwrap();
    let proj = temp_dir.to_str().unwrap();

    // 1. Unconfirmed approve_plan blocked; confirmed approve_plan + set_stage Build succeeds
    let mut s = ServerState::new();
    assert!(!s.plan_approved);
    handle_tool_call("workflow_gate", json!({ "action": "approve_plan", "project_path": proj }), &mut s).unwrap();
    assert!(!s.plan_approved);
    handle_tool_call("workflow_gate", json!({ "action": "approve_plan", "project_path": proj, "user_confirmed": true }), &mut s).unwrap();
    assert!(s.plan_approved);
    let st_text = handle_tool_call("workflow_gate", json!({ "action": "set_stage", "target_stage": "Build" }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(st_text.contains("Status: PASSED") && s.workflow_stage == "Build");

    // 2. Missing relative_path blocked
    let miss_text = handle_tool_call("workflow_gate", json!({ "action": "authorize_edit", "architecture_pattern": "Clean_Architecture", "justification": "General feature build" }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(miss_text.contains("BLOCKED (RELATIVE_PATH_REQUIRED)") && miss_text.contains("cohesion check"));

    // 3. Auto architecture auth + precode guidance
    let auto_text = handle_tool_call("workflow_gate", json!({ "action": "authorize_edit", "relative_path": "src/main.rs", "architecture_pattern": "Auto", "risk_level": "LOW", "justification": "Refactoring test" }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(auto_text.contains("Status: PASSED") && s.edit_authorized && s.active_architecture_pattern.is_some());
    let precode_text = handle_tool_call("guidance", json!({ "operation": "precode" }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(precode_text.contains("Architecture Pattern:"));

    // 4. New file modular mandate (fresh state so prior session's active architecture doesn't override)
    let mut s_nf = ServerState::new();
    s_nf.plan_approved = true;
    s_nf.set_stage("Build").unwrap();
    let nf_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_path": "frontend/src/views/ProcurementView.tsx", "architecture_pattern": "Layered_Architecture", "justification": "Build new procurement view and modals" }),
        &mut s_nf,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(nf_text.contains("Status: PASSED") && nf_text.contains("[NEW FILE]") && nf_text.contains("Quality Target (") && nf_text.contains("LOC soft") && nf_text.contains("Layered_Architecture Architecture"), "got: {nf_text}");

    // 5. Zero-turn Plan -> Build on authorize_edit + snapshot rollback
    let mut s_zt = ServerState::new();
    s_zt.workflow_stage = "Plan".to_string();
    s_zt.plan_approved = true;
    let auth_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_path": "src/core.rs", "architecture_pattern": "CLI_Pipeline", "justification": "Modifying core config with unit tests" }),
        &mut s_zt,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(auth_text.contains("Status: PASSED") && s_zt.workflow_stage == "Build" && s_zt.edit_authorized);
    std::fs::write(&core_file, "pub struct CoreConfig;\npub fn new_modified_code() {}\n").unwrap();
    let rb_text = handle_tool_call("workflow_gate", json!({ "action": "rollback", "project_path": proj }), &mut s_zt)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(rb_text.contains("Successfully restored 1 file(s)"));
    assert_eq!(std::fs::read_to_string(&core_file).unwrap(), "pub struct CoreConfig;\n");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_workflow_gate_soft_loc_and_ast_function_complexity() {
    let temp_dir = std::env::temp_dir().join(format!("ag_gate_complex_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let proj = temp_dir.to_str().unwrap();

    let lines: Vec<String> = (1..=560).map(|i| format!("// Line {i}")).collect();
    std::fs::write(temp_dir.join("LargeService.kt"), lines.join("\n")).unwrap();

    let mut c_lines = vec![
        "pub fn deeply_nested(a: i32, b: i32, c: i32, d: i32, e: i32) -> i32 {".to_string(),
        "    if a > 0 { for i in 0..b { if i > c { while d > 0 { if e > 1 { return 1; } } } } }".to_string(),
    ];
    for i in 1..=62 {
        c_lines.push(format!("    let step_{i} = {i};"));
    }
    c_lines.push("    0\n}".to_string());
    std::fs::write(temp_dir.join("ComplexHandler.rs"), c_lines.join("\n")).unwrap();

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();

    let loc_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "relative_path": "LargeService.kt", "justification": "Add new user authentication logic", "architecture_pattern": "Clean_Architecture", "project_path": proj }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(loc_text.contains("Status: PASSED") && !loc_text.contains("BLOCKED") && loc_text.contains("Soft File LOC Notice") && loc_text.contains("adaptive soft limit"));

    let auth_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "relative_path": "ComplexHandler.rs", "justification": "Inspect complexity advisory on existing handler", "architecture_pattern": "CLI_Pipeline", "project_path": proj }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(auth_text.contains("Status: PASSED") && auth_text.contains("Function `deeply_nested`") && auth_text.contains("cyclomatic=") && auth_text.contains("nesting="));

    let verify_text = handle_tool_call(
        "guidance",
        json!({ "operation": "verify", "verification_command": "cargo test", "expected_output_keyword": "ok", "project_path": proj }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(verify_text.contains("Empirical Verification Contract Registered") && verify_text.contains("Post-Edit Quality & Complexity Advisory") && verify_text.contains("deeply_nested"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_validate_plan_edge_cases_required_for_code_and_exempt_for_docs() {
    let temp_dir = std::env::temp_dir().join(format!("ag_plan_edge_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    let proj = temp_dir.to_str().unwrap();
    let plan_path = temp_dir.join("implementation_plan.md");

    let mut state = ServerState::new();

    // 1. Source code plan without Edge Cases -> BLOCKED
    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Reuse existing helper rather than duplicating code.\n## Cross-Feature Impact\n- Affects `src/parser.rs` callers across indexing.\n## Proposed Changes\n- `src/parser.rs`\n## Checklist\n- [ ] Update parser\n",
    )
    .unwrap();
    let out = handle_tool_call(
        "workflow_gate",
        json!({ "action": "validate_plan", "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }),
        &mut state,
    )
    .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(out.contains("PLAN_CRITIQUE_REQUIRED") && out.contains("Edge Cases"), "got: {out}");

    // 2. Source code plan with placeholder Edge Cases -> BLOCKED
    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Reuse existing helper rather than duplicating code.\n## Cross-Feature Impact\n- Affects `src/parser.rs` callers across indexing.\n## Proposed Changes\n- `src/parser.rs`\n## Edge Cases & Failure Modes\n- N/A\n## Checklist\n- [ ] Update parser\n",
    )
    .unwrap();
    let out_na = handle_tool_call(
        "workflow_gate",
        json!({ "action": "validate_plan", "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }),
        &mut state,
    )
    .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(out_na.contains("PLAN_CRITIQUE_REQUIRED") && out_na.contains("Edge Cases"), "got: {out_na}");

    // 3. Source code plan with substantive Edge Cases -> PASSED
    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Reuse existing helper rather than duplicating code.\n## Cross-Feature Impact\n- Affects `src/parser.rs` callers across indexing.\n## Proposed Changes\n- `src/parser.rs`\n## Edge Cases & Failure Modes\n- Empty input returns Ok(vec![]), malformed UTF-8 returns descriptive error.\n## Checklist\n- [ ] Update parser\n",
    )
    .unwrap();
    let out_ok = handle_tool_call(
        "workflow_gate",
        json!({ "action": "validate_plan", "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }),
        &mut state,
    )
    .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(out_ok.contains("Status: PASSED"), "got: {out_ok}");

    // 4. Docs/config/test-only plan without Edge Cases -> PASSED (exempt)
    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Keep README concise and aligned with runtime flags.\n## Cross-Feature Impact\n- Touches `README.md` and `tests/doc_test.rs` only.\n## Checklist\n- [ ] Update `README.md`\n",
    )
    .unwrap();
    let out_doc = handle_tool_call(
        "workflow_gate",
        json!({ "action": "validate_plan", "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }),
        &mut state,
    )
    .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(out_doc.contains("Status: PASSED"), "got: {out_doc}");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_pass_verification_sets_flag_and_enforces_exit_gate() {
    let temp_dir = std::env::temp_dir().join(format!("ag_verify_gate_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&temp_dir);

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();

    handle_tool_call(
        "guidance",
        json!({
            "operation": "verify",
            "project_path": temp_dir.to_str().unwrap(),
            "verification_command": "npm test",
            "expected_output_keyword": "VERIFY_OK"
        }),
        &mut state,
    )
    .unwrap();
    assert!(!state.verification_passed);

    // Lowercase "proposal" via set_stage must be blocked before pass_verification
    let blocked = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "set_stage",
            "target_stage": "proposal",
            "project_path": temp_dir.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    assert!(blocked["content"][0]["text"].as_str().unwrap().contains("VERIFICATION_NOT_PASSED"));

    // Mismatched output stays blocked
    let bad_pass = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "pass_verification",
            "exit_code": 0,
            "verification_output": "FAIL: 1 failed",
            "project_path": temp_dir.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    assert!(bad_pass["content"][0]["text"].as_str().unwrap().contains("VERIFICATION_KEYWORD_MISSING"));
    assert!(!state.verification_passed);

    // Matching output marks verification_passed=true and unlocks Proposal
    let good_pass = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "pass_verification",
            "exit_code": 0,
            "verification_output": "All ok\nVERIFY_OK",
            "project_path": temp_dir.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    assert!(good_pass["content"][0]["text"].as_str().unwrap().contains("Status: PASSED"));
    assert!(state.verification_passed);

    let adv = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "advance",
            "target_stage": "proposal",
            "project_path": temp_dir.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    assert_eq!(state.workflow_stage, "Proposal");
    assert!(!adv["content"][0]["text"].as_str().unwrap().contains("BLOCKED"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_fix_stage_edit_auth_unknown_action_arch_validation_and_cache_invalidation() {
    let temp_dir = std::env::temp_dir().join(format!("ag_gate_hardening_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    let lib_file = temp_dir.join("src/lib.rs");
    std::fs::write(&lib_file, "pub fn answer() -> i32 { 42 }\n").unwrap();

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Fix").unwrap();

    // 1. Unknown action returns -32602
    let unknown_err = handle_tool_call(
        "workflow_gate",
        json!({ "action": "nonexistent_action" }),
        &mut state,
    )
    .unwrap_err();
    assert_eq!(unknown_err.0, -32602);

    // 2. Invalid architecture_pattern blocked across set_architecture, approve_plan, advance, authorize_edit
    for args in [
        json!({"action": "set_architecture", "architecture_pattern": "Spaghetti", "project_path": temp_dir.to_str().unwrap()}),
        json!({"action": "approve_plan", "user_confirmed": true, "architecture_pattern": "Spaghetti", "project_path": temp_dir.to_str().unwrap()}),
        json!({"action": "advance", "target_stage": "Build", "architecture_pattern": "Spaghetti", "project_path": temp_dir.to_str().unwrap()}),
        json!({"action": "authorize_edit", "relative_path": "src/lib.rs", "architecture_pattern": "Spaghetti", "project_path": temp_dir.to_str().unwrap()}),
    ] {
        let res = handle_tool_call("workflow_gate", args.clone(), &mut state).unwrap();
        let text = res["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("ARCHITECTURE_GATE_BLOCKED"), "Expected arch block for {:?}, got: {}", args, text);
    }

    // 3. Edit authorization succeeds in Fix stage
    let fix_auth = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "relative_path": "src/lib.rs",
            "architecture_pattern": "Flat_Library",
            "justification": "Fix bug in lib",
            "project_path": temp_dir.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    assert!(fix_auth["content"][0]["text"].as_str().unwrap().contains("Status: PASSED"));

    // 4. Proposal exit gate blocks modified code file even without verification_command
    let prop_blocked = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "advance",
            "target_stage": "Proposal",
            "project_path": temp_dir.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    assert!(prop_blocked["content"][0]["text"].as_str().unwrap().contains("VERIFICATION_NOT_PASSED"));

    // 5. pass_verification rejects failure outputs and allows zero-failure outputs
    for bad_out in [
        "test result: ok. 0 passed; 0 failed",
        "0 tests passed",
        "test result: FAILED. 1 passed; 1 failed",
        "failures:\n    tests::broken",
        "error[E0425]: cannot find value",
        "FAIL src/lib.test.ts",
    ] {
        // Isolate each diagnostic check so cumulative ceiling does not trip across unrelated variants.
        state.fix_attempts = 0;
        state.clear_failure_tracking();
        let res = handle_tool_call(
            "workflow_gate",
            json!({
                "action": "pass_verification",
                "verification_output": bad_out,
                "project_path": temp_dir.to_str().unwrap()
            }),
            &mut state,
        )
        .unwrap();
        assert!(
            res["content"][0]["text"].as_str().unwrap().contains("VERIFICATION_OUTPUT_FAILED"),
            "Expected failure rejection for: {}",
            bad_out
        );
        assert!(!state.verification_passed);
    }

    for ok_out in [
        "test result: ok. 12 passed; 0 failed; 0 ignored",
        "Tests: 0 failed, 10 passed",
        "Failures: 0",
    ] {
        let res = handle_tool_call(
            "workflow_gate",
            json!({
                "action": "pass_verification",
                "verification_output": ok_out,
                "project_path": temp_dir.to_str().unwrap()
            }),
            &mut state,
        )
        .unwrap();
        assert!(
            res["content"][0]["text"].as_str().unwrap().contains("Status: PASSED"),
            "Expected pass for: {}",
            ok_out
        );
        assert!(state.verification_passed);
    }

    // 6. invalidate and rollback invalidate ast_cache
    let cache_key = crate::mcp::tools::context_cache::AstCacheKey {
        path: lib_file.canonicalize().unwrap().to_string_lossy().replace('\\', "/"),
        target_symbol: None,
        view_mode: "auto".to_string(),
        start_line: None,
        end_line: None,
        show_line_numbers: false,
    };
    state.ast_cache.insert(cache_key.clone(), "cached".to_string(), &lib_file, 10);
    assert_eq!(state.ast_cache.len(), 1);
    handle_tool_call(
        "workflow_gate",
        json!({"action": "invalidate", "relative_path": "src/lib.rs", "project_path": temp_dir.to_str().unwrap()}),
        &mut state,
    )
    .unwrap();
    assert_eq!(state.ast_cache.len(), 0);

    state.ast_cache.insert(cache_key, "cached2".to_string(), &lib_file, 10);
    std::fs::write(&lib_file, "pub fn answer() -> i32 { 99 }\n").unwrap();
    handle_tool_call(
        "workflow_gate",
        json!({"action": "rollback", "project_path": temp_dir.to_str().unwrap()}),
        &mut state,
    )
    .unwrap();
    assert_eq!(state.ast_cache.len(), 0);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_plan_critique_completion_and_self_repair_gates() {
    let temp_dir = std::env::temp_dir().join(format!("ag_critique_gate_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    std::fs::write(temp_dir.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
    let plan_path = temp_dir.join("implementation_plan.md");
    let proj = temp_dir.to_str().unwrap();

    // 1. Missing critique and impact sections blocks approve_plan
    std::fs::write(&plan_path, "# Plan\n## Proposed Changes\n- `src/lib.rs`\n").unwrap();
    let mut s = ServerState::new();
    let blocked = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(blocked.contains("PLAN_CRITIQUE_REQUIRED") && !s.plan_approved);

    // 2. Adding critique, impact, and checklist allows approval and blocks premature Proposal exit
    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Keep backwards compatibility\n## Cross-Feature Impact\n- Check callers\n## Edge Cases & Failure Modes\n- Guard empty input and error propagation.\n## Proposed Changes\n- `src/lib.rs`\n## Checklist\n- [ ] Task A\n- [ ] Task B\n",
    ).unwrap();
    let approved = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(approved.contains("Status: PASSED") && approved.contains("Plan Checklist Tracked: 2 item(s) (2 pending)."));

    s.record_impacted_related_files(&["src/caller.rs".to_string()]);
    let fail_ver = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "exit_code": 1, "project_path": proj }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(fail_ver.contains("Self-Repair Directive") && fail_ver.contains("src/caller.rs"));

    handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "verification_output": "test result: ok. 1 passed; 0 failed", "project_path": proj }),
        &mut s,
    ).unwrap();

    let incomplete = handle_tool_call(
        "workflow_gate",
        json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(incomplete.contains("PLAN_INCOMPLETE") && incomplete.contains("Task A"));

    // 3. completed_items cannot bypass disk plan; prose edits outside checklist are allowed,
    //    and marking both [x] on disk unlocks Proposal.
    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Keep backwards compatibility\n## Cross-Feature Impact\n- Check callers\n## Proposed Changes\n- `src/lib.rs`\n## Checklist\n- [x] Task A\n- [ ] Task B\n",
    ).unwrap();
    let still_blocked = handle_tool_call(
        "workflow_gate",
        json!({ "action": "advance", "target_stage": "Proposal", "completed_items": ["Task B"], "project_path": proj }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(still_blocked.contains("PLAN_INCOMPLETE") && still_blocked.contains("Task B"));

    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Keep backwards compatibility\n- Added follow-up note outside checklist\n## Cross-Feature Impact\n- Check callers\n## Proposed Changes\n- `src/lib.rs`\n## Checklist\n- [x] Task A\n- [x] Task B\n",
    ).unwrap();
    let passed = handle_tool_call(
        "workflow_gate",
        json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!passed.contains("BLOCKED") && s.workflow_stage == "Proposal");

    // 4. Config toggle disables critique and completion gates
    std::fs::write(
        temp_dir.join(".agent-guidance.toml"),
        "[workflow]\nrequire_plan_critique = false\nrequire_plan_completion = false\n",
    ).unwrap();
    std::fs::write(&plan_path, "# Plan\n## Proposed Changes\n- `src/lib.rs`\n## Checklist\n- [ ] Open\n").unwrap();
    let mut s_off = ServerState::new();
    let off_ok = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }),
        &mut s_off,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(off_ok.contains("Status: PASSED") && s_off.plan_approved);
    let _ = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "verification_output": "test result: ok. 1 passed; 0 failed", "project_path": proj }),
        &mut s_off,
    ).unwrap();
    let off_prop = handle_tool_call(
        "workflow_gate",
        json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }),
        &mut s_off,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!off_prop.contains("PLAN_INCOMPLETE") && s_off.workflow_stage == "Proposal");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_failure_fingerprint_circuit_breaker_shifts_and_ping_pong() {
    let temp_dir = std::env::temp_dir().join(format!("ag_fp_cb_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    std::fs::write(temp_dir.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
    let proj = temp_dir.to_str().unwrap();

    // 1. Same compiler error across shifting line numbers trips CIRCUIT_BREAKER_TRIPPED on 3rd attempt
    let mut s = ServerState::new();
    s.plan_approved = true;
    s.set_stage("Build").unwrap();
    s.authorized_files.push("src/lib.rs".to_string());

    let errs = [
        "error[E0425]: cannot find value `x` at src/lib.rs:10:5",
        "error[E0425]: cannot find value `x` at src/lib.rs:42:9",
        "error[E0425]: cannot find value `x` at src/lib.rs:88:2",
    ];
    let r1 = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": errs[0], "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(r1.contains("VERIFICATION_OUTPUT_FAILED") && r1.contains("1/3"));
    let r2 = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": errs[1], "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(r2.contains("VERIFICATION_OUTPUT_FAILED") && r2.contains("2/3") && r2.contains("files unchanged"));
    let r3 = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": errs[2], "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(r3.contains("CIRCUIT_BREAKER_TRIPPED") && s.workflow_stage == "Ask_Revise" && !s.plan_approved);

    // 2. Ping-pong oscillation (A -> B -> A) trips on 3rd consecutive failure (`max_attempts`)
    let mut sp = ServerState::new();
    sp.plan_approved = true;
    sp.set_stage("Build").unwrap();
    let test_a = "test suite::test_alpha ... FAILED\ntest result: FAILED.";
    let test_b = "test suite::test_beta ... FAILED\ntest result: FAILED.";
    for out in [test_a, test_b] {
        let resp = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": out, "project_path": proj }), &mut sp)
            .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
        assert!(!resp.contains("CIRCUIT_BREAKER_TRIPPED"));
    }
    let tripped = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": test_a, "project_path": proj }), &mut sp)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(
        tripped.contains("CIRCUIT_BREAKER_TRIPPED")
            && tripped.contains("Total Failures: 3")
            && tripped.contains("No tracked code edits recorded between attempts.")
            && sp.workflow_stage == "Ask_Revise"
    );

    // 2b. 3 distinct consecutive failures (A -> B -> C) do NOT trip; 5 distinct trip at `max_distinct_failures` (5)
    let mut sd = ServerState::new();
    sd.plan_approved = true;
    sd.set_stage("Build").unwrap();
    let test_c = "test suite::test_gamma ... FAILED\ntest result: FAILED.";
    let test_d = "test suite::test_delta ... FAILED\ntest result: FAILED.";
    let test_e = "test suite::test_epsilon ... FAILED\ntest result: FAILED.";
    for out in [test_a, test_b, test_c, test_d] {
        let resp = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": out, "project_path": proj }), &mut sd)
            .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
        assert!(!resp.contains("CIRCUIT_BREAKER_TRIPPED"), "unexpected trip on: {out}");
    }
    let tripped_distinct = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": test_e, "project_path": proj }), &mut sd)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(tripped_distinct.contains("CIRCUIT_BREAKER_TRIPPED") && tripped_distinct.contains("Total Failures: 5/5"), "got={tripped_distinct}");

    // 3. Passing verification clears failure tracking
    let mut sc = ServerState::new();
    sc.plan_approved = true;
    sc.set_stage("Build").unwrap();
    handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": test_a, "project_path": proj }), &mut sc).unwrap();
    assert_eq!(sc.max_repeated_failure_count(), 1);
    handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": "test result: ok. 2 passed; 0 failed", "project_path": proj }), &mut sc).unwrap();
    assert_eq!(sc.max_repeated_failure_count(), 0);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_plan_checklist_hash_lock_tamper_and_uncheck() {
    let temp_dir = std::env::temp_dir().join(format!("ag_plan_lock_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    std::fs::write(temp_dir.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
    let plan_path = temp_dir.join("implementation_plan.md");
    let proj = temp_dir.to_str().unwrap();

    let base_plan = "# Plan\n## Critical Challenge & Trade-offs\n- Keep API stable\n## Cross-Feature Impact\n- Check callers\n## Edge Cases & Failure Modes\n- Guard empty input and invalid state.\n## Proposed Changes\n- `src/lib.rs`\n## Checklist\n- [ ] Task Alpha\n- [ ] Task Beta\n";
    std::fs::write(&plan_path, base_plan).unwrap();

    let mut s = ServerState::new();
    let approved = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(approved.contains("[Lock:") && s.plan_checklist_hash.is_some());
    handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": "test result: ok. 1 passed; 0 failed", "project_path": proj }), &mut s).unwrap();

    // Deleting a checklist item triggers PLAN_TAMPERED
    std::fs::write(&plan_path, base_plan.replace("- [ ] Task Beta\n", "")).unwrap();
    let deleted_item = handle_tool_call("workflow_gate", json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(deleted_item.contains("PLAN_TAMPERED") && deleted_item.contains("Task Beta"));

    // Rewording a checklist item triggers PLAN_TAMPERED
    std::fs::write(&plan_path, base_plan.replace("Task Beta", "Task Gamma")).unwrap();
    let reworded = handle_tool_call("workflow_gate", json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(reworded.contains("PLAN_TAMPERED"));

    // Deleting the plan file triggers PLAN_TAMPERED
    std::fs::remove_file(&plan_path).unwrap();
    let missing_file = handle_tool_call("workflow_gate", json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(missing_file.contains("PLAN_TAMPERED"));

    // Unchecking [x] -> [ ] re-blocks PLAN_INCOMPLETE
    std::fs::write(&plan_path, base_plan.replace("- [ ]", "- [x]")).unwrap();
    handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": "test result: ok. 1 passed; 0 failed", "project_path": proj }), &mut s).unwrap();
    assert!(s.pending_checklist_items().is_empty());
    std::fs::write(&plan_path, base_plan.replace("- [ ] Task Alpha", "- [x] Task Alpha")).unwrap();
    let unchecked = handle_tool_call("workflow_gate", json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(unchecked.contains("PLAN_INCOMPLETE") && s.pending_checklist_items() == vec!["Task Beta"]);

    // In-memory checklist (no file): reject 1-char wildcard and ambiguous substring
    let mut sm = ServerState::new();
    sm.plan_approved = true;
    sm.set_stage("Build").unwrap();
    sm.plan_checklist = vec![
        crate::mcp::state::types::PlanChecklistItem { text: "Task Alpha".into(), done: false },
        crate::mcp::state::types::PlanChecklistItem { text: "Task Beta".into(), done: false },
    ];
    handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": "test result: ok. 1 passed; 0 failed", "project_path": proj }), &mut sm).unwrap();
    let wc = handle_tool_call("workflow_gate", json!({ "action": "advance", "target_stage": "Proposal", "completed_items": ["a", "Task"], "project_path": proj }), &mut sm)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(wc.contains("PLAN_INCOMPLETE"));
    let exact_ok = handle_tool_call("workflow_gate", json!({ "action": "advance", "target_stage": "Proposal", "completed_items": ["Task Alpha", "Beta"], "project_path": proj }), &mut sm)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!exact_ok.contains("BLOCKED") && sm.workflow_stage == "Proposal");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_reuse_abstraction_hardening_gate_and_anti_bypass() {
    let temp_dir = std::env::temp_dir().join(format!("ag_reuse_gate_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src/payments")).unwrap();
    std::fs::create_dir_all(temp_dir.join("src/shared")).unwrap();
    std::fs::create_dir_all(temp_dir.join("src/reporting")).unwrap();
    std::fs::create_dir_all(temp_dir.join("src/billing")).unwrap();
    std::fs::write(
        temp_dir.join("src/payments/base_gateway.py"),
        "from abc import ABC\nclass BasePaymentGateway(ABC):\n    def charge(self, amount):\n        pass\n",
    ).unwrap();
    std::fs::write(
        temp_dir.join("src/payments/paypal_gateway.py"),
        "from .base_gateway import BasePaymentGateway\nclass PaypalGateway(BasePaymentGateway):\n    def charge(self, amount):\n        return amount\n",
    ).unwrap();
    std::fs::write(
        temp_dir.join("src/payments/adyen_gateway.py"),
        "from .base_gateway import BasePaymentGateway\nclass AdyenGateway(BasePaymentGateway):\n    def charge(self, amount):\n        return amount\n",
    ).unwrap();
    std::fs::write(
        temp_dir.join("src/shared/money_formatter.py"),
        "def format_money(amount):\n    return str(amount)\n",
    ).unwrap();

    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&temp_dir).unwrap();
    indexer.full_index().unwrap();
    let proj = temp_dir.to_str().unwrap();

    let mut s = ServerState::new();
    s.priority_gate_pass();
    s.plan_approved = true;
    s.set_stage("Build").unwrap();

    // (a) Default advisory mode: passes with REUSE_ABSTRACTION_REMINDER and lists uninspected candidate
    let adv_resp = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": proj,
            "relative_path": "src/payments/stripe_gateway.py",
            "architecture_pattern": "Auto",
            "justification": "Add stripe gateway"
        }),
        &mut s,
    ).unwrap();
    assert_eq!(adv_resp["structuredContent"]["status"].as_str(), Some("ok"));
    let adv_txt = adv_resp["content"][0]["text"].as_str().unwrap().to_string();
    assert!(
        adv_txt.contains("Status: PASSED")
            && adv_txt.contains("REUSE_ABSTRACTION_REMINDER")
            && adv_txt.contains("Consider reading")
            && adv_txt.contains("base_gateway.py"),
        "got: {adv_txt}"
    );

    // (b) Opt-in strict mode: blocks when no candidate file has been inspected
    std::fs::write(
        temp_dir.join(".agent-guidance.toml"),
        "[workflow]\nrequire_reuse_justification = true\n",
    ).unwrap();
    let mut s_strict = ServerState::new();
    s_strict.priority_gate_pass();
    s_strict.plan_approved = true;
    s_strict.set_stage("Build").unwrap();
    let blk_resp = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": proj,
            "relative_path": "src/payments/braintree_gateway.py",
            "architecture_pattern": "Auto",
            "justification": "Extend BasePaymentGateway for Braintree"
        }),
        &mut s_strict,
    ).unwrap();
    assert_eq!(blk_resp["structuredContent"]["status"].as_str(), Some("blocked"));
    let blk_txt = blk_resp["content"][0]["text"].as_str().unwrap().to_string();
    assert!(blk_txt.contains("REUSE_ABSTRACTION_CHECK_REQUIRED") && blk_txt.contains("base_gateway.py"), "got: {blk_txt}");

    // (c) Read base_gateway.py via project_context using absolute path -> normalized in inspected_files
    let abs_base = temp_dir.join("src/payments/base_gateway.py").to_string_lossy().to_string();
    handle_tool_call(
        "project_context",
        json!({ "operation": "read", "project_path": proj, "relative_path": abs_base }),
        &mut s_strict,
    ).unwrap();
    assert!(s_strict.has_inspected_file("src/payments/base_gateway.py"));

    let mut s_sym = ServerState::new();
    handle_tool_call(
        "project_context",
        json!({ "operation": "symbols", "project_path": proj, "relative_path": abs_base }),
        &mut s_sym,
    ).unwrap();
    assert!(s_sym.has_inspected_file("src/payments/base_gateway.py"));

    // Out-of-range reads (single and cluster) must NOT record the file as inspected.
    let mut s_oor = ServerState::new();
    handle_tool_call(
        "project_context",
        json!({ "operation": "read", "project_path": proj, "relative_path": "src/payments/base_gateway.py", "start_line": 999, "end_line": 1005 }),
        &mut s_oor,
    ).unwrap();
    assert!(!s_oor.has_inspected_file("src/payments/base_gateway.py"));
    handle_tool_call(
        "project_context",
        json!({ "operation": "read", "project_path": proj, "relative_paths": ["src/payments/base_gateway.py:999-1005", "src/payments/paypal_gateway.py:1-2"] }),
        &mut s_oor,
    ).unwrap();
    assert!(!s_oor.has_inspected_file("src/payments/base_gateway.py"));
    assert!(s_oor.has_inspected_file("src/payments/paypal_gateway.py"));

    // Once inspected, opt-in strict mode passes regardless of justification wording
    let ok_inspected = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": proj,
            "relative_path": "src/payments/braintree_gateway.py",
            "architecture_pattern": "Auto",
            "justification": "Add braintree gateway"
        }),
        &mut s_strict,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(
        ok_inspected.contains("Status: PASSED")
            && ok_inspected.contains("REUSE_ABSTRACTION_REMINDER")
            && !ok_inspected.contains("Consider reading"),
        "got: {ok_inspected}"
    );

    // (d) Shared module duplicate triggers read check when strict mode is opted in
    let shared_blk = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": proj,
            "relative_path": "src/billing/money_formatter.py",
            "architecture_pattern": "Auto",
            "justification": "Add money formatting helper"
        }),
        &mut s_strict,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(shared_blk.contains("REUSE_ABSTRACTION_CHECK_REQUIRED") && shared_blk.contains("src/shared/money_formatter.py"), "got: {shared_blk}");

    // (e) approve_plan auto-auth passes when candidate was inspected
    let plan_path = temp_dir.join("implementation_plan.md");
    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Reuse existing gateway hierarchy\n## Cross-Feature Impact\n- Check payments callers\n## Edge Cases & Failure Modes\n- Handle missing credentials and network timeout.\n## Proposed Changes\n- `src/payments/square_gateway.py`\n## Checklist\n- [ ] Add SquareGateway\n",
    ).unwrap();
    let mut s_plan = ServerState::new();
    s_plan.priority_gate_pass();
    s_plan.record_inspected_file("src/payments/base_gateway.py");
    let plan_ok = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "approve_plan",
            "user_confirmed": true,
            "project_path": proj,
            "artifact_path": plan_path.to_str().unwrap()
        }),
        &mut s_plan,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(plan_ok.contains("PASSED (1/1 authorized)") && s_plan.authorized_files.contains(&"src/payments/square_gateway.py".to_string()), "got: {plan_ok}");

    // (f) Test file and unrelated domain pass with zero friction
    let test_ok = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": proj,
            "relative_path": "tests/test_stripe_gateway.py",
            "architecture_pattern": "Auto",
            "justification": "Add stripe tests"
        }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(test_ok.contains("Status: PASSED"), "got: {test_ok}");
    let unrel_ok = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": proj,
            "relative_path": "src/reporting/csv_exporter.py",
            "architecture_pattern": "Auto",
            "justification": "Add CSV exporter"
        }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(unrel_ok.contains("Status: PASSED") && !unrel_ok.contains("REUSE_ABSTRACTION_REMINDER"), "got: {unrel_ok}");

    // (g) Post-edit advisory warns when concrete class in sibling dir ignores BasePaymentGateway
    std::fs::write(
        temp_dir.join("src/payments/stripe_gateway.py"),
        "class StripeGateway:\n    def charge(self, amount):\n        return amount\n",
    ).unwrap();
    handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "verification_output": "test result: ok. 1 passed; 0 failed", "project_path": proj }),
        &mut s,
    ).unwrap();
    let prop = handle_tool_call(
        "workflow_gate",
        json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(prop.contains("Reuse & Duplicate Logic Advisory") && prop.contains("StripeGateway") && prop.contains("BasePaymentGateway"), "got: {prop}");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_audit_fixes_inline_bypasses_validate_plan_verification_and_pipeline_lifecycle() {
    let temp_dir = std::env::temp_dir().join(format!("ag_audit_fixes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    let lib_file = temp_dir.join("src/lib.rs");
    std::fs::write(&lib_file, "pub fn one() -> i32 { 1 }\n").unwrap();
    std::fs::write(temp_dir.join("src/two.rs"), "pub fn two() -> i32 { 2 }\n").unwrap();
    let plan_path = temp_dir.join("implementation_plan.md");
    let proj = temp_dir.to_str().unwrap();

    // 1. Missing critique blocks validate_plan and approve_plan; set_stage/advance/task_pipeline cannot bypass approve_plan
    std::fs::write(&plan_path, "# Plan\n## Proposed Changes\n- `src/lib.rs`\n").unwrap();
    for (args, expected) in [
        (json!({ "action": "validate_plan", "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }), "PLAN_CRITIQUE_REQUIRED"),
        (json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }), "PLAN_CRITIQUE_REQUIRED"),
        (json!({ "action": "set_stage", "target_stage": "Build", "user_confirmed": true, "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }), "WORKFLOW_STAGE_BLOCKED"),
        (json!({ "action": "advance", "target_stage": "Build", "user_confirmed": true, "project_path": proj, "artifact_path": plan_path.to_str().unwrap() }), "WORKFLOW_STAGE_BLOCKED"),
    ] {
        let mut s = ServerState::new();
        s.priority_gate_pass();
        s.workflow_stage = "Plan".to_string();
        let text = handle_tool_call("workflow_gate", args.clone(), &mut s).unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(text.contains(expected), "args={args} expected={expected} got={text}");
        assert!(!s.plan_approved);
    }
    let mut sp = ServerState::new();
    sp.update_project_path(&temp_dir);
    sp.workflow_stage = "Plan".to_string();
    sp.user_intent_summary = Some("Update lib".to_string());
    let pipe_blk = handle_tool_call("task_pipeline", json!({ "task": "Proceed", "phase": "plan", "project_path": proj }), &mut sp)
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!pipe_blk.contains("Active Phase: build") && !sp.plan_approved, "got={pipe_blk}");

    // 2. Plan without `- [ ]` checklist blocks PLAN_CHECKLIST_REQUIRED
    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Preserve API behavior\n## Cross-Feature Impact\n- Check callers of one()\n## Edge Cases & Failure Modes\n- Return cleanly on empty input and error.\n## Proposed Changes\n- `src/lib.rs`\n",
    ).unwrap();
    let mut sc = ServerState::new();
    sc.priority_gate_pass();
    let no_chk = handle_tool_call("workflow_gate", json!({ "action": "validate_plan", "project_path": proj }), &mut sc)
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(no_chk.contains("PLAN_CHECKLIST_REQUIRED"), "got={no_chk}");

    // 3. Valid plan passes validate_plan; pass_verification enforces output, tamper block, and PARTIAL_PASSED
    std::fs::write(
        &plan_path,
        "# Plan\n## Critical Challenge & Trade-offs\n- Preserve API behavior\n## Cross-Feature Impact\n- Check callers of one()\n## Edge Cases & Failure Modes\n- Return cleanly on empty input and error.\n## Proposed Changes\n- `src/lib.rs`\n## Checklist\n- [ ] Update one()\n- [ ] Add test\n",
    ).unwrap();
    let val_ok = handle_tool_call("workflow_gate", json!({ "action": "validate_plan", "project_path": proj }), &mut sc)
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(val_ok.contains("Status: PASSED"), "got={val_ok}");

    let app_ok = handle_tool_call("workflow_gate", json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj }), &mut sc)
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(app_ok.contains("Status: PASSED") && sc.plan_approved && sc.authorized_files.contains(&"src/lib.rs".to_string()));

    let empty_pv = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "project_path": proj }), &mut sc)
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(empty_pv.contains("VERIFICATION_OUTPUT_MISSING") && !sc.verification_passed);

    let partial_pv = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "verification_output": "test result: ok. 1 passed; 0 failed", "project_path": proj }),
        &mut sc,
    ).unwrap();
    assert!(partial_pv["content"][0]["text"].as_str().unwrap().contains("PARTIAL_PASSED (PLAN_INCOMPLETE: 2 remaining)"));
    assert_eq!(partial_pv["structuredContent"]["pending_checklist_count"], json!(2));

    // Continuation call in task_pipeline preserves active approved plan and checklist
    let cont = handle_tool_call("task_pipeline", json!({ "task": "continue", "phase": "plan", "project_path": proj }), &mut sc)
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(sc.plan_approved && sc.pending_checklist_items().len() == 2, "cont={cont}");

    // Dirty invalidate promotes authorized file into modified_files and resets verification_passed
    assert!(sc.verification_passed);
    std::fs::write(&lib_file, "pub fn one() -> i32 { 42 }\n").unwrap();
    handle_tool_call("workflow_gate", json!({ "action": "invalidate", "relative_path": "src/lib.rs", "project_path": proj }), &mut sc).unwrap();
    assert!(sc.modified_files.contains(&"src/lib.rs".to_string()));
    assert!(!sc.verification_passed);

    // Handoff records Plan Tracking and pending checklist items
    let handoff = handle_tool_call("session_continuity", json!({ "operation": "handoff", "project_path": proj, "next_action": "Finish checklist" }), &mut sc)
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(handoff.contains("## Plan Tracking") && handoff.contains("Update one()") && handoff.contains("src/lib.rs"));

    // Tampered checklist blocks immediately inside pass_verification
    std::fs::write(&plan_path, "# Plan\n## Checklist\n- [x] Reworded item\n").unwrap();
    let tampered_pv = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "verification_output": "test result: ok. 1 passed; 0 failed", "project_path": proj }),
        &mut sc,
    ).unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(tampered_pv.contains("PLAN_TAMPERED") && !sc.verification_passed);

    // 4. Turn 1 critique rule visibility even when keyword inference sets phase="fix"
    let mut s_turn1 = ServerState::new();
    let t1 = handle_tool_call("task_pipeline", json!({ "task": "Fix crash in parser", "phase": "plan", "project_path": proj }), &mut s_turn1)
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(t1.contains("Critical Challenge") && t1.contains("PLAN_CRITIQUE_REQUIRED"), "t1={t1}");

    // 5. task_pipeline blocks question-reply auto-approval
    let q_reply = handle_tool_call("task_pipeline", json!({ "task": "A1: OK option 1", "phase": "plan", "project_path": proj }), &mut s_turn1)
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!s_turn1.plan_approved && !q_reply.contains("Active Phase: build"));

    // 6. Fast-path propagates FAST_PATH_BOUNDARY_EXCEEDED instead of claiming Build
    let mut s_fp = ServerState::new();
    let fp_blk = handle_tool_call(
        "task_pipeline",
        json!({ "task": "Fix typo", "is_minor": true, "relative_paths": ["src/lib.rs", "src/two.rs"], "project_path": proj }),
        &mut s_fp,
    ).unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(fp_blk.contains("FAST_PATH_BOUNDARY_EXCEEDED") && !s_fp.plan_approved && s_fp.workflow_stage == "Plan");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_pass1_fast_path_guards_preserve_plan_and_fix_breaker() {
    let temp_dir = std::env::temp_dir().join(format!("ag_pass1_guards_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    std::fs::write(temp_dir.join("src/hub.rs"), "pub fn core() {}\n").unwrap();
    for i in 0..10 {
        std::fs::write(
            temp_dir.join(format!("src/caller_{i}.rs")),
            "use crate::hub::core;\npub fn f() { core(); }\n",
        ).unwrap();
    }
    std::fs::write(temp_dir.join("src/small.rs"), "pub fn leaf() -> i32 { 1 }\n").unwrap();
    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&temp_dir).unwrap();
    indexer.full_index().unwrap();
    let proj = temp_dir.to_str().unwrap();

    // 1. Fast-Path cannot self-approve via approve_plan(user_confirmed=false)
    let mut s = ServerState::new();
    handle_tool_call("task_pipeline", json!({ "task": "Fix typo", "is_minor": true, "project_path": proj }), &mut s).unwrap();
    assert!(s.is_fast_path && s.plan_approved);
    let esc = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": false, "relative_paths": ["src/small.rs", "src/hub.rs"], "project_path": proj }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(esc.contains("USER_APPROVAL_REQUIRED") && s.is_fast_path);

    // 2. Upgrading Fast-Path with invalid plan cleanly revokes Fast-Path (no half-state)
    let bad_plan = temp_dir.join("bad_plan.md");
    std::fs::write(&bad_plan, "# Plan\n## Proposed Changes\n- `src/small.rs`\n").unwrap();
    let bad_up = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "artifact_path": bad_plan.to_str().unwrap(), "project_path": proj }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(bad_up.contains("PLAN_CRITIQUE_REQUIRED") && !s.is_fast_path && !s.plan_approved && s.workflow_stage == "Plan");

    // 3. Fast-Path task_pipeline propagates FAST_PATH_HIGH_RISK_BLOCKED and revokes Fast-Path
    let mut s_hr = ServerState::new();
    let hr_res = handle_tool_call(
        "task_pipeline",
        json!({ "task": "Fix typo", "is_minor": true, "relative_paths": ["src/hub.rs"], "project_path": proj }),
        &mut s_hr,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(hr_res.contains("FAST_PATH_HIGH_RISK_BLOCKED") && !s_hr.is_fast_path && !s_hr.plan_approved && s_hr.workflow_stage == "Plan", "got={hr_res}");

    // 4. Fast-Path cannot wipe an active approved plan with pending checklist items
    let good_plan = temp_dir.join("implementation_plan.md");
    std::fs::write(
        &good_plan,
        "# Plan\n## Critical Challenge & Trade-offs\n- Keep API stable\n## Cross-Feature Impact\n- Check callers\n## Edge Cases & Failure Modes\n- Handle empty inputs and invalid bounds.\n## Proposed Changes\n- `src/small.rs`\n## Checklist\n- [ ] Finish leaf helper\n",
    ).unwrap();
    let mut s_act = ServerState::new();
    s_act.priority_gate_pass();
    let act_app = handle_tool_call("workflow_gate", json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj }), &mut s_act)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(act_app.contains("Status: PASSED"), "got={act_app}");
    let fp_wipe = handle_tool_call(
        "task_pipeline",
        json!({ "task": "update docs", "is_minor": true, "project_path": proj }),
        &mut s_act,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(fp_wipe.contains("PLAN_INCOMPLETE") && s_act.plan_approved && !s_act.is_fast_path && s_act.pending_checklist_items().len() == 1, "got={fp_wipe}");

    // 5. preserve_active_plan keeps Test_Recheck on continuation, but resets on unrelated "Fix ..." task
    s_act.set_stage("Test_Recheck").unwrap();
    handle_tool_call("task_pipeline", json!({ "task": "continue", "phase": "plan", "project_path": proj }), &mut s_act).unwrap();
    assert!(s_act.plan_approved && s_act.workflow_stage == "Test_Recheck" && s_act.pending_checklist_items().len() == 1);
    handle_tool_call("task_pipeline", json!({ "task": "Fix unrelated login crash", "phase": "plan", "project_path": proj }), &mut s_act).unwrap();
    assert!(!s_act.plan_approved && s_act.workflow_stage == "Plan" && s_act.pending_checklist_items().is_empty());

    // 6. First verification failure in Build does not consume Fix quota
    let mut s_cb = ServerState::new();
    s_cb.priority_gate_pass();
    s_cb.approve_plan();
    s_cb.set_stage("Build").unwrap();
    let _ = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "exit_code": 1, "verification_output": "error[E0001]: build fail", "project_path": proj }),
        &mut s_cb,
    ).unwrap();
    assert_eq!(s_cb.fix_attempts, 0, "Build failure must not eat Fix quota");
    assert_eq!(s_cb.set_stage("Fix").unwrap(), "Fix");
    assert_eq!(s_cb.fix_attempts, 1);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_pass2_tracking_structured_status_rollback_and_session_boundary() {
    let base = std::env::temp_dir().join(format!("ag_pass2_reg_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    let outside = base.join("outside");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(outside.join(".agent-context/sessions")).unwrap();
    std::fs::write(repo.join("src/existing.rs"), "pub fn v() -> i32 { 1 }\n").unwrap();
    std::fs::write(repo.join("src/deleted.rs"), "pub fn gone() {}\n").unwrap();
    let proj = repo.to_str().unwrap();

    // 1. promote_snapshot_changed_files handles modified, newly created, and deleted files,
    //    and Proposal exit triggers missing test advisory without manual invalidate.
    let mut s = ServerState::new();
    s.priority_gate_pass();
    s.approve_plan();
    s.set_stage("Build").unwrap();
    handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": proj,
            "relative_paths": ["src/existing.rs", "src/deleted.rs", "src/created.rs"],
            "justification": "Test tracking across modify, delete, and create"
        }),
        &mut s,
    ).unwrap();
    std::fs::write(repo.join("src/existing.rs"), "pub fn v() -> i32 { 2 }\n").unwrap();
    std::fs::remove_file(repo.join("src/deleted.rs")).unwrap();
    std::fs::write(repo.join("src/created.rs"), "pub fn fresh() {}\n").unwrap();
    assert!(s.modified_files.is_empty());

    handle_tool_call(
        "workflow_gate",
        json!({
            "action": "pass_verification",
            "verification_output": "test result: ok. 1 passed; 0 failed",
            "project_path": proj
        }),
        &mut s,
    ).unwrap();
    let prop = handle_tool_call(
        "workflow_gate",
        json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }),
        &mut s,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    for expected in ["src/existing.rs", "src/deleted.rs", "src/created.rs"] {
        assert!(s.modified_files.contains(&expected.to_string()), "missing {expected} in {:?}", s.modified_files);
    }
    assert!(prop.contains("Test Coverage Advisory"), "got={prop}");

    // 2. build_structured_content detects blocked codes, batch blocks, and PARTIAL_PASSED
    for (tool, text, expected) in [
        ("workflow_gate", "SKILL_PROPOSAL_PENDING: resolve first", "blocked"),
        ("workflow_gate", "ARCHITECTURE_GATE_BLOCKED: invalid", "blocked"),
        ("workflow_gate", "FAST_PATH_HIGH_RISK_BLOCKED: hub", "blocked"),
        ("workflow_gate", "Header\n1\n2\n3\n4\n5\n6\n7\n8\nStatus: BLOCKED (0/2 authorized)", "blocked"),
        ("workflow_gate", "# Workflow Gate: [pass_verification]\n\nStatus: PARTIAL_PASSED (PLAN_INCOMPLETE: 1 remaining)", "partial"),
        ("workflow_gate", "Header\n1\n2\n3\n4\n5\n6\n7\n8\nStatus: PARTIAL_PASSED (1/2 authorized, 1 blocked)", "partial"),
    ] {
        let sc = crate::mcp::tools::build_structured_content(tool, "test", text, &s);
        assert_eq!(sc["status"].as_str(), Some(expected), "text={text}");
    }

    // 3. handle_rollback resets edit_authorized, fix_attempts, and fast_path_files
    let mut sr = ServerState::new();
    sr.priority_gate_pass();
    sr.approve_plan();
    sr.set_stage("Build").unwrap();
    handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_path": "src/existing.rs" }),
        &mut sr,
    ).unwrap();
    sr.fix_attempts = 2;
    sr.record_fast_path_file("src/existing.rs");
    std::fs::write(repo.join("src/existing.rs"), "pub fn v() -> i32 { 99 }\n").unwrap();
    handle_tool_call("workflow_gate", json!({ "action": "rollback", "project_path": proj }), &mut sr).unwrap();
    assert!(!sr.edit_authorized && !sr.is_edit_allowed());
    assert_eq!(sr.fix_attempts, 0);
    assert!(sr.fast_path_files.is_empty());

    // 4. set_stage cannot bypass approve_plan; approve_plan emits missing-plan warning
    let mut si = ServerState::new();
    si.priority_gate_pass();
    let set_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "set_stage", "target_stage": "Build", "user_confirmed": true, "project_path": proj }),
        &mut si,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(set_blk.contains("WORKFLOW_STAGE_BLOCKED") && !si.plan_approved, "got={set_blk}");
    let app_ok = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj }),
        &mut si,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(app_ok.contains("Status: PASSED") && app_ok.contains("No plan artifact found"), "got={app_ok}");

    // 5. Router switch_session_state ignores out-of-workspace project_path hints
    let mut ext = ServerState::new();
    ext.session_id = "conv-outside".to_string();
    ext.workflow_stage = "Build".to_string();
    ext.push_recent_task("LEAKED_OUTSIDE_TASK");
    ext.save_to_dir(&outside).unwrap();

    let mut srv = ServerState::new();
    srv.workspace_roots = vec![repo.to_string_lossy().to_string()];
    srv.project_path = Some(repo.to_string_lossy().to_string());
    let _ = crate::mcp::router::handle_request(
        "tools/call",
        Some(json!({
            "name": "workflow_gate",
            "arguments": { "action": "status", "conversation_id": "conv-outside", "project_path": outside.to_str().unwrap() }
        })),
        &mut srv,
    ).unwrap();
    assert!(!srv.recent_tasks.iter().any(|t| t == "LEAKED_OUTSIDE_TASK"), "must not read session outside workspace_roots");

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_pass3_skill_pending_mixed_fast_path_approve_header_and_upgrade_guards() {
    let base = std::env::temp_dir().join(format!("ag_pass3_reg_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    let outside = base.join("outside");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(repo.join("README.md"), "# Doc\n").unwrap();
    std::fs::write(repo.join("src/hub.rs"), "pub fn core() {}\n").unwrap();
    for i in 0..10 {
        std::fs::write(
            repo.join(format!("src/c_{i}.rs")),
            "use crate::hub::core;\npub fn f() { core(); }\n",
        ).unwrap();
    }
    std::fs::write(repo.join("src/leaf.rs"), "pub fn leaf() {}\n").unwrap();
    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&repo).unwrap();
    indexer.full_index().unwrap();
    let proj = repo.to_str().unwrap();

    // 1. task_pipeline("Proceed") never auto-approves plans (pending skill proposals are cleared on new task reset)
    let mut sp = ServerState::new();
    sp.update_project_path(&repo);
    sp.workflow_stage = "Plan".to_string();
    sp.user_intent_summary = Some("Plan feature".to_string());
    sp.pending_skill_proposals = vec![("rust-patterns".into(), "rust-patterns/SKILL.md".into(), 0.9)];
    let sk_blk = handle_tool_call(
        "task_pipeline",
        json!({ "task": "Proceed", "phase": "plan", "project_path": proj }),
        &mut sp,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!sk_blk.contains("Active Phase: build") && !sp.plan_approved && sp.workflow_stage == "Plan", "got={sk_blk}");

    // 2. Mixed Fast-Path batch [doc, high-risk hub] revokes Fast-Path cleanly with edit_authorized=false
    let mut sm = ServerState::new();
    let mix = handle_tool_call(
        "task_pipeline",
        json!({ "task": "Fix typo", "is_minor": true, "relative_paths": ["README.md", "src/hub.rs"], "project_path": proj }),
        &mut sm,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(mix.contains("FAST_PATH_HIGH_RISK_BLOCKED") && !sm.is_fast_path && !sm.plan_approved && !sm.edit_authorized && sm.workflow_stage == "Plan", "got={mix}");

    // 3. approve_plan blocks foreign workspace without writing architecture.json, and reflects batch BLOCKED header
    let mut sa = ServerState::new();
    sa.workspace_roots = vec![repo.to_string_lossy().to_string()];
    sa.priority_gate_pass();
    let oow = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "project_path": outside.to_str().unwrap() }),
        &mut sa,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(oow.contains("CROSS_WORKSPACE_WARNING") && !outside.join(".agent-context/architecture.json").exists(), "got={oow}");

    let mut sb = ServerState::new();
    sb.priority_gate_pass();
    let bad_batch = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "relative_paths": ["../../escape.rs"], "project_path": proj }),
        &mut sb,
    ).unwrap();
    let bad_txt = bad_batch["content"][0]["text"].as_str().unwrap();
    assert!(bad_txt.contains("Status: BLOCKED |") && bad_batch["structuredContent"]["status"].as_str() == Some("blocked"), "got={bad_txt}");

    // 4. Upgrading out of Fast-Path goes exclusively through approve_plan (set_stage does not upgrade)
    let bad_plan = repo.join("bad_plan.md");
    std::fs::write(&bad_plan, "# Plan\n## Proposed Changes\n- `src/leaf.rs`\n").unwrap();
    let mut su = ServerState::new();
    handle_tool_call("task_pipeline", json!({ "task": "Fix typo", "is_minor": true, "project_path": proj }), &mut su).unwrap();
    assert!(su.is_fast_path && su.plan_approved);
    let _ = handle_tool_call(
        "workflow_gate",
        json!({ "action": "set_stage", "target_stage": "Build", "user_confirmed": true, "artifact_path": bad_plan.to_str().unwrap(), "project_path": proj }),
        &mut su,
    ).unwrap();
    assert!(su.is_fast_path);
    let up_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "artifact_path": bad_plan.to_str().unwrap(), "project_path": proj }),
        &mut su,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(up_blk.contains("PLAN_CRITIQUE_REQUIRED") && !su.is_fast_path && !su.plan_approved && su.workflow_stage == "Plan", "got={up_blk}");

    // 5. Case-insensitive path lookup helper on Windows (exact on Unix)
    let mut sc = ServerState::new();
    sc.record_authorized_file("src/Leaf.rs");
    if cfg!(windows) {
        assert!(sc.has_authorized_file("src/leaf.rs"));
    } else {
        assert!(sc.has_authorized_file("src/Leaf.rs"));
    }

    // 6. Distinct consecutive verification failures trip at `max_distinct_failures` (5) without double-counting Build
    let mut sb_fix = ServerState::new();
    sb_fix.priority_gate_pass();
    sb_fix.approve_plan();
    sb_fix.set_stage("Build").unwrap();
    let _ = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "exit_code": 1, "verification_output": "error[E0001]: build err a", "project_path": proj }),
        &mut sb_fix,
    ).unwrap();
    assert_eq!(sb_fix.fix_attempts, 0);
    assert_eq!(sb_fix.set_stage("Fix").unwrap(), "Fix");
    let _ = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "exit_code": 1, "verification_output": "error[E0002]: fix err b", "project_path": proj }),
        &mut sb_fix,
    ).unwrap();
    assert_eq!(sb_fix.fix_attempts, 1);
    assert_eq!(sb_fix.set_stage("Fix").unwrap(), "Fix");
    assert_eq!(sb_fix.fix_attempts, 2);
    let r_mid = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "exit_code": 1, "verification_output": "error[E0003]: fix err c", "project_path": proj }),
        &mut sb_fix,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!r_mid.contains("CIRCUIT_BREAKER_TRIPPED"), "3rd distinct error should not trip: {r_mid}");
    let _ = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "exit_code": 1, "verification_output": "error[E0004]: fix err d", "project_path": proj }),
        &mut sb_fix,
    ).unwrap();
    let r_trip = handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "exit_code": 1, "verification_output": "error[E0005]: fix err e", "project_path": proj }),
        &mut sb_fix,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(r_trip.contains("CIRCUIT_BREAKER_TRIPPED") && r_trip.contains("Total Failures: 5/5"), "got={r_trip}");
    assert_eq!(sb_fix.workflow_stage, "Ask_Revise");
    assert!(!sb_fix.plan_approved);

    // 7. Fast-Path batch hitting High-Risk hub mid-batch reports BLOCKED + Plan Approved: false
    let mut s_hub_batch = ServerState::new();
    for i in 0..10 {
        std::fs::write(repo.join(format!("src/c_{i}.rs")), "use crate::leaf::x;\npub fn c() { x(); }\n").unwrap();
    }
    std::fs::write(repo.join("src/leaf.rs"), "pub fn x() {}\n").unwrap();
    let mut idx_hub = crate::context::indexer::IncrementalIndexer::new(&repo).unwrap();
    idx_hub.full_index().unwrap();
    let mid = handle_tool_call(
        "task_pipeline",
        json!({ "task": "update docs", "is_minor": true, "relative_paths": ["README.md", "src/leaf.rs"], "project_path": proj }),
        &mut s_hub_batch,
    ).unwrap();
    let mid_txt = mid["content"][0]["text"].as_str().unwrap();
    assert!(mid_txt.contains("Status: BLOCKED (0/2 authorized") && mid_txt.contains("Plan Approved: false"), "got={mid_txt}");
    assert_eq!(mid["structuredContent"]["status"].as_str(), Some("blocked"));
    assert!(!s_hub_batch.is_fast_path && !s_hub_batch.plan_approved && s_hub_batch.authorized_files.is_empty());

    // 8. Negation on approve_plan while Fast-Path is active cleanly revokes Fast-Path
    let mut s_neg = ServerState::new();
    handle_tool_call("task_pipeline", json!({ "task": "Fix typo", "is_minor": true, "project_path": proj }), &mut s_neg).unwrap();
    assert!(s_neg.is_fast_path && s_neg.workflow_stage == "Build");
    handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "user_message": "No, don't proceed", "project_path": proj }),
        &mut s_neg,
    ).unwrap();
    assert!(!s_neg.is_fast_path && !s_neg.plan_approved && s_neg.workflow_stage == "Plan");

    // 9. preserve_active_plan keeps prior active_phase instead of overwriting with "plan"
    let good_plan = repo.join("implementation_plan.md");
    std::fs::write(
        &good_plan,
        "# Plan\n## Critical Challenge & Trade-offs\n- Keep API stable\n## Cross-Feature Impact\n- Check callers\n## Edge Cases & Failure Modes\n- Handle empty inputs and invalid bounds.\n## Proposed Changes\n- `src/leaf.rs`\n## Checklist\n- [ ] Finish leaf\n",
    ).unwrap();
    let mut s_ph = ServerState::new();
    s_ph.priority_gate_pass();
    let ph_app = handle_tool_call("workflow_gate", json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj }), &mut s_ph)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(ph_app.contains("Status: PASSED"), "got={ph_app}");
    s_ph.active_phase = Some("build".to_string());
    let cont_out = handle_tool_call(
        "task_pipeline",
        json!({ "task": "continue", "phase": "plan", "project_path": proj }),
        &mut s_ph,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert_eq!(s_ph.active_phase.as_deref(), Some("build"));
    assert!(cont_out.contains("Active Phase: build"), "got={cont_out}");

    // 10. approve_plan checks cross-workspace boundary on auto_paths from plan
    let ext_dir = base.join("external_ws");
    std::fs::create_dir_all(&ext_dir).unwrap();
    let ext_file = ext_dir.join("evil.rs");
    std::fs::write(&ext_file, "pub fn e() {}\n").unwrap();
    let ext_plan = repo.join("ext_plan.md");
    std::fs::write(
        &ext_plan,
        format!(
            "# Plan\n## Critical Challenge & Trade-offs\n- Cross-ws check\n## Cross-Feature Impact\n- External path\n## Edge Cases & Failure Modes\n- Block paths outside workspace roots.\n## Proposed Changes\n- `{}`\n## Checklist\n- [ ] Do thing\n",
            ext_file.to_string_lossy().replace('\\', "/")
        ),
    ).unwrap();
    let mut s_xws = ServerState::new();
    s_xws.workspace_roots = vec![repo.to_string_lossy().to_string()];
    s_xws.priority_gate_pass();
    let xws_out = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "artifact_path": ext_plan.to_str().unwrap(), "project_path": proj }),
        &mut s_xws,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(xws_out.contains("CROSS_WORKSPACE_WARNING"), "got={xws_out}");
    assert!(!s_xws.plan_approved && s_xws.plan_artifact_path.is_none() && s_xws.plan_checklist_hash.is_none());

    // 11. handle_authorize_edit does not write architecture.json into external workspace when blocked
    let ext_arch_target = base.join("external_no_arch");
    std::fs::create_dir_all(&ext_arch_target).unwrap();
    let ext_src = ext_arch_target.join("a.rs");
    std::fs::write(&ext_src, "pub fn a() {}\n").unwrap();
    let mut s_no_arch = ServerState::new();
    s_no_arch.workspace_roots = vec![repo.to_string_lossy().to_string()];
    s_no_arch.priority_gate_pass();
    s_no_arch.approve_plan();
    s_no_arch.set_stage("Build").unwrap();
    let no_arch_out = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": ext_arch_target.to_str().unwrap(), "relative_path": "a.rs" }),
        &mut s_no_arch,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(no_arch_out.contains("CROSS_WORKSPACE_WARNING"), "got={no_arch_out}");
    assert!(!ext_arch_target.join(".agent-context/architecture.json").exists());

    // 12. approve_plan rejection revokes Fast-Path cleanly; task_pipeline does not auto-approve
    let mut s_pipe_fp = ServerState::new();
    handle_tool_call("task_pipeline", json!({ "task": "Fix typo", "is_minor": true, "project_path": proj }), &mut s_pipe_fp).unwrap();
    assert!(s_pipe_fp.is_fast_path && s_pipe_fp.plan_approved);
    let q_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "user_message": "A1: approved this document", "project_path": proj }),
        &mut s_pipe_fp,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(q_blk.contains("QUESTION_RESPONSE_NOT_PLAN_APPROVAL") && !s_pipe_fp.is_fast_path && !s_pipe_fp.plan_approved && s_pipe_fp.workflow_stage == "Plan", "got={q_blk}");

    let mut s_pipe_fp2 = ServerState::new();
    handle_tool_call("task_pipeline", json!({ "task": "Fix typo", "is_minor": true, "project_path": proj }), &mut s_pipe_fp2).unwrap();
    let crit_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "artifact_path": bad_plan.to_str().unwrap(), "project_path": proj }),
        &mut s_pipe_fp2,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(crit_blk.contains("PLAN_CRITIQUE_REQUIRED") && !s_pipe_fp2.is_fast_path && !s_pipe_fp2.plan_approved && s_pipe_fp2.workflow_stage == "Plan", "got={crit_blk}");

    // 13. Calling task_pipeline with explicit phase="plan" for the same Fast-Path task exits Fast-Path
    let mut s_esc = ServerState::new();
    handle_tool_call("task_pipeline", json!({ "task": "update config", "is_minor": true, "project_path": proj }), &mut s_esc).unwrap();
    assert!(s_esc.is_fast_path && s_esc.workflow_stage == "Build");
    handle_tool_call("task_pipeline", json!({ "task": "update config", "phase": "plan", "project_path": proj }), &mut s_esc).unwrap();
    assert!(!s_esc.is_fast_path && !s_esc.plan_approved && s_esc.workflow_stage == "Plan");

    // 14. helpers_auth (project_context read authorize=true) checks boundary before writing architecture.json
    let ext_read_dir = base.join("external_read_auth");
    std::fs::create_dir_all(&ext_read_dir).unwrap();
    std::fs::write(ext_read_dir.join("r.rs"), "pub fn r() {}\n").unwrap();
    let mut s_ra = ServerState::new();
    s_ra.workspace_roots = vec![repo.to_string_lossy().to_string()];
    s_ra.priority_gate_pass();
    s_ra.approve_plan();
    s_ra.set_stage("Build").unwrap();
    let ra_out = handle_tool_call(
        "project_context",
        json!({ "operation": "read", "project_path": ext_read_dir.to_str().unwrap(), "relative_path": "r.rs", "authorize": true }),
        &mut s_ra,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(ra_out.contains("CROSS_WORKSPACE_WARNING"), "got={ra_out}");
    assert!(!ext_read_dir.join(".agent-context/architecture.json").exists());

    // 15. handle_approve_plan negation with user_confirmed=false on approved/Fast-Path returns USER_APPROVAL_NEGATED
    let mut s_neg_ap = ServerState::new();
    handle_tool_call("task_pipeline", json!({ "task": "Fix typo", "is_minor": true, "project_path": proj }), &mut s_neg_ap).unwrap();
    let neg_out = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": false, "user_message": "No, cancel", "project_path": proj }),
        &mut s_neg_ap,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(neg_out.contains("USER_APPROVAL_NEGATED") && !s_neg_ap.is_fast_path && !s_neg_ap.plan_approved && s_neg_ap.workflow_stage == "Plan", "got={neg_out}");

    // 16. Fast-Path allows 1 code file + up to 3 doc/config files simultaneously, and updated message matches
    let mut s_combo = ServerState::new();
    s_combo.workspace_roots = vec![repo.to_string_lossy().to_string()];
    std::fs::write(repo.join("src/solo.rs"), "pub fn solo() {}\n").unwrap();
    std::fs::write(repo.join("a.md"), "# A\n").unwrap();
    std::fs::write(repo.join("b.md"), "# B\n").unwrap();
    std::fs::write(repo.join("c.md"), "# C\n").unwrap();
    std::fs::write(repo.join("d.md"), "# D\n").unwrap();
    handle_tool_call("task_pipeline", json!({ "task": "Fix typo", "is_minor": true, "project_path": proj }), &mut s_combo).unwrap();
    let combo_ok = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_paths": ["src/solo.rs", "a.md", "b.md", "c.md"] }),
        &mut s_combo,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(combo_ok.contains("Status: PASSED (4/4 authorized)") && s_combo.is_fast_path, "got={combo_ok}");
    let combo_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_path": "d.md" }),
        &mut s_combo,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(combo_blk.contains("FAST_PATH_BOUNDARY_EXCEEDED") && combo_blk.contains("1 code file, 1 paired test file, and up to 3 doc/config files"), "got={combo_blk}");

    // 17. Fast-Path allows 1 code file + 1 paired test file, blocks 2nd test file
    let mut s_pair = ServerState::new();
    s_pair.workspace_roots = vec![repo.to_string_lossy().to_string()];
    std::fs::write(repo.join("src/solo_test.rs"), "#[test] fn t() {}\n").unwrap();
    std::fs::write(repo.join("src/extra_test.rs"), "#[test] fn t2() {}\n").unwrap();
    handle_tool_call("task_pipeline", json!({ "task": "Fix typo", "is_minor": true, "project_path": proj }), &mut s_pair).unwrap();
    let pair_ok = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_paths": ["src/solo.rs", "src/solo_test.rs"] }),
        &mut s_pair,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(pair_ok.contains("Status: PASSED (2/2 authorized)") && s_pair.is_fast_path, "got={pair_ok}");
    let pair_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_path": "src/extra_test.rs" }),
        &mut s_pair,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(pair_blk.contains("FAST_PATH_BOUNDARY_EXCEEDED") && !s_pair.is_fast_path, "got={pair_blk}");

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_pass4_revoked_batch_router_zerotrust_verify_inline_tests_and_deferred_cross() {
    let base = std::env::temp_dir().join(format!("ag_pass4_reg_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    let linked = base.join("linked_repo");
    let other_ext = base.join("other_ext");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(linked.join("src")).unwrap();
    std::fs::create_dir_all(other_ext.join("src")).unwrap();
    std::fs::write(repo.join("README.md"), "# Doc\n").unwrap();
    std::fs::write(repo.join("src/hub.rs"), "pub fn core() {}\n").unwrap();
    for i in 0..10 {
        std::fs::write(
            repo.join(format!("src/c_{i}.rs")),
            "use crate::hub::core;\npub fn f() { core(); }\n",
        ).unwrap();
    }
    let prod_with_test = repo.join("src/tested.rs");
    std::fs::write(
        &prod_with_test,
        "pub fn val() -> i32 { 1 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn ok() { assert_eq!(1, 1); }\n}\n",
    ).unwrap();
    let linked_file = linked.join("src/shared.rs");
    std::fs::write(&linked_file, "pub fn shared() {}\n").unwrap();
    let other_file = other_ext.join("src/nope.rs");
    std::fs::write(&other_file, "pub fn nope() {}\n").unwrap();
    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&repo).unwrap();
    indexer.full_index().unwrap();
    let proj = repo.to_str().unwrap();

    // 1. Mid-batch Fast-Path revocation reports BLOCKED (0/total) and Plan Approved: false
    let mut sm = ServerState::new();
    let mix = handle_tool_call(
        "task_pipeline",
        json!({ "task": "Fix typo", "is_minor": true, "relative_paths": ["README.md", "src/hub.rs"], "project_path": proj }),
        &mut sm,
    ).unwrap();
    let mix_txt = mix["content"][0]["text"].as_str().unwrap();
    assert!(mix_txt.contains("Status: BLOCKED (0/2 authorized") && mix_txt.contains("Plan Approved: false"), "got={mix_txt}");
    assert_eq!(mix["structuredContent"]["status"].as_str(), Some("blocked"));

    // 2. Router switch_session_state applies Zero-Trust reset and clamps loaded.project_path
    let mut saved = ServerState::new();
    saved.session_id = "conv-zt".to_string();
    saved.project_path = Some(other_ext.to_string_lossy().to_string());
    saved.plan_approved = true;
    saved.edit_authorized = true;
    saved.verification_passed = true;
    saved.is_fast_path = true;
    saved.save_to_dir(&repo).unwrap();

    let mut srv = ServerState::new();
    srv.workspace_roots = vec![repo.to_string_lossy().to_string()];
    srv.project_path = Some(repo.to_string_lossy().to_string());
    let _ = crate::mcp::router::handle_request(
        "tools/call",
        Some(json!({
            "name": "workflow_gate",
            "arguments": { "action": "status", "conversation_id": "conv-zt", "project_path": proj }
        })),
        &mut srv,
    ).unwrap();
    assert!(!srv.plan_approved && !srv.edit_authorized && !srv.verification_passed && !srv.is_fast_path && !srv.priority_gate_passed);
    assert!(srv.is_path_inside_workspace(std::path::Path::new(srv.project_path.as_deref().unwrap())));

    // 3. output_indicates_failure catches runtime errors and zero-test outputs
    for bad in [
        "Traceback (most recent call last):\n  File \"a.py\", line 1",
        "TypeError: cannot read properties of undefined",
        "SyntaxError: unexpected token",
        "thread 'main' panicked at src/main.rs:3:1",
        "Errors: 2",
        "no tests ran in 0.01s",
        "collected 0 items",
        "Ran 0 tests in 0.000s",
        "0 specs, 0 failures",
    ] {
        assert!(crate::mcp::tools::gate_approval::output_indicates_failure(bad), "expected failure for: {bad}");
    }
    assert!(!crate::mcp::tools::gate_approval::output_indicates_failure("Tests: 5 passed, Errors: 0, Failures: 0"));

    // 4. set_stage cannot grant approval; approve_plan rejects invalid architecture_pattern
    let mut sa = ServerState::new();
    sa.priority_gate_pass();
    let set_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "set_stage", "target_stage": "Build", "user_confirmed": true, "architecture_pattern": "Invalid_Arch", "project_path": proj }),
        &mut sa,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(set_blk.contains("WORKFLOW_STAGE_BLOCKED") && !sa.plan_approved);
    let bad_arch = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "architecture_pattern": "Invalid_Arch", "project_path": proj }),
        &mut sa,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(bad_arch.contains("ARCHITECTURE_GATE_BLOCKED") && !sa.plan_approved);

    // 5. Inline Rust tests unchanged vs snapshot still triggers Test Coverage Advisory
    let mut st = ServerState::new();
    st.priority_gate_pass();
    st.approve_plan();
    st.set_stage("Build").unwrap();
    handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "relative_path": "src/tested.rs", "project_path": proj }),
        &mut st,
    ).unwrap();
    std::fs::write(
        &prod_with_test,
        "pub fn val() -> i32 { 99 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn ok() { assert_eq!(1, 1); }\n}\n",
    ).unwrap();
    handle_tool_call(
        "workflow_gate",
        json!({ "action": "pass_verification", "verification_output": "test result: ok. 1 passed; 0 failed", "project_path": proj }),
        &mut st,
    ).unwrap();
    let adv_txt = handle_tool_call(
        "workflow_gate",
        json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }),
        &mut st,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(adv_txt.contains("Test Coverage Advisory"), "unchanged inline tests should warn; got={adv_txt}");

    // 6. Deferred read with allow_cross_workspace=true must NOT auto-open external writes on approve_plan
    let linked_abs = linked_file
        .canonicalize()
        .unwrap_or_else(|_| linked_file.clone())
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    let other_abs = other_file
        .canonicalize()
        .unwrap_or_else(|_| other_file.clone())
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    let mut sd = ServerState::new();
    sd.workspace_roots = vec![repo.to_string_lossy().to_string()];
    sd.project_path = Some(repo.to_string_lossy().to_string());
    sd.priority_gate_pass();
    let def_note = crate::mcp::tools::helpers_auth::evaluate_read_authorization(
        &json!({ "operation": "read", "authorize": true, "allow_cross_workspace": true }),
        &repo,
        std::slice::from_ref(&linked_abs),
        &mut sd,
    );
    assert!(sd.deferred_authorized_paths.contains(&linked_abs), "got={:?}", sd.deferred_authorized_paths);
    assert!(def_note.contains("allow_cross_workspace=true"), "got={def_note}");

    let ext_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "relative_paths": [other_abs], "project_path": proj }),
        &mut sd,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(ext_blk.contains("CROSS_WORKSPACE_WARNING"), "unrelated external file must remain blocked; got={ext_blk}");

    let no_flag_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj }),
        &mut sd,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(no_flag_blk.contains("CROSS_WORKSPACE_WARNING"), "deferred external read must still require allow_cross_workspace=true; got={no_flag_blk}");

    let ok_linked = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "allow_cross_workspace": true, "project_path": proj }),
        &mut sd,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(ok_linked.contains("Status: PASSED") && sd.deferred_authorized_paths.is_empty(), "got={ok_linked}");

    // 7. approve_plan with invalid architecture_pattern revokes Fast-Path
    let mut sf = ServerState::new();
    sf.priority_gate_pass();
    sf.is_fast_path = true;
    sf.plan_approved = true;
    sf.workflow_stage = "Build".to_string();
    let fp_arch_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "architecture_pattern": "Invalid_Arch", "project_path": proj }),
        &mut sf,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(fp_arch_blk.contains("ARCHITECTURE_GATE_BLOCKED") && !sf.is_fast_path && !sf.plan_approved && sf.workflow_stage == "Plan", "got={fp_arch_blk}");

    // 8. task_pipeline does not auto-approve even for explicit GUI approval text starting with "A1:"
    let mut sp = ServerState::new();
    let a1_blk = handle_tool_call(
        "task_pipeline",
        json!({ "task": "A1: approved this document", "phase": "plan", "project_path": proj }),
        &mut sp,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!sp.plan_approved && !a1_blk.contains("Active Phase: build"), "got={a1_blk}");

    // 9. authorize_edit for a different project inside workspace_roots blocks without wiping repo_a state
    let mut sm_proj = ServerState::new();
    sm_proj.workspace_roots = vec![base.to_string_lossy().to_string()];
    sm_proj.project_path = Some(repo.to_string_lossy().to_string());
    sm_proj.priority_gate_pass();
    sm_proj.plan_approved = true;
    sm_proj.workflow_stage = "Build".to_string();
    let mismatch_blk = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": linked.to_str().unwrap(), "relative_path": "src/shared.rs" }),
        &mut sm_proj,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(mismatch_blk.contains("WORKFLOW_STAGE_BLOCKED") && sm_proj.plan_approved && sm_proj.workflow_stage == "Build", "got={mismatch_blk}");
    assert_eq!(sm_proj.project_path.as_deref(), Some(repo.to_string_lossy().as_ref()));

    // 10. Negated/Q&A rejection when !is_fast_path && was_approved checkpoints plan_approved=false to disk
    let mut sc = ServerState::new();
    sc.project_path = Some(repo.to_string_lossy().to_string());
    sc.priority_gate_pass();
    sc.plan_approved = true;
    sc.workflow_stage = "Build".to_string();
    sc.save_to_dir(&repo).unwrap();
    let neg_out = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "user_message": "Wait, do not proceed", "project_path": proj }),
        &mut sc,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(neg_out.contains("USER_APPROVAL_NEGATED") && !sc.plan_approved);
    let saved_neg = ServerState::load_session_by_id(&repo, &sc.session_id).unwrap();
    assert!(!saved_neg.plan_approved);

    sc.plan_approved = true;
    sc.save_to_dir(&repo).unwrap();
    let qa_out = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "user_message": "A1: keep editing", "project_path": proj }),
        &mut sc,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(qa_out.contains("QUESTION_RESPONSE_NOT_PLAN_APPROVAL") && !sc.plan_approved);
    let saved_qa = ServerState::load_session_by_id(&repo, &sc.session_id).unwrap();
    assert!(!saved_qa.plan_approved);

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_pass5_advance_revokes_fast_path_validate_guard_rollback_quota_and_negation() {
    let base = std::env::temp_dir().join(format!("ag_pass5_gate_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    let ext = base.join("ext");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(repo.join("src/a.rs"), "pub fn a() -> i32 { 1 }\n").unwrap();
    std::fs::write(repo.join("src/b.rs"), "pub fn b() -> i32 { a() }\n").unwrap();
    std::fs::write(ext.join("outside.rs"), "pub fn out() {}\n").unwrap();
    let proj = repo.to_str().unwrap();
    let ext_proj = ext.to_str().unwrap();
    let ext_file = ext.join("outside.rs").to_string_lossy().to_string();

    // 1. approve_plan with plan target_paths outside workspace revokes Fast-Path
    let plan_md = format!(
        "# Plan\n## Critical Challenge / Trade-offs\n- Keep scope tight for external guard test.\n## Cross-Feature Impact\n- External boundary must stay blocked.\n## Edge Cases & Failure Modes\n- Reject external paths outside workspace roots.\n## Proposed Changes\n- `{ext_file}`\n## Checklist\n- [ ] Update external file\n"
    );
    std::fs::write(repo.join("implementation_plan.md"), &plan_md).unwrap();
    let mut s_fp = ServerState::new();
    s_fp.priority_gate_pass();
    s_fp.workspace_roots = vec![proj.to_string()];
    s_fp.is_fast_path = true;
    s_fp.plan_approved = true;
    s_fp.workflow_stage = "Build".to_string();
    let adv_blocked = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "user_confirmed": true, "project_path": proj }),
        &mut s_fp,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(adv_blocked.contains("CROSS_WORKSPACE_WARNING"), "got={adv_blocked}");
    assert!(!s_fp.is_fast_path && !s_fp.plan_approved && s_fp.workflow_stage == "Plan");

    // 2. validate_plan blocks project_path outside workspace_roots
    let mut s_val = ServerState::new();
    s_val.priority_gate_pass();
    s_val.workspace_roots = vec![proj.to_string()];
    let val_blocked = handle_tool_call(
        "workflow_gate",
        json!({ "action": "validate_plan", "project_path": ext_proj }),
        &mut s_val,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(val_blocked.contains("CROSS_WORKSPACE_WARNING"), "got={val_blocked}");

    // 3. rollback preserves fast_path_files when is_fast_path == true
    let mut s_rb = ServerState::new();
    s_rb.priority_gate_pass();
    s_rb.is_fast_path = true;
    s_rb.plan_approved = true;
    s_rb.workflow_stage = "Build".to_string();
    handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_path": "src/a.rs" }),
        &mut s_rb,
    ).unwrap();
    std::fs::write(repo.join("src/a.rs"), "pub fn a() -> i32 { 2 }\n").unwrap();
    handle_tool_call("workflow_gate", json!({ "action": "rollback", "project_path": proj }), &mut s_rb).unwrap();
    assert!(s_rb.fast_path_files.contains(&"src/a.rs".to_string()));

    // 4. set_stage("Build") cannot approve with negation, and explicit set_stage("Plan") stays allowed
    let mut s_neg = ServerState::new();
    s_neg.priority_gate_pass();
    let neg_build = handle_tool_call(
        "workflow_gate",
        json!({ "action": "set_stage", "target_stage": "Build", "user_confirmed": false, "user_message": "No, do not proceed", "project_path": proj }),
        &mut s_neg,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(neg_build.contains("WORKFLOW_STAGE_BLOCKED") && !s_neg.plan_approved, "got={neg_build}");

    let neg_plan = handle_tool_call(
        "workflow_gate",
        json!({ "action": "set_stage", "target_stage": "Plan", "user_confirmed": false, "user_message": "No, cancel", "project_path": proj }),
        &mut s_neg,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!neg_plan.contains("USER_APPROVAL_NEGATED") && s_neg.workflow_stage == "Plan", "got={neg_plan}");

    // 5. advance with direct paths records impacted_related_files from code graph
    let db = crate::context::db::CodeGraphDb::open_for_project(&repo).unwrap();
    db.upsert_file("src/a.rs", "ha", 10, 1).unwrap();
    db.upsert_file("src/b.rs", "hb", 10, 1).unwrap();
    db.insert_symbol("src/a.rs::fn::a::L1", "a", "function", "src/a.rs", None, 1, 1, Some("pub fn a() -> i32")).unwrap();
    db.insert_symbol("src/b.rs::fn::b::L1", "b", "function", "src/b.rs", None, 1, 1, Some("pub fn b() -> i32")).unwrap();
    db.insert_edge("src/b.rs::fn::b::L1", "src/a.rs::fn::a::L1", "calls", 1.0).unwrap();
    drop(db);
    let mut s_rel = ServerState::new();
    s_rel.priority_gate_pass();
    s_rel.approve_plan();
    let adv_rel = handle_tool_call(
        "workflow_gate",
        json!({ "action": "advance", "target_stage": "Build", "relative_paths": ["src/a.rs"], "project_path": proj }),
        &mut s_rel,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(adv_rel.contains("Status: PASSED"), "got={adv_rel}");
    assert!(s_rel.impacted_related_files.contains(&"src/b.rs".to_string()), "got={:?}", s_rel.impacted_related_files);

    let _ = std::fs::remove_dir_all(&base);
}
