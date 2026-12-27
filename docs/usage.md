# Agent Guidance MCP Usage Guide

[Back to README](../README.md)

Common usage patterns and workflows for AI agents using the Agent Guidance MCP server.

---

## Session Lifecycle: The 6-Step Pattern

Every coding task follows a strict 6-step execution lifecycle:

1. **Initialize Context & Discover Skills**: Call `task_pipeline(task="...", project_path="...", phase="plan")` to initialize project boundaries, detect architecture, and unlock the priority gate (pass `conversation_id` on multi-agent runs; optional `parent_conversation_id` delegates an approved parent plan to edit subagents).
2. **Inject Skills (Auto by Default)**: Auto Skill Selection is ON by default (toggleable in Dashboard `#rules`). When ON, `task_pipeline` inline-loads up to 2 high-confidence skills (`>= 0.75` or explicitly mentioned) and clears pending proposals automatically even when `0` match (no extra `select_skills` round-trip). When OFF (`SKILL_PROPOSAL`), confirm via `ask_question` and call `select_skills(skills=[...], user_confirmed=true)`.
3. **Inspect Code Graph (Hybrid Native-vs-MCP Boundary)**: Use **Native** (`read_file` / `rg` / `Select-String`) for known file paths/line ranges (including docs, configs, logs, and pre-edit reads) and exact literal text search. Use **MCP `project_context`** for semantic discovery (`search`, `graph_rag`, `navigate`), graph/impact/reuse (`callers`, `callees`, `references`, `blast_radius`, `data_flow`, `reusable`, `subgraph_bundle`), and AST outlines (`symbols`) on large files (`> 400L`). Multi-item outputs are capped at `12 KB` (top-`20` default on `callers`/`references` with file/dir summary) and single reads at `16 KB`.
4. **Plan, Critique & Get User Approval**: Create/update `implementation_plan.md` with `Critical Challenge / Trade-offs`, `Cross-Feature Impact`, `Edge Cases & Failure Modes` (for plans touching source code), and `- [ ]` checklist sections (`PLAN_CRITIQUE_REQUIRED` gate), and obtain explicit user approval.
5. **Authorize Edit & Sync Related Files**: Edit authorization is decoupled from file reading — use `approve_plan` (auto-authorize) or batch `workflow_gate(action="authorize_edit", project_path="...", relative_paths=[...], risk_level="LOW", justification="...")`. Keep surfaced `Related Files to Inspect / Keep in Sync` (dependents and co-change files) consistent.
6. **Empirical Verification & Self-Repair**: Run tests/linters, self-repair any failing code or related files, mark completed checklist items `[x]` directly in `implementation_plan.md` (`completed_items` applies only when no disk plan artifact is tracked), and record `workflow_gate(action="pass_verification", verification_command="...", expected_output_keyword="...", exit_code=0, verification_output=...)` (or pre-register via `guidance(operation="verify")`). When all checklist + follow-up items pass cleanly with zero safety blockers, `pass_verification` auto-advances to `Proposal` (`advance(target_stage="Proposal")` remains idempotent).

---

## Example 1: Turn 1 Initialization (`task_pipeline`)

```json
{
  "task": "Add JWT authentication to Express API with unit tests",
  "project_path": "/absolute/path/to/project",
  "phase": "plan"
}
```

Returns project file counts, detected architecture pattern (e.g. `Clean_Architecture`), dynamic split blueprint, memorized project learnings, and unlocks subsequent gated tools.

### Minor Task Fast-Path Exemption

For trivial changes (typos, comments, docs, or single-file bugfixes < 20 lines), use Fast-Path:
```json
{
  "task": "Fix typo in README installation commands",
  "project_path": "/absolute/path/to/project",
  "is_minor": true
}
```
- **Direct Build Transition**: Automatically advances workflow stage to `Build` (`plan_approved = true`).
- **Ceremonies Bypassed**: Skips skill proposal prompts (`ask_question`) and formal `implementation_plan.md` generation.
- **Strict Boundary Guard**: Capped at max 1 code file or 3 doc files to prevent unapproved scope creep.

---

## Example 2: Project Code Context & GraphRAG (`project_context`)

### Directory Tree Scan (Default max_depth = 3)

```json
{
  "operation": "tree",
  "project_path": "/absolute/path/to/project",
  "max_depth": 3
}
```

