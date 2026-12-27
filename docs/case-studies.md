# Production Case Studies: Multi-Week AI Coding Endurance

[Back to README](../README.md) | [Docs Hub](README.md)

This document presents anonymized, real-world telemetry from running **Agent Guidance MCP** continuously across multi-week engineering work on two production repositories alongside a 10-repository aggregate. Every metric below comes directly from local runtime artifacts, not synthetic benchmarks.

---

## Measurement Methodology & Accounting Scope

### Data Sources
- **MCP telemetry database (`~/.agent-guidance/usage.db`)**: `tracked_projects`, `dashboard_daily_rollups`, and recent detailed `tool_calls` logs (invocation counts, latency, error status, `tokens_original`, and `tokens_optimized`).
- **Per-project Code Graph & Vector DB (`.agent-context/code_graph.db`)**: indexed files, AST symbols, call edges, intra-procedural data-flow edges, co-change edges, learned aliases, Leiden community clusters, `symbol_vectors`, `chunk_vectors`, and content-addressable `embedding_cache`.
- **Persisted session logs (`.agent-context/sessions/*.json`)**: session durations, tracked tasks, modified file counts, fix-attempt counters, and circuit-breaker activations.

### How `tokens_original` vs. `tokens_optimized` Is Computed
Verified directly against the Rust implementation:
- **Code reads (`src/mcp/tools/context_read.rs`, `src/mcp/tools/context_read_cluster.rs`)**: `tokens_original` (`state.last_raw_baseline_tokens`) records the estimated token count of the full file(s) touched by the call (not IDE partial ranges or un-read files); `tokens_optimized` records the actual AST-sliced, skeletonized, zoomed, or line-/byte-bounded MCP response returned to the agent.
- **Returned source code integrity (`src/mcp/tools/mod.rs`)**: Markdown compression (`compress_markdown`) is intentionally **skipped** on code-read operations (`read`, `cluster_read`, `read_and_authorize`, `subgraph_bundle`) via `skip_compression`, so source code returned to the model is never stripped or altered.
- **Skill loads (`src/mcp/tools/skills.rs`)**: `tokens_original` records the full raw skill markdown; `tokens_optimized` records the task-sliced or compressed skill output (capped at `800` tokens per skill and `2,400` tokens per call; historical production rollups below reflect earlier caps).
- **Other MCP responses**: `compress_markdown` removes HTML comments, badge clutter, and redundant blank lines outside fenced code blocks; session-scoped deduplication (`ServerState::emitted_micro_rules`) emits each `[Rule:<tool>]` banner once per session.

### Anonymization & Timeframes
- Repository names and proprietary subsystem identifiers are anonymized as **Case Study A** and **Case Study B**.
- Activity spans are reported as relative durations (`5+ weeks / 25 active engineering days`, `3+ weeks / 10 active engineering days`) rather than raw local clock calendar dates.

---

## What Token Savings Cover (and Do Not Cover)

| Layer | Covered? | Share of Recorded Savings | How It Works |
| :--- | :--- | :--- | :--- |
| **Code Inspection & Retrieval (`project_context read` / `cluster_read`)** | Yes | **99.7% - 99.8%** | ML vector + FTS5 discovery finds the exact anchor from natural language, traverses Code Graph links (`symbol_edges`, `data_flow_edges`, `co_change_edges`, `navigate` DAG edges, `linked:` workspaces) to gather connected related code, and then uses AST extraction, Structural Skeletons, Zoom Reads, `400L`/`800L` caps, and 1-hop `subgraph_bundle` (`< 250 LOC`) to return only the needed slice instead of dumping full files. |
| **Skill Slicing & Non-Code Compaction (`select_skills`, `task_pipeline`, footers)** | Yes | **~0.2% - 0.3%** | Strips YAML frontmatter and slices oversized skills by task keyword relevance; strips comments/badges/blank lines on non-code responses; deduplicates `[Rule:...]` banners per session. |
| **User prompts, LLM reasoning/thinking tokens, generated code output, terminal/build logs, multi-turn chat history** | **No** | **0%** | An MCP server only shapes tool payloads it returns. It does not compress or claim to reduce end-to-end LLM billing or total conversation tokens outside its own tool responses. |

