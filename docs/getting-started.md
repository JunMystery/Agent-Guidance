# Getting Started with Agent Guidance MCP

[Back to README](../README.md) | [Docs Hub](README.md)

Agent Guidance MCP is a **100% Native Rust 2024 Edition** MCP server that keeps AI coding agents grounded, critical, and loop-free across multi-week sessions on real repositories. It provides a per-project Code Graph + Vector DB, local Int8 ONNX ML discovery, AST-sliced code reads, upfront plan critique and completion gates, and an embedded HTML Command Deck with 3 interactive code graphs.

## Quick Start

### 1. Install

**Universal NPX (Windows, macOS, Linux):**
```bash
npx -y github:JunMystery/Agent-Guidance --setup
```

**Windows (PowerShell In-Memory):**
```powershell
irm https://raw.githubusercontent.com/JunMystery/Agent-Guidance/main/scripts/install.ps1 | iex
```

**Linux / macOS:**
```bash
curl -fsSL https://raw.githubusercontent.com/JunMystery/Agent-Guidance/main/scripts/install.sh | bash
```

**macOS Homebrew:**
```bash
brew install JunMystery/tap/agent-guidance
```

Verify installation and binary integrity:
```bash
agent-guidance --verify-setup
agent-guidance --fingerprint
```

See [Installation](installation.md) for source builds and troubleshooting.

### 2. Use in Your Workflow

Every coding session starts with a single call:

```python
task_pipeline(task="Describe what you're building", project_path=".", phase="plan")
```

This initializes project boundaries, detects architecture, runs Turn 1 hybrid skill discovery, injects pinned learnings, and unlocks gated tools.

| Tool | When to call | Mandatory Parameters |
| :--- | :--- | :--- |
| `select_skills(skills=[...])` | Load matched skills (auto-selected by default when Auto Skill Selection is ON) | `skills` |
| `guidance(operation="search"\|"verify", ...)` | Search skills/standards or register empirical verification contracts | `operation`, `query` or `verification_command` |
| `project_context(operation="search"\|"read"\|"subgraph_bundle", ...)` | Hybrid ML + FTS5 discovery and function-aware AST-sliced reads (`400L` default / up to `800L` per symbol, configurable via `.agent-guidance.toml`) | `operation`, `project_path` |
| `workflow_gate(action="approve_plan"\|"authorize_edit"\|"pass_verification", ...)` | Enforce critique & completion gates, authorize edits with snapshots, sync related files, and record verification | `action`, `project_path` |
| `session_continuity(operation="save"\|"load"\|"learn"\|"handoff", ...)` | Persist multi-week checkpoints, pinned learnings, and snapshot diffs | `operation`, `project_path` |

## Key Concepts

### Per-Project Code Graph & Local Vector DB
Each repository maintains `.agent-context/code_graph.db` storing Tree-sitter AST symbols, call/import edges, intra-procedural data-flow edges, co-change edges, learned aliases, 3-level Leiden communities, and per-project `symbol_vectors` / `chunk_vectors`. Local Int8 ONNX ML powers natural-language code search, GraphRAG context-gated skill matching, semantic clone detection (`cosine >= 0.88`), and optional per-project code-specialized embedding models under `.agent-guidance.toml` `[ml]`.

### Honest Code-Read Payload Shield
Token savings happen predominantly (`99.7% - 99.8%` in production telemetry) at the **Code Inspection & Retrieval layer** (`project_context read` / `cluster_read`): ML + FTS5 discovery pinpoints the right file/symbol first, then AST extraction, Structural Skeletons, Zoom Reads, and function-aware caps (`400L` default / up to `800L` per symbol, `1,600L` cluster budget) avoid full-file dumps. Returned source code intentionally skips `compress_markdown` (`skip_compression`) so code is never altered; user prompts, reasoning tokens, and generated output are outside MCP scope.

