use std::path::Path;
#[cfg(test)]
use crate::catalog::store::SkillItem;
use crate::context::ast::AstLanguage;
use crate::context::db::CodeGraphDb;
use crate::context::quality::{resolve_file_thresholds, resolve_project_quality_profile};

/// Generates an upfront architectural split blueprint based on the active repository code graph,
/// calibrated adaptive quality thresholds, and real repository directory topology.
pub fn generate_dynamic_blueprint(proj_path: &Path, task: &str, arch_pattern: &str) -> String {
    let mut large_files = Vec::new();
    let db_path = proj_path.join(".agent-context").join("code_graph.db");
    let db_opt = if db_path.exists() {
        CodeGraphDb::open_read_only(&db_path).ok()
    } else {
        None
    };
    let profile = resolve_project_quality_profile(proj_path, db_opt.as_ref());

    if let Some(ref db) = db_opt {
        let words: Vec<&str> = task.split_whitespace().filter(|w| w.len() > 3).collect();
        for word in words {
            if let Ok(syms) = db.search_symbols(word, 5) {
                for (file_path, sym_name, _line) in syms {
                    if crate::context::quality::calibration::is_excluded_calibration_path(&file_path) {
                        continue;
                    }
                    let lang = AstLanguage::from_path(&file_path);
                    let eff = resolve_file_thresholds(&profile, &file_path, lang);

                    // Fast metadata check: skip tiny files before reading from disk
                    if let Ok(Some((_hash, size, _mod))) = db.get_file_metadata(&file_path) {
                        if (size as usize) < eff.soft_file_loc.saturating_mul(16) {
                            continue;
                        }
                    }

                    let rel = Path::new(&file_path);
                    if rel.is_absolute()
                        || rel.components().any(|c| matches!(c, std::path::Component::ParentDir))
                    {
                        continue;
                    }
                    let full = proj_path.join(rel);
                    if let Ok(content) = std::fs::read_to_string(&full) {
                        let loc = content.lines().count();
                        if loc > eff.soft_file_loc && !large_files.iter().any(|(p, _, _, _)| p == &file_path) {
                            large_files.push((file_path, sym_name, loc, eff.soft_file_loc));
                        }
                    }
                }
            }
        }
    }

    let mut blueprint = String::new();

    if !large_files.is_empty() {
        blueprint.push_str("### Cohesion Review Candidates (> adaptive soft limit):\n");
        for (file, sym, loc, limit) in &large_files {
            blueprint.push_str(&format!(
                "- `{}` ({} LOC > {} soft, `{}`) — check cohesion / extract complex fns.\n",
                file, loc, limit, sym
            ));
        }
    }

    let layout = if !profile.top_source_dirs.is_empty() {
        profile
            .top_source_dirs
            .iter()
            .map(|d| format!("`{}`", d))
            .collect::<Vec<_>>()
            .join(" | ")
    } else {
        match arch_pattern {
            "Clean_Architecture" => "`domain/` | `usecase/` | `infrastructure/` | `entrypoint/`".to_string(),
            "Layered_Architecture" => "`controllers/` | `services/` | `models/` | `repository/`".to_string(),
            "Package_By_Feature" => "`<feature>/handlers.*` | `service.*` | `types.*`".to_string(),
            "CLI_Pipeline" => "`main.rs` | `commands/` | `core/`".to_string(),
            "Flat_Library" => "`lib.rs` | `internal/`".to_string(),
            _ => "thin entrypoint | domain-grouped feature modules".to_string(),
        }
    };
    blueprint.push_str(&format!("Blueprint [{}]: {}\n", arch_pattern, layout));
    blueprint.push_str(&format!(
        "Quality Baseline [{}]: ~{}L soft file | <={}L fn | cyc <={} | cog <={} | nest <={}\n",
        profile.base.source_label,
        profile.base.soft_file_loc,
        profile.base.max_fn_loc,
        profile.base.max_cyclomatic,
        profile.base.max_cognitive,
        profile.base.max_nesting
    ));

    blueprint
}

