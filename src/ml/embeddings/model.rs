//! Unified Embedding Model Coordinator
//!
//! Opportunistically instantiates the accelerated Int8 ONNX Runtime engine
//! (with DirectML, CUDA, or CPU SIMD) and seamlessly falls back to Candle BERT.

use anyhow::Result;
use candle_core::Device;
use hf_hub::{Cache, Repo, RepoType};
use std::path::PathBuf;
use tracing::info;

use super::backend::EmbeddingBackend;
use super::candle_bert::CandleBertInner;
use super::quantized::{OnnxLoadOptions, OnnxQuantizedModel};

pub(crate) const DEFAULT_EMBEDDING_MODEL_ID: &str = "snowflake-arctic-embed-s";
pub(crate) const DEFAULT_EMBEDDING_HF_REPO: &str = "Snowflake/snowflake-arctic-embed-s";
pub(crate) const DEFAULT_EMBEDDING_ONNX_FILE: &str = "onnx/model_int8.onnx";
pub(crate) const ARCTIC_QUERY_PREFIX: &str = "Represent this sentence for searching relevant passages: ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolingMode {
    Cls,
    Mean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptStyle {
    ArcticQuery,
    E5Prefix,
    None,
}

pub(crate) fn format_embedding_input(text: &str, prefix: Option<&str>, style: PromptStyle) -> String {
    match style {
        PromptStyle::ArcticQuery => match prefix {
            Some("query") => format!("{}{}", ARCTIC_QUERY_PREFIX, text),
            _ => text.to_string(),
        },
        PromptStyle::E5Prefix => match prefix {
            Some("query") => format!("query: {}", text),
            Some("passage") => format!("passage: {}", text),
            _ => text.to_string(),
        },
        PromptStyle::None => text.to_string(),
    }
}

pub(crate) fn onnx_hf_fallback_repos() -> &'static [&'static str] {
    &[DEFAULT_EMBEDDING_HF_REPO]
}

const HF_ONNX_MODEL_CANDIDATES: &[&str] = &[
    "onnx/model_int8.onnx",
    "onnx/model_quantized.onnx",
    "onnx/model_uint8.onnx",
    "onnx/model.onnx",
    "model_int8.onnx",
    "model_quantized.onnx",
    "model_uint8.onnx",
    "model.onnx",
];

pub(crate) fn find_hf_onnx_files_in_repo(cache: &Cache, repo_name: &str) -> Option<(PathBuf, PathBuf)> {
    let repo = Repo::new(repo_name.to_string(), RepoType::Model);
    let cache_repo = cache.repo(repo);
    let tokenizer = cache_repo
        .get("tokenizer.json")
        .or_else(|| cache_repo.get("onnx/tokenizer.json"))?;
    for candidate in HF_ONNX_MODEL_CANDIDATES {
        if let Some(onnx) = cache_repo.get(candidate) {
            return Some((onnx, tokenizer));
        }
    }
    None
}

#[cfg(test)]
pub(crate) fn find_hf_onnx_dir_in_cache(cache: &Cache) -> Option<PathBuf> {
    for repo_name in onnx_hf_fallback_repos() {
        if let Some((onnx, _)) = find_hf_onnx_files_in_repo(cache, repo_name)
            && let Some(parent) = onnx.parent()
        {
            return Some(parent.to_path_buf());
        }
    }
    None
}

pub(crate) fn resolve_repo_paths(model_id: &str, files: &[&str]) -> Result<Vec<PathBuf>> {
    let repo = Repo::new(model_id.to_string(), RepoType::Model);
    let cache_repo = Cache::from_env().repo(repo.clone());
    let mut paths = Vec::with_capacity(files.len());
    let mut all_cached = true;
    for f in files {
        match cache_repo.get(f) {
            Some(p) => paths.push(p),
            None => {
                all_cached = false;
                break;
            }
        }
    }
    if all_cached {
        return Ok(paths);
    }
    anyhow::bail!(
        "Model '{}' not locally cached in ~/.cache/huggingface. Using rich embedded manifest.",
        model_id
    )
}

pub struct EmbeddingModel {
    pub backend: EmbeddingBackend,
    pub device: Device,
}

