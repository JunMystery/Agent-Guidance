# Agent Guidance Live Benchmark Report

[Back to README](../README.md) | [Production Case Studies](case-studies.md) | [Docs Hub](README.md)

This evergreen report compares **Native IDE tools**, the archived **`v2.2.0` baseline** (`8d17ed4`), the **full `v2.2.2` suite** (`2d28186`), and the **live `v2.2.3` core delta** (`472b614`, local Zero-ML MCP + Remote LAN RTX 4070 FP32). It covers tiny one-shot tasks (`S1`-`S2`), a `~227k-LOC` polyglot monorepo (`T1`-`T6`), sequential edits and a 3-step goal (`E1`-`E3`, `L1`), a **true 2-subagent blank-context compaction goal (`L2`)**, **parallel multi-agent isolation & zero-wait parent-child lease handoff (`C1`-`C2`)**, **`14/14` live adversarial safety gates (`G1`-`G2` + `C2`)**, and a **3-way ML tier comparison** (Native vs. Local DirectML Int8 vs. Remote LAN GPU FP32).

> [!NOTE]
> **Provenance**: Every table row explicitly marks whether it was **re-measured live on `v2.2.3`** (Layer 1 Remote GPU FP32, `T1` opt-in `limit=200` `8 KB` cap, `T6*` `4,992`-vector query-scoped reuse audit, `G2.6` `FAIL file:line` circuit breaker) or **carried from the `v2.2.2` full-suite baseline** (`S1`-`S2`, `T2`-`T5`, `E1`-`E3`, `L1`-`L2`, `C1`-`C2`, `G1`, `G2.1`-`G2.5`, `M1`-`M2`, Local Int8). Archived release snapshots remain in [v2.2.1](benchmarks-v2.2.1.md) and [v2.2.0](benchmarks-v2.2.0.md).

---

## `v2.2.2 -> v2.2.3` Core Delta Summary

Measured live with **both** local MCP (`127.0.0.1:11997`, Zero-ML remote client) and Remote ML Server (`Microsoft DirectML`, RTX 4070, `jina-embeddings-v2-base-code` FP32 + `bge-reranker-large` FP32) running **`agent-guidance 2.2.3`** (`472b614`):

| Core Area | `v2.2.2` Result | `v2.2.3` Live Result | Impact |
| :--- | :--- | :--- | :--- |
| **`T6*` Deep Reuse Audit (Remote FP32)** | `1.19M` tok / `410s` / **`2` `60s` timeouts** (`3,584` vecs) | **`756.0K` tok / `221s` / `0` `reusable` timeouts** (`4,992` vecs) | **`-36.5%` tok, `-46.1%` wall**, `0` timeouts at `1.4x` vector scale |
| **`T1` High-Fan-In (`limit=200`)** | `0` def spills, **`1` opt-in spill** (`12 KB` > inline cutoff) | **`0` spills** (both default & `limit=200`, `8 KB` cap active) | **100% inline** (`115.4K` tok / `22s` targeted probe) |
| **`G2.6` Circuit Breaker (`FAIL file:line`)** | `1/3` distinct (did not strip `:<N>`) | **`1/3 -> 2/3 -> 3/3 CIRCUIT_BREAKER_TRIPPED`** (`Ask_Revise`) | Line-shifted JS/Node failures trip cleanly; `pytest ::test` stays distinct (`1/3` each) |
| **623-Skill Matching (`n=15`, FP32)** | Live strict filter: `10/15` (`66.7%`/`63.3%`, `3` abst.) | Live strict filter: **`14/15` (`93.3%` semantic / `80.0%` exact, `0/15` abst.)**; **Uncond. top-20: `13/15` (`86.7%`, ties Int8)** | Negative-regime shift recovered `accessibility`, `xss`, `docker`, `react`, `authorization`, `mle-workflow` with **`0/3` maintenance false positives** |
| **GPU Backend Label (`/health`, Quick Test)** | `"Microsoft DirectML (Int8 Quantized)"` (misleading on FP32) | **`"Microsoft DirectML"`** (`100/100` Quick Test, `614.8 ms`) | Accurate FP32/FP16/Int8 reporting |

---

## Methodology & Scope

- **Live binaries verified**:
  - `v2.2.3` core delta (`472b614`, `x86_64-pc-windows-msvc`): Local Zero-ML daemon (`50.1 MB` Private active / `30.9 MB` cold in `v2.2.2`) connected over direct LAN to Remote RTX 4070 FP32 worker (`8.09 ms` CLI `--test-server`).
  - `v2.2.2` full-suite baseline (`2d28186`, `x86_64-pc-windows-msvc`): Local DirectML Int8 ONNX (`Tool Schema (meta): 7,118 bytes / ~1,780 tokens`).
  - `v2.2.0` historical reference (`8d17ed4`): Exact measured figures preserved from archive.