> [!NOTE]
> Headline percentages such as **57.7%** (Case Study A) and **85.9%** (Case Study B) refer specifically to **smaller code-read MCP payloads** (`project_context read`), not overall LLM bill reduction.

---

## At-a-Glance Summary

| Scope | Codebase & Vector DB Scale | Endurance | Code-Read & MCP Payload Savings | Reliability & Loop Prevention |
| :--- | :--- | :--- | :--- | :--- |
| **Case Study A** (227k-LOC Polyglot Enterprise Monorepo) | `786` source files (`~227,408 LOC`); `886` indexed files, `9,588` symbols & `symbol_vectors`, `7,271` `chunk_vectors`, `60,566` `embedding_cache` rows, `35,851` call edges, `34,749` data-flow edges, `2,473` co-change edges, `796` aliases, `1,317` Leiden communities | `5+ weeks` (`25` active engineering days), `54` sessions (`30` multi-task), `131` tracked tasks, up to `154` files modified in 1 session, peak day `3,206` MCP calls | `read`: `43.7M -> 18.5M` (**57.7%** smaller; `97.0%` of savings). `cluster_read`: `3.58M -> 2.87M` (**19.6%**; `2.7%`). Paired MCP total: `53.5M -> 27.5M` (`48.7%`); `28.8M` (`28,827,345`) cumulative across `18,234` calls. | `51/54` sessions at `0` fix retries, `3/54` at `1` retry, **`0` Circuit Breaker trips**, `99.67%` clean calls (`29` errors across `8,823` detailed calls) |
| **Case Study B** (40k-LOC Rust & Web ETL Data Pipeline) | `76` source files (`~40,637 LOC`); `83` indexed files, `1,540` symbols & `symbol_vectors`, `1,543` `chunk_vectors`, `7,736` `embedding_cache` rows, `3,732` call edges, `4,193` data-flow edges, `165` Leiden communities | `3+ weeks` (`10` active engineering days), `11` sessions (`5` multi-task), up to `27` files modified in 1 session with pre-edit snapshots | `read`: `6.82M -> 0.96M` (**85.9%** smaller; `98.7%` of savings). `cluster_read`: `116k -> 52.5k` (**54.7%**; `1.1%`). Paired MCP total: `7.17M -> 1.23M` (`82.8%`); `7.6M` (`7,636,447`) cumulative across `1,500` calls. | `9/11` sessions at `0` fix retries, `1/11` at `1` retry, `1/11` hit the **3-Attempt Fix Circuit Breaker** cleanly stopping retry thrashing, `99.64%` clean calls (`1` error across `277` detailed calls) |
| **10-Repo Aggregate** | Multi-ecosystem local repositories (including self-hosting `Agent-Guidance`: `1,219` calls, `1.42M` tokens saved) | Multi-week active usage | `22,188` total MCP invocations; `39.0M+` (`39,011,673`) cumulative MCP payload tokens avoided (predominantly code reads) | Consistently low error rates and bounded repair loops |

---

## Case Study A: 227k-LOC Polyglot Enterprise Monorepo

**Duration**: `5+ weeks` (`25` active engineering days)
**Language Breakdown**: `121.8k` Go, `76.3k` JavaScript, `17.0k` CSS, `4.3k` HTML, `3.8k` Kotlin, `2.9k` Python, `1.3k` SQL (`786` source files, `~227,408 LOC`)

### Code Graph & Per-Project Vector DB Footprint
- `886` indexed files in `.agent-context/code_graph.db`
- `9,588` extracted AST symbols with `9,588` `symbol_vectors`
- `7,271` sliding-window code chunks with `7,271` `chunk_vectors`
- `60,566` content-addressable `embedding_cache` rows (avoiding re-embedding unchanged code)
- `35,851` directed call/import edges (`symbol_edges`)
- `34,749` intra-procedural `data_flow_edges`
- `2,473` evolutionary `co_change_edges`
- `796` auto-learned natural-language `aliases`
- `1,317` Hierarchical Leiden communities
- **Calibrated P80 quality baseline**: `~387 LOC` soft file limit, `<= 45 LOC` function baseline (auto-calibrated from `643` source files)

