use super::*;
use crate::mcp::tools::handle_tool_call;
use serde_json::json;

#[test]
fn test_clean_skill_identifier() {
    for (input, expected) in [
        ("agent-guidance", "agent-guidance"),
        ("agent-guidance (e:\\Github\\skills\\agent-guidance\\SKILL.md)", "agent-guidance"),
        ("`android-clean-architecture`", "android-clean-architecture"),
        ("**android-clean-architecture**: Modern Architecture", "android-clean-architecture"),
        ("android-clean-architecture: Guidance for clean architecture (Score: 0.95)", "android-clean-architecture"),
        ("android-clean-architecture - Modern Clean Architecture guidance", "android-clean-architecture"),
        ("skill-comply - Visualize whether skills, rules, and agent definitions are actually followed", "skill-comply"),
        ("'skill-scout' - Search existing local, marketplace, GitHub, and web skill sources", "skill-scout"),
        ("docker-patterns – Docker and Docker Compose patterns", "docker-patterns"),
        (".agents/skills/agent-guidance/SKILL.md", "agent-guidance"),
        ("- agent-guidance [Local Workspace] (Score: 0.95)", "agent-guidance"),
        ("1. android-clean-architecture [Embedded] (Score: 0.88)", "android-clean-architecture"),
        ("file:///repo/.agents/skills/security-audit/SKILL.md", "security-audit"),
        ("(Recommended) plankton-code-quality - Write-time code quality", "plankton-code-quality"),
        ("[Recommended] plankton-code-quality", "plankton-code-quality"),
        ("Recommended: plankton-code-quality", "plankton-code-quality"),
        ("\u{2022} rust-async", "rust-async"),
        ("\u{2022}   (Recommended) my-skill - desc", "my-skill"),
        ("  - * \u{2022}  `clean-code` : description", "clean-code"),
    ] {
        assert_eq!(clean_skill_identifier(input), expected, "input={input:?}");
    }
}

#[test]
fn test_select_skill_singular_alias_and_logging() {
    let temp_dir = std::env::temp_dir().join(format!("select_skill_test_{}", std::process::id()));
    let skill_dir = temp_dir.join(".agents").join("skills").join("custom-audit");
    let _ = std::fs::create_dir_all(&skill_dir);
    let skill_file = skill_dir.join("SKILL.md");
    std::fs::write(
        &skill_file,
        "---\nname: custom-audit\ndescription: Custom audit rules\n---\n# Custom Audit\nFollow security policies.",
    ).unwrap();

    let mut state = ServerState::new();
    state.update_project_path(&temp_dir);

    let res = handle_tool_call(
        "select_skill",
        json!({
            "skill": "custom-audit",
            "project_path": temp_dir.to_str().unwrap(),
            "user_confirmed": true
        }),
        &mut state,
    );
    assert!(res.is_ok(), "select_skill failed: {:?}", res);
    let text = res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text.contains("### Skill: custom-audit"));

    let res2 = handle_tool_call(
        "select_skills",
        json!({
            "skills": [format!("custom-audit ({})", skill_file.display())],
            "project_path": temp_dir.to_str().unwrap(),
            "user_confirmed": true
        }),
        &mut state,
    );
    assert!(res2.is_ok(), "select_skills with formatted path failed: {:?}", res2);
    let text2 = res2.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text2.contains("### Skill: custom-audit"));

    // Test string boolean confirmation
    let res3 = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["custom-audit"],
            "project_path": temp_dir.to_str().unwrap(),
            "user_confirmed": "true"
        }),
        &mut state,
    );
    assert!(res3.is_ok(), "select_skills with string boolean failed: {:?}", res3);
    let text3 = res3.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text3.contains("### Skill: custom-audit"));

    // Test name alias
    let res_name = handle_tool_call(
        "select_skill",
        json!({
            "name": "custom-audit",
            "project_path": temp_dir.to_str().unwrap(),
            "user_confirmed": true
        }),
        &mut state,
    );
    assert!(res_name.is_ok(), "select_skill with name alias failed: {:?}", res_name);

    // Verify stats query top_skills records custom-audit (flush async logger first)
    crate::mcp::db::logger::flush_usage_logs();
    let db_path = crate::mcp::db::get_db_path();
    let stats = crate::dashboard::stats_query::query_usage_stats(&db_path, None, "past_24h").expect("query stats");
    let top = stats["top_skills"].as_array().expect("top skills array");
    assert!(top.iter().any(|s| s["skill_id"] == "custom-audit"), "Top skills must record custom-audit: {:?}", top);

    // Test skip choices like "None"
    let res4 = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["None"],
            "project_path": temp_dir.to_str().unwrap(),
            "user_confirmed": true
        }),
        &mut state,
    );
    assert!(res4.is_ok(), "select_skills with None failed: {:?}", res4);
    let text4 = res4.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text4.contains("No skills selected"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_select_skills_unconfirmed_proposal_structure() {
    let manual_proj = std::env::temp_dir().join(format!("ag_skill_prop_struct_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&manual_proj);
    let ctx_dir = manual_proj.join(".agent-context");
    std::fs::create_dir_all(&ctx_dir).unwrap();
    std::fs::write(ctx_dir.join("tool_rules.toml"), "auto_select_skills = false\n").unwrap();

    let mut state = ServerState::new();
    state.pending_skill_proposals = vec![
        ("agent-guidance".to_string(), "agent-guidance/SKILL.md".to_string(), 1.5),
    ];

    let res = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["agent-guidance"],
            "project_path": manual_proj.to_str().unwrap()
        }),
        &mut state,
    );
    let _ = std::fs::remove_dir_all(&manual_proj);
    assert!(res.is_ok());
    let text = res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text.contains("USER_CONFIRMATION_REQUIRED"));
    assert!(text.contains("\"is_multi_select\": true"));
    assert!(text.contains("(Recommended) agent-guidance - "));
    assert!(!text.contains("Score:"));
    assert!(!text.contains("agent-guidance ("));
}

