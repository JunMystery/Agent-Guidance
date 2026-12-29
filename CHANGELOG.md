# Changelog

All notable changes to Agent Guidance Rust MCP Server will be documented in this file.

## [2.2.4] - 2026-12-29

### Dashboard Remote ML Parity, HUD Mode Toggle & API Key Removal
- **Single-Port `:11998` ML Worker Status & Control (`src/ml/worker/{types,handlers,router,mod}.rs`)**: Enriched `/health` with real `model_loaded`, `engine`, `backend` (GPU device name), `embedding_precision`, and `reranker_precision`; mounted `/api/ml/models`, `/api/ml/apply`, `/api/ml/quick-score` (using direct non-proxying handlers so the server never self-proxies), and `POST /api/engine/refresh` on `:11998`.
- **Fast Cached Client Probe & Proxy (`src/client/{types,http}.rs`)**: Added `check_health_cached` (`1.5s` timeout, `5s` TTL, invalidated on config changes and refreshes) and pass-through JSON proxies (`proxy_ml_models`, `proxy_ml_apply`, `proxy_ml_quick_score`, `proxy_engine_refresh`).
- **Full Remote Dashboard Telemetry & `embed_queries` Logging (`src/dashboard/{router,ml_api,skills_api}.rs`, `src/context/search/mod.rs`, `src/mcp/tools/guidance_search.rs`)**: Wired live remote ML status, `uptime_seconds`, and `last_embed_time` into `/health`, proxied ML management/refresh in Remote mode without warming local ONNX weights, synced Skill Registry binary stats (`total_skills`, `vectors_dim`, `catalog_hash`, `tombstones_count`) from `:11998`, and logged semantic code and remote skill queries into `embed_queries`.
- **Instant HUD `Local | Remote` Toggle & Remote Controls (`src/dashboard_src/`)**: Added a segmented `Local | Remote` toggle with connection status dot in the top HUD Command Bar (1-click save with `auto_configure_ide: false`, synced with Settings & Server), unlocked remote model selection & Quick Test when connected to a `v2.2.4+` worker, added `Remote Offline` badges and `en`/`vi` i18n strings.
- **Complete API Key / Bearer Auth Removal (`src/dashboard_src/index.html`, `js/api.js`, `js/render/settingsView.js`, `src/dashboard/{config_api,router}.rs`, `src/ml/worker/router.rs`, `src/cli/{mod,setup_server}.rs`, `src/config/schema.rs`, `src/main.rs`)**: Removed Bearer API key fields, token generator/clear buttons, `window.prompt` dialogs, `--api-key` help text, `Authorization` CORS headers, CLI prompts, and Bearer auth enforcement for trusted LAN/VPN usage while keeping `ServerConfig.api_key` `#[serde(default, skip_serializing)]` so legacy `config.toml` files still parse cleanly. Retained Host DNS-rebinding, Origin CORS, and SSRF protections.
- **Audit Fixes & Docs Sync**: Fixed HUD `Local | Remote` first-click toggle sync when opening directly in Remote mode (`settingsView.js`, `health.js`, `main.js`), refreshed Skill Registry on live mode switch, invalidated remote health cache during/after remote model switches (`ml_api.rs`), updated Quick Test loading text for remote mode (`mlSettingsView.js`), and removed stale Bearer/API-key references across `README.md` and `docs/`.
- **`reusable` Hang & Lock-Contention Hotfix (`src/context/graph_rag/{reusability,reuse_guard_post,mod}.rs`, `src/mcp/tools/{context_graph,context}.rs`)**: Moved SIMD dot-product similarity checks ahead of allocations and disk reads, added `is_os_build_sibling_pair_cached` (same-dir `.go` check + per-run build-tag cache to stop millions of redundant file reads on large Go monorepos), capped query-matched clone scans at `400 x 2,500` prioritized vectors, and wired cooperative `ServerState.cancellation` checks so timed-out scans release the session lock immediately instead of blocking subsequent `approve_plan` / `authorize_edit` calls.

### Tests Added / Updated
- `src/ml/worker/tests.rs` (`test_worker_health_reports_status_fields_without_bearer_auth`).
- `src/client/http.rs` (`test_remote_embed_chunking_validation_rerank_proxy_and_cooldown`).
- `src/dashboard/router.rs` (`test_dashboard_api_allows_direct_request_without_bearer_auth`) and `src/dashboard/config_api.rs` (`test_config_mode_bind_and_ssrf_guards`).
- `src/config/tests.rs` (asserts `api_key` is omitted on serialization and legacy TOML still deserializes).
- `src/dashboard_src/tests/unit/domHealth.test.js` (Remote online/offline, toggle dot states, and active/`aria-pressed` sync) and `src/dashboard_src/tests/unit/mlSettings.test.js` (`canControlMlModels`).

## [2.2.3] - 2026-12-28

### Performance & Accuracy Fixes
- **Query-Scoped Semantic Clone Scan & Mutex-Guarded Pass-Through Filter (`src/context/graph_rag/reusability.rs`)**: Pre-normalized symbol vectors and metadata once before pairwise comparison, switched direct-call lookup to `HashMap<String, HashSet<String>>`, restricted queried clone scans to matching pairs (`O(K * N)` instead of `O(N^2)`), capped unfiltered/fallback scans at `MAX_UNFILTERED_CLONE_VECTORS = 1500` prioritized by `(is_shared, fan_in, file_path, name)`, and extended `is_thin_same_name_passthrough` with `has_lock_guard_marker` (`.lock(`, `.rlock(`, `.unlock(`, `.runlock(`, `defer `, `lock_guard`, `scoped_lock`) allowing `<= 6` body lines with zero control-flow keywords.
- **Line-Number-Immune Failing-Test Fingerprinting (`src/mcp/tools/gate_failure.rs`)**: Normalized `FAILED `, `--- FAIL: `, and `FAIL ` / `FAIL\t` test IDs through `normalize_diagnostic_line` in `extract_failing_tests` so `FAIL file:10` and `FAIL file:42` hash identically for circuit-breaker oscillation detection while preserving distinct `pytest` `::test` identifiers.
- **High-Cosine Cross-Encoder Rescue (`src/ml/llm_selector.rs`)**: Preserved `MIN_CE_PROBABILITY = 0.25` while adding a narrow rescue path (`raw_cosine >= 0.62 && ce_prob >= 0.12`) in `blend_ce_and_cosine` (rejecting non-finite `ce_prob` or non-finite `raw_cosine` on rescue) to recover valid matches scored conservatively by FP32 `bge-reranker-large`.
- **Negative-Regime Cross-Encoder Logit Calibration (`src/context/search/mod.rs`, `src/ml/llm_selector.rs`, `src/ml/worker/handlers.rs`)**: Added `compute_code_rerank_logit_shift` (shifts only when all finite logits are `< 0.0` with spread `>= 1.0`) and `compute_skill_rerank_logit_shift` (shifts only when `max_logit < 0.0`, `max_logit >= -4.5`, `max_logit - median_logit >= 3.5`, and top-candidate `raw_cosine >= 0.50`) so positive-logit Int8 scoring stays unchanged while FP32 `bge-reranker-large` recovers negative-regime rankings without leaking irrelevant maintenance queries.
- **Accurate GPU Provider Labels (`src/ml/embeddings/providers.rs`)**: Removed hardcoded `"(Int8 Quantized)"` suffix from `ExecutionProvider::name()` for DirectML and CUDA backends (`"Microsoft DirectML"`, `"NVIDIA CUDA"`).
- **Connection-Scoped Single-Session Fallback & Clearer `PRIORITY_REQUIRED` Hint (`src/mcp/state/sessions.rs`, `src/daemon/handler_dispatch.rs`, `src/mcp/state/gates.rs`)**: Added `SessionRegistry::resolve_unique_connection_session` so omitting `conversation_id` after `task_pipeline(conversation_id=...)` routes to the unique unlocked session on that `(conn_id, project_path)` without affecting multiplexed multi-agent pipes (`>= 2` unlocked sessions still return `None` and block with `PRIORITY_REQUIRED`, updated to remind callers to pass the same `conversation_id`).
- **`8 KB` Edge-List Output Cap (`src/mcp/tools/helpers.rs`, `context_graph.rs`, `context_symbols.rs`)**: Added `EDGE_LIST_MAX_BYTES = 8 * 1024` and applied it to `handle_callers`, `handle_callees`, and `handle_references` to prevent `limit=200` IDE spills while keeping `MULTI_ITEM_MAX_BYTES = 12 KB` and `SINGLE_READ_MAX_BYTES = 16 KB` unchanged.

### Tests Added
- `src/context/graph_rag/reusability.rs` (`test_mutex_guarded_passthrough_excluded_and_branching_kept`, `test_query_scoped_clone_scan_skips_unrelated_and_caps_unfiltered`).
- `src/mcp/tools/gate_failure.rs` (extended `test_fingerprint_extracts_distinct_tests_and_tracks_file_hash` for `FAIL file:line` normalization and `pytest` `::` distinction).
- `src/ml/llm_selector_tests.rs` (updated `blend_ce_and_cosine` boundary tests for the high-cosine rescue path and `NaN` guards; added `test_skill_rerank_logit_shift_preserves_int8_and_blocks_noise`).
- `src/context/search/search_tests.rs` (`test_code_rerank_logit_shift_guards_positive_and_noise`).
- `src/context/search/golden_eval_tests.rs` (aligned live skill rerank evaluation with `compute_skill_rerank_logit_shift`).
- `src/ml/embeddings/providers.rs` (`test_execution_provider_names_omit_quantization_label`).
- `src/mcp/state/sessions.rs` (`test_resolve_unique_connection_session_fallback_and_isolation`) and `src/daemon/handler.rs` (`test_handler_reuses_unique_unlocked_session_when_conversation_id_omitted`).
- `src/mcp/tools/helpers.rs` (`EDGE_LIST_MAX_BYTES == 8 * 1024`) and `src/mcp/tools_graph_tests.rs` (`test_edge_list_limit_200_capped_at_8kb`).

## [2.2.2] - 2026-12-28

### Multi-Agent Fan-Out Lease Handoff (`src/mcp/state/locks.rs`, `src/mcp/tools/gate_edit_*.rs`, `gate_approval.rs`)
- **Zero-Wait Parent-to-Child Auto-Lease Handoff (`locks.rs`, `gate_edit_single.rs`, `gate_edit_batch.rs`, `gate_approval.rs`)**: Tracked `auto_approved: bool` on `LeaseEntry` and added `acquire_file_lease_with_options` (keeping `acquire_file_lease`, `evaluate_single_file_auth_with_db`, and `handle_batch_authorize` backward-compatible). Leases created by parent `approve_plan` (`auto_approved = true`) hand off immediately to matching delegated children (`parent_conversation_id`) with zero wait, while explicit parent `authorize_edit` upgrades leases to `auto_approved = false` (never downgraded by repeated `approve_plan`). Unrelated sessions, child-vs-child collisions, and explicit parent leases continue to enforce `CONCURRENT_EDIT_CONFLICT`, and `PARENT_PLAN_NOT_APPROVED` stays strictly enforced.

### Compaction Recovery Accuracy & Compact Resume (`src/mcp/tools/continuity.rs`, `continuity_sessions.rs`)
- **Disk Checklist Sync on `save` / `handoff` (`continuity.rs`)**: Calls `verify_and_sync_plan_from_disk` before persisting or writing `.agent-context/handoff.md` so `Pending Items` counts match checked `[x]` items and appended `## Discovered Follow-ups` on disk (attaching a non-fatal warning if the disk artifact is missing or tampered).
- **Compact Zero-Trust Resume Summary on `load` (`continuity_sessions.rs`)**: Keeps `apply_zero_trust_reset` (`plan_approved = false`) intact while appending a concise `## Resume Summary` block containing plan artifact path, 12-char lock hash, pending items (capped at 8 lines with overflow count), deduplicated target files (capped at 10), and a 1-turn `approve_plan` resume hint.

### Zero-Schema-Overhead Parameter Aliases & `subgraph_bundle` Spill Guard (`src/mcp/tools/context.rs`, `context_bundle.rs`)
- **Implicit `symbol` / `target_symbol` Fallback (`context.rs`)**: Falls back to trimmed `symbol` or `target_symbol` when `query` is omitted or blank across `project_context` operations (`callers`, `callees`, `references`, `blast_radius`, `data_flow`, `subgraph_bundle`, `search`, `navigate`, etc.) without editing `src/mcp/router/tools.rs` (`tools/list` schema remains `7,118` bytes).
- **`subgraph_bundle` `8 KB` Cap (`context_bundle.rs`)**: Added `SUBGRAPH_BUNDLE_MAX_BYTES = 8 * 1024` (strictly below `MULTI_ITEM_MAX_BYTES = 12 KB`) to stay safely under the host IDE's inline ceiling even after micro-rule banners are appended, preserving valid UTF-8 boundaries, closed markdown fences, and authorization footers.

### Test Integrity & Clone Filter Accuracy (`src/mcp/tools/gate_verification.rs`, `src/context/graph_rag/`)
- **Single-Pass Regex `count_skip_directives` (`gate_verification.rs`)**: Replaced overlapping substring counting with one compiled `Regex` so `test.skip(...)`, `it.skip(...)`, `describe.skip(...)`, `t.Skip(...)`/`Skipf`/`SkipNow`, `@pytest.mark.skip`, `@unittest.skip`, `#[ignore]`, and `xit`/`xdescribe`/`xtest` each count as `1` (reporting `0 -> 1` instead of `0 -> 2` while preserving `TEST_INTEGRITY_VIOLATION` enforcement).
- **Closure-Wrapped Pass-Through Clone Filter (`reusability.rs`, `reuse_guard_post.rs`)**: Added shared `is_thin_same_name_passthrough` (with per-run file line caching, `<= 10` total lines, `<= 6` body lines, and no control-flow keywords) to exclude same-name wrapper methods delegating via closure callbacks (e.g. `exec(func(c) { return c.Method(...) })`) or thin `<= 3`-line calls from semantic clone warnings, while keeping real multi-line duplicates and OS build-tag sibling separation intact.

### Remote Zero-ML Client & Wildcard Dashboard CORS (`src/ml/`, `src/config/watcher.rs`, `src/dashboard/`)
- **Zero-ML Remote Client Invariant (`ml/embeddings/gpu.rs`, `cache.rs`, `cross_encoder/mod.rs`, `ml/mod.rs`, `config/watcher.rs`)**: Guarded `eager_vram_warmup()` with `server.is_remote()` and `AGENT_GUIDANCE_DISABLE_ML` so daemons started in remote mode never preload local ONNX weights; added serialized `unload_local_ml_models()` called by `ConfigWatcher` on live switch/reload to `mode = "remote"` to release cached embedding, cross-encoder, passage, and code model memory.
- **Wildcard Remote Dashboard CORS & LAN/VPN Access (`dashboard/mod.rs`, `dashboard/router.rs`, `ml/worker/router.rs`)**: Tracked the actual listener bind via `active_dashboard_bind()` and allowed same-origin remote browser requests when bound to `0.0.0.0` / `::`. Reused shared `is_lan_or_vpn_ip` to allow passwordless access from private LAN/VPN IPs (loopback, RFC1918, link-local, RFC 6598 CGNAT/Tailscale, IPv6 ULA/link-local, IPv4-mapped IPv6) on both Remote Dashboard (`11997`) and ML Worker (`11998`), while keeping Bearer auth enforced for public IPs and DNS-rebinding/cross-origin requests rejected with `403`.

### Tests Added
- `src/ml/embeddings/gpu.rs` (`test_should_skip_eager_warmup_for_remote_and_disable_env`) and `src/ml/embeddings/cache.rs` (`test_unload_local_ml_models_is_idempotent`).
- `src/dashboard/router.rs` (`test_wildcard_bind_remote_cors_and_loopback_dns_rebinding`, `test_is_lan_or_vpn_ip_and_bearer_auth_gating`) and `src/ml/worker/tests.rs` (`test_worker_requires_bearer_auth_skips_lan_vpn_and_enforces_public`).
- `src/mcp/state/locks.rs` (`test_auto_approved_parent_lease_handoff_and_explicit_lock_protection`) and `src/mcp/state/sessions.rs` (`test_approve_plan_auto_lease_hands_off_immediately_to_delegated_children`).
- `src/mcp/tools_session_tests.rs` (synced `handoff` pending count `3` + compact Zero-Trust `load` resume summary).
- `src/mcp/tools_context_tests.rs` (`test_project_context_implicit_symbol_and_target_symbol_aliases`).
- `src/mcp/tools_bundle_tests.rs` (`test_subgraph_bundle_capped_at_8kb_preserving_utf8_fences_and_footer`).
- `src/mcp/tools/gate_verification.rs` (`test_count_skip_directives_no_double_counting` + exact `(0 -> 1)` assertion).
- `src/context/graph_rag/reusability.rs` (`test_closure_wrapped_passthrough_excluded_but_real_duplicate_kept`).

## [2.2.1] - 2026-12-28

### Multi-Agent Session Isolation & Plan Delegation (`src/mcp/state/sessions.rs`, `src/daemon/`, `src/mcp/tools/pipeline.rs`)
- **In-Memory `SessionRegistry` (`sessions.rs`, `state/mod.rs`, `state/types.rs`, `state/gates.rs`, `continuity_sessions.rs`)**: Isolated live daemon session state by `(session_id, canonical_project_key)` (Windows case-insensitive folding, bounded at `MAX_LIVE_SESSIONS = 128` with LRU eviction of unlocked entries) so interleaved requests across parallel agents and projects never clobber `priority_gate_passed`, `plan_approved`, workflow stage, or file leases. Persists touched sessions and releases leases only when zero active connections remain on `finalize_connection`; cold disk loads retain Zero-Trust reset.
- **Per-Session Daemon Dispatch (`daemon/handler.rs`, `daemon/handler_dispatch.rs`)**: Tracked per-connection `conn_id`, `default_session_id`, `workspace_roots`, `client_name`, and `touched_sessions`, resolving each request directly to its `(session_id, project_path)` slot (including routing explicit `session_continuity(operation="switch")` directly into the target slot so the previous session stays intact) and rejecting invalid `conversation_id` values with `-32602`.
- **Parent Plan Delegation (`pipeline.rs`)**: Added optional `parent_conversation_id` allowing parallel edit subagents on the same canonical project to inherit `plan_approved` from a live approved non-fast-path parent (`delegated_from_parent`), while still enforcing child `authorize_edit`, `CONCURRENT_EDIT_CONFLICT` file leases, hub risk, snapshots, and `pass_verification`. Unapproved, fast-path, missing, or cross-project parents are blocked with `PARENT_PLAN_NOT_APPROVED`.

### Compact `tools/list` Schema, Crisp Rule 2 Boundary & Micro-Rules v7 (`src/mcp/router/tools.rs`, `src/config/schema.rs`, `AGENTS.md`, `docs/`)
- **Schema Compaction (`router/tools.rs`)**: Trimmed `tools/list` metadata from `~16,334` bytes to **`7,118` bytes (`~1,780` tokens)** while keeping runtime Rust handlers compatible and exposing `conversation_id` on all 6 tools, `parent_conversation_id` on `task_pipeline`, and `verification_command`, `expected_output_keyword`, and `auto_advance` on `workflow_gate`.
- **Hybrid Native-vs-MCP Rule 2 & Micro-Rules v7 (`config/schema.rs`, `pipeline_fast_path.rs`, `AGENTS.md`, `GEMINI.md`, `CLAUDE.md`, mirror rules & docs)**: Defined a clear boundary where Native `read_file`/`rg` handles known-path/line reads (including docs, configs, logs, and pre-edit reads) and exact literal search, while MCP `project_context` handles semantic discovery (`search`, `graph_rag`, `navigate`), impact/graph/reuse queries, and `symbols` outlines on large files (`> 400L`). Decoupled `authorize_edit` from MCP reads (keeping legacy read handlers intact), bumped `CURRENT_SCHEMA_VERSION` from `6` to `7` with automatic v6 -> v7 upgrades preserving `custom` rules, and synced `GEMINI.md`, `CLAUDE.md`, `.cursor/rules/agent-guidance.mdc`, `.github/copilot-instructions.md`, `.agents/skills/agent-guidance/SKILL.md`, `.claude/skills/agent-guidance/SKILL.md`, and reference docs.

### Round-Trip Reductions (`src/mcp/tools/`)
- **Inline Auto-Skill Loading (`pipeline.rs`)**: When Auto Skill Selection is ON, `task_pipeline` inline-loads up to 2 high-confidence or explicitly mentioned skills (`>= 0.75`) and always clears `pending_skill_proposals` even on `0` hits (no `SKILL_AUTO_SELECT:` follow-up round-trip required). Manual `SKILL_PROPOSAL` flow remains unchanged when toggled OFF.
- **Inline Verification Contract & Safe Auto-Advance (`guidance_verify.rs`, `gate_verification.rs`, `gate_stage.rs`)**: Extracted shared `register_verification_contract` so `workflow_gate(action="pass_verification")` accepts optional `verification_command` + `expected_output_keyword` inline under the same `TEST_SAFETY_VIOLATION` guard. When `auto_advance` is true (default), `plan_approved=true`, all checklist + follow-up items are complete, and zero post-edit safety blockers remain, `pass_verification` auto-advances to `Proposal` and releases session leases; explicit `advance(target_stage="Proposal")` remains idempotent.

### Output Spill Caps & Top-20 Fan-In Defaults (`src/mcp/tools/`)
- **Tighter Byte Caps (`helpers.rs`, `context_graph.rs`)**: Lowered `MULTI_ITEM_MAX_BYTES` from `20 KB` to **`12 KB`** and `SINGLE_READ_MAX_BYTES` from `32 KB` to **`16 KB`**, applying the `12 KB` cap to `reusable` and `graph_rag` while preserving UTF-8 boundaries, closing open code fences, and keeping authorization footers intact.
- **Default Top-20 Fan-In Summaries (`context_graph.rs`, `context_symbols.rs`)**: Lowered default `limit` on `callers`, `callees`, and `references` to `20` (clamped `1..=200`) and added a 1-line unique-file and top-5 directory overflow summary when results exceed `limit`.

### Graph Accuracy Fixes (`src/context/`)
- **Segment-Based Layer Inference (`graph_rag/community.rs`)**: Matched community layer keywords against normalized directory segments and extension-stripped filename stem tokens so `.html`, `.xml`, `.yml`, and `.toml` files no longer trigger false `Machine Learning / Vector` classifications.
- **Direct Pass-Through Clone Exclusion (`graph_rag/reusability.rs`)**: Excluded same-name symbol pairs connected by a direct `calls` edge from semantic clone alerts.
- **Go `>= 2`-Method Implicit Interface Inference (`indexer/cross_edges_dispatch.rs`)**: Added `infer_go_implicit_interfaces` (tagged `category = "inferred"`, `confidence = 0.85`) matching Go `>= 2`-method interfaces by method name and parameter arity (handling grouped parameters, brace-depth block scanning, normalized receiver parents, and `kind == "type"` interface signatures) while excluding single-method interfaces and ubiquitous pairs (`Open`/`Close`, `Read`/`Write`, `Get`/`Set`, `Start`/`Stop`).

### Full Remote GPU ML Offload (`src/ml/worker/`, `src/client/`, `src/context/`, `src/mcp/`)
- **Worker Endpoints (`worker/types.rs`, `worker/handlers.rs`, `worker/router.rs`)**: Added `model_id` on `EmbedResponse`, `embedding_model`/`reranker_model` on `HealthResponse`, and `POST /api/rerank` (`MAX_RERANK_CANDIDATES = 256`, skipping non-ASCII queries cleanly with `skipped: true` when `!ce.is_multilingual()`).
- **Thin Client Offload (`client/types.rs`, `client/http.rs`, `embedder.rs`, `jit_sync.rs`, `helpers.rs`, `context_search.rs`, `search/mod.rs`, `learnings/`, `guidance_reindex.rs`)**: Added `embed_texts` (chunk size `64`, length/dim/finite float validation) and `rerank` (`<= 256`) with a `15s` outage cooldown (propagating `401`/`403` directly without cooldown). Remote mode never acquires local `ml_queue()`, skips local `[ml]` ONNX overrides in `resolve_lookup_version()`, and routes embedder, JIT sync, search, reranking, batched learnings dedup/matching, and reindex status through the remote worker.

### Tests Added & Updated
- `src/mcp/router_tests.rs` (`test_tools_list_schema_is_compact_and_exposes_v221_fields`), `src/mcp/state/sessions.rs` (`SessionRegistry` isolation/eviction/finalize, 5 parallel workers, cross-project `PARENT_PLAN_NOT_APPROVED`, `CONCURRENT_EDIT_CONFLICT`, `-32602` invalid ID).
- `src/mcp/tools/micro_rules.rs` (v6 -> v7 upgrade + custom preservation), `src/mcp/tools/pipeline.rs` (auto-skill ON inline load, 0-hit proposal clear, OFF `SKILL_PROPOSAL`), `src/mcp/tools/gate_verification.rs` (`test_inline_verify_safety_block_and_safe_auto_advance`).
- `src/mcp/tools/helpers.rs` (`12 KB` / `16 KB` constants), `src/mcp/tools_graph_tests.rs` (`test_callers_and_references_default_top_20_with_summary`), `src/context/graph_rag/community.rs`, `src/context/graph_rag/reusability.rs`, `src/context/indexer/cross_edges_dispatch.rs` (`test_go_implicit_interface_inference_arity_and_generic_filters`).
- `src/ml/worker/tests.rs` (`test_worker_embed_and_rerank_validation`), `src/client/http.rs` (ephemeral `tiny_http` mock worker verifying `/api/embed` chunking & validation, `/api/rerank` Bearer auth & non-ASCII skip, `401` propagation without cooldown, and `500` outage cooldown).
- Reconciled legacy cap/behavior assertions in `tools_context_cluster_tests.rs`, `tools_context_tests.rs`, `tools_gate_batch_tests.rs`, `tools_guidance_tests.rs`, and `tools_read_tests.rs`.

### Notes
- Benchmark report and charts remain the measured `v2.2.0` baseline (`docs/benchmarks-v2.2.0.md`); live `v2.2.1` multi-agent benchmarks will be collected after reloading the `v2.2.1` daemon.

## [2.2.0] - 2026-12-27

