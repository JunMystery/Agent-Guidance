use anyhow::{Context, Result};
use std::sync::Mutex;

static CATALOG_MUTATION_LOCK: Mutex<()> = Mutex::new(());
const MAX_EMBED_BATCH_ITEMS: usize = 256;
const MAX_RERANK_CANDIDATES: usize = 256;

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

use super::state::WorkerState;
use super::types::*;
use crate::catalog::slicing::slice_skill_markdown;
use crate::catalog::store::{SkillItem, SkillSource};
use crate::catalog::tombstone::load_tombstones;
use crate::ml::embeddings::binary_format::SkillRecord;
use crate::ml::embeddings::cache::cached_model;
use crate::ml::embeddings::compactor::{CompactionResult, delete_skills_and_compact};
use crate::ml::embeddings::compiler::{CompilationStats, compile_staging_to_binary};
use crate::optimizer::compressor::estimate_tokens;

pub(crate) fn build_worker_search_passage(skill: &SkillRecord) -> String {
    SkillItem {
        name: skill.name.clone(),
        relative_path: skill.relative_path.clone(),
        source: SkillSource::Embedded,
        content: skill.content.clone(),
    }
    .to_search_passage()
}

pub fn handle_health(state: &WorkerState) -> HealthResponse {
    let guard = state.catalog.read().ok();
    let total_skills = guard.as_ref().map(|g| g.skills.len()).unwrap_or(0);
    let total_sections = guard
        .as_ref()
        .map(|g| g.skills.iter().map(|s| s.content.matches("\n## ").count() + 1).sum())
        .unwrap_or(0);

    let ce = crate::ml::cross_encoder::try_cached_cross_encoder();
    let reranker_model = ce.as_ref().map(|c| c.model_id().to_string()).unwrap_or_default();
    let reranker_precision = ce.as_ref().map(|c| c.precision().to_string());

    let (model_loaded, engine, backend, embedding_model, embedding_precision) =
        if let Some(model) = crate::ml::embeddings::try_cached_model() {
            let eng = match model.backend {
                crate::ml::embeddings::backend::EmbeddingBackend::OnnxInt8(_) => {
                    format!("ort-{}", model.precision())
                }
                crate::ml::embeddings::backend::EmbeddingBackend::CandleBert(_) => {
                    "candle-bert".to_string()
                }
            };
            (
                true,
                eng,
                model.device_name().to_string(),
                model.model_id().to_string(),
                Some(model.precision().to_string()),
            )
        } else {
            (
                false,
                "keyword-fallback".to_string(),
                "none".to_string(),
                String::new(),
                None,
            )
        };

    HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        uptime_secs: state.start_time.elapsed().as_secs(),
        model_loaded,
        engine,
        backend,
        total_skills,
        total_sections,
        embedding_model,
        embedding_precision,
        reranker_model,
        reranker_precision,
    }
}

pub fn handle_engine_refresh() -> serde_json::Value {
    static WORKER_REFRESH_IN_FLIGHT: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    crate::ml::embeddings::cache::clear_passage_cache();
    if !WORKER_REFRESH_IN_FLIGHT.swap(true, std::sync::atomic::Ordering::SeqCst)
        && std::thread::Builder::new()
            .name("ag-worker-refresh".to_string())
            .spawn(|| {
                let _ = crate::ml::embeddings::cache::reload_cached_model();
                let _ = crate::ml::cross_encoder::reload_cached_cross_encoder();
                crate::ml::embeddings::cache::warmup_cache();
                WORKER_REFRESH_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
            })
            .is_err()
    {
        WORKER_REFRESH_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
    }
    serde_json::json!({
        "success": true,
        "status": "ok",
        "message": "Remote ML model reload and vector cache refresh scheduled in background"
    })
}

pub fn handle_stats(state: &WorkerState) -> SkillStats {
    let guard = state.catalog.read().ok();
    let total_skills = guard.as_ref().map(|g| g.skills.len()).unwrap_or(0);
    let total_sections = guard
        .as_ref()
        .map(|g| g.skills.iter().map(|s| s.content.matches("\n## ").count() + 1).sum())
        .unwrap_or(0);
    let vectors_dim = guard
        .as_ref()
        .and_then(|g| g.vectors.first())
        .map(|v| v.len())
        .unwrap_or(384);
    let (catalog_hash, last_reindex_at) = guard
        .as_ref()
        .map(|g| (g.catalog_hash.clone(), g.last_reindex_at))
        .unwrap_or_default();

    SkillStats {
        total_skills,
        total_sections,
        vectors_dim,
        catalog_hash,
        last_reindex_at,
        tombstones_count: load_tombstones().len(),
        token_savings_ratio: 0.81,
    }
}

pub fn handle_list(state: &WorkerState) -> Vec<SkillSummary> {
    let guard = match state.catalog.read() {
        Ok(g) => g,
        Err(_) => return Vec::new(),
    };
    guard
        .skills
        .iter()
        .map(|s| SkillSummary {
            name: s.name.clone(),
            sections: s.content.matches("\n## ").count() + 1,
            updated_at: guard.last_reindex_at,
        })
        .collect()
}

