# Visual Assets & Image Generation Prompts

[Back to README](../../README.md) | [Docs Hub](../README.md)

All diagrams in the repository README and core documentation use a unified, lightweight, hand-drawn editorial sketch aesthetic on warm off-white notebook paper. No UI screenshots, dark neon banners, or dense text walls are used, so visuals stay legible on both GitHub Light and Dark Mode and do not rot when the dashboard UI evolves.

---

## Asset Mapping

| File | Used In | Role | Aspect Ratio |
| :--- | :--- | :--- | :--- |
| `docs/images/hero-sketch.png` | `README.md` | Hero banner highlighting the 4 `v2.2.0` pillars around the Rust MCP Conductor | `16:9` |
| `docs/images/anti-hallucination-lifecycle.png` | `README.md` | Drift & blind retry loops vs. `v2.2.0` enforced 5-step pipeline, SHA-256 lock & follow-ups | `16:9` |
| `docs/images/ml-graphrag-read-shield.png` | `README.md` | 2-Model Int8 ONNX (`jina-code 768d` + `bge-reranker-base`) + `doc_comment` FTS5 + bounded reads | `16:9` |
| `docs/images/html-dashboard-3-graphs.png` | `README.md`, `docs/dashboard.md` | Embedded `:11997` Command Deck wireframe (3 graphs, 4-bucket telemetry, ML Selector, Quick Test, `623` skills) | `16:9` |
| `docs/images/dual-role-ml-topology.png` | `README.md` | Singleton local Rust MCP daemon (`~15 MB`), optional LAN ML worker (`:11998`), and FTS5 fallback | `16:9` |
| `docs/images/bench-v220-small-vs-large.png` | `docs/benchmarks-v2.2.0.md` | Code-rendered 2x PNG crossover chart: Small (`S1`-`S2`) vs. Large (`T1`-`T6`) vs. Edits/Goal (`E1`-`E3`, `L1`) | `16:9` |
| `docs/images/bench-v220-read-discovery.png` | `docs/benchmarks-v2.2.0.md` | Code-rendered 2x PNG bar chart: `T1`-`T6` prompt tokens (`Native` vs. `v2.2.0`) | `16:9` |
| `docs/images/bench-v220-edits-and-goal.png` | `docs/benchmarks-v2.2.0.md` | Code-rendered 2x PNG chart: `E1`-`E3` + `L1` Native vs. Sequential vs. Concurrent contention | `16:9` |
| `docs/images/bench-v220-safety-gates.png` | `docs/benchmarks-v2.2.0.md` | Code-rendered 2x PNG scorecard: `12/12` adversarial safety gates enforced live vs. `0/12` Native | `16:9` |
| `docs/images/logo.png`, `docs/images/logo.ico` | `README.md`, binary / tray / favicon | Matching doodle-sketch compass & code-graph emblem (preserved across releases) | Square |

*Note: All four `bench-v220-*.png` charts are rendered deterministically via code (SVG + headless Edge/Chromium at 2x DPR from anonymized `transcript.jsonl` telemetry), NOT AI image generation, to guarantee exact numbers and zero hallucinated text.*

---

## Shared Style Specification

Prepend this style block to every prompt when regenerating images (Nano Banana, Gemini Imagen, GPT Image, Midjourney, or similar):

```text
Minimalist hand-drawn editorial technical sketch illustration on warm off-white drafting notebook paper (#FAF9F6) with a very faint light-gray dot grid (#E5E2DC) and subtle soft paper-edge margin so it frames cleanly on both light and dark backgrounds. Clean charcoal fineliner ink linework (#1E242B) with hand-sketched rounded boxes, crisp curved arrows, tiny notebook doodle icons, generous airy whitespace, and light translucent watercolor/highlighter accents: calm teal (#0D9488), soft warm amber (#D97706), muted slate (#64748B), and muted coral (#DC2626) only where contrasting broken/drifting behavior. Clean, highly legible hand-lettered architectural sans-serif headings and short 2-4 word labels only. Landscape 16:9 widescreen format. No dark background, no neon glow, no 3D glossy renders, no screenshots, no emojis, no cluttered small text, no watermarks.
```