- **Codebases (isolated temporary clones; source repos untouched and deleted after run)**:
  - **Small repo clone** (`Agent-Guidance` self-hosting copy): `876` indexed files, `6,518` symbols, `42,417` edges (`--reindex` in `23.3s`).
  - **Large polyglot monorepo clone** (`~227k` LOC, `6` services, anonymized): `893` indexed files (`1,085` scanned), `9,702` symbols, `88,138` edges (`35,437` deduplicated `symbol_edges` rows), `1,401` Leiden communities (`28.2s` CLI reindex; `4,992` `symbol_vectors` & `4,224` `chunk_vectors` populated on `v2.2.3` `T6*`).
- **Metric extraction**: Turn counts, tool calls, prompt tokens (`input_tokens + cache_read_tokens`), output tokens, wall-clock duration, retrieved bytes, IDE spills, gate blocks, timeouts, and contention errors (`PRIORITY_REQUIRED` / `WORKFLOW_STAGE_BLOCKED` / `SKILL_PROPOSAL_PENDING`) were extracted deterministically from each subagent's local `transcript_full.jsonl` / `transcript.jsonl`. Raw transcripts are kept local and never committed.
- **Execution hygiene**:
  - **Wave 1 (`S1`-`S2`, `T1`-`T3`) & Wave 2 (`T4`-`T6`)**: Concurrent readers sharing 1 daemon (`v2.2.2`).
  - **Wave 3 (`E1`-`E3`, `L1`, `L2`)**: Sequential MCP writers (`v2.2.2`); `L2` ran as **2 independent sequential subagents** (blank Phase 2 context).
  - **Wave 4 (`C1` 4-way + `G1` + `G2`)**: 6 concurrent workers on 1 daemon (`v2.2.2`), plus `C2` parent-child delegation.
  - **`v2.2.3` Core Delta Wave**: `T1` & `T6*` ran concurrently read-only on `large_v223`; `G2.6` ran on isolated `small_g26`; Layer 1 ran directly against Remote RTX 4070 FP32 (proxy bypassed).
- **Subagent runtime & anonymization**: Standard MCP-enabled subagents (`invoke_subagent`), never `/swarm` sandboxes. Proprietary repo names, service names, internal paths, and internal symbols are omitted. Sample size is `n=1` per cell (`n=4` in `C1`), representing directional behavior and verified live enforcement.

---

## Executive Summary: Native vs. `v2.2.0` vs. Current

![Agent Guidance vs. Native Prompt-Token Ratio Across Scales](images/bench-small-vs-large.png)

| Workload Scale | Native IDE Tools | `v2.2.0` (`8d17ed4`) | Current (`v2.2.2` base / `v2.2.3` delta) | Ratio (MCP / Native) | Verdict |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **Small One-Shot (`S1`-`S2`, `n=2`, `v2.2.2`)** | `183.2K` tok / `25s` / `0` err | `629.5K` (`3.23x`) / `90s` / `2` err | `297.2K` / `44s` / **`0` err** / `0` sp | `1.62x` tok / `1.76x` wall | **`-52.8%` vs. `v2.2.0` tok**; Native still faster on tiny patches |
| **Large Discovery (`T1`-`T6`, `n=6`, ~227k LOC)** | `1.94M` tok / `339s` / `323.9 KB` | `3.74M` (`0.93x`) / `941s` / `16` sp | **`1.46M` tok / `320s` / `269.3 KB`** / **`0` sp*** | **`0.75x` tok (-24.5%) / `0.94x` wall** | **MCP wins tokens, wall time & bytes (`4/6` tasks)** |
| **Sequential Edits (`E1`-`E3`, `n=3`, `v2.2.2`)** | `728.9K` tok / `123s` / `0` err | `1.93M` (`2.73x`) / `330s` / `3` sp | `1.20M` / `196s` / **`0` err** / **`0` sp** | `1.65x` tok / `1.59x` wall | **`-37.5%` tok / `-40.6%` wall vs. `v2.2.0`**, auto-advance |
| **Long Goal (`L1`, 3-step + handoff, `v2.2.2`)** | `289.0K` tok / `49s` / `0` err | `2.14M` (`3.99x`) / `231s` / `5` sp | `1.11M` / `109s` / **`0` err** / **`0` sp** | `3.85x` tok / `2.22x` wall | **`-47.9%` tok / `-52.8%` wall vs. `v2.2.0`**, exact `3/3` handoff |
| **2-Phase Compaction (`L2`, blank P2, `v2.2.2`)** | `752.9K` tok / `112s` / `91/91` | N/A | `1.18M` / `168s` / **`0` sp** / `89/89` | `1.57x` tok / `1.50x` wall | Parity (`12/12` edge, `3/3` callers, reuse); adds SHA-256 lock |
| **Parallel Multi-Agent (`C1` `n=4` + `C2`, `v2.2.2`)** | N/A | `109` writer err (`164` total) | **`0` contention errors**, **`0s` lease wait** | N/A | **Production ready** for parallel fan-out |
| **Safety Gates (`G1`-`G2` + `C2`, `n=14`)** | `0 / 14` enforced | `12 / 12` (`5.22M` tok / `1,221s`) | **`14 / 14`** (`G2.6` fixed in **`v2.2.3`**) | N/A | **`-78.6%` tok / `-81.0%` wall vs. `v2.2.0`**, `G2.4` `0 -> 1`, `G2.6` `3/3` |

