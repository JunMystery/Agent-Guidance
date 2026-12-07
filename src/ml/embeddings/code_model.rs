//! Optional Dedicated Code-Embedding ONNX Model Loader
//!
//! Allows repositories to configure a code-specialized ONNX model (such as
//! `jinaai/jina-embeddings-v2-base-code` or `nijaru/jina-code-int8`) for
//! `code_graph.db` symbol/chunk indexing & queries via `.agent-guidance.toml`
//! `[ml]` or environment variables, without changing the 384-dim skill catalog.

use hf_hub::Cache;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use super::cache::try_cached_model;
use super::model::{
    DEFAULT_EMBEDDING_MODEL_ID, PoolingMode, PromptStyle, find_hf_onnx_files_in_repo,
};
use super::quantized::{OnnxLoadOptions, OnnxQuantizedModel};
use crate::context::quality::config::load_project_config;

const MAX_CODE_MODELS_CACHED: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeEmbeddingSpec {
    pub cache_key: String,
    pub model_id: String,
    pub local_dir: Option<PathBuf>,
    pub hf_repo: Option<String>,
    pub pooling: PoolingMode,
    pub prompt_style: PromptStyle,
    pub max_length: usize,
}

static CODE_MODEL_CACHE: OnceLock<RwLock<HashMap<String, Option<Arc<OnnxQuantizedModel>>>>> =
    OnceLock::new();

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

fn infer_code_pooling(explicit: Option<&str>, hint: &str) -> PoolingMode {
    match explicit.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("cls") => PoolingMode::Cls,
        Some("mean") => PoolingMode::Mean,
        _ => {
            let lower = hint.to_lowercase();
            if lower.contains("arctic") || lower.contains("bge-") {
                PoolingMode::Cls
            } else {
                PoolingMode::Mean
            }
        }
    }
}

fn infer_code_prompt(explicit_prefix: Option<bool>, hint: &str) -> PromptStyle {
    match explicit_prefix {
        Some(true) => {
            let lower = hint.to_lowercase();
            if lower.contains("arctic") {
                PromptStyle::ArcticQuery
            } else {
                PromptStyle::E5Prefix
            }
        }
        Some(false) => PromptStyle::None,
        None => {
            let lower = hint.to_lowercase();
            if lower.contains("arctic") {
                PromptStyle::ArcticQuery
            } else if lower.contains("e5") {
                PromptStyle::E5Prefix
            } else {
                PromptStyle::None
            }
        }
    }
}

pub fn resolve_code_embedding_spec(proj_path: &Path) -> Option<CodeEmbeddingSpec> {
    let ml_cfg = load_project_config(proj_path).ml;
    let env_path = std::env::var("AGENT_GUIDANCE_CODE_ONNX_PATH")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_repo = std::env::var("AGENT_GUIDANCE_CODE_EMBEDDING_REPO")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let local_dir = ml_cfg
        .code_embedding_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(expand_tilde)
        .or_else(|| env_path.as_deref().map(expand_tilde));

    let hf_repo = ml_cfg
        .code_embedding_repo
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(env_repo);

    if local_dir.is_none() && hf_repo.is_none() {
        return None;
    }

    let hint = hf_repo
        .as_deref()
        .or_else(|| local_dir.as_ref().and_then(|p| p.to_str()))
        .unwrap_or("custom-code-onnx");

    let model_id = hf_repo
        .as_deref()
        .and_then(|r| r.rsplit('/').next())
        .or_else(|| {
            local_dir
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
        })
        .unwrap_or("custom-code-onnx")
        .to_string();

    let pooling = infer_code_pooling(ml_cfg.code_embedding_pooling.as_deref(), hint);
    let prompt_style = infer_code_prompt(ml_cfg.code_embedding_prefix, hint);
    let max_length = ml_cfg.code_embedding_max_length.unwrap_or(512).clamp(128, 2048);

    let cache_key = format!(
        "{}|{}|{:?}|{:?}|{}",
        local_dir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        hf_repo.as_deref().unwrap_or_default(),
        pooling,
        prompt_style,
        max_length
    );

    Some(CodeEmbeddingSpec {
        cache_key,
        model_id,
        local_dir,
        hf_repo,
        pooling,
        prompt_style,
        max_length,
    })
}

fn load_from_spec(spec: &CodeEmbeddingSpec) -> Option<Arc<OnnxQuantizedModel>> {
    let opts = OnnxLoadOptions {
        model_id: spec.model_id.clone(),
        pooling: spec.pooling,
        prompt_style: spec.prompt_style,
        max_length: spec.max_length,
    };

    if let Some(ref dir) = spec.local_dir
        && let Ok(model) = OnnxQuantizedModel::load_from_dir_with_options(dir, opts.clone())
    {
        return Some(Arc::new(model));
    }

    if let Some(ref repo) = spec.hf_repo
        && let Some((onnx_path, tok_path)) = find_hf_onnx_files_in_repo(&Cache::from_env(), repo)
        && let Ok(model) = OnnxQuantizedModel::load_from_files(&onnx_path, &tok_path, opts)
    {
        return Some(Arc::new(model));
    }

    None
}

pub fn try_code_embedding_model(proj_path: &Path) -> Option<Arc<OnnxQuantizedModel>> {
    let spec = resolve_code_embedding_spec(proj_path)?;
    let slot = CODE_MODEL_CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    if let Ok(guard) = slot.read()
        && let Some(cached) = guard.get(&spec.cache_key)
    {
        return cached.clone();
    }

    let loaded = load_from_spec(&spec);
    if let Ok(mut guard) = slot.write() {
        if guard.len() >= MAX_CODE_MODELS_CACHED
            && !guard.contains_key(&spec.cache_key)
            && let Some(evict) = guard.keys().next().cloned()
        {
            guard.remove(&evict);
        }
        guard.insert(spec.cache_key, loaded.clone());
    }
    loaded
}

pub fn active_code_embedding_model_id(proj_path: &Path) -> String {
    if let Some(model) = try_code_embedding_model(proj_path) {
        return model.model_id().to_string();
    }
    try_cached_model()
        .map(|m| m.model_id().to_string())
        .unwrap_or_else(|| DEFAULT_EMBEDDING_MODEL_ID.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_code_embedding_spec_from_toml_defaults_and_clamps() {
        let tmp = std::env::temp_dir().join(format!("ag_code_model_toml_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        assert!(resolve_code_embedding_spec(&tmp).is_none());

        std::fs::write(
            tmp.join(".agent-guidance.toml"),
            r#"
[ml]
code_embedding_repo = "nijaru/jina-code-int8"
code_embedding_max_length = 9999
"#,
        )
        .unwrap();

        let spec = resolve_code_embedding_spec(&tmp).expect("spec should resolve");
        assert_eq!(spec.model_id, "jina-code-int8");
        assert_eq!(spec.pooling, PoolingMode::Mean);
        assert_eq!(spec.prompt_style, PromptStyle::None);
        assert_eq!(spec.max_length, 2048);

        std::fs::write(
            tmp.join(".agent-guidance.toml"),
            r#"
[ml]
code_embedding_path = "~/.agent-guidance/models/code"
code_embedding_prefix = true
code_embedding_pooling = "cls"
code_embedding_max_length = 16
"#,
        )
        .unwrap();

        let spec2 = resolve_code_embedding_spec(&tmp).expect("path spec should resolve");
        assert_eq!(spec2.pooling, PoolingMode::Cls);
        assert_eq!(spec2.prompt_style, PromptStyle::E5Prefix);
        assert_eq!(spec2.max_length, 128);
        assert!(spec2.local_dir.is_some());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
