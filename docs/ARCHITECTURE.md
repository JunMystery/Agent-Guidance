# Architecture

[Back to README](../README.md)

## Overview

Agent Guidance MCP is a **100% Native Rust 2024 Edition** MCP server that gives AI coding agents standards guidance, skill references, workflow prompts, and bounded project code context. It runs as a **ref-counted singleton daemon** with a 60s idle cooldown timer. To prevent dropping models prematurely, an **IDE Process Detector** continuously monitors the OS process table for 26 IDE binaries (VS Code, Cursor, Antigravity, Windsurf, Claude, etc.) — keeping models warm in memory as long as any developer IDE remains open.

---

## Rust Module Map

The codebase follows domain/feature cohesion, focused functions (`<= 52 LOC` calibrated baseline), and **project-adaptive soft cohesion limits** calibrated from `.agent-context/code_graph.db` (`src/context/quality/`):

```
src/
├── main.rs            # Binary entrypoint — CLI flags, auto-detects daemon/proxy mode
├── cli/               # CLI Command Handlers & Interactive Wizards
│   ├── cleanup.rs     # Prune dead projects, vacuum usage.db, rotate old logs
│   ├── setup_runtime.rs# SHA-256 verified ONNX Runtime installer & C API probe (--setup-runtime)
│   ├── setup_server.rs# Interactive CLI wizard for remote ML worker setup
│   └── mod.rs
├── client/            # Remote ML Worker Client
│   ├── http.rs        # HTTP agent for remote embeddings & cross-encoder reranking
│   ├── types.rs       # Remote API request & response models
│   └── mod.rs
├── config/            # Centralized Configuration Subsystem
│   ├── store.rs       # TOML configuration loading and persistence (~/.agent-guidance/config.toml)
│   ├── watcher.rs     # Threaded watcher for real-time config updates
│   └── mod.rs
├── daemon/            # Singleton Daemon & IPC Subsystem
│   ├── lifecycle.rs   # Ref-counted client connection tracking, 60s cooldown timer
│   ├── ide_detector.rs# Process scanner for 26 IDEs (prevents premature teardown)
│   ├── server.rs      # Named pipe (Windows) / Unix socket server dispatch
│   ├── handler.rs     # Worker thread pool (32 concurrent permits, zero-alloc bypass)
│   ├── spawn.rs       # Detached spawn (Windows WMI breakaway + Unix nohup)
│   ├── tray.rs        # Cross-platform system tray dispatcher & headless detection
│   ├── tray_windows.rs# Windows Win32 Shell_NotifyIcon taskbar tray
│   ├── tray_linux.rs  # Linux D-Bus StatusNotifierItem (ksni) zero-C-dependency tray
│   ├── tray_macos.rs  # macOS Cocoa NSStatusItem (tray-item) background tray
│   ├── tray_platform.rs# Cross-platform browser & directory opener helpers
│   └── lock.rs        # File-lock singleton mutex guard
├── catalog/           # Skills Catalog & Architecture Blueprints
│   ├── store.rs       # 623 embedded skills (rust_embed) + workspace .agents/skills scanning
│   ├── blueprint.rs   # Upfront dynamic decomposition blueprints for 6 architecture patterns
│   ├── rules.rs       # Tech stack & language-specific micro-rulesets
│   └── mod.rs
├── context/           # Project Context, AST Analysis & GraphRAG Engine
│   ├── ast/           # 10 Tier-1 Tree-Sitter grammars (Rust, TS/TSX/JS, Python, Go, Java, C, C++, C#; walker_clike.rs) + Tier-2 Kotlin/polyglot, frontend/DB parsers, complexity & test-safety analyzers
│   ├── indexer/       # Symbol indexing, doc data extraction, write-through AST invalidation (< 10ms)
│   ├── lsp/           # Persistent per-project LSP client pool (pool.rs: LRU 4 servers, 300s TTL, didOpen/didChange/didClose)
│   ├── scanner.rs     # Bounded workspace scanner (max_depth=3 default, .gitignore & exclusion filters)
│   ├── exclusion.rs   # Centralized O(1) exclusion & filtering engine for cache, temp & build artifacts
│   ├── watcher.rs     # OS-native recursive file watcher (notify, 500ms debounce, targeted sync + 60s polling fallback)
│   ├── db/            # SQLite code_graph.db (FTS5, call edges, Rayon parallel flat-table vector scan & 2-phase min-heap)
│   ├── graph_rag/     # Hierarchical Leiden community clustering, RAG summarization & subgraph bundling
│   ├── co_change/     # Evolutionary coupling graph, pairwise tracking & predictive forgotten file alerts
│   ├── federation/    # Monorepo workspace auto-discovery (Cargo, npm/pnpm, Go) & cross-repo graph traversal
│   ├── healing/       # Architecture Healing Sentinel (circular dependency DFS & dead/orphan symbol scanner)
│   ├── distributed/   # Verified GraphRAG snapshot packaging (.agpack with SHA256 & quick_check)
│   ├── quality/       # Empirical quality calibration (P80/P85), .agent-guidance.toml parser & repo topology hints
│   ├── search/        # Search precision engine (RRF hybrid FTS5/Vector fusion, Dynamic IDF & Intent Gating)
│   └── multi_project.rs# Multi-project cross-referencing and read-only secondary db inspection
├── dashboard/         # Embedded Web Dashboard Server & REST API
│   ├── stats.rs       # GET /api/stats with 2s TTL in-memory cache
│   ├── stats_query.rs # Read-only SQLite queries (after one-time schema init, 5s busy_timeout) for 24h/7d/30d/all metrics
│   ├── graph.rs       # GET /api/graph code graph serializer & Mermaid DAG exporter
│   ├── graph_query.rs # Graph query builder and caller/callee edge extraction
│   ├── projects.rs    # GET /api/projects multi-repository registry with active/missing disk checks & root resolution
│   ├── projects_container.rs # Generic repository container boundary detection
│   ├── projects_path.rs # Project root resolution (.agent-context & .git anchor detection)
│   ├── projects_prune.rs# Safe auto-prune and stale project cleaner (exact OS temp / test prefix checks)
│   ├── rules_api.rs   # Micro-rules REST API with legacy default auto-migration
│   ├── logs_api.rs    # GET /api/logs paginated diagnostic log query & clear endpoint
│   └── mod.rs         # tiny_http worker pool, Origin/Bearer auth, 1 MB body cap, port allocator (11997)
├── dashboard_src/     # Dashboard Frontend SPA (HTML5, Vanilla ES Modules, CSS, SVG)
├── mcp/               # Model Context Protocol Engine
│   ├── router/        # MCP JSON-RPC protocol router & tool schema definitions
│   ├── state/         # ServerState, stage state machine, 31-keyword multi-lingual approval
│   ├── tools/         # 6 core tool dispatchers (pipeline, skills, guidance, context, gate, continuity)
│   ├── snapshots.rs   # Session pre-edit snapshots (.agent-context/snapshots/{session_id}/<rel_path>) used by rollback, diff, handoff
│   ├── fingerprint.rs # Security provenance, pure-Rust SHA-256 digest, platform digital signature detection
│   ├── db/            # SQLite usage.db telemetry logging & daily aggregations
│   └── mod.rs
├── ml/                # Machine Learning & Vector Search Engine
│   ├── presets.rs     # Verified embedding/reranker preset catalog (22 MB Int8 to 2.14 GB FP32) & HF repo/path validation
│   ├── embeddings/    # ONNX Int8/FP16/FP32 (jina-embeddings-v2-base-code 768-dim default), optional code_model.rs & legacy Arctic fallback
│   ├── worker/        # Remote ML worker HTTP daemon (vectors.bin, AGENT_GUIDANCE_API_KEY, non-loopback key enforcement, 1 MB body cap)
│   ├── cross_encoder/ # BGE reranker base default (Int8/FP16/FP32 ONNX + legacy MiniLM Candle BERT fallback, non-ASCII safety guard)
│   └── mod.rs
└── optimizer/         # Token Optimization Engine
    ├── compressor.rs  # Language-aware token compressor & whitespace stripper
    ├── skeleton.rs    # AST code skeletonizer (folds function bodies to line ranges)
    ├── skeleton_slice.rs# Unified semantic zoom slicing and AST pruning
    └── mod.rs
```

