use serde_json::{Value, json};

pub fn get_tools_list() -> Value {
    json!({
        "tools": [
            tool_task_pipeline(),
            tool_select_skills(),
            tool_guidance(),
            tool_project_context(),
            tool_workflow_gate(),
            tool_session_continuity(),
        ]
    })
}

fn tool_task_pipeline() -> Value {
    json!({
        "name": "task_pipeline",
        "description": "Call first: init workspace, detect architecture, auto-load high-confidence skills, or activate Minor Fast-Path.",
        "annotations": {
            "title": "Initialize Task Pipeline",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "task": { "type": "string", "description": "Concise English goal" },
                "project_path": { "type": "string", "description": "Absolute repo path" },
                "conversation_id": { "type": "string", "description": "Session ID" },
                "parent_conversation_id": { "type": "string", "description": "Approved parent session ID" },
                "phase": { "type": "string", "enum": ["plan", "build", "implement", "fix", "test", "debug", "review", "refactor"] },
                "is_minor": { "type": "boolean", "description": "Minor Fast-Path" }
            },
            "required": ["task", "project_path", "phase"]
        }
    })
}

fn tool_select_skills() -> Value {
    json!({
        "name": "select_skills",
        "description": "Load domain skills (sliced inline); manual mode requires user_confirmed=true.",
        "annotations": {
            "title": "Load Selected Skills",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "skills": { "type": "array", "items": { "type": "string" } },
                "task": { "type": "string" },
                "project_path": { "type": "string" },
                "conversation_id": { "type": "string", "description": "Session ID" },
                "user_confirmed": { "type": "boolean" },
                "autonomous": { "type": "boolean" },
                "user_message": { "type": "string" }
            },
            "required": ["skills"]
        }
    })
}

fn tool_guidance() -> Value {
    json!({
        "name": "guidance",
        "description": "Skill catalog search, reference docs, pre-code blueprints, and verification contracts.",
        "annotations": {
            "title": "Standards & Skill Guidance",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "operation": {
                    "type": "string",
                    "enum": ["search", "list", "get", "docs", "workflow", "ui_ux", "precode", "verify", "analytics", "reindex"]
                },
                "query": { "type": "string" },
                "topic": { "type": "string" },
                "limit": { "type": "integer" },
                "files": { "type": "array", "items": { "type": "string" } },
                "verification_command": { "type": "string", "description": "Verify command" },
                "expected_output_keyword": { "type": "string", "description": "Expected substring" },
                "project_path": { "type": "string" },
                "conversation_id": { "type": "string", "description": "Session ID" }
            },
            "required": ["operation"]
        }
    })
}

fn tool_project_context() -> Value {
    json!({
        "name": "project_context",
        "description": "Code Graph & GraphRAG: semantic search, AST outlines, callers/references/impact, data_flow, reusable audit, and bounded reads.",
        "annotations": {
            "title": "Codebase Context & GraphRAG",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "operation": {
                    "type": "string",
                    "enum": ["search", "graph_rag", "read", "symbols", "references", "callers", "callees", "blast_radius", "definition", "type_definition", "tree", "architecture", "reindex", "reusable", "learn_alias", "enrich_graph", "semantic_query", "navigate", "subgraph_bundle", "data_flow"]
                },
                "mode": { "type": "string", "enum": ["global", "local", "drift", "basic"] },
                "project_path": { "type": "string" },
                "conversation_id": { "type": "string", "description": "Session ID" },
                "query": { "type": "string" },
                "intent": { "type": "string", "enum": ["auto", "logic", "guidance"] },
                "relative_path": { "type": "string" },
                "relative_paths": { "type": "array", "items": { "type": "string" } },
                "target_symbol": { "type": "string" },
                "loc_budget": { "type": "integer", "description": "50..1200 (default 250)" },
                "limit": { "type": "integer", "description": "1..200 (default 20)" },
                "max_depth": { "type": "integer", "description": "1..5 (default 3)" },
                "start_line": { "type": "integer" },
                "end_line": { "type": "integer" },
                "alias_term": { "type": "string" },
                "resolved_symbol": { "type": "string" },
                "resolved_line": { "type": "integer" },
                "agent_id": { "type": "string" },
                "edges": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "source": { "type": "string" },
                            "target": { "type": "string" },
                            "relation": { "type": "string" },
                            "description": { "type": "string" },
                            "confidence": { "type": "number" }
                        },
                        "required": ["source", "target"]
                    }
                },
                "summaries": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "module_path": { "type": "string" },
                            "title": { "type": "string" },
                            "summary": { "type": "string" },
                            "tags": { "type": "string" }
                        },
                        "required": ["module_path", "title", "summary"]
                    }
                },
                "scope": { "type": "string", "enum": ["all", "files", "symbols", "edges", "content", "linked"] },
                "view_mode": { "type": "string", "enum": ["auto", "full", "skeleton", "zoom", "slice"] },
                "authorize": { "type": "boolean" },
                "line_numbers": { "type": "boolean" },
                "justification": { "type": "string" },
                "architecture_pattern": { "type": "string", "enum": ["Auto", "Clean_Architecture", "Layered_Architecture", "Package_By_Feature", "Orchestrator", "CLI_Pipeline", "Flat_Library"] },
                "allow_cross_workspace": { "type": "boolean" }
            },
            "required": ["operation", "project_path"]
        }
    })
}

