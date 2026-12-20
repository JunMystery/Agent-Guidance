//! Unit tests for multi-project cross-referencing and virtual monorepo cascade.

use super::*;
use std::path::PathBuf;
use crate::context::db::CodeGraphDb;

#[test]
fn test_multi_project_resolve_discover_and_cascade_search() {
    let linked_fake = vec![LinkedProject { name: "core-lib".into(), root_path: PathBuf::from("/fake/core-lib") }];
    let (p, sub) = resolve_cross_project_path("linked:core-lib/src/utils.rs", &linked_fake).unwrap();
    assert_eq!((p.name.as_str(), sub), ("core-lib", "src/utils.rs"));
    assert!(resolve_cross_project_path("core-lib/src/utils.rs", &linked_fake).is_some());
    assert!(resolve_cross_project_path("linked:unknown/src/lib.rs", &linked_fake).is_none());

    let temp_dir = std::env::temp_dir().join(format!("test_multi_proj_all_{}_{:?}", std::process::id(), std::thread::current().id()));
    let primary = temp_dir.join("primary");
    let secondary = temp_dir.join("secondary");
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(primary.join(".agent-context")).unwrap();
    std::fs::create_dir_all(secondary.join(".agent-context")).unwrap();

    std::fs::write(
        primary.join(".agent-context").join("linked_projects.json"),
        serde_json::json!([{ "name": "second", "path": "../secondary" }]).to_string(),
    ).unwrap();
    let discovered = discover_linked_projects(&primary);
    assert_eq!(discovered.iter().find(|p| p.name == "second").expect("second discovered").root_path, secondary.canonicalize().unwrap());

    let db = CodeGraphDb::open(&secondary.join(".agent-context").join("code_graph.db")).unwrap();
    db.upsert_file("src/api.rs", "dummy_hash", 100, 1000).unwrap();
    db.insert_symbol("src/api.rs::function::fetch_remote_data::L25", "fetch_remote_data", "function", "src/api.rs", None, 25, 40, Some("pub fn fetch_remote_data()")).unwrap();
    db.upsert_file("src/handler.rs", "dummy_hash2", 100, 1000).unwrap();
    db.insert_chunk("src/handler.rs", 1, 15, "dummy_hash2", "pub async fn handle_webhook_request(payload: String) -> Result<()>").unwrap();
    drop(db);

    let linked = vec![LinkedProject { name: "secondary-service".into(), root_path: secondary.canonicalize().unwrap() }];
    let syms = search_linked_symbols(&linked, "fetch_remote", 5);
    assert_eq!(syms.len(), 1);
    assert_eq!((syms[0].0.as_str(), syms[0].1.as_str(), syms[0].2.as_str(), syms[0].3), ("secondary-service", "src/api.rs", "fetch_remote_data", 25));

    let hits = search_linked_content(&linked, "handle_webhook_request", 5);
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].0.as_str(), hits[0].1.as_str(), hits[0].2), ("secondary-service", "src/handler.rs", 1));
    assert!(hits[0].4.contains("handle_webhook_request"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_discover_linked_projects_from_env() {
    let temp_dir = std::env::temp_dir().join(format!("test_multi_proj_env_{}_{:?}", std::process::id(), std::thread::current().id()));
    let primary = temp_dir.join("primary");
    let external = temp_dir.join("external_lib");

    let _ = std::fs::remove_dir_all(&temp_dir);
    let _ = std::fs::create_dir_all(&primary);
    let _ = std::fs::create_dir_all(&external);

    unsafe {
        std::env::set_var("AGENT_GUIDANCE_LINKED_PROJECTS", external.to_str().unwrap());
    }

    let discovered = discover_linked_projects(&primary);
    assert!(discovered.iter().any(|p| p.root_path == external.canonicalize().unwrap()));

    unsafe {
        std::env::remove_var("AGENT_GUIDANCE_LINKED_PROJECTS");
    }
    let _ = std::fs::remove_dir_all(&temp_dir);
}
