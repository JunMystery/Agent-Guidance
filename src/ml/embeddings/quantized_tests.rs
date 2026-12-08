use super::model::PoolingMode;
use super::providers::{
    ExecutionProvider, detect_optimal_provider, ensure_onnx_runtime_ready,
    resolve_onnx_dylib_path_with_override, resolve_provider_candidates_for_override,
};
use super::quantized::OnnxQuantizedModel;

#[test]
fn test_detect_optimal_provider_env_overrides() {
    let cpu_chain = resolve_provider_candidates_for_override("cpu");
    assert_eq!(cpu_chain, vec![ExecutionProvider::Cpu]);

    let dml_chain = resolve_provider_candidates_for_override("directml");
    #[cfg(feature = "directml")]
    assert_eq!(
        dml_chain,
        vec![ExecutionProvider::DirectML { device_id: 0 }, ExecutionProvider::Cpu]
    );
    #[cfg(not(feature = "directml"))]
    assert_eq!(dml_chain, vec![ExecutionProvider::Cpu]);

    let cuda_chain = resolve_provider_candidates_for_override("cuda");
    #[cfg(any(feature = "cuda", feature = "onnx-cuda"))]
    assert_eq!(
        cuda_chain,
        vec![ExecutionProvider::Cuda { device_id: 0 }, ExecutionProvider::Cpu]
    );
    #[cfg(not(any(feature = "cuda", feature = "onnx-cuda")))]
    assert_eq!(cuda_chain, vec![ExecutionProvider::Cpu]);

    let (prov_auto, _) = detect_optimal_provider();
    assert!(matches!(
        prov_auto,
        ExecutionProvider::Cpu | ExecutionProvider::DirectML { .. } | ExecutionProvider::Cuda { .. }
    ));
}

#[test]
fn test_resolve_provider_candidates_priority_and_cpu_fallback() {
    assert_eq!(
        resolve_provider_candidates_for_override("cpu"),
        vec![ExecutionProvider::Cpu]
    );

    for mode in ["auto", "cuda", "directml", "dml"] {
        let chain = resolve_provider_candidates_for_override(mode);
        assert!(
            !chain.is_empty(),
            "Provider candidate chain for '{}' must not be empty",
            mode
        );
        assert_eq!(
            chain.last().copied(),
            Some(ExecutionProvider::Cpu),
            "Provider candidate chain for '{}' must end with CPU RAM fallback",
            mode
        );
    }

    let auto_chain = resolve_provider_candidates_for_override("auto");
    let first_cpu_idx = auto_chain
        .iter()
        .position(|p| matches!(p, ExecutionProvider::Cpu))
        .expect("CPU fallback must exist");
    for (idx, prov) in auto_chain.iter().enumerate() {
        if idx < first_cpu_idx {
            assert!(prov.is_gpu(), "GPU providers must precede CPU fallback");
            assert!(prov.is_compiled(), "Auto candidates must be compiled");
        }
    }
}

#[test]
fn test_pool_and_normalize_3d_tensor() {
    // 1 item in batch, 2 tokens, hidden_dim = 2
    let shape = [1i64, 2, 2];
    let data = [1.0f32, 2.0, 3.0, 4.0]; // token 1: [1, 2], token 2: [3, 4]
    let mask = [1i64, 1]; // both tokens active

    // Mean should be [(1+3)/2, (2+4)/2] = [2.0, 3.0]
    // Norm is sqrt(4 + 9) = sqrt(13) ~ 3.60555
    let res = OnnxQuantizedModel::pool_and_normalize(&shape, &data, &mask, 1, 2).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].len(), 2);

    let norm: f32 = res[0].iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-5);
    let expected_ratio = 2.0 / 3.0;
    let actual_ratio = res[0][0] / res[0][1];
    assert!((actual_ratio - expected_ratio).abs() < 1e-5);
}

#[test]
fn test_pool_and_normalize_3d_tensor_with_padding_mask() {
    // 1 item in batch, 2 tokens, hidden_dim = 2, second token is PADDING (mask = 0)
    let shape = [1i64, 2, 2];
    let data = [1.0f32, 2.0, 999.0, 999.0]; // token 1: [1, 2], token 2 (padded): [999, 999]
    let mask = [1i64, 0]; // second token masked out!

    // Mean should be ONLY token 1: [1.0, 2.0]
    let res = OnnxQuantizedModel::pool_and_normalize(&shape, &data, &mask, 1, 2).unwrap();
    assert_eq!(res.len(), 1);

    let norm: f32 = res[0].iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-5);
    let expected_ratio = 1.0 / 2.0;
    let actual_ratio = res[0][0] / res[0][1];
    assert!((actual_ratio - expected_ratio).abs() < 1e-5);
}

