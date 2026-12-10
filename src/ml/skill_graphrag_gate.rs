use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use crate::catalog::language_detector::contains_word;
use crate::catalog::store::SkillItem;
use crate::context::db::{CodeGraphDb, cosine_similarity};
use crate::ml::embeddings::cache::{
    lookup_cached_skill_vectors_by_name, lookup_passage_vectors, try_cached_model,
};

const UNIVERSAL_KEYWORDS: &[&str] = &[
    "workflow", "guidance", "agent", "flow", "test", "review", "git", "cost", "media", "doc",
];

fn resolve_candidate_skill_vectors(
    candidates: &[(f32, SkillItem)],
    precomputed_skill_vectors: Option<&HashMap<String, Vec<f32>>>,
) -> Vec<Option<Vec<f32>>> {
    let mut resolved: Vec<Option<Vec<f32>>> = candidates
        .iter()
        .map(|(_, skill)| {
            precomputed_skill_vectors
                .and_then(|map| map.get(&skill.name).cloned())
        })
        .collect();

    if resolved.iter().all(Option::is_some) {
        return resolved;
    }

    let missing_items: Vec<SkillItem> = candidates
        .iter()
        .zip(resolved.iter())
        .filter_map(|((_, skill), vec_opt)| if vec_opt.is_none() { Some(skill.clone()) } else { None })
        .collect();

    if let Some(exact) = lookup_passage_vectors(&missing_items) {
        let mut exact_iter = exact.iter();
        for slot in &mut resolved {
            if slot.is_none() {
                *slot = exact_iter.next().cloned();
            }
        }
        return resolved;
    }

    let cached_by_name = lookup_cached_skill_vectors_by_name(&missing_items);
    for (i, (_, skill)) in candidates.iter().enumerate() {
        if resolved[i].is_none() {
            resolved[i] = cached_by_name.get(&skill.name).cloned();
        }
    }

    // Only embed remaining missing skills on-the-fly for direct callers (not Stage 1.5),
    // and never mutate PASSAGE_CACHE or overwrite GPU_SKILL_MATRIX for small slices.
    if precomputed_skill_vectors.is_none()
        && resolved.iter().any(Option::is_none)
        && let Some(model) = try_cached_model()
    {
        for (i, (_, skill)) in candidates.iter().enumerate() {
            if resolved[i].is_none() {
                resolved[i] = model
                    .embed_text(&skill.to_search_passage(), Some("passage"))
                    .ok();
            }
        }
    }

    resolved
}

/// Stage 1.5 Context Gating: Refines Stage 1 skill candidates by Max-Pooling against
/// Top-K symbol & chunk vectors from GraphRAG context.
#[allow(dead_code)]
pub fn apply_graphrag_context_gating(
    proj_path: &Path,
    query: &str,
    candidates: Vec<(f32, SkillItem)>,
    limit: usize,
) -> Vec<(f32, SkillItem)> {
    apply_graphrag_context_gating_with_vectors(proj_path, query, candidates, limit, None, None)
}

