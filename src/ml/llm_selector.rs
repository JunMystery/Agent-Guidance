use crate::catalog::store::SkillItem;
use rayon::prelude::*;
pub use super::cross_encoder::cached_cross_encoder;

const MAX_CROSS_ENCODER_CANDIDATES: usize = 10;
const CROSS_ENCODER_BATCH_SIZE: usize = 8;

pub(crate) fn query_contains_non_ascii_alpha(query: &str) -> bool {
    query.chars().any(|c| !c.is_ascii() && c.is_alphabetic())
}

pub struct LLMSelector;

impl Default for LLMSelector {
    fn default() -> Self {
        Self
    }
}

impl LLMSelector {
    pub fn new() -> Self {
        Self
    }

    pub fn rerank(
        &self,
        task: &str,
        candidates: Vec<(f32, SkillItem)>,
        profile: &crate::catalog::language_detector::ProjectLanguageProfile,
        limit: usize,
    ) -> Vec<(f32, SkillItem)> {
        let task_lower = task.to_lowercase();
        let filtered_candidates: Vec<(f32, SkillItem)> = candidates
            .iter()
            .filter(|(_, skill)| {
                super::llm_selector_filter::is_skill_candidate_compatible(skill, &task_lower, profile)
            })
            .cloned()
            .collect();

        let bounded_candidates: Vec<(f32, SkillItem)> = filtered_candidates
            .iter()
            .take(MAX_CROSS_ENCODER_CANDIDATES)
            .cloned()
            .collect();

        let is_non_ascii_query = query_contains_non_ascii_alpha(task);

        // High-confidence fast path: skip CPU cross-encoder when top vector match is decisive
        if !is_non_ascii_query && !bounded_candidates.is_empty() {
            let top_score = bounded_candidates[0].0;
            let second_score = bounded_candidates.get(1).map(|c| c.0).unwrap_or(0.0);
            if bounded_candidates.len() == 1 || top_score >= 0.92 || (top_score >= 0.88 && (top_score - second_score) >= 0.12) {
                let filtered: Vec<(f32, SkillItem)> = bounded_candidates
                    .into_iter()
                    .filter(|(prob, _)| *prob >= 0.65)
                    .take(limit)
                    .collect();
                return filtered;
            }
        }

        let cross_encoder = super::cross_encoder::try_cached_cross_encoder();
        let skip_english_ce = cross_encoder
            .as_ref()
            .is_some_and(|ce| !ce.is_multilingual())
            && is_non_ascii_query;
        if skip_english_ce {
            tracing::info!(
                "[ML Pipeline] Skipping English cross-encoder for non-ASCII query; falling back to keyword relevance filtering."
            );
            return self.keyword_fallback(task, filtered_candidates, limit);
        }

        let mut scored: Vec<(f32, SkillItem)> = if let Some(ce) = cross_encoder.as_ref() {
            let passages: Vec<String> = bounded_candidates
                .iter()
                .map(|(_, skill)| skill.to_search_passage())
                .collect();
            crate::ml::inference_pool().install(|| {
                let mut results = Vec::with_capacity(bounded_candidates.len());
                for (cand_chunk, passage_chunk) in bounded_candidates
                    .chunks(CROSS_ENCODER_BATCH_SIZE)
                    .zip(passages.chunks(CROSS_ENCODER_BATCH_SIZE))
                {
                    let passage_refs: Vec<&str> =
                        passage_chunk.iter().map(|s| s.as_str()).collect();
                    if let Ok(logits) = ce.score_batch(task, &passage_refs) {
                        for ((_, skill), logit) in cand_chunk.iter().zip(logits) {
                            let mut prob = 1.0 / (1.0 + (-logit).exp());
                            let name_lower = skill.name.to_lowercase();
                            if task_lower.contains(&name_lower)
                                && !super::is_generic_skill_stopword(&name_lower)
                            {
                                prob += 0.5;
                            }
                            results.push((prob, skill.clone()));
                        }
                    }
                }
                results
            })
        } else {
            Vec::new()
        };
        if !scored.is_empty() {
            tracing::info!(
                "[ML Pipeline] Cross-Encoder reranked {} candidate skills successfully.",
                scored.len()
            );
            scored.par_sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

            // Relevance threshold cutoff (>= 0.65 probability)
            let filtered: Vec<(f32, SkillItem)> = scored
                .into_iter()
                .filter(|(prob, _)| *prob >= 0.65)
                .take(limit)
                .collect();
            return filtered;
        }

        tracing::info!("[ML Pipeline] Fallback to keyword-based reranking.");
        self.keyword_fallback(task, filtered_candidates, limit)
    }

