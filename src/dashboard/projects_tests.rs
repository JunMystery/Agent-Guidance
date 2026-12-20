//! Unit tests for dashboard projects tracking, status detection, and pruning.

use super::*;
use crate::dashboard::test_support::unique_temp_dir;
use rusqlite::Connection;

#[test]
fn test_normalize_find_root_and_temp_path_rules() {
    let p1 = normalize_project_path("e:/Github/Agent-Guidance-Rust");
    let p2 = normalize_project_path("E:\\Github\\Agent-Guidance-Rust");
    let p3 = normalize_project_path("e:\\Github\\Agent-Guidance-Rust\\");
    assert_eq!(p1, p2);
    assert_eq!(p2, p3);
    assert!(p1.starts_with("E:"));

    let cwd = std::env::current_dir().unwrap();
    let norm_cwd = normalize_project_path(&cwd.to_string_lossy());
    assert_eq!(normalize_project_path("."), norm_cwd);
    assert_eq!(normalize_project_path("src"), norm_cwd);

    if let Some(home) = dirs::home_dir() {
        assert!(is_temp_project_path(&format!("{}/", home.to_string_lossy())));
        assert!(is_temp_project_path(&format!("{}\\", home.to_string_lossy())));
    }

    let temp_dir = unique_temp_dir("ctx_roots");
    let proj_root = temp_dir.join("my_app");
    let deep_sub = proj_root.join("src").join("dashboard_src").join("js");
    std::fs::create_dir_all(proj_root.join(".agent-context")).unwrap();
    std::fs::create_dir_all(&deep_sub).unwrap();
    assert_eq!(find_project_root(&deep_sub), proj_root);
    assert_eq!(normalize_project_path(deep_sub.to_str().unwrap()), normalize_project_path(proj_root.to_str().unwrap()));

    let outer = temp_dir.join("outer");
    let repo = outer.join("repo");
    let repo_src = repo.join("src");
    std::fs::create_dir_all(outer.join(".agent-context")).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join(".agent-context")).unwrap();
    std::fs::create_dir_all(&repo_src).unwrap();
    assert_eq!(find_project_root(&repo_src), repo);
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_tracked_projects_list_consolidate_and_prune() {
    let temp_dir = unique_temp_dir("proj_lifecycle");
    let proj_root = temp_dir.join("web_project");
    let sub1 = proj_root.join("src").join("dashboard_src");
    let sub2 = sub1.join("js");
    std::fs::create_dir_all(proj_root.join(".agent-context")).unwrap();
    std::fs::create_dir_all(&sub2).unwrap();

    let db_path = temp_dir.join("usage.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE tracked_projects (
            project_path TEXT PRIMARY KEY,
            project_name TEXT NOT NULL,
            first_seen INTEGER NOT NULL,
            last_active INTEGER NOT NULL,
            total_calls INTEGER DEFAULT 0,
            total_tokens_saved INTEGER DEFAULT 0
        )",
    ).unwrap();
    let fake_proj_str = "C:/fake/path/that/does/not/exist_prune";
    conn.execute(
        "INSERT INTO tracked_projects (project_path, project_name, first_seen, last_active, total_calls, total_tokens_saved)
         VALUES (?1, 'web_project', 1000, 2000, 5, 500),
                (?2, 'dashboard_src', 1100, 2500, 3, 300),
                (?3, 'js', 1200, 3000, 2, 200),
                (?4, 'MissingProj', 1000, 1500, 2, 200)",
        [proj_root.to_str().unwrap(), sub1.to_str().unwrap(), sub2.to_str().unwrap(), fake_proj_str],
    ).unwrap();
    drop(conn);

    let norm_root = normalize_project_path(proj_root.to_str().unwrap());
    let norm_fake = normalize_project_path(fake_proj_str);
    let list = list_tracked_projects(&db_path).unwrap();
    let active_matches: Vec<_> = list.iter().filter(|p| p.path == norm_root).collect();
    assert_eq!(active_matches.len(), 1);
    assert_eq!((active_matches[0].status.as_str(), active_matches[0].name.as_str(), active_matches[0].total_calls, active_matches[0].tokens_saved, active_matches[0].last_active), ("active", "web_project", 10, 1000, 3000));
    assert_eq!(list.iter().find(|p| p.path == fake_proj_str || p.path == norm_fake).expect("Missing project found").status, "missing");

    let pruned = prune_missing_projects(&db_path).unwrap();
    assert_eq!(pruned, 3, "1 missing project + 2 consolidated subfolder rows");
    let after = list_tracked_projects(&db_path).unwrap();
    assert!(!after.iter().any(|p| p.path.contains("dashboard_src")));
    assert!(!after.iter().any(|p| p.path == fake_proj_str));
    assert!(after.iter().any(|p| p.path == norm_root));

    let _ = std::fs::remove_dir_all(&temp_dir);
}
