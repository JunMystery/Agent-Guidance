use super::*;

fn make_batch_test_repo(tag: &str) -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ag_batch_{}_{}_{}", tag, std::process::id(), n));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"tmp\"\nversion = \"0.1.0\"\n").unwrap();
    dir
}

#[test]
fn test_workflow_gate_batch_authorize_cases() {
    let temp = make_batch_test_repo("auth");
    let proj = temp.to_str().unwrap();
    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();

    // 1. Empty array rejected
    let empty_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_paths": [], "justification": "Empty array test" }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(empty_text.contains("NO_FILES_SPECIFIED") || empty_text.contains("RELATIVE_PATH_REQUIRED"));

    // 2. All blocked keeps edit_authorized false
    let zero_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_paths": ["../../../evil1.rs", "../../../evil2.rs"], "architecture_pattern": "Auto", "justification": "Testing all blocked batch" }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(zero_text.contains("BLOCKED (0/2 authorized)") && !state.edit_authorized);

    // 3. Partial batch allows valid and blocks traversal
    let part_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_paths": ["src/main.rs", "../../../evil.rs"], "architecture_pattern": "Auto", "risk_level": "LOW", "justification": "Testing partial batch" }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(part_text.contains("PARTIAL_PASSED (1/2 authorized, 1 blocked)") && part_text.contains("PATH_TRAVERSAL_PROHIBITED"));
    assert!(state.authorized_files.contains(&"src/main.rs".to_string()) && !state.authorized_files.contains(&"../../../evil.rs".to_string()));

    // 4. Full pass (release prior session's file lease so ok_state can authorize src/main.rs)
    crate::mcp::state::locks::release_session_leases(&state.session_id);
    let mut ok_state = ServerState::new();
    ok_state.plan_approved = true;
    ok_state.set_stage("Build").unwrap();
    let ok_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": proj, "relative_paths": ["src/main.rs", "Cargo.toml"], "architecture_pattern": "Auto", "risk_level": "LOW", "justification": "Refactoring test batch" }),
        &mut ok_state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(ok_text.contains("Batch Edit Authorization Gate") && ok_text.contains("PASSED (2/2 authorized)"));
    assert!(ok_text.contains("`src/main.rs`") && ok_text.contains("`Cargo.toml`"));
    assert!(ok_state.edit_authorized && ok_state.authorized_files.contains(&"src/main.rs".to_string()) && ok_state.authorized_files.contains(&"Cargo.toml".to_string()) && ok_state.modified_files.is_empty());

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn test_workflow_gate_approve_plan_and_advance_with_batch_preauth() {
    let temp = make_batch_test_repo("approve_adv");
    let proj = temp.to_str().unwrap();

    // approve_plan with batch preauth
    let mut s_app = ServerState::new();
    assert!(!s_app.plan_approved && s_app.workflow_stage == "Context");
    let app_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "approve_plan", "project_path": proj, "user_confirmed": true, "relative_paths": ["src/main.rs", "Cargo.toml"], "architecture_pattern": "Auto" }),
        &mut s_app,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(app_text.contains("approve_plan & pre-authorized") && app_text.contains("Plan Approved: true"));
    assert!(s_app.workflow_stage == "Build" && s_app.plan_approved && s_app.edit_authorized && s_app.authorized_files.contains(&"src/main.rs".to_string()));
    crate::mcp::state::locks::release_session_leases(&s_app.session_id);

    // advance with batch preauth (requires prior approve_plan)
    let mut s_adv = ServerState::new();
    s_adv.set_stage("Plan").unwrap();
    s_adv.approve_plan();
    let adv_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "advance", "target_stage": "Build", "relative_paths": ["src/main.rs", "Cargo.toml"], "architecture_pattern": "Auto", "project_path": proj }),
        &mut s_adv,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(adv_text.contains("advance & pre-authorized"));
    assert!(s_adv.workflow_stage == "Build" && s_adv.plan_approved && s_adv.edit_authorized && s_adv.authorized_files.contains(&"src/main.rs".to_string()));

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn test_pass_verification_requires_output_and_authorize_edit_resets_flag() {
    let temp = std::env::temp_dir().join(format!("ag_pv_req_{}", std::process::id()));
    let _ = std::fs::create_dir_all(temp.join("src"));
    std::fs::write(temp.join("src/a.rs"), "pub fn a() {}\n").unwrap();

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();

    handle_tool_call(
        "guidance",
        json!({
            "operation": "verify",
            "project_path": temp.to_str().unwrap(),
            "verification_command": "npm test",
            "expected_output_keyword": "VERIFY_OK"
        }),
        &mut state,
    )
    .unwrap();

    let missing_out = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "pass_verification",
            "exit_code": 0,
            "project_path": temp.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    assert!(missing_out["content"][0]["text"].as_str().unwrap().contains("VERIFICATION_KEYWORD_MISSING"));
    assert!(!state.verification_passed);

    let pass_res = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "pass_verification",
            "exit_code": 0,
            "auto_advance": false,
            "project_path": temp.to_str().unwrap(),
            "verification_output": "done\nVERIFY_OK"
        }),
        &mut state,
    )
    .unwrap();
    assert!(pass_res["content"][0]["text"].as_str().unwrap().contains("Status: PASSED"));
    assert!(state.verification_passed);

    handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": temp.to_str().unwrap(),
            "relative_path": "src/a.rs",
            "architecture_pattern": "Flat_Library",
            "justification": "Subsequent edit invalidates prior verification"
        }),
        &mut state,
    )
    .unwrap();
    assert!(!state.verification_passed);

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn test_pending_skill_proposals_and_advance_boundary_guards() {
    let temp = std::env::temp_dir().join(format!("ag_adv_guard_{}", std::process::id()));
    let _ = std::fs::create_dir_all(temp.join("src"));
    std::fs::write(temp.join("src/a.rs"), "pub fn a() {}\n").unwrap();
    std::fs::write(temp.join("src/b.rs"), "pub fn b() {}\n").unwrap();

    let mut state = ServerState::new();
    state.priority_gate_pass();
    state.workflow_stage = "Plan".to_string();
    state.pending_skill_proposals = vec![("agent-guidance".to_string(), "skills/agent-guidance/SKILL.md".to_string(), 1.0)];

    for (tool, args) in [
        ("workflow_gate", json!({"action": "advance", "target_stage": "Build", "user_confirmed": true})),
        ("workflow_gate", json!({"action": "approve_plan", "user_confirmed": true})),
        ("project_context", json!({"operation": "read", "relative_path": "src/a.rs", "authorize": true})),
    ] {
        let err = state.can_call_tool(tool, &args).unwrap_err();
        assert!(err.contains("SKILL_PROPOSAL_PENDING"), "Expected block for {}: {}", tool, err);
    }

    state.pending_skill_proposals.clear();
    state.plan_approved = true;
    state.edit_authorized = false;
    handle_tool_call(
        "workflow_gate",
        json!({"action": "advance", "target_stage": "Build", "architecture_pattern": "Flat_Library", "project_path": temp.to_str().unwrap()}),
        &mut state,
    )
    .unwrap();
    assert!(!state.edit_authorized, "advance without target paths must not grant blanket edit_authorized");

    state.is_fast_path = true;
    let blocked = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "advance",
            "target_stage": "Build",
            "relative_paths": ["src/a.rs", "src/b.rs"],
            "project_path": temp.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    assert!(blocked["content"][0]["text"].as_str().unwrap().contains("FAST_PATH_BOUNDARY_EXCEEDED"));
    assert!(!state.plan_approved);

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn test_batch_normalized_paths_snapshot_honesty_advance_stage_alias_and_fast_path_quota() {
    let temp = std::env::temp_dir().join(format!("ag_batch_norm_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(temp.join("src")).unwrap();
    std::fs::write(temp.join("src/a.rs"), "pub fn a() {}\n").unwrap();

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();

    // 1. Normalized paths + honest snapshot note for new vs existing files
    let res = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": temp.to_str().unwrap(),
            "relative_paths": ["./src\\a.rs", "src/new_file.rs"],
            "architecture_pattern": "Flat_Library",
            "justification": "Test normalized batch authorization"
        }),
        &mut state,
    )
    .unwrap();
    let text = res["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("`src/a.rs`"));
    assert!(text.contains("`src/new_file.rs`"));
    assert!(text.contains("Snapshot created"));
    assert!(text.contains("New file (no snapshot needed)"), "Got: {}", text);
    assert!(state.authorized_files.contains(&"src/a.rs".to_string()));
    assert!(state.authorized_files.contains(&"src/new_file.rs".to_string()));

    // 2. Fast-path failed validation does not consume quota
    let mut fp_state = ServerState::new();
    fp_state.is_fast_path = true;
    fp_state.plan_approved = true;
    fp_state.set_stage("Build").unwrap();
    let _ = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "authorize_edit",
            "project_path": temp.to_str().unwrap(),
            "relative_path": "src/a.rs",
            "architecture_pattern": "InvalidArch"
        }),
        &mut fp_state,
    )
    .unwrap();
    assert!(fp_state.fast_path_files.is_empty());

    // 3. approve_plan with empty paths transitions to Build
    let mut ap_state = ServerState::new();
    ap_state.set_stage("Plan").unwrap();
    handle_tool_call(
        "workflow_gate",
        json!({
            "action": "approve_plan",
            "user_confirmed": true,
            "project_path": temp.to_str().unwrap()
        }),
        &mut ap_state,
    )
    .unwrap();
    assert_eq!(ap_state.workflow_stage, "Build");

    // 4. advance supports `stage` alias and drains deferred_authorized_paths (after prior approve_plan)
    crate::mcp::state::locks::release_session_leases(&state.session_id);
    let mut adv_state = ServerState::new();
    adv_state.set_stage("Plan").unwrap();
    adv_state.approve_plan();
    adv_state.queue_deferred_authorization(&["src/a.rs".to_string()]);
    let adv_res = handle_tool_call(
        "workflow_gate",
        json!({
            "action": "advance",
            "stage": "Build",
            "architecture_pattern": "Flat_Library",
            "project_path": temp.to_str().unwrap()
        }),
        &mut adv_state,
    )
    .unwrap();
    let adv_text = adv_res["content"][0]["text"].as_str().unwrap();
    assert!(adv_text.contains("advance & pre-authorized"));
    assert!(adv_state.edit_authorized);
    assert!(adv_state.deferred_authorized_paths.is_empty());
    assert!(adv_state.authorized_files.contains(&"src/a.rs".to_string()));

    let _ = std::fs::remove_dir_all(&temp);
}

