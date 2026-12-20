//! Unified Cross-Encoder Coordinator
//!
//! Prefers Int8 ONNX Runtime acceleration (`ms-marco-MiniLM-L-6-v2` or
//! custom multilingual reranker via `AGENT_GUIDANCE_RERANKER_ONNX_PATH`)
//! with seamless fallback to pure-Rust Candle BERT FP32.

pub(crate) mod candle;
pub(crate) mod onnx;

use anyhow::Result;
use std::sync::{OnceLock, RwLock};

use candle::CandleCrossEncoder;
use onnx::OnnxCrossEncoder;

pub(crate) enum CrossEncoder {
    Onnx(Box<OnnxCrossEncoder>),
    Candle(Box<CandleCrossEncoder>),
}

impl CrossEncoder {
    fn load() -> Result<Self> {
        if let Some(onnx) = OnnxCrossEncoder::try_load() {
            return Ok(Self::Onnx(Box::new(onnx)));
        }
        let candle = CandleCrossEncoder::load()?;
        Ok(Self::Candle(Box::new(candle)))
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

static CE: OnceLock<Result<RwLock<CrossEncoder>, String>> = OnceLock::new();

pub fn try_cached_cross_encoder() -> Option<std::sync::RwLockReadGuard<'static, CrossEncoder>> {
    CE.get().and_then(|res| res.as_ref().ok()).and_then(|rw| rw.try_read().ok())
}

pub fn cached_cross_encoder() -> Result<std::sync::RwLockReadGuard<'static, CrossEncoder>, String> {
    match CE.get_or_init(|| {
        CrossEncoder::load()
            .map(RwLock::new)
            .map_err(|error| error.to_string())
    }) {
        Ok(encoder) => encoder.read().map_err(|_| "RwLock poisoned".to_string()),
        Err(error) => Err(error.clone()),
    }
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

pub(crate) fn resolve_reranker_max_len() -> usize {
    let env_val = std::env::var("AGENT_GUIDANCE_RERANKER_MAX_LEN").ok();
    parse_reranker_max_len(env_val.as_deref())
}

#[cfg(test)]
mod tests;
