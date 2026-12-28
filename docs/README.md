# Documentation

Agent Guidance MCP documentation — organized by topic.

---

## Getting Started

| Doc | Summary |
|---|---|
| [Installation](installation.md) | Automatic and manual setup |
| [Getting Started](getting-started.md) | First-time walkthrough |
| [Usage Guide](usage.md) | Recommended agent workflows and multi-week patterns |
| [Live Benchmark Report](benchmarks.md) | Native vs. `v2.2.0` vs. `v2.2.2`/`v2.2.3` core deltas: small, large (~227k LOC), edits, 2-phase compaction (`L2`), zero-wait parallel multi-agent, 3-way ML tiers, and `14/14` safety gates |
| [v2.2.1 Benchmark (Historical)](benchmarks-v2.2.1.md) | Archived `v2.2.1` measured tables retained for release-over-release comparison |
| [v2.2.0 Benchmark (Historical)](benchmarks-v2.2.0.md) | Archived `v2.2.0` measured tables retained for release-over-release comparison |
| [Production Case Studies](case-studies.md) | Anonymized multi-week telemetry, vector DB scale, and code-read accounting scope |
| [Dashboard & 3 Code Graphs](dashboard.md) | Embedded HTML Command Deck, 3 interactive code graphs, and REST API |

## Client Setup

Guides for configuring the MCP server with specific AI coding clients.

| Doc | Target |
|---|---|
| [Client Configuration](setup/client-configuration.md) | Common config patterns, IDE setups, and env vars |

## Reference

| Doc | Summary |
|---|---|
| [MCP Surface](reference/mcp-surface.md) | All tools, prompts, and resources |
| [Project Context Tools](reference/project-context-tools.md) | Tree, search, read, snapshot, symbols, data flow |
| [Auto Skill Discovery](reference/auto-skill-discovery.md) | Hybrid vector search and cross-encoder skill matching pipeline |
| [Agents](reference/agents.md) | Agent persona specifications |
| [Repo Map For Agents](reference/repo-map-for-agents.md) | Repository orientation for AI agents |

## Skills

| Doc | Summary |
|---|---|
| [Skills Overview](skills/SKILLS_OVERVIEW.md) | Full catalog of all available skills |
| [Skill Anatomy](skills/skill-anatomy.md) | How a SKILL.md is structured |

## Integrations

| Doc | Summary |
|---|---|
| [Integrated Repositories](integrations/integrated-repositories.md) | Current third-party repos in the codebase |
| [Multi-IDE Support](integrations/multi-ide.md) | Cross-IDE setup and configuration comparison |

## Development

| Doc | Summary |
|---|---|
| [Architecture](ARCHITECTURE.md) | Daemon topology, GraphRAG, ML pipeline, and CLI reference |
| [Visual Assets & Image Prompts](images/IMAGE_PROMPTS.md) | Light-paper sketch style guide and reproducible prompts for README diagrams |
| [Development Guide](development.md) | Tests, project structure, maintainer notes |
