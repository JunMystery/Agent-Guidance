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

pub(crate) const DEFAULT_EMBEDDING_MODEL_ID: &str = "jina-embeddings-v2-base-code";
pub(crate) const DEFAULT_EMBEDDING_HF_REPO: &str = "jinaai/jina-embeddings-v2-base-code";
pub(crate) const DEFAULT_EMBEDDING_ONNX_FILE: &str = "onnx/model_quantized.onnx";
pub(crate) const DEFAULT_EMBEDDING_DIM: usize = 768;
pub(crate) const LEGACY_ARCTIC_MODEL_ID: &str = "snowflake-arctic-embed-s";
pub(crate) const LEGACY_ARCTIC_HF_REPO: &str = "Snowflake/snowflake-arctic-embed-s";
pub(crate) const LEGACY_ARCTIC_ONNX_FILE: &str = "onnx/model_int8.onnx";
pub(crate) const ARCTIC_QUERY_PREFIX: &str = "Represent this sentence for searching relevant passages: ";

pub(crate) fn resolved_embedding_hf_repo() -> String {
    resolved_embedding_hf_repo_from(&crate::config::current_config().ml)
}

pub(crate) fn resolved_embedding_hf_repo_from(ml: &crate::config::GlobalMlConfig) -> String {
    if let Ok(env_repo) = std::env::var("AGENT_GUIDANCE_EMBEDDING_HF_REPO") {
        let trimmed = env_repo.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(repo) = ml.embedding_repo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return repo.to_string();
    }
    if let Some(preset_id) = ml.embedding_preset.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && let Some(preset) = crate::ml::presets::find_embedding_preset(preset_id)
    {
        return preset.hf_repo.to_string();
    }
    DEFAULT_EMBEDDING_HF_REPO.to_string()
}

pub(crate) fn config_embedding_onnx_file_opt(
    ml: &crate::config::GlobalMlConfig,
    repo: &str,
) -> Option<String> {
    if let Some(file) = ml
        .embedding_onnx_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(file.to_string());
    }
    if let Some(preset_id) = ml.embedding_preset.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && let Some(preset) = crate::ml::presets::find_embedding_preset(preset_id)
        && preset.hf_repo.eq_ignore_ascii_case(repo)
    {
        return Some(preset.onnx_file.to_string());
    }
    crate::ml::presets::default_onnx_file_for_repo(repo, false).map(str::to_string)
}

pub(crate) fn resolved_embedding_onnx_file_opt_from(
    ml: &crate::config::GlobalMlConfig,
    repo: &str,
) -> Option<String> {
    if let Ok(env_file) = std::env::var("AGENT_GUIDANCE_EMBEDDING_ONNX_FILE") {
        let trimmed = env_file.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    config_embedding_onnx_file_opt(ml, repo)
}

pub(crate) fn resolved_embedding_onnx_file() -> Option<String> {
    let ml = &crate::config::current_config().ml;
    let repo = resolved_embedding_hf_repo_from(ml);
    resolved_embedding_onnx_file_opt_from(ml, &repo)
}

fn parse_pooling_override(raw: Option<&str>) -> Option<PoolingMode> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "mean" => Some(PoolingMode::Mean),
        "cls" => Some(PoolingMode::Cls),
        _ => None,
    }
}

fn parse_prompt_style_override(raw: Option<&str>) -> Option<PromptStyle> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "none" => Some(PromptStyle::None),
        "arctic" | "arctic_query" => Some(PromptStyle::ArcticQuery),
        "e5" | "e5_prefix" => Some(PromptStyle::E5Prefix),
        _ => None,
    }
}

