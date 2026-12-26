pub mod scanner;
pub use scanner::scan_workspace_skills;

use rust_embed::Embed;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Embed)]
#[folder = "skills/"]
pub struct SkillAssets;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillSource {
    Embedded,
    LocalWorkspace(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillItem {
    pub name: String,
    pub relative_path: String,
    pub source: SkillSource,
    pub content: String,
}

type SemanticDocCacheMap =
    HashMap<(String, String), Arc<super::indexer::SkillSemanticDocument>>;

static SEMANTIC_DOC_CACHE: OnceLock<RwLock<SemanticDocCacheMap>> = OnceLock::new();
static EMBEDDED_SKILLS_CACHE: OnceLock<Vec<SkillItem>> = OnceLock::new();

impl SkillItem {
    /// Returns a shared reference to the cached semantic document, extracting and memoizing it on first access.
    pub fn get_semantic_doc(&self) -> Arc<super::indexer::SkillSemanticDocument> {
        let content_hash = super::checksum::compute_sha256(self.content.as_bytes());
        let key = (self.name.clone(), content_hash);
        let cache = SEMANTIC_DOC_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        if let Ok(guard) = cache.read()
            && let Some(doc) = guard.get(&key) {
                return doc.clone();
            }
        let doc = Arc::new(super::indexer::SkillSemanticDocument::extract(
            &self.name,
            &self.content,
        ));
        if let Ok(mut guard) = cache.write() {
            guard.insert(key, doc.clone());
        }
        doc
    }

    /// Extracts structured semantic document for this skill, using cached doc if present.
    pub fn to_semantic_doc(&self) -> super::indexer::SkillSemanticDocument {
        (*self.get_semantic_doc()).clone()
    }

    /// Returns a structured, high-density search passage (~1,500 chars) for vector embedding and scoring.
    pub fn to_search_passage(&self) -> String {
        self.get_semantic_doc().to_passage(1500)
    }
}

pub fn list_embedded_skills() -> Vec<String> {
    SkillAssets::iter()
        .map(|path| path.as_ref().to_string())
        .filter(|path| path.ends_with("SKILL.md"))
        .collect()
}

pub fn get_embedded_skill(path: &str) -> Option<String> {
    let normalized = path.replace('\\', "/");
    if let Some(file) = SkillAssets::get(&normalized) {
        return std::str::from_utf8(file.data.as_ref())
            .ok()
            .map(|s| s.to_string());
    }
    let trimmed = normalized.trim_start_matches("skills/").trim_start_matches('/');
    let variations = [
        format!("{}/SKILL.md", trimmed),
        format!("skills/{}/SKILL.md", trimmed),
        format!("{}.md", trimmed),
        trimmed.to_string(),
    ];
    for v in &variations {
        if let Some(file) = SkillAssets::get(v) {
            return std::str::from_utf8(file.data.as_ref())
                .ok()
                .map(|s| s.to_string());
        }
    }
    None
}

/// Decodes the compile-time embedded skill catalog once per process.
pub fn load_embedded_skills() -> &'static [SkillItem] {
    EMBEDDED_SKILLS_CACHE
        .get_or_init(|| {
            list_embedded_skills()
                .into_iter()
                .filter_map(|path| {
                    get_embedded_skill(&path).map(|content| SkillItem {
                        name: path.split('/').next().unwrap_or(&path).to_string(),
                        relative_path: path,
                        source: SkillSource::Embedded,
                        content,
                    })
                })
                .collect()
        })
        .as_slice()
}

pub(crate) fn filter_embedded_skills(
    embedded: &[SkillItem],
    tombstones: &std::collections::HashSet<String>,
) -> Vec<SkillItem> {
    embedded
        .iter()
        .filter(|s| !tombstones.contains(&s.name.to_lowercase()))
        .cloned()
        .collect()
}

pub(crate) fn active_embedded_skills(
    tombstones: &std::collections::HashSet<String>,
) -> Vec<SkillItem> {
    filter_embedded_skills(load_embedded_skills(), tombstones)
}

pub fn load_all_skills(proj_path: &Path) -> Vec<SkillItem> {
    let tombstones = super::tombstone::load_tombstones();

    // 1. Embedded skills (cached decode, dynamically filtered by tombstones)
    let embedded = active_embedded_skills(&tombstones);

    // 2. Staged skills (override embedded skills with identical slug)
    let staged = super::staging::scan_staging_skills();
    let mut skills = super::staging::merge_with_precedence(embedded, staged, &tombstones);

    // 3. Scanned workspace local skills
    let local_skills = scan_workspace_skills(proj_path);
    for local in local_skills {
        let key = local.name.to_lowercase();
        if !tombstones.contains(&key) && !skills.iter().any(|s| s.name.eq_ignore_ascii_case(&local.name)) {
            skills.push(local);
        }
    }

    skills
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::scanner::{extract_frontmatter_name, scan_skill_dir_recursive};
    use std::fs::{self, File};
    use std::io::Write;

    #[test]
    fn test_frontmatter_skill_name_and_semantic_doc_cache() {
        assert_eq!(extract_frontmatter_name("---\nname: my-skill\ndescription: test\n---"), Some("my-skill".to_string()));
        assert_eq!(extract_frontmatter_name("# Guide\n\n```yaml\nname: docker-app\n```\n"), None);
        assert_eq!(extract_frontmatter_name("\u{feff}---\nauthor:\n  name: Alice\nname: real-skill\n---\n"), Some("real-skill".to_string()));
        assert_eq!(extract_frontmatter_name("---\n# Rule\nname: not-frontmatter\n"), None);
        assert_eq!(scanner::extract_skill_name("```bash\n# Fake Comment Title\necho hi\n```\n# Real Skill Title\n", "fallback"), "real-skill-title");

        let mk = |desc: &str, v: &str| SkillItem {
            name: "cache-test-skill".to_string(),
            relative_path: "skills/cache-test-skill/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: format!("---\nname: cache-test-skill\ndescription: {desc}\n---\n# {v}"),
        };
        assert_eq!(mk("First version.", "V1").get_semantic_doc().description, "First version.");
        assert_eq!(mk("Second version.", "V2").get_semantic_doc().description, "Second version.");
    }

    #[test]
    fn test_scan_workspace_skills_filtering_and_owasp_cheatsheets() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "test_store_scan_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);

        // Workspace skill scan
        let ws_skill = tmp_dir.join("ws").join(".agents").join("skills").join("test-skill");
        fs::create_dir_all(&ws_skill).unwrap();
        writeln!(File::create(ws_skill.join("SKILL.md")).unwrap(), "---\nname: test-skill\n---").unwrap();
        let scanned = scan_workspace_skills(&tmp_dir.join("ws"));
        assert!(!scanned.is_empty() && scanned[0].name == "test-skill");

        // Ignores non-SKILL.md files
        let skills_root = tmp_dir.join("skills");
        let repo_dir = skills_root.join("cloned-repo");
        fs::create_dir_all(repo_dir.join("docs")).unwrap();
        File::create(repo_dir.join("README.md")).unwrap().write_all(b"# Repo readme").unwrap();
        File::create(repo_dir.join("CHANGELOG.md")).unwrap().write_all(b"# Changes").unwrap();
        File::create(repo_dir.join("docs").join("guide.md")).unwrap().write_all(b"# Guide").unwrap();
        let real_skill = repo_dir.join("sub").join("real-skill");
        fs::create_dir_all(real_skill.join("references")).unwrap();
        File::create(real_skill.join("SKILL.md")).unwrap().write_all(b"---\nname: real-skill\n---\nActual skill content").unwrap();
        File::create(real_skill.join("references").join("api-docs.md")).unwrap().write_all(b"# API reference").unwrap();
        let mut results = Vec::new();
        scan_skill_dir_recursive(&skills_root, &skills_root, &mut results);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "real-skill");

