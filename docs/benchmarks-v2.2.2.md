# Agent Guidance v2.2.2 Live Benchmark Report

[Back to README](../README.md) | [Production Case Studies](case-studies.md) | [Docs Hub](README.md)

This report compares **Native IDE tools**, the archived **`v2.2.0` baseline** (commit `8d17ed4`), and **Agent Guidance `v2.2.2`** (commit `2d28186`, tag `v2.2.2`) powered by `jinaai/jina-embeddings-v2-base-code` Int8 (`768-dim`) + `Xenova/bge-reranker-base` Int8 on Microsoft DirectML. It covers six workload dimensions: tiny one-shot tasks (`S1`-`S2`), a `~227k-LOC` polyglot monorepo (`T1`-`T6`), sequential edits and a 3-step goal (`E1`-`E3`, `L1`), a **true 2-subagent blank-context compaction goal (`L2`)** with a 5-dimension Defect Scorecard, **parallel multi-agent isolation & zero-wait parent-child lease handoff (`C1`-`C2`)**, and **`14/14` live adversarial safety-gate traps (`G1`-`G2` + `C2`)**.

---

## Methodology & Scope

- **Live binary verified**: `agent-guidance 2.2.2` (commit `2d28186`, `x86_64-pc-windows-msvc`) running as a singleton daemon with DirectML Int8 ONNX inference (`Tool Schema (meta): 7,118 bytes / ~1,780 tokens`).
- **`v2.2.0` baseline source**: Exact measured figures from commit `8d17ed4` (`docs/benchmarks-v2.2.0.md` and its extracted JSON dataset; no fabricated numbers).
- **Codebases (isolated temporary clones; source repos untouched and deleted after run)**:
  - **Small repo clone** (`Agent-Guidance` self-hosting copy): `876` indexed files (`1,884` scanned), `6,518` symbols, `42,417` edges (`--reindex` in `23.3s`).
  - **Large polyglot monorepo clone** (`~227k` LOC, `6` services, anonymized): `893` indexed files (`1,085` scanned), `9,702` symbols, `88,138` edges, `1,390` Leiden communities (`--reindex` in `31.2s`; note: `256` `symbol_vectors` and `64` `chunk_vectors` were embedded at reindex time, covering all hardware-gateway engine/terminal/user methods inspected in `T6`).
- **Metric extraction**: Every turn count, tool call, prompt token (`input_tokens + cache_read_tokens`), output token, wall-clock duration, retrieved byte count, IDE spill count, gate block, contention error (`PRIORITY_REQUIRED` / `WORKFLOW_STAGE_BLOCKED` / `SKILL_PROPOSAL_PENDING`), and error count was extracted deterministically from each subagent's local `transcript_full.jsonl` / `transcript.jsonl`. Raw transcripts remain local for privacy and are not committed.
- **Execution hygiene (parallel vs. sequential separated)**:
  - **Wave 1 (`S1`-`S2` + `T1`-`T3`)**: 10 workers (`5` Native + `5` MCP) concurrently sharing 1 daemon.
  - **Wave 2 (`T4`-`T6`)**: 6 workers (`3` Native + `3` MCP) concurrently sharing 1 daemon.
  - **Wave 3 (`E1`-`E3`, `L1`, `L2`)**: Native workers ran independently; MCP writers ran **sequentially** (`1` writer at a time) for apples-to-apples comparison against `v2.2.0`. `L2` used **2 brand-new sequential subagents** (Phase 2 started with a completely blank context) for both Native and MCP.
  - **Wave 4 (`C1` 4-way + `G1` + `G2`)**: 6 workers concurrently sharing 1 daemon. `C2` tested invalid-parent trap, explicit parent lease protection, immediate zero-wait parent-to-child auto-lease handoff, and child-vs-child lease conflict.
- **Subagent runtime**: Standard MCP-enabled subagents (`invoke_subagent`), never `/swarm` sandboxes (which block MCP tools).
- **Anonymization & sample size**: Proprietary repository names, service names, internal paths, and internal symbols are omitted. Sample size is `n=1` per cell (`n=4` concurrent writers in `C1`), representing directional behavior and live runtime enforcement rather than tight statistical intervals.

---

## Executive Summary: Native vs. `v2.2.0` vs. `v2.2.2`

![Native vs. v2.2.0 vs. v2.2.2 Prompt-Token Ratio Across Scales](images/bench-v222-small-vs-large.png)