### 6-Phase Search Cascade

```json
{
  "operation": "search",
  "project_path": "/absolute/path/to/project",
  "query": "jwt auth middleware"
}
```

### Token-Bounded File Read (Function-Aware 400L / 800L Cap)

```json
{
  "operation": "read",
  "project_path": "/absolute/path/to/project",
  "relative_path": "src/auth/token_service.rs",
  "start_line": 1,
  "end_line": 80
}
```

### Precise Symbol Extraction

```json
{
  "operation": "read",
  "project_path": "/absolute/path/to/project",
  "relative_path": "src/auth/token_service.rs",
  "target_symbol": "verify_token"
}
```

### Unified Read-and-Authorize (Single File & Cluster)

Read code context and simultaneously authorize file modifications in **1 turn**, avoiding a subsequent `authorize_edit` call. Supports `operation="read_and_authorize"`, `operation="read_auth"`, or `authorize: true`:

```json
{
  "operation": "read_and_authorize",
  "project_path": "/absolute/path/to/project",
  "relative_path": "src/auth/token_service.rs#verify_token",
  "justification": "Refactor token verification logic"
}
```
- **Direct vs. Deferred**: In `Build` stage, grants instant edit authorization and generates pre-edit snapshots. In `Plan` stage, queues targets into `deferred_authorized_paths` for 1-turn activation upon plan approval.
- **Pending New Files**: Non-existent files are safely declared and checked for soft domain cohesion advisories (`DOMAIN_COHESION_ADVISORY`) before creation.

### Clustered Read & Universal Target Path Spec

Inspect multiple related files, exact AST symbols, and line slices in a single turn under a `1,600`-line cluster budget (configurable via `.agent-guidance.toml`):

```json
{
  "operation": "read",
  "project_path": "/absolute/path/to/project",
  "relative_paths": [
    "src/auth/token_service.rs#verify_token",
    "src/config/jwt.rs:1-40",
    "src/auth/new_verifier.rs"
  ],
  "authorize": true
}
```

- **Target Path Specs**: Supports URI fragment syntax (`#symbol`) and line range slicing (`:start-end`).
- **Deferred Pre-Authorization**: When invoked during `Plan` stage with `authorize: true`, valid paths are queued in `deferred_authorized_paths` and automatically authorized upon plan approval (`workflow_gate(action="approve_plan", user_confirmed=true)`), cutting tool call overhead by 50%.
- **New File Declarations**: Files pending creation are marked `[NEW FILE - Pending Creation]` and checked against plural container suffixes (`*services`, `*utils`, etc.) for non-blocking `DOMAIN_COHESION_ADVISORY` hints.

### Subgraph Bundling with Direct Authorization (`subgraph_bundle`)

Packs target symbol definition, 1-hop inbound callers, and 1-hop outbound callees into a single token-bounded context snippet (< 250 LOC) with one-turn edit authorization:

```json
{
  "operation": "subgraph_bundle",
  "project_path": "/absolute/path/to/project",
  "target_symbol": "src/auth/token_service.rs#verify_token",
  "loc_budget": 250,
  "authorize": true
}
```
- **Target Path Spec**: Supports `path#symbol` directly in `target_symbol` or `query`.
- **Authorization Scope**: Authorizes target file by default; pass `authorize_all: true` to include all callers and callees.
- **Stage Alignment**: Authorizes directly in `Build` stage; queues into `deferred_authorized_paths` in `Plan` stage.

### Session-Bounded AST Response Cache (Zero-Cost Repeated Reads)

To prevent redundant Tree-sitter AST parsing and filesystem stat roundtrips when reviewing code across multiple turns:
- **30-Second TTL**: Caches rendered bounded AST slices, zoom reads, and code skeletons in memory for 30 seconds.
- **Dual Invalidation Strategy**: Validates TTL alongside zero-cost filesystem `mtime` checks (`fs::metadata(path).modified()`). If any external process, IDE editor, or Git command modifies the file on disk, the cache is instantly bypassed.
- **Event-Driven Eviction**: File modification signals within the agent workflow (`record_modified_file`, `drain_dirty_files`) immediately evict cached slices for affected files.
- **Transparent Telemetry**: Cache hits are transparently annotated with `[ag: AST Response Cache Hit (freshness: Xs/30s)]` while always executing fresh edit authorizations (`helpers_auth`) and updating rollback snapshots.

