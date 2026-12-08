use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use tracing::info;

use crate::catalog::store::{SkillItem, SkillSource, get_embedded_skill, list_embedded_skills};
use crate::ml::inference_pool;
use super::gpu::GpuSkillMatrix;
use super::model::EmbeddingModel;
use super::precomputed::{
    catalog_fingerprint, load_passage_cache, load_precomputed_cache, load_precomputed_map,
    lookup_precomputed_vector, save_passage_cache,
};

#[derive(Clone)]
pub struct PassageCache {
    pub fingerprint: u64,
    pub vectors: Arc<Vec<Vec<f32>>>,
}

pub const MAX_PASSAGE_CACHE_ENTRIES: usize = 4;
pub const MIN_GPU_MATRIX_SKILLS: usize = 128;

pub static PASSAGE_CACHE: OnceLock<RwLock<Vec<PassageCache>>> = OnceLock::new();
pub static GPU_SKILL_MATRIX: OnceLock<RwLock<Option<GpuSkillMatrix>>> = OnceLock::new();
static WARMUP_DONE: OnceLock<AtomicBool> = OnceLock::new();

pub(crate) fn insert_passage_cache_entry(
    entries: &mut Vec<PassageCache>,
    fingerprint: u64,
    vectors: Arc<Vec<Vec<f32>>>,
) {
    entries.retain(|entry| entry.fingerprint != fingerprint);
    while entries.len() >= MAX_PASSAGE_CACHE_ENTRIES {
        // Prefer retaining full catalog entries (>= MIN_GPU_MATRIX_SKILLS); evict oldest small slice first.
        let evict_idx = entries
            .iter()
            .position(|entry| entry.vectors.len() < MIN_GPU_MATRIX_SKILLS)
            .unwrap_or(0);
        entries.remove(evict_idx);
    }
    entries.push(PassageCache {
        fingerprint,
        vectors,
    });
}

pub(crate) fn store_passage_cache_into(
    cache: &RwLock<Vec<PassageCache>>,
    gpu_slot: &RwLock<Option<GpuSkillMatrix>>,
    vectors: Vec<Vec<f32>>,
    skills: &[SkillItem],
    allow_gpu_matrix: bool,
) -> Arc<Vec<Vec<f32>>> {
    let fingerprint = catalog_fingerprint(skills);
    let vec_count = vectors.len();
    let shared = Arc::new(vectors);
    if let Ok(mut guard) = cache.write() {
        insert_passage_cache_entry(&mut guard, fingerprint, Arc::clone(&shared));
    }

    if allow_gpu_matrix && skills.len() >= MIN_GPU_MATRIX_SKILLS && vec_count >= MIN_GPU_MATRIX_SKILLS
    {
        let (device, _) = super::device::resolve_optimal_device();
        if let Ok((gpu_matrix, dev_name)) =
            GpuSkillMatrix::from_vectors_with_fallback(&shared, fingerprint, &device)
            && let Ok(mut g_guard) = gpu_slot.write()
        {
            *g_guard = Some(gpu_matrix);
            info!(
                "[VRAM Residency] GpuSkillMatrix populated with {} skill vectors on {}.",
                vec_count,
                dev_name
            );
        }
    }

    shared
}

pub fn store_passage_cache(vectors: Vec<Vec<f32>>, skills: &[SkillItem]) {
    store_passage_cache_with_options(vectors, skills, true);
}

#[allow(dead_code)]
pub fn store_passage_cache_with_options(
    vectors: Vec<Vec<f32>>,
    skills: &[SkillItem],
    allow_gpu_matrix: bool,
) {
    let cache = PASSAGE_CACHE.get_or_init(|| RwLock::new(Vec::new()));
    let gpu_slot = GPU_SKILL_MATRIX.get_or_init(|| RwLock::new(None));
    let _ = store_passage_cache_into(cache, gpu_slot, vectors, skills, allow_gpu_matrix);
}

pub(crate) fn lookup_passage_vectors_in(
    cache: &RwLock<Vec<PassageCache>>,
    skills: &[SkillItem],
) -> Option<Arc<Vec<Vec<f32>>>> {
    let fingerprint = catalog_fingerprint(skills);
    cache.read().ok().and_then(|guard| {
        guard
            .iter()
            .find(|entry| entry.fingerprint == fingerprint && entry.vectors.len() == skills.len())
            .map(|entry| entry.vectors.clone())
    })
}

