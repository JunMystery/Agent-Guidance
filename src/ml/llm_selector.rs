use crate::catalog::language_detector::{contains_word, contains_word_prefix};
use crate::catalog::store::SkillItem;
use rayon::prelude::*;
pub use super::cross_encoder::cached_cross_encoder;

const MAX_CROSS_ENCODER_CANDIDATES: usize = 20;
const CROSS_ENCODER_BATCH_SIZE: usize = 8;

pub(crate) fn query_contains_non_ascii_alpha(query: &str) -> bool {
    query.chars().any(|c| !c.is_ascii() && c.is_alphabetic())
}

fn extract_meaningful_keywords(task: &str) -> Vec<String> {
    task.to_lowercase()
        .split_whitespace()
        .map(|s| s.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').to_string())
        .filter(|s| {
            !s.is_empty()
                && (s.chars().count() >= 3 || super::is_meaningful_short_tech_token(s))
                && s.chars().any(|c| c.is_alphabetic())
                && !super::is_generic_skill_stopword(s)
        })
        .collect()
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

        let task_keywords = extract_meaningful_keywords(task);
        let has_explicit_mention = bounded_candidates.iter().any(|(_, skill)| {
            let name_lower = skill.name.to_lowercase();
            contains_word(&task_lower, &name_lower) && !super::is_generic_skill_stopword(&name_lower)
        });
        if task_keywords.is_empty() && !has_explicit_mention {
            return Vec::new();
        }

        let is_non_ascii_query = query_contains_non_ascii_alpha(task);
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
                        for ((base_score, skill), logit) in cand_chunk.iter().zip(logits) {
                            let ce_prob = 1.0 / (1.0 + (-logit).exp());
                            let name_lower = skill.name.to_lowercase();
                            let is_exact_mention = contains_word(&task_lower, &name_lower)
                                && !super::is_generic_skill_stopword(&name_lower);
                            let name_token_hits = task_keywords
                                .iter()
                                .filter(|kw| name_lower.split(['-', '_']).any(|seg| seg == kw.as_str()))
                                .count();
                            let doc = skill.get_semantic_doc();
                            let sf = doc.search_fields();
                            let match_doc = |field: &str, kw: &str| -> bool {
                                if kw.len() < 5 {
                                    contains_word(field, kw)
                                } else {
                                    contains_word_prefix(field, kw)
                                }
                            };
                            let doc_token_hits = task_keywords
                                .iter()
                                .filter(|kw| {
                                    match_doc(&sf.intent_lower, kw)
                                        || match_doc(&sf.actions_lower, kw)
                                        || match_doc(&sf.description_lower, kw)
                                        || match_doc(&sf.triggers_lower, kw)
                                        || match_doc(&sf.keywords_lower, kw)
                                })
                                .count();

                            let prob = if is_exact_mention {
                                ce_prob + 0.5
                            } else if ce_prob >= 0.60 {
                                ce_prob + (name_token_hits.min(2) as f32) * 0.05
                            } else if name_token_hits > 0
                                && (*base_score >= 0.79 || (ce_prob >= 0.02 && *base_score >= 0.70))
                            {
                                let base_clamped = base_score.clamp(0.0, 1.0);
                                let token_boost = 0.16 + (name_token_hits.min(3) as f32) * 0.06;
                                ce_prob * 0.40 + base_clamped * 0.62 + token_boost
                            } else if (doc_token_hits >= 2 && *base_score >= 0.80)
                                || (ce_prob >= 0.04 && doc_token_hits > 0 && *base_score >= 0.74)
                            {
                                let base_clamped = base_score.clamp(0.0, 1.0);
                                let token_boost = 0.14 + (doc_token_hits.min(3) as f32) * 0.05;
                                ce_prob * 0.45 + base_clamped * 0.62 + token_boost
                            } else if ce_prob >= 0.20 && *base_score >= 0.76 {
                                (ce_prob * 0.55 + base_score.clamp(0.0, 1.0) * 0.72).min(0.95)
                            } else {
                                ce_prob
                            };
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
                .map(|(prob, item)| (prob.min(1.0), item))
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
        let task_keywords = extract_meaningful_keywords(task);

        if task_keywords.is_empty() {
            return Vec::new();
        }
        let is_non_ascii = query_contains_non_ascii_alpha(task);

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
                let mut matched_keywords: usize = 0;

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
                    let mut kw_name_matched = false;
                    if name_lower == *kw {
                        bonus += 0.4;
                        has_name_match = true;
                        kw_name_matched = true;
                    } else if name_lower.split(['-', '_']).any(|seg| seg == kw) {
                        bonus += 0.3;
                        has_name_match = true;
                        kw_name_matched = true;
                    } else if kw.len() >= 5 && name_lower.contains(kw) {
                        bonus += 0.2;
                        has_name_match = true;
                        kw_name_matched = true;
                    }

                    let mut kw_field_bonus = 0.0f32;
                    let mut kw_semantic_matched = false;
                    if matches_field(&actions_lower, kw) {
                        kw_field_bonus = kw_field_bonus.max(0.35);
                        has_action_or_intent_match = true;
                        kw_semantic_matched = true;
                    }
                    if matches_field(&triggers_lower, kw) {
                        kw_field_bonus = kw_field_bonus.max(0.25);
                        has_action_or_intent_match = true;
                        kw_semantic_matched = true;
                    }
                    if matches_field(&intent_lower, kw) {
                        kw_field_bonus = kw_field_bonus.max(0.25);
                        has_action_or_intent_match = true;
                        kw_semantic_matched = true;
                    }
                    if matches_field(&keywords_lower, kw) {
                        kw_field_bonus = kw_field_bonus.max(0.15);
                        kw_semantic_matched = true;
                    }
                    if matches_field(&rules_lower, kw) || matches_field(&desc_lower, kw) {
                        kw_field_bonus = kw_field_bonus.max(0.1);
                        kw_semantic_matched = true;
                    }
                    bonus += kw_field_bonus;
                    if kw_name_matched || kw_semantic_matched {
                        matched_keywords += 1;
                    }
                    if kw.len() >= 4 && content_lower.contains(kw) {
                        bonus += 0.02;
                    }
                }

                let base_clamped = base_score.clamp(0.0, 1.0);
                // Strict relevance: require a skill-name match or multi-keyword semantic coverage
                // on multi-term queries so one incidental word (e.g. "README") does not trigger
                // unrelated skills when ML models are unavailable.
                let has_sufficient_coverage = has_name_match
                    || (has_action_or_intent_match
                        && (is_non_ascii || task_keywords.len() < 2 || matched_keywords >= 2));
                if has_sufficient_coverage && (base_clamped + bonus >= 0.70) {
                    Some((base_clamped + bonus, i))
                } else {
                    None
                }
            })
            .collect();

        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        scored
            .into_iter()
            .take(limit)
            .map(|(score, i)| (score.min(1.0), candidates[i].1.clone()))
            .collect()
    }
}

#[cfg(test)]
#[path = "llm_selector_tests.rs"]
mod tests;
