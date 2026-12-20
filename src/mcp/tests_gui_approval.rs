#[cfg(test)]
mod tests {
    use crate::mcp::state::ServerState;
    use crate::mcp::tools;
    use serde_json::json;

    #[test]
    fn test_gui_approval_keywords_and_negation_guards() {
        for msg in [
            "Comments on artifact URI: file:///path/to/implementation_plan.md\n\nThe user has approved this document.",
            "Proceeded with Implementation Plan",
            "proceed with implementation plan",
        ] {
            let mut s = ServerState::new();
            assert!(!s.plan_approved);
            assert!(s.process_user_message(msg), "Should approve: {msg}");
            assert!(s.plan_approved);
        }

        let long_neg = "I read the whole plan carefully and please do not proceed with these edits right now";
        assert!(!ServerState::is_approval_message(long_neg));
        assert!(!ServerState::is_gui_or_short_plan_approval(long_neg));
        for neg in [
            "Khoan đã, ok để kiểm tra lại",
            "Đừng triển khai vội nhé",
            "Chưa đồng ý đâu",
            "Wait, ok let me check first",
            "I never approved this plan",
            "Reject this change, ok?",
            "Comments on artifact URI: file:///plan.md\n\nPlease fix section 2",
            "start the server",
            "exec query",
        ] {
            assert!(!ServerState::is_approval_message(neg), "Should reject: {neg}");
            assert!(!ServerState::is_gui_or_short_plan_approval(neg), "GUI check should reject: {neg}");
        }

        let mut state = ServerState::new();
        state.workflow_stage = "Plan".to_string();
        let res = tools::handle_tool_call(
            "workflow_gate",
            json!({ "action": "approve_plan", "user_confirmed": true, "user_message": "Khoan, đừng triển khai" }),
            &mut state,
        ).unwrap();
        assert!(res["content"][0]["text"].as_str().unwrap().contains("USER_APPROVAL_NEGATED"));
        assert!(!state.plan_approved);

        let adv = tools::handle_tool_call(
            "workflow_gate",
            json!({ "action": "advance", "target_stage": "Build", "user_confirmed": true, "user_message": "Wait, do not proceed yet" }),
            &mut state,
        ).unwrap();
        assert!(adv["content"][0]["text"].as_str().unwrap().contains("USER_APPROVAL_NEGATED"));
        assert!(!state.plan_approved && state.workflow_stage == "Plan");
    }

    #[test]
    fn test_workflow_gate_approval_flags_and_question_blocks() {
        // Accept plan_approved flag and advance_stage alias
        for args in [
            json!({ "action": "set_stage", "target_stage": "Build", "plan_approved": true }),
            json!({ "action": "advance_stage", "target_stage": "Build", "user_confirmed": true }),
        ] {
            let mut s = ServerState::new();
            s.workflow_stage = "Plan".to_string();
            assert!(tools::handle_tool_call("workflow_gate", args.clone(), &mut s).is_ok(), "args={args}");
            assert_eq!(s.workflow_stage, "Build");
            assert!(s.plan_approved);
        }

        // Reject question responses, choice justifications, and unconfirmed/negative approvals
        for (args, expected) in [
            (json!({ "action": "approve_plan", "user_confirmed": true, "user_message": "A1: Thêm SAF filter\nA2: Đọc header CSV" }), "QUESTION_RESPONSE_NOT_PLAN_APPROVAL"),
            (json!({ "action": "approve_plan", "user_confirmed": true, "justification": "Người dùng đã chọn phương án xử lý lỗi: SAF filter và CSV validation" }), "QUESTION_CHOICE_NOT_PLAN_APPROVAL"),
            (json!({ "action": "approve_plan", "user_confirmed": false }), "USER_APPROVAL_REQUIRED"),
            (json!({ "action": "approve_plan", "user_confirmed": false, "user_message": "No, cancel this plan" }), "USER_APPROVAL_REQUIRED"),
            (json!({ "action": "advance", "target_stage": "Build", "user_confirmed": true, "user_message": "A1: Selected option 1" }), "QUESTION_RESPONSE_NOT_PLAN_APPROVAL"),
        ] {
            let mut s = ServerState::new();
            s.workflow_stage = "Plan".to_string();
            let text = tools::handle_tool_call("workflow_gate", args.clone(), &mut s).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
            assert!(text.contains(expected), "args={args} expected={expected} got={text}");
            assert!(!text.contains("trigger `ask_question`"), "Should not suggest ask_question: {text}");
            assert!(!s.plan_approved && s.workflow_stage == "Plan");
        }
    }

