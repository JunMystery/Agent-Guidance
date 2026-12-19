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
            - `/generative_ui`: NEVER call `ask_question`; emit HTML artifact + `<agent-embed>`."
        }
        "plan" | "architecture" | "design" | "init" => {
            "## Planning & Architecture Mandates\n\
            - Minimum code solving the task; align with repo topology, keep fns focused, and respect project-adaptive soft cohesion limits.\n\
            - Reusability-First (all GUIs & languages): search existing shared code/components/tokens/configs first; design reusable assets, parameterized functions, and data-driven constants over hardcoded one-offs (avoid premature over-abstraction).\n\
            - Complete `/grill-me` `ask_question` turns BEFORE `implementation_plan.md` (`SIMULTANEOUS_PLAN_AND_QUESTION_PROHIBITED`, `FALSE_PLAN_APPROVAL_PROHIBITED`).\n\
            - `/generative_ui`: NEVER call `ask_question`; emit HTML artifact (`UserFacing: true`) + `<agent-embed>`."
        }
        "build" | "skills" | "implement" | "code" => {
            "## Code Construction Mandates\n\
            - Batch `workflow_gate(action=\"authorize_edit\", relative_paths=[...])`; follow repo sibling conventions & adaptive cohesion limits.\n\
            - Reusability-First: prefer reusable UI components, design tokens/assets, parameterized helpers, and data-driven configs/constants over hardcoded code across all languages; reuse existing shared code before adding new abstractions.\n\
            - Add/update focused tests for new logic or public APIs (skip new tests for docs/configs/already-covered refactors).\n\
            - No `unwrap()` or empty catch in prod; atomic writes + empty-payload guards; isolate test data."
        }
        "fix" | "debug" | "bugfix" => {
            "## Defect Remediation Mandates\n\
            - Isolate root cause; touch only broken code (extract helpers when functions exceed complexity/size targets).\n\
            - Add a regression test reproducing the bug when feasible; verify via `guidance(operation=\"verify\")` + linter in isolated temp/in-memory sandbox."
        }
        "test" | "verify" | "test_recheck" => {
            "## Verification Mandates\n\
            - Run real tests + static linters via `guidance(operation=\"verify\")`; add new tests only for new logic/bug fixes (exempt docs/configs/covered refactors).\n\
            - Isolate tests from live user/prod data; prefer `patch.object`/DI over string-path mocks with call assertions."
        }
        "review" | "audit" | "refactor" | "decompose" => {
            "## Code Review & Refactoring Mandates\n\
            - Keep cohesive files intact; split only mixed domains or complex functions matching repo topology.\n\
            - Flag hardcoded UI values/assets, magic literals, or duplicated logic across languages that belong in reusable components, design tokens, parameterized functions, or configs.\n\
            - Group related domain files together; verify with static linters."
        }
        _ => {
            "## Core Execution Mandates\n\
            - Inspect via `project_context`, authorize via `workflow_gate`, respect project-adaptive cohesion & complexity targets."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::get_phase_rules;

    #[test]
    fn test_phase_rules_enforce_tiered_testing_policy() {
        let build = get_phase_rules("build");
        assert!(build.contains("focused tests for new logic"));
        assert!(build.contains("skip new tests for docs"));

        let fix = get_phase_rules("fix");
        assert!(fix.contains("regression test"));

        let test = get_phase_rules("test");
        assert!(test.contains("new logic/bug fixes"));
        assert!(test.contains("exempt docs/configs/covered refactors"));
    }

    #[test]
    fn test_phase_rules_include_reusability_mandates() {
        let plan = get_phase_rules("plan");
        assert!(plan.contains("Reusability-First"));
        assert!(plan.contains("design tokens") || plan.contains("tokens"));

        let build = get_phase_rules("build");
        assert!(build.contains("Reusability-First"));
        assert!(build.contains("parameterized helpers"));

        let review = get_phase_rules("review");
        assert!(review.contains("reusable components"));
    }
}
