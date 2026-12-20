use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use tiny_http::Request;

use crate::config::current_config;
use crate::config::project_rules::{delete_project_rules, load_project_rules, save_project_rules};
use crate::config::schema::{ToolRuleItem, ToolRulesConfig};
use crate::config::ConfigWatcher;

const CORE_TOOLS: [&str; 6] = [
    "task_pipeline",
    "select_skills",
    "guidance",
    "project_context",
    "workflow_gate",
    "session_continuity",
];

const MAX_RULE_CHARS: usize = 16 * 1024;

#[derive(Deserialize)]
struct SaveRulesRequest {
    #[serde(default)]
    rules: Option<HashMap<String, ToolRuleItem>>,
    #[serde(default)]
    auto_select_skills: Option<bool>,
}

fn resolve_auto_skill_meta(
    global_auto: Option<bool>,
    project_auto: Option<bool>,
) -> (bool, &'static str, bool) {
    if let Some(p_val) = project_auto {
        (p_val, "project", true)
    } else if let Some(g_val) = global_auto {
        (g_val, "global", false)
    } else {
        (ToolRulesConfig::DEFAULT_AUTO_SELECT_SKILLS, "default", false)
    }
}

/// Rejects rule keys outside `CORE_TOOLS` and oversized rule bodies.
fn validate_rule_keys(rules: &HashMap<String, ToolRuleItem>) -> Result<(), String> {
    for (tool, item) in rules {
        if !CORE_TOOLS.contains(&tool.as_str()) {
            return Err(format!("Unknown tool rule key '{}'", tool));
        }
        if item.rule.chars().count() > MAX_RULE_CHARS {
            return Err(format!("Rule for '{}' exceeds {} characters", tool, MAX_RULE_CHARS));
        }
    }
    Ok(())
}

/// Normalizes a submitted rule: `source` is always recomputed against the shipped
/// default and `schema_version` is pinned to the current version.
fn tag_rule_item(tool: &str, mut item: ToolRuleItem, defaults: &HashMap<String, ToolRuleItem>) -> ToolRuleItem {
    let matches_default = defaults
        .get(tool)
        .is_some_and(|d| d.rule.trim() == item.rule.trim());
    item.source = Some(if matches_default { "default" } else { "custom" }.to_string());
    item.schema_version = Some(ToolRuleItem::CURRENT_SCHEMA_VERSION);
    item
}

/// Per-key merge: submitted tools overwrite their entry, omitted tools are kept.
fn merge_tool_rules_config(
    existing: Option<ToolRulesConfig>,
    req: SaveRulesRequest,
) -> ToolRulesConfig {
    let mut cfg = existing.unwrap_or_default();
    if let Some(rules) = req.rules {
        let defaults = ToolRulesConfig::default_rules();
        for (tool, item) in rules {
            let tagged = tag_rule_item(&tool, item, &defaults);
            cfg.rules.insert(tool, tagged);
        }
    }
    if let Some(auto_select) = req.auto_select_skills {
        cfg.auto_select_skills = Some(auto_select);
    }
    cfg
}

fn extract_project_query(request: &Request) -> Option<String> {
    let url = request.url();
    let query_str = url.split_once('?').map(|(_, q)| q)?;
    for pair in query_str.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == "project" {
                let decoded = super::router::url_decode(v);
                if !decoded.trim().is_empty() && decoded != "all" {
                    return Some(decoded);
                }
            }
    }
    None
}

fn is_tracked_or_cwd_project(proj_path: &str) -> bool {
    let norm_target = super::projects::normalize_project_path(proj_path);
    if norm_target.is_empty() {
        return false;
    }
    if let Ok(cwd) = std::env::current_dir()
        && super::projects::normalize_project_path(&cwd.to_string_lossy()) == norm_target {
            return true;
        }
    let db_path = crate::mcp::db::get_db_path();
    super::projects::list_tracked_projects(&db_path)
        .map(|list| list.iter().any(|p| p.path == norm_target))
        .unwrap_or(false)
}

