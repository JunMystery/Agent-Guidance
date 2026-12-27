//! Int8 Quantized ONNX Embedding Model Engine
//!
//! Provides ultra-fast embedding inference via ONNX Runtime with Int8 quantization,
//! supporting DirectML, CUDA, and CPU execution providers with dynamic batching.

use anyhow::Result;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokenizers::Tokenizer;
use tracing::info;

use super::model::{
    DEFAULT_EMBEDDING_MODEL_ID, LEGACY_ARCTIC_MODEL_ID, PoolingMode, PromptStyle,
    format_embedding_input, infer_custom_onnx_options,
};
use super::providers::{ExecutionProvider, load_onnx_session_with_fallback};

#[derive(Debug, Clone)]
pub struct OnnxLoadOptions {
    pub model_id: String,
    pub pooling: PoolingMode,
    pub prompt_style: PromptStyle,
    pub max_length: usize,
}

impl OnnxLoadOptions {
    pub fn jina_code_default() -> Self {
        Self {
            model_id: DEFAULT_EMBEDDING_MODEL_ID.to_string(),
            pooling: PoolingMode::Mean,
            prompt_style: PromptStyle::None,
            max_length: 512,
        }
    }

    pub fn primary_default() -> Self {
        Self::jina_code_default()
    }

    pub fn arctic_default() -> Self {
        Self {
            model_id: LEGACY_ARCTIC_MODEL_ID.to_string(),
            pooling: PoolingMode::Cls,
            prompt_style: PromptStyle::ArcticQuery,
            max_length: 512,
        }
    }
}

pub struct OnnxQuantizedModel {
    session: Mutex<ort::session::Session>,
    tokenizer: Tokenizer,
    pub provider: ExecutionProvider,
    pub model_id: String,
    pub precision: String,
    pub has_token_type_ids: bool,
    pub pad_token_id: i64,
    pub output_name: String,
    pub pooling: PoolingMode,
    pub prompt_style: PromptStyle,
}

impl OnnxQuantizedModel {
    pub fn load_from_dir(model_dir: &Path) -> Result<Self> {
        let (onnx_path, _) = Self::discover_model_file(model_dir)?;
        let lower = onnx_path.to_string_lossy().to_lowercase();
        let opts = if lower.contains("arctic") || lower.contains("bge") || lower.contains("e5") {
            infer_custom_onnx_options(&onnx_path)
        } else {
            OnnxLoadOptions::primary_default()
        };
        Self::load_from_dir_with_options(model_dir, opts)
    }

    pub fn load_from_dir_with_options(model_dir: &Path, opts: OnnxLoadOptions) -> Result<Self> {
        let (onnx_path, _) = Self::discover_model_file(model_dir)?;
        let search_root = if model_dir.is_file() {
            model_dir.parent().unwrap_or(model_dir)
        } else {
            model_dir
        };
        let mut tok_candidates = vec![
            search_root.join("tokenizer.json"),
            search_root.join("onnx").join("tokenizer.json"),
        ];
        if model_dir.is_file()
            && let Some(grandparent) = search_root.parent()
        {
            tok_candidates.push(grandparent.join("tokenizer.json"));
        }
        let tokenizer_path = tok_candidates
            .into_iter()
            .find(|p| p.exists())
            .ok_or_else(|| anyhow::anyhow!("Tokenizer missing in {:?}", model_dir))?;

        Self::load_from_files(&onnx_path, &tokenizer_path, opts)
    }

