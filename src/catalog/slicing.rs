use crate::catalog::language_detector::ProjectLanguageProfile;
use crate::optimizer::compressor::compress_markdown;

#[derive(Debug, Clone)]
pub struct MarkdownSection {
    pub title: String,
    pub content: String,
}

/// Strips YAML frontmatter (`---\n...\n---`) from the beginning of markdown content.
pub fn strip_yaml_frontmatter(md: &str) -> &str {
    let trimmed = md.strip_prefix('\u{feff}').unwrap_or(md).trim_start();
    if let Some(after_open) = trimmed.strip_prefix("---") {
        let after_open = after_open.trim_start_matches([' ', '\t']);
        let after_first = match after_open
            .strip_prefix("\r\n")
            .or_else(|| after_open.strip_prefix('\n'))
        {
            Some(rest) => rest,
            None => return md,
        };
        for (idx, _) in after_first.match_indices("---") {
            let before = &after_first[..idx];
            let after = after_first[idx + 3..].trim_start_matches([' ', '\t']);
            let valid_before = before.ends_with('\n') || before.ends_with("\r\n") || idx == 0;
            let valid_after = after.starts_with('\n') || after.starts_with("\r\n") || after.is_empty();
            if valid_before && valid_after {
                return after.trim_start_matches(['\r', '\n']);
            }
        }
    }
    md
}

/// Splits a Markdown document into logical sections based on headers (`#`, `##`, `###`).
pub fn split_markdown_into_sections(md: &str) -> Vec<MarkdownSection> {
    let clean_md = strip_yaml_frontmatter(md);
    let mut sections = Vec::new();
    let mut current_title = String::new();
    let mut current_lines: Vec<&str> = Vec::new();
    let mut open_fence: Option<(char, usize)> = None;

    for line in clean_md.lines() {
        let is_fence = crate::optimizer::compressor::update_code_fence(line, &mut open_fence);
        if is_fence || open_fence.is_some() {
            current_lines.push(line);
            continue;
        }

        let trimmed = line.trim();
        if trimmed.starts_with("# ") || trimmed.starts_with("## ") || trimmed.starts_with("### ") {
            let has_content = current_lines.iter().any(|l| !l.trim().is_empty());
            let header_text = trimmed.trim_start_matches('#').trim().to_string();

            if has_content {
                let title = if current_title.is_empty() {
                    "Overview".to_string()
                } else {
                    current_title
                };
                sections.push(MarkdownSection {
                    title,
                    content: current_lines.join("\n"),
                });
                current_lines.clear();
                current_title = header_text;
            } else {
                current_lines.clear();
                if current_title.is_empty() {
                    current_title = header_text;
                } else {
                    current_title = format!("{} - {}", current_title, header_text);
                }
            }
        } else {
            current_lines.push(line);
        }
    }

    if current_lines.iter().any(|l| !l.trim().is_empty()) {
        let title = if current_title.is_empty() {
            "Overview".to_string()
        } else {
            current_title
        };
        sections.push(MarkdownSection {
            title,
            content: current_lines.join("\n"),
        });
    }

    sections
}

pub const SLICE_TOKEN_BUDGET: usize = 800;

/// Truncates compressed skill markdown to `token_budget` tokens without splitting UTF-8 or leaving an unclosed fence.
pub fn truncate_markdown_to_token_budget(md: &str, token_budget: usize) -> String {
    if crate::optimizer::compressor::estimate_tokens(md, false) <= token_budget {
        return md.to_string();
    }
    let note = format!(
        "\n\n[ag: Skill slice capped at {} tokens; call guidance(operation=\"get\", identifier=\"<skill>\") without task for full content]",
        token_budget
    );
    let byte_budget = token_budget.saturating_mul(4).saturating_sub(note.len() + 8);
    let mut sliced = crate::mcp::tools::truncate_bytes_safe(md, byte_budget);
    if let Some(nl) = sliced.rfind('\n')
        && nl * 5 >= byte_budget * 3
    {
        sliced = &sliced[..nl];
    }
    let fence_count = sliced
        .lines()
        .filter(|l| l.trim_start().starts_with("```"))
        .count();
    let close_fence = if fence_count % 2 == 1 { "\n```" } else { "" };
    format!("{}{}{}", sliced, close_fence, note)
}