### Live OS File Watcher & Write-Through Sync

An OS `notify` filesystem watcher debounces edits (500ms) and automatically re-indexes modified source files into `.agent-context/code_graph.db` in real time, so you rarely need manual `--reindex` runs. On queries and explicit `workflow_gate(action="sync_file" | "invalidate", project_path="...", relative_path="...")` calls, the hybrid write-through pipeline:

- **Detects same-second & same-length edits**: Uses millisecond `modified_at`/`indexed_at` timestamps plus `content_hash` comparison for indexable files (`<= 100 KB`), avoiding blind spots and skipping oversized (`> 100 KB`) files cleanly.
- **Batches dirty sync with scoped 1-hop cross-edges**: Checks queued dirty files, active `authorized_files`, `modified_files`, and explicit query targets in one `BatchTxGuard` pass; refreshes incoming/outgoing cross-file edges synchronously when `<= 32` files are affected and defers high-fan-in hubs (`> 32`) to the coalesced background worker.
- **Invalidates caches & preserves LSP sync**: Invalidates `ast_cache` and `ProjectSnapshot` on targeted changes while preserving LSP `didClose` notifications for deleted files.
- **Prioritizes recently edited vectors**: Orders unembedded symbols/chunks by `indexed_at DESC, modified_at DESC` and embeds edited `priority_files` ahead of older backlog on the coalesced background worker.

### Call Graph & Blast Radius Analysis

Find callers of `verify_token` (defaults to `limit=20`, clamped `1..=200`, with a unique-file and top-5 directory summary when truncated):
```json
{
  "operation": "callers",
  "project_path": "/absolute/path/to/project",
  "query": "verify_token",
  "limit": 20
}
```

Calculate blast radius and generate Mermaid DAG:
```json
{
  "operation": "blast_radius",
  "project_path": "/absolute/path/to/project",
  "query": "TokenService"
}
```

### LSP Goto Definition

```json
{
  "operation": "definition",
  "project_path": "/absolute/path/to/project",
  "relative_path": "src/main.rs",
  "query": "AuthMiddleware"
}
```

---

## Example 3: Workflow Governance & Stage Management (`workflow_gate`)

### Check Stage Status

```json
{
  "action": "status",
  "project_path": "/absolute/path/to/project"
}
```

### Approve Plan (Single Approval Path & Auto-Authorization)

`workflow_gate(action="approve_plan", user_confirmed=true)` is the sole plan-approval entry point (`set_stage`, `advance`, and `task_pipeline` do not approve plans inline). Calling `approve_plan` validates critique and cross-feature impact sections (`PLAN_CRITIQUE_REQUIRED`), extracts target files and `- [ ]` checklist items from `implementation_plan.md` (or custom `artifact_path`), locks a SHA-256 digest of the ordered checklist items, tracks dependents/co-change files in `impacted_related_files`, combines targets with any `relative_paths` or queued `deferred_authorized_paths`, and batch pre-authorizes them in a single turn. Transitioning to `Proposal`/`Review` checks the disk checklist hash (`PLAN_TAMPERED` if items are deleted, reworded, reordered, or the file is removed; prose edits outside the checklist stay allowed) and enforces `PLAN_INCOMPLETE` until checklist items are checked `[x]` directly on disk (with `completed_items` honored only when no disk plan artifact is tracked):

```json
{
  "action": "approve_plan",
  "project_path": "/absolute/path/to/project",
  "user_confirmed": true,
  "justification": "Implement approved architecture changes"
}
```

### Authorize File Edit (Single File & Batch Authorization)

Authorize single files or batch related domain files together; when a file exceeds the project-adaptive soft cohesion threshold or has high function complexity, AST quality and domain cohesion advisories are surfaced non-blockingly:

```json
{
  "action": "authorize_edit",
  "project_path": "/absolute/path/to/project",
  "relative_paths": ["src/auth/token_service.rs", "src/auth/token_validator.rs"],
  "risk_level": "LOW",
  "justification": "Refactor/Decompose token validation into focused sub-module"
}
```

### Transition Workflow Stage

```json
{
  "action": "set_stage",
  "project_path": "/absolute/path/to/project",
  "target_stage": "Test_Recheck"
}
```

### Test-Safety Blocker, Empirical Verification & CI Guard