    pub fn load_from_files(
        onnx_path: &Path,
        tokenizer_path: &Path,
        opts: OnnxLoadOptions,
    ) -> Result<Self> {
        if !tokenizer_path.exists() {
            anyhow::bail!("Tokenizer missing at {:?}", tokenizer_path);
        }

        let mut tokenizer = Tokenizer::from_file(tokenizer_path)
            .map_err(|e| anyhow::anyhow!("Tokenizer load error: {}", e))?;
        let max_length = opts.max_length.clamp(128, 2048);
        tokenizer
            .with_truncation(Some(tokenizers::TruncationParams {
                max_length,
                ..Default::default()
            }))
            .map_err(|e| anyhow::anyhow!("Tokenizer truncation error: {}", e))?;
        tokenizer.with_padding(None);

        let pad_token_id = tokenizer
            .token_to_id("<pad>")
            .or_else(|| tokenizer.token_to_id("[PAD]"))
            .unwrap_or(0) as i64;

        let (session, provider) = load_onnx_session_with_fallback(onnx_path)?;
        let prov_name = provider.name();

        let has_token_type_ids = session.inputs().iter().any(|i| i.name() == "token_type_ids");
        let output_name = if session.outputs().iter().any(|o| o.name() == "last_hidden_state") {
            "last_hidden_state".to_string()
        } else if session.outputs().iter().any(|o| o.name() == "sentence_embedding") {
            "sentence_embedding".to_string()
        } else {
            session
                .outputs()
                .first()
                .map(|o| o.name().to_string())
                .unwrap_or_else(|| "last_hidden_state".to_string())
        };

        let model_name = onnx_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("model.onnx")
            .to_string();
        let precision = crate::ml::presets::infer_onnx_precision(&model_name).to_string();

        info!(
            "ONNX Engine initialized with '{}' on {} (precision: {}, Pooling: {:?})",
            model_name, prov_name, precision, opts.pooling
        );

        Ok(Self {
            session: Mutex::new(session),
            tokenizer,
            provider,
            model_id: opts.model_id,
            precision,
            has_token_type_ids,
            pad_token_id,
            output_name,
            pooling: opts.pooling,
            prompt_style: opts.prompt_style,
        })
    }

    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    pub fn precision(&self) -> &str {
        &self.precision
    }

    pub(crate) fn discover_model_file(model_dir: &Path) -> Result<(PathBuf, bool)> {
        if model_dir.is_file() {
            let is_onnx = model_dir
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("onnx"));
            if !is_onnx {
                anyhow::bail!("Direct model path {:?} is not an .onnx file", model_dir);
            }
            let lower_name = model_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_lowercase();
            let is_quantized = ["quantized", "int8", "uint8", "qint8", "quint8", "q8", "q4", "bnb4"]
                .iter()
                .any(|tag| lower_name.contains(tag));
            return Ok((model_dir.to_path_buf(), is_quantized));
        }

        let candidates: Vec<(&str, bool)> = if cfg!(target_arch = "aarch64") {
            vec![
                ("model_quantized.onnx", true),
                ("model_int8.onnx", true),
                ("model_uint8.onnx", true),
                ("model_qint8_arm64.onnx", true),
                ("model_quint8_avx2.onnx", true),
                ("model_qint8_avx512_vnni.onnx", true),
                ("model_qint8_avx512.onnx", true),
                ("bge-small-en-v1.5-q8.onnx", true),
                ("model_q8.onnx", true),
                ("model.onnx", false),
            ]
        } else {
            vec![
                ("model_quantized.onnx", true),
                ("model_int8.onnx", true),
                ("model_uint8.onnx", true),
                ("model_quint8_avx2.onnx", true),
                ("model_qint8_avx512_vnni.onnx", true),
                ("model_qint8_avx512.onnx", true),
                ("model_qint8_arm64.onnx", true),
                ("bge-small-en-v1.5-q8.onnx", true),
                ("model_q8.onnx", true),
                ("model.onnx", false),
            ]
        };

        for dir in [model_dir.to_path_buf(), model_dir.join("onnx")] {
            for (filename, quantized) in &candidates {
                let path = dir.join(filename);
                if path.exists() {
                    return Ok((path, *quantized));
                }
            }
        }