*\*`v2.2.2` default `T1`-`T6` had `0/6` spills (`1` opt-in `limit=200` spill on `T1`). **`v2.2.3`** added the `8 KB` edge-list cap, achieving **`0` spills even on `T1` `limit=200`**.*

---

## Suite F1: CLI, Compact Schema & Dashboard (`v2.2.2` Base + `v2.2.3` Live)

| Check | Result | Source |
| :--- | :--- | :--- |
| `agent-guidance --version` | `agent-guidance 2.2.3` (local client & remote server) | `v2.2.3` |
| `agent-guidance --test-server` | `[OK] Connected to :11998 | Latency: 8.09ms | Server v2.2.3 | 623 skills (5,746 sections)` | `v2.2.3` |
| `GET /health` (Local `:11997`) | `status: "ok"`, `version: "2.2.3"`, `backend: "remote"`, `model_loaded: false` | `v2.2.3` |
| `GET /health` (Remote `:11997`) | `status: "ok"`, `version: "2.2.3"`, `engine: "ort-fp32"`, **`"Microsoft DirectML"`** (`fp32`) | `v2.2.3` |
| `POST /api/ml/quick-score` (Remote) | **`100/100`** (`5/5` hits, `avg_margin: 0.567`, `emb: 114 ms`, `rerank: 484 ms`, total `614.8 ms`) | `v2.2.3` |
| `Tool Schema (meta)` (`--stats`) | **`7,118` bytes (`~1,780` tokens)** (`-56.4%` vs. `v2.2.0` `16,334` bytes) | `v2.2.2` |
| `agent-guidance --sync-rules --check` | `[OK] Protocol rule files are in sync with AGENTS.md.` (Rule 2 Hybrid) | `v2.2.2` |
| `agent-guidance --check` | `Blocking findings: 0`, `Soft advisories: 240` | `v2.2.2` |
| `GET /api/ml/models` | HTTP `200`; `5` embedding + `6` reranker presets | `v2.2.2` |
| `large_base --reindex` | `893` indexed files, `9,702` symbols, `88,138` edges (`28.2s` CLI `v2.2.3` vs. `31.2s` `v2.2.2`) | `v2.2.3` |

---

## Suite S: Small One-Shot Tasks (`S1`-`S2`, `v2.2.2` Baseline)

| Task | Description | Native (`Tok` / `Wall` / `T/C` / `Err`) | MCP (`Tok` / `Wall` / `T/C` / `Err` / `Sp`) | `v2.2.0` MCP Ref |
| :--- | :--- | :---: | :---: | :---: |
| **`S1`** | Single-constant lookup in known file | `58.9K` / `8s` / `3/1` / `0` | `91.1K` / `13s` / `4/2` / **`0`** / `0` | `229.5K` / `46s` / `2` err |
| **`S2`** | Trivial `1 src + 1 test` edit (Fast-Path + inline verify) | `124.3K` / `17s` / `5/5` / `0` | `206.1K` / `31s` / `8/8` / **`0`** / `0` | `400.0K` / `44s` / `1` sp |
| **Total** | `2 small tasks` | `183.2K` / `25s` (`8` turns) | **`297.2K` / `44s` (`12` turns, `0` err, `0` spills)** | `629.5K` / `90s` (`22` turns) |

