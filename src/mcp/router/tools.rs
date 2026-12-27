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
                "description": "CALL FIRST before any coding task. Initializes workspace context, resets phase state, detects architecture, checks adaptive cohesion blueprint, and bundles skill discovery (Auto Skill Selection ON by default, toggleable in Dashboard #rules) in ONE call. You MUST pass project_path and phase.",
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
                        "task": { "type": "string", "description": "Concise English task description or goal (if user wrote in another language, translate into concise English for fast vector search while keeping your replies and ask_question options in the user's language)" },
                        "project_path": { "type": "string", "description": "Absolute path of your active working repository (e.g. 'E:/Github/Device-Ping')" },
                        "conversation_id": { "type": "string", "description": "Optional native conversation or session UUID from host IDE/Agent to bind session state" },
                        "phase": { "type": "string", "enum": ["plan", "build", "implement", "fix", "test", "debug", "review", "refactor"], "description": "Active development phase for per-phase context reset" },
                        "is_minor": { "type": "boolean", "description": "Explicitly request Minor Task Fast-Path Exemption (single-file typos/docs/trivial patches)" }
                    },
                    "required": ["task", "project_path", "phase"]
                }
    })
}

fn tool_select_skills() -> Value {
    json!({
                "name": "select_skills",
                "description": "Load proposed or catalog skills into the active conversation context. Returns compressed SKILL.md contents inline. When Auto Skill Selection is ON (default, toggleable in Dashboard #rules), call directly with genuinely relevant skill names (or [] to skip) without prompting the user; when OFF, user confirmation via user_confirmed=true is required.",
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
                        "skills": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Skill names to load (e.g. ['android-clean-architecture', 'error-handling']). Pass empty array [] to proceed without loading skills."
                        },
                        "task": {
                            "type": "string",
                            "description": "Optional active task description in concise English to trigger semantic slicing and extract top relevant skill sections (saving ~70% tokens)"
                        },
                        "project_path": {
                            "type": "string",
                            "description": "Absolute path of active repository workspace"
                        },
                        "user_confirmed": {
                            "type": "boolean",
                            "description": "Whether user explicitly confirmed/selected the skills (required only when Auto Skill Selection is toggled OFF in Dashboard #rules)"
                        },
                        "autonomous": {
                            "type": "boolean",
                            "description": "Bypass interactive user confirmation for autonomous/headless subagents"
                        },
                        "user_message": {
                            "type": "string",
                            "description": "Optional message or feedback from the user regarding skill selection"
                        }
                    },
                    "required": ["skills"]
                }
    })
}

fn tool_guidance() -> Value {
    json!({
                "name": "guidance",
                "description": "Standards catalog, 2-stage vector search across embedded and workspace skills, pre-code architecture blueprints, and empirical verification contracts.",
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
                            "enum": ["search", "list", "get", "docs", "workflow", "ui_ux", "precode", "verify", "analytics", "reindex"],
                            "description": "Operation to perform: 'search' (hybrid candidate selection + LLM cross-encoder rerank), 'list' (list all skills), 'get' (fetch skill content), 'docs' (framework & library reference docs), 'workflow' (development workflow guides), 'ui_ux' (UI/UX design principles), 'precode' (pre-coding blueprint & contract check), 'verify' (anti-hallucination verification contract), 'analytics' (project skill usage analytics), or 'reindex' (regenerate local passage vector index)"
                        },
                        "query": { "type": "string", "description": "Concise English search query or keyword for 'search' operation (translate non-English user prompts first)" },
                        "topic": { "type": "string", "description": "Topic, skill name, or optional filter for 'get', 'docs', 'workflow', or 'list' operation" },
                        "limit": { "type": "integer", "description": "Maximum number of results to return for 'list' or 'search' operations" },
                        "files": { "type": "array", "items": { "type": "string" }, "description": "Files intended to modify for 'precode' check" },
                        "verification_command": { "type": "string", "description": "Command to run to verify the claim (e.g. 'cargo test', 'python -m pytest', 'git status')" },
                        "expected_output_keyword": { "type": "string", "description": "Keyword or substring that MUST appear in the command stdout/stderr to prove truth" },
                        "project_path": { "type": "string", "description": "Absolute path of active repository workspace" }
                    },
                    "required": ["operation"]
                }
    })
}

