use super::*;

#[test]
fn test_guidance_get_workflow_topic_and_unknown_op() {
    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();

    let tmp_dir = std::env::temp_dir().join(format!("test_guidance_get_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let skill_dir = tmp_dir.join(".agents").join("skills").join("custom");
    std::fs::create_dir_all(&skill_dir).unwrap();
    let skill_file = skill_dir.join("SKILL.md");
    std::fs::write(&skill_file, "---\nname: custom\n---\n# Custom Skill Content").unwrap();

    let get_local = handle_tool_call(
        "guidance",
        json!({ "operation": "get", "project_path": tmp_dir.to_str().unwrap(), "identifier": skill_file.to_string_lossy().to_string() }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(get_local.contains("Custom Skill Content"));
    let _ = std::fs::remove_dir_all(tmp_dir);

    let get_topic = handle_tool_call("guidance", json!({ "operation": "get", "topic": "agent-guidance" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!get_topic.contains("Skill asset not found"));

    let wf_id = handle_tool_call("guidance", json!({ "operation": "workflow", "identifier": "code" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!((wf_id.contains("code") || wf_id.contains("Code") || wf_id.contains("Build")) && !wf_id.contains("# Dev Workflow Guidance: [code]\n\nRecommended Flow: Context -> Plan -> Ask/Revise -> Build -> Test/Recheck -> Fix -> Document"));

    let wf_topic = handle_tool_call("guidance", json!({ "operation": "workflow", "topic": "code" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!wf_topic.contains("# Dev Workflow Guidance: [plan]"));

    let err = handle_tool_call("guidance", json!({ "operation": "does_not_exist" }), &mut state).unwrap_err();
    assert!(err.0 == -32602 && err.1.contains("Invalid guidance operation") && err.1.contains("analytics"));
    assert_eq!(handle_tool_call("guidance", json!({ "operation": "workflow", "identifier": "../secret" }), &mut state).unwrap_err().0, -32602);

    let list_text = handle_tool_call("guidance", json!({ "operation": "list", "topic": "rust", "limit": 2 }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(list_text.contains("Registered Skills Catalog") && list_text.lines().filter(|l| l.starts_with("- ")).count() <= 2);

    assert_eq!(crate::mcp::tools::pipeline_fast_path::infer_or_normalize_phase(Some("plan"), "Fix the explanation bug"), "plan");
    assert_eq!(crate::mcp::tools::pipeline_fast_path::infer_or_normalize_phase(None, "Fix the explanation bug"), "fix");
    let items = vec![
        (0.95f32, crate::catalog::store::SkillItem { name: "alpha-skill".to_string(), relative_path: "alpha-skill/SKILL.md".to_string(), source: crate::catalog::store::SkillSource::Embedded, content: "# Alpha".to_string() }),
        (0.95f32, crate::catalog::store::SkillItem { name: "beta-skill".to_string(), relative_path: "beta-skill/SKILL.md".to_string(), source: crate::catalog::store::SkillSource::Embedded, content: "# Beta".to_string() }),
    ];
    let tiered = crate::mcp::tools::guidance_search_stages::tier_skill_results(items, &["beta-skill".to_string(), "alpha-skill".to_string()], 6);
    assert_eq!((tiered[0].1.name.as_str(), tiered[1].1.name.as_str()), ("beta-skill", "alpha-skill"));
}

#[test]
fn test_guidance_precode_and_verify_checklist() {
    let temp_dir = std::env::temp_dir().join(format!("precode_kotlin_test_{}", std::process::id()));
    let kt_dir = temp_dir.join("app").join("src").join("main").join("java").join("com").join("example");
    let _ = std::fs::create_dir_all(&kt_dir);
    std::fs::write(kt_dir.join("MainActivity.kt"), "class MainActivity").unwrap();

    let mut state = ServerState::new();
    state.update_project_path(&temp_dir);
    let kt_text = handle_tool_call("guidance", json!({ "operation": "precode", "query": "android kotlin UI", "project_path": temp_dir.to_str().unwrap() }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(kt_text.contains("Primary Language: Kotlin/Java") && kt_text.contains("Dispatchers.IO/Default") && kt_text.contains("StateFlow/LiveData lifecycles"));
    let _ = std::fs::remove_dir_all(&temp_dir);

    state.active_architecture_pattern = Some("CLI_Pipeline".to_string());
    let rust_text = handle_tool_call("guidance", json!({ "operation": "precode", "query": "rust" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(rust_text.contains("Domain Cohesion & Adaptive Quality Thresholds") && rust_text.contains("CLI_Pipeline") && rust_text.contains("cargo clippy"));

    let ts_text = handle_tool_call("guidance", json!({ "operation": "precode", "files": ["src/components/Dashboard.tsx"], "framework": "React", "project_path": "." }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(ts_text.contains("Primary Language: TypeScript/JavaScript") && ts_text.contains("eslint"));

    state.plan_approved = true;
    state.set_stage("Test_Recheck").unwrap();
    let v_text = handle_tool_call("guidance", json!({ "operation": "verify" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(v_text.contains("Anti-Hallucination Post-Code Verification Checklist") && v_text.contains("User Requirement Alignment"));
    let check_text = handle_tool_call("workflow_gate", json!({ "action": "check" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(check_text.contains("ANTI-HALLUCINATION ENFORCER ACTIVE"));
}

#[test]
fn test_guidance_reindex_skills_operation() {
    let temp_dir = std::env::temp_dir().join(format!("reindex_skills_test_{}", std::process::id()));
    let skill_dir = temp_dir.join(".agents").join("skills").join("my-custom-skill");
    let _ = std::fs::create_dir_all(&skill_dir);
    let skill_file = skill_dir.join("SKILL.md");
    std::fs::write(
        &skill_file,
        "---\nname: my-custom-skill\ndescription: A test custom skill\n---\n# My Custom Skill\n## When to Activate\n- Trigger when testing reindex\n",
    ).unwrap();

    let mut state = ServerState::new();
    let res = handle_tool_call(
        "guidance",
        json!({
            "operation": "reindex_skills",
            "project_path": temp_dir.to_str().unwrap()
        }),
        &mut state,
    );
    assert!(res.is_ok());
    let text = res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text.contains("Skill Semantic Index Refreshed"));
    assert!(text.contains("Catalog Fingerprint:"));
    assert!(text.contains("reindexed with rich semantic passages"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_guidance_search_bypass_slash_intent_and_format() {
    let mut state = ServerState::new();

    // Informational query bypasses proposals
    let qa = handle_tool_call("guidance", json!({ "operation": "search", "query": "Làm thế nào để index skill vào bin sau khi edit trên HTML?" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(qa.contains("Informational Query Detected") && qa.contains("Bypassing skill proposals") && !qa.contains("SKILL_PROPOSAL: MANDATORY USER INTERACTION REQUIRED") && state.pending_skill_proposals.is_empty());

    // Slash command alone bypasses proposals; /generative_ui prohibits ask_question even with files/tech_stack
    let slash = handle_tool_call("guidance", json!({ "operation": "search", "query": "/generative_ui" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(slash.contains("Slash Command Detected: /generative_ui") && slash.contains("Bypassing skill proposals") && state.pending_skill_proposals.is_empty());

    let genui = handle_tool_call("guidance", json!({ "operation": "search", "query": "/generative-ui", "files": ["src/App.tsx"], "tech_stack": "react" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(genui.contains("Slash Command Detected: /generative_ui") && genui.contains("Calling `ask_question` is STRICTLY PROHIBITED"));

    // Context source note deduplicates active_task case-insensitively
    state.active_task = Some("Implement Auth Middleware".to_string());
    state.push_recent_task("Implement Auth Middleware");
    state.push_recent_task("Optimize query latency");
    let ctx_text = handle_tool_call("guidance", json!({ "operation": "search", "query": "implement auth middleware" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!ctx_text.contains("Active: Implement Auth Middleware"));

    // Pure formatter check for word-boundary "ui" note (avoids extra embedding calls)
    let out = crate::mcp::tools::guidance_format::format_search_output(
        "build guide require suite", None,
        &["- rust-patterns [Embedded] (Score: 0.90)".to_string()],
        &["(Recommended) rust-patterns - Rust patterns".to_string()],
        "TestEngine", true,
    ).unwrap();
    assert!(!out.contains("Generative UI Protocol") && out.contains("SKILL_AUTO_SELECT"));

    let out_ui = crate::mcp::tools::guidance_format::format_search_output(
        "build web ui", None,
        &["- frontend-design [Embedded] (Score: 0.90)".to_string()],
        &["(Recommended) frontend-design - UI design".to_string()],
        "TestEngine", false,
    ).unwrap();
    assert!(out_ui.contains("Generative UI Protocol") && out_ui.contains("SKILL_PROPOSAL"));
}

#[test]
fn test_guidance_search_manual_proposal_and_auto_select_mentioned() {
    let base = std::env::temp_dir().join(format!("ag_guidance_modes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let manual_proj = base.join("manual");
    std::fs::create_dir_all(manual_proj.join(".agent-context")).unwrap();
    std::fs::write(manual_proj.join(".agent-context/tool_rules.toml"), "auto_select_skills = false\n").unwrap();

    let auto_proj = base.join("auto");
    let skill_dir = auto_proj.join(".agents/skills/agent-guidance");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(skill_dir.join("SKILL.md"), "---\nname: agent-guidance\ndescription: Core system standards check.\n---\n# Agent Guidance\n").unwrap();

    let mut state = ServerState::new();
    let m_text = handle_tool_call(
        "guidance",
        json!({ "operation": "search", "project_path": manual_proj.to_str().unwrap(), "workflow": "android compose app architecture", "files": ["ui/screens/HomeScreen.kt"], "max_results": 2 }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(m_text.contains("SKILL_PROPOSAL: MANDATORY USER INTERACTION REQUIRED") && m_text.contains("ask_question") && m_text.contains("is_multi_select") && m_text.contains("user_confirmed=true") && m_text.contains("select_skills(skills=[], user_confirmed=true)"));
    assert!(!state.pending_skill_proposals.is_empty() && state.pending_skill_proposals.len() <= 2);

    let a_text = handle_tool_call(
        "guidance",
        json!({ "operation": "search", "project_path": auto_proj.to_str().unwrap(), "query": "Dùng agent-guidance để kiểm tra quy chuẩn" }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(a_text.contains("SKILL_AUTO_SELECT: Auto Skill Selection is ON") && a_text.contains("do NOT prompt the user with `ask_question`") && a_text.contains("(Recommended) agent-guidance"));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_task_pipeline_compacted_output_omits_json_template_and_duplicate_rules() {
    let temp_dir = std::env::temp_dir().join(format!("ag_pipeline_compact_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    std::fs::write(temp_dir.join("src/auth.rs"), "pub fn verify_token() -> bool { true }\n").unwrap();

    let mut state = ServerState::new();
    let res = handle_tool_call(
        "task_pipeline",
        json!({
            "task": "Refactor auth module and compact mcp output",
            "phase": "plan",
            "project_path": temp_dir.to_str().unwrap()
        }),
        &mut state,
    )
    .unwrap();
    let text = res["content"][0]["text"].as_str().unwrap();
    assert!(!text.contains("ask_question({"));
    assert!(!text.contains("CRITICAL MULTILINGUAL MANDATE"));
    assert!(!text.contains("[Rule:task_pipeline"));
    assert!(
        text.matches("-> NEXT STEP:").count() <= 1,
        "Expected at most one next-step directive, got:\n{text}"
    );
    let toks = crate::optimizer::compressor::estimate_tokens(text, false);
    // Inline auto-loading embeds up to 2 sliced skills (<= 800 tok each) to save a select_skills round-trip.
    let budget = if text.contains("Auto-Loaded Skills") { 2400 } else { 1200 };
    assert!(toks < budget, "Expected task_pipeline anomaly guardrail < {} tokens, got {}", budget, toks);

    let _ = std::fs::remove_dir_all(&temp_dir);
}
