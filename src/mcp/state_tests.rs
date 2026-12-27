    use super::*;

    #[test]
    fn test_cancellation_flag_lifecycle() {
        let mut state = ServerState::new();
        let flag = Arc::new(AtomicBool::new(false));
        state.set_cancellation(flag.clone());
        assert!(!state.is_cancelled());
        flag.store(true, Ordering::Relaxed);
        assert!(state.is_cancelled());
        state.clear_cancellation();
        assert!(!state.is_cancelled());
    }

    #[test]
    fn test_stage_transitions_and_circuit_breaker() {
        let mut state = ServerState::new();
        state.priority_gate_pass();
        assert_eq!(state.workflow_stage, "Context");
        assert!(!state.plan_approved);
        assert!(state.set_stage("Fix").is_err(), "Fix requires plan_approved=true");

        assert!(state.set_stage("Plan").is_ok());
        assert_eq!(state.workflow_stage, "Plan");
        assert!(!state.edit_authorized);
        assert!(state.set_stage("Build").is_err());

        assert!(ServerState::is_approval_message("Looks good, proceed!"));
        state.approve_plan();
        assert!(state.plan_approved);
        assert!(state.set_stage("Build").is_ok());

        // Fix circuit breaker persists across Test_Recheck loops and trips on (max_distinct_failures + 1)th entry
        for expected in 1..=5 {
            assert_eq!(state.set_stage("Fix").unwrap(), "Fix");
            assert_eq!(state.fix_attempts, expected);
            assert_eq!(state.set_stage("Test_Recheck").unwrap(), "Test_Recheck");
            assert_eq!(state.fix_attempts, expected, "Test_Recheck must not reset fix_attempts");
        }
        let err = state.set_stage("Fix").unwrap_err();
        assert!(err.contains("Circuit breaker"));
        assert_eq!(state.workflow_stage, "Ask_Revise");
        assert!(!state.plan_approved && !state.edit_authorized);
        assert_eq!(state.fix_attempts, 0);

        // Transitioning back to Plan resets fix_attempts and failure tracking
        state.approve_plan();
        assert_eq!(state.set_stage("Fix").unwrap(), "Fix");
        assert_eq!(state.fix_attempts, 1);
        state.record_failure_signature("sig1".into(), "err".into(), String::new());
        assert_eq!(state.set_stage("Plan").unwrap(), "Plan");
        assert_eq!(state.fix_attempts, 0);
        assert!(state.failure_signature_counts.is_empty());

        // max_fix_attempts = 1 allows 1 Fix entry and trips on the 2nd
        let cfg_dir = std::env::temp_dir().join(format!("ag_max_fix_one_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cfg_dir);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(".agent-guidance.toml"), "[workflow]\nmax_fix_attempts = 1\n").unwrap();
        let mut s_one = ServerState::new();
        s_one.project_path = Some(cfg_dir.to_string_lossy().to_string());
        s_one.priority_gate_pass();
        s_one.approve_plan();
        assert_eq!(s_one.set_stage("Fix").unwrap(), "Fix");
        assert_eq!(s_one.fix_attempts, 1);
        assert!(s_one.set_stage("Fix").unwrap_err().contains("Circuit breaker"));
        let _ = std::fs::remove_dir_all(&cfg_dir);

        // Transition guards: block unapproved Test_Recheck and premature jumps to Proposal
        let mut guard_state = ServerState::new();
        guard_state.priority_gate_pass();
        assert!(guard_state.set_stage("Test_Recheck").is_err());
        assert!(guard_state.set_stage("Proposal").is_err());
        assert!(guard_state.set_stage("Plan").is_ok());
        assert!(guard_state.set_stage("Proposal").is_err());
        guard_state.approve_plan();
        assert!(guard_state.set_stage("Build").is_ok());
        assert!(guard_state.set_stage("Ask_Revise").is_ok());
        assert!(!guard_state.plan_approved && !guard_state.edit_authorized);
        assert!(guard_state.set_stage("Proposal").is_err());
    }

    #[test]
    fn test_approval_phrases_vietnamese_and_word_boundaries() {
        for rejected in [
            "Fix auth token refresh and hook startup",
            "Execute migration script in test sandbox",
            "No, cancel and reject this plan",
        ] {
            assert!(!ServerState::is_approval_message(rejected), "Should reject: {rejected}");
        }
        for accepted in ["chốt triển khai đi bro", "đồng ý duyệt", "OK, go ahead"] {
            assert!(ServerState::is_approval_message(accepted), "Should accept: {accepted}");
        }
    }

    #[test]
    fn test_sessions_isolation_gc_checkpoint_list_and_workspace_reset() {
        let base = std::env::temp_dir().join(format!("ag_state_sess_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let iso_dir = base.join("iso");
        let gc_dir = base.join("gc");
        let cp_dir = base.join("cp");
        let repo_a = base.join("repo_a");
        let repo_b = base.join("repo_b");
        for d in [&iso_dir, &cp_dir, &repo_a, &repo_b] {
            std::fs::create_dir_all(d).unwrap();
        }
        let gc_sessions = gc_dir.join(".agent-context").join("sessions");
        std::fs::create_dir_all(&gc_sessions).unwrap();

        // Multi-session isolation + list + load_by_id
        let mut s1 = ServerState::with_client_name(Some("antigravity".to_string()));
        s1.workflow_stage = "Build".to_string();
        s1.plan_approved = true;
        s1.record_modified_file("src/main.rs");
        s1.save_to_dir(&iso_dir).unwrap();

        let mut s2 = ServerState::with_client_name(Some("cursor".to_string()));
        s2.workflow_stage = "Plan".to_string();
        s2.plan_approved = false;
        s2.save_to_dir(&iso_dir).unwrap();

        let sessions_dir = iso_dir.join(".agent-context").join("sessions");
        assert!(sessions_dir.join(format!("{}.json", s1.session_id)).exists());
        assert!(sessions_dir.join(format!("{}.json", s2.session_id)).exists());
        assert_ne!(s1.session_id, s2.session_id);
        assert_eq!(ServerState::list_sessions(&iso_dir).len(), 2);
        let loaded_s1 = ServerState::load_session_by_id(&iso_dir, &s1.session_id).unwrap();
        assert_eq!(loaded_s1.workflow_stage, "Build");
        assert_eq!(loaded_s1.modified_files, vec!["src/main.rs"]);
        assert!(ServerState::load_session_by_id(&iso_dir, "non_existent_session").is_err());

        // GC cleanup caps at <= 100
        for i in 0..105 {
            std::fs::write(gc_sessions.join(format!("session_mock_{}.json", i)), r#"{"session_id":"mock"}"#).unwrap();
        }
        ServerState::cleanup_stale_sessions(&gc_dir);
        assert!(std::fs::read_dir(&gc_sessions).unwrap().count() <= 100);

        // Auto checkpoint atomic write
        let mut cp = ServerState::new();
        cp.approve_plan();
        cp.set_stage("Build").unwrap();
        cp.active_architecture_pattern = Some("Layered_Architecture".to_string());
        cp.auto_checkpoint(&cp_dir).unwrap();
        let loaded_cp = ServerState::load_from_dir(&cp_dir).unwrap();
        assert_eq!(loaded_cp.session_id, cp.session_id);
        assert_eq!(loaded_cp.workflow_stage, "Build");
        assert_eq!(loaded_cp.active_architecture_pattern.as_deref(), Some("Layered_Architecture"));

        // update_project_path resets cross-workspace state
        let mut ws = ServerState::new();
        ws.update_project_path(&repo_a);
        ws.plan_approved = true;
        ws.edit_authorized = true;
        ws.workflow_stage = "Build".to_string();
        ws.record_modified_file("src/a.rs");
        ws.push_recent_task("Task in repo A");
        ws.update_project_path(&repo_b);
        assert!(!ws.plan_approved && !ws.edit_authorized);
        assert_eq!(ws.workflow_stage, "Context");
        assert!(ws.modified_files.is_empty() && ws.recent_tasks.is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_priority_gate_sentinel_and_tool_categories() {
        static SENTINEL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = SENTINEL_LOCK.lock().unwrap();
        let path = ServerState::priority_gate_path();
        let _ = fs::remove_file(&path);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        // 1. Gated fails with PRIORITY_REQUIRED, whitelisted passes, task_pipeline unlocks
        let mut state = ServerState::new();
        let err = state.can_call_tool("guidance", &serde_json::json!({})).unwrap_err();
        assert!(err.contains("PRIORITY_REQUIRED") && err.contains("Call task_pipeline first") && !err.contains("agent-guidance-mcp_task_pipeline"));
        assert!(state.can_call_tool("workflow_gate", &serde_json::json!({})).is_ok());
        assert!(state.can_call_tool("session_continuity", &serde_json::json!({"operation": "load"})).is_ok());
        assert!(state.can_call_tool("task_pipeline", &serde_json::json!({})).is_ok());
        assert!(state.priority_gate_passed && state.workflow_stage == "Plan");

        // 2. Expired / cross-project / null project / wrong session sentinels rejected
        let dir = std::env::temp_dir().join(format!("ag_sentinel_scope_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".agent-context")).unwrap();

        fs::write(&path, serde_json::json!({"status": "PASSED", "timestamp": now.saturating_sub(super::types::SESSION_STALE_TIMEOUT_SECS + 60), "project_path": "d:/repo_a"}).to_string()).unwrap();
        assert!(ServerState::new().priority_gate_check().is_err());

        fs::write(&path, serde_json::json!({"status": "PASSED", "timestamp": now, "project_path": "d:/repo_a"}).to_string()).unwrap();
        let mut s_cross = ServerState::new();
        s_cross.project_path = Some("d:/repo_b".to_string());
        assert!(s_cross.priority_gate_check().is_err());

        let mut s_scope = ServerState::new();
        s_scope.project_path = Some(dir.to_string_lossy().to_string());
        fs::write(&path, serde_json::json!({"status": "PASSED", "timestamp": now, "session_id": s_scope.session_id, "project_path": serde_json::Value::Null}).to_string()).unwrap();
        assert!(s_scope.priority_gate_check().is_err());

        fs::write(&path, serde_json::json!({"status": "PASSED", "timestamp": now, "session_id": "other_session", "project_path": dir.to_string_lossy()}).to_string()).unwrap();
        assert!(s_scope.priority_gate_check().is_err());

        fs::write(&path, serde_json::json!({"status": "PASSED", "timestamp": now, "session_id": s_scope.session_id, "project_path": dir.to_string_lossy()}).to_string()).unwrap();
        assert!(s_scope.priority_gate_check().is_ok());
        assert_eq!(s_scope.workflow_stage, "Plan");

        // Corrupt legacy session.json falls back cleanly
        fs::write(dir.join(".agent-context").join("session.json"), "{broken json").unwrap();
        assert_eq!(ServerState::load_from_dir(&dir).unwrap().workflow_stage, "Context");

        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_build_unapproved_exempts_gate_and_continuity_and_requires_priority_gate() {
        let path = ServerState::priority_gate_path();
        let _ = fs::remove_file(&path);

        let mut no_prio = ServerState::new();
        no_prio.project_path = Some("d:/repo_prio".to_string());
        for args in [
            serde_json::json!({"action": "approve_plan", "user_confirmed": true}),
            serde_json::json!({"action": "approve", "user_confirmed": true}),
            serde_json::json!({"action": "authorize_edit", "relative_path": "src/main.rs"}),
            serde_json::json!({"action": "set_stage", "target_stage": "Build"}),
            serde_json::json!({"action": "set_stage", "target_stage": "Fix"}),
            serde_json::json!({"action": "advance"}),
            serde_json::json!({"action": "advance_stage", "stage": "Fix"}),
        ] {
            let err = no_prio.can_call_tool("workflow_gate", &args).unwrap_err();
            assert!(err.contains("PRIORITY_REQUIRED"), "Expected priority block for {:?}", args);
        }
        assert!(no_prio.can_call_tool("workflow_gate", &serde_json::json!({"action": "check"})).is_ok());
        assert!(no_prio.can_call_tool("workflow_gate", &serde_json::json!({"action": "status"})).is_ok());
        assert!(no_prio.can_call_tool("workflow_gate", &serde_json::json!({"action": "set_stage", "target_stage": "Plan"})).is_ok());

        let mut restored = ServerState::new();
        restored.priority_gate_pass();
        restored.workflow_stage = "Build".to_string();
        restored.plan_approved = false;

        for action in [
            "check",
            "status",
            "approve_plan",
            "approve",
            "set_stage",
            "advance",
            "rollback",
            "set_architecture",
            "pass_verification",
            "invalidate",
            "sync_file",
        ] {
            assert!(
                restored
                    .can_call_tool("workflow_gate", &serde_json::json!({"action": action}))
                    .is_ok(),
                "Action '{}' should not deadlock in Build && !plan_approved",
                action
            );
        }
        assert!(restored.can_call_tool("session_continuity", &serde_json::json!({"operation": "load"})).is_ok());
        assert!(restored.can_call_tool("workflow_gate", &serde_json::json!({"action": "authorize_edit"})).is_err());
        assert!(restored.can_call_tool("guidance", &serde_json::json!({"operation": "precode"})).is_err());

        let _ = fs::remove_file(&path);
    }
