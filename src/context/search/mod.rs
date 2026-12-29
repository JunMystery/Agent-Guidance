//! Search intelligence engine: Intent Gating, Dynamic IDF down-weighting, and Role Penalties.

pub mod idf;
pub mod intent;
pub mod scorer;
pub mod token_expand;

pub use idf::{
    analyze_query_terms, compute_query_downweight_factor,
};
pub use intent::{
    classify_intent, SearchIntent,
};
pub use scorer::{calculate_hit_score, sort_and_dedup_results, RankedResult};
pub use token_expand::{analyze_query_tokens, strip_conversational_words};

use std::collections::{HashMap, HashSet};

use crate::context::db::CodeGraphDb;

const RRF_K: f64 = 60.0;

struct RrfEntry {
    hit: RankedResult,
    rrf_sum: f64,
    has_fts: bool,
    has_vector: bool,
    has_symbol_name: bool,
}

#[derive(Debug, Clone)]
pub struct SearchExecutionResult {
    pub results: Vec<RankedResult>,
    pub intent: SearchIntent,
    pub source: &'static str,
    pub top_raw_vector_score: Option<f32>,
}

fn find_fusion_key(
    fused: &HashMap<(String, usize), RrfEntry>,
    hit: &RankedResult,
    is_symbol: bool,
) -> (String, usize) {
    let exact = (hit.path.clone(), hit.line);
    if fused.contains_key(&exact) {
        return exact;
    }
    let hit_end = hit.end_line.unwrap_or(hit.line);
    // Only merge across symbol <-> chunk boundaries so distinct sibling methods never collapse.
    fused
        .iter()
        .find(|((path, line), entry)| {
            if path != &hit.path || entry.has_symbol_name == is_symbol {
                return false;
            }
            let entry_end = entry.hit.end_line.unwrap_or(*line);
            hit.line <= entry_end && *line <= hit_end
        })
        .map(|(k, _)| k.clone())
        .unwrap_or(exact)
}

#[allow(clippy::too_many_arguments)]
fn accumulate_rrf_hit(
    fused: &mut HashMap<(String, usize), RrfEntry>,
    seen_in_channel: &mut HashSet<(String, usize)>,
    hit: RankedResult,
    rank: usize,
    boost: f64,
    is_fts: bool,
    is_vector: bool,
    is_symbol: bool,
) {
    let key = find_fusion_key(fused, &hit, is_symbol);
    if !seen_in_channel.insert(key.clone()) {
        return;
    }
    let rank_as_f64 = (rank + 1) as f64;
    let rrf_score = (1.0 / (RRF_K + rank_as_f64)) * boost;

    match fused.get_mut(&key) {
        Some(entry) => {
            entry.rrf_sum += rrf_score;
            entry.has_fts |= is_fts;
            entry.has_vector |= is_vector;
            if is_symbol && !entry.has_symbol_name {
                entry.hit.name = hit.name;
                entry.hit.line = hit.line;
                entry.hit.end_line = hit.end_line.or(entry.hit.end_line);
                entry.has_symbol_name = true;
            }
            if entry.hit.end_line.is_none() && hit.end_line.is_some() {
                entry.hit.end_line = hit.end_line;
            }
            if entry.hit.snippet.is_none() && hit.snippet.is_some() {
                entry.hit.snippet = hit.snippet;
            }
            if entry.has_fts && entry.has_vector {
                entry.hit.source = "hybrid_rrf";
            } else if is_vector && !entry.has_fts {
                entry.hit.source = hit.source;
            }
        }
        None => {
            fused.insert(
                key,
                RrfEntry {
                    hit,
                    rrf_sum: rrf_score,
                    has_fts: is_fts,
                    has_vector: is_vector,
                    has_symbol_name: is_symbol,
                },
            );
        }
    }
}

#[cfg(test)]
pub fn execute_ranked_search<F>(
    db: &CodeGraphDb,
    query: &str,
    intent_override: Option<&str>,
    limit: usize,
    embed_fn: F,
) -> SearchExecutionResult
where
    F: Fn(&str) -> Option<Vec<f32>>,
{
    execute_ranked_search_for_model(db, query, intent_override, limit, None, embed_fn)
}