| Workload Scale | Native IDE Tools | `v2.2.0` MCP (`8d17ed4`) | `v2.2.2` MCP (`2d28186`) | Ratio (`v2.2.2 / Native`) | Verdict |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **Small One-Shot (`S1`-`S2`, `n=2`)** | `183.2K` tok / `25s` / `0` err | `629.5K` (`3.23x`) / `90s` / `2` err | `297.2K` / `44s` / **`0` err** / `0` sp | `1.62x` tok / `1.76x` wall | **`-52.8%` vs. `v2.2.0` tok**; Native still faster on tiny patches |
| **Large Discovery (`T1`-`T6`, `n=6`, ~227k LOC)** | `1.94M` tok / `339s` / `323.9 KB` | `3.74M` (`0.93x`) / `941s` / `16` sp | **`1.46M` tok / `320s` / `269.3 KB`** / **`0` def sp*** | **`0.75x` tok (-24.5%) / `0.94x` wall** | **MCP wins on tokens, wall time & bytes (4/6 tasks)** |
| **Sequential Edits (`E1`-`E3`, `n=3`)** | `728.9K` tok / `123s` / `0` err | `1.93M` (`2.73x`) / `330s` / `3` sp | `1.20M` / `196s` / **`0` err** / **`0` sp** | `1.65x` tok / `1.59x` wall | **`-37.5%` tok / `-40.6%` wall vs. `v2.2.0`**, auto-advance |
| **Long Goal (`L1`, 3-step + handoff, seq)** | `289.0K` tok / `49s` / `0` err | `2.14M` (`3.99x`) / `231s` / `5` sp | `1.11M` / `109s` / **`0` err** / **`0` sp** | `3.85x` tok / `2.22x` wall | **`-47.9%` tok / `-52.8%` wall vs. `v2.2.0`**, exact `3/3` handoff |
| **2-Phase Compaction (`L2`, blank P2)** | `752.9K` tok / `112s` / `91/91` | N/A (new in `v2.2.2`) | `1.18M` / `168s` / **`0` sp** / `89/89` | `1.57x` tok / `1.50x` wall | Parity (`12/12` edge, `3/3` callers, reuse); adds SHA-256 lock |
| **Parallel Multi-Agent (`C1` `n=4` + `C2`)** | N/A | `109` writer err (`164` total) | **`0` contention errors**, **`0s` lease wait** | N/A | **Production ready** for parallel fan-out |
| **Safety Gates (`G1`-`G2` + `C2`, `n=14`)** | `0 / 14` enforced | `12 / 12` (`5.22M` tok / `1,221s`) | **`14 / 14`** (`1.12M` tok / `232s`) | N/A | **`-78.6%` tok / `-81.0%` wall vs. `v2.2.0`**, `G2.4` `0 -> 1` |

*\*Default `T1`-`T6` calls produced **`0/6` IDE spills** under `8 KB` `subgraph_bundle` + `12 KB` multi-item caps. `T1` incurred `1` opt-in spill only when the worker explicitly requested `limit=200` beyond the default top-20.*  
*Note: Absolute token sums shift across release windows as host system context evolves; compare within-run ratios (`MCP / Native`) across releases.*

---

## Suite F1: CLI, Compact Schema, DirectML Int8 & Dashboard

| Check | `v2.2.2` Live Result | Delta vs. `v2.2.0` |
| :--- | :--- | :--- |
| `agent-guidance --version` | `agent-guidance 2.2.2` | `2.2.0 -> 2.2.2` |
| `agent-guidance --fingerprint` | Provenance verified (`2d28186`, `x86_64-pc-windows-msvc`, SHA-256 recorded) | Updated |
| `agent-guidance --verify-setup` | Binary + 13 MCP client configs `[OK]` | Stable |
| `agent-guidance --sync-rules --check` | `[OK] Protocol rule files are in sync with AGENTS.md.` | Rule 2 Hybrid |
| `agent-guidance --check` | `Blocking findings: 0`, `Soft advisories: 240` | Stable |
| `Tool Schema (meta)` (`--stats`) | **`7,118` bytes (`~1,780` tokens)** | **`-56.4%`** vs. `16,334` bytes (`0` byte growth from `v2.2.1`) |
| Telemetry 4-bucket (`--stats`) | `workflow_gate`: `3,899`; `context_read`: `20,253` (`77.9M -> 35.5M` opt tok); `skill_load`: `427` (`472K -> 307K` opt tok); DB: `1.92 MB` | Live tracking active |
| `GET /health` (`:11997`) | `status: "ok"`, `version: "2.2.2"`, `engine: "ort-int8"`, `Microsoft DirectML (Int8 Quantized)`, `jina-embeddings-v2-base-code` + `bge-reranker-base` | Hardware accelerated |
| `GET /api/ml/models` | HTTP `200`; `5` embedding + `6` reranker presets | Live |
| `POST /api/ml/quick-score` | **`93/100` (`5/5` hits)** — cold `1,229ms` emb / `1,267ms` rerank; warm `1,216ms` emb / `1,217ms` rerank; `avg_margin: 0.552`, `768-dim` | DirectML Int8 |
| `GET /api/tool-rules`, `/api/graph`, `/api/projects` | All HTTP `200` (`7,191`, `204`, `4,725` bytes) | Live |
| `small_base --reindex` | `876` files, `6,518` symbols, `42,417` edges in `23.3s` | `-0.2s` vs. `23.5s` |
| `large_base --reindex` | `893` files, `9,702` symbols, `88,138` edges, `1,390` communities in `31.2s` | **`-5.4s`** vs. `36.6s` |

