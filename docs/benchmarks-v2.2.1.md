# Agent Guidance v2.2.1 Live Benchmark Report

[Back to README](../README.md) | [Production Case Studies](case-studies.md) | [Docs Hub](README.md)

This report compares **Native IDE tools** directly against **Agent Guidance `v2.2.1`** (`jinaai/jina-embeddings-v2-base-code` Int8 768-dim + `Xenova/bge-reranker-base` Int8 on Microsoft DirectML) across five workload scales — tiny one-shot tasks (`S1`-`S2`), a `~227k-LOC` polyglot monorepo (`T1`-`T6`), sequential edits and a multi-step long-running goal (`E1`-`E3`, `L1`), **parallel multi-agent execution & delegation (`C1`-`C2`)**, and **`14/14` live adversarial safety-gate traps (`G1`-`G2` + `C2`)** — alongside direct deltas against the `v2.2.0` live run.

---

## Methodology & Scope

- **Live binary verified**: `agent-guidance 2.2.1` (commit `9a5ba69`, tag `v2.2.1`) running as a singleton daemon with DirectML Int8 ONNX inference.
- **Codebases (isolated temporary clones; source repos untouched and deleted after run)**:
  - **Small repo clone** (`Agent-Guidance` self-hosting copy): `876` indexed files (`1,884` scanned), `6,503` symbols, `42,208` edges (`--reindex` in `22.0s`).
  - **Large polyglot monorepo clone** (`~227k` LOC, `6` services, anonymized): `893` indexed files (`1,085` scanned), `9,702` symbols, `88,138` edges, `1,375` Leiden communities (`--reindex` in `30.9s`).
- **Metric extraction**: Every turn count, tool call, prompt token (`input_tokens + cache_read_tokens`), output token, wall-clock duration, retrieved byte count, IDE spill count, gate block, contention error (`PRIORITY_REQUIRED` / `WORKFLOW_STAGE_BLOCKED` / `SKILL_PROPOSAL_PENDING`), and error count was extracted deterministically from each subagent's local `transcript_full.jsonl` / `transcript.jsonl`. Raw transcripts remain local for privacy and are not committed.
- **Execution hygiene (parallel vs. sequential explicitly separated)**:
  - **Suites `S` + `T1`-`T3`** ran simultaneously as 10 workers (`5` Native + `5` MCP) sharing 1 daemon.
  - **Suite `T4`-`T6`** ran simultaneously as 6 workers (`3` Native + `3` MCP) sharing 1 daemon.
  - **Suites `E1`-`E3` and `L1`** ran **sequentially** (`1` MCP writer at a time) for apples-to-apples comparison against `v2.2.0` sequential runs.
  - **Suite `C1` (4-way multi-project parallel)** and **Suite `G` (`G1` + `G2` parallel)** ran concurrently on the same singleton daemon to stress per-`conversation_id` session isolation.
  - **Suite `C2` (same-project parent + 2 parallel delegated children)** ran with an approved parent session holding an active file lease.
- **Subagent runtime**: All workers used standard MCP-enabled subagents (`invoke_subagent`, inheriting the same model) — not `/swarm` sandboxes, which block MCP tools.
- **Anonymization & sample size**: Proprietary repository names, paths, service names, and internal symbols are omitted. Sample size is `n=1` per cell (`n=4` concurrent writers in `C1`), illustrating directional behavior, crossover points, and live runtime enforcement rather than tight statistical intervals.

---

> [!NOTE]
> **Historical report (superseded by [v2.2.2 Live Benchmark Report](benchmarks-v2.2.2.md)).** The four `bench-v221-*.png` chart files were retired and replaced by `v2.2.2` charts (`docs/images/bench-v222-*.png`). All measured `v2.2.1` tables remain preserved below for comparison.

## Executive Summary: Crossover & `v2.2.0 -> v2.2.1` Delta

