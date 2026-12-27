use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::SystemTime;

use crate::config::current_config;
use crate::config::project_rules::{get_project_rules_path, load_project_rules};
use crate::config::schema::{ToolRuleItem, ToolRulesConfig};
use crate::mcp::state::ServerState;

type CachedRuleEntry = (u64, Option<(SystemTime, u64)>, Option<ToolRulesConfig>, u64);
static DEFAULT_RULES_CACHE: OnceLock<HashMap<String, ToolRuleItem>> = OnceLock::new();
static PROJECT_RULES_CACHE: OnceLock<RwLock<HashMap<PathBuf, CachedRuleEntry>>> = OnceLock::new();
static PROJECT_RULES_TICK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

const MAX_PROJECT_RULES_CACHE: usize = 64;

fn default_rules_cached() -> &'static HashMap<String, ToolRuleItem> {
    DEFAULT_RULES_CACHE.get_or_init(ToolRulesConfig::default_rules)
}

fn load_project_rules_cached(project_path: &Path) -> Option<ToolRulesConfig> {
    let rules_path = get_project_rules_path(project_path);
    let cache_gen = crate::config::project_rules::project_rules_generation();
    let stamp = std::fs::metadata(&rules_path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));

    let cache = PROJECT_RULES_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(guard) = cache.read()
        && let Some((cached_gen, cached_stamp, cached_cfg, _)) = guard.get(&rules_path)
        && *cached_gen == cache_gen
        && *cached_stamp == stamp
    {
        return cached_cfg.clone();
    }

    let loaded = if stamp.is_some() {
        load_project_rules(project_path)
    } else {
        None
    };

    if let Ok(mut guard) = cache.write() {
        if guard.len() >= MAX_PROJECT_RULES_CACHE
            && !guard.contains_key(&rules_path)
            && let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, (_, _, _, tick))| *tick)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }
        let tick = PROJECT_RULES_TICK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        guard.insert(rules_path, (cache_gen, stamp, loaded.clone(), tick));
    }
    loaded
}

fn should_suppress_micro_rule(existing_text: &str) -> bool {
    let trimmed = existing_text.trim_start();
    trimmed.starts_with("# Task Pipeline Activated")
        || trimmed.starts_with("# Informational Query Detected")
        || trimmed.starts_with("# Generative UI Active")
        || trimmed.starts_with("# Slash Command Detected:")
        || trimmed.starts_with("# Workflow Stage Status")
        || trimmed.starts_with("# Workflow Gate: [check]")
        || trimmed.starts_with("# Workflow Gate: [status]")
        || trimmed.starts_with("# Skill Selection\n\nNo skills selected.")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleScope {
    Project,
    Global,
    Default,
}

impl RuleScope {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Project => "Project Rule",
            Self::Global => "Global Rule",
            Self::Default => "Default Rule",
        }
    }
}

pub fn normalize_tool_name(name: &str) -> &str {
    match name {
        "select_skill" => "select_skills",
        other => other,
    }
}

pub fn resolve_auto_select_skills(project_path: Option<&str>) -> (bool, RuleScope) {
    if let Some(path_str) = project_path
        && let Some(cfg) = load_project_rules_cached(Path::new(path_str))
        && let Some(enabled) = cfg.auto_select_skills
    {
        return (enabled, RuleScope::Project);
    }

    let global_cfg = current_config();
    if let Some(enabled) = global_cfg.tool_rules.auto_select_skills {
        return (enabled, RuleScope::Global);
    }

    (ToolRulesConfig::DEFAULT_AUTO_SELECT_SKILLS, RuleScope::Default)
}

pub fn resolve_effective_rule(
    tool_name: &str,
    project_path: Option<&str>,
) -> Option<(ToolRuleItem, RuleScope)> {
    let canonical = normalize_tool_name(tool_name);
    if let Some(path_str) = project_path
        && let Some(cfg) = load_project_rules_cached(Path::new(path_str))
        && let Some(item) = cfg.get_rule(canonical)
    {
        return Some((ToolRulesConfig::upgrade_legacy_rule(canonical, item), RuleScope::Project));
    }

    let global_cfg = current_config();
    if let Some(item) = global_cfg.tool_rules.get_rule(canonical) {
        return Some((ToolRulesConfig::upgrade_legacy_rule(canonical, item), RuleScope::Global));
    }

    default_rules_cached()
        .get(canonical)
        .cloned()
        .map(|item| (item, RuleScope::Default))
}