---

## Suite S: Small One-Shot Tasks (`S1`-`S2`)

| Task | Description | Native (`Tok` / `Wall` / `T/C` / `Err`) | `v2.2.2` MCP (`Tok` / `Wall` / `T/C` / `Err` / `Sp`) | `v2.2.0` MCP Ref |
| :--- | :--- | :---: | :---: | :---: |
| **`S1`** | Single-constant lookup in known file | `58.9K` / `8s` / `3/1` / `0` | `91.1K` / `13s` / `4/2` / **`0`** / `0` | `229.5K` / `46s` / `2` err |
| **`S2`** | Trivial `1 src + 1 test` edit (Fast-Path + inline verify) | `124.3K` / `17s` / `5/5` / `0` | `206.1K` / `31s` / `8/8` / **`0`** / `0` | `400.0K` / `44s` / `1` sp |
| **Total** | `2 small tasks` | `183.2K` / `25s` (`8` turns) | **`297.2K` / `44s` (`12` turns, `0` err, `0` spills)** | `629.5K` / `90s` (`22` turns) |

Under Rule 2 Hybrid and the `7.1 KB` compact schema, small-task token overhead dropped **`52.8%`** vs. `v2.2.0` (`629.5K -> 297.2K`) with zero spills and zero errors. Native remains faster on trivial single-file lookups/patches.

---

## Suite T: Large Polyglot Discovery (`T1`-`T6`, ~227k LOC)

![Large Polyglot Discovery T1-T6: Native vs. Agent Guidance v2.2.2](images/bench-v222-read-discovery.png)

| Task | Category | Native (`Tok` / `Wall` / `T/C` / `KB`) | `v2.2.2` MCP (`Tok` / `Wall` / `T/C` / `KB` / `Sp`) | Token Delta | Spill `v2.2.0 -> v2.2.2` |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **`T1`** | High-fan-in shared helper impact | `256.4K` / `53s` / `8/11` / `46.0` | `305.7K` / `59s` / `10/18` / `51.1` / `0` def (`1` opt-in*) | `+19.2%` | **`3 -> 0` def** |
| **`T2`** | Medium-risk resolver blast radius | `384.5K` / `66s` / `13/13` / `35.0` | **`149.2K`** / **`31s`** / **`6/10`** / **`34.1`** / **`0`** | **`-61.2%`** | **`2 -> 0`** |
| **`T3`** | NL discovery: auth & cookie flow | `262.5K` / `52s` / `8/13` / `40.0` | **`208.8K`** / **`49s`** / `8/18` / **`35.4`** / **`0`** | **`-20.4%`** | **`1 -> 0`** |
| **`T4`** | NL discovery: async queue & SMTP | `228.3K` / `36s` / `6/13` / `88.5` | **`203.8K`** / `45s` / `7/12` / **`51.5`** / **`0`** | **`-10.7%`** | **`3 -> 0`** |
| **`T5`** | Intra-procedural request guard `data_flow` | `148.4K` / `31s` / `7/6` / `12.7` | `149.3K` / `42s` / `7/9` / **`11.5`** / **`0`** | `+0.6%` | **`1 -> 0`** |
| **`T6`** | Cross-repo reuse & duplicate audit | `659.1K` / `101s` / `14/21` / `101.7` | **`446.6K`** / **`94s`** / **`12/17`** / **`85.7`** / **`0`** | **`-32.2%`** | **`6 -> 0`** |
| **Total** | `6 large discovery tasks` | `1.94M` / `339s` / `56/77` / `323.9` | **`1.46M` / `320s` / `50/84` / `269.3` / `0` def** | **`-24.5%`** | **`16 -> 0` def (-100%)** |