pub(crate) fn build_embedding_options_for_config(
    ml: &crate::config::GlobalMlConfig,
    hint_path: &std::path::Path,
) -> OnnxLoadOptions {
    let mut opts = if hint_path
        .to_string_lossy()
        .eq_ignore_ascii_case(DEFAULT_EMBEDDING_HF_REPO)
    {
        OnnxLoadOptions::jina_code_default()
    } else {
        infer_custom_onnx_options(hint_path)
    };
    if let Some(preset_id) = ml.embedding_preset.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && let Some(preset) = crate::ml::presets::find_embedding_preset(preset_id)
    {
        if let Some(p) = parse_pooling_override(preset.pooling) {
            opts.pooling = p;
        }
        if let Some(ps) = parse_prompt_style_override(preset.prompt_style) {
            opts.prompt_style = ps;
        }
        if preset.id == "jina-code-int8" || preset.id == "jina-code-fp16" || preset.id == "jina-code-fp32" {
            opts.model_id = DEFAULT_EMBEDDING_MODEL_ID.to_string();
        } else if preset.id == "arctic-s-int8" {
            opts.model_id = LEGACY_ARCTIC_MODEL_ID.to_string();
        }
    }
    if let Some(p) = parse_pooling_override(ml.embedding_pooling.as_deref()) {
        opts.pooling = p;
    }
    if let Some(ps) = parse_prompt_style_override(ml.embedding_prompt_style.as_deref()) {
        opts.prompt_style = ps;
    }
    if let Some(max_len) = ml.embedding_max_length {
        opts.max_length = max_len.clamp(128, 2048);
    }
    opts
}

pub(crate) fn is_default_embedding_config(ml: &crate::config::GlobalMlConfig) -> bool {
    let has_env = std::env::var("AGENT_GUIDANCE_ONNX_PATH")
        .ok()
        .is_some_and(|s| !s.trim().is_empty())
        || std::env::var("AGENT_GUIDANCE_EMBEDDING_HF_REPO")
            .ok()
            .is_some_and(|s| !s.trim().is_empty());
    if has_env {
        return false;
    }
    if ml.embedding_local_path.as_deref().is_some_and(|s| !s.trim().is_empty()) {
        return false;
    }
    if ml.embedding_repo.as_deref().is_some_and(|s| {
        let t = s.trim();
        !t.is_empty() && !t.eq_ignore_ascii_case(DEFAULT_EMBEDDING_HF_REPO)
    }) {
        return false;
    }
    ml.embedding_preset
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none_or(|id| {
            matches!(
                id.to_ascii_lowercase().as_str(),
                "jina-code-int8" | "jina-code-fp16" | "jina-code-fp32"
            )
        })
}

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

#[cfg(test)]
pub(crate) fn onnx_hf_fallback_repos() -> &'static [&'static str] {
    &[DEFAULT_EMBEDDING_HF_REPO, LEGACY_ARCTIC_HF_REPO]
}

const HF_ONNX_MODEL_CANDIDATES: &[&str] = &[
    "onnx/model_quantized.onnx",
    "onnx/model_int8.onnx",
    "onnx/model_uint8.onnx",
    "onnx/model_fp16.onnx",
    "onnx/model.onnx",
    "model_quantized.onnx",
    "model_int8.onnx",
    "model_uint8.onnx",
    "model_fp16.onnx",
    "model.onnx",
];

pub(crate) fn find_hf_onnx_files_in_repo_preferred(
    cache: &Cache,
    repo_name: &str,
    preferred_file: Option<&str>,
) -> Option<(PathBuf, PathBuf)> {
    let repo = Repo::new(repo_name.to_string(), RepoType::Model);
    let cache_repo = cache.repo(repo);
    let tokenizer = cache_repo
        .get("tokenizer.json")
        .or_else(|| cache_repo.get("onnx/tokenizer.json"))?;
    if let Some(pref) = preferred_file.map(str::trim).filter(|s| !s.is_empty())
        && let Some(onnx) = cache_repo.get(pref)
    {
        return Some((onnx, tokenizer));
    }
    for candidate in HF_ONNX_MODEL_CANDIDATES {
        if let Some(onnx) = cache_repo.get(candidate) {
            return Some((onnx, tokenizer));
        }
    }
    None
}

pub(crate) fn find_hf_onnx_files_in_repo_exact(
    cache: &Cache,
    repo_name: &str,
    exact_file: &str,
) -> Option<(PathBuf, PathBuf)> {
    let repo = Repo::new(repo_name.to_string(), RepoType::Model);
    let cache_repo = cache.repo(repo);
    let tokenizer = cache_repo
        .get("tokenizer.json")
        .or_else(|| cache_repo.get("onnx/tokenizer.json"))?;
    let onnx = cache_repo.get(exact_file.trim())?;
    Some((onnx, tokenizer))
}

