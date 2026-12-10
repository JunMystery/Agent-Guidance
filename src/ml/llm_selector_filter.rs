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
        ("bean-validation", &["java"]),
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
    let domain_keywords: &[(&str, &str, &[&str])] = &[
        (
            "database",
            "database",
            &[
                "database", "db", "sql", "postgres", "postgresql", "mysql", "sqlite",
                "mongodb", "redis", "schema", "migration", "migrations", "query", "queries",
            ],
        ),
        (
            "sql",
            "sql",
            &[
                "sql", "database", "db", "postgres", "postgresql", "mysql", "sqlite",
                "schema", "migration", "query", "queries",
            ],
        ),
        (
            "docker",
            "docker",
            &["docker", "dockerfile", "container", "containers", "compose", "kubernetes", "k8s"],
        ),
        (
            "devops",
            "devops",
            &[
                "devops", "docker", "kubernetes", "k8s", "ci", "cd", "deploy",
                "deployment", "pipeline", "terraform", "nginx",
            ],
        ),
        (
            "frontend",
            "frontend",
            &[
                "frontend", "ui", "ux", "css", "html", "layout", "dashboard",
                "responsive", "component", "components", "page", "form", "modal",
                "navbar", "theme", "styling", "a11y", "accessibility", "browser",
                "react", "vue", "svelte", "angular", "nextjs", "tailwind",
            ],
        ),
        ("bash", "bash", &["bash", "shell", "sh", "zsh", "cli", "script", "scripts"]),
        ("shell", "shell", &["shell", "bash", "sh", "zsh", "powershell", "terminal"]),
    ];

    for (kw, domain, cues) in domain_keywords {
        if has_token(&name_lower, &relative_lower, kw)
            && !profile.secondary_tech.is_empty()
            && !profile.secondary_tech.contains(*domain)
            && !cues.iter().any(|cue| contains_word(task_lower, cue))
        {
            return false;
        }
    }

    true
}