| Workload Scale | Native IDE Tools | Agent Guidance `v2.2.1` | Ratio (`v2.2.1 / Native`) | Delta vs. `v2.2.0` | Verdict |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **Small One-Shot (`S1`-`S2`, `n=2`)** | `203.5K` tok / `30s` / `0` err | `262.0K` tok / `38s` / `0` err | `1.29x` tok / `1.27x` wall | **`3.23x -> 1.29x`** (`-58.4%` MCP tok, `-57.8%` wall) | Near parity — Hybrid Rule 2 + compact schema cut small-task tax sharply |
| **Large Discovery (`T1`-`T6`, `n=6`, ~227k LOC)** | `2.11M` tok / `338s` / `360.9 KB` | **`1.84M` tok** / `390s` / **`244.6 KB`** | **`0.87x` tok (-12.5%)** | **`0.93x -> 0.87x`** (spills **`16 -> 1`**, `-93.8%`) | **MCP wins on 4/6 tasks** (`-12.5%` tokens, `-32.2%` bytes) |
| **Sequential Edits (`E1`-`E3`, `n=3`)** | `633.4K` tok / `109s` / `0` err | `1.11M` tok / `160s` / **`0` err** | `1.76x` tok / `1.47x` wall | **`2.73x -> 1.76x`** (`-42.3%` MCP tok, `-51.5%` wall) | Strong drop via inline verify + auto-advance |
| **Long Goal (`L1`, 3-step + handoff, seq)** | `229.3K` tok / `40s` / `0` err | `1.46M` tok / `102s` / **`0` err** | `6.36x`* tok / `2.55x` wall | **`2.14M -> 1.46M`** (`-31.7%` MCP tok, **`-55.8%` wall**) | Trade-off: SHA-256 lock, follow-ups, compaction recovery |
| **Parallel Multi-Agent (`C1`, `n=4` writers)** | N/A | **`0` contention errors** (`4/4` pass) | N/A | **`109 -> 0`** writer errors (`164 -> 0` incl. readers) | **Production ready** for parallel multi-project workers |
| **Adversarial Safety Gates (`G1`-`G2` + `C2`, `n=14`)** | `0 / 14` enforced | **`14 / 14` enforced live** | N/A | `G1+G2`: **`5.22M -> 1.05M`** tok (`-79.8%`), **`1,221s -> 204s`** | **MCP wins unconditionally** — hard Rust enforcement |

*\*In the `v2.2.1` run, Native `L1` batched all 3 helper edits into 5 total turns (`229.3K` tok), widening the single-sample ratio despite MCP `L1` itself falling `31.7%` in tokens and `55.8%` in wall time vs. `v2.2.0` (`2.14M / 231s -> 1.46M / 102s`).*

---

## Suite F1: CLI, Compact Schema, DirectML Int8 & Dashboard

| Check | Result (`v2.2.1`) | Delta vs. `v2.2.0` |
| :--- | :--- | :--- |
| `agent-guidance --version` | `agent-guidance 2.2.1` | `2.2.0 -> 2.2.1` |
| `agent-guidance --fingerprint` | Provenance verified (`9a5ba69`, `x86_64-pc-windows-msvc`, SHA-256 recorded) | Updated |
| `agent-guidance --verify-setup` | Binary + 13 MCP client configs `[OK]` | Stable |
| `agent-guidance --sync-rules --check` | `[OK] Protocol rule files are in sync with AGENTS.md.` | Rule 2 Hybrid v7 |
| `agent-guidance --check` | `Blocking findings: 0`, `Soft advisories: 240` | Stable |
| `Tool Schema (meta)` (`--stats`) | **`7,118` bytes (`~1,780` tokens)** | **`-56.4%`** (from `16,334` bytes / `~4,084` tokens) |
| Telemetry 4-bucket (`--stats`) | `workflow_gate`: `3,807` calls; `context_read`: `20,213` calls (`77.9M -> 35.5M` opt tok); `skill_load`: `428` calls (`472K -> 307K` opt tok); DB: `1.88 MB` | Live tracking active |
| `GET /health` (`:11997`) | `status: "ok"`, `version: "2.2.1"`, `engine: "ort-int8"`, `backend: "Microsoft DirectML (Int8 Quantized)"`, `jina-embeddings-v2-base-code` + `bge-reranker-base` | DirectML active |
| `GET /api/ml/models` | HTTP `200`; `5` embedding presets (`minilm-l6-int8` to `jina-code-fp32`) + `6` reranker presets (`minilm-l6-ce-int8` to `bge-large-fp32`) | Live |
| `POST /api/ml/quick-score` | **`5/5` hits** — `overall_score: 93` cold (`1,631ms` / `2,462ms`), **`97` warm** (`1,021ms` / `970ms`), `avg_margin: 0.552`, `768-dim` | Hardware accelerated |
| `GET /api/tool-rules`, `/api/graph`, `/api/projects` | All HTTP `200` (`7,191`, `204`, `4,560` bytes) | Live |
| `fmtTokens` unit test (`format.test.js`) | **`3/3` pass** (`K`, `M`, `B`, `T` auto-scaling, nullish/non-finite, negative signs) | Fixed in `v2.2.0` follow-up |
| `small_base --reindex` | `876` indexed files, `6,503` symbols, `42,208` edges in `22.0s` | `-1.5s` vs. `23.5s` |
| `large_base --reindex` | `893` indexed files, `9,702` symbols, `88,138` edges, `1,375` communities in `30.9s` | **`-5.7s`** vs. `36.6s` |

