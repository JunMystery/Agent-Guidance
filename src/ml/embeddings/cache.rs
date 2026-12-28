use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use tracing::info;

use crate::catalog::store::{SkillItem, SkillSource, load_embedded_skills};
use super::gpu::GpuSkillMatrix;
use super::model::EmbeddingModel;
use super::precomputed::{
    catalog_fingerprint, load_passage_cache, load_precomputed_cache_for_model,
    load_precomputed_map_for_model, lookup_precomputed_vector, save_passage_cache,
};

#[derive(Clone)]
pub struct PassageCache {
    pub fingerprint: u64,
    pub model_id: String,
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
    model_id: &str,
    vectors: Arc<Vec<Vec<f32>>>,
) {
    entries.retain(|entry| !(entry.fingerprint == fingerprint && entry.model_id == model_id));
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
        model_id: model_id.to_string(),
        vectors,
    });
}

pub(crate) fn store_passage_cache_into(
    cache: &RwLock<Vec<PassageCache>>,
    gpu_slot: &RwLock<Option<GpuSkillMatrix>>,
    model_id: &str,
    vectors: Vec<Vec<f32>>,
    skills: &[SkillItem],
    allow_gpu_matrix: bool,
) -> Arc<Vec<Vec<f32>>> {
    let fingerprint = catalog_fingerprint(skills);
    let vec_count = vectors.len();
    let shared = Arc::new(vectors);
    if let Ok(mut guard) = cache.write() {
        insert_passage_cache_entry(&mut guard, fingerprint, model_id, Arc::clone(&shared));
    }

    if allow_gpu_matrix && skills.len() >= MIN_GPU_MATRIX_SKILLS && vec_count >= MIN_GPU_MATRIX_SKILLS
    {
        let (device, _) = super::device::resolve_optimal_device();
        if let Ok((gpu_matrix, dev_name)) =
            GpuSkillMatrix::from_vectors_with_fallback(&shared, fingerprint, model_id, &device)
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

pub fn store_passage_cache_with_options(
    vectors: Vec<Vec<f32>>,
    skills: &[SkillItem],
    allow_gpu_matrix: bool,
) {
    let cache = PASSAGE_CACHE.get_or_init(|| RwLock::new(Vec::new()));
    let gpu_slot = GPU_SKILL_MATRIX.get_or_init(|| RwLock::new(None));
    let _ = store_passage_cache_into(
        cache,
        gpu_slot,
        super::model::DEFAULT_EMBEDDING_MODEL_ID,
        vectors,
        skills,
        allow_gpu_matrix,
    );
}

pub(crate) fn lookup_passage_vectors_in(
    cache: &RwLock<Vec<PassageCache>>,
    skills: &[SkillItem],
    model_id: &str,
) -> Option<Arc<Vec<Vec<f32>>>> {
    let fingerprint = catalog_fingerprint(skills);
    cache.read().ok().and_then(|guard| {
        guard
            .iter()
            .find(|entry| {
                entry.fingerprint == fingerprint
                    && entry.model_id == model_id
                    && entry.vectors.len() == skills.len()
            })
            .map(|entry| entry.vectors.clone())
    })
}

pub fn lookup_passage_vectors(skills: &[SkillItem]) -> Option<Arc<Vec<Vec<f32>>>> {
    let cache = PASSAGE_CACHE.get()?;
    let active_model_id = try_cached_model()
        .map(|m| m.model_id().to_string())
        .unwrap_or_else(|| super::model::DEFAULT_EMBEDDING_MODEL_ID.to_string());
    lookup_passage_vectors_in(cache, skills, &active_model_id)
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
    let active_model_id = try_cached_model()
        .map(|m| m.model_id().to_string())
        .unwrap_or_else(|| super::model::DEFAULT_EMBEDDING_MODEL_ID.to_string());
    let Some((_, precomputed_map)) = load_precomputed_map_for_model(&active_model_id) else {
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

#[cfg(test)]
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

enum ModelSlot<T> {
    Unloaded,
    Loaded(Arc<T>),
    Failed(String),
}

static MODEL: OnceLock<RwLock<ModelSlot<EmbeddingModel>>> = OnceLock::new();
static MODEL_INIT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn model_slot() -> &'static RwLock<ModelSlot<EmbeddingModel>> {
    MODEL.get_or_init(|| RwLock::new(ModelSlot::Unloaded))
}

pub fn try_cached_model() -> Option<Arc<EmbeddingModel>> {
    let slot = MODEL.get()?;
    match slot.try_read().ok().as_deref() {
        Some(ModelSlot::Loaded(model)) => Some(Arc::clone(model)),
        _ => None,
    }
}

pub fn cached_model() -> Result<Arc<EmbeddingModel>, String> {
    if let Ok(guard) = model_slot().read() {
        match &*guard {
            ModelSlot::Loaded(model) => return Ok(Arc::clone(model)),
            ModelSlot::Failed(err) => return Err(err.clone()),
            ModelSlot::Unloaded => {}
        }
    }
    let _init = MODEL_INIT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Ok(guard) = model_slot().read() {
        match &*guard {
            ModelSlot::Loaded(model) => return Ok(Arc::clone(model)),
            ModelSlot::Failed(err) => return Err(err.clone()),
            ModelSlot::Unloaded => {}
        }
    }
    match EmbeddingModel::load_or_download() {
        Ok(model) => {
            let shared = Arc::new(model);
            if let Ok(mut guard) = model_slot().write() {
                *guard = ModelSlot::Loaded(Arc::clone(&shared));
            }
            Ok(shared)
        }
        Err(e) => {
            let msg = e.to_string();
            if let Ok(mut guard) = model_slot().write() {
                *guard = ModelSlot::Failed(msg.clone());
            }
            Err(msg)
        }
    }
}

pub fn swap_cached_model(new_model: Arc<EmbeddingModel>) {
    if let Ok(mut guard) = model_slot().write() {
        *guard = ModelSlot::Loaded(new_model);
    }
    clear_passage_cache();
    super::code_model::clear_code_model_cache();
}

pub fn unload_cached_model() {
    let _init = MODEL_INIT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Ok(mut guard) = model_slot().write() {
        *guard = ModelSlot::Unloaded;
    }
    clear_passage_cache();
    super::code_model::clear_code_model_cache();
}

pub fn reload_cached_model() -> Result<Arc<EmbeddingModel>, String> {
    let _init = MODEL_INIT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let loaded = EmbeddingModel::load_or_download().map_err(|e| e.to_string())?;
    let shared = Arc::new(loaded);
    swap_cached_model(Arc::clone(&shared));
    Ok(shared)
}

pub fn warmup_cache() {
    let candidates: Vec<SkillItem> = load_embedded_skills().to_vec();
    let ml_cfg = crate::config::current_config().ml.clone();
    let expect_default = super::model::is_default_embedding_config(&ml_cfg)
        && try_cached_model()
            .is_none_or(|m| m.model_id() == super::model::DEFAULT_EMBEDDING_MODEL_ID);

    // Fast path: load embedded 768-dim precomputed cache before waiting on model load.
    if expect_default
        && let Some(cached) =
            load_precomputed_cache_for_model(&candidates, super::model::DEFAULT_EMBEDDING_MODEL_ID)
    {
        store_passage_cache(cached, &candidates);
        mark_warmup_complete();
        info!(
            "Loaded precomputed passage cache ({} skills).",
            candidates.len()
        );
        eager_load_embedding_model();
        let actual_id = try_cached_model()
            .map(|m| m.model_id().to_string())
            .unwrap_or_else(|| super::model::DEFAULT_EMBEDDING_MODEL_ID.to_string());
        if actual_id == super::model::DEFAULT_EMBEDDING_MODEL_ID {
            return;
        }
        info!(
            "Active embedding model fell back to '{}'; rebuilding passage cache.",
            actual_id
        );
        clear_passage_cache();
    }

    let active_model_id = cached_model()
        .map(|m| m.model_id().to_string())
        .unwrap_or_else(|_| super::model::DEFAULT_EMBEDDING_MODEL_ID.to_string());
    let uses_default_model = active_model_id == super::model::DEFAULT_EMBEDDING_MODEL_ID;

    // 1. Precomputed cache (embedded in binary) — instant when default model is active
    if uses_default_model
        && let Some(cached) = load_precomputed_cache_for_model(&candidates, &active_model_id)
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
        load_precomputed_map_for_model(&active_model_id).map(|(_, m)| m)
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
        let passages: Vec<String> = missing_indices
            .iter()
            .map(|&idx| candidates[idx].to_search_passage())
            .collect();
        let refs: Vec<&str> = passages.iter().map(String::as_str).collect();
        if let Ok(batch_vecs) = guard.embed_batch(&refs, Some("passage"), 32) {
            for (&idx, vec) in missing_indices.iter().zip(batch_vecs) {
                slots[idx] = Some(vec);
            }
        }
    }

    let active_model_id = try_cached_model()
        .map(|m| m.model_id().to_string())
        .unwrap_or_else(|| super::model::DEFAULT_EMBEDDING_MODEL_ID.to_string());
    let vecs: Vec<Vec<f32>> = slots.into_iter().flatten().collect();
    if vecs.len() == candidates.len() {
        if uses_default_model {
            save_passage_cache(&vecs, &candidates);
        }
        let cache = PASSAGE_CACHE.get_or_init(|| RwLock::new(Vec::new()));
        let gpu_slot = GPU_SKILL_MATRIX.get_or_init(|| RwLock::new(None));
        let _ = store_passage_cache_into(cache, gpu_slot, &active_model_id, vecs, &candidates, true);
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
    let model_id = model.model_id();
    if let Some(vectors) = lookup_passage_vectors_in(cache, candidates, model_id) {
        return vectors;
    }

    let uses_default_model = model_id == super::model::DEFAULT_EMBEDDING_MODEL_ID;
    if uses_default_model {
        if let Some(cached) = load_precomputed_cache_for_model(candidates, model_id) {
            return store_passage_cache_into(cache, gpu_slot, model_id, cached, candidates, true);
        }

        if let Some(cached) = load_passage_cache(candidates) {
            return store_passage_cache_into(cache, gpu_slot, model_id, cached, candidates, true);
        }
    }

    // Reuse precomputed vectors only for unmodified embedded skills under the default model
    let precomputed_map = if uses_default_model {
        load_precomputed_map_for_model(model_id).map(|(_, m)| m)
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
                    let _permit = crate::ml::bg_embed_queue().acquire();
                    if let Ok(model_guard) = cached_model() {
                        let bg_model_id = model_guard.model_id().to_string();
                        let bg_uses_default =
                            bg_model_id == super::model::DEFAULT_EMBEDDING_MODEL_ID;
                        let pre_map = if bg_uses_default {
                            load_precomputed_map_for_model(&bg_model_id).map(|(_, m)| m)
                        } else {
                            None
                        };
                        let mut slots: Vec<Option<Vec<f32>>> = cand_owned
                            .iter()
                            .map(|c| precomputed_vec_for_embedded(pre_map.as_ref(), c).cloned())
                            .collect();
                        let bg_missing: Vec<usize> = slots
                            .iter()
                            .enumerate()
                            .filter_map(|(i, s)| s.is_none().then_some(i))
                            .collect();
                        if !bg_missing.is_empty() {
                            let passages: Vec<String> = bg_missing
                                .iter()
                                .map(|&i| cand_owned[i].to_search_passage())
                                .collect();
                            let refs: Vec<&str> = passages.iter().map(String::as_str).collect();
                            if let Ok(batch_vecs) = model_guard.embed_batch(&refs, Some("passage"), 32) {
                                for (&i, vec) in bg_missing.iter().zip(batch_vecs) {
                                    slots[i] = Some(vec);
                                }
                            }
                        }
                        let vecs: Vec<Vec<f32>> = slots.into_iter().flatten().collect();
                        if vecs.len() == cand_owned.len() {
                            if bg_uses_default && cand_owned.len() >= MIN_GPU_MATRIX_SKILLS {
                                save_passage_cache(&vecs, &cand_owned);
                            }
                            let cache = PASSAGE_CACHE.get_or_init(|| RwLock::new(Vec::new()));
                            let gpu_slot = GPU_SKILL_MATRIX.get_or_init(|| RwLock::new(None));
                            let _ = store_passage_cache_into(
                                cache,
                                gpu_slot,
                                &bg_model_id,
                                vecs,
                                &cand_owned,
                                true,
                            );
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
    let mut vecs: Vec<Option<Vec<f32>>> = candidates
        .iter()
        .map(|cand| precomputed_vec_for_embedded(precomputed_map.as_ref(), cand).cloned())
        .collect();
    if !missing_indices.is_empty() {
        let passages: Vec<String> = missing_indices
            .iter()
            .map(|&idx| candidates[idx].to_search_passage())
            .collect();
        let refs: Vec<&str> = passages.iter().map(String::as_str).collect();
        if let Ok(batch_vecs) = model.embed_batch(&refs, Some("passage"), 32) {
            for (&idx, vec) in missing_indices.iter().zip(batch_vecs) {
                vecs[idx] = Some(vec);
            }
        }
    }
    let vecs: Vec<Vec<f32>> = vecs.into_iter().flatten().collect();
    if vecs.len() != candidates.len() {
        return Arc::new(Vec::new());
    }
    if uses_default_model && candidates.len() >= MIN_GPU_MATRIX_SKILLS {
        save_passage_cache(&vecs, candidates);
    }
    store_passage_cache_into(cache, gpu_slot, model_id, vecs, candidates, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::store::{get_embedded_skill, list_embedded_skills};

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

    #[test]
    fn test_unload_local_ml_models_is_idempotent() {
        crate::ml::unload_local_ml_models();
        crate::ml::unload_local_ml_models();
        assert!(try_cached_model().is_none());
        assert!(crate::ml::cross_encoder::try_cached_cross_encoder().is_none());
    }
}