---

## Transport Architecture

### Cross-Platform Detached Singleton Daemon & Thin Proxy


On launch from any IDE/CLI (VS Code, Cursor, Claude Code, Codex, Antigravity), `agent-guidance` auto-negotiates its runtime role:

```
agent-guidance (start)
  ├─ IPC channel active?
  │   ├─ Windows: Named Pipe `\\.\pipe\agent-guidance-mcp`
  │   └─ Unix: Domain Socket `~/.cache/agent-guidance/mcp.sock`
  │   │
  │   └─ YES → PROXY mode (< 5MB RAM):
  │            Connect IPC channel, forward stdin↔IPC↔stdout via tokio::select!, exit on EOF
  │
  └─ NO → Spawn DETACHED Daemon & Connect as PROXY:
           Spawn detached background daemon process (`DETACHED_PROCESS` on Windows, nohup on Unix),
           wait up to 3s for IPC channel to become ready, connect as Thin Proxy
```

### Shared Singleton Topology

```
IDE 1 (Proxy) ──► Named Pipe / Unix Socket ──┐
                                             ▼
IDE 2 (Proxy) ──► Named Pipe / Unix Socket ──► agent-guidance (DETACHED BACKGROUND DAEMON)
                                             ├─ IPC Server Listener (Named Pipe / Unix Socket)
IDE 3 (Proxy) ──► Named Pipe / Unix Socket ──┤─ Embedded Web Dashboard (http://127.0.0.1:11997)
                                             ├─ Global Tool Worker Pool (32 workers)
                                             ├─ SyncMlQueue Concurrency Limiter (2 permits)
                                             └─ Per-Project Isolated GraphRAG Sync
```

