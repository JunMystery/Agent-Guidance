use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use crate::catalog::language_detector::contains_word;
use crate::catalog::store::SkillItem;
use super::cache::{embed_skills_cache, GPU_SKILL_MATRIX};
use super::precomputed::catalog_fingerprint;

pub struct HybridVectorSearchResult {
    pub hits: Vec<(f32, SkillItem)>,
    pub query_vec: Option<Vec<f32>>,
    pub candidate_vectors: HashMap<String, Vec<f32>>,
    pub raw_scores: HashMap<String, f32>,
}

#[inline]
fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() {
        let nb = needle_lower.as_bytes();
        return haystack
            .as_bytes()
            .windows(nb.len())
            .any(|w| w.eq_ignore_ascii_case(nb));
    }
    haystack.to_lowercase().contains(needle_lower)
}

pub(crate) fn gpu_matrix_matches(
    matrix: &super::gpu::GpuSkillMatrix,
    fingerprint: u64,
    count: usize,
    model_id: &str,
) -> bool {
    matrix.fingerprint == fingerprint && matrix.count == count && matrix.model_id == model_id
}

pub fn hybrid_vector_search(
    query: &str,
    candidates: &[SkillItem],
    top_k: usize,
) -> Vec<(f32, SkillItem)> {
    hybrid_vector_search_with_context(query, candidates, top_k).hits
}

