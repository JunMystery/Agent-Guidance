use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:11998";
pub const DEFAULT_TIMEOUT_MS: u64 = 3500;
pub const DEFAULT_DASHBOARD_PORT: u16 = 11997;
pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AppConfig {
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub resilience: ResilienceConfig,
    #[serde(default)]
    pub dashboard: DashboardConfig,
    #[serde(default)]
    pub tool_rules: ToolRulesConfig,
    #[serde(default)]
    pub ml: GlobalMlConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GlobalMlConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_onnx_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_local_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_pooling: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_prompt_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_max_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reranker_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reranker_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reranker_onnx_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reranker_local_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reranker_max_length: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServerConfig {
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_protocol")]
    pub protocol: String,
    #[serde(default = "default_url")]
    pub url: String,
    #[serde(default, skip_serializing)]
    pub api_key: String,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshTunnelConfig>,
}

fn default_mode() -> String {
    "local".to_string()
}

fn default_protocol() -> String {
    "http".to_string()
}

fn default_url() -> String {
    DEFAULT_SERVER_URL.to_string()
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            mode: default_mode(),
            protocol: default_protocol(),
            url: default_url(),
            api_key: String::new(),
            timeout_ms: default_timeout_ms(),
            ssh: None,
        }
    }
}

impl ServerConfig {
    pub fn is_remote(&self) -> bool {
        self.mode.eq_ignore_ascii_case("remote")
    }

