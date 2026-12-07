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

#[cfg(test)]
mod tests;