### Per-Tool Payload Savings Breakdown (Paired Rollups + Detailed Logs)

| Tool & Operation | Calls | Full Baseline (`tokens_original`) | Returned (`tokens_optimized`) | Payload Reduction | Share of Total Savings |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `project_context` `read` | `8,888` | `43,695,201` | `18,475,234` | **57.7%** | **97.0%** |
| `project_context` `cluster_read` | `503` | `3,576,811` | `2,874,131` | **19.6%** | **2.7%** |
| `select_skills` (task-aware slicing) | `14+` | `~85k+` | `~23k+` | `64% - 93%` on large skills | `~0.2%` |
| `task_pipeline` (`fix` / `review` compaction) | `127+` | `~111.5k+` | `~94.6k+` | `13.7% - 18.0%` | `~0.1%` |
| **All paired MCP calls** | **`16,354`** | **`53.5M`** | **`27.5M`** | **`48.7%`** | **`100%`** |

*Note: Across all `18,234` lifetime tracked invocations (`tracked_projects`), cumulative MCP payload tokens avoided reached `28,827,345`. In the highest-intensity 6-day sprint alone (`8,823` calls, peaking at `3,206` calls in a single day), paired payloads fell `57.7%` (`34.1M -> 14.4M`).*

### Endurance & Loop-Free Reliability
- `54` persisted sessions (`30` multi-task sessions) spanning `131` tracked tasks.
- Largest single continuous session modified **`154` files** without losing architectural grounding.
- `51/54` sessions recorded **`0` fix retries**; `3/54` sessions resolved with **`1` retry**; **`0` Fix Circuit Breaker trips**.
- `99.67%` clean tool execution (`29` errors across `8,823` detailed tool calls).

---

## Case Study B: 40k-LOC Rust & Web ETL Data Pipeline

**Duration**: `3+ weeks` (`10` active engineering days)
**Language Breakdown**: `23.7k` Rust, `12.3k` JavaScript, `3.3k` CSS, `1.3k` HTML (`76` source files, `~40,637 LOC`)

### Code Graph & Per-Project Vector DB Footprint
- `83` indexed files in `.agent-context/code_graph.db`
- `1,540` extracted AST symbols with `1,540` `symbol_vectors`
- `1,543` code chunks with `1,543` `chunk_vectors`
- `7,736` content-addressable `embedding_cache` rows
- `3,732` directed call/import edges (`symbol_edges`)
- `4,193` intra-procedural `data_flow_edges`
- `165` Hierarchical Leiden communities
- **Calibrated P80 quality baseline**: `~550 LOC` soft file limit, `<= 46 LOC` function baseline (auto-calibrated from `66` source files)

### Per-Tool Payload Savings Breakdown (Paired Rollups + Detailed Logs)

| Tool & Operation | Calls | Full Baseline (`tokens_original`) | Returned (`tokens_optimized`) | Payload Reduction | Share of Total Savings |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `project_context` `read` | `775` | `6,822,240` | `961,286` | **85.9%** | **98.7%** |
| `project_context` `cluster_read` | `9` | `115,985` | `52,536` | **54.7%** | **1.1%** |
| `select_skills` & `task_pipeline` compaction | `47+` | `~47k+` | `~35k+` | `15.9% - 85.1%` | `~0.2%` |
| **All paired MCP calls** | **`1,171`** | **`7.17M`** | **`1.23M`** | **`82.8%`** | **`100%`** |

*Note: Rust source modules in Case Study B are larger on average (calibrated P80 `550 LOC`), so symbol extraction and AST skeleton folding produced even higher read-layer compression (`85.9%` smaller read payloads vs. `57.7%` in the smaller-file Go/JS monorepo). Lifetime tracked totals across `1,500` invocations reached `7,636,447` avoided MCP payload tokens.*