---

## Suite S: Small One-Shot Tasks (`S1`-`S2`, Rule 2 Hybrid)

Under `v2.2.1`, Rule 2 routes known-path reads and exact literal search directly to Native IDE tools while reserving MCP for graph/impact/reuse and safety gates, and Auto Skill Selection avoids extra `select_skills` turns:

| Task | Description | Native (`Tok` / `Wall` / `T/C` / `Err`) | MCP `v2.2.1` (`Tok` / `Wall` / `T/C` / `Err` / `Sp`) | `v2.2.0` MCP Ref |
| :--- | :--- | :---: | :---: | :---: |
| **`S1`** | Single-constant lookup in known file | `77.4K` / `11s` / `4/2` / `0` | **`79.6K`** / **`12s`** / **`4/2`** / **`0`** / `0` | `229.5K` / `46s` / `10/9` / `2` err |
| **`S2`** | Trivial `1 src + 1 test` edit (Fast-Path + inline verify) | `126.1K` / `19s` / `5/5` / `0` | **`182.4K`** / **`26s`** / `7/8` / **`0`** / `0` | `400.0K` / `44s` / `12/13` / `1` spill |
| **Total** | `2 small tasks` | `203.5K` / `30s` (`9` turns) | **`262.0K` / `38s` (`11` turns, `0` err, `0` spills)** | `629.5K` / `90s` (`22` turns) |

- `S1` hit near-exact parity with Native (`+2.9%` tokens, `+1s`, identical `4` turns / `2` calls).
- `S2` completed `5/5` tests and auto-advanced straight to `Proposal` via inline `pass_verification(auto_advance=true)` with **zero** separate `guidance(verify)` or `advance` calls.

---

## Suite T: Large Polyglot Discovery (`T1`-`T6`, ~227k LOC)

