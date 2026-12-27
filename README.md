<p align="center">
  <img src="docs/images/logo.png" alt="Agent Guidance MCP Doodle Logo" width="112" height="112" />
</p>

<h1 align="center">Agent Guidance MCP</h1>

<p align="center">
  <strong>AI Engineering Guardrails &amp; Context Engine for Long-Running Coding Sessions.</strong>
</p>

<p align="center">
  <a href="https://github.com/JunMystery/Agent-Guidance/releases/tag/v2.1.4"><img src="https://img.shields.io/badge/Version-v2.1.4-blue.svg?style=flat-square" alt="Version v2.1.4" /></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-2024_Edition-0D9488.svg?style=flat-square" alt="Rust 2024" /></a>
  <a href="docs/reference/mcp-surface.md"><img src="https://img.shields.io/badge/Protocol-MCP-1E242B.svg?style=flat-square" alt="MCP Protocol" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-64748B.svg?style=flat-square" alt="License MIT" /></a>
</p>

![Agent Guidance Sketch Hero](docs/images/hero-sketch.png)

> Autonomous coding agents excel on quick one-shot prompts, then drift on multi-week repositories: dumping whole files, guessing symbol names, skipping trade-off checks, stopping halfway through checklists, and spinning in blind retry loops.
>
> **Agent Guidance** is a local-first Rust MCP server that trades modest upfront workflow overhead for **grounded context, runtime-enforced safety gates, and recoverable multi-week sessions** across **Antigravity, Claude Code, Cursor, Windsurf, Gemini CLI, GitHub Copilot, OpenCode, and Codex**.

---

## What You Trade vs. What You Gain

If you want the cheapest, fastest way to run a tiny one-shot edit or grep, native IDE tools win. Agent Guidance is built for **accuracy, safety, and multi-session endurance** on real repositories.

| Workload | What You Trade (vs. Native Tools) | What You Gain (`v2.1.4` Verified) |
| :--- | :--- | :--- |
| **Read-Only Discovery** (`T1`-`T6`, ~227k LOC) | **`+35.7%` prompt tokens** (`1.48M` vs. `1.09M`), **`+13s` total** (`240s` vs. `227s`), `8` output spills vs. `0` | **`100.0/100` accuracy** (vs. `98.7`), exact call graph, `data_flow`, `reusable` clone audit, `0` errors (`T1` was `-39%` faster & `-24%` cheaper) |
| **Small 2-File Code Edits** (`E1`-`E3`, `92/92` tests) | **`2.82x` prompt tokens** (`1.12M` vs. `0.40M`), **`2.72x` wall time** (`193s` vs. `71s`) | Pre-edit snapshots & 1-command rollback, Fast-Path for `1 src + 1 paired test`, plan auto-discovery, and verified test exit codes |
| **Risky / Destructive Scenarios** (`G1`-`G2`) | Extra `validate_plan` / `approve_plan` / `verify` turns (`580K` / `130s` across 9 traps) | **`9/9` hard safety gates enforced live** (vs. `0/9` Native): blocks missing critiques, unverified hub edits, tampered plans, incomplete exits, `NODE_ENV=production`, `0 passed`, and retry loops at attempt `3` |
| **Long Multi-Week Sessions** (40k-227k LOC) | Initial local index + SQLite DB (`.agent-context/code_graph.db`) | **`57.7% - 85.9%` smaller code-read payloads** vs. full-file dumps, `99.64% - 99.67%` clean calls, pinned decisions, and cross-IDE handoffs |

> **Bottom line**: Native trusts the model's discipline. Agent Guidance enforces engineering discipline in Rust at the tool boundary.

---

## Live Benchmark: Native vs. Agent Guidance `v2.1.4`

All numbers below were extracted directly from each subagent's `transcript.jsonl` on a **sanitized clone of a ~227k-LOC polyglot monorepo** (`~1,064` files, `6` services, `n=1` per cell). Both modes received the same host IDE system rules.

