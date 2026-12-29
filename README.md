<p align="center">
  <img src="docs/images/logo.png" alt="Agent Guidance MCP Doodle Logo" width="112" height="112" />
</p>

<h1 align="center">Agent Guidance MCP</h1>

<p align="center">
  <strong>Grounded Code Intelligence &amp; Runtime Guardrails for Long-Running AI Coding Sessions.</strong>
</p>

<p align="center">
  <a href="https://github.com/JunMystery/Agent-Guidance/releases/tag/v2.2.4"><img src="https://img.shields.io/badge/Version-v2.2.4-blue.svg?style=flat-square" alt="Version v2.2.4" /></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-2024_Edition-0D9488.svg?style=flat-square" alt="Rust 2024" /></a>
  <a href="docs/reference/mcp-surface.md"><img src="https://img.shields.io/badge/Protocol-MCP-1E242B.svg?style=flat-square" alt="MCP Protocol" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-64748B.svg?style=flat-square" alt="License MIT" /></a>
</p>

![Agent Guidance Hero](docs/images/hero-sketch.png)

> Native IDE tools are unbeatable for quick one-shot greps. On large repositories and multi-week sessions, agents drift: dumping whole files, skipping edge cases, stopping halfway through checklists, and burning turns in blind retry loops.
>
> **Agent Guidance** is a local-first Rust MCP server that enforces engineering discipline **at the tool boundary** — pairing a per-project Code Graph + **2-Model Int8 ONNX ML** stack with runtime safety gates, snapshots, and recoverable multi-session memory across **Antigravity, Claude Code, Cursor, Windsurf, Gemini CLI, GitHub Copilot, OpenCode, and Codex**.

---

## Should You Use It? (Quick Trade-Off Summary)

- **Tiny 1-file lookups & quick patches**: Native IDE tools are slightly faster on trivial edits; under Rule 2 Hybrid and the compact `7.1 KB` schema, small-task overhead dropped **`52.8%`** vs. `v2.2.0` with `0` spills and `0` errors.
- **Large polyglot discovery (~227k LOC)**: **Beats Native on tokens (`-24.5%`), wall time (`-5.6%`), and retrieved bytes (`-16.9%`)** with **`0` IDE spills** (even on opt-in `limit=200` via the `8 KB` edge-list cap in `v2.2.3`), `0` `reusable` timeouts at `4,992` vectors, implicit `symbol`/`target_symbol` aliases, explicit `ast_only` / `fts_scan` coverage labels, and top-20 fan-in summaries.
- **Parallel multi-agent work & safety gates**: Per-`conversation_id` `SessionRegistry` isolation delivered **`0` contention errors** (vs. `109` writer errors in `v2.2.0`), and **`0s` zero-wait parent-to-child auto-lease handoff** eliminates fan-out stalls while keeping explicit parent leases and child-vs-child races blocked. **`14/14` safety traps enforced live** (vs. `0/14` Native), including exact `0 -> 1` skip counting and `FAIL file:line` circuit-breaker normalization.
- **Optional Remote LAN GPU FP32 offload**: Moving `jina-code-fp32` + `bge-reranker-large` FP32 to a LAN GPU box cuts cold dev-laptop daemon RAM by **`-99.5%` (`5.7 GB -> 31 MB`)** and live hot-swap RAM by **`-96.1%` in `1.77s`**, scores **`100/100`** on Quick Test (`Microsoft DirectML`, `301 texts/s` batch-64 embed, `8.1 ms` LAN CLI RTT), and runs **`-45.0%` faster** than Local Int8 on fresh ambiguous NL discovery (`M1+M2`).
- **Multi-week endurance**: Production telemetry across 10 repos recorded **`57.7% - 85.9%` smaller code-read MCP payloads** vs. full-file dumps (`22,188+` calls, `99.64% - 99.67%` clean execution).

> Full methodology, `v2.2.2 -> v2.2.3` core deltas, per-task tables (`S1`-`S2`, `T1`-`T6`, `E1`-`E3`, `L1`, 2-phase compaction `L2`, `C1`-`C2`, `G1`-`G2`), 3-way ML tiers, and charts: **[Live Benchmark Report](docs/benchmarks.md)** · **[Multi-Week Case Studies](docs/case-studies.md)**.

---

## Why Sessions Drift — And What Agent Guidance Enforces

![Why Agents Drift vs. How Agent Guidance Enforces Discipline](docs/images/anti-hallucination-lifecycle.png)

