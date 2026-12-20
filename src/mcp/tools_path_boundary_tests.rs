use std::fs;
use std::path::{Path, PathBuf};
use crate::dashboard::projects_container::is_generic_container_dir;
use crate::dashboard::projects_path::find_project_root;
use crate::mcp::state::ServerState;
use crate::mcp::tools::detect_project_path;

fn temp_boundary_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "ag_test_boundary_{}_{}_{}",
        name,
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn test_generic_container_dir_and_multi_git_heuristic() {
    for p in ["/home/user/Git", "/home/user/Projects", "C:\\Users\\dev\\workspace", "/var/repos"] {
        assert!(is_generic_container_dir(Path::new(p)), "expected container: {p}");
    }
    assert!(!is_generic_container_dir(Path::new("/home/user/Git/my-repo")));

    let container = temp_boundary_dir("multi_repo_container");
    fs::create_dir_all(container.join("repo_a").join(".git")).unwrap();
    fs::create_dir_all(container.join("repo_b").join(".git")).unwrap();
    assert!(is_generic_container_dir(&container));
    let _ = fs::remove_dir_all(&container);
}

#[test]
fn test_container_climb_prevention_empty_project_and_submodule() {
    let base = temp_boundary_dir("container_git");
    let container = base.join("Git");
    fs::create_dir_all(container.join(".agent-context")).unwrap();

    let empty_proj = container.join("virdi-gateway");
    fs::create_dir_all(&empty_proj).unwrap();
    assert_eq!(find_project_root(&empty_proj), empty_proj, "Must NOT climb to container even with .agent-context");
    assert_eq!(detect_project_path(&empty_proj.to_string_lossy(), &ServerState::new()), empty_proj, "Must preserve explicit empty project");

    let real_repo = container.join("real-repo");
    let subfolder = real_repo.join("src").join("controllers");
    fs::create_dir_all(&subfolder).unwrap();
    fs::create_dir_all(real_repo.join(".git")).unwrap();
    assert_eq!(find_project_root(&subfolder), real_repo, "Subfolder inside git repo must find repo root");

    let _ = fs::remove_dir_all(&base);
}