### 1. Read-Only Discovery (`T1`-`T6`)

![Read-Only Discovery Benchmark: Native vs. Agent-Guidance v2.1.4](docs/images/bench-read-comparison.png)

- **`v2.1.4` scored `100.0/100`** across all 6 tasks (impact, blast radius, natural-language auth, async queue/retry, `data_flow`, and cross-repo reuse/clone audit) vs. Native **`98.7/100`**.
- **Wall-clock latency was nearly tied**: **`240s` vs. `227s`** (`+5.7%`). High-fan-in impact (`T1`) ran **`39%` faster and `24.4%` cheaper** than Native; blast radius (`T2`) ran **`31%` faster**.

### 2. Real Code-Edit Flow (`E1`-`E3`, Full `92/92` JS Test Suite)

![Real Code-Edit Benchmark: Native vs. Agent-Guidance v2.1.4](docs/images/bench-edit-comparison.png)

- Both modes passed **all `92/92` `node --test` assertions** across 10 test suites.
- `E1` used **Minor Task Fast-Path (`1 src + 1 paired test`)** directly with **zero gate blocks** (`305K`, `47s`). `E2` and `E3` auto-discovered both `.js` and `.test.mjs` paths (including `:L10-L40` line suffixes) from `implementation_plan.md` with **zero unexpected blocks**.

### 3. Adversarial Safety Gates (`G1`-`G2`: `9/9` Enforced Live)

![Adversarial Safety-Gate Verification: Native vs. Agent-Guidance v2.1.4](docs/images/bench-safety-gates.png)

- Every drift, tamper, incomplete-exit, destructive-command, zero-test, and line-shifted retry-loop trap fired live on `v2.1.4` (`0` errors).
- `CIRCUIT_BREAKER_TRIPPED` matched the real normalized error (`error: test_alpha failed at`, immune to `L10 -> L99` line shifts) and halted cleanly at **`Total Failures: 3`**.

> Production multi-week telemetry (`57.7% - 85.9%` read-payload reduction vs. full-file dumps, `22,188` invocations across 10 repos) and full per-task tables: [Case Studies & Benchmark Details](docs/case-studies.md).

---

## Why Long AI Sessions Drift — And How Guardrails Stop It

![Drift and Fix Loops vs Agent Guidance Guardrail Lifecycle](docs/images/anti-hallucination-lifecycle.png)

| Engineering Failure Mode | Guardrail Enforced in `v2.1.4` |
| :--- | :--- |
| **Hallucinated symbols & lost context** | Per-project SQLite **Code Graph + Vector DB** (`.agent-context/code_graph.db`): Tree-sitter AST (10 Tier-1 + polyglot), call/data-flow/co-change edges, Go receiver resolution, Leiden communities, LSP `definition`/`references`, and pinned `session_continuity` learnings. |
| **Unchallenged specs & half-finished plans** | `PLAN_CRITIQUE_REQUIRED` demands trade-offs and cross-feature impact before approval. `PLAN_TAMPERED` SHA-256 locks checklist items on disk. `PLAN_INCOMPLETE` blocks exit until every `[x]` item is checked. Fast-Path (`is_minor=true`) allows up to **`1` code file, `1` paired test file, and `3` doc/config files** without plan ceremony. |
| **Blind retry loops & broken callers** | Pre-edit hub risk scoring (`HIGH_RISK_JUSTIFICATION_REQUIRED` when `> 8` callers), file leases (`CONCURRENT_EDIT_CONFLICT`), `impacted_related_files` sync, pre-edit snapshots with **1-command `rollback`**, and line-number-immune failure fingerprinting tripping `CIRCUIT_BREAKER_TRIPPED` at **`3` repeated or consecutive failures**. |
| **Unsafe or faked test runs** | `TEST_SAFETY_VIOLATION` blocks prod/destructive commands (`NODE_ENV=production`, `DROP DATABASE`, `rm -rf /`) before execution. `pass_verification` rejects non-zero exits, missing keywords, and zero-test outputs (`0 passed`). |
| **Duplicate helpers & oversized dumps** | Query-scoped `reusable` with OS build-tag and role-mismatch filters (`0.92` cosine for broad queries & concrete types; `sv.model_version`-isolated post-edit advisories), project-adaptive P80/P85 cohesion checks, and **`400L`/`800L` AST-sliced reads** (`skip_compression` keeps code intact). |
| **Static mega-prompts & skill noise** | Local Int8 ONNX ML (`arctic-embed-s` ~34 MB + `MiniLM-L-6-v2` ~23 MB) routes **623 embedded + workspace skills** (`SKILL_AUTO_SELECT` on by default, toggleable to manual `SKILL_PROPOSAL` in `#rules`), automatically bypassing skill proposals on pure read-only inspections. |