fn tool_workflow_gate() -> Value {
    json!({
        "name": "workflow_gate",
        "description": "Enforce plan validation/approval, batch edit leases, verification (with auto-advance to Proposal), stage checks, and snapshot rollback.",
        "annotations": {
            "title": "Workflow & Edit Safety Gate",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["check", "status", "validate_plan", "set_stage", "set_architecture", "authorize_edit", "advance", "rollback", "approve_plan", "approve", "pass_verification", "invalidate", "sync_file"]
                },
                "target_stage": { "type": "string" },
                "user_message": { "type": "string" },
                "user_confirmed": { "type": "boolean" },
                "project_path": { "type": "string" },
                "conversation_id": { "type": "string", "description": "Session ID" },
                "relative_path": { "type": "string" },
                "relative_paths": { "type": "array", "items": { "type": "string" } },
                "risk_level": { "type": "string", "enum": ["LOW", "MEDIUM", "HIGH"] },
                "justification": { "type": "string" },
                "architecture_pattern": { "type": "string", "enum": ["Auto", "Clean_Architecture", "Layered_Architecture", "Package_By_Feature", "Orchestrator", "CLI_Pipeline", "Flat_Library"] },
                "allow_cross_workspace": { "type": "boolean" },
                "artifact_path": { "type": "string" },
                "completed_items": { "type": "array", "items": { "type": "string" } },
                "verification_command": { "type": "string", "description": "Verify command" },
                "expected_output_keyword": { "type": "string", "description": "Expected substring" },
                "verification_output": { "type": "string" },
                "exit_code": { "type": "integer", "description": "0 on pass" },
                "auto_advance": { "type": "boolean", "description": "Default true" }
            },
            "required": ["action"]
        }
    })
}

fn tool_session_continuity() -> Value {
    json!({
        "name": "session_continuity",
        "description": "Save/load/switch sessions, record learnings, emit handoff notes, and diff session edits.",
        "annotations": {
            "title": "Session Continuity & Snapshots",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "operation": {
                    "type": "string",
                    "enum": ["save", "load", "clear", "learn", "handoff", "diff", "changes", "list", "sessions", "switch"]
                },
                "project_path": { "type": "string" },
                "session_id": { "type": "string" },
                "conversation_id": { "type": "string", "description": "Session ID" },
                "learning": { "type": "string" },
                "category": { "type": "string", "enum": ["build_test", "environment", "architecture", "domain_rule", "general"] },
                "pinned": { "type": "boolean" },
                "next_action": { "type": "string" },
                "all": { "type": "boolean" }
            },
            "required": ["operation", "project_path"]
        }
    })
}
