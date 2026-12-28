use super::*;

#[test]
fn test_session_learn_auto_checkpoint_diff_and_handoff() {
    let temp_dir = std::env::temp_dir().join(format!("ag_sess_life_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let proj = temp_dir.to_str().unwrap();
    let mut state = ServerState::new();

    // 1. Auto checkpoint on stage advance + approve
    handle_tool_call("workflow_gate", json!({ "action": "set_stage", "target_stage": "Plan", "project_path": proj }), &mut state).unwrap();
    assert!(temp_dir.join(".agent-context").join("sessions").join(format!("{}.json", state.session_id)).exists());
    handle_tool_call("workflow_gate", json!({ "action": "approve", "user_confirmed": true, "project_path": proj }), &mut state).unwrap();
    handle_tool_call("workflow_gate", json!({ "action": "advance", "target_stage": "Build", "architecture_pattern": "Layered_Architecture", "project_path": proj }), &mut state).unwrap();
    let loaded = ServerState::load_from_dir(&temp_dir).unwrap();
    assert_eq!(loaded.workflow_stage, "Build");
    assert!(loaded.plan_approved && loaded.active_architecture_pattern.as_deref() == Some("Layered_Architecture"));

    // 2. Learn + authorize edit + diff + handoff
    let learn_text = handle_tool_call("session_continuity", json!({ "operation": "learn", "project_path": proj, "category": "build_test", "learning": "Always run cargo test with mock database pool" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(learn_text.contains("Project Learning Saved"));

    handle_tool_call("workflow_gate", json!({ "action": "authorize_edit", "relative_path": "src/lib.rs", "architecture_pattern": "Layered_Architecture", "project_path": proj }), &mut state).unwrap();
    assert!(state.authorized_files == vec!["src/lib.rs"] && state.modified_files.is_empty());
    state.record_modified_file("src/lib.rs");

    let diff_text = handle_tool_call("session_continuity", json!({ "operation": "diff", "project_path": proj }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(diff_text.contains("Session Modification Summary") && diff_text.contains("src/lib.rs"));

    let handoff_text = handle_tool_call("session_continuity", json!({ "operation": "handoff", "project_path": proj, "next_action": "Run cargo test and benchmark" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(handoff_text.contains("Cross-Agent Handoff Protocol") && handoff_text.contains("src/lib.rs") && handoff_text.contains("Run cargo test and benchmark"));
    assert!(temp_dir.join(".agent-context/handoff.md").exists());

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_session_list_switch_safety_and_clear() {
    let temp_dir = std::env::temp_dir().join(format!("tools_sess_sw_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let proj = temp_dir.to_str().unwrap();

    let mut target = ServerState::with_client_name(Some("cursor".to_string()));
    target.workflow_stage = "Build".to_string();
    target.plan_approved = true;
    target.edit_authorized = true;
    target.verification_passed = true;
    target.is_fast_path = true;
    target.queue_deferred_authorization(&["src/a.rs".to_string()]);
    target.record_modified_file("src/parser.rs");
    target.save_to_dir(&temp_dir).unwrap();

    let mut active = ServerState::with_client_name(Some("antigravity".to_string()));
    active.priority_gate_pass();
    active.workflow_stage = "Build".to_string();
    active.plan_approved = true;
    active.record_modified_file("src/keep.rs");

    // 1. Unknown op rejected
    assert!(matches!(handle_tool_call("session_continuity", json!({"operation": "unknown_op", "project_path": proj}), &mut active), Err((-32602, _))));

    // 2. List shows target session
    let list_text = handle_tool_call("session_continuity", json!({ "operation": "list", "project_path": proj }), &mut active)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(list_text.contains("Active & Archived Sessions") && list_text.contains(&target.session_id) && list_text.contains("cursor"));

    // 3. Failed switch preserves state
    let miss = crate::mcp::router::handle_request(
        "tools/call",
        Some(json!({ "name": "session_continuity", "arguments": { "operation": "switch", "session_id": "nonexistent_session_999", "project_path": proj } })),
        &mut active,
    ).unwrap();
    assert!(miss["content"][0]["text"].as_str().unwrap().contains("Failed to switch"));
    assert!(active.modified_files == vec!["src/keep.rs"] && active.plan_approved);

    // 4. Successful switch applies zero-trust resets
    let sw_text = crate::mcp::router::handle_request(
        "tools/call",
        Some(json!({ "name": "session_continuity", "arguments": { "operation": "switch", "session_id": target.session_id, "project_path": proj } })),
        &mut active,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(sw_text.contains("Successfully switched active session"));
    assert_eq!(active.session_id, target.session_id);
    assert_eq!(active.workflow_stage, "Build");
    assert_eq!(active.modified_files, vec!["src/parser.rs"]);
    assert!(!active.edit_authorized && !active.plan_approved && !active.verification_passed && !active.is_fast_path && !active.priority_gate_passed && active.deferred_authorized_paths.is_empty());

    // 5. Repeated save does not double-count co-changes; scoped clear vs all=true
    let mut state_a = ServerState::new();
    state_a.record_modified_file("src/a.rs");
    state_a.record_modified_file("src/b.rs");
    handle_tool_call("session_continuity", json!({"operation": "save", "project_path": proj}), &mut state_a).unwrap();
    handle_tool_call("session_continuity", json!({"operation": "save", "project_path": proj}), &mut state_a).unwrap();
    let db = crate::context::db::CodeGraphDb::open_for_project(&temp_dir).unwrap();
    let count: i64 = db.conn.query_row("SELECT co_change_count FROM co_change_edges WHERE file_a='src/a.rs' AND file_b='src/b.rs'", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 1, "Repeated save in same session must not double-count co-changes");

    let mut state_b = ServerState::new();
    state_b.priority_gate_pass();
    state_b.save_to_dir(&temp_dir).unwrap();
    let (id_a, id_b) = (state_a.session_id.clone(), state_b.session_id.clone());

    // Clear releases active session leases immediately so subsequent sessions are not blocked
    let ttl = std::time::Duration::from_secs(30);
    crate::mcp::state::locks::acquire_file_lease(&temp_dir, "src/a.rs", &id_a, ttl).unwrap();
    handle_tool_call("session_continuity", json!({"operation": "clear", "project_path": proj}), &mut state_a).unwrap();
    assert!(!temp_dir.join(format!(".agent-context/sessions/{id_a}.json")).exists());
    assert!(temp_dir.join(format!(".agent-context/sessions/{id_b}.json")).exists());
    assert!(crate::mcp::state::locks::acquire_file_lease(&temp_dir, "src/a.rs", &id_b, ttl).is_ok());
    crate::mcp::state::locks::release_session_leases(&id_b);

    // Loading a fresh session_id that has no file on disk must NOT pull state_b via legacy session.json
    let mut fresh_c = ServerState::new();
    let load_miss = handle_tool_call("session_continuity", json!({"operation": "load", "project_path": proj}), &mut fresh_c)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(load_miss.contains("Failed to load session") && fresh_c.session_id != id_b, "got={load_miss}");

    handle_tool_call("session_continuity", json!({"operation": "clear", "all": true, "project_path": proj}), &mut state_a).unwrap();
    assert!(!temp_dir.join(".agent-context/sessions").exists());

    // clear(all=true) releases leases held by OTHER sessions in the same project, not unrelated projects
    let other_proj = std::env::temp_dir().join(format!("tools_sess_sw_other_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&other_proj);
    std::fs::create_dir_all(&other_proj).unwrap();
    crate::mcp::state::locks::acquire_file_lease(&temp_dir, "src/shared.rs", "sess_foreign", ttl).unwrap();
    crate::mcp::state::locks::acquire_file_lease(&other_proj, "src/shared.rs", "sess_other_proj", ttl).unwrap();
    handle_tool_call("session_continuity", json!({"operation": "clear", "all": true, "project_path": proj}), &mut state_a).unwrap();
    assert!(crate::mcp::state::locks::acquire_file_lease(&temp_dir, "src/shared.rs", "sess_after_clear", ttl).is_ok());
    assert_eq!(
        crate::mcp::state::locks::acquire_file_lease(&other_proj, "src/shared.rs", "sess_probe", ttl).unwrap_err().0,
        "sess_other_proj"
    );
    crate::mcp::state::locks::release_project_leases(&temp_dir);
    crate::mcp::state::locks::release_project_leases(&other_proj);
    let _ = std::fs::remove_dir_all(&other_proj);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_load_and_switch_sanitize_out_of_workspace_plan_artifact() {
    let base = std::env::temp_dir().join(format!("ag_sess_plan_san_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    let other = base.join("other");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let in_plan = repo.join("implementation_plan.md");
    let ext_plan = other.join("implementation_plan.md");
    std::fs::write(&in_plan, "# In\n- [ ] Task\n").unwrap();
    std::fs::write(&ext_plan, "# Ext\n- [ ] Task\n").unwrap();

    let mut s_ext = ServerState::new();
    s_ext.plan_artifact_path = Some(ext_plan.to_string_lossy().to_string());
    s_ext.plan_checklist = vec![crate::mcp::state::types::PlanChecklistItem {
        text: "Task".into(),
        done: false,
    }];
    s_ext.plan_checklist_hash = Some("abc123".into());
    s_ext.save_to_dir(&repo).unwrap();

    let mut active = ServerState::new();
    active.workspace_roots = vec![repo.to_string_lossy().to_string()];
    active.project_path = Some(repo.to_string_lossy().to_string());
    let proj = repo.to_str().unwrap();

    // Direct verify_and_sync_plan_from_disk rejects out-of-workspace locked plan path
    let mut direct_ext = s_ext.clone();
    direct_ext.workspace_roots = vec![repo.to_string_lossy().to_string()];
    assert!(
        crate::mcp::tools::gate_plan_parser::verify_and_sync_plan_from_disk(&mut direct_ext, &repo)
            .is_err()
    );

    // switch clears out-of-workspace plan_artifact_path and checklist
    handle_tool_call(
        "session_continuity",
        json!({ "operation": "switch", "session_id": s_ext.session_id, "project_path": proj }),
        &mut active,
    )
    .unwrap();
    assert!(active.plan_artifact_path.is_none());
    assert!(active.plan_checklist.is_empty());
    assert!(active.plan_checklist_hash.is_none());

    // in-workspace plan_artifact_path is preserved on switch and load
    let mut s_in = ServerState::new();
    s_in.plan_artifact_path = Some(in_plan.to_string_lossy().to_string());
    s_in.plan_checklist = vec![crate::mcp::state::types::PlanChecklistItem {
        text: "Task".into(),
        done: false,
    }];
    s_in.plan_checklist_hash = Some("def456".into());
    s_in.save_to_dir(&repo).unwrap();

    handle_tool_call(
        "session_continuity",
        json!({ "operation": "switch", "session_id": s_in.session_id, "project_path": proj }),
        &mut active,
    )
    .unwrap();
    assert_eq!(
        active.plan_artifact_path.as_deref(),
        Some(in_plan.to_string_lossy().as_ref())
    );
    assert_eq!(active.plan_checklist.len(), 1);
    assert_eq!(active.plan_checklist_hash.as_deref(), Some("def456"));

    // load also preserves in-workspace plan artifact while resetting approval flags
    handle_tool_call(
        "session_continuity",
        json!({ "operation": "load", "project_path": proj }),
        &mut active,
    )
    .unwrap();
    assert_eq!(
        active.plan_artifact_path.as_deref(),
        Some(in_plan.to_string_lossy().as_ref())
    );

    // When workspace_roots is empty, load must not read target paths from an external absolute plan artifact
    std::fs::write(&ext_plan, "# Ext\n\n## Affected Files\n- `secret/external_target.rs`\n- [ ] Task\n").unwrap();
    let mut s_ext_empty = ServerState::new();
    s_ext_empty.plan_artifact_path = Some(ext_plan.to_string_lossy().to_string());
    s_ext_empty.plan_checklist = vec![crate::mcp::state::types::PlanChecklistItem {
        text: "Task".into(),
        done: false,
    }];
    s_ext_empty.save_to_dir(&repo).unwrap();

    let mut no_roots = ServerState::new();
    no_roots.session_id = s_ext_empty.session_id.clone();
    let load_ext = handle_tool_call(
        "session_continuity",
        json!({ "operation": "load", "project_path": proj }),
        &mut no_roots,
    )
    .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        !load_ext.contains("secret/external_target.rs"),
        "load leaked target path from external plan artifact:\n{load_ext}"
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_compaction_recovery_preserves_append_only_followups_to_proposal() {
    let base = std::env::temp_dir().join(format!("ag_compact_rec_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let proj = base.to_str().unwrap();
    let plan_path = base.join("implementation_plan.md");
    let base_plan = "# Plan\n\n## Critical Challenge / Trade-offs\nConcrete trade-off rationale exceeding ten chars.\n\n## Cross-Feature Impact\nImpacts module A and module B directly.\n\n## Checklist\n- [ ] Original step 1\n\n## Discovered Follow-ups\n- [ ] Initial follow-up\n";
    std::fs::write(&plan_path, base_plan).unwrap();

    let mut state = ServerState::new();
    handle_tool_call("workflow_gate", json!({ "action": "approve_plan", "user_confirmed": true, "artifact_path": plan_path.to_str().unwrap(), "project_path": proj }), &mut state).unwrap();
    assert_eq!(state.plan_checklist.len(), 1);
    assert_eq!(state.followup_checklist.len(), 1);

    // Check off original item and save + handoff
    std::fs::write(&plan_path, base_plan.replace("- [ ] Original step 1", "- [x] Original step 1")).unwrap();
    handle_tool_call("session_continuity", json!({ "operation": "save", "project_path": proj }), &mut state).unwrap();
    handle_tool_call("session_continuity", json!({ "operation": "handoff", "project_path": proj, "next_action": "Finish follow-ups" }), &mut state).unwrap();

    // Zero-trust reload via session_continuity(load) preserves follow-ups and resets plan_approved
    let mut reloaded = ServerState::new();
    reloaded.session_id = state.session_id.clone();
    handle_tool_call("session_continuity", json!({ "operation": "load", "project_path": proj }), &mut reloaded).unwrap();
    assert!(!reloaded.plan_approved);
    assert_eq!(reloaded.followup_checklist.len(), 1);

    // Removing an existing follow-up must trigger PLAN_TAMPERED
    let removed_followup = base_plan
        .replace("- [ ] Original step 1", "- [x] Original step 1")
        .replace("- [ ] Initial follow-up\n", "");
    std::fs::write(&plan_path, removed_followup).unwrap();
    reloaded.plan_approved = true;
    reloaded.workflow_stage = "Build".to_string();
    let tamper_err = crate::mcp::tools::gate_plan_parser::verify_and_sync_plan_from_disk(&mut reloaded, &base).unwrap_err();
    assert!(tamper_err.contains("append-only"), "got: {tamper_err}");

    // Appending a new follow-up is allowed; unchecked follow-up blocks Proposal (PLAN_INCOMPLETE)
    let appended = format!("{}- [ ] Extra follow-up\n", base_plan.replace("- [ ] Original step 1", "- [x] Original step 1"));
    std::fs::write(&plan_path, &appended).unwrap();
    assert!(crate::mcp::tools::gate_plan_parser::verify_and_sync_plan_from_disk(&mut reloaded, &base).is_ok());
    assert_eq!(reloaded.followup_checklist.len(), 2);
    let incomplete = handle_tool_call("workflow_gate", json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }), &mut reloaded)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(incomplete.contains("PLAN_INCOMPLETE"), "got: {incomplete}");

    // Checking all follow-ups + passing verification with exit_code=0 advances cleanly to Proposal
    let all_done = appended.replace("- [ ] ", "- [x] ");
    std::fs::write(&plan_path, &all_done).unwrap();
    handle_tool_call("guidance", json!({ "operation": "verify", "project_path": proj, "verification_command": "echo ok", "expected_output_keyword": "ok" }), &mut reloaded).unwrap();
    reloaded.priority_gate_pass();
    let passed = handle_tool_call("workflow_gate", json!({ "action": "pass_verification", "project_path": proj, "exit_code": 0, "verification_output": "ok" }), &mut reloaded)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(passed.contains("Status: PASSED"), "got: {passed}");
    let advanced = handle_tool_call("workflow_gate", json!({ "action": "advance", "target_stage": "Proposal", "project_path": proj }), &mut reloaded)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(advanced.contains("Proposal") && reloaded.workflow_stage == "Proposal", "got: {advanced}");

    // Check off 2 original items and append a follow-up BEFORE handoff:
    // handoff must sync from disk and report exact Pending Items (3) instead of stale (4).
    let base_plan_4 = "# Plan\n\n## Critical Challenge / Trade-offs\nConcrete trade-off rationale exceeding ten chars.\n\n## Cross-Feature Impact\nImpacts module A and module B directly.\n\n## Edge Cases & Failure Modes\nEmpty inputs, lease conflict, rollback safety, caller contract, Windows paths.\n\n## Affected Files\n- `src/a.rs`\n\n## Checklist\n- [ ] Step 1\n- [ ] Step 2\n- [ ] Step 3\n- [ ] Step 4\n";
    let sync_base = std::env::temp_dir().join(format!("ag_handoff_sync_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&sync_base);
    std::fs::create_dir_all(sync_base.join("src")).unwrap();
    std::fs::write(sync_base.join("src/a.rs"), "pub fn a() {}\n").unwrap();
    let sync_plan = sync_base.join("implementation_plan.md");
    std::fs::write(&sync_plan, base_plan_4).unwrap();
    let mut s_sync = ServerState::new();
    s_sync.priority_gate_pass();
    let app_out = handle_tool_call("workflow_gate", json!({ "action": "approve_plan", "user_confirmed": true, "artifact_path": sync_plan.to_str().unwrap(), "project_path": sync_base.to_str().unwrap() }), &mut s_sync)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(app_out.contains("Plan Approved: true"), "approve_plan failed:\n{app_out}");
    let updated_plan = format!(
        "{}\n## Discovered Follow-ups\n- [ ] Follow-up edge case\n",
        base_plan_4
            .replace("- [ ] Step 1", "- [x] Step 1")
            .replace("- [ ] Step 2", "- [x] Step 2")
    );
    std::fs::write(&sync_plan, &updated_plan).unwrap();
    let ho = handle_tool_call("session_continuity", json!({ "operation": "handoff", "project_path": sync_base.to_str().unwrap(), "next_action": "Resume" }), &mut s_sync)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(ho.contains("Pending Items (3):"), "expected synced pending count 3, got:\n{ho}");
    assert!(ho.contains("Follow-up edge case"), "expected follow-up listed in handoff:\n{ho}");
    handle_tool_call("session_continuity", json!({ "operation": "save", "project_path": sync_base.to_str().unwrap() }), &mut s_sync).unwrap();
    let mut s_load = ServerState::new();
    s_load.session_id = s_sync.session_id.clone();
    let load_out = handle_tool_call("session_continuity", json!({ "operation": "load", "project_path": sync_base.to_str().unwrap() }), &mut s_load)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!s_load.plan_approved);
    assert!(load_out.contains("plan_approved=false"));
    assert!(load_out.contains("## Resume Summary"), "missing resume summary:\n{load_out}");
    assert!(load_out.contains("Checklist Lock:"), "missing lock hash:\n{load_out}");
    assert!(load_out.contains("Pending Items (3):"), "missing pending count:\n{load_out}");
    assert!(load_out.contains("src/a.rs"), "missing target file:\n{load_out}");
    assert!(load_out.contains("approve_plan"), "missing quick resume command:\n{load_out}");
    let _ = std::fs::remove_dir_all(&sync_base);

    let _ = std::fs::remove_dir_all(&base);
}