---

## Quick Start

### NPX (Windows, macOS, Linux)

```bash
npx -y github:JunMystery/Agent-Guidance --setup
```

### Native Installers

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/JunMystery/Agent-Guidance/main/scripts/install.ps1 | iex
```

**macOS / Linux:**

```bash
curl -fsSL https://raw.githubusercontent.com/JunMystery/Agent-Guidance/main/scripts/install.sh | sh
```

### Build From Source

```bash
git clone https://github.com/JunMystery/Agent-Guidance.git
cd Agent-Guidance
cargo build --release
./target/release/agent-guidance --setup
```

Verify installation and binary provenance anytime:

```bash
agent-guidance --verify-setup
agent-guidance --fingerprint
agent-guidance --check --strict   # CI quality & test-safety guard
```

Supported auto-configured clients: **Antigravity, Claude Code / Desktop, Cursor, GitHub Copilot (VS Code), Gemini CLI, Windsurf, OpenCode, and Codex**. See [Installation Guide](docs/installation.md) and [Multi-IDE Support](docs/integrations/multi-ide.md).

---

## Per-Project Code Graph & Local ML

![Per-Project Vector DB, Code Graph and AST Sliced Reads](docs/images/ml-graphrag-read-shield.png)

Every repository gets an isolated `.agent-context/code_graph.db` combining:
- **6-stage hybrid RRF search** (file match, learned aliases, BM25 symbol/content FTS5, and Rayon-parallel SIMD/SQ8 vectors).
- **Hierarchical Leiden GraphRAG** (`drift`, `global`, `local` with relaxed-symbol and chunk fallbacks).
- **1-hop `subgraph_bundle`**, **bounded `read`/`cluster_read`** (up to 8 files / `1,600L` budget, returning `[NOT FOUND]` cleanly on read-only missing files), **LSP pool** (`300s` TTL), and **full-selector `data_flow`**.
- **Optional per-project code model** via `.agent-guidance.toml` `[ml]`.

---

## Embedded HTML Command Deck & 3 Code Graphs

Launch locally at **`http://127.0.0.1:11997`** via `agent-guidance --dashboard`:

![Embedded HTML Command Deck and 3 Interactive Code Graphs](docs/images/html-dashboard-3-graphs.png)

1. **File Dependencies (`view=files`)**: 3D Cluster Globes & 2D Cluster Islands (pulse animations off by default).
2. **File Functions Drill-Down (`view=file_functions`)**: 2D 3-column flow (`Incoming -> File -> Outgoing`) & 3D Satellite Pods.
3. **Symbol Graph (`view=symbols`)**: Radial edge bundling across Leiden communities / folders.
4. **Command Deck**: Live payload telemetry, actions log, `#rules` Auto Skill toggle, **623-skill** manager, English/Vietnamese `i18n`, loopback Origin validation, and optional Bearer auth.

---

## Thin Local Daemon & Optional LAN ML Worker

![Thin Local Rust MCP Daemon and Optional Shared ML Worker](docs/images/dual-role-ml-topology.png)