pub fn handle_search(state: &WorkerState, req: SearchRequest) -> Result<SearchResponse> {
    let model = cached_model().map_err(|e| anyhow::anyhow!("Model load error: {}", e))?;
    let query_vec = model.embed_text(&req.query, Some("query"))?;
    drop(model);

    let max_k = req.max_results.unwrap_or(5);
    let threshold = req.threshold.unwrap_or(0.20);
    let candidate_k = std::cmp::max(max_k * 3, 10);
    let hits = state.search_hybrid_top_k_with_raw(&req.query, &query_vec, candidate_k, threshold);

    struct OwnedCandidate {
        raw_score: f32,
        score: f32,
        name: String,
        excerpt: String,
        sections: usize,
    }

    let mut candidate_items = {
        let guard = state.catalog.read().map_err(|_| anyhow::anyhow!("Catalog poisoned"))?;
        let mut items = Vec::with_capacity(hits.len());
        for (idx, raw_score, score) in hits {
            if let Some(skill) = guard.skills.get(idx) {
                items.push(OwnedCandidate {
                    raw_score,
                    score,
                    name: skill.name.clone(),
                    excerpt: build_worker_search_passage(skill),
                    sections: skill.content.matches("\n## ").count() + 1,
                });
            }
        }
        items
    };

    // Stage 2: Batched Cross-Encoder Reranking (shared strict blend with local LLMSelector)
    if !candidate_items.is_empty()
        && let Ok(ce) = crate::ml::cross_encoder::cached_cross_encoder()
        && (ce.is_multilingual() || !crate::ml::llm_selector::query_contains_non_ascii_alpha(&req.query))
    {
        let excerpts: Vec<&str> = candidate_items.iter().map(|c| c.excerpt.as_str()).collect();
        let query_lower = req.query.to_lowercase();
        if let Ok(logits) = ce.score_batch(&req.query, &excerpts) {
            let raw_cosines: Vec<f32> = candidate_items.iter().map(|c| c.raw_score).collect();
            let logit_shift =
                crate::ml::llm_selector::compute_skill_rerank_logit_shift(&logits, &raw_cosines);
            let mut reranked = Vec::with_capacity(candidate_items.len());
            for (mut item, ce_logit) in candidate_items.into_iter().zip(logits) {
                let ce_prob = sigmoid(ce_logit - logit_shift);
                let name_lower = item.name.to_lowercase();
                let is_exact_mention =
                    crate::catalog::language_detector::contains_word(&query_lower, &name_lower)
                        && !crate::ml::is_generic_skill_stopword(&name_lower);
                if is_exact_mention {
                    item.score = (ce_prob + 0.5).clamp(0.65, 1.0);
                    reranked.push(item);
                } else if let Some(blended) =
                    crate::ml::llm_selector::blend_ce_and_cosine(ce_prob, item.raw_score)
                {
                    item.score = blended;
                    reranked.push(item);
                }
            }
            reranked.sort_by(|a, b| b.score.total_cmp(&a.score));
            candidate_items = reranked;
        }
    }

    let mut results = Vec::with_capacity(std::cmp::min(candidate_items.len(), max_k));
    for item in candidate_items.into_iter().take(max_k) {
        results.push(SkillHit {
            title: item.name.replace('-', " "),
            intent: format!("Skill for {}", item.name),
            name: item.name,
            score: item.score,
            sections: item.sections,
        });
    }
    let total_found = results.len();
    Ok(SearchResponse { results, total_found })
}

pub fn handle_slice(state: &WorkerState, req: SliceRequest) -> Result<SliceResponse> {
    let skill_content = {
        let guard = state.catalog.read().map_err(|_| anyhow::anyhow!("Catalog poisoned"))?;
        let idx = guard
            .name_to_idx
            .get(&req.skill.to_lowercase())
            .copied()
            .ok_or_else(|| anyhow::anyhow!("Skill not found: {}", req.skill))?;
        guard.skills.get(idx).context("Corrupt skill index")?.content.clone()
    };

    let original_token_count = estimate_tokens(&skill_content, false);
    let top_k = req.max_sections.unwrap_or(5);

    let sliced = if !req.task.trim().is_empty() {
        match slice_sections_neural(&skill_content, &req.task, top_k) {
            Ok(res) => res,
            Err(_) => slice_skill_markdown(&skill_content, &req.task, top_k),
        }
    } else {
        slice_skill_markdown(&skill_content, &req.task, top_k)
    };

    let token_count = estimate_tokens(&sliced, false);

    Ok(SliceResponse {
        skill: req.skill,
        content: sliced,
        token_count,
        original_token_count,
    })
}