    pub fn endpoint_url(&self, endpoint: &str) -> String {
        let base = self.url.trim_end_matches('/');
        let path = endpoint.trim_start_matches('/');
        format!("{}/{}", base, path)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SshTunnelConfig {
    pub host: String,
    pub user: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    #[serde(default)]
    pub identity_file: String,
    #[serde(default = "default_ssh_remote_port")]
    pub remote_port: u16,
}

fn default_ssh_port() -> u16 {
    22
}

fn default_ssh_remote_port() -> u16 {
    11998
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResilienceConfig {
    #[serde(default = "default_true")]
    pub fallback_to_local: bool,
    #[serde(default = "default_true")]
    pub cache_vectors: bool,
}

fn default_true() -> bool {
    true
}

impl Default for ResilienceConfig {
    fn default() -> Self {
        Self {
            fallback_to_local: true,
            cache_vectors: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DashboardConfig {
    #[serde(default = "default_dashboard_port")]
    pub port: u16,
    #[serde(default = "default_bind_addr")]
    pub bind: String,
    #[serde(default = "default_true")]
    pub auto_open: bool,
}

fn default_dashboard_port() -> u16 {
    DEFAULT_DASHBOARD_PORT
}

fn default_bind_addr() -> String {
    DEFAULT_BIND_ADDR.to_string()
}

impl Default for DashboardConfig {
    fn default() -> Self {
        Self {
            port: default_dashboard_port(),
            bind: default_bind_addr(),
            auto_open: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolRuleItem {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub rule: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl ToolRuleItem {
    pub const CURRENT_SCHEMA_VERSION: u32 = 7;

    pub fn new(enabled: bool, rule: impl Into<String>) -> Self {
        Self {
            enabled,
            rule: rule.into(),
            schema_version: Some(Self::CURRENT_SCHEMA_VERSION),
            source: None,
        }
    }

    pub fn new_default(enabled: bool, rule: impl Into<String>) -> Self {
        Self {
            enabled,
            rule: rule.into(),
            schema_version: Some(Self::CURRENT_SCHEMA_VERSION),
            source: Some("default".to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ToolRulesConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_select_skills: Option<bool>,
    #[serde(default)]
    pub rules: HashMap<String, ToolRuleItem>,
}

impl ToolRulesConfig {
    pub const DEFAULT_AUTO_SELECT_SKILLS: bool = true;

    pub fn default_rules() -> HashMap<String, ToolRuleItem> {
        let mut m = HashMap::new();
        m.insert(
            "task_pipeline".to_string(),
            ToolRuleItem::new_default(
                true,
                "CALL FIRST before coding (pass task/query in concise English; keep user replies in user's language). Critically challenge flawed premises, hidden risks, or unjustified scope with trade-offs upfront; avoid over-engineering (smallest complete change, no speculative wrappers/traits/knobs for 1 caller); trace related features, overlapping impacts & function edge cases; stay on every approved plan item until fully complete and verified (no premature stop). Check existing base classes, abstract classes, interfaces, traits/protocols, shared modules, and reusable assets before proposing new files/classes.",
            ),
        );
        m.insert(
            "select_skills".to_string(),
            ToolRuleItem::new_default(
                true,
                "Auto Skill Selection is ON by default (toggle in Dashboard #rules): when ON, auto-pick and load only genuinely relevant matched skills without ask_question; when OFF, load only user-confirmed skills.",
            ),
        );
        m.insert(
            "guidance".to_string(),
            ToolRuleItem::new_default(
                true,
                "Lookup architecture standards, official docs, isolate tests from live/prod data, and add tests for new logic/bug fixes (skip docs/trivial/covered refactors). Verify EVERY user requirement and cross-feature regression empirically (always pass explicit `exit_code` to `pass_verification` when a `verification_command` is registered) + run static linters (clippy/eslint/ruff/golangci-lint)—self-repair failing related files and never report completion early while any requirement or overlapping impact remains unverified.",
            ),
        );
        m.insert(
            "project_context".to_string(),
            ToolRuleItem::new_default(
                true,
                "Clear Native-vs-MCP boundary: use Native `read_file`/`rg` for known-path/line reads (incl. docs/configs/logs and pre-edit reads) and exact literal search. Use MCP `project_context` for semantic discovery (`search`, `graph_rag`, `navigate`), impact/graph (`callers`, `callees`, `references`, `blast_radius`, `data_flow`, `reusable`, `subgraph_bundle`), and `symbols` outlines on large files (>400L) before reading exact lines natively. Decouple edits from reads: authorize via `approve_plan` or batch `workflow_gate(action=\"authorize_edit\", relative_paths=[...])`.",
            ),
        );
        m.insert(
            "workflow_gate".to_string(),
            ToolRuleItem::new_default(
                true,
                "Include Critical Challenge/Trade-offs, Cross-Feature Impact, Edge Cases & Failure Modes (when touching source code), and `- [ ]` checklist sections in `implementation_plan.md` (enforced by `PLAN_CRITIQUE_REQUIRED` & `PLAN_INCOMPLETE`). Favor the smallest complete change over speculative abstractions. Batch-authorize all affected files upfront (including dependents/co-change files); stay on every approved checklist item end-to-end and self-repair failing related files before reporting done (no premature stop). `REUSE_ABSTRACTION_REMINDER` flags matching base classes, interfaces, traits/protocols, or shared modules before creating new standalone code (opt-in read check via `[workflow] require_reuse_justification = true`).",
            ),
        );
        m.insert(
            "session_continuity".to_string(),
            ToolRuleItem::new_default(
                true,
                "Save milestones, track remaining plan checklist items, open critical-review trade-offs, and cross-feature impact notes across handoffs so multi-turn work finishes end-to-end without dropping items.",
            ),
        );
        m
    }

    pub fn get_rule(&self, tool_name: &str) -> Option<&ToolRuleItem> {
        self.rules.get(tool_name)
    }

    /// Auto-upgrades unmodified default rule entries (via `source == "default"` or legacy exact match).
    pub fn upgrade_legacy_rule(tool_name: &str, item: &ToolRuleItem) -> ToolRuleItem {
        if item.source.as_deref() == Some("default")
            && item.schema_version.unwrap_or(0) < ToolRuleItem::CURRENT_SCHEMA_VERSION
            && let Some(new_default) = Self::default_rules().get(tool_name)
        {
            return ToolRuleItem::new_default(item.enabled, new_default.rule.clone());
        }
        if item.source.as_deref() == Some("custom") {
            return item.clone();
        }
        let legacy: &[&str] = match tool_name {
            "task_pipeline" => &[
                "CALL FIRST before coding. Reset phase state, detect architecture, and verify modularity blueprint (<300 LOC cap across all phases).",
                "CALL FIRST before coding. Reset phase state, detect architecture, group by domain/feature, and treat 300 LOC as a soft cohesion limit (prioritize functions <= 60 LOC, cyclomatic <= 10, cognitive <= 15, nesting <= 4).",
                "CALL FIRST before coding. Reset phase state, inspect real project topology, and respect project-adaptive soft cohesion thresholds.",
                "CALL FIRST before coding (pass task/query in concise English; keep user replies in user's language). Reset phase state, inspect real project topology, and respect project-adaptive soft cohesion thresholds.",
                "CALL FIRST before coding (pass task/query in concise English; keep user replies in user's language). Reset phase state, inspect real project topology, plan around reusable assets/components/functions over hardcoded code, and respect project-adaptive soft cohesion thresholds.",
                "CALL FIRST before coding (pass task/query in concise English; keep user replies in user's language). Critically challenge flawed premises, hidden risks, or unjustified scope with trade-offs upfront; trace related features & overlapping impacts; stay on every approved plan item until fully complete and verified (no premature stop). Plan around reusable assets/components/functions and project-adaptive cohesion.",
                "CALL FIRST before coding (pass task/query in concise English; keep user replies in user's language). Critically challenge flawed premises, hidden risks, or unjustified scope with trade-offs upfront; trace related features & overlapping impacts; stay on every approved plan item until fully complete and verified (no premature stop). Check existing base classes, abstract classes, interfaces, traits/protocols, shared modules, and reusable assets before proposing new files/classes.",
            ],
            "select_skills" => &[
                "Load only confirmed domain skills. Skip irrelevant skills to preserve context tokens.",
            ],
            "guidance" => &[
                "Lookup architecture standards, official docs, and run empirical verification commands before claiming success.",
                "Lookup architecture standards, official docs, and run empirical verification + static linters (clippy/eslint/ruff/golangci-lint) before claiming success.",
                "Lookup architecture standards, official docs, isolate tests from live/prod data, and run empirical verification + static linters (clippy/eslint/ruff/golangci-lint) before claiming success.",
                "Lookup architecture standards, official docs, isolate tests from live/prod data, add tests for new logic/bug fixes (skip docs/trivial/covered refactors), and run empirical verification + static linters (clippy/eslint/ruff/golangci-lint) before claiming success.",
                "Lookup architecture standards, official docs, isolate tests from live/prod data, and add tests for new logic/bug fixes (skip docs/trivial/covered refactors). Verify EVERY user requirement and cross-feature regression empirically + run static linters (clippy/eslint/ruff/golangci-lint)—self-repair failing related files and never report completion early while any requirement or overlapping impact remains unverified.",
            ],
            "project_context" => &[
                "Read bounded code (max 300 LOC). Files >= 300 LOC are monolithic: decompose into sub-modules (< 150 LOC) rather than adding code.",
                "Read bounded code (max 300 lines/read for token budget). Files > 300 LOC trigger a soft cohesion check; prioritize splitting long/complex functions and grouping by domain/feature.",
                "Read bounded code (function-aware: default 400L whole-file, up to 800L per symbol). Review cohesion, function complexity, and repo conventions rather than splitting blindly.",
                "Read bounded code (function-aware: default 400L whole-file, up to 800L per symbol). Search existing shared helpers, UI components, design tokens/assets, and configs before creating new code. Review cohesion, function complexity, and repo conventions rather than splitting blindly.",
                "Read bounded code (function-aware: default 400L whole-file, up to 800L per symbol). Search existing shared helpers, UI components, design tokens/assets, and configs first. Before editing any feature/logic, reason through related features, shared state/configs, callers/callees, and overlapping side effects (use references/blast_radius). Review cohesion and repo conventions rather than splitting blindly.",
                "Read bounded code (function-aware: default 400L whole-file, up to 800L per symbol). Search and inspect existing base classes, abstract classes, interfaces, traits/protocols, shared helpers, UI components, design tokens/assets, and configs (`operation=\"reusable\"`) before creating new code. Before editing any feature/logic, reason through related features, shared state/configs, callers/callees, and overlapping side effects (use references/blast_radius). Review cohesion and repo conventions rather than splitting blindly.",
                "MCP-first for discovery, impact/blast_radius, reuse audit (`operation=\"reusable\"`), skeletons, symbol slices, and pre-edit reads with `authorize=true` (default 400L whole-file / 800L symbol; native `rg`/`read_file` permitted for pure literal search and non-edit/non-reuse reads). Search and inspect existing base classes, interfaces, traits/protocols, shared helpers, and tokens before creating new code. Before editing, trace related features, callers/callees, and overlapping side effects.",
                "MCP-first for discovery, impact/blast_radius, reuse audit (`operation=\"reusable\"`), skeletons, symbol slices, and pre-edit reads with `authorize=true` (default 400L whole-file / 800L symbol; native `rg`/`read_file` permitted for pure literal search and non-edit/non-reuse reads). Reuse existing base classes, interfaces, traits/protocols, shared helpers, and tokens without inventing speculative wrappers/abstractions for a single caller. Before editing, trace related features, callers/callees, boundary/error cases, and overlapping side effects.",
            ],
            "workflow_gate" => &[
                "Always authorize file edits (prefer batch). Files >= 300 LOC require paired batch auth with new sub-module file(s) (< 150 LOC).",
                "Batch-authorize file edits upfront. 300 LOC is a soft warning—review cohesion, function size/complexity, and domain grouping instead of splitting blindly.",
                "Batch-authorize file edits upfront. Thresholds adapt to the project (.agent-guidance.toml / calibrated baseline)—split only by real repo structure and cohesion.",
                "Batch-authorize file edits upfront. Prefer reusable UI components, design tokens/assets, parameterized functions, and data-driven configs/constants over hardcoded code across all GUIs and languages (reuse existing first; avoid premature over-abstraction). Thresholds adapt to the project (.agent-guidance.toml / calibrated baseline)—split only by real repo structure and cohesion.",
                "Include Critical Challenge/Trade-offs, Cross-Feature Impact, and `- [ ]` checklist sections in `implementation_plan.md` (enforced by `PLAN_CRITIQUE_REQUIRED` & `PLAN_INCOMPLETE`). Batch-authorize all affected files upfront (including dependents/co-change files); stay on every approved checklist item end-to-end and self-repair failing related files before reporting done (no premature stop). Prefer reusable components/tokens/parameterized functions over hardcoded code.",
                "Include Critical Challenge/Trade-offs, Cross-Feature Impact, and `- [ ]` checklist sections in `implementation_plan.md` (enforced by `PLAN_CRITIQUE_REQUIRED` & `PLAN_INCOMPLETE`). Batch-authorize all affected files upfront (including dependents/co-change files); stay on every approved checklist item end-to-end and self-repair failing related files before reporting done (no premature stop). `REUSE_ABSTRACTION_REMINDER` flags matching base classes, interfaces, traits/protocols, or shared modules before creating new standalone code (opt-in read check via `[workflow] require_reuse_justification = true`).",
            ],
            "session_continuity" => &[
                "Save milestones, record high-signal learnings, and summarize state across agent handoffs.",
            ],
            _ => &[],
        };
        if legacy.iter().any(|old_text| item.rule.trim() == *old_text)
            && let Some(new_default) = Self::default_rules().get(tool_name)
        {
            return ToolRuleItem::new_default(item.enabled, new_default.rule.clone());
        }
        item.clone()
    }
}