### Auto Skill Selection, Critique & End-to-End Persistence
- **AI + ML Skill Selection (Auto & Manual)**: Natural-language prompts are analyzed by local 2-Model ONNX ML (vector search + GraphRAG code-vector context gating + project tech/language filter + BGE Cross-Encoder reranking by default, configurable in Dashboard `#settings`) and then evaluated by the AI coding agent to auto-select only genuinely relevant matches when **Auto Skill Selection** is ON (`SKILL_AUTO_SELECT`, default — no extra LLM API key needed inside the MCP server). Users can take manual control anytime by toggling Auto OFF globally or per project in Dashboard `#rules` (`SKILL_PROPOSAL` + `ask_question` confirmation), naming or `/<skill>`-mentioning skills directly in the prompt (pinned first at score `1.0`), or invoking `select_skills` / browsing `#skills` directly.
- **`PLAN_CRITIQUE_REQUIRED`**: When a plan artifact exists, `approve_plan` requires non-empty critique/trade-off and cross-feature impact sections plus explicit human approval.
- **`PLAN_TAMPERED` & `PLAN_INCOMPLETE`**: `approve_plan` SHA-256 locks the ordered checklist items on disk (prose notes outside the checklist remain allowed); blocks exiting `Proposal`/`Review` if approved items are altered/deleted (`PLAN_TAMPERED`) or until every item is checked `[x]` directly in `implementation_plan.md` (`PLAN_INCOMPLETE`).

### Edit Risk Assessment, Self-Repair & 3-Attempt Fix Circuit Breaker
Edit authorizations score target files from `code_graph.db` (**Low** `< 3`, **Medium** `3-8`, **High / Critical Hub** `> 8` incoming dependents, blocking unapproved core edits without test-mitigation justification via `HIGH_RISK_JUSTIFICATION_REQUIRED`), enforce concurrent file-lease locks (`CONCURRENT_EDIT_CONFLICT`), surface `dependent_files` and co-change alerts (`impacted_related_files`), and capture pre-edit rollback snapshots. Verification failures emit Self-Repair Directives, and either **3 `Fix` stage entries** or **3 repeated occurrences of the same normalized failure signature** (line-number-immune test/error fingerprinting, including `A -> B -> A` ping-pong loops) trip `CIRCUIT_BREAKER_TRIPPED` to halt blind retry loops.

### Test-Safety Blocker, Empirical Verification & Standalone CI Guard
Before running verification, `TEST_SAFETY_VIOLATION` blocks destructive/prod targets (`NODE_ENV=production`, `DROP DATABASE`, `TRUNCATE TABLE`, `rm -rf /`) and mock namespace mismatches (`TEST_MOCK_NAMESPACE_MISMATCH`), while flagging unsandboxed live-state writes. `pass_verification` checks real `exit_code == 0`, `expected_output_keyword`, and rejects `0 passed` false positives; run the same checks standalone via `agent-guidance --check --strict`. See [Usage Guide](usage.md#test-safety-blocker-empirical-verification--ci-guard).

### Fast-Path, Live File Watcher, Rollback & Local-First Privacy
- **Minor Task Fast-Path (`is_minor=true`)**: Trivial typo, doc, or small bug fixes skip planning and skill prompts while staying capped at 1 code file or 3 doc files.
- **Live OS File Watcher & 1-Command Rollback**: An OS `notify` watcher keeps `.agent-context/code_graph.db` fresh automatically, while `session_continuity(operation="diff")` and `workflow_gate(action="rollback")` inspect or restore pre-edit snapshots in one command.
- **Shared Multi-IDE Daemon & Cross-IDE Handoff**: One singleton daemon serves all open IDEs (auto-sleeps after 60s idle), and `session_continuity(operation="handoff")` transfers context cleanly between agents ([Multi-IDE Guide](integrations/multi-ide.md)).
- **100% Local-First Privacy**: Code graphs, Int8 ONNX inference, and telemetry stay strictly local (or on your private LAN worker with Bearer auth) with zero cloud uploads and verifiable `--fingerprint` binary provenance.

### Embedded HTML Command Deck (`http://127.0.0.1:11997`)
Run `agent-guidance --dashboard` to inspect telemetry and **3 interactive code graphs** (File Dependencies 3D/2D, File Functions Drill-Down Pods, and Symbol Graph Radial Edge Bundling), edit micro-rules, and manage all 623 skills.

## Next Steps

- [Production Case Studies](case-studies.md) — anonymized multi-week evidence and accounting scope
- [Usage Guide](usage.md) — multi-week session patterns and detailed examples
- [Dashboard & 3 Code Graphs](dashboard.md) — embedded HTML Command Deck guide
- [MCP Surface](reference/mcp-surface.md) — all 6 tools, resources, and error codes
- [Architecture](ARCHITECTURE.md) — internals, daemon lifecycle, and ML pipeline
