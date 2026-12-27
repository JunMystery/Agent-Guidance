use super::candle::pack_padded_batch;
use super::onnx::{discover_reranker_onnx, extract_logits, infer_is_multilingual};
use candle_core::Device;

#[test]
fn test_pack_padded_batch_padding_and_empty_rejection() {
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
    ).unwrap();
    assert_eq!(ids.dims(), &[2, 5]);
    assert_eq!(mask.dims(), &[2, 5]);
    assert_eq!(types.dims(), &[2, 5]);
    assert_eq!(ids.to_vec2::<u32>().unwrap(), vec![vec![101, 200, 102, 0, 0], vec![101, 300, 301, 302, 102]]);
    assert_eq!(mask.to_vec2::<u32>().unwrap(), vec![vec![1, 1, 1, 0, 0], vec![1, 1, 1, 1, 1]]);
    assert_eq!(types.to_vec2::<u32>().unwrap(), vec![vec![0, 0, 1, 0, 0], vec![0, 0, 1, 1, 1]]);

    assert!(pack_padded_batch(&[], &device).is_err());
    let empty: [u32; 0] = [];
    assert!(pack_padded_batch(&[(&empty, &empty, &empty)], &device).is_err());
}

#[test]
fn test_onnx_logits_multilingual_discovery_and_max_len_clamping() {
    use super::{parse_reranker_max_len, DEFAULT_RERANKER_MAX_SEQ_LEN};

    assert_eq!(extract_logits(&[], &[], 0).unwrap(), Vec::<f32>::new());
    assert_eq!(extract_logits(&[2], &[1.2, -0.4], 2).unwrap(), vec![1.2, -0.4]);
    assert_eq!(extract_logits(&[2, 1], &[0.5, 2.5], 2).unwrap(), vec![0.5, 2.5]);
    assert_eq!(extract_logits(&[2, 2], &[-1.0, 3.0, 0.2, 0.8], 2).unwrap(), vec![3.0, 0.8]);
    assert!(extract_logits(&[1], &[0.5], 2).is_err());
    assert!(extract_logits(&[2, 1], &[0.5], 2).is_err());
    assert!(extract_logits(&[2, 3], &[0.0; 6], 2).is_err());
    assert!(extract_logits(&[1, 1, 1], &[0.0], 1).is_err());

    assert_eq!(super::onnx::DEFAULT_RERANKER_HF_REPO, "Xenova/bge-reranker-base");
    assert_eq!(super::onnx::DEFAULT_RERANKER_MODEL_ID, "bge-reranker-base");
    assert_eq!(super::onnx::LEGACY_RERANKER_HF_REPO, "cross-encoder/ms-marco-MiniLM-L-6-v2");
    assert!(!infer_is_multilingual("Xenova/bge-reranker-base/onnx/model_int8.onnx"));
    assert!(!infer_is_multilingual("ms-marco-MiniLM-L-6-v2/onnx/model_quint8_avx2.onnx"));
    assert!(infer_is_multilingual("cross-encoder/mmarco-mMiniLMv2-L12-H384-v1/model_quantized.onnx"));
    assert!(infer_is_multilingual("bge-reranker-v2-m3/model_int8.onnx"));

    assert_eq!(parse_reranker_max_len(None), DEFAULT_RERANKER_MAX_SEQ_LEN);
    assert_eq!(parse_reranker_max_len(Some("")), DEFAULT_RERANKER_MAX_SEQ_LEN);
    assert_eq!(parse_reranker_max_len(Some("  ")), DEFAULT_RERANKER_MAX_SEQ_LEN);
    assert_eq!(parse_reranker_max_len(Some("abc")), DEFAULT_RERANKER_MAX_SEQ_LEN);
    assert_eq!(parse_reranker_max_len(Some("16")), DEFAULT_RERANKER_MAX_SEQ_LEN);
    assert_eq!(parse_reranker_max_len(Some("31")), DEFAULT_RERANKER_MAX_SEQ_LEN);
    assert_eq!(parse_reranker_max_len(Some("32")), 32);
    assert_eq!(parse_reranker_max_len(Some(" 384 ")), 384);
    assert_eq!(parse_reranker_max_len(Some("512")), 512);
    assert_eq!(parse_reranker_max_len(Some("513")), DEFAULT_RERANKER_MAX_SEQ_LEN);
    assert_eq!(parse_reranker_max_len(Some("1024")), DEFAULT_RERANKER_MAX_SEQ_LEN);

    let temp_dir = std::env::temp_dir().join(format!("ag_ce_direct_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let onnx_file = temp_dir.join("custom_reranker.onnx");
    let bad_file = temp_dir.join("not_onnx.bin");
    std::fs::write(&onnx_file, b"dummy").unwrap();
    std::fs::write(&bad_file, b"dummy").unwrap();
    assert_eq!(discover_reranker_onnx(&onnx_file).unwrap(), onnx_file);
    assert!(discover_reranker_onnx(&bad_file).is_err());

    let baai_cfg = crate::config::GlobalMlConfig {
        reranker_repo: Some("BAAI/bge-reranker-base".to_string()),
        ..Default::default()
    };
    assert_eq!(
        super::onnx::resolved_reranker_onnx_file_opt_from(&baai_cfg, "BAAI/bge-reranker-base").as_deref(),
        Some("onnx/model.onnx")
    );
    assert_eq!(
        super::onnx::config_reranker_onnx_file_opt(&baai_cfg, "BAAI/bge-reranker-base").as_deref(),
        Some("onnx/model.onnx")
    );

    // Strict reranker lookup must reject fallback to a different precision file
    let hf_root = temp_dir.join("hf_cache_ce");
    let snap = hf_root
        .join("models--owner--exact-ce")
        .join("snapshots")
        .join("rev1");
    std::fs::create_dir_all(snap.join("onnx")).unwrap();
    std::fs::create_dir_all(hf_root.join("models--owner--exact-ce").join("refs")).unwrap();
    std::fs::write(hf_root.join("models--owner--exact-ce").join("refs").join("main"), b"rev1").unwrap();
    std::fs::write(snap.join("tokenizer.json"), b"{}").unwrap();
    std::fs::write(snap.join("onnx").join("model_int8.onnx"), b"dummy").unwrap();
    let hf_cache = hf_hub::Cache::new(hf_root);
    assert!(super::onnx::find_single_hf_reranker_files(&hf_cache, "owner/exact-ce", Some("onnx/model_int8.onnx"), true).is_some());
    assert!(super::onnx::find_single_hf_reranker_files(&hf_cache, "owner/exact-ce", Some("onnx/model_fp16.onnx"), true).is_none());
    assert!(super::onnx::find_single_hf_reranker_files(&hf_cache, "owner/exact-ce", Some("onnx/model_fp16.onnx"), false).is_some());
    let _ = std::fs::remove_dir_all(&temp_dir);
}