Register verification expectations with `guidance(operation="verify")` and record real command output with `workflow_gate(action="pass_verification")`:

```json
{
  "operation": "verify",
  "project_path": "/absolute/path/to/project",
  "verification_command": "cargo test",
  "expected_output_keyword": "test result: ok"
}
```

- **Blocking checks (`TEST_SAFETY_VIOLATION`)**:
  - `VERIFY_COMMAND_PROD_TARGET`: blocks production or destructive targets in verification commands (`NODE_ENV=production`, `APP_ENV=production`, `DROP DATABASE`, `TRUNCATE TABLE`, `rm -rf /`, etc.).
  - `TEST_MOCK_NAMESPACE_MISMATCH`: catches Python `patch("...")` and JS `jest.mock`/`vi.mock` path mismatches that silently execute live code instead of the mock.
- **Safety advisories** (opt out intentionally via `test-safety-allow: <tag>`): flags `TEST_UNVERIFIED_SIDE_EFFECT_MOCK` (mocks without call assertions), `TEST_UNSANDBOXED_REAL_STATE` (direct references to `APPDATA`, `HOME`, `~/.config`, `DATABASE_URL`, etc. without a temp/in-memory sandbox), `TEST_UNSANDBOXED_APP_INIT`, and persistence write-boundary risks.
- **Empirical proof enforcement**: `pass_verification` rejects non-zero `exit_code`, missing `expected_output_keyword`, zero-test runs (`0 passed`, `no tests ran`, `collected 0 items`, `ran 0 tests`, `0 specs`), Python tracebacks, non-zero `errors:`, and line-anchored `TypeError:` / `SyntaxError:` / `panicked at` output so agents cannot report unverified passes. `fix_attempts` is counted solely by `set_stage("Fix")`, while `pass_verification` trips `CIRCUIT_BREAKER_TRIPPED` independently at `repeat_count >= max_fix_attempts` or `total_failures >= 2 * max_fix_attempts`.
- **Pre-approval validation**: call `workflow_gate(action="validate_plan", project_path="...")` before presenting `implementation_plan.md` to catch missing artifacts, critique/impact sections, checklist items, or out-of-workspace paths early.
- **Standalone CI guard**: run `agent-guidance --check` (blockers only) or `agent-guidance --check --strict` (blockers + advisories) in local scripts or CI pipelines.

### Pre-Edit Snapshot Diff & 1-Command Rollback

Every edit authorization stores pre-edit file snapshots under `.agent-context/snapshots/{session_id}/`:

- **Inspect changes**: `session_continuity(operation="diff", project_path="...")` reports modified files and line deltas against session snapshots.
- **Restore cleanly**: `workflow_gate(action="rollback", project_path="...")` restores the pre-edit session snapshot in one command before touching Git, releases session leases, resets `edit_authorized`/`fix_attempts`/failure counters (`fast_path_files` is preserved while in Fast-Path to keep the 1-code-file quota intact), and immediately re-syncs restored files into `.agent-context/code_graph.db` while invalidating cached AST and project snapshots.

---

## Example 4: Session Memory & Continuity (`session_continuity`)

Save session progress across restarts:

```json
{
  "operation": "save",
  "project_path": "/absolute/path/to/project"
}
```

Record persistent architectural instinct or project rule:

```json
{
  "operation": "learn",
  "project_path": "/absolute/path/to/project",
  "learning": "Database migrations must execute inside an explicit SQL transaction.",
  "category": "domain_rule",
  "pinned": true
}
```

Generate cross-agent session handoff summary (resolves pre-edit snapshots from `.agent-context/snapshots/{session_id}/<rel_path>`, shared with `session_continuity(operation="diff")` and `workflow_gate(action="rollback")`):

```json
{
  "operation": "handoff",
  "project_path": "/absolute/path/to/project",
  "next_action": "Run integration tests and update API documentation."
}
```

---

## Multi-Week & Loop-Free Session Patterns

To sustain week-long tasks across 40k-227k+ LOC repositories without context collapse, drift, or retry loops:

