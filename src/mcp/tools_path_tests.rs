use std::path::Path;
use serde_json::json;
use crate::dashboard::projects_path::normalize_project_path;
use crate::mcp::state::ServerState;
use super::tools::{detect_project_path, handle_tool_call, validate_path};

#[test]
fn test_validate_path_slashes_absolute_and_traversal() {
    let base = Path::new(".");
    for ok_path in ["/Cargo.toml", "\\Cargo.toml", "///Cargo.toml", "src\\main.rs", "/src/main.rs", "\\src\\main.rs", "Cargo.toml"] {
        assert!(validate_path(base, ok_path).is_ok(), "expected ok: {ok_path}");
    }
    let abs_cargo = base.canonicalize().unwrap().join("Cargo.toml");
    let cwd_cargo = std::env::current_dir().unwrap().join("Cargo.toml");
    assert!(validate_path(base, abs_cargo.to_str().unwrap()).is_ok());
    assert!(validate_path(base, cwd_cargo.to_str().unwrap()).is_ok());

    for bad_path in ["../../etc/passwd", "..\\..\\etc\\passwd", "../../../etc/passwd"] {
        assert!(validate_path(base, bad_path).is_err(), "expected err: {bad_path}");
    }
    #[cfg(windows)]
    assert!(validate_path(base, "C:\\Windows\\System32\\cmd.exe").is_err());
    #[cfg(not(windows))]
    {
        assert!(validate_path(base, "/etc/passwd").is_err());
        assert!(validate_path(base, "/tmp/definitely_nonexistent_outside_ag/secret.rs").is_err());
    }

    let mut state = ServerState::new();
    state.plan_approved = true;
    state.set_stage("Build").unwrap();
    let gate_text = handle_tool_call(
        "workflow_gate",
        json!({ "action": "authorize_edit", "project_path": ".", "relative_path": "../../../evil.rs", "justification": "test traversal" }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(gate_text.contains("PATH_TRAVERSAL_PROHIBITED"));
}

#[test]
fn test_normalize_project_path_unix_and_windows() {
    // Windows drive path
    let win = normalize_project_path("c:/projects/app///");
    assert!(win.starts_with("C:"), "Windows drive letter should be uppercased");
    assert!(!win.ends_with('/'), "Trailing slashes should be stripped");
    assert!(!win.ends_with('\\'), "Trailing backslashes should be stripped");

    // Unix style path
    #[cfg(not(windows))]
    {
        let unix = normalize_project_path("/home/user/projects/repo///");
        assert!(!unix.contains('\\'), "Unix path must never contain backslashes");
        assert!(unix.starts_with('/'), "Unix path must preserve root slash");
        assert!(!unix.ends_with('/'), "Trailing slash should be stripped");
    }
}

#[test]
fn test_record_modified_file_leading_slashes() {
    let mut state = ServerState::new();
    state.record_modified_file("/src/service.rs");
    state.record_modified_file("\\src\\repo.rs");
    assert_eq!(state.modified_files, vec!["src/service.rs", "src/repo.rs"]);
    assert_eq!(state.dirty_files, vec!["src/service.rs", "src/repo.rs"]);
}

#[test]
fn test_detect_project_path() {
    let state = ServerState::new();
    // 1. Check explicit path
    let explicit = std::env::current_dir().unwrap();
    let res = detect_project_path(&explicit.to_string_lossy(), &state);
    assert_eq!(res, explicit);

    // 2. Check recorded state.project_path memory
    let mut state_recorded = ServerState::new();
    state_recorded.project_path = Some(explicit.to_string_lossy().to_string());
    let res_recorded = detect_project_path(".", &state_recorded);
    assert_eq!(res_recorded, explicit);

    // 3. Check workspace roots
    let mut state2 = ServerState::new();
    state2.workspace_roots = vec![explicit.to_string_lossy().to_string()];
    let res2 = detect_project_path(".", &state2);
    assert_eq!(res2, explicit);

    // 4. Check that process CWD takes priority over stale global_path_file
    let global_path_file = ServerState::global_project_path_file();
    let parent_dir = explicit.parent().unwrap_or(&explicit);
    let _ = std::fs::write(&global_path_file, parent_dir.to_string_lossy().as_bytes());
    let state_global = ServerState::new();
    let res_global = detect_project_path(".", &state_global);
    assert_eq!(res_global, explicit); // Must return process current_dir (explicit), not global_path_file (parent_dir)
    let _ = std::fs::remove_file(&global_path_file);
}

#[test]
fn test_validate_path_scoped_normalized_and_multi_root_guard() {
    let base = std::env::temp_dir().join(format!("ag_path_norm_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root_a = base.join("root_a");
    let root_b = base.join("root_b");
    std::fs::create_dir_all(root_a.join("src")).unwrap();
    std::fs::create_dir_all(root_b.join("src")).unwrap();
    std::fs::write(root_a.join("src/foo..bar.rs"), "pub fn ok() {}\n").unwrap();

    // Null byte rejected, benign `..` in filename allowed, POSIX normalization returned
    assert!(crate::mcp::tools::validate_path_scoped_normalized(&root_a, "src/bad\0.rs", false).is_err());
    let (full, norm) =
        crate::mcp::tools::validate_path_scoped_normalized(&root_a, "./src\\foo..bar.rs", false)
            .unwrap();
    assert_eq!(norm, "src/foo..bar.rs");
    assert!(full.exists());

    // Multi-root cross-workspace guard accepts 2nd workspace root and new absolute child paths
    let mut state = ServerState::new();
    state.workspace_roots = vec![
        root_a.to_string_lossy().to_string(),
        root_b.to_string_lossy().to_string(),
    ];
    let new_abs_in_b = root_b.join("src/brand_new_file.rs");
    assert!(
        crate::mcp::tools::helpers_path::check_cross_workspace_guard(
            &root_b,
            &[new_abs_in_b.to_string_lossy().to_string()],
            &state,
            false
        )
        .is_none()
    );

    let outside = base.join("outside/evil.rs");
    assert!(
        crate::mcp::tools::helpers_path::check_cross_workspace_guard(
            &root_a,
            &[outside.to_string_lossy().to_string()],
            &state,
            false
        )
        .is_some()
    );

    let _ = std::fs::remove_dir_all(&base);
}
