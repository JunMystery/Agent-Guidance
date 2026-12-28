//! Unified Cross-Encoder Coordinator
//!
//! Prefers Int8 ONNX Runtime acceleration (`ms-marco-MiniLM-L-6-v2` or
//! custom multilingual reranker via `AGENT_GUIDANCE_RERANKER_ONNX_PATH`)
//! with seamless fallback to pure-Rust Candle BERT FP32.

pub(crate) mod candle;
pub(crate) mod onnx;

use anyhow::Result;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use candle::CandleCrossEncoder;
use onnx::OnnxCrossEncoder;

pub(crate) enum CrossEncoder {
    Onnx(Box<OnnxCrossEncoder>),
    Candle(Box<CandleCrossEncoder>),
}

impl CrossEncoder {
    fn load() -> Result<Self> {
        let cfg = crate::config::current_config();
        if let Some(onnx) = OnnxCrossEncoder::try_load(&cfg.ml) {
            return Ok(Self::Onnx(Box::new(onnx)));
        }
        let candle = CandleCrossEncoder::load()?;
        Ok(Self::Candle(Box::new(candle)))
    }

    pub(crate) fn load_strict_for_ml_config(ml: &crate::config::GlobalMlConfig) -> Result<Self> {
        let onnx = OnnxCrossEncoder::load_strict_for_ml_config(ml)?;
        Ok(Self::Onnx(Box::new(onnx)))
    }

    pub(crate) fn model_id(&self) -> &str {
        match self {
            Self::Onnx(onnx) => onnx.model_id(),
            Self::Candle(_) => onnx::LEGACY_RERANKER_MODEL_ID,
        }
    }

    pub(crate) fn precision(&self) -> &str {
        match self {
            Self::Onnx(onnx) => onnx.precision(),
            Self::Candle(_) => "fp32",
        }
    }

    pub(crate) fn device_name(&self) -> &'static str {
        match self {
            Self::Onnx(onnx) => onnx.device_name(),
            Self::Candle(_) => "CPU",
        }
    }

    pub(crate) fn is_multilingual(&self) -> bool {
        match self {
            Self::Onnx(onnx) => onnx.is_multilingual(),
            Self::Candle(_) => false,
        }
    }

    pub(crate) fn score_batch(&self, query: &str, candidates: &[&str]) -> Result<Vec<f32>> {
        match self {
            Self::Onnx(onnx) => onnx.score_batch(query, candidates),
            Self::Candle(c) => c.score_batch(query, candidates),
        }
    }
}

enum CeSlot {
    Unloaded,
    Loaded(Arc<CrossEncoder>),
    Failed(String),
}

static CE: OnceLock<RwLock<CeSlot>> = OnceLock::new();
static CE_INIT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn ce_slot() -> &'static RwLock<CeSlot> {
    CE.get_or_init(|| RwLock::new(CeSlot::Unloaded))
}

pub fn try_cached_cross_encoder() -> Option<Arc<CrossEncoder>> {
    let slot = CE.get()?;
    match slot.try_read().ok().as_deref() {
        Some(CeSlot::Loaded(ce)) => Some(Arc::clone(ce)),
        _ => None,
    }
}

pub fn cached_cross_encoder() -> Result<Arc<CrossEncoder>, String> {
    if let Ok(guard) = ce_slot().read() {
        match &*guard {
            CeSlot::Loaded(ce) => return Ok(Arc::clone(ce)),
            CeSlot::Failed(err) => return Err(err.clone()),
            CeSlot::Unloaded => {}
        }
    }
    let _init = CE_INIT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Ok(guard) = ce_slot().read() {
        match &*guard {
            CeSlot::Loaded(ce) => return Ok(Arc::clone(ce)),
            CeSlot::Failed(err) => return Err(err.clone()),
            CeSlot::Unloaded => {}
        }
    }
    match CrossEncoder::load() {
        Ok(ce) => {
            let shared = Arc::new(ce);
            if let Ok(mut guard) = ce_slot().write() {
                *guard = CeSlot::Loaded(Arc::clone(&shared));
            }
            Ok(shared)
        }
        Err(error) => {
            let msg = error.to_string();
            if let Ok(mut guard) = ce_slot().write() {
                *guard = CeSlot::Failed(msg.clone());
            }
            Err(msg)
        }
    }
}

pub fn swap_cached_cross_encoder(new_ce: Arc<CrossEncoder>) {
    if let Ok(mut guard) = ce_slot().write() {
        *guard = CeSlot::Loaded(new_ce);
    }
}

pub fn unload_cached_cross_encoder() {
    let _init = CE_INIT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Ok(mut guard) = ce_slot().write() {
        *guard = CeSlot::Unloaded;
    }
}

pub fn reload_cached_cross_encoder() -> Result<Arc<CrossEncoder>, String> {
    let _init = CE_INIT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let loaded = CrossEncoder::load().map_err(|e| e.to_string())?;
    let shared = Arc::new(loaded);
    swap_cached_cross_encoder(Arc::clone(&shared));
    Ok(shared)
}

pub(crate) const DEFAULT_RERANKER_MAX_SEQ_LEN: usize = 256;
pub(crate) const MIN_RERANKER_MAX_SEQ_LEN: usize = 32;
pub(crate) const MAX_RERANKER_MAX_SEQ_LEN: usize = 512;

/// Parses and validates `AGENT_GUIDANCE_RERANKER_MAX_LEN` against `[32, 512]`,
/// logging a warning and falling back to `DEFAULT_RERANKER_MAX_SEQ_LEN` if invalid.
pub(crate) fn parse_reranker_max_len(raw: Option<&str>) -> usize {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return DEFAULT_RERANKER_MAX_SEQ_LEN;
    };
    match val.parse::<usize>() {
        Ok(n) if (MIN_RERANKER_MAX_SEQ_LEN..=MAX_RERANKER_MAX_SEQ_LEN).contains(&n) => n,
        Ok(n) => {
            tracing::warn!(
                value = n,
                min = MIN_RERANKER_MAX_SEQ_LEN,
                max = MAX_RERANKER_MAX_SEQ_LEN,
                default = DEFAULT_RERANKER_MAX_SEQ_LEN,
                "AGENT_GUIDANCE_RERANKER_MAX_LEN out of range; using default"
            );
            DEFAULT_RERANKER_MAX_SEQ_LEN
        }
        Err(_) => {
            tracing::warn!(
                value = %val,
                default = DEFAULT_RERANKER_MAX_SEQ_LEN,
                "AGENT_GUIDANCE_RERANKER_MAX_LEN invalid integer; using default"
            );
            DEFAULT_RERANKER_MAX_SEQ_LEN
        }
    }
}

pub(crate) fn resolve_reranker_max_len_with_override(config_override: Option<usize>) -> usize {
    let env_val = std::env::var("AGENT_GUIDANCE_RERANKER_MAX_LEN").ok();
    if env_val.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()) {
        return parse_reranker_max_len(env_val.as_deref());
    }
    if let Some(cfg_val) = config_override {
        return cfg_val.clamp(MIN_RERANKER_MAX_SEQ_LEN, MAX_RERANKER_MAX_SEQ_LEN);
    }
    let cfg_val = crate::config::current_config().ml.reranker_max_length;
    if let Some(n) = cfg_val {
        return n.clamp(MIN_RERANKER_MAX_SEQ_LEN, MAX_RERANKER_MAX_SEQ_LEN);
    }
    DEFAULT_RERANKER_MAX_SEQ_LEN
}

pub(crate) fn resolve_reranker_max_len() -> usize {
    resolve_reranker_max_len_with_override(None)
}

#[cfg(test)]
mod tests;
