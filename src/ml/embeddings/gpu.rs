use anyhow::Result;
use candle_core::{Device, Tensor};
use tracing::info;

use super::cache::{cached_model, warmup_cache};

/// GPU VRAM-Resident 2D Tensor Matrix for sub-0.1ms Skill Matching
#[derive(Clone, Debug)]
pub struct GpuSkillMatrix {
    pub matrix: Tensor, // [N, dim] normalized vectors on GPU/CPU device (768 default)
    pub count: usize,
    pub dim: usize,
    pub fingerprint: u64,
    pub model_id: String,
}

fn device_residency_label(device: &Device) -> &'static str {
    match device {
        Device::Cpu => "CPU (RAM)",
        Device::Cuda(_) => "NVIDIA CUDA (VRAM)",
        Device::Metal(_) => "Apple Metal (VRAM)",
    }
}

impl GpuSkillMatrix {
    pub fn from_vectors(
        vectors: &[Vec<f32>],
        fingerprint: u64,
        model_id: &str,
        device: &Device,
    ) -> Result<Self> {
        let count = vectors.len();
        if count == 0 {
            return Err(anyhow::anyhow!("Empty vectors"));
        }
        let dim = vectors[0].len();
        if vectors.iter().any(|v| v.len() != dim) {
            return Err(anyhow::anyhow!(
                "Ragged vector dimensions in GpuSkillMatrix (expected {})",
                dim
            ));
        }
        let mut flat = Vec::with_capacity(count * dim);
        for v in vectors {
            flat.extend_from_slice(v);
        }
        let matrix = Tensor::from_vec(flat, (count, dim), device)?;
        Ok(Self {
            matrix,
            count,
            dim,
            fingerprint,
            model_id: model_id.to_string(),
        })
    }

    /// Populates the skill matrix on the preferred GPU device, falling back to CPU (RAM) on error.
    pub fn from_vectors_with_fallback(
        vectors: &[Vec<f32>],
        fingerprint: u64,
        model_id: &str,
        preferred: &Device,
    ) -> Result<(Self, &'static str)> {
        match Self::from_vectors(vectors, fingerprint, model_id, preferred) {
            Ok(matrix) => Ok((matrix, device_residency_label(preferred))),
            Err(e) if !matches!(preferred, Device::Cpu) => {
                tracing::warn!(
                    "GpuSkillMatrix allocation failed on {} ({}); falling back to CPU (RAM)",
                    device_residency_label(preferred),
                    e
                );
                let matrix = Self::from_vectors(vectors, fingerprint, model_id, &Device::Cpu)?;
                Ok((matrix, "CPU (RAM fallback)"))
            }
            Err(e) => Err(e),
        }
    }

    /// Computes batch cosine similarity on the matrix's active device: `[1, dim] @ [N, dim]^T -> [N]`
    pub fn score_query(&self, query_vec: &[f32], _device: &Device) -> Result<Vec<f32>> {
        let target_device = self.matrix.device();
        let q_tensor = Tensor::from_vec(query_vec.to_vec(), (1, self.dim), target_device)?;
        let scores_tensor = q_tensor.matmul(&self.matrix.t()?)?;
        let flat_scores = scores_tensor.squeeze(0)?.to_vec1::<f32>()?;
        Ok(flat_scores)
    }
}

/// Batch cosine similarity across targets on GPU / CPU Tensor engine
#[cfg(test)]
pub fn gpu_batch_cosine_similarity(query: &[f32], targets: &[Vec<f32>], device: &Device) -> Result<Vec<f32>> {
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    let count = targets.len();
    let dim = query.len();
    let mut flat = Vec::with_capacity(count * dim);
    for t in targets {
        if t.len() != dim {
            return Err(anyhow::anyhow!("Dimension mismatch in batch cosine similarity"));
        }
        flat.extend_from_slice(t);
    }
    let target_matrix = Tensor::from_vec(flat, (count, dim), device)?;
    let q_tensor = Tensor::from_vec(query.to_vec(), (1, dim), device)?;
    let scores = q_tensor.matmul(&target_matrix.t()?)?;
    Ok(scores.squeeze(0)?.to_vec1::<f32>()?)
}

fn should_skip_eager_warmup(is_remote: bool, disable_ml_env: Option<&str>) -> bool {
    is_remote
        || disable_ml_env
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// Eagerly warm up and preload both the Embedding Model, Cross-Encoder, and Skill Matrix (VRAM or RAM).
pub fn eager_vram_warmup() -> Result<()> {
    let is_remote = crate::config::current_config().server.is_remote();
    let disable_env = std::env::var("AGENT_GUIDANCE_DISABLE_ML").ok();
    if should_skip_eager_warmup(is_remote, disable_env.as_deref()) {
        if is_remote {
            info!("[ML Residency] Eager warmup bypassed in Remote Client mode (Zero-ML Client Invariant)");
        } else {
            info!("[ML Residency] Eager warmup bypassed via AGENT_GUIDANCE_DISABLE_ML");
        }
        return Ok(());
    }
    info!("[ML Residency] Initializing Eager Standby Warmup (GPU/VRAM first, CPU/RAM fallback)...");
    warmup_cache();
    let active_device = match cached_model() {
        Ok(model) => model.device_name(),
        Err(_) => "CPU/RAM (deferred)",
    };
    drop(crate::ml::llm_selector::cached_cross_encoder());
    info!(
        "[ML Residency] Eager Standby Warmup complete. Active embedding backend: {}.",
        active_device
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::should_skip_eager_warmup;

    #[test]
    fn test_should_skip_eager_warmup_for_remote_and_disable_env() {
        assert!(should_skip_eager_warmup(true, None));
        assert!(should_skip_eager_warmup(true, Some("0")));
        assert!(should_skip_eager_warmup(false, Some("1")));
        assert!(should_skip_eager_warmup(false, Some("true")));
        assert!(should_skip_eager_warmup(false, Some("TRUE")));
        assert!(!should_skip_eager_warmup(false, None));
        assert!(!should_skip_eager_warmup(false, Some("0")));
        assert!(!should_skip_eager_warmup(false, Some("false")));
    }
}
