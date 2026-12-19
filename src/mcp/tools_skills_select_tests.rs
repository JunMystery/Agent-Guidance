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
fn test_select_skills_flow() {
    let manual_proj = create_manual_skill_project("flow");
    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();

    state.pending_skill_proposals = vec![
        (
            "agent-guidance".to_string(),
            "skills/agent-guidance/SKILL.md".to_string(),
            0.95,
        ),
        (
            "test-skill".to_string(),
            "skills/test-skill/SKILL.md".to_string(),
            0.80,
        ),
    ];

    // 1. Unconfirmed selection while auto_select_skills=false and proposals exist is BLOCKED
    let blocked_res = handle_tool_call(
        "select_skills",
        json!({ "skills": ["agent-guidance"], "project_path": manual_proj.to_str().unwrap() }),
        &mut state,
    );
    assert!(blocked_res.is_ok());
    let blocked_text = blocked_res.unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(blocked_text.contains("USER_CONFIRMATION_REQUIRED"));

    // 2. Confirmed selection succeeds
    let res = handle_tool_call(
        "select_skills",
        json!({ "skills": ["agent-guidance"], "user_confirmed": true, "project_path": manual_proj.to_str().unwrap() }),
        &mut state,
    );
    assert!(res.is_ok());
    let text = res.unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.contains("# Skill Selection Confirmed"));
    assert!(text.contains("agent-guidance"));

    // 3. State cleared after selection
    assert!(state.pending_skill_proposals.is_empty());

    // 4. Select with empty array when no proposals remain
    let empty_res = handle_tool_call("select_skills", json!({ "skills": [], "project_path": manual_proj.to_str().unwrap() }), &mut state);
    assert!(empty_res.is_ok());
    let empty_text = empty_res.unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(empty_text.contains("No skills selected"));

    let _ = std::fs::remove_dir_all(&manual_proj);
}

#[test]
fn test_select_skills_direct_fallback_when_proposals_empty() {
    let manual_proj = create_manual_skill_project("fallback");
    let mut state = ServerState::new();
    // proposals is empty
    assert!(state.pending_skill_proposals.is_empty());

    // 1. Unconfirmed selection when auto_select_skills=false is strictly BLOCKED
    let blocked_res = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["android-clean-architecture"],
            "project_path": manual_proj.to_str().unwrap()
        }),
        &mut state,
    );
    assert!(blocked_res.is_ok());
    let blocked_text = blocked_res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(blocked_text.contains("USER_CONFIRMATION_REQUIRED"));
    assert!(blocked_text.contains("ask_question"));

    // 2. Confirmed selection succeeds
    let res = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["android-clean-architecture"],
            "user_confirmed": true,
            "project_path": manual_proj.to_str().unwrap()
        }),
        &mut state,
    );
    assert!(res.is_ok());
    let text = res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text.contains("Skill Selection Confirmed"));
    assert!(text.contains("android-clean-architecture [Embedded Catalog]"));

    // 3. Autonomous subagent execution succeeds
    let auto_res = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["android-clean-architecture"],
            "autonomous": true,
            "project_path": manual_proj.to_str().unwrap()
        }),
        &mut state,
    );
    assert!(auto_res.is_ok());
    let auto_text = auto_res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(auto_text.contains("Skill Selection Confirmed"));

    // 4. Formatted proposal string with description and score succeeds
    let fmt_res = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["android-clean-architecture: Modern Clean Architecture (Score: 0.95)"],
            "user_confirmed": true,
            "project_path": manual_proj.to_str().unwrap()
        }),
        &mut state,
    );
    assert!(fmt_res.is_ok());
    let fmt_text = fmt_res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(fmt_text.contains("Skill Selection Confirmed"));
    assert!(fmt_text.contains("android-clean-architecture [Embedded Catalog]"));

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

#[test]
fn test_select_skills_user_message_does_not_approve_plan_and_blocks_skip_with_proposals() {
    let manual_proj = create_manual_skill_project("usermsg");
    let mut state = ServerState::new();
    state.workflow_stage = "Plan".to_string();
    state.plan_approved = false;
    state.pending_skill_proposals = vec![(
        "agent-guidance".to_string(),
        "skills/agent-guidance/SKILL.md".to_string(),
        1.1,
    )];

    // Passing empty skills without user_confirmed while auto_select_skills=false and proposals exist must be blocked
    let skip_blocked = handle_tool_call(
        "select_skills",
        json!({ "skills": [], "project_path": manual_proj.to_str().unwrap() }),
        &mut state,
    )
    .unwrap();
    let skip_text = skip_blocked["content"][0]["text"].as_str().unwrap();
    assert!(skip_text.contains("USER_CONFIRMATION_REQUIRED"));
    assert!(!state.pending_skill_proposals.is_empty());

    // Confirming skill via user_message must NOT auto-approve the code implementation plan
    let ok_res = handle_tool_call(
        "select_skills",
        json!({ "skills": ["agent-guidance"], "user_message": "ok", "project_path": manual_proj.to_str().unwrap() }),
        &mut state,
    )
    .unwrap();
    assert!(ok_res["content"][0]["text"].as_str().unwrap().contains("Skill Selection Confirmed"));
    assert!(!state.plan_approved);

    let _ = std::fs::remove_dir_all(&manual_proj);
}