/// Formats a soft modularity & domain cohesion advisory when reviewing a file > 300 LOC.
#[cfg(test)]
pub fn format_decomposition_guidance(rel_path: &str, loc: usize, arch_pattern: &str) -> String {
    let mut guidance = format!(
        "# Soft Modularity & Domain Cohesion Advisory\n\n\
        - Target File: `{}`\n\
        - Current Length: **{} lines** (soft limit: 300 lines)\n\
        - Architecture Pattern: **{}**\n\n\
        **Review Question**: *Is `{}` handling unrelated responsibilities, or does it contain overly long/complex functions (> 60 LOC, nesting > 4)?* If it is cohesive within one domain/use case and composed of small focused functions, keeping it intact is reasonable.\n\n\
        ### Domain Grouping Guide for [{}] (if splitting is warranted)\n",
        rel_path, loc, arch_pattern, rel_path, arch_pattern
    );

    match arch_pattern {
        "Clean_Architecture" => {
            guidance.push_str(
                "- Colocate domain models & interfaces in `domain/`\n\
                - Place specific business use cases in `usecase/` with small functions (15-40 LOC)\n\
                - Keep external I/O & database adapters in `infrastructure/`\n\
                - Keep entry handlers thin and focused on dispatch\n"
            );
        }
        "Layered_Architecture" => {
            guidance.push_str(
                "- Keep routing and request parsing in `controllers/`\n\
                - Keep cohesive domain workflows in `services/`\n\
                - Keep schemas and data mapping in `models/`\n"
            );
        }
        "Package_By_Feature" => {
            guidance.push_str(
                "- Group feature files together to localize edits:\n\
                - `<feature>/handlers.*`: Flow control & entry points\n\
                - `<feature>/service.*`: Core feature computations\n\
                - `<feature>/types.*`: Feature entities & error types\n"
            );
        }
        "CLI_Pipeline" => {
            guidance.push_str(
                "- Keep `main.*` focused on CLI parsing and dispatch\n\
                - Group sub-command handlers under `commands/<command_name>.*`\n\
                - Keep reusable pipelines in `core/`\n"
            );
        }
        "Orchestrator" => {
            guidance.push_str(
                "- Keep the orchestrator focused on high-level stage transitions\n\
                - Group pipeline stages into `steps/` or `workers/` by domain\n\
                - Keep pipeline state models in `types.*`\n"
            );
        }
        "Flat_Library" => {
            guidance.push_str(
                "- Keep `lib.*` as a clean public API facade\n\
                - Group internal modules under `internal/` by domain responsibility\n"
            );
        }
        _ => {
            guidance.push_str(
                "- Extract long/complex functions (> 60 LOC) into focused helpers\n\
                - Group cohesive files by domain/feature to avoid cross-module side effects\n"
            );
        }
    }

    guidance.push_str(
        "\n**Optional Refactoring**: Only split if the file mixes unrelated domains or has complex functions; otherwise keep cohesive domain logic together.\n"
    );

    guidance
}

/// Synthesizes top recommended skills into an actionable, unified step-by-step checklist.
#[cfg(test)]
pub fn generate_skill_recipe(skills: &[(f32, SkillItem)], task: &str) -> String {
    if skills.is_empty() {
        return "1. Review project standards and verify architectural boundaries.\n2. Implement targeted modifications respecting the 300 LOC limit.\n3. Run automated tests to verify behavior.".to_string();
    }

    let top_skills: Vec<&SkillItem> = skills.iter().take(3).map(|(_, item)| item).collect();
    let mut checklist = Vec::new();

    checklist.push(format!(
        "1. **Pre-Implementation**: Align task '{}' with patterns from `{}`.",
        task, top_skills[0].name
    ));

    if top_skills.len() > 1 {
        checklist.push(format!(
            "2. **Core Logic**: Apply safety and domain rules from `{}`.",
            top_skills[1].name
        ));
    }

    if top_skills.len() > 2 {
        checklist.push(format!(
            "3. **Quality & Boundary**: Enforce testing and separation guidelines from `{}`.",
            top_skills[2].name
        ));
    }

    checklist.push("4. **Verification**: Confirm changes pass empirical tests before advancing to Proposal stage.".to_string());

    checklist.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::store::SkillSource;

    #[test]
    fn test_generate_dynamic_blueprint_patterns() {
        // Greenfield temp dir falls back to architectural layout hints
        let greenfield = std::env::temp_dir().join(format!("bp_greenfield_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&greenfield);
        std::fs::create_dir_all(&greenfield).unwrap();
        let bp_clean = generate_dynamic_blueprint(&greenfield, "manage inventory", "Clean_Architecture");
        assert!(bp_clean.contains("Clean_Architecture"));
        assert!(bp_clean.contains("domain/"));
        assert!(bp_clean.contains("usecase/"));
        assert!(bp_clean.contains("Quality Baseline"));

        let bp_cli = generate_dynamic_blueprint(&greenfield, "cli parser", "CLI_Pipeline");
        assert!(bp_cli.contains("CLI_Pipeline"));
        assert!(bp_cli.contains("main.rs"));
        assert!(bp_cli.contains("commands/"));
        let _ = std::fs::remove_dir_all(&greenfield);

        // Existing repo surfaces its real top source directories instead of generic placeholders
        let repo_bp = generate_dynamic_blueprint(Path::new("."), "manage context", "CLI_Pipeline");
        assert!(repo_bp.contains("src/mcp/") || repo_bp.contains("src/context/"), "Got: {}", repo_bp);
        assert!(repo_bp.contains("Quality Baseline"));
    }

    #[test]
    fn test_generate_skill_recipe_steps() {
        let skills = vec![
            (0.9, SkillItem {
                name: "rust-patterns".to_string(),
                relative_path: "skills/rust.md".to_string(),
                source: SkillSource::Embedded,
                content: String::new(),
            }),
            (0.8, SkillItem {
                name: "security-audit".to_string(),
                relative_path: "skills/security.md".to_string(),
                source: SkillSource::Embedded,
                content: String::new(),
            }),
        ];

        let recipe = generate_skill_recipe(&skills, "refactor auth");
        assert!(recipe.contains("Pre-Implementation"));
        assert!(recipe.contains("rust-patterns"));
        assert!(recipe.contains("Core Logic"));
        assert!(recipe.contains("security-audit"));
        assert!(recipe.contains("Verification"));
    }
}
