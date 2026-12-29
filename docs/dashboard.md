# Agent Guidance Web Dashboard & Visual GraphRAG

Agent Guidance includes an embedded, high-performance telemetry dashboard and interactive GraphRAG architecture visualizer. The dashboard runs directly inside the singleton daemon process via `tiny_http` with zero external web server or Node.js runtime dependencies.

---

## Accessing the Dashboard

By default, the dashboard runs at:
```text
http://127.0.0.1:11997
```

### CLI Options

You can launch the dashboard or customize its listening port using the following flags:

```bash
# Start dashboard and open in default browser
agent-guidance --dashboard

# Specify a custom port (via flag or alias)
agent-guidance --dashboard --port 12345
agent-guidance --dashboard --dashboard-port 12345

# Scope dashboard to a specific project (alias: -p)
agent-guidance --dashboard --project "e:\Github\MyProject"
agent-guidance --dashboard -p "e:\Github\MyProject"
```

### Environment Variables

| Variable | Default | Description |
|---|---|---|
| `AGENT_GUIDANCE_DASHBOARD_PORT` | `11997` | Port for the embedded telemetry dashboard and REST API |

---

## Views & Features

![Embedded HTML Command Deck and 3 Interactive Code Graphs](images/html-dashboard-3-graphs.png)

The web dashboard is organized into primary views accessible via the responsive sidebar:

### Performance & Zero-Freeze Telemetry Loop
- **Adaptive 5s Polling Cadence**: Chained `setTimeout` execution (`scheduleNextPoll()`) replaces `setInterval` loops, guaranteeing zero overlapping requests and reducing telemetry network traffic by 80%.
- **Telemetry Data-Hash Dirty Checking**: Incoming payloads are fingerprinted client-side; if telemetry numbers haven't changed, all DOM table and SVG re-renders are completely bypassed (0% idle CPU overhead).
- **Lightweight SVG Charts**: Streamlined vector paths without software Gaussian blur filters ensure smooth 60+ FPS rendering on low-power and legacy hardware.
- **Dynamic View Unmounting**: Inactive heavy subtrees (such as the 6,000+ node Graph file tree) are automatically unmounted when navigating to the Dashboard view, keeping document DOM size under 850 nodes.

### 1. Dashboard (Overview)
- **Agent Invocations & Latency Wave**: Dual-axis spline chart displaying hourly tool invocations (left Y-axis) correlated with average execution latency in milliseconds (right Y-axis), tracking activity against the user's system timezone across the past 24 hours.
- **Executive Metric Cards & KPI Header**:
  - Total Operations / Tool Invocations executed across sessions.
  - Context Shielded (Avoided MCP payload tokens vs. baseline density multiplier, strictly clamped >= 0. Predominantly reflects code-read savings where `tokens_original` is the full-file baseline and `tokens_optimized` is the AST-sliced/skeletonized MCP payload — not total LLM conversation tokens; see [Production Case Studies](case-studies.md)).
  - Graph Precision (% AST noise filtered against the function-aware token read budget, strictly clamped $\ge 0\%$).
  - Average execution latency (ms).
  - Context reduction percentage (typically 30–50% savings).
  - Active IDE client sessions.
  - Automatic Database Self-Healing: Startup SQLite migration repairs any historical records to guarantee `tokens_original >= tokens_optimized`.
- **Multi-Repository Project Root Resolution**: Automatic detection of project boundaries using `.agent-context/` or `.git/` anchors, ensuring nested folders within a repository map to the true project root.
- **Tracked Project Searchable Combobox & Deletion**: Header combobox with real-time text query filtering, keyboard accessibility, and one-click project removal with `.agent-context` index pruning.
- **Recent Activity Summary**: Quick-glance stream of recently executed tool actions and active workflow stages.

### 2. Actions Log
- **Execution Telemetry**: Detailed, filterable audit log of every MCP tool invocation (`task_pipeline`, `workflow_gate`, `project_context`, `select_skills`, `guidance`, `session_continuity`).
- **Configurable Pagination**: Choose between 10, 20, 50, or 100 entries per page (default: 10).
- **Search Query**: Real-time client-side search box to filter logs by tool name, file path, stage, or error message.
- **Log Management**: Quick button to clear historical logs (`POST /api/logs/clear`).