### Engineering Discipline Rules & `Edge Cases & Failure Modes` Plan Gate (`src/catalog/`, `src/config/`, `src/mcp/`, `AGENTS.md`)
- **Three New Engineering Disciplines (`rules.rs`, `config/schema.rs`, `micro_rules.rs`, `AGENTS.md`)**: Added explicit anti-over-engineering guidance (smallest complete change / YAGNI — reuse existing abstractions first, never invent speculative wrappers/traits/config knobs for a single caller), preserved `Critical Challenge / Trade-offs`, and added 5-group function edge-case reasoning (empty/null/bounds, error/partial-failure/rollback, idempotency/concurrency/ordering, state/caller contracts, encoding/path/platform) across `plan`/`build`/`fix`/`review` phase rules. Bumped micro-rules `CURRENT_SCHEMA_VERSION` from `5` to `6` with automatic v5 -> v6 upgrade, synced `GEMINI.md` and `CLAUDE.md` via `--sync-rules`, and aligned `.cursor/rules/agent-guidance.mdc`, `.github/copilot-instructions.md`, `.agents/skills/agent-guidance/SKILL.md`, and `.claude/skills/agent-guidance/SKILL.md`.
- **Lightweight Source-Code Plan Gate (`gate_plan_checklist.rs`, `gate_approval.rs`)**: Added `has_edge_cases_section` and `plan_touches_source_code` (reusing `is_exempt_from_loc_limit` and `is_test_file_path`) so `validate_plan` / `approve_plan` enforce non-placeholder `## Edge Cases & Failure Modes` under `PLAN_CRITIQUE_REQUIRED` when a plan touches source code while automatically exempting docs/config/test-only plans.

### 2-Model Int8 ONNX ML Architecture (`src/ml/`)
- **Default 2-Model Switch (`embeddings/model.rs`, `quantized.rs`, `candle_bert.rs`, `cross_encoder/onnx.rs`, `candle.rs`, `src/ml/mod.rs`)**: Migrated defaults to **`jinaai/jina-embeddings-v2-base-code`** (`onnx/model_quantized.onnx`, 768-dim, `Mean` pooling, `PromptStyle::None`, ~162 MB) and **`Xenova/bge-reranker-base`** (`onnx/model_int8.onnx`, ~279 MB), supporting opt-in FP16/FP32 overrides via `AGENT_GUIDANCE_EMBEDDING_HF_REPO`, `AGENT_GUIDANCE_EMBEDDING_ONNX_FILE`, `AGENT_GUIDANCE_RERANKER_HF_REPO`, and `AGENT_GUIDANCE_RERANKER_ONNX_FILE`. Kept offline fallback to cached `Snowflake/snowflake-arctic-embed-s` and `cross-encoder/ms-marco-MiniLM-L-6-v2` (restricting Candle BERT FP32 fallback strictly to legacy BERT models, never JinaBERT/ALiBi or XLM-RoBERTa). Updated `download_models` to print an actionable `--setup-runtime` hint when ONNX Runtime is absent.
- **Dimension-Safe Precomputed Skill Catalog (`precomputed.rs`, `precomputed_gen.rs`, `cache.rs`, `gpu.rs`, `precomputed_vectors.bin`, `precomputed_manifest.json`)**: Added `is_manifest_model_compatible_for` / `load_precomputed_cache_for_model` / `load_precomputed_map_for_model` so a legacy 384-dim Arctic fallback never loads the 768-dim Jina precomputed matrix; guarded `--reindex-skills` against overwriting `precomputed_vectors.bin` with a fallback model; replaced hardcoded `384` dimension with dynamic `DEFAULT_EMBEDDING_DIM` (`768`); and regenerated **`623/623` 768-dim skill vectors** (`1,913,864` bytes) via real `jina-embeddings-v2-base-code` Int8 ONNX.

### Retrieval Data & Ranking Upgrades (`src/context/`)
- **`doc_comment` AST Extraction & `symbols_fts` Migration (`db/schema/core.rs`, `ast/types.rs`, `ast/walker.rs`, `db/storage.rs`, `indexer/batch.rs`, `indexer/parsers.rs`)**: Added `doc_comment TEXT` to `symbols` with automatic drop/recreate/rebuild migration from legacy 3-column `symbols_fts` to 4-column `(name, kind, signature, doc_comment)` plus synced triggers; extracted cleaned doc comments (`<= 400` chars) across Rust (`///`/`//!`/`/** */`), JS/TS/Java/C#/C++ (`/** */`/`///`), Python docstrings, and Go leading `//` blocks.
- **Enriched Symbol Passages & Stale Vector Purge (`indexer/embedder.rs`, `db/vectors/mod.rs`, `db/vectors/queries.rs`)**: Added `split_identifier_words` (acronym-aware `HTTPServer` -> `http server`, `parseJSONData` -> `parse json data`), `format_symbol_passage_enriched` (split identifier terms + `doc_comment` + top-5 callee leaf names via `get_top_callees_for_symbols`), and `purge_stale_model_vectors` (invoked only after active model inference succeeds, with `EXISTS` short-circuit for zero steady-state writes).
- **Channel RRF Weights, Dynamic Chunk Threshold & Top-20 Code Reranking (`search/mod.rs`, `search/token_expand.rs`, `db/mod.rs`)**: Applied per-channel RRF boosts (`symbol_fts: 1.3`, `symbol_vector: 1.2`, `content_fts: 0.9`, `content_vector: 0.65`), dynamic chunk cosine threshold (`0.42` default -> `0.55` for `> 8`-word queries), expanded conversational stop-words, and top-20 non-exact NL code reranking via `try_cached_cross_encoder()` (0.65 sigmoid CE + 0.35 normalized RRF; clean fallback to RRF when offline).
- **Golden Eval Set (`src/context/search/golden_eval_tests.rs`)**: Added 36 EN-to-Code queries and 15 representative 623-skill queries with an offline FTS5/RRF non-regression floor test and an ignored live 2-model evaluation test reporting `Recall@5`, `MRR@10`, and cosine/logit percentiles.

### Token Caps, Skill Slicing & Schema Hygiene (`src/mcp/`, `src/catalog/`, `src/ml/`, `src/config/`)
- **Multi-Item `20 KB` Byte Cap & `32 KB` Minified Guard (`helpers.rs`, `context_read_cluster.rs`, `context_read.rs`, `context_bundle.rs`, `context_graph.rs`, `context_symbols.rs`, `context_dataflow.rs`)**: Exposed UTF-8-safe `truncate_bytes_safe` and added `cap_output_bytes_preserving_footer` (auto-closing open code fences and preserving `authorize=true` footers). Applied `20 KB` caps to multi-item outputs (`cluster_read` with pre-check skeletonizing overflow, `subgraph_bundle`, `callers`, `callees`, `blast_radius`, `references`, `data_flow`) while keeping `400L`/`800L` line caps on single reads with a `32 KB` minified guard.
- **Tighter Skill Slicing (`slicing.rs`, `skills.rs`, `worker/handlers.rs`)**: Lowered `SLICE_TOKEN_BUDGET` from `2400` to `800`, added `truncate_markdown_to_token_budget`, closed the `<= 5`-section and oversized-first-section bypasses, added a `2,400`-token per-call cap in `select_skills` (listing skipped overflow skills and pointing to `guidance(operation="get")` without `task`), and synced `slice_sections_neural` in the remote ML worker.
- **Schema & Rule Hygiene (`router/tools.rs`, `config/schema.rs`, `micro_rules.rs`, `AGENTS.md`)**: Removed legacy aliases `cluster_read`/`read_and_authorize` from the advertised `project_context` `inputSchema` enum (keeping runtime handlers), clarified `view_mode="full"` remains bounded by read caps, documented mandatory `exit_code` and `justification` on `workflow_gate`, and updated Rule 2 (MCP-first with literal grep/non-edit read carve-out) and Rule 6 (mandatory `exit_code`).

### Graph Honesty & Subsystem-Aware Clone Thresholds (`src/context/`, `src/mcp/`)
- **Subsystem Clone Thresholds & Visibility (`leiden.rs`, `reusability.rs`, `reuse_guard_post.rs`)**: Exposed `extract_macro_subsystem` and switched clone scanning to `clone_similarity_threshold` (`0.95` cross-subsystem, `0.90` same-subsystem, `0.88` same directory or `shared/`, `>= 0.92` for types) directly from `file_path`; added Go (uppercase) and Python (no leading `_`) visibility checks in `reusability.rs`.
- **Dynamic Dispatch & Coverage Labels (`subgraph_bundle.rs`, `context_graph.rs`, `context_symbols.rs`, `context_lsp.rs`, `context_dataflow.rs`, `dataflow_walker.rs`)**: Included `dynamic_dispatch` edges in `subgraph_bundle` (direct calls sorted first; dispatch capped in `compute_blast_radius`), added `Coverage` lines (`ast_only`, `fts_scan`, `lsp_verified`) across graph/reference/data-flow responses, and changed the non-parameter/alias/field fallback label in `dataflow_walker.rs` from `"direct_param"` to `"expr"`.

### Goal Resilience & Safety Gate Hardening (`src/mcp/`, `src/context/quality/`, `src/context/ast/`)
- **Append-Only `## Discovered Follow-ups` (`state/types.rs`, `state/types_tracking.rs`, `gate_plan_checklist.rs`, `gate_approval.rs`)**: Added `#[serde(default)] pub followup_checklist` excluded from the original SHA-256 plan hash; adding new follow-ups and checking them `[x]` is permitted, deleting/rewording recorded follow-ups triggers `PLAN_TAMPERED`, and unchecked follow-ups still block `PLAN_INCOMPLETE`.
- **Synced `max_distinct_failures = 5` & Mandatory `exit_code` (`quality/config.rs`, `state/gates.rs`, `gate_verification.rs`)**: Added `max_distinct_failures` (default `5`, clamped `1..20`) synced across both `set_stage("Fix")` and `record_verification_failure` while keeping repeated/oscillating loops at `3`; required integer `exit_code` when `verification_command` is registered (`VERIFICATION_EXIT_CODE_MISSING`).
- **Test Integrity & Exact Allow Tag (`gate_verification.rs`, `test_safety.rs`)**: Added `check_test_integrity_against_snapshots` blocking newly added skip/ignore directives (`#[ignore]`, `.skip(`, `xit(`, `xdescribe(`, `xtest(`, `@pytest.mark.skip`, `t.Skip`) without `justification >= 10` chars (`TEST_INTEGRITY_VIOLATION`, plus soft advisory when assertion count drops to `0`), and restricted `analyze_verification_command` allowlist bypass strictly to `verify-command-prod-target` / `verify_command_prod_target`.

### Dynamic 4-Bucket Telemetry & Supply-Chain Hygiene (`src/dashboard/`, `src/cli/`, `packaging/`, `scripts/`, `.github/`)
- **Zero-Schema-Change 4-Bucket Telemetry (`stats_query.rs`, `cli/mod.rs`)**: Classified historical and live `tool_calls` + `dashboard_daily_rollups` into `workflow_gate`, `context_read`, and `skill_load`, and printed static `schema_meta` bytes/tokens from `get_tools_list()` in `--stats`.
- **Fail-Closed Checksums, Opt-In Self-Signing & Pinned Actions (`packaging/npm/lib/runner.js`, `scripts/install.{sh,ps1}`, `scripts/sign-binary.ps1`, `scripts/sync-version.py`, `.github/workflows/`)**: Switched `runner.js` to fail-closed `verifySha256` with `cargo install --tag v2.2.0`, pinned `v2.2.0` across installers/README/`docs/installation.md` via `sync-version.py`, replaced Smart App Control `"Off"` advice in `install.ps1`, gated Windows self-signed certificate creation behind `-SelfSign` (adding `-RequireSigned` and matching `sign-binary.sh` unsigned warning + checksum behavior), and pinned all GitHub Actions in `ci.yml` and `release.yml` to 40-char commit SHAs.
- **Benchmark Provenance Docs (`README.md`, `docs/case-studies.md`, `docs/reference/mcp-surface.md`)**: Labeled existing benchmark metrics explicitly as **`v2.1.4` measured baseline** (explaining full-file baseline scope, local-only raw transcripts, and explicit Go interface assertions vs implicit duck-typing) without fabricating `v2.2.0` subagent benchmark numbers.

### Dashboard ML Model Selector, Tradeoff Warnings & Quick Scoring (`src/ml/presets.rs`, `src/dashboard/ml_api.rs`, `src/dashboard_src/`)
- **Global `[ml]` Config & Verified Preset Catalog (`config/schema.rs`, `config/store.rs`, `ml/presets.rs`)**: Added `GlobalMlConfig` (`#[serde(default)]`) and a single-source-of-truth preset catalog covering 5 embedding presets (`minilm-l6-int8` 22 MB to `jina-code-fp32` 612 MB) and 6 reranker presets (`minilm-l6-ce-int8` 22 MB to `bge-large-fp32` 2136 MB with `onnx/model.onnx_data`), plus custom Hugging Face (`owner/model`) and local `.onnx`/directory paths.
- **Live Hot-Swap Engine (`ml/embeddings/cache.rs`, `ml/cross_encoder/mod.rs`, `ml/embeddings/code_model.rs`)**: Migrated `MODEL` and `CE` slots from immutable `OnceLock` to `RwLock<ModelSlot<Arc<...>>>` with `reload_cached_*` and `swap_cached_*` so new models are downloaded, loaded, and smoke-tested before persisting `config.toml` and swapping atomically (keeping the previous model active on error, clearing `PASSAGE_CACHE`, `GPU_SKILL_MATRIX`, and `CODE_MODEL_CACHE` on success).
- **Dashboard API & `#settings` UI (`dashboard/ml_api.rs`, `dashboard/router.rs`, `dashboard_src/js/render/mlSettingsView.js`, `index.html`, `components.css`)**: Added `GET /api/ml/models`, `POST /api/ml/apply` (409 concurrency lock, background download/load/swap polling), and `POST /api/ml/quick-score` (5-case local micro-benchmark returning `overall_score` 0–100, Top-1 hits, and latency ms). Added curated Quality/Speed/Memory bars, tradeoff warnings, env-override notices, and Remote mode guards.
- **Audit Fixes**: Resolved repo-aware ONNX filenames when only HF repo is overridden and added external `.onnx_data` download support (`src/ml/mod.rs`, `model.rs`, `onnx.rs`); enforced strict exact-file ONNX matching (`find_hf_onnx_files_in_repo_exact` / `strict_preferred`), env-isolated strict validation (`config_*_onnx_file_opt`), and configured-HF-over-legacy-dir startup precedence; made non-default post-swap warmup non-blocking (`ag-ml-post-swap-warmup`) and cleared stale Quick Test results + refreshed health panel on completion; restored instant `precomputed_vectors.bin` fast-path in `warmup_cache()`; reported precision-aware `/health` engine labels (`ort-int8` / `ort-fp16` / `ort-fp32`); fixed `bge-m3` options (`Cls` + `PromptStyle::None`); extended `split_identifier_words` for digit-to-letter boundaries (`v2Base` -> `v2 base`); triggered `purge_stale_model_vectors` on full cache hits; extended `scripts/sync-version.py` for `README.md` badge alt-text and `docs/installation.md` pin label; and synced `docs/` (`dashboard.md`, `ARCHITECTURE.md`, `installation.md`, `auto-skill-discovery.md`, `multi-ide.md`, `getting-started.md`, `development.md`, `usage.md`, `case-studies.md`) to `v2.2.0` while keeping `v2.1.4` measured baseline charts explicitly labeled.

### Tests Added
- `src/ml/presets.rs` (catalog integrity, repo/file validation), `src/dashboard/ml_api.rs` (validation, scoring math, concurrency flag), `src/ml/embeddings/quantized_tests.rs` (`bge-m3`, `GlobalMlConfig` TOML round-trip, strict missing-path rollback), `src/ml/cross_encoder/tests.rs` (`BAAI/bge-reranker-base` ONNX inference), `src/context/indexer/embedder_tests.rs` (`v2Base` / `oauth2Token` / `http2`), `src/dashboard_src/tests/unit/mlSettings.test.js`, plus:
- `src/context/search/golden_eval_tests.rs` (36 EN-to-Code + 15 skill Golden Eval Set), `db_tests.rs` (`test_legacy_symbols_fts_migrates_to_doc_comment_and_indexes_docs`), `embedder_tests.rs` (`split_identifier_words`, `format_symbol_passage_enriched`, `purge_stale_model_vectors`), `precomputed.rs` (768-dim Jina manifest rejection on legacy Arctic fallback), `cross_encoder/tests.rs` (default `Xenova/bge-reranker-base` constants), `embeddings_tests.rs` (`test_bge_hf_autoload_skipped_and_jina_arctic_model_alignment`), `tools_gate_tests.rs` (`test_validate_plan_edge_cases_required_for_code_and_exempt_for_docs`), `helpers.rs` (`byte_cap_tests`), `skills_tests.rs` (`test_select_skills_enforces_total_2400_token_budget`), `gate_verification.rs` (`test_pass_verification_requires_exit_code_and_checks_test_integrity`, `test_distinct_failures_trip_at_five_not_three`), `stats_query.rs` (`test_token_bucket_classification_and_rollup_aggregation`), `tools_session_tests.rs` (`test_compaction_recovery_preserves_append_only_followups_to_proposal`), `tools_test_safety_tests.rs` (exact allow-tag assertions), `micro_rules.rs` (v4 -> v5 -> v6 migration), and `packaging/npm/test/runner.test.js` (`verifySha256` fail-closed tests).

## [2.1.4] - 2026-12-27

### Benchmark-Driven Graph, Recall & Signal Accuracy Fixes (`src/context/`, `src/mcp/`)
- **Cross-Language & Builtin Edge Hygiene (`cross_edges.rs`, `cross_edges_dataflow.rs`)**: Added `language_family`/`families_compatible` checks (grouping JS/TS and C/C++ families) and Go/Python builtin guards in `resolve_call_target`, stopping builtins such as Go `append` from linking into unrelated JS/TS test files; replaced `.or_else(|| targets.first())` in `cross_edges_dataflow.rs` with strict `matches_callee_id` segment matching so multi-call lines never attribute arguments to sibling callees. *(Run `project_context(operation="reindex")` on existing repos to clear stale edges.)*
- **Exact-First Data-Flow & Scoped Filtering (`context_dataflow.rs`, `context.rs`)**: Prioritized exact symbol/variable/parameter matching before substring `LIKE` fallback (labeled explicitly when triggered) and added optional `relative_path` scoping.
- **Callers / Callees / Blast Radius Honesty (`context_graph.rs`)**: Excluded file-level `edge_type = 'contains'` edges across `callers`, `callees`, and `blast_radius`, reported both **unique caller/callee symbols** and **typed non-contains edges** (reflecting `symbol_edges` `UNIQUE(source_id, target_id, edge_type)` deduplication; risk scoring stays on unique symbols), added configurable `limit` (default `50`, max `200`), and printed `(Showing X of Y)` headers when truncated.
- **References Recall, Dedup & Word Boundaries (`context_symbols.rs`)**: Over-fetched FTS chunks (`150`), scanned every matching line per chunk instead of breaking on the first match, skipped synthetic continuation lines, enforced identifier word boundaries and exact-case preference for mixed-case symbols, deduplicated `(path, line)`, ranked code files above CSS/HTML/Markdown noise, and added configurable `limit` (default `50`, max `200`) with `(Showing X of Y)` headers.
- **Subgraph Bundle Omitted-Edge Summary (`subgraph_bundle.rs`, `context_bundle.rs`)**: Kept lean snippet budgets (`5` callers / `8` callees) while adding compact name/file/line summaries for up to `20` extra 1-hop callers and dependencies without snippets.
- **Query-Scoped `reusable` & Scoped `tree` (`reusability.rs`, `graph_rag/mod.rs`, `context.rs`)**: Added `analyze_project_reusability_for_query` (preserving `analyze_project_reusability` as the global wrapper) to filter/rank tables by query tokens with an explicit global fallback notice on zero matches; honored `relative_path` in `project_context(operation="tree")` inside workspace boundaries.
- **Phase Fidelity, Read-Only Skill Noise & Cluster Line Numbers (`pipeline_fast_path.rs`, `pipeline.rs`, `context_read_cluster.rs`)**: Honored explicit `phase="plan"` strictly (keeping keyword inference for omitted `phase`), added conservative `is_read_only_inspection_task` suppression for noisy `SKILL_AUTO_SELECT` hints on pure read-only queries with no mentioned skills or action/security verbs, and defaulted `cluster_read` `line_numbers` to `true` (opt-out via `false`).

### Edit Flow, Safety Gates, Watcher Lifecycle & Final Read/Graph Precision (`src/mcp/`, `src/context/`)
- **Fast-Path `1 code + 1 paired test` (`gate_edit.rs`, `pipeline_fast_path.rs`)**: Separated prod code from test files using `is_test_file_path` so Fast-Path allows up to `1` code file, `1` paired test file, and `3` doc/config files while keeping High-Risk Hub blocking, snapshots, `TEST_SAFETY_VIOLATION`, and `pass_verification` enforced.
- **Circuit Breaker Ceiling & Diagnostics (`gate_failure.rs`, `gate_verification.rs`)**: Lowered the total consecutive verification failure ceiling from `max_attempts * 2` (`6`) to `max_attempts` (`3`), extended diagnostic/failing-test parsing (`Error:`, `ERR_ASSERTION`, `not ok `, `✖ `, `panic:`, `fatal error:`, `failed:`), and prevented `exit_code=0` keyword misses from recording `exit_code:0`.
- **Plan Auto-Discovery (`gate_plan_parser.rs`)**: Added extra target headings (`affected files`, `files to update`, `files to edit`, `planned changes`, `file changes`, `edit plan`), added `mjs`/`cjs`/`mts`/`cts` to `KNOWN_EXTS`, and stripped `:L10-L40` / `:10:5` / `(lines ...)` suffixes inside backticks.
- **Windows Watcher Idle Handle Release (`watcher.rs`)**: Added `last_touched_secs` and `WATCHER_IDLE_TTL` (`120s`, configurable via `AGENT_GUIDANCE_WATCHER_IDLE_SECS`) so idle file watchers exit and release directory handles on Windows.
- **Clone Filters & Post-Edit `model_version` Isolation (`reusability.rs`, `reuse_guard_post.rs`)**: Shared OS build-tag sibling (`*_unix`/`*_windows`, `//go:build`) and handler-vs-header-helper filters, raised cosine threshold to `0.92` for broad queries (`>= 2` tokens) and concrete types, displayed `Showing 10 of N clone pair(s)`, replaced `shared/<HandleName>` recommendations, and filtered `reuse_guard_post.rs` vector scans by `sv.model_version`.
- **Receiver Call Edges, Recall & Fallback Polish (`cross_edges.rs`, `context_symbols.rs`, `context_lsp.rs`, `dataflow_walker.rs`, `query.rs`, `context_graph.rs`, `pipeline_fast_path.rs`)**: Added lightweight per-file receiver/field/constructor type hints for Tier-4 chained calls (`m.field.Method(...)`), removed the continuation-chunk skip in `references` (over-fetch `200`), prioritized exact-case `definition` matches, preserved full `field_access` selectors (`<= 64` chars) in `data_flow`, added `search_symbols_relaxed` + FTS chunk fallback in `graph_rag(local)`, added symbol hints when `blast_radius` omits `query`, and broadened `is_read_only_inspection_task` for pure discovery questions (still blocking action/security/audit/test verbs).

### Final Polish, Doodle Logo & README Rewrite (`src/mcp/`, `src/context/`, `docs/`)
- **Uppercase `ERROR:` Fingerprinting (`gate_failure.rs`)**: Switched `starts_with("Error:") || starts_with("error:")` to `lower.starts_with("error:")` so all-caps stderr errors retain normalized diagnostic text (verified live as `error: test_alpha failed at`).
- **Read-Only Missing-File Clarity (`context_read_cluster.rs`)**: Hoisted `authorize_requested`/`is_auth_op` before the read loop so non-existent paths in read-only `cluster_read` return `[NOT FOUND]` instead of `[NEW FILE - Pending Creation]`.
- **Go Method Receiver Ownership (`ast/walker.rs`)**: Extracted receiver type names (stripping pointers, generics, and package prefixes) for Go `method_declaration` into `AstSymbol.parent_symbol`, enabling Tier-4 receiver call resolution (`TestJWTMiddleware -> Wrap`).
- **Post-Edit Concrete-Class Noise Guard (`reuse_guard_post.rs`)**: Required explicit abstraction markers (`trait`/`interface`/`abstract`/`Base*`) or `>= 2` implementors in `build_dir_bases`, eliminating false-positive sibling warnings from concrete UI components extended once.
- **Turn-1 Auto Fast-Path Guard (`pipeline_fast_path.rs`)**: Added `bug`, `bugs`, `commit`, `push`, `tag`, `release`, `benchmark`, `ci`, and `cd` to `major_verbs` so tasks pairing `"update docs"` with engineering work do not auto-activate Fast-Path (while keeping `"Fix typo in README.md"` working).
- **Doodle Sketch Branding, Anonymized History & Native-vs-`v2.1.4` Docs (`docs/images/`, `README.md`, `docs/case-studies.md`, `CHANGELOG.md`)**: Replaced `docs/images/logo.png` and multi-size `docs/images/logo.ico` (`16`/`32`/`48`/`64`/`256`) with a matching doodle-sketch compass/graph emblem, removed 10 legacy `bench-*.png` files, generated 3 clean `2x` DPR comparison charts (`bench-read-comparison.png`, `bench-edit-comparison.png`, `bench-safety-gates.png`), rewrote `README.md` around explicit **What You Trade vs. What You Gain** positioning, and anonymized a legacy service name in historical `CHANGELOG.md` notes.

### Known Limits (Out of Scope)
- Go structural interface satisfaction still reports `0` implementors without full type checking.
- Host IDE `/swarm` worker sandboxes block MCP servers; use standard MCP-enabled subagents for supervised runs.
- Parallel agents editing the same directory share per-project `workflow_gate` session state; use separate clones or sequential turns.
- Broad natural-language `search` queries can rank chunk vectors noisily compared to exact symbol lookups or `graph_rag`.

## [2.1.3] - 2026-12-27