        anyhow::bail!("No suitable ONNX model file found in {:?}", model_dir)
    }

    pub fn device_name(&self) -> &'static str {
        self.provider.name()
    }

    pub fn embed_text(&self, text: &str, prefix: Option<&str>) -> Result<Vec<f32>> {
        let batch = self.embed_batch(&[text], prefix, 1)?;
        batch
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("Empty embedding generated"))
    }

    pub fn embed_batch(
        &self,
        texts: &[&str],
        prefix: Option<&str>,
        batch_size: usize,
    ) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }

        let chunk_size = if batch_size == 0 { 32 } else { batch_size };
        let mut results = Vec::with_capacity(texts.len());

        for chunk in texts.chunks(chunk_size) {
            let formatted_chunk: Vec<String> = chunk
                .iter()
                .map(|t| format_embedding_input(t, prefix, self.prompt_style))
                .collect();

            let encodings = self
                .tokenizer
                .encode_batch(formatted_chunk, true)
                .map_err(|e| anyhow::anyhow!("Batch tokenization error: {}", e))?;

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

            let input_ids_tensor =
                ort::value::Value::from_array((vec![b_size, max_len], batch_ids))?;
            let attention_mask_tensor =
                ort::value::Value::from_array((vec![b_size, max_len], batch_mask.clone()))?;

            let mut session_guard = self
                .session
                .lock()
                .map_err(|_| anyhow::anyhow!("Session lock poisoned"))?;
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
                .or_else(|| outputs.get("last_hidden_state"))
                .or_else(|| outputs.get("sentence_embedding"))
                .ok_or_else(|| {
                    anyhow::anyhow!("Output tensor '{}' not found in ONNX session", self.output_name)
                })?;

            let (shape, data) = output_tensor.try_extract_tensor::<f32>()?;
            let pooled = Self::pool_and_normalize_with_mode(
                shape,
                data,
                &batch_mask,
                b_size,
                max_len,
                self.pooling,
            )?;
            results.extend(pooled);
        }

        Ok(results)
    }

    #[cfg(test)]
    pub(crate) fn pool_and_normalize(
        shape: &[i64],
        data: &[f32],
        mask: &[i64],
        b_size: usize,
        max_len: usize,
    ) -> Result<Vec<Vec<f32>>> {
        Self::pool_and_normalize_with_mode(shape, data, mask, b_size, max_len, PoolingMode::Mean)
    }

    pub(crate) fn pool_and_normalize_with_mode(
        shape: &[i64],
        data: &[f32],
        mask: &[i64],
        b_size: usize,
        max_len: usize,
        pooling: PoolingMode,
    ) -> Result<Vec<Vec<f32>>> {
        if shape.len() == 3 {
            return Self::pool_3d_tensor(shape, data, mask, b_size, max_len, pooling);
        }
        if shape.len() == 2 {
            return Self::pool_2d_tensor(shape, data, b_size);
        }
        anyhow::bail!("Unsupported ONNX output tensor shape: {:?}", shape)
    }

    fn pool_3d_tensor(
        shape: &[i64],
        data: &[f32],
        mask: &[i64],
        b_size: usize,
        max_len: usize,
        pooling: PoolingMode,
    ) -> Result<Vec<Vec<f32>>> {
        let dim0 = usize::try_from(shape[0])
            .map_err(|_| anyhow::anyhow!("Invalid ONNX 3D batch dimension: {:?}", shape))?;
        let dim1 = usize::try_from(shape[1])
            .map_err(|_| anyhow::anyhow!("Invalid ONNX 3D sequence dimension: {:?}", shape))?;
        let hidden_dim = usize::try_from(shape[2])
            .map_err(|_| anyhow::anyhow!("Invalid ONNX 3D hidden dimension: {:?}", shape))?;
        if dim0 != b_size || dim1 != max_len || hidden_dim == 0 {
            anyhow::bail!(
                "ONNX 3D shape mismatch: shape={:?}, expected=[{}, {}, >0]",
                shape, b_size, max_len
            );
        }
        let mask_expected = b_size
            .checked_mul(max_len)
            .ok_or_else(|| anyhow::anyhow!("ONNX mask size overflow: {}x{}", b_size, max_len))?;
        if mask.len() < mask_expected {
            anyhow::bail!(
                "ONNX attention mask buffer too small: len={}, expected>={}",
                mask.len(), mask_expected
            );
        }
        let expected = mask_expected
            .checked_mul(hidden_dim)
            .ok_or_else(|| anyhow::anyhow!("ONNX 3D tensor size overflow: {:?}", shape))?;
        if data.len() < expected {
            anyhow::bail!(
                "ONNX 3D tensor buffer too small: len={}, expected>={} for shape {:?}",
                data.len(), expected, shape
            );
        }

        let mut results = Vec::with_capacity(b_size);
        for i in 0..b_size {
            let mut vec = match pooling {
                PoolingMode::Cls => {
                    let start = i * max_len * hidden_dim;
                    data[start..start + hidden_dim].to_vec()
                }
                PoolingMode::Mean => {
                    let mut acc = vec![0.0f32; hidden_dim];
                    let mut count = 0.0f32;
                    for j in 0..max_len {
                        if mask[i * max_len + j] > 0 {
                            let offset = (i * max_len + j) * hidden_dim;
                            for h in 0..hidden_dim {
                                acc[h] += data[offset + h];
                            }
                            count += 1.0;
                        }
                    }
                    if count > 0.0 {
                        for x in &mut acc {
                            *x /= count;
                        }
                    }
                    acc
                }
            };
            Self::normalize_vector(&mut vec);
            results.push(vec);
        }
        Ok(results)
    }

    fn pool_2d_tensor(shape: &[i64], data: &[f32], b_size: usize) -> Result<Vec<Vec<f32>>> {
        let dim0 = usize::try_from(shape[0])
            .map_err(|_| anyhow::anyhow!("Invalid ONNX 2D batch dimension: {:?}", shape))?;
        let hidden_dim = usize::try_from(shape[1])
            .map_err(|_| anyhow::anyhow!("Invalid ONNX 2D hidden dimension: {:?}", shape))?;
        if dim0 != b_size || hidden_dim == 0 {
            anyhow::bail!(
                "ONNX 2D shape mismatch: shape={:?}, expected=[{}, >0]",
                shape, b_size
            );
        }
        let expected = b_size
            .checked_mul(hidden_dim)
            .ok_or_else(|| anyhow::anyhow!("ONNX 2D tensor size overflow: {:?}", shape))?;
        if data.len() < expected {
            anyhow::bail!(
                "ONNX 2D tensor buffer too small: len={}, expected>={} for shape {:?}",
                data.len(), expected, shape
            );
        }

        let mut results = Vec::with_capacity(b_size);
        for i in 0..b_size {
            let mut vec = data[i * hidden_dim..(i + 1) * hidden_dim].to_vec();
            Self::normalize_vector(&mut vec);
            results.push(vec);
        }
        Ok(results)
    }

    fn normalize_vector(vec: &mut [f32]) {
        let norm: f32 = vec.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        for x in vec.iter_mut() {
            *x /= norm;
        }
    }
}