---

## Reproducible Prompts

### 1. Hero Banner (`docs/images/hero-sketch.png`)

```text
[Shared Style Specification]

Composition:
- Top centered clean hand-lettered title: "Agent Guidance MCP"
- Subtitle directly underneath: "Long-Session Context & Guardrails for AI Coding Agents"
- Center: a clean hand-sketched circular/rounded notebook hub with a simple Rust gear and conductor compass doodle labeled "Rust MCP Conductor"
- 4 airy hand-drawn rounded cards placed symmetrically around the center hub, connected by crisp curved ink arrows:
  - Top-left card (soft teal watercolor wash): heading "Code Graph + Vector DB", tiny node-graph doodle, caption "No Hallucination"
  - Top-right card (soft amber watercolor wash): heading "Critique & Plan Gates", tiny checklist with checkmarks doodle, caption "Strict Task Adherence"
  - Bottom-left card (soft amber/teal wash): heading "Loop-Free Self-Repair", tiny shield and 3-step circuit breaker doodle, caption "Snapshots + Max 3 Retries"
  - Bottom-right card (soft slate/teal wash): heading "HTML Deck + 3 Graphs", tiny wireframe graph doodle, caption "Zero External Runtime"

Ensure every single word is spelled accurately and sharply legible.
```

### 2. Drift vs. Guardrails Lifecycle (`docs/images/anti-hallucination-lifecycle.png`)

```text
[Shared Style Specification — include muted coral (#DC2626) ONLY on the left panel]

Composition:
- Top centered title: "Why Agents Drift vs. How Agent Guidance Stays On Track"
- Clean two-panel side-by-side layout separated by a thin vertical dashed ink divider:
  - Left panel (~35% width, soft muted coral tint header labeled "Without Guardrails"): a tangled chaotic coral-red scribble loop connecting 4 crooked sketchy labels in a circular knot: "Full-File Dumps" -> "Context Drift" -> "Hallucinated Edits" -> "Endless Fix Loops" with dizzy looping arrows.
  - Right panel (~65% width, calm teal header labeled "With Agent Guidance"): clean left-to-right hand-drawn linear pipeline of 5 crisp rounded boxes connected by neat horizontal arrows:
    1. "1. Task Pipeline"
    2. "2. Plan + Critique"
    3. "3. ML + Graph Search"
    4. "4. Snapshot & Build"
    5. "5. Verify & Check Off"
  - Underneath box 5 on the right panel, a small warm-amber safety branch arrow pointing to a rounded box: "Fail -> Self-Repair (Max 3)" -> "Circuit Breaker + Rollback"
  - Spanning cleanly along the bottom of the right panel, a calm light-slate foundation bar labeled: "Multi-Week Session Memory & Pinned Learnings"

Ensure every single word is spelled accurately and sharply legible.
```

### 3. Per-Project Vector DB, ML & AST Sliced Reads (`docs/images/ml-graphrag-read-shield.png`)

```text
[Shared Style Specification]

Composition:
- Top centered title: "Per-Project Vector DB, Code Graph & Sliced Reads"
- Clean 2-step horizontal whiteboard flow with generous whitespace:
  - Left side (heading "Step 1: ML + Graph Discovery", soft slate/teal wash): a neat stacked 3-layer sketch inside a dashed container labeled "code_graph.db":
    - Top layer: "Level 0: Subsystems"
    - Middle layer: "Level 1: Leiden Modules"
    - Bottom layer: "Level 2: AST Call + Data-Flow"
    - Beside the stack, a clean notebook tag with a small magnifying-glass doodle titled "Local Int8 ONNX ML" with 3 crisp short bullets:
      - "NL Vector + FTS5 Search"
      - "Skill Context Gate"
      - "Clone Detection"
  - Center arrow from Left to Right labeled: "Pinpoint Exact Symbol"
  - Right side (heading "Step 2: AST Sliced Reads", calm teal wash): a sketch of a tall source-code page entering a clean hand-drawn funnel labeled "AST Slicer" with short labels "Target Symbol", "Skeleton", "Zoom Read", "1-Hop < 250 LOC". Exiting the funnel is a compact crisp code card with a highlighted teal banner labeled:
    - "Code-Read Payload Shield"
    - "57.7% - 85.9% Smaller Reads"
    - Small neat footnote underneath: "Code-read payloads only"

Ensure every single word and percentage ("57.7% - 85.9% Smaller Reads") is spelled accurately and sharply legible. Do NOT imply total LLM token savings.
```