pub fn hybrid_vector_search_with_context(
    query: &str,
    candidates: &[SkillItem],
    top_k: usize,
) -> HybridVectorSearchResult {
    if candidates.is_empty() {
        return HybridVectorSearchResult {
            hits: Vec::new(),
            query_vec: None,
            candidate_vectors: HashMap::new(),
            raw_scores: HashMap::new(),
        };
    }

    crate::mcp::db::log_embed_query(query);

    let q_lower = query.to_lowercase();
    let clean_words: Vec<&str> = q_lower
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-'))
        .filter(|w| {
            (w.len() >= 3 || crate::ml::is_meaningful_short_tech_token(w))
                && !crate::ml::is_generic_skill_stopword(w)
        })
        .collect();

    let model_res = super::cache::try_cached_model().ok_or_else(|| "Model warming up in background".to_string());
    let (q_vec, c_vecs) = match &model_res {
        Ok(model) => {
            let _permit = crate::ml::ml_queue().acquire();
            let q = model.embed_text(query, Some("query")).ok();
            let c = embed_skills_cache(candidates, model);
            (q, c)
        }
        _ => (None::<Vec<f32>>, Arc::new(Vec::new())),
    };

    let mut scored: Vec<(f32, f32, usize)> = Vec::new();
    if let Some(ref qv) = q_vec
        && !c_vecs.is_empty() {
            let fingerprint = catalog_fingerprint(candidates);
            let gpu_scores: Option<Vec<f32>> = if let Ok(ref model) = model_res {
                let gpu_slot = GPU_SKILL_MATRIX.get_or_init(|| RwLock::new(None));
                if let Ok(guard) = gpu_slot.read() {
                    if let Some(ref matrix) = *guard {
                        if gpu_matrix_matches(matrix, fingerprint, candidates.len(), model.model_id()) {
                            matrix.score_query(qv, &model.device).ok()
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };

            for (i, cand) in candidates.iter().enumerate() {
                let base_score = match &gpu_scores {
                    Some(scores) => scores.get(i).copied().unwrap_or(0.0),
                    None => {
                        let vec_i = if i < c_vecs.len() {
                            &c_vecs[i]
                        } else {
                            continue;
                        };
                        qv.iter().zip(vec_i.iter()).map(|(a, b)| a * b).sum()
                    }
                };

                let mut exact_name_boost = 0.0f32;
                let mut lexical_boost = 0.0f32;
                let doc = cand.get_semantic_doc();
                let sf = doc.search_fields();

                if sf.name_lower == q_lower {
                    exact_name_boost = 0.35;
                } else if contains_word(&sf.name_lower, &q_lower)
                    || (q_lower.len() >= 5 && sf.name_lower.contains(&q_lower))
                {
                    exact_name_boost = 0.25;
                } else if !sf.intent_lower.is_empty() && sf.intent_lower.contains(&q_lower) {
                    lexical_boost += 0.20;
                }

                for clean_w in &clean_words {
                    let match_field = |field: &str| -> bool {
                        if clean_w.len() < 5 {
                            contains_word(field, clean_w)
                        } else {
                            field.contains(clean_w)
                        }
                    };
                    if match_field(&sf.name_lower) {
                        lexical_boost += 0.08;
                    }
                    if match_field(&sf.actions_lower) {
                        lexical_boost += 0.10;
                    }
                    if match_field(&sf.intent_lower) {
                        lexical_boost += 0.06;
                    } else if match_field(&sf.description_lower) || match_field(&sf.triggers_lower) {
                        lexical_boost += 0.04;
                    }
                }

                let score = base_score + exact_name_boost + lexical_boost.min(0.25);
                scored.push((score, base_score, i));
            }

            scored.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut hits = Vec::with_capacity(top_k.min(scored.len()));
            let mut candidate_vectors = HashMap::with_capacity(top_k.min(scored.len()));
            let mut raw_scores = HashMap::with_capacity(top_k.min(scored.len()));
            for (s, raw_s, i) in scored.into_iter().take(top_k) {
                let item = candidates[i].clone();
                raw_scores.insert(item.name.clone(), raw_s);
                if let Some(vec_i) = c_vecs.get(i) {
                    candidate_vectors.insert(item.name.clone(), vec_i.clone());
                }
                hits.push((s, item));
            }
            return HybridVectorSearchResult {
                hits,
                query_vec: q_vec,
                candidate_vectors,
                raw_scores,
            };
        }

    for (i, cand) in candidates.iter().enumerate() {
        let doc = cand.get_semantic_doc();
        let sf = doc.search_fields();
        let mut score = 0.0f32;

        if sf.name_lower == q_lower {
            score += 1.0;
        } else if sf.name_lower.contains(&q_lower) && q_lower.len() >= 3 {
            score += 0.7;
        }

        if !sf.intent_lower.is_empty() && sf.intent_lower.contains(&q_lower) {
            score += 0.6;
        }
        if !sf.actions_lower.is_empty() && sf.actions_lower.contains(&q_lower) {
            score += 0.6;
        }
        if !sf.triggers_lower.is_empty() && sf.triggers_lower.contains(&q_lower) {
            score += 0.5;
        }
        if !sf.description_lower.is_empty() && sf.description_lower.contains(&q_lower) {
            score += 0.4;
        }

        for clean_w in &clean_words {
            let match_field = |field: &str| -> bool {
                if clean_w.len() < 5 {
                    contains_word(field, clean_w)
                } else {
                    field.contains(clean_w)
                }
            };
            if match_field(&sf.name_lower) {
                score += 0.4;
            }
            if match_field(&sf.actions_lower) {
                score += 0.35;
            }
            if match_field(&sf.intent_lower) {
                score += 0.25;
            }
            if match_field(&sf.triggers_lower) {
                score += 0.25;
            }
            if match_field(&sf.rules_lower) {
                score += 0.2;
            }
            if match_field(&sf.description_lower) {
                score += 0.15;
            }
            if match_field(&sf.keywords_lower) {
                score += 0.2;
            }
            if clean_w.len() >= 4 && contains_ignore_case(&cand.content, clean_w) {
                score += 0.05;
            }
        }

        if score > 0.0 || query.is_empty() {
            scored.push((score, 0.0, i));
        }
    }

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let hits = scored
        .into_iter()
        .take(top_k)
        .map(|(s, _, i)| (s, candidates[i].clone()))
        .collect();
    HybridVectorSearchResult {
        hits,
        query_vec: q_vec,
        candidate_vectors: HashMap::new(),
        raw_scores: HashMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::store::{SkillItem, SkillSource};

    #[test]
    fn test_fast_path_keyword_and_implicit_intent_matching() {
        let candidates = vec![
            SkillItem {
                name: "rust-performance".into(),
                relative_path: "rust-performance/SKILL.md".into(),
                source: SkillSource::Embedded,
                content: "High performance Rust profiling, memory allocation, and CPU optimization techniques.".into(),
            },
            SkillItem {
                name: "react-components".into(),
                relative_path: "react-components/SKILL.md".into(),
                source: SkillSource::Embedded,
                content: "Building reusable React UI components and hooks.".into(),
            },
            SkillItem {
                name: "sql-injection-prevention-cheat-sheet".into(),
                relative_path: "sql-injection-prevention-cheat-sheet/SKILL.md".into(),
                source: SkillSource::Embedded,
                content: "# SQL Injection Prevention\n\nDefense in depth against SQL injection.\n\n## Primary Defenses\n- Use Parameterized Queries".into(),
            },
            SkillItem {
                name: "docker-security".into(),
                relative_path: "docker-security/SKILL.md".into(),
                source: SkillSource::Embedded,
                content: "# Docker Security\n\nContainer hardening guidelines.".into(),
            },
        ];

        let kw = hybrid_vector_search("optimize rust CPU", &candidates, 5);
        assert!(!kw.is_empty() && kw[0].1.name == "rust-performance");

        let implicit = hybrid_vector_search("refactor database query execution", &candidates, 5);
        assert!(!implicit.is_empty() && implicit[0].1.name == "sql-injection-prevention-cheat-sheet");
    }
}
