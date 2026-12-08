use crate::catalog::language_detector::{ProjectLanguageProfile, contains_word};
use crate::catalog::store::SkillItem;

fn has_token(name_lower: &str, relative_lower: &str, kw: &str) -> bool {
    contains_word(name_lower, kw) || contains_word(relative_lower, kw)
}

/// Checks whether a candidate skill is compatible with the project profile and prompt.
pub fn is_skill_candidate_compatible(
    skill: &SkillItem,
    task_lower: &str,
    profile: &ProjectLanguageProfile,
) -> bool {
    let name_lower = skill.name.to_lowercase();
    let relative_lower = skill.relative_path.to_lowercase();

    // Direct mention in prompt bypasses filtering (unless generic stopword)
    if contains_word(task_lower, &name_lower) && !super::is_generic_skill_stopword(&name_lower) {
        return true;
    }

    // Negative domain filter: reject media, video, mobile, 3d, game skills unless explicitly requested
    let specialized_domains = [
        ("video", "video"),
        ("audio", "audio"),
        ("media", "media"),
        ("manim", "video"),
        ("flutter", "flutter"),
        ("android", "android"),
        ("ios", "ios"),
        ("blender", "3d"),
        ("unity", "3d"),
        ("godot", "game"),
    ];
    for (kw, domain) in specialized_domains {
        if has_token(&name_lower, &relative_lower, kw) {
            let explicitly_requested =
                contains_word(task_lower, kw) || contains_word(task_lower, domain);
            let project_supports = profile.secondary_tech.contains(domain)
                || profile.primary_languages.contains(domain);
            if !explicitly_requested && !project_supports {
                return false;
            }
        }
    }

    // Check language affinity
    let lang_keywords = [
        ("rust", "rust"),
        ("python", "python"),
        ("javascript", "javascript"),
        ("typescript", "typescript"),
        ("go", "go"),
        ("golang", "go"),
        ("java", "java"),
        ("cpp", "c++"),
        ("c++", "c++"),
        ("ruby", "ruby"),
        ("php", "php"),
        ("perl", "perl"),
    ];

    let mut skill_langs = Vec::new();
    for (kw, lang) in lang_keywords {
        if has_token(&name_lower, &relative_lower, kw) {
            skill_langs.push(lang);
        }
    }

    if !skill_langs.is_empty() && !profile.primary_languages.is_empty() {
        let matches_primary = skill_langs
            .iter()
            .any(|l| profile.primary_languages.contains(*l));
        if !matches_primary {
            return false;
        }
    }

    // Check single-ecosystem framework affinity unless explicitly requested in the prompt
    let framework_langs: &[(&str, &[&str])] = &[
        ("springboot", &["java"]),
        ("quarkus", &["java"]),
        ("micronaut", &["java"]),
        ("django", &["python"]),
        ("fastapi", &["python"]),
        ("flask", &["python"]),
        ("pytest", &["python"]),
        ("pydantic", &["python"]),
        ("pygame", &["python"]),
        ("rails", &["ruby"]),
        ("laravel", &["php"]),
        ("symfony", &["php"]),
        ("nextjs", &["javascript", "typescript"]),
        ("nuxt", &["javascript", "typescript"]),
        ("angular", &["javascript", "typescript"]),
        ("react", &["javascript", "typescript"]),
        ("vue", &["javascript", "typescript"]),
        ("svelte", &["javascript", "typescript"]),
        ("dotnet", &["c#"]),
        ("nodejs", &["javascript", "typescript"]),
        ("npm", &["javascript", "typescript"]),
    ];

    if !profile.primary_languages.is_empty() {
        for (kw, allowed_langs) in framework_langs {
            if has_token(&name_lower, &relative_lower, kw) {
                let matches_primary = allowed_langs
                    .iter()
                    .any(|l| profile.primary_languages.contains(*l));
                let explicitly_requested = contains_word(task_lower, kw)
                    || allowed_langs.iter().any(|l| contains_word(task_lower, l));
                if !matches_primary && !explicitly_requested {
                    return false;
                }
            }
        }
    }

    // Check domain tech affinity (e.g. database, sql, docker, frontend)
    let domain_keywords = [
        ("database", "database"),
        ("sql", "sql"),
        ("docker", "docker"),
        ("devops", "devops"),
        ("frontend", "frontend"),
        ("bash", "bash"),
        ("shell", "shell"),
    ];

    for (kw, domain) in domain_keywords {
        if has_token(&name_lower, &relative_lower, kw)
            && !profile.secondary_tech.is_empty()
            && !profile.secondary_tech.contains(domain)
            && !contains_word(task_lower, kw)
            && !contains_word(task_lower, domain)
        {
            return false;
        }
    }

    true
}
