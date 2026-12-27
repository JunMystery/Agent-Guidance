use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::mcp::state::ServerState;
use crate::mcp::tools::gate_approval::handle_approve_plan;
use crate::mcp::tools::gate_plan_parser::{extract_paths_from_plan_content, find_plan_artifact};

static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);
static BRAIN_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn create_temp_dir() -> PathBuf {
    let id = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("ag_plan_auth_test_{}_{}", std::process::id(), id));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn test_extract_paths_from_markdown_uris_and_skip_rules() {
    let base = create_temp_dir();
    let repo = base.join("app");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("Cargo.toml"), "[package]\n").unwrap();

    // 1. Table + list + file:// URI
    let markdown = format!(
        "# Implementation Plan\n\n## 1. User Review Required / Architecture Design\nSome overview text here with false alarms like `cargo test` and `v2.0.0`.\n\n## 2. Proposed Changes\n### Core Engine\n| File Path | Status | Notes |\n|---|---|---|\n| `src/domain/model.rs` | PASSED | New domain model |\n| `src/entrypoint/handler.rs` | PASSED | Dispatcher |\n\n### Documentation\n- [mcp-surface.md](file://{}/docs/reference/mcp-surface.md): Update documentation\n- `docs/usage.md`: Add examples\n- Ignore `implementation_plan.md` and `https://github.com/org/repo/file.rs`\n",
        base.display()
    );
    assert_eq!(
        extract_paths_from_plan_content(&markdown, &base),
        vec!["src/domain/model.rs", "src/entrypoint/handler.rs", "docs/reference/mcp-surface.md", "docs/usage.md"]
    );

    // 2. Windows file:// URI and line/query anchors
    let win_md = "## Proposed Changes\n- [main.rs](file:///d:/Git/Agent-Guidance/src/main.rs#L10-L25)\n- `src/mcp/tools/gate.rs?foo=bar#L5`\n";
    assert_eq!(
        extract_paths_from_plan_content(win_md, Path::new("d:/Git/Agent-Guidance")),
        vec!["src/main.rs", "src/mcp/tools/gate.rs"]
    );

    // 3. Code blocks, excluded sections, prose JS tokens, boundary strip, UTF-8 safety
    let skip_md = "# Implementation Plan\n\n## Proposed Changes\nWe use `next.js`, `vue.js`, and `node.js` in prose, plus `Cargo.toml`.\n- `src/components/Button.tsx`\n- src/views/Dashboard.vue: Plain path under Proposed Changes\n- `scripts/deploy.ps1`\n- `d:/ag_plan_auth_other/src/should_not_strip.rs`\n\n```rust\nlet fake = \"`src/fake_from_codeblock.rs`\";\n```\n\n## Verification Plan\n- Run tests in `src/verify_only.rs`\n\n## Out of Scope\n- `src/out_of_scope.rs`\n";
    let paths = extract_paths_from_plan_content(skip_md, &repo);
    for keep in ["Cargo.toml", "src/components/Button.tsx", "src/views/Dashboard.vue", "scripts/deploy.ps1", "d:/ag_plan_auth_other/src/should_not_strip.rs"] {
        assert!(paths.contains(&keep.to_string()), "missing {keep} in {paths:?}");
    }
    for skip in ["next.js", "vue.js", "node.js", "src/fake_from_codeblock.rs", "src/verify_only.rs", "src/out_of_scope.rs"] {
        assert!(!paths.contains(&skip.to_string()), "unexpected {skip} in {paths:?}");
    }
    assert_eq!(
        extract_paths_from_plan_content("## Proposed Changes\n- `d:/ag_plan_auth_other/src/keep.rs`\n", Path::new("d:/ag_plan_auth")),
        vec!["d:/ag_plan_auth_other/src/keep.rs"]
    );
    assert_eq!(
        extract_paths_from_plan_content("## Proposed Changes\n- `src/tài_liệu_tiếng_việt.md`\n", Path::new("d:/Dự án rất dài hơn path")),
        vec!["src/tài_liệu_tiếng_việt.md"]
    );

    // 4. Invalid AGY_CONVERSATION_ID with traversal ignored
    let brain_dir = base.join("brain_sec");
    fs::create_dir_all(&brain_dir).unwrap();
    fs::write(base.join("implementation_plan.md"), "# Secret").unwrap();
    {
        let _guard = BRAIN_ENV_LOCK.lock().unwrap();
        unsafe {
            std::env::set_var("AGY_BRAIN_DIR", &brain_dir);
            std::env::set_var("AGY_CONVERSATION_ID", "..");
        }
        assert!(find_plan_artifact(&repo, None, None).is_none());
        unsafe {
            std::env::remove_var("AGY_CONVERSATION_ID");
            std::env::remove_var("AGY_BRAIN_DIR");
        }
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_approve_plan_auto_auth_dedup_and_modularity_guard() {
    let temp = create_temp_dir();
    let proj = &temp;

    // 1. End-to-end discovery + auto-auth
    fs::write(proj.join("implementation_plan.md"), "# Plan\n## Critical Challenge & Trade-offs\n- Keep clean boundary\n## Cross-Feature Impact\n- Review domain and adapter callers\n## Edge Cases & Failure Modes\n- Guard empty fields and repository errors.\n## Proposed Changes\n| File Path | Description |\n|---|---|\n| `src/domain/user.rs` | Domain entity |\n| `src/adapter/repo.rs` | Repository implementation |\n## Checklist\n- [ ] Implement user entity and repo\n").unwrap();
    let mut state = ServerState::new();
    let res = handle_approve_plan(&json!({ "justification": "Implement domain and repository" }), &mut state, true, None, proj);
    assert!(res.contains("PASSED") && res.contains("Plan Approved: true") && res.contains("Plan Artifact Auto-Auth: 2 file(s) automatically discovered") && res.contains("src/domain/user.rs") && res.contains("src/adapter/repo.rs"));
    assert!(state.edit_authorized && state.workflow_stage == "Build");

    // 2. Multi-tier deduplication
    fs::write(proj.join("implementation_plan.md"), "## Critical Challenge & Trade-offs\n- Deduplicate paths\n## Cross-Feature Impact\n- Check callers\n## Edge Cases & Failure Modes\n- Deduplicate repeated paths safely.\n## Proposed Changes\n- `src/main.rs`: Entrypoint\n- `src/domain/user.rs`: Model\n## Checklist\n- [ ] Update entrypoint and model\n").unwrap();
    let mut s_dedup = ServerState::new();
    s_dedup.queue_deferred_authorization(&["src/lib.rs".to_string()]);
    let r_dedup = handle_approve_plan(&json!({ "relative_paths": ["src/main.rs"], "justification": "Multi-tier deduplication test" }), &mut s_dedup, true, None, proj);
    assert!(r_dedup.contains("Batch Pre-Authorization: 3 file(s) processed") && r_dedup.contains("Plan Artifact Auto-Auth: 1 file(s) automatically discovered") && r_dedup.contains("src/main.rs") && r_dedup.contains("src/lib.rs") && r_dedup.contains("src/domain/user.rs"));

    // 3. Modularity guard advisory
    fs::write(proj.join("implementation_plan.md"), "## Critical Challenge & Trade-offs\n- Avoid vague service bag\n## Cross-Feature Impact\n- Check shared dependents\n## Edge Cases & Failure Modes\n- Reject empty module inputs.\n## Proposed Changes\n| File | Action |\n|---|---|\n| `src/shared_services.rs` | Compound plural anti-pattern |\n## Checklist\n- [ ] Create shared module\n").unwrap();
    let mut s_mod = ServerState::new();
    let r_mod = handle_approve_plan(&json!({ "justification": "Test compound plural guard" }), &mut s_mod, true, None, proj);
    assert!(r_mod.contains("PASSED") && r_mod.contains("DOMAIN_COHESION_ADVISORY") && r_mod.contains("shared_services.rs"));

    let _ = fs::remove_dir_all(&temp);
}
