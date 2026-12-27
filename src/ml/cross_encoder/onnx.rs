//! Int8 Quantized ONNX Cross-Encoder Engine
//!
//! Runs ultra-fast pairwise reranking via ONNX Runtime (`ms-marco-MiniLM-L-6-v2`
//! Int8 or custom multilingual/bge reranker via `AGENT_GUIDANCE_RERANKER_ONNX_PATH`).

use anyhow::Result;
use hf_hub::{Cache, Repo, RepoType};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokenizers::Tokenizer;
use tracing::info;

use crate::ml::embeddings::providers::load_onnx_session_with_fallback;

pub(crate) const DEFAULT_RERANKER_HF_REPO: &str = "Xenova/bge-reranker-base";
pub(crate) const DEFAULT_RERANKER_MODEL_ID: &str = "bge-reranker-base";
pub(crate) const DEFAULT_RERANKER_ONNX_FILE: &str = "onnx/model_int8.onnx";
pub(crate) const OFFICIAL_RERANKER_HF_REPO: &str = "BAAI/bge-reranker-base";
pub(crate) const LEGACY_RERANKER_HF_REPO: &str = "cross-encoder/ms-marco-MiniLM-L-6-v2";
pub(crate) const LEGACY_RERANKER_MODEL_ID: &str = "ms-marco-MiniLM-L-6-v2";

pub(crate) fn resolved_reranker_hf_repo() -> String {
    resolved_reranker_hf_repo_from(&crate::config::current_config().ml)
}

pub(crate) fn resolved_reranker_hf_repo_from(ml: &crate::config::GlobalMlConfig) -> String {
    if let Ok(env_repo) = std::env::var("AGENT_GUIDANCE_RERANKER_HF_REPO") {
        let trimmed = env_repo.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(repo) = ml.reranker_repo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return repo.to_string();
    }
    if let Some(preset_id) = ml.reranker_preset.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && let Some(preset) = crate::ml::presets::find_reranker_preset(preset_id)
    {
        return preset.hf_repo.to_string();
    }
    DEFAULT_RERANKER_HF_REPO.to_string()
}

pub(crate) fn config_reranker_onnx_file_opt(
    ml: &crate::config::GlobalMlConfig,
    repo: &str,
) -> Option<String> {
    if let Some(file) = ml
        .reranker_onnx_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(file.to_string());
    }
    if let Some(preset_id) = ml.reranker_preset.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && let Some(preset) = crate::ml::presets::find_reranker_preset(preset_id)
        && preset.hf_repo.eq_ignore_ascii_case(repo)
    {
        return Some(preset.onnx_file.to_string());
    }
    crate::ml::presets::default_onnx_file_for_repo(repo, true).map(str::to_string)
}

pub(crate) fn resolved_reranker_onnx_file_opt_from(
    ml: &crate::config::GlobalMlConfig,
    repo: &str,
) -> Option<String> {
    if let Ok(env_file) = std::env::var("AGENT_GUIDANCE_RERANKER_ONNX_FILE") {
        let trimmed = env_file.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    config_reranker_onnx_file_opt(ml, repo)
}

pub(crate) fn resolved_reranker_onnx_file() -> Option<String> {
    let ml = &crate::config::current_config().ml;
    let repo = resolved_reranker_hf_repo_from(ml);
    resolved_reranker_onnx_file_opt_from(ml, &repo)
}

pub(crate) fn default_reranker_onnx_file() -> &'static str {
    DEFAULT_RERANKER_ONNX_FILE
}

pub(crate) fn infer_is_multilingual(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["mmarco", "mminilm", "multilingual", "bge-reranker-v2-m3", "v2-m3"]
        .iter()
        .any(|tag| lower.contains(tag))
}

pub(crate) struct OnnxCrossEncoder {
    session: Mutex<ort::session::Session>,
    tokenizer: Tokenizer,
    model_id: String,
    precision: String,
    device_name: &'static str,
    has_token_type_ids: bool,
    pad_token_id: i64,
    output_name: String,
    is_multilingual: bool,
}