/// Slices a raw Markdown skill document by task context using fast token-overlap and title relevance scoring.
/// Returns the top-k most relevant sections compressed to preserve instructions without destructive truncation (< 1ms).
pub fn slice_skill_markdown(raw_md: &str, task: &str, top_k: usize) -> String {
    let clean_md = strip_yaml_frontmatter(raw_md);

    // If task is empty, preserve full compressed instructions for `guidance(operation="get")`.
    // Otherwise only skip slicing when the full document already fits within `SLICE_TOKEN_BUDGET`.
    if task.trim().is_empty()
        || (clean_md.lines().count() <= 250
            && crate::optimizer::compressor::estimate_tokens(clean_md, false) <= SLICE_TOKEN_BUDGET)
    {
        return compress_markdown(clean_md);
    }

    let sections: Vec<MarkdownSection> = split_markdown_into_sections(clean_md)
        .into_iter()
        .filter(|s| !s.content.trim().is_empty())
        .collect();

    let effective_top_k = top_k.max(5);

    if sections.is_empty() {
        return truncate_markdown_to_token_budget(&compress_markdown(clean_md), SLICE_TOKEN_BUDGET);
    }

    // Extract significant keywords from task (len >= 3, excluding common stop words)
    let stop_words = ["the", "and", "for", "with", "this", "that", "from", "have", "been", "will", "your", "about"];
    let keywords: Vec<String> = task
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3 && !stop_words.contains(w))
        .map(|s| s.to_string())
        .collect();

    let accumulate_sections = |secs: &[&MarkdownSection]| -> String {
        let mut acc = Vec::new();
        let mut token_acc = 0;
        for s in secs {
            let comp = compress_markdown(&s.content);
            let toks = crate::optimizer::compressor::estimate_tokens(&comp, false);
            if acc.is_empty() && toks > SLICE_TOKEN_BUDGET {
                let capped = truncate_markdown_to_token_budget(&comp, SLICE_TOKEN_BUDGET);
                acc.push(format!("#### {}\n{}", s.title, capped));
                break;
            }
            if !acc.is_empty() && token_acc + toks > SLICE_TOKEN_BUDGET {
                break;
            }
            token_acc += toks;
            acc.push(format!("#### {}\n{}", s.title, comp));
        }
        acc.join("\n\n---\n\n")
    };

    if keywords.is_empty() {
        let borrowed: Vec<&MarkdownSection> = sections.iter().take(effective_top_k).collect();
        return accumulate_sections(&borrowed);
    }

    let mut scored: Vec<(f32, &MarkdownSection)> = Vec::new();
    for sec in &sections {
        let title_lower = sec.title.to_lowercase();
        let content_lower = sec.content.to_lowercase();
        let mut score = 0.0f32;

        if title_lower.contains("overview") || title_lower.contains("quick start") || title_lower.contains("key rules") {
            score += 0.5;
        }

        for kw in &keywords {
            if title_lower.contains(kw) {
                score += 3.0;
            }
            if content_lower.contains(kw) {
                score += 1.0;
            }
        }

        if score > 0.0 {
            scored.push((score, sec));
        }
    }

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    if scored.is_empty() {
        let borrowed: Vec<&MarkdownSection> = sections.iter().take(effective_top_k).collect();
        accumulate_sections(&borrowed)
    } else {
        let borrowed: Vec<&MarkdownSection> = scored.into_iter().take(effective_top_k).map(|(_, s)| s).collect();
        accumulate_sections(&borrowed)
    }
}