### ML Pipeline Audit Fixes, Strict Cross-Encoder & Catalog Cleanup (`src/ml/`, `src/catalog/`, `src/context/`, `skills/`)
- **`model_id` Isolation & Ragged-Dimension Validation (`gpu.rs`, `cache.rs`, `search.rs`, `embeddings_tests.rs`)**: Added `model_id` isolation and ragged-dimension checks on `PassageCache` and `GpuSkillMatrix` (with `gpu_matrix_matches`), preventing cross-model scoring on unchanged catalogs; switched `partial_cmp` sorts to `total_cmp` across `search.rs`, `llm_selector.rs`, `worker/state.rs`, and `worker/handlers.rs`.
- **Strict Cross-Encoder Blending & Word-Boundary Scoring (`llm_selector.rs`, `worker/state.rs`, `worker/handlers.rs`)**: Applied shared strict `blend_ce_and_cosine` (`0.7 * ce_prob + 0.3 * raw_cosine`, rejecting `< 0.25` unless exact skill mention) across local `LLMSelector` and remote ML worker; fixed word-boundary boosts in `keyword_fallback` and `worker/state.rs`; added remote candidate over-fetch and compatibility filtering.
- **Alias, Fusion & Vector-Cache Hardening (`context_search.rs`, `embedder.rs`, `reusability.rs`, `db/schema/`)**: Added alias auto-learn guard (`top_raw_vector_score >= 0.65` or strong lexical hit), overlapping symbol/chunk RRF fusion, `InvalidateOnDrop` vector-cache invalidation on partial/error exits, `sv.model_version` filtering in `reusability.rs`, `model_version` SQLite indexes, and single model lookup in `context_search.rs`.
- **Compiler, Atomic Persistence & Embedded Skill Cache (`compiler.rs`, `compactor.rs`, `precomputed.rs`, `catalog/store.rs`, `cache.rs`, `skill_analytics.rs`)**: Added `refresh_for_model_switch`, zero-vector rejection, `cached_model()` reuse, and `SkillsManifest.model` in `compiler.rs`; length validation in `compactor.rs`; shared fallible `atomic_write_bytes_result` (cleaning `.tmp` files on write/rename failure); `OnceLock`-backed `load_embedded_skills()` with dynamic tombstone filtering; batched `embed_batch` with `bg_embed_queue()` in `cache.rs`; one-time schema initialization in `skill_analytics.rs`; and async log flush before `top_skills` assertions in `skills_tests.rs`.
- **Skill Catalog Cleanup (`skills/`, `src/ml/precomputed_*`)**: Removed 6 deprecated/historical skills (`abuse-case-cheat-sheet`, `access-control-cheat-sheet`, `claude-devfleet`, `continuous-learning`, `tls-cipher-string-cheat-sheet`, `transport-layer-protection-cheat-sheet`) and rebuilt `precomputed_vectors.bin` + `precomputed_manifest.json` (`623/623`).

### Workflow Gate Hardening & Single Plan-Approval Path (`src/mcp/`)
- **Single Plan-Approval Path (`gate_approval.rs`, `gate_stage.rs`, `pipeline*.rs`, `state/approval_phrases.rs`)**: Consolidated plan approval exclusively into `workflow_gate(action="approve_plan")`, removing duplicated inline approval paths and fragile phrase heuristics while preserving Q&A rejection, negation revocation, and shared `is_approval_message`.
- **Plan Validation, Fast-Path & Session Boundary Guards (`gate.rs`, `gate_edit*.rs`, `gate_plan_parser.rs`, `continuity_sessions.rs`, `router/mod.rs`, `state/*`)**: Added `workflow_gate(action="validate_plan")`, Fast-Path boundary and revocation guards, rollback quota/state/DB-sync fixes, `release_project_leases`, `preserve_active_plan` scoping for continuation tasks, Windows path and sentinel fixes, zero-trust load/switch workspace sanitization, and aligned `structuredContent.status`.

### OOP Inheritance, Cross-Edge Integrity & Simplified Reuse Guard (`src/context/`, `src/mcp/`, `AGENTS.md`)
- **Schema & Scoped Trait/Dispatch Resolution (`db/schema/{core,graph}.rs`, `db/storage.rs`, `indexer/{batch,cross_edges*,import_resolver,parsers,resolver}.rs`)**: Added backward-compatible `origin_file` (`symbol_edges` + index) and `is_abstract` (`symbols`) migrations, scoped trait/implementor resolution (same file -> explicit import -> unambiguous same directory), and cleaned incoming `origin_file` edges on reindex.
- **Polyglot AST Trait/Mixin Upgrades (`ast/{trait_walker,trait_walker_clike,polyglot_traits,polyglot,walker,walker_clike}.rs`)**: Added Go grouped/generic assertions, C++ pure-virtual `TraitSpec` detection, PHP class-body `use Trait;`, Ruby mixins, multiline Kotlin/Dart headers, and Tier-1 `NOISE_SUPERTYPES` filtering.
- **Advisory-by-Default Reuse Guard (`graph_rag/{reuse_guard,reuse_guard_post,reusability}.rs`, `quality/config.rs`, `gate_edit_single.rs`, `gate_stage.rs`, rule files)**: Removed the bilingual NLP justification evaluator (`reuse_guard_eval.rs`) and defaulted `[workflow] require_reuse_justification` to `false` (emitting non-blocking `REUSE_ABSTRACTION_REMINDER`; opt-in `true` checks inspected candidate files only). Synced protocol rules, IDE templates, `docs/reference/mcp-surface.md`, and `docs/usage.md`.

### CI/Release Parity, Zero-Panic & Cohesion Splits (`.github/`, `src/cli/`, `src/context/`, `src/mcp/`, `src/daemon/`)
- **CI & Release Gate Parity (`.github/workflows/ci.yml`, `.github/workflows/release.yml`)**: Removed `AGENTS.md` and `GEMINI.md` from `paths-ignore`, upgraded CI and release `test-gate` to run `cargo clippy --all-targets -- -D warnings`, `cargo test --tests` (all unit + 28 integration tests), `--sync-rules --check --project .`, and `--check --project .` (CI Linux), and added a blocking `security-audit` (`rustsec/audit-check@v2`, `checks: write`) job.
- **RustSec Dependency Remediation & Cross-OS CI Fixes (`Cargo.toml`, `Cargo.lock`, `.cargo/audit.toml`, `.github/workflows/`, `src/daemon/`, `src/mcp/tools_gate_tests.rs`)**: Upgraded `rusqlite` to `0.41.1` (dropping unused `bundled-full` to remove `chrono`, `csv`, `time`, and `jiff`; migrating 14 `usize` `FromSql`/`ToSql` query sites to `i64`), `serde_json` to `1.0.157`, `url` to `2.5.9`, `webpki-roots` to `1.0.12`, `tokio` to `1.54.2`, `pin-project-lite` to `0.2.19`, and `serde*` to `1.0.230`; added explicit `rust-version = "1.89"` (`CONTRIBUTING.md` synced); added `.cargo/audit.toml` + CI `ignore` for 5 unmaintained upstream transitive warnings; upgraded GitHub Actions to `checkout@v7`, `setup-node@v7` (`node-version: '24.x'`), and `action-gh-release@v3`; fixed Linux clippy lints in `spawn.rs`, `server.rs`, and `tray_linux.rs`; and canonicalized Windows temp paths in `test_pass4_revoked_batch_router_zerotrust_verify_inline_tests_and_deferred_cross`.
- **ML Score Calibration, 4 More Cohesion Splits & Doc Count Sync (`llm_selector.rs`, `guidance_search_stages.rs`, `reuse_guard_classify.rs`, `context_read_slice.rs`, `types_tracking.rs`, `setup_runtime_archive.rs`, `docs/`)**: Added smooth `calibrate_keyword_score` saturation inside `(0.70, 0.98)` to eliminate fake `1.000` ties on keyword-fallback results, fell through to strict `keyword_fallback` when Cross-Encoder candidates fail the `0.65` cutoff (fixing JWT polite-request recall), switched `guidance_search_stages.rs` merge sort to `total_cmp`, split all 4 remaining `>550L` production files (`reuse_guard.rs`, `context_read.rs`, `state/types.rs`, `cli/setup_runtime.rs`) so every production file is `<= 545L`, and synced live documentation from `629` to `623` skills.
- **Quality CLI Hygiene, Zero-Panic & Top-3 Cohesion Splits (`src/cli/check.rs`, `src/context/exclusion.rs`, `src/mcp/tools/`, `src/daemon/`)**: Filtered `[exclusions] ignore_dirs` (default `skills/`) via `effective_arch_ignore_dirs()`/`is_ignored_arch_path()` in `run_quality_check` (reducing repo soft advisories from `379` to `232`, `0` blockers) with `[rel]` prefixes; replaced `parts.last().unwrap()` in `exclusion.rs`; and split `gate_plan_parser.rs` -> `gate_plan_checklist.rs`, `gate_approval.rs` -> `gate_verification.rs`, and `daemon/handler.rs` `handle_mcp_lines` (`99L`) -> `daemon/handler_dispatch.rs` with full re-exports preserved.

### Regression Tests
- **ML & Catalog**: `embeddings_tests.rs` (`model_id` mismatch & ragged-vector checks), `compiler.rs` (`test_assemble_final_catalog_rejects_missing_and_dim_mismatch`, `test_refresh_for_model_switch_reselects_all_skills`), `compactor.rs` (`test_compaction_rejects_mismatched_skill_and_vector_counts`), `embedder_tests.rs` (`test_invalidate_on_drop_clears_cache_even_on_early_return`), `worker/tests.rs` (`test_worker_word_boundary_boost_and_raw_score_preserved`), `store.rs` (`test_load_embedded_skills_cached_and_filters_tombstones`), plus updates in `llm_selector_tests.rs` and `search_tests.rs`.
- **Workflow, Session & Plan Safety**: `tools_gate_tests.rs` (`test_audit_fixes_inline_bypasses_validate_plan_verification_and_pipeline_lifecycle`, `test_pass1_fast_path_guards_preserve_plan_and_fix_breaker`, `test_pass2_tracking_structured_status_rollback_and_session_boundary`, `test_pass3_skill_pending_mixed_fast_path_approve_header_and_upgrade_guards`, `test_pass4_revoked_batch_router_zerotrust_verify_inline_tests_and_deferred_cross`, `test_pass5_advance_revokes_fast_path_validate_guard_rollback_quota_and_negation`, `test_reuse_abstraction_hardening_gate_and_anti_bypass`), `tools_session_tests.rs` (`test_load_and_switch_sanitize_out_of_workspace_plan_artifact`, `test_release_project_leases_only_clears_target_project`), and `gate_plan_parser.rs` (`test_verify_and_sync_plan_resolves_relative_path_against_project`).
- **OOP/Reuse & Quality CLI**: `dispatch_tests.rs` (`test_dispatch_cross_file_rust_go_csharp_implementors`, `test_dispatch_extended_oop_inheritance_tier1_and_tier2`, `test_dispatch_generics_metaclasses_primary_ctor_dart3_and_comments`, `test_dispatch_same_file_and_generic_impl_no_method_self_edge`, `test_dispatch_scopes_same_named_classes_to_source_file`, `test_dispatch_scoping_origin_reindex_and_polyglot_upgrades`), `reuse_guard_tests.rs` (7 unit tests covering classifier precision, role dedup, inspected-candidate checks, cross-domain roles, and comment-scoped post-edit advisories), `reusability.rs` (`test_reusability_fan_in_excludes_implements_trait_and_uses_is_abstract`), and `check.rs` (`test_run_quality_check_skips_ignored_skills_dir`).

## [2.1.2] - 2026-12-26

### Stale-Index & Incremental Sync Hardening (`src/context/`, `src/mcp/`)
- **Batched Dirty-File Sync & Scoped 1-Hop Cross-Edge Resolution (`indexer/mod.rs`, `cross_edges.rs`, `db/storage.rs`, `invalidator.rs`)**: Batched `sync_dirty_files` into a single `BatchTxGuard` transaction via `index_specific_files`, added `get_incoming_edge_files` (`idx_edges_target` range scan) and `resolve_scoped_cross_edges` so edits touching `<= 32` affected files refresh incoming/outgoing edges synchronously without full-repo disk rescans, and deferred high-fan-in hubs (`> 32`) to the coalesced background worker (`deferred_full_cross_edges`). Added per-file `indexed_paths` tracking, guarded `files_deleted` increments to previously indexed entries, and invalidated `ProjectSnapshot` (`invalidate_snapshot`) on targeted sync while preserving LSP `didClose` notifications for deleted files.
- **Millisecond `mtime`/`indexed_at` & Content-Hash Dirty Detection (`indexer/mod.rs`, `db/storage.rs`, `invalidator.rs`)**: Switched `files.modified_at` and `files.indexed_at` to millisecond precision (`file_mtime_ms`) and added `content_hash` comparison in `is_file_dirty_with_db` for indexable files (`<= 100 KB`), eliminating same-second, same-byte-length stale-index blind spots and avoiding re-read loops on oversized (`> 100 KB`) files.
- **Authorized-File Freshness & Rollback DB Sync (`mcp/tools/context.rs`, `mcp/tools/gate_approval.rs`)**: Unified `drain_dirty_files`, active `authorized_files`, `modified_files`, and explicit query targets into one batched `sync_dirty_files` pass per `project_context` call (preventing premature dirty-queue loss before disk writes and evicting `ast_cache` entries), and triggered `sync_dirty_files` inside `handle_rollback` so restored snapshots update `code_graph.db` immediately.
- **Priority Vector Embedding for Recently Edited Files (`db/vectors/queries.rs`, `indexer/embedder.rs`, `watcher.rs`)**: Added `ORDER BY COALESCE(f.indexed_at, 0) DESC, COALESCE(f.modified_at, 0) DESC` to unembedded symbol/chunk queries, added `get_*_without_vectors_for_files` + `embed_priority_files_for_project`, and upgraded `BG_REFRESH_IN_FLIGHT` to coalesce `priority_files` and deferred full cross-edge passes.

### Workflow Gate Hardening: Failure-Fingerprinted Circuit Breaker & Hash-Locked Plan Checklist (`src/mcp/`)
- **Failure-Fingerprinted Circuit Breaker (`gate_failure.rs`, `state/types.rs`, `state/gates.rs`, `gate_approval.rs`, `continuity_sessions.rs`)**: Fingerprints verification failures using line/column/duration/hex-immune test identifiers (Rust, pytest, Jest/Vitest, Go) and compiler error codes (`error[E...]`, `error TS...`) with Windows/POSIX slash normalization and word-boundary `0 passed` checks; tracks per-session `failure_signature_counts` (capped at 32) and tracked workspace file SHA-256 hashes to trip `CIRCUIT_BREAKER_TRIPPED` at `max_fix_attempts` on both identical retries and `A -> B -> A` ping-pong loops (with 3-state file-change diagnostics and shared `trip_circuit_breaker` / `clear_failure_tracking` resets).
- **File-Backed SHA-256 Hash-Locked Plan Checklist (`gate_plan_parser.rs`, `gate_approval.rs`, `gate_stage.rs`, `router/tools.rs`)**: Locks a Unicode-normalized SHA-256 digest of ordered checklist items on `approve_plan` (`[Lock: <12-char>]`), blocks exit with `PLAN_TAMPERED` if approved items are deleted, reworded, reordered, or the plan file is removed (while allowing prose edits outside the checklist), syncs disk checkboxes two-way with positional duplicate-item support and `[x] -> [ ]` uncheck detection, and treats the disk file as the single source of truth (`completed_items` ignored when a disk plan artifact is tracked; tightened to exact or unique `>= 4`-char match for in-memory checklists).

### Regression Tests
- Added isolated temp-directory tests in `invalidator_tests.rs`, `embedder_tests.rs`, and `tools_context_tests.rs` covering same-length content-hash invalidation, scoped cross-edge preservation, `ProjectSnapshot` invalidation, high-fan-in deferral, oversized/excluded guards, post-drain authorized-file freshness, rollback DB re-sync, and priority-file recency embedding.
- Added unit and integration regression tests in `gate_failure.rs`, `gate_plan_parser.rs`, and `tools_gate_tests.rs` covering shifting line numbers, Windows/POSIX path normalization, `0 passed` word boundaries, `A -> B -> A` ping-pong loops, 3-state file diagnostics, `PLAN_TAMPERED`, `[x] -> [ ]` uncheck re-blocking, Vietnamese/duplicate positional sync, and disk-truth/wildcard guards.

### Build Hygiene, Repository Cleanup & Community Standards (`Cargo.toml`, `docs/`, `.github/`)
- **Zero-Warning Build & Doc Cleanup (`Cargo.toml`, `src/mcp/state/locks.rs`, `src/ml/embeddings/gpu.rs`)**: Disabled default `esaxx_fast` C++ feature on `tokenizers` (`default-features = false, features = ["onig"]`) eliminating MSVC `LNK4098` CRT warnings, and fixed rustdoc link warnings so `cargo check --all-targets`, `cargo clippy --all-targets -- -D warnings`, and tests build with zero warnings.
- **Repository Hygiene & Dead-Link Cleanup**: Removed 19 obsolete/redundant files (stale root `implementation_plan.md`, orphan `src/mcp/config/rules_tests.rs`, deprecated upstream IDE setup guides, archived proposals, and redundant uninstall scripts) and re-linked `README.md`, `docs/README.md`, `docs/development.md`, and `docs/reference/repo-map-for-agents.md`.
- **GitHub Community Standards Upgrade (`SECURITY.md`, `CODE_OF_CONDUCT.md`, `CONTRIBUTING.md`, `.github/`)**: Enabled GitHub Private Vulnerability Reporting, removed dead `contact@junmystery.com` references from community policies, updated `SECURITY.md` (`AGENT_GUIDANCE_API_KEY` and `--fingerprint` provenance), updated `CONTRIBUTING.md` (`Rust 1.85+`, fixed `#documentation-index` anchor, aligned CI commands), removed missing `triage` label and decorative emojis from issue/PR templates, and synced supported IDE lists.
- **Dependency Security Remediation & Release Notes CI Fix (`Cargo.toml`, `src/daemon/tray_linux.rs`, `src/dashboard_src/`, `.github/workflows/`)**: Upgraded `rustls` to `0.23.49`, upgraded `candle-core`/`candle-nn`/`candle-transformers` to `0.11` (pulling `zip` `9.x`, resolving `CVE-2026-115905` and `CVE-2026-115906`), aligned `tokenizers` to `0.23` (`fancy-regex`), migrated Linux tray from `ksni 0.2` (`dbus`/`atty`) to pure-Rust `ksni 0.3` (`zbus`), removed `vitest` by standardizing `rulesApi.test.js` on `node:test`, defaulted HTML dashboard graph pulse animations to OFF across all 3 graph views, dropped `libdbus-1-dev` from CI and `CONTRIBUTING.md`, added dashboard tests to CI, and added a dedicated `prepare-release` job in `release.yml` extracting exact `CHANGELOG.md` notes once instead of repeating `generate_release_notes` across matrix legs.

## [2.1.1] - 2026-12-24

### Plan Critique, Completion Persistence & Self-Repair Gates (`src/mcp/`, `src/context/quality/`)
- **Plan Critique & Cross-Feature Impact Gate (`gate_plan_parser.rs`, `gate_approval.rs`, `config.rs`)**: Added `analyze_plan_content` / `analyze_plan_artifact` to parse EN/VI critique (`Critical Challenge / Trade-offs`, `Phản biện`) and cross-feature impact (`Cross-Feature Impact`, `Ảnh hưởng liên quan`) sections with non-empty content outside code fences, plus markdown task checklists (excluding `Out of Scope` / `Non-Goals` / `Rollback` sections). When a plan artifact exists and `[workflow] require_plan_critique` is enabled (default `true`), `approve_plan` blocks with `PLAN_CRITIQUE_REQUIRED` if either section is missing.
- **End-to-End Plan Completion Gate (`gate_stage.rs`, `gate.rs`, `router/tools.rs`, `state/types.rs`)**: Added `PlanChecklistItem` and `#[serde(default)]` session fields (`plan_artifact_path`, `plan_checklist`, `impacted_related_files`), automatic disk checkbox sync (`sync_checklist_from_disk`), optional `completed_items` parameter on `workflow_gate`, and `PLAN_INCOMPLETE` blocking when exiting to `Proposal`/`Review` while approved checklist items remain unchecked (configurable via `[workflow] require_plan_completion`, default `true`). Added checkpoint persistence on `PLAN_INCOMPLETE` block and `Pending Plan Items` display in `handle_check`.
- **Automated Related-File Sync & Self-Repair Directives (`impact.rs`, `gate_edit_single.rs`, `gate_edit.rs`, `gate_edit_batch.rs`, `gate_approval.rs`)**: Exposed `dependent_files` on `RiskAssessment` (`count >= 1`), collected dependents and co-change files (limit 3, confidence >= 0.5) into `impacted_related_files` (auto-pruned as files are authorized/modified), surfaced `Related Files to Inspect / Keep in Sync` on `authorize_edit`, added `Impacted Related Files Review` on passing `pass_verification`, and added `Self-Repair Directive` on verification failure.

### Micro Rules v3, Phase Rules & Agent Protocol Sync (`src/config/schema.rs`, `src/catalog/rules.rs`, `AGENTS.md`)
- **Micro Rules v3 (`CURRENT_SCHEMA_VERSION = 3`)**: Upgraded default micro rules for `task_pipeline`, `project_context`, `workflow_gate`, `guidance`, and `session_continuity` to guide upfront critical challenge, cross-feature impact reasoning, full-checklist completion without premature stopping, and self-repair of failing related files; added automatic v2 -> v3 migration in `upgrade_legacy_rule` (including `session_continuity`) while preserving `custom` rules.
- **Phase-Aware Pipeline Rules & Protocol Sync**: Updated `get_phase_rules` across `context`, `plan`, `build`, `fix`, `test`, `review`, and fallback `_`; synced `AGENTS.md`, `GEMINI.md`, `CLAUDE.md`, `.cursor/rules/agent-guidance.mdc`, `.github/copilot-instructions.md`, `.agents/skills/agent-guidance/SKILL.md`, and `.claude/skills/agent-guidance/SKILL.md`.

### Audit Fixes (`src/cli/mod.rs`, `src/mcp/tools_arch_tests.rs`, `docs/`)
- **CLI Flag Precedence Fix**: Moved `--sync-rules` dispatch ahead of `--check` in `src/cli/mod.rs` so `agent-guidance --sync-rules --check --project .` runs protocol rule drift checking instead of being shadowed by quality `--check`.
- **Code & Test Hygiene**: Extracted `format_checklist_note` in `gate_approval.rs`, fixed `clippy::type-complexity` in `src/mcp/tools_arch_tests.rs`, removed unused `auto_discover_plan_paths`, isolated test fixtures from historical root `implementation_plan.md`, and updated `docs/reference/mcp-surface.md`, `docs/usage.md`, and `README.md`.

## [2.1.0] - 2026-12-20

### MCP Protocol, Concurrency & State Hardening (`src/daemon/`, `src/mcp/`, `src/config/`)
- **MCP `2025-11-25`, Embedded Prompts & `structuredContent` (`src/mcp/router/`, `src/mcp/tools/mod.rs`)**: Added `prompts/list` and `prompts/get` backed by cached `commands/*.toml` workflow templates (path-traversal guards + strict `-32602` argument validation); added `structuredContent` on tool responses (including `can_call_tool` rejections and expanded blocked/error header detection); removed no-op `resources/subscribe`, `resources/unsubscribe`, and `logging/setLevel` stubs; blocked embedded `/` in `standards://skill/{name}` URIs.
- **Concurrent Cancellation & Bounded Frame Queue (`src/daemon/handler.rs`, `src/daemon/server.rs`, `src/daemon/spawn.rs`)**: Capped queued stdin frames at `MAX_PENDING_LINES = 64` (returning `-32000` overload error), required matching `params.requestId` on `notifications/cancelled`, retained timed-out/`write_failed` workers with bounded disconnect draining, released leases via `last_session_id` outside the lock, flushed async usage logs on daemon shutdown and CLI exit, and fixed PowerShell/WMI quote escaping.
- **Per-File Edit Leases & Workflow Gate Separation (`src/mcp/state/`, `src/mcp/tools/`)**: Added TTL in-process per-file edit leases (`CONCURRENT_EDIT_CONFLICT`) with Windows casing/`\\?\` normalization and `Ask_Revise` release; separated `authorized_files` from `modified_files`; added strict integer `exit_code` verification on `pass_verification`; centralized stage parsing via `WorkflowStage::parse`/`as_str()`; cached `effective_max_fix_attempts()` by `(path, mtime, len)`; validated `relative_path` on `invalidate`/`sync_file`; bounded `RECORDED_CO_CHANGES` and `PROJECT_RULES_CACHE` (cap 64 with eviction); deduplicated background `reindex` with `catch_unwind`.
- **Async Usage Logger & Safer Config/Upgrade (`src/mcp/db/logger.rs`, `src/mcp/config/upgrade.rs`, `src/mcp/fingerprint.rs`, `src/config/`)**: Switched telemetry logging to a bounded async channel with scoped `TransactionBehavior::Immediate`, `(PathBuf, Connection)` cache checks, and `saturating_sub` prune guards; added rollback on binary copy failure, zip/tar zip-slip validation, and exe-path-scoped process termination in `--upgrade`; replaced hand-rolled SHA-256 in `fingerprint.rs` with streaming `sha2::Sha256`; added warnings on invalid `config.toml`/project rules and switched `--set-server` to `load_config()?`.

### Vector Engine, Indexing & ML Performance (`src/context/`, `src/ml/`)
- **Modular Vector Engine with AVX2+FMA & SQ8 (`src/context/db/vectors/{mod,simd,cache,queries}.rs`)**: Split `vectors.rs` into cohesive submodules with zero-copy blob reads, memoized `canonical_db_path`, `prepare_cached`, AVX2+FMA dot similarity with 4-way portable fallback, contiguous SQ8 quantization filtering non-finite (`NaN`/`±Inf`) values safely, and batched vector invalidation.
- **Indexed Range Deletes, `LIKE` Escaping & Coalesced Watcher (`src/context/indexer/`, `src/context/db/`, `src/context/watcher.rs`, `src/context/graph_rag/`)**: Replaced `LIKE` edge deletes with indexed half-open `BINARY` range deletes (`>= '{rel}::' AND < '{rel}:;'`) and `prepare_cached`; unified shared `escape_like_literal` and `PHASE2_BIND_CHUNK_SIZE`; enabled `PRAGMA auto_vacuum = INCREMENTAL`; coalesced per-project background watcher refreshes; filtered ignored directories (`[exclusions] ignore_dirs`) in GraphRAG/Mermaid diagrams; added `[workflow] max_fix_attempts` (clamped `1..=10`).
- **Configurable Reranker Length (`src/ml/cross_encoder/`)**: Lowered default cross-encoder `max_length` from `512` to `256` with shared `AGENT_GUIDANCE_RERANKER_MAX_LEN` parsing/clamping (`[32, 512]`).

### New CLI Commands & Hardened Installers (`src/cli/`, `scripts/`, `packaging/`, `.github/workflows/release.yml`)
- **CI, Benchmark & Rules Sync CLIs (`src/cli/{check,benchmark,sync_rules}.rs`, `src/cli/mod.rs`, `src/cli/cleanup.rs`, `src/main.rs`)**: Added `--check [--strict]` (project-adaptive AST quality & test-safety CI guard), `--benchmark` (FTS5 latency & SQLite fragmentation propagating query/PRAGMA errors), and `--sync-rules [--check]` (atomic `AGENTS.md` → `GEMINI.md` / `CLAUDE.md` header sync); unified strict CLI flag parsing; switched `--cleanup` to `get_db_path()`; removed undocumented `--generate-passage-cache` alias.
- **Installer & Release Security**: Made `scripts/install.ps1` and `scripts/install.sh` fail closed on missing/invalid `.sha256` (explicit `-SkipChecksum` / `--skip-checksum` override), removed `--api-key` from OS service command lines (user env var on Windows, `0600` `server.env`/`plist` on Unix), changed Windows task to `/rl limited`, replaced Homebrew `sha256 :no_check` with an automated `update-homebrew` release workflow job, supported prerelease semver in `scripts/sync-version.py`, and removed hardcoded `E:\Windows Kits` paths from `build.rs`.

### Dashboard Security, API Hardening & Cleanup (`src/dashboard/`, `src/dashboard_src/`, `docs/`)
- **DNS-Rebinding, SSRF & Rule Validation (`src/dashboard/`)**: Added strict `is_loopback_host` / `host_matches_configured_bind` checks (403 on mismatched `Host` even without `Origin`), static asset path validation, security headers (`nosniff`, `DENY`, `no-referrer`), sanitized 500 errors, case-insensitive HTTP/HTTPS origin matching and SSRF guards in `/api/config/test` (HTTP 502 on failure), per-key rule merge with `source`/`schema_version` tracking and `CORE_TOOLS` validation, and isolated project-scoped rollup stats.
- **Frontend & Dead-Code Cleanup (`src/dashboard_src/`, `src/`, `docs/`)**: Removed dead `dirBrowser.js` / `/api/dirs*` modal, ~576 lines of dead CSS, 51 unused i18n keys (102 EN/VI entries), stray `__init__.py`/`playwright.config.js`, and duplicate `escapeHtml` helpers; fixed stale `candle-bert`/`rust-candle` fallbacks; added `domHealth.test.js`; removed/test-gated dead Rust code and stale `#[allow(dead_code)]` attributes across the repo (down to 3 intentionally kept).