pub(crate) fn find_hf_onnx_files_in_repo(cache: &Cache, repo_name: &str) -> Option<(PathBuf, PathBuf)> {
    find_hf_onnx_files_in_repo_preferred(cache, repo_name, None)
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
        let cfg = crate::config::current_config();
        Self::load_with_ml_config(&cfg.ml)
    }

    pub fn load_with_ml_config(ml: &crate::config::GlobalMlConfig) -> Result<Self> {
        // 1. Opportunistic ONNX quantized/FP16/FP32 vector acceleration
        if let Some(onnx) = try_load_onnx_quantized(ml) {
            info!(
                "EmbeddingModel active with ONNX acceleration ({}, {}) on {}",
                onnx.model_id(),
                onnx.precision(),
                onnx.device_name()
            );
            let (device, _) = super::device::resolve_optimal_device();
            return Ok(Self {
                backend: EmbeddingBackend::OnnxInt8(Box::new(onnx)),
                device,
            });
        }

        // 2. Pure-Rust Candle BERT baseline fallback (legacy Arctic BERT only)
        let inner = CandleBertInner::load_or_download()?;
        let device = inner.device.clone();
        Ok(Self {
            backend: EmbeddingBackend::CandleBert(Box::new(inner)),
            device,
        })
    }

    /// Loads ONLY the model specified by `ml` (no fallback to legacy Arctic) and runs a smoke test.
    pub fn load_strict_for_ml_config(ml: &crate::config::GlobalMlConfig) -> Result<Self> {
        if !super::providers::ensure_onnx_runtime_ready() {
            anyhow::bail!(
                "ONNX Runtime is not installed. Run 'agent-guidance --setup-runtime' first."
            );
        }
        let onnx = if let Some(local_raw) = ml
            .embedding_local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let p = super::code_model::expand_tilde(local_raw);
            let opts = build_embedding_options_for_config(ml, &p);
            OnnxQuantizedModel::load_from_dir_with_options(&p, opts)?
        } else {
            let repo = if let Some(r) = ml.embedding_repo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                r.to_string()
            } else if let Some(pid) = ml.embedding_preset.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                crate::ml::presets::find_embedding_preset(pid)
                    .map(|p| p.hf_repo.to_string())
                    .ok_or_else(|| anyhow::anyhow!("Unknown embedding preset '{}'", pid))?
            } else {
                DEFAULT_EMBEDDING_HF_REPO.to_string()
            };
            let pref = config_embedding_onnx_file_opt(ml, &repo);
            let cache = Cache::from_env();
            let found = match pref.as_deref() {
                Some(exact) => find_hf_onnx_files_in_repo_exact(&cache, &repo, exact),
                None => find_hf_onnx_files_in_repo_preferred(&cache, &repo, None),
            };
            let (onnx_path, tok_path) = found.ok_or_else(|| {
                anyhow::anyhow!(
                    "Model '{}' ({}) not found in local Hugging Face cache.",
                    repo,
                    pref.as_deref().unwrap_or("auto")
                )
            })?;
            let opts = build_embedding_options_for_config(ml, std::path::Path::new(&repo));
            OnnxQuantizedModel::load_from_files(&onnx_path, &tok_path, opts)?
        };
        let smoke = onnx.embed_text("health check", Some("query"))?;
        if smoke.is_empty() || smoke.iter().any(|v| !v.is_finite()) {
            anyhow::bail!("Smoke check failed: embedding model returned invalid vector values.");
        }
        let (device, _) = super::device::resolve_optimal_device();
        Ok(Self {
            backend: EmbeddingBackend::OnnxInt8(Box::new(onnx)),
            device,
        })
    }

    pub fn device_name(&self) -> &'static str {
        self.backend.device_name()
    }

    pub fn model_id(&self) -> &str {
        self.backend.model_id()
    }

    pub fn precision(&self) -> &str {
        self.backend.precision()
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
        LEGACY_ARCTIC_MODEL_ID.to_string()
    } else if lower.contains("jina-embeddings-v2-base-code") {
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
    } else if lower.contains("bge-m3") {
        // BGE-M3 uses CLS pooling with no query prefix.
        OnnxLoadOptions {
            model_id,
            pooling: PoolingMode::Cls,
            prompt_style: PromptStyle::None,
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

fn try_load_onnx_quantized(ml: &crate::config::GlobalMlConfig) -> Option<OnnxQuantizedModel> {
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
                    tracing::warn!("ONNX embedding load failed for {:?}: {} — falling back to config / HF cache", p, e);
                }
                Err(_) => {}
            }
        }
    }

    // 2. Check custom local path configured in config.toml [ml]
    if let Some(local_raw) = ml
        .embedding_local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = super::code_model::expand_tilde(local_raw);
        let opts = build_embedding_options_for_config(ml, &p);
        match OnnxQuantizedModel::load_from_dir_with_options(&p, opts) {
            Ok(model) => return Some(model),
            Err(e) => {
                tracing::warn!("Configured local embedding load failed for {:?}: {} — falling back", p, e);
            }
        }
    }

    // 3. If an explicit HF model/preset is configured, probe it BEFORE legacy ~/.agent-guidance/models/
    let explicit_hf_configured = std::env::var("AGENT_GUIDANCE_EMBEDDING_HF_REPO")
        .ok()
        .is_some_and(|s| !s.trim().is_empty())
        || ml.embedding_repo.as_deref().is_some_and(|s| !s.trim().is_empty())
        || ml.embedding_preset.as_deref().is_some_and(|s| !s.trim().is_empty());
    let cache = Cache::from_env();
    let configured_repo = resolved_embedding_hf_repo_from(ml);
    let preferred_file = resolved_embedding_onnx_file_opt_from(ml, &configured_repo);
    if explicit_hf_configured {
        let primary_opts = build_embedding_options_for_config(ml, std::path::Path::new(&configured_repo));
        let found = match preferred_file.as_deref() {
            Some(exact) => find_hf_onnx_files_in_repo_exact(&cache, &configured_repo, exact),
            None => find_hf_onnx_files_in_repo_preferred(&cache, &configured_repo, None),
        };
        if let Some((onnx_path, tok_path)) = found {
            match OnnxQuantizedModel::load_from_files(&onnx_path, &tok_path, primary_opts) {
                Ok(model) => return Some(model),
                Err(e) => {
                    tracing::warn!(
                        "Configured ONNX embedding load failed for {:?} ({}): {}",
                        onnx_path,
                        configured_repo,
                        e
                    );
                }
            }
        }
    }

    // 4. Check local data directory (~/.agent-guidance/models/)
    if let Some(home) = dirs::home_dir() {
        let p = home.join(".agent-guidance").join("models");
        match OnnxQuantizedModel::load_from_dir(&p) {
            Ok(model) => return Some(model),
            Err(e) if p.exists() => {
                tracing::warn!("ONNX embedding load failed for {:?}: {} — falling back to HF cache / legacy Arctic", p, e);
            }
            Err(_) => {}
        }
    }

    // 5. Check HuggingFace hub cache: configured repo/preset first, then default Jina, then legacy Arctic
    let mut probe_repos: Vec<(String, Option<String>, OnnxLoadOptions)> = Vec::new();
    if !explicit_hf_configured {
        let primary_opts = build_embedding_options_for_config(ml, std::path::Path::new(&configured_repo));
        probe_repos.push((configured_repo.clone(), preferred_file, primary_opts));
    }
    if !configured_repo.eq_ignore_ascii_case(DEFAULT_EMBEDDING_HF_REPO) {
        probe_repos.push((
            DEFAULT_EMBEDDING_HF_REPO.to_string(),
            Some(DEFAULT_EMBEDDING_ONNX_FILE.to_string()),
            OnnxLoadOptions::jina_code_default(),
        ));
    }
    if !configured_repo.eq_ignore_ascii_case(LEGACY_ARCTIC_HF_REPO) {
        probe_repos.push((
            LEGACY_ARCTIC_HF_REPO.to_string(),
            Some(LEGACY_ARCTIC_ONNX_FILE.to_string()),
            OnnxLoadOptions::arctic_default(),
        ));
    }
    for (repo_name, pref, opts) in probe_repos {
        if let Some((onnx_path, tok_path)) =
            find_hf_onnx_files_in_repo_preferred(&cache, &repo_name, pref.as_deref())
        {
            match OnnxQuantizedModel::load_from_files(&onnx_path, &tok_path, opts) {
                Ok(model) => return Some(model),
                Err(e) => {
                    tracing::warn!(
                        "ONNX embedding load failed for {:?} ({}): {}",
                        onnx_path,
                        repo_name,
                        e
                    );
                }
            }
        }
    }

    None
}
