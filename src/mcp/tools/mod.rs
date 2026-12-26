use serde_json::Value;
#[cfg(test)]
pub use serde_json::json;
use tracing::info;

use crate::mcp::state::ServerState;
use crate::optimizer::compressor::{compress_markdown, estimate_tokens};

pub mod helpers_path;
pub mod helpers_spec;
pub(crate) mod helpers_auth;
mod helpers;
pub use helpers::*;

mod pipeline;
pub(crate) mod pipeline_fast_path;
pub(crate) mod skills;
pub(crate) mod skills_gate;
pub(crate) mod skills_resolver;
mod guidance;
mod guidance_docs;
pub(crate) mod guidance_format;
pub(crate) mod guidance_intent;
mod guidance_precode;
mod guidance_reindex;
mod guidance_search;
pub(crate) mod guidance_search_stages;
mod guidance_verify;
mod context;
mod context_read;
mod context_read_slice;
pub(crate) mod context_cache;
pub(crate) mod context_read_cluster;
mod context_search;
mod context_graph;
mod context_symbols;
pub(crate) mod context_bundle;
pub(crate) mod context_enrich;
pub(crate) mod context_lsp;
pub(crate) mod context_dataflow;
mod continuity;
pub(crate) mod continuity_sessions;
mod gate;
mod gate_stage;
pub(crate) mod gate_approval;
pub(crate) mod gate_verification;
pub(crate) mod gate_failure;
pub(crate) mod gate_plan_checklist;
pub(crate) mod gate_plan_parser;
pub(crate) mod gate_exemptions;
pub(crate) mod gate_edit;
pub(crate) mod gate_edit_single;
pub(crate) mod gate_edit_batch;
mod gate_edit_modularity;
pub mod micro_rules;

fn extract_target(args: &Value) -> Option<String> {
    if let Some(p) = args.get("relative_path").or_else(|| args.get("file_path")).or_else(|| args.get("path")).and_then(|v| v.as_str()) {
        if let Some(sym) = args.get("target_symbol").or_else(|| args.get("symbol")).or_else(|| args.get("name")).and_then(|v| v.as_str()) {
            return Some(format!("{}#{}", p, sym));
        }
        return Some(p.to_string());
    }
    if let Some(sym) = args.get("target_symbol").or_else(|| args.get("symbol")).or_else(|| args.get("name")).and_then(|v| v.as_str()) {
        return Some(format!("#{}", sym));
    }
    if let Some(q) = args.get("query").or_else(|| args.get("alias_term")).or_else(|| args.get("key")).and_then(|v| v.as_str()) {
        let trimmed = q.trim();
        if trimmed.chars().count() > 60 {
            return Some(format!("{}...", helpers::truncate_chars(trimmed, 57)));
        }
        return Some(trimmed.to_string());
    }
    if let Some(st) = args.get("target_stage").or_else(|| args.get("stage")).and_then(|v| v.as_str()) {
        return Some(st.to_string());
    }
    if let Some(t) = args.get("task").and_then(|v| v.as_str()) {
        let trimmed = t.trim();
        if trimmed.chars().count() > 60 {
            return Some(format!("{}...", helpers::truncate_chars(trimmed, 57)));
        }
        return Some(trimmed.to_string());
    }
    if let Some(s) = args.get("skills").or_else(|| args.get("skill")).or_else(|| args.get("name")).or_else(|| args.get("skill_name")).or_else(|| args.get("identifier")) {
        if let Some(arr) = s.as_array() {
            let names: Vec<String> = arr.iter().filter_map(|v| v.as_str().map(skills::clean_skill_identifier)).filter(|c| !c.is_empty()).collect();
            if !names.is_empty() {
                let joined = names.join(", ");
                return Some(if joined.chars().count() > 60 { format!("{}...", helpers::truncate_chars(&joined, 57)) } else { joined });
            }
        } else if let Some(st) = s.as_str() {
            let clean = skills::clean_skill_identifier(st);
            if !clean.is_empty() {
                return Some(if clean.chars().count() > 60 { format!("{}...", helpers::truncate_chars(&clean, 57)) } else { clean });
            }
        }
    }
    None
}