- **Detached Background Daemon**: Runs completely decoupled from IDE parent process trees (`DETACHED_PROCESS` / `CREATE_NO_WINDOW` on Windows). Closing or reloading any IDE never kills the daemon, preventing fate-sharing crashes (`0xc0000409`).
- **Embedded Web Dashboard**: Automatically spawned in the background on port `11997` (customizable via `--port`, `--dashboard-port`, or `AGENT_GUIDANCE_DASHBOARD_PORT`), always reachable whenever any agent session is active.
- **Thin Proxy**: Every IDE session acts as a lightweight stdio-to-IPC bridge (< 5MB RAM, ~0.1ms connect time), exiting cleanly via `tokio::select!` without leaving zombie processes.
- **Fail-Safe Fallback**: If IPC spawning fails, processes automatically fall back to direct stdio handling.

### Global Concurrency, ML Queue & Per-Project GraphRAG

To prevent CPU/GPU starvation and thread thrashing across multiple connected IDEs:

```
                     Incoming Tool / ML Requests
                                │
        ┌───────────────────────┴───────────────────────┐
        ▼                                               ▼
Global Worker Pool (32 workers)                SyncMlQueue (RAII SyncMlPermit)
  - 32 concurrent execution permits              - Max 2 concurrent heavy ML inferences
  - Throttles file reading & AST scans           - FIFO admission for Candle BERT embeddings
  - Prevents SQLite lock contention              - Prevents VRAM/RAM exhaustion across IDEs
```

- **Per-Project GraphRAG JIT Sync**: `PROJECT_LAST_SYNC: RwLock<HashMap<PathBuf, u64>>` tracks debounce intervals per canonical project path. Inspecting code in Repo A never delays or blocks GraphRAG updates for Repo B.

### Connection Tracking & 60s Idle Cooldown

```
                    ACTIVE_CLIENTS (AtomicUsize)
                    ┌──────────────────────────┐
                    │     active_clients = N   │
                    └──────────────────────────┘
                                 │
                    ┌────────────┴────────────┐
                    │  60s cooldown timer     │
                    │  (triggered when N == 0)│
                    └────────────┬────────────┘
                                 │
              ╔══════════════════╧══════════════════╗
              ║ All IDE connections closed (N = 0)  ║
              ║ → start 60s cooldown timer         ║
              ║ → IDE reconnects? → cancel cooldown║
              ║ → still 0 after 60s? → clean exit   ║
              ╚═════════════════════════════════════╝
```