### 3. Architecture Graph (Visual GraphRAG)
The visualizer offers 3 specialized modes to explore and analyze codebase architecture at multiple granularities:

- **Mode 1: File Dependencies (1-N & N-1)**:
  - **Filled 3D Cluster Globes & Non-Overlapping 2D Islands (`graph3dEngine.js`, `fileGraphLayout.js`, `fileGraphLabels.js`, `fileGraphCanvas.js`)**: Defaults to an interactive zero-dependency 3D projection filling each directory globe volumetrically (`Math.cbrt` radial distribution + `separateClusterCenters3d`), alongside a toolbar `3D`/`2D` toggle to switch to non-overlapping 2D Hub circles (`separateClusterCenters2d`) framed by tinted directory rings with clickable `(count)` titles.
  - **Density-Scaled Labels, Subgraph Isolation & Pulses**: `computeDensityNodeScale`, auto-disambiguated basenames with collision culling, and a canvas-clamped floating hover pill keep dense graphs legible. Selecting a file node isolates its immediate incoming (N-1 dependents) and outgoing (1-N dependencies) subgraph with animated directional pulses.
  - **Directory & File Container Navigator**: Collapsible navigator (`#graph-symbol-list-container`) grouping files by folder, with auto-centering camera navigation and one-click drill-down into Mode 2.

- **Mode 2: File Functions Drill-Down & Global Call Graph**:
  - **2D File Group Pods & 3D Style A Satellite Pods (`functionDrilldownLayout.js`, `functionDrilldownPods.js`, `functionDrilldownCanvas.js`)**: Single-file drill-down renders a 2D 3-column flow (`Incoming -> File -> Outgoing`) and automatically aggregates dense external caller/callee lists (`POD_GROUP_THRESHOLD = 10`) into directory-grouped File Group Pods connected by border-anchored Bezier ribbons (click a pod to expand inline, or select an internal function to reveal 1-hop links). In `3D` mode, external callers/callees form `Style A` Satellite Pods that bloom on click and track live hover highlights; `Show all` (`file=all`) supports both 2D and 3D views.
  - **Directed Call Curves**: Color-coded directional edges distinguishing outgoing calls from incoming callers, with animated pulses.
  - **Searchable Combobox (`fileCombobox.js`)**: Real-time dropdown search by file or folder path with keyboard navigation (Arrow Up/Down, Enter, Esc) and pinned `'Show all'`.

- **Mode 3: Symbol Graph (Radial Edge Bundling)**:
  - **Cross-Folder Behavioral Sampling & Radial Ring (`graph_query.rs`, `graphLayout.js`, `graphEdges.js`, `graphLabels.js`, `graphCanvas.js`)**: Server queries exclude intra-file `contains`/`member_of` structural edges and `package`/`module` pseudo-nodes, rank hubs by cross-folder and cross-file connectivity, and hydrate cross-directory behavioral links before arranging symbols into outer Leiden community / directory arcs (capped at 12 communities with overflow merged into trailing `'other'`) and radial LOC bars.
  - **Bundled Directional Edges & Collision-Free Labels**: Two-pass cubic Bezier bundled edges distinguish Outgoing (`#34d399`), Incoming (`#a78bfa`), and dashed Semantic (`#f472b6`) relationships with directional arrowheads and strided pulses, paired with inverse-scaled truncated community arc titles, overlap-culled outward radial labels, and a floating symbol hover pill.
  - **Community Arc Filtering & Toolbar Controls**: Click any symbol node or outer community arc to inspect and filter relationships, toggle `all` / `function` / `struct` / `module` / `hubs` / `connected_only` filters, and zoom smoothly around the viewport center.

- **Standardized 10% Dim Capacity**:
  - In all visualizer modes, selecting a node dims all unrelated nodes and edges to exactly 10% opacity (`globalAlpha = 0.10`), keeping the active subgraph crisp at 100% brightness.

- **Enforced Project Selection**:
  - Graph visualizer strictly requires an explicit project selection from the Tracked Projects dropdown (`/api/graph?project=...`). When Global (All) is active, a selection guide is displayed until a project is chosen.

- **Bilingual Interface (i18n Parity)**:
  - Full localization support across toolbars, legends, inspector panels, search combobox, and metrics in both English and Vietnamese.