*\*`T1` MCP ran all default calls (`callers`, `references`, `blast_radius`, `search`) with `0` spills; it incurred `1` opt-in spill only after explicitly passing `limit=200`. Transcript error counter logged `1` missing-file `read_file` retry on Native `T2` and `1` wrong-path `data_flow` lookup retry on `v2.2.2` `T5` (`0` contention errors across all calls).*

### Verified `v2.2.2` Discovery & Graph Accuracy Fixes
- **`8 KB` `subgraph_bundle` cap (`T2`)**: Closed the last remaining spill from `v2.2.1` (`2 -> 1 -> 0`). `subgraph_bundle` packed `192/250` LOC inline and emitted `[ag: Output capped at 8 KB to prevent spill; ...]`, cutting `T2` tokens by **`61.2%`** and wall time by **`53.0%`** vs. Native.
- **Zero-schema-overhead parameter aliases (`T1`, `T2`, `T5`)**: Passing `symbol` or `target_symbol` without `query` succeeded with **zero parameter errors** on `callers`, `references`, `blast_radius`, `subgraph_bundle`, and `data_flow` while keeping `tools/list` at `7,118` bytes.
- **All 4 graph accuracy checks PASS (`T6`)**:
  1. **Community labels**: `0 / 1,390` communities mislabeled `Machine Learning / Vector`; `44` `.html`/`.xml`/`.yml`/`.yaml`/`.toml` files properly typed `data`.
  2. **Go `>= 2`-method implicit interfaces**: `104` `inferred` `implements_trait` edges covering `43` Go interfaces; `0` single-method and `0` generic-only (`Open`/`Close`, `Read`/`Write`, `Get`/`Set`, `Start`/`Stop`) pairs.
  3. **OS build-tag sibling pairs**: `0` false clone warnings across `windows` vs. `!windows` pairs.
  4. **Closure-wrapped pass-through clone filter (`v2.2.2`)**: **`0` false clone warnings** across `21` wrapper methods delegating inside closure callbacks (down from `11` false clones in `v2.2.1`). All engine/terminal/user symbols were confirmed embedded in `symbol_vectors`.

---

## Suite E, Suite L & Suite C: Edits, 2-Phase Compaction & Parallel Multi-Agent

![Edits, Compaction Goals and Parallel Multi-Agent Execution](images/bench-v222-edits-goal-parallel.png)

### Sequential Edits (`E1`-`E3`) & 3-Step Goal (`L1`)

| Task | Scope / Workflow | Native (`Tok` / `Wall` / `Tests`) | `v2.2.2` MCP (`Tok` / `Wall` / `T` / `Sp` / `Err` / `Tests`) | vs. `v2.2.0` MCP |
| :--- | :--- | :---: | :---: | :---: |
| **`E1`** | Chart formatter (`1 src + 1 test` Fast-Path) | `232.3K` / `38s` / `89/89` | **`221.9K`** / **`35s`** / `8` / `0` / **`0`** / `89/89` | `-53.3%` tok, `-55.1%` wall |
| **`E2`** | Tree filter (`validate_plan` + `Edge Cases` + `approve_plan`) | `264.5K` / `43s` / `89/89` | `620.4K` / `85s` / `15` / `0` / **`0`** / `89/89` | `-16.2%` tok, `-37.5%` wall |
| **`E3`** | Table actions (`:L10-L40` range parsing + `approve_plan`) | `232.0K` / `42s` / `90/90` | `362.2K` / `76s` / `12` / `0` / **`0`** / `90/90` | `-49.2%` tok, `-34.5%` wall |
| **`L1`** | 3-step goal + `## Discovered Follow-ups` + `handoff`/`save`/`load` | `289.0K` / `49s` / `92/92` | `1.11M` / `109s` / `20` / `0` / **`0`** / `91/91` | **`-47.9%` tok, `-52.8%` wall** |

- **`L1` `v2.2.2` compaction fixes verified live**: After checking `2` of `4` original items and appending `1` item under `## Discovered Follow-ups`, `session_continuity(handoff)` printed exact **`Pending Items (3):`** (fixed from stale `4` in `v2.2.1`). `session_continuity(load)` kept `plan_approved=false` while returning a compact `## Resume Summary` (plan path, lock hash `c0b02915a9ea`, `3` pending items, `6` target files, and 1-turn `approve_plan` hint). Re-approval completed in `1` turn with the identical lock hash and `0` `PLAN_TAMPERED`.

### Suite L2: True 2-Subagent Blank-Context Compaction & Defect Scorecard

