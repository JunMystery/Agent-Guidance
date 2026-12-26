use serde_json::Value;
use super::ServerState;

/// Returns true for the six concrete architecture patterns accepted by edit gates.
pub fn is_valid_architecture_pattern(pattern: &str) -> bool {
    matches!(
        pattern,
        "Clean_Architecture"
            | "Layered_Architecture"
            | "Package_By_Feature"
            | "Orchestrator"
            | "CLI_Pipeline"
            | "Flat_Library"
    )
}

fn workflow_gate_requires_priority(args: &Value) -> bool {
    let action = args
        .get("action")
        .and_then(|a| a.as_str())
        .unwrap_or("check");
    match action {
        "approve_plan" | "approve" | "authorize_edit" => true,
        "set_stage" => args
            .get("target_stage")
            .or_else(|| args.get("stage"))
            .and_then(|s| s.as_str())
            .is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "build" | "fix")),
        "advance" | "advance_stage" => {
            let target = args
                .get("target_stage")
                .or_else(|| args.get("stage"))
                .and_then(|s| s.as_str())
                .unwrap_or("Build");
            matches!(target.trim().to_ascii_lowercase().as_str(), "build" | "fix")
        }
        _ => false,
    }
}

fn is_non_edit_gate_or_continuity(tool_name: &str, args: &Value) -> bool {
    tool_name == "session_continuity"
        || (tool_name == "workflow_gate"
            && matches!(
                args.get("action").and_then(|a| a.as_str()).unwrap_or("check"),
                "check"
                    | "status"
                    | "validate_plan"
                    | "approve_plan"
                    | "approve"
                    | "set_stage"
                    | "advance"
                    | "advance_stage"
                    | "rollback"
                    | "set_architecture"
                    | "pass_verification"
                    | "invalidate"
                    | "sync_file"
            ))
}