### 4. Diagnostics (`#logs`)
- **System Health & Runtime Info**: Daemon uptime, memory usage, CPU/GPU compute provider (`CPU`, `CUDA`, `DirectML`, `Metal`).
- **IDE Process Detector**: Status of connected IDE client instances and detected IDE processes (monitoring 26 supported IDE binaries).
- **ML Engine Status**: 2-Model ONNX engine status (`jinaai/jina-embeddings-v2-base-code` 768-dim and `Xenova/bge-reranker-base` defaults, precision-aware `ort-int8` / `ort-fp16` / `ort-fp32`, legacy offline fallback), active model IDs, and vector cache stats.
- **Filesystem Watcher**: Active watches, debounce status, and queue depth for real-time AST re-indexing.

### 5. Skill Registry (`#skills`)
- **Searchable Catalog (623 Embedded + Staged)**: Browse embedded and staged skills (`~/.agent-guidance/staging/skills/`), preview rendered markdown, create/edit overrides, revert overrides to embedded defaults, delete skills cleanly with tombstone tracking, and trigger incremental binary reindexing.

### 6. Tool Micro-Rules Editor (`#rules`)
- **Skill Selection Policy & Tool Micro-Rules**: Toggle **Auto Skill Selection** ON/OFF (ON by default, Global + Project override with instant auto-save) and customize MCP tool micro-rules while automatically upgrading legacy hard-cap defaults to project-adaptive cohesion, AST complexity, and Reusability-First guidance rules.

### 7. Server, Connection & Search Models Settings (`#settings`)
- **Instant HUD `Local | Remote` Toggle**: A segmented `Local | Remote` toggle with connection indicator dot in the top Command Bar switches modes in one click (`auto_configure_ide: false`), unloads local ONNX weights when moving to Remote, invalidates cached remote health, and stays synced with `#settings`.
- **Remote ML Worker Configuration (Trusted LAN/VPN)**: Configure the single `:11998` worker URL, request timeout, dashboard bind address/port, and test server latency/health directly. API key / Bearer fields have been removed; legacy `config.toml` files containing `api_key` still parse silently without errors.
- **Full Remote Telemetry & ML Control (`v2.2.4+`)**: In Remote mode, `/health` reports live remote model, precision, GPU device, uptime, and `Remote Offline` status; Skill Registry displays `[Remote]` / `[Remote Offline]` binary stats (`vectors_dim`, `catalog_hash`, `tombstones_count`); and `GET /api/ml/models`, `POST /api/ml/apply`, `POST /api/ml/quick-score`, and `POST /api/engine/refresh` proxy cleanly through `:11998` without warming local ONNX weights (showing an upgrade hint on older `v2.2.3` workers returning `404`).
- **Search & Ranking Models**: Choose curated embedding presets (`minilm-l6-int8` 22 MB to `jina-code-fp32` 612 MB) and reranker presets (`minilm-l6-ce-int8` 22 MB to `bge-large-fp32` 2.14 GB), or configure custom Hugging Face (`owner/model`) and local `.onnx` paths. Shows Quality/Speed/Memory ratings, tradeoff warnings, environment-override notices, background download + smoke-test + live hot-swap with rollback, and a 5-case **Quick Test** benchmark.

---

## Sidebar & Navigation Shortcuts

- **Sidebar Toggle**: Click the sidebar hamburger toggle or press `Ctrl + B` to expand/collapse the navigation sidebar.
- **Fixed Viewport Lock**: The sidebar is styled with fixed viewport height, preventing the footer or controls from jumping out of view on long content pages.
- **Bilingual Interface (i18n)**: Seamless instant switching between English (`en`) and Vietnamese (`vi`) with preference saved in local storage.

---

## Security Policy