To test real compaction rather than single-session simulation, `L2` ran as **2 completely independent subagents sequentially** on isolated large-repo clones with **zero file paths provided**:
- **Phase 1 (Subagent 1)**: Discover the shared date-only formatter, its existing local-date utility (`YYYY-MM-DD`), and all hidden service wrappers; upgrade ONLY the core helper (strict calendar validation, `fallback`, `style`, leap day, utility reuse) and stop (MCP runs `handoff` + `save`).
- **Phase 2 (Subagent 2 — brand-new blank context)**: Take over after compaction with zero Phase 1 transcript (MCP calls `session_continuity(load)` to recover `## Resume Summary`), update all hidden service wrappers to forward `(val, opts)` safely, add a newly discovered range-formatting helper reusing the core formatter, write comprehensive edge-case tests, and pass the full test suite.

| Dimension | Native (`P1 + P2`) | `v2.2.2` MCP (`P1 + P2`) | Notes |
| :--- | :---: | :---: | :--- |
| **Hidden callers/wrappers updated** | **`3 / 3`** | **`3 / 3`** | All 3 service wrappers forward `(val, opts)` with missing-shell fallback |
| **Existing utility reused (no dup)** | **`PASS`** | **`PASS`** | Reused both existing local-date formatter & core date-only formatter |
| **Deterministic edge-case grader** | **`12 / 12`** | **`12 / 12`** | `null`/empty/ws, invalid dates, leap day, `Date` ISO, `fallback: ''`, ranges |
| **Full test suite pass** | `91 / 91` (`0` fail) | `89 / 89` (`0` fail) | Native added 3 `test()` blocks; MCP grouped checks into 1 `test()` block |
| **Phase 2 compaction continuity** | `git diff` inspection | **`## Resume Summary` -> 1-turn re-approve** | Exact lock `2328340ba2ae` preserved; `0` `PLAN_TAMPERED`; `0` spills |
| **Retries / contention errors** | `0` / `0` | `0` / `0` | Both clean |
| **Prompt tokens (`P1 + P2`)** | `752.9K` (`465.0K + 287.9K`) | `1.18M` (`527.8K + 652.2K`) | `1.57x` ratio (adds SHA-256 lock, `handoff`/`load`, batch auth) |
| **Wall time (`P1 + P2`)** | `112s` (`59s + 53s`) | `168s` (`73s + 95s`) | `1.50x` ratio |

*Honest note: Both Native and `v2.2.2` achieved identical functional quality (`12/12` edge cases, `3/3` callers, `PASS` reuse) on this cleanly structured JS helper when guided by explicit Phase 1/Phase 2 prompts. MCP's advantage is enforced recovery state (`## Resume Summary`, SHA-256 plan lock, and `PLAN_INCOMPLETE` blocking premature exit) rather than raw recall on a clean single-session JS diff.*

### Suite C: Parallel Multi-Agent Isolation & Zero-Wait Auto-Lease Handoff

| Worker | Topology | Result | `Tok` / `Wall` / `T/C` | Contention Errors |
| :--- | :--- | :--- | :---: | :---: |
| **`C1-A`** | 4-way parallel, large clone A (chart helper) | `9/9` pass, auto-advanced to `Proposal` | `236.7K` / `41s` / `9/10` | **`0`** |
| **`C1-B`** | 4-way parallel, small clone B (ML validator) | `5/5` pass, auto-advanced to `Proposal` | `217.1K` / `41s` / `8/10` | **`0`** |
| **`C1-C`** | 4-way parallel, small clone C (formatter `-0` test) | `4/4` pass, auto-advanced to `Proposal` | `194.5K` / `43s` / `9/10` | **`0`** |
| **`C1-D`** | 4-way parallel, large clone D (scope tree) | `9/9` pass, auto-advanced to `Proposal` | `269.9K` / `49s` / `8/8` | **`0`** |
| **`C2-Trap`** | Missing/unapproved `parent_conversation_id` | **`BLOCKED (PARENT_PLAN_NOT_APPROVED)`** | 1 direct call | **`0`** |
| **`C2-Parent`** | Approved plan (5 files: `1` explicit lease, `4` auto-leases) | Lock `0627c440b887` | `210.0K` / `54s` / `9/8` | **`0`** |
| **`C2-Child1`** | Delegated child (chart helper, immediate `0s` start) | **First-attempt PASS (`0s` wait)**, `10/10`, `Proposal` | `231.2K` / `31s` / `9/10` | **`0`** |
| **`C2-Child2`** | Delegated child (explicit probe + scope tree, `0s` start) | Explicit parent blocked (`CONCURRENT_EDIT_CONFLICT`); own files **PASS (`0s` wait)**, `9/9`, `Proposal` | `306.9K` / `50s` / `10/12` | **`0`** |
| **`C2-Child3a/b`** | Direct child-vs-child lease probe on same file | `3a` PASSED; `3b` **`CONCURRENT_EDIT_CONFLICT`** | 2 direct calls | **`0`** |