fn tool_project_context() -> Value {
    json!({
                "name": "project_context",
                "description": "MANDATORY code reader & GraphRAG engine for large repositories (5k-50k LOC). Combines lexical index, symbol index, and call graph. Replaces full-file dumps with function-aware bounded reads (default 400L whole-file / up to 800L per symbol, configurable via .agent-guidance.toml) and AST skeletons.",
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
                            "enum": ["search", "graph_rag", "read", "symbols", "references", "callers", "callees", "blast_radius", "definition", "type_definition", "tree", "architecture", "reindex", "reusable", "learn_alias", "enrich_graph", "semantic_query", "navigate", "subgraph_bundle", "data_flow"],
                            "description": "Operation to perform: 'search' (lexical + symbol search), 'graph_rag' (knowledge-graph RAG), 'read' (token-bounded single/multi-file reader with optional edit authorization), 'symbols' (outline of functions/classes), 'references' (symbol reference sites), 'callers' (find incoming calls), 'callees' (find outgoing dependencies), 'blast_radius' (impact analysis), 'definition' / 'type_definition' (LSP-style symbol definitions), 'tree' (directory structure), 'architecture' (detect codebase architecture pattern), 'reindex' (full code graph rebuild), 'reusable' (find existing base classes, interfaces, traits/protocols, shared helpers, and class/function semantic clones), 'learn_alias' (register natural language alias), 'enrich_graph' (inject semantic relations), 'semantic_query' (query semantic edges and domain summaries), 'navigate' (hierarchical code navigation), 'subgraph_bundle' (pack target function + 1-hop callers and callees into a single token-bounded multi-file context bundle), or 'data_flow' (bidirectional intra-procedural taint flow & dynamic dispatch trace)"
                        },
                        "mode": { "type": "string", "enum": ["global", "local", "drift", "basic"], "description": "Query mode for 'graph_rag' operation: 'global' (community summaries), 'local' (entity fan-out), 'drift' (dual-route), or 'basic'" },
                        "project_path": { "type": "string", "description": "Absolute path of your active working repository" },
                        "query": { "type": "string", "description": "Concise English search keyword, symbol name, or natural language query (translate non-English phrases first)" },
                        "intent": { "type": "string", "enum": ["auto", "logic", "guidance"], "description": "Search intent gating: 'auto' (heuristic classifier), 'logic' (boost source code, suppress markdown), or 'guidance' (boost documentation and skills, down-rank AST symbols)" },
                        "relative_path": { "type": "string", "description": "Relative file path within project (e.g. 'src/main.rs')" },
                        "relative_paths": { "type": "array", "items": { "type": "string" }, "description": "Batch clustered read: array of relative file paths to inspect together in a single turn" },
                        "target_symbol": { "type": "string", "description": "Specific function/class/struct/enum symbol to extract precisely" },
                        "loc_budget": { "type": "integer", "description": "Maximum LOC budget for subgraph_bundle (default: 250, clamped 50..1200)" },
                        "limit": { "type": "integer", "description": "Maximum entries for 'callers', 'callees', or 'references' (default: 50, clamped 1..200)" },
                        "max_depth": { "type": "integer", "description": "Maximum directory depth to scan for 'tree' operation (default: 3, max: 5)" },
                        "start_line": { "type": "integer", "description": "Start line number for 'read' operation (1-indexed)" },
                        "end_line": { "type": "integer", "description": "End line number for 'read' operation (1-indexed)" },
                        "alias_term": { "type": "string", "description": "The natural language term to learn as alias (for learn_alias)" },
                        "resolved_symbol": { "type": "string", "description": "The symbol name resolved from grep (for learn_alias)" },
                        "resolved_line": { "type": "integer", "description": "Line number of resolved symbol (for learn_alias)" },
                        "agent_id": { "type": "string", "description": "Identifier of the enriching agent (for enrich_graph, default: 'agent')" },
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
                            },
                            "description": "Array of semantic edges for enrich_graph: [{source, target, relation, description, confidence}]"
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
                            },
                            "description": "Array of domain summaries for enrich_graph: [{module_path, title, summary, tags}]"
                        },
                        "scope": { "type": "string", "enum": ["all", "files", "symbols", "edges", "content", "linked"], "description": "Scope filter for navigate operation: 'all' (default), 'files', 'symbols', 'edges', 'content', or 'linked'" },
                        "view_mode": { "type": "string", "enum": ["auto", "full", "skeleton", "zoom", "slice"], "description": "View mode for 'read' operation: 'auto' (default: skeleton above read cap, full within cap), 'full' (bounded by read cap: 400L whole-file / 800L symbol; does not bypass read_cap), 'skeleton' (AST structural outline), 'zoom'/'slice' (focused implementation with folded siblings)" },
                        "authorize": { "type": "boolean", "description": "Also request or queue edit authorization for the read target file(s)" },
                        "line_numbers": { "type": "boolean", "description": "Include L-prefixed line numbers in read output (default: true for cluster_read)" },
                        "justification": { "type": "string", "description": "Reason and test mitigation plan when authorize=true" },
                        "architecture_pattern": { "type": "string", "enum": ["Auto", "Clean_Architecture", "Layered_Architecture", "Package_By_Feature", "Orchestrator", "CLI_Pipeline", "Flat_Library"], "description": "Architecture pattern used when authorize=true" },
                        "allow_cross_workspace": { "type": "boolean", "description": "Explicitly allow read-authorization across external workspace boundaries" }
                    },
                    "required": ["operation", "project_path"]
                }
    })
}