- **Host & Origin Enforcement**: Non-loopback `Host` headers on loopback listeners (DNS rebinding) and cross-origin requests to `/api/*` and `/health` from disallowed `Origin` headers are rejected with `403 Forbidden`.
- **Trusted Private LAN/VPN Model**: Bearer API key authentication has been removed across the Dashboard and ML Worker for zero-friction private LAN/VPN setups. Do not expose port `11997` or `11998` directly to the public internet.
- **Bounded API Payloads**: Request bodies are capped at 1 MB (`413 Payload Too Large`), and `/api/graph` rejects invalid project path traversals (`..` or NUL bytes).
- **Read-Only Telemetry Reads & Safe Pruning**: `GET /api/stats` opens `usage.db` read-only after one-time schema initialization (with 5s `busy_timeout`) to avoid write contention with the MCP daemon, and `POST /api/projects/prune` uses exact OS temp directory / test prefix checks so legitimate project paths containing substrings like `template` are never deleted.

---

## REST API Reference

The embedded HTTP server exposes a complete REST API for programmatic telemetry access, CI/CD integration, and dashboard automation:

| Method | Endpoint | Description |
|---|---|---|
| `GET` | `/api/stats` | Aggregated metrics (tool call counts, token savings, duration, active sessions). Accepts optional `?project=<path>`. |
| `GET` | `/api/projects` | List of all registered repositories in `~/.agent-guidance/usage.db`, automatically resolved to their project roots. |
| `POST` | `/api/projects/delete` | Remove a tracked project from registry and prune `.agent-context/` index. Body: `{ project_path: string, delete_index?: boolean }`. |
| `POST` | `/api/projects/prune` | Remove stale, missing, or redundant child directory records from the registry. |
| `GET` | `/api/graph` | Code graph data. Parameters: `project` (required), `view` (`symbols`, `files`, `file_functions`), `file` (relative path or `all` for `file_functions`). |
| `POST` | `/api/cleanup` | Trigger database vacuuming, expired log pruning, and dead project cleanup. |
| `GET` | `/api/logs` | Paginated action logs (`page`, `limit`, `search`, `level`). |
| `POST` | `/api/logs/clear` | Clear diagnostic or execution action logs from the database. |
| `GET` | `/health` | Runtime health (`mode`, `model_loaded`, `engine`, `backend`, model precisions, `remote_connected`, `uptime_seconds`, `last_embed_time`, `db_size_bytes`, `clients`). |
| `GET` / `POST` | `/api/config/server` | Read or update server/dashboard settings (`mode`, `url`, `timeout_ms`, `dashboard_bind`, `dashboard_port`, `auto_configure_ide`). |
| `POST` | `/api/config/test` | Test Remote ML Worker health & latency (retains SSRF metadata/loopback guards). |
| `GET` | `/api/ml/models` | List curated embedding/reranker presets with `cached` status, active model/precision runtime info, `env_overridden` vars, and background switch progress (proxied to `:11998` in Remote mode). |
| `POST` | `/api/ml/apply` | Download, smoke-test, persist, and hot-swap embedding and/or reranker models in background (`409` if another switch is in flight; proxied in Remote mode). |
| `POST` | `/api/ml/quick-score` | Run a 5-case micro-benchmark against the active embedding and reranker models (`overall_score` 0-100, Top-1 hits, latency ms; proxied in Remote mode). |
| `GET` | `/api/skills/binary_stats` | Local skill bundle byte sizes plus remote catalog summary stats (`total_skills`, `vectors_dim`, `catalog_hash`, `tombstones_count`) when in Remote mode. |
| `GET` / `POST` | `/api/skills/*` | List, read, save staged overrides, revert, delete (with tombstones), and reindex skill catalog entries. |
| `GET` / `POST` | `/api/tool-rules` | Read, update, and auto-migrate tool micro-rules per project or globally. |
| `POST` | `/api/engine/refresh` | Reload active embedding/reranker models from config and refresh the passage vector cache in background (proxied to `:11998` in Remote mode without warming local weights). |

### Example API Request

```bash
# Fetch aggregate telemetry statistics
curl http://127.0.0.1:11997/api/stats

# Fetch action logs with pagination and search
curl "http://127.0.0.1:11997/api/logs?page=1&limit=20&search=workflow_gate"
```

---

## Related Documentation

- [Production Case Studies](case-studies.md)
- [Getting Started](getting-started.md)
- [Architecture & Daemon Design](ARCHITECTURE.md)
- [Visual Assets & Image Prompts](images/IMAGE_PROMPTS.md)
- [Client Configuration](setup/client-configuration.md)
- [MCP Surface Reference](reference/mcp-surface.md)