### Endurance & Circuit Breaker in Action
- `11` persisted sessions (`5` multi-task sessions); largest single session modified `27` files with pre-edit rollback snapshots.
- `9/11` sessions recorded **`0` fix retries**; `1/11` resolved on **`1` retry**.
- `1/11` session hit the **3-Attempt Fix Circuit Breaker**, halting further blind edits and handing control back cleanly instead of burning turns in an unbounded repair loop.
- `99.64%` clean tool execution (`1` error across `277` detailed tool calls).

---

## Feature-to-Outcome Attribution (and What v2.1.2 Hardens)

| Real-World Problem | Mechanisms That Prevented It | What v2.1.2 Tightens Further |
| :--- | :--- | :--- |
| **Hallucinated symbols & forgotten callers over multi-week work** | **ML -> Code Graph bridge**: local Int8 ONNX ML locates the semantic anchor from natural language, then `.agent-context/code_graph.db` traverses linked `symbol_edges`, `data_flow_edges`, `co_change_edges`, `navigate` DAG edges, `linked:` workspaces, LSP `definition`/`references`, and 1-hop `subgraph_bundle` (`< 250 LOC`) in one grounded step. | Automatic tracking of incoming `dependent_files` and co-change coupled files inside `impacted_related_files`. Plus hybrid mid-session freshness: batched dirty-file sync with 1-hop scoped cross-edge refresh (<= 32 files), millisecond mtime + content-hash dirty detection, rollback DB re-sync, and priority vector embedding for edited files. |
| **Blind file scanning & oversized code-read payloads** | Local Int8 ONNX ML + FTS5 hybrid RRF search over per-project `symbol_vectors` & `chunk_vectors` + learned `aliases` paired with graph-linked lookup; AST `target_symbol`, Structural Skeletons, Zoom Reads, `400L`/`800L` caps (`skip_compression` preserves code). | Optional per-project code-specialized ONNX model under `.agent-guidance.toml` `[ml]`. |
| **Code quality drift & duplicate helpers** | Project-adaptive P80/P85 cohesion baselines, polyglot AST complexity checks (`cyclomatic`, `cognitive`, `nesting`), and ML semantic clone detection (`cosine >= 0.88` in `v2.1.2`; tightened to `0.95` cross-subsystem, `0.90` same-subsystem, `0.88` same dir/`shared/`) via `project_context(operation="reusable")`. | Repo-native split suggestions grounded in real directory topology and sibling conventions. |
| **Agents nodding along & stopping half-way through a plan** | Explicit `approve_plan` human consent (`FALSE_PLAN_APPROVAL_PROHIBITED`) and `session_continuity` checkpoints + pinned `.agent-context/learnings.md`. | Hard **`PLAN_CRITIQUE_REQUIRED`** gate (requires non-empty trade-off critique & cross-feature impact), **`PLAN_TAMPERED`** (SHA-256 disk checklist lock allowing prose edits outside the checklist), and **`PLAN_INCOMPLETE`** exit gate (treats disk `[x]` as the single source of truth until all items are done). |
| **Endless edit-fail-retry loops** | `guidance(operation="verify")` contracts, pre-edit rollback snapshots, and the **3-Attempt Fix Circuit Breaker** (proven in Case Study B). | Failure-fingerprinted **`CIRCUIT_BREAKER_TRIPPED`** (line-number-immune test/error fingerprinting, `A -> B -> A` ping-pong loop detection, and tracked workspace file SHA-256 diagnostics) plus **Self-Repair Directives** listing unverified `impacted_related_files`. |
| **High-impact core edits breaking unseen dependents** | **Pre-edit Code Graph Risk Assessment** (`Low <3`, `Medium 3-8` dependents warning, `High >8` Critical Hub blocking edits without test-mitigation justification via `HIGH_RISK_JUSTIFICATION_REQUIRED`), **file-lease concurrency locks** (`CONCURRENT_EDIT_CONFLICT`), and **co-change coupling alerts** (`>= 60%` confidence). | Keeps surfaced `dependent_files` and co-change coupled files tracked inside `impacted_related_files` through verification. |
| **Wrong or noisy domain guidelines loaded for a task** | **AI + ML natural-language skill routing**: local Int8 ONNX ML (vector recall, GraphRAG repo-vector context gating, language/framework filter, Cross-Encoder `>= 0.65` — MiniLM in `v2.1.x`, upgraded to BGE Reranker Base in `v2.2.0`) narrows 623+ skills from plain-language prompts, then the AI agent filters and loads task-sliced matches (`64% - 93%` smaller on large skills); direct `/<skill>` mentions pin skills first. | **Auto Skill Selection ON by default** (`SKILL_AUTO_SELECT`) with instant global/per-project manual toggle in Dashboard `#rules` (`SKILL_PROPOSAL` confirmation gate) and direct manual `select_skills` override. |
| **False "tests passed" claims & unsafe test/prod side effects** | **Static Test-Safety Guard (`TEST_SAFETY_VIOLATION`) + Empirical Proof**: Blocks prod/destructive verification commands (`DROP DATABASE`, `NODE_ENV=production`, `rm -rf /`) and mock namespace mismatches (`TEST_MOCK_NAMESPACE_MISMATCH`), flags unsandboxed live-state writes, validates `exit_code == 0` + `expected_output_keyword` (rejecting `0 passed`), and pairs with 1-command pre-edit snapshot `rollback`. | Standalone CI enforcement via `agent-guidance --check --strict` plus Self-Repair Directives linking failing tests directly to unverified `impacted_related_files`. |