### Test Suite Consolidation & Speedup
- **726 → 324 Rust Tests (-55.4%) & Faster Runs**: Deleted trivial/duplicate/zero-assertion/flaky tests, merged repetitive DB/temp-repo/state fixtures into cohesive tests, moved all test suites off live repos/DBs, gated slow/host-bound tests (`test_skill_proposal_precision_and_recall_end_to_end`, `test_tray_thread_creation`, `test_spawn_background_auto_warmup_activates_models`) behind `#[ignore]`, and compacted `daemon::lifecycle` timers—cutting full run time from `110.60s` to `36.34s` (`mcp::` `74.90s → 6.13s`, `daemon::` `4.12s → 0.75s`) with 0 clippy warnings and 27/27 JS unit tests passing.

## [2.0.8] - 2026-12-19

### Auto Skill Selection & Dashboard `#rules` Policy Toggle (`src/config/`, `src/mcp/tools/`, `src/dashboard/`, `src/dashboard_src/`)
- **Auto Skill Selection ON by Default (`schema.rs`, `micro_rules.rs`, `guidance_format.rs`, `guidance_search.rs`, `pipeline.rs`, `skills.rs`, `permissions.rs`)**: Added `auto_select_skills: Option<bool>` (`DEFAULT_AUTO_SELECT_SKILLS = true`) on `ToolRulesConfig` with `Project -> Global -> Default (true)` resolution via `resolve_auto_select_skills()`. When ON, `task_pipeline` / `guidance(operation="search")` emit `SKILL_AUTO_SELECT` so agents evaluate matched skills and call `select_skills` directly without `ask_question`; `permissions.rs` aligns `SKILL_PROPOSAL_PENDING` with the active policy. Toggling OFF preserves strict `SKILL_PROPOSAL` + `USER_CONFIRMATION_REQUIRED` confirmation.
- **Dashboard `#rules` Toggle Banner (`rules_api.rs`, `rulesApi.js`, `rulesView.js`, `dashboard.css`, `i18n/`)**: Extended `GET /api/tool-rules` with effective policy, scope, and override metadata and `POST /api/tool-rules` with partial merge saves (`rules` and/or `auto_select_skills`). Added an accessible `role="switch"` **Auto Skill Selection** banner above the rule cards with instant in-place auto-save (preserving unsaved textarea edits), full EN/VI i18n keys, and Vitest unit tests (`src/dashboard_src/tests/unit/rulesApi.test.js`).

### Reusability-First Mandates & Agent Rules Alignment (`AGENTS.md`, `GEMINI.md`, `CLAUDE.md`, `docs/`)
- **Reusability-First (All GUIs & Languages)**: Embedded pragmatic Reusability-First guidance (reusable UI components, design tokens/assets, parameterized helpers, data-driven configs/constants; search/reuse existing shared code first while avoiding premature over-abstraction) into default micro-rules (`task_pipeline`, `project_context`, `workflow_gate`) and phase rules (`plan`, `build`, `review`), with automatic legacy migration in `ToolRulesConfig::upgrade_legacy_rule`.
- **Unified Agent Rules & Removed `PROJECT-STANDARDS.md`**: Aligned `AGENTS.md`, `GEMINI.md`, `CLAUDE.md`, `.github/copilot-instructions.md`, `.cursor/rules/agent-guidance.mdc`, `.agents/skills/agent-guidance/SKILL.md`, `.claude/skills/agent-guidance/SKILL.md`, MCP tool schemas (`src/mcp/router/tools.rs`), `CONTRIBUTING.md`, `SECURITY.md`, PR template, docs, and Dashboard HUD badges (`Adaptive` / `Adaptive Cohesion Gate`) to Project-Adaptive Soft Cohesion (no hard 300/150 LOC file cap), `400L`/`800L` function-aware reads, and concrete function targets (`<= 60L` fn, `cyc <= 10`, `cog <= 15`, `nest <= 4`). Removed obsolete `PROJECT-STANDARDS.md`.

### Code Quality & Warning Cleanup
- **Zero Clippy Warnings**: Resolved all 211 pre-existing `cargo clippy --all-targets` warnings (collapsed nested `if` chains, replaced `&PathBuf` with `&Path`, switched descending sorts to `sort_by_key(Reverse(...))`, replaced manual tuple types with `type` aliases, and cleaned up redundant borrows/casts/closures) and expanded `scripts/sync-version.py` to also sync `.github/workflows/release.yml`, `docs/development.md`, and `docs/reference/repo-map-for-agents.md`.

## [2.0.7] - 2026-12-08

### Polyglot Tier-1 Tree-Sitter Expansion (10 Languages) (`src/context/ast/`, `Cargo.toml`)
- **Java, C, C++ & C# Native AST (`src/context/ast/walker_clike.rs`, `walker.rs`, `engine.rs`, `types.rs`)**: Added `tree-sitter-java`, `tree-sitter-c`, `tree-sitter-cpp`, and `tree-sitter-c-sharp` (`=0.23.1`, ABI 14 compatible) and promoted `Java`, `C`, `Cpp`, and `CSharp` to Tier-1 AST parsing for symbol extraction, call-edge graphing, structural skeletons, and semantic zoom slices (keeping `Kotlin` on Tier-2 lexer).
- **Complexity, Calibration & Walker Gating (`metrics_walker.rs`, `metrics.rs`, `calibration.rs`, `cross_edges_*.rs`)**: Reused C declarator name extraction in `metrics_walker.rs`, added C/C++/Java/C# constructor/loop complexity nodes and test-path patterns (`/src/test/`, `_test.c*`, `*Test.java`, `*Test.cs`), extended Systems cold-start calibration to `C | Cpp`, and gated `resolve_dispatch_edges` / `resolve_dataflow_edges` on `supports_trait_dispatch()` / `supports_dataflow()` to skip redundant full-file AST parses on unsupported languages.

### Persistent Per-Project LSP Client Pool (`src/context/lsp/`)
- **Pooled Sessions & Lifecycle (`pool.rs`, `client.rs`, `mod.rs`, `invalidator.rs`)**: Replaced per-call process spawning with an LRU-bounded per-project LSP server pool (`MAX_POOLED_SERVERS = 4`, `IDLE_TTL = 300s`) keyed by `(canonical_project_path, server_name)`. Tracks opened document versions (`textDocument/didOpen`), pushes live edits (`didChange`/`didSave`) and deletions (`didClose`, including parent-directory deletion prefixes and non-blocking mutex synchronization in `notify_file_changed`), handles server crashes with automatic eviction/respawn, sends graceful `shutdown`/`exit` on `Drop`, and honors `AGENT_GUIDANCE_LSP_TIMEOUT_MS`.

### OS-Native Event-Driven File Watcher (`src/context/watcher.rs`, `indexer/`, `db/storage.rs`)
- **Cross-Platform Recursive Watcher (`notify` v8)**: Replaced the fixed 60-second polling loop with `notify::recommended_watcher` using a 500ms debounce window. Batches of `<= 25` dirty paths route through fast write-through invalidation (`sync_dirty_files`), larger batches or directory move/rename events trigger `incremental_index()`, deleted directories purge prefixed entries cleanly (`delete_file_or_dir_prefix`), and unavailable OS watchers fall back automatically to the 60s polling loop.

### Vector & Skill Search Acceleration (`src/context/db/vectors.rs`, `src/catalog/`, `src/ml/`)
- **FlatVectorTable Parallel Scan & 4-Way Dot Product (`src/context/db/vectors.rs`)**: Unrolled `dot_similarity` 4-wide using `as_chunks::<4>()`, enabled Rayon parallel chunk scanning across `FlatVectorTable` rows `>= 4,096` with merged bounded top-K min-heaps, and aligned deterministic tie-breaking across flat and SQLite fallback paths.
- **Cached Lowercased Skill Search & Worker Hoisting (`document.rs`, `ml/embeddings/search.rs`, `ml/worker/state.rs`)**: Precomputed `OnceLock` lowercased search fields (`name_lower`, `actions_lower`, `intent_lower`, `description_lower`) paired with zero-allocation ASCII `contains_ignore_case` in hybrid search, and hoisted query lexical term preparation out of per-skill worker loops.

### Adaptive ONNX Threading & `--setup-runtime` Installer (`src/cli/setup_runtime.rs`, `providers.rs`, `main.rs`)
- **ONNX Runtime Installer (`--setup-runtime`)**: Added `agent-guidance --setup-runtime` (`--force`, `--cpu-only`, `--url <URL> --sha256 <HEX>`) using pinned SHA-256 verified PyPI wheels, early `--url`/`--sha256` validation, zip/tar symlink & path-traversal rejection, `ort::init_from` C API compatibility probing, and Windows daemon-safe DLL staging/promotion (`~/.agent-guidance/lib/`), plus `--stats` active ORT status reporting and `--help` documentation.
- **Adaptive Intra-Op Threads (`src/ml/embeddings/providers.rs`)**: Tuned default ONNX intra-op threads to `(logical_cores / 2).clamp(2, 8)`, configurable (`1..=32`) via `AGENT_GUIDANCE_ONNX_THREADS`.