| Event | `active_clients` | Action |
|---|---|---|
| New connection accepted | `+= 1` | Spawn `handle_mcp_lines` task |
| Connection closed | `-= 1` | Check if 0 |
| active_clients reaches 0 | — | Start 60s countdown (checks every 1s) |
| New connection during countdown | `+= 1` | Cancel countdown |
| 60s elapsed, still 0 | — | Delete socket / close pipe, exit process |

---

## Model Architecture

### Zero-Friction Background Auto-Warmup

The daemon accepts connections immediately without blocking handshake (< 2ms response time via Fast-Path):

```
daemon start / connection opened
  └─ spawn_background_auto_warmup() (detached thread)
      ├─ load_precomputed_cache_for_model() → instant 623-vector load (0.1ms for default 768-dim Jina)
      ├─ cached_model() → hot-swappable RwLock<ModelSlot<Arc<EmbeddingModel>>> init
      └─ cached_cross_encoder() → hot-swappable RwLock<ModelSlot<Arc<CrossEncoder>>> init
```

- **Non-blocking Handshake**: Immediate tool availability; requests initially use fast heuristic paths.
- **Seamless Upgrade & Live Hot-Swap**: As soon as background initialization completes, queries automatically use neural vector similarity and Cross-Encoder reranking. Changing presets or custom models in Dashboard `#settings` (`src/dashboard/ml_api.rs`) downloads, smoke-tests, persists `~/.agent-guidance/config.toml` `[ml]`, and atomically swaps `Arc` handles without restarting the daemon.
- **Turn-1 GraphRAG Indexing**: `task_pipeline` automatically invokes `ensure_indexed()` on Turn 1 to sync workspace AST symbols and code chunks into SQLite without manual intervention.

| Component | Default Model (`v2.2.0`) | Size | Init / Notes |
|---|---|---|---|
| Embedding (Skills + Default Code) | `jinaai/jina-embeddings-v2-base-code` (768-dim, Mean pooling) | 154 MB (Int8 ONNX) | Configurable from 22 MB MiniLM to 612 MB FP32 in `#settings` |
| Cross-encoder Reranker | `Xenova/bge-reranker-base` (Int8 ONNX) | 266 MB (Int8 ONNX) | Configurable from 22 MB MiniLM to 2.14 GB `bge-large` FP32 (`*.onnx_data`) |
| Legacy Offline Fallback | `Snowflake/snowflake-arctic-embed-s` / `cross-encoder/ms-marco-MiniLM-L-6-v2` | 32 MB / 22 MB | Used only if cached and default models are absent; skips 768-dim cache |
| Code Embedding *(Optional `[ml]`)* | Configurable per-project ONNX model | Varies | Lazy per-project cache (`.agent-guidance.toml`) |
| Precomputed Cache | 623 skill passage vectors (768-dim) | 1.91 MB (embedded) | ~0.1ms instant load for `jina-embeddings-v2-base-code` |

### Cached Passage Embeddings (`PASSAGE_CACHE` & `GPU_SKILL_MATRIX`)

```rust
pub static PASSAGE_CACHE: OnceLock<RwLock<Vec<PassageCache>>> = OnceLock::new();
```

- Embedded and workspace-local skill passage vectors are cached up to `MAX_PASSAGE_CACHE_ENTRIES = 4` (retaining full catalogs `>= 128` skills), protecting `GPU_SKILL_MATRIX` from small candidate-slice overwrites, validated by `model_id` (so legacy 384-dim fallbacks never load 768-dim Jina vectors), and persisted locally at `~/.agent-guidance/passage_vectors.bin`.
- Main AI Agents pass `task` and `query` parameters in concise English (instructed via MCP schemas and `AGENTS.md`/`GEMINI.md`/`task_pipeline` rules) while keeping user replies and `ask_question` labels in the user's language, maximizing English model precision without blocking non-English workflows.
- Stage 1 (`hybrid_vector_search_with_context`) passes its computed `query_vec` and candidate vectors directly into Stage 1.5 GraphRAG gating with zero duplicate embedding.

