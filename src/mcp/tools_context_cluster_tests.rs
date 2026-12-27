use super::*;

#[test]
fn test_context_cluster_read_alias_traversal_empty_and_limits() {
    let mut state = ServerState::new();
    let text = handle_tool_call(
        "project_context",
        json!({ "operation": "read", "project_path": ".", "relative_paths": ["Cargo.toml", "src/main.rs"] }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text.contains("# Multi-File Clustered Context (2 file(s)") && text.contains("File: `Cargo.toml`") && text.contains("File: `src/main.rs`") && text.contains("[package]"));
    assert!(text.contains("L1: "), "cluster_read should default line_numbers=true: {text}");
    assert!(text.contains("One-Turn Edit Authorization") && text.contains("workflow_gate(action=\"authorize_edit\""));

    let no_nums = handle_tool_call(
        "project_context",
        json!({ "operation": "read", "project_path": ".", "relative_paths": ["Cargo.toml"], "line_numbers": false }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!no_nums.contains("L1: "), "explicit line_numbers=false must opt out: {no_nums}");

    let alias_text = handle_tool_call(
        "project_context",
        json!({ "operation": "cluster_read", "project_path": ".", "relative_paths": ["Cargo.toml", "../../../etc/shadow"] }),
        &mut state,
    ).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(alias_text.contains("# Multi-File Clustered Context (2 file(s)") && alias_text.contains("PATH_TRAVERSAL_PROHIBITED") && alias_text.contains("File: `Cargo.toml`"));

    let base = std::env::temp_dir().join(format!("cluster_h13_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    let linked = base.join("linked_lib");
    std::fs::create_dir_all(repo.join(".agent-context")).unwrap();
    std::fs::create_dir_all(linked.join("src")).unwrap();
    std::fs::write(repo.join("empty.rs"), "").unwrap();
    for i in 1..=9 {
        std::fs::write(repo.join(format!("f{i}.rs")), format!("pub fn f{i}() {{}}\n")).unwrap();
    }
    let big_lock: String = (1..=450).map(|i| format!("pkg_{i} = \"1.0.0\"")).collect::<Vec<_>>().join("\n");
    std::fs::write(repo.join("Cargo.lock"), big_lock).unwrap();
    std::fs::write(linked.join("src/util.rs"), "pub fn linked_util() -> i32 { 42 }\n").unwrap();
    std::fs::write(
        repo.join(".agent-context/linked_projects.json"),
        serde_json::to_string(&vec![serde_json::json!({ "name": "linked_lib", "path": linked.to_string_lossy() })]).unwrap(),
    ).unwrap();

    let empty_text = handle_tool_call("project_context", json!({ "operation": "read", "project_path": repo.to_str().unwrap(), "relative_paths": ["empty.rs:1-10"] }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(empty_text.contains("Empty file, 0 lines"));

    let over_text = handle_tool_call("project_context", json!({ "operation": "read", "project_path": repo.to_str().unwrap(), "relative_paths": ["f1.rs", "f2.rs", "f3.rs", "f4.rs", "f5.rs", "f6.rs", "f7.rs", "f8.rs", "f9.rs"] }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(over_text.contains("Cluster Limit Exceeded") && over_text.contains("f9.rs"));

    let mix_text = handle_tool_call("project_context", json!({ "operation": "read", "project_path": repo.to_str().unwrap(), "relative_paths": ["Cargo.lock", "linked:linked_lib/src/util.rs"] }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(mix_text.contains("Exempt file capped at 400 of 450 lines") && !mix_text.contains("pkg_440") && mix_text.contains("pub fn linked_util()"));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_context_cluster_read_large_file_skeleton_and_big_symbol() {
    let tmp_dir = std::env::temp_dir().join(format!("cluster_large_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let content = (1..=420).map(|i| format!("fn test_fn_{i}() {{ println!(\"{i}\"); }}")).collect::<Vec<_>>().join("\n");
    std::fs::write(tmp_dir.join("large.rs"), &content).unwrap();

    let mut lines = vec!["pub fn big_fn(x: i32) -> i32 {".to_string()];
    for i in 1..=448 {
        lines.push(format!("    let item_{i} = x + {i};"));
    }
    lines.push("    item_448\n}".to_string());
    std::fs::write(tmp_dir.join("big.rs"), lines.join("\n")).unwrap();

    let mut state = ServerState::new();
    let skel = handle_tool_call("project_context", json!({ "operation": "read", "project_path": tmp_dir.to_str().unwrap(), "relative_paths": ["large.rs"] }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(
        skel.contains("AST Structural Skeleton")
            || skel.contains("Token Read Cap")
            || skel.contains("Output capped at 12 KB")
            || skel.contains("Output capped at 16 KB"),
        "got: {skel}"
    );

    let sym = handle_tool_call("project_context", json!({ "operation": "read", "project_path": tmp_dir.to_str().unwrap(), "relative_paths": ["big.rs#big_fn"] }), &mut state).unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(sym.contains("item_448") && !sym.contains("Symbol capped at"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
