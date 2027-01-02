# MCP Surface Reference

[Back to README](../README.md)

Complete reference for every public MCP tool, resource, and prompt exposed by the Agent Guidance MCP server.

---

## Tools (6)

All code inspection, modification, and execution tools require `task_pipeline` to be called first. Gated tools return `PRIORITY_REQUIRED` if called before `task_pipeline`. Ungated tools are `workflow_gate`, `session_continuity`, and `select_skills`.

All 6 tools expose a compact `tools/list` schema (`~7.1 KB`, `<= 9.5 KB`), accept optional `conversation_id` for multi-agent session isolation on the singleton daemon (keyed by `(session_id, canonical_project_key)`), and declare standard MCP `annotations` (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`). Long-running `reindex` operations (`project_context(operation="reindex")` and `guidance(operation="reindex")`) also emit live JSON-RPC `notifications/progress` updates when the client supplies `params._meta.progressToken`.

### 1. `task_pipeline` -- Call First (Unlocks Priority Gate)

One-stop context preparation, Turn 1 skill discovery, and priority gate unlocker. Initializes workspace boundaries, detects real project directory topology and architectural patterns, inline-loads up to 2 high-confidence skills (`>= 0.75` or explicit mention) when Auto Skill Selection is ON (clearing `pending_skill_proposals` even on `0` matches so no extra `select_skills` call is needed), supports `parent_conversation_id` plan delegation for parallel edit subagents, synthesizes repo-native blueprints, and injects memorized project learnings in a single response.

> **Dashboard ML Settings Endpoints**: Local HTTP dashboard (`127.0.0.1:11997`) also exposes `GET /api/ml/models`, `POST /api/ml/apply` (live download, smoke-test, config persist, and hot-swap with rollback), and `POST /api/ml/quick-score` (5-case local micro-benchmark) under `#settings`, alongside precision-aware `/health` (`ort-int8` / `ort-fp16` / `ort-fp32`).

```python
task_pipeline(
    task: str,                         # required — concise English task description (translate non-English prompts first)
    project_path: str,                 # required — absolute path of active working repository
    phase: str,                        # required — active development phase: "plan" | "build" | "implement" | "test" | "debug" | "review" | "refactor"
    conversation_id: str | None = None,# optional — isolates session state across parallel agents on one daemon
    parent_conversation_id: str | None = None, # optional — inherits plan_approved from a live approved non-fast-path parent on the same project
    is_minor: bool = False,            # optional — Minor Task Fast-Path Exemption (typos, comments, docs, single-file patches)
) -> str
```

**Returns formatted markdown containing:**
- `Task`, `Active Phase`, and `Project` summary (with total indexed file count).
- `Project Memorized Learnings` — semantically relevant past session learnings from `.agent-context/learnings.md`.
- `Dynamic Split Blueprint` — upfront domain/feature blueprint grounded in real repo directories, detected architecture (Clean Architecture, Layered Architecture, Package by Feature, CLI Pipeline, Flat Library, Orchestrator), calibrated quality baseline, and review candidates exceeding their adaptive soft limit.
- `Architecture Guidance` & `Core Phase Rules` — targeted execution mandates for active phase.
- `Priority Gate: PASSED` — confirms unlock for subsequent MCP tool calls.
- `-> NEXT STEP` — clear directive guiding next tool execution.

**Minor Task Fast-Path Exemption:**
If `is_minor: true` (or if the task description matches minor task heuristics such as typos, comments, docs, readme, or small single-file patches), `task_pipeline` automatically bypasses skill proposal modals (`ask_question`) and formal `implementation_plan.md` artifact generation. It auto-advances the workflow stage directly to `Build` (`plan_approved = true`, `is_fast_path = true`), allowing immediate inspection and editing. Enforces a Strict Boundary Guard of at most 1 code file or 3 doc/config files.

**Explicit Plan Approval:**
`task_pipeline` never auto-approves plans from prompt text. Call `workflow_gate(action="approve_plan", user_confirmed=True)` once the user explicitly approves `implementation_plan.md`.

**Example:**
```python
task_pipeline(task="Add JWT auth to Express API", project_path="E:/Github/MyApp", phase="plan")
```

---

### 2. `select_skills` -- Inject Selected Skills

Confirm which proposed or catalog skills to load into the active conversation context. Injects token-optimized markdown sliced to **`SLICE_TOKEN_BUDGET = 800` tokens per skill** (closing the former `<= 5`-section and oversized-first-section bypasses; no-`task` single skill loads are also capped at `800` tokens) and a **`2,400`-token per-call total cap** (overflow skills are listed as skipped; call `guidance(operation="get")` without `task` for full uncompressed content). YAML frontmatter and hollow parent headers are filtered out. Pass skill names (e.g. `['android-clean-architecture']`), or pass an empty array `[]` to skip all.

In **Remote Client Mode**, `select_skills` transparently forwards the active task from `task_pipeline` to the Remote ML Worker (`POST /api/skills/slice`), receiving vector-ranked section slices synced to the same `800`-token budget with local SQLite LRU caching in `usage.db`.

```python
select_skills(
    skills: list[str],                 # required — skill names to load (e.g. ["android-clean-architecture"]), or [] to skip
    task: str | None = None,           # optional active task description for semantic section slicing
    project_path: str | None = None,   # absolute path of active repository workspace
    user_confirmed: bool = False,      # user confirmation flag (required only when Auto Skill Selection is toggled OFF in Dashboard #rules)
    user_message: str | None = None,   # optional message or feedback from user regarding skill selection
) -> str
```

**Returns formatted markdown containing:**
- `Skill Selection Confirmed (<N>)` or `Skill Selection: No skills selected. Proceeding directly to task execution.`
- Sliced, compressed skill markdown bodies (`### Skill: <name>`).
- `Language Safety Rules` — micro-guidelines detected for the project tech stack (< 1ms).
- Dynamic token accounting recorded in `~/.agent-guidance/usage.db`.

**Aliases:** Tool alias `select_skill`; argument alias `skill` (string or comma-separated).

**Example:**
```python
select_skills(
    skills=["android-clean-architecture"],
    task="Implement repository pattern and domain usecases",
    user_confirmed=True
)
```

---

### 3. `guidance` -- Standards & Skill Catalog

Standards catalog, 2-stage vector search, 632 embedded skills, pre-code architecture blueprints, empirical verification contracts, and skill usage analytics. Supports 10 operations.

```python
guidance(
    operation: str,                    # required — search|get|list|precode|verify|workflow|ui_ux|docs|reindex_skills|analytics
    query: str | None = None,          # search query / keyword for search, docs, ui_ux, precode
    identifier: str | None = None,     # skill name/path for get / docs, or workflow stage for workflow (alias: topic)
    topic: str | None = None,          # alias for identifier on get / docs / workflow
    project_path: str | None = None,   # absolute path of active repository workspace
    verification_command: str | None = None,    # required for verify: shell test command (e.g. 'cargo test')
    expected_output_keyword: str | None = None, # required for verify: expected success keyword (e.g. 'ok')
) -> str
```

#### Operations

| Operation | Required Args | Description |
|---|---|---|
| `search` | `query` | 2-stage `jinaai/jina-embeddings-v2-base-code` (768-dim Int8) vector search + `Xenova/bge-reranker-base` (Int8) Cross-Encoder re-ranking (FP16/FP32 env overrides; legacy Arctic/MiniLM offline fallback; non-ASCII guard) across skills catalog. Fast shallow language profile matching (< 2ms). |
| `get` | `identifier` \| `topic` | Retrieve compressed body of an embedded, staged (`~/.agent-guidance/staging/skills/`), or local workspace skill (`.agents/skills`) via `resolve_skill` with markdown path/slug lookup. |
| `list` | -- | List all registered skills in embedded catalog and workspace (`.agents/skills`). |
| `docs` | `query` \| `identifier` | Search technical documentation cheat-sheets with token-bounded markdown slicing (< 400 tokens). |
| `workflow` | `identifier` (stage) | Load stage workflow guide (`plan`, `context`, `build`, `test`, `review`). |
| `precode` | `query` | Structured pre-code checklist (Real Repo Topology, Adaptive Quality Thresholds, AST Complexity Targets & Static Linter Hints, Language Rules, Symbol Grounding, Error Boundaries). |
| `verify` | `verification_command`, `expected_output_keyword` | Register empirical verification contract to satisfy anti-hallucination mandate. |
| `ui_ux` | `query` | Retrieve UI/UX guidelines and modern design standards. |
| `reindex_skills` | -- | Force refresh semantic vector index for skills and rebuild local passage cache (`~/.agent-guidance/passage_vectors.bin`). (Alias: `reindex`). |
| `analytics` | -- | Return skill usage analytics from `usage.db` (Alias: `skill_analytics`). |

**Examples:**
```python
guidance(operation="search", query="jwt auth express")
guidance(operation="get", identifier="android-clean-architecture")
guidance(operation="docs", query="rust testing", identifier="rust-patterns")
guidance(operation="precode", query="android kotlin UI")
guidance(operation="verify", verification_command="cargo test --bin agent-guidance", expected_output_keyword="test result: ok")
```

---

### 4. `project_context` -- Code Graph, AST & Semantic Search Engine

Read, search, navigate code graphs, and explore project files with function-aware token budgets (default `400L` whole-file / up to `800L` per symbol, configurable in `.agent-guidance.toml`), AST analysis, and persistent SQLite storage.

```python
project_context(
    operation: str,                    # required — see operations below
    project_path: str,                 # required — absolute path of active repository workspace
    query: str | None = None,          # search query / natural language / symbol name
    relative_path: str | None = None,  # relative file path for read, symbols, structure, learn_alias
    relative_paths: list[str] | None = None, # multiple file specs for clustered read ('path#symbol', 'path:10-50')
    authorize: bool = False,           # one-turn edit authorization (instant in Build, deferred in Plan)
    target_symbol: str | None = None,  # precise function/struct/class symbol to extract
    loc_budget: int = 250,             # LOC budget for subgraph_bundle (default: 250, clamped: 50..=500)
    max_depth: int = 3,                # max directory depth for tree operation (default: 3, max: 5)
    start_line: int | None = None,     # 1-indexed start line for read slice
    end_line: int | None = None,       # 1-indexed end line for read slice (400L default, expands up to 800L for a single enclosing fn)
    view_mode: str = "full",           # read mode: "full" (still bounded by 400L/800L read cap & 16 KB byte guard) | "skeleton" | "zoom" | "slice"
    mode: str = "drift",               # GraphRAG query mode: "global" | "local" | "drift" | "basic"
    scope: str = "all",                # scope for navigate: "symbols" | "files" | "edges" | "content"
    layer: str | None = None,          # architecture domain layer ("ui" | "domain" | "data" | "infrastructure")
    alias_term: str | None = None,     # natural language term for learn_alias
    resolved_symbol: str | None = None,# symbol name for learn_alias
    resolved_line: int | None = None,  # line number for learn_alias
    edges: list[dict] | None = None,   # semantic edges for enrich_graph: [{source, target, relation, description, confidence}]
    summaries: list[dict] | None = None,# domain summaries for enrich_graph: [{module_path, title, summary, tags}]
    allow_cross_workspace: bool = False,# explicitly permit reading/authorizing files outside active workspace root
) -> str
```

#### Operations

| Operation | Required Args | Description |
|---|---|---|
| `search` | `query` | 6-Phase Instant Cascade (<100ms): Alias Cache (<1ms) -> Symbol+`doc_comment` FTS5 (<5ms) -> Content FTS5 (<5ms) -> Symbol Vectors (<50ms) -> RAG Content Vectors (<100ms) -> Linked Sibling Projects. Uses per-channel RRF boosts (`symbol_fts: 1.3`, `symbol_vector: 1.2`, `content_fts: 0.9`, `content_vector: 0.65`), dynamic chunk threshold (`0.42` / `0.55` for `> 8` words), and top-20 cross-encoder reranking when loaded (falls back to RRF when offline). |
| `subgraph_bundle` | `target_symbol` (or `query` / `symbol`) | Single-turn multi-file context pack capped at **`12 KB`**: Target symbol definition + 1-hop caller/callee snippets including `dynamic_dispatch` edges labeled by `edge_type` (dispatch count capped in blast-radius scoring) under token budget (default 250 LOC, clamped 50..=1200, target up to 400 LOC). Supports URI spec syntax (`path#symbol`), direct/deferred edit authorization (`authorize=True`), and full dependency authorization (`authorize_all=True`). (Alias: `bundle`). |
| `tree` | -- | Repository directory tree scan. Accepts `max_depth` (default: 3, range: 1..=5). |
| `read` | `relative_path` \| `relative_paths` | Legacy-compatible bounded file read (default `400L` whole-file expanding up to `800L` for `target_symbol`/`#symbol` and single-function ranges, plus a **`16 KB`** single-read byte guard; multi-file clusters enforce `1600L` and **`12 KB` byte pre-check** skeletonizing overflow, configurable via `.agent-guidance.toml` `[read]`). Under the current Rule 2 boundary, Native `read_file`/`rg` handles known-path/line reads while MCP handles discovery, `symbols` outlines (`> 400L`), impact/graph queries, and `workflow_gate` authorizations. Legacy runtime aliases `cluster_read`, `read_cluster`, `read_and_authorize`, and `read_auth` remain accepted. |
| `symbols` | `relative_path` | Extract functions, structs, enums, classes, and traits across 10 Tier-1 Tree-Sitter languages (Rust, TS, TSX, JS, Python, Go, Java, C, C++, C#) plus Tier-2/frontend/DB parsers (Alias: `structure`). |
| `references` | `query` | Instant symbol usage lookup across codebase (default `limit=20`, clamped `1..=200`, with unique-file + top-5 dir overflow summary), capped at **`12 KB`**, labeled with `Coverage: fts_scan` (or `lsp_verified` when resolved via LSP). |
| `callers` | `query` | Graph query traversing AST call edges (default `limit=20`, clamped `1..=200`, with unique-file + top-5 dir overflow summary), capped at **`12 KB`** and labeled `Coverage: ast_only` (Alias: `incoming_calls`). |
| `callees` | `query` | Graph query traversing AST call edges (default `limit=20`, clamped `1..=200`), capped at **`12 KB`** and labeled `Coverage: ast_only` (Alias: `outgoing_calls`). |
| `blast_radius` | `query` | Calculates logarithmic change risk score and renders Mermaid LR diagram capped at **`12 KB`** and labeled `Coverage: ast_only` (Alias: `impact`). |
| `definition` | `query`, `relative_path` | Persistent pooled LSP goto-definition (`didOpen`/`didChange`/`didClose`, `AGENT_GUIDANCE_LSP_TIMEOUT_MS`) with fallback to SQLite symbol index (Alias: `goto_definition`). |
| `type_definition` | `query`, `relative_path` | Persistent pooled LSP type definition lookup with fallback to symbol table. |
| `graph_rag` | `query` | Directory-grouped community GraphRAG synthesizing macro summaries with local micro-retrieval (`mode="global" \| "local" \| "drift"`), capped at **`12 KB`**. |
| `reusable` | -- | AST & Graph analysis capped at **`12 KB`** surfacing existing base classes, abstract classes (including `TraitSpec`-backed `is_abstract`, e.g. C++ pure-virtual classes), interfaces, traits/protocols (including Go `>= 2`-method arity-matched implicit interfaces excluding generic pairs), reusable shared modules/functions (`fan_in` counts `calls`/`dynamic_dispatch` only; recognizes Rust `pub `, JS/TS `export `, Java/C# `public `, Go uppercase, and Python non-`_` visibility), and ML semantic clone pairs (excluding same-name direct `calls` pass-through delegations) across both functions/methods and classes/structs/records using subsystem-aware thresholds (`0.95` cross-subsystem, `0.90` same-subsystem, `0.88` same dir/`shared/`, `>= 0.92` for concrete types) (Aliases: `shared`, `reusable_candidates`, `detect_duplicates`). |
| `architecture` | -- | Detects and generates Mermaid layer flowchart of project architecture pattern. |
| `navigate` | `query` | Semantic vector graph traversal across symbols, chunks, and edges simultaneously. |
| `learn_alias` | `alias_term`, `relative_path` | Store natural language alias mapping in SQLite with automated 30/90-day decay. |
| `reindex` | -- | Force full AST re-parse (`doc_comment` extraction + `symbols_fts` sync) and queue background Int8 vector embedding for enriched symbols and chunks (`jinaai/jina-embeddings-v2-base-code` 768-dim default, or project `.agent-guidance.toml` `[ml]` code model; purges stale `model_version` vectors after active model succeeds). |
| `enrich_graph` | `edges` \| `summaries` | Push agent-discovered semantic edges and domain summaries into `.agent-context/code_graph.db` (Alias: `enrich`). |
| `semantic_query`| `query` | Query agent domain summaries and semantic edges via vector search (Alias: `semantic`). |
| `data_flow` | `query` | Bidirectional intra-procedural taint flow and dynamic dispatch trace backed by read-only `code_graph.db` queries, capped at **`12 KB`**, labeled `Coverage: ast_only`, with non-param/alias/field expressions labeled `"expr"` (Aliases: `dataflow`, `taint`, `flow`). |

**Examples:**
```python
project_context(operation="tree", project_path="E:/Github/MyApp", max_depth=3)
project_context(operation="subgraph_bundle", project_path="E:/Github/MyApp", target_symbol="src/service.rs#handle_request", loc_budget=250, authorize=True)
project_context(operation="search", project_path="E:/Github/MyApp", query="handle_api_stats")
project_context(operation="callers", project_path="E:/Github/MyApp", query="scan_project")
project_context(operation="callees", project_path="E:/Github/MyApp", query="handle_request")
project_context(operation="blast_radius", project_path="E:/Github/MyApp", query="ServerState")
project_context(operation="read", project_path="E:/Github/MyApp", relative_path="src/main.rs", start_line=1, end_line=120)
project_context(operation="read", project_path="E:/Github/MyApp", relative_path="src/router.rs", target_symbol="handle_request")
project_context(operation="read", project_path="E:/Github/MyApp", relative_path="src/router.rs", view_mode="zoom", target_symbol="dispatch")
project_context(operation="read", project_path="E:/Github/MyApp", relative_paths=["src/model.rs#User", "src/auth.rs:1-50", "src/new_service.rs"], authorize=True)
project_context(operation="graph_rag", project_path="E:/Github/MyApp", query="authentication lifecycle", mode="drift")
```

---

### 5. `workflow_gate` -- Governance & Stage State Machine

Manage active workflow stages, authorize file edits (project-adaptive AST complexity & cohesion advisories, domain cohesion checks), approve implementation plans, record test verifications, or restore rollback snapshots.

```python
workflow_gate(
    action: str,                       # required — check|status|validate_plan|set_stage|set_architecture|authorize_edit|advance|rollback|approve_plan|pass_verification|invalidate|sync_file
    project_path: str | None = None,   # working repository path
    relative_path: str | None = None,  # specific file to authorize edit on (required for authorize_edit)
    relative_paths: list[str] | None = None, # batch files to pre-authorize during approve_plan or authorize_edit
    artifact_path: str | None = None,  # optional custom path to implementation_plan.md for Server-Side Auto-Auth
    target_stage: str | None = None,   # target stage for set_stage / advance: Context|Plan|Ask_Revise|Build|Test_Recheck|Fix|Proposal|Review
    risk_level: str = "LOW",           # LOW | MEDIUM | HIGH (for authorize_edit / advance)
    justification: str | None = None,  # reason & test mitigation (mandatory for files with >8 dependents)
    architecture_pattern: str = "Auto",# Auto | Clean_Architecture | Layered_Architecture | Package_By_Feature | Orchestrator | CLI_Pipeline | Flat_Library
    user_confirmed: bool = False,      # user confirmation flag (required for approve_plan)
    user_message: str | None = None,   # evaluate message for approval keywords
    allow_cross_workspace: bool = False, # explicitly permit editing outside primary workspace root
    completed_items: list[str] | None = None, # optional checklist item identifiers when no disk plan artifact is tracked (mark [x] in implementation_plan.md directly when tracked)
    verification_command: str | None = None, # optional — register contract inline on pass_verification (runs TEST_SAFETY_VIOLATION guard)
    expected_output_keyword: str | None = None, # optional — expected substring when registering inline on pass_verification
    verification_output: str | None = None, # command output matched against expected_output_keyword in pass_verification
    exit_code: int | None = None,      # integer exit code for pass_verification (required when verification_command is registered)
    auto_advance: bool = True,         # optional — auto-advance to Proposal when verification passes, plan is complete, and 0 blockers exist
) -> str
```

#### Actions

| Action | Description |
|---|---|
| `check` | Check current stage, pending plan checklist count (when tracked), and evaluate `user_message` for approval keywords. |
| `status` | Display full workflow state: active stage, plan approval flag, fix attempt count, edit authorization status. |
| `validate_plan` | Pre-approval validation of `implementation_plan.md` (or `artifact_path`), enforcing active `workspace_roots` (`CROSS_WORKSPACE_WARNING`), `PLAN_ARTIFACT_NOT_FOUND`, `PLAN_CRITIQUE_REQUIRED` (including `## Edge Cases & Failure Modes` when targeting source code), and `PLAN_CHECKLIST_REQUIRED` before presenting the plan to the user. |
| `set_stage` | Manually transition workflow stage (`Context`, `Plan`, `Ask_Revise`, `Build`, `Test_Recheck`, `Fix`, `Proposal`, `Review`). Does not grant plan approval (call `approve_plan` first before `Build`/`Fix`), and enforces `PLAN_TAMPERED` (SHA-256 checklist lock) and `PLAN_INCOMPLETE` when exiting to `Proposal`/`Review` with altered or unchecked plan items (`completed_items` applies only when no disk plan artifact is tracked). |
| `set_architecture` | Detect, lock, and persist architectural pattern in `.agent-context/architecture.json`. |
| `authorize_edit` | Authorize editing a file (recorded in `authorized_files`, pruned from `impacted_related_files`). For new non-exempt, non-test files matching existing OOP abstractions or shared modules in `code_graph.db`, emits a non-blocking `REUSE_ABSTRACTION_REMINDER` by default (noting uninspected candidate files); when `[workflow] require_reuse_justification = true` is explicitly opted in, blocks with `REUSE_ABSTRACTION_CHECK_REQUIRED` until at least one candidate file is inspected in `inspected_files`. Attaches non-blocking project-adaptive AST quality advisories, `DOMAIN_COHESION_ADVISORY`, `Related Files to Inspect / Keep in Sync`, and cross-directory co-change hints, triggers zero-turn transition (`Plan -> Build` if approved), creates rollback snapshot, and unlocks write permission. |
| `advance` | Composite stage check, transition, and optional batch pre-authorization (requires prior `approve_plan` for `Build`/`Fix`; does not approve plans inline). Enforces `PLAN_TAMPERED` (SHA-256 checklist lock) and `PLAN_INCOMPLETE` (`completed_items` applies only when no disk plan artifact is tracked), records `impacted_related_files` for directly passed `paths`, and emits non-blocking post-edit quality, AST complexity, test coverage, and `Reuse & Duplicate Logic Advisory` (missing sibling inheritance or >= 88% vector clones) hints when advancing to `Proposal`/`Review`. (Alias: `advance_stage`). |
| `approve_plan` | Single plan-approval entry point (requires `user_confirmed=True` or approval keyword; also required when upgrading out of Fast-Path), clears Fast-Path flags after validation passes, and transitions to `Build`. When a plan artifact exists and `[workflow] require_plan_critique` is enabled (default `true`), enforces `PLAN_CRITIQUE_REQUIRED` for non-empty `Critical Challenge / Trade-offs`, `Cross-Feature Impact`, and (when touching source code) `Edge Cases & Failure Modes` sections and `PLAN_CHECKLIST_REQUIRED` when `require_plan_completion` is enabled. Supports **Server-Side Auto-Auth**: extracts target files and `- [ ]` checklist items from `implementation_plan.md` (or custom `artifact_path`), combines targets with `relative_paths` and queued `deferred_authorized_paths`, tracks dependents/co-change in `impacted_related_files`, and batch pre-authorizes in 1 turn. (Alias: `approve`). |
| `pass_verification` | Accepts optional inline `verification_command` + `expected_output_keyword` (same `TEST_SAFETY_VIOLATION` guard as `guidance(operation="verify")`). Hard-blocks `PLAN_TAMPERED` when `[workflow] require_plan_completion` is enabled (otherwise emits warning) and syncs checkboxes from disk (applying `completed_items` only when no disk plan artifact is tracked; `## Discovered Follow-ups` is append-only outside the original SHA-256 lock). Requires integer `exit_code` when `verification_command` is registered (`VERIFICATION_EXIT_CODE_MISSING`), blocks non-zero exits, checks modified test files against pre-edit snapshots for newly added skip/ignore directives (`TEST_INTEGRITY_VIOLATION` unless `justification >= 10` chars; soft advisory when assertions drop to `0`), requires non-empty `verification_output` when a verification contract is registered or non-exempt code files were authorized/modified (`VERIFICATION_OUTPUT_MISSING`), matches registered `expected_output_keyword` (rejects `0 passed`, `no tests ran`, `collected 0 items`, `ran 0 tests`, `0 specs`, tracebacks, `errors: <n != 0>`, and line-anchored `TypeError:`/`SyntaxError:`/`panicked at`/`thread '...' panicked at`), returns `PARTIAL_PASSED` (`structuredContent.status = "partial"`) when checklist or follow-up items remain pending, fingerprints repeated/oscillating failures (`CIRCUIT_BREAKER_TRIPPED` at `repeat_count >= max_fix_attempts` [default `3`] or `total_failures >= max_distinct_failures` [default `5`]), resets fix attempt and failure counters on pass, and (when `auto_advance` is true, `plan_approved=true`, checklist + follow-ups are complete, and zero safety blockers remain) auto-advances to `Proposal` and releases session leases (`advance(Proposal)` remains idempotent). |
| `invalidate` | Write-through AST re-index for a specific `relative_path` after modification (rejecting `..` or NUL paths). (Alias: `sync_file`). |
| `rollback` | Restore pre-edit file snapshots from `.agent-context/snapshots/{session_id}/<rel_path>` (preserving relative directory structure, no `.snapshot` suffix), re-sync restored files into `code_graph.db`, release session leases, and reset `verification_passed`, `edit_authorized`, `fix_attempts`, failure counters, `authorized_files`, and `modified_files` (`fast_path_files` is cleared only outside Fast-Path to preserve the 1-code-file quota). |

#### Stage Lifecycle
$$\text{Context} \longrightarrow \text{Plan} \longrightarrow \text{Ask\_Revise} \longrightarrow \text{Build} \longrightarrow \text{Test\_Recheck} \longrightarrow \text{Fix} \longrightarrow \text{Proposal / Review}$$

* **Build Gate**: Transitioning to `Build` or editing files requires `plan_approved = true`.
* **Fix Circuit Breaker**: Repeating the same normalized failure signature (including `A -> B -> A` ping-pong loops) `max_fix_attempts` times (default `3`), or reaching `max_distinct_failures` distinct verification failures (default `5`, clamped `1..20`, synced across both `set_stage("Fix")` and `pass_verification`) trips `CIRCUIT_BREAKER_TRIPPED`, resets stage to `Ask_Revise`, clears `plan_approved = false`, releases file leases, and requires user intervention.
* **Reuse & Abstraction Reminder (`REUSE_ABSTRACTION_REMINDER` / opt-in `REUSE_ABSTRACTION_CHECK_REQUIRED`)**: Creating a new non-exempt, non-test source file that matches an existing base/abstract class (including `TraitSpec`-backed `is_abstract`), interface, trait, protocol, sibling class/struct/record (including Go structs), or shared module (`shared/`, `common/`, `utils/`, `helpers/`, `core/`) emits a non-blocking `REUSE_ABSTRACTION_REMINDER` by default and notes uninspected candidate paths. Generic role matches require domain token overlap or a shared directory to avoid cross-domain false positives. Opt into a strict read-before-create check with `[workflow] require_reuse_justification = true` in `.agent-guidance.toml`, which blocks until at least one candidate file has been inspected via `project_context` (`read`, `cluster_read`, `subgraph_bundle`, `symbols`) in the active session (no justification-string NLP). Exiting to `Proposal`/`Review` syncs dirty touched files first and emits non-blocking `Reuse & Duplicate Logic Advisory` notes (comment-stripped per-symbol checks) for concrete classes/structs/records missing sibling inheritance/references and >= 88% semantic clones.
* **Domain Cohesion Advisory (New Files)**: Emits non-blocking `DOMAIN_COHESION_ADVISORY` warnings when a new file uses plural container suffixes (`*utils`, `*helpers`, `*services`, etc.) or multi-component justifications to encourage grouping by domain/feature.
* **Project-Adaptive Soft Cohesion & Built-in AST Complexity Analyzer**: Auto-calibrates soft file/function thresholds from `code_graph.db` (P80/P85) with language cold-start fallbacks, file-role multipliers, and optional `.agent-guidance.toml` (`[quality]`, `[quality.roles.*]`, `[[quality.overrides]]`) overrides. Uses cohesion-first multi-signal checks (suppressing noisy LOC-only notices on cohesive files) and recommends split targets matching the repo's real sibling conventions. Exempts dedicated test paths, `#[cfg(test)]`/`#[test]`, docs, configs, data, assets, and `.mdc` rule files (`gate_exemptions.rs`).
* **Rule Precedence Hierarchy**: User's main rules (`AGENTS.md`, `RULES.md`, system prompt) strictly take precedence over injected tool micro-rules. Tool micro-rules appear as `[!NOTE]` advisories.
* **Critical Hub Guard**: Files with $> 8$ dependents require `justification` with $\ge 10$ characters.

**Examples:**
```python
workflow_gate(action="status", project_path="E:/Github/MyApp")
workflow_gate(action="approve_plan", project_path="E:/Github/MyApp", user_confirmed=True)
workflow_gate(action="authorize_edit", project_path="E:/Github/MyApp", relative_path="src/auth.rs", risk_level="LOW", justification="Add JWT token parser")
workflow_gate(action="set_stage", project_path="E:/Github/MyApp", target_stage="Test_Recheck")
workflow_gate(action="pass_verification", project_path="E:/Github/MyApp")
workflow_gate(action="rollback", project_path="E:/Github/MyApp")
```

---

### 6. `session_continuity` -- Session State & Memory

Save, restore, switch, and summarize cross-session agent context with zero-trust permission resets.

```python
session_continuity(
    operation: str,                    # required — save | load | switch | list | diff | learn | handoff | clear
    project_path: str,                 # required — absolute path of active repository workspace
    session_id: str | None = None,     # session ID to switch to (for switch)
    learning: str | None = None,       # knowledge, insight, or rule to memorize (for learn)
    category: str | None = None,       # category tag: "build_test" | "environment" | "architecture" | "domain_rule" | "general" (for learn)
    pinned: bool = False,              # pin learning item to protect from FIFO eviction (for learn)
    next_action: str | None = None,    # recommended next action for incoming agent (for handoff)
) -> str
```

#### Operations

| Operation | Description |
|---|---|
| `save` | Persist active conversation memory, current stage, modified files, and session metadata into `.agent-context/sessions/session_{pid}_{timestamp}.json`. |
| `load` | Load a specific session by `session_id`. Resets all authorization, verification, fast-path, and architecture flags to Zero-Trust state. |
| `switch` | Atomic handoff to an existing session (preserving active session if target is missing) with Zero-Trust permission, verification, and fast-path flag reset. |
| `list` | List all saved session checkpoints with timestamps, stage, notes, and pinned status (Alias: `sessions`). |
| `diff` | Generate unified change summary with accurate line deltas by comparing modified files against pre-edit snapshots in `.agent-context/snapshots/{session_id}/<rel_path>` (Alias: `changes`). |
| `learn` | Atomically record permanent cross-session project rule or architectural instinct into `.agent-context/learnings.md` with category and optional pinned status. |
| `handoff` | Atomically write structured session handoff document summarizing modified files, snapshot deltas, test status, and `next_action`. |
| `clear` | Remove active session checkpoint and rollback snapshots (releasing that session's leases); when `all=true`, clear all checkpoints/snapshots for the project and release all project-scoped edit leases (`release_project_leases`) without affecting other projects. |

**Examples:**
```python
session_continuity(operation="save", project_path="E:/Github/MyApp")
session_continuity(operation="learn", project_path="E:/Github/MyApp", learning="Dashboard components must remain strictly under 120 LOC", category="architecture", pinned=True)
session_continuity(operation="list", project_path="E:/Github/MyApp")
session_continuity(operation="diff", project_path="E:/Github/MyApp")
session_continuity(operation="handoff", project_path="E:/Github/MyApp", next_action="Auth completed. Next step: frontend login modal")
```

---

## Domain Error Codes

The MCP server returns standardized domain error codes in response text when execution is blocked by safety gates:

| Error Code | Source Tool | Cause | Resolution |
|---|---|---|---|
| `PRIORITY_REQUIRED` | All gated tools | Tool invoked before `task_pipeline` | Call `task_pipeline(task="...", project_path="...", phase="plan")` first. |
| `WORKFLOW_STAGE_BLOCKED` | `workflow_gate` | Attempted file edit or stage transition without meeting stage prerequisites | Check `workflow_gate(action="status")`, approve plan with `approve_plan`, and advance to `Build`. |
| `USER_APPROVAL_REQUIRED` | `workflow_gate` | `approve_plan` called without `user_confirmed=True` (including upgrading out of Fast-Path) | Obtain explicit user approval and invoke `workflow_gate(action="approve_plan", user_confirmed=True)`. |
| `USER_APPROVAL_NEGATED` | `workflow_gate(approve_plan)` | Explicit negation detected in `user_message` with `user_confirmed=true` or previously approved/Fast-Path plan | Stop and ask the user; revokes active approval/Fast-Path and checkpoints state. |
| `QUESTION_RESPONSE_NOT_PLAN_APPROVAL` | `workflow_gate(approve_plan)` | `user_message` is a Q&A/`ask_question` answer (e.g. `A1:` / `A:`) rather than plan approval | Present `implementation_plan.md` (`RequestFeedback: true`) in a standalone turn and wait for explicit approval. |
| `SKILL_PROPOSAL_PENDING` | `task_pipeline`, `workflow_gate` | Pending skill proposals remain unresolved while manual skill confirmation is active | Resolve matched skills via `select_skills` before approving or advancing. |
| `FAST_PATH_HIGH_RISK_BLOCKED` | `workflow_gate(authorize_edit)`, `task_pipeline` | Minor Task Fast-Path targeted a High-Risk hub file (`> 8` dependents) | Fast-Path is revoked and reset to `Plan`; write `implementation_plan.md` and obtain explicit approval. |
| `ARCHITECTURE_GATE_BLOCKED` | `workflow_gate(set_architecture\|approve_plan\|set_stage\|advance)` | Invalid or missing `architecture_pattern` declared on architecture/edit gate | Pass one of `Clean_Architecture`, `Layered_Architecture`, `Package_By_Feature`, `Orchestrator`, `CLI_Pipeline`, `Flat_Library`, or `Auto`. |
| `CROSS_WORKSPACE_WARNING` | `workflow_gate(validate_plan\|approve_plan\|set_stage\|advance\|authorize_edit)` | Project or target path falls outside active `workspace_roots` | Stay inside `workspace_roots`, or pass `allow_cross_workspace=true` explicitly when intentional. |
| `USER_CONFIRMATION_REQUIRED` | `select_skills` | Skill selection invoked while proposals were pending without confirmation | Pass `user_confirmed=True` after user confirms selection. |
| `RELATIVE_PATH_REQUIRED` | `workflow_gate` | `authorize_edit` called without file path | Pass exact relative file path in `relative_path`. |
| `PATH_TRAVERSAL_PROHIBITED` | `workflow_gate` | Path escapes workspace root via `..` or invalid symlink | Specify relative path inside project boundaries. |
| `HIGH_RISK_JUSTIFICATION_REQUIRED` | `workflow_gate` | Modifying a critical hub file (>8 dependents) with justification < 10 chars | Provide detailed rationale and test verification plan in `justification`. |
| `TEST_SAFETY_VIOLATION` | `guidance(verify)`, `workflow_gate(advance)` | Modified test has mock namespace/path mismatch (`TEST_MOCK_NAMESPACE_MISMATCH`) or `verification_command` targets prod/destructive state (`VERIFY_COMMAND_PROD_TARGET`) | Switch to `patch.object`/DI or exact imported module path, target temp/in-memory sandbox, or add exact `test-safety-allow: verify-command-prod-target` tag when explicitly verified. |
| `VERIFICATION_EXIT_CODE_MISSING` | `workflow_gate(pass_verification)` | `pass_verification` called without integer `exit_code` while `verification_command` is registered | Re-run command and pass explicit integer `exit_code` (e.g. `0`). |
| `TEST_INTEGRITY_VIOLATION` | `workflow_gate(pass_verification)` | Modified test file added skip/ignore directives (`#[ignore]`, `.skip(`, `xit(`, `@pytest.mark.skip`, `t.Skip`, etc.) vs pre-edit snapshot without `justification` | Remove skipped test directives or provide `justification` (>= 10 chars) explaining why the skip is intentional. |
| `CONCURRENT_EDIT_CONFLICT` | `workflow_gate(authorize_edit)` | Another active session holds a TTL edit lease on the requested file | Wait for lease expiration or coordinate with the other session; leases auto-release on `Plan`/`Context`/`Ask_Revise`/`Proposal`, `rollback`, session switch, and disconnect. |
| `PLAN_CRITIQUE_REQUIRED` | `workflow_gate(validate_plan\|approve_plan)` | Discovered `implementation_plan.md` lacks substantive critique/trade-off, cross-feature impact, or (when touching source code) edge-cases content | Add `## Critical Challenge & Trade-offs`, `## Cross-Feature Impact`, and `## Edge Cases & Failure Modes` (for code plans) with concrete content (or set `[workflow] require_plan_critique = false`). |
| `PLAN_CHECKLIST_REQUIRED` | `workflow_gate(validate_plan\|approve_plan)` | Plan artifact contains zero `- [ ]` checklist items while `[workflow] require_plan_completion` is enabled | Add at least one `- [ ]` checklist item so completion can be hash-locked (or set `[workflow] require_plan_completion = false`). |
| `PLAN_ARTIFACT_NOT_FOUND` | `workflow_gate(validate_plan\|approve_plan)` | `validate_plan` found no plan artifact, or an explicit `artifact_path` could not be found/read inside workspace or brain dir | Create `implementation_plan.md` or pass a valid `artifact_path` inside the workspace/brain directory. |
| `PLAN_INCOMPLETE` | `workflow_gate(set_stage\|advance)`, `task_pipeline` | Transitioning to `Proposal`/`Review` (or starting a Minor Task Fast-Path) while approved plan checklist or `## Discovered Follow-ups` items remain unchecked | Complete remaining items and mark `[x]` in `implementation_plan.md` (or pass `completed_items` when no disk plan is tracked), or set `[workflow] require_plan_completion = false`. |
| `PLAN_TAMPERED` | `workflow_gate(pass_verification\|set_stage\|advance)` | Approved checklist items or previously recorded append-only `## Discovered Follow-ups` items were deleted, reworded, reordered, or the plan file was removed from disk (SHA-256 lock mismatch; adding new follow-ups and prose outside checklists remain allowed) | Restore the approved checklist / follow-up items in `implementation_plan.md` or re-approve the updated plan with `workflow_gate(action="approve_plan", user_confirmed=true)`. |
| `CIRCUIT_BREAKER_TRIPPED` | `workflow_gate(pass_verification\|set_stage)` | Same normalized failure signature (line-number-immune test name / error code, including `A -> B -> A` ping-pong loops) repeated `max_fix_attempts` times (default `3`), or total distinct verification failures reached `max_distinct_failures` (default `5`) | Stage resets to `Ask_Revise`, `plan_approved=false`, and leases release. Inspect `session_continuity(operation="diff")`, revert via `workflow_gate(action="rollback")`, or ask the user before retrying. |
| `REUSE_ABSTRACTION_CHECK_REQUIRED` | `workflow_gate(authorize_edit\|approve_plan\|advance)` | Opt-in `[workflow] require_reuse_justification = true` is enabled and a new non-exempt, non-test source file overlaps existing OOP abstraction(s), sibling type(s), or shared module(s) with no candidate inspected in this session | Read at least one candidate file via `project_context`, then re-run `authorize_edit`, or leave `[workflow] require_reuse_justification = false` (default advisory mode). |

> **Non-Blocking Quality & Test-Safety Advisories (v2.0.2+)**: Replaced the former hard-block error codes (`300_LOC_CAP_EXCEEDED`, `COMPOUND_FILE_NAME_PROHIBITED`, `MULTI_COMPONENT_NEW_FILE_PROHIBITED`) with non-blocking `DOMAIN_COHESION_ADVISORY`, `Post-Edit Quality & Complexity Advisory (Soft Limit)`, and data-boundary advisories (`TEST_UNSANDBOXED_REAL_STATE`, `TEST_UNSANDBOXED_APP_INIT`, `TEST_UNVERIFIED_SIDE_EFFECT_MOCK`, `PERSISTENCE_OVERWRITE_SAFETY`) surfaced by `workflow_gate` and `guidance(operation="verify")`.

---

## Resources (5 Static + 1 Dynamic)

Resources provide direct read-only access to system status, embedded reference guides, and skill content:

1. `agent-guidance://system/edit-allowed` — Read-only JSON resource returning whether file editing is authorized (`matches!(stage, "Build" | "Fix") && plan_approved && edit_authorized`).
2. `standards://version` — JSON object containing server version and engine metadata.
3. `standards://manifest` — JSON index of embedded standards and skill catalog metadata.
4. `agent-guidance://system/priority` — Priority gate instructions returned when `PRIORITY_REQUIRED` occurs (also supports legacy alias `agent-guidance-mcp://system/priority`).
5. `agent-guidance://system/gate` — JSON status of the priority gate and sentinel file presence (also supports legacy alias `agent-guidance-mcp://system/gate`).
6. `standards://skill/{name}` (Dynamic) — Direct read access to full uncompressed markdown body of any embedded skill (e.g. `standards://skill/rust-patterns`; rejects embedded `/`).

---

## Prompts (8 Embedded Workflows)

Exposed via standard MCP `prompts/list` and `prompts/get` backed by cached embedded `commands/*.toml` templates (`build`, `code-simplify`, `planning`, `review`, `ship`, `spec`, `test`, `webperf`). Pass optional `arguments.task` to append target task context (non-object or unknown `arguments` keys return `-32602`).

---

## Structured Output & Protocol Support (v2.0.9 / v2.1.0)

- Negotiates MCP protocol revisions `2024-11-05`, `2025-03-26`, `2025-06-18`, and `2025-11-25`.
- Advertises `tools`, `resources`, and `prompts` (8 embedded `commands/*.toml` workflows).
- Tool call responses include `structuredContent` alongside compact markdown `content` (`tool`, `operation`, `status` = `"ok" | "partial" | "blocked"`, including on `can_call_tool` errors and blocked codes `SKILL_PROPOSAL_PENDING`, `ARCHITECTURE_GATE_BLOCKED`, `FAST_PATH_HIGH_RISK_BLOCKED`, `CONCURRENT_EDIT_CONFLICT`, `PATH_TRAVERSAL_PROHIBITED`, `HIGH_RISK_JUSTIFICATION_REQUIRED`, `REUSE_ABSTRACTION_CHECK_REQUIRED`, and composite batch blocks; workflow metadata fields `stage`, `plan_approved`, `edit_allowed`, `fix_attempts`, `verification_passed`, `pending_checklist_count` are included on `workflow_gate` and `task_pipeline`).
- Mid-request `notifications/cancelled` frames require a matching `params.requestId` (untargeted cancels are ignored). The daemon caps queued `pending_lines` at 64, returning `-32000` on overload.
- Multi-agent edit safety: in-process per-file TTL edit leases (`CONCURRENT_EDIT_CONFLICT`, Windows case-insensitive + `\\?\`-normalized keys) in `src/mcp/state/locks.rs`, automatically released on `Plan`/`Context`/`Ask_Revise`/`Proposal`, circuit-breaker reset, `rollback`, session switch, and client disconnect.
- Async usage telemetry: bounded non-blocking background writer thread (`ag-usage-logger`) with drop tracking and shutdown `flush_usage_logs()` drain on daemon shutdown and CLI exit for `usage.db`.
- Modular vector engine (`src/context/db/vectors/{mod,simd,cache,queries}.rs`) with runtime AVX2+FMA SIMD dot products (x86_64) and contiguous flat SQ8 shortlist quantization with exact `f32` rerank (non-finite coords filtered safely; `PRAGMA auto_vacuum = INCREMENTAL` on new DBs).
- Standalone CLIs: `agent-guidance --check [--strict]` (read-only unless DB already exists), `agent-guidance --benchmark` (p50/p95/p99 FTS5 latency + SQLite fragmentation), `agent-guidance --sync-rules [--check]` (atomic `AGENTS.md` → `GEMINI.md`/`CLAUDE.md` sync replacing the full header line), and `agent-guidance --delete-skill`. Strict flag parsing errors on missing values or adjacent flags.
- `.agent-guidance.toml` supports `[exclusions] ignore_dirs` (default: `["skills"]` for GraphRAG architecture noise filtering) and `[workflow]` (`max_fix_attempts = 3`, `max_distinct_failures = 5`, `require_plan_critique = true`, `require_plan_completion = true`, `require_reuse_justification = false`).
