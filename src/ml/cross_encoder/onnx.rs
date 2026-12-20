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

pub(crate) const DEFAULT_RERANKER_HF_REPO: &str = "cross-encoder/ms-marco-MiniLM-L-6-v2";
pub(crate) const DEFAULT_RERANKER_MODEL_ID: &str = "ms-marco-MiniLM-L-6-v2";

pub(crate) fn default_reranker_onnx_file() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "onnx/model_qint8_arm64.onnx"
    } else {
        "onnx/model_quint8_avx2.onnx"
    }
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
    has_token_type_ids: bool,
    pad_token_id: i64,
    output_name: String,
    is_multilingual: bool,
}

impl OnnxCrossEncoder {
    pub(crate) fn try_load() -> Option<Self> {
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
                        tracing::warn!("ONNX reranker load failed for {:?}: {} — falling back to Candle BERT", p, e);
                    }
                    Err(_) => {}
                }
            }
        }

        if let Some(home) = dirs::home_dir() {
            let local_dir = home.join(".agent-guidance").join("models").join("reranker");
            match Self::load_from_dir(&local_dir, None) {
                Ok(model) => return Some(model),
                Err(e) if local_dir.exists() => {
                    tracing::warn!("ONNX reranker load failed for {:?}: {} — falling back to Candle BERT", local_dir, e);
                }
                Err(_) => {}
            }
        }

        if let Some((onnx_path, tok_path)) = find_hf_reranker_files(&Cache::from_env()) {
            match Self::load_from_files(
                &onnx_path,
                &tok_path,
                DEFAULT_RERANKER_MODEL_ID.to_string(),
                false,
            ) {
                Ok(model) => return Some(model),
                Err(e) => {
                    tracing::warn!("ONNX reranker load failed for {:?}: {} — falling back to Candle BERT", onnx_path, e);
                }
            }
        }

        None
    }

    pub(crate) fn load_from_dir(dir: &Path, explicit_id: Option<&str>) -> Result<Self> {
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
        Self::load_from_files(&onnx_path, &tokenizer_path, model_id, is_multi)
    }

    pub(crate) fn load_from_files(
        onnx_path: &Path,
        tokenizer_path: &Path,
        model_id: String,
        is_multilingual: bool,
    ) -> Result<Self> {
        let mut tokenizer = Tokenizer::from_file(tokenizer_path)
            .map_err(|e| anyhow::anyhow!("Tokenizer load error: {}", e))?;
        let max_len = super::resolve_reranker_max_len();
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
            "ONNX CrossEncoder active with '{}' on {} (multilingual: {})",
            model_id, prov_name, is_multilingual
        );

        Ok(Self {
            session: Mutex::new(session),
            tokenizer,
            has_token_type_ids,
            pad_token_id,
            output_name,
            is_multilingual,
        })
    }

    pub(crate) fn is_multilingual(&self) -> bool {
        self.is_multilingual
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

fn find_hf_reranker_files(cache: &Cache) -> Option<(PathBuf, PathBuf)> {
    let repo = Repo::new(DEFAULT_RERANKER_HF_REPO.to_string(), RepoType::Model);
    let cache_repo = cache.repo(repo);
    let tokenizer = cache_repo
        .get("tokenizer.json")
        .or_else(|| cache_repo.get("onnx/tokenizer.json"))?;

    let candidates = [
        default_reranker_onnx_file(),
        "onnx/model_quint8_avx2.onnx",
        "onnx/model_qint8_arm64.onnx",
        "onnx/model_qint8_avx512_vnni.onnx",
        "onnx/model_quantized.onnx",
        "onnx/model_int8.onnx",
        "onnx/model.onnx",
        "model_quantized.onnx",
        "model_int8.onnx",
        "model.onnx",
    ];
    for file in candidates {
        if let Some(onnx) = cache_repo.get(file) {
            return Some((onnx, tokenizer));
        }
    }
    None
}