pub fn handle_api_tool_rules(mut request: Request) {
    let project_arg = extract_project_query(&request);

    match request.method() {
        tiny_http::Method::Get => {
            let defaults = ToolRulesConfig::default_rules();
            let global_cfg = current_config();
            let project_rules = project_arg
                .as_deref()
                .and_then(|p| load_project_rules(Path::new(p)));

            let mut tools_list = Vec::new();
            for tool in CORE_TOOLS {
                let default_item = defaults
                    .get(tool)
                    .cloned()
                    .unwrap_or_else(|| ToolRuleItem::new(true, ""));
                let global_item = global_cfg
                    .tool_rules
                    .get_rule(tool)
                    .map(|i| ToolRulesConfig::upgrade_legacy_rule(tool, i));
                let project_item = project_rules
                    .as_ref()
                    .and_then(|pr| pr.get_rule(tool))
                    .map(|i| ToolRulesConfig::upgrade_legacy_rule(tool, i));

                let (effective_item, scope, is_overridden) = if let Some(p_item) = project_item.clone() {
                    (p_item, "project", true)
                } else if let Some(g_item) = global_item.clone() {
                    (g_item, "global", false)
                } else {
                    (default_item.clone(), "default", false)
                };

                tools_list.push(json!({
                    "name": tool,
                    "rule": effective_item.rule,
                    "enabled": effective_item.enabled,
                    "scope": scope,
                    "is_overridden": is_overridden,
                    "default_rule": default_item.rule,
                    "default_enabled": default_item.enabled,
                    "global_rule": global_item.as_ref().map(|i| &i.rule),
                    "global_enabled": global_item.as_ref().map(|i| i.enabled),
                    "project_rule": project_item.as_ref().map(|i| &i.rule),
                    "project_enabled": project_item.as_ref().map(|i| i.enabled),
                }));
            }

            let global_auto = global_cfg.tool_rules.auto_select_skills;
            let project_auto = project_rules.as_ref().and_then(|pr| pr.auto_select_skills);
            let (auto_select_skills, auto_select_scope, auto_select_overridden) =
                resolve_auto_skill_meta(global_auto, project_auto);

            let payload = json!({
                "status": "ok",
                "project": project_arg,
                "has_project_override": project_rules.is_some(),
                "auto_select_skills": auto_select_skills,
                "auto_select_skills_scope": auto_select_scope,
                "auto_select_skills_overridden": auto_select_overridden,
                "default_auto_select_skills": ToolRulesConfig::DEFAULT_AUTO_SELECT_SKILLS,
                "global_auto_select_skills": global_auto,
                "project_auto_select_skills": project_auto,
                "tools": tools_list
            });
            super::router::json_response(request, 200, &payload);
        }
        tiny_http::Method::Post => {
            let body = match super::router::read_bounded_body(&mut request) {
                Ok(b) => b,
                Err((status, msg)) => {
                    let err = json!({ "status": "error", "message": msg });
                    super::router::json_response(request, status, &err);
                    return;
                }
            };

            let req_data: SaveRulesRequest = match serde_json::from_str(&body) {
                Ok(data) => data,
                Err(e) => {
                    let err = json!({ "status": "error", "message": format!("Invalid JSON: {}", e) });
                    super::router::json_response(request, 400, &err);
                    return;
                }
            };

            if req_data.rules.is_none() && req_data.auto_select_skills.is_none() {
                let err = json!({ "status": "error", "message": "Request must include 'rules' and/or 'auto_select_skills'" });
                super::router::json_response(request, 400, &err);
                return;
            }

            if let Some(Err(msg)) = req_data.rules.as_ref().map(validate_rule_keys) {
                let err = json!({ "status": "error", "message": msg });
                super::router::json_response(request, 400, &err);
                return;
            }

            if let Some(ref proj_path) = project_arg {
                if !is_tracked_or_cwd_project(proj_path) {
                    let err = json!({ "status": "error", "message": "Forbidden: project path is not tracked" });
                    super::router::json_response(request, 403, &err);
                    return;
                }
                let existing = load_project_rules(Path::new(proj_path));
                let cfg = merge_tool_rules_config(existing, req_data);
                if let Err(e) = save_project_rules(Path::new(proj_path), &cfg) {
                    let err = json!({ "status": "error", "message": format!("Failed to save project rules: {}", e) });
                    super::router::json_response(request, 500, &err);
                    return;
                }
                let payload = json!({
                    "status": "ok",
                    "scope": "project",
                    "project": proj_path,
                    "auto_select_skills": cfg.auto_select_skills,
                    "has_project_override": true,
                    "message": "Project tool rules saved successfully"
                });
                super::router::json_response(request, 200, &payload);
            } else {
                let mut app_cfg = (*current_config()).clone();
                app_cfg.tool_rules = merge_tool_rules_config(Some(app_cfg.tool_rules), req_data);
                let saved_auto = app_cfg.tool_rules.auto_select_skills;
                if let Err(e) = ConfigWatcher::global().update(app_cfg) {
                    let err = json!({ "status": "error", "message": format!("Failed to update global config: {}", e) });
                    super::router::json_response(request, 500, &err);
                    return;
                }
                let payload = json!({
                    "status": "ok",
                    "scope": "global",
                    "auto_select_skills": saved_auto,
                    "message": "Global tool rules saved successfully"
                });
                super::router::json_response(request, 200, &payload);
            }
        }
        _ => {
            super::router::json_response(request, 405, &json!({ "error": "Method not allowed" }));
        }
    }
}