impl OnnxCrossEncoder {
    pub(crate) fn try_load(ml: &crate::config::GlobalMlConfig) -> Option<Self> {
        if !crate::ml::embeddings::providers::ensure_onnx_runtime_ready() {
            return None;
        }

        if let Ok(env_path) = std::env::var("AGENT_GUIDANCE_RERANKER_ONNX_PATH") {
            let trimmed = env_path.trim();
            if !trimmed.is_empty() {
                let p = crate::ml::embeddings::code_model::expand_tilde(trimmed);
                match Self::load_from_dir(&p, None) {
                    Ok(model) => return Some(model),
                    Err(e) if p.exists() => {
                        tracing::warn!("ONNX reranker load failed for {:?}: {} — falling back", p, e);
                    }
                    Err(_) => {}
                }
            }
        }

        if let Some(local_raw) = ml
            .reranker_local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let p = crate::ml::embeddings::code_model::expand_tilde(local_raw);
            match Self::load_from_dir(&p, None) {
                Ok(model) => return Some(model),
                Err(e) => {
                    tracing::warn!("Configured local reranker load failed for {:?}: {} — falling back", p, e);
                }
            }
        }

        // If an explicit HF reranker/preset is configured, probe it BEFORE legacy ~/.agent-guidance/models/reranker/
        let explicit_hf_configured = std::env::var("AGENT_GUIDANCE_RERANKER_HF_REPO")
            .ok()
            .is_some_and(|s| !s.trim().is_empty())
            || ml.reranker_repo.as_deref().is_some_and(|s| !s.trim().is_empty())
            || ml.reranker_preset.as_deref().is_some_and(|s| !s.trim().is_empty());
        let cache = Cache::from_env();
        if explicit_hf_configured {
            let repo = resolved_reranker_hf_repo_from(ml);
            let pref = resolved_reranker_onnx_file_opt_from(ml, &repo);
            if let Some((onnx_path, tok_path, model_id, is_multi)) =
                find_single_hf_reranker_files(&cache, &repo, pref.as_deref(), pref.is_some())
            {
                match Self::load_from_files(&onnx_path, &tok_path, model_id, is_multi, ml.reranker_max_length) {
                    Ok(model) => return Some(model),
                    Err(e) => {
                        tracing::warn!("Configured ONNX reranker load failed for {:?} ({}): {}", onnx_path, repo, e);
                    }
                }
            }
        }

        if let Some(home) = dirs::home_dir() {
            let local_dir = home.join(".agent-guidance").join("models").join("reranker");
            match Self::load_from_dir(&local_dir, None) {
                Ok(model) => return Some(model),
                Err(e) if local_dir.exists() => {
                    tracing::warn!("ONNX reranker load failed for {:?}: {} — falling back", local_dir, e);
                }
                Err(_) => {}
            }
        }

        if let Some((onnx_path, tok_path, model_id, is_multi)) =
            find_hf_reranker_files(&cache, ml)
        {
            match Self::load_from_files(&onnx_path, &tok_path, model_id, is_multi, ml.reranker_max_length) {
                Ok(model) => return Some(model),
                Err(e) => {
                    tracing::warn!("ONNX reranker load failed for {:?}: {} — falling back to legacy Candle BERT if cached", onnx_path, e);
                }
            }
        }

