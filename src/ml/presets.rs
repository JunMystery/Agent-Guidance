//! Verified ML preset catalog and validation helpers (single source of truth for CLI, runtime, and Dashboard).

use hf_hub::{Cache, Repo, RepoType};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct MlPresetSpec {
    pub id: &'static str,
    pub slot: &'static str,
    pub label: &'static str,
    pub tier: &'static str,
    pub hf_repo: &'static str,
    pub onnx_file: &'static str,
    pub external_data_file: Option<&'static str>,
    pub precision: &'static str,
    pub size_mb: u32,
    pub ram_mb: u32,
    pub dim: Option<usize>,
    pub pooling: Option<&'static str>,
    pub prompt_style: Option<&'static str>,
    pub quality_score: f32,
    pub speed_score: f32,
    pub ram_score: f32,
    pub recommended: bool,
    pub warning_level: &'static str,
    pub tradeoff_note: &'static str,
}

const MINILM_RERANKER_ONNX: &str = if cfg!(target_arch = "aarch64") {
    "onnx/model_qint8_arm64.onnx"
} else {
    "onnx/model_quint8_avx2.onnx"
};

const EMBEDDING_PRESETS: &[MlPresetSpec] = &[
    MlPresetSpec {
        id: "minilm-l6-int8",
        slot: "embedding",
        label: "MiniLM L6 (Int8)",
        tier: "Ultra-Light",
        hf_repo: "Xenova/all-MiniLM-L6-v2",
        onnx_file: "onnx/model_int8.onnx",
        external_data_file: None,
        precision: "int8",
        size_mb: 22,
        ram_mb: 120,
        dim: Some(384),
        pooling: Some("mean"),
        prompt_style: Some("none"),
        quality_score: 2.0,
        speed_score: 5.0,
        ram_score: 5.0,
        recommended: false,
        warning_level: "info",
        tradeoff_note: "Smallest and fastest option. Lower code-to-English accuracy than Jina Code. Switching away from Jina disables the built-in skill vector cache and re-embeds project symbols.",
    },
    MlPresetSpec {
        id: "arctic-s-int8",
        slot: "embedding",
        label: "Arctic Embed S (Int8)",
        tier: "Compact",
        hf_repo: "Snowflake/snowflake-arctic-embed-s",
        onnx_file: "onnx/model_int8.onnx",
        external_data_file: None,
        precision: "int8",
        size_mb: 32,
        ram_mb: 180,
        dim: Some(384),
        pooling: Some("cls"),
        prompt_style: Some("arctic"),
        quality_score: 3.0,
        speed_score: 5.0,
        ram_score: 5.0,
        recommended: false,
        warning_level: "info",
        tradeoff_note: "Compact legacy model. Good for plain English docs, weaker on code symbols than Jina Code. Switching away from Jina re-embeds project symbols.",
    },
    MlPresetSpec {
        id: "jina-code-int8",
        slot: "embedding",
        label: "Jina Code Base (Int8)",
        tier: "Balanced",
        hf_repo: "jinaai/jina-embeddings-v2-base-code",
        onnx_file: "onnx/model_quantized.onnx",
        external_data_file: None,
        precision: "int8",
        size_mb: 154,
        ram_mb: 450,
        dim: Some(768),
        pooling: Some("mean"),
        prompt_style: Some("none"),
        quality_score: 4.0,
        speed_score: 4.0,
        ram_score: 4.0,
        recommended: true,
        warning_level: "none",
        tradeoff_note: "Recommended default. Matches built-in 623 skill vectors for instant startup and strong code search balance.",
    },
    MlPresetSpec {
        id: "jina-code-fp16",
        slot: "embedding",
        label: "Jina Code Base (FP16)",
        tier: "High Precision",
        hf_repo: "jinaai/jina-embeddings-v2-base-code",
        onnx_file: "onnx/model_fp16.onnx",
        external_data_file: None,
        precision: "fp16",
        size_mb: 306,
        ram_mb: 750,
        dim: Some(768),
        pooling: Some("mean"),
        prompt_style: Some("none"),
        quality_score: 4.5,
        speed_score: 3.0,
        ram_score: 3.0,
        recommended: false,
        warning_level: "caution",
        tradeoff_note: "Higher precision than Int8 with ~2x download size and memory use. Slower on CPU-only machines; best with GPU acceleration.",
    },
    MlPresetSpec {
        id: "jina-code-fp32",
        slot: "embedding",
        label: "Jina Code Base (FP32)",
        tier: "Max Precision",
        hf_repo: "jinaai/jina-embeddings-v2-base-code",
        onnx_file: "onnx/model.onnx",
        external_data_file: None,
        precision: "fp32",
        size_mb: 612,
        ram_mb: 1400,
        dim: Some(768),
        pooling: Some("mean"),
        prompt_style: Some("none"),
        quality_score: 5.0,
        speed_score: 2.0,
        ram_score: 2.0,
        recommended: false,
        warning_level: "caution",
        tradeoff_note: "Full precision weights (~612 MB download, ~1.4 GB RAM). Noticeably slower indexing and search on CPU; best with GPU acceleration.",
    },
];

