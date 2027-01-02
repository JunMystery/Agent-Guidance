# Auto Skill Discovery Pipeline

This document describes the hybrid **local ML + AI agent evaluation** pipeline used by the Agent Guidance MCP server to analyze natural-language prompts, rank matching skills, and support both automatic loading and full manual user control.

---

## Architecture Workflow

```mermaid
flowchart TD
    A["Natural-Language Prompt (e.g., 'Add JWT auth in Rust API')"] --> B["Intent & Mention Parser (guidance_intent.rs)"]
    B -->|"Bypass pure Q&A / strip IDE slash commands"| C["Stage 1: Hybrid Vector + Lexical Recall (Jina Code Int8 ONNX default)"]
    C --> D["Stage 1.5: GraphRAG Code-Vector Context Gating (skill_graphrag_gate.rs)"]
    D --> E["Stage 2: Project Compatibility Filter + BGE Cross-Encoder Rerank (llm_selector.rs, top-20, >= 0.65)"]
    E --> F["Usage Analytics Boost & Tiering (Mentioned -> Domain -> Tooling)"]
    F --> G{"Auto Skill Selection ON? (auto_select_skills)"}
    G -->|"Default: ON (SKILL_AUTO_SELECT)"| H["AI Agent Evaluates Shortlist & Calls select_skills"]
    G -->|"Manual: OFF (SKILL_PROPOSAL)"| I["ask_question Multi-Select -> User Confirms -> select_skills"]
    B -->|"Direct name or /skill mention (score 1.0)"| F
    J["Manual Override (select_skills / Dashboard #skills)"] --> K["Task-Sliced Skill Content Loaded"]
    H --> K
    I --> K
```

---

## Processing Phases

### 1. Intent Analysis, Slash-Command Stripping & Mention Pinning
* **Files**: `src/mcp/tools/guidance_intent.rs` & `src/mcp/tools/guidance_search.rs`
* **Action**: Runs `analyze_query_intent` strictly on the primary user prompt before appending recent task or file context:
  * Strips known IDE slash commands (e.g., `/plan`, `/grill-me`, `/compact`).
  * Bypasses skill proposals for pure informational Q&A unless a skill is explicitly named.
  * Detects directly named skills or `/<skill-name>` mentions so they bypass domain compatibility filters and are pinned to the front with score `1.0` (`(Recommended)`).

### 2. Stage 1: Hybrid Vector + Lexical Recall
* **Files**: `src/ml/embeddings/search.rs` (`hybrid_vector_search_with_context`) & `src/catalog/store.rs`
* **Action**: Loads all **632 embedded skills** plus local workspace/staged skills, embeds the natural-language prompt via **`jinaai/jina-embeddings-v2-base-code`** (768-dim Int8 ONNX default, ~154 MB; selectable presets from 22 MB MiniLM to FP32 in Dashboard `#settings`, with legacy Arctic offline fallback), and scores cached passage vectors using cosine similarity plus exact-name and semantic-doc keyword boosts (top-30 candidates).

### 3. Stage 1.5: GraphRAG Code-Vector Context Gating
* **File**: `src/ml/skill_graphrag_gate.rs` (`apply_graphrag_context_gating_with_vectors`)
* **Action**: Max-pools each candidate skill vector against the repository's top-10 code vectors from `.agent-context/code_graph.db`:
  * Boosts skills with strong contextual resonance (`max_sim >= 0.72`).
  * Softly penalizes low-resonance skills (`max_sim < 0.55`) unless directly mentioned, token-matched, or universal.
  * Gracefully bypasses gating for universal meta tasks or repos without an indexed code graph.

### 4. Stage 2: Project Compatibility Filter, Cross-Encoder Rerank & Tech Expansion
* **Files**: `src/mcp/tools/guidance_search_stages.rs`, `src/ml/llm_selector_filter.rs`, & `src/ml/llm_selector.rs` (`LLMSelector::rerank`)
* **Action**: Filters candidates against detected project language, single-ecosystem framework, and specialized domain affinity (direct prompt mentions bypass filtering), then reranks the top-20 candidates in batches of 8 with **`Xenova/bge-reranker-base`** (Int8 ONNX default, ~266 MB; selectable presets from 22 MB MiniLM to 2.14 GB `bge-reranker-large` FP32 in Dashboard `#settings`; sentence-pair `(query, passage)` logits mapped to probability with `>= 0.65` relevance cutoff):
  * **Tech-Stack Expansion**: Only runs a secondary expanded search with primary repo languages if Stage 1 yields exactly `1` high-confidence (`>= 0.70`) skill, preventing unrelated repo-language noise on casual prompts.
  * **Graceful Fallback**: Falls back to strict keyword relevance scoring when the cross-encoder is unavailable or when an English-only cross-encoder receives a non-ASCII query.

### 5. Analytics Boost & Tiering
* **Files**: `src/ml/skill_analytics.rs` & `src/mcp/tools/guidance_search_stages.rs` (`tier_skill_results`)
* **Action**: Applies up to `+0.12` historical project usage bonus (`+0.02` per prior selection for candidates already `>= 0.65`), removes duplicates below `0.65`, and orders results as: **mentioned skills -> domain skills -> tooling skills**.

---

## Auto Mode vs. Manual User Control

Local Int8 ONNX models handle semantic matching and ranking inside the Rust MCP binary (requiring no external LLM API keys); the AI coding agent performs the final relevance judgment in Auto mode. Users retain full control via three mechanisms:

1. **Auto Skill Selection (Default: ON — `SKILL_AUTO_SELECT`)**: Resolved via `resolve_auto_select_skills` (`src/mcp/tools/micro_rules.rs`, `src/mcp/tools/guidance_format.rs`). After ML narrows 632+ skills to a ranked shortlist, the AI agent evaluates the matched candidates and immediately calls `select_skills(skills=[...])` (or `skills=[]` if none fit) without interrupting the user.
2. **Manual Confirmation Mode (OFF — `SKILL_PROPOSAL`)**: Toggle **Auto Skill Selection** OFF globally or per project in Dashboard `#rules` (writes `auto_select_skills = false` to `.agent-context/tool_rules.toml`). Switching to manual mode enforces `USER_CONFIRMATION_REQUIRED` (`src/mcp/tools/skills_gate.rs`), requiring the agent to present localized `ask_question` multi-select options and wait for `select_skills(skills=[...], user_confirmed=true)`.
3. **Direct Manual Pinning, Browsing & Override**:
   * **Prompt mention / `/<skill-name>`**: Explicitly name any skill in your prompt to bypass domain filters and pin it first (`score = 1.0`).
   * **Direct tool calls**: Inspect the catalog with `guidance(operation="list" | "search" | "get")` or invoke `select_skills(skills=[...])` directly (or pass `skills=[]` to skip).
   * **Skill Registry (`#skills`)**: Browse, create/edit staged overrides (`~/.agent-guidance/staging/skills/`), revert, or delete skills from the embedded HTML dashboard.

Loaded skills are task-sliced (`slice_skill_markdown`) so oversized guidelines stay compact in the agent's context window.

---

## Extending Triggers in Skill Files

To register any new or existing skill in the Auto Skill Discovery pipeline, simply add frontmatter tags to the skill's `SKILL.md` file:

```yaml
---
name: my-custom-skill
description: Guidelines for custom operations
triggers: [custom, operations, modularize, modular]
anchors: [custom-anchor]
dependencies: [base-standard-identifier]
---
```
* Adding words to `triggers` will automatically feed them to the matching engine.
* Declaring `anchors` will map those keywords to this file as top-priority recommendations.
