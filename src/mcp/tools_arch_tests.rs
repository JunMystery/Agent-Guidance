use super::*;

#[test]
fn test_architecture_operation_persistence_and_expanded_patterns() {
    let temp_dir = std::env::temp_dir().join(format!("arch_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();

    let mut state = ServerState::new();
    // project_context(operation="architecture") succeeds even in Plan stage
    state.set_stage("Plan").unwrap();
    let arch_text = handle_tool_call("project_context", json!({ "operation": "architecture" }), &mut state)
        .unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(arch_text.contains("# Project Architecture Analysis") && arch_text.contains("Pattern:"));

    // Persistence and locking across stage transitions
    handle_tool_call(
        "workflow_gate",
        json!({ "action": "set_architecture", "architecture_pattern": "CLI_Pipeline", "project_path": temp_dir.to_str().unwrap() }),
        &mut state,
    ).unwrap();
    assert_eq!(state.active_architecture_pattern.as_deref(), Some("CLI_Pipeline"));
    assert_eq!(ServerState::load_persisted_architecture(&temp_dir).as_deref(), Some("CLI_Pipeline"));
    assert!(state.set_stage("Plan").is_ok());
    assert_eq!(state.active_architecture_pattern.as_deref(), Some("CLI_Pipeline"));

    // All 6 supported patterns pass authorize_edit
    state.workflow_stage = "Build".to_string();
    state.plan_approved = true;
    for pattern in ["CLI_Pipeline", "Flat_Library", "Clean_Architecture", "Layered_Architecture", "Package_By_Feature", "Orchestrator"] {
        let res = handle_tool_call(
            "workflow_gate",
            json!({
                "action": "authorize_edit",
                "relative_path": "src/main.rs",
                "architecture_pattern": pattern,
                "risk_level": "LOW",
                "justification": "Testing expanded pattern"
            }),
            &mut state,
        ).unwrap();
        let text = res["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("Status: PASSED"), "Pattern {pattern} failed: {text}");
    }

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_detect_deep_architecture_and_ignore_skills() {
    let base = std::env::temp_dir().join(format!("deep_arch_cases_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);

    type ArchCase<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
    let cases: &[ArchCase<'_>] = &[
        (
            "layered",
            &[
                ("app/src/main/java/com/example/service/PingService.kt", "class PingService"),
                ("app/src/main/java/com/example/viewmodel/MainViewModel.kt", "class MainViewModel"),
            ],
            "Layered_Architecture",
        ),
        (
            "clean",
            &[
                ("app/src/main/java/com/example/infra/NetworkClient.kt", "class NetworkClient"),
                ("app/src/main/java/com/example/domain/UserEntity.kt", "class UserEntity"),
            ],
            "Clean_Architecture",
        ),
        (
            "ignore_skills",
            &[
                ("skills/clean-architecture/domain.rs", "pub struct S;"),
                ("src/commands/run.rs", "pub fn run() {}"),
            ],
            "CLI_Pipeline",
        ),
    ];

    for (tag, files, expected) in cases {
        let dir = base.join(tag);
        for (rel, body) in *files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        assert_eq!(detect_project_architecture(&dir), *expected, "case={tag}");
    }

    let _ = std::fs::remove_dir_all(&base);
}
