use super::model::PoolingMode;
use super::providers::{
    ExecutionProvider, detect_optimal_provider, ensure_onnx_runtime_ready,
    resolve_onnx_dylib_path_with_override, resolve_provider_candidates_for_override,
};
use super::quantized::OnnxQuantizedModel;

#[test]
fn test_provider_env_overrides_priority_and_cpu_fallback() {
    let cpu_chain = resolve_provider_candidates_for_override("cpu");
    assert_eq!(cpu_chain, vec![ExecutionProvider::Cpu]);

    let dml_chain = resolve_provider_candidates_for_override("directml");
    #[cfg(feature = "directml")]
    assert_eq!(dml_chain, vec![ExecutionProvider::DirectML { device_id: 0 }, ExecutionProvider::Cpu]);
    #[cfg(not(feature = "directml"))]
    assert_eq!(dml_chain, vec![ExecutionProvider::Cpu]);

    let cuda_chain = resolve_provider_candidates_for_override("cuda");
    #[cfg(any(feature = "cuda", feature = "onnx-cuda"))]
    assert_eq!(cuda_chain, vec![ExecutionProvider::Cuda { device_id: 0 }, ExecutionProvider::Cpu]);
    #[cfg(not(any(feature = "cuda", feature = "onnx-cuda")))]
    assert_eq!(cuda_chain, vec![ExecutionProvider::Cpu]);

    let (prov_auto, _) = detect_optimal_provider();
    assert!(matches!(
        prov_auto,
        ExecutionProvider::Cpu | ExecutionProvider::DirectML { .. } | ExecutionProvider::Cuda { .. }
    ));

    for mode in ["auto", "cuda", "directml", "dml"] {
        let chain = resolve_provider_candidates_for_override(mode);
        assert!(!chain.is_empty(), "Provider chain for '{mode}' must not be empty");
        assert_eq!(chain.last().copied(), Some(ExecutionProvider::Cpu), "Chain for '{mode}' must end with CPU fallback");
    }

    let auto_chain = resolve_provider_candidates_for_override("auto");
    let first_cpu_idx = auto_chain.iter().position(|p| matches!(p, ExecutionProvider::Cpu)).expect("CPU fallback must exist");
    for prov in &auto_chain[..first_cpu_idx] {
        assert!(prov.is_gpu() && prov.is_compiled(), "GPU candidates must be compiled and precede CPU");
    }
}

#[test]
fn test_pool_and_normalize_3d_masked_2d_and_cls_modes() {
    // 3D unmasked mean
    let res3 = OnnxQuantizedModel::pool_and_normalize(&[1i64, 2, 2], &[1.0f32, 2.0, 3.0, 4.0], &[1i64, 1], 1, 2).unwrap();
    let norm3: f32 = res3[0].iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm3 - 1.0).abs() < 1e-5 && ((res3[0][0] / res3[0][1]) - (2.0 / 3.0)).abs() < 1e-5);

    // 3D masked padding
    let res_m = OnnxQuantizedModel::pool_and_normalize(&[1i64, 2, 2], &[1.0f32, 2.0, 999.0, 999.0], &[1i64, 0], 1, 2).unwrap();
    let norm_m: f32 = res_m[0].iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm_m - 1.0).abs() < 1e-5 && ((res_m[0][0] / res_m[0][1]) - 0.5).abs() < 1e-5);

    // 2D tensor
    let res2 = OnnxQuantizedModel::pool_and_normalize(&[2i64, 2], &[3.0f32, 4.0, 0.0, 5.0], &[1i64, 1], 2, 1).unwrap();
    assert!((res2[0][0] - 0.6).abs() < 1e-5 && (res2[0][1] - 0.8).abs() < 1e-5);
    assert!((res2[1].iter().map(|x| x * x).sum::<f32>().sqrt() - 1.0).abs() < 1e-5);

    // CLS mode
    let res_cls = OnnxQuantizedModel::pool_and_normalize_with_mode(
        &[2i64, 2, 2],
        &[3.0f32, 4.0, 99.0, 99.0, 0.0, 5.0, 99.0, 99.0],
        &[1i64, 1, 1, 1],
        2,
        2,
        PoolingMode::Cls,
    ).unwrap();
    assert!((res_cls[0][0] - 0.6).abs() < 1e-5 && (res_cls[0][1] - 0.8).abs() < 1e-5);
    assert!((res_cls[1][0] - 0.0).abs() < 1e-5 && (res_cls[1][1] - 1.0).abs() < 1e-5);
}

#[test]
fn test_onnx_model_discovery_precedence_subdir_direct_and_dylib() {
    let temp_dir = std::env::temp_dir().join(format!("ag_onnx_disc_{}_{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();

    // q8 takes precedence over model.onnx
    let prec_dir = temp_dir.join("prec");
    std::fs::create_dir_all(&prec_dir).unwrap();
    std::fs::write(prec_dir.join("model.onnx"), b"dummy").unwrap();
    std::fs::write(prec_dir.join("bge-small-en-v1.5-q8.onnx"), b"dummy").unwrap();
    let (discovered, is_q) = OnnxQuantizedModel::discover_model_file(&prec_dir).unwrap();
    assert!(is_q && discovered.to_string_lossy().contains("bge-small-en-v1.5-q8.onnx"));

    // onnx/ subdir check
    let sub_dir = temp_dir.join("sub");
    std::fs::create_dir_all(sub_dir.join("onnx")).unwrap();
    std::fs::write(sub_dir.join("onnx").join("model_int8.onnx"), b"dummy").unwrap();
    let (sub_disc, sub_q) = OnnxQuantizedModel::discover_model_file(&sub_dir).unwrap();
    assert!(sub_q && sub_disc.ends_with("model_int8.onnx"));

    // Direct onnx file + custom model options
    let e5_onnx = temp_dir.join("e5-small-v2").join("onnx");
    std::fs::create_dir_all(&e5_onnx).unwrap();
    let direct_file = e5_onnx.join("model_quantized.onnx");
    std::fs::write(&direct_file, b"dummy").unwrap();
    let (dir_disc, dir_q) = OnnxQuantizedModel::discover_model_file(&direct_file).unwrap();
    assert!(dir_q && dir_disc == direct_file);
    let opts = super::model::infer_custom_onnx_options(&direct_file);
    assert_eq!((opts.model_id.as_str(), opts.pooling, opts.prompt_style), ("e5-small-v2", PoolingMode::Mean, super::model::PromptStyle::E5Prefix));
    let arctic_opts = super::model::infer_custom_onnx_options(std::path::Path::new("models/snowflake-arctic-embed-s"));
    assert_eq!((arctic_opts.model_id.as_str(), arctic_opts.pooling), (super::model::DEFAULT_EMBEDDING_MODEL_ID, PoolingMode::Cls));

    // dylib resolution + idempotent runtime readiness
    let missing_file = temp_dir.join("nonexistent_onnxruntime.dll");
    assert_ne!(resolve_onnx_dylib_path_with_override(missing_file.to_str()).as_deref(), Some(missing_file.as_path()));
    let dummy_dylib = temp_dir.join("dummy_onnxruntime.dll");
    std::fs::write(&dummy_dylib, b"not-a-real-dll").unwrap();
    assert_eq!(resolve_onnx_dylib_path_with_override(dummy_dylib.to_str()).as_deref(), Some(dummy_dylib.as_path()));
    assert_eq!(ensure_onnx_runtime_ready(), ensure_onnx_runtime_ready());

    let _ = std::fs::remove_dir_all(&temp_dir);
}