    fn keyword_fallback(
        &self,
        task: &str,
        candidates: Vec<(f32, SkillItem)>,
        limit: usize,
    ) -> Vec<(f32, SkillItem)> {
        let task_keywords: Vec<String> = task
            .to_lowercase()
            .split_whitespace()
            .map(|s| s.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').to_string())
            .filter(|s| !s.is_empty() && s.chars().count() >= 3 && s.chars().any(|c| c.is_alphabetic()) && !super::is_generic_skill_stopword(s))
            .collect();

        if task_keywords.is_empty() {
            return Vec::new();
        }

        let mut scored: Vec<(f32, usize)> = candidates
            .iter()
            .enumerate()
            .filter_map(|(i, (base_score, skill))| {
                let name_lower = skill.name.to_lowercase();
                let doc = skill.to_semantic_doc();
                let intent_lower = doc.intent.to_lowercase();
                let desc_lower = doc.description.to_lowercase();
                let triggers_lower = doc.triggers.join(" ").to_lowercase();
                let actions_lower = doc.action_triggers.join(" ").to_lowercase();
                let keywords_lower = doc.keywords.join(" ").to_lowercase();
                let rules_lower = doc.micro_rules.join(" ").to_lowercase();
                let content_lower = skill.content.to_lowercase();
                let mut bonus = 0.0f32;
                let mut has_action_or_intent_match = false;
                let mut has_name_match = false;

                let matches_field = |field: &str, kw: &str| -> bool {
                    if field.is_empty() {
                        return false;
                    }
                    if kw.len() >= 5 && field.contains(kw) {
                        return true;
                    }
                    field.split_whitespace().any(|tok| {
                        tok.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-') == kw
                    })
                };

                for kw in &task_keywords {
                    if name_lower == *kw {
                        bonus += 0.4;
                        has_name_match = true;
                    } else if kw.len() >= 5 && name_lower.contains(kw) {
                        bonus += 0.2;
                        has_name_match = true;
                    }
                    if matches_field(&actions_lower, kw) {
                        bonus += 0.35;
                        has_action_or_intent_match = true;
                    }
                    if matches_field(&triggers_lower, kw) {
                        bonus += 0.25;
                        has_action_or_intent_match = true;
                    }
                    if matches_field(&intent_lower, kw) {
                        bonus += 0.25;
                        has_action_or_intent_match = true;
                    }
                    if matches_field(&rules_lower, kw) {
                        bonus += 0.1;
                    }
                    if matches_field(&desc_lower, kw) {
                        bonus += 0.1;
                    }
                    if matches_field(&keywords_lower, kw) {
                        bonus += 0.15;
                    }
                    if kw.len() >= 4 && content_lower.contains(kw) {
                        bonus += 0.02;
                    }
                }

                // Strict relevance: genuine action/intent/name match (>= 0.70) OR high vector similarity (>= 0.80) with context match
                if ((has_action_or_intent_match || has_name_match) && (*base_score + bonus >= 0.70))
                    || (*base_score >= 0.80 && bonus > 0.0)
                {
                    Some((*base_score + bonus, i))
                } else {
                    None
                }
            })
            .collect();

        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        scored
            .into_iter()
            .take(limit)
            .map(|(score, i)| (score, candidates[i].1.clone()))
            .collect()
    }
}

#[cfg(test)]
#[path = "llm_selector_tests.rs"]
mod tests;
