use super::*;

fn seed_agent_guidance_skill(dir: &std::path::Path) {
    let skill_dir = dir.join(".agents").join("skills").join("agent-guidance");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: agent-guidance\ndescription: Core system standards check.\n---\n# Agent Guidance\nFollow standards.\n",
    )
    .unwrap();
}

fn create_manual_skill_project(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ag_manual_skill_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ctx_dir = dir.join(".agent-context");
    std::fs::create_dir_all(&ctx_dir).unwrap();
    std::fs::write(ctx_dir.join("tool_rules.toml"), "auto_select_skills = false\n").unwrap();
    seed_agent_guidance_skill(&dir);
    dir
}

#[test]
fn test_select_skills_manual_mode_flows() {
    let manual_proj = create_manual_skill_project("manual");
    let proj = manual_proj.to_str().unwrap();

    // 1. Flow with pending proposals
    let mut s = ServerState::new();
    s.plan_approved = true;
    s.set_stage("Build").unwrap();
    s.pending_skill_proposals = vec![
        ("agent-guidance".to_string(), "skills/agent-guidance/SKILL.md".to_string(), 0.95),
        ("test-skill".to_string(), "skills/test-skill/SKILL.md".to_string(), 0.80),
    ];
    let blocked = handle_tool_call("select_skills", json!({ "skills": ["agent-guidance"], "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(blocked.contains("USER_CONFIRMATION_REQUIRED"));

    let skip_blocked = handle_tool_call("select_skills", json!({ "skills": [], "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(skip_blocked.contains("USER_CONFIRMATION_REQUIRED") && !s.pending_skill_proposals.is_empty());

    let ok_text = handle_tool_call("select_skills", json!({ "skills": ["agent-guidance"], "user_confirmed": true, "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(ok_text.contains("# Skill Selection Confirmed") && ok_text.contains("agent-guidance") && s.pending_skill_proposals.is_empty());

    let empty_text = handle_tool_call("select_skills", json!({ "skills": [], "project_path": proj }), &mut s)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(empty_text.contains("No skills selected"));

    // 2. Confirming skill via user_message must NOT approve code plan
    let mut s_msg = ServerState::new();
    s_msg.workflow_stage = "Plan".to_string();
    s_msg.pending_skill_proposals = vec![("agent-guidance".to_string(), "skills/agent-guidance/SKILL.md".to_string(), 1.1)];
    let msg_text = handle_tool_call("select_skills", json!({ "skills": ["agent-guidance"], "user_message": "ok", "project_path": proj }), &mut s_msg)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(msg_text.contains("Skill Selection Confirmed") && !s_msg.plan_approved);

    // 3. Direct fallback when proposals are empty
    let mut s_fb = ServerState::new();
    let fb_blk = handle_tool_call("select_skills", json!({ "skills": ["android-clean-architecture"], "project_path": proj }), &mut s_fb)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(fb_blk.contains("USER_CONFIRMATION_REQUIRED") && fb_blk.contains("ask_question"));

    for extra in [
        json!({ "skills": ["android-clean-architecture"], "user_confirmed": true, "project_path": proj }),
        json!({ "skills": ["android-clean-architecture"], "autonomous": true, "project_path": proj }),
        json!({ "skills": ["android-clean-architecture: Modern Clean Architecture (Score: 0.95)"], "user_confirmed": true, "project_path": proj }),
    ] {
        let t = handle_tool_call("select_skills", extra.clone(), &mut s_fb)
            .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
        assert!(t.contains("Skill Selection Confirmed") && t.contains("android-clean-architecture [Embedded Catalog]"), "args={extra}");
    }

    let _ = std::fs::remove_dir_all(&manual_proj);
}

#[test]
fn test_select_skills_auto_select_enabled_by_default() {
    let tmp = std::env::temp_dir().join(format!("ag_auto_skill_default_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    seed_agent_guidance_skill(&tmp);

    let mut state = ServerState::new();
    state.pending_skill_proposals = vec![(
        "agent-guidance".to_string(),
        "skills/agent-guidance/SKILL.md".to_string(),
        1.2,
    )];

    let res = handle_tool_call(
        "select_skills",
        json!({ "skills": ["agent-guidance"], "project_path": tmp.to_str().unwrap() }),
        &mut state,
    )
    .unwrap();
    let text = res["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Skill Selection Confirmed"));
    assert!(!text.contains("USER_CONFIRMATION_REQUIRED"));
    assert!(state.pending_skill_proposals.is_empty());

    let _ = std::fs::remove_dir_all(&tmp);
}