### 4. Embedded HTML Command Deck & 3 Code Graphs (`docs/images/html-dashboard-3-graphs.png`)

```text
[Shared Style Specification]

Composition:
- Top centered title: "Embedded HTML Command Deck (:11997) & 3 Code Graphs"
- Main centerpiece: a clean, minimalist hand-sketched browser window wireframe (NOT a screenshot! Simple charcoal ink rectangle outline, 3 tiny window dots top-left, simple URL pill reading "127.0.0.1:11997").
- Across the upper 65% inside the browser wireframe, 3 equal-width clean hand-drawn graph cards side by side:
  - Card 1 (soft teal wash): title "1. File Dependencies", minimal doodle of clustered circles/globes connected by neat arrows, subtitle "3D Globes / 2D Islands"
  - Card 2 (soft amber wash): title "2. Function Drill-Down", minimal doodle of 3 columns (left small pods -> center box -> right small pods) with curved arrows labeled "Callers -> File -> Callees", subtitle "2D Pods / 3D Satellites"
  - Card 3 (soft slate/teal wash): title "3. Symbol Graph", minimal doodle of a circular ring with delicate curved inner bundled arcs connecting ring segments, subtitle "Radial Edge Bundling"
- Across the lower 25% inside the browser wireframe, 4 compact minimalist hand-drawn tiles in one neat horizontal row:
  - "Read Telemetry" (tiny bar chart doodle)
  - "Actions Log" (tiny list doodle)
  - "Micro-Rules" (tiny sliders/toggle doodle)
  - "623 Skills" (tiny cards stack doodle)

Ensure every single word is spelled accurately and sharply legible.
```

### 5. Thin Local Daemon & Optional Shared ML Worker (`docs/images/dual-role-ml-topology.png`)

```text
[Shared Style Specification]

Composition:
- Top centered title: "Thin Local MCP Daemon & Optional Shared ML Worker"
- Clean left-to-right hand-drawn architectural sketch with ample breathing room:
  - Left column: 3 simple sketched laptop/editor icons stacked neatly, labeled "Cursor", "Claude / Codex", "Antigravity / Copilot" with crisp lines converging rightward.
  - Center (soft teal wash): compact rounded box labeled "Thin Rust MCP Daemon" with small pill tag "~15 MB RAM" and a simple database cylinder doodle below labeled "Per-Project code_graph.db".
  - Arrow from Center to Right: dashed curved line labeled "Optional HTTPS + Bearer"
  - Right side (dashed border indicating optional, soft amber/slate wash): clean server box labeled "Shared LAN ML Worker (:11998)" containing 2 neat inner cards:
    - "Int8 ONNX Embeddings" (tag "34 MB")
    - "MiniLM Reranker + 623 Skills" (tag "23 MB")
  - Underneath the dashed arrow, a small calm notebook fallback callout with a return arrow to SQLite: "Offline? Auto SQLite FTS5"

Ensure every single word is spelled accurately and sharply legible.
```

---

## Regeneration Guidelines

1. Keep the exact output filenames in the Asset Mapping table so `README.md` and `docs/dashboard.md` links stay valid.
2. Inspect every regenerated PNG for spelling accuracy, light-paper background contrast, and honest layer-scoped labeling (`Code-Read Payload Shield`, never unqualified total-LLM token savings).
3. Never delete or overwrite `docs/images/logo.png` or `docs/images/logo.ico`; both are compiled directly into the Rust binary, system trays, and dashboard favicon.