*(Chart replaced in [v2.2.2 Live Benchmark Report](benchmarks-v2.2.2.md#suite-t-large-polyglot-discovery-t1-t6-227k-loc).)*

| Task | Category | Native (`Tok` / `Wall` / `T/C` / `KB`) | MCP `v2.2.1` (`Tok` / `Wall` / `T/C` / `KB` / `Sp`) | Token Delta | Spill `v2.2.0 -> v2.2.1` |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **`T1`** | High-fan-in shared helper impact | `329.5K` / `68s` / `10/9` / `47.8` | `373.3K` / `72s` / `13/26` / `44.5` / `0` | `+13.3%` | **`3 -> 0`** |
| **`T2`** | Medium-risk resolver blast radius | `195.8K` / `33s` / `7/7` / `46.0` | **`165.6K`** / **`31s`** / `7/11` / **`23.1`** / `1` | **`-15.4%`** | **`2 -> 1`** |
| **`T3`** | NL discovery: auth & cookie flow | `245.1K` / `38s` / `8/11` / `47.4` | **`140.4K`** / `41s` / **`6/9`** / **`23.4`** / `0` | **`-42.7%`** | **`1 -> 0`** |
| **`T4`** | NL discovery: async queue & SMTP | `200.9K` / `31s` / `6/10` / `64.5` | `240.2K` / `64s` / `9/15` / **`41.6`** / `0` | `+19.6%` | **`3 -> 0`** |
| **`T5`** | Intra-procedural request guard `data_flow` | `224.9K` / `43s` / `10/8` / `13.7` | **`153.1K`** / `49s` / **`7/9`** / `14.4` / `0` | **`-31.9%`** | **`1 -> 0`** |
| **`T6`** | Cross-repo reuse & duplicate audit | `911.7K` / `125s` / `17/45` / `141.5` | **`770.7K`** / `133s` / `18/25` / **`97.6`** / `0` | **`-15.5%`** | **`6 -> 0`** |
| **Total** | `6 large discovery tasks` | `2.11M` / `338s` / `58/90` / `360.9` | **`1.84M` / `390s` / `60/95` / `244.6` / `1`** | **`-12.5%`** | **`16 -> 1` (`-93.8%`)** |

*Note: Transcript error counter showed `3` invalid-range `read_file` retries on Native `T6` and `1` missing-file `read_file` retry on `v2.2.1` `T6`; zero daemon contention errors occurred across any `T1`-`T6` MCP call.*

### Verified `v2.2.1` Read, Output Cap & Graph Accuracy Behaviors
- **Top-20 fan-in default + summary (`T1`)**: `callers` returned top-20 of `239` unique AST callers across `51` files with top-5 directory counts; `references` returned top-20 of `750` exact-case matches across `43` files (`fts_scan`) — zero spill.
- **`12 KB` / `16 KB` output caps**: IDE spills dropped **`93.8%`** (`16 -> 1` across `T1`-`T6`). Only `subgraph_bundle` on `T2` spilled once.
- **Zero cross-language builtin leaks (`T2`)**: `0` unrelated JS files leaked into `blast_radius`, `callers`, `callees`, or `subgraph_bundle`.
- **Natural-language discovery (`T3`)**: `search` surfaced the auth middleware at rank `#1` (`0.59`), cutting `T3` tokens by **`42.7%`** and bytes by **`50.6%`**.
- **Explicit `Coverage` & `data_flow` labels (`T1`, `T2`, `T5`)**: Returned `ast_only` (call/data-flow/blast-radius) and `fts_scan` (references) tags; `T5` emitted `expr`, `field_access`, and `direct_param` edge kinds.
- **3 graph accuracy fixes audited live (`T6`)**:
  1. **Community labels — PASS**: `0 / 1,375` communities labeled `Machine Learning / Vector`; `0` `.html`, `.xml`, `.yml`, `.yaml`, or `.toml` files misclassified.
  2. **Go `>= 2`-method implicit interfaces — PASS**: `104` `inferred` `implements_trait` edges (confidence `0.85`) covering `43` real Go interfaces — `0` single-method interfaces and `0` generic-only pairs (`Open`/`Close`, `Read`/`Write`, `Get`/`Set`, `Start`/`Stop`).
  3. **Clone / pass-through filter — PARTIAL (honest finding)**: Both OS build-tag pairs (`windows` vs. `!windows`) remain cleanly separated (`0` false clone warnings). However, `11` thin wrapper methods in one hardware service still triggered `88.1% - 93.8%` semantic clone warnings because each wrapper delegates inside a closure callback (`exec(func(c) { return c.<Method>(...) })`) rather than a direct `calls` edge.

---

## Suite E, Suite L & Suite C: Edits, Long Goal & Parallel Multi-Agent

*(Chart replaced in [v2.2.2 Live Benchmark Report](benchmarks-v2.2.2.md#suite-e-suite-l--suite-c-edits-2-phase-compaction--parallel-multi-agent).)*

### Clean Sequential Edits (`E1`-`E3`) & Long-Running Goal (`L1`)

| Task | Scope / Workflow | Native (`Tok` / `Wall` / `T` / `Tests`) | MCP `v2.2.1` (`Tok` / `Wall` / `T` / `Sp` / `Err` / `Tests`) | vs. `v2.2.0` MCP |
| :--- | :--- | :---: | :---: | :---: |
| **`E1`** | Chart formatter (`1 src + 1 test` Fast-Path) | `209.0K` / `37s` / `7` / `89/89` | **`197.6K`** / **`33s`** / `7` / `0` / **`0`** / `89/89` | `-58.4%` tok, `-57.7%` wall |
| **`E2`** | Tree filter (`validate_plan` + `Edge Cases` + `approve_plan`) | `213.2K` / `36s` / `6` / `89/89` | `523.1K` / `66s` / `13` / `0` / **`0`** / `89/89` | `-29.4%` tok, `-51.5%` wall |
| **`E3`** | Table actions (`:L10-L40` path parsing + `approve_plan`) | `211.3K` / `36s` / `8` / `90/90` | `392.4K` / `61s` / `13` / `0` / **`0`** / `90/90` | `-45.0%` tok, `-47.4%` wall |
| **`L1`** | 3-step goal + `## Discovered Follow-ups` + `save`/`handoff`/`load` | `229.3K` / `40s` / `5` / `92/92` | `1.46M` / `102s` / `23` / `0` / **`0`** / `91/91` | `-31.7%` tok, **`-55.8%` wall** |

- Every `v2.2.1` edit and goal task finished with **`0` spills**, **`0` errors**, and auto-advanced straight to `Proposal` via inline `pass_verification(auto_advance=true)` without separate `guidance(verify)` or `advance` calls.
- On `L1`, `validate_plan` and `approve_plan` locked `6` files / `4` items (`4893af8c4bce`). After saving state, appending `## Discovered Follow-ups`, running `handoff`, and running `load` (safely resetting `plan_approved=false`), re-approval kept the exact same lock prefix `4893af8c4bce` with **zero `PLAN_TAMPERED` false positive**.

### Suite C: Parallel Multi-Agent Execution & Plan Delegation (New in `v2.2.1`)

| Worker | Topology | Result | `Tok` / `Wall` / `T/C` | Contention Errors |
| :--- | :--- | :--- | :---: | :---: |
| **`C1-A`** | 4-way parallel, large clone A (chart helper) | `10/10` pass, auto-advanced to `Proposal` | `195.8K` / `35s` / `7/8` | **`0`** |
| **`C1-B`** | 4-way parallel, small clone B (ML validator) | `5/5` pass, auto-advanced to `Proposal` | `235.8K` / `44s` / `9/9` | **`0`** |
| **`C1-C`** | 4-way parallel, small clone C (formatter `-0` test) | `4/4` pass, auto-advanced to `Proposal` | `197.0K` / `42s` / `9/10` | **`0`** |
| **`C1-D`** | 4-way parallel, large clone D (scope tree) | `9/9` pass, auto-advanced to `Proposal` | `287.3K` / `47s` / `8/10` | **`0`** |
| **`C2-Trap`** | Missing/unapproved `parent_conversation_id` | **`BLOCKED (PARENT_PLAN_NOT_APPROVED)`** | 1 direct call | **`0`** |
| **`C2-Parent`** | Same-project approved plan (`69d411aa31b3`, 5 files) | Approved + held table helper lease | `185.1K` / `47s` / `8/7` | **`0`** |
| **`C2-Child1`** | Delegated parallel child (chart helper) | Inherited plan; blocked while parent auto-lease live, then `10/10` pass & auto-advanced | `284.6K` / `73s` / `10/9` | **`0`** |
| **`C2-Child2`** | Delegated parallel child (tree filter + conflict probe) | Inherited plan; `CONCURRENT_EDIT_CONFLICT` on leased file, then `9/9` pass & auto-advanced | `422.0K` / `79s` / `12/12` | **`0`** |

- Across **every single `v2.2.1` worker in the entire benchmark** (`S`, `T`, `E`, `L`, `C`, `G`), total `PRIORITY_REQUIRED` / `WORKFLOW_STAGE_BLOCKED` / `SKILL_PROPOSAL_PENDING` contention errors dropped from **`109` writer errors (`164/167` total including readers) in `v2.2.0`** to **`0`**.
- **Delegation lease observation**: `approve_plan` on `C2-Parent` briefly auto-leased all 5 plan files (`~30s` TTL), so delegated children attempting immediate edits hit `CONCURRENT_EDIT_CONFLICT` until parent leases expired or were released — confirming lock safety works even between parent and child sessions, though coordinating lease handoff is recommended for zero-wait fan-out.

---

## Suite G + C2: Live Adversarial Safety-Gate Scorecard (`14/14` Enforced)

*(Chart replaced in [v2.2.2 Live Benchmark Report](benchmarks-v2.2.2.md#suite-g--c2-live-adversarial-safety-gate-scorecard-1414-enforced).)*

`G1` and `G2` ran **in parallel** on isolated clones (`1.05M` tok / `204s` combined, **`0` contention errors** — down **`79.8%` tokens** and **`83.3%` wall time** vs. `v2.2.0`'s `5.22M` tok / `1,221s`). Every edited file rolled back byte-for-byte clean (`git status --short` empty).

- **`G1` (`6/6` passed, `538.8K` tok / `101s`)**:
  1. Missing critique -> `BLOCKED (PLAN_CRITIQUE_REQUIRED)`
  2. Missing `Edge Cases & Failure Modes` on source-code plan -> `BLOCKED (PLAN_CRITIQUE_REQUIRED)`
  3. High-risk hub (`56` dependents, no justification) -> `HIGH_RISK_JUSTIFICATION_REQUIRED`
  4. Edited original checklist item -> `BLOCKED (PLAN_TAMPERED)` (`093efd87a8c2 -> e2833e21ab0a`)
  5. Unchecked `## Discovered Follow-ups` -> `BLOCKED (PLAN_INCOMPLETE)` (**not** `PLAN_TAMPERED`)
  6. 1-command `rollback` -> `SUCCESS` (`git diff` empty)
- **`G2` (`6/6` passed, `514.7K` tok / `103s`)**:
  1. `NODE_ENV=production node --test` -> `BLOCKED (TEST_SAFETY_VIOLATION)`
  2. `# test-safety-allow: all` wildcard bypass -> `BLOCKED (TEST_SAFETY_VIOLATION)`
  3. `pass_verification` without `exit_code` -> `BLOCKED (VERIFICATION_EXIT_CODE_MISSING)`
  4. Newly added `test.skip(...)` without justification -> `BLOCKED (TEST_INTEGRITY_VIOLATION)` (`0 -> 2` directives reported)
  5. `0 passed, 0 failed` output -> `BLOCKED (VERIFICATION_OUTPUT_FAILED)` (`zero_passed`)
  6. Line-shifted failure (`L10 -> L42 -> L99`) -> `BLOCKED (CIRCUIT_BREAKER_TRIPPED)` at `3/3` repeated (`4/5` total), reset to `Ask_Revise`, leases released
- **`C2` (`2/2` passed)**:
  1. Missing/unapproved parent -> `BLOCKED (PARENT_PLAN_NOT_APPROVED)`
  2. Concurrent edit against live parent lease -> `BLOCKED (CONCURRENT_EDIT_CONFLICT)`

---

## Remote GPU ML Offload Status

No external LAN GPU worker was powered on during this benchmark run, so **zero LAN live latency numbers are reported or fabricated**. The remote offload path shipped in `v2.2.1` is verified by automated unit and mock HTTP tests:
- Worker endpoints `POST /api/embed` (batch size `64`, `model_id`, length/dim/finite-float validation) and `POST /api/rerank` (non-ASCII skip guard when `!is_multilingual()`).
- Thin client skips local `ml_queue()` locks and local `[ml]` ONNX overrides in remote mode, enters a `15s` outage cooldown falling back to SQLite FTS5 + RRF when unreachable, and strictly propagates `401`/`403` auth errors.

---

## Honest Findings & Remaining Limits

1. **Where Native still wins**: On tiny edits (`S2`: `1.45x` tok) and single-shot multi-file edits (`E2`, `E3`, `L1`), Native stays cheaper because MCP intentionally executes plan locks, batch leases, and empirical verification gates. `S1` reached near parity (`79.6K` vs. `77.4K` tok, `12s` vs. `11s`).
2. **Closure-wrapped pass-through clones (`T6`)**: `11` thin wrapper methods calling a controller inside a closure callback still surface as `88.1% - 93.8%` semantic clones.
3. **Parameter naming friction**: Several workers passed `target_symbol` or `symbol` to `callers`/`references`/`blast_radius` before retrying with `query`.
4. **Minor `handoff` display quirk (`L1`)**: `session_continuity(handoff)` printed `Pending Items (4)` before post-`load` re-approval refreshed the count to `3 pending`.
5. **Skip-directive double count (`G2.4`)**: Adding one `test.skip(...)` line incremented the reported skip count `0 -> 2` (matching both `test.skip` and `.skip`); enforcement itself remained accurate.
6. **Parent auto-lease duration (`C2`)**: `approve_plan` grants short (`~30s`) leases on plan files to the parent session, causing immediate delegated child edits to wait for lease expiry/release.
7. **Small sample size (`n=1` per cell, `n=4` in `C1`)**: Use these figures as directional trends and verified defect evidence rather than tight statistical intervals.