const RERANKER_PRESETS: &[MlPresetSpec] = &[
    MlPresetSpec {
        id: "minilm-l6-ce-int8",
        slot: "reranker",
        label: "MiniLM L6 Reranker (Int8)",
        tier: "Ultra-Light",
        hf_repo: "cross-encoder/ms-marco-MiniLM-L-6-v2",
        onnx_file: MINILM_RERANKER_ONNX,
        external_data_file: None,
        precision: "int8",
        size_mb: 22,
        ram_mb: 120,
        dim: None,
        pooling: None,
        prompt_style: None,
        quality_score: 3.0,
        speed_score: 5.0,
        ram_score: 5.0,
        recommended: false,
        warning_level: "info",
        tradeoff_note: "Very fast and compact (~22 MB). Slightly less accurate than BGE rerankers on nuanced code queries.",
    },
    MlPresetSpec {
        id: "bge-base-int8",
        slot: "reranker",
        label: "BGE Reranker Base (Int8)",
        tier: "Balanced",
        hf_repo: "Xenova/bge-reranker-base",
        onnx_file: "onnx/model_int8.onnx",
        external_data_file: None,
        precision: "int8",
        size_mb: 266,
        ram_mb: 600,
        dim: None,
        pooling: None,
        prompt_style: None,
        quality_score: 4.0,
        speed_score: 4.0,
        ram_score: 4.0,
        recommended: true,
        warning_level: "none",
        tradeoff_note: "Recommended default. Strong ranking accuracy with moderate CPU latency and memory use.",
    },
    MlPresetSpec {
        id: "bge-base-fp16",
        slot: "reranker",
        label: "BGE Reranker Base (FP16)",
        tier: "High Precision",
        hf_repo: "Xenova/bge-reranker-base",
        onnx_file: "onnx/model_fp16.onnx",
        external_data_file: None,
        precision: "fp16",
        size_mb: 531,
        ram_mb: 1100,
        dim: None,
        pooling: None,
        prompt_style: None,
        quality_score: 4.5,
        speed_score: 3.0,
        ram_score: 3.0,
        recommended: false,
        warning_level: "caution",
        tradeoff_note: "Higher numerical precision (~531 MB download, ~1.1 GB RAM). Slower reranking on CPU without GPU acceleration.",
    },
    MlPresetSpec {
        id: "bge-base-fp32",
        slot: "reranker",
        label: "BGE Reranker Base (FP32)",
        tier: "Max Precision",
        hf_repo: "Xenova/bge-reranker-base",
        onnx_file: "onnx/model.onnx",
        external_data_file: None,
        precision: "fp32",
        size_mb: 1061,
        ram_mb: 2000,
        dim: None,
        pooling: None,
        prompt_style: None,
        quality_score: 4.7,
        speed_score: 2.0,
        ram_score: 2.0,
        recommended: false,
        warning_level: "caution",
        tradeoff_note: "Full precision base reranker (~1.1 GB download, ~2.0 GB RAM). Expect slower queries on CPU-only machines.",
    },
    MlPresetSpec {
        id: "bge-large-int8",
        slot: "reranker",
        label: "BGE Reranker Large (Int8)",
        tier: "Heavyweight",
        hf_repo: "Xenova/bge-reranker-large",
        onnx_file: "onnx/model_int8.onnx",
        external_data_file: None,
        precision: "int8",
        size_mb: 536,
        ram_mb: 1300,
        dim: None,
        pooling: None,
        prompt_style: None,
        quality_score: 4.8,
        speed_score: 2.0,
        ram_score: 2.0,
        recommended: false,
        warning_level: "caution",
        tradeoff_note: "Larger model with higher ranking quality (~536 MB download, ~1.3 GB RAM). Slower response time on CPU.",
    },
    MlPresetSpec {
        id: "bge-large-fp32",
        slot: "reranker",
        label: "BGE Reranker Large (FP32)",
        tier: "Maximum",
        hf_repo: "Xenova/bge-reranker-large",
        onnx_file: "onnx/model.onnx",
        external_data_file: Some("onnx/model.onnx_data"),
        precision: "fp32",
        size_mb: 2136,
        ram_mb: 4200,
        dim: None,
        pooling: None,
        prompt_style: None,
        quality_score: 5.0,
        speed_score: 1.0,
        ram_score: 1.0,
        recommended: false,
        warning_level: "high",
        tradeoff_note: "Maximum accuracy, heaviest footprint (~2.14 GB download, ~4.2 GB RAM). Ensure >4 GB free RAM; GPU is strongly recommended.",
    },
];