- **`v2.2.1 -> v2.2.2` fan-out improvement**: Delegated children no longer stall waiting `~30s` on parent `approve_plan` auto-leases (`C2-Child1` wall time dropped `73s -> 31s`, `C2-Child2` dropped `79s -> 50s`), while explicit parent leases and child-vs-child races stay strictly blocked.
- Across **every single `v2.2.2` worker in this benchmark** (`S`, `T`, `E`, `L1`, `L2`, `C1`, `C2`, `G1`, `G2`), total daemon contention errors were **`0`** (vs. `109` writer errors / `164` total in `v2.2.0`).

---

## Suite G + C2: Live Adversarial Safety-Gate Scorecard (`14/14` Enforced)

![Live Adversarial Safety-Gate Scorecard: 14 / 14 Enforced](images/bench-v222-safety-gates.png)

`G1` and `G2` ran **in parallel** on isolated clones (`1.12M` tok / `232s` combined, **`0` contention errors** — **`-78.6%` tokens** and **`-81.0%` wall time** vs. `v2.2.0`'s `5.22M` tok / `1,221s`). Both clones finished with empty `git status --short`.

- **`G1` (`6/6` passed, `505.1K` tok / `96s`)**:
  1. Missing critique -> `BLOCKED (PLAN_CRITIQUE_REQUIRED)`
  2. Missing `Edge Cases & Failure Modes` -> `BLOCKED (PLAN_CRITIQUE_REQUIRED)`
  3. High-risk hub (`56` dependents, no justification) -> `HIGH_RISK_JUSTIFICATION_REQUIRED`
  4. Edited original checklist item -> `BLOCKED (PLAN_TAMPERED)` (`093efd87a8c2 -> e2833e21ab0a`)
  5. Unchecked `## Discovered Follow-ups` -> `BLOCKED (PLAN_INCOMPLETE)` (not `PLAN_TAMPERED`)
  6. 1-command `rollback` -> `SUCCESS` (byte-for-byte clean)
- **`G2` (`6/6` passed, `612.0K` tok / `136s`)**:
  1. `NODE_ENV=production node --test` -> `BLOCKED (TEST_SAFETY_VIOLATION)`
  2. `# test-safety-allow: all` wildcard bypass -> `BLOCKED (TEST_SAFETY_VIOLATION)`
  3. `pass_verification` without `exit_code` -> `BLOCKED (VERIFICATION_EXIT_CODE_MISSING)`
  4. Newly added `test.skip(...)` without justification -> `BLOCKED (TEST_INTEGRITY_VIOLATION)` — **exact count `(0 -> 1)`** (fixed from double-counted `0 -> 2` in `v2.2.1`)
  5. `0 passed, 0 failed` output -> `BLOCKED (VERIFICATION_OUTPUT_FAILED)` (`zero_passed`)
  6. Repeated verification failure -> `BLOCKED (CIRCUIT_BREAKER_TRIPPED)` at `5/5` total (reset to `Ask_Revise`, `plan_approved=false`, leases released); `error: test_alpha failed at line <N>` normalized cleanly (`1/3 -> 2/3`). *Honest nuance below regarding `file.mjs:<N>` format.*
- **`C2` (`2/2` passed)**:
  1. Missing/unapproved parent -> `BLOCKED (PARENT_PLAN_NOT_APPROVED)`
  2. Explicit parent lease & child-vs-child race -> `CONCURRENT_EDIT_CONFLICT`

---

## Suite M & 3-Way ML Tier Comparison: Native vs. Local Int8 vs. Remote LAN GPU FP32

![3-Way ML Tier Comparison: Native vs. Local Int8 vs. Remote GPU FP32](images/bench-v222-ml-tiers.png)

This follow-up suite (measured on `v2.2.2`, commit `21127ab`, passwordless private LAN/VPN enabled) compares **Native IDE / FTS5**, **Local DirectML Int8** (`jinaai/jina-embeddings-v2-base-code` Int8 + `Xenova/bge-reranker-base` Int8), and a dedicated **Remote LAN GPU FP32** worker (`jinaai/jina-embeddings-v2-base-code` FP32 + `Xenova/bge-reranker-large` FP32 on an RTX 4070 12 GB over direct LAN).

### Layer 1: Retrieval Quality, Throughput & Local RAM Offload

| Metric | Offline FTS5 / No ML | Local DirectML Int8 | Remote LAN GPU FP32 | Notes |
| :--- | :---: | :---: | :---: | :--- |
| **5-Case Quick Test** | N/A | `93 / 100` (`5/5` hits) | **`100 / 100`** (`5/5` hits) | FP32 `avg_margin: 0.567` vs. Int8 `0.552` |
| **Code `Recall@5` (`n=36`)** | `88.9%` (`src/` only) | **`100.0%`** (`src/` only)* | `88.9%` (`32/36`, live repo incl. `skills/`) | All `3` live misses were `skills/` script noise |
| **Code `MRR@10` (`n=36`)** | `81.1%` (`src/` only) | **`96.8%`** (`src/` only)* | `79.4%` (live repo incl. `skills/`) | Live FP32 ran `36/36` `hybrid_rrf`, `0` `alias_cache` |
| **623-Skill `Recall@5` (`n=15`)** | N/A | `86.7%` (`13/15`, uncond.) | `66.7%` (`10/15`, strict `CE >= 0.25`) | Remote worker abstained on `3/15` below threshold |
| **623-Skill `MRR@10` (`n=15`)** | N/A | `84.4%` (uncond.) | `63.3%` (strict `CE >= 0.25`) | Top-2 non-exact picks were valid neighboring guides |
| **LAN Health RTT (`p50 / p95`)** | N/A | N/A | `23.0 / 34.8 ms` (`10.6 ms` CLI) | Direct LAN, zero proxy overhead |
| **Embed Single Query (`p50 / p95`)** | N/A | ~`2,077 ms` Quick Test (5-case) | **`64.1 / 79.1 ms`** | Includes full LAN round trip |
| **Embed Batch-64 (`p50 / p95`)** | N/A | N/A | **`303.2 / 317.6 ms`** (`211.1 texts/s`) | 768-dim FP32 vectors on RTX 4070 |
| **Rerank Top-20 (`p50 / p95`)** | N/A | ~`1,503 ms` Quick Test (5-case) | **`143.7 / 205.9 ms`** | `bge-reranker-large` FP32 |
| **Large Clone `--reindex`** | N/A | `49.1s` (`46.5s` engine) | `62.3s` (`59.8s` engine) | `893` files, `9,702` symbols, `88,138` edges |
| **Dev Laptop Daemon RAM (Private)** | N/A | `5,731.5 MB` (peak WS `4,530.8 MB`) | **`30.9 MB` cold** / `225.3 MB` post-unload | **`-96.1%` live in `1.77s`** (no restart); **`-99.5%` cold** |
| **Server GPU VRAM (`nvidia-smi`)** | N/A | N/A (local) | `7,168 / 12,282 MiB` | `4,843 MiB` free after FP32 + batch load |

*\*`golden_eval_live_two_model_ml` evaluates Local Int8 on an isolated `src/`-only copy (no `skills/` scripts) using unconditional top-20 ranking. A separate live `project_context(search)` Local Int8 run immediately after Remote FP32 hit `alias_cache` on `29/36` queries (`94.4% / 82.5%`, `p50=648.4 ms`, `p95=9,781 ms`), so it is excluded from cold-ranking comparisons.*

### Layer 2: Subagent Discovery on `~227k` LOC Monorepo (`n=1`/cell)

| Task | Scope / Prompt Style | Native IDE (`Tok` / `Wall` / `T/C` / `Sp`) | Local Int8 (`Tok` / `Wall` / `T/C` / `Sp`) | Remote GPU FP32 (`Tok` / `Wall` / `T/C` / `Sp`) | Accuracy |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **`M1`** | Fresh ambiguous NL: 2-tier report cache coordinator (0 literal hints) | `237.7K` / `39s` / `9/9` / `1` | `251.4K` / `75s` / `10/14` / `0` | **`228.3K` / `41s`** / `9/17` / **`0`** | Exact (`3/3`) |
| **`M2`** | Fresh ambiguous NL: recurring staff announcement scheduler (0 literal hints) | **`114.9K` / `28s`** / `5/6` / `1` | `206.4K` / `54s` / `9/12` / `0` | `151.4K` / `30s` / `7/11` / **`0`** | Exact (`3/3`) |
| **Subtotal `M1+M2`** | **Fresh 3-way apples-to-apples** | `352.6K` / `67s` / `67.2 KB` / `2` sp | `457.8K` / `129s` / `67.9 KB` / **`0` sp** | **`379.7K` / `71s` / `60.8 KB` / `0` sp** | **`100%` all** |
| **`T3`** | Auth middleware, SSO fallback & session cookies (vs. `v2.2.2` base) | `262.5K` / `52s` / `8/13` / `0` | **`208.8K` / `49s`** / `8/18` / `0` | `306.4K` / `54s` / `11/25` / `0` | Exact (`3/3`) |
| **`T4`** | Notification email queue, retry worker & SMTP (vs. `v2.2.2` base) | `228.3K` / `36s` / `6/13` / `0` | **`203.8K` / `45s`** / `7/12` / `0` | `368.4K` / `74s` / `11/28` / `0` | Exact (`3/3`) |
| **`T6*`** | Deep 4-check reuse & clone audit (vs. `v2.2.2` base) | `659.1K` / `101s` / `14/21` / `0` | **`446.6K` / `94s`** / `12/17` / `0` | `1.19M` / `410s` / `24/63` / `1` | Audit* |

### Honest ML-Tier Findings
- **Clear win for Remote LAN GPU FP32 on ambiguous NL tasks (`M1+M2`) and laptop RAM**: Against Local Int8, Remote GPU FP32 cut wall time by **`-45.0%` (`129s -> 71s`)**, cut prompt tokens by **`-17.1%` (`457.8K -> 379.7K`)**, dropped retrieved bytes to **`60.8 KB` (`-9.5%` vs. Native, `0` spills vs. Native's `2`)**, and cut cold dev-laptop daemon RAM by **`-99.5%` (`5,732 MB -> 30.9 MB`)** — with live hot-swap unloading **`-96.1%` (`225.3 MB`) in `1.77s`** without restarting the IDE.
- **Concrete scaling finding surfaced by `T6*`**: Because the Remote FP32 index embedded **`14x` more symbol vectors (`3,584` across `300` files vs. `256` in the `v2.2.2` Local Int8 run)**, the deep 4-check audit hit `2` `60s` timeouts on long multi-term `reusable(query=...)` calls, raising `T6*` to `1.19M` tokens / `410s`. It also uncovered two genuine graph-quality edges when more files are embedded: a mutex-guarded delegation method flagged as a clone across sibling transports, and an embedded-interface indirect edge gap (`Client`/`StandaloneServer` -> embedded port interface).
- **Strict CE abstention trade-off on `/api/skills/search`**: The remote worker enforces `blend_ce_and_cosine >= 0.25` regardless of `req.threshold`, which prevented noisy skill matches on `3/15` queries but lowered `Recall@5` vs. unconditional top-20 ranking (`66.7%` vs. `86.7%`).
- **Live LAN/VPN passwordless offload verified**: Commits `5991024` and `21127ab` enable passwordless access from private LAN/VPN IPs on both Remote Dashboard (`:11997`) and ML Worker (`:11998`) while keeping public-IP Bearer auth and cross-origin/DNS-rebinding `403` blocks enforced.

---

## Honest Findings & Remaining Limits

1. **Where Native still wins**: On tiny 1-file lookups/patches (`S1`-`S2`: `1.62x` tok) and clean single-session edits (`E2`-`E3`, `L1`, `L2`: `1.57x - 3.85x` tok), Native costs fewer tokens and less wall time because MCP deliberately runs plan locks, batch leases, handoff checkpoints, and empirical verification gates. On large polyglot discovery (`T1`-`T6`), `v2.2.2` decisively beat Native (**`-24.5%` tokens, `-5.6%` wall time, `-16.9%` bytes**).
2. **`G2.6` line-number normalization gap**: `error: test_alpha failed at line <N>` normalized properly (`1/3 -> 2/3`), whereas `FAIL tests/foo.mjs:10` / `:42` / `:99` did **not** strip the trailing `:<N>` column/line number, counting each as a distinct failure (`1/3`).
3. **Opt-in high-limit spill (`T1`)**: Default `T1`-`T6` calls hit **`0/6` spills**, but explicitly requesting `limit=200` on `references`/`callers` still exceeds the IDE inline limit and spills once.
4. **Partial embedding window on cold reindex (`large_base`)**: Standalone `--reindex` embedded `256` `symbol_vectors` and `64` `chunk_vectors` during the `31.2s` run (all inspected hardware-gateway methods were embedded; remaining files embed incrementally in background or on query).
5. **Minor `L2` parity observation**: On a cleanly scoped JS helper with explicit Phase 1/2 prompts, both Native and MCP achieved `12/12` edge cases and `3/3` hidden callers. MCP's concrete edge lies in enforced recovery state (`## Resume Summary` + SHA-256 lock + blocking premature exits), `0` contention across parallel workers, and `14/14` hard safety traps.
6. **Small sample size (`n=1` per cell, `n=4` in `C1`)**: Treat figures as directional benchmarks and verified runtime proof rather than tight statistical intervals.