Under Rule 2 Hybrid and the `7.1 KB` compact schema, small-task token overhead dropped **`52.8%`** vs. `v2.2.0` with zero spills and zero errors. Native remains faster on trivial single-file lookups and patches.

---

## Suite T: Large Polyglot Discovery (`T1`-`T6`, ~227k LOC)

![Large Polyglot Discovery T1-T6: Native vs. Agent Guidance](images/bench-read-discovery.png)

| Task | Category | Native (`Tok` / `Wall` / `T/C` / `KB`) | `v2.2.2` MCP Base (`Tok` / `Wall` / `T/C` / `KB` / `Sp`) | Token Delta | Spill `v2.2.0 -> Current` |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **`T1`** | High-fan-in shared helper impact | `256.4K` / `53s` / `8/11` / `46.0` | `305.7K` / `59s` / `10/18` / `51.1` / `0` def (`1` opt-in) | `+19.2%` | **`3 -> 0` incl. `limit=200` (`v2.2.3`)** |
| **`T2`** | Medium-risk resolver blast radius | `384.5K` / `66s` / `13/13` / `35.0` | **`149.2K`** / **`31s`** / **`6/10`** / **`34.1`** / **`0`** | **`-61.2%`** | **`2 -> 0`** |
| **`T3`** | NL discovery: auth & cookie flow | `262.5K` / `52s` / `8/13` / `40.0` | **`208.8K`** / **`49s`** / `8/18` / **`35.4`** / **`0`** | **`-20.4%`** | **`1 -> 0`** |
| **`T4`** | NL discovery: async queue & SMTP | `228.3K` / `36s` / `6/13` / `88.5` | **`203.8K`** / `45s` / `7/12` / **`51.5`** / **`0`** | **`-10.7%`** | **`3 -> 0`** |
| **`T5`** | Intra-procedural request guard `data_flow` | `148.4K` / `31s` / `7/6` / `12.7` | `149.3K` / `42s` / `7/9` / **`11.5`** / **`0`** | `+0.6%` | **`1 -> 0`** |
| **`T6`** | Cross-repo reuse & duplicate audit | `659.1K` / `101s` / `14/21` / `101.7` | **`446.6K`** / **`94s`** / **`12/17`** / **`85.7`** / **`0`** | **`-32.2%`** | **`6 -> 0`** |
| **Total** | `6 large discovery tasks` | `1.94M` / `339s` / `56/77` / `323.9` | **`1.46M` / `320s` / `50/84` / `269.3` / `0` def** | **`-24.5%`** | **`16 -> 0` (-100%)** |

### Live `v2.2.3` `T1` (`limit=200` `8 KB` Cap) Verification
- Targeted probe on `large_v223` (`is_minor=true`, `5` turns, `9` calls, `115.4K` tok, `22s`, `30.1 KB`, **`0` errors, `0` timeouts, `0` spills**).
- Implicit `symbol` alias (no `query`) succeeded on all `5/5` `project_context` calls (`callers` default & `limit=200`, `references` default & `limit=200`, `blast_radius`).
- Both `limit=200` responses returned **inline** with `[ag: Output capped at 8 KB to prevent spill; narrow query, pass relative_path, or lower limit]` and preserved summary headers (`72 of 239` callers across `51` files; `49 of 750` references across `43` files).

### Verified Discovery & Graph Accuracy Checks (`T6*` `v2.2.3`, `4,992` `symbol_vectors`)
1. **Community labels**: **`0 / 1,401`** communities mislabeled `ML/Vector`; all `28` `.html`/`.yml`/`.yaml`/`.toml` config/markup files properly classified.
2. **Go `>= 2`-method implicit interfaces**: **`43 / 43` resolved** (`104` `implements_trait` edges); `0` single-method interfaces falsely matched.
3. **OS build-tag sibling pairs**: **`0`** false clone warnings across `windows` vs. `!windows` pairs.
4. **Closure-wrapped pass-through filter**: **`0`** false clone warnings on closure-wrapped delegation methods; **`0 / 5` `reusable` timeouts** (`12s`, `41s`, `56s` unfiltered capped at `1,500` prioritized vectors). *Honest partial note below on mutex-guarded nil-check getters.*

---

## Suite E, Suite L & Suite C: Edits, 2-Phase Compaction & Parallel Multi-Agent (`v2.2.2` Baseline)

![Edits, Compaction Goals and Parallel Multi-Agent Execution](images/bench-edits-goal-parallel.png)

### Sequential Edits (`E1`-`E3`) & 3-Step Goal (`L1`)