pub fn embedding_presets() -> &'static [MlPresetSpec] {
    EMBEDDING_PRESETS
}

pub fn reranker_presets() -> &'static [MlPresetSpec] {
    RERANKER_PRESETS
}

pub fn find_embedding_preset(id: &str) -> Option<&'static MlPresetSpec> {
    let target = id.trim();
    EMBEDDING_PRESETS
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(target))
}

pub fn find_reranker_preset(id: &str) -> Option<&'static MlPresetSpec> {
    let target = id.trim();
    RERANKER_PRESETS
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(target))
}

pub fn default_onnx_file_for_repo(repo: &str, is_reranker: bool) -> Option<&'static str> {
    let lower = repo.trim().to_ascii_lowercase();
    if is_reranker {
        match lower.as_str() {
            "xenova/bge-reranker-base" | "xenova/bge-reranker-large" => Some("onnx/model_int8.onnx"),
            "baai/bge-reranker-base" | "baai/bge-reranker-large" => Some("onnx/model.onnx"),
            "cross-encoder/ms-marco-minilm-l-6-v2" => Some(MINILM_RERANKER_ONNX),
            _ => None,
        }
    } else {
        match lower.as_str() {
            "jinaai/jina-embeddings-v2-base-code" => Some("onnx/model_quantized.onnx"),
            "snowflake/snowflake-arctic-embed-s" | "xenova/all-minilm-l6-v2" => {
                Some("onnx/model_int8.onnx")
            }
            "baai/bge-small-en-v1.5" | "baai/bge-base-en-v1.5" => Some("onnx/model.onnx"),
            _ => None,
        }
    }
}

pub fn infer_onnx_precision(name_or_path: &str) -> &'static str {
    let lower = name_or_path.to_ascii_lowercase();
    if ["int8", "uint8", "qint8", "quint8", "quantized", "q8", "q4", "bnb4"]
        .iter()
        .any(|tag| lower.contains(tag))
    {
        "int8"
    } else if lower.contains("fp16") || lower.contains("float16") || lower.contains("half") {
        "fp16"
    } else {
        "fp32"
    }
}

pub fn is_hf_artifact_cached(
    repo_name: &str,
    onnx_file: &str,
    external_data_file: Option<&str>,
) -> bool {
    let cache = Cache::from_env();
    let repo = Repo::new(repo_name.trim().to_string(), RepoType::Model);
    let cache_repo = cache.repo(repo);
    let has_tok = cache_repo
        .get("tokenizer.json")
        .or_else(|| cache_repo.get("onnx/tokenizer.json"))
        .is_some();
    let has_onnx = cache_repo.get(onnx_file.trim()).is_some();
    let has_ext = external_data_file.is_none_or(|ext| cache_repo.get(ext.trim()).is_some());
    has_tok && has_onnx && has_ext
}

