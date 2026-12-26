# Installation

[Back to README](../README.md) | [Docs Hub](README.md)

This project runs as a **100% Native Rust 2024 Edition** MCP server serving AI coding agents over Stdio transport (with optional shared background daemon/proxy mode).

## Automatic Install

### Universal NPX / GitHub Runner (Zero-Setup)
Run directly via GitHub repository (fetches the latest release):
```bash
npx -y github:JunMystery/Agent-Guidance --setup
```

### Platform Native Installers

Platform installers download prebuilt signed release binaries (`agent-guidance`) and run `--setup` to configure all detected IDE MCP clients automatically.

**Windows (PowerShell In-Memory — No ExecutionPolicy bypass required):**
```powershell
irm https://raw.githubusercontent.com/JunMystery/Agent-Guidance/main/scripts/install.ps1 | iex
```

**Linux / macOS (Bash & Curl):**
```bash
curl -fsSL https://raw.githubusercontent.com/JunMystery/Agent-Guidance/main/scripts/install.sh | bash
```

**macOS Homebrew:**
```bash
brew install JunMystery/tap/agent-guidance
```

## Manual Build from Source

Build the binary directly using `cargo`:

```bash
git clone https://github.com/JunMystery/Agent-Guidance.git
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

## Embedded Skills & Local Workspace Extension

Agent Guidance compiles all 623 embedded skills and precomputed semantic passage vectors (`src/ml/precomputed_vectors.bin`) directly into the native binary via `rust_embed`. No external corpus download is required.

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