pub fn lookup_passage_vectors(skills: &[SkillItem]) -> Option<Arc<Vec<Vec<f32>>>> {
    let cache = PASSAGE_CACHE.get()?;
    lookup_passage_vectors_in(cache, skills)
}

fn precomputed_vec_for_embedded<'a>(
    precomputed_map: Option<&'a HashMap<String, Vec<f32>>>,
    skill: &SkillItem,
) -> Option<&'a Vec<f32>> {
    if !matches!(skill.source, SkillSource::Embedded) {
        return None;
    }
    precomputed_map.and_then(|m| lookup_precomputed_vector(m, skill))
}

pub fn lookup_cached_skill_vectors_by_name(skills: &[SkillItem]) -> HashMap<String, Vec<f32>> {
    if skills.is_empty() {
        return HashMap::new();
    }
    if let Some(exact) = lookup_passage_vectors(skills) {
        return skills
            .iter()
            .zip(exact.iter())
            .map(|(skill, vec)| (skill.name.clone(), vec.clone()))
            .collect();
    }
    if try_cached_model().is_some_and(|m| m.model_id() != super::model::DEFAULT_EMBEDDING_MODEL_ID) {
        return HashMap::new();
    }
    let Some((_, precomputed_map)) = load_precomputed_map() else {
        return HashMap::new();
    };
    let mut found = HashMap::with_capacity(skills.len());
    for skill in skills {
        if let Some(vec) = precomputed_vec_for_embedded(Some(&precomputed_map), skill) {
            found.insert(skill.name.clone(), vec.clone());
        }
    }
    found
}

#[allow(dead_code)]
pub fn is_warmup_complete() -> bool {
    WARMUP_DONE
        .get_or_init(|| AtomicBool::new(false))
        .load(Ordering::Relaxed)
}

pub fn mark_warmup_complete() {
    WARMUP_DONE
        .get_or_init(|| AtomicBool::new(false))
        .store(true, Ordering::Relaxed);
}

static MODEL: OnceLock<Result<RwLock<EmbeddingModel>, String>> = OnceLock::new();

pub fn try_cached_model() -> Option<std::sync::RwLockReadGuard<'static, EmbeddingModel>> {
    MODEL.get().and_then(|res| res.as_ref().ok()).and_then(|rw| rw.try_read().ok())
}

pub fn cached_model() -> Result<std::sync::RwLockReadGuard<'static, EmbeddingModel>, String> {
    match MODEL.get_or_init(|| {
        EmbeddingModel::load_or_download()
            .map(RwLock::new)
            .map_err(|e| e.to_string())
    }) {
        Ok(model) => model.read().map_err(|_| "RwLock poisoned".to_string()),
        Err(err) => Err(err.clone()),
    }
}

pub fn warmup_cache() {
    let candidates: Vec<SkillItem> = list_embedded_skills()
        .iter()
        .filter_map(|path| {
            get_embedded_skill(path).map(|content| SkillItem {
                name: path.split('/').next().unwrap_or(path).to_string(),
                relative_path: path.clone(),
                source: SkillSource::Embedded,
                content,
            })
        })
        .collect();

    let custom_onnx_env = std::env::var("AGENT_GUIDANCE_ONNX_PATH")
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    let uses_default_model = if custom_onnx_env {
        cached_model()
            .map(|m| m.model_id() == super::model::DEFAULT_EMBEDDING_MODEL_ID)
            .unwrap_or(true)
    } else {
        try_cached_model()
            .map(|m| m.model_id() == super::model::DEFAULT_EMBEDDING_MODEL_ID)
            .unwrap_or(true)
    };

    // 1. Precomputed cache (embedded in binary) — instant, no model needed
    if uses_default_model
        && let Some(cached) = load_precomputed_cache(&candidates)
    {
        store_passage_cache(cached, &candidates);
        mark_warmup_complete();
        info!(
            "Loaded precomputed passage cache ({} skills).",
            candidates.len()
        );
        eager_load_embedding_model();
        return;
    }

    // 2. On-disk cache (~/.agent-guidance/vectors.bin)
    if uses_default_model
        && let Some(cached) = load_passage_cache(&candidates)
    {
        store_passage_cache(cached, &candidates);
        mark_warmup_complete();
        info!(
            "Loaded passage cache from disk ({} skills).",
            candidates.len()
        );
        eager_load_embedding_model();
        return;
    }

    // 3. Reuse precomputed vectors for known skills and embed only missing skills on CPU
    info!(
        "Computing passage embeddings for {} skills...",
        candidates.len()
    );
    let precomputed_map = if uses_default_model {
        load_precomputed_map().map(|(_, m)| m)
    } else {
        None
    };
    let missing_indices: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter_map(|(idx, cand)| {
            let found = precomputed_map
                .as_ref()
                .and_then(|m| lookup_precomputed_vector(m, cand))
                .is_some();
            if found { None } else { Some(idx) }
        })
        .collect();

    let mut slots: Vec<Option<Vec<f32>>> = candidates
        .iter()
        .map(|cand| {
            precomputed_map
                .as_ref()
                .and_then(|m| lookup_precomputed_vector(m, cand).cloned())
        })
        .collect();

    if !missing_indices.is_empty()
        && let Ok(guard) = cached_model()
    {
        let missing_vecs: Vec<(usize, Option<Vec<f32>>)> = inference_pool().install(|| {
            missing_indices
                .par_iter()
                .map(|&idx| {
                    let text = candidates[idx].to_search_passage();
                    (idx, guard.embed_text(&text, Some("passage")).ok())
                })
                .collect()
        });
        for (idx, maybe_vec) in missing_vecs {
            slots[idx] = maybe_vec;
        }
    }

    let vecs: Vec<Vec<f32>> = slots.into_iter().flatten().collect();
    if vecs.len() == candidates.len() {
        if uses_default_model {
            save_passage_cache(&vecs, &candidates);
        }
        store_passage_cache(vecs, &candidates);
        mark_warmup_complete();
        info!(
            "Passage embedding warmup complete ({} skills).",
            candidates.len()
        );
    } else {
        tracing::warn!(
            "Passage embedding warmup incomplete ({}/{} skills embedded); skipping disk cache write.",
            vecs.len(),
            candidates.len()
        );
    }

    // 4. Preload models so first user query doesn't pay OnceLock init
    eager_load_embedding_model();
}

