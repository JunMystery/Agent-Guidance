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
fn test_calibration_cold_start_and_cache_preservation() {
    // Small repo clamps to min 220 / 45
    let dir_small = unique_temp_dir("cal_small");
    let db_small = CodeGraphDb::open_for_project(&dir_small).unwrap();
    let small_owned: Vec<(String, usize, usize)> = (0..12).map(|i| (format!("src/a{i}.rs"), 120 + i * 5, 20 + i * 2)).collect();
    let small_refs: Vec<(&str, usize, usize)> = small_owned.iter().map(|(p, f, fnl)| (p.as_str(), *f, *fnl)).collect();
    seed_db_with_files(&db_small, &small_refs);
    let res_small = calibrate_from_db(Some(&db_small));
    assert!(res_small.calibrated && res_small.soft_file_loc == 220 && res_small.max_fn_loc == 45);
    drop(db_small);
    let _ = std::fs::remove_dir_all(&dir_small);

    // Large repo percentiles
    let dir_large = unique_temp_dir("cal_large");
    let db_large = CodeGraphDb::open_for_project(&dir_large).unwrap();
    let large_owned: Vec<(String, usize, usize)> = (0..12)
        .map(|i| match i {
            0..=7 => (format!("src/mod_{i}.rs"), 420, 65),
            8 => (format!("src/mod_{i}.rs"), 460, 72),
            9 => (format!("src/mod_{i}.rs"), 480, 78),
            10 => (format!("src/mod_{i}.rs"), 500, 82),
            _ => (format!("src/mod_{i}.rs"), 520, 85),
        })
        .collect();
    let large_refs: Vec<(&str, usize, usize)> = large_owned.iter().map(|(p, f, fnl)| (p.as_str(), *f, *fnl)).collect();
    seed_db_with_files(&db_large, &large_refs);
    let res_large = calibrate_from_db(Some(&db_large));
    assert!(res_large.calibrated && (460..=550).contains(&res_large.soft_file_loc) && (75..=90).contains(&res_large.max_fn_loc));
    drop(db_large);
    let _ = std::fs::remove_dir_all(&dir_large);

    // Cold start when < 10 files
    let dir_cold = unique_temp_dir("cold_start");
    let db_cold = CodeGraphDb::open_for_project(&dir_cold).unwrap();
    seed_db_with_files(&db_cold, &[("src/a.rs", 500, 90), ("src/b.rs", 500, 90)]);
    let cold_prof = resolve_project_quality_profile(&dir_cold, Some(&db_cold));
    assert!(!cold_prof.calibrated);
    let py = resolve_file_thresholds(&cold_prof, "app/worker.py", AstLanguage::Python);
    assert_eq!((py.soft_file_loc, py.max_fn_loc), (280, 55));
    assert_eq!(resolve_file_thresholds(&cold_prof, "src/components/Panel.tsx", AstLanguage::Tsx).soft_file_loc, 375);
    drop(db_cold);
    let _ = std::fs::remove_dir_all(&dir_cold);

    // Partial pin, override extreme rescale & calibrated cache preservation
    let dir_cal = unique_temp_dir("cal_cache_preserve");
    let db_cal = CodeGraphDb::open_for_project(&dir_cal).unwrap();
    let cal_files: Vec<(String, usize, usize)> = (0..12).map(|i| (format!("src/m_{i}.rs"), 460, 75)).collect();
    let cal_refs: Vec<(&str, usize, usize)> = cal_files.iter().map(|(p, f, fnl)| (p.as_str(), *f, *fnl)).collect();
    seed_db_with_files(&db_cal, &cal_refs);
    let toml_cfg = "[quality]\nextreme_file_loc = 500\nmax_fn_loc = 70\n\n[quality.roles.ui_component]\nsoft_file_loc = 600\n";
    std::fs::write(dir_cal.join(".agent-guidance.toml"), toml_cfg).unwrap();
    let cal_profile = resolve_project_quality_profile(&dir_cal, Some(&db_cal));
    assert!(cal_profile.calibrated && cal_profile.base.soft_file_loc >= 460);
    let from_cache = resolve_project_quality_profile(&dir_cal, None);
    assert!(from_cache.calibrated && from_cache.base.soft_file_loc == cal_profile.base.soft_file_loc);
    std::fs::write(dir_cal.join(".agent-guidance.toml"), "[quality]\nextreme_file_loc = 525\nmax_fn_loc = 72\n").unwrap();
    let mut cache_json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir_cal.join(".agent-context/quality_profile.json")).unwrap()).unwrap();
    cache_json["config_mtime_secs"] = serde_json::json!(1);
    std::fs::write(dir_cal.join(".agent-context/quality_profile.json"), serde_json::to_vec_pretty(&cache_json).unwrap()).unwrap();
    let after_edit = resolve_project_quality_profile(&dir_cal, None);
    assert!(after_edit.calibrated && after_edit.base.soft_file_loc == cal_profile.base.soft_file_loc && after_edit.base.max_fn_loc == 72 && after_edit.base.extreme_file_loc == 525);
    drop(db_cal);
    let _ = std::fs::remove_dir_all(&dir_cal);

    let uncal_dir = unique_temp_dir("partial_pin_uncal");
    std::fs::write(uncal_dir.join(".agent-guidance.toml"), toml_cfg).unwrap();
    let uncal_prof = resolve_project_quality_profile(&uncal_dir, None);
    let py_pin = resolve_file_thresholds(&uncal_prof, "./app/worker.py", AstLanguage::Python);
    assert_eq!((py_pin.soft_file_loc, py_pin.max_fn_loc), (280, 70));
    let ui_pin = resolve_file_thresholds(&uncal_prof, "./src/views/Panel.tsx", AstLanguage::Tsx);
    assert_eq!((ui_pin.soft_file_loc, ui_pin.extreme_file_loc), (600, 900));
    assert!(glob_match("src/views/**", "./src/views/Panel.tsx"));
    let _ = std::fs::remove_dir_all(&uncal_dir);
}