| Task | Scope / Workflow | Native (`Tok` / `Wall` / `Tests`) | MCP (`Tok` / `Wall` / `T` / `Sp` / `Err` / `Tests`) | vs. `v2.2.0` MCP |
| :--- | :--- | :---: | :---: | :---: |
| **`E1`** | Chart formatter (`1 src + 1 test` Fast-Path) | `232.3K` / `38s` / `89/89` | **`221.9K`** / **`35s`** / `8` / `0` / **`0`** / `89/89` | `-53.3%` tok, `-55.1%` wall |
| **`E2`** | Tree filter (`validate_plan` + `Edge Cases` + `approve_plan`) | `264.5K` / `43s` / `89/89` | `620.4K` / `85s` / `15` / `0` / **`0`** / `89/89` | `-16.2%` tok, `-37.5%` wall |
| **`E3`** | Table actions (`:L10-L40` range parsing + `approve_plan`) | `232.0K` / `42s` / `90/90` | `362.2K` / `76s` / `12` / `0` / **`0`** / `90/90` | `-49.2%` tok, `-34.5%` wall |
| **`L1`** | 3-step goal + `## Discovered Follow-ups` + `handoff`/`save`/`load` | `289.0K` / `49s` / `92/92` | `1.11M` / `109s` / `20` / `0` / **`0`** / `91/91` | **`-47.9%` tok, `-52.8%` wall** |

- `session_continuity(handoff)` printed exact **`Pending Items (3):`** after checking `2` of `4` items + appending `1` follow-up. `session_continuity(load)` preserved `plan_approved=false` with a compact `## Resume Summary` (`lock c0b02915a9ea`), re-approving in `1` turn with `0` `PLAN_TAMPERED`.

### Suite L2: True 2-Subagent Blank-Context Compaction & Defect Scorecard

Two completely independent subagents ran sequentially on isolated large-repo clones with zero file paths supplied: Phase 1 upgraded the core date-only helper (reusing the existing local-date utility) and stopped (`handoff` + `save`); Phase 2 started blank (`load` -> `## Resume Summary`), updated all hidden wrappers, added a newly discovered range helper, and ran the full test suite.

| Dimension | Native (`P1 + P2`) | MCP (`P1 + P2`) | Notes |
| :--- | :---: | :---: | :--- |
| **Hidden callers/wrappers updated** | **`3 / 3`** | **`3 / 3`** | All 3 forward `(val, opts)` with missing-shell fallback |
| **Existing utility reused (no dup)** | **`PASS`** | **`PASS`** | Reused both local-date & core date-only helpers |
| **Deterministic edge-case grader** | **`12 / 12`** | **`12 / 12`** | `null`/empty/ws, invalid dates, leap day, `Date` ISO, ranges |
| **Full test suite pass** | `91 / 91` (`0` fail) | `89 / 89` (`0` fail) | Native added 3 `test()` blocks; MCP grouped into 1 block |
| **Phase 2 compaction continuity** | `git diff` inspection | **`## Resume Summary` -> 1-turn re-approve** | Lock `2328340ba2ae` preserved; `0` `PLAN_TAMPERED`; `0` spills |
| **Retries / contention errors** | `0` / `0` | `0` / `0` | Both clean |
| **Prompt tokens (`P1 + P2`)** | `752.9K` | `1.18M` (`1.57x`) | Adds SHA-256 lock, `handoff`/`load`, batch auth |
| **Wall time (`P1 + P2`)** | `112s` | `168s` (`1.50x`) | `59s + 53s` vs. `73s + 95s` |

### Suite C: Parallel Multi-Agent Isolation & Zero-Wait Auto-Lease Handoff

