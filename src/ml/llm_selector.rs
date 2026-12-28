use std::collections::HashMap;
use crate::catalog::language_detector::{contains_word, contains_word_prefix};
use crate::catalog::store::SkillItem;
use rayon::prelude::*;
pub use super::cross_encoder::cached_cross_encoder;

const MAX_CROSS_ENCODER_CANDIDATES: usize = 20;
const CROSS_ENCODER_BATCH_SIZE: usize = 8;
pub(crate) const MIN_CE_PROBABILITY: f32 = 0.25;
pub(crate) const RESCUE_MIN_RAW_COSINE: f32 = 0.62;
pub(crate) const RESCUE_MIN_CE_PROBABILITY: f32 = 0.12;
pub(crate) const SKILL_NEG_SHIFT_FLOOR_LOGIT: f32 = -4.5;
pub(crate) const SKILL_NEG_SHIFT_MIN_MEDIAN_GAP: f32 = 3.5;
pub(crate) const SKILL_NEG_SHIFT_MIN_COSINE: f32 = 0.50;

/// Computes a guarded negative-regime logit shift for skill cross-encoder reranking.
/// Leaves non-negative queries untouched (`0.0`) and preserves abstention on irrelevant
/// maintenance queries by requiring floor logit, median separation, and minimum cosine.
pub(crate) fn compute_skill_rerank_logit_shift(logits: &[f32], raw_cosines: &[f32]) -> f32 {
    if logits.len() != raw_cosines.len() || logits.len() < 3 {
        return 0.0;
    }
    let mut finite_logits = Vec::with_capacity(logits.len());
    let mut best: Option<(f32, f32)> = None;
    for (&logit, &cos) in logits.iter().zip(raw_cosines.iter()) {
        if !logit.is_finite() {
            continue;
        }
        finite_logits.push(logit);
        best = match best {
            None => Some((logit, cos)),
            Some((bl, _)) if logit > bl => Some((logit, cos)),
            Some((bl, bc))
                if logit == bl && cos.is_finite() && (!bc.is_finite() || cos > bc) =>
            {
                Some((logit, cos))
            }
            other => other,
        };
    }
    if finite_logits.len() < 3 {
        return 0.0;
    }
    let Some((best_logit, best_cosine)) = best else {
        return 0.0;
    };
    if best_logit >= 0.0
        || best_logit < SKILL_NEG_SHIFT_FLOOR_LOGIT
        || !best_cosine.is_finite()
        || best_cosine < SKILL_NEG_SHIFT_MIN_COSINE
    {
        return 0.0;
    }
    finite_logits.sort_by(f32::total_cmp);
    let median = finite_logits[finite_logits.len() / 2];
    if (best_logit - median) >= SKILL_NEG_SHIFT_MIN_MEDIAN_GAP {
        best_logit
    } else {
        0.0
    }
}

