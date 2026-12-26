//! Unit tests for AST complexity metrics, anti-noise rules, and test-file exemptions.

use super::metrics::{analyze_file_quality, analyze_file_quality_with_thresholds, is_test_file_path};
use crate::context::quality::{QualityThresholds, SplitRecommendation};

#[test]
fn test_cohesion_anti_noise_and_record_counting() {
    // Cohesive 340L file suppresses soft LOC notice
    let mut lines = Vec::new();
    for i in 1..=20 {
        lines.push(format!("pub fn step_{}(x: i32) -> i32 {{", i));
        for j in 1..=14 {
            lines.push(format!("    let v_{} = x + {};", j, j));
        }
        lines.push("    v_14\n}".to_string());
    }
    let cohesive = analyze_file_quality(&lines.join("\n"), "src/domain/order_steps.rs");
    assert!(cohesive.file_loc_exceeded && cohesive.cohesion.looks_cohesive && !cohesive.should_warn_file_loc);
    assert!(cohesive.flagged_functions.is_empty() && cohesive.format_advisory("src/domain/order_steps.rs").is_none());

    // Mixed-responsibility 340L file triggers advisory with split target
    let mut mlines = vec![
        "pub struct BillingEngine { pub id: i32 }".to_string(),
        "pub struct AuthSession { pub token: String }".to_string(),
        "pub struct ReportExporter { pub path: String }".to_string(),
    ];
    for prefix in ["bill", "auth", "export"] {
        for i in 1..=7 {
            mlines.push(format!("pub fn {}_{}(x: i32) -> i32 {{", prefix, i));
            for j in 1..=12 {
                mlines.push(format!("    let v_{} = x + {};", j, j));
            }
            mlines.push("    v_12\n}".to_string());
        }
    }
    let split_rec = SplitRecommendation {
        parent_dir: "src/orders".to_string(),
        sibling_style: "prefix-family (order_*.rs)".to_string(),
        suggested_target_pattern: "src/orders/order_<subconcern>.rs".to_string(),
        community_hint: None,
    };
    let mixed = analyze_file_quality_with_thresholds(&mlines.join("\n"), "src/orders/monolith.rs", QualityThresholds::default(), Some(split_rec));
    assert!(!mixed.cohesion.looks_cohesive && mixed.should_warn_file_loc);
    let adv = mixed.format_advisory("src/orders/monolith.rs").unwrap();
    assert!(adv.contains("Soft File LOC Notice") && adv.contains("src/orders/order_<subconcern>.rs"));

    // Java and C# record cohesion counting
    let java_report = analyze_file_quality("public class Container {\n  public record OrderDto(String id) {}\n  public record ItemDto(String sku) {}\n  public record AuditDto(long ts) {}\n}\n", "src/DtoBundle.java");
    assert!(java_report.cohesion.type_count >= 3 && !java_report.cohesion.looks_cohesive);
    let cs_report = analyze_file_quality("namespace Demo;\npublic record OrderDto(string Id);\npublic record ItemDto(string Sku);\npublic record AuditDto(long Ts);\n", "src/DtoBundle.cs");
    assert!(cs_report.cohesion.type_count == 3 && !cs_report.cohesion.looks_cohesive);
}