#[test]
fn test_unicode_char_boundary_safety() {
    use crate::mcp::tools::helpers::{truncate_bytes_safe, truncate_chars};

    // 1. Em-dash ('—') is 3 bytes (0xE2 0x80 0x94)
    let s_dash = "Readiness checklist for homelab—VLAN and network";
    let trunc_chars = truncate_chars(s_dash, 35);
    assert!(trunc_chars.len() <= s_dash.len());
    let em_dash_pos = s_dash.find('—').unwrap();
    let safe_byte = truncate_bytes_safe(s_dash, em_dash_pos + 1);
    assert_eq!(safe_byte.len(), em_dash_pos);

    // 2. Vietnamese multi-byte text ('ệ' at byte 59..62) truncates cleanly without panic
    let vn_task = "Thiết kế game Android 2D Roguelike Landscape, lập docs 4 level";
    for max_bytes in [0, 1, 5, 59, 60, 61, 62, vn_task.len()] {
        let sliced = truncate_bytes_safe(vn_task, max_bytes);
        assert!(sliced.len() <= max_bytes && std::str::from_utf8(sliced.as_bytes()).is_ok());
    }
    assert!(truncate_chars(vn_task, 20).chars().count() <= 23);
}

#[test]
fn test_guidance_search_no_skill_when_no_action_matches() {
    let mut state = ServerState::new();
    let res = handle_tool_call(
        "guidance",
        json!({
            "operation": "search",
            "query": "Sửa lại đề xuất của 'select_skill' nếu không có skill nào liên quan đến action thì hoàn toàn không gợi ý lên, tránh làm phiền user."
        }),
        &mut state,
    );
    assert!(res.is_ok(), "guidance search failed: {:?}", res);
    let text = res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text.contains("Matches Found: 0"), "Expected 0 matches, got: {}", text);
    assert!(!text.contains("SKILL_PROPOSAL"), "Should not contain SKILL_PROPOSAL: {}", text);
    assert!(!text.contains("ask_question"), "Should not ask question when no skills match: {}", text);
    assert!(state.pending_skill_proposals.is_empty(), "pending_skill_proposals should be empty");
}

