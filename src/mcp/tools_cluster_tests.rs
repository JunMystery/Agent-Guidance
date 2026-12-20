#[cfg(test)]
mod tests {
    use std::fs;
    use serde_json::json;
    use crate::mcp::state::ServerState;
    use crate::mcp::tools::handle_tool_call;

    #[test]
    fn test_parse_target_spec_variations() {
        use crate::mcp::tools::helpers_spec::TargetPathSpec;

        // 1. Plain relative path
        let s1 = TargetPathSpec::parse("src/lib.rs");
        assert_eq!(s1.clean_path, "src/lib.rs");
        assert_eq!(s1.target_symbol, None);
        assert_eq!(s1.line_range, None);

        // 2. Symbol fragment
        let s2 = TargetPathSpec::parse("src/service.rs#execute");
        assert_eq!(s2.clean_path, "src/service.rs");
        assert_eq!(s2.target_symbol.as_deref(), Some("execute"));
        assert_eq!(s2.line_range, None);

        // 3. Line range
        let s3 = TargetPathSpec::parse("src/service.rs:15-40");
        assert_eq!(s3.clean_path, "src/service.rs");
        assert_eq!(s3.target_symbol, None);
        assert_eq!(s3.line_range, Some((15, 40)));

        // 4. Single line
        let s4 = TargetPathSpec::parse("src/service.rs:25");
        assert_eq!(s4.clean_path, "src/service.rs");
        assert_eq!(s4.line_range, Some((25, 25)));

        // 5. Windows drive letter with symbol
        let s5 = TargetPathSpec::parse(r"C:\workspace\file.rs#run");
        assert_eq!(s5.clean_path, "C:/workspace/file.rs");
        assert_eq!(s5.target_symbol.as_deref(), Some("run"));
        assert_eq!(s5.line_range, None);

        // 6. Windows drive letter with range
        let s6 = TargetPathSpec::parse(r"D:\repo\file.rs:10-30");
        assert_eq!(s6.clean_path, "D:/repo/file.rs");
        assert_eq!(s6.line_range, Some((10, 30)));
    }

    #[test]
    fn test_clustered_read_and_deferred_authorization_flows() {
        let temp_dir = std::env::temp_dir().join(format!("ag_cluster_all_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(temp_dir.join("src")).unwrap();
        fs::write(temp_dir.join("src/math.rs"), "\n\npub fn helper() -> i32 {\n    10\n}\n\npub fn calculate() -> i32 {\n    let a = 1;\n    let b = 2;\n    a + b\n}\n").unwrap();
        fs::write(temp_dir.join("config.yaml"), "line1: a\nline2: b\nline3: c\nline4: d\nline5: target\nline6: target\nline7: g\n").unwrap();
        fs::write(temp_dir.join("src/lib.rs"), "pub fn foo() -> i32 { 1 }\npub fn bar() -> i32 { 2 }\n").unwrap();

        let mut state = ServerState::new();
        state.workspace_roots = vec![temp_dir.to_string_lossy().to_string()];

        // 1. Clustered symbol + line range read
        let c_text = handle_tool_call(
            "project_context",
            json!({ "operation": "read", "relative_paths": ["src/math.rs#calculate", "config.yaml:5-6"] }),
            &mut state,
        ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
        assert!(c_text.contains("Symbol: 'calculate'") && c_text.contains("pub fn calculate") && !c_text.contains("pub fn helper"));
        assert!(c_text.contains("Lines 5-6 of 7") && c_text.contains("line5: target"));

        // 2. Single file read with symbol spec
        let s_text = handle_tool_call(
            "project_context",
            json!({ "operation": "read", "relative_path": "src/lib.rs#bar" }),
            &mut state,
        ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
        assert!(s_text.contains("Target Symbol Extracted: 'bar'") && s_text.contains("pub fn bar") && !s_text.contains("pub fn foo"));

        // 3. Deferred pre-authorization + compound plural warning in Plan stage + approve drain
        state.workflow_stage = "Plan".to_string();
        state.plan_approved = false;
        let d_text = handle_tool_call(
            "project_context",
            json!({ "operation": "read", "relative_paths": ["src/lib.rs", "src/user_services.rs"], "authorize": true }),
            &mut state,
        ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
        assert!(d_text.contains("Deferred Pre-Authorization Queued") && d_text.contains("DOMAIN_COHESION_ADVISORY"));
        assert_eq!(state.deferred_authorized_paths.len(), 2);
        assert_eq!(state.workflow_stage, "Plan");

        let app_text = handle_tool_call(
            "workflow_gate",
            json!({ "action": "approve_plan", "user_confirmed": true, "project_path": temp_dir.to_string_lossy().to_string() }),
            &mut state,
        ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
        assert!(app_text.contains("Batch Pre-Authorization: 2 file(s) processed"));
        assert!(state.deferred_authorized_paths.is_empty() && state.workflow_stage == "Build" && state.plan_approved);

        // 4. Resetting stage to Plan purges deferred queue
        state.deferred_authorized_paths.push("src/stale.rs".to_string());
        let _ = state.set_stage("Plan");
        assert!(state.deferred_authorized_paths.is_empty());

        // 5. Approved Plan auto-advances to Build on authorized clustered read with new file
        state.plan_approved = true;
        let auth_text = handle_tool_call(
            "project_context",
            json!({ "operation": "read", "relative_paths": ["src/lib.rs", "src/new_service.rs"], "authorize": true }),
            &mut state,
        ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
        assert!(auth_text.contains("[NEW FILE - Pending Creation]") && auth_text.contains("Direct Edit Authorization Report"));
        assert!(state.workflow_stage == "Build" && state.edit_authorized);

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