fn append_rule_banner(
    canonical: &str,
    scope: RuleScope,
    rule_text: &str,
    output: &mut Value,
) -> bool {
    let banner = format!(
        "\n\n> [Rule:{} ({})] {} *(User RULES take precedence)*",
        canonical,
        scope.label(),
        rule_text.trim().replace('\n', " ")
    );

    if let Some(arr) = output.get_mut("content").and_then(|c| c.as_array_mut()) {
        for obj in arr.iter_mut() {
            if let Some(first_obj) = obj.as_object_mut()
                && let Some(text_val) = first_obj.get_mut("text")
                && let Some(existing_text) = text_val.as_str()
            {
                if should_suppress_micro_rule(existing_text) {
                    return false;
                }
                let mut updated = existing_text.to_string();
                updated.push_str(&banner);
                *text_val = Value::String(updated);
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
pub fn inject_tool_micro_rule(
    tool_name: &str,
    project_path: Option<&str>,
    output: &mut Value,
) {
    let canonical = normalize_tool_name(tool_name);
    let Some((item, scope)) = resolve_effective_rule(canonical, project_path) else {
        return;
    };
    if !item.enabled || item.rule.trim().is_empty() {
        return;
    }
    append_rule_banner(canonical, scope, &item.rule, output);
}

pub fn inject_tool_micro_rule_once(
    tool_name: &str,
    project_path: Option<&str>,
    state: &mut ServerState,
    output: &mut Value,
) {
    let canonical = normalize_tool_name(tool_name);
    let Some((item, scope)) = resolve_effective_rule(canonical, project_path) else {
        return;
    };
    if !item.enabled || item.rule.trim().is_empty() {
        return;
    }
    let normalized_rule = item.rule.trim().replace('\n', " ");
    if state.emitted_micro_rules.get(canonical).map(String::as_str) == Some(normalized_rule.as_str()) {
        return;
    }
    if append_rule_banner(canonical, scope, &item.rule, output) {
        state
            .emitted_micro_rules
            .insert(canonical.to_string(), normalized_rule);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_resolve_alias_inject_and_upgrade_legacy_rules() {
        let (item, scope) = resolve_effective_rule("task_pipeline", None).unwrap();
        assert_eq!(scope, RuleScope::Default);
        assert!(item.enabled && item.rule.contains("CALL FIRST"));

        let (alias_item, alias_scope) = resolve_effective_rule("select_skill", None).unwrap();
        assert_eq!(alias_scope, RuleScope::Default);
        assert!(alias_item.rule.contains("Auto Skill Selection"));

        let mut val = json!({
            "content": [
                { "type": "resource", "uri": "test" },
                { "type": "text", "text": "Initial output." }
            ]
        });
        inject_tool_micro_rule("task_pipeline", None, &mut val);
        let text = val["content"][1]["text"].as_str().unwrap();
        assert!(text.contains("[Rule:task_pipeline (Default Rule)]") && text.contains("User RULES take precedence") && text.contains("Initial output."));

        for (tool, raw, expected_substr) in [
            ("project_context", "Read bounded code (max 300 LOC). Files >= 300 LOC are monolithic: decompose into sub-modules (< 150 LOC) rather than adding code.", "Native-vs-MCP boundary"),
            ("project_context", "Read bounded code (max 300 lines/read for token budget). Files > 300 LOC trigger a soft cohesion check; prioritize splitting long/complex functions and grouping by domain/feature.", "reusable"),
            ("project_context", "My custom project rule", "My custom project rule"),
            ("guidance", "Lookup architecture standards, official docs, isolate tests from live/prod data, and run empirical verification + static linters (clippy/eslint/ruff/golangci-lint) before claiming success.", "add tests for new logic/bug fixes"),
            ("task_pipeline", "CALL FIRST before coding (pass task/query in concise English; keep user replies in user's language). Reset phase state, inspect real project topology, and respect project-adaptive soft cohesion thresholds.", "reusable assets"),
            ("select_skills", "Load only confirmed domain skills. Skip irrelevant skills to preserve context tokens.", "Auto Skill Selection"),
            ("project_context", "Read bounded code (function-aware: default 400L whole-file, up to 800L per symbol). Review cohesion, function complexity, and repo conventions rather than splitting blindly.", "Native-vs-MCP boundary"),
            ("workflow_gate", "Batch-authorize file edits upfront. Thresholds adapt to the project (.agent-guidance.toml / calibrated baseline)—split only by real repo structure and cohesion.", "REUSE_ABSTRACTION_REMINDER"),
            ("task_pipeline", "CALL FIRST before coding (pass task/query in concise English; keep user replies in user's language). Reset phase state, inspect real project topology, plan around reusable assets/components/functions over hardcoded code, and respect project-adaptive soft cohesion thresholds.", "Critically challenge"),
            ("task_pipeline", "CALL FIRST before coding (pass task/query in concise English; keep user replies in user's language). Critically challenge flawed premises, hidden risks, or unjustified scope with trade-offs upfront; trace related features & overlapping impacts; stay on every approved plan item until fully complete and verified (no premature stop). Plan around reusable assets/components/functions and project-adaptive cohesion.", "base classes"),
            ("project_context", "Read bounded code (function-aware: default 400L whole-file, up to 800L per symbol). Search existing shared helpers, UI components, design tokens/assets, and configs before creating new code. Review cohesion, function complexity, and repo conventions rather than splitting blindly.", "Native-vs-MCP boundary"),
            ("project_context", "Read bounded code (function-aware: default 400L whole-file, up to 800L per symbol). Search existing shared helpers, UI components, design tokens/assets, and configs first. Before editing any feature/logic, reason through related features, shared state/configs, callers/callees, and overlapping side effects (use references/blast_radius). Review cohesion and repo conventions rather than splitting blindly.", "Native-vs-MCP boundary"),
            ("workflow_gate", "Batch-authorize file edits upfront. Prefer reusable UI components, design tokens/assets, parameterized functions, and data-driven configs/constants over hardcoded code across all GUIs and languages (reuse existing first; avoid premature over-abstraction). Thresholds adapt to the project (.agent-guidance.toml / calibrated baseline)—split only by real repo structure and cohesion.", "PLAN_CRITIQUE_REQUIRED"),
            ("workflow_gate", "Include Critical Challenge/Trade-offs, Cross-Feature Impact, and `- [ ]` checklist sections in `implementation_plan.md` (enforced by `PLAN_CRITIQUE_REQUIRED` & `PLAN_INCOMPLETE`). Batch-authorize all affected files upfront (including dependents/co-change files); stay on every approved checklist item end-to-end and self-repair failing related files before reporting done (no premature stop). Prefer reusable components/tokens/parameterized functions over hardcoded code.", "REUSE_ABSTRACTION_REMINDER"),
            ("guidance", "Lookup architecture standards, official docs, isolate tests from live/prod data, add tests for new logic/bug fixes (skip docs/trivial/covered refactors), and run empirical verification + static linters (clippy/eslint/ruff/golangci-lint) before claiming success.", "self-repair"),
            ("session_continuity", "Save milestones, record high-signal learnings, and summarize state across agent handoffs.", "checklist items"),
        ] {
            let upgraded = ToolRulesConfig::upgrade_legacy_rule(tool, &ToolRuleItem::new(true, raw));
            assert!(upgraded.rule.contains(expected_substr), "tool={tool} got={}", upgraded.rule);
            if raw != "My custom project rule" {
                assert_eq!(upgraded.source.as_deref(), Some("default"), "tool={tool}");
                assert_eq!(upgraded.schema_version, Some(ToolRuleItem::CURRENT_SCHEMA_VERSION));
            }
        }

        let mut v2_default = ToolRuleItem::new_default(true, "Old default text");
        v2_default.schema_version = Some(2);
        let upgraded_default = ToolRulesConfig::upgrade_legacy_rule("task_pipeline", &v2_default);
        assert!(upgraded_default.rule.contains("Critically challenge") && upgraded_default.rule.contains("base classes"));
        assert_eq!(upgraded_default.schema_version, Some(ToolRuleItem::CURRENT_SCHEMA_VERSION));

        let mut v3_default = ToolRuleItem::new_default(true, "Old v3 default text");
        v3_default.schema_version = Some(3);
        let upgraded_v3 = ToolRulesConfig::upgrade_legacy_rule("workflow_gate", &v3_default);
        assert!(upgraded_v3.rule.contains("REUSE_ABSTRACTION_REMINDER"));
        assert_eq!(upgraded_v3.schema_version, Some(ToolRuleItem::CURRENT_SCHEMA_VERSION));

        let mut v4_default = ToolRuleItem::new_default(true, "Old v4 default text");
        v4_default.schema_version = Some(4);
        let upgraded_v4 = ToolRulesConfig::upgrade_legacy_rule("project_context", &v4_default);
        assert!(upgraded_v4.rule.contains("Native-vs-MCP boundary"));
        assert_eq!(upgraded_v4.schema_version, Some(ToolRuleItem::CURRENT_SCHEMA_VERSION));

        let mut v5_default = ToolRuleItem::new_default(true, "Old v5 default text");
        v5_default.schema_version = Some(5);
        let upgraded_v5 = ToolRulesConfig::upgrade_legacy_rule("workflow_gate", &v5_default);
        assert!(upgraded_v5.rule.contains("Edge Cases & Failure Modes") && upgraded_v5.rule.contains("smallest complete change"));
        assert_eq!(upgraded_v5.schema_version, Some(ToolRuleItem::CURRENT_SCHEMA_VERSION));

        let upgraded_v5_task = ToolRulesConfig::upgrade_legacy_rule(
            "task_pipeline",
            &ToolRuleItem::new(true, "CALL FIRST before coding (pass task/query in concise English; keep user replies in user's language). Critically challenge flawed premises, hidden risks, or unjustified scope with trade-offs upfront; trace related features & overlapping impacts; stay on every approved plan item until fully complete and verified (no premature stop). Check existing base classes, abstract classes, interfaces, traits/protocols, shared modules, and reusable assets before proposing new files/classes."),
        );
        assert!(upgraded_v5_task.rule.contains("avoid over-engineering") && upgraded_v5_task.rule.contains("function edge cases"));
        assert_eq!(upgraded_v5_task.schema_version, Some(ToolRuleItem::CURRENT_SCHEMA_VERSION));

        let mut v6_default = ToolRuleItem::new_default(true, "Old v6 default text");
        v6_default.schema_version = Some(6);
        let upgraded_v6 = ToolRulesConfig::upgrade_legacy_rule("project_context", &v6_default);
        assert_eq!(ToolRuleItem::CURRENT_SCHEMA_VERSION, 7);
        assert!(upgraded_v6.rule.contains("Clear Native-vs-MCP boundary"));
        assert_eq!(upgraded_v6.schema_version, Some(7));

        let upgraded_v6_exact = ToolRulesConfig::upgrade_legacy_rule(
            "project_context",
            &ToolRuleItem::new(true, "MCP-first for discovery, impact/blast_radius, reuse audit (`operation=\"reusable\"`), skeletons, symbol slices, and pre-edit reads with `authorize=true` (default 400L whole-file / 800L symbol; native `rg`/`read_file` permitted for pure literal search and non-edit/non-reuse reads). Reuse existing base classes, interfaces, traits/protocols, shared helpers, and tokens without inventing speculative wrappers/abstractions for a single caller. Before editing, trace related features, callers/callees, boundary/error cases, and overlapping side effects."),
        );
        assert!(upgraded_v6_exact.rule.contains("Clear Native-vs-MCP boundary"));
        assert_eq!(upgraded_v6_exact.schema_version, Some(7));

        let mut v2_custom = ToolRuleItem::new(true, "My preserved custom rule");
        v2_custom.source = Some("custom".to_string());
        v2_custom.schema_version = Some(2);
        let preserved_custom = ToolRulesConfig::upgrade_legacy_rule("task_pipeline", &v2_custom);
        assert_eq!(preserved_custom.rule, "My preserved custom rule");
    }

    #[test]
    fn test_micro_rule_suppression_inheritance_cache_and_once_dedup() {
        for (tool, text) in [
            ("guidance", "# Informational Query Detected for 'x'\n\nAnswer directly."),
            ("guidance", "# Generative UI Active: cards\n\nRender HTML."),
            ("workflow_gate", "# Workflow Stage Status\n\n- Active Stage: Plan"),
        ] {
            let mut v = json!({ "content": [{ "type": "text", "text": text }] });
            inject_tool_micro_rule(tool, None, &mut v);
            assert!(!v["content"][0]["text"].as_str().unwrap().contains("[Rule:"), "should suppress for {tool}");
        }

        let tmp = std::env::temp_dir().join(format!("ag_microrule_all_{}_{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let ctx_dir = tmp.join(".agent-context");
        std::fs::create_dir_all(&ctx_dir).unwrap();
        let rules_file = ctx_dir.join("tool_rules.toml");

        // Default auto_select_skills + inheritance when project file only overrides rules
        let (default_val, default_scope) = resolve_auto_select_skills(tmp.to_str());
        assert!(default_val && default_scope == RuleScope::Default);
        std::fs::write(&rules_file, "[rules.guidance]\nenabled = true\nrule = \"Rule v1\"\n[rules.project_context]\nenabled = true\nrule = \"Ctx v1\"\n").unwrap();
        let (inherited_val, inherited_scope) = resolve_auto_select_skills(tmp.to_str());
        assert_eq!(inherited_val, default_val);
        assert_ne!(inherited_scope, RuleScope::Project);
        let (resolved_item, resolved_scope) = resolve_effective_rule("guidance", tmp.to_str()).unwrap();
        assert_eq!(resolved_scope, RuleScope::Project);
        assert_eq!(resolved_item.rule, "Rule v1");

        // inject_tool_micro_rule_once dedups per session
        let mut state = ServerState::new();
        let mut out1 = json!({ "content": [{ "type": "text", "text": "Read 1" }] });
        inject_tool_micro_rule_once("project_context", tmp.to_str(), &mut state, &mut out1);
        assert!(out1["content"][0]["text"].as_str().unwrap().contains("[Rule:project_context"));
        let mut out2 = json!({ "content": [{ "type": "text", "text": "Read 2" }] });
        inject_tool_micro_rule_once("project_context", tmp.to_str(), &mut state, &mut out2);
        assert_eq!(out2["content"][0]["text"].as_str().unwrap(), "Read 2");

        // Single sleep to bump mtime: override auto_select_skills + update cached rules + re-emit once
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&rules_file, "auto_select_skills = false\n[rules.guidance]\nenabled = true\nrule = \"Rule v2 updated\"\n[rules.project_context]\nenabled = true\nrule = \"Ctx v2\"\n").unwrap();
        let (override_val, override_scope) = resolve_auto_select_skills(tmp.to_str());
        assert!(!override_val && override_scope == RuleScope::Project);
        assert_eq!(resolve_effective_rule("guidance", tmp.to_str()).unwrap().0.rule, "Rule v2 updated");
        let mut out3 = json!({ "content": [{ "type": "text", "text": "Read 3" }] });
        inject_tool_micro_rule_once("project_context", tmp.to_str(), &mut state, &mut out3);
        assert!(out3["content"][0]["text"].as_str().unwrap().contains("Ctx v2"));

        let mut pipeline_out = json!({ "content": [{ "type": "text", "text": "# Task Pipeline Activated\n\nOK" }] });
        inject_tool_micro_rule_once("task_pipeline", tmp.to_str(), &mut state, &mut pipeline_out);
        assert!(!pipeline_out["content"][0]["text"].as_str().unwrap().contains("[Rule:"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_project_rules_cache_invalidates_immediately_on_save_same_length() {
        let tmp = std::env::temp_dir().join(format!(
            "ag_rules_gen_cache_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let mut cfg1 = ToolRulesConfig::default();
        cfg1.rules.insert("guidance".to_string(), ToolRuleItem::new(true, "Rule AA"));
        crate::config::project_rules::save_project_rules(&tmp, &cfg1).unwrap();
        assert_eq!(resolve_effective_rule("guidance", tmp.to_str()).unwrap().0.rule, "Rule AA");

        let mut cfg2 = ToolRulesConfig::default();
        cfg2.rules.insert("guidance".to_string(), ToolRuleItem::new(true, "Rule BB"));
        crate::config::project_rules::save_project_rules(&tmp, &cfg2).unwrap();
        assert_eq!(resolve_effective_rule("guidance", tmp.to_str()).unwrap().0.rule, "Rule BB");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