        None
    }

    pub(crate) fn load_strict_for_ml_config(ml: &crate::config::GlobalMlConfig) -> Result<Self> {
        if !crate::ml::embeddings::providers::ensure_onnx_runtime_ready() {
            anyhow::bail!(
                "ONNX Runtime is not installed. Run 'agent-guidance --setup-runtime' first."
            );
        }
        let model = if let Some(local_raw) = ml
            .reranker_local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let p = crate::ml::embeddings::code_model::expand_tilde(local_raw);
            Self::load_from_dir_with_max_len(&p, None, ml.reranker_max_length)?
        } else {
            let repo = if let Some(r) = ml.reranker_repo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                r.to_string()
            } else if let Some(pid) = ml.reranker_preset.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                crate::ml::presets::find_reranker_preset(pid)
                    .map(|p| p.hf_repo.to_string())
                    .ok_or_else(|| anyhow::anyhow!("Unknown reranker preset '{}'", pid))?
            } else {
                DEFAULT_RERANKER_HF_REPO.to_string()
            };
            let pref = config_reranker_onnx_file_opt(ml, &repo);
            let (onnx_path, tok_path, model_id, is_multi) =
                find_single_hf_reranker_files(&Cache::from_env(), &repo, pref.as_deref(), pref.is_some())
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Reranker '{}' ({}) not found in local Hugging Face cache.",
                            repo,
                            pref.as_deref().unwrap_or("auto")
                        )
                    })?;
            Self::load_from_files(&onnx_path, &tok_path, model_id, is_multi, ml.reranker_max_length)?
        };
        let smoke = model.score_batch("test", &["test"])?;
        if smoke.len() != 1 || !smoke[0].is_finite() {
            anyhow::bail!("Smoke check failed: reranker returned invalid score values.");
        }
        Ok(model)
    }

    pub(crate) fn load_from_dir(dir: &Path, explicit_id: Option<&str>) -> Result<Self> {
        Self::load_from_dir_with_max_len(dir, explicit_id, None)
    }

    pub(crate) fn load_from_dir_with_max_len(
        dir: &Path,
        explicit_id: Option<&str>,
        max_len_override: Option<usize>,
    ) -> Result<Self> {
        let onnx_path = discover_reranker_onnx(dir)?;
        let search_root = if dir.is_file() {
            dir.parent().unwrap_or(dir)
        } else {
            dir
        };
        let mut tok_candidates = vec![
            search_root.join("tokenizer.json"),
            search_root.join("onnx").join("tokenizer.json"),
        ];
        if dir.is_file()
            && let Some(grandparent) = search_root.parent()
        {
            tok_candidates.push(grandparent.join("tokenizer.json"));
        }
        let tokenizer_path = tok_candidates
            .into_iter()
            .find(|p| p.exists())
            .ok_or_else(|| anyhow::anyhow!("Reranker tokenizer missing in {:?}", dir))?;

        let model_id = explicit_id
            .map(str::to_string)
            .or_else(|| {
                onnx_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| DEFAULT_RERANKER_MODEL_ID.to_string());
        let is_multi = infer_is_multilingual(&onnx_path.to_string_lossy())
            || infer_is_multilingual(&model_id);
        Self::load_from_files(&onnx_path, &tokenizer_path, model_id, is_multi, max_len_override)
    }

    pub(crate) fn load_from_files(
        onnx_path: &Path,
        tokenizer_path: &Path,
        model_id: String,
        is_multilingual: bool,
        max_len_override: Option<usize>,
    ) -> Result<Self> {
        let mut tokenizer = Tokenizer::from_file(tokenizer_path)
            .map_err(|e| anyhow::anyhow!("Tokenizer load error: {}", e))?;
        let max_len = super::resolve_reranker_max_len_with_override(max_len_override);
        tokenizer
            .with_truncation(Some(tokenizers::TruncationParams {
                max_length: max_len,
                ..Default::default()
            }))
            .map_err(|e| anyhow::anyhow!("Tokenizer truncation config error: {}", e))?;
        tokenizer.with_padding(None);

        let pad_token_id = tokenizer
            .token_to_id("<pad>")
            .or_else(|| tokenizer.token_to_id("[PAD]"))
            .unwrap_or(0) as i64;

        let (session, provider) = load_onnx_session_with_fallback(onnx_path)?;
        let prov_name = provider.name();
        let precision = crate::ml::presets::infer_onnx_precision(
            onnx_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("model.onnx"),
        )
        .to_string();

        let has_token_type_ids = session.inputs().iter().any(|i| i.name() == "token_type_ids");
        let output_name = if session.outputs().iter().any(|o| o.name() == "logits") {
            "logits".to_string()
        } else {
            session
                .outputs()
                .first()
                .map(|o| o.name().to_string())
                .unwrap_or_else(|| "logits".to_string())
        };

        info!(
            "ONNX CrossEncoder active with '{}' ({}) on {} (multilingual: {})",
            model_id, precision, prov_name, is_multilingual
        );

        Ok(Self {
            session: Mutex::new(session),
            tokenizer,
            model_id,
            precision,
            device_name: prov_name,
            has_token_type_ids,
            pad_token_id,
            output_name,
            is_multilingual,
        })
    }

    pub(crate) fn is_multilingual(&self) -> bool {
        self.is_multilingual
    }

    pub(crate) fn model_id(&self) -> &str {
        &self.model_id
    }

    pub(crate) fn precision(&self) -> &str {
        &self.precision
    }

    pub(crate) fn device_name(&self) -> &'static str {
        self.device_name
    }

    pub(crate) fn score_batch(&self, query: &str, candidates: &[&str]) -> Result<Vec<f32>> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }

        let pairs: Vec<(&str, &str)> = candidates.iter().map(|c| (query, *c)).collect();
        let encodings = self
            .tokenizer
            .encode_batch(pairs, true)
            .map_err(|e| anyhow::anyhow!("Batch encoding error: {}", e))?;

        let b_size = encodings.len();
        let max_len = encodings.iter().map(|e| e.get_ids().len()).max().unwrap_or(0);
        if max_len == 0 {
            anyhow::bail!(
                "Batch tokenization produced empty sequences (max_len == 0) for {} inputs",
                b_size
            );
        }

        let mut batch_ids = vec![self.pad_token_id; b_size * max_len];
        let mut batch_mask = vec![0i64; b_size * max_len];
        let mut batch_types = vec![0i64; b_size * max_len];

        for (i, enc) in encodings.iter().enumerate() {
            let ids = enc.get_ids();
            let mask = enc.get_attention_mask();
            let types = enc.get_type_ids();
            let start = i * max_len;
            for j in 0..ids.len() {
                batch_ids[start + j] = ids[j] as i64;
                batch_mask[start + j] = mask[j] as i64;
                batch_types[start + j] = types.get(j).copied().unwrap_or(0) as i64;
            }
        }

        let input_ids_tensor = ort::value::Value::from_array((vec![b_size, max_len], batch_ids))?;
        let attention_mask_tensor =
            ort::value::Value::from_array((vec![b_size, max_len], batch_mask))?;

        let mut session_guard = self
            .session
            .lock()
            .map_err(|_| anyhow::anyhow!("Reranker session lock poisoned"))?;
        let outputs = if self.has_token_type_ids {
            let token_type_tensor =
                ort::value::Value::from_array((vec![b_size, max_len], batch_types))?;
            let inputs = ort::inputs! {
                "input_ids" => input_ids_tensor,
                "attention_mask" => attention_mask_tensor,
                "token_type_ids" => token_type_tensor,
            };
            session_guard.run(inputs)?
        } else {
            let inputs = ort::inputs! {
                "input_ids" => input_ids_tensor,
                "attention_mask" => attention_mask_tensor,
            };
            session_guard.run(inputs)?
        };

        let output_tensor = outputs
            .get(&self.output_name)
            .or_else(|| outputs.get("logits"))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Reranker output tensor '{}' not found",
                    self.output_name
                )
            })?;
        let (shape, data) = output_tensor.try_extract_tensor::<f32>()?;
        extract_logits(shape, data, b_size)
    }
}

