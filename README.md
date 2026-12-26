# Agent Guidance MCP Server

[![Version](https://img.shields.io/badge/Version-v2.1.3-blue.svg?style=flat-square)](https://github.com/JunMystery/Agent-Guidance/releases/tag/v2.1.3)
[![Rust 2024](https://img.shields.io/badge/Rust-2024_Edition-0D9488.svg?style=flat-square)](Cargo.toml)
[![MCP](https://img.shields.io/badge/Protocol-MCP-1E242B.svg?style=flat-square)](docs/reference/mcp-surface.md)
[![License: MIT](https://img.shields.io/badge/License-MIT-64748B.svg?style=flat-square)](LICENSE)

![Agent Guidance Sketch Hero](docs/images/hero-sketch.png)

> **Keep AI Coding Agents Grounded for Weeks, Not Minutes.**
> Built in Rust 2024 for speed and low memory overhead, Agent Guidance supervises autonomous coding agents across **Antigravity, Claude Code, Cursor, Windsurf, Gemini CLI, GitHub Copilot, OpenCode, and Codex**. It pairs a **per-project Code Graph + Vector DB** (`.agent-context/code_graph.db`) and **local Int8 ONNX ML** with **upfront critical challenge & plan-completion gates**, **loop-free self-repair & pre-edit snapshots**, **623 embedded domain skills**, and an **embedded HTML Command Deck featuring 3 interactive code graphs**. Everything runs **100% local-first** (or on your private LAN worker) with zero cloud code uploads and SHA-256 signed binary provenance (`--fingerprint`).

---

## Table of Contents

- [Proven in Production](#proven-in-production)
- [What Token Savings Cover (and Do Not Cover)](#what-token-savings-cover-and-do-not-cover)
- [Why Long AI Sessions Drift — And How Agent Guidance Stays On Track](#why-long-ai-sessions-drift--and-how-agent-guidance-stays-on-track)
- [Quickstart & Installation](#quickstart--installation)
- [Supported IDEs & Setup Guides](#supported-ides--setup-guides)
- [Per-Project Code Graph, Local ML & Code-Read Payload Shield](#per-project-code-graph-local-ml--code-read-payload-shield)
- [Embedded HTML Command Deck & 3 Interactive Code Graphs](#embedded-html-command-deck--3-interactive-code-graphs)
- [Thin Local Daemon & Optional Remote ML Worker](#thin-local-daemon--optional-remote-ml-worker)
- [MCP Tool Suite & CLI Reference](#mcp-tool-suite--cli-reference)
- [Documentation Index](#documentation-index)

---

## Proven in Production

Anonymized real-world telemetry from `~/.agent-guidance/usage.db`, `.agent-context/code_graph.db`, and `.agent-context/sessions/*.json` across multi-week engineering work:

| Scope | Codebase & Graph + Vector DB | Endurance | Code-Read Payload Reduction | Loop-Free Reliability |
| :--- | :--- | :--- | :--- | :--- |
| **Case Study A** (227k-LOC Polyglot Enterprise Monorepo) | `786` files (`~227k LOC`); `9,588` symbols & `symbol_vectors`, `7,271` `chunk_vectors`, `60,566` cached embeddings, `35,851` call edges, `34,749` data-flow edges, `2,473` co-change edges, `1,317` Leiden communities | `5+ weeks` (`25` active days), `54` sessions (`30` multi-task), `131` tracked tasks, up to `154` files modified in 1 session | `read`: `43.7M -> 18.5M` (**57.7%** smaller; `97.0%` of savings). `cluster_read`: `3.58M -> 2.87M` (`19.6%`; `2.7%`). Paired total: `48.7%` (`28.8M` cumulative over `18,234` calls). | `51/54` sessions with `0` fix retries, `3/54` with `1` retry, **`0` Circuit Breaker trips**, `99.67%` clean calls (`29` errors / `8,823` detailed calls) |
| **Case Study B** (40k-LOC Rust & Web ETL Data Pipeline) | `76` files (`~40.6k LOC`); `1,540` symbols & `symbol_vectors`, `1,543` `chunk_vectors`, `7,736` cached embeddings, `3,732` call edges, `4,193` data-flow edges, `165` Leiden communities | `3+ weeks` (`10` active days), `11` sessions (`5` multi-task), up to `27` files modified in 1 session with snapshots | `read`: `6.82M -> 0.96M` (**85.9%** smaller; `98.7%` of savings). `cluster_read`: `116k -> 52.5k` (`54.7%`; `1.1%`). Paired total: `82.8%` (`7.6M` cumulative over `1,500` calls). | `9/11` sessions with `0` fix retries, `1/11` with `1` retry, `1/11` tripped the **3-Attempt Circuit Breaker** stopping blind retry loops, `99.64%` clean calls (`1` error / `277` detailed calls) |
| **10-Repo Aggregate** | Multi-ecosystem local repos (including self-hosting `Agent-Guidance`: `1,219` calls, `1.42M` saved) | Multi-week active usage | `22,188` MCP invocations; `39.0M+` cumulative MCP payload tokens avoided (predominantly code reads) | Consistent low-error execution and bounded repair loops |

> Full methodology, per-tool breakdowns, and attribution: [Production Case Studies](docs/case-studies.md).

---

## What Token Savings Cover (and Do Not Cover)

- **What IS reduced (`99.7% - 99.8%` of recorded savings) — Code Inspection & Retrieval payloads**: ML vector + FTS5 discovery pinpoints the target anchor from natural language, traverses Code Graph links (`symbol_edges`, `data_flow_edges`, `co_change_edges`) to surface connected related code, and then uses AST extraction (`target_symbol`), Structural Skeletons, Zoom Reads, `400L`/`800L` caps, and 1-hop `subgraph_bundle` (`< 250 LOC`) to return only the needed code instead of dumping full files.
- **Secondary savings (`~0.2% - 0.3%`)**: Oversized skill markdown is task-sliced (~800-token cap), non-code MCP responses strip HTML comments/badges/blank lines (`compress_markdown`), and `[Rule:...]` banners are emitted once per session. **Source code reads intentionally bypass `compress_markdown` (`skip_compression`)** so returned code is never altered.
- **What is NOT reduced**: User prompts, LLM reasoning/thinking tokens, generated code output, terminal/build logs, or overall multi-turn conversation billing.

---

## Why Long AI Sessions Drift — And How Agent Guidance Stays On Track

On multi-day or multi-week work across 40k-227k+ LOC repos, unguarded agents dump entire files, forget prior decisions, hallucinate symbols, nod along without pushing back, stop halfway through plans, and spin in edit-fail loops. Agent Guidance replaces ad-hoc prompting with runtime-enforced engineering gates:

![Drift and Fix Loops vs Agent Guidance Guardrail Lifecycle](docs/images/anti-hallucination-lifecycle.png)

| Capability | Without Agent Guidance | With Agent Guidance (v2.1.3) |
| :--- | :--- | :--- |
| **Long-Session Context & Hallucination** | Agents guess symbol names and drop architectural context across long threads. | **Per-Project Code Graph + Vector DB** (`.agent-context/code_graph.db`): AST symbols, call/data-flow/co-change edges, Leiden communities, LSP `definition`/`references`, and `session_continuity` pinned learnings. |
| **Upfront Critique & End-to-End Task Adherence** | Agents blindly agree to flawed specs, skip trade-off analysis, or report done mid-plan. | **`PLAN_CRITIQUE_REQUIRED`, `PLAN_TAMPERED` & `PLAN_INCOMPLETE` Gates**: Enforces non-empty critique & cross-feature impact sections at `approve_plan`, rejects false approvals, SHA-256 locks approved checklist items on disk (allowing prose notes outside the checklist), and blocks `Proposal`/`Review` exit until every `[x]` item is checked on disk. Small fixes take **Minor Task Fast-Path (`is_minor=true`)** to skip ceremony (capped at 1 code / 3 doc files). |
| **Fix Loops & Related-File Self-Repair** | Broken edits trigger blind retry loops that leave callers out of sync. | **Pre-Edit Risk Scoring + `impacted_related_files` + Failure-Fingerprinted Circuit Breaker**: Scores edit risk from `code_graph.db` (`Low <3`, `Medium 3-8`, `High >8` Critical Hub requiring test-mitigation justification via `HIGH_RISK_JUSTIFICATION_REQUIRED`), enforces file leases (`CONCURRENT_EDIT_CONFLICT`), surfaces `dependent_files` and co-change alerts, saves pre-edit snapshots with **1-command rollback** (`workflow_gate rollback` / `session_continuity diff`), emits Self-Repair Directives on test failure, and trips `CIRCUIT_BREAKER_TRIPPED` via the 3-attempt `Fix` ceiling or line-number-immune test/error fingerprinting (catching `A -> B -> A` ping-pong loops and tracking workspace file SHA-256 hashes). |
| **Test Safety & Proof-Backed Verification** | Agents claim "tests passed" without proof, mock wrong modules, or mutate live user/prod state. | **`TEST_SAFETY_VIOLATION` + Empirical Proof + `--check` CI Guard**: Blocks destructive/prod commands (`DROP DATABASE`, `NODE_ENV=production`, `rm -rf /`), flags mock namespace mismatches (`TEST_MOCK_NAMESPACE_MISMATCH`) & unsandboxed live-state writes, verifies `exit_code == 0` + `expected_output_keyword` (rejecting `0 passed`), and runs standalone in CI (`agent-guidance --check --strict`). |
| **Natural-Language Discovery & Read Payload Shield** | Linear directory scans and repeated full-file dumps crowd the context window. | **6-Stage Hybrid ML Search + AST Sliced Reads**: Int8 ONNX vectors + FTS5 RRF locate symbols quickly; skeletons, zoom reads, and bounded caps cut code-read payloads by `57.7% - 85.9%` (`skip_compression` preserves code). |
| **AI + ML Skill Selection (Auto & Manual)** | Static mega-prompts bloat context or miss domain rules; users must manually paste guidelines. | **ML + AI Hybrid Skill Routing + Manual Control**: Local Int8 ONNX ML (vector recall, GraphRAG context gating, MiniLM Cross-Encoder) ranks 623+ skills from natural-language prompts, then the AI agent evaluates and auto-loads relevant matches (`SKILL_AUTO_SELECT`). Users stay in full control: toggle Auto OFF in Dashboard `#rules` (`SKILL_PROPOSAL` confirmation), mention skills/`/<skill>` directly to pin first, or select/override manually. |
| **Modularity & Code Quality** | Monolithic files and duplicate helpers accumulate silently across sprints. | **Project-Adaptive P80/P85 Cohesion + ML Clone Detection**: Calibrated thresholds from `code_graph.db`, role multipliers, 10 Tier-1 Tree-sitter AST parsers, and cross-file semantic clone checks (`cosine >= 0.88`). |
| **Visual Observability & Runtime Footprint** | Hidden prompt rules and heavy per-window local ML processes. | **Embedded HTML Command Deck (`:11997`) with 3 Interactive Code Graphs**, **live OS file watcher & batched JIT sync** (realtime graph sync), **shared multi-IDE singleton daemon** (1 instance across open IDEs, 60s idle auto-sleep, `~15 MB` thin client), **cross-IDE `handoff`**, optional shared LAN ML worker (`:11998`), and **100% local-first privacy**. |

### Optional Project Configuration (`.agent-guidance.toml`)

```toml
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
# Optional code-specialized ONNX model for code_graph.db (default: Snowflake/snowflake-arctic-embed-s)
code_embedding_repo = "nijaru/jina-code-int8"
code_embedding_pooling = "mean"
code_embedding_prefix = false
```

---

## Quickstart & Installation

Installers download prebuilt signed release binaries and automatically detect/configure MCP client entries across supported IDEs and CLI agents.

### Universal NPX / GitHub Runner (Windows, macOS, Linux)

```bash
# Run directly from GitHub:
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

> See [Installation Guide](docs/installation.md) and [Getting Started](docs/getting-started.md).

---

## Supported IDEs & Setup Guides

| Client / Agent | Auto-Configured by `--setup` | Setup Guide |
| :--- | :--- | :--- |
| **Antigravity IDE** | Yes | [Generic MCP Client Config](docs/setup/client-configuration.md#generic-mcp-client-config) |
| **Claude Code & Claude Desktop** | Yes | [Claude Code CLI](docs/setup/client-configuration.md#claude-code-cli) |
| **Cursor** | Yes | [Cursor](docs/setup/client-configuration.md#cursor) |
| **GitHub Copilot (VS Code)** | Yes | [VS Code & GitHub Copilot](docs/setup/client-configuration.md#vs-code-and-github-copilot) |
| **Google Gemini CLI** | Yes | [Generic MCP Client Config](docs/setup/client-configuration.md#generic-mcp-client-config) |
| **Windsurf** | Yes | [Generic MCP Client Config](docs/setup/client-configuration.md#generic-mcp-client-config) |
| **OpenCode & Codex** | Yes | [ChatGPT / OpenAI Codex](docs/setup/client-configuration.md#chatgpt--openai-codex) |
| **Multi-IDE Environments** | Shared Daemon / Proxy | [Multi-IDE Support](docs/integrations/multi-ide.md) |

---

## Per-Project Code Graph, Local ML & Code-Read Payload Shield

Every repository maintains its own isolated SQLite database (`.agent-context/code_graph.db`) combining Tree-sitter AST parsing (10 Tier-1 languages plus Tier-2 Kotlin/polyglot), call/data-flow/co-change edges, 3-level Leiden communities, and per-project vector tables (`symbol_vectors`, `chunk_vectors`, `embedding_cache`).

![Per-Project Vector DB, Code Graph and AST Sliced Reads](docs/images/ml-graphrag-read-shield.png)

### Four Concrete Jobs Powered by Local Int8 ONNX ML

Using lightweight Int8 ONNX models (`Snowflake/snowflake-arctic-embed-s`, ~34 MB + `ms-marco-MiniLM-L-6-v2`, ~23 MB; Candle FP32 fallback):

1. **Natural-Language Code Search & Linked Traversal (`src/context/search/`, `src/context/db/vectors/`)**: 6-stage hybrid RRF cascade combining file matches, auto-learned aliases, BM25 symbol/content FTS5, and Rayon-parallel SIMD/SQ8 vector scans over per-project `symbol_vectors` & `chunk_vectors` — locate code by intent even when symbol or file names are unknown. Once ML pinpoints the semantic anchor, Agent Guidance follows Code Graph links (`navigate` DAG edges, `subgraph_bundle` 1-hop callers/callees, `graph_rag`, `data_flow`, `co_change_edges`, and `linked:` cross-workspace references) to pull connected related code together instead of blind file-by-file hunting.
2. **AI + ML Natural-Language Skill Selection (Auto & Manual) (`guidance_intent.rs`, `guidance_search_stages.rs`, `skill_graphrag_gate.rs`, `llm_selector.rs`, `skills.rs`)**: Parses natural-language prompts (stripping IDE slash commands, bypassing pure Q&A, pinning directly mentioned or `/<skill>` names at score `1.0`), runs local Int8 ONNX vector recall, GraphRAG top-10 code-vector max-pooling, language/framework compatibility filtering, MiniLM Cross-Encoder reranking (`>= 0.65` cutoff), and project usage boosts across **623 embedded + local/staged skills**. By default (`SKILL_AUTO_SELECT`), the AI coding agent evaluates the ML shortlist and auto-loads only relevant matches (with zero extra LLM API keys in the MCP binary). Users retain full manual control: toggle **Auto Skill Selection** OFF in Dashboard `#rules` (requiring `ask_question` confirmation via `SKILL_PROPOSAL`), mention skills directly in prompts, or invoke `select_skills` / manage overrides in `#skills`.
3. **Semantic Clone & Reusability Detection (`src/context/graph_rag/reusability.rs`)**: Compares cross-file function/method vectors (`cosine >= 0.88`) alongside call-graph fan-in to surface reusable helpers and prevent duplicate rewrites.
4. **Optional Per-Project Code-Specialized ONNX Model (`src/ml/embeddings/code_model.rs`)**: Override the code-graph embedding model per repository under `.agent-guidance.toml` `[ml]` with model-version-isolated vectors and caching.

### Key `project_context` Operations

- **Hierarchical Leiden GraphRAG (`graph_rag`)**: `drift` (default), `global`, and `local` modes across Level 0 subsystems, Level 1 feature modules, and Level 2 call/data-flow edges.
- **1-Hop Subgraph Bundling (`subgraph_bundle`)**: Packs a target symbol with its 1-hop inbound callers and outbound callees (`loc_budget=250`, clamped `50..500`).
- **Function-Aware Bounded & Clustered Reads (`read`, `cluster_read`, `read_and_authorize`)**: Up to 8 files / `1,600L` cluster budget (`400L` default / up to `800L` per symbol or single enclosing function), AST Structural Skeletons, Zoom Reads, URI specs (`#symbol`, `:start-end`), and 30s mtime-validated AST caching.
- **LSP Precision & Data-Flow (`definition`, `type_definition`, `references`, `data_flow`)**: Persistent per-project LSP pool (`MAX_POOLED_SERVERS = 4`, `300s` TTL) with Tree-sitter + FTS5 fallback, plus forward/backward taint and trait-dispatch tracing.

> Detailed specs: [Project Context Tools](docs/reference/project-context-tools.md) and [Auto Skill Discovery](docs/reference/auto-skill-discovery.md).

---

## Embedded HTML Command Deck & 3 Interactive Code Graphs

Launch the zero-dependency local dashboard at **`http://127.0.0.1:11997`** (`agent-guidance --dashboard`):

![Embedded HTML Command Deck and 3 Interactive Code Graphs](docs/images/html-dashboard-3-graphs.png)

### Three Interactive Code Graphs (Directly From `.agent-context/code_graph.db`)

1. **File Dependencies (`view=files`)**: Filled **3D Cluster Globes** & non-overlapping **2D Cluster Islands** with 1-N / N-1 isolation and animated directional pulses.
2. **File Functions Drill-Down (`view=file_functions`)**: 2D 3-column flow (`Incoming -> File -> Outgoing`) with directory-grouped File Group Pods & **3D Style A Satellite Pods** (with `Show all` 2D/3D parity).
3. **Symbol Graph (`view=symbols`)**: **Radial Edge Bundling** across outer Leiden community / directory arcs highlighting cross-folder Outgoing, Incoming, and dashed Semantic edges with radial LOC bars.

### Command Deck Utilities & Security

- **Live Telemetry & Actions Log**: Tracks invocation latency, per-tool call distributions, and MCP payload savings (`tokens_original` vs. `tokens_optimized`, dominated by code reads) with 5s dirty-checked zero-freeze polling.
- **Micro-Rules (`/#rules`) & Skill Registry (`/#skills`)**: Toggle Auto Skill Selection, customize tool banners, browse/stage/delete across all **623 skills**, and switch effortlessly between **English and Vietnamese** (`i18n` parity).
- **Security Hardening**: Strict loopback `Host`/Origin validation (`403`), Bearer auth for non-loopback requests, SSRF checks on `/api/config/test`, security headers, and 1 MB body caps.

> Full dashboard walkthrough: [Dashboard & 3 Code Graphs Guide](docs/dashboard.md).

---

## Thin Local Daemon & Optional Remote ML Worker

Run local inference standalone, or offload Int8 ONNX embeddings and cross-encoder reranking onto a shared local/LAN worker so every IDE stays thin (`~15 MB` RAM):

![Thin Local Rust MCP Daemon and Optional Shared ML Worker](docs/images/dual-role-ml-topology.png)

```bash
# On host server (generate systemd / launchd / Windows service configs):
agent-guidance --setup-server

# Or start directly with Bearer auth for non-loopback binds:
export AGENT_GUIDANCE_API_KEY="your-secret-token"
agent-guidance --server --bind 0.0.0.0 --worker-port 11998

# On developer client machines:
agent-guidance --set-server http://192.168.1.50:11998
agent-guidance --test-server
agent-guidance --stats
```

If the remote worker is unreachable, clients automatically fall back to local SQLite FTS5 keyword search (while strictly propagating `401`/`403` authentication errors). Reset anytime via `agent-guidance --set-server local`.

> Architecture notes: [Remote ML Worker Architecture](docs/upgrade-plans/remote-ml-worker-architecture.md).

---

## MCP Tool Suite & CLI Reference

### 6 Focused MCP Tools (`src/mcp/router/tools.rs`)

| Tool | Key Operations | Purpose |
| :--- | :--- | :--- |
| **`task_pipeline`** | `task`, `project_path`, `phase`, `is_minor`, `conversation_id` | Mandatory first call. Resets phase state, detects architecture, runs Turn 1 skill discovery, injects pinned learnings, and enables Minor Task Fast-Path when eligible. |
| **`select_skills`** | `skills`, `task`, `project_path`, `user_confirmed`, `autonomous` | Pairs with local ML ranking: AI auto-evaluates & loads relevant skills when Auto Skill Selection is ON (default), or waits for explicit manual user confirmation (`user_confirmed=true`) when toggled OFF; also supports direct manual selection/skip and slices oversized skills by task relevance. |
| **`guidance`** | `search`, `list`, `get`, `docs`, `workflow`, `ui_ux`, `precode`, `verify`, `analytics`, `reindex` | Hybrid skill search, playbooks, pre-code checklists, empirical verification contracts (`TEST_SAFETY_VIOLATION` blockers), and vector reindexing. |
| **`project_context`** | `search`, `graph_rag`, `read`, `cluster_read`, `read_and_authorize`, `symbols`, `references`, `callers`, `callees`, `blast_radius`, `definition`, `type_definition`, `tree`, `architecture`, `reindex`, `reusable`, `learn_alias`, `enrich_graph`, `semantic_query`, `navigate`, `subgraph_bundle`, `data_flow` | ML + FTS5 discovery, AST-sliced/skeleton/zoom reads, Hierarchical GraphRAG, 1-hop subgraph bundling, LSP lookups, clone detection, and data-flow tracing. |
| **`workflow_gate`** | `check`, `status`, `set_stage`, `set_architecture`, `authorize_edit`, `advance`, `rollback`, `approve_plan`, `pass_verification`, `invalidate`, `sync_file` | Enforces `PLAN_CRITIQUE_REQUIRED`, `PLAN_INCOMPLETE`, batch edit auth, Low/Medium/High edit risk scoring (`HIGH_RISK_JUSTIFICATION_REQUIRED`), file-lease conflict guards (`CONCURRENT_EDIT_CONFLICT`), `impacted_related_files` sync, pre-edit snapshots, Self-Repair Directives, and the 3-attempt Circuit Breaker. |
| **`session_continuity`** | `save`, `load`, `clear`, `learn`, `handoff`, `diff`, `changes`, `list`, `sessions`, `switch` | Multi-week session persistence, `.agent-context/learnings.md` (`pinned`), snapshot diffs, co-change tracking, and cross-agent handoff briefs. |

### Common CLI Flags

```text
agent-guidance [OPTIONS]

Setup & Integrity:
  --setup                     Auto-configure MCP server across detected IDEs
  --verify-setup              Verify IDE MCP config paths and binary permissions
  --uninstall                 Remove MCP server configurations from all IDEs
  --upgrade, --self-update    Download latest release with SHA-256 verification
  --fingerprint               Print binary provenance, SHA-256 hash, and signature report
  --version, -v               Print current binary version

Dashboard, Graph & Quality:
  --dashboard                 Launch HTML Command Deck at http://127.0.0.1:11997
  --port, --dashboard-port <P> Custom dashboard HTTP port (default: 11997)
  --project <PATH>            Filter initial dashboard view to a specific workspace
  --reindex                   Rebuild SQLite Code Graph, vectors & Leiden communities
  --reindex-skills            Rebuild precomputed skill vector cache
  --check [--strict]          Run project-adaptive AST quality & test-safety CI guard
  --sync-rules [--check]      Check or sync GEMINI.md and CLAUDE.md from AGENTS.md
  --cleanup                   Prune expired logs, dead projects, and vacuum SQLite DB

Remote ML Worker & Runtime:
  --server                    Start remote ML worker daemon (default port: 11998)
  --setup-server              Generate systemd / launchd / Windows service configs
  --set-server <URL|local>    Point client to a remote worker URL or reset to 'local'
  --test-server               Measure connectivity and latency to configured ML worker
  --download-models           Download Int8 ONNX ML models without modifying IDE configs
  --setup-runtime             Download & verify ONNX Runtime shared library
  --stats, --status           Show client mode, DB size, and remote skill catalog stats
  --help, -h                  Print full CLI help
```

> Full schemas and resource URIs (`standards://...`, `docs://...`): [MCP Surface Reference](docs/reference/mcp-surface.md).

---

## Documentation Index

| Category | Document | Description |
| :--- | :--- | :--- |
| **Proof** | [Production Case Studies](docs/case-studies.md) | Anonymized multi-week telemetry, vector DB scale, and per-tool accounting scope |
| **Overview** | [Docs Hub](docs/README.md) | Master documentation index by topic |
| **Setup** | [Installation](docs/installation.md) & [Getting Started](docs/getting-started.md) | Installers, first-time checks, and onboarding walkthrough |
| **Workflow** | [Usage Guide](docs/usage.md) | Multi-week session patterns, AST read specs, and guardrail workflows |
| **Dashboard** | [Dashboard & 3 Code Graphs](docs/dashboard.md) | HTML Command Deck, 3D/2D graphs, micro-rules, and REST API |
| **Visuals** | [Image Prompts](docs/images/IMAGE_PROMPTS.md) | Shared light-paper sketch style guide and reproducible prompts for all 5 diagrams |
| **Architecture** | [System Architecture](docs/ARCHITECTURE.md) | Daemon topology, GraphRAG, ML pipeline, and data layer |
| **Reference** | [MCP Surface](docs/reference/mcp-surface.md) & [Context Tools](docs/reference/project-context-tools.md) | Complete tool, LSP, GraphRAG, and data-flow specifications |
| **Skills** | [Skills Overview](docs/skills/SKILLS_OVERVIEW.md) & [Skill Anatomy](docs/skills/skill-anatomy.md) | Full catalog of 623 skills and authoring guidelines |
| **Maintainers** | [Development Guide](docs/development.md) & [Changelog](CHANGELOG.md) | Test suites, repo layout, and release history |