        // OWASP plain cheatsheets
        let owasp_root = tmp_dir.join("owasp");
        let cs_dir = owasp_root.join("cheatsheets");
        fs::create_dir_all(&cs_dir).unwrap();
        File::create(cs_dir.join("SQL_Injection_Prevention_Cheat_Sheet.md")).unwrap()
            .write_all(b"# SQL Injection Prevention Cheat Sheet\n\nDefense in depth against SQLi.").unwrap();
        File::create(cs_dir.join("README.md")).unwrap().write_all(b"# Cheatsheets Index").unwrap();
        let mut owasp = Vec::new();
        scan_skill_dir_recursive(&owasp_root, &owasp_root, &mut owasp);
        assert_eq!(owasp.len(), 1);
        assert_eq!(owasp[0].name, "sql-injection-prevention-cheat-sheet");
        assert!(owasp[0].content.contains("Defense in depth against SQLi"));

        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn test_load_embedded_skills_cached_and_filters_tombstones() {
        let first = load_embedded_skills();
        let second = load_embedded_skills();
        assert!(!first.is_empty());
        assert!(std::ptr::eq(first.as_ptr(), second.as_ptr()), "embedded catalog must be cached in OnceLock");

        let target = first[0].name.to_lowercase();
        let mut tombstones = std::collections::HashSet::new();
        tombstones.insert(target.clone());
        let filtered = filter_embedded_skills(first, &tombstones);
        assert_eq!(filtered.len(), first.len() - 1);
        assert!(filtered.iter().all(|s| s.name.to_lowercase() != target));
    }
}
