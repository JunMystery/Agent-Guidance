use std::fs;
use super::snapshots::*;

#[test]
fn test_snapshot_lifecycle_lru_and_clear() {
    let base = std::env::temp_dir().join(format!("snap_test_life_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let temp_dir = base.join("basic");
    let lru_dir = base.join("lru");
    fs::create_dir_all(temp_dir.join("src")).unwrap();
    fs::create_dir_all(&lru_dir).unwrap();

    // Create, prevent overwrite, and restore
    let file_rel = "src/example.rs";
    let file_full = temp_dir.join(file_rel);
    fs::write(&file_full, "original content").unwrap();
    assert!(create_file_snapshot(&temp_dir, file_rel, "session_test_1").unwrap());
    fs::write(&file_full, "modified corrupted content").unwrap();
    assert!(!create_file_snapshot(&temp_dir, file_rel, "session_test_1").unwrap());
    assert_eq!(restore_session_snapshots(&temp_dir, "session_test_1").unwrap().len(), 1);
    assert_eq!(fs::read_to_string(&file_full).unwrap(), "original content");

    // LRU cap + clear_all
    let snapshots_base = lru_dir.join(".agent-context").join("snapshots");
    for i in 1..=25 {
        let sess_dir = snapshots_base.join(format!("session_{:02}", i));
        fs::create_dir_all(&sess_dir).unwrap();
        fs::write(sess_dir.join("sample.rs"), format!("// session {}", i)).unwrap();
    }
    assert_eq!(cleanup_stale_snapshots(&lru_dir, 365, 20), 5);
    let remaining = fs::read_dir(&snapshots_base)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .count();
    assert_eq!(remaining, 20);
    clear_all_snapshots(&lru_dir).unwrap();
    assert!(!snapshots_base.exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_create_file_snapshot_rejects_external_and_traversal_paths() {
    let base = std::env::temp_dir().join(format!("snap_sec_{}", std::process::id()));
    let repo = base.join("repo");
    let ext = base.join("external");
    let _ = fs::create_dir_all(&repo);
    let _ = fs::create_dir_all(&ext);
    let ext_file = ext.join("secret.rs");
    fs::write(&ext_file, "secret").unwrap();

    assert!(!create_file_snapshot(&repo, ext_file.to_str().unwrap(), "sess_1").unwrap());
    assert!(!create_file_snapshot(&repo, "../external/secret.rs", "sess_1").unwrap());
    assert!(!get_session_snapshot_dir(&repo, "sess_1").exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_readonly_snapshot_ops_no_gitignore_mutation_and_exact_gitignore_match() {
    let temp_dir = std::env::temp_dir().join(format!("snap_ro_git_{}", std::process::id()));
    let _ = fs::remove_dir_all(&temp_dir);
    fs::create_dir_all(&temp_dir).unwrap();
    let gitignore = temp_dir.join(".gitignore");
    fs::write(&gitignore, ".agent-context-old/\n").unwrap();

    // Read-only snapshot lookup/restore must NOT mutate .gitignore
    let _ = get_session_snapshot_dir(&temp_dir, "sess_ro");
    let restored = restore_session_snapshots(&temp_dir, "sess_ro").unwrap();
    assert!(restored.is_empty());
    assert_eq!(fs::read_to_string(&gitignore).unwrap(), ".agent-context-old/\n");

    // Prefix ".agent-context-old/" must NOT prevent adding exact ".agent-context/"
    crate::mcp::impact::ensure_agent_context_gitignored(&temp_dir);
    let updated = fs::read_to_string(&gitignore).unwrap();
    assert!(updated.lines().any(|l| l.trim() == ".agent-context/"), "Got: {}", updated);

    let _ = fs::remove_dir_all(&temp_dir);
}
