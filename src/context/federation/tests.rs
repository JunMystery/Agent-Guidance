use super::*;
use std::fs;
use std::path::PathBuf;

fn temp_monorepo_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "ag_test_federation_{}_{}_{}",
        name,
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn test_auto_discover_cargo_and_package_json_workspaces() {
    let root = temp_monorepo_dir("ws_both");
    fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = [\n    \"crates/core\",\n    \"crates/cli\",\n]\n").unwrap();
    fs::create_dir_all(root.join("crates/core")).unwrap();
    fs::create_dir_all(root.join("crates/cli")).unwrap();
    let cargo_names: Vec<String> = auto_discover_workspaces(&root).into_iter().map(|p| p.name).collect();
    assert_eq!(cargo_names.len(), 2);
    assert!(cargo_names.contains(&"core".to_string()) && cargo_names.contains(&"cli".to_string()));
    let _ = fs::remove_dir_all(&root);

    let npm_root = temp_monorepo_dir("npm_ws");
    fs::write(npm_root.join("package.json"), "{\n  \"name\": \"root\",\n  \"workspaces\": [\"packages/ui\", \"packages/api\"]\n}").unwrap();
    fs::create_dir_all(npm_root.join("packages/ui")).unwrap();
    fs::create_dir_all(npm_root.join("packages/api")).unwrap();
    let npm_names: Vec<String> = auto_discover_workspaces(&npm_root).into_iter().map(|p| p.name).collect();
    assert_eq!(npm_names.len(), 2);
    assert!(npm_names.contains(&"ui".to_string()) && npm_names.contains(&"api".to_string()));
    let _ = fs::remove_dir_all(&npm_root);
}