#[test]
fn test_toml_overrides_glob_ml_section_ignore_dirs_and_clamping() {
    use super::config::{is_ignored_arch_path, ProjectQualityFileConfig};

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

[ml]
code_embedding_repo = "nijaru/jina-code-int8"
code_embedding_pooling = "mean"
code_embedding_prefix = false
code_embedding_max_length = 1024
"#;
    std::fs::write(dir.join(".agent-guidance.toml"), toml_cfg).unwrap();
    let profile = resolve_project_quality_profile(&dir, None);
    assert_eq!((profile.base.soft_file_loc, profile.base.extreme_file_loc, profile.base.max_cyclomatic), (380, 410, 12));
    assert_eq!(resolve_file_thresholds(&profile, "src/core/engine.rs", AstLanguage::Rust).extreme_file_loc, 410);
    assert_eq!(resolve_file_thresholds(&profile, "src/views/OrderView.tsx", AstLanguage::Tsx).soft_file_loc, 480);
    let js = resolve_file_thresholds(&profile, "src/dashboard_src/js/render/canvas.js", AstLanguage::JavaScript);
    assert_eq!((js.soft_file_loc, js.extreme_file_loc, js.max_fn_loc), (520, 600, 85));
    let budget = resolve_read_budget(&dir);
    assert_eq!((budget.default_read_cap, budget.max_symbol_read_cap, budget.cluster_line_budget), (450, 950, 1800));
    assert!(!dir.join(".agent-context").exists());

    let cfg = super::config::load_project_config(&dir);
    assert_eq!((cfg.ml.code_embedding_repo.as_deref(), cfg.ml.code_embedding_pooling.as_deref(), cfg.ml.code_embedding_prefix, cfg.ml.code_embedding_max_length), (Some("nijaru/jina-code-int8"), Some("mean"), Some(false), Some(1024)));
    let _ = std::fs::remove_dir_all(&dir);

    let mut fcfg = ProjectQualityFileConfig::default();
    assert_eq!((fcfg.effective_arch_ignore_dirs(), fcfg.effective_max_fix_attempts()), (vec!["skills".to_string()], 3));
    for (raw, expected) in [(0, 1), (1, 1), (5, 5), (10, 10), (99, 10)] {
        fcfg.workflow.max_fix_attempts = Some(raw);
        assert_eq!(fcfg.effective_max_fix_attempts(), expected, "raw={raw}");
    }
    fcfg.exclusions.ignore_dirs = vec!["  ".into(), "/".into()];
    assert!(fcfg.effective_arch_ignore_dirs().is_empty());
    fcfg.exclusions.ignore_dirs = vec!["\\Docs\\API\\".into(), "VENDOR".into()];
    assert_eq!(fcfg.effective_arch_ignore_dirs(), vec!["docs/api".to_string(), "vendor".to_string()]);
    let raw_dirs = vec!["Docs\\API\\".to_string(), "Skills".to_string()];
    assert!(is_ignored_arch_path("docs/api/v1.rs", &raw_dirs) && is_ignored_arch_path("DOCS\\api", &raw_dirs) && is_ignored_arch_path("./skills/foo/bar.md", &raw_dirs));
    assert!(!is_ignored_arch_path("src/skills_helper.rs", &raw_dirs) && !is_ignored_arch_path("docs/api_extra/v1.rs", &raw_dirs));
}

