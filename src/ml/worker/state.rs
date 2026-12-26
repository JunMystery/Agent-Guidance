use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Instant;
use anyhow::{Context, Result};

use crate::catalog::checksum::load_manifest;
use crate::catalog::indexer::SkillSemanticDocument;
use crate::ml::embeddings::binary_format::{SkillRecord, SkillsBinary, VectorBinary};
use crate::ml::embeddings::device::{cosine_similarity, dot_similarity};
use crate::ml::embeddings::precomputed::{skills_bin_path, vectors_path};

#[derive(Default)]
pub struct WorkerCatalog {
    pub skills: Vec<SkillRecord>,
    pub vectors: Vec<Vec<f32>>,
    pub name_to_idx: HashMap<String, usize>,
    pub(crate) semantic_docs: Vec<SkillSemanticDocument>,
    pub(crate) vectors_unit_normalized: bool,
    pub catalog_hash: String,
    pub last_reindex_at: u64,
}

fn build_catalog_indices(
    skills: &[SkillRecord],
    vectors: &[Vec<f32>],
) -> (HashMap<String, usize>, Vec<SkillSemanticDocument>, bool) {
    let mut name_to_idx = HashMap::with_capacity(skills.len());
    let mut semantic_docs = Vec::with_capacity(skills.len());
    for (i, skill) in skills.iter().enumerate() {
        name_to_idx.insert(skill.name.to_lowercase(), i);
        semantic_docs.push(SkillSemanticDocument::extract(&skill.name, &skill.content));
    }
    let vectors_unit_normalized = !vectors.is_empty()
        && vectors.iter().all(|v| {
            let norm_sq: f32 = v.iter().map(|x| x * x).sum();
            (norm_sq - 1.0).abs() <= 1e-2
        });
    (name_to_idx, semantic_docs, vectors_unit_normalized)
}

fn prepare_query_vec(query_vec: &[f32], catalog_unit_norm: bool) -> Option<Cow<'_, [f32]>> {
    if !catalog_unit_norm || query_vec.is_empty() {
        return None;
    }
    let norm_sq: f32 = query_vec.iter().map(|x| x * x).sum();
    if norm_sq < 1e-9 {
        return None;
    }
    if (norm_sq - 1.0).abs() <= 1e-3 {
        Some(Cow::Borrowed(query_vec))
    } else {
        let norm = norm_sq.sqrt();
        Some(Cow::Owned(query_vec.iter().map(|x| x / norm).collect()))
    }
}

fn prepare_lexical_terms(query: &str) -> (String, Vec<String>) {
    let q_lower = query.trim().to_lowercase();
    let clean_words = q_lower
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-'))
        .filter(|w| w.len() >= 3 && !crate::ml::is_generic_skill_stopword(w))
        .map(str::to_string)
        .collect();
    (q_lower, clean_words)
}

pub(crate) fn compute_lexical_boost_prepared(
    q_lower: &str,
    clean_words: &[String],
    skill_name: &str,
    doc: &SkillSemanticDocument,
) -> f32 {
    if q_lower.is_empty() {
        return 0.0;
    }
    let sf = doc.search_fields();
    let name_lower = if sf.name_lower.is_empty() {
        std::borrow::Cow::Owned(skill_name.to_lowercase())
    } else {
        std::borrow::Cow::Borrowed(sf.name_lower.as_str())
    };

    let mut boost = 0.0f32;
    if name_lower == q_lower {
        boost += 0.5;
    } else if crate::catalog::language_detector::contains_word(&name_lower, q_lower) {
        boost += 0.3;
    } else if !sf.intent_lower.is_empty()
        && crate::catalog::language_detector::contains_word(&sf.intent_lower, q_lower)
    {
        boost += 0.25;
    }

    for clean_w in clean_words {
        if crate::catalog::language_detector::contains_word(&name_lower, clean_w.as_str()) {
            boost += 0.1;
        }
        if crate::catalog::language_detector::contains_word(&sf.actions_lower, clean_w.as_str()) {
            boost += 0.12;
        }
        if crate::catalog::language_detector::contains_word(&sf.intent_lower, clean_w.as_str()) {
            boost += 0.08;
        }
    }
    boost
}

#[derive(Clone)]
pub struct WorkerState {
    pub catalog: Arc<RwLock<WorkerCatalog>>,
    pub start_time: Instant,
}

impl WorkerState {
    pub fn new_empty() -> Self {
        Self {
            catalog: Arc::new(RwLock::new(WorkerCatalog::default())),
            start_time: Instant::now(),
        }
    }

