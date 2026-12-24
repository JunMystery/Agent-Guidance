# Agent Guidance MCP Server

[![Releases](https://img.shields.io/github/v/release/JunMystery/Agent-Guidance?style=flat-square)](https://github.com/JunMystery/Agent-Guidance/releases)
[![Version](https://img.shields.io/badge/Version-v2.1.1-blue.svg?style=flat-square)](https://github.com/JunMystery/Agent-Guidance/releases/tag/v2.1.1)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg?style=flat-square)](LICENSE)

![Agent Guidance Hero Banner](docs/images/hero-banner.png)

> **The Architectural Conductor and Context Engine for AI Coding Agents.**
> Built in Rust for speed and low memory overhead, Agent Guidance supervises autonomous coding agents across **Claude Code, Cursor, Windsurf, Gemini CLI, GitHub Copilot, OpenCode, Codex, and Antigravity**. It combines a **Hierarchical Leiden GraphRAG** code index, **Tree-Sitter AST complexity analysis**, **LSP & Data-Flow tracing**, **629 embedded domain skills** via two-stage neural retrieval, **session-deduplicated MCP token compaction**, and a **real-time Web Command Deck**.

---

## Table of Contents

- [Why Agent Guidance?](#why-agent-guidance)
- [Quickstart & Installation](#quickstart--installation)
- [Supported IDEs & Setup Guides](#supported-ides--setup-guides)
- [Hierarchical GraphRAG, LSP & Data-Flow Engine](#hierarchical-graphrag-lsp--data-flow-engine)
- [Guardrail Lifecycle, AST Quality & Test Safety](#guardrail-lifecycle-ast-quality--test-safety)
- [MCP Token Compaction & Hybrid Skill Retrieval](#mcp-token-compaction--hybrid-skill-retrieval)
- [Dual-Role Topology (Local Client & Remote ML Worker)](#dual-role-topology-local-client--remote-ml-worker)
- [MCP Tool Suite Reference](#mcp-tool-suite-reference)
- [CLI Reference](#cli-reference)
- [Web Command Deck & Telemetry](#web-command-deck--telemetry)
- [Documentation Index](#documentation-index)
- [Contributing & License](#contributing--license)

---

## Why Agent Guidance?

AI coding agents frequently struggle on real repositories (5k–50k+ LOC): they dump huge source files into context, generate sprawling monolithic modules, repeat verbose boilerplate across turns, and get stuck in blind edit-fail loops. Agent Guidance replaces ad-hoc prompting with structural engineering guardrails:

| Capability | Without Agent Guidance | With Agent Guidance (v2.1.1) |
| :--- | :--- | :--- |
| **Modularity & Function Quality** | Agents write 800–1,500 LOC monoliths mixing persistence, routing, and UI logic in one file. | **Project-Adaptive Soft Cohesion & Polyglot AST Analyzer** (calibrated P80/P85 from `code_graph.db`, role multipliers, `.agent-guidance.toml` overrides, cohesion-first suppression, and repo-native split targets). |
| **Domain & Feature Cohesion** | Junk-drawer files (`utils.ts`, `helpers.py`, `services.go`) accumulate unrelated logic. | **Domain Cohesion Advisories** (`DOMAIN_COHESION_ADVISORY`) respect established directory conventions and suggest feature/domain colocation matching sibling layout. |
| **Codebase Onboarding** | Agents spend dozens of turns reading files linearly to guess call chains. | **Hierarchical GraphRAG + LSP + Data-Flow**: Level 0/1/2 community summaries, 1-hop `subgraph_bundle` (< 250 LOC), symbol definitions, and intra-procedural taint/dispatch tracing. |
| **MCP Token Budget & Compaction** | Tool responses repeat static rules, raw JSON templates, and full 500-line skill docs every turn. | **Token Compaction Engine + Function-Aware Reads**: Session-deduped `[Rule:...]` banners, telegraphic templates, AST skeleton folding (`400L` default / up to `800L` per symbol), and token-aware skill slicing. |
| **Skill Precision** | Unrelated checklists crowd the system prompt or dilute task instructions. | **Two-Stage Int8 ONNX Vector + Cross-Encoder Retrieval** (`Snowflake/snowflake-arctic-embed-s` + `ms-marco-MiniLM-L-6-v2`, 57 MB total, configurable `max_length` default `256`) over **629 embedded skills** + local/staged overrides with Auto Skill Selection toggle. |
| **Test & Data Safety** | Blind test commands touch live user configs or production databases; repair loops spin indefinitely. | **Empirical Verification Contracts (`guidance verify`)**, `TEST_SAFETY_VIOLATION` blockers, pre-edit rollback snapshots, and a **3-attempt Fix Circuit Breaker**. |
| **Runtime Footprint** | Running local neural models in every IDE window consumes gigabytes of RAM. | **Dual-Role Topology**: Thin local MCP client with SQLite FTS5 fallback + optional shared **Remote ML Worker** (`--server`, port `11998`) and shared **Daemon/Proxy** mode. |
| **Observability & Customization** | Hidden prompt rules and opaque token spend across agent sessions. | **Web Command Deck** (`http://127.0.0.1:11997`): live telemetry charts, interactive 3D/2D and radial edge-bundling code graph explorer, micro-rule editor, and staging skill registry. |

---

## Quickstart & Installation

Installers automatically detect and configure MCP client entries across supported IDEs and CLI coding agents.

### Universal NPX / GitHub Runner (Windows, macOS, Linux)

```bash
# Run directly from GitHub (fetches latest release/main):
npx -y github:JunMystery/Agent-Guidance

# Run interactive IDE setup wizard:
npx -y github:JunMystery/Agent-Guidance --setup

# Or install globally:
npm install -g github:JunMystery/Agent-Guidance
```

### Platform Native Installers

**Windows (PowerShell In-Memory — No ExecutionPolicy bypass required):**

```powershell
irm https://raw.githubusercontent.com/JunMystery/Agent-Guidance/main/scripts/install.ps1 | iex
```

**Linux / macOS (Bash & Curl):**

```bash
curl -fsSL https://raw.githubusercontent.com/JunMystery/Agent-Guidance/main/scripts/install.sh | bash
```

**macOS Homebrew:**

```bash
brew install JunMystery/tap/agent-guidance
```

### Build from Source (Cargo)

```bash
git clone https://github.com/JunMystery/Agent-Guidance.git
cd Agent-Guidance
cargo build --release
./target/release/agent-guidance --setup
```

Verify installation and binary integrity anytime:

```bash
agent-guidance --verify-setup
agent-guidance --fingerprint
```

> See [Installation Guide](docs/installation.md) and [Getting Started](docs/getting-started.md) for detailed post-install checks and troubleshooting.

---

## Supported IDEs & Setup Guides

Agent Guidance exposes a standard MCP stdio JSON-RPC server (with optional shared background `--daemon` / `--proxy` mode) compatible with all major AI coding environments:

| Client / Agent | Auto-Configured by `--setup` | Dedicated Guide |
| :--- | :--- | :--- |
| **Antigravity IDE** | Yes | [Antigravity Setup](docs/setup/antigravity-setup.md) |
| **Claude Code & Claude Desktop** | Yes | [Client Configuration](docs/setup/client-configuration.md) |
| **Cursor** | Yes | [Cursor Setup](docs/setup/cursor-setup.md) |
| **GitHub Copilot (VS Code)** | Yes | [Copilot Setup](docs/setup/copilot-setup.md) |
| **Google Gemini CLI** | Yes | [Gemini CLI Setup](docs/setup/gemini-cli-setup.md) |
| **Windsurf** | Yes | [Windsurf Setup](docs/setup/windsurf-setup.md) |
| **OpenCode & Codex** | Yes | [OpenCode Setup](docs/setup/opencode-setup.md) |
| **Multi-IDE Environments** | Shared Daemon / Proxy | [Multi-IDE Support](docs/integrations/multi-ide.md) |

---

## Hierarchical GraphRAG, LSP & Data-Flow Engine

Traditional coding agents waste large portions of their context window scanning directories and reading entire files to understand dependencies. Agent Guidance indexes repositories into a local SQLite code graph (`.agent-context/code_graph.db`) backed by Tree-sitter AST parsing and optional Language Server Protocol (LSP) queries:

![Hierarchical GraphRAG Architecture](docs/images/graphrag-architecture.png)

```text
+-------------------------------------------------------------------------------+
| LEVEL 0: MACRO SUBSYSTEMS (Detected Architecture Layer)                       |
|   [ Entrypoint / UI ]        [ Domain / Usecase ]        [ Infrastructure ]   |
+-----------+---------------------------+-----------------------------+---------+
            |                           |                             |
            v                           v                             v
+-------------------------------------------------------------------------------+
| LEVEL 1: FEATURE MODULES (Leiden Community Clusters)                          |
|   [ Auth Module ]            [ Workflow Gates ]          [ Graph DB Store ]   |
+-----------+-------------------------------------------------------------------+
            |
            v
+-------------------------------------------------------------------------------+
| LEVEL 2: MICRO CALL & DATA-FLOW GRAPH (AST Directed Edges + LSP)              |
|   handle_tool_call() ---> evaluate_read_authorization() ---> SQLite / FS      |
+-------------------------------------------------------------------------------+
```

### Key Context Capabilities (`project_context`)

- **Hierarchical Leiden GraphRAG (`operation="graph_rag"`)**:
  - `drift` *(default)*: Blends macro community summaries with micro AST symbol signatures.
  - `global`: High-level cross-module architectural reasoning.
  - `local`: Targeted symbol search with 1-hop and 2-hop dependency fan-out.
- **Subgraph Bundling (`operation="subgraph_bundle"`)**: Packs the target symbol definition together with its 1-hop inbound callers and 1-hop outbound callees into a single LOC-bounded snippet (default `loc_budget=250`, clamped `50..500`).
- **Bounded & Clustered Reads (`read`, `cluster_read`, `read_and_authorize`)**: Reads up to 8 files and 1,600 total lines in one turn (`400L` default cap; expands up to `800L` for `target_symbol`/`#symbol` and ranges covering a single enclosing AST function, configurable in `.agent-guidance.toml`). Whole-file reads exceeding the read cap switch to an **AST Structural Skeleton** unless a symbol or range is requested, backed by a session-scoped AST response cache (30s TTL).
- **6-Stage Search Cascade (`operation="search"`)**: Queries file matches, natural-language aliases (`learn_alias` / auto-learn), BM25 symbol FTS, vector symbols, full-text/RAG content, and **linked multi-project workspaces** (`linked:<project>/<path>`).
- **Intra-Procedural Data-Flow & Trait Dispatch (`operation="data_flow"`)**: Traces forward variable sinks, backward parameter sources, `implements_trait`, `implements_method`, and `dynamic_dispatch` edges.
- **LSP Precision (`definition`, `type_definition`, `references`)**: Delegates symbol lookup to a **persistent per-project LSP client pool** (`MAX_POOLED_SERVERS = 4`, `300s` idle TTL, live `didOpen`/`didChange`/`didClose` sync, `AGENT_GUIDANCE_LSP_TIMEOUT_MS`), with automatic fallback to Tree-sitter + FTS5.

> Full parameter reference in [Project Context Tools](docs/reference/project-context-tools.md).

---

## Guardrail Lifecycle, AST Quality & Test Safety

Agent Guidance enforces an explicit, recoverable engineering lifecycle rather than letting agents mutate code unchecked:

![Orchestrator Workflow & Safety Gates](docs/images/orchestrator-workflow.png)

```text
  [ User Request ]
         |
         v
  +---------------+     Minor task (is_minor / docs / typo)
  | task_pipeline | -----------------------------------------+
  +------+--------+                                          |
         | Standard flow                                     v
         v                                            [ Fast-Path Build ]
  +---------------+                                   (max 1 code / 3 doc)
  |  Plan Stage   | ---> Architecture Blueprint + Skill Proposal Gate
  +------+--------+
         | Explicit human approval required
         | (SIMULTANEOUS_PLAN_AND_QUESTION_PROHIBITED)
         v
  +---------------+
  |  Build Stage  | ---> Batch authorize_edit + Pre-Edit Snapshots
  | workflow_gate | ---> Project-Adaptive Cohesion & AST Complexity Alerts
  +------+--------+
         |
         v
  +---------------+
  | Test & Verify | ---> Empirical Verification Contract + Test-Safety Gate
  +------+--------+
         |
         +---- Pass ----------------------> [ Review / Handoff ]
         |
         +---- Fail (<= 3 attempts) ------> [ Fix Stage Loop ]
         |
         +---- Fail (> 3 attempts) -------> [ Circuit Breaker + Rollback ]
```

### Guardrails Enforced by the Server

1. **Plan Approval Integrity & Completion Gates**: `workflow_gate(action="approve_plan")` rejects unconfirmed self-approvals, explicit user negations, and `ask_question` survey answers mistaken for plan approvals (`FALSE_PLAN_APPROVAL_PROHIBITED`). When a plan artifact exists, it enforces non-empty critique/trade-off and cross-feature impact sections (`PLAN_CRITIQUE_REQUIRED`), automatically parses target files and `- [ ]` checklist items from `implementation_plan.md`, drains queued deferred read authorizations in a single turn, and blocks `Proposal`/`Review` exit until all checklist items are marked complete (`PLAN_INCOMPLETE`). Both gates are configurable under `[workflow]` in `.agent-guidance.toml`.
2. **Project-Adaptive Cohesion & Polyglot AST Metrics**: Auto-calibrates soft file/function thresholds from `code_graph.db` (P80/P85) with language cold-start defaults, file-role multipliers (`UiComponent`, `RouterOrDispatch`, `SchemaOrTypes`, `Entrypoint`), and optional `.agent-guidance.toml` overrides. Cohesive files with clean functions skip noisy LOC-only warnings, while mixed-responsibility or complex modules (`cyclomatic`, `cognitive`, `nesting`) receive split suggestions grounded in real repo directories and sibling conventions across 10 Tier-1 Tree-Sitter languages (**Rust, TypeScript, TSX, JavaScript, Python, Go, Java, C, C++, C#**) plus Tier-2 Kotlin/polyglot parsers:

```toml
# Optional project-root .agent-guidance.toml
[quality]
soft_file_loc = 400
max_fn_loc = 70

[quality.roles.ui_component]
soft_file_loc = 480

[[quality.overrides]]
glob = "src/dashboard_src/js/**"
soft_file_loc = 520

[read]
default_read_cap = 400
max_symbol_read_cap = 800
cluster_line_budget = 1600

[workflow]
max_fix_attempts = 3
require_plan_critique = true
require_plan_completion = true

[ml]
# Optional code-specialized ONNX model for code_graph.db (default uses Snowflake/snowflake-arctic-embed-s)
code_embedding_repo = "nijaru/jina-code-int8"
code_embedding_pooling = "mean"
code_embedding_prefix = false
```
3. **Workspace & Blast-Radius Protection**: Blocks path traversal (`..`, NUL bytes), protects cross-workspace paths unless `allow_cross_workspace=true`, warns on Critical Hub files (`> 8` callers), auto-tracks incoming `dependent_files` and co-change coupling alerts in `impacted_related_files` (surfacing `Related Files to Inspect / Keep in Sync` on edit auth and **Self-Repair Directives** on verification failure), and creates rollback snapshots under `.agent-context/snapshots/`.
4. **Test-Safety & Empirical Verification**: `guidance(operation="verify")` registers a command + expected output keyword, blocks `TEST_SAFETY_VIOLATION` issues (such as mock target mismatches or production-mutating test commands), reminds agents to run static linters (`cargo clippy`, `eslint`, `ruff`, `golangci-lint`), and emits live-data sandboxing advisories.
5. **Fix Circuit Breaker**: After 3 consecutive failed fix attempts, `workflow_gate` locks further edits and prompts rollback/human review.

---

## MCP Token Compaction & Hybrid Skill Retrieval

As agent conversations grow, repeated tool footers, pretty-printed schema templates, and oversized markdown skills quickly exhaust context windows. Since **v2.0.4**, Agent Guidance includes a dedicated output compaction layer alongside hybrid skill retrieval:

### Built-In Token Compaction Pipeline (`src/mcp/tools/`, `src/optimizer/`, `src/catalog/`)

- **Session-Scoped Footer Deduplication (`ServerState`)**: Tracks emitted `[Rule:<tool>]` micro-rules (`emitted_micro_rules`) and `One-Turn Edit Authorization` tips (`auth_tip_shown`) in memory so identical banners are delivered **once per session** (automatically re-emitting only if project `tool_rules.toml` changes or a new task resets the state).
- **Zero-Redundancy Tool Templates**:
  - `task_pipeline` suppresses duplicate `[Rule:task_pipeline]` footers, collapses architecture blueprints into single-line summaries, and removes repeated JSON `ask_question` example dumps (`Options` are listed once).
  - `workflow_gate` (`authorize_edit` / `approve_plan`), `guidance(verify)`, and `project_context(search)` replace multi-column Markdown tables and static cascade debug lines with compact status headers and per-item lines.
- **Markdown Compressor (`compress_markdown`)**: Strips HTML comments, shields.io/badge clutter, trailing spaces, and consecutive blank lines across tool responses while preserving fenced code blocks and line-numbered source reads (`L<n>:`).
- **Token-Aware Skill Slicing (`slice_skill_markdown`)**: Standard concise skills (`<= 250` lines and `<= 2,400` tokens) preserve full instructions; oversized or prose-heavy skills are automatically ranked by task keyword relevance and sliced within an ~800-token budget.

### Two-Stage Hybrid Skill Catalog (629 Embedded Skills)

- **Stage 1 (Fast Vector Recall)**: Uses precomputed 384-dimensional `Snowflake/snowflake-arctic-embed-s` embeddings (`src/ml/precomputed_vectors.bin`, CLS pooling, 34 MB Int8 ONNX) with bounded `PASSAGE_CACHE`, GPU matrix preservation, language/framework heuristics, and Stage 1.5 GraphRAG vector reuse without duplicate query embedding.
- **Stage 2 (Int8 ONNX Cross-Encoder Reranking & Auto Skill Selection Policy)**: Reranks top candidates via batched `CrossEncoder::score_batch()` (`cross-encoder/ms-marco-MiniLM-L-6-v2`, 23 MB Int8 ONNX with non-ASCII safety guard and Candle BERT fallback, synced with Remote ML Worker `to_search_passage()` scoring), prioritizes explicitly mentioned skills (`(Recommended)`), and respects `/generative_ui` and Q&A fast-path exemptions. **Auto Skill Selection is ON by default** (toggleable globally or per-project on the HTML Dashboard `#rules` tab): when ON (`SKILL_AUTO_SELECT`), agents evaluate matched skills and call `select_skills` directly without `ask_question`; when OFF (`SKILL_PROPOSAL`), explicit `user_confirmed=true` is required (unless `autonomous=true` is set for headless subagents).
- **Workspace & Staging Precedence**: Project-local `.agents/skills/` and user staging `~/.agent-guidance/staging/skills/` override embedded skills with matching names; deleted/unwanted skills can be tombstoned via `--delete-skill` or the Dashboard UI.

> See [Auto Skill Discovery](docs/reference/auto-skill-discovery.md) and [Skills Overview](docs/skills/SKILLS_OVERVIEW.md).

---

## Dual-Role Topology (Local Client & Remote ML Worker)

Running BERT + Cross-Encoder models inside every IDE subprocess wastes memory and slows editor startup. Agent Guidance supports splitting inference onto a shared local or LAN worker:

![Dual-Role Client and Remote ML Worker Topology](docs/images/dual-role-topology.png)

```text
+-----------------------------------+        HTTPS / Bearer Auth        +--------------------------------------+
| IDE MCP Clients (Thin Mode ~15MB) |  ------------------------------>  | Dedicated ML Worker (--server :11998)|
| - Antigravity / Cursor / Claude   |  POST /api/search-skills          | - Candle BERT & Cross-Encoder        |
| - Bounded AST & GraphRAG (SQLite) |  POST /api/slice-skill            | - 629 Embedded + Staging Skills      |
| - Auto FTS5 Fallback if Offline   |  POST /api/embed                  | - Optional Shared Dashboard (:11997) |
+-----------------------------------+                                   +--------------------------------------+
```

### Quick Remote Worker Setup

On your server or workstation host:

```bash
# Interactive setup wizard (generates systemd / launchd / Windows service configs):
agent-guidance --setup-server

# Or start directly using AGENT_GUIDANCE_API_KEY env var for non-loopback binds:
export AGENT_GUIDANCE_API_KEY="your-secret-token"
agent-guidance --server --bind 0.0.0.0 --worker-port 11998
```

On developer client machines:

```bash
agent-guidance --set-server http://192.168.1.50:11998
agent-guidance --test-server
agent-guidance --stats
```

Switch back to standalone mode anytime with `agent-guidance --set-server local`. If the remote worker is offline, clients fall back automatically to local SQLite FTS5 keyword search (while strictly propagating `401`/`403` authentication errors).

> Detailed security and architecture notes: [Remote ML Worker Architecture](docs/upgrade-plans/remote-ml-worker-architecture.md).

---

## MCP Tool Suite Reference

Agent Guidance exposes **6 focused MCP tools** (`src/mcp/router/tools.rs`) with standard MCP `annotations` (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`) and live `notifications/progress` streaming for `_meta.progressToken` on `reindex` operations:

| Tool | Primary Operations & Parameters | Purpose |
| :--- | :--- | :--- |
| **`task_pipeline`** | `task`, `project_path`, `phase` (`plan`, `build`, `implement`, `fix`, `test`, `debug`, `review`, `refactor`), `is_minor`, `conversation_id` | Mandatory first call. Resets phase state, detects architecture, runs Turn 1 skill discovery, injects pinned learnings, and enables Minor Task Fast-Path when eligible. |
| **`select_skills`** | `skills`, `task`, `project_path`, `user_confirmed`, `autonomous`, `user_message` | Auto-loads relevant matched skills when Auto Skill Selection is ON (default, toggleable in Dashboard `#rules`); requires `user_confirmed=true` when OFF. Slices large skills by `task` relevance and appends language safety rules. |
| **`guidance`** | `operation`: `search`, `list`, `get`, `docs`, `workflow`, `ui_ux`, `precode`, `verify`, `analytics`, `reindex` | Hybrid skill search, framework docs, workflow playbooks, pre-code checklists, empirical verification contracts, and local passage vector reindexing. |
| **`project_context`** | `operation`: `search`, `graph_rag`, `read`, `cluster_read`, `read_and_authorize`, `symbols`, `references`, `callers`, `callees`, `blast_radius`, `definition`, `type_definition`, `tree`, `architecture`, `reindex`, `reusable`, `learn_alias`, `enrich_graph`, `semantic_query`, `navigate`, `subgraph_bundle`, `data_flow` | Token-bounded file/clustered reads, AST skeletons, Hierarchical GraphRAG (`drift`/`global`/`local`), 1-hop subgraph bundling, LSP lookups, semantic enrichment, and data-flow tracing. |
| **`workflow_gate`** | `action`: `check`, `status`, `set_stage`, `set_architecture`, `authorize_edit`, `advance`, `rollback`, `approve_plan`, `approve`, `pass_verification`, `invalidate`, `sync_file` | Stage transitions, single/batch edit authorization (`relative_paths`), plan artifact path auto-discovery, rollback snapshots, AST/co-change advisories, and verification gating. |
| **`session_continuity`** | `operation`: `save`, `load`, `clear`, `learn`, `handoff`, `diff`, `changes`, `list`, `sessions`, `switch` | Session persistence and switching, `.agent-context/learnings.md` recording (`pinned`), git co-change recording, real snapshot diffs, and cross-agent handoff briefs. |

> Complete JSON schemas and resource URIs (`standards://...`, `docs://...`): [MCP Surface Reference](docs/reference/mcp-surface.md).

---

## CLI Reference

When invoked without flags, `agent-guidance` starts as a standard MCP stdio server. All administrative and worker subcommands (`src/main.rs`, `src/cli/mod.rs`):

```text
agent-guidance [OPTIONS]

Client & IDE Management:
  --setup                     Auto-configure MCP server across detected IDEs
  --verify-setup              Verify IDE MCP config paths and binary permissions
  --uninstall                 Remove MCP server configurations from all IDEs
  --upgrade, --self-update    Download latest release with SHA-256 verification
  --fingerprint               Print binary provenance, SHA-256 hash, and signature report
  --version, -v               Print current binary version

Remote ML Worker & Telemetry:
  --server                    Start remote ML worker daemon (default port: 11998)
  --worker-port <PORT>        Override ML worker HTTP port
  --bind <ADDR>               Bind address (e.g. 127.0.0.1 or 0.0.0.0)
  --api-key <KEY>             Bearer auth token (prefer AGENT_GUIDANCE_API_KEY env var)
  --setup-server              Generate systemd / launchd / Windows service configs
  --set-server <URL|local>    Point client to a remote worker URL or reset to 'local'
  --test-server               Measure connectivity and latency to configured ML worker
  --stats, --status           Show client mode, DB size, and remote skill catalog stats

Dashboard, Daemon & Maintenance:
  --dashboard                 Launch Web Command Deck at http://127.0.0.1:11997
  --port, --dashboard-port <P> Custom dashboard HTTP port (default: 11997)
  --project <PATH>            Filter initial dashboard view to a specific workspace
  --no-dashboard              Disable background dashboard when running --server
  --daemon, --force-daemon    Run in shared background daemon mode
  --proxy, --force-client     Run as lightweight proxy connected to existing daemon
  --reindex                   Rebuild SQLite Code Graph & GraphRAG communities
  --reindex-skills            Rebuild precomputed skill vector cache / warmup cache
  --download-models           Download lightweight Int8 ONNX ML models without modifying IDE configs
  --setup-runtime             Download & verify ONNX Runtime shared library (--force, --cpu-only, --url, --sha256)
  --build-manifest            Regenerate semantic skill index manifest only
  --delete-skill <NAME...>    Tombstone skills and compact binary skill bundle
  --check [--strict]          Run project-adaptive AST quality & test-safety CI guard
  --benchmark                 Measure FTS5 search latency and SQLite fragmentation
  --sync-rules [--check]      Check or sync GEMINI.md and CLAUDE.md from canonical AGENTS.md
  --prune-missing             Remove deleted/moved project entries from registry
  --cleanup                   Prune expired logs, dead projects, and vacuum SQLite DB
  --retention-days <N>        Detail log retention window for --cleanup (default: 7, min: 1)
  --session-start, --re-gate  Initialize session gate and emit status JSON
  --help, -h                  Print full CLI help
```

---

## Web Command Deck & Telemetry

Launch the built-in local dashboard at **`http://127.0.0.1:11997`** (`agent-guidance --dashboard`):

![Agent Guidance Web Command Deck](docs/images/command-deck-dashboard.png)

- **Telemetry & Token Savings**: Tracks invocation latency, per-tool call distributions, and original vs. compacted token counts across `24H`, `7D`, `30D`, and `ALL` timeframes.
- **Interactive Code Graph Explorer**: Inspect file dependencies (filled 3D Cluster Globes + non-overlapping 2D Cluster Islands), function drill-downs (2D File Group Pods + 3D Satellite Pods with All-Files 2D/3D parity), and cross-folder AST symbol communities (Radial Edge Bundling) directly from `.agent-context/code_graph.db`.
- **Tool Micro-Rules Editor (`/#rules`)**: Customize per-project or global tool banners without editing code (subordinate to `AGENTS.md` / `RULES.md`).
- **In-Browser Skill Registry (`/#skills`)**: Browse, test, create, and stage custom domain skills (`~/.agent-guidance/staging/skills/`) or delete unwanted skills.
- **Security Hardening**: Strict loopback `Host`/Origin validation blocks DNS rebinding and cross-origin requests (`403`), non-loopback API requests require Bearer authentication (`server.api_key` / `AGENT_GUIDANCE_API_KEY`), SSRF guards protect `/api/config/test`, security headers (`nosniff`, `DENY`, `no-referrer`) are applied, and request bodies are strictly bounded to 1 MB.

> Full dashboard walkthrough: [Dashboard & GraphRAG Guide](docs/dashboard.md).

---

## Documentation Index

| Category | Document | Description |
| :--- | :--- | :--- |
| **Overview** | [Docs Hub](docs/README.md) | Master documentation index by topic |
| **Setup** | [Installation](docs/installation.md) & [Getting Started](docs/getting-started.md) | Installers, first-time checks, and onboarding walkthrough |
| **Workflow** | [Usage Guide](docs/usage.md) | Practical multi-turn examples and guardrail workflows |
| **Architecture** | [System Architecture](docs/ARCHITECTURE.md) | Daemon topology, GraphRAG, ML pipeline, and data layer |
| **Reference** | [MCP Surface](docs/reference/mcp-surface.md) & [Context Tools](docs/reference/project-context-tools.md) | MCP `2025-11-25`, `prompts/*`, `structuredContent`, tools, LSP & data-flow specs |
| **Skills** | [Skills Overview](docs/skills/SKILLS_OVERVIEW.md) & [Skill Anatomy](docs/skills/skill-anatomy.md) | Full catalog of 629 skills and authoring guidelines |
| **Maintainers** | [Development Guide](docs/development.md) & [Changelog](CHANGELOG.md) | Test suites, repo layout, and release history |

---

## Contributing & License

Contributions, bug reports, and skill additions are welcome. Before opening a pull request, please review [Development Guide](docs/development.md) and [Skill Merge Policy](docs/skills/skill-merge-policy.md), and ensure `cargo clippy --bin agent-guidance --tests` and `cargo test --bin agent-guidance` pass cleanly.

Distributed under the MIT License. See [LICENSE](LICENSE) for details.