#[cfg(test)]
mod bounds_tests {
    use super::OnnxQuantizedModel;

    #[test]
    fn test_pool_and_normalize_bounds_validation() {
        // 3D batch mismatch
        assert!(OnnxQuantizedModel::pool_and_normalize(&[2, 2, 2], &[0.0; 8], &[1; 4], 1, 2).is_err());
        // 3D sequence length mismatch
        assert!(OnnxQuantizedModel::pool_and_normalize(&[1, 3, 2], &[0.0; 6], &[1; 3], 1, 2).is_err());
        // 3D zero / negative hidden_dim
        assert!(OnnxQuantizedModel::pool_and_normalize(&[1, 2, 0], &[], &[1; 2], 1, 2).is_err());
        assert!(OnnxQuantizedModel::pool_and_normalize(&[1, 2, -2], &[0.0; 4], &[1; 2], 1, 2).is_err());
        // 3D truncated data buffer
        assert!(OnnxQuantizedModel::pool_and_normalize(&[1, 2, 2], &[1.0, 2.0], &[1, 1], 1, 2).is_err());
        // 3D truncated mask buffer
        assert!(OnnxQuantizedModel::pool_and_normalize(&[1, 2, 2], &[1.0; 4], &[1], 1, 2).is_err());
        // 2D batch mismatch
        assert!(OnnxQuantizedModel::pool_and_normalize(&[1, 2], &[1.0, 2.0], &[1], 2, 1).is_err());
        // 2D zero hidden_dim
        assert!(OnnxQuantizedModel::pool_and_normalize(&[2, 0], &[], &[1, 1], 2, 1).is_err());
        // 2D truncated data buffer
        assert!(OnnxQuantizedModel::pool_and_normalize(&[2, 2], &[1.0, 2.0, 3.0], &[1, 1], 2, 1).is_err());
        // Unsupported rank
        assert!(OnnxQuantizedModel::pool_and_normalize(&[4], &[1.0; 4], &[1], 1, 1).is_err());
    }
}