pub fn apply_graphrag_context_gating_with_vectors(
    proj_path: &Path,
    query: &str,
    candidates: Vec<(f32, SkillItem)>,
    limit: usize,
    precomputed_query_vec: Option<&[f32]>,
    precomputed_skill_vectors: Option<&HashMap<String, Vec<f32>>>,
) -> Vec<(f32, SkillItem)> {
    if candidates.is_empty() {
        return candidates;
    }

    let q_lower = query.to_lowercase();
    let words: Vec<&str> = q_lower.split_whitespace().collect();

    // Graceful Bypass: universal meta tasks bypass codebase context gating
    let is_universal_query = words.iter().any(|w| UNIVERSAL_KEYWORDS.contains(w));
    if is_universal_query {
        return candidates.into_iter().take(limit).collect();
    }

    // Graceful Bypass: if no code graph database exists, preserve candidates
    let db = match CodeGraphDb::open_for_project(proj_path) {
        Ok(db) => db,
        Err(_) => return candidates.into_iter().take(limit).collect(),
    };

    let qv: Cow<'_, [f32]> = match precomputed_query_vec {
        Some(vec) => Cow::Borrowed(vec),
        None => {
            // Graceful Bypass: if embedding model not warmed up, preserve candidates
            let model = match try_cached_model() {
                Some(m) => m,
                None => return candidates.into_iter().take(limit).collect(),
            };
            match model.embed_text(query, Some("query")) {
                Ok(v) => Cow::Owned(v),
                Err(_) => return candidates.into_iter().take(limit).collect(),
            }
        }
    };

    let skill_model_id = try_cached_model()
        .map(|m| m.model_id().to_string())
        .unwrap_or_else(|| crate::ml::embeddings::model::DEFAULT_EMBEDDING_MODEL_ID.to_string());

    // Retrieve Top-K context vectors from GraphRAG matching the active skill embedding model
    let context_vectors = match db.fetch_top_context_vectors_for_model(&qv, 10, Some(&skill_model_id)) {
        Ok(cv) if !cv.is_empty() => cv,
        _ => return candidates.into_iter().take(limit).collect(),
    };

    let c_vecs = resolve_candidate_skill_vectors(&candidates, precomputed_skill_vectors);
    if c_vecs.iter().all(Option::is_none) {
        return candidates.into_iter().take(limit).collect();
    }

    let mut scored_candidates: Vec<(f32, SkillItem)> = Vec::new();
    for (i, (base_score, skill)) in candidates.into_iter().enumerate() {
        let skill_vec = match c_vecs.get(i).and_then(|v| v.as_ref()) {
            Some(v) => v,
            None => {
                scored_candidates.push((base_score, skill));
                continue;
            }
        };

        let name_lower = skill.name.to_lowercase();
        let is_directly_mentioned = contains_word(&q_lower, &name_lower);
        let has_explicit_name_token = name_lower.split(|c: char| !c.is_alphanumeric()).any(|seg| {
            seg.len() >= 3
                && !crate::ml::is_generic_skill_stopword(seg)
                && contains_word(&q_lower, seg)
        });
        let is_universal_skill = UNIVERSAL_KEYWORDS.iter().any(|k| contains_word(&name_lower, k));

        // Max-Pooling: best similarity match against any top context vector
        let max_sim = context_vectors
            .iter()
            .map(|cv| cosine_similarity(skill_vec, cv))
            .fold(0.0f32, f32::max);

        let mut adjusted_score = base_score.clamp(0.0, 1.0);

        if max_sim >= 0.72 {
            // Soft-gating bonus for strong contextual resonance calibrated for Arctic embeddings
            let resonance = ((max_sim - 0.72) / 0.28).clamp(0.0, 1.0);
            adjusted_score = (adjusted_score + 0.10 * resonance).min(1.0);
        } else if max_sim < 0.55
            && !is_directly_mentioned
            && !has_explicit_name_token
            && !is_universal_skill
        {
            // Soft-gating penalty for low contextual relevance without dropping skills below CE rescue
            let penalty = 0.85 + 0.15 * (max_sim / 0.55).clamp(0.0, 1.0);
            adjusted_score *= penalty;
        }

        // Cutoff irrelevant candidates falling below floor threshold
        if adjusted_score < 0.15 && !is_directly_mentioned {
            continue;
        }

        scored_candidates.push((adjusted_score, skill));
    }

    scored_candidates.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored_candidates.into_iter().take(limit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::store::{SkillItem, SkillSource};

    fn make_test_skill(name: &str, content: &str) -> SkillItem {
        SkillItem {
            name: name.to_string(),
            relative_path: format!("{}/SKILL.md", name),
            source: SkillSource::Embedded,
            content: content.to_string(),
        }
    }

    #[test]
    fn test_bypass_on_universal_query() {
        let skills = vec![
            (1.0, make_test_skill("git-commit", "Git commit helper")),
            (0.8, make_test_skill("rust-helper", "Rust coding")),
        ];
        let res = apply_graphrag_context_gating(
            Path::new("/nonexistent"),
            "please git commit my changes",
            skills.clone(),
            5,
        );
        assert_eq!(res.len(), 2);
        assert_eq!(res[0].1.name, "git-commit");
    }

    #[test]
    fn test_bypass_on_missing_db() {
        let skills = vec![(0.9, make_test_skill("react-ui", "React components"))];
        let res = apply_graphrag_context_gating(
            Path::new("/path/that/does/not/exist"),
            "create react button",
            skills.clone(),
            5,
        );
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].0, 0.9);
    }

    #[test]
    fn test_resolve_candidate_skill_vectors_uses_precomputed_map_without_cache_mutation() {
        let s1 = make_test_skill("alpha-skill", "Alpha content");
        let s2 = make_test_skill("beta-skill", "Beta content");
        let candidates = vec![(0.9, s1), (0.7, s2)];

        let mut precomputed = HashMap::new();
        precomputed.insert("alpha-skill".to_string(), vec![1.0, 0.0, 0.0]);
        precomputed.insert("beta-skill".to_string(), vec![0.0, 1.0, 0.0]);

        let resolved = resolve_candidate_skill_vectors(&candidates, Some(&precomputed));
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].as_deref(), Some(&[1.0, 0.0, 0.0][..]));
        assert_eq!(resolved[1].as_deref(), Some(&[0.0, 1.0, 0.0][..]));

        let temp_missing = std::env::temp_dir().join(format!(
            "ag_gate_missing_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let qv = vec![1.0, 0.0, 0.0];
        let gated = apply_graphrag_context_gating_with_vectors(
            &temp_missing,
            "implement alpha feature",
            candidates,
            5,
            Some(&qv),
            Some(&precomputed),
        );
        assert_eq!(gated.len(), 2);
        assert_eq!(gated[0].1.name, "alpha-skill");
    }
}