1. **Ground searches in the per-project Vector DB & Code Graph**: Call `project_context(operation="search", ...)` with natural-language queries (hybrid FTS5 + Int8 ONNX vectors + learned aliases) and `subgraph_bundle` (`< 250 LOC`) instead of scanning directories or dumping full files.
2. **Record architectural rules early**: Save persistent invariants with `session_continuity(operation="learn", ..., pinned=true)` so every new `task_pipeline` turn re-injects them automatically.
3. **Checkpoint across restarts**: Use `session_continuity(operation="save")` and `session_continuity(operation="handoff", next_action="...")` to resume cleanly with pre-edit snapshot diffs intact.
4. **Close every plan item before finishing**: Mark completed items `[x]` directly in `implementation_plan.md` (`completed_items` applies only when no disk plan artifact is tracked) so `PLAN_TAMPERED` and `PLAN_INCOMPLETE` verify 100% completion.
5. **Respect `impacted_related_files` & the 3-Attempt Circuit Breaker**: When verification fails, inspect the surfaced Self-Repair Directives and dependent/co-change files together before retrying. After 3 consecutive failed fixes, stop editing, inspect snapshot diffs or roll back, and reassess the root cause.

See [Production Case Studies](case-studies.md) for anonymized telemetry from multi-week runs.

---

## Security Verification & Binary Provenance

Verify binary integrity, publisher identity, and platform digital signatures directly from the CLI:

```bash
agent-guidance --fingerprint
# or: agent-guidance --verify-signature
```

Outputs a structured provenance report:
- **Publisher**: Verified identity (`Jun Mystery <darkzeuslk@gmail.com>`)
- **Cryptographic Digest**: Pure-Rust SHA-256 binary hash
- **Target & Commit**: Build architecture and Git commit hash
- **Signature Status**: Platform digital signature validity (Windows Authenticode, macOS codesign, Linux GPG)

### 100% Local-First Privacy

- **Zero cloud code uploads**: `.agent-context/code_graph.db`, skill vectors, Int8 ONNX inference, and `~/.agent-guidance/usage.db` stay strictly on your local machine (or your private LAN ML worker protected by Bearer authentication).
- **No external telemetry**: Usage metrics and session snapshots are written solely to local SQLite/JSON files; nothing phones home to third-party SaaS services.

---

## Token Guidance & Best Practices

- **Project-Adaptive Cohesion & Function Complexity**: File-size thresholds adapt to the repository (`code_graph.db` + `.agent-guidance.toml`) with no hard 300/150 LOC file cap. Keep cohesive files intact, keep functions focused (`<= 60 LOC`, cyclomatic `<= 10`, cognitive `<= 15`, nesting `<= 4`), organize by domain/feature, and run language static linters (`cargo clippy`, `eslint`, `ruff`, `golangci-lint`); tests, docs, data, configs, assets, and `.mdc` files are exempt.
- **Reusability-First & DRY**: Prefer reusable UI components, design tokens/assets, parameterized functions/helpers, and data-driven configs/constants over hardcoded code across all GUIs and languages (search existing shared code first; avoid premature over-abstraction). New files matching existing abstractions or shared modules emit a non-blocking `REUSE_ABSTRACTION_REMINDER` by default (opt into read-before-create blocking via `[workflow] require_reuse_justification = true` in `.agent-guidance.toml`).
- **Code-Read Token Savings Scope**: Measured token savings (`99.7% - 99.8%` in [Production Case Studies](case-studies.md)) come from ML + FTS5 discovery followed by AST-sliced reads (`target_symbol`, Structural Skeletons, Zoom Reads, `400L`/`800L` caps, `1,600L` cluster budget). `compress_markdown` is intentionally skipped on source code reads (`skip_compression`) so returned code is never modified; user prompts, reasoning tokens, and generated code output are unchanged.
- **Rule Precedence Hierarchy**: User's main rules (`AGENTS.md`, `RULES.md`, system prompt) always take precedence over injected MCP tool micro-rules.
- **Targeted Reads**: Prefer `target_symbol` or `start_line`/`end_line` ranges over whole-file dumps.
- **Tree Scans**: Use `max_depth=3` (default) for balanced project overview.
- **Avoid Duplication**: Search for existing utilities and ML semantic clones (`cosine >= 0.88`) with `project_context(operation="reusable")` before adding new helper logic.

## Related Docs

- [Production Case Studies](case-studies.md)
- [MCP Surface Reference](reference/mcp-surface.md)
- [Dashboard & 3 Code Graphs](dashboard.md)
- [Client Configuration](setup/client-configuration.md)
- [Architecture](ARCHITECTURE.md)