### Hybrid Vector Search & ONNX Cross-Encoder

```
task_pipeline(task_en)
  ├─ embed query once (Mean pooling, 768-dim default Jina Code) → q_vec
  ├─ score against GPU_SKILL_MATRIX / cached_passage[i] + lexical boosts
  ├─ Stage 1.5 GraphRAG gate (reuses Stage 1 q_vec + candidate vectors)
  └─ Stage 2 CrossEncoder::score_batch() [ONNX Int8/FP16/FP32 primary → legacy Candle BERT fallback; bypassed if English-only + non-ASCII] → LLMSelector::rerank()
```

### Cross-Encoder Reranker (`src/ml/cross_encoder/`)

Second-stage re-ranking using `Xenova/bge-reranker-base` (266 MB Int8 ONNX default, dynamic `token_type_ids` detection, configurable presets up to `Xenova/bge-reranker-large` FP32 with external `onnx/model.onnx_data`, or custom local/HF models via Dashboard `#settings` / `AGENT_GUIDANCE_RERANKER_ONNX_PATH`):

- Input encoding: native tokenizer batched sentence-pair encoding (`score_batch`) with padding (`pad_token_id` detected from tokenizer) and configurable truncation (default `256`, clamped `32..=512` via `AGENT_GUIDANCE_RERANKER_MAX_LEN` or `config.toml` `[ml]`)
- Scores: supports `[B, 1]`, `[B]`, and `[B, 2]` logit outputs normalized via sigmoid alongside `SkillItem::to_search_passage()`
- Safety & Fallback: skips English-only cross-encoders cleanly on non-ASCII queries; falls back to keyword-frequency ranking if unavailable

### `--setup` & `--download-models` Pre-download

```bash
agent-guidance --setup   # or --download-models (skips IDE config edits)
  ├─ Configure MCP clients in IDE configs
  └─ download_models()  # reuses shared download_hf_model_artifacts()
      ├─ hf_hub: resolved embedding model (default: jinaai/jina-embeddings-v2-base-code onnx/model_quantized.onnx ~154 MB)
      ├─ hf_hub: resolved reranker model (default: Xenova/bge-reranker-base onnx/model_int8.onnx ~266 MB; fetches *.onnx_data sidecars when present)
      ├─ [only for legacy BERT repos when ORT absent or `AGENT_GUIDANCE_DOWNLOAD_FP32=1`] → FP32 model.safetensors
      └─ [optional AGENT_GUIDANCE_CODE_EMBEDDING_REPO] → quantized code ONNX weights
```

Run `agent-guidance --setup-runtime` to install a pinned, SHA-256 verified ONNX Runtime shared library into `~/.agent-guidance/lib/` with `ort::init_from` API probing; intra-op threading defaults to `(logical_cores / 2).clamp(2, 8)` (`AGENT_GUIDANCE_ONNX_THREADS` overrides, clamped `1..=32`).

Both models are cached on disk by `hf-hub`. The `--setup` flag pre-downloads them so the first MCP session doesn't wait for network.

---

## Priority Gate (2 layers)

```
Tool call
  └─ can_call_tool(name, state)
      ├─ priority_gate_passed? → pass
      └─ blocked → return WORKFLOW_STAGE_BLOCKED

task_pipeline call
  └─ priority_gate_pass()
      └─ Unlocks gate for subsequent calls
```

### Tool Gate Status

| Tool | Gate | Notes |
|---|---|---|
| `task_pipeline` | Unlocks | Unlocks priority gate and transitions stage Context → Plan |
| `select_skills` | Ungated | Whitelisted; confirm and inject skills into context |
| `workflow_gate` | Ungated | Whitelisted governance & state machine tool |
| `session_continuity` | Ungated | Whitelisted session persistence & learnings |
| `guidance` | Gated | Blocked before `task_pipeline` (`PRIORITY_REQUIRED`); includes `ui_ux`, `docs`, `precode`, `verify`, `reindex` operations |
| `project_context` | Gated | Blocked before `task_pipeline` (`PRIORITY_REQUIRED`) |

