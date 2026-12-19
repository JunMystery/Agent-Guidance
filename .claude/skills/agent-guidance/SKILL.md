---
name: agent-guidance
description: Core system standards check and token-optimized codebase context retrieval. Run this skill before performing any tool execution or codebase changes.
---

## When to use me
- At the start of every task, repository lookup, or phase transition (`plan -> build -> test -> review`).

## Execution Protocol (`agent-guidance` MCP)
1. **Init & Skills**: Call `task_pipeline(task, project_path, phase="plan")` FIRST (bundles skill discovery; skip redundant `guidance(search)`; pass `task`/`query` in concise English—translate non-English user prompts before calling while keeping user replies and `ask_question` options in the user's language). **Auto Skill Selection is ON by default** (toggleable in Dashboard `#rules`): when `SKILL_AUTO_SELECT` is emitted, evaluate matched skills and directly call `select_skills(skills=[...])` (or `skills=[]` if none apply) without `ask_question`. When toggled OFF (`SKILL_PROPOSAL`), confirm via `ask_question(..., is_multi_select=true)` in user's language before `select_skills(..., user_confirmed=true)`.
2. **Search & Bounded Read**: Use `project_context(operation="search" | "graph_rag" | "navigate" | "read" | "symbols")` (function-aware bounded reads: `400L` default / up to `800L` per symbol, configurable via `.agent-guidance.toml`). Batch files via `relative_paths=[...]` and pass `authorize=true` when reading to edit. Never use native IDE or shell read/search tools when MCP is available.
3. **Edit Gate, Reusability-First & Code Quality**: Batch-authorize via `workflow_gate(action="authorize_edit", relative_paths=[...])` or `approve_plan(user_confirmed=true)`. File-size thresholds adapt to the project (`code_graph.db` + `.agent-guidance.toml`; no hard 300/150 LOC file cap; exempt: docs, configs, data, assets, tests)—keep cohesive files intact, prioritize focused functions (`<= 60L` fn, `cyc <= 10`, `cog <= 15`, `nest <= 4`), and organize by domain/feature. Prefer reusable UI components, design tokens/assets, parameterized functions, and data-driven configs over hardcoded code across all GUIs and languages (search existing shared code first; avoid premature over-abstraction).
4. **Verify & Test Isolation**: Isolate tests from live user/prod data (temp dir / in-memory DB), prefer `patch.object`/DI with call assertions, guard production storage/backup writes, add/update focused tests for new logic/bug fixes (skip docs/configs/covered refactors), and verify via `guidance(operation="verify", ...)` plus static linters (`clippy`, `eslint`, `ruff`, `golangci-lint`).