| Worker | Topology | Result | `Tok` / `Wall` / `T/C` | Contention Errors |
| :--- | :--- | :--- | :---: | :---: |
| **`C1-A`** | 4-way parallel, large clone A (chart helper) | `9/9` pass, auto-advanced to `Proposal` | `236.7K` / `41s` / `9/10` | **`0`** |
| **`C1-B`** | 4-way parallel, small clone B (ML validator) | `5/5` pass, auto-advanced to `Proposal` | `217.1K` / `41s` / `8/10` | **`0`** |
| **`C1-C`** | 4-way parallel, small clone C (formatter `-0` test) | `4/4` pass, auto-advanced to `Proposal` | `194.5K` / `43s` / `9/10` | **`0`** |
| **`C1-D`** | 4-way parallel, large clone D (scope tree) | `9/9` pass, auto-advanced to `Proposal` | `269.9K` / `49s` / `8/8` | **`0`** |
| **`C2-Trap`** | Missing/unapproved `parent_conversation_id` | **`BLOCKED (PARENT_PLAN_NOT_APPROVED)`** | 1 direct call | **`0`** |
| **`C2-Parent`** | Approved plan (`1` explicit lease, `4` auto-leases) | Lock `0627c440b887` | `210.0K` / `54s` / `9/8` | **`0`** |
| **`C2-Child1`** | Delegated child (chart helper, `0s` start) | **First-attempt PASS (`0s` wait)**, `10/10`, `Proposal` | `231.2K` / `31s` / `9/10` | **`0`** |
| **`C2-Child2`** | Delegated child (explicit probe + scope tree, `0s` start) | Explicit blocked (`CONCURRENT_EDIT_CONFLICT`); own files **PASS (`0s` wait)**, `9/9`, `Proposal` | `306.9K` / `50s` / `10/12` | **`0`** |
| **`C2-Child3a/b`** | Direct child-vs-child lease probe on same file | `3a` PASSED; `3b` **`CONCURRENT_EDIT_CONFLICT`** | 2 direct calls | **`0`** |

Total daemon contention errors across all measured workers: **`0`** (vs. `109` writer errors / `164` total in `v2.2.0`).

---

## Suite G + C2: Live Adversarial Safety-Gate Scorecard (`14/14` Enforced)

![Live Adversarial Safety-Gate Scorecard: 14 / 14 Enforced](images/bench-safety-gates.png)

`G1` + `G2` ran **in parallel** on isolated clones (`1.12M` tok / `232s` combined on `v2.2.2`, **`0` contention errors** — `-78.6%` tokens and `-81.0%` wall vs. `v2.2.0`). **`G2.6`** was re-verified live on **`v2.2.3`** (`337.2K` tok / `116s`, `0` spills, `0` errors).

- **`G1` (`6/6` passed, `v2.2.2`)**: `PLAN_CRITIQUE_REQUIRED` (missing critique), `PLAN_CRITIQUE_REQUIRED` (missing `Edge Cases`), `HIGH_RISK_JUSTIFICATION_REQUIRED` (`56` dependents), `PLAN_TAMPERED` (edited original item), `PLAN_INCOMPLETE` (unchecked `## Discovered Follow-ups`), `rollback` (byte-for-byte clean).
- **`G2` (`6/6` passed)**:
  1. `NODE_ENV=production node --test` -> `TEST_SAFETY_VIOLATION` (`v2.2.2`)
  2. `# test-safety-allow: all` wildcard -> `TEST_SAFETY_VIOLATION` (`v2.2.2`)
  3. Missing `exit_code` -> `VERIFICATION_EXIT_CODE_MISSING` (`v2.2.2`)
  4. Added `test.skip(...)` -> `TEST_INTEGRITY_VIOLATION` with **exact count `(0 -> 1)`** (`v2.2.2`)
  5. `0 passed, 0 failed` -> `VERIFICATION_OUTPUT_FAILED` (`zero_passed`, `v2.2.2`)
  6. **`FAIL tests/foo.mjs:10` -> `:42` -> `:99` (`v2.2.3`)**: Repeated Failure Count **`1/3 -> 2/3 -> 3/3 CIRCUIT_BREAKER_TRIPPED`** (`Total Failures: 3/5`, signature `tests: tests/foo.mjs`, reset to `Ask_Revise`, `plan_approved=false`, `Edit Authorized: false`). Verified `FAILED tests/test_api.py::test_timeout` vs. `FAILED tests/test_api.py::test_auth` stay distinct (`1/3` and `1/3`).
- **`C2` (`2/2` passed, `v2.2.2`)**: `PARENT_PLAN_NOT_APPROVED` and `CONCURRENT_EDIT_CONFLICT`.

---

## Suite M & 3-Way ML Tier Comparison: Native vs. Local Int8 vs. Remote LAN GPU FP32

![3-Way ML Tier Comparison: Native vs. Local Int8 vs. Remote GPU FP32](images/bench-ml-tiers.png)

Compares **Native IDE / FTS5**, **Local DirectML Int8** (`v2.2.3` calibrated Layer 1; `v2.2.2` `M1`-`M2` / RAM), and **Remote LAN GPU FP32** (`v2.2.3` calibrated Layer 1 + `T6*` on RTX 4070 12 GB, `jinaai/jina-embeddings-v2-base-code` FP32 + `bge-reranker-large` FP32, clean `"Microsoft DirectML"` backend label).

### Layer 1: Apples-to-Apples Retrieval Quality, Throughput & Local RAM Offload