    pub fn load_from_disk() -> Result<Self> {
        let skills_path = skills_bin_path();
        let v_path = vectors_path();

        if !skills_path.exists() || !v_path.exists() {
            tracing::warn!("skills.bin or vectors.bin not found on disk at {:?}. Starting with empty catalog.", skills_path);
            return Ok(Self::new_empty());
        }

        let s_data = std::fs::read(&skills_path)
            .with_context(|| format!("Missing skills.bin at {:?}", skills_path))?;
        let v_data = std::fs::read(&v_path)
            .with_context(|| format!("Missing vectors.bin at {:?}", v_path))?;

        let sb = SkillsBinary::deserialize(&s_data)?;
        let vb = VectorBinary::deserialize(&v_data)?;
        if sb.skills.len() != vb.vectors.len() {
            anyhow::bail!(
                "Corrupt catalog binaries: skills.bin has {} entries but vectors.bin has {} vectors",
                sb.skills.len(),
                vb.vectors.len()
            );
        }

        let manifest = load_manifest();
        let (cat_hash, last_reindex) = manifest
            .map(|m| (m.catalog_hash, m.created_at))
            .unwrap_or_default();

        let (name_to_idx, semantic_docs, vectors_unit_normalized) =
            build_catalog_indices(&sb.skills, &vb.vectors);

        let catalog = WorkerCatalog {
            skills: sb.skills,
            vectors: vb.vectors,
            name_to_idx,
            semantic_docs,
            vectors_unit_normalized,
            catalog_hash: cat_hash,
            last_reindex_at: last_reindex,
        };

        Ok(Self {
            catalog: Arc::new(RwLock::new(catalog)),
            start_time: Instant::now(),
        })
    }

    pub fn hot_swap(
        &self,
        skills: Vec<SkillRecord>,
        vectors: Vec<Vec<f32>>,
        catalog_hash: String,
    ) {
        let (name_to_idx, semantic_docs, vectors_unit_normalized) =
            build_catalog_indices(&skills, &vectors);

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        if let Ok(mut guard) = self.catalog.write() {
            guard.skills = skills;
            guard.vectors = vectors;
            guard.name_to_idx = name_to_idx;
            guard.semantic_docs = semantic_docs;
            guard.vectors_unit_normalized = vectors_unit_normalized;
            guard.catalog_hash = catalog_hash;
            guard.last_reindex_at = now;
        }
    }

    fn search_scored_top_k_with_raw(
        &self,
        query: Option<&str>,
        query_vec: &[f32],
        max_k: usize,
        threshold: f32,
    ) -> Vec<(usize, f32, f32)> {
        let guard = match self.catalog.read() {
            Ok(g) => g,
            Err(_) => return Vec::new(),
        };

        let prepared_q = prepare_query_vec(query_vec, guard.vectors_unit_normalized);
        let prepared_lex = query.map(prepare_lexical_terms);
        let mut scored: Vec<(usize, f32, f32)> = guard
            .vectors
            .iter()
            .enumerate()
            .map(|(idx, v)| {
                let base = match &prepared_q {
                    Some(q) => dot_similarity(q.as_ref(), v),
                    None => cosine_similarity(query_vec, v),
                };
                let boost = match (&prepared_lex, guard.skills.get(idx)) {
                    (Some((q_lower, clean_words)), Some(skill)) => {
                        let fallback_doc;
                        let doc = match guard.semantic_docs.get(idx) {
                            Some(d) => d,
                            None => {
                                fallback_doc =
                                    SkillSemanticDocument::extract(&skill.name, &skill.content);
                                &fallback_doc
                            }
                        };
                        compute_lexical_boost_prepared(q_lower, clean_words, &skill.name, doc)
                    }
                    _ => 0.0,
                };
                (idx, base, base + boost)
            })
            .filter(|&(_, _, s)| s >= threshold)
            .collect();

        scored.sort_by(|a, b| b.2.total_cmp(&a.2));
        scored.truncate(max_k);
        scored
    }

    #[cfg(test)]
    pub fn search_top_k(&self, query_vec: &[f32], max_k: usize, threshold: f32) -> Vec<(usize, f32)> {
        self.search_scored_top_k_with_raw(None, query_vec, max_k, threshold)
            .into_iter()
            .map(|(idx, _, score)| (idx, score))
            .collect()
    }

    #[cfg(test)]
    pub fn search_hybrid_top_k(
        &self,
        query: &str,
        query_vec: &[f32],
        max_k: usize,
        threshold: f32,
    ) -> Vec<(usize, f32)> {
        self.search_hybrid_top_k_with_raw(query, query_vec, max_k, threshold)
            .into_iter()
            .map(|(idx, _, score)| (idx, score))
            .collect()
    }

    pub fn search_hybrid_top_k_with_raw(
        &self,
        query: &str,
        query_vec: &[f32],
        max_k: usize,
        threshold: f32,
    ) -> Vec<(usize, f32, f32)> {
        self.search_scored_top_k_with_raw(Some(query), query_vec, max_k, threshold)
    }
}