pub fn execute_ranked_search_for_model<F>(
    db: &CodeGraphDb,
    query: &str,
    intent_override: Option<&str>,
    limit: usize,
    model_version: Option<&str>,
    embed_fn: F,
) -> SearchExecutionResult
where
    F: Fn(&str) -> Option<Vec<f32>>,
{
    let intent = match intent_override {
        Some(opt) if !opt.is_empty() && opt != "auto" => SearchIntent::from_str_opt(Some(opt)),
        _ => classify_intent(query),
    };

    let term_weights = analyze_query_terms(&db.conn, query);
    let ubiquitous_factor = compute_query_downweight_factor(&term_weights);
    let mut direct_hits = Vec::new();
    let mut primary_source = "symbol_fts";

    // 0. File Path Search (Layer 1: Exact / Basename / Substring path matches)
    if let Ok(files) = db.search_files(query, 3)
        && !files.is_empty()
    {
        primary_source = "file_match";
        for f in files {
            let score = calculate_hit_score(&f.path, 2.50, query, intent, ubiquitous_factor);
            let snippet = (!f.top_symbols.is_empty())
                .then(|| format!("outline: [{}]", f.top_symbols.join(", ")));
            direct_hits.push(RankedResult {
                path: f.path.clone(),
                name: f.path,
                line: 1,
                end_line: None,
                score,
                source: "file_match",
                snippet,
            });
        }
    }

    // 1. Alias cache lookup (Instant, highest confidence for non-code queries)
    let is_code_query = query.chars().any(|c| {
        matches!(
            c,
            '@' | '('
                | ')'
                | '{'
                | '}'
                | '['
                | ']'
                | ';'
                | ':'
                | '<'
                | '>'
                | '='
                | '/'
                | '\\'
                | '"'
                | '\''
                | '`'
                | '.'
        )
    }) || query.contains("::")
        || query.contains("->");

    if !is_code_query
        && let Ok(aliases) = db.lookup_aliases(query, limit)
        && !aliases.is_empty()
    {
        let hits: Vec<RankedResult> = aliases
            .into_iter()
            .map(|a| {
                let score = calculate_hit_score(
                    &a.resolved_path,
                    a.confidence * 2.0,
                    query,
                    intent,
                    ubiquitous_factor,
                );
                RankedResult {
                    path: a.resolved_path,
                    name: a.resolved_symbol.unwrap_or_else(|| "—".to_string()),
                    line: a.resolved_line.unwrap_or(1),
                    end_line: None,
                    score,
                    source: "alias_cache",
                    snippet: None,
                }
            })
            .collect();

        let sorted = sort_and_dedup_results(hits, limit);
        if sorted.len() >= limit && intent != SearchIntent::Logic {
            return SearchExecutionResult {
                results: sorted,
                intent,
                source: "alias_cache",
                top_raw_vector_score: None,
            };
        } else if !sorted.is_empty() {
            primary_source = "alias_cache";
            direct_hits.extend(sorted);
        }
    }

    // 2. Symbols FTS with Token Expansion (Layer 2: BM25 ranking + Qualifier + Case variants)
    let expansion = analyze_query_tokens(query);
    let mut search_tokens = vec![query.to_string()];
    if !expansion.symbol_name.is_empty() && expansion.symbol_name != query {
        search_tokens.push(expansion.symbol_name.clone());
    }
    for variant in &expansion.case_variants {
        if !search_tokens.contains(variant) {
            search_tokens.push(variant.clone());
        }
    }

    let mut sym_hits = Vec::new();
    let mut sym_is_relaxed = false;
    for token in &search_tokens {
        if let Ok(syms) = db.search_symbols(token, limit * 2)
            && !syms.is_empty()
        {
            sym_hits = syms;
            break;
        }
    }

    if sym_hits.is_empty() {
        let stripped = strip_conversational_words(query);
        if !stripped.is_empty()
            && stripped != query
            && let Ok(syms) = db.search_symbols(&stripped, limit * 2)
        {
            sym_hits = syms;
        }
    }

    if sym_hits.is_empty()
        && let Ok(syms) = db.search_symbols_relaxed(query, limit * 2)
        && !syms.is_empty()
    {
        sym_hits = syms;
        sym_is_relaxed = true;
    }

    let mut max_lexical_score = direct_hits.iter().map(|r| r.score).fold(0.0, f64::max);
    let mut fused: HashMap<(String, usize), RrfEntry> = HashMap::new();

    if !sym_hits.is_empty() {
        if direct_hits.is_empty() {
            primary_source = "symbol_fts";
        }
        let relaxed_factor = if sym_is_relaxed { 0.75 } else { 1.0 };
        let mut seen = HashSet::new();
        for (idx, (path, name, line)) in sym_hits.iter().enumerate() {
            let mut qualifier_boost = 1.0;
            if let Some(ref q) = expansion.qualifier
                && (path.contains(q) || name.starts_with(q))
            {
                qualifier_boost = 1.35;
            }
            let effective_boost = qualifier_boost * relaxed_factor;
            let legacy_raw = (1.0 / (1.0 + idx as f64 * 0.1)) * effective_boost;
            max_lexical_score = max_lexical_score.max(calculate_hit_score(
                path,
                legacy_raw,
                query,
                intent,
                ubiquitous_factor,
            ));

            accumulate_rrf_hit(
                &mut fused,
                &mut seen,
                RankedResult {
                    path: path.clone(),
                    name: name.clone(),
                    line: *line,
                    end_line: None,
                    score: 0.0,
                    source: "symbol_fts",
                    snippet: None,
                },
                idx,
                effective_boost * 1.3,
                true,
                false,
                true,
            );
        }
    }

    // 3. Content FTS5 with BM25 ranking
    let pre_content_count = direct_hits.len() + sym_hits.len();
    let should_content_fts = pre_content_count == 0
        || (!is_code_query && sym_hits.len() < limit)
        || (sym_hits.is_empty() && direct_hits.len() < limit);

    let mut content_hits_count = 0;
    if should_content_fts {
        let mut content_is_relaxed = false;
        let content_res = db
            .search_content_fts(query, limit * 2)
            .or_else(|_| Ok(Vec::new()))
            .and_then(|res| {
                if !res.is_empty() {
                    return Ok(res);
                }
                let stripped = strip_conversational_words(query);
                if !stripped.is_empty()
                    && stripped != query
                    && let Ok(stripped_res) = db.search_content_fts(&stripped, limit * 2)
                    && !stripped_res.is_empty()
                {
                    return Ok(stripped_res);
                }
                content_is_relaxed = true;
                db.search_content_fts_relaxed(query, limit * 2)
            });

        if let Ok(content_hits) = content_res {
            content_hits_count = content_hits.len();
            if !content_hits.is_empty() {
                if direct_hits.is_empty() && sym_hits.is_empty() {
                    primary_source = "content_fts";
                }
                let content_boost = if content_is_relaxed { 0.75 } else { 1.0 };
                let mut seen = HashSet::new();
                for (idx, (path, start, end, snip)) in content_hits.into_iter().enumerate() {
                    let legacy_raw = (0.9 / (1.0 + idx as f64 * 0.1)) * content_boost;
                    max_lexical_score = max_lexical_score.max(calculate_hit_score(
                        &path,
                        legacy_raw,
                        query,
                        intent,
                        ubiquitous_factor,
                    ));

                    accumulate_rrf_hit(
                        &mut fused,
                        &mut seen,
                        RankedResult {
                            path,
                            name: format!("L{}-{}", start, end),
                            line: start,
                            end_line: Some(end),
                            score: 0.0,
                            source: "content_fts",
                            snippet: Some(snip),
                        },
                        idx,
                        content_boost * 0.9,
                        true,
                        false,
                        false,
                    );
                }
            }
        }
    }

    // 4. Hybrid Neural Vector Search (Layer 3: Always runs alongside FTS5 for NL queries;
    //    exact/punctuation code queries bypass vector scan when strong lexical/file hits suffice)
    let total_lexical_hits = direct_hits.len() + sym_hits.len() + content_hits_count;
    let should_vector_search =
        !is_code_query || total_lexical_hits < limit || max_lexical_score < 0.85;
    let mut top_raw_vector_score: Option<f32> = None;

    if should_vector_search && let Some(qv) = embed_fn(query) {
        let q_logged: String = query.chars().take(200).collect();
        crate::mcp::db::log_embed_query(&q_logged);
        let mut sym_vec_count = 0;
        if let Ok(vec_syms) = db.vector_search_symbols_for_model(&qv, limit * 2, 0.45, model_version) {
            sym_vec_count = vec_syms.len();
            if !vec_syms.is_empty() {
                if direct_hits.is_empty() && fused.is_empty() {
                    primary_source = "symbol_vector";
                }
                let mut seen = HashSet::new();
                for (idx, v) in vec_syms.into_iter().enumerate() {
                    top_raw_vector_score =
                        Some(top_raw_vector_score.map_or(v.score, |prev| prev.max(v.score)));
                    let snippet = v.signature.as_ref().map(|s| {
                        if let Some(ref p) = v.parent {
                            format!("{} in {}", s, p)
                        } else {
                            s.clone()
                        }
                    });
                    accumulate_rrf_hit(
                        &mut fused,
                        &mut seen,
                        RankedResult {
                            path: v.file_path,
                            name: v.name,
                            line: v.start_line,
                            end_line: v.end_line,
                            score: 0.0,
                            source: "symbol_vector",
                            snippet,
                        },
                        idx,
                        1.2,
                        false,
                        true,
                        true,
                    );
                }
            }
        }

        let chunk_threshold = if query.split_whitespace().count() > 8 {
            0.55
        } else {
            0.42
        };
        if (!is_code_query || (total_lexical_hits + sym_vec_count) < limit)
            && let Ok(chunks) = db.vector_search_chunks_for_model(&qv, limit * 2, chunk_threshold, model_version)
            && !chunks.is_empty()
        {
            if direct_hits.is_empty() && fused.is_empty() {
                primary_source = "content_vector";
            }
            let mut seen = HashSet::new();
            for (idx, c) in chunks.into_iter().enumerate() {
                top_raw_vector_score =
                    Some(top_raw_vector_score.map_or(c.score, |prev| prev.max(c.score)));
                let snip_preview: String = c.chunk_text.chars().take(120).collect();
                accumulate_rrf_hit(
                    &mut fused,
                    &mut seen,
                    RankedResult {
                        path: c.file_path,
                        name: format!("L{}-{}", c.start_line, c.end_line),
                        line: c.start_line,
                        end_line: Some(c.end_line),
                        score: 0.0,
                        source: "content_vector",
                        snippet: if snip_preview.is_empty() {
                            None
                        } else {
                            Some(snip_preview)
                        },
                    },
                    idx,
                    0.65,
                    false,
                    true,
                    false,
                );
            }
        }
    }

    let mut has_hybrid_corroboration = false;
    let mut candidate_hits = direct_hits;
    for (_, mut entry) in fused {
        if entry.has_fts && entry.has_vector {
            has_hybrid_corroboration = true;
        }
        let normalized_rrf = entry.rrf_sum * (RRF_K + 1.0);
        entry.hit.score = calculate_hit_score(
            &entry.hit.path,
            normalized_rrf,
            query,
            intent,
            ubiquitous_factor,
        );
        candidate_hits.push(entry.hit);
    }

    if has_hybrid_corroboration && primary_source != "file_match" && primary_source != "alias_cache" {
        primary_source = "hybrid_rrf";
    }

    let mut sorted = sort_and_dedup_results(candidate_hits, limit.max(20));

    if !is_code_query
        && primary_source != "file_match"
        && primary_source != "alias_cache"
        && sorted.len() >= 2
    {
        let top_n = sorted.len().min(20);
        let texts: Vec<String> = sorted[..top_n]
            .iter()
            .map(|r| {
                let raw = format!(
                    "{} {} {}",
                    r.path,
                    r.name,
                    r.snippet.as_deref().unwrap_or("")
                );
                raw.chars().take(512).collect()
            })
            .collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let logits_opt = if crate::config::is_remote_mode() {
            crate::client::default_client()
                .rerank(query, &refs)
                .map_err(|e| tracing::warn!("Remote rerank failed: {}", e))
                .ok()
                .filter(|s| s.len() == top_n)
        } else {
            crate::ml::cross_encoder::try_cached_cross_encoder().and_then(|ce| {
                let _permit = crate::ml::ml_queue().acquire();
                ce.score_batch(query, &refs).ok()
            })
        };
        if let Some(logits) = logits_opt
            && logits.len() == top_n
        {
            let logit_shift = compute_code_rerank_logit_shift(&logits);
            let max_rrf = sorted[..top_n]
                .iter()
                .map(|r| r.score)
                .fold(0.0_f64, f64::max)
                .max(1e-6);
            for (r, logit) in sorted[..top_n].iter_mut().zip(logits) {
                if logit.is_finite() {
                    let ce_prob = 1.0_f64 / (1.0_f64 + (-((logit as f64) - logit_shift)).exp());
                    let norm_rrf = (r.score / max_rrf).clamp(0.0, 1.0);
                    r.score = (0.65 * ce_prob + 0.35 * norm_rrf) * max_rrf;
                }
            }
            sorted[..top_n].sort_by(|a, b| b.score.total_cmp(&a.score));
        }
    }
    sorted.truncate(limit);

    SearchExecutionResult {
        results: sorted,
        intent,
        source: primary_source,
        top_raw_vector_score,
    }
}

/// Computes a negative-regime logit shift for code-search cross-encoder reranking.
/// Returns `0.0` when any finite logit is non-negative (leaving Int8 positive scores untouched)
/// or when logits are too flat (`spread < 1.0`), avoiding noise amplification.
pub(crate) fn compute_code_rerank_logit_shift(logits: &[f32]) -> f64 {
    let mut min_l = f64::INFINITY;
    let mut max_l = f64::NEG_INFINITY;
    let mut count = 0usize;
    for &l in logits {
        if l.is_finite() {
            let v = l as f64;
            if v < min_l {
                min_l = v;
            }
            if v > max_l {
                max_l = v;
            }
            count += 1;
        }
    }
    if count >= 2 && max_l < 0.0 && (max_l - min_l) >= 1.0 {
        max_l
    } else {
        0.0
    }
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
#[cfg(test)]
mod golden_eval_tests;