pub(crate) fn extract_logits(shape: &[i64], data: &[f32], b_size: usize) -> Result<Vec<f32>> {
    if b_size == 0 {
        return Ok(Vec::new());
    }
    match shape.len() {
        1 => {
            let dim0 = usize::try_from(shape[0])
                .map_err(|_| anyhow::anyhow!("Invalid 1D logit batch dim: {:?}", shape))?;
            if dim0 != b_size || data.len() < b_size {
                anyhow::bail!("Logits 1D mismatch: shape={:?}, data_len={}", shape, data.len());
            }
            Ok(data[..b_size].to_vec())
        }
        2 => {
            let dim0 = usize::try_from(shape[0])
                .map_err(|_| anyhow::anyhow!("Invalid 2D logit batch dim: {:?}", shape))?;
            let cols = usize::try_from(shape[1])
                .map_err(|_| anyhow::anyhow!("Invalid 2D logit class dim: {:?}", shape))?;
            if dim0 != b_size || (cols != 1 && cols != 2) {
                anyhow::bail!("Unsupported 2D logit shape {:?} for batch {}", shape, b_size);
            }
            let expected = b_size
                .checked_mul(cols)
                .ok_or_else(|| anyhow::anyhow!("Logits size overflow: {:?}", shape))?;
            if data.len() < expected {
                anyhow::bail!("Logits buffer too small: len={}, expected>={}", data.len(), expected);
            }
            if cols == 1 {
                Ok(data[..b_size].to_vec())
            } else {
                Ok((0..b_size).map(|i| data[i * 2 + 1]).collect())
            }
        }
        _ => anyhow::bail!("Unsupported reranker logits rank: {:?}", shape),
    }
}