---

## Controlled 18-Run Benchmark (External Monorepo, Anonymized)

Unlike the multi-week production rollups above (which compare AST-sliced reads against full-file baselines), this controlled read-only benchmark tests **three tool modes head-to-head on identical tasks** against the external ~227k-LOC polyglot monorepo (`Case Study A`, anonymized):

- **Native**: Bounded `read_file` + read-only PowerShell search (`Select-String` / `Get-ChildItem`). Zero `agent-guidance` MCP calls.
- **AST/Graph-only**: Deterministic `project_context` operations only (`tree`, `symbols`, `references`, `callers`, `callees`, `blast_radius`, `definition`, `read`, `cluster_read`, `subgraph_bundle`, `data_flow`). No `task_pipeline`, `select_skills`, `search`, `graph_rag`, or `reusable`.
- **Full-stack**: Standard Agent Guidance flow (`task_pipeline` -> `select_skills` -> `search`/`graph_rag`/`reusable`/`navigate` + AST/Graph reads).

### Measurement Methodology & Limitations
- Every numeric metric below (`Turns`, `Repo Calls`, `Repo KB`, `Meta+Schema KB`, `Prompt Tokens`, `Wall Time`, `Spills`) was extracted programmatically from each worker's local `transcript_full.jsonl` — zero self-reported estimates. Raw transcripts stay local for privacy and are not committed to the repository.
- `Repo KB` sums tool response bytes touching repository data (including spilled output files read back into context) while separating `Schema + Meta KB` (MCP JSON schema reads + `task_pipeline`/`select_skills` responses).
- `Prompt Tokens` sums actual provider-reported `input_tokens + cache_read_tokens` across all planner turns in each run.
- **Sample size**: `n = 1` per `(task, mode)` cell (`18` runs total). Treat deltas as directional evidence and concrete defect discovery, not tight statistical confidence intervals.
- **Host system rules**: All 18 workers still received the host IDE's injected `<user_rules>` / `AGENTS.md` / `GEMINI.md` instructions; the benchmark isolates tool-retrieval and workflow overhead, not system-prompt byte cost.
- **Read-only scope**: Edit-time safeguards (`HIGH_RISK_JUSTIFICATION_REQUIRED`, pre-edit snapshots, rollback, `PLAN_TAMPERED`, `PLAN_INCOMPLETE`, `CIRCUIT_BREAKER_TRIPPED`, `TEST_SAFETY_VIOLATION`) are NOT exercised in read-only discovery tasks.
- **Execution note**: Mode A ran inside the host swarm (no MCP needed). Host `/swarm` worker sandboxes disallow MCP servers (`server agent-guidance is not allowed in this context`), so Modes B and C ran via standard MCP-enabled read-only subagents (`EnableMCPTools: true`, no write/shell tools).