/// Returns language-specific safety micro-guidance based on detected repository profile.
pub fn get_language_safety_rules(profile: &ProjectLanguageProfile) -> String {
    let mut rules = Vec::new();

    if profile.primary_languages.contains("rust") {
        rules.push("- **Rust Safety**: Avoid `.unwrap()` / `.expect()` in production; handle `Option`/`Result` cleanly; minimize unneeded `.clone()`.");
    }
    if profile.primary_languages.contains("typescript") || profile.primary_languages.contains("javascript") {
        rules.push("- **TS/JS Safety**: Use strict types (prefer `unknown` over `any`); use optional chaining `?.` and nullish coalescing `??`.");
    }
    if profile.primary_languages.contains("python") {
        rules.push("- **Python Safety**: Use explicit type hints; handle `None` checks explicitly; avoid mutable default arguments in functions.");
    }
    if profile.primary_languages.contains("go") {
        rules.push("- **Go Safety**: Check `if err != nil` explicitly; bind goroutine lifecycles to `context.Context`; avoid data races on shared structs.");
    }
    if profile.primary_languages.contains("kotlin") || profile.primary_languages.contains("java") {
        rules.push("- **Kotlin/Java Safety**: Avoid forced unwraps (`!!`); scope coroutines properly; respect lifecycle state flows.");
    }

    if rules.is_empty() {
        "- **General Code Safety**: Validate non-null inputs before dereference; enforce explicit error handling boundaries.".to_string()
    } else {
        rules.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_frontmatter_and_split_sections() {
        assert_eq!(strip_yaml_frontmatter("---\nname: my-skill\ndescription: A test skill\n---\n# Real Title\nBody content"), "# Real Title\nBody content");
        let no_fm = "# Just Title\nBody";
        assert_eq!(strip_yaml_frontmatter(no_fm), no_fm);
        assert_eq!(strip_yaml_frontmatter("------\n# Heading\nBody"), "------\n# Heading\nBody");
        assert_eq!(strip_yaml_frontmatter("---not-frontmatter\nfoo\n---\nbar"), "---not-frontmatter\nfoo\n---\nbar");
        assert_eq!(strip_yaml_frontmatter("\u{feff}---\nname: bom-skill\n---\n# Title\nBody"), "# Title\nBody");
        assert_eq!(strip_yaml_frontmatter("---\n---\n# Body"), "# Body");

        let hollow = split_markdown_into_sections("---\nname: test\n---\n# Parent\n\n## Child\nChild body text");
        assert_eq!(hollow.len(), 1);
        assert_eq!(hollow[0].title, "Parent - Child");
        assert!(hollow[0].content.contains("Child body text"));

        let fenced = split_markdown_into_sections("# Deploy\n```bash\n# Build image\ndocker build .\n## Push image\ndocker push app\n```\nDone.\n\n## Next\nOther");
        assert_eq!(fenced.len(), 2);
        assert_eq!(fenced[0].title, "Deploy");
        assert!(fenced[0].content.contains("# Build image") && fenced[0].content.contains("## Push image"));
        assert_eq!(fenced[1].title, "Next");
    }

    #[test]
    fn test_language_safety_and_slice_skill_markdown_behaviors() {
        let mut rust_prof = ProjectLanguageProfile::default();
        rust_prof.primary_languages.insert("rust".to_string());
        let rs_rules = get_language_safety_rules(&rust_prof);
        assert!(rs_rules.contains("Rust Safety") && rs_rules.contains("unwrap()"));
        let mut py_prof = ProjectLanguageProfile::default();
        py_prof.primary_languages.insert("python".to_string());
        assert!(get_language_safety_rules(&py_prof).contains("Python Safety"));

        let fallback = slice_skill_markdown("# Overview\nThis is general overview\n\n## Section A\nDetails about domain usecases\n\n## Section B\nDetails about database migrations", "domain usecases", 2);
        assert!(fallback.contains("Section A") || fallback.contains("Overview") || fallback.contains("usecases"));

        let scored = slice_skill_markdown("# Overview\nLots of boilerplate overview...\n\n## Core Logic\nSpecific query target here.\n\n## Another Section\nOther text.", "target", 1);
        assert!(scored.contains("Core Logic") && !scored.contains("Relevance:"));

        let compact = slice_skill_markdown("---\nname: inc\n---\n# Incremental Implementation\n\n## Overview\nBuild slices.\n\n## Rules\nRule 0: Simplicity.", "implement feature", 2);
        assert!(compact.contains("Build slices.") && compact.contains("Rule 0: Simplicity.") && !compact.contains("name: inc"));

        let filler = "This paragraph describes unrelated deployment details and historical background. ".repeat(42);
        let mut prose = String::from("# Skill\n\n## Overview\nCore summary.\n");
        for i in 1..=8 {
            prose.push_str(&format!("\n## Unrelated Section {}\n{}\n", i, filler));
        }
        prose.push_str("\n## Target Auth Flow\nUse JWT verification here.\n");
        assert!(prose.lines().count() <= 250 && crate::optimizer::compressor::estimate_tokens(&prose, false) > SLICE_TOKEN_BUDGET);
        let sliced = slice_skill_markdown(&prose, "jwt auth flow", 5);
        assert!(sliced.contains("Target Auth Flow"));
        assert!(crate::optimizer::compressor::estimate_tokens(&sliced, false) <= SLICE_TOKEN_BUDGET + 60);

        // <= 5 sections and oversized first section must still obey SLICE_TOKEN_BUDGET
        let huge_first = format!(
            "# Skill\n\n## Huge First\n{}\n\n## Second\nShort note.\n",
            "Detailed authentication rule sentence explaining token validation carefully. ".repeat(80)
        );
        let capped_huge = slice_skill_markdown(&huge_first, "authentication rule", 5);
        assert!(capped_huge.contains("Huge First"));
        assert!(capped_huge.contains("Skill slice capped"));
        assert!(
            crate::optimizer::compressor::estimate_tokens(&capped_huge, false) <= SLICE_TOKEN_BUDGET + 80,
            "got {} tokens",
            crate::optimizer::compressor::estimate_tokens(&capped_huge, false)
        );

        // Empty task preserves full content for guidance(operation="get")
        let full = slice_skill_markdown(&huge_first, "", 5);
        assert!(full.contains("Second") && !full.contains("Skill slice capped"));
    }
}