impl ServerState {
    pub fn can_call_tool(&mut self, tool_name: &str, args: &Value) -> Result<(), String> {
        // 1. Unlocks gate tool and advances stage from Context to Plan
        if tool_name == "task_pipeline" {
            self.priority_gate_pass();
            if self.workflow_stage == "Context" {
                self.workflow_stage = "Plan".to_string();
            }
            return Ok(());
        }

        // 2. Whitelisted & Not Gated tools bypass priority gate check,
        //    except workflow_gate transitions into Build/Fix or approval/edit actions.
        let is_whitelisted_or_ungated = matches!(
            tool_name,
            "workflow_gate" | "session_continuity" | "select_skills" | "select_skill"
        );

        let gate_needs_priority =
            tool_name == "workflow_gate" && workflow_gate_requires_priority(args);

        if !is_whitelisted_or_ungated || gate_needs_priority {
            // Check Layer 2 / Layer 3 Priority Gate
            self.priority_gate_check()?;
        }

        if !self.pending_skill_proposals.is_empty() {
            let blocks_edit_gate = (tool_name == "workflow_gate"
                && matches!(
                    args.get("action").and_then(|a| a.as_str()),
                    Some("authorize_edit" | "advance" | "advance_stage" | "approve_plan" | "approve" | "set_stage")
                ))
                || (tool_name == "project_context"
                    && (args.get("authorize").and_then(|v| v.as_bool()).unwrap_or(false)
                        || args.get("pre_authorize").and_then(|v| v.as_bool()).unwrap_or(false)
                        || matches!(
                            args.get("operation").and_then(|o| o.as_str()),
                            Some("read_and_authorize" | "read_auth")
                        )));
            if blocks_edit_gate {
                let (auto_select, _) = crate::mcp::tools::micro_rules::resolve_auto_select_skills(
                    self.project_path.as_deref(),
                );
                let guidance = if auto_select {
                    "SKILL_PROPOSAL_PENDING: Pending skill proposals must be resolved by calling `select_skills(skills=[...])` (or `skills=[]` if none apply) before authorizing code edits or advancing past planning."
                } else {
                    "SKILL_PROPOSAL_PENDING: Pending skill proposals must be confirmed via `ask_question` and `select_skills` before authorizing code edits or advancing past planning."
                };
                return Err(guidance.to_string());
            }
        }

        // 3. Perform Stage Checks
        match self.workflow_stage.as_str() {
            "Context" => {
                if !is_whitelisted_or_ungated
                    && tool_name != "workflow_gate"
                    && tool_name != "session_continuity"
                {
                    return Err(format!(
                        "WORKFLOW_STAGE_BLOCKED: Tool '{}' is blocked in 'Context' stage. Call task_pipeline and workflow_gate(action=\"set_stage\", target_stage=\"Plan\") first.",
                        tool_name
                    ));
                }
                Ok(())
            }
            "Plan" => Ok(()),
            "Ask_Revise" => {
                if tool_name == "project_context" {
                    let op = args.get("operation").and_then(|o| o.as_str()).unwrap_or("");
                    let req_auth = args
                        .get("authorize")
                        .or_else(|| args.get("pre_authorize"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if req_auth
                        || matches!(
                            op,
                            "read_and_authorize"
                                | "read_auth"
                                | "search"
                                | "graph_rag"
                                | "navigate"
                                | "subgraph_bundle"
                                | "bundle"
                                | "data_flow"
                                | "dataflow"
                                | "symbols"
                                | "references"
                                | "structure"
                                | "callers"
                                | "incoming_calls"
                                | "callees"
                                | "outgoing_calls"
                        )
                    {
                        return Err(format!(
                            "WORKFLOW_STAGE_BLOCKED: Operation '{}' (or authorize=true) is blocked in 'Ask_Revise' stage.",
                            op
                        ));
                    }
                } else if tool_name == "guidance" {
                    let op = args.get("operation").and_then(|o| o.as_str()).unwrap_or("");
                    if op == "precode" || op == "verify" {
                        return Err(format!(
                            "WORKFLOW_STAGE_BLOCKED: Guidance operation '{}' is blocked in 'Ask_Revise' stage.",
                            op
                        ));
                    }
                }
                Ok(())
            }
            "Build" | "Fix" => {
                if !self.plan_approved && !is_non_edit_gate_or_continuity(tool_name, args) {
                    Err(format!(
                        "WORKFLOW_STAGE_BLOCKED: Tool execution in '{}' stage is blocked because plan_approved is false. Obtain user approval first.",
                        self.workflow_stage
                    ))
                } else if tool_name == "workflow_gate"
                    && args.get("action").and_then(|a| a.as_str()) == Some("authorize_edit")
                {
                    let arch_pattern = args
                        .get("architecture_pattern")
                        .and_then(|a| a.as_str())
                        .unwrap_or("");
                    if !matches!(arch_pattern, "" | "Auto" | "auto")
                        && !is_valid_architecture_pattern(arch_pattern)
                    {
                        Err("ARCHITECTURE_GATE_BLOCKED: You must provide a valid `architecture_pattern` ('Clean_Architecture', 'Layered_Architecture', 'Package_By_Feature', 'Orchestrator', 'CLI_Pipeline', 'Flat_Library', or 'Auto') in `workflow_gate(action=\"authorize_edit\")`.".to_string())
                    } else {
                        Ok(())
                    }
                } else {
                    Ok(())
                }
            }
            "Test_Recheck" => {
                if tool_name == "guidance" {
                    let op = args.get("operation").and_then(|o| o.as_str()).unwrap_or("");
                    if op == "precode" {
                        return Err("WORKFLOW_STAGE_BLOCKED: Operation 'precode' is blocked in 'Test_Recheck' stage.".to_string());
                    }
                }
                Ok(())
            }
            "Proposal" => {
                if tool_name == "project_context" {
                    let op = args.get("operation").and_then(|o| o.as_str()).unwrap_or("");
                    let req_auth = args
                        .get("authorize")
                        .or_else(|| args.get("pre_authorize"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if req_auth || matches!(op, "read_and_authorize" | "read_auth" | "structure" | "symbols") {
                        return Err(format!(
                            "WORKFLOW_STAGE_BLOCKED: Operation '{}' (or authorize=true) is blocked in 'Proposal' stage.",
                            op
                        ));
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