pub fn handle_tool_call(
    name: &str,
    arguments: Value,
    state: &mut ServerState,
) -> Result<Value, (i32, String)> {
    info!("Handling tool call: {}", name);
    ensure_not_cancelled(state)?;

    let start_time = std::time::Instant::now();
    let target = extract_target(&arguments);
    let op = if name == "task_pipeline" {
        let raw_p = arguments.get("phase").and_then(|v| v.as_str());
        let raw_t = arguments.get("task").and_then(|v| v.as_str()).unwrap_or("");
        Some(pipeline::infer_or_normalize_phase(raw_p, raw_t))
    } else {
        arguments
            .get("operation")
            .or_else(|| arguments.get("action"))
            .or_else(|| arguments.get("phase"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                if name == "select_skills" || name == "select_skill" {
                    let is_skip = |s: &str| matches!(s.trim().to_ascii_lowercase().as_str(), "none" | "null" | "skip" | "no skills" | "n/a" | "cancel");
                    let skills_val = arguments
                        .get("skills")
                        .or_else(|| arguments.get("skill"))
                        .or_else(|| arguments.get("name"))
                        .or_else(|| arguments.get("skill_name"))
                        .or_else(|| arguments.get("identifier"));
                    if let Some(arr) = skills_val.and_then(|v| v.as_array()) {
                        let names: Vec<String> = arr
                            .iter()
                            .filter_map(|v| v.as_str().map(skills::clean_skill_identifier))
                            .filter(|c| !c.is_empty() && !is_skip(c))
                            .collect();
                        if !names.is_empty() {
                            Some(names.join(", "))
                        } else {
                            Some("none".to_string())
                        }
                    } else if let Some(s) = skills_val.and_then(|v| v.as_str()) {
                        let clean = skills::clean_skill_identifier(s);
                        if !clean.is_empty() && !is_skip(&clean) {
                            Some(clean)
                        } else {
                            Some("none".to_string())
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
    };

    let explicit_proj = arguments
        .get("project_path")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    
    match handle_tool_call_internal(name, arguments, state) {
        Ok(mut val) => {
            let duration = start_time.elapsed().as_millis() as u64;

            let resolved_proj = detect_project_path(explicit_proj.as_deref().unwrap_or(""), state);
            let proj_path = resolved_proj.to_str();
            micro_rules::inject_tool_micro_rule_once(name, proj_path, state, &mut val);

            // Universal token optimization & compression across all MCP tool responses
            let opt_enabled = std::env::var("AGENT_GUIDANCE_TOKEN_OPT")
                .map(|v| v != "0")
                .unwrap_or(true);
            let skip_compression = name == "project_context"
                && matches!(
                    op.as_deref(),
                    Some(
                        "read"
                            | "cluster_read"
                            | "read_cluster"
                            | "read_and_authorize"
                            | "read_auth"
                            | "subgraph_bundle"
                            | "bundle"
                    )
                );

            let mut orig_tokens = 0;
            let mut opt_tokens = 0;

            if let Some(content_arr) = val.get_mut("content").and_then(|c| c.as_array_mut()) {
                for item in content_arr.iter_mut() {
                    if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                        let orig = estimate_tokens(text, false) as u64;
                        orig_tokens += orig;
                        if opt_enabled && !skip_compression {
                            let compressed = compress_markdown(text);
                            let opt = estimate_tokens(&compressed, false) as u64;
                            opt_tokens += opt;
                            if let Some(obj) = item.as_object_mut() {
                                obj.insert("text".to_string(), Value::String(compressed));
                            }
                        } else {
                            opt_tokens += orig;
                        }
                    }
                }
            }

            let orig_tokens = state.last_raw_baseline_tokens.take().unwrap_or(orig_tokens).max(opt_tokens);
            state.record_call(orig_tokens, opt_tokens);
            let logged_proj = resolved_proj.to_string_lossy();
            crate::mcp::db::log_tool_call(name, op.as_deref(), target.as_deref(), orig_tokens, opt_tokens, duration, None, Some(logged_proj.as_ref()));
            Ok(val)
        }
        Err(err) => {
            let duration = start_time.elapsed().as_millis() as u64;
            let resolved_proj = detect_project_path(explicit_proj.as_deref().unwrap_or(""), state);
            let logged_proj = resolved_proj.to_string_lossy();
            crate::mcp::db::log_tool_call(name, op.as_deref(), target.as_deref(), 0, 0, duration, Some(&err.1), Some(logged_proj.as_ref()));
            Err(err)
        }
    }
}

fn handle_tool_call_internal(
    name: &str,
    arguments: Value,
    state: &mut ServerState,
) -> Result<Value, (i32, String)> {
    let op_owned = arguments
        .get("operation")
        .or_else(|| arguments.get("action"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let raw_result = match name {
        "task_pipeline" => pipeline::handle(arguments, state),
        "select_skills" | "select_skill" => skills::handle(arguments, state),
        "guidance" => guidance::handle(arguments, state),
        "project_context" => context::handle(arguments, state),
        "session_continuity" => continuity::handle(arguments, state),
        "workflow_gate" => gate::handle(arguments, state),
        _ => Err((-32601, format!("Method not found: {}", name))),
    }?;

    Ok(serde_json::json!({
        "content": [
            {
                "type": "text",
                "text": raw_result
            }
        ],
        "structuredContent": build_structured_content(name, &op_owned, &raw_result, state)
    }))
}

pub(crate) fn build_structured_content(
    tool_name: &str,
    op: &str,
    raw_text: &str,
    state: &ServerState,
) -> Value {
    // Inspect only the leading response header lines so source code containing
    // literal "Status: BLOCKED" (e.g. from project_context read) never causes a false block.
    let is_workflow_tool = matches!(tool_name, "workflow_gate" | "task_pipeline");
    let header_lines = raw_text.lines().take(8);
    let mut is_blocked = false;
    let mut is_partial = false;
    for line in header_lines {
        let t = line.trim_start();
        if t.starts_with("Status: PARTIAL_PASSED") || t.starts_with("- Status: PARTIAL_PASSED") {
            is_partial = true;
        }
        if t.starts_with("Status: BLOCKED")
            || t.starts_with("- Status: BLOCKED")
            || t.starts_with("PRIORITY_REQUIRED")
            || t.starts_with("WORKFLOW_STAGE_BLOCKED")
            || t.starts_with("SKILL_PROPOSAL_PENDING")
            || t.starts_with("ARCHITECTURE_GATE_BLOCKED")
            || t.starts_with("FAST_PATH_HIGH_RISK_BLOCKED")
            || t.starts_with("CONCURRENT_EDIT_CONFLICT")
            || t.starts_with("PATH_TRAVERSAL_PROHIBITED")
            || t.starts_with("HIGH_RISK_JUSTIFICATION_REQUIRED")
            || t.starts_with("REUSE_ABSTRACTION_CHECK_REQUIRED")
            || t.starts_with("RELATIVE_PATH_REQUIRED")
            || t.starts_with("Error:")
            || t.starts_with("Security Error:")
            || t.starts_with("Failed to ")
        {
            is_blocked = true;
            break;
        }
    }
    if is_workflow_tool && !is_blocked {
        // Composite `approve_plan` / `advance` responses wrap batch authorization after line 8.
        if raw_text.contains("\nStatus: BLOCKED (0/") {
            is_blocked = true;
        } else if raw_text.contains("\nStatus: PARTIAL_PASSED (") {
            is_partial = true;
        }
    }
    let status = if is_blocked {
        "blocked"
    } else if is_partial {
        "partial"
    } else {
        "ok"
    };
    if is_workflow_tool {
        serde_json::json!({
            "tool": tool_name,
            "operation": op,
            "status": status,
            "stage": state.workflow_stage,
            "plan_approved": state.plan_approved,
            "edit_allowed": state.is_edit_allowed(),
            "fix_attempts": state.fix_attempts,
            "verification_passed": state.verification_passed,
            "pending_checklist_count": state.pending_checklist_items().len()
        })
    } else {
        serde_json::json!({
            "tool": tool_name,
            "operation": op,
            "status": status
        })
    }
}

#[cfg(test)]
#[path = "../tools_arch_tests.rs"]
mod arch_tests;

#[cfg(test)]
#[path = "../tools_gate_tests.rs"]
mod gate_tests;

#[cfg(test)]
#[path = "../tools_context_tests.rs"]
mod context_tests;

#[cfg(test)]
#[path = "../tools_context_tree_tests.rs"]
mod context_tree_tests;

#[cfg(test)]
#[path = "../tools_guidance_tests.rs"]
mod guidance_tests;

#[cfg(test)]
#[path = "../tools_skills_select_tests.rs"]
mod skills_select_tests;

#[cfg(test)]
#[path = "../tools_session_tests.rs"]
mod session_tests;

#[cfg(test)]
#[path = "../tools_read_tests.rs"]
mod read_tests;

#[cfg(test)]
#[path = "../tools_gate_batch_tests.rs"]
mod batch_tests;

#[cfg(test)]
#[path = "../tools_recent_tasks_tests.rs"]
mod recent_tasks_tests;

#[cfg(test)]
#[path = "../tools_context_cluster_tests.rs"]
mod cluster_tests;

#[cfg(test)]
#[path = "../tools_workspace_tests.rs"]
mod workspace_tests;
