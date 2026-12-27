//! Dynamic Context-Aware Rule Generator
//!
//! Integrates Karpathy's 4 core engineering principles (Think Before Coding, Simplicity First,
//! Surgical Changes, Goal-Driven Execution) alongside MCP architectural mandates.
//! Injects strictly relevant, targeted rules per lifecycle phase to prevent token bloat and agent confusion.

/// Returns targeted execution rules tailored to the active workflow phase.
pub fn get_phase_rules(phase: &str) -> &'static str {
    match phase.trim().to_lowercase().as_str() {
        "context" | "search" | "read" | "explore" => {
            "## Exploration & Context Mandates\n\
            - Verify facts via `project_context` (function-aware bounded reads: 400L default / up to 800L per symbol); no raw FS dumps.\n\
            - Trace related features, callers/callees, shared state/configs, and overlapping side effects (`references`/`blast_radius`) before proposing edits.\n\
            - `/generative_ui`: NEVER call `ask_question`; emit HTML artifact + `<agent-embed>`."
        }
        "plan" | "architecture" | "design" | "init" => {
            "## Planning Mandates\n\
            - Critical Challenge: test premises, risks, and scope; push back with trade-offs or simpler options.\n\
            - Anti-Over-Engineering (YAGNI): smallest complete change; reuse existing abstractions first and avoid speculative wrappers, traits, or config knobs for a single caller.\n\
            - Function Edge Cases: reason through 5 core groups (empty/null/bounds, error/partial-failure/rollback, idempotency/concurrency/ordering, state/caller contracts, encoding/path/platform) and list applicable cases under `Edge Cases & Failure Modes` for code plans.\n\
            - Cross-Feature Impact: trace shared state, callers/callees, and overlaps (`references`/`blast_radius`).\n\
            - Persistence: include `Critical Challenge / Trade-offs`, `Cross-Feature Impact`, `Edge Cases & Failure Modes` (for code plans), and `- [ ]` checklist in `implementation_plan.md` (`PLAN_CRITIQUE_REQUIRED`, `PLAN_INCOMPLETE`).\n\
            - Reusability-First: inspect base classes, interfaces, traits/protocols, tokens/configs (`reusable`) first (`REUSE_ABSTRACTION_REMINDER`).\n\
            - `/grill-me` before plan; `/generative_ui`: emit HTML + `<agent-embed>` (no `ask_question`)."
        }
        "build" | "skills" | "implement" | "code" => {
            "## Code Construction Mandates\n\
            - Batch `workflow_gate(action=\"authorize_edit\", relative_paths=[...])`; follow repo sibling conventions & adaptive cohesion limits.\n\
            - Smallest Complete Change: avoid speculative wrappers, traits, or config knobs for a single caller; implement planned edge-case handling upfront.\n\
            - Cross-Feature Impact & Persistence: keep related dependents/co-change files in sync, complete ALL approved plan checklist items end-to-end, and self-repair failing related files before reporting done (no premature stop).\n\
            - Reusability-First: inspect and extend/implement/compose existing base classes, abstract classes, interfaces, traits/protocols, shared modules, UI components, design tokens/assets, parameterized helpers, and data-driven configs/constants before creating new standalone files/classes (`REUSE_ABSTRACTION_REMINDER`).\n\
            - Add/update focused tests for new logic or public APIs (skip new tests for docs/configs/already-covered refactors).\n\
            - No `unwrap()` or empty catch in prod; atomic writes + empty-payload guards; isolate test data."
        }
        "fix" | "debug" | "bugfix" => {
            "## Defect Remediation Mandates\n\
            - Isolate root cause; touch only broken code (extract helpers when functions exceed complexity/size targets).\n\
            - Check related features, shared state, sibling boundary/edge cases, and sibling callers for overlapping regressions or shared root cause; self-repair all affected files and finish verification before reporting done.\n\
            - Add a regression test reproducing the bug when feasible; verify via `guidance(operation=\"verify\")` + linter in isolated temp/in-memory sandbox."
        }
        "test" | "verify" | "test_recheck" => {
            "## Verification Mandates\n\
            - Run real tests + static linters via `guidance(operation=\"verify\")`; add new tests only for new logic/bug fixes (exempt docs/configs/covered refactors).\n\
            - Confirm EVERY approved plan checklist item and overlapping feature impact is empirically verified before reporting completion—self-repair failing related files and never claim done early.\n\
            - Isolate tests from live user/prod data; prefer `patch.object`/DI over string-path mocks with call assertions."
        }
        "review" | "audit" | "refactor" | "decompose" => {
            "## Code Review & Refactoring Mandates\n\
            - Keep cohesive files intact; split only mixed domains or complex functions matching repo topology.\n\
            - Critically challenge brittle assumptions, incomplete requirement coverage, and unintended cross-feature side effects.\n\
            - Flag speculative wrappers/abstractions and over-engineering (single-caller indirection, unused config knobs) alongside duplicated logic.\n\
            - Flag hardcoded UI values/assets, magic literals, standalone classes ignoring sibling base classes/interfaces/traits/protocols, or duplicated logic across languages that belong in shared abstractions, reusable components, design tokens, parameterized functions, or configs.\n\
            - Group related domain files together; verify with static linters."
        }
        _ => {
            "## Core Execution Mandates\n\
            - Inspect via `project_context`, trace related impacts (`references`/`blast_radius`), authorize via `workflow_gate`, respect project-adaptive cohesion & complexity targets, and complete all user requirements before reporting done."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::get_phase_rules;

    #[test]
    fn test_phase_rules_testing_and_reusability_policies() {
        let plan = get_phase_rules("plan");
        assert!(plan.contains("Reusability-First"));
        assert!(plan.contains("design tokens") || plan.contains("tokens"));
        assert!(plan.contains("base classes") && plan.contains("REUSE_ABSTRACTION_REMINDER"));

        let build = get_phase_rules("build");
        assert!(build.contains("focused tests for new logic"));
        assert!(build.contains("skip new tests for docs"));
        assert!(build.contains("Reusability-First"));
        assert!(build.contains("parameterized helpers"));
        assert!(build.contains("traits/protocols"));

        let fix = get_phase_rules("fix");
        assert!(fix.contains("regression test"));

        let test = get_phase_rules("test");
        assert!(test.contains("new logic/bug fixes"));
        assert!(test.contains("exempt docs/configs/covered refactors"));

        assert!(get_phase_rules("review").contains("reusable components"));
        assert!(get_phase_rules("review").contains("base classes/interfaces/traits/protocols"));
    }

    #[test]
    fn test_phase_rules_include_critique_persistence_and_impact() {
        assert!(get_phase_rules("context").contains("overlapping side effects"));
        let plan = get_phase_rules("plan");
        assert!(plan.contains("Critical Challenge"));
        assert!(plan.contains("Anti-Over-Engineering"));
        assert!(plan.contains("Edge Cases & Failure Modes"));
        assert!(plan.contains("Cross-Feature Impact"));
        assert!(plan.contains("PLAN_CRITIQUE_REQUIRED"));
        assert!(plan.contains("PLAN_INCOMPLETE"));

        let build = get_phase_rules("build");
        assert!(build.contains("self-repair"));
        assert!(build.contains("checklist items"));
        assert!(build.contains("Smallest Complete Change"));

        assert!(get_phase_rules("fix").contains("overlapping regressions"));
        assert!(get_phase_rules("fix").contains("boundary/edge cases"));
        assert!(get_phase_rules("test").contains("never claim done early"));
        let review = get_phase_rules("review");
        assert!(review.contains("cross-feature side effects"));
        assert!(review.contains("over-engineering"));
    }
}
