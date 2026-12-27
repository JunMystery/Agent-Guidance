    use super::*;
    use crate::mcp::state::ServerState;

    #[test]
    fn test_router_resources_schemas_and_annotations() {
        let mut state = ServerState::new();

        // 1. resources/list & resources/read
        let list_val = handle_request("resources/list", None, &mut state).unwrap();
        assert!(list_val["resources"].as_array().unwrap().len() >= 5);

        let ver = handle_request("resources/read", Some(json!({"uri": "standards://version"})), &mut state).unwrap();
        assert_eq!(ver["contents"][0]["mimeType"], "application/json");
        assert!(ver["contents"][0]["text"].as_str().unwrap().contains("Agent Guidance MCP Rust"));

        let prio = handle_request("resources/read", Some(json!({"uri": "agent-guidance://system/priority"})), &mut state).unwrap();
        assert_eq!(prio["contents"][0]["mimeType"], "text/markdown");
        assert!(prio["contents"][0]["text"].as_str().unwrap().contains("Priority Gate Instructions"));
        assert!(handle_request("resources/read", Some(json!({"uri": "agent-guidance-mcp://system/priority"})), &mut state).is_ok());
        assert!(handle_request("resources/read", Some(json!({"uri": "agent-guidance://system/gate"})), &mut state).is_ok());

        // 2. tools/list: array schemas have items & all 6 tools declare MCP annotations
        let tools_val = handle_request("tools/list", None, &mut state).unwrap();
        let tools = tools_val["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 6);
        for tool in tools {
            let name = tool["name"].as_str().unwrap_or("unknown");
            let props = tool["inputSchema"]["properties"].as_object().expect("properties object");
            for (prop_name, prop_val) in props {
                if prop_val.get("type").and_then(|t| t.as_str()) == Some("array") {
                    assert!(
                        prop_val.get("items").is_some(),
                        "Tool '{}' parameter '{}' has type 'array' but is missing 'items'",
                        name, prop_name
                    );
                }
            }
            let ann = tool.get("annotations").and_then(|v| v.as_object())
                .unwrap_or_else(|| panic!("Tool '{}' missing annotations", name));
            assert!(ann.get("title").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty()), "Tool '{}' missing title", name);
            for key in ["readOnlyHint", "destructiveHint", "idempotentHint", "openWorldHint"] {
                assert!(ann.get(key).and_then(|v| v.as_bool()).is_some(), "Tool '{}' missing {}", name, key);
            }
        }
    }

    #[test]
    fn test_router_readonly_and_session_id_traversal_guards() {
        for (method, params, expected) in [
            ("initialize", None, false),
            ("tools/call", Some(json!({ "name": "session_continuity", "arguments": { "operation": "load" } })), false),
            ("tools/call", Some(json!({ "name": "project_context", "arguments": { "operation": "read", "authorize": true } })), false),
            ("tools/call", Some(json!({ "name": "project_context", "arguments": { "operation": "read_and_authorize" } })), false),
            ("tools/call", Some(json!({ "name": "project_context", "arguments": { "operation": "read", "conversation_id": "conv-2" } })), false),
            ("tools/call", Some(json!({ "name": "project_context", "arguments": { "operation": "subgraph_bundle", "pre_authorize": true } })), false),
            ("tools/call", Some(json!({ "name": "project_context", "arguments": { "operation": "architecture" } })), false),
            ("tools/call", Some(json!({ "name": "project_context", "arguments": { "operation": "read" } })), true),
            ("tools/call", Some(json!({ "name": "session_continuity", "arguments": { "operation": "list" } })), true),
        ] {
            assert_eq!(is_read_only_request(method, &params), expected, "method={method} params={params:?}");
        }

        let mut state = ServerState::new();
        let err = handle_request(
            "tools/call",
            Some(json!({ "name": "workflow_gate", "arguments": { "action": "status", "conversation_id": "../../outside" } })),
            &mut state,
        )
        .unwrap_err();
        assert_eq!(err.0, -32602);
        assert!(err.1.contains("Invalid session_id"));
    }

    #[test]
    fn test_conversation_switch_resets_and_persists_state() {
        let temp_dir = std::env::temp_dir().join(format!("ag_conv_switch_persist_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();

        let mut state = ServerState::new();
        state.project_path = Some(temp_dir.to_string_lossy().to_string());
        state.session_id = "conv-alpha".to_string();
        state.priority_gate_pass();
        state.workflow_stage = "Build".to_string();
        state.plan_approved = true;
        state.edit_authorized = true;
        state.record_modified_file("src/a.rs");
        state.push_recent_task("Task Alpha");

        let res_beta = handle_request(
            "tools/call",
            Some(json!({
                "name": "workflow_gate",
                "arguments": { "action": "status", "conversation_id": "conv-beta", "project_path": temp_dir.to_str().unwrap() }
            })),
            &mut state,
        )
        .unwrap();
        assert!(res_beta["content"][0]["text"].as_str().unwrap().contains("Context"));
        assert_eq!(state.session_id, "conv-beta");
        assert_eq!(state.workflow_stage, "Context");
        assert!(!state.priority_gate_passed && !state.plan_approved && !state.edit_authorized);
        assert!(state.modified_files.is_empty() && state.recent_tasks.is_empty());

        let res_alpha = handle_request(
            "tools/call",
            Some(json!({
                "name": "workflow_gate",
                "arguments": { "action": "status", "conversation_id": "conv-alpha", "project_path": temp_dir.to_str().unwrap() }
            })),
            &mut state,
        )
        .unwrap();
        assert!(res_alpha["content"][0]["text"].as_str().unwrap().contains("Build"));
        assert_eq!(state.session_id, "conv-alpha");
        // Zero-Trust: reloading a persisted session from disk resets approval/gate/edit flags.
        assert!(!state.priority_gate_passed && !state.plan_approved && !state.edit_authorized);
        assert_eq!(state.modified_files, vec!["src/a.rs"]);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_pass3_router_and_gate_hardening() {
        let mut state = ServerState::new();
        state.priority_gate_pass();
        state.pending_skill_proposals = vec![("agent-guidance".to_string(), "skills/agent-guidance/SKILL.md".to_string(), 1.0)];
        let err = state.can_call_tool("workflow_gate", &json!({"action": "set_stage", "target_stage": "Build", "user_confirmed": true})).unwrap_err();
        assert!(err.contains("SKILL_PROPOSAL_PENDING"));

        state.pending_skill_proposals.clear();
        state.workflow_stage = "Build".to_string();
        state.plan_approved = true;
        state.edit_authorized = false;
        let res = resources::handle_read(Some(json!({"uri": "agent-guidance://system/edit-allowed"})), &state).unwrap();
        let body: serde_json::Value = serde_json::from_str(res["contents"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["edit_allowed"], json!(false));

        let decoded = crate::mcp::state::uri::parse_file_uri("file:///d%3A/My%20Repo");
        assert!(decoded.contains("My Repo"));

        let get_res = handle_tool_call("guidance", json!({"operation": "get", "topic": "Cargo.toml", "project_path": "."}), &mut state).unwrap();
        assert!(get_res["content"][0]["text"].as_str().unwrap().contains("Skill asset not found"));
    }

    #[test]
    fn test_router_protocol_negotiation_templates_and_tool_gate_is_error() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let mut state = ServerState::new();

        // 1. Negotiate supported protocolVersion, reject invalid sessionId
        let init_ok = handle_request(
            "initialize",
            Some(json!({ "protocolVersion": "2025-03-26", "sessionId": "conv-valid" })),
            &mut state,
        )
        .unwrap();
        assert_eq!(init_ok["protocolVersion"], "2025-03-26");
        assert_eq!(state.session_id, "conv-valid");

        let init_bad = handle_request(
            "initialize",
            Some(json!({ "sessionId": "../../escape" })),
            &mut state,
        )
        .unwrap_err();
        assert_eq!(init_bad.0, -32602);

        // 2. resources/templates/list exposes standards://skill/{name}
        let tpl_res = handle_request("resources/templates/list", None, &mut state).unwrap();
        let templates = tpl_res["resourceTemplates"].as_array().unwrap();
        assert!(templates.iter().any(|t| t["uriTemplate"] == "standards://skill/{name}"));

        // 3. notifications/cancelled sets cancellation flag without -32601
        let flag = Arc::new(AtomicBool::new(false));
        state.set_cancellation(flag.clone());
        let cancel_res = handle_request("notifications/cancelled", Some(json!({"requestId": 1})), &mut state);
        assert!(cancel_res.is_ok());
        assert!(flag.load(Ordering::Relaxed));

        // 4. Empty or unknown tool name returns -32601 BEFORE can_call_tool
        let empty_err = handle_request(
            "tools/call",
            Some(json!({ "name": "", "arguments": {} })),
            &mut state,
        )
        .unwrap_err();
        assert_eq!(empty_err.0, -32601);

        let unknown_err = handle_request(
            "tools/call",
            Some(json!({ "name": "nonexistent_tool", "arguments": {} })),
            &mut state,
        )
        .unwrap_err();
        assert_eq!(unknown_err.0, -32601);

        // 5. Gate denial returns standard MCP isError: true rather than JSON-RPC error
        let gated_res = handle_request(
            "tools/call",
            Some(json!({ "name": "guidance", "arguments": { "operation": "list" } })),
            &mut state,
        )
        .unwrap();
        assert_eq!(gated_res["isError"], json!(true));
        assert!(gated_res["content"][0]["text"].as_str().unwrap().contains("PRIORITY_REQUIRED"));
    }

    #[test]
    fn test_tools_list_schema_is_compact_and_exposes_v221_fields() {
        let list = tools::get_tools_list();
        let serialized = serde_json::to_string(&list).unwrap();
        assert!(
            serialized.len() <= 9_500,
            "tools/list schema must stay <= 9,500 bytes, got {}",
            serialized.len()
        );
        let tools_arr = list["tools"].as_array().unwrap();
        assert_eq!(tools_arr.len(), 6);
        for tool in tools_arr {
            let name = tool["name"].as_str().unwrap();
            let props = tool["inputSchema"]["properties"].as_object().unwrap();
            assert!(
                props.contains_key("conversation_id"),
                "Tool '{name}' missing conversation_id"
            );
            if name == "task_pipeline" {
                assert!(props.contains_key("parent_conversation_id"));
            }
            if name == "workflow_gate" {
                assert!(props.contains_key("verification_command"));
                assert!(props.contains_key("expected_output_keyword"));
                assert!(props.contains_key("auto_advance"));
            }
        }
    }
