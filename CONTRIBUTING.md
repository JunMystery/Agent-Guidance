# Contributing to Agent Guidance

Thank you for your interest in contributing to **Agent Guidance**! We welcome contributions from developers, architects, and AI researchers across the open-source community.

Please take a moment to review this document before submitting your contribution.

---

## Code of Conduct

This project adheres to the [Contributor Covenant Code of Conduct](CODE_OF_CONDUCT.md). By participating, you are expected to uphold this code. Please see [CODE_OF_CONDUCT.md#enforcement](CODE_OF_CONDUCT.md#enforcement) for how to report unacceptable behavior.

---

## How Can I Contribute?

### 1. Reporting Bugs
- Search existing [GitHub Issues](https://github.com/JunMystery/Agent-Guidance/issues) before opening a new report.
- Use our [Bug Report Template](.github/ISSUE_TEMPLATE/bug_report.yml) and include:
  - Agent Guidance version (`agent-guidance --version`)
  - OS and deployment profile (Standalone, Client, Server)
  - IDE / AI client (Antigravity, Claude Code, Cursor, Windsurf, GitHub Copilot, Gemini CLI, OpenCode, Codex, etc.)
  - Clear steps to reproduce and terminal/stderr output

### 2. Suggesting Enhancements
- Open a feature proposal using our [Feature Request Template](.github/ISSUE_TEMPLATE/feature_request.yml).
- Describe the motivation, concrete use-case, and architectural trade-offs.

### 3. Adding or Updating Skills
Agent Guidance embeds a catalog of 623 domain skills under `skills/`:
- Each skill directory must contain a valid `SKILL.md` with YAML frontmatter:
  ```markdown
  ---
  name: your-skill-name
  description: Short summary of what this skill guides
  ---

  # Your Skill Title

  ## When to Use
  ...
  ## Key Rules
  ...
  ```
- Use `##` header delimiters so our **Surgical Section RAG Slicer** can extract targeted passages.
- Run `agent-guidance --reindex-skills` to verify indexing and precomputed vector generation, and commit the updated `src/ml/precomputed_vectors.bin` and `src/ml/precomputed_manifest.json` because CI fails if the manifest skill count differs from `skills/`.

---

## Development Setup

### Prerequisites
- **Rust Toolchain**: Rust 1.89+ (2024 edition). Install via [rustup](https://rustup.rs/):
  ```bash
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```
- **Platform Dependencies**:
  - **Linux**: Standard C/C++ build toolchain (e.g., `build-essential`) for bundled SQLite and Tree-sitter grammars.
  - **Windows / macOS**: Standard OS build tools (Visual Studio C++ / Xcode command line tools).

### Building the Project
```bash
git clone https://github.com/JunMystery/Agent-Guidance.git
cd Agent-Guidance

# Build debug binary
cargo build

# Build optimized release binary
cargo build --release
```

### Running Tests
All contributions must pass the check and test suites:
```bash
cargo clippy --all-targets -- -D warnings
cargo test --tests
cargo run --quiet -- --sync-rules --check --project .
npm test --prefix packaging/npm
npm test --prefix src/dashboard_src
```

---

## Architectural Rules & Code Standards

Agent Guidance enforces strict internal code quality gates that all pull requests must respect:

1. **Project-Adaptive Cohesion & Function Complexity**:
   - File-size limits adapt to the repository baseline (`code_graph.db` + `.agent-guidance.toml`) with no hard 300/150 LOC file cap.
   - Keep cohesive files intact; split mixed domains or complex functions following repo conventions (target functions `<= 60 LOC`, cyclomatic `<= 10`, cognitive `<= 15`, nesting `<= 4`).
2. **Single Responsibility & Naming**:
   - Do NOT create junk-drawer files or compound plural suffixes (`*services.rs`, `*helpers.rs`, `*utils.rs`, `*controllers.rs`).
   - Each module must have a clear, singular purpose.
3. **Stdio Protocol Purity**:
   - In MCP server mode, never write debug output to `stdout` (it corrupts the JSON-RPC wire protocol).
   - Direct all logging exclusively through `tracing` to `stderr`.
4. **Rust Idioms & Safety**:
   - Avoid `.unwrap()` and `.expect()` in production error paths; propagate errors via `anyhow::Result`.
   - Minimize unnecessary `.clone()` allocations on large buffers or vectors.

---

## Pull Request Workflow

1. **Fork & Branch**:
   ```bash
   git checkout -b feat/your-feature-name
   ```
2. **Make Surgical Changes**:
   - Keep commits focused and atomic.
   - Write unit tests for new functionality under module `tests` modules or `tests/`.
3. **Verify Locally**:
   ```bash
   cargo fmt --check
   cargo check --all-targets
   cargo clippy --all-targets -- -D warnings
   cargo test --bin agent-guidance
   cargo test --tests
   npm test --prefix packaging/npm
npm test --prefix src/dashboard_src
   ```
4. **Commit Convention**:
   Follow [Conventional Commits](https://www.conventionalcommits.org/):
   - `feat: add AST parser for Zig`
   - `fix: prevent tray icon duplicate spawn on Windows`
   - `docs: update MCP surface tool parameters`
   - `perf: optimize cosine dot product loop`
5. **Open Pull Request**:
   - Submit your PR against the `main` branch.
   - Describe the changes, verification steps, and link any related issues.

---

## Community & Questions

- Join discussions and ask questions on [GitHub Discussions](https://github.com/JunMystery/Agent-Guidance/discussions).
- Check the [Documentation Index](README.md#documentation-index) for architecture deep dives and tool specs.