static AUTO_WARMUP_TRIGGERED: OnceLock<AtomicBool> = OnceLock::new();
static BG_EMBED_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct BgEmbedGuard;
impl Drop for BgEmbedGuard {
    fn drop(&mut self) {
        BG_EMBED_IN_FLIGHT.store(false, Ordering::SeqCst);
    }
}

pub fn spawn_background_auto_warmup() {
    let triggered = AUTO_WARMUP_TRIGGERED.get_or_init(|| AtomicBool::new(false));
    if triggered.swap(true, Ordering::SeqCst) {
        return;
    }

    if crate::config::current_config().server.is_remote() {
        info!("[ML Engine] Auto-ML warmup bypassed in Remote Client mode (Zero-ML Client Invariant)");
        return;
    }

    if std::env::var("AGENT_GUIDANCE_DISABLE_ML")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        info!("[ML Engine] Auto-ML warmup bypassed via AGENT_GUIDANCE_DISABLE_ML");
        return;
    }

    let _ = std::thread::Builder::new()
        .name("ag-ml-warmup".to_string())
        .spawn(|| {
            info!("[ML Engine] Background auto-warmup thread running...");
            warmup_cache();
            info!("[ML Engine] Background auto-warmup thread finished. Models active.");
        });
}

pub fn eager_load_embedding_model() {
    drop(cached_model());
    drop(crate::ml::llm_selector::cached_cross_encoder());
}

pub fn clear_passage_cache() {
    let cache = PASSAGE_CACHE.get_or_init(|| RwLock::new(Vec::new()));
    if let Ok(mut guard) = cache.write() {
        guard.clear();
    }
    let gpu_slot = GPU_SKILL_MATRIX.get_or_init(|| RwLock::new(None));
    if let Ok(mut g_guard) = gpu_slot.write() {
        *g_guard = None;
    }
}

