//! Candle BERT FP32 Embedding Engine Baseline
//!
//! Provides pure-Rust CPU, CUDA, and Apple Metal embedding inference
//! using HuggingFace's Candle library.

use anyhow::Result;
use candle_core::{Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use tokenizers::Tokenizer;
use tracing::info;

use super::device::resolve_optimal_device;
use super::model::{PromptStyle, format_embedding_input, resolve_repo_paths};

pub struct CandleBertInner {
    pub model: BertModel,
    pub tokenizer: Tokenizer,
    pub device: Device,
}

fn load_bert_model_on_device(
    weights_filename: &std::path::Path,
    config: &Config,
    device: &Device,
) -> Result<BertModel> {
    let vb = unsafe {
        VarBuilder::from_mmaped_safetensors(
            &[weights_filename],
            candle_core::DType::F32,
            device,
        )?
    };
    Ok(BertModel::load(vb, config)?)
}

impl CandleBertInner {
    pub fn load_or_download() -> Result<Self> {
        let (mut device, mut dev_name) = resolve_optimal_device();
        let paths = resolve_repo_paths(
            super::model::DEFAULT_EMBEDDING_HF_REPO,
            &["config.json", "tokenizer.json", "model.safetensors"],
        )?;
        let config_filename = &paths[0];
        let tokenizer_filename = &paths[1];
        let weights_filename = &paths[2];

        let config: Config = serde_json::from_str(
            &std::fs::read_to_string(config_filename)
                .map_err(|e| anyhow::anyhow!("Failed to read model config: {}", e))?,
        )
        .map_err(|e| anyhow::anyhow!("Failed to parse model config JSON: {}", e))?;

        let mut tokenizer = Tokenizer::from_file(tokenizer_filename)
            .map_err(|e| anyhow::anyhow!("Failed to load tokenizer: {}", e))?;
        tokenizer
            .with_truncation(Some(tokenizers::TruncationParams {
                max_length: 512,
                ..Default::default()
            }))
            .map_err(|e| anyhow::anyhow!("Tokenizer truncation config error: {}", e))?;

        let model = match load_bert_model_on_device(weights_filename, &config, &device) {
            Ok(m) => m,
            Err(e) if !matches!(device, Device::Cpu) => {
                tracing::warn!(
                    "Candle BERT load failed on {} ({}); falling back to CPU (RAM)",
                    dev_name,
                    e
                );
                device = Device::Cpu;
                dev_name = "CPU";
                load_bert_model_on_device(weights_filename, &config, &device)?
            }
            Err(e) => return Err(e),
        };

        info!("CandleBertInner loaded successfully on {}.", dev_name);
        Ok(Self {
            model,
            tokenizer,
            device,
        })
    }

    pub fn device_name(&self) -> &'static str {
        match self.device {
            Device::Cpu => "Candle CPU",
            Device::Cuda(_) => "Candle NVIDIA CUDA",
            Device::Metal(_) => "Candle Apple Metal",
        }
    }

    pub fn model_id(&self) -> &'static str {
        super::model::DEFAULT_EMBEDDING_MODEL_ID
    }

    #[cfg(test)]
    pub(crate) fn pool_and_normalize_tensor(
        embeddings: &Tensor,
        attention_mask: &Tensor,
    ) -> Result<Tensor> {
        let mask_f32 = attention_mask.to_dtype(candle_core::DType::F32)?;
        let mask_expanded = mask_f32.unsqueeze(2)?;
        let sum_embeddings = embeddings.broadcast_mul(&mask_expanded)?.sum(1)?;
        let sum_mask = mask_f32
            .sum(1)?
            .unsqueeze(1)?
            .clamp(1e-9f32, f32::MAX)?;
        let mean_embedding = sum_embeddings.broadcast_div(&sum_mask)?;

        let norm = mean_embedding
            .sqr()?
            .sum_keepdim(1)?
            .sqrt()?
            .clamp(1e-9f32, f32::MAX)?;
        let normalized = mean_embedding.broadcast_div(&norm)?;
        Ok(normalized)
    }

    pub(crate) fn pool_cls_and_normalize_tensor(embeddings: &Tensor) -> Result<Tensor> {
        let cls = embeddings.narrow(1, 0, 1)?.squeeze(1)?;
        let norm = cls
            .sqr()?
            .sum_keepdim(1)?
            .sqrt()?
            .clamp(1e-9f32, f32::MAX)?;
        Ok(cls.broadcast_div(&norm)?)
    }

    pub fn embed_text(&self, text: &str, prefix: Option<&str>) -> Result<Vec<f32>> {
        let formatted = format_embedding_input(text, prefix, PromptStyle::ArcticQuery);

        let encoding = self
            .tokenizer
            .encode(formatted, true)
            .map_err(|e| anyhow::anyhow!("Tokenization failed: {}", e))?;

        let input_ids = encoding.get_ids();
        let attention_mask = encoding.get_attention_mask();

        let input_ids = Tensor::new(input_ids, &self.device)?.unsqueeze(0)?;
        let token_type_ids = input_ids.zeros_like()?;
        let attention_mask_tensor = Tensor::new(attention_mask, &self.device)?.unsqueeze(0)?;

        let embeddings = self
            .model
            .forward(&input_ids, &token_type_ids, Some(&attention_mask_tensor))?;

        let normalized = Self::pool_cls_and_normalize_tensor(&embeddings)?;
        let vector = normalized.squeeze(0)?.to_vec1::<f32>()?;
        Ok(vector)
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
                .map(|t| format_embedding_input(t, prefix, PromptStyle::ArcticQuery))
                .collect();

            let encodings = self
                .tokenizer
                .encode_batch(formatted_chunk, true)
                .map_err(|e| anyhow::anyhow!("Batch tokenization failed: {}", e))?;

            let b_size = encodings.len();
            let max_len = encodings.iter().map(|e| e.get_ids().len()).max().unwrap_or(0);
            if max_len == 0 {
                anyhow::bail!(
                    "Batch tokenization produced empty sequences (max_len == 0) for {} inputs",
                    b_size
                );
            }

            let mut batch_input_ids = vec![0u32; b_size * max_len];
            let mut batch_attention_mask = vec![0u32; b_size * max_len];

            for (i, enc) in encodings.iter().enumerate() {
                let ids = enc.get_ids();
                let mask = enc.get_attention_mask();
                let len = ids.len();
                let start = i * max_len;

                batch_input_ids[start..start + len].copy_from_slice(ids);
                batch_attention_mask[start..start + len].copy_from_slice(mask);
            }

            let input_ids =
                Tensor::from_vec(batch_input_ids, (b_size, max_len), &self.device)?;
            let attention_mask =
                Tensor::from_vec(batch_attention_mask, (b_size, max_len), &self.device)?;
            let token_type_ids = input_ids.zeros_like()?;

            let embeddings = self
                .model
                .forward(&input_ids, &token_type_ids, Some(&attention_mask))?;

            let normalized = Self::pool_cls_and_normalize_tensor(&embeddings)?;
            let batch_vectors = normalized.to_vec2::<f32>()?;
            results.extend(batch_vectors);
        }

        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pool_and_normalize_zero_mask_and_zero_norm_no_nan() {
        let device = Device::Cpu;
        let embeddings =
            Tensor::from_vec(vec![1.0f32, 2.0, 0.0, 0.0], (2, 1, 2), &device).unwrap();
        let attention_mask = Tensor::from_vec(vec![0u32, 1u32], (2, 1), &device).unwrap();

        let normalized =
            CandleBertInner::pool_and_normalize_tensor(&embeddings, &attention_mask).unwrap();
        let rows = normalized.to_vec2::<f32>().unwrap();
        assert_eq!(rows.len(), 2);
        for row in &rows {
            for val in row {
                assert!(val.is_finite(), "Expected finite value, got {}", val);
                assert_eq!(*val, 0.0);
            }
        }
    }

    #[test]
    fn test_pool_cls_and_normalize_uses_token_zero() {
        let device = Device::Cpu;
        // 2 items, 2 tokens, hidden dim = 2. Token 0 is [3, 4], Token 1 is ignored [99, 99].
        let embeddings = Tensor::from_vec(
            vec![3.0f32, 4.0, 99.0, 99.0, 0.0, 0.0, 5.0, 6.0],
            (2, 2, 2),
            &device,
        )
        .unwrap();
        let normalized = CandleBertInner::pool_cls_and_normalize_tensor(&embeddings).unwrap();
        let rows = normalized.to_vec2::<f32>().unwrap();
        assert!((rows[0][0] - 0.6).abs() < 1e-5);
        assert!((rows[0][1] - 0.8).abs() < 1e-5);
        assert_eq!(rows[1], vec![0.0, 0.0]);
    }
}
