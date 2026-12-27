# Project Context Tools

[Back to README](../README.md)

The `project_context` tool provides a token-budgeted, persistent, and intelligent code exploration engine. It replaces slow raw-disk traversals with a local **SQLite + Tree-sitter + BERT Vector Search** cascade (<100ms) isolated per-project at `<project_root>/.agent-context/code_graph.db`.

---

## 6-Phase Instant Search Cascade (<100ms)

When `operation="search"` is invoked, the engine processes queries through a 6-tier cascade:

```
Query: "xử lý timeout khi gọi API bên thứ 3"
  │
  ├── Phase 1: ALIAS CACHE (<1ms) ─────────── Direct lookup of learned natural language terms
  ├── Phase 2: SYMBOL FTS5 (<5ms) ─────────── Full-text match on function, class, struct names
  ├── Phase 3: SYMBOL VECTORS (<50ms) ─────── Multilingual-E5 semantic similarity on signatures
  ├── Phase 4: CONTENT FTS5 (<5ms) ────────── Full-text search across 50-line code chunks
  ├── Phase 5: RAG CONTENT VECTORS (<100ms) ─ Semantic similarity on actual chunk logic
  └── Phase 6: LINKED SIBLING PROJECTS ────── Cross-workspace sibling dependencies
```

### Adaptive Alias Learning & Decay
- Successful searches and manual `learn_alias` calls are automatically saved with an initial confidence of `0.80`.
- Repeated hits increase confidence up to `1.0`.
- **Decay Policy**: Inactive aliases have their confidence halved after 30 days and are automatically purged after 90 days.

---

## Operations Reference

### 1. `operation="search"`
Executes the 6-phase search cascade across aliases, symbols, code content, vectors, and linked sibling projects.
```json
{
  "operation": "search",
  "project_path": "/path/to/project",
  "query": "process_payment"
}
```

### 2. `operation="navigate"`
Comprehensive code graph traversal returning all matching layers simultaneously (aliases, symbols, content chunks, vectors, and DAG call/import edges).
```json
{
  "operation": "navigate",
  "project_path": "/path/to/project",
  "query": "PaymentService",
  "scope": "all"
}
```
*`scope` options*: `"all"`, `"symbols"`, `"content"`, `"edges"`.

### 3. `operation="learn_alias"`
Explicitly maps a natural language phrase or query to a file and symbol.
```json
{
  "operation": "learn_alias",
  "project_path": "/path/to/project",
  "alias_term": "tính năng thanh toán",
  "relative_path": "src/payment/service.rs",
  "resolved_symbol": "PaymentService",
  "resolved_line": 42
}
```

### 4. `operation="reindex"`
Forces a full re-scan and AST re-indexing of the project code graph, spawning background threads for BERT vector embedding.
```json
{
  "operation": "reindex",
  "project_path": "/path/to/project"
}
```

### 5. `operation="read"` / `operation="cluster_read"` / `operation="read_and_authorize"`
Reads bounded file ranges (function-aware read budget: default `400L` whole-file / up to `800L` per symbol; `16 KB` single-read byte cap and `12 KB` multi-item byte cap). Legacy aliases `operation="cluster_read"`, `operation="read_and_authorize"`, and `operation="read_auth"` remain supported, though the Rule 2 workflow prefers Native `read_file`/`rg` for known path/line reads and batch `workflow_gate(action="authorize_edit", relative_paths=[...])` for edit leases. Outputs lines with `L{line_no}: <content>` prefixes and preserves exact indentation.

#### Single File Read & Unified Authorization
```json
{
  "operation": "read_and_authorize",
  "project_path": "/path/to/project",
  "relative_path": "src/main.rs#main",
  "authorize": true,
  "justification": "Refactor main entrypoint for modularity"
}
```
*Parameters*:
- `relative_path` (required for single read): File path relative to project root. Supports inline spec syntax: `src/main.rs#run` or `src/main.rs:1-80`.
- `authorize` (optional bool): When `true` (or when using `operation="read_and_authorize"` / `operation="read_auth"`), evaluates authorization in the same turn:
  - In `Build` stage (plan approved): directly authorizes the file and generates a rollback snapshot (`## Direct Edit Authorization Report`).
  - In `Plan` stage: validates modularity and queues the file into `deferred_authorized_paths` for 1-turn activation upon plan approval.
- `start_line` (optional): 1-indexed starting line number.
- `end_line` (optional): 1-indexed ending line number (bounded by the configured function-aware read budget).
- `target_symbol` (optional): Precise symbol name to extract via Tree-sitter.
- `view_mode` (optional): `"auto"` (default), `"full"`, `"skeleton"`, `"zoom"`, or `"slice"` (folds sibling function bodies when a file exceeds the read budget).

