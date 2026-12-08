//! Unit tests for project-adaptive quality calibration, config overrides, and topology inference.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::context::ast::AstLanguage;
use crate::context::db::CodeGraphDb;

use super::calibration::calibrate_from_db;
use super::config::glob_match;
use super::topology::{detect_real_top_dirs, infer_split_recommendation, parent_dir_uses_plural_convention};
use super::{classify_file_role, resolve_file_thresholds, resolve_project_quality_profile, resolve_read_budget, FileRole};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ag_quality_{}_{}_{}", label, std::process::id(), seq));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn seed_db_with_files(db: &CodeGraphDb, files: &[(&str, usize, usize)]) {
    let now = 1_700_000_000i64;
    for (idx, (path, file_loc, fn_loc)) in files.iter().enumerate() {
        db.conn
            .execute(
                "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![path, format!("h{}", idx), (*file_loc as i64) * 36, now, now],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, language) VALUES (?1, ?2, 'function', ?3, 1, ?4, 'rust')",
                rusqlite::params![format!("sym_{}", idx), format!("fn_{}", idx), path, *fn_loc as i64],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, language) VALUES (?1, ?2, 'struct', ?3, 1, ?4, 'rust')",
                rusqlite::params![format!("mod_{}", idx), format!("Struct_{}", idx), path, *file_loc as i64],
            )
            .unwrap();
    }
}

#[test]
fn test_calibration_from_db_clamping_and_percentiles() {
    let dir_small = unique_temp_dir("cal_small");
    let db_small = CodeGraphDb::open_for_project(&dir_small).unwrap();
    let small_files: Vec<(&str, usize, usize)> = (0..12)
        .map(|i| match i {
            0 => ("src/a0.rs", 120, 20),
            1 => ("src/a1.rs", 130, 22),
            2 => ("src/a2.rs", 140, 24),
            3 => ("src/a3.rs", 145, 25),
            4 => ("src/a4.rs", 150, 26),
            5 => ("src/a5.rs", 155, 28),
            6 => ("src/a6.rs", 160, 30),
            7 => ("src/a7.rs", 165, 32),
            8 => ("src/a8.rs", 170, 34),
            9 => ("src/a9.rs", 175, 36),
            10 => ("src/a10.rs", 180, 38),
            _ => ("src/a11.rs", 185, 40),
        })
        .collect();
    seed_db_with_files(&db_small, &small_files);
    let res_small = calibrate_from_db(Some(&db_small));
    assert!(res_small.calibrated);
    assert_eq!(res_small.soft_file_loc, 220, "Small repo should clamp to min 220");
    assert_eq!(res_small.max_fn_loc, 45, "Small functions should clamp to min 45");
    drop(db_small);
    let _ = std::fs::remove_dir_all(&dir_small);

    let dir_large = unique_temp_dir("cal_large");
    let db_large = CodeGraphDb::open_for_project(&dir_large).unwrap();
    let large_files: Vec<(&str, usize, usize)> = (0..12)
        .map(|i| match i {
            0..=7 => ("src/l1.rs", 420, 65),
            8 => ("src/l8.rs", 460, 72),
            9 => ("src/l9.rs", 480, 78),
            10 => ("src/l10.rs", 500, 82),
            _ => ("src/l11.rs", 520, 85),
        })
        .collect();
    // Use distinct paths so PK doesn't collide
    let owned: Vec<(String, usize, usize)> = large_files
        .iter()
        .enumerate()
        .map(|(i, (_, fl, fnl))| (format!("src/mod_{}.rs", i), *fl, *fnl))
        .collect();
    let refs: Vec<(&str, usize, usize)> = owned.iter().map(|(p, f, fnl)| (p.as_str(), *f, *fnl)).collect();
    seed_db_with_files(&db_large, &refs);
    let res_large = calibrate_from_db(Some(&db_large));
    assert!(res_large.calibrated);
    assert!(res_large.soft_file_loc >= 460 && res_large.soft_file_loc <= 550);
    assert!(res_large.max_fn_loc >= 75 && res_large.max_fn_loc <= 90);
    drop(db_large);
    let _ = std::fs::remove_dir_all(&dir_large);
}