### MCP Tool Annotations & Live Progress Streaming (`src/mcp/router/tools.rs`, `src/daemon/handler.rs`, `src/mcp/tools/`)
- **Tool Annotations**: Added MCP `annotations` (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`) across all 6 MCP tools (`task_pipeline`, `select_skills`, `guidance`, `project_context`, `workflow_gate`, `session_continuity`).
- **Live `notifications/progress` Streaming**: Extracted `params._meta.progressToken` in JSON-RPC request handling, preserved progress sinks across `switch_session_state`, and streamed real-time `notifications/progress` frames during `project_context(operation="reindex")` and `guidance(operation="reindex")`.

### Skill Proposal Precision & ML Codegraph Query Hardening (`src/ml/`, `src/context/`, `src/mcp/tools/`)
- **Skill Proposal Pipeline (`src/ml/`, `language_detector.rs`, `guidance_intent.rs`, `guidance_search_stages.rs`)**: Removed the Stage-1 Cross-Encoder bypass, widened Stage-1 candidate retrieval to `30` and `MAX_CROSS_ENCODER_CANDIDATES` to `20`, hardened zero-ML keyword fallback against English proposal meta-stopwords and single incidental terms via deduplicated per-keyword bonuses and multi-keyword coverage guards, and restored recall without loosening anti-spam precision:
  - *Short Tech Tokens & Word Boundaries (`mod.rs`, `search.rs`, `llm_selector.rs`)*: Allowlisted 2-character tech tokens (`ui`, `ux`, `db`, `ci`, `cd`, `go`, `js`, `ts`, `ai`, `ml`, `pr`) and guarded zero-ML `< 5`-char token matches with word boundaries.
  - *Domain & Framework Filtering (`language_detector.rs`, `llm_selector_filter.rs`)*: Added `.jsx`/`.tsx` `frontend`/`web` detection, broadened domain prompt cues (`frontend`, `database`, `sql`, `docker`, `devops`, `bash`, `shell`), and restricted Java `bean-validation` skills on non-Java repositories.
  - *GraphRAG Gating & Cross-Encoder Rescue (`skill_graphrag_gate.rs`, `llm_selector.rs`, `search.rs`, `worker/handlers.rs`)*: Softened low-context GraphRAG penalties (`0.85..1.0`), added Stage-1 `description`/`triggers` lexical boost, expanded prefix-aware `doc_token_hits` matching across `triggers` and `keywords`, calibrated Arctic + Cross-Encoder rescue thresholds (`name_token_hits` at `base >= 0.79`, multi-token `doc_token_hits` at `base >= 0.80`, moderate-agreement rescue aligned in remote `worker/handlers.rs`), and supported mixed non-ASCII + English-keyword fallback queries.
  - *Intent & Question Filtering (`guidance_intent.rs`, `guidance_search.rs`, `guidance_format.rs`)*: Prevented `is_informational_question` from bypassing polite action requests ending with `?` or implementation-led prompts, checked `workflow`/`tech_stack` arguments before default fallback, and added plain-markdown heading summary fallbacks.
- **Model-Version Isolation & Normalized Hybrid Search (`vectors.rs`, `context_vector.rs`, `search/mod.rs`, `context_search.rs`, `embedder.rs`, `indexer/mod.rs`, `jit_sync.rs`, `helpers.rs`)**: Isolated `FlatVectorTable` caches and SQLite vector scans by active `model_version` across `project_context(search|navigate)` and Skill GraphRAG gating, normalized RRF scores by `RRF_K + 1.0` with `[hybrid]` formatting and working Auto-Learn score thresholds, added relaxed `OR` FTS5 fallbacks (`sanitize_fts5_or_query`), looped background symbol/chunk embedding across batches (`128`/`64` up to `4096` per pass) with `EmbeddingGuard` + `jit_sync` catch-up, and guarded codegraph ONNX inference with `ml_queue()`.

## [2.0.6] - 2026-12-07

### Project-Adaptive Quality Profile & Empirical Calibration (`src/context/quality/`)
- **Hybrid Calibration & Caching (`src/context/quality/calibration.rs`, `config.rs`, `mod.rs`)**: Replaced fixed `300 LOC` / `60 fn LOC` constants with an empirical project quality profile calibrated from `code_graph.db` (P80 file LOC clamped `220..550`, P85 function LOC clamped `45..90`, excluding tests, exempt files, and `skills/`/`vendor/` directories) and cached in `.agent-context/quality_profile.json`. Falls back to language-aware cold-start baselines when fewer than 10 source files are indexed, and applies role multipliers (`UiComponent`, `RouterOrDispatch`, `SchemaOrTypes`, `Entrypoint`, `ServiceOrLogic`, `Standard`).
- **Team Config Overrides (`.agent-guidance.toml`)**: Added support for optional project-root `.agent-guidance.toml` configuring `[quality]`, `[quality.roles.<role>]`, `[[quality.overrides]]` glob rules, and `[read]` read-budget limits.

### Cohesion-First Multi-Signal AST Analysis & Topology-Aware Splitting
- **Structural Cohesion Analyzer (`src/context/ast/cohesion.rs`, `metrics.rs`)**: Added `analyze_cohesion` to inspect top-level type counts and function/receiver prefix clusters. Cohesive files with clean functions within `extreme_file_loc` no longer emit noisy LOC-only warnings, while mixed-responsibility or complex files surface their effective threshold source, distinct clusters, and concrete split targets.
- **Repository Topology & Architecture Detection Fix (`src/context/quality/topology.rs`, `src/mcp/tools/helpers.rs`, `src/catalog/blueprint.rs`, `src/mcp/tools/gate_edit*.rs`, `gate_stage.rs`, `guidance_precode.rs`)**: Fixed `detect_project_architecture` to exclude `skills/`/docs/tests/vendor directories and match directory segments rather than filename substrings. Grounded dynamic blueprints, `guidance(precode)`, and edit/modularity advisories in the working repo's real top-level directories, sibling naming styles (`prefix-family`, `dot-role`, `submodule-dir`), and GraphRAG communities, while respecting established plural conventions in existing directories.

### Lightweight Int8 ONNX ML Stack, English-Query Protocol & Code Embeddings (`src/ml/`, `src/context/`)
- **Default Int8 ONNX Models (~57 MB Total vs ~561 MB FP32)**: Upgraded the default embedding model to **`Snowflake/snowflake-arctic-embed-s`** (34 MB Int8 ONNX, 384-dim, CLS pooling, query prompt prefix) and added an Int8 ONNX backend to **`src/ml/cross_encoder/`** (`cross-encoder/ms-marco-MiniLM-L-6-v2`, 23 MB Int8 ONNX), with automatic dynamic `token_type_ids`/pad-token detection, safe ONNX Runtime dylib discovery (`ORT_DYLIB_PATH`, `<exe_dir>`, or `~/.agent-guidance/lib/`, bypassing Windows inbox `system32\onnxruntime.dll` v1.17), pure-Rust Candle BERT fallback (including `bert.pooler.dense` + `tanh()` projection in `CandleCrossEncoder` for full HuggingFace/ONNX logit parity), and automatic invalidation of stale local `passage_vectors.bin` caches on model change. Updated `download_models()` (plus non-destructive `agent-guidance --download-models`) to fetch Int8 ONNX weights and automatically cache FP32 safetensors fallback (~224 MB total) when no compatible ORT v1.22+ dylib is present or `AGENT_GUIDANCE_DOWNLOAD_FP32=1`.
- **Main AI Agent English-Query Protocol & Non-ASCII Safety Guard (`src/ml/llm_selector.rs`, `src/ml/worker/handlers.rs`, `src/mcp/router/tools.rs`, `src/config/schema.rs`, `AGENTS.md`, `GEMINI.md`, `.agents/skills/agent-guidance/SKILL.md`)**: Instructed the host AI agent via MCP tool schemas, Turn-1 rules, and auto-upgrading `task_pipeline` micro-rules to translate non-English prompts into concise English `task`/`query` arguments while keeping user replies and `ask_question` labels in the user's language. Added `query_contains_non_ascii_alpha` guard so English-only cross-encoders never corrupt scores if a non-ASCII query slips through unless a custom multilingual reranker (`AGENT_GUIDANCE_RERANKER_ONNX_PATH`) is loaded.
- **Optional Dedicated Code-Embedding ONNX Config (`src/ml/embeddings/code_model.rs`, `src/context/quality/config.rs`, `src/context/db/vectors.rs`, `src/context/indexer/embedder.rs`, `src/mcp/tools/helpers.rs`, `context_search.rs`)**: Added optional `[ml]` config in `.agent-guidance.toml` (`code_embedding_repo`, `code_embedding_path`, `code_embedding_pooling`, `code_embedding_prefix`, `code_embedding_max_length`) and env overrides (`AGENT_GUIDANCE_CODE_ONNX_PATH`, `AGENT_GUIDANCE_CODE_EMBEDDING_REPO`) for code-specialized `code_graph.db` embeddings alongside automatic re-embedding when `model_version` changes (`get_*_without_vectors_for_model`).
- **Precomputed Vector Regeneration (`src/ml/precomputed_vectors.bin`, `src/ml/precomputed_manifest.json`)**: Regenerated all 629 embedded skill vectors using `Snowflake/snowflake-arctic-embed-s`.

### Function-Aware Flexible Read Caps (`src/mcp/tools/context_read.rs`, `context_read_cluster.rs`, `router/tools.rs`)
- **Principled Defaults & AST Boundary Expansion**: Replaced the hardcoded `300`-line read cap with configurable `[read]` budgets (`default_read_cap = 400`, `max_symbol_read_cap = 800`, `cluster_line_budget = 1600`). `target_symbol` / `#symbol` reads and explicit `start_line..end_line` ranges covering a single enclosing AST function (`enclosing_function_span`) return the full function body up to `max_symbol_read_cap` instead of silently truncating at 300 lines, and emit explicit `Continue with start_line=...` notices only if a symbol exceeds the ceiling.
- **Micro-Rules & Docs Alignment (`src/config/schema.rs`, `src/catalog/rules.rs`, `AGENTS.md`, `GEMINI.md`, `.agents/skills/agent-guidance/SKILL.md`, `README.md`, `docs/reference/mcp-surface.md`)**: Updated default tool micro-rules (with automatic `upgrade_legacy_rule` migration from v2.0.5 defaults) and project documentation to reflect project-adaptive quality thresholds and function-aware read caps.

## [2.0.5] - 2026-12-03

### Dashboard Architecture Graph Upgrades (3D/2D & Radial Edge Bundling)
- **Mode 1 — File Dependencies (`3D Cluster Sphere` + `2D Cluster Islands`)** (`src/dashboard_src/js/render/graph3dEngine.js`, `fileGraphLayout.js`, `fileGraphLabels.js`, `fileGraphCanvas.js`, `graphToolbar.js`, `graphView.js`): Added a zero-dependency software 3D projection engine (`fibonacciSpherePoint`, `fitFactor = 1.58`, camera orbit/pan/zoom, depth sorting) with a `3D`/`2D` toggle, non-overlapping 2D Hub circles (`separateClusterCenters2d` with radial clamping), filled volumetric 3D cluster globes (`Math.cbrt` radial distribution + `separateClusterCenters3d`), directory-tinted cluster rings with clickable `(count)` titles, `computeDensityNodeScale`, auto-disambiguated basename labels with collision culling, canvas-clamped floating hover pill, interactive subgraph isolation, animated directional pulses, and unit tests (`src/dashboard_src/tests/unit/fileGraphEngine.test.js`).
- **Mode 2 — File Functions Drill-Down (`2D File Group Pods` + `3D Style A Satellite Pods`)** (`src/dashboard_src/js/render/functionDrilldownLayout.js`, `functionDrilldownPods.js`, `functionDrilldownCanvas.js`, `graphToolbar.js`, `graphView.js`): Upgraded single-file drill-down to a structured 2D 3-column flow (`Incoming -> File -> Outgoing`) with automatic directory-grouped `2D File Group Pods` (`POD_GROUP_THRESHOLD = 10`, click pod to expand inline, click internal function to reveal 1-hop links, border-anchored Bezier ribbons) and `3D Style A Satellite Pods` (bloom on click, live pod hover highlights & tooltip coords), plus 2D/3D parity across `All Files` and unit tests (`src/dashboard_src/tests/unit/functionDrilldownLayout.test.js`).
- **Mode 3 — Symbol Graph (`Radial Edge Bundling` & Cross-Folder Call Sampling)** (`src/dashboard/graph_query.rs`, `src/dashboard_src/js/render/graphLayout.js`, `graphEdges.js`, `graphLabels.js`, `graphCanvas.js`): Fixed symbol sampling in `load_connected_graph_data` and `query_edges_for_primary` to exclude intra-file `contains`/`member_of` edges and `package`/`module` pseudo-nodes, rank hubs per domain by cross-folder/cross-file connectivity, and load closed-set behavioral edges with deterministic cross-folder neighbor hydration. Replaced force-directed layout with Radial Edge Bundling grouped into Leiden community / directory outer arcs (capped at 12 communities with overflow merged into trailing `'other'`), radial LOC bars (with negative/bad LOC clamping), two-pass cubic Bezier bundled edges (`#34d399` Outgoing, `#a78bfa` Incoming, `#f472b6` dashed Semantic), directional arrowheads and strided pulses, inverse-scaled truncated community arc titles with overlap culling, collision-avoiding outward radial labels, floating symbol hover pill, shared viewport-center zoom controls, pan-preserving `ResizeObserver`, and unit tests (`src/dashboard_src/tests/unit/symbolBundlingLayout.test.js`).

### Dashboard Localization, Documentation & Visual Assets
- **EN/VI i18n Parity (`src/dashboard_src/js/i18n/en/graph.js`, `vi/graph.js`)**: Updated canvas interaction hints and view labels for all three graph modes while preserving 1-to-1 parity across all 139 keys.
- **Documentation & Visuals (`README.md`, `docs/dashboard.md`, `docs/architecture.md`, `docs/development.md`, `docs/reference/repo-map-for-agents.md`, `docs/images/`)**: Refreshed `README.md`, dark architectural blueprint visuals, and architecture/dashboard/maintainer documentation to reflect v2.0.5 capabilities and test commands.

### Vector DB, ML Query & Reranker Upgrades
- **Skill Embedding Cache & Model Alignment (`src/ml/embeddings/`, `src/ml/skill_graphrag_gate.rs`, `src/mcp/tools/guidance_search_stages.rs`)**: Added `model_id()` tracking across backends, removed incompatible `BAAI/bge-small-en-v1.5` HuggingFace auto-loading while preserving `AGENT_GUIDANCE_ONNX_PATH`, bounded `PASSAGE_CACHE` (`MAX_PASSAGE_CACHE_ENTRIES = 4`), protected `GPU_SKILL_MATRIX` against small-slice overwrites (`MIN_GPU_MATRIX_SKILLS = 128`), and reused Stage 1 `query_vec` and candidate vectors directly in Stage 1.5 GraphRAG context gating without duplicate embedding.
- **Batched Cross-Encoder, Worker Parity & Dead-Code Cleanup (`src/ml/cross_encoder.rs`, `src/ml/llm_selector.rs`, `src/ml/worker/`, `src/ml/mod.rs`)**: Loaded `CrossEncoder` on `resolve_optimal_device()` with padded batched inference (`score_batch()`), updated Remote Worker search parity (`dot_similarity` + lexical boost, `SkillItem::to_search_passage()` Stage 2 input, `score_batch()`, and `reload_catalog_from_disk`), and removed unused `src/ml/onnx_engine.rs`.
- **SQLite Vector DB, Flat Cache & Hybrid RRF Search (`src/context/db/`, `src/context/search/mod.rs`, `src/context/indexer/embedder.rs`, `src/context/mod.rs`, `benches/performance.rs`)**: Replaced full-table SQLite scans with 2-phase bounded min-heap retrieval and a canonical-path flat `f32` cache validated by metadata/write invalidation, added `model_version`-isolated `get_cached_embedding_for_model` wired to active `model_id()`, raised chunk passage caps to 1500 chars with parent/receiver-enriched symbol passages, enabled Reciprocal Rank Fusion (`1.0 / (60.0 + rank)`) alongside FTS5 for natural-language queries, and removed dead `src/context/hnsw/` (`hnsw_tests.rs`).

## [2.0.4] - 2026-11-27

### MCP Tool Output Compaction Engine (`src/mcp/tools/`, `src/catalog/`, `src/mcp/state/types.rs`)
- Added session-scoped deduplication of `[Rule:<tool>]` micro-rule banners and `One-Turn Edit Authorization` tips (`ServerState`), collapsed verbose architecture blueprints and tool response tables into compact single-line summaries across `task_pipeline`, `workflow_gate`, `guidance`, and `project_context`, and added token-aware skill slicing (`src/catalog/slicing.rs`).

### MCP Workflow, Daemon, Context & CI Hardening (`6b6eff8`, `f7a5e02`, `7f2883a`, `5ac22cf`, `e0b83a9`, `f30c980`)
- Fixed turn-1 pipeline initialization, skill resolution, intent heuristics, and micro-rules; aligned router schemas, proxy reconnect, state cloning, loggers, and client setup; hardened workflow state machine, approval gates, and path guards; fixed context navigation/symbols/reads, learnings, verify guard, and snapshots; added MCP-unavailable fallback rules across `AGENTS.md`, `GEMINI.md`, and workspace `SKILL.md`; fixed Unix leading-slash and Windows short temp paths in CI.

## [2.0.3] - 2026-11-27

### Embedded Skill Catalog Sync (629 Skills, +25 Cloudflare Skills)
- **Cloudflare Skill Suite (`skills/`)**: Integrated 25 Cloudflare skills (`agents-sdk`, `artifacts`, `basin`, `cf-cli`, `cloudflare`, `cloudflare-app-bootstrap`, `cloudflare-email-service`, `cloudflare-one`, `cloudflare-one-migrations`, `durable-objects`, `flagship`, `frameworks-on-cloudflare`, `gateway-workers`, `k2`, `nextjs-on-cloudflare`, `sandbox-migrate-to-next`, `sandbox-next`, `sandbox-stable`, `security-audit`, `turnstile-spin`, `web-perf`, `workers-best-practices`, `workers-development`, `workers-profiling`, `wrangler`) in standard `skills/<name>/SKILL.md` layout.
- **Precomputed Binary Vector Regeneration (`src/ml/precomputed_vectors.bin`, `src/ml/precomputed_manifest.json`)**: Regenerated full 629-skill precomputed semantic vector cache via `--reindex-skills` and normalized `adaptive-language` intent metadata.
- **CI & Release Manifest Sync Gates (`.github/workflows/ci.yml`, `.github/workflows/release.yml`)**: Enforced automated checks verifying `precomputed_manifest.json` count matches `skills/` directory count before release packaging.

### CLI, Self-Upgrade & Packaging Hardening (`src/cli/`, `src/mcp/config/upgrade.rs`, `packaging/npm/`, `scripts/`)
- **Single-Pass Skill Reindex & Unified DB Path (`src/cli/mod.rs`, `src/main.rs`)**: Removed CLI `--reindex-skills` shadowing so `main.rs` runs `generate_precomputed_cache()` in a single pass; unified `--prune-missing` onto `crate::mcp::db::get_db_path()`.
- **SHA-256 Verified Self-Upgrade (`src/mcp/config/upgrade.rs`)**: Switched `--upgrade` downloads to bounded `ureq` with mandatory `.sha256` digest verification (`compute_file_sha256`), PowerShell single-quote escaping, and exact process-name matching (`agent-guidance` / `agent-guidance.exe`).
- **Safe Uninstallers & Packaging (`scripts/uninstall.ps1`, `scripts/uninstall.sh`, `scripts/install.*`, `packaging/npm/lib/runner.js`)**: Invoked `--uninstall` cleanly prior to binary removal, restricted process termination to exact binary names (`agent-guidance`, `agent-guidance-mcp`), normalized `scripts/install.ps1` to LF line endings, and hardened NPM runner checks.

### Remote ML Worker & Service Security (`src/ml/worker/`, `src/cli/setup_server.rs`, `src/client/`)
- **Non-Loopback Auth, Request Bounds & CORS (`src/ml/worker/mod.rs`, `router.rs`, `tests.rs`)**: Rejected non-loopback `--bind` addresses without an `api_key`, bounded HTTP request bodies to 1 MB (`read_body()`), and removed wildcard `*` CORS headers.
- **Secret-Free Service Templates (`src/cli/setup_server.rs`)**: Migrated systemd, launchd, and Windows `--setup-server` templates from CLI `--api-key` flags to `AGENT_GUIDANCE_API_KEY` environment variables with `0o600` Unix unit permissions and XML/shell argument validation.
- **Worker Concurrency, Rerank Calibration & Client Hardening (`src/ml/worker/handlers.rs`, `src/client/http.rs`, `src/client/cache.rs`)**: Serialized `handle_delete`/`handle_reindex` mutations with `CATALOG_MUTATION_LOCK`, released `catalog.read()` locks prior to Cross-Encoder/BERT inference, normalized Cross-Encoder logits via sigmoid before hybrid scoring, capped `/api/embed` batches at 256 items, added SQLite `busy_timeout(2000)` to client cache, and propagated `401`/`403` auth failures instead of serving stale cached stats.

### Web Dashboard Auth, API & Frontend Security (`src/dashboard/`, `src/dashboard_src/`)
- **Origin Enforcement, Bearer Auth & Body Limits (`src/dashboard/router.rs`, `logs_api.rs`, `skills_api.rs`, `config_api.rs`, `graph.rs`)**: Rejected cross-origin browser requests (`403`) outside loopback/same-host Origins, enforced 1 MB `read_bounded_body` caps, required Bearer token auth (`server.api_key` / `AGENT_GUIDANCE_API_KEY`) for non-loopback `/api/*` callers, added stored `api_key` fallback in Test Connection for matching URLs alongside `api_key_configured` + `clear_api_key`, made tombstone filtering case-insensitive, rejected `..`/`\0` project path traversal in `/api/graph`, and set `busy_timeout(2000)` on graph SQLite reads.
- **XSS Hardening, Modal Cleanup & UI Polish (`src/dashboard_src/`)**: Applied `escapeHtml` across all dynamic `innerHTML` renderers (including graph fallback views, symbol/file/function inspectors, logs, stats, rules, and skill editor modal), fixed `window` `keydown` listener cleanup on modal save/revert, routed requests through Bearer-aware `apiFetch()`, and removed decorative emojis and developer jargon from UI copy.

### Core Engine, Config, HNSW & Runtime Hardening
- **HNSW Heap Ordering & Safety (`src/context/hnsw/mod.rs`, `types.rs`, `hnsw_tests.rs`)**: Fixed inverted min/max heaps in `search_layer` (expanding closest candidates first and evicting worst kept neighbor when exceeding `ef`), aligned `Neighbor` `Ord`/`PartialOrd`/`PartialEq` contract using `total_cmp`, and added layer-bounds guard on reverse edges in `insert()`.
- **Non-Destructive Atomic IDE Config & Rules Cleaner (`src/mcp/config/clients.rs`, `setup.rs`, `uninstall.rs`, `rules_cleaner.rs`)**: Refused to overwrite non-empty invalid JSON/TOML IDE configs (preventing accidental wipe of user MCP entries on JSONC/syntax errors), added `.bak` backups for Codex TOML, skipped unconfigured OpenCode/Codex directories, replaced `.expect()` panics with structured errors and atomic `.tmp.<pid>.<seq>` writes, and fixed `strip_tagged_section` end-tag search order.
- **Binary Deserializer Bounds, Precomputed Cache Isolation & Extractor (`src/ml/embeddings/binary_format.rs`, `precomputed.rs`, `compiler.rs`, `cache.rs`, `src/catalog/`)**: Added checked arithmetic and header/slice bounds validation in `VectorBinary`/`SkillsBinary`, separated local warmup `passage_vectors.bin` from worker `vectors.bin`, prevented stale embedded vectors from matching modified staged/workspace skills, isolated `#[cfg(test)]` state paths to temp directories across catalog/config/compactor/`mcp_logger`, fixed YAML `>-`/`|-` block scalars and indented colons in `extractor.rs`, and keyed `SEMANTIC_DOC_CACHE` by `(name, sha256)`.
- **Daemon, LSP, Snapshot, Fingerprint & MCP Tools (`src/daemon/`, `src/context/`, `src/mcp/`)**: Added explicit `drop(_lock)` on daemon exit and Unix flock inode preservation, bounded MCP stdio/IPC `read_bounded_line` allocation before parsing, added child `wait()` + disconnect early exit + 4 MB stdout cap in `LspClient`, upgraded distributed snapshot checksums to SHA-256 with read-only SQLite integrity checks, escaped `'` in `fingerprint.rs` Authenticode queries, enabled ONNX masked mean pooling + bounds checks, fixed direct priority-gate unlock in `task_pipeline`, `guidance(get)` resolution of staged/workspace skills via `resolve_skill`, and Windows `\\?\` stripping in `gate_plan_parser.rs`.

### Pass 7 Audit Fixes: Indexer, Session Snapshots, ML Inference & Dashboard Safety
- **Incremental Indexer & GraphRAG Persistence (`src/context/indexer/`, `src/context/graph_rag/`, `src/context/ast/`, `src/optimizer/skeleton_slice.rs`)**: Closed the `ensure_fresh_graph` TOCTOU race with an atomic check-and-insert guarded by an RAII `IndexingGuard`, wrapped `full_index`/`incremental_index` in a rollback-on-drop `BatchTxGuard`, pruned orphaned files and refreshed `files` mtime/size metadata after incremental syncs (skipped on empty scans), escaped SQLite `LIKE` wildcards in `clear_file_edges`, clamped zero chunk window sizes, preserved `../` in relative import resolution, rejected `..`/NUL paths in `invalidator.rs`, sorted out-of-order symbols and guarded invalid line ranges in skeleton/zoom generation, fixed single-line brace functions in the heuristic zoom slicer, and wrote `communities.json`/`architecture.json` atomically via `<name>.tmp.<pid>.<seq>` + rename. Isolated `jit_sync` tests to temp directories so test runs no longer create `src/.agent-context` or `tests/.agent-context`.
- **Cross-Encoder & Embedding Inference (`src/ml/cross_encoder.rs`, `src/ml/embeddings/candle_bert.rs`, `quantized.rs`)**: `CrossEncoder` now truncates to 512 tokens and encodes `(query, candidate)` as a native sentence pair with tokenizer `token_type_ids`; embedding mean-pooling clamps mask sums and norms to avoid `NaN`, `embed_batch` errors on empty batches instead of silently dropping entries, and ONNX `pool_and_normalize` validates tensor shape and data bounds before indexing.
- **Session Snapshots, Learnings & Skill Parsing (`src/mcp/learnings/`, `src/mcp/tools/skills_gate.rs`, `guidance_reindex.rs`, `context_dataflow.rs`)**: `session_continuity(diff)` and `handoff` now resolve real pre-edit snapshots at `.agent-context/snapshots/{session_id}/<rel_path>` (rejecting `..`), so `Snapshot Available` and line deltas are accurate; `learnings.md` and handoff files are written atomically; non-ASCII `PINNED:` headers no longer panic; `clean_skill_identifier` handles multi-byte bullets such as `•`; `guidance(reindex)` reports the local warmup cache path `~/.agent-guidance/passage_vectors.bin`; `data_flow` opens `code_graph.db` read-only with a 5s `busy_timeout`.
- **Dashboard Backend, Daemon & CLI (`src/dashboard/`, `src/daemon/lifecycle.rs`, `src/daemon/tray_windows.rs`, `src/cli/cleanup.rs`, `Cargo.toml`)**: `/api/projects/prune` no longer runs `LIKE '%Temp%'` deletes that could remove legitimate projects such as `nextjs-template`; it uses exact OS temp directory and test-prefix checks. `GET /api/stats` initializes schema once per database path and then reads read-only (no per-request DDL or `DELETE`), with a 5s `busy_timeout`. Graph edge selection now orders hubs by degree to match node selection. Daemon idle and startup timers use monotonic `Instant`, the Windows tray exits through `PostQuitMessage` with icon, window, and desktop cleanup, `--cleanup --retention-days` clamps retention to at least 1 day, and the unused `ndarray` dependency was removed.
- **Dashboard Frontend (`src/dashboard_src/js/`)**: Removed raw interpolation inside inline event attributes and escaped symbol kind, language, and isolated file names; fixed `document`/`window` listener and `requestAnimationFrame` leaks in graph toolbar, file combobox, graph canvases, and dialogs; removed decorative emojis from the graph and dialog UI.

### Pass 8 Audit Fixes: Catalog, Context Engine, MCP Router/State & Dashboard UI
- **Context Database, LSP & Mermaid (`src/context/db/storage.rs`, `src/context/lsp/`, `src/context/graph_rag/mermaid.rs`, `src/context/cache.rs`, `src/context/indexer/`)**: Symbol upserts use `ON CONFLICT DO UPDATE` instead of `INSERT OR REPLACE` to keep FTS5 triggers consistent and avoid cascading edge deletion; `LIKE` wildcards are escaped when clearing file data and searching related symbols; LSP framing guards `Content-Length` overflow and matches headers case-insensitively, URI conversion handles Windows `\\?\` prefixes and percent-encoding, partial `lsp.json` falls through to auto-detection, and query paths reject traversal before spawning servers; Mermaid output escapes reserved keywords and label control characters and disambiguates community IDs; the GraphRAG snapshot cache uses a monotonic clock; SQL object kinds, extensionless doc files, and same-named constructor `member_of` edges are classified correctly; byte slicing in dataflow and trait walkers is bounds-checked.
- **MCP Router, State & Persistence (`src/mcp/router/`, `src/mcp/state/`, `src/mcp/db/rollup.rs`, `src/mcp/tools/`)**: `standards://skill/{name}` rejects traversal and empty names; `file://` URIs are fully UTF-8 percent-decoded with NUL stripping; session, gate, and architecture state files are written atomically and `load_from_dir` falls back past a corrupted newest session; client names are sanitized into valid session IDs; workspace boundary checks canonicalize ancestors for non-existent targets; punctuated rejections such as `No, don't proceed` no longer auto-approve plans; usage rollups run inside savepoints with consistent project key normalization and no double counting; `session_continuity(clear)` removes legacy `session.json` while preserving runtime context; `guidance(verify)` rejects NUL bytes and blank commands, and `pass_verification` requires output when a command is registered; clustered-read specs preserve `#` inside directory names; slash-command stripping keeps Unix paths and REST routes; `learn_alias` and deferred read authorization block `..`/NUL paths.
- **Embedded Catalog, Slicer & Optimizer (`src/catalog/`, `src/optimizer/`)**: Frontmatter parsing handles UTF-8 BOM and unclosed `---`; section splitting, skill-name extraction, and the compressor ignore headings inside fenced code blocks (including indented, nested, and `~~~` fences); badge stripping preserves neighboring images; intent and language inference use word-boundary matching so names such as `django-catalog-format` no longer match `go`; the workspace skill scanner bounds depth and breaks symlink cycles; tombstone and staging writes are serialized or atomic and a corrupt `tombstones.json` is reported instead of silently wiped; the heuristic skeletonizer closes single-line brace bodies; blueprint file reads reject absolute and `..` paths.
- **Dashboard UI, Installers & Packaging (`src/dashboard/`, `src/dashboard_src/`, `packaging/npm/lib/wizard.js`, `scripts/sign-binary.*`)**: Project root resolution no longer panics on malformed drive paths; project deletion is case-insensitive and trailing-slash tolerant across all tracked tables and also removes `architecture.json`; stats aggregation includes stage transitions and scopes skill rollups by project; chart buckets ignore future-skewed rows; `/api/cleanup` returns 200 when `usage.db` does not exist yet; additional `escapeHtml` coverage across project selector, actions stream, chart tooltips, and file/function inspectors; project selector, combobox, and graph view listener leaks fixed; native `confirm()` replaced with the in-app dialog; EN/VI i18n key parity restored and remaining decorative emojis removed; directory browser uses Bearer-aware `apiFetch`; `sign-binary.ps1` loads PFX certificates through `X509Certificate2` (PowerShell 5.1 compatible) and fails on invalid signature states; `sign-binary.sh` guards explicit targets and missing hash tools; the NPM wizard resolves prompts on EOF instead of hanging.

## [2.0.2] - 2026-11-26

### 300 LOC Soft Cohesion Limit & AST Complexity Analyzer (`src/context/ast/metrics.rs`, `metrics_walker.rs`, `metrics_heuristic.rs`, `metrics_tests.rs`, `src/context/ast/mod.rs`)
- **Soft File-Size Guideline (`SOFT_FILE_LOC_LIMIT = 300`)**:
  - Replaced the hard `300_LOC_CAP_EXCEEDED` block with a non-blocking review notice asking whether the file mixes unrelated responsibilities, allowing cohesive domain files to remain intact.
- **Built-In Polyglot Complexity Metrics (`FunctionMetrics`, `FileQualityReport`)**:
  - Added Tier 1 Tree-Sitter AST traversal (Rust, TypeScript/JavaScript, Python, Go) and Tier 2 polyglot heuristics measuring function length (`MAX_FUNCTION_LOC = 60`, target 15-40 LOC), cyclomatic complexity (`MAX_CYCLOMATIC = 10`, flat `match`/`switch` arms counted as `+1`), cognitive complexity (`MAX_COGNITIVE = 15`, flat `else if` chains and `condition` nodes kept at parent nesting depth), and nesting depth (`MAX_NESTING_DEPTH = 4`).
- **Exemptions (`gate_exemptions.rs`, `is_test_file_path`)**:
  - Excluded dedicated test file paths, `#[cfg(test)] mod`, `#[test]` functions, docs, configs, data, assets, and `.mdc` rule files from function/file quality advisories.

### Non-Blocking Runtime Gates, Domain Cohesion & Co-Change Hints (`src/mcp/tools/`)
- **AST Quality Advisories (`gate_edit_single.rs`, `gate_edit.rs`, `gate_edit_batch.rs`, `helpers_auth.rs`, `gate_stage.rs`, `guidance_verify.rs`)**:
  - Replaced hard 300 LOC edit, advance, and verify blocks with non-blocking `quality_advisory` and `Post-Edit Quality & Complexity Advisory (Soft Limit)` reports.
  - Added cross-directory co-change domain grouping hints during edit authorization and per-language static linter reminders (`cargo clippy`, `eslint`, `ruff`, `golangci-lint`) in `guidance(operation="precode")` and post-edit advisories.
- **Domain Cohesion Advisory (`gate_edit_modularity.rs`)**:
  - Converted new-file plural container and multi-component checks into non-blocking `DOMAIN_COHESION_ADVISORY` warnings encouraging domain/feature grouping over cross-domain utility bags.
- **Token Read Budget (`context_read.rs`, `context_read_cluster.rs`)**:
  - Preserved the 300-line read cap and AST skeletonizer strictly as a token-budget guardrail while updating read footers to reference the 300 LOC soft cohesion limit.

### Legacy Micro-Rule Auto-Migration & Compacted Agent Rules
- **Auto-Upgrade (`src/config/schema.rs`, `micro_rules.rs`, `src/dashboard/rules_api.rs`, `src/catalog/`)**:
  - Added `upgrade_legacy_rule` to automatically migrate legacy hard-300-LOC default micro-rules in existing user configs and dashboard responses to the soft-limit + AST complexity rule text.
  - Updated `src/catalog/rules.rs`, `src/catalog/blueprint.rs`, `pipeline.rs`, and `pipeline_fast_path.rs` to focus on domain/feature cohesion and `> 300 LOC` review candidates.
- **Compacted Instruction Files**:
  - Streamlined `AGENTS.md`, `GEMINI.md`, `CLAUDE.md`, `.cursor/rules/agent-guidance.mdc`, `.github/copilot-instructions.md`, `.agents/skills/agent-guidance/SKILL.md`, and `.claude/skills/agent-guidance/SKILL.md` to concise, zero-emoji protocol mandates.

### Test-Safety & Production-Data Boundary Guard (`src/context/ast/test_safety.rs`, `test_safety_checks.rs`, `test_safety_tests.rs`, `src/mcp/tools/`)
- **Static Test & Persistence Safety Analyzer**:
  - **Hard Blockers (`TEST_SAFETY_VIOLATION`)**: Detects Python/JS/TS mock namespace mismatches (`TEST_MOCK_NAMESPACE_MISMATCH`, e.g., `from pkg.mod import ...` paired with bare `patch("mod.fn")`) and verification commands targeting production/destructive environments (`VERIFY_COMMAND_PROD_TARGET`, with explicit `test-safety-allow: <rule>` opt-out).
  - **High-Severity Advisories**: Surfaces `TEST_UNSANDBOXED_REAL_STATE`, `TEST_UNSANDBOXED_APP_INIT`, `TEST_UNVERIFIED_SIDE_EFFECT_MOCK` (mocks without `assert_called*`/`toHaveBeenCalled*`), and `PERSISTENCE_OVERWRITE_SAFETY` (direct config/`.bak` writes lacking atomic temp+rename or empty guards).
- **Gate, Rule & Checklist Enforcement**:
  - `workflow_gate(authorize_edit)` surfaces test-safety advisories non-blockingly so broken tests can still be edited, while `guidance(operation="verify")` and `workflow_gate(action="advance")` hard-block on `TEST_SAFETY_VIOLATION` and remind agents to verify live-data immutability.
  - Updated `src/catalog/rules.rs`, `guidance_precode.rs`, `src/config/schema.rs` (`default_rules` + `upgrade_legacy_rule`), all 7 repo rule/skill files, and global `GEMINI.md` with Test Isolation & Data-Boundary Safety rules.

### MCP Workflow & Security Hardening
- **Atomic Gate Transitions & Approval Safety (`gate.rs`, `gate_approval.rs`, `gate_stage.rs`, `gates.rs`, `pipeline.rs`)**:
  - Validated exit gates, cross-workspace boundaries, and Fast-Path limits before mutating `plan_approved` or `workflow_stage`; `approve_plan()` now clears `is_fast_path`.
  - Prevented Turn-1 fresh sessions from falsely auto-approving on short prompt words and removed blanket `edit_authorized = true` on non-fast-path transitions.
  - Required explicit `verification_output`/`command_output` matching `expected_output_keyword` in `pass_verification` and invalidated `verification_passed` on subsequent `authorize_edit` or `rollback`.
- **Cross-Workspace, Snapshot & Input Path Isolation (`context_read.rs`, `context_read_cluster.rs`, `gate_edit_single.rs`, `snapshots.rs`, `context_lsp.rs`, `guidance_docs.rs`)**:
  - Defaulted `allow_cross_workspace` to `false` on reads and propagated it into single/batch `authorize_edit`.
  - Hardened snapshot creation and rollback restoration against `..` traversal and external absolute paths; added LSP `validate_path` checks and markdown-only workspace fallback for `guidance(get)`.
- **Session, Router & Persistence Hardening (`router/mod.rs`, `resources.rs`, `permissions.rs`, `helpers_auth.rs`, `continuity_sessions.rs`, `mcp/db/mod.rs`, `state/uri.rs`, `compressor.rs`)**:
  - Enforced `ServerState::is_valid_session_id` (JSON-RPC `-32602` on traversal IDs), atomic `session_continuity(switch)` preserving the active session on failed lookups, and full Zero-Trust flag resets across `load`/`switch`.
  - Required `workflow_stage == "Build"` and valid `architecture_pattern` in `helpers_auth`, blocked `set_stage` while `pending_skill_proposals` is non-empty, blocked `authorize=true` in `Proposal`, aligned `status` and `agent-guidance://system/edit-allowed` with `edit_authorized`, marked `architecture` and `pre_authorize` non-read-only, enabled SQLite WAL + `busy_timeout` on `usage.db`, decoded `%3A` in Windows `file://` URIs, and preserved fenced code blocks and HTML comments in `compress_markdown` while skipping compression on source reads.

### Embedded Skill Catalog Sync (604 Skills)
- Synced and structured ECC, OWASP, and humanizer skills under `skills/` (604 skills total) for build-time catalog embedding.

## [2.0.1] - 2026-11-17

### 🛡️ Generic Repository Container Boundary Enforcement (`src/dashboard/projects_container.rs`, `projects_path.rs`, `src/mcp/tools/helpers_path.rs`)
- **Generic Container Directory Recognition (`is_generic_container_dir`)**:
  - Implemented modular classification in `src/dashboard/projects_container.rs` (103 LOC) to detect common repository parent directories (`git`, `github`, `gitlab`, `projects`, `workspace`, `workspaces`, `repos`, `repositories`, `code`, `dev`, `development`).
  - Added heuristic multi-git detection: any directory without a `.git` root that contains $\ge 2$ subdirectories with `.git` is automatically classified as a repository container.
  - Enhanced `is_generic_home_dir` to recognize user profile/home directories across Unix and Windows environments (`/home/*`, `/Users/*`, `C:\Users\*`).
- **Strict Boundary Termination in `find_project_root`**:
  - Priority 1 (`.agent-context`) and Priority 2 (manifests/`.git`) search loops terminate immediately upon hitting a generic container directory or filesystem root.
  - Prohibits ascending outside the enclosing repository or adopting a parent container's misplaced `.agent-context`.
  - Fixes cross-repository context leakage where inspecting an uninitialized subdirectory inside `~/Git` caused the agent to crawl all sibling repositories (3,700+ files).
- **Session Path Detection Guard**:
  - Updated all 7 detection priorities in `helpers_path.rs` to route through `resolve_safe_root`, preserving explicitly passed empty directories and preventing redirects to container parents.
- **Regression Test Suite**:
  - Added `src/mcp/tools_path_boundary_tests.rs` (85 LOC) covering container naming detection, multi-repo heuristics, upward boundary termination, explicit path preservation, and valid submodule git resolution.

## [2.0.0] - 2026-11-15

### 🚀 Clustered Read & Universal Target Path Spec (`src/mcp/tools/helpers_spec.rs`, `context_read_cluster.rs`, `context_read.rs`)
- **Universal Target Path Specs (`TargetPathSpec`)**:
  - Implemented URI fragment (`path#symbol`) and colon line range (`path:start-end`) syntax parsing across `relative_paths` (clustered read) and `relative_path` (single read).
  - Native protection against Windows drive letters (`C:\...`) and strict path traversal validation via `validate_path_scoped`.
  - Granular AST symbol lookup with Tree-sitter and safe line-range rendering with 1-based indexing.
- **Context Budget Guard**:
  - Enforced a hard ceiling of 1,000 lines across the entire read cluster, gracefully truncating and annotating to prevent LLM context window overflows.
- **Pending New File Support**:
  - Tagged files not yet created on disk as `[NEW FILE - Pending Creation]` rather than failing with I/O errors, enabling clean paired batch authorization for 300 LOC modular decomposition.

### ⚡ Deferred Pre-Authorization & One-Turn Batch Approval (`src/mcp/state/`, `src/mcp/tools/gate_approval.rs`, `context_read_cluster.rs`)
- **Deferred Pre-Authorization Queue**:
  - When `project_context(operation="cluster_read", authorize=true)` is called in `Plan` stage before plan approval, valid target paths are enqueued in `state.deferred_authorized_paths`.
  - Immediate upfront validation for newly declared files: blocks compound plural container names (`*services`, `*utils`, `*handlers`, etc.) before queuing.
  - Automatically auto-purges queued paths on stage reset (`Plan`, `Context`) or circuit-breaker reset (`Ask_Revise`).
- **One-Turn Automatic Activation**:
  - During implementation plan approval (`workflow_gate(action="approve_plan", user_confirmed=true)`), the gate automatically drains `deferred_authorized_paths` and executes batch edit authorization in the same turn, cutting tool call roundtrips by 50%.

### ⚡ Minor Task Fast-Path Exemption (`src/mcp/tools/pipeline_fast_path.rs`, `pipeline.rs`, `gate_edit.rs`)
- **Direct Build Transition**:
  - Automatically identifies minor tasks (typos, comments, docs, single-file bugfixes) via heuristic keyword matching and explicit `is_minor: bool` argument.
  - Bypasses skill selection prompts (`ask_question`) and formal `implementation_plan.md` artifact generation, advancing directly to `Build` stage with `plan_approved = true`.
- **Strict Boundary Guard**:
  - Enforces a hard ceiling of at most 1 code file or 3 doc/config files during Fast-Path sessions.
  - Automatically revokes Fast-Path and resets workflow stage to `Plan` if multi-file code modifications are attempted.
- **300 LOC Upfront Decomposition**:
  - Refactored `pipeline.rs` by extracting phase normalization and fast-path heuristics into dedicated sub-module `pipeline_fast_path.rs` (174 LOC), keeping `pipeline.rs` lean at 238 LOC.

### 📦 Subgraph Bundling Upgrades (`src/mcp/tools/context_bundle.rs`, `context.rs`)
- **Universal Target Path Spec (`path#symbol`)**:
  - Integrated `TargetPathSpec::parse` to extract file path hint and symbol name directly from single-string query/target argument.
- **One-Turn Edit Authorization & Deferred Pre-Auth**:
  - Added `authorize: bool` and `authorize_all: bool` parameters to `subgraph_bundle`.
  - Authorizes target file by default, or all inbound callers and outbound callees when `authorize_all=true`.
  - Seamlessly enqueues paths into `deferred_authorized_paths` if called during `Plan` stage.

### 🤖 Server-Side Auto-Auth from Plan Artifact (`src/mcp/tools/gate_plan_parser.rs`, `gate_approval.rs`)
- **Multi-Tier Plan Artifact Discovery (`find_plan_artifact`)**:
  - Automatically locates `implementation_plan.md` across multiple search tiers: custom parameter `artifact_path`, workspace root (`<workspace>/implementation_plan.md`), context directory (`.agent-context/implementation_plan.md`), and active session brain directory (`~/.gemini/antigravity/brain/<session_id>/implementation_plan.md`).
- **Section-Aware Markdown Path Extraction (`extract_paths_from_plan_content`)**:
  - Heuristically scans target sections (`Proposed Changes`, `Target Files`, `User Review Required`, `Architecture Design`) and extracts target source file paths from Markdown tables and list items.
  - Strips `file://` prefixes, normalizes relative paths against `proj_path`, and validates against recognized source file extensions (`.rs`, `.js`, `.ts`, `.py`, `.json`, `.toml`, etc.).
- **Zero-Turn Pre-Authorization & Deduplication**:
  - When `workflow_gate(action="approve_plan")` is approved, merges explicit `relative_paths`, queued `deferred_authorized_paths`, and auto-discovered plan paths without duplicates.
  - Passes all extracted files through `handle_batch_authorize` with full Modularity Guard enforcement (300 LOC cap and compound plural rejection).
  - Seamlessly integrates with `deferred_authorized_paths` in `Plan` stage and direct authorization in `Build` stage.

### ⚡ Unified Read-and-Authorize Primitive (`src/mcp/tools/helpers_auth.rs`, `context_read.rs`, `context_read_cluster.rs`, `context.rs`)
- **Unified Authorization Engine (`helpers_auth::evaluate_read_authorization`)**:
  - Created a single DRY shared module (75 LOC) unifying edit authorization pipelines for both single-file (`relative_path`) and multi-file (`relative_paths`) reads.
  - Refactored `context_read_cluster.rs`, reducing it from 261 LOC to 203 LOC.
- **Dedicated Operation Aliases**:
  - Registered `operation="read_and_authorize"` and `operation="read_auth"` in `context.rs` routing directly to `handle_read`.
  - Supports optional `authorize: bool = true` flag across all read operations.
- **Single File Authorization & Graceful Pending Files**:
  - Added full authorization support to single file reads in `context_read.rs`.
  - Gracefully handles non-existent files via `# Pending New File` annotations (`// [NEW FILE - Pending Creation]`) instead of OS I/O failures.
  - Stage-adaptive: grants direct authorization in `Build` stage with pre-edit snapshots, and enqueues into `deferred_authorized_paths` in `Plan` stage.

### ⚡ Session-Bounded AST Response Cache (`src/mcp/tools/context_cache.rs`, `context_read.rs`, `src/mcp/state/types.rs`)
- **Capacity-Bounded In-Memory AST Cache (`AstResponseCache`)**:
  - Implemented session-level response cache (default capacity: 100 entries) for bounded file slices, skeletons, and AST semantic zoom reads.
  - Compound cache key (`AstCacheKey`): normalizes relative path, target symbol, view mode, start/end line offsets, and line numbers.
- **Dual Invalidation Strategy (TTL + Filesystem `mtime`)**:
  - Enforces a 30-second TTL combined with zero-cost filesystem `mtime` check (`fs::metadata(path).modified()`).
  - Guarantees immediate cache miss if a file is modified externally by the developer, IDE, or external tool.
- **Event-Driven Workflow Invalidation**:
  - Hooked directly into `ServerState::record_modified_file` and `ServerState::drain_dirty_files` to instantly purge cached entries upon agent file edits or batch authorizations.
- **Separation of Content Caching & Fresh Authorization**:
  - Preserves 100% security and governance: cached AST bodies are returned alongside transparent freshness telemetry (`[ag: AST Response Cache Hit (freshness: Xs/30s)]`) while always executing fresh edit authorizations (`helpers_auth`) and updating rollback snapshots.

## [1.9.1] - 2026-11-13

### 🛡️ Workspace Root Resolution & Target Path Inference
- **Session Project Priority in `detect_project_path` (`src/mcp/tools/helpers_path.rs`)**:
  - Elevated `state.project_path` (established during `task_pipeline` or active session) to higher priority than `Process CWD` (`std::env::current_dir()`).
  - Fixed false-positive `PATH_TRAVERSAL_PROHIBITED: Target path resolves outside workspace root.` errors when the MCP server daemon runs from a different directory than the client's active workspace.
- **Absolute Target Path Inference (`src/mcp/tools/helpers_path.rs`, `context.rs`, `gate.rs`, `gate_edit.rs`)**:
  - Implemented `detect_project_path_with_targets`: automatically infers and binds project root directly from absolute target file paths passed in `relative_path` or `relative_paths` (e.g. `/path/to/project/file.ext`).
  - Prevents overwriting `state.project_path` with daemon CWD during unparameterized `project_context` calls.
- **Safe Absolute Path Reading (`src/mcp/tools/context_read.rs`, `context_read_cluster.rs`)**:
  - Allowed reading files via valid absolute paths without triggering workspace boundary errors, while maintaining strict path traversal (`..`) blocking.
- **Telemetry Contamination Isolation (`src/mcp/db/mod.rs`, `src/dashboard/stats_query.rs`, `src/mcp/tools/mod.rs`)**:
  - Isolated test records using `cfg!(test)` database redirect (`usage_test_<pid>.db`).
  - Filtered test artifacts and skip keywords from skill analytics and dashboard telemetry with case-insensitive `NOCASE` matching.

## [1.9.0] - 2026-11-12

### ⚡ Cloud AI Agent Latency & Token Optimization
- **Auto-Bundled Skill Discovery in `task_pipeline` (`src/mcp/tools/pipeline.rs`, `AGENTS.md`, `GEMINI.md`)**:
  - Automatically bundles `guidance_search::handle_search` skill discovery directly into `task_pipeline` during Turn 1 (`phase="plan"` or omitted, excluding approval messages), eliminating a redundant Cloud LLM roundtrip (`guidance(operation="search")`) at startup.
  - Preserves 100% of existing intent detection: user-mentioned skills remain prioritized with `(Recommended)`, and slash commands, `/generative_ui`, and informational queries still bypass proposals.
- **Compact Single-Line Tool Micro-Rules (`src/mcp/tools/micro_rules.rs`)**:
  - Compressed `inject_tool_micro_rule` from a 3-line ~70-token disclaimer block into a compact single-line footer (`> [Rule:{tool} ({scope})] {rule} *(User RULES take precedence)*`).
  - Reduces per-call token overhead by ~75% while retaining per-turn rule anchoring across `/compact` context pruning.
- **Non-Blocking Code Graph Read (`src/mcp/tools/helpers.rs`)**:
  - Updated `ensure_indexed` to return `CodeGraphDb` immediately (0ms wait) whenever indexed files already exist (`file_count > 0`), and reduced cold-start indexing wait ceiling from 1,000ms to 200ms so background AST/GraphRAG indexing does not block stdio MCP responses.

## [1.8.17] - 2026-11-12

### ⚡ 300 LOC Modular Decomposition Enforcement & Priority Override
- **300 LOC Decomposition Priority Override (`src/catalog/rules.rs`, `AGENTS.md`, `GEMINI.md`, `CLAUDE.md`)**:
  - Added explicit Priority Override across `build` and `fix` phases: modifying any non-exempt file $\ge 300$ LOC strictly overrides Karpathy's "Surgical Changes (touch only what you must)". Monolithic files must be decomposed into sub-modules (< 150 LOC) even during bugfixes.
- **Single-File Edit Prohibition & Paired Batch Mandate (`src/mcp/tools/gate_edit_single.rs`, `gate_edit_batch.rs`)**:
  - Strictly blocked single-file edit authorization on files $\ge 300$ LOC (`!in_batch_with_new_file`), preventing monolithic degradation through single-file patches.
  - Mandated paired batch authorization (`workflow_gate(action="authorize_edit", relative_paths=[...])`) containing the monolithic target file alongside at least one newly created sub-module file (< 150 LOC) with `refactor_intent`.
- **Direct Post-Edit 300 LOC Verification Trap (`src/mcp/tools/guidance_verify.rs`, `gate_stage.rs`)**:
  - Wired `check_post_edit_300_loc_trap` directly into `guidance(operation="verify")`, returning `300_LOC_CAP_EXCEEDED` and blocking task completion if any modified code file remains $\ge 300$ LOC.
- **Dedicated Exemption Filter Module (`src/mcp/tools/gate_exemptions.rs`)**:
  - Extracted `is_exempt_from_loc_limit` into a dedicated module (< 60 LOC) covering docs, markdown, data files, configs (`.env.*`, `.conf`, `.sum`, `Makefile`, `Dockerfile`, `.dockerignore`, `.editorconfig`).
- **Clustered Read & Blueprint Decomposition Banners (`src/mcp/tools/context_read_cluster.rs`, `src/catalog/blueprint.rs`)**:
  - Injected prominent decomposition mandate warnings into clustered read outputs when inspecting $\ge 300$ LOC files.

### 🛡️ MCP Micro-Rules Subordination & Rule Precedence Hierarchy
- **Micro-Rules Demotion & Precedence Clause (`src/mcp/tools/micro_rules.rs`)**:
  - Demoted tool micro-rules banner severity from `[!IMPORTANT] **Tool Execution Mandate**` to `[!NOTE] **Tool Micro-Rule (`{}`) [{}] (Lower Priority than User's Main RULES)**`.
  - Injected an explicit precedence notice: `*(Precedence Notice: User's main RULES in AGENTS.md, RULES.md, or system prompt ALWAYS take precedence over tool micro-rules.)*`.
- **3-Tier Rule Precedence Hierarchy (`AGENTS.md`, `GEMINI.md`, `CLAUDE.md`)**:
  - Codified the universal rule hierarchy across all agent instructions:
    1. **User's Main RULES (`AGENTS.md`, `RULES.md`, system prompt `<user_rules>`)**: HIGHEST PRIORITY (Absolute precedence).
    2. **Runtime Safety Gates (`workflow_gate`, `guidance(verify)`)**: Enforced by server runtime logic.
    3. **MCP Tool Micro-Rules (`task_pipeline`, `project_context`, etc.)**: ADVISORY / LOWEST PRIORITY (Subordinate to user rules).
- **Dashboard UI Notice (`src/dashboard_src/js/render/rulesView.js`)**:
  - Added precedence clarification banner to the Tool Micro-Rules editor in the Web Dashboard.

### 🐧 Ubuntu / GNOME System Tray Icon Fix
- **AppIndicator Pixmap Fallback & Standard Sizing (`src/daemon/tray_linux.rs`)**:
  - Cleared `icon_name()` (`""`) instead of returning `"agent-guidance"` (which prevented GNOME `ubuntu-appindicators` from falling back to `icon_pixmap` and caused the missing `Gio.ThemedIcon` `...` fallback `image-loading-symbolic`).
  - Resized embedded `LOGO_PNG` into standard square tray pixmaps (`32x32` and `64x64` ARGB32) instead of transmitting raw 509x491 (~1MB) over D-Bus.

## [1.8.16] - 2026-10-28

### 🎯 Two-Stage Tiered Skill Engine & Context Bleed Isolation
- **Two-Stage Skill Query Discovery (`src/mcp/tools/guidance_search_stages.rs`, `guidance_search.rs`)**:
  - *Stage 1 (Clean Prompt Search)*: Evaluates user intent directly on the prompt without concatenating historical `recent_tasks` or modified files text, preventing irrelevant skill pollution (e.g. `video-editing` leaking into backend tasks).
  - *Stage 2 (Tech Stack Expansion)*: Intelligently expands query with repository profile technologies and languages only if Stage 1 yields partial relevance (1 match), while keeping conversational/meta prompts cleanly at 0 false matches.
- **Tiered Multi-Intent Proposal Ranking (`src/mcp/tools/guidance_search_stages.rs`)**:
  - Automatically classifies candidates into Core Domain/Feature skills (prioritized with `(Recommended)`) and Tooling skills (Git, CI/CD, Docs) as secondary choices.
- **Negative Domain Filtering (`src/ml/llm_selector_filter.rs`, `llm_selector.rs`)**:
  - Stripped `"media"` from universal keywords.
  - Enforced negative domain blocking to prevent video/audio/3D/game skills from intruding on Rust/backend/CLI repositories unless explicitly requested.
  - Increased `MAX_CROSS_ENCODER_CANDIDATES` from 4 to 10 for broader re-ranking coverage.

### 🛡️ Workspace Boundary Guard & Native Multi-IDE Agent ID Tracking
- **Workspace Boundary Guard & Cross-Workspace Warning Gate (`src/mcp/tools/gate_approval.rs`, `gate_edit.rs`, `helpers_path.rs`)**:
  - Scoped active workspace roots over global memory to eliminate cross-workspace state leakage.
  - Warns and blocks external file modifications unless explicit `allow_cross_workspace=true` is declared.
- **Native Multi-IDE & Agent ID Tracking (`src/mcp/router/mod.rs`, `tools.rs`, `continuity_sessions.rs`)**:
  - Automatically detects and binds native conversation and session UUIDs (`conversation_id`, `session_id`, `chat_id`) across Antigravity, Gemini, Claude Code, Cursor, and VS Code from `initialize` parameters and tool arguments.
  - Supported session switching and loading by exact native UUID.

## [1.8.15] - 2026-10-28

### 🎨 Generative UI Strict ask_question Prohibition
- **Strict ask_question Prohibition (`src/mcp/tools/guidance_search.rs`, `src/mcp/tools/guidance_format.rs`)**:
  - Implemented high-priority check for `is_gen_ui` that clears skill proposals and returns an explicit mandate prohibiting `ask_question` across all turns.
  - Stripped `ask_question` JSON template from `guidance_format.rs` output when `is_gen_ui_active` is true.
  - Bypassed skill proposal modals completely when `/generative_ui` is present, regardless of whether a task description is attached.
- **Protocol & Rules Harmonization (`src/catalog/rules.rs`, `AGENTS.md`, `GEMINI.md`)**:
  - Updated phase execution rules to forbid `ask_question` when designing generative UIs or using `/generative_ui`.
  - Mandated immediate creation of self-contained HTML artifacts (`UserFacing: true`) and `<agent-embed>` inline embedding.
- **Test Suite Updates (`src/mcp/tools_guidance_tests.rs`)**:
  - Added unit test `test_guidance_search_slash_command_strips_and_gen_ui_prohibits_questions` ensuring `ask_question` is strictly prohibited on `/generative_ui` queries.

### 📦 Cross-Platform NPM Runner & Secure Install Flow
- **NPM Package Runner (`packaging/npm/`)**:
  - Published lightweight cross-platform launcher package `agent-guidance` with zero external dependencies.
  - Automatically identifies host platform/architecture (`win32-x64`, `darwin-arm64`, `darwin-x64`, `linux-x64`), downloads corresponding prebuilt release binary, and manages local versioned caching (`%LOCALAPPDATA%` / `~/.agent-guidance`).
  - Supports instant execution via `npx -y agent-guidance --setup` and global install (`npm install -g agent-guidance`).
- **Security Hardening (`README.md`)**:
  - Replaced legacy `powershell -ExecutionPolicy Bypass` one-liner with secure `npx` launcher, eliminating execution policy bypass warnings and corporate firewall/EDR restrictions.
  - Retained Native `curl | bash` installer for Unix/Linux environments.
- **Automated Publishing Workflow (`.github/workflows/release.yml`)**:
  - Added `publish-npm` job to automatically deploy the npm wrapper to registry on release tags.

## [1.8.14] - 2026-10-26

### 🛑 MCP Daemon Auto-Shutdown & Hard Idle Cap
- **Max Idle Timeout Cap (`src/daemon/lifecycle.rs`)**:
  - Added `DEFAULT_MAX_IDLE_COOLDOWN_SECS = 180s` (3 minutes, overridable via `AGENT_GUIDANCE_MAX_IDLE_TIMEOUT`).
  - Added countdown when `ACTIVE_CLIENTS == 0`: even if background/tray IDE processes (`has_ides_fn`) report true, daemon cleanly terminates after 180 seconds of 0 clients.
  - Added unit test `test_daemon_max_idle_cooldown_triggers_shutdown_despite_ide_running`.
- **Deep Process Filtering & Command-Line Inspection (`src/daemon/ide_detector.rs`)**:
  - Upgraded process refresh to `sys.refresh_processes_specifics(ProcessRefreshKind::new().with_cmd(UpdateKind::OnlyIfNotSet))` to reliably inspect command line arguments.
  - Filtered out non-primary helper processes: `--type=crashpad-handler`, `crashpad_handler`, `--type=utility`, `code-tunnel`, `--ms-enable-electron-run-as-node`.
  - Added CLI binaries to detection whitelist: `"agy"`, `"gemini"`, `"codex"`.
- **Synchronous SQLite Shutdown Logging & Clean Exit (`src/daemon/server.rs`, `src/mcp/mcp_logger.rs`)**:
  - Made `log_mcp_direct` crate-visible (`pub(crate)`) for synchronous SQLite logging to `usage.db`.
  - Added explicit shutdown event logging upon cooldown expiration.
  - Added `std::process::exit(0)` on both Unix and Windows targets to cleanly tear down background threads (system tray message loops and tiny_http listeners).

## [1.8.13] - 2026-10-23

### 🔍 Multi-Entity Cascade Code Search & Vector DB Upgrade
- **Layer 1 File Path Matcher (`src/context/db/file_search.rs`)**:
  - Sub-millisecond lookup in `files` table supporting exact path, basename, and substring matching with AST outline integration and 2.50 score boost.
- **Layer 2 Smart Token & Qualifier Expansion (`src/context/search/token_expand.rs`)**:
  - Decomposition of qualified paths (`Parent::member`, `object.method`), case swapping (`camelCase` / `snake_case`), stop-word removal, and qualifier BM25 boosting (1.35x).
- **Layer 3 Lexical Content Fallback (`src/context/search/mod.rs`)**:
  - BM25 FTS5 retrieval over code chunks when symbol results are sparse.
- **Layer 4 Vector DB & Hybrid Fusion (`src/context/db/vectors.rs`)**:
  - Rich code chunk previews (`chunk_text`), extended symbol signatures (`parent`, `receiver`, `end_line`), and neural vector fallback.
- **Accented Multilingual Confirmation (`src/mcp/tools/guidance_search.rs`)**:
  - Full diacritics and native language translation for skill proposal dialogs (`ask_question`).

## [1.8.12] - 2026-10-23

### 🛡️ Grill-Me Protocol & Plan Approval Separation
- **Question Response & Choice Hard-Block (`src/mcp/tools/gate_approval.rs`)**:
  - Blocked `approve_plan` when `user_message` contains `ask_question` option outputs (`A1:`, `A2:`) with `QUESTION_RESPONSE_NOT_PLAN_APPROVAL`.
  - Blocked `approve_plan` justifications citing question answers/choices ("chọn phương án", "chọn đáp án", "ask_question", "trả lời câu hỏi") with `QUESTION_CHOICE_NOT_PLAN_APPROVAL`.
  - Removed misleading error message text `(or trigger ask_question only if interactive choice is needed)`.
- **Pre-Approval Gate Integrity (`src/mcp/tools/gate.rs`)**:
  - Removed premature `state.approve_plan()` call prior to `handle_approve_plan` validation.
- **Protocol Enforcement (`src/catalog/rules.rs`, `AGENTS.md`, `GEMINI.md`)**:
  - Codified `SIMULTANEOUS_PLAN_AND_QUESTION_PROHIBITED` and `FALSE_PLAN_APPROVAL_PROHIBITED`.
  - Enforced interactive interviews (`/grill-me`) to finish in separate turns before publishing `implementation_plan.md` in a standalone turn with `RequestFeedback: true`.
- **Test Coverage (`src/mcp/tests_gui_approval.rs`)**:
  - Added unit tests for question response blocking, choice justification blocking, and error string sanitation.

## [1.8.5] - 2026-10-05

### 🛡️ Project Root Detection & Git Boundary Protection
- **Git Repository Boundary Anchor (`src/dashboard/projects_path.rs`)**:
  - Bound Priority 1 search by the nearest `.git` anchor to prevent ascending beyond the repository root when stray `.agent-context` directories exist in parent directories.
  - Outermost `.agent-context` resolution preserved within the enclosing repository boundaries for monorepo setups.
  - Added unit test `test_find_project_root_bounded_by_git`.

### 🧹 Dead Code Elimination & Compiler Lint Cleanliness
- **Crate-Wide Lint Cleanup (`src/main.rs`, codebase)**:
  - Removed `#![allow(dead_code, unused_imports)]` from `src/main.rs`.
  - Removed ~156 unused imports and unreferenced functions across 45 files, scoping test and platform utilities behind `#[cfg(test)]` or targeted `#[allow(dead_code)]`.
  - Added missing `pub mod exclusion;` module declaration to `benches/performance.rs`.
  - Achieved 0 warnings across `cargo check --all-targets` and `cargo check --benches`.

### 🧩 MCP Tool Test Suite Modularization (< 300 LOC)
- **Monolith Test Split (`src/mcp/`)**:
  - Decomposed monolithic `src/mcp/tools_tests.rs` (1,355 LOC) into targeted modular test files strictly adhering to the < 300 LOC hard cap:
    - `src/mcp/tools_arch_tests.rs` (167 LOC)
    - `src/mcp/tools_gate_tests.rs` (259 LOC)
    - `src/mcp/tools_context_tests.rs` (252 LOC)
    - `src/mcp/tools_context_tree_tests.rs` (78 LOC)
    - `src/mcp/tools_guidance_tests.rs` (206 LOC)
    - `src/mcp/tools_skills_select_tests.rs` (121 LOC)
    - `src/mcp/tools_session_tests.rs` (216 LOC)
    - Consolidated path traversal and detection tests into `src/mcp/tools_path_tests.rs` (140 LOC).
  - Preserved 100% test coverage with all 324 unit tests passing.

### 🎨 Dashboard Stylesheet Modularization
- **Modular CSS Domain Sheets (`src/dashboard_src/css/`, `src/dashboard/router.rs`)**:
  - Split 3,027-line `dashboard.css` into 6 domain-scoped stylesheets under `src/dashboard_src/css/` (`variables.css`, `layout.css`, `charts.css`, `components.css`, `actions.css`, `hud.css`) imported via `dashboard.css`.
  - Added `/css/*` asset route to tiny_http router in `src/dashboard/router.rs`.
  - Added asset embed unit test `test_dashboard_css_assets_embedded` in `src/dashboard/mod.rs`.

### 📖 CLI Help & Documentation Synchronization
- **CLI Options Parity (`src/main.rs`, `docs/ARCHITECTURE.md`)**:
  - Synced `--help` usage output with all handled CLI flags (`--reindex`, `--build-manifest`, `--session-start`, `--re-gate`, `--daemon`, `--proxy`).
  - Updated `docs/ARCHITECTURE.md` module maps (`cli/`, `client/`, `config/`, `dashboard/`, `mcp/db/`, `ml/worker/`), Linux and macOS system tray paths, and CLI flags reference table.

## [1.8.4] - 2026-10-01

### ⚡ MCP Tool Output Compression & Surgical Patch Safety
- **Fenced Code Block Preservation (`src/optimizer/compressor.rs`)**:
  - Guaranteed byte-exact preservation of whitespace, indentation, and blank lines inside markdown code blocks (` ``` `).
  - Prevents line-number shifts and whitespace corruption during agent file edits with `replace_file_content`.
- **AST Skeletonizer Zero-Fluff Formatting (`src/mcp/tools/context_read.rs`, `context_read_cluster.rs`)**:
  - Replaced multi-line promotional blockquotes and ASCII banners with a clean single-line status trailer:
    `[ag: AST Structural Skeleton ({total_lines} lines) | Token Saver Mode: use target_symbol or line range for full body]`.
  - Streamlined Zoom Read and cluster read outputs to maximize token efficiency for agent reasoning.
- **Target-Matched Section & Skill Slicing (`src/catalog/slicing.rs`, `src/mcp/tools/guidance_docs.rs`)**:
  - Enforced an ~800 token (~3,200 chars) budget cap across documentation sections.
  - Removed artificial score bias for generic overview headers; technical keyword matches take priority.
  - Stripped relevance score noise from section headers, returning clean `#### {title}` markdown.
  - Extended `handle_get` to accept task/query context and return surgical section slices.

### 🧠 Embed ML Subsystem Zero-Alloc & Vector Math Acceleration
- **Zero-Allocation Tokenizer Execution (`src/ml/embeddings/quantized.rs`, `candle_bert.rs`)**:
  - Pre-configured truncation parameters once during model loading (`load_from_dir` / `load_or_download`).
  - Completely eliminated per-batch and per-call `tokenizer.clone()` heap allocations, passing `&self.tokenizer` directly to inference.
- **Single-Pass SIMD Vector Math (`src/ml/embeddings/device.rs`)**:
  - Optimized `cosine_similarity` from 3 separate iterator passes down to a single interleaved cache-friendly loop with a single `sqrt()` call.
  - Added inline `dot_similarity` fast-path for unit-normalized vectors (norm = 1.0).
- **ML Worker Parity (`src/ml/worker/handlers.rs`)**:
  - Upgraded `slice_sections_neural` with `dot_similarity` scoring, ~800 token budget capping, and clean header formatting.

### 🏎️ Search & Dashboard Latency Optimizations
- **KPI Metric Accuracy (`src/dashboard_src/js/render/chart/kpi.js`)**:
  - Fixed call-weighted average latency calculation (`sum(avg_duration * calls) / totalCalls`) in dashboard KPI widgets.
- **Search Cascade Reordering (`src/context/search/mod.rs`)**:
  - Prioritized SQLite Content FTS5 (BM25) before neural vector queries; computed query embeddings once and shared across symbol and chunk tables.
- **Cross-Encoder Early Exit (`src/ml/llm_selector.rs`)**:
  - Reduced candidate count to 4 and added high-confidence early-exit bypass to skip CPU cross-encoder when top hit score >= 0.88 with 0.12 lead.
- **Decoupled Housekeeping (`src/mcp/db/logger.rs`, `src/mcp/tools/helpers.rs`)**:
  - Decoupled DB log pruning to background thread `ag-db-pruner`.
  - Optimized `ensure_indexed` polling from 50ms to 10ms slices.

## [1.7.5] - 2026-09-23

### 📊 Dynamic Phase Cadence & Multi-Stage Lifecycle Recognition
- **Intelligent Phase Inference (`src/mcp/tools/pipeline.rs`, `src/mcp/tools/mod.rs`)**:
  - Automatically infers the active development phase (`fix`, `test`, `review`, `refactor`, `build`, `plan`) from the task prompt intent even when callers default to `phase="plan"`.
  - Normalizes lifecycle synonyms (`implement` -> `build`, `debug`/`bugfix` -> `fix`, `verify`/`test_recheck` -> `test`, `audit` -> `review`, `decompose` -> `refactor`).
  - Added Karpathy-aligned defect remediation rules for `"fix" | "debug"` in `src/catalog/rules.rs`.
- **Comprehensive Lifecycle Cadence Aggregation (`src/dashboard/stats_query_aggregates.rs`)**:
  - Rewired `query_phase_and_gov` to aggregate lifecycle actions across BOTH `task_pipeline` and `workflow_gate` / `guidance`.
  - Code edit authorizations (`authorize_edit`) contribute to `Build` cadence, test verifications (`verify`, `pass_verification`) contribute to `Test` cadence, and stage advances (`advance`, `set_stage`) dynamically increment `Build`, `Review`, `Test`, or `Fix`.
  - Solved the issue where Phase Cadence was permanently stuck displaying 100% `Plan`.
- **Dashboard UI & Protocol Alignment (`src/dashboard_src/index.html`, `CLAUDE.md`, `src/mcp/templates.rs`)**:
  - Updated section header to `Phase Cadence (Workflow Lifecycle)` in English and Vietnamese dictionaries.
  - Updated protocol templates across all IDEs to document full lifecycle phase options (`plan | build | test | debug | review | refactor`).

### 🧹 Unified Cache, Documentation & Temp Artifact Exclusion Engine
- **Centralized Exclusion Module (`src/context/exclusion.rs`)**:
  - Implemented a unified O(1)/slice exclusion filter covering all common language runtimes, build systems, package managers, virtual environments, temporary artifact directories, documentation, and data dumps.
  - Excluded directories: Python (`__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.tox`, `.nox`, `.hypothesis`, `.venv`, `venv`, `env`), Node/Web (`node_modules`, `.next`, `.nuxt`, `.turbo`, `.svelte-kit`, `.parcel-cache`, `.docusaurus`, `.vuepress`, `.output`, `dist`, `build`, `out`, `coverage`, `.nyc_output`, `.yarn`), Rust & Native (`target`, `.gradle`, `.dart_tool`, `cmake-build-debug`, `cmake-build-release`, `CMakeFiles`, `.idea`, `.vscode`, `.vs`), and Generic Temp (`tmp`, `temp`, `.temp`, `.cache`, `cache`, `.agent-context`, `.git`, `.svn`, `.hg`).
  - Excluded documentation & text: Markdown (`.md`, `.markdown`, `.mdown`, `.mkdn`), plain text (`.txt`, `.text`, `.rst`, `.adoc`, `.asciidoc`, `.pdf`, `.rtf`), and metadata files (`LICENSE`, `COPYING`, `AUTHORS`). Users/agents read docs directly on demand without polluting the code graph.
  - Excluded data dumps & notebooks: Tabular files (`.csv`, `.tsv`, `.jsonl`, `.ndjson`, `.parquet`), Jupyter notebooks (`.ipynb`), and diagrams (`.drawio`, `.excalidraw`).
  - Retained structured configuration files: Essential workspace configs (`.json`, `.toml`, `.yaml`, `.yml`, `.xml`, `.ini`, `.env`, `.properties`, `.conf`) remain fully indexed to power workspace federation and project detection.
  - Excluded extensions & files: Bytecode & binaries (`.pyc`, `.pyo`, `.pyd`, `.class`, `.so`, `.dll`, `.dylib`, `.exe`, `.bin`, `.obj`, `.o`, `.a`, `.lib`, `.wasm`), temp/backups (`.tmp`, `.temp`, `.swp`, `.swo`, `.bak`, `.orig`), archives, media, fonts, databases/logs, minified files/source maps, and lockfiles (`package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `bun.lockb`, `Cargo.lock`, etc.).
- **Subtree Pruning at Directory Scanner (`src/context/scanner.rs`)**:
  - `WalkBuilder` filter hook automatically halts subtree descent upon encountering any excluded directory, completely eliminating unnecessary filesystem traversals and I/O overhead.
- **Incremental Indexer & AST Invalidation Guards (`src/context/indexer/mod.rs`, `invalidator.rs`)**:
  - Indexer skips content extraction and purges any excluded paths submitted via specific batch queries.
  - Invalidator short-circuits dirty checks and file synchronization within <0.1ms for any excluded path.
- **Background File Watcher Optimization (`src/context/watcher.rs`)**:
  - Rewired `is_relevant_path` directly to the centralized exclusion engine, preventing debounced background re-indexing churn when dev servers modify cache or temp files.
- **Automated Graph Database Housekeeping (`src/context/db/storage.rs`)**:
  - `prune_orphaned_files` cleans up both deleted files and legacy indexed files that match the exclusion rules, keeping `.agent-context/code_graph.db` lean and compact.
- **Cold-Start Search Synchronization Guard (`src/mcp/tools/helpers.rs`)**:
  - `ensure_indexed` gracefully coordinates with non-blocking cold-start background indexing (up to 2s timeout) to guarantee accurate search results on newly opened projects without empty false negatives.

## [1.7.4] - 2026-09-21

### 🚀 Non-Blocking Cold-Start Indexing & SQLite Batch Transactions
- **Non-Blocking JIT Cold Start (`src/context/graph_rag/jit_sync.rs`)**:
  - Automatically detects unindexed / cold-start projects (`is_cold_start`) and spawns initial full repository indexing into a detached background thread.
  - Initial MCP tool calls (`task_pipeline`, `project_context`) respond immediately (< 50ms) instead of blocking the request thread.
  - Implemented `INDEXING_IN_PROGRESS` concurrency guard (`RwLock<HashSet<PathBuf>>`) to eliminate redundant background indexing tasks when multiple concurrent tool calls arrive simultaneously.
- **SQLite Batch Transaction Acceleration (`src/context/indexer/batch.rs`, `mod.rs`)**:
  - Groups symbol, edge, and content chunk insertions into batched transactions (`BEGIN TRANSACTION`, checkpoint every 50 files, `COMMIT`).
  - Delivers 50x-100x disk I/O throughput speedup on NTFS/ext4, eliminating the 60s request timeout and subsequent server state Mutex deadlock.

### 🛡️ Security, Antivirus Hardening & Clean CLI Execution
- **Eliminated Windows TEMP Execution (`scripts/install.ps1`, `src/mcp/config/upgrade.rs`)**:
  - Replaced all binary download, extraction, and staging paths from Windows `%TEMP%` (`AppData\Local\Temp`) to dedicated user application directory `$HOME\.agent-guidance\staging`.
  - Prevents false-positive malware / Trojan-dropper heuristic alerts on Windows Defender, CrowdStrike Falcon, and SentinelOne.
  - Automatically cleans up staging directory post-installation and post-upgrade.
- **Persistent User PATH & Immediate Session Availability (`scripts/install.ps1`)**:
  - Automatically adds `$localBin` (`%LOCALAPPDATA%\Programs\agent-guidance\bin`) to persistent User `PATH` via `[Environment]::SetEnvironmentVariable` and prepends to current session `$env:Path`.
  - Enables immediate invocation of `agent-guidance` from any terminal on clean-install machines without requiring shell restarts.
- **Automated Process Termination on Upgrade (`src/mcp/config/upgrade.rs`)**:
  - Leverages `sysinfo` to scan and terminate existing background `agent-guidance` daemon/process instances prior to downloading and overwriting binaries, releasing Windows file locks safely.

## [1.7.3] - 2026-09-17

### ⚡ Dashboard Auto-Update Optimization & Zero-Freeze Remediation
- **Adaptive 5s Polling Cadence (`src/dashboard_src/js/poll.js`, `state.js`)**:
  - Replaced unthrottled 1,000ms `setInterval` loop with chained `setTimeout` scheduling (`scheduleNextPoll()`).
  - Increased default interval to 5,000ms (5s) with strict in-flight execution guard, cutting periodic network traffic by 80% and preventing callback queue saturation.
- **Telemetry Data-Hash Dirty Checking (`src/dashboard_src/js/api.js`)**:
  - Implemented lightweight `computeDataHash(data)` fingerprinting across totals, active tools, and recent actions.
  - Bypasses all DOM re-renders when received telemetry is unchanged from the prior poll cycle, reducing unchanged poll CPU overhead to 0%.
  - Parallelized `/api/stats` and `/health` requests via `Promise.all`.
- **Render Deduplication (`src/dashboard_src/js/render/statsView.js`)**:
  - Removed duplicate `renderSkillsTable` execution within `renderDashboard`.
- **Chart SVG Filter & Fingerprint Optimization (`src/dashboard_src/js/render/chart/`)**:
  - Removed expensive SVG `<filter id="glow-violet">` with `<feGaussianBlur>` from `builders.js`, eliminating GPU and CPU software rasterization overhead.
  - Added hourly dataset fingerprint caching in `index.js` to avoid rebuilding the 17 KB SVG document when metrics haven't changed.
- **DOM Virtualization & Unmounting (`src/dashboard_src/js/main.js`, `fileContainerList.js`)**:
  - In `main.js`, automatically unmounts `#graph-symbol-list-container` when navigating away from `#graph`, removing 6,944 file cards from the document tree.
  - In `fileContainerList.js`, capped rendered cards to 30 items per directory group with overflow indicator, slashing document DOM size from 7,786 to 802 nodes (-89.7%).
  - Fully verified under 6x CPU throttling with Chrome DevTools: smooth 166 FPS avg (max frame 14ms), eliminating all UI and PC freezes on older hardware.

## [1.7.2] - 2026-09-15

### ⚡ System Performance Optimization & CPU Thread Reduction
- **Batched Learning Embeddings (`src/mcp/learnings/matching.rs`)**:
  - Replaced N sequential single-item neural forward passes in `get_semantic_relevant_learnings` with `model.embed_batch(&text_refs, Some("passage"), 32)`.
  - Accelerates Turn 1 `task_pipeline` semantic learning lookup from ~5.5s to < 50ms (~100x speedup).
- **Background Watcher Churn Fix (`src/context/watcher.rs`)**:
  - Guarded periodic GraphRAG updates with `if report.files_indexed > 0` and increased check interval from 30s to 60s.
  - Completely eliminates 2.85 MB `communities.json` disk write churn and unnecessary CPU wakeups when the repository is idle.
- **Search Query Debouncing & JIT Sync (`src/mcp/tools/helpers.rs`)**:
  - Replaced synchronous full incremental scans and unthrottled thread spawning with `jit_sync::ensure_fresh_graph(proj_path, 15)`.
  - Debounces search queries within 15s to serve instant sub-millisecond responses without disk re-scans.
- **Global CPU Thread Cap & Dashboard Worker Trimming**:
  - Initialized Rayon global thread pool capped at 4 worker threads (`AGENT_GUIDANCE_MAX_THREADS`, default: 4) in `src/main.rs`, replacing default allocation of `num_cpus` (16–32 threads).
  - Reduced dashboard worker threads from 4 to 2 in `src/dashboard/mod.rs`.
  - Cuts ~20–24 unnecessary OS thread handles and their stack memory.
- **GPU VRAM Preservation for ML**:
  - Retained `GpuSkillMatrix` and `eager_vram_warmup()` ensuring sub-0.1ms GPU matrix multiplication remains in VRAM.
  - CPU fallback operations are constrained to 4 worker threads, preventing 100% CPU lockups during batch embeddings.
- **Passive WAL Checkpoint Maintenance (`src/daemon/server.rs`)**:
  - Automatically triggers non-blocking `PRAGMA wal_checkpoint(PASSIVE);` on client disconnect to bound WAL file growth on `usage.db` and `code_graph.db`.

## [1.7.1] - 2026-09-15

### 📖 Clustered Token-Bounded Multi-File Read (`project_context`)
- **Single-Turn Clustered Multi-File Read**:
  - Implemented `project_context(operation="read", relative_paths=[...])` (with alias `cluster_read` / `read_cluster`) in `src/mcp/tools/context_read_cluster.rs`.
  - Enables agents to read multiple related files in 1 turn instead of issuing sequential single-file read calls.
- **Context Fidelity & Smart Token-Bounding**:
  - Modular files (< 300 LOC) retain 100% complete content with code fences and language syntax tagging.
  - Large files (> 300 LOC) automatically collapse to AST structural skeletons to avoid blowing out token windows.
  - Total output is clamped to a safety budget (default 800 LOC across cluster).
- **Direct Batch Gate Railing**:
  - Automatically appends a tailored `workflow_gate(action="authorize_edit", relative_paths=[...])` invocation snippet to the read output, guiding agents directly into 1-turn batch gate authorization.
- **Security & Cross-Platform Normalization**:
  - Enforces path traversal prevention (`..` rejection) and workspace boundary verification per file.
  - Normalizes file separators for Windows and Unix.

### ⚡ Batch Edit Authorization & Zero-Turn Pre-Authorization (`workflow_gate`)
- **Batch File Authorization (`action="authorize_edit"`)**:
  - Added support for `relative_paths: ["path1", "path2", ...]` (or `files: [...]`) in `workflow_gate(action="authorize_edit")`.
  - Replaced turn-by-turn per-file approval overhead with a single-turn batch authorization pipeline that evaluates path traversal, LOC limit (< 300 LOC), single-responsibility modular naming, and Code Graph Diff Impact Guard across all target files simultaneously.
  - Generates pre-edit rollback snapshots for each valid target file and aggregates results into a structured Markdown Table report (`PASSED`, `PARTIAL_PASSED`, or `BLOCKED`).
- **Zero-Turn Plan Approval Pre-Authorization (`action="approve_plan"`)**:
  - Extended `workflow_gate(action="approve_plan")` with `relative_paths: [...]`.
  - Upon user plan approval, automatically transitions stage to `Build` and pre-authorizes all planned files in 0 additional turns, allowing agents to commence code modifications immediately without file-by-file authorization calls.
- **Stage Advance Batch Pre-Authorization (`action="advance"`)**:
  - Supported `relative_paths: [...]` during stage advance into `Build`, verifying and authorizing all planned files in the same turn.
- **Clean Architecture & 300 LOC Cap Modular Decomposition**:
  - Decomposed monolithic `src/mcp/tools/gate_edit.rs` (previously 223 LOC) into focused sub-modules under 150 LOC each:
    - `src/mcp/tools/gate_edit_single.rs` (125 LOC): Evaluates single file safety, LOC limits, modular naming, and pre-edit snapshot creation.
    - `src/mcp/tools/gate_edit_batch.rs` (104 LOC): Batch iteration and aggregated markdown reporting.
    - `src/mcp/tools/gate_edit.rs` (191 LOC): Thin dispatch coordinator with target path normalization.
    - `src/mcp/tools/gate_approval.rs` (112 LOC): Plan approval and pre-authorization coordinator.
    - `src/mcp/tools/gate_stage.rs` (178 LOC): Stage advancement and pre-authorization coordinator.
    - `src/mcp/tools_gate_batch_tests.rs` (152 LOC): Dedicated unit test suite with 100% pass rate (5/5 tests).
- **Multi-Agent & IDE Protocol Synchronization**:
  - Updated Rule 4 across all agent protocol specifications (`AGENTS.md`, `GEMINI.md`, `CLAUDE.md`, `.cursor/rules/agent-guidance.mdc`, `.github/copilot-instructions.md`, `.agents/skills/agent-guidance/SKILL.md`, `.claude/skills/agent-guidance/SKILL.md`, `PROJECT-STANDARDS.md`).
  - Prohibits multi-turn sequential per-file authorization calls when file lists are known upfront in implementation plans.

## [1.7.0] - 2026-09-15

### 📦 Multi-File Context Bundling & Subgraph Packing (`subgraph_bundle`)
- **Single-Turn Multi-File Context Packing**:
  - Implemented `project_context(operation="subgraph_bundle")` (alias: `context_bundle`) in `src/mcp/tools/context_bundle.rs` and `src/context/graph_rag/subgraph_bundle.rs`.
  - Aggregates target symbol definition, 1-hop caller snippets, and 1-hop callee snippets into a single compact context bundle, eliminating 3-4 disjoint agent tool calls.
- **Strict Token-Bounded Budget Enforcement**:
  - Default 250 LOC budget clamp (`loc_budget`, clamped range 50..=500 LOC) distributed across target (35%), callers (35%), and callees (30%).
  - Single-pass $O(k)$ line truncation at 300 characters (`bundle_snippet_extractor.rs`) preventing minified or single-line files from blowing out token windows.
  - Safe omission banners (`// ... [N lines omitted] ...`) without synthetic line number artifacts.
- **Cross-Platform Path Normalization (Windows / Linux / macOS)**:
  - Unified POSIX `/` forward-slash output in markdown snippets and code banners across all operating systems.
  - SQLite queries utilize `REPLACE(file_path, '\\', '/') = ?2` to seamlessly match path separators on Windows and Unix platforms.
  - Filesystem resolution uses `build_safe_path` splitting on both slashes (`/` and `\`) and pushing segments sequentially to avoid literal backslash failures on Unix.
- **Accurate Graph Topology & Blast Radius Metrics**:
  - Preserves exact caller/callee counts and structural blast radius scores in headers even when LOC budget limits snippet bodies.
  - Query prioritizes known call lines (`(e.line IS NOT NULL) DESC`) and files matching exact path scopes (`ORDER BY (REPLACE(...) = ?2) DESC`).
  - Symmetric recursion filtering (`source_id != target_id`) excludes self-recursive duplicates on both callers and callees to maximize unique architectural context.
- **Security & Stale State Hardening**:
  - Robust path traversal prevention blocking relative directory navigation (`part != ".."`) and out-of-boundary paths.
  - Out-of-bounds guards protecting against stale SQLite line numbers when files shrink on disk (`start_line > total_lines`, `call_line > total_lines`).

### 🔍 Search Precision & Real-Time Write-Through AST Invalidation
- **Dynamic Inverse Document Frequency (IDF) Down-Weighting**:
  - Analyzes term frequency across all indexed project files in `src/context/search/idf.rs`.
  - Terms occurring in > 30% of codebase files (or ubiquitous keywords like `graph`, `project`, `config`, `state` occurring in > 20%) are down-weighted by a factor of `0.25x` to eliminate false-positive utility noise.
- **Search Intent Gating & Role Penalties**:
  - Distinguishes between `Logic`, `Guidance`, and `Universal` intent in `src/context/search/intent.rs`.
  - Guidance intent boosts markdown documentation 2.50x and dampens source code; Logic intent boosts source code 1.50x and dampens documentation.
  - Test files/fixtures are penalized by `0.40x` unless explicit test keywords are requested; utility files penalized by `0.70x`.
- **Targeted Write-Through AST Invalidation (<10ms)**:
  - Added `is_file_dirty` and `invalidate_and_sync_file` in `src/context/indexer/invalidator.rs`.
  - Immediately refreshes symbols and AST edges for touched files upon edit authorization (`workflow_gate`) without waiting for 5-second watcher debounce.

### 🌊 Lightweight Data Flow & Dynamic Trait Resolution
- **Intra-Procedural Dataflow Traversal**:
  - Added `data_flow_edges` table tracking parameter-to-call flow (`flows_into`) across statements.
  - Supports `project_context(operation="data_flow", query="<param_or_var>")` to trace parameter propagation across call sites.
- **Dynamic Trait & Interface Implementation Links**:
  - Trait resolver maps struct method implementations (`impl Trait for Struct`) to parent trait definitions with `implements_method` edges in `symbol_edges`.

### 📊 Cross-Session Skill Analytics & Contextual Boost
- **Historical Skill Tracking**:
  - Records project-specific skill invocations in `project_skill_analytics` table within `usage.db`.
  - `apply_analytics_boost` awards a frequency-based analytical bonus (+0.02 per invocation, clamped at +0.12) to prioritize domain-specific skills during candidate ranking.
  - Added `guidance(operation="analytics")` producing markdown summary tables of accumulated project skills.

### 🌐 Deep Graph Federation & Multi-Workspace Auto-Discovery
- **Monorepo & Multi-Workspace Auto-Detection**:
  - Implemented `auto_discover_workspaces` in `src/context/federation/workspace_detector.rs`.
  - Automatically identifies Cargo workspace members (`[workspace] members`), npm/pnpm workspaces, and Go work roots without requiring manual configuration files.
- **Federated Callers & Callees Traversal**:
  - `federated_search_callers` and `federated_search_callees` in `src/context/federation/federated_traversal.rs`.
  - Seamlessly queries secondary project code graphs and attaches clear namespace tags (`[repo:lib-name]`).

### 🔄 Continuous Learning Graph & Co-Change Evolutionary Coupling
- **Pairwise Co-Change Recording**:
  - Added `co_change_edges` table with normalized alphabetical pairs (`file_a < file_b`).
  - Automatically records co-edited files during `session_continuity(operation="save")`.
- **Predictive Forgotten File Sentinel**:
  - `predict_coupled_files` in `src/context/co_change/predictor.rs` identifies coupled files with $\ge 60\%$ historical co-change confidence.
  - Emits proactive warnings (`> [!TIP] Co-Change Coupling Alert`) in `workflow_gate(action="authorize_edit")` when an agent forgets to update an associated file or test suite.

### 🩺 Architecture Healing Sentinel
- **Circular Dependency Detection**:
  - Directed DFS algorithm in `src/context/healing/cycle_detector.rs` finds file-level dependency loops with rotation deduplication.
- **Dead & Orphan Symbol Scanning**:
  - `detect_orphan_symbols` in `src/context/healing/orphan_scanner.rs` identifies dead internal symbols (zero callers and zero callees).
  - Diagnostic insights automatically rendered in `project_context(operation="architecture")`.

### 💾 Distributed Graph Memory & Verified Snapshots
- **Graph Snapshot Pack & Unpack**:
  - Implemented `export_graph_snapshot` and `import_graph_snapshot` in `src/context/distributed/snapshot.rs`.
  - Includes SQLite WAL flush (`PRAGMA wal_checkpoint(TRUNCATE)`), streaming checksum calculation, pre-installation `PRAGMA quick_check;` validation, and atomic file replacement.
  - Enables zero-latency GraphRAG cache sharing across distributed agents and CI/CD pipelines.

## [1.6.2] - 2026-09-14

### 🕸️ Multi-Mode GraphRAG Visualizer & File Function Drill-Down
- **Mode 1: File Dependencies (1-N & N-1)**:
  - File-to-file architecture graph aggregating symbol references and semantic relationships.
  - Interactive Subgraph Isolation on file selection, with dedicated Inspector breakdown of incoming dependents (N-1) and outgoing dependencies (1-N).
  - Directory & File Container Navigator (`#graph-symbol-list-container`) with smooth pan/zoom auto-centering.
  - Enhanced layout with 120px node repulsion, 300px edge distance, default orphan culling, anti-distortion `ResizeObserver`, and background click-to-reset.
- **Mode 2: File Functions Drill-Down & 'Show All' View**:
  - High-precision function call graph with directed caller/callee arrows (outgoing neon cyan, incoming purple/orange) and central aura container.
  - Added global `'Show all'` view (`/api/graph?view=file_functions&file=all`) mapping cross-file call relationships across the entire codebase.
- **Searchable File Combobox (`fileCombobox.js`)**:
  - Filter files and folders dynamically with real-time fuzzy/substring search and keyboard navigation.
  - Pinned `'Show all'` option for instant access to global call graphs.
- **Visual Clarity & 10% Dim Capacity**:
  - Standardized dim opacity across all canvas renderers: non-selected/unrelated nodes and edges dim to 10% (`globalAlpha = 0.10`) while selected subgraphs retain 100% brightness.
- **Enforced Explicit Project Selection**:
  - Resolved issue where viewing the graph with "Global (All Projects)" active fell back to an arbitrary default directory.
  - Backend strictly requires explicit project selection via `parse_graph_query`, returning `PROJECT_REQUIRED` payload.
  - Web UI renders a clean, friendly empty-state prompt (`📂 Select a Project to View Graph` / `Vui lòng chọn một dự án để xem đồ thị`) guiding users to select a project from the dropdown.
- **Strict Multi-Stage ML Skill Query Filtering**:
  - Hardened `guidance(operation="search")` against spurious skill proposals on generic maintenance actions (version bumps, docs updates).
  - Added action/intent matching prerequisites, raised Cross-Encoder confidence threshold to 0.65, and automatically suppressed `SKILL_PROPOSAL` prompts when zero relevant skills match.
- **Full Bilingual i18n Parity**:
  - 100% key synchronization between English (`en/graph.js`) and Vietnamese (`vi/graph.js`) across toolbars, navigators, inspectors, search, and metrics.

## [1.6.1] - 2026-09-14

### GraphRAG Vector Context Gating & Precision Action-Aware Skill Engine
- **Stage 1.5 GraphRAG Context Gating**:
  - Implemented `apply_graphrag_context_gating` in `src/ml/skill_graphrag_gate.rs` to validate candidate skills against codebase context before Cross-Encoder re-ranking.
  - Added Max-Pooling comparison against Top-K Symbol and Code Chunk vectors extracted from `CodeGraphDb`.
  - Implemented soft-gating bonus (`+0.4 * max_sim`) for contextually aligned skills and penalty dampening for low similarity (< 0.25), eliminating sprawling/hallucinatory skill recommendations.
  - Implemented graceful bypass for universal meta queries (`git`, `test`, `workflow`, `review`, `doc`) and unindexed projects.
- **Action-Aware Skill Proposal & Stop-Word Filtering**:
  - Implemented shared `is_generic_skill_stopword` in `src/ml/mod.rs` to filter out conversational and system stop-words (`skill`, `select_skill`, `guidance`, `agent`, `action`, `user`, etc.) from ranking bonuses and candidate bypasses across both vector search and lexical fallback.
  - Enhanced `keyword_fallback` in `src/ml/llm_selector.rs` to enforce strict action and intent relevance, requiring explicit matches in `action_triggers`, `triggers`, `intent`, or skill names, preventing unprompted or spurious skill proposals.
  - Updated `guidance_search.rs` to suppress `SKILL_PROPOSAL` and `ask_question` user prompts when no relevant skill matches the user's action, allowing agents to proceed smoothly without unnecessary interruptions.
  - Updated `task_pipeline` in `src/mcp/tools/pipeline.rs` to guide agents directly into planning when no skills are matched.
- **Context Vector Extraction**:
  - Added modular `fetch_top_context_vectors` in `src/context/db/context_vector.rs` adhering to Clean Architecture and strict < 300 LOC limits.
- **MCP Tool Pipeline Refinement**:
  - Enhanced `guidance_search.rs` to seamlessly transition from a 2-Stage pipeline to a precision 3-Stage retrieval architecture.

## [1.6.0] - 2026-09-13

### UTF-8 Character Boundary Safety & Robust Multi-Byte String Truncation
- **Universal UTF-8 Safe Truncation Engine**:
  - Implemented `helpers::truncate_chars` and `helpers::truncate_bytes_safe` in `src/mcp/tools/helpers.rs` to guarantee that string truncation operations never slice in the middle of multi-byte UTF-8 character boundaries (e.g. em-dash `—`, Vietnamese diacritics, CJK characters, emojis).
  - Replaced all raw byte index string slicing (`[..35]`, `[..60]`, `[..100]`) across `src/mcp/tools/` (`guidance_search.rs`, `skills_gate.rs`, `mod.rs`, `context_symbols.rs`) with character-boundary safe helpers.
  - Normalized unicode dashes (`—`, `–`) to standard ASCII `-` in skill descriptions and proposal generation.
- **AST Parser Line Counting Hardening**:
  - Refactored `line_number` calculations in `src/context/ast/polyglot.rs`, `src/context/ast/manifests.rs`, and `src/context/ast/database.rs` to count `b'\n'` on raw byte slices (`as_bytes()[..limit]`), eliminating char boundary panic risks on non-ASCII codebases.
- **Automated Verification**:
  - Added unit test `test_unicode_char_boundary_safety` in `skills_tests.rs` verifying resilience against multi-byte em-dashes, accented Vietnamese sentences, and unicode skill proposals.

## [1.5.9] - 2026-09-10

### Polyglot AST, HUD Radial Spacing, Binary Signing & Provenance Fingerprinting
- **Deep Polyglot & Database Code Graph Engine**:
  - Full pure-Rust AST extractors for frontend components (`Vue` SFCs with setup/templates, `Svelte`, `Astro`, `Html`, `Css`) and database schemas (`Sql` tables/views/procedures/FKs, `Prisma` models/relations, and `Graphql` types).
  - Emits component file stems (`Button.vue` -> `Button`), scoped cross-file reference links, `@import` and `@use` resolution, receiver-aware edges, call lines, confidence, and categories.
  - Extended SQLite persistence (`symbols` and `symbol_edges`) with resilient backwards-compatible fallback queries.
- **HUD Architecture Visualizer Spacing & Scaling Refinements**:
  - Increased radial spacing between nodes via wider Fermat spiral dispersion (`35 + 32*sqrt(i)`), macro community anchor expansion (`0.42`), boosted LinLog repulsion, and expanded anti-collision push buffers (`+56px`, push factor `0.75`) without linker stretching.
  - Scaled down node circle radii by ~40% (`[3.2, 9.0]px`) and label font size down to `7-10px` with tight LOD culling.
- **Cross-Platform Binary Signing & Windows PE Provenance**:
  - Embedded Windows PE Version Information (Publisher: `Jun Mystery <darkzeuslk@gmail.com>`, Product, Description, Copyright, Version) and modern `asInvoker` application manifest with Windows 10/11 compatibility GUIDs into PE headers via `build.rs` to prevent Windows Defender / SmartScreen heuristic false positives.
  - Provided automated Windows Authenticode signing with RFC-3161 timestamping and `TrustedPublisher` enrollment ([`scripts/sign-binary.ps1`](scripts/sign-binary.ps1)).
  - Provided unified Unix signing script ([`scripts/sign-binary.sh`](scripts/sign-binary.sh)) supporting macOS `codesign` (hardened runtime ad-hoc / Apple Developer ID) and Linux GPG detached signatures + SHA-256/SHA-512 manifests.
- **CLI Security Fingerprint & Provenance Command**:
  - Added `--fingerprint` and `--verify-signature` CLI options with zero-dependency pure-Rust SHA-256 hashing and platform digital signature inspection.
- **Telemetry Chart Overhaul & Local System Time Correlation**:
  - Replaced legacy payload wave chart with "Agent Invocations & Latency Wave" correlating hourly tool invocations (left Y-axis) with average execution latency in milliseconds (right Y-axis).
  - Dynamically aligns chart time buckets with client system time across the last 24 hours.
  - Enhanced dark mode readability with `#38bdf8` right Y-axis values.
- **Multi-Repository Project Root Resolution & Pruning**:
  - Resolved tracked project indexing to always detect project root boundaries via `.agent-context/` or `.git/` anchors rather than recording nested subdirectories.
  - Added auto-pruning to clean redundant child directory records from registry when parent roots are recognized.
- **Strict Single Responsibility Decomposition (< 300 LOC Standard)**:
  - Decomposed `src/context/indexer/parsers.rs` into `edge_parser.rs` and `doc_data.rs`.
  - Decomposed `src/dashboard/graph.rs` into `graph_query.rs`.
- **Automated Remote GitHub Actions Release Workflow**:
  - Integrated automated Windows, macOS, and Linux binary signing, fingerprint logging, and release asset packaging into [`.github/workflows/release.yml`](.github/workflows/release.yml).

## [1.5.8] - 2026-09-10

### Strict Modularity (< 300 LOC), Silent Tray Launch & Dashboard Polish
- **Strict `< 300 LOC` Modularity Standard & Repository Decomposition**:
  - Audited and decomposed all files in the 200–300 LOC range across the codebase; zero production source files exceed 250 LOC.
  - Refactored 12 monolithic targets into modular single-responsibility submodules:
    - `src/catalog/indexer/` (`document.rs`, `passage.rs`, `inference.rs`, `extractor.rs`, `tests.rs`, `mod.rs`)
    - `src/context/db/schema/` (`core.rs`, `graph.rs`, `content.rs`, `mod.rs`)
    - `src/mcp/router/` (`tools.rs`, `mod.rs`)
    - `src/mcp/tools/` (`skills_gate.rs`, `skills_resolver.rs`, `skills.rs`)
    - `src/mcp/config/` (`setup_cli.rs`, `setup_targets.rs`, `rules_cleaner.rs`, `setup.rs`, `rules.rs`)
    - `src/dashboard/` (`router.rs`, `stats_query_aggregates.rs`, `projects_path.rs`, `projects_prune.rs`, `projects.rs`, `stats_query.rs`, `mod.rs`)
    - `src/optimizer/` (`skeleton_slice.rs`, `skeleton.rs`)
    - Dashboard Frontend (`sidebar.js`, `projectSelect.js`, `actionsStream.js`, `actionsView.js`, `main.js`)
  - Preserved 100% public APIs, re-exports (`pub use`), and test coverage (192 unit tests passing).
- **Tray Platform Silent Dashboard Launch**:
  - Fixed Windows tray menu "Open Dashboard" to launch default web browser directly without opening a flashing CMD / command prompt window.
- **Universal Dashboard Scrollbar & UI Polish**:
  - Implemented custom modern universal scrollbars (`::-webkit-scrollbar` and `scrollbar-width: thin`) across all dashboard views, modals, and tables.
  - Removed outdated "Latency" column from Actions & Recent Calls live stream table and justified column widths.
  - Justified table layouts across live stream and breakdown views.
  - Corrected timestamps on Agent Context Ingestion Velocity & Payload Wave chart.
- **Skill Proposal Formatting & Tracking**:
  - Standardized skill proposals for `ask_question` tool to format options as `"{name} - {short_desc}"` with short descriptions (<= 38 chars) and `is_multi_select: true`.
  - Enhanced Top Skills analytics to record skills invoked via both `select_skills` and `select_skill`.
  - Synchronized execution lifecycle across `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `PROJECT-STANDARDS.md`, and IDE rules.

## [1.5.7] - 2026-09-10

### Configurable Tree Depth & Codebase Hardening
- **Configurable `project_context(operation="tree")`**:
  - Added `max_depth` parameter (default: 3, clamped range: 1..=5) to directory tree scanning in `context.rs`.
  - Added comprehensive unit tests in `src/mcp/tools_tests.rs` verifying default depth, custom depth, and boundary clamping.
- **Router & MCP Surface Alignment**:
  - Added `user_confirmed` (boolean) and `user_message` (string) to `select_skills` JSON-RPC tool input schema in `src/mcp/router/mod.rs`.
  - Fixed residual `agent-guidance-mcp` string in `src/main.rs` and `agent-guidance-mcp_task_pipeline` in `src/mcp/router/resources.rs`.
  - Synchronized `session_continuity` parameter names in documentation (`learning`, `category`, `pinned`, `next_action`).
  - Replaced phantom `guidance://` resources in documentation with the real 5 static URIs + `standards://skill/{name}`.
  - Updated Tool Gate Status table in `docs/ARCHITECTURE.md` and project context documentation (removed prefixes, updated 6-phase search cascade, fixed `view_mode` enum).
- **Modularity Gate & Standards Synchronization**:
  - Expanded `gate_edit_modularity.rs` to enforce all 40 compound plural container suffixes across programming languages.
  - Fixed duplicate header in `PROJECT-STANDARDS.md` and synchronized 40 suffix patterns across `PROJECT-STANDARDS.md`, `AGENTS.md`, and `GEMINI.md`.

## [1.5.6] - 2026-09-09

### Real-Time MCP Crash/Diagnostics Engine & Architecture Graph Visual Overhaul
- **Real-Time Crash & Diagnostics Engine (`mcp_logger.rs`)**:
  - Global `std::panic::set_hook` capturing panic payload, location `[file:line:column]`, and unmasked backtraces via `std::backtrace::Backtrace::force_capture()`.
  - Double-write architecture: High-speed SQLite persistence in `mcp_logs` table + Emergency fallback file `~/.agent-guidance/logs/crash.log` with unbuffered `sync_all()` hardware fsync.
  - Multi-tier retention policies (Crash: 30 days, Error: 14 days, Warn: 7 days, Info: 3 days) with 10,000-entry FIFO rolling quota and 5-file rotating crash log cap.
  - STDIO EOF & Pipe Disconnection Detection: Distinguishes between clean IDE disconnects and I/O stream failures.
- **Web Dashboard Diagnostics (`--dashboard` / `#logs`)**:
  - Added new `⚠️ Diagnostics` view with real-time KPI stat cards (Crashes, Errors, Warnings, Total).
  - Multi-level quick filter pills (`All`, `💥 Crashes`, `❌ Errors`, `⚠️ Warnings`) and real-time substring search across messages, sources, and stack traces.
  - Interactive collapsible drawer to inspect complete runtime stack traces, error context, and execution metadata.
  - Integrated with automated `--cleanup` and interactive `🧹 Clear` action.
- **Architecture Graph `#graph` Visual Overhaul**:
  - **Spacious Node Layout**: Replaced overlapping radial distribution with Fermat spiral (phyllotaxis) initial placement, tuned ForceAtlas2 edge rest lengths (95–115px), softened repulsion falloff, and widened community macro separation.
  - **Zero Label Collision**: Implemented greedy bounding-box label collision culling, multi-tier Zoom Level-of-Detail (LOD), dynamic top ~12% hub detection, and dark contrast halos (`strokeText` 3.5px) for 100% readable text labels.
  - **Silky Fiber Linkers & Rapid Photons**: Redesigned graph linkers as delicate, translucent optical fibers (0.5px–0.65px) with graceful Bezier draping and tuned photon comet pulses with neon glow trails.

## [1.5.5] - 2026-09-09

### Detached Singleton Daemon, 60s Idle Cooldown & Resilient Multi-IDE Architecture
- **True Detached Background Daemon**: Decoupled Master Daemon from IDE parent process trees using Windows `DETACHED_PROCESS` and `CREATE_NO_WINDOW`. Closing or reloading any IDE never terminates the daemon, eliminating fate-sharing crashes (`0xc0000409`).
- **60s Idle Cooldown Lifecycle**: Ref-counted active connections via `ACTIVE_CLIENTS`. When all IDE sessions disconnect, the daemon enters a 60-second cooldown timer. If an IDE connects within 60s, shutdown is cancelled; if 60s expires with zero connections, daemon cleanly shuts down.
- **Sync ML Inference Queue**: Added `SyncMlQueue` with RAII `SyncMlPermit` limiting concurrent heavy ML embedding inference to 2 permits, preventing VRAM/RAM exhaustion when multiple IDEs search skills simultaneously.
- **Per-Project Isolated GraphRAG JIT Sync**: Converted single global sync timestamp into a per-project canonical path map (`PROJECT_LAST_SYNC: RwLock<HashMap<PathBuf, u64>>`), allowing independent repos to sync and update their code graphs without blocking each other.
- **CLI Guard & Zombie Elimination**: Added `--version` / `-v` flags for instant exit, guarded CLI flags to prevent accidental stdio hangs on invalid args, and upgraded `proxy_stream` to `tokio::select!` preventing zombie processes.

## [1.5.4] - 2026-09-09

### Singleton Shared MCP Daemon & Fast Thin Proxy
- **Auto-Negotiated Singleton Shared Daemon**: The first IDE/CLI automatically becomes the master daemon serving stdio and listening on Named Pipe / Unix Socket; subsequent IDE/CLI instances transparently launch as Thin Proxies (< 5MB RAM) with fast Win32 `ERROR_FILE_NOT_FOUND` bypass (< 0.1ms).
- **Background Auto-Warmup**: Added background auto-warmup thread spawned on stdio MCP connection without blocking handshake; responses serve in < 2ms via Fast-Path, seamlessly upgrading to Candle BERT vector cosine similarity and Cross-Encoder neural reranking once models are in memory across all IDEs.
- **Robust Precomputed Cache & GraphRAG Auto-Sync**: Eliminated multi-minute CPU embedding stalls by leveraging precomputed skill vectors when count matches, and auto-triggered code graph indexing on Turn 1 pipeline activation.
- **Global Concurrency & Resource Queue**: Global semaphore limiting concurrent tool execution to 4 permits and Rayon ThreadPool limiting ML vector search & neural reranking to 2 worker threads, preventing CPU/GPU starvation.
- **Always-On Embedded Dashboard**: Master daemon automatically launches the embedded HTTP analytics dashboard in the background on default port 11997 (customizable via CLI `--port` / `--dashboard-port` or `AGENT_GUIDANCE_DASHBOARD_PORT`), accessible anytime an instance is running.

## [1.5.3] - 2026-09-09

### Automated Snapshot Retention & Cleanup
- **Snapshot TTL & LRU Pruning**: Added automatic background cleanup in `src/mcp/snapshots.rs` enforcing a 7-day TTL expiration policy and a maximum of 20 session snapshot folders.
- **Backward Compatibility**: Modularized snapshot lifecycle methods and re-exported clean APIs in `src/mcp/impact.rs`.

### Multi-Client MCP Auto-Registration & Verification
- **VS Code CLI Registration**: Integrated automatic registration via `code --add-mcp` across Windows and Unix install scripts and Rust `--setup` command.
- **Cursor MCP Support**: Added global `~/.cursor/mcp.json` and `%APPDATA%\Cursor\User\mcp.json` auto-configuration and verification.
- **Claude Code CLI Registration**: Integrated user-scoped registration via `claude mcp add --scope user agent-guidance -- <bin>`.
- **ChatGPT / OpenAI Codex Integration**: Added official `~/.codex/config.toml` TOML generator, CLI registration via `codex mcp add`, and verification in `agent-guidance --verify-setup`.

### IDE GUI Plan Approval & Gate Flow Fixes
- **GUI Approval Detection**: Expanded `process_user_message` to recognize IDE-generated approval signals (`The user has approved this document`, `Proceeded with Implementation Plan`, `Comments on artifact URI:`, `proceed with`).
- **Zero-Turn Approval Ingestion in Pipeline**: `task_pipeline` automatically senses GUI approval messages and transitions to `Build` without wiping plan approval state.
- **Flexible Workflow Gate**: Added support for `plan_approved: true` in `set_stage` / `advance`, added `"advance_stage"` alias, and eliminated aggressive mandatory `ask_question` prompting.

### Architecture Graph Layout & Viewport Fixes
- **Concentric Layout Engine**: Re-centered ForceAtlas2 simulation coordinates to `(0, 0)` and partitioned orphan nodes into clean concentric orbital rings, eliminating off-center drift and circle distortions.
- **Dynamic Auto-Fit Viewport**: Implemented `fitToView` viewport calculations with auto-centering on graph load, fit reset, and filter changes.
- **Community Aura Bounding**: Capped community boundary radii to prevent outlier nodes from blowing up cluster auras.

## [1.5.2] - 2026-09-08

### AI Agent Direct Orchestration for GraphRAG Semantic Layer
- **Semantic Edges & Domain Summaries Schema**: Added `semantic_edges`, `domain_summaries`, and FTS5 virtual tables with SQLite triggers ensuring real-time bidirectional synchronization.
- **Agent Context Enrichment Tools**: Added `project_context(operation="enrich_graph")` and `project_context(operation="semantic_query")` enabling autonomous agents to inject high-level architectural insights and semantic relations directly into the GraphRAG knowledge base without relying on external MCP layers.
- **Drift & Local Search Semantic Integration**: Integrated semantic domain summaries and agent-curated edges into DRIFT and Local GraphRAG search pipelines.

### Dashboard Real-Time Capabilities & Visual Enhancements
- **Top Skills Real-Time Polling**: Added auto-refresh polling on the Top Skills tab with `visibilitychange` lifecycle pause/resume, zero-flicker table rendering, and dynamic `skills-poll` status badge.
- **Interactive Force-Directed Canvas**: Added animated dotted semantic edges with energy particles (`#ec4899`), dynamic responsive auto-centering, and layout optimization.
- **Project Duplication & Normalization Fix**: Fixed project path partition casing bug (`e:` vs `E:`) to guarantee unique project identity across Windows drive letters.
- **Skills Vector Index Refresh**: Recomputed and refreshed full Candle-BERT semantic vector index for all 440 skills.

## [1.5.1] - 2026-09-08

### Bounded Line Range Read & Indentation Preservation
- **Explicit Line Slicing**: Added `start_line` and `end_line` parameters to `project_context(operation="read")` allowing exact range reads up to 300 LOC.
- **Line Numbering Format**: Each line is output with `L{line_no}: <content>` format for precise AI location targeting.
- **Whitespace & Indentation Integrity**: Fully preserved whitespace and indentation structure across all bounded reads; added automated warnings for indentation-sensitive languages (`.py`, `.yaml`, `.yml`, `Makefile`, `.nim`).

### Guidance Protocol & Emoji Removal
- **Emoji-Free MCP Surface**: Removed all decorative emojis from MCP guidance messages, templates, rules, and CLI tools across the repository to ensure strict token efficiency and clean markdown parsing.

## [1.5.0] - 2026-09-08

### ⚡ Int8 Quantized Vector Acceleration with DirectML/CUDA (Proposal 10)
- **Hardware Execution Providers**: Opportunistic GPU acceleration via **Microsoft DirectML** (DirectX 12 on Windows across AMD, Intel, and NVIDIA GPUs) and **NVIDIA CUDA**, with zero-cost AVX2/SIMD CPU baseline fallback.
- **Int8 Quantized Inference**: Dynamic batch tokenization and tensor pooling for Int8 quantized models (`bge-small-en-v1.5-q8.onnx`, `model_quantized.onnx`), delivering a **10x throughput speedup** and reducing per-chunk embedding latency from 20ms to `< 1.8ms`.
- **Unified Embedding Backend**: Seamless runtime dispatch between ONNX Int8 hardware acceleration and pure-Rust Candle BERT baseline.

### 🔍 AST Semantic Context Slicing / Zoom Read (Proposal 8)
- **Precision Tree-Sitter Slicing**: Preserves 100% of types, structs, traits, imports, and documentation while folding un-targeted sibling bodies into `/* L{}-{}: {} lines folded */`.
- **Target Symbol Focus**: Fully expands the requested function or method with `// >>> [ZOOM FOCUS: ...] >>>` banners.
- **Live Token Savings Telemetry**: Returns 60% to 80% token savings metrics directly in `project_context(operation="read", view_mode="zoom")`.
- **Heuristic Slicing Fallback**: Robust structural folding fallback in `src/optimizer/skeleton.rs` for non-Tree-Sitter files.

### 📊 Mermaid Visual Architecture DAGs & Web Dashboard Network (Proposal 6)
- **Live Mermaid Architecture Flowcharts**: Automatically appends layer-based `graph TD` subgraphs and symbol blast-radius `graph LR` flowcharts to `project_context(operation="architecture")` and `project_context(operation="graph_rag")`.
- **Interactive 2D Force-Directed Canvas**: Real-time interactive network visualization on the Web Dashboard (`/api/graph?project=...`) with critical hub glowing rings (`🔥 Hub`), symbol filter pills (`All`, `Functions`, `Structs`, `Hubs`), and a 1-click `📋 Copy Mermaid DAG` button.

### 🧪 Quality & Verification
- **Full Test Suite Perfection**: **149 passed**, 0 failed, 6 ignored.
- **Strict 300 LOC Hard Cap**: All new and refactored sub-modules comply strictly with the codebase modularity cap (target < 150 LOC per sub-module).

## [1.4.13] - 2026-09-04

### ⚡ Token Optimization & Lean Pipeline
- **Removed Unrequested Skill Proposals**: Eliminated skill search/recommendations and recipes from `task_pipeline` to stop token waste on every turn 1 initialization.
- **Compacted Tree and Blueprint**: Replaced 15-file listing with scanned file counts; suppressed empty blueprint blocks.
- **Workflow Gate & Context Compact**: Condensed verbose multi-line upfront architecture warnings to single-line notices, and removed repetitive advice footers from `project_context`.
- **Prohibited Shell Read Commands**: Added strict prohibitions against `Get-Content`, `cat`, `type`, and script reads.

## [1.4.12] - 2026-08-31

### ♻️ DRY & Reusable Code Intelligence (GraphRAG & ML)
- **GraphRAG Topology Fan-In Analysis**: Added automated in-degree caller analysis and ranking (`reusability_score`) to detect core shared utilities across modules.
- **ML Semantic Clone Detection**: Integrated embedding cosine similarity ($\ge 88\%$) to detect duplicate logic across files and issue automated DRY warnings.
- **MCP project_context Operations**: Added `operation="reusable"` / `"detect_duplicates"` / `"reusable_candidates"` to inspect reusable symbols.

### 🛡️ Agent Guidance & Token Bounding Hardening
- **Strict File Inspection Enforcement**: Added explicit negative constraints prohibiting native IDE inspection tools (`view_file`, `grep_search`, `find_by_name`, `list_dir`) to prevent token window explosion.
- **DRY & Shared Code Protocol**: Enforced mandatory reuse of existing helpers in `shared/`, `utils/`, `common/` before authoring new code.
- **Test Suite Perfection**: 103 unit tests passing with zero failures.

## [1.4.11] - 2026-08-27

### 🚀 Skills Catalog & Indexing
- **Catalog Refresh & Expansion**: Updated embedded skill suite to **440 skills** across engineering, security, architecture, performance, testing, and creative automation.
- **New Core Skills**:
  - skill-comply: Automated agent compliance measurement, multi-strictness scenario generation, and deterministic tool-call sequence analysis.
  - 	asteforge-video: File-driven multimodal discovery, taste interview distillation, style-pack schema validation, and frame-accurate EDL/FCPXML timeline export.
- **Instant Manifest Generator**: Added deterministic --build-manifest mode to parse AST metadata and SipHash fingerprints for 440 skills in <50ms.

### 🛡️ Architecture & Gate Reliability
- **Architecture Resolver Hardening**: Fixed edge case where "Auto" or "None" persisted in .agent-context/ or GraphRAG communities could block edit authorizations.
- **Expanded Patterns**: Full native support for CLI_Pipeline and Flat_Library alongside Clean_Architecture, Layered_Architecture, Package_By_Feature, and Orchestrator.
- **Test Suite Perfection**: 98 automated unit tests passing cleanly with zero failures.

### 📦 Build & Release Automation
- Clean multi-target release build workflow with cross-platform packaging for Windows (x86_64), Linux (x86_64), and macOS (Apple Silicon + Intel).