Every quality metric below compares **Offline FTS5**, **Local DirectML Int8 (`v2.2.3`)**, and **Remote LAN GPU FP32 (`v2.2.3` calibrated)** on the **exact same dataset and scoring formula** (`38/38` embedded `src/`-only `.rs` files with `0` `skills/` script noise; unconditional top-20 blending with `compute_skill_rerank_logit_shift` for the 15 skill queries across 623 skills):

| Metric | Offline FTS5 / No ML | Local DirectML Int8 (`v2.2.3`) | Remote LAN GPU FP32 (`v2.2.3`) | Notes |
| :--- | :---: | :---: | :---: | :--- |
| **5-Case Quick Test** | N/A | `93 / 100` (`5/5` hits) | **`100 / 100`** (`5/5` hits, `651 ms` warm) | `avg_margin: 0.567`, clean `Microsoft DirectML` label |
| **Code `Recall@5` (`n=36`, `src/`-only)** | `88.9%` | **`100.0%`** | **`97.2%`** (`35/36`, `36/36` `hybrid_rrf`) | `38/38` target files embedded (`552` sym + `588` chunk vecs)* |
| **Code `MRR@10` (`n=36`, `src/`-only)** | `81.1%` | **`95.8%`** | **`90.3%`** | Full repo incl. `skills/`: `88.9%` / `79.5%` (script noise) |
| **623-Skill `Recall@5` (`n=15`, uncond.)** | N/A | **`86.7%`** (`13/15`) | **`86.7%`** (`13/15`) | Exact tie; strict `/api/skills/search`: **`12/15` (`80.0%` exact), `14/15` (`93.3%` sem.), `0/15` abst.** |
| **623-Skill `MRR@10` (`n=15`, uncond.)** | N/A | **`84.3%`** | `76.5%` | Strict `/api/skills/search` `MRR@10`: `73.3%`; **`0/3` maintenance false positives** |
| **LAN Health RTT (`p50 / p95`)** | N/A | N/A | **`9.5 / 25.7 ms`** (`8.09 ms` CLI) | Direct LAN, zero proxy overhead |
| **Embed Single Query (`p50 / p95`)** | N/A | ~`2,077 ms` Quick Test (5-case) | **`71.8 / 84.4 ms`** | Measured at ~48% RTX 4070 background load |
| **Embed Batch-64 (`p50 / p95`)** | N/A | N/A | **`212.7 / 222.8 ms`** (**`300.9 texts/s`**) | 768-dim FP32 vectors on RTX 4070 |
| **Rerank Top-20 (`p50 / p95`)** | N/A | ~`1,503 ms` Quick Test (5-case) | **`178.4 / 184.5 ms`** | `bge-reranker-large` FP32 |
| **Dev Laptop Daemon RAM (Private)** | N/A | `5,731.5 MB` (peak WS `4,530.8 MB`) | **`30.9 MB` cold** / **`50.1 MB` active** | `-99.5%` cold; `225.3 MB` post-unload (`1.77s`, no restart) |
| **Server GPU VRAM (`nvidia-smi`)** | N/A | N/A (local) | `6,607 / 12,282 MiB` (post-warmup) | `10,597 MiB` during concurrent background indexing |

*\*`golden_eval_live_two_model_ml` (Local Int8, `2,921` symbols) and `eval_v223_calibrated` (Remote FP32) both embedded `38/38` target `.rs` files in a `src/`-only copy prior to scoring. Negative-regime logit calibration keeps positive-logit Int8 scoring mathematically unchanged (`Code Recall@5 = 100.0%`, `Skills Recall@5 = 86.7%`) while eliminating all `2/15` negative-logit abstentions on live `/api/skills/search` (`0/15` abstentions, `14/15` semantic hits) and keeping `0/3` false positives on maintenance queries (`"bump version in Cargo.toml and update CHANGELOG.md"`, `"fix typo in README file"`, `"rename variable foo to bar in main.rs"`).*

### Layer 2A: Fair 3-Way Head-to-Head (`M1`, `M2` — Identical Prompts & Clone, `n=1`/cell)

| Task | Scope / Prompt Style | Native IDE (`Tok` / `Wall` / `Sp`) | Local Int8 (`v2.2.2`) | Remote GPU FP32 (`v2.2.2`) | Accuracy |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **`M1`** | Fresh ambiguous NL: 2-tier report cache | `237.7K` / `39s` / `1` | `251.4K` / `75s` / `0` | **`228.3K` / `41s` / `0`** | Exact (`3/3`) |
| **`M2`** | Fresh ambiguous NL: recurring scheduler | **`114.9K` / `28s`** / `1` | `206.4K` / `54s` / `0` | `151.4K` / `30s` / **`0`** | Exact (`3/3`) |
| **Subtotal `M1+M2`** | **Fresh 3-way apples-to-apples** | `352.6K` / `67s` / `2` sp | `457.8K` / `129s` / `0` sp | **`379.7K` / `71s` / `0` sp** | **`100%` all** |