---

## Key Flows

### Tool Call Flow

```
AI calls tool
  ├─ can_call_tool(name, arguments)
  │   ├─ priority_gate_passed? → pass
  │   └─ blocked → WORKFLOW_STAGE_BLOCKED
  ├─ handle_request(method, params, &mut state)
  │   └─ match method
  │       ├─ "initialize" → load models, warm up, return capabilities
  │       ├─ "tools/list"  → return tool list
  │       ├─ "tools/call"  → handle_tool_call(name, arguments, state)
  │       └─ "resources/*" → serve resources
  └─ write JSON-RPC response
```

### Task Pipeline

```
task_pipeline(task, project_path, phase)
  ├─ detect_project_path() → resolve workspace root
  ├─ detect_project_architecture() → Clean_Architecture / Layered_Architecture / Package_By_Feature / Orchestrator / CLI_Pipeline / Flat_Library
  ├─ query SQLite code_graph.db → fast-path file count (<1ms)
  ├─ generate_dynamic_blueprint() → domain/feature blueprint & adaptive cohesion review candidates
  ├─ get_semantic_relevant_learnings() → inject past session learnings
  ├─ get_phase_rules() → phase-targeted execution mandates
  ├─ evaluate approval keywords → auto-transition Plan -> Build if approved
  └─ unlock priority gate (PASSED)
```

### 6-Phase Instant Cascade Search (< 100ms)

```
project_context(search, query)
  ├─ Phase 1: Alias Cache (<1ms, instant symbol/path hit)
  ├─ Phase 2: Symbol FTS5 (<5ms, SQLite trigram & exact symbol index)
  ├─ Phase 3: Symbol Vector Search (<10ms, 2-phase bounded min-heap + flat f32 cache, RRF-fused with FTS5 for natural-language queries)
  ├─ Phase 4: Content Chunk FTS5 (<5ms, full-text snippet matches)
  ├─ Phase 5: RAG Content Vectors (2-phase bounded min-heap over 1500-char chunks, model_version-isolated cache)
  └─ Phase 6: Linked Sibling Projects (cross-workspace dependencies)
```

---

## Database & Metrics Subsystem (`usage.db`)

Every MCP tool invocation, skill activation, and ML vector search is logged to `~/.agent-guidance/usage.db` via `src/mcp/db/` using a process & thread mutex guard (`DB_MUTEX`).

### Database Schema

| Table | Purpose | Retention |
|---|---|---|
| `tool_calls` | Logs individual tool invocations (`tool_name`, `operation`, `started_at`, `duration_ms`, `tokens_original`, `tokens_optimized`, `error_message`) | Pruned after 24h |
| `skill_loads` | Logs skill views/reads (`skill_id`, `loaded_at`) | Pruned after 24h |
| `embed_queries` | Logs text vector embeddings (`query`, `created_at`) | Pruned after 24h |
| `llm_queries` | Logs LLM cross-encoder rerank queries | Pruned after 24h |
| `daily_summaries` | Permanent ISO date (`YYYY-MM-DD`) aggregate totals (`tool_calls`, `skills_loaded`, `embed_queries`, `tokens_original`, `tokens_optimized`) | Permanent (Lifetime) |

### 24-Hour Raw Log Auto-Pruning & 50-Item Capping
- **Auto-Pruning**: On every database write cycle (`log_tool_call`, `log_skill_load`, `log_embed_query`), raw records older than **24 hours** (`started_at < now - 86400`) are automatically deleted.
- **50-Item View Capping**: All list queries (`recent_actions`, `tool_breakdown`, `top_skills`, `embed_recent`) are hard-capped to `LIMIT 50`.