/// Calibrated blend shared by local `LLMSelector` and remote ML Worker.
/// Accepts candidates with `ce_prob >= MIN_CE_PROBABILITY`, or rescues strong
/// vector matches (`raw_cosine >= RESCUE_MIN_RAW_COSINE && ce_prob >= RESCUE_MIN_CE_PROBABILITY`).
pub(crate) fn blend_ce_and_cosine(ce_prob: f32, raw_cosine: f32) -> Option<f32> {
    if !ce_prob.is_finite() {
        return None;
    }
    let cos_finite = raw_cosine.is_finite();
    let cos = if cos_finite {
        raw_cosine.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rescued = cos_finite && cos >= RESCUE_MIN_RAW_COSINE && ce_prob >= RESCUE_MIN_CE_PROBABILITY;
    if ce_prob < MIN_CE_PROBABILITY && !rescued {
        return None;
    }
    Some((0.7 * ce_prob + 0.3 * cos).min(1.0))
}

pub(crate) fn calibrate_keyword_score(raw: f32) -> f32 {
    if !raw.is_finite() {
        return 0.0;
    }
    if raw <= 0.70 {
        return raw.max(0.0);
    }
    // Smooth saturation keeps strong keyword-fallback hits ranked cleanly inside (0.70, 0.98).
    0.70 + 0.28 * (1.0 - (-(raw - 0.70) * 1.1).exp())
}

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
        self.rerank_with_raw_scores(task, candidates, profile, limit, None)
    }

    pub fn rerank_with_raw_scores(
        &self,
        task: &str,
        candidates: Vec<(f32, SkillItem)>,
        profile: &crate::catalog::language_detector::ProjectLanguageProfile,
        limit: usize,
        raw_scores: Option<&HashMap<String, f32>>,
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
                let mut scored_pairs: Vec<(usize, f32)> =
                    Vec::with_capacity(bounded_candidates.len());
                for (chunk_idx, (cand_chunk, passage_chunk)) in bounded_candidates
                    .chunks(CROSS_ENCODER_BATCH_SIZE)
                    .zip(passages.chunks(CROSS_ENCODER_BATCH_SIZE))
                    .enumerate()
                {
                    let base_offset = chunk_idx * CROSS_ENCODER_BATCH_SIZE;
                    let passage_refs: Vec<&str> =
                        passage_chunk.iter().map(|s| s.as_str()).collect();
                    if let Ok(logits) = ce.score_batch(task, &passage_refs) {
                        for (local_idx, logit) in logits.into_iter().enumerate() {
                            if local_idx < cand_chunk.len() {
                                scored_pairs.push((base_offset + local_idx, logit));
                            }
                        }
                    }
                }
                let batch_logits: Vec<f32> = scored_pairs.iter().map(|(_, l)| *l).collect();
                let batch_cosines: Vec<f32> = scored_pairs
                    .iter()
                    .map(|(cand_idx, _)| {
                        let (base_score, skill) = &bounded_candidates[*cand_idx];
                        raw_scores
                            .and_then(|m| m.get(&skill.name).copied())
                            .unwrap_or(*base_score)
                    })
                    .collect();
                let logit_shift = compute_skill_rerank_logit_shift(&batch_logits, &batch_cosines);

                let mut results = Vec::with_capacity(scored_pairs.len());
                for ((cand_idx, logit), raw_cosine) in
                    scored_pairs.into_iter().zip(batch_cosines)
                {
                    let (_, skill) = &bounded_candidates[cand_idx];
                    let ce_prob = 1.0 / (1.0 + (-(logit - logit_shift)).exp());
                    let name_lower = skill.name.to_lowercase();
                    let is_exact_mention = contains_word(&task_lower, &name_lower)
                        && !super::is_generic_skill_stopword(&name_lower);
                    if is_exact_mention {
                        results.push(((ce_prob + 0.5).clamp(0.65, 1.0), skill.clone()));
                        continue;
                    }
                    if let Some(prob) = blend_ce_and_cosine(ce_prob, raw_cosine) {
                        results.push((prob, skill.clone()));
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
            scored.par_sort_by(|a, b| b.0.total_cmp(&a.0));

            // Relevance threshold cutoff (>= 0.65 probability)
            let filtered: Vec<(f32, SkillItem)> = scored
                .into_iter()
                .filter(|(prob, _)| *prob >= 0.65)
                .take(limit)
                .map(|(prob, item)| (prob.clamp(0.0, 1.0), item))
                .collect();
            if !filtered.is_empty() {
                return filtered;
            }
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
                let doc = skill.get_semantic_doc();
                let sf = doc.search_fields();
                let content_lower = skill.content.to_lowercase();
                let mut bonus = 0.0f32;
                let mut has_action_or_intent_match = false;
                let mut has_name_match = false;
                let mut matched_keywords: usize = 0;

                let matches_field = |field: &str, kw: &str| -> bool {
                    if field.is_empty() {
                        return false;
                    }
                    if kw.len() >= 5 {
                        contains_word_prefix(field, kw)
                    } else {
                        contains_word(field, kw)
                    }
                };

                for kw in &task_keywords {
                    let mut kw_name_matched = false;
                    if sf.name_lower == *kw {
                        bonus += 0.4;
                        has_name_match = true;
                        kw_name_matched = true;
                    } else if sf.name_lower.split(['-', '_']).any(|seg| seg == kw) {
                        bonus += 0.3;
                        has_name_match = true;
                        kw_name_matched = true;
                    } else if kw.len() >= 5 && contains_word_prefix(&sf.name_lower, kw) {
                        bonus += 0.2;
                        has_name_match = true;
                        kw_name_matched = true;
                    }

                    let mut kw_field_bonus = 0.0f32;
                    let mut kw_semantic_matched = false;
                    if matches_field(&sf.actions_lower, kw) {
                        kw_field_bonus = kw_field_bonus.max(0.35);
                        has_action_or_intent_match = true;
                        kw_semantic_matched = true;
                    }
                    if matches_field(&sf.triggers_lower, kw) {
                        kw_field_bonus = kw_field_bonus.max(0.25);
                        has_action_or_intent_match = true;
                        kw_semantic_matched = true;
                    }
                    if matches_field(&sf.intent_lower, kw) {
                        kw_field_bonus = kw_field_bonus.max(0.25);
                        has_action_or_intent_match = true;
                        kw_semantic_matched = true;
                    }
                    if matches_field(&sf.keywords_lower, kw) {
                        kw_field_bonus = kw_field_bonus.max(0.15);
                        kw_semantic_matched = true;
                    }
                    if matches_field(&sf.rules_lower, kw) || matches_field(&sf.description_lower, kw) {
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

        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        scored
            .into_iter()
            .take(limit)
            .map(|(score, i)| (calibrate_keyword_score(score), candidates[i].1.clone()))
            .collect()
    }
}

#[cfg(test)]
#[path = "llm_selector_tests.rs"]
mod tests;