pub fn embed_skills_cache(candidates: &[SkillItem], model: &EmbeddingModel) -> Arc<Vec<Vec<f32>>> {
    let cache = PASSAGE_CACHE.get_or_init(|| RwLock::new(Vec::new()));
    let gpu_slot = GPU_SKILL_MATRIX.get_or_init(|| RwLock::new(None));
    if let Some(vectors) = lookup_passage_vectors_in(cache, candidates) {
        return vectors;
    }

    let uses_default_model = model.model_id() == super::model::DEFAULT_EMBEDDING_MODEL_ID;
    if uses_default_model {
        if let Some(cached) = load_precomputed_cache(candidates) {
            return store_passage_cache_into(cache, gpu_slot, cached, candidates, true);
        }

        if let Some(cached) = load_passage_cache(candidates) {
            return store_passage_cache_into(cache, gpu_slot, cached, candidates, true);
        }
    }

    // Reuse precomputed vectors only for unmodified embedded skills under the default model
    let precomputed_map = if uses_default_model {
        load_precomputed_map().map(|(_, m)| m)
    } else {
        None
    };
    let missing_indices: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter_map(|(idx, cand)| {
            let found = precomputed_vec_for_embedded(precomputed_map.as_ref(), cand).is_some();
            if found { None } else { Some(idx) }
        })
        .collect();

    if missing_indices.len() > 64 {
        if !BG_EMBED_IN_FLIGHT.swap(true, Ordering::SeqCst) {
            info!(
                "[ML Pipeline] Deferring on-the-fly embedding of {} skills to background to avoid timeout; using fast semantic fallback.",
                missing_indices.len()
            );
            let cand_owned = candidates.to_vec();
            if std::thread::Builder::new()
                .name("ag-passage-bg".to_string())
                .spawn(move || {
                    let _guard = BgEmbedGuard;
                    if let Ok(model_guard) = cached_model() {
                        let bg_uses_default =
                            model_guard.model_id() == super::model::DEFAULT_EMBEDDING_MODEL_ID;
                        let pre_map = if bg_uses_default {
                            load_precomputed_map().map(|(_, m)| m)
                        } else {
                            None
                        };
                        let mut vecs = Vec::with_capacity(cand_owned.len());
                        for cand in &cand_owned {
                            if let Some(v) = precomputed_vec_for_embedded(pre_map.as_ref(), cand) {
                                vecs.push(v.clone());
                            } else if let Ok(v) = model_guard.embed_text(&cand.to_search_passage(), Some("passage")) {
                                vecs.push(v);
                            }
                        }
                        if vecs.len() == cand_owned.len() {
                            if bg_uses_default && cand_owned.len() >= MIN_GPU_MATRIX_SKILLS {
                                save_passage_cache(&vecs, &cand_owned);
                            }
                            store_passage_cache(vecs, &cand_owned);
                        }
                    }
                })
                .is_err()
            {
                BG_EMBED_IN_FLIGHT.store(false, Ordering::SeqCst);
            }
        }
        return Arc::new(Vec::new());
    }

    info!(
        "[ML Pipeline] Computing passage embeddings for {} missing skill(s) on-the-fly (of {} total)...",
        missing_indices.len(),
        candidates.len()
    );
    let missing_vecs: Vec<(usize, Option<Vec<f32>>)> = inference_pool().install(|| {
        missing_indices
            .par_iter()
            .map(|&idx| {
                let text = candidates[idx].to_search_passage();
                (idx, model.embed_text(&text, Some("passage")).ok())
            })
            .collect()
    });
    let mut vecs: Vec<Option<Vec<f32>>> = candidates
        .iter()
        .map(|cand| precomputed_vec_for_embedded(precomputed_map.as_ref(), cand).cloned())
        .collect();
    for (idx, maybe_vec) in missing_vecs {
        vecs[idx] = maybe_vec;
    }
    let vecs: Vec<Vec<f32>> = vecs.into_iter().flatten().collect();
    if vecs.len() != candidates.len() {
        return Arc::new(Vec::new());
    }
    if uses_default_model && candidates.len() >= MIN_GPU_MATRIX_SKILLS {
        save_passage_cache(&vecs, candidates);
    }
    store_passage_cache_into(cache, gpu_slot, vecs, candidates, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lookup_cached_skill_vectors_ignores_modified_workspace_override() {
        let embedded_path = list_embedded_skills()
            .into_iter()
            .next()
            .expect("embedded skills must exist");
        let name = embedded_path
            .split('/')
            .next()
            .unwrap_or(&embedded_path)
            .to_string();

        let workspace_override = SkillItem {
            name: name.clone(),
            relative_path: embedded_path.clone(),
            source: SkillSource::LocalWorkspace("override".to_string()),
            content: "# Modified override".to_string(),
        };
        assert!(
            lookup_cached_skill_vectors_by_name(&[workspace_override]).is_empty(),
            "LocalWorkspace skill must not reuse stale embedded vector"
        );

        let embedded = SkillItem {
            name: name.clone(),
            relative_path: embedded_path.clone(),
            source: SkillSource::Embedded,
            content: get_embedded_skill(&embedded_path).unwrap_or_default(),
        };
        let found = lookup_cached_skill_vectors_by_name(&[embedded]);
        assert!(
            found.contains_key(&name),
            "Unmodified embedded skill should resolve from precomputed vectors"
        );
    }
}