#[test]
fn test_pool_and_normalize_2d_tensor() {
    let shape = [2i64, 2]; // 2 items in batch, hidden_dim = 2
    let data = [3.0f32, 4.0, 0.0, 5.0];
    let mask = [1i64, 1];

    let res = OnnxQuantizedModel::pool_and_normalize(&shape, &data, &mask, 2, 1).unwrap();
    assert_eq!(res.len(), 2);
    let norm0: f32 = res[0].iter().map(|x| x * x).sum::<f32>().sqrt();
    let norm1: f32 = res[1].iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm0 - 1.0).abs() < 1e-5);
    assert!((norm1 - 1.0).abs() < 1e-5);
    assert!((res[0][0] - 0.6).abs() < 1e-5);
    assert!((res[0][1] - 0.8).abs() < 1e-5);
}

#[test]
fn test_model_discovery_precedence() {
    let temp_dir = std::env::temp_dir().join("ag_test_onnx_discovery");
    let _ = std::fs::create_dir_all(&temp_dir);

    // Write empty files
    let standard_onnx = temp_dir.join("model.onnx");
    let q8_onnx = temp_dir.join("bge-small-en-v1.5-q8.onnx");
    let _ = std::fs::write(&standard_onnx, b"dummy");
    let _ = std::fs::write(&q8_onnx, b"dummy");

    let (discovered, is_quantized) = OnnxQuantizedModel::discover_model_file(&temp_dir).unwrap();
    // Should prioritize q8 model over standard model.onnx
    assert!(is_quantized);
    assert!(discovered.to_string_lossy().contains("bge-small-en-v1.5-q8.onnx"));

    // Cleanup
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_pool_and_normalize_cls_mode() {
    let shape = [2i64, 2, 2];
    // Item 0: CLS [3, 4], Tok1 [99, 99] -> [0.6, 0.8]
    // Item 1: CLS [0, 5], Tok1 [99, 99] -> [0.0, 1.0]
    let data = [3.0f32, 4.0, 99.0, 99.0, 0.0, 5.0, 99.0, 99.0];
    let mask = [1i64, 1, 1, 1];

    let res = OnnxQuantizedModel::pool_and_normalize_with_mode(
        &shape,
        &data,
        &mask,
        2,
        2,
        PoolingMode::Cls,
    )
    .unwrap();
    assert_eq!(res.len(), 2);
    assert!((res[0][0] - 0.6).abs() < 1e-5);
    assert!((res[0][1] - 0.8).abs() < 1e-5);
    assert!((res[1][0] - 0.0).abs() < 1e-5);
    assert!((res[1][1] - 1.0).abs() < 1e-5);
}

#[test]
fn test_discover_model_file_checks_onnx_subdir() {
    let temp_dir = std::env::temp_dir().join(format!("ag_onnx_subdir_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let onnx_dir = temp_dir.join("onnx");
    std::fs::create_dir_all(&onnx_dir).unwrap();
    std::fs::write(onnx_dir.join("model_int8.onnx"), b"dummy").unwrap();

    let (discovered, is_quantized) = OnnxQuantizedModel::discover_model_file(&temp_dir).unwrap();
    assert!(is_quantized);
    assert!(discovered.ends_with("model_int8.onnx"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_resolve_onnx_dylib_path_ignores_missing_and_detects_real_file() {
    let temp_dir = std::env::temp_dir().join(format!("ag_ort_dylib_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();

    let missing_file = temp_dir.join("nonexistent_onnxruntime.dll");
    assert_ne!(
        resolve_onnx_dylib_path_with_override(missing_file.to_str()).as_deref(),
        Some(missing_file.as_path())
    );

    let dummy_dylib = temp_dir.join("dummy_onnxruntime.dll");
    std::fs::write(&dummy_dylib, b"not-a-real-dll").unwrap();
    assert_eq!(
        resolve_onnx_dylib_path_with_override(dummy_dylib.to_str()).as_deref(),
        Some(dummy_dylib.as_path())
    );

    // Should never panic or crash even when checking system availability (and idempotent on repeat calls)
    let ready_first = ensure_onnx_runtime_ready();
    let ready_second = ensure_onnx_runtime_ready();
    assert_eq!(ready_first, ready_second);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_direct_onnx_file_discovery_and_custom_model_id() {
    let temp_dir = std::env::temp_dir().join(format!("ag_direct_onnx_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let onnx_dir = temp_dir.join("e5-small-v2").join("onnx");
    std::fs::create_dir_all(&onnx_dir).unwrap();
    let direct_file = onnx_dir.join("model_quantized.onnx");
    std::fs::write(&direct_file, b"dummy").unwrap();

    let (discovered, is_quantized) = OnnxQuantizedModel::discover_model_file(&direct_file).unwrap();
    assert_eq!(discovered, direct_file);
    assert!(is_quantized);

    let opts = super::model::infer_custom_onnx_options(&direct_file);
    assert_eq!(opts.model_id, "e5-small-v2");
    assert_eq!(opts.pooling, PoolingMode::Mean);
    assert_eq!(opts.prompt_style, super::model::PromptStyle::E5Prefix);

    let arctic_opts = super::model::infer_custom_onnx_options(std::path::Path::new("models/snowflake-arctic-embed-s"));
    assert_eq!(arctic_opts.model_id, super::model::DEFAULT_EMBEDDING_MODEL_ID);
    assert_eq!(arctic_opts.pooling, PoolingMode::Cls);

    let _ = std::fs::remove_dir_all(&temp_dir);
}