| Failure Mode | Runtime Guardrail |
| :--- | :--- |
| **Hallucinated symbols & context loss** | Per-project `.agent-context/code_graph.db` combining Tree-sitter AST, `doc_comment` FTS5, call/`dynamic_dispatch`/data-flow/co-change edges, Go `>= 2`-method arity-matched implicit interfaces, Leiden communities, explicit `Coverage` labels, LSP pool, and cross-IDE `session_continuity` (`save`/`handoff`/`load`). |
| **Parallel multi-agent state collisions** | In-memory `SessionRegistry` keyed by `(session_id, canonical_project_key)` isolates concurrent workers on one daemon (LRU capped at `128`); `parent_conversation_id` hands off auto-approved plan leases with `0s` wait while keeping explicit parent leases and child-vs-child `CONCURRENT_EDIT_CONFLICT` enforced. |
| **Unchallenged specs & half-finished goals** | `PLAN_CRITIQUE_REQUIRED` enforces trade-offs, cross-feature impact, and `## Edge Cases & Failure Modes` for source-code plans. `PLAN_TAMPERED` SHA-256 locks original checklist items while allowing append-only `## Discovered Follow-ups`; `PLAN_INCOMPLETE` blocks exit until every `[x]` item (including follow-ups) passes. |
| **Blind retry loops & broken callers** | Hub risk scoring (`HIGH_RISK_JUSTIFICATION_REQUIRED` when `> 8` callers), file leases, pre-edit snapshots with **1-command `rollback`**, and line-number-immune failure fingerprinting tripping `CIRCUIT_BREAKER_TRIPPED` at `3` repeated failures or `5` distinct verification failures. |
| **Unsafe or faked test runs** | `TEST_SAFETY_VIOLATION` blocks destructive/prod commands and rejects wildcard allow tags (`test-safety-allow: all`). `pass_verification` accepts inline `verification_command`/`expected_output_keyword`, requires `exit_code`, rejects zero-test output (`0 passed`), blocks newly added `.skip`/`#[ignore]` directives without justification (`TEST_INTEGRITY_VIOLATION`), and auto-advances to `Proposal` when all checks pass cleanly. |
| **Oversized dumps & duplicate helpers** | Crisp Rule 2 Native-vs-MCP boundary (Native `read_file`/`rg` for known-path reads, MCP for discovery/impact/outlines), compact **`~7.1 KB` `tools/list` schema**, implicit `symbol`/`target_symbol` aliases, top-20 `callers`/`references` defaults, **`8 KB` `subgraph_bundle`** cap, **`12 KB` multi-item** cap, **`16 KB` single-read** guard, and `reusable` filtering closure-wrapped pass-through delegations. |
| **Static mega-prompts & skill noise** | **623 embedded + workspace skills** routed by local or remote GPU **2-Model Int8 ONNX** (`/api/embed` + `/api/rerank`); Auto Skill Selection inline-loads up to 2 matched skills (`>= 0.75` or mention) in `task_pipeline` and clears proposals even on `0` hits, sliced to **`800` tokens/skill** and **`2,400` tokens/call**. |

---

## 2-Model Local ML & Bounded Read Shield

![2-Model Local ML, Code Graph and Bounded Read Shield](docs/images/ml-graphrag-read-shield.png)

Every repository gets an isolated `.agent-context/code_graph.db` powered by:
- **6-stage hybrid RRF search** with `doc_comment` FTS5, enriched symbol passages, and **2-Model Int8 ONNX defaults**: `jinaai/jina-embeddings-v2-base-code` (768-dim) + `Xenova/bge-reranker-base` (top-20 reranking, `100/100` on built-in 5-case Quick Test).
- **Hierarchical Leiden GraphRAG** (`drift`, `global`, `local`), 1-hop `subgraph_bundle`, `data_flow`, and LSP-backed `definition`/`references`.
- **Dashboard ML Model Selector** (`#settings`): switch between curated presets from ultra-light Int8 (`22 MB`) up to FP32 (`bge-reranker-large`), or supply a custom Hugging Face repo / local `.onnx` path with tradeoff warnings, live hot-swap rollback, and a 5-case **Quick Test**.

---

## Quick Start

### NPX (Windows, macOS, Linux)

```bash
npx -y github:JunMystery/Agent-Guidance#v2.2.4 --setup
```

### Native Installers

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/JunMystery/Agent-Guidance/v2.2.4/scripts/install.ps1 | iex
```

**macOS / Linux:**

```bash
curl -fsSL https://raw.githubusercontent.com/JunMystery/Agent-Guidance/v2.2.4/scripts/install.sh | sh
```

### Build From Source

```bash
git clone --branch v2.2.4 https://github.com/JunMystery/Agent-Guidance.git
cd Agent-Guidance
cargo build --release
./target/release/agent-guidance --setup
```

Verify installation and run CI guards anytime:

```bash
agent-guidance --verify-setup
agent-guidance --fingerprint
agent-guidance --check --strict
```

Supported clients: **Antigravity, Claude Code / Desktop, Cursor, GitHub Copilot (VS Code), Gemini CLI, Windsurf, OpenCode, and Codex**. See [Installation Guide](docs/installation.md) and [Multi-IDE Support](docs/integrations/multi-ide.md).

---

## Embedded HTML Command Deck & 3 Code Graphs

Launch at **`http://127.0.0.1:11997`** with `agent-guidance --dashboard`:

![Embedded HTML Command Deck (:11997) and ML Settings](docs/images/html-dashboard-3-graphs.png)