impl EmbeddingModel {
    pub fn load_or_download() -> Result<Self> {
        // 1. Opportunistic ONNX Int8 quantized vector acceleration
        if let Some(onnx) = try_load_onnx_quantized() {
            info!(
                "EmbeddingModel active with ONNX Int8 acceleration on {}",
                onnx.device_name()
            );
            let (device, _) = super::device::resolve_optimal_device();
            return Ok(Self {
                backend: EmbeddingBackend::OnnxInt8(Box::new(onnx)),
                device,
            });
        }

        // 2. Pure-Rust Candle BERT baseline fallback
        let inner = CandleBertInner::load_or_download()?;
        let device = inner.device.clone();
        Ok(Self {
            backend: EmbeddingBackend::CandleBert(Box::new(inner)),
            device,
        })
    }

    pub fn device_name(&self) -> &'static str {
        self.backend.device_name()
    }

    pub fn model_id(&self) -> &str {
        self.backend.model_id()
    }

    pub fn embed_text(&self, text: &str, prefix: Option<&str>) -> Result<Vec<f32>> {
        self.backend.embed_text(text, prefix)
    }

    pub fn embed_batch(
        &self,
        texts: &[&str],
        prefix: Option<&str>,
        batch_size: usize,
    ) -> Result<Vec<Vec<f32>>> {
        self.backend.embed_batch(texts, prefix, batch_size)
    }
}

pub(crate) fn derive_custom_model_id(path: &std::path::Path) -> String {
    let dir_for_name = if path.is_file()
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("onnx"))
    {
        path.parent()
    } else {
        Some(path)
    };
    if let Some(dir) = dir_for_name {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.eq_ignore_ascii_case("onnx") {
            if let Some(gp_name) = dir.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str())
                && !gp_name.is_empty()
            {
                return gp_name.to_string();
            }
        } else if !name.is_empty() {
            return name.to_string();
        }
    }
    path.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("custom-onnx")
        .to_string()
}

pub(crate) fn infer_custom_onnx_options(path: &std::path::Path) -> OnnxLoadOptions {
    let lower = path.to_string_lossy().to_lowercase();
    let model_id = if lower.contains("arctic") {
        DEFAULT_EMBEDDING_MODEL_ID.to_string()
    } else {
        derive_custom_model_id(path)
    };
    if lower.contains("e5") {
        OnnxLoadOptions {
            model_id,
            pooling: PoolingMode::Mean,
            prompt_style: PromptStyle::E5Prefix,
            max_length: 512,
        }
    } else if lower.contains("bge") || lower.contains("arctic") {
        OnnxLoadOptions {
            model_id,
            pooling: PoolingMode::Cls,
            prompt_style: PromptStyle::ArcticQuery,
            max_length: 512,
        }
    } else {
        OnnxLoadOptions {
            model_id,
            pooling: PoolingMode::Mean,
            prompt_style: PromptStyle::None,
            max_length: 512,
        }
    }
}

fn try_load_onnx_quantized() -> Option<OnnxQuantizedModel> {
    if !super::providers::ensure_onnx_runtime_ready() {
        return None;
    }

    // 1. Check custom path via environment variable
    if let Ok(env_path) = std::env::var("AGENT_GUIDANCE_ONNX_PATH") {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            let p = super::code_model::expand_tilde(trimmed);
            let opts = infer_custom_onnx_options(&p);
            match OnnxQuantizedModel::load_from_dir_with_options(&p, opts) {
                Ok(model) => return Some(model),
                Err(e) if p.exists() => {
                    tracing::warn!("ONNX embedding load failed for {:?}: {} — falling back to Candle BERT", p, e);
                }
                Err(_) => {}
            }
        }
    }

    // 2. Check local data directory (~/.agent-guidance/models/)
    if let Some(home) = dirs::home_dir() {
        let p = home.join(".agent-guidance").join("models");
        match OnnxQuantizedModel::load_from_dir(&p) {
            Ok(model) => return Some(model),
            Err(e) if p.exists() => {
                tracing::warn!("ONNX embedding load failed for {:?}: {} — falling back to Candle BERT", p, e);
            }
            Err(_) => {}
        }
    }

    // 3. Check HuggingFace hub cache for default Arctic ONNX export only (matches precomputed_vectors.bin)
    for repo_name in onnx_hf_fallback_repos() {
        if let Some((onnx_path, tok_path)) = find_hf_onnx_files_in_repo(&Cache::from_env(), repo_name) {
            match OnnxQuantizedModel::load_from_files(
                &onnx_path,
                &tok_path,
                OnnxLoadOptions::arctic_default(),
            ) {
                Ok(model) => return Some(model),
                Err(e) => {
                    tracing::warn!(
                        "ONNX embedding load failed for {:?}: {} — falling back to Candle BERT",
                        onnx_path,
                        e
                    );
                }
            }
        }
    }

    None
}