#[test]
fn test_role_classification_and_topology_inference() {
    assert_eq!(classify_file_role("src/components/Table.tsx", AstLanguage::Tsx), FileRole::UiComponent);
    assert_eq!(classify_file_role("src/mcp/router/mod.rs", AstLanguage::Rust), FileRole::Entrypoint);
    assert_eq!(classify_file_role("src/dashboard/router.rs", AstLanguage::Rust), FileRole::RouterOrDispatch);
    assert_eq!(classify_file_role("src/config/schema.rs", AstLanguage::Rust), FileRole::SchemaOrTypes);
    assert_eq!(classify_file_role("src/services/order.rs", AstLanguage::Rust), FileRole::ServiceOrLogic);
    assert_eq!(classify_file_role("src/context/scanner.rs", AstLanguage::Rust), FileRole::Standard);
    assert_eq!(classify_file_role("src/context/lsp/client.rs", AstLanguage::Rust), FileRole::Standard);
    assert_eq!(classify_file_role("src/client/api.ts", AstLanguage::TypeScript), FileRole::Standard);
    assert_eq!(classify_file_role("src/clipboard.ts", AstLanguage::TypeScript), FileRole::Standard);
    assert_eq!(classify_file_role("src/cli/setup.rs", AstLanguage::Rust), FileRole::RouterOrDispatch);
    assert_eq!(classify_file_role("src/my_cli.rs", AstLanguage::Rust), FileRole::RouterOrDispatch);

    let dir = unique_temp_dir("topology");
    std::fs::create_dir_all(dir.join("skills/clean-arch")).unwrap();
    std::fs::write(dir.join("skills/clean-arch/domain.rs"), "pub struct Ignored;").unwrap();
    std::fs::create_dir_all(dir.join("src/mcp/tools")).unwrap();
    for f in ["gate_edit.rs", "gate_edit_single.rs", "gate_edit_batch.rs"] {
        std::fs::write(dir.join("src/mcp/tools").join(f), "pub fn a() {}").unwrap();
    }
    std::fs::create_dir_all(dir.join("src/context")).unwrap();
    std::fs::write(dir.join("src/context/scanner.rs"), "pub fn d() {}").unwrap();
    let top = detect_real_top_dirs(&dir, None);
    assert!(top.contains(&"src/mcp/".to_string()) && !top.iter().any(|d| d.contains("skills")));
    let split = infer_split_recommendation(&dir, "src/mcp/tools/gate_edit.rs", None, "CLI_Pipeline");
    assert!(split.sibling_style.starts_with("prefix-family") && split.suggested_target_pattern == "src/mcp/tools/gate_edit_<subconcern>.rs");
    std::fs::create_dir_all(dir.join("src/legacy_helpers")).unwrap();
    std::fs::write(dir.join("src/legacy_helpers/auth_helpers.rs"), "").unwrap();
    std::fs::write(dir.join("src/legacy_helpers/date_helpers.rs"), "").unwrap();
    assert!(parent_dir_uses_plural_convention(&dir, "src/legacy_helpers/net_helpers.rs", "helpers", None));
    assert!(!parent_dir_uses_plural_convention(&dir, "src/utils.rs", "utils", None));
    let _ = std::fs::remove_dir_all(&dir);
}