#[test]
fn test_cold_start_when_under_10_files() {
    let dir = unique_temp_dir("cold_start");
    let db = CodeGraphDb::open_for_project(&dir).unwrap();
    seed_db_with_files(&db, &[("src/a.rs", 500, 90), ("src/b.rs", 500, 90)]);

    let profile = resolve_project_quality_profile(&dir, Some(&db));
    assert!(!profile.calibrated);
    let py = resolve_file_thresholds(&profile, "app/worker.py", AstLanguage::Python);
    assert_eq!(py.soft_file_loc, 280);
    assert_eq!(py.max_fn_loc, 55);

    let tsx = resolve_file_thresholds(&profile, "src/components/Panel.tsx", AstLanguage::Tsx);
    assert_eq!(tsx.soft_file_loc, 375); // 300 * 1.25 UiComponent
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_agent_guidance_toml_overrides_and_glob_matching() {
    assert!(glob_match("src/dashboard_src/js/**", "src/dashboard_src/js/render/graph.js"));
    assert!(!glob_match("src/dashboard_src/js/**", "src/mcp/tools/gate_edit.rs"));
    assert!(glob_match("src/*/gate_*.rs", "src/mcp/gate_edit.rs"));
    assert!(!glob_match("src/**/a.rs", "src/xa.rs"));
    assert!(glob_match("src/**/a.rs", "src/a.rs"));
    assert!(!glob_match("a*a*a*a*a*a*a*a*a*b", &"a".repeat(40)));

    let dir = unique_temp_dir("toml_override");
    let toml_cfg = r#"
[quality]
soft_file_loc = 380
extreme_file_loc = 410
max_fn_loc = 70
max_cyclomatic = 12

[quality.roles.ui_component]
soft_file_loc = 480

[[quality.overrides]]
glob = "src/dashboard_src/js/**"
soft_file_loc = 520
extreme_file_loc = 600
max_fn_loc = 85

[read]
default_read_cap = 450
max_symbol_read_cap = 950
cluster_line_budget = 1800
"#;
    std::fs::write(dir.join(".agent-guidance.toml"), toml_cfg).unwrap();

    let profile = resolve_project_quality_profile(&dir, None);
    assert_eq!(profile.base.soft_file_loc, 380);
    assert_eq!(profile.base.extreme_file_loc, 410);
    assert_eq!(profile.base.max_cyclomatic, 12);

    let std_file = resolve_file_thresholds(&profile, "src/core/engine.rs", AstLanguage::Rust);
    assert_eq!(std_file.extreme_file_loc, 410);

    let ui = resolve_file_thresholds(&profile, "src/views/OrderView.tsx", AstLanguage::Tsx);
    assert_eq!(ui.soft_file_loc, 480);

    let js = resolve_file_thresholds(&profile, "src/dashboard_src/js/render/canvas.js", AstLanguage::JavaScript);
    assert_eq!(js.soft_file_loc, 520);
    assert_eq!(js.extreme_file_loc, 600);
    assert_eq!(js.max_fn_loc, 85);

    let budget = resolve_read_budget(&dir);
    assert_eq!(budget.default_read_cap, 450);
    assert_eq!(budget.max_symbol_read_cap, 950);
    assert_eq!(budget.cluster_line_budget, 1800);

    // Ensure no stray .agent-context directory was created when db was None
    assert!(!dir.join(".agent-context").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_topology_detects_prefix_family_and_real_dirs_excluding_skills() {
    let dir = unique_temp_dir("topology");
    std::fs::create_dir_all(dir.join("skills/clean-arch")).unwrap();
    std::fs::write(dir.join("skills/clean-arch/domain.rs"), "pub struct Ignored;").unwrap();
    std::fs::create_dir_all(dir.join("src/mcp/tools")).unwrap();
    std::fs::write(dir.join("src/mcp/tools/gate_edit.rs"), "pub fn a() {}").unwrap();
    std::fs::write(dir.join("src/mcp/tools/gate_edit_single.rs"), "pub fn b() {}").unwrap();
    std::fs::write(dir.join("src/mcp/tools/gate_edit_batch.rs"), "pub fn c() {}").unwrap();
    std::fs::create_dir_all(dir.join("src/context")).unwrap();
    std::fs::write(dir.join("src/context/scanner.rs"), "pub fn d() {}").unwrap();

    let top = detect_real_top_dirs(&dir, None);
    assert!(top.contains(&"src/mcp/".to_string()), "Got: {:?}", top);
    assert!(!top.iter().any(|d| d.contains("skills")), "Skills must be excluded: {:?}", top);

    let split = infer_split_recommendation(&dir, "src/mcp/tools/gate_edit.rs", None, "CLI_Pipeline");
    assert!(split.sibling_style.starts_with("prefix-family"), "Got: {:?}", split);
    assert_eq!(split.suggested_target_pattern, "src/mcp/tools/gate_edit_<subconcern>.rs");

    std::fs::create_dir_all(dir.join("src/legacy_helpers")).unwrap();
    std::fs::write(dir.join("src/legacy_helpers/auth_helpers.rs"), "").unwrap();
    std::fs::write(dir.join("src/legacy_helpers/date_helpers.rs"), "").unwrap();
    assert!(parent_dir_uses_plural_convention(&dir, "src/legacy_helpers/net_helpers.rs", "helpers", None));
    assert!(!parent_dir_uses_plural_convention(&dir, "src/utils.rs", "utils", None));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_role_classification() {
    assert_eq!(classify_file_role("src/components/Table.tsx", AstLanguage::Tsx), FileRole::UiComponent);
    assert_eq!(classify_file_role("src/mcp/router/mod.rs", AstLanguage::Rust), FileRole::Entrypoint);
    assert_eq!(classify_file_role("src/dashboard/router.rs", AstLanguage::Rust), FileRole::RouterOrDispatch);
    assert_eq!(classify_file_role("src/config/schema.rs", AstLanguage::Rust), FileRole::SchemaOrTypes);
    assert_eq!(classify_file_role("src/services/order.rs", AstLanguage::Rust), FileRole::ServiceOrLogic);
    assert_eq!(classify_file_role("src/context/scanner.rs", AstLanguage::Rust), FileRole::Standard);
}

#[test]
fn test_ml_section_parses_in_agent_guidance_toml() {
    let dir = unique_temp_dir("ml_cfg");
    std::fs::write(
        dir.join(".agent-guidance.toml"),
        r#"
[ml]
code_embedding_repo = "nijaru/jina-code-int8"
code_embedding_pooling = "mean"
code_embedding_prefix = false
code_embedding_max_length = 1024
"#,
    )
    .unwrap();
    let cfg = super::config::load_project_config(&dir);
    assert_eq!(cfg.ml.code_embedding_repo.as_deref(), Some("nijaru/jina-code-int8"));
    assert_eq!(cfg.ml.code_embedding_pooling.as_deref(), Some("mean"));
    assert_eq!(cfg.ml.code_embedding_prefix, Some(false));
    assert_eq!(cfg.ml.code_embedding_max_length, Some(1024));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_role_classification_avoids_cli_substring_false_positives() {
    assert_eq!(classify_file_role("src/context/lsp/client.rs", AstLanguage::Rust), FileRole::Standard);
    assert_eq!(classify_file_role("src/client/api.ts", AstLanguage::TypeScript), FileRole::Standard);
    assert_eq!(classify_file_role("src/clipboard.ts", AstLanguage::TypeScript), FileRole::Standard);
    assert_eq!(classify_file_role("src/cli/setup.rs", AstLanguage::Rust), FileRole::RouterOrDispatch);
    assert_eq!(classify_file_role("src/my_cli.rs", AstLanguage::Rust), FileRole::RouterOrDispatch);
}

#[test]
fn test_partial_pin_and_override_extreme_rescale_and_cache_preservation() {
    let dir = unique_temp_dir("cal_cache_preserve");
    let db = CodeGraphDb::open_for_project(&dir).unwrap();
    let files: Vec<(String, usize, usize)> = (0..12)
        .map(|i| (format!("src/m_{}.rs", i), 460, 75))
        .collect();
    let refs: Vec<(&str, usize, usize)> = files.iter().map(|(p, f, fnl)| (p.as_str(), *f, *fnl)).collect();
    seed_db_with_files(&db, &refs);

    let toml_cfg = r#"
[quality]
extreme_file_loc = 500
max_fn_loc = 70

[quality.roles.ui_component]
soft_file_loc = 600
"#;
    std::fs::write(dir.join(".agent-guidance.toml"), toml_cfg).unwrap();

    // Populate calibrated cache using DB
    let cal_profile = resolve_project_quality_profile(&dir, Some(&db));
    assert!(cal_profile.calibrated);
    assert!(cal_profile.base.soft_file_loc >= 460);

    // Reading with db = None later when code_graph.db exists must NOT clobber the cached calibrated profile
    let from_cache = resolve_project_quality_profile(&dir, None);
    assert!(from_cache.calibrated);
    assert_eq!(from_cache.base.soft_file_loc, cal_profile.base.soft_file_loc);

    // Editing .agent-guidance.toml still preserves DB-calibrated baseline on subsequent db = None reads
    std::fs::write(
        dir.join(".agent-guidance.toml"),
        "[quality]\nextreme_file_loc = 525\nmax_fn_loc = 72\n",
    )
    .unwrap();
    let mut cache_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join(".agent-context/quality_profile.json")).unwrap(),
    )
    .unwrap();
    cache_json["config_mtime_secs"] = serde_json::json!(1);
    std::fs::write(
        dir.join(".agent-context/quality_profile.json"),
        serde_json::to_vec_pretty(&cache_json).unwrap(),
    )
    .unwrap();
    let after_toml_edit = resolve_project_quality_profile(&dir, None);
    assert!(after_toml_edit.calibrated);
    assert_eq!(after_toml_edit.base.soft_file_loc, cal_profile.base.soft_file_loc);
    assert_eq!(after_toml_edit.base.max_fn_loc, 72);
    assert_eq!(after_toml_edit.base.extreme_file_loc, 525);

    // Uncalibrated project with partial global pin (max_fn_loc only) still keeps language cold-start soft_file_loc
    let uncal_dir = unique_temp_dir("partial_pin_uncal");
    std::fs::write(uncal_dir.join(".agent-guidance.toml"), toml_cfg).unwrap();
    let uncal_profile = resolve_project_quality_profile(&uncal_dir, None);
    let py = resolve_file_thresholds(&uncal_profile, "./app/worker.py", AstLanguage::Python);
    assert_eq!(py.soft_file_loc, 280);
    assert_eq!(py.max_fn_loc, 70);

    // Role override setting soft_file_loc=600 without extreme_file_loc rescales extreme to 900 despite global pin
    let ui = resolve_file_thresholds(&uncal_profile, "./src/views/Panel.tsx", AstLanguage::Tsx);
    assert_eq!(ui.soft_file_loc, 600);
    assert_eq!(ui.extreme_file_loc, 900);

    assert!(glob_match("src/views/**", "./src/views/Panel.tsx"));

    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&uncal_dir);
}
