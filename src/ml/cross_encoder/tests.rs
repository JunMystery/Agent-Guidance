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
    let _ = std::fs::remove_dir_all(&temp_dir);
}