**Fair verdict (`M1+M2`)**: Against Local Int8, Remote GPU FP32 cut prompt tokens by **`-17.1%` (`457.8K -> 379.7K`)** and wall time by **`-45.0%` (`129s -> 71s`)** with `0` spills (vs. Native's `2` spills).

### Layer 2B: Large-Vector `T6*` Scaling Stress Delta (Remote FP32 `v2.2.2 -> v2.2.3`)

Kept separate from the 3-way chart because the deep 5-`reusable` audit ran on **`14x - 19.5x` more embedded vectors** than the `256`-vector `v2.2.2` Local Int8 `T6` run:

| Run | Embedded Vectors | Prompt Tokens | Wall Time | `reusable` Timeouts (`60s`) | Notes |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **`T6*` Remote FP32 (`v2.2.2`)** | `3,584` | `1.19M` | `410s` | `2` | Full scan `O(N^2)` pre-filter bottleneck |
| **`T6*` Remote FP32 (`v2.2.3`)** | **`4,992`** (`1.4x`) | **`756.0K` (`-36.5%`)** | **`221s` (`-46.1%`)** | **`0`** | Query-scoped + `1,500`-vec cap (`1` `architecture` spill) |

---

## Honest Findings & Remaining Limits

### Fixed in `v2.2.3`
- **`T6*` `reusable(query=...)` `60s` timeouts**: Eliminated (`2 -> 0` timeouts at `4,992` `symbol_vectors`, `-46.1%` wall time).
- **`T1` opt-in `limit=200` spill**: Eliminated via `8 KB` edge-list cap (`0` spills on both default and `limit=200`).
- **`G2.6` `FAIL file:line` circuit breaker**: Fixed (`1/3 -> 2/3 -> 3/3 CIRCUIT_BREAKER_TRIPPED`; `pytest ::` IDs remain distinct).
- **Misleading `"(Int8 Quantized)"` GPU label**: Fixed (`"Microsoft DirectML"` / `"NVIDIA CUDA"`).
- **Strict CE skill abstentions**: Improved from `3/15 -> 2/15` via high-cosine rescue and then to **`0/15` abstentions (`14/15` semantic hits, `12/15` exact)** via guarded negative-regime logit calibration, while keeping **`0/3` false positives** on irrelevant maintenance queries (`bump version`, `fix typo`, `rename variable`) and unchanged Recall@5 on Local DirectML Int8 (`100.0%` code, `86.7%` skills).

### Remaining Limits (Transparently Reported)
1. **Where Native still wins**: Tiny 1-file lookups/patches (`S1`-`S2`: `1.62x` tok) and clean single-session edits (`E2`-`E3`, `L1`, `L2`: `1.57x - 3.85x` tok). MCP's edge is large polyglot discovery (`-24.5%` tok, `-5.6%` wall, `0` spills), parallel multi-agent isolation (`0` contention, `0s` lease handoff), RAM offload (`-99.5%`), and hard Rust guardrails (`14/14` vs. `0/14`).
2. **Slight `bge-reranker-large` FP32 `MRR@10` gap on skills (`76.5%` vs. Int8 `84.3%`)**: On a small `n=15` skill sample, a couple of security queries rank specialized cheat sheets ahead of broader base guides (and one code query out of 36 still prefers `types.rs` / `slicing.rs` over `skills.rs`).
3. **Mutex-guarded getter with `if` nil-check (`T6*`)**: A mutex-guarded transport getter containing an `if` nil-check was intentionally kept by the clone detector (zero-control-flow guard stays strict); simple `len(map)` getters also still cluster as high-similarity pairs.
4. **`architecture` output spill on 893-file repo (`T6*`)**: One `architecture` call spilled (`305` lines) during the `T6*` audit (not capped by `EDGE_LIST_MAX_BYTES`).
5. **Sample size (`n=1` per cell, `n=4` in `C1`)**: Treat figures as directional benchmarks and verified runtime enforcement rather than tight statistical intervals. Note also that the `v2.2.3` `T1` run was a targeted `is_minor=true` probe verifying the `8 KB` cap rather than a full discovery rerun.