#[test]
fn test_select_skills_rejects_non_markdown_and_counts_single_call() {
    let temp_dir = std::env::temp_dir().join(format!("select_skill_sec_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let _ = std::fs::create_dir_all(&temp_dir);
    std::fs::write(temp_dir.join("Cargo.toml"), "[package]\nname = \"secret\"\n").unwrap();

    let mut state = ServerState::new();
    let res = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["Cargo.toml"],
            "project_path": temp_dir.to_str().unwrap(),
            "user_confirmed": true
        }),
        &mut state,
    )
    .unwrap();
    let text = res["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Skills not found"), "Expected Cargo.toml rejection, got: {}", text);
    assert!(!text.contains("name = \"secret\""));
    assert_eq!(state.tool_calls, 1);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_resolver_prefers_local_override_and_rejects_empty_or_substring() {
    let temp_dir = std::env::temp_dir().join(format!("ag_res_ov_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let override_dir = temp_dir.join(".agents").join("skills").join("rust-patterns");
    std::fs::create_dir_all(&override_dir).unwrap();
    std::fs::write(
        override_dir.join("SKILL.md"),
        "---\nname: rust-patterns\ndescription: >\n  Workspace local Rust override\n---\n# Local Rust Override\n",
    )
    .unwrap();

    let all_skills = load_all_skills(&temp_dir);
    let proposals = vec![(
        "rust-patterns".to_string(),
        "rust-patterns/SKILL.md".to_string(),
        1.0,
    )];

    let (name, content, tag) = resolve_skill("rust-patterns", &proposals, &all_skills, &temp_dir).unwrap();
    assert_eq!(name, "rust-patterns");
    assert_eq!(tag, " [Local Workspace]");
    assert!(content.contains("Local Rust Override"));

    // Empty / "(Recommended)" must return None
    assert!(resolve_skill("", &proposals, &all_skills, &temp_dir).is_none());
    assert!(resolve_skill("(Recommended)", &proposals, &all_skills, &temp_dir).is_none());

    // Substring "rust" must NOT match "rust-async"
    let rust_async_only = vec![crate::catalog::store::SkillItem {
        name: "rust-async".to_string(),
        relative_path: "skills/rust-async/SKILL.md".to_string(),
        source: crate::catalog::store::SkillSource::Embedded,
        content: "# Rust Async".to_string(),
    }];
    assert!(resolve_skill("rust", &[], &rust_async_only, &temp_dir).is_none());

    // Block scalar description parsed cleanly
    let usage = crate::mcp::tools::skills_gate::extract_short_usage(
        "rust-patterns",
        "rust-patterns/SKILL.md",
        &temp_dir,
    );
    assert_eq!(usage, "Workspace local Rust override");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_select_skills_not_found_output_stage_next_step_and_raw_tokens() {
    let temp_dir = std::env::temp_dir().join(format!("ag_sel_nf_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let skill_dir = temp_dir.join(".agents").join("skills").join("long-local-skill");
    std::fs::create_dir_all(&skill_dir).unwrap();
    let long_body = format!(
        "---\nname: long-local-skill\ndescription: Long skill\n---\n# Section One\n{}\n\n# Section Two\n{}\n\n# Section Three\n{}",
        "alpha ".repeat(80),
        "beta ".repeat(80),
        "gamma ".repeat(80)
    );
    std::fs::write(skill_dir.join("SKILL.md"), &long_body).unwrap();

    let mut state = ServerState::new();
    state.workflow_stage = "Build".to_string();
    let missing_slug = "nonexistent-skill-no-log-999";
    let res = handle_tool_call(
        "select_skills",
        json!({
            "skills": [missing_slug],
            "project_path": temp_dir.to_str().unwrap(),
            "user_confirmed": true
        }),
        &mut state,
    )
    .unwrap();
    let text = res["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Skill Selection (0 Loaded)"));
    assert!(!text.contains("Skill Selection Confirmed (0)"));
    assert!(text.contains("Skills not found"));
    assert!(text.contains("authorize_edit"));

    let db_path = crate::mcp::db::get_db_path();
    if let Ok(conn) = rusqlite::Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM skill_loads WHERE skill_id = ?1",
                rusqlite::params![missing_slug],
                |r| r.get(0),
            )
            .unwrap_or(0);
        assert_eq!(count, 0, "not_found skill must not be recorded in skill_loads");
    }
    let freqs = crate::ml::skill_analytics::get_project_skill_frequencies(&temp_dir);
    assert!(!freqs.contains_key(missing_slug));

    // Raw token baseline measured BEFORE slicing
    let res_ok = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["long-local-skill"],
            "project_path": temp_dir.to_str().unwrap(),
            "task": "Section One alpha",
            "user_confirmed": true
        }),
        &mut state,
    )
    .unwrap();
    let out_text = res_ok["content"][0]["text"].as_str().unwrap();
    let out_tokens = crate::optimizer::compressor::estimate_tokens(out_text, false) as u64;
    let raw_tokens = crate::optimizer::compressor::estimate_tokens(&long_body, false) as u64;
    assert!(state.tokens_original >= raw_tokens.max(out_tokens));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