fn tool_workflow_gate() -> Value {
    json!({
                "name": "workflow_gate",
                "description": "Manage active workflow stage ('check', 'status', 'validate_plan', 'set_stage', 'set_architecture', 'advance', 'approve_plan', 'pass_verification'), authorize code edit permissions with diff impact and reuse/abstraction reminders ('authorize_edit' / REUSE_ABSTRACTION_REMINDER; opt-in read gate via require_reuse_justification), or restore snapshots ('rollback').",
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
                        "action": { "type": "string", "enum": ["check", "status", "validate_plan", "set_stage", "set_architecture", "authorize_edit", "advance", "rollback", "approve_plan", "approve", "pass_verification", "invalidate", "sync_file"], "description": "Action to perform: 'check', 'status', 'validate_plan' (pre-approval check of critique, impact, and checklist), 'set_stage', 'set_architecture', 'authorize_edit', 'advance', 'rollback' (restore pre-edit session snapshot), 'approve_plan' (record plan approval), 'pass_verification' (reset fix attempts), or 'invalidate'/'sync_file' (write-through AST re-index for specific file)" },
                        "target_stage": { "type": "string", "description": "Target workflow stage to transition into: 'Context', 'Plan', 'Ask_Revise', 'Build', 'Test_Recheck', 'Fix', 'Proposal', or 'Review'" },
                        "user_message": { "type": "string" },
                        "user_confirmed": { "type": "boolean", "description": "Confirm plan approval or stage change (required for approve_plan)" },
                        "project_path": { "type": "string", "description": "Absolute path of working repository (for authorize_edit / advance / rollback)" },
                        "relative_path": { "type": "string", "description": "Specific file relative path to authorize edit on (triggers Code Graph Diff Impact Guard)" },
                        "relative_paths": { "type": "array", "items": { "type": "string" }, "description": "Batch authorization: array of relative file paths to authorize in a single turn (or pre-authorize at approve_plan)" },
                        "risk_level": { "type": "string", "enum": ["LOW", "MEDIUM", "HIGH"], "description": "Declared risk level for 'advance' (also accepted as optional metadata on 'authorize_edit')" },
                        "justification": { "type": "string", "description": "Reason and test mitigation plan for High Risk / Critical Hub edits, or explicit justification for pass_verification test-integrity exceptions" },
                        "architecture_pattern": { "type": "string", "enum": ["Auto", "Clean_Architecture", "Layered_Architecture", "Package_By_Feature", "Orchestrator", "CLI_Pipeline", "Flat_Library"], "description": "Declared architecture pattern (for authorize_edit / advance). Default is 'Auto' (auto-detects project architecture)." },
                        "allow_cross_workspace": { "type": "boolean", "description": "Explicitly permit modifying files outside the primary IDE workspace root" },
                        "artifact_path": { "type": "string", "description": "Optional path to implementation_plan.md for approve_plan auto-discovery" },
                        "completed_items": { "type": "array", "items": { "type": "string" }, "description": "Optional checklist item identifiers to mark complete when no disk plan artifact is tracked (exact or unique >=4-char match; when implementation_plan.md is tracked, mark [x] in the file directly)" },
                        "verification_output": { "type": "string", "description": "Optional command output text validated against expected_output_keyword during pass_verification" },
                        "exit_code": { "type": "integer", "description": "Shell exit code for pass_verification (required when verification_command is registered; non-zero blocks verification)" }
                    },
                    "required": ["action"]
                }
    })
}

fn tool_session_continuity() -> Value {
    json!({
                "name": "session_continuity",
                "description": "Persist, restore, or clear task session states, switch sessions, generate session modification diffs, record project learnings into .agent-context/learnings.md, or generate cross-agent handoff summaries.",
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
                            "enum": ["save", "load", "clear", "learn", "handoff", "diff", "changes", "list", "sessions", "switch"],
                            "description": "Operation to perform: 'save' (snapshot current session state), 'load' (restore most recent session state), 'clear' (erase all saved snapshots), 'learn' (record distilled project rule/knowledge), 'handoff' (generate cross-agent handoff protocol file), 'diff' (session file modification summary with line deltas), 'list' (list active and archived session states), or 'switch' (switch to target session ID)"
                        },
                        "project_path": {
                            "type": "string",
                            "description": "Absolute path of active repository workspace"
                        },
                        "session_id": {
                            "type": "string",
                            "description": "Target session ID to switch to (for 'switch' operation)"
                        },
                        "conversation_id": {
                            "type": "string",
                            "description": "Target conversation UUID to switch to or bind (alias for session_id)"
                        },
                        "learning": {
                            "type": "string",
                            "description": "The specific knowledge, insight, or rule to memorize (for 'learn' operation)"
                        },
                        "category": {
                            "type": "string",
                            "enum": ["build_test", "environment", "architecture", "domain_rule", "general"],
                            "description": "Category tag for the learning item (for 'learn' operation)"
                        },
                        "pinned": {
                            "type": "boolean",
                            "description": "Pin the learning item to protect it from FIFO eviction (for 'learn' operation)"
                        },
                        "next_action": {
                            "type": "string",
                            "description": "Recommended next action for incoming agent taking over the project (for 'handoff' operation)"
                        },
                        "all": {
                            "type": "boolean",
                            "description": "Whether to clear all saved sessions and snapshots (for 'clear' operation, default: false)"
                        }
                    },
                    "required": ["operation"]
                }
    })
}