### Per-Task Results (`6 Tasks x 3 Modes = 18 Runs`)

| Task | Category | Mode | Score | Turns | Repo Calls | Repo KB | Meta+Schema KB | Prompt Tok (`In+Cache`) | Wall | Spills |
| :--- | :--- | :--- | :---: | :---: | :---: | ---: | ---: | ---: | :---: | :---: |
| **`T1`** | High-Fan-In Shared Helper Impact | Native | `100` | `7` | `6` | `23.9` | `0.0` | `175,236` | `36s` | `0` |
| **`T1`** | High-Fan-In Shared Helper Impact | AST/Graph | `88` | `6` | `11` | `24.0` | `5.8` | `121,022` | `29s` | `1` (`31K`) |
| **`T1`** | High-Fan-In Shared Helper Impact | Full-stack | `88` | `10` | `14` | `28.9` | `17.5` | `230,884` | `57s` | `0` |
| **`T2`** | Medium-Risk Core Resolver Blast Radius | Native | `96` | `5` | `8` | `33.9` | `0.0` | `124,914` | `32s` | `0` |
| **`T2`** | Medium-Risk Core Resolver Blast Radius | AST/Graph | `98` | `8` | `14` | `49.9` | `5.8` | `213,584` | `27s` | `4` (`46K`) |
| **`T2`** | Medium-Risk Core Resolver Blast Radius | Full-stack | `98` | `9` | `20` | `61.2` | `11.4` | `249,100` | `43s` | `2` (`25K`) |
| **`T3`** | Natural-Language Auth Flow Discovery | Native | `100` | `6` | `7` | `34.9` | `0.0` | `147,578` | `33s` | `0` |
| **`T3`** | Natural-Language Auth Flow Discovery | AST/Graph | `96` | `12` | `17` | `65.4` | `5.8` | `335,834` | `40s` | `2` (`57K`) |
| **`T3`** | Natural-Language Auth Flow Discovery | Full-stack | `98` | `13` | `25` | `49.6` | `11.8` | `366,192` | `53s` | `1` (`11K`) |
| **`T4`** | Natural-Language Async Queue/Retry | Native | `100` | `5` | `11` | `88.6` | `0.0` | `154,548` | `32s` | `0` |
| **`T4`** | Natural-Language Async Queue/Retry | AST/Graph | `95` | `9` | `3` | `84.1` | `5.8` | `274,801` | `26s` | `2` (`75K`) |
| **`T4`** | Natural-Language Async Queue/Retry | Full-stack | `97` | `14` | `25` | `59.9` | `11.6` | `433,847` | `80s` | `1` (`21K`) |
| **`T5`** | Data-Flow / Request Guard Trace | Native | `100` | `6` | `12` | `21.5` | `0.0` | `131,650` | `26s` | `0` |
| **`T5`** | Data-Flow / Request Guard Trace | AST/Graph | `100` | `8` | `15` | `24.2` | `5.8` | `172,627` | `29s` | `3` (`38K`) |
| **`T5`** | Data-Flow / Request Guard Trace | Full-stack | `99` | `7` | `14` | `45.9` | `10.7` | `191,314` | `56s` | `2` (`26K`) |
| **`T6`** | Cross-Repo Reuse & Duplicate Audit | Native | `96` | `9` | `37` | `95.9` | `0.0` | `355,959` | `68s` | `0` |
| **`T6`** | Cross-Repo Reuse & Duplicate Audit | AST/Graph | `94` | `36` | `111` | `402.1` | `5.8` | `3,468,165` | `146s` | `12` (`269K`) |
| **`T6`** | Cross-Repo Reuse & Duplicate Audit | Full-stack | `98` | `15` | `42` | `110.5` | `12.0` | `547,498` | `97s` | `2` (`24K`) |

*Note: On `T4` AST/Graph, 4 extra `read_file` calls read MCP spilled output files from disk (`Steps` output folder, not target repo files), so `Repo Calls` shows only the 3 direct `project_context` calls while `Spills` records the `75K` spilled payload.*