- **3 interactive graphs**: File Dependencies (`3D Globes / 2D Islands`), Function Drill-Down (`2D Pods / 3D Satellites`), and Symbol Graph (`Radial Edge Bundling`).
- **Command Deck**: **4-bucket telemetry** with auto-scaling `K`/`M`/`B`/`T` token counters, instant HUD **`Local | Remote`** mode toggle, full Remote ML telemetry and model control over single port `:11998`, `Remote Offline` status badge, Actions Log, `#rules` Auto Skill toggle, **623-skill** manager, **ML Model Selector + Quick Test**, English/Vietnamese `i18n`, and Host/Origin checks.

---

## Singleton Local Daemon & Optional LAN ML Worker

![Singleton Local Daemon and Optional Shared ML Worker](docs/images/dual-role-ml-topology.png)

One singleton daemon (`~15 MB` thin client, idle auto-sleep) serves all open IDE windows. Offload ONNX inference to a trusted private LAN/VPN host anytime (no API key required):

```bash
agent-guidance --server --bind 0.0.0.0 --worker-port 11998

# Client machines:
agent-guidance --set-server http://192.168.1.50:11998
agent-guidance --test-server
# Revert to standalone local mode:
agent-guidance --set-server local
```

When the remote worker is unreachable, clients enter a `15s` outage cooldown and fall back cleanly to local SQLite FTS5 + RRF. Full remote GPU offload serves `POST /api/embed` (`batch=64`, validated length/dim/finite floats, `model_id`), `POST /api/rerank` (non-ASCII skip guard for non-multilingual models), `/api/ml/{models,apply,quick-score}`, and `POST /api/engine/refresh` over `:11998` without acquiring local ML locks or loading local ONNX weights.

---

## 6 Focused MCP Tools

| Tool | Role |
| :--- | :--- |
| **`task_pipeline`** | Turn-1 workspace init, phase rules, architecture detection, skill routing, and Minor Task Fast-Path (`1 src + 1 test + 3 docs/configs`). |
| **`select_skills`** | Loads ML-ranked domain skills (auto by default, toggleable to manual confirmation) sliced to task relevance. |
| **`guidance`** | Hybrid skill search, playbooks, pre-code checklists, and `verify` contracts with safety guards. |
| **`project_context`** | `search`, `graph_rag`, `read`, `symbols`, `references`, `callers`, `callees`, `blast_radius`, `definition`, `data_flow`, `reusable`, `subgraph_bundle`, `navigate`, `tree`, `architecture`, `reindex`. |
| **`workflow_gate`** | `validate_plan`, `approve_plan`, `authorize_edit`, `pass_verification`, `advance`, `rollback`, `status`, `check`, `sync_file`. |
| **`session_continuity`** | Cross-IDE session `save`/`load`/`switch`/`handoff`, pinned `learn`, snapshot `diff`, and `changes`. |

---

## Known Limits

- **Go structural interfaces**: Explicit assertions (`var _ I = (*T)(nil)`) and `>= 2`-method arity-matched implicit interfaces (excluding generic pairs such as `Open`/`Close`, `Read`/`Write`, `Get`/`Set`, `Start`/`Stop`) are tracked; single-method implicit interfaces still require a full Go type-checker.
- **Host `/swarm` sandboxes**: Antigravity `/swarm` blocks MCP servers; use standard MCP-enabled subagents (`invoke_subagent`) with `conversation_id` (and optional `parent_conversation_id`).
- **Benchmark report**: Latest live numbers (`v2.2.3` core deltas + `v2.2.2` full-suite baseline) and deterministic `2x` DPR charts live in **[Live Benchmark Report](docs/benchmarks.md)**; archived snapshots remain in [v2.2.1](docs/benchmarks-v2.2.1.md) and [v2.2.0](docs/benchmarks-v2.2.0.md).

---

## Documentation

| Topic | Link |
| :--- | :--- |
| **Benchmarks & Case Studies** | [Live Benchmark Report](docs/benchmarks.md) · [Multi-Week Case Studies](docs/case-studies.md) |
| **Setup & Onboarding** | [Installation](docs/installation.md) · [Getting Started](docs/getting-started.md) · [Multi-IDE Support](docs/integrations/multi-ide.md) |
| **Usage & Dashboard** | [Usage Guide](docs/usage.md) · [Dashboard & 3 Code Graphs](docs/dashboard.md) |
| **Architecture & Reference** | [Architecture](docs/ARCHITECTURE.md) · [MCP Surface](docs/reference/mcp-surface.md) · [Project Context Tools](docs/reference/project-context-tools.md) |
| **Skills & Visuals** | [Skills Overview](docs/skills/SKILLS_OVERVIEW.md) · [Image Prompts](docs/images/IMAGE_PROMPTS.md) |
| **Project** | [CHANGELOG](CHANGELOG.md) · [CONTRIBUTING](CONTRIBUTING.md) · [SECURITY](SECURITY.md) |