    #[test]
    fn test_task_pipeline_gui_approval_switch_and_session_guards() {
        let mut s = ServerState::new();
        s.workflow_stage = "Plan".to_string();
        tools::handle_tool_call(
            "task_pipeline",
            json!({ "task": "Comments on artifact URI: file:///implementation_plan.md\n\nThe user has approved this document.", "phase": "plan" }),
            &mut s,
        ).unwrap();
        assert_eq!(s.workflow_stage, "Build");
        assert!(s.plan_approved && !s.edit_authorized);

        let mut fresh = ServerState::new();
        tools::handle_tool_call("task_pipeline", json!({"task": "ok check logs", "phase": "plan"}), &mut fresh).unwrap();
        assert!(!fresh.plan_approved && fresh.workflow_stage == "Plan");
        tools::handle_tool_call("task_pipeline", json!({ "task": "Triển khai API thanh toán", "phase": "plan" }), &mut fresh).unwrap();
        assert!(!fresh.plan_approved && fresh.workflow_stage == "Plan");

        let base = std::env::temp_dir().join(format!("ag_pipe_switch_{}", std::process::id()));
        let (repo_a, repo_b) = (base.join("repo_a"), base.join("repo_b"));
        std::fs::create_dir_all(&repo_a).unwrap();
        std::fs::create_dir_all(&repo_b).unwrap();
        let mut sw = ServerState::new();
        sw.update_project_path(&repo_a);
        tools::handle_tool_call("task_pipeline", json!({ "task": "Implement auth handler", "phase": "build", "project_path": repo_b.to_str().unwrap() }), &mut sw).unwrap();
        assert_ne!(sw.workflow_stage, "Context");
        assert!(sw.can_call_tool("project_context", &json!({"operation": "tree"})).is_ok());
        let _ = std::fs::remove_dir_all(&base);

        assert!(ServerState::is_valid_session_id("conv-123_abc"));
        for bad in ["../evil", "a/b", ""] {
            assert!(!ServerState::is_valid_session_id(bad), "bad={bad:?}");
        }
    }

    #[test]
    fn test_approve_plan_cross_workspace_block_preserves_state_and_deferred_queue() {
        let base = std::env::temp_dir().join(format!("ag_ap_pres_{}", std::process::id()));
        let repo_a = base.join("repo_a");
        let repo_b = base.join("repo_b");
        let _ = std::fs::create_dir_all(&repo_a);
        let _ = std::fs::create_dir_all(repo_b.join("src"));
        std::fs::write(repo_b.join("src/lib.rs"), "pub fn x() {}\n").unwrap();

        let mut state = ServerState::new();
        state.workspace_roots = vec![repo_a.to_string_lossy().to_string()];
        state.queue_deferred_authorization(&["src/lib.rs".to_string()]);

        let res = tools::handle_tool_call(
            "workflow_gate",
            json!({"action": "approve_plan", "user_confirmed": false, "user_message": "proceed", "project_path": repo_b.to_str().unwrap()}),
            &mut state,
        ).unwrap();
        assert!(res["content"][0]["text"].as_str().unwrap().contains("CROSS_WORKSPACE_WARNING"));
        assert!(!state.plan_approved);
        assert_eq!(state.deferred_authorized_paths, vec!["src/lib.rs"]);

        let adv = tools::handle_tool_call(
            "workflow_gate",
            json!({"action": "advance", "target_stage": "Build", "user_confirmed": true, "project_path": repo_b.to_str().unwrap(), "relative_paths": ["src/lib.rs"]}),
            &mut state,
        ).unwrap();
        assert!(adv["content"][0]["text"].as_str().unwrap().contains("CROSS_WORKSPACE_WARNING"));
        assert!(!state.plan_approved);
        assert_ne!(state.workflow_stage, "Build");

        state.is_fast_path = true;
        state.clear_deferred_authorized_paths();
        tools::handle_tool_call(
            "workflow_gate",
            json!({"action": "approve_plan", "user_confirmed": true, "project_path": repo_a.to_str().unwrap()}),
            &mut state,
        ).unwrap();
        assert!(state.plan_approved && !state.is_fast_path);

        let _ = std::fs::remove_dir_all(&base);
    }
}
