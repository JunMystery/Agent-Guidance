use super::embeddings::device::resolve_optimal_device;
use super::embeddings::model::resolve_repo_paths;
use anyhow::Result;
use candle_core::{Device, Module, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use std::sync::{OnceLock, RwLock};
use tokenizers::Tokenizer;

pub(crate) struct CrossEncoder {
    model: BertModel,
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

impl CrossEncoder {
    fn load() -> Result<Self> {
        let (device, device_label) = resolve_optimal_device();
        tracing::info!("CrossEncoder initializing on {}", device_label);
        let paths = resolve_repo_paths(
            "cross-encoder/ms-marco-MiniLM-L-6-v2",
            &["config.json", "tokenizer.json", "model.safetensors"],
        )?;
        let config_path = &paths[0];
        let tokenizer_path = &paths[1];
        let weights_path = &paths[2];

        let config_str = std::fs::read_to_string(config_path)?;
        let config: Config = serde_json::from_str(&config_str)?;

        let mut tokenizer = Tokenizer::from_file(tokenizer_path)
            .map_err(|e| anyhow::anyhow!("Tokenizer load error: {}", e))?;
        tokenizer
            .with_truncation(Some(tokenizers::TruncationParams {
                max_length: 512,
                ..Default::default()
            }))
            .map_err(|e| anyhow::anyhow!("Tokenizer truncation config error: {}", e))?;

        let vb = unsafe {
            VarBuilder::from_mmaped_safetensors(&[weights_path], candle_core::DType::F32, &device)?
        };

        let model = BertModel::load(vb.pp("bert"), &config)?;

        let num_labels = 1usize;
        let hidden_size = config.hidden_size;
        let classifier_w = vb
            .pp("classifier")
            .get((num_labels, hidden_size), "weight")?;
        let classifier_b = vb.pp("classifier").get(num_labels, "bias")?;
        let classifier = candle_nn::Linear::new(classifier_w, Some(classifier_b));

        Ok(Self {
            model,
            classifier,
            tokenizer,
            device,
        })
    }

    #[allow(dead_code)]
    pub(crate) fn score(&self, query: &str, candidate: &str) -> Result<f32> {
        let encoding = self
            .tokenizer
            .encode((query, candidate), true)
            .map_err(|e| anyhow::anyhow!("Encoding error: {}", e))?;

        let token_ids = Tensor::new(encoding.get_ids(), &self.device)?.unsqueeze(0)?;
        let attention_mask =
            Tensor::new(encoding.get_attention_mask(), &self.device)?.unsqueeze(0)?;
        let token_type_ids =
            Tensor::new(encoding.get_type_ids(), &self.device)?.unsqueeze(0)?;

        let hidden = self
            .model
            .forward(&token_ids, &token_type_ids, Some(&attention_mask))?;
        let cls = hidden.narrow(1, 0, 1)?.squeeze(1)?;
        let logits = self.classifier.forward(&cls)?;
        let score = logits.narrow(1, 0, 1)?.squeeze(1)?.to_scalar::<f32>()?;
        Ok(score)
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
        let logits = self.classifier.forward(&cls)?;
        let scores = logits.narrow(1, 0, 1)?.squeeze(1)?.to_vec1::<f32>()?;
        Ok(scores)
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
mod tests {
    use super::*;

    #[test]
    fn test_pack_padded_batch_pads_shorter_sequences_with_zeros() {
        let device = Device::Cpu;
        let ids0 = [101u32, 200, 102];
        let mask0 = [1u32, 1, 1];
        let types0 = [0u32, 0, 1];

        let ids1 = [101u32, 300, 301, 302, 102];
        let mask1 = [1u32, 1, 1, 1, 1];
        let types1 = [0u32, 0, 1, 1, 1];

        let (ids, mask, types) = pack_padded_batch(
            &[(&ids0, &mask0, &types0), (&ids1, &mask1, &types1)],
            &device,
        )
        .unwrap();

        assert_eq!(ids.dims(), &[2, 5]);
        assert_eq!(mask.dims(), &[2, 5]);
        assert_eq!(types.dims(), &[2, 5]);

        assert_eq!(
            ids.to_vec2::<u32>().unwrap(),
            vec![vec![101, 200, 102, 0, 0], vec![101, 300, 301, 302, 102]]
        );
        assert_eq!(
            mask.to_vec2::<u32>().unwrap(),
            vec![vec![1, 1, 1, 0, 0], vec![1, 1, 1, 1, 1]]
        );
        assert_eq!(
            types.to_vec2::<u32>().unwrap(),
            vec![vec![0, 0, 1, 0, 0], vec![0, 0, 1, 1, 1]]
        );
    }

    #[test]
    fn test_pack_padded_batch_rejects_empty_and_zero_max_len() {
        let device = Device::Cpu;
        assert!(pack_padded_batch(&[], &device).is_err());

        let empty: [u32; 0] = [];
        assert!(pack_padded_batch(&[(&empty, &empty, &empty)], &device).is_err());
    }

    #[test]
    fn test_batched_classifier_projection_outputs_batch_scores() {
        let device = Device::Cpu;
        let weight = Tensor::from_vec(vec![1.0f32, -0.5, 0.25, 0.0], (1, 4), &device).unwrap();
        let bias = Tensor::from_vec(vec![0.5f32], (1,), &device).unwrap();
        let classifier = candle_nn::Linear::new(weight, Some(bias));

        let cls_batch = Tensor::from_vec(
            vec![
                1.0f32, 2.0, 4.0, 9.0, // 1.0 - 1.0 + 1.0 + 0.5 = 1.5
                2.0, 0.0, 0.0, 1.0,    // 2.0 + 0.5 = 2.5
                0.0, 2.0, 0.0, 0.0,    // -1.0 + 0.5 = -0.5
            ],
            (3, 4),
            &device,
        )
        .unwrap();
        let logits = classifier.forward(&cls_batch).unwrap();
        let scores = logits
            .narrow(1, 0, 1)
            .unwrap()
            .squeeze(1)
            .unwrap()
            .to_vec1::<f32>()
            .unwrap();
        assert_eq!(scores.len(), 3);
        assert!((scores[0] - 1.5).abs() < 1e-5);
        assert!((scores[1] - 2.5).abs() < 1e-5);
        assert!((scores[2] - (-0.5)).abs() < 1e-5);

        let cls_single = cls_batch.narrow(0, 0, 1).unwrap();
        let single_scores = classifier
            .forward(&cls_single)
            .unwrap()
            .narrow(1, 0, 1)
            .unwrap()
            .squeeze(1)
            .unwrap()
            .to_vec1::<f32>()
            .unwrap();
        assert_eq!(single_scores.len(), 1);
        assert!((single_scores[0] - 1.5).abs() < 1e-5);
    }
}
