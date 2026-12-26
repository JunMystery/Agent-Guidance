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
        "# Plan\n## Critical Challenge & Trade-offs\n- Keep backwards compatibility\n## Cross-Feature Impact\n- Check callers\n## Proposed Changes\n- `src/lib.rs`\n## Checklist\n- [ ] Task A\n- [ ] Task B\n",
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

    // 2. Ping-pong oscillation (A -> B -> A -> B -> A) trips on 3rd occurrence of A
    let mut sp = ServerState::new();
    sp.plan_approved = true;
    sp.set_stage("Build").unwrap();
    let test_a = "test suite::test_alpha ... FAILED\ntest result: FAILED.";
    let test_b = "test suite::test_beta ... FAILED\ntest result: FAILED.";
    for out in [test_a, test_b, test_a, test_b] {
        let resp = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": out, "project_path": proj }), &mut sp)
            .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
        assert!(!resp.contains("CIRCUIT_BREAKER_TRIPPED"));
    }
    let tripped = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "verification_output": test_a, "project_path": proj }), &mut sp)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(
        tripped.contains("CIRCUIT_BREAKER_TRIPPED")
            && tripped.contains("No tracked code edits recorded between attempts.")
            && sp.workflow_stage == "Ask_Revise"
    );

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

    let base_plan = "# Plan\n## Critical Challenge & Trade-offs\n- Keep API stable\n## Cross-Feature Impact\n- Check callers\n## Proposed Changes\n- `src/lib.rs`\n## Checklist\n- [ ] Task Alpha\n- [ ] Task Beta\n";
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
