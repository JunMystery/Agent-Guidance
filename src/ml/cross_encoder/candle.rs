//! Candle BERT FP32 Fallback Cross-Encoder

use anyhow::Result;
use candle_core::{Device, Module, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use tokenizers::Tokenizer;

use super::onnx::LEGACY_RERANKER_HF_REPO;
use crate::ml::embeddings::device::resolve_optimal_device;
use crate::ml::embeddings::model::resolve_repo_paths;

pub(crate) struct CandleCrossEncoder {
    model: BertModel,
    pooler: candle_nn::Linear,
    classifier: candle_nn::Linear,
    tokenizer: Tokenizer,
    device: Device,
}

/// Packs variable-length tokenized sequences into zero-padded `[B, max_len]` tensors.
pub(crate) fn pack_padded_batch(
    sequences: &[(&[u32], &[u32], &[u32])],
    device: &Device,
) -> Result<(Tensor, Tensor, Tensor)> {
    if sequences.is_empty() {
        anyhow::bail!("Cannot pack an empty batch");
    }
    let b_size = sequences.len();
    let max_len = sequences.iter().map(|(ids, _, _)| ids.len()).max().unwrap_or(0);
    if max_len == 0 {
        anyhow::bail!(
            "Batch tokenization produced empty sequences (max_len == 0) for {} inputs",
            b_size
        );
    }

    let mut batch_ids = vec![0u32; b_size * max_len];
    let mut batch_mask = vec![0u32; b_size * max_len];
    let mut batch_types = vec![0u32; b_size * max_len];

    for (i, (ids, mask, types)) in sequences.iter().enumerate() {
        if ids.len() != mask.len() || ids.len() != types.len() {
            anyhow::bail!(
                "Mismatched encoding lengths at batch index {}: ids={}, mask={}, types={}",
                i,
                ids.len(),
                mask.len(),
                types.len()
            );
        }
        let len = ids.len();
        let start = i * max_len;
        batch_ids[start..start + len].copy_from_slice(ids);
        batch_mask[start..start + len].copy_from_slice(mask);
        batch_types[start..start + len].copy_from_slice(types);
    }

    let token_ids = Tensor::from_vec(batch_ids, (b_size, max_len), device)?;
    let attention_mask = Tensor::from_vec(batch_mask, (b_size, max_len), device)?;
    let token_type_ids = Tensor::from_vec(batch_types, (b_size, max_len), device)?;
    Ok((token_ids, attention_mask, token_type_ids))
}

fn load_model_and_classifier_on_device(
    weights_path: &std::path::Path,
    config: &Config,
    device: &Device,
) -> Result<(BertModel, candle_nn::Linear, candle_nn::Linear)> {
    let vb = unsafe {
        VarBuilder::from_mmaped_safetensors(&[weights_path], candle_core::DType::F32, device)?
    };
    let model = BertModel::load(vb.pp("bert"), config)?;

    let num_labels = 1usize;
    let hidden_size = config.hidden_size;
    let pooler_w = vb
        .pp("bert")
        .pp("pooler")
        .pp("dense")
        .get((hidden_size, hidden_size), "weight")?;
    let pooler_b = vb
        .pp("bert")
        .pp("pooler")
        .pp("dense")
        .get(hidden_size, "bias")?;
    let pooler = candle_nn::Linear::new(pooler_w, Some(pooler_b));

    let classifier_w = vb
        .pp("classifier")
        .get((num_labels, hidden_size), "weight")?;
    let classifier_b = vb.pp("classifier").get(num_labels, "bias")?;
    let classifier = candle_nn::Linear::new(classifier_w, Some(classifier_b));
    Ok((model, pooler, classifier))
}

impl CandleCrossEncoder {
    pub(crate) fn load() -> Result<Self> {
        let (mut device, mut device_label) = resolve_optimal_device();
        tracing::info!("CandleCrossEncoder initializing on {}", device_label);
        // Candle BERT only supports legacy MiniLM BERT safetensors, never XLM-RoBERTa bge-reranker.
        let paths = resolve_repo_paths(
            LEGACY_RERANKER_HF_REPO,
            &["config.json", "tokenizer.json", "model.safetensors"],
        )?;
        let config_str = std::fs::read_to_string(&paths[0])?;
        let config: Config = serde_json::from_str(&config_str)?;

        let mut tokenizer = Tokenizer::from_file(&paths[1])
            .map_err(|e| anyhow::anyhow!("Tokenizer load error: {}", e))?;
        let max_len = super::resolve_reranker_max_len();
        tokenizer
            .with_truncation(Some(tokenizers::TruncationParams {
                max_length: max_len,
                ..Default::default()
            }))
            .map_err(|e| anyhow::anyhow!("Tokenizer truncation config error: {}", e))?;

        let (model, pooler, classifier) =
            match load_model_and_classifier_on_device(&paths[2], &config, &device) {
                Ok(loaded) => loaded,
                Err(e) if !matches!(device, Device::Cpu) => {
                    tracing::warn!(
                        "CandleCrossEncoder load failed on {} ({}); falling back to CPU (RAM)",
                        device_label,
                        e
                    );
                    device = Device::Cpu;
                    device_label = "CPU";
                    load_model_and_classifier_on_device(&paths[2], &config, &device)?
                }
                Err(e) => return Err(e),
            };

        tracing::info!("CandleCrossEncoder loaded successfully on {}.", device_label);

        Ok(Self {
            model,
            pooler,
            classifier,
            tokenizer,
            device,
        })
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

        let slices: Vec<(&[u32], &[u32], &[u32])> = encodings
            .iter()
            .map(|e| (e.get_ids(), e.get_attention_mask(), e.get_type_ids()))
            .collect();
        let (token_ids, attention_mask, token_type_ids) =
            pack_padded_batch(&slices, &self.device)?;

        let hidden = self
            .model
            .forward(&token_ids, &token_type_ids, Some(&attention_mask))?;
        let cls = hidden.narrow(1, 0, 1)?.squeeze(1)?;
        let pooled = self.pooler.forward(&cls)?.tanh()?;
        let logits = self.classifier.forward(&pooled)?;
        let scores = logits.narrow(1, 0, 1)?.squeeze(1)?.to_vec1::<f32>()?;
        Ok(scores)
    }
}