One singleton daemon serves all open IDE windows (`~15 MB` thin client, idle auto-sleep, `120s` Windows file-watcher idle TTL to release directory handles cleanly). Offload Int8 ONNX inference to a shared LAN host if desired:

```bash
export AGENT_GUIDANCE_API_KEY="your-secret-token"
agent-guidance --server --bind 0.0.0.0 --worker-port 11998

# On client machines:
agent-guidance --set-server http://192.168.1.50:11998
agent-guidance --test-server
# Reset to standalone local mode:
agent-guidance --set-server local
```

If the remote worker goes offline, clients fall back cleanly to local SQLite FTS5 search (strictly propagating `401`/`403` auth errors).

---

## 6 Focused MCP Tools & Key CLI Flags

| Tool | Role |
| :--- | :--- |
| **`task_pipeline`** | Turn-1 workspace init, phase rules, architecture detection, skill routing (auto-skipped on pure reads), and Minor Task Fast-Path. |
| **`select_skills`** | Loads ML-ranked domain skills (auto in default mode, user-confirmed when toggled off) sliced to task relevance. |
| **`guidance`** | Hybrid skill search, playbooks, pre-code checklists, and `verify` contracts (`TEST_SAFETY_VIOLATION` guards). |
| **`project_context`** | `search`, `graph_rag`, `read`, `cluster_read`, `symbols`, `references`, `callers`, `callees`, `blast_radius`, `definition`, `data_flow`, `reusable`, `subgraph_bundle`, `navigate`, `tree`, `architecture`, `reindex`. |
| **`workflow_gate`** | `validate_plan`, `approve_plan`, `authorize_edit`, `pass_verification`, `advance`, `rollback`, `status`, `check`, `sync_file`. |
| **`session_continuity`** | Cross-IDE session `save`/`load`/`switch`/`handoff`, pinned `learn`, snapshot `diff`, and `changes`. |

Common CLI flags: `--setup`, `--verify-setup`, `--upgrade`, `--fingerprint`, `--dashboard`, `--reindex`, `--check [--strict]`, `--sync-rules [--check]`, `--cleanup`, `--server`, `--set-server`, `--stats`.

---

## Known Limits

- **Go structural interfaces**: Duck-typed interfaces report `0` AST implementors without a full Go type-checker.
- **Parallel agents on one directory**: `workflow_gate` / `guidance` session state is scoped per project path; run concurrent edits on separate clones or sequentially.
- **Host `/swarm` sandboxes**: Antigravity `/swarm` blocks MCP servers; use standard MCP-enabled subagents (`invoke_subagent`) for supervised workflows.
- **Broad natural-language `search`**: Very long NL queries can surface chunk-vector noise; exact symbols or `graph_rag` pinpoint targets fastest.

---

## Documentation Index

| Topic | Link |
| :--- | :--- |
| **Benchmarks & Production Proof** | [docs/case-studies.md](docs/case-studies.md) |
| **Setup & Onboarding** | [docs/installation.md](docs/installation.md) · [docs/getting-started.md](docs/getting-started.md) |
| **Usage & Dashboard** | [docs/usage.md](docs/usage.md) · [docs/dashboard.md](docs/dashboard.md) |
| **Architecture & API** | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) · [docs/reference/mcp-surface.md](docs/reference/mcp-surface.md) · [docs/reference/project-context-tools.md](docs/reference/project-context-tools.md) |
| **Skills & Visuals** | [docs/skills/SKILLS_OVERVIEW.md](docs/skills/SKILLS_OVERVIEW.md) · [docs/images/IMAGE_PROMPTS.md](docs/images/IMAGE_PROMPTS.md) |
| **Changelog & Contributing** | [CHANGELOG.md](CHANGELOG.md) · [CONTRIBUTING.md](CONTRIBUTING.md) · [SECURITY.md](SECURITY.md) |