#[test]
fn test_complexity_nesting_match_else_if_and_kotlin_heuristics() {
    // Flat 35-arm match is not flagged
    let mut match_lines = vec!["pub fn map_code(code: u32) -> &'static str {".to_string(), "    match code {".to_string()];
    for i in 1..=35 {
        match_lines.push(format!("        {} => \"val_{}\",", i, i));
    }
    match_lines.push("        _ => \"other\",\n    }\n}".to_string());
    let mrep = analyze_file_quality(&match_lines.join("\n"), "src/domain/codes.rs");
    assert!(!mrep.file_loc_exceeded && mrep.flagged_functions.is_empty() && mrep.format_advisory("src/domain/codes.rs").is_none());

    // Long deeply nested fn in small file IS flagged
    let mut nested = vec![
        "pub fn process_order(a: i32, b: i32, c: i32, d: i32, e: i32) -> i32 {".to_string(),
        "    if a > 0 { for i in 0..b { if i > c { while d > 0 { if e > 1 && a < 10 || b > 2 { return 1; } break; } } } }".to_string(),
    ];
    for i in 1..=58 {
        nested.push(format!("    let pad_{} = {};", i, i));
    }
    nested.push("    0\n}".to_string());
    let nrep = analyze_file_quality(&nested.join("\n"), "src/orders/processor.rs");
    assert!(!nrep.file_loc_exceeded && nrep.flagged_functions.len() == 1);
    let fm = &nrep.flagged_functions[0];
    assert!(fm.name == "process_order" && fm.loc > 60 && fm.max_nesting >= 5 && fm.cognitive > 15);
    let nadv = nrep.format_advisory("src/orders/processor.rs").unwrap();
    assert!(nadv.contains("Function `process_order`") && nadv.contains("nesting=") && !nadv.contains("Soft File LOC Notice"));

    // Flat else-if chain does not inflate nesting
    let else_if = "pub fn classify(x: i32) -> i32 {\n    if x == 1 { 10 } else if x == 2 { 20 } else if x == 3 { 30 } else if x == 4 { 40 } else { 0 }\n}\n";
    assert!(!analyze_file_quality(else_if, "src/domain/classifier.rs").has_warnings());
    let tree = super::engine::AstEngine::parse(else_if, super::types::AstLanguage::Rust).unwrap();
    let fns = super::metrics_walker::collect_tier1_functions(tree.root_node(), else_if.as_bytes());
    assert_eq!((fns.len(), fns[0].max_nesting, fns[0].cognitive), (1, 1, 5));

    // Tier-2 Kotlin heuristic flags deep nesting
    let kt = r#"
class OrderProcessor {
    fun handle(a: Int, b: Int, c: Int, d: Int, e: Int): Int {
        if (a > 0) {
            for (i in 0..b) {
                if (i > c) {
                    while (d > 0) {
                        if (e > 1) {
                            return 1
                        }
                    }
                }
            }
        }
        return 0
    }
}
"#;
    let krep = analyze_file_quality(kt, "app/OrderProcessor.kt");
    assert!(krep.flagged_functions.len() == 1 && krep.flagged_functions[0].name == "handle" && krep.flagged_functions[0].max_nesting >= 5);
}

#[test]
fn test_adaptive_thresholds_and_test_exemptions() {
    let mut lines = vec!["pub fn render_widget(x: i32) -> i32 {".to_string()];
    for i in 1..=65 {
        lines.push(format!("    let row_{} = x + {};", i, i));
    }
    lines.push("    row_65\n}".to_string());
    let custom = QualityThresholds { soft_file_loc: 450, extreme_file_loc: 675, max_fn_loc: 80, source_label: ".agent-guidance.toml".to_string(), ..QualityThresholds::default() };
    assert!(!analyze_file_quality_with_thresholds(&lines.join("\n"), "src/ui/Widget.tsx", custom, None).has_warnings());

    for p in [
        "src/mcp/tools_gate_tests.rs",
        "tests/integration_test.rs",
        "frontend/src/App.spec.ts",
        "__tests__/App.js",
        "src/Card.test.jsx",
        "src/Modal.spec.jsx",
        "backend/tests/test_orders.py",
        "test/payments/stripe_test.dart",
        "app/src/PaymentTest.kt",
        "tests/OrderControllerTest.php",
        "Tests/CacheTests.swift",
        "spec/workers/sync_spec.rb",
        "lib/payment_test.rb",
    ] {
        assert!(is_test_file_path(p), "expected test path: {p}");
    }
    assert!(!is_test_file_path("src/orders/handler.rs"));
    assert!(!is_test_file_path("lib/contest.kt"));
    assert!(!is_test_file_path("src/Latest.java"));
    assert!(!is_test_file_path("src/Protest.cs"));

    let mut cfg_lines = vec!["pub fn ok() -> i32 { 1 }".to_string(), "#[cfg(test)]\nmod tests {\n    #[test]\n    fn long_test() {".to_string()];
    for i in 1..=70 {
        cfg_lines.push(format!("        let x_{} = {};", i, i));
    }
    cfg_lines.push("    }\n}".to_string());
    assert!(!analyze_file_quality(&cfg_lines.join("\n"), "src/orders/handler.rs").has_warnings());
}