#[ignore = "slow 13-query embedding eval; run with --ignored"]
fn test_skill_proposal_precision_and_recall_end_to_end() {
    crate::ml::embeddings::cache::warmup_cache();
    let temp_dir = std::env::temp_dir().join(format!("ag_skill_prop_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(temp_dir.join("src")).unwrap();
    std::fs::write(temp_dir.join("Cargo.toml"), "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n").unwrap();
    std::fs::write(temp_dir.join("src/main.rs"), "fn main() {}\n").unwrap();

    let run_query = |query: &str| -> (String, Vec<String>) {
        let mut state = ServerState::new();
        let res = handle_tool_call(
            "guidance",
            json!({
                "operation": "search",
                "project_path": temp_dir.to_str().unwrap(),
                "query": query
            }),
            &mut state,
        )
        .expect("guidance search should succeed");
        let text = res["content"][0]["text"].as_str().unwrap().to_string();
        let props: Vec<String> = state
            .pending_skill_proposals
            .iter()
            .map(|(n, _, s)| format!("{}:{:.3}", n, s))
            .collect();
        println!("QUERY='{}' -> proposals={:?}\n{}", query, props, text);
        (text, props)
    };

    for noisy in [
        "Fix skill proposal",
        "Bump version to 2.0.7 and update changelog",
        "/goal Fix skill proposal",
        "Fix typo in README",
    ] {
        let (text, props) = run_query(noisy);
        assert!(
            text.contains("Matches Found: 0"),
            "Expected 0 matches for '{}', got props {:?}:\n{}",
            noisy,
            props,
            text
        );
        assert!(!text.contains("SKILL_PROPOSAL"), "Unexpected SKILL_PROPOSAL for '{}': {}", noisy, text);
        assert!(!text.contains("SKILL_AUTO_SELECT"), "Unexpected SKILL_AUTO_SELECT for '{}': {}", noisy, text);
        assert!(props.is_empty(), "Expected empty pending_skill_proposals for '{}': {:?}", noisy, props);
    }

    let (sql_text, sql_props) = run_query("fix sql injection in database queries");
    assert!(
        !sql_props.is_empty() && (sql_text.contains("SKILL_AUTO_SELECT") || sql_text.contains("SKILL_PROPOSAL")),
        "Expected SQL proposal, got:\n{}",
        sql_text
    );
    assert!(
        !sql_text.contains("sql-injection-prevention-cheat-sheet - Skill guidance"),
        "Plain-markdown skill should use heading summary instead of generic 'Skill guidance':\n{}",
        sql_text
    );

    for domain in [
        "android compose app architecture",
        "godot game design roguelite",
        "optimize rust async code",
        "design responsive dashboard layout with dark mode",
        "build login page with form validation",
        "Can you add JWT authentication middleware?",
        "fix ui",
    ] {
        let (text, props) = run_query(domain);
        assert!(
            !props.is_empty() && (text.contains("SKILL_AUTO_SELECT") || text.contains("SKILL_PROPOSAL")),
            "Expected relevant skill proposal for '{}', got:\n{}",
            domain,
            text
        );
    }

    let (jwt_text, jwt_props) = run_query("implement JWT authentication middleware");
    assert!(
        !jwt_props.is_empty() && (jwt_text.contains("SKILL_AUTO_SELECT") || jwt_text.contains("SKILL_PROPOSAL")),
        "Expected relevant skill proposal for 'implement JWT authentication middleware', got:\n{}",
        jwt_text
    );
    assert!(
        !jwt_props
            .iter()
            .any(|p| p.starts_with("quarkus-security") || p.starts_with("springboot-security")),
        "Java framework security skills should not be proposed on a Rust repo: {:?}",
        jwt_props
    );

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_select_skills_enforces_total_2400_token_budget() {
    let temp_dir = std::env::temp_dir().join(format!("ag_skill_budget_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let body = format!(
        "---\nname: s\ndescription: Skill rules\n---\n# Rules\n## Core\n{}\n",
        "Always validate auth inputs and enforce error boundaries cleanly. ".repeat(55)
    );
    for name in ["big-a", "big-b", "big-c", "big-d"] {
        let dir = temp_dir.join(".agents").join("skills").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), body.replace("name: s", &format!("name: {name}"))).unwrap();
    }
    let mut state = ServerState::new();
    let res = handle_tool_call(
        "select_skills",
        json!({
            "skills": ["big-a", "big-b", "big-c", "big-d"],
            "task": "validate auth inputs",
            "project_path": temp_dir.to_str().unwrap(),
            "user_confirmed": true
        }),
        &mut state,
    ).unwrap();
    let text = res["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Skills skipped (exceeded 2400 total token budget"), "got:\n{text}");
    assert!(text.contains("big-d"), "expected big-d listed as skipped:\n{text}");
    assert!(text.contains("guidance(operation=\"get\""), "missing full-read hint:\n{text}");
    let _ = std::fs::remove_dir_all(&temp_dir);
}