fn slice_sections_neural(content: &str, task: &str, top_k: usize) -> Result<String> {
    let budget = crate::catalog::slicing::SLICE_TOKEN_BUDGET;
    let compressed_full = crate::optimizer::compressor::compress_markdown(content);
    if estimate_tokens(&compressed_full, false) <= budget {
        return Ok(compressed_full);
    }
    let sections = crate::catalog::slicing::split_markdown_into_sections(content);
    if sections.is_empty() {
        return Ok(crate::catalog::slicing::truncate_markdown_to_token_budget(
            &compressed_full,
            budget,
        ));
    }

    let model = cached_model().map_err(|e| anyhow::anyhow!("Model unavailable: {}", e))?;
    let query_vec = model.embed_text(task, Some("query"))?;
    let section_texts: Vec<&str> = sections.iter().map(|s| s.content.as_str()).collect();
    let sec_embeddings = model.embed_batch(&section_texts, Some("passage"), 16)?;

    let mut scored: Vec<(f32, &crate::catalog::slicing::MarkdownSection)> = Vec::with_capacity(sections.len());
    for (i, sec) in sections.iter().enumerate() {
        if let Some(s_vec) = sec_embeddings.get(i) {
            let sim = crate::ml::embeddings::device::dot_similarity(&query_vec, s_vec);
            scored.push((sim, sec));
        }
    }

    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut acc = Vec::new();
    let mut token_acc = 0;
    for (_score, s) in scored.into_iter().take(top_k.max(1)) {
        let comp = crate::optimizer::compressor::compress_markdown(&s.content);
        let toks = estimate_tokens(&comp, false);
        if acc.is_empty() && toks > budget {
            let capped = crate::catalog::slicing::truncate_markdown_to_token_budget(&comp, budget);
            acc.push(format!("#### {}\n{}", s.title, capped));
            break;
        }
        if !acc.is_empty() && token_acc + toks > budget {
            break;
        }
        token_acc += toks;
        acc.push(format!("#### {}\n{}", s.title, comp));
    }
    let sliced = acc.join("\n\n---\n\n");

    Ok(sliced)
}

fn reload_catalog_from_disk(state: &WorkerState) -> Result<()> {
    let new_state = WorkerState::load_from_disk()
        .context("Failed to reload catalog binaries after mutation")?;
    let g = new_state
        .catalog
        .read()
        .map_err(|_| anyhow::anyhow!("Reloaded catalog lock poisoned"))?;
    state.hot_swap(g.skills.clone(), g.vectors.clone(), g.catalog_hash.clone());
    Ok(())
}

pub fn handle_delete(state: &WorkerState, req: DeleteRequest) -> Result<CompactionResult> {
    let _mutation_guard = CATALOG_MUTATION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let purge = req.purge_staging.unwrap_or(true);
    let res = delete_skills_and_compact(&req.names, purge)?;
    if let Err(e) = reload_catalog_from_disk(state) {
        tracing::error!("Catalog reload failed after delete: {}", e);
        return Err(e);
    }
    Ok(res)
}

pub fn handle_reindex(state: &WorkerState, req: ReindexRequest) -> Result<CompilationStats> {
    let _mutation_guard = CATALOG_MUTATION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let force = req.force.unwrap_or(false);
    let stats = compile_staging_to_binary(force)?;
    if let Err(e) = reload_catalog_from_disk(state) {
        tracing::error!("Catalog reload failed after reindex: {}", e);
        return Err(e);
    }
    Ok(stats)
}

pub fn handle_embed(req: EmbedRequest) -> Result<EmbedResponse> {
    if req.texts.is_empty() {
        return Ok(EmbedResponse {
            embeddings: Vec::new(),
            model_id: String::new(),
        });
    }
    if req.texts.len() > MAX_EMBED_BATCH_ITEMS {
        anyhow::bail!("Embed batch size {} exceeds maximum of {}", req.texts.len(), MAX_EMBED_BATCH_ITEMS);
    }
    let model = cached_model().map_err(|e| anyhow::anyhow!("Model load error: {}", e))?;
    let model_id = model.model_id().to_string();
    let refs: Vec<&str> = req.texts.iter().map(|s| s.as_str()).collect();
    let prefix = req.prefix.as_deref().unwrap_or("passage");
    let embeddings = model.embed_batch(&refs, Some(prefix), 32)?;
    Ok(EmbedResponse { embeddings, model_id })
}

pub fn handle_rerank(req: RerankRequest) -> Result<RerankResponse> {
    if req.candidates.is_empty() {
        return Ok(RerankResponse {
            scores: Vec::new(),
            model_id: String::new(),
            skipped: false,
        });
    }
    if req.candidates.len() > MAX_RERANK_CANDIDATES {
        anyhow::bail!(
            "Rerank candidate count {} exceeds maximum of {}",
            req.candidates.len(),
            MAX_RERANK_CANDIDATES
        );
    }
    let ce = crate::ml::cross_encoder::cached_cross_encoder()
        .map_err(|e| anyhow::anyhow!("Cross-encoder load error: {}", e))?;
    let model_id = ce.model_id().to_string();
    if !ce.is_multilingual() && crate::ml::llm_selector::query_contains_non_ascii_alpha(&req.query) {
        return Ok(RerankResponse {
            scores: Vec::new(),
            model_id,
            skipped: true,
        });
    }
    let refs: Vec<&str> = req.candidates.iter().map(|s| s.as_str()).collect();
    let scores = ce.score_batch(&req.query, &refs)?;
    Ok(RerankResponse {
        scores,
        model_id,
        skipped: false,
    })
}