#### Clustered Multi-File Read & Deferred Pre-Authorization
Reads up to 10 files in a single turn under a global 1,000-line budget, returning bounded slices with zero cross-file context truncation:
```json
{
  "operation": "read",
  "project_path": "/path/to/project",
  "relative_paths": [
    "src/service.rs#execute",
    "src/config.rs:1-30",
    "src/new_handler.rs"
  ],
  "authorize": true
}
```
*Capabilities*:
- **Universal Target Path Specs**: Parse URI fragments (`#symbol`) and line intervals (`:start-end`) directly within path strings, eliminating separate tool calls.
- **Pending New File Support**: Files yet to be created are safely tagged `[NEW FILE - Pending Creation]` and checked for soft domain cohesion advisories (`DOMAIN_COHESION_ADVISORY`) before creation.
- **Deferred Pre-Authorization Queue**: When called in `Plan` stage with `authorize: true`, valid files enter `deferred_authorized_paths` in `ServerState` and are automatically batch-authorized during plan approval (`workflow_gate(action="approve_plan", user_confirmed=true)`), cutting tool call overhead by 50%.
- **Context Budget Guard**: Caps the cluster at 1,000 lines total with graceful fallback and warnings to eliminate token blowup risks.

*Indentation & Formatting Integrity*:
- Outputs lines formatted as `L{line_no}: <line>`, preserving exact leading spaces and tabs.
- Includes automatic syntax notices on indentation-sensitive files (`.py`, `.yaml`, `.yml`, `Makefile`, `.nim`) to guarantee AI code generation correctness.

*Session-Bounded AST Response Cache*:
- Caches rendered bounded AST slices and zoom reads in `ServerState` across turns with a 30-second TTL.
- **Dual Invalidation Check**: Validates TTL expiration ($> 30\text{s}$) alongside disk filesystem `mtime` check (`fs::metadata(path).modified()`). If the file is modified on disk by any external process or IDE editor, the cache is instantly bypassed.
- **Event-Driven Invalidation**: Any file modification signal within the agent workflow (`state.record_modified_file()`, `state.drain_dirty_files()`) immediately evicts all cached slices for that file.
- **Transparent Telemetry**: Cache hits are transparently annotated with `[ag: AST Response Cache Hit (freshness: Xs/30s)]` while always executing fresh edit authorizations (`helpers_auth`) and updating rollback snapshots.

### 6. `operation="symbols"` / `operation="structure"`
Extracts top-level function, struct, enum, and class declarations from a specific file.
```json
{
  "operation": "symbols",
  "project_path": "/path/to/project",
  "relative_path": "src/main.rs"
}
```

### 7. `operation="references"`
Finds usages of a target symbol across the repository. Defaults to `limit=20` (clamped `1..=200`) with a 1-line unique-file and top-5 directory overflow summary when more matches exist, and enforces the `12 KB` multi-item byte cap.
```json
{
  "operation": "references",
  "project_path": "/path/to/project",
  "query": "PaymentService",
  "limit": 20
}
```

### 8. `operation="tree"`
Returns a top-level directory and file overview. Supports `max_depth` (default: 3, range: 1..=5).
```json
{
  "operation": "tree",
  "project_path": "/path/to/project",
  "max_depth": 3
}
```

### 9. `operation="graph_rag"`
Executes Hierarchical Leiden GraphRAG across multi-level community hierarchies and DAG call/import relationships.
```json
{
  "operation": "graph_rag",
  "project_path": "/path/to/project",
  "query": "authentication flow",
  "mode": "drift"
}
```
*`mode` options*:
- `"global"`: Holistic reasoning leveraging Level 0 (Macro Subsystems) & Level 1 (Feature Modules) Community Summaries.
- `"local"`: Targeted entity search fanning out across 1-hop and 2-hop DAG call/import edges.
- `"drift"`: Dual-route search combining Top-down Community Context with Bottom-up factual AST traversal.
- `"basic"`: Standard top-$k$ fallback vector/FTS search.

### 10. `operation="subgraph_bundle"` / `operation="bundle"`
Packs a target symbol definition together with its 1-hop inbound callers and 1-hop outbound callees into a single token-bounded bundle (default `loc_budget=250`, clamped `50..=500`). Supports `path#symbol` syntax and optional `authorize` / `authorize_all`.
```json
{
  "operation": "subgraph_bundle",
  "project_path": "/path/to/project",
  "target_symbol": "src/payment/service.rs#process_payment",
  "loc_budget": 250,
  "authorize": true
}
```

### 11. `operation="data_flow"`
Runs bidirectional intra-procedural taint flow and dynamic dispatch tracing backed by read-only SQLite queries against `code_graph.db` (aliases: `dataflow`, `taint`, `flow`).
```json
{
  "operation": "data_flow",
  "project_path": "/path/to/project",
  "query": "process_payment"
}
```

