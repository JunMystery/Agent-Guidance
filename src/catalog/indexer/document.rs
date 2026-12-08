use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LowercasedSearchFields {
    pub name_lower: String,
    pub intent_lower: String,
    pub description_lower: String,
    pub triggers_lower: String,
    pub actions_lower: String,
    pub keywords_lower: String,
    pub rules_lower: String,
}

impl LowercasedSearchFields {
    fn from_doc(doc: &SkillSemanticDocument) -> Self {
        Self {
            name_lower: doc.name.to_lowercase(),
            intent_lower: doc.intent.to_lowercase(),
            description_lower: doc.description.to_lowercase(),
            triggers_lower: doc.triggers.join(" ").to_lowercase(),
            actions_lower: doc.action_triggers.join(" ").to_lowercase(),
            keywords_lower: doc.keywords.join(" ").to_lowercase(),
            rules_lower: doc.micro_rules.join(" ").to_lowercase(),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct CachedSearchFields(OnceLock<LowercasedSearchFields>);

impl Clone for CachedSearchFields {
    fn clone(&self) -> Self {
        let lock = OnceLock::new();
        if let Some(val) = self.0.get() {
            let _ = lock.set(val.clone());
        }
        Self(lock)
    }
}

impl PartialEq for CachedSearchFields {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for CachedSearchFields {}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSemanticDocument {
    pub name: String,
    pub title: String,
    pub description: String,
    pub intent: String,
    pub triggers: Vec<String>,
    pub keywords: Vec<String>,
    pub action_triggers: Vec<String>,
    pub file_patterns: Vec<String>,
    pub applicable_phases: Vec<String>,
    pub micro_rules: Vec<String>,
    pub headings: Vec<String>,
    pub summary_snippet: String,
    #[serde(skip, default)]
    pub(super) search_fields_cache: CachedSearchFields,
}

impl SkillSemanticDocument {
    /// Extracts structured semantic fields from a skill's Markdown / YAML content.
    pub fn extract(name: &str, content: &str) -> Self {
        super::extractor::extract_semantic_document(name, content)
    }

    /// Formats the extracted semantic document into a high-density, search-optimized passage string.
    pub fn to_passage(&self, max_chars: usize) -> String {
        super::passage::document_to_passage(self, max_chars)
    }

    /// Infers action triggers, file patterns, and applicable phases from name, keywords, and content.
    pub fn infer_metadata(&mut self) {
        super::inference::infer_document_metadata(self);
        let _ = self.search_fields_cache.0.take();
    }

    /// Returns lazily computed and cached lowercased fields for allocation-free lexical scoring.
    pub fn search_fields(&self) -> &LowercasedSearchFields {
        self.search_fields_cache
            .0
            .get_or_init(|| LowercasedSearchFields::from_doc(self))
    }
}