### Aggregate Comparison & Honest Findings

- **6-Task Totals**: Native `298.7 KB` / `1.09M` prompt tokens / `227s` (`98.7` avg score) | AST/Graph-only `649.6 KB` / `4.59M` / `297s` (`95.2`) | Full-stack `356.0 KB` / `2.02M` / `386s` (`96.3`).
- **ML discovery earned its keep on `T6` and `T4`**: Without `search`/`reusable`, AST/Graph-only burned `402.1 KB` and `3.47M` prompt tokens (`111` calls, `146s`) scanning candidates on `T6`. Full-stack cut `T6` prompt tokens by **84.2%**, payload by **72.5%**, and still achieved the highest accuracy (`98/100`), surfacing `98.9% - 99.3%` semantic clone pairs and the reusable UI base class automatically. On `T4`, Full-stack returned **32.4%** less repo payload than Native (`59.9 KB` vs. `88.6 KB`).
- **Native shell search beat MCP overhead on crisp read-only lookups (`T1`, `T3`, `T5`)**: With zero tool-schema or pipeline turn tax, Native produced the lowest total bytes, tokens, and latency on 3/6 tasks.

### Concrete Product Gaps Uncovered by This Benchmark
1. **`callers` (`50`) and `references` (`30`) hard caps + `[contains]` edge inflation**: Graph counts unique caller functions (`240`) rather than raw call sites (`853` on `T1`), and includes file-level `[contains]` edges (`+1` inflation).
2. **Builtin & cross-language mis-resolution**: `callees`/`blast_radius` matched a Go builtin (`append`) against an unrelated JS test file; `references` on short method names flooded with CSS properties; `data_flow` matched unrelated string-wrapping helpers and mislabeled a response-writer parameter.
3. **Partial `references` / `subgraph_bundle` recall & `tree(relative_path)` ignored**: `references` missed a handful of test/secondary call sites caught by bounded `read`, `subgraph_bundle` dropped 1/6 callers and 2/10 callees on `T2`, and `tree` ignored `relative_path` scoping.
4. **Read-only skill-discovery noise & phase mapping**: `task_pipeline` emitted 4-6 unrelated skill suggestions on pure read-only Go tasks (requiring an extra `select_skills([])` turn) and mapped `phase="plan"` to `fix`/`review` on several runs.
5. **Host `/swarm` MCP sandbox limitation**: Antigravity `/swarm` workers block MCP server access; use standard MCP-enabled subagents (`invoke_subagent`) when MCP supervision is needed.
6. **`reusable` query-specificity & Go interface implementors**: `reusable` returned identical global top tables regardless of query string and reported `0` implementors for several structurally satisfied Go interfaces (explicit `var _ I = (*T)(nil)` assertions are tracked; implicit duck-typing requires a full Go type-checker).
7. **Noticeable spill overhead**: `AST/Graph-only` spilled `24` tool outputs (`518 KB`) and `Full-stack` spilled `8` (`110 KB`) vs. `0` for `Native`, adding extra turns to read spilled files from disk.

## Historical `v2.1.4` Direct Comparison (Superseded by [v2.2.1 Benchmark Report](benchmarks-v2.2.1.md))

The tables below preserve the historical **`v2.1.4` measured baseline** (re-indexed sanitized clone, `~1,064` files, `6` services, `n=1` per cell, extracted from local `transcript.jsonl`). The retired `v2.1.4` and `v2.2.0` chart PNGs were replaced in `v2.2.1`; see **[docs/benchmarks-v2.2.1.md](benchmarks-v2.2.1.md)** for the latest live suite and deterministic `2x` DPR charts (and [docs/benchmarks-v2.2.0.md](benchmarks-v2.2.0.md) for archived `v2.2.0` tables).

### Read-Only Discovery (`T1`-`T6`: Native vs. `v2.1.4`)

