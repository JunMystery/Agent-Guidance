# Installation

[Back to README](../README.md) | [Docs Hub](README.md)

This project runs as a **100% Native Rust 2024 Edition** MCP server serving AI coding agents over Stdio transport (with optional shared background daemon/proxy mode).

## Automatic Install

### Universal NPX / GitHub Runner (Zero-Setup)
Run directly via GitHub repository (pinned to `v2.2.4`):
```bash
npx -y github:JunMystery/Agent-Guidance#v2.2.4 --setup
```

### Platform Native Installers

Platform installers download prebuilt release binaries (`agent-guidance`), verify SHA-256 checksums (fail-closed), and run `--setup` to configure all detected IDE MCP clients automatically.

**Windows (PowerShell In-Memory — No ExecutionPolicy bypass required):**
```powershell
irm https://raw.githubusercontent.com/JunMystery/Agent-Guidance/v2.2.4/scripts/install.ps1 | iex
```

**Linux / macOS (Bash & Curl):**
```bash
curl -fsSL https://raw.githubusercontent.com/JunMystery/Agent-Guidance/v2.2.4/scripts/install.sh | bash
```

**macOS Homebrew:**
```bash
brew install JunMystery/tap/agent-guidance
```

## Manual Build from Source

Build the binary directly using `cargo`:

```bash
git clone --branch v2.2.4 https://github.com/JunMystery/Agent-Guidance.git
cd Agent-Guidance
cargo build --release
./target/release/agent-guidance --setup
```

## Verify Installation & Binary Integrity

Confirm IDE MCP registration paths, binary permissions, SHA-256 hash, and digital signature status:

```bash
agent-guidance --verify-setup
agent-guidance --fingerprint
```

Start the embedded HTML Command Deck (telemetry + 3 interactive code graphs):

```bash
agent-guidance --dashboard
```

## Embedded Skills & Optional ONNX ML Setup

Agent Guidance compiles all 623 embedded skills and 768-dim precomputed semantic passage vectors (`src/ml/precomputed_vectors.bin`, `jinaai/jina-embeddings-v2-base-code`) directly into the native binary via `rust_embed`. No external corpus download is required to run offline FTS5/RRF or precomputed skill lookups.

To enable live local 2-Model ONNX inference (`jinaai/jina-embeddings-v2-base-code` ~154 MB + `Xenova/bge-reranker-base` ~266 MB default Int8; switch presets from 22 MB Int8 to FP16/FP32 or supply custom Hugging Face / local `.onnx` models and run a 5-case **Quick Test** in Dashboard `#settings`, or override via `AGENT_GUIDANCE_EMBEDDING_HF_REPO` / `AGENT_GUIDANCE_EMBEDDING_ONNX_FILE` / `AGENT_GUIDANCE_RERANKER_HF_REPO` / `AGENT_GUIDANCE_RERANKER_ONNX_FILE`):

```bash
agent-guidance --setup-runtime
agent-guidance --download-models
```

If the new models are not cached yet, the server falls back safely to any cached legacy `Snowflake/snowflake-arctic-embed-s` / `cross-encoder/ms-marco-MiniLM-L-6-v2` models (skipping incompatible 768-dim precomputed vectors) and then to FTS5/RRF.

To add custom skills for a specific project, create markdown skill capsules in:

```bash
<project_root>/.agents/skills/<skill-name>/SKILL.md
```

The server automatically indexes local workspace skills alongside the embedded catalog.

## Related Docs

- [Getting Started](getting-started.md)
- [Client Setup](setup/client-configuration.md)
- [Usage Guide](usage.md)
- [Production Case Studies](case-studies.md)
- [Dashboard & 3 Code Graphs](dashboard.md)
- [Development Guide](development.md)