pub(crate) fn discover_reranker_onnx(dir: &Path) -> Result<PathBuf> {
    if dir.is_file() {
        let is_onnx = dir
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("onnx"));
        if !is_onnx {
            anyhow::bail!("Direct reranker path {:?} is not an .onnx file", dir);
        }
        return Ok(dir.to_path_buf());
    }
    let preferred = default_reranker_onnx_file()
        .strip_prefix("onnx/")
        .unwrap_or("model_quint8_avx2.onnx");
    let candidates = [
        preferred,
        "model_quantized.onnx",
        "model_int8.onnx",
        "model_quint8_avx2.onnx",
        "model_qint8_arm64.onnx",
        "model_qint8_avx512_vnni.onnx",
        "model_qint8_avx512.onnx",
        "model.onnx",
    ];
    for search_dir in [dir.to_path_buf(), dir.join("onnx")] {
        for name in candidates {
            let path = search_dir.join(name);
            if path.exists() {
                return Ok(path);
            }
        }
    }
    anyhow::bail!("No suitable ONNX reranker model found in {:?}", dir)
}

pub(crate) fn find_single_hf_reranker_files(
    cache: &Cache,
    repo_name: &str,
    preferred_file: Option<&str>,
    strict_preferred: bool,
) -> Option<(PathBuf, PathBuf, String, bool)> {
    const CANDIDATES: &[&str] = &[
        "onnx/model_int8.onnx",
        "onnx/model_quantized.onnx",
        "onnx/model_quint8_avx2.onnx",
        "onnx/model_qint8_arm64.onnx",
        "onnx/model_qint8_avx512_vnni.onnx",
        "onnx/model_fp16.onnx",
        "onnx/model.onnx",
        "model_int8.onnx",
        "model_quantized.onnx",
        "model_fp16.onnx",
        "model.onnx",
    ];
    let model_id = repo_name
        .rsplit('/')
        .next()
        .unwrap_or(DEFAULT_RERANKER_MODEL_ID)
        .to_string();
    let repo = Repo::new(repo_name.to_string(), RepoType::Model);
    let cache_repo = cache.repo(repo);
    let tokenizer = cache_repo
        .get("tokenizer.json")
        .or_else(|| cache_repo.get("onnx/tokenizer.json"))?;
    let is_multi = infer_is_multilingual(repo_name) || infer_is_multilingual(&model_id);
    if let Some(pf) = preferred_file.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(onnx) = cache_repo.get(pf) {
            return Some((onnx, tokenizer, model_id, is_multi));
        }
        if strict_preferred {
            return None;
        }
    }
    for file in CANDIDATES {
        if let Some(onnx) = cache_repo.get(file) {
            return Some((onnx, tokenizer, model_id, is_multi));
        }
    }
    None
}

fn find_hf_reranker_files(
    cache: &Cache,
    ml: &crate::config::GlobalMlConfig,
) -> Option<(PathBuf, PathBuf, String, bool)> {
    let configured_repo = resolved_reranker_hf_repo_from(ml);
    let configured_file = resolved_reranker_onnx_file_opt_from(ml, &configured_repo);
    let probe_order: Vec<(String, Option<String>)> = vec![
        (configured_repo, configured_file),
        (
            DEFAULT_RERANKER_HF_REPO.to_string(),
            Some(DEFAULT_RERANKER_ONNX_FILE.to_string()),
        ),
        (
            OFFICIAL_RERANKER_HF_REPO.to_string(),
            Some("onnx/model.onnx".to_string()),
        ),
        (LEGACY_RERANKER_HF_REPO.to_string(), None),
    ];

    let mut seen_repos = Vec::new();
    for (repo_name, pref) in probe_order {
        if seen_repos.iter().any(|r: &String| r.eq_ignore_ascii_case(&repo_name)) {
            continue;
        }
        seen_repos.push(repo_name.clone());
        if let Some(found) = find_single_hf_reranker_files(cache, &repo_name, pref.as_deref(), false) {
            return Some(found);
        }
    }
    None
}