pub fn handle_api_tool_rules_revert(request: Request) {
    if request.method() != &tiny_http::Method::Post {
        super::router::json_response(request, 405, &json!({ "error": "POST required" }));
        return;
    }

    let project_arg = extract_project_query(&request);
    let proj_path = match project_arg {
        Some(p) => p,
        None => {
            let err = json!({ "status": "error", "message": "Missing 'project' parameter" });
            super::router::json_response(request, 400, &err);
            return;
        }
    };

    if !is_tracked_or_cwd_project(&proj_path) {
        let err = json!({ "status": "error", "message": "Forbidden: project path is not tracked" });
        super::router::json_response(request, 403, &err);
        return;
    }

    match delete_project_rules(Path::new(&proj_path)) {
        Ok(deleted) => {
            let payload = json!({
                "status": "ok",
                "deleted": deleted,
                "project": proj_path,
                "message": "Project override deleted. Reverted to global rules."
            });
            super::router::json_response(request, 200, &payload);
        }
        Err(e) => {
            let err = json!({ "status": "error", "message": format!("Failed to delete project rules: {}", e) });
            super::router::json_response(request, 500, &err);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rules_meta_merge_and_validation() {
        assert_eq!(resolve_auto_skill_meta(None, None), (true, "default", false));
        assert_eq!(resolve_auto_skill_meta(Some(false), None), (false, "global", false));
        assert_eq!(resolve_auto_skill_meta(Some(false), Some(true)), (true, "project", true));
        assert_eq!(resolve_auto_skill_meta(Some(true), Some(false)), (false, "project", true));

        let mut initial_rules = HashMap::new();
        initial_rules.insert("guidance".to_string(), ToolRuleItem::new(true, "Keep me"));
        let existing = ToolRulesConfig {
            auto_select_skills: Some(true),
            rules: initial_rules,
        };

        // Toggling auto_select_skills alone preserves existing rules
        let after_toggle = merge_tool_rules_config(
            Some(existing),
            SaveRulesRequest {
                rules: None,
                auto_select_skills: Some(false),
            },
        );
        assert_eq!(after_toggle.auto_select_skills, Some(false));
        assert_eq!(after_toggle.get_rule("guidance").map(|r| r.rule.as_str()), Some("Keep me"));

        // Saving rules alone preserves existing auto_select_skills
        let mut updated_rules = HashMap::new();
        updated_rules.insert("guidance".to_string(), ToolRuleItem::new(false, "Updated"));
        let after_rules = merge_tool_rules_config(
            Some(after_toggle),
            SaveRulesRequest {
                rules: Some(updated_rules),
                auto_select_skills: None,
            },
        );
        assert_eq!(after_rules.auto_select_skills, Some(false));
        assert_eq!(after_rules.get_rule("guidance").map(|r| r.enabled), Some(false));

        // Toggling on fresh project without existing file leaves rules empty for inheritance
        let fresh_project = merge_tool_rules_config(
            None,
            SaveRulesRequest {
                rules: None,
                auto_select_skills: Some(false),
            },
        );
        assert_eq!(fresh_project.auto_select_skills, Some(false));
        assert!(fresh_project.rules.is_empty());

        // Merge keeps omitted keys and retags source
        let defaults = ToolRulesConfig::default_rules();
        let default_guidance = defaults.get("guidance").map(|r| r.rule.clone()).unwrap_or_default();
        let mut initial = HashMap::new();
        initial.insert("task_pipeline".to_string(), ToolRuleItem::new(true, "Keep pipeline"));
        let mut stale = ToolRuleItem::new_default(true, "Edited by user");
        stale.schema_version = Some(1);
        initial.insert("guidance".to_string(), stale.clone());
        let existing_stale = ToolRulesConfig { auto_select_skills: None, rules: initial };

        let mut submitted = HashMap::new();
        submitted.insert("guidance".to_string(), stale);
        let merged = merge_tool_rules_config(
            Some(existing_stale),
            SaveRulesRequest { rules: Some(submitted), auto_select_skills: None },
        );
        assert_eq!(merged.get_rule("task_pipeline").map(|r| r.rule.as_str()), Some("Keep pipeline"));
        let g = merged.get_rule("guidance").cloned().unwrap_or_else(|| ToolRuleItem::new(true, ""));
        assert_eq!(g.source.as_deref(), Some("custom"));
        assert_eq!(g.schema_version, Some(ToolRuleItem::CURRENT_SCHEMA_VERSION));

        let mut back_to_default = HashMap::new();
        back_to_default.insert("guidance".to_string(), ToolRuleItem::new(true, default_guidance));
        let reset = merge_tool_rules_config(
            Some(merged),
            SaveRulesRequest { rules: Some(back_to_default), auto_select_skills: None },
        );
        assert_eq!(reset.get_rule("guidance").and_then(|r| r.source.as_deref()), Some("default"));

        // Validation rejects unknown and oversized keys
        let mut ok = HashMap::new();
        ok.insert("guidance".to_string(), ToolRuleItem::new(true, "x"));
        assert!(validate_rule_keys(&ok).is_ok());

        let mut unknown = HashMap::new();
        unknown.insert("evil_tool".to_string(), ToolRuleItem::new(true, "x"));
        assert!(validate_rule_keys(&unknown).is_err());

        let mut big = HashMap::new();
        big.insert("guidance".to_string(), ToolRuleItem::new(true, "a".repeat(MAX_RULE_CHARS + 1)));
        assert!(validate_rule_keys(&big).is_err());
    }
}