pub fn is_preset_cached(preset: &MlPresetSpec) -> bool {
    is_hf_artifact_cached(preset.hf_repo, preset.onnx_file, preset.external_data_file)
}

pub fn validate_hf_repo_id(repo: &str) -> Result<(), &'static str> {
    let trimmed = repo.trim();
    if trimmed.len() < 3 || trimmed.len() > 160 {
        return Err("Repository ID must be between 3 and 160 characters (format: owner/model).");
    }
    if trimmed.contains("://")
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("Repository ID must be 'owner/model' without URLs, spaces, or path traversal.");
    }
    let mut parts = trimmed.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err("Repository ID must have exactly one '/' (format: owner/model).");
    };
    let valid_seg = |seg: &str| {
        !seg.is_empty()
            && !seg.starts_with('.')
            && !seg.ends_with('.')
            && !seg.starts_with('-')
            && !seg.ends_with('-')
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    };
    if !valid_seg(owner) || !valid_seg(name) {
        return Err("Repository owner and name may only use letters, digits, '-', '_', and '.'.");
    }
    Ok(())
}

pub fn validate_onnx_rel_path(file: &str) -> Result<(), &'static str> {
    let trimmed = file.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        || !trimmed.to_ascii_lowercase().ends_with(".onnx")
    {
        return Err("Model file must be a relative .onnx path (for example: onnx/model_int8.onnx).");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_preset_catalog_integrity_and_validation() {
        let mut ids = HashSet::new();
        for preset in embedding_presets().iter().chain(reranker_presets().iter()) {
            assert!(ids.insert(preset.id), "duplicate preset id: {}", preset.id);
            assert!(validate_hf_repo_id(preset.hf_repo).is_ok(), "invalid repo: {}", preset.hf_repo);
            assert!(validate_onnx_rel_path(preset.onnx_file).is_ok(), "invalid onnx: {}", preset.onnx_file);
            assert!((1.0..=5.0).contains(&preset.quality_score));
            assert!((1.0..=5.0).contains(&preset.speed_score));
            assert!((1.0..=5.0).contains(&preset.ram_score));
        }

        assert!(find_embedding_preset("jina-code-int8").is_some_and(|p| p.recommended));
        assert!(find_reranker_preset("bge-base-int8").is_some_and(|p| p.recommended));
        assert_eq!(default_onnx_file_for_repo("BAAI/bge-reranker-base", true), Some("onnx/model.onnx"));
        assert_eq!(default_onnx_file_for_repo("Snowflake/snowflake-arctic-embed-s", false), Some("onnx/model_int8.onnx"));
        assert_eq!(default_onnx_file_for_repo("unknown/model", false), None);

        assert_eq!(infer_onnx_precision("onnx/model_quantized.onnx"), "int8");
        assert_eq!(infer_onnx_precision("onnx/model_int8.onnx"), "int8");
        assert_eq!(infer_onnx_precision("onnx/model_fp16.onnx"), "fp16");
        assert_eq!(infer_onnx_precision("onnx/model.onnx"), "fp32");

        assert!(validate_hf_repo_id("jinaai/jina-embeddings-v2-base-code").is_ok());
        assert!(validate_hf_repo_id("Xenova/bge-reranker-base").is_ok());
        assert!(validate_hf_repo_id("").is_err());
        assert!(validate_hf_repo_id("no-slash").is_err());
        assert!(validate_hf_repo_id("a/b/c").is_err());
        assert!(validate_hf_repo_id("https://huggingface.co/a/b").is_err());
        assert!(validate_hf_repo_id("owner/../evil").is_err());
        assert!(validate_hf_repo_id("owner/model name").is_err());
        assert!(validate_onnx_rel_path("../model.onnx").is_err());
        assert!(validate_onnx_rel_path("/abs/model.onnx").is_err());
        assert!(validate_onnx_rel_path("model.bin").is_err());
        assert!(validate_onnx_rel_path("onnx/model.onnx").is_ok());
    }
}