### Multi-Timeframe Dashboard Aggregations
The dashboard server (`src/dashboard/`) aggregates metrics dynamically across 4 standard timeframes:
- **`past_24h`**: Sum of active 24-hour raw event logs (`WHERE started_at >= cutoff_24h`).
- **`last_7d`**: Aggregated sum from `daily_summaries` (`WHERE day >= cutoff_7d`).
- **`last_30d`**: Aggregated sum from `daily_summaries` (`WHERE day >= cutoff_30d`).
- **`lifetime`**: Permanent sum of all records in `daily_summaries`.

### MCP Crash & Diagnostic Logging Subsystem (`mcp_logger.rs`)
To ensure total runtime observability and instant root-cause identification:
- **Panic Hook Interception**: Global `std::panic::set_hook` intercepts panics, capturing exact source locations `[file:line:column]`, payload strings, and complete unmasked backtraces via `std::backtrace::Backtrace::force_capture()`.
- **Double-Write Resilience**:
  1. High-speed indexed persistence in the `mcp_logs` SQLite table.
  2. Unbuffered hardware sync (`sync_all()`) to emergency fallback file `~/.agent-guidance/logs/crash.log` (rotating cap: 5 files x 2 MB).
- **Multi-Tier Retention Policy**:
  - `CRASH`: **30 days** retention (critical post-mortem).
  - `ERROR`: **14 days** retention (tool timeouts, IO failures).
  - `WARN`: **7 days** retention (token/file boundaries, STDIO disconnects).
  - `INFO`: **3 days** retention (debug diagnostics).
  - Hard rolling quota of **10,000 entries** managed via FIFO cleanup.
- **Web Dashboard Diagnostics View (`#logs`)**:
  - Dedicated `Diagnostics` view exposing live KPI status cards, level filters, real-time message/stacktrace search, and an expandable drawer to inspect complete runtime stack traces.

---

## MCP Daemon & Cross-Platform System Tray Architecture

### Multi-IDE Lifecycle & Decoupled Process
The MCP daemon is fully decoupled from the launching IDE process to ensure zero interruption across multi-IDE workflows:
- **Windows Job Object Breakaway**: Spawned with `CREATE_BREAKAWAY_FROM_JOB | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW`. Fallback to WMI `Win32_Process::Create` ensures the daemon is parented directly under the Windows OS WMI service (`WmiPrvSE.exe`), immune to IDE parent tree teardown.
- **Unix Process Group Detachment**: Configured with `process_group(0)` to prevent `SIGHUP` cascade when the launching IDE closes.
- **Active IDE Detection Engine (`ide_detector.rs`)**: Scans OS process table via `sysinfo` for all major IDE binaries (VS Code, Cursor, Antigravity, Windsurf, Claude Desktop, Trae, Zed, JetBrains suite, Visual Studio).
- **Graceful Multi-Client Lifecycle (`lifecycle.rs`)**: If `ACTIVE_CLIENTS` drops to 0, the daemon queries `has_running_ide_processes()`. As long as ANY IDE remains active, the daemon stays alive indefinitely. When 0 IDEs remain, a 60-second cooldown buffer runs; if an IDE is reopened during cooldown, shutdown is immediately cancelled.

### Cross-Platform System Tray (`tray.rs`, `tray_windows.rs`, `tray_linux.rs`, `tray_macos.rs`)
A native system tray icon runs in a dedicated background thread:
- **Windows (`tray_windows.rs`)**:
  - Implements native Win32 `Shell_NotifyIconW`, hidden message pump window, and `TrackPopupMenu`.
  - **Desktop Session Attachment**: Automatically bridges thread context to `"Default"` interactive desktop via `OpenDesktopW` and `SetThreadDesktop`, ensuring tray visibility even when spawned from IDE sandboxed desktop stations (`exebox-...`).
- **Linux (`tray_linux.rs`) & macOS (`tray_macos.rs`)**:
  - macOS uses Cocoa `NSStatusBar` native menus via `tray-item`.
  - Linux uses pure Rust D-Bus `StatusNotifierItem` via `ksni` (zero C library dependency, eliminating `libdbus`/`libappindicator` system package requirements).
  - Gracefully disables in headless environments (`DISPLAY` / `WAYLAND_DISPLAY` missing).