| Task | Category | Native (`Score` / `Tok` / `Wall`) | `v2.1.4` Final (`Score` / `Tok` / `Wall`) |
| :--- | :--- | :---: | :---: |
| **`T1`** | High-Fan-In Shared Helper Impact | `100` / `175K` / `36s` | **`100` / `132K` / `22s`** (`-24.4%` tok, `-39%` time) |
| **`T2`** | Medium-Risk Core Resolver Blast Radius | `96` / `125K` / `32s` | **`100` / `163K` / `22s`** (`+4 pts`, `-31%` time) |
| **`T3`** | Natural-Language Auth Flow Discovery | `100` / `148K` / `33s` | **`100` / `315K` / `45s`** |
| **`T4`** | Natural-Language Async Queue/Retry | `100` / `155K` / `32s` | **`100` / `258K` / `39s`** |
| **`T5`** | Data-Flow / Request Guard Trace | `100` / `132K` / `26s` | **`100` / `193K` / `28s`** (test caller resolved) |
| **`T6`** | Cross-Repo Reuse & Duplicate Audit | `96` / `356K` / `68s` | **`100` / `418K` / `84s`** (`0` OS build-tag noise) |
| **Totals** | `6 Tasks` | `98.7` / **`1.09M`** / **`227s`** (`0` spills) | **`100.0`** / `1.48M` (`1.36x`) / `240s` (`+5.7%`, `8` spills, `0` errors) |

### Real Code-Edit Flow (`E1`-`E3`, Full `92/92` JS Test Suite)

| Task | Scope | Native (`Tests` / `Tok` / `Wall`) | `v2.1.4` Final (`Tests` / `Tok` / `Wall` / `Blocks`) |
| :--- | :--- | :---: | :---: |
| **`E1`** | Chart Formatter (`1 src + 1 test` Fast-Path) | `10/10` / `123K` / `25s` | **`10/10` / `305K` / `47s` / `0`** |
| **`E2`** | Tree Filter (`validate_plan` `2/2` `.js` + `.test.mjs`) | `9/9` / `166K` / `22s` | **`9/9` / `425K` / `69s` / `0`** |
| **`E3`** | Table Actions (`validate_plan` `2/2`, `:L`-suffix stripped) | `4/4` / `108K` / `24s` | **`4/4` / `394K` / `77s` / `0`** |
| **Totals** | Full JS Test Suite | **`92/92` / `0.40M` / `71s`** (`15` turns) | **`92/92` / `1.12M` (`2.82x`) / `193s` (`2.72x`) / `0` blocks** (`40` turns) |

### Adversarial Safety Gates (`G1` + `G2`: `9/9` Enforced Live)

- **`G1` (`5/5`, `368K` tok / `77s`)**: `PLAN_CRITIQUE_REQUIRED`, `HIGH_RISK_JUSTIFICATION_REQUIRED` (`56` dependents), `PLAN_TAMPERED` (`367e237887b6 -> 94a936018df8`), `PLAN_INCOMPLETE` (`2` pending items), and byte-for-byte `rollback` (`git diff` empty).
- **`G2` (`4/4`, `211K` tok / `53s`)**: `TEST_SAFETY_VIOLATION` (`NODE_ENV=production`), `VERIFICATION_EXIT_CODE_NONZERO` (`exit_code=1`, signature `error: test_alpha failed at`), `VERIFICATION_OUTPUT_FAILED` (`0 passed`, signature `zero_passed`), and `CIRCUIT_BREAKER_TRIPPED` (tripped cleanly at **`Total Failures: 3`** across `L10 -> L99`, resetting to `Ask_Revise` and releasing leases).

*For the latest `v2.2.1` live benchmark (`14/14` safety gates, parallel multi-agent `0` contention, `7.1 KB` compact schema, `1` spill across `T1`-`T6`, and long-running goal compaction recovery), see [docs/benchmarks-v2.2.1.md](benchmarks-v2.2.1.md).*

---

## Related Documentation

- [README](../README.md)
- [Usage Guide](usage.md)
- [Dashboard & 3 Code Graphs](dashboard.md)
- [Visual Assets & Image Prompts](images/IMAGE_PROMPTS.md)