---

## Proactive Background File Watcher

The engine automatically runs a cross-platform OS-native recursive file watcher (`notify`) in the background (falling back to 60s polling only if OS watch handles cannot be initialized):
- **500ms Debounce & Targeted Sync**: Quiet bursts of `<= 25` dirty files flush through `sync_dirty_files` (updating SQLite and pooled LSP `didChange`/`didClose` state with sub-second latency), while `> 25` file bursts or directory changes trigger full `incremental_index()` and GraphRAG community refreshes.
- **Incremental Indexing**: Uses content hashes inside RAII-guarded SQLite transactions to re-parse only modified files, refreshes metadata when mtime/size changes without content changes, and prunes deleted files or deleted directory prefixes (`delete_file_or_dir_prefix`) safely.
- **Unified Exclusion Engine**: Powered by `src/context/exclusion.rs` to prune temporary directories, build caches, bytecodes, virtual environments, and media files across scanning, indexing, watching, and invalidation.

---

## Unified Cache, Temp & Binary Artifact Exclusion

To prevent GraphRAG and SQLite bloat, `src/context/exclusion.rs` enforces centralized O(1)/slice exclusions across the entire context pipeline:

| Category | Excluded Patterns |
| :--- | :--- |
| **Python** | `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.tox`, `.nox`, `.hypothesis`, `.venv`, `venv`, `env` |
| **Node / Web** | `node_modules`, `.next`, `.nuxt`, `.turbo`, `.svelte-kit`, `.parcel-cache`, `.docusaurus`, `.vuepress`, `.output`, `dist`, `build`, `out`, `coverage`, `.nyc_output`, `.yarn` |
| **Native & IDE** | `target`, `.gradle`, `.dart_tool`, `cmake-build-debug`, `cmake-build-release`, `CMakeFiles`, `.idea`, `.vscode`, `.vs` |
| **Generic Temp** | `tmp`, `temp`, `.temp`, `.cache`, `cache`, `.agent-context`, `.git`, `.svn`, `.hg` |
| **Documentation & Docs** | `.md`, `.markdown`, `.mdown`, `.mkdn`, `.txt`, `.text`, `.rst`, `.adoc`, `.asciidoc`, `.pdf`, `.rtf`, `LICENSE`, `COPYING`, `AUTHORS` (no code functions/exports; read directly via tool instead of polluting graph) |
| **Data Dumps & Tables** | `.csv`, `.tsv`, `.jsonl`, `.ndjson`, `.parquet`, `.ipynb`, `.drawio`, `.excalidraw` |
| **Bytecode / Bin** | `.pyc`, `.pyo`, `.pyd`, `.class`, `.so`, `.dll`, `.dylib`, `.exe`, `.bin`, `.obj`, `.o`, `.a`, `.lib`, `.wasm` |
| **Lockfiles & Maps** | `.lock`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `bun.lockb`, `Cargo.lock`, `.min.js`, `.min.css`, `.map` |
| **Media & Logs** | `.png`, `.jpg`, `.jpeg`, `.gif`, `.ico`, `.webp`, `.svg`, `.mp3`, `.mp4`, `.woff`, `.woff2`, `.ttf`, `.db`, `.sqlite*`, `.log` |
| **Retained Structured Config** | `.json`, `.toml`, `.yaml`, `.yml`, `.xml`, `.ini`, `.env`, `.properties`, `.conf` (*kept indexed for project detection and monorepo workspace federation*) |

- **Subtree Pruning**: During scanning, the walker prunes entire directories at the parent level without reading child entries.
- **Housekeeping**: `prune_orphaned_files` actively purges deleted or excluded database entries on full and incremental indexing (guarded against empty directory scans).

---

## Per-Project Storage Isolation

All code graph databases, FTS5 virtual tables, and vector embeddings are stored locally within the project directory:
```
<project_root>/
└── .agent-context/
    ├── architecture.json      # Inferred architectural topology (atomic write)
    ├── communities.json       # GraphRAG Leiden Community Hierarchy & Summaries (atomic write)
    ├── code_graph.db          # SQLite DB (symbols, edges, vectors, chunks, aliases)
    ├── learnings.md           # Project-specific memorized learnings (atomic write)
    ├── snapshots/             # Session pre-edit snapshots ({session_id}/<rel_path>)
    └── sessions/              # Multi-session continuity state
```
No data is shared between different repositories.

---

## Related Docs

- [Usage Guide](../usage.md)
- [MCP Surface](mcp-surface.md)
- [Architecture Overview](../ARCHITECTURE.md)