- **Application Icon Embedding**:
  - `build.rs` compiles `docs/images/logo.png` directly into Windows PE resources via `winres`.
- **System Tray Actions**:
  - Status indicator (`Agent Guidance (Running)`).
  - `Open Web Dashboard`: Launches default browser to `http://127.0.0.1:{port}/#dashboard`.
  - `Open Data Folder`: Opens local cache/data directory in native file manager.
  - `Exit MCP Daemon`: Clean shutdown of daemon process.

---

## Deployment

### Setup

```bash
agent-guidance --setup
  ├─ configure_mcp_clients() → register in IDE configs (VS Code, Cursor, Claude, etc.)
  └─ download_models() → pre-cache BERT + cross-encoder from HuggingFace
```

### CLI Flags

| Flag | Action |
|---|---|
| `--setup` | Register MCP clients in all IDE configs and pre-download ML models |
| `--verify-setup` | Verify MCP configuration paths across all IDE clients |
| `--upgrade`, `--self-update` | Download & install latest release package from GitHub with mandatory `.sha256` verification |
| `--fingerprint`, `--verify-signature` | Print binary provenance, SHA-256 hash, and signature report |
| `--dashboard` | Start real-time HTTP usage dashboard (default: http://127.0.0.1:11997; Origin-protected & Bearer-authenticated for non-loopback requests) |
| `--port`, `--dashboard-port <PORT>` | Custom dashboard port (default: 11997) |
| `--project <PATH>` | Filter dashboard or operations to a specific project path or name |
| `--server` | Start remote ML worker daemon (default: http://127.0.0.1:11998) |
| `--worker-port <PORT>` | Custom ML worker port (default: 11998) |
| `--bind <ADDR>` | Network bind address for remote worker (non-loopback binds require an API key via `AGENT_GUIDANCE_API_KEY` or `--api-key`) |
| `--api-key <KEY>` | Bearer authentication token for remote ML worker (prefer `AGENT_GUIDANCE_API_KEY` env var in service files) |
| `--setup-server` | Interactive CLI setup wizard generating `AGENT_GUIDANCE_API_KEY` service configs |
| `--set-server <URL>` | Configure remote ML worker endpoint (or 'local' for standalone) |
| `--test-server` | Test connection and ping latency to remote ML worker |
| `--stats`, `--status` | Display client mode, system telemetry, and remote skill stats |
| `--prune-missing` | Prune deleted/moved projects from usage tracking registry |
| `--cleanup` | Auto-clean expired logs, prune dead projects, and vacuum DB |
| `--retention-days <N>` | Retention window in days for detail logs (default: 7, clamped to >= 1) |
| `--reindex` | Reindex code graph and update GraphRAG communities for project |
| `--reindex-skills` | Precompute and build rich semantic vector index for all skills |
| `--download-models` | Download lightweight Int8 ONNX ML models without modifying IDE configs |
| `--setup-runtime` | Download and verify pinned ONNX Runtime shared library into `~/.agent-guidance/lib/` (`--force`, `--cpu-only`, `--url`, `--sha256`) |
| `--build-manifest` | Build semantic skill index manifest without embedding computation |
| `--session-start`, `--re-gate` | Pass priority gate and initialize session (for hooks) |
| `--daemon`, `--force-daemon` | Start as background shared daemon (skip auto-detect) |
| `--proxy`, `--force-client` | Connect as proxy client to existing daemon |
| `--uninstall` | Remove MCP server configurations from all IDE clients |
| `--help`, `-h` | Print CLI help message |

### Uninstall

```bash
agent-guidance --uninstall
  ├─ remove_mcp_clients() → delete from IDE configs
  └─ remove_global_rules() / remove_skills_enforcer() → clean legacy tagged blocks
```

All rule/skill sections use HTML-comment tags (`<!-- agent-guidance:start -->` / `<!-- agent-guidance:end -->`) for reliable find-and-replace.

---

## Related

- [MCP Surface](reference/mcp-surface.md) — full tool/resource reference
- [Development Guide](development.md) — tests, project structure, maintainer
- [Installation](installation.md) — automatic and manual setup
- [README](../README.md) — project overview
