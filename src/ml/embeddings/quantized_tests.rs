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
    assert_eq!((arctic_opts.model_id.as_str(), arctic_opts.pooling, arctic_opts.prompt_style), (super::model::LEGACY_ARCTIC_MODEL_ID, PoolingMode::Cls, super::model::PromptStyle::ArcticQuery));
    let bge_m3_opts = super::model::infer_custom_onnx_options(std::path::Path::new("BAAI/bge-m3"));
    assert_eq!((bge_m3_opts.pooling, bge_m3_opts.prompt_style), (PoolingMode::Cls, super::model::PromptStyle::None));

    // Config-driven repo resolution must infer repo-specific ONNX file instead of forcing Jina's file
    let arctic_cfg = crate::config::GlobalMlConfig {
        embedding_repo: Some("Snowflake/snowflake-arctic-embed-s".to_string()),
        ..Default::default()
    };
    assert_eq!(
        super::model::resolved_embedding_onnx_file_opt_from(&arctic_cfg, "Snowflake/snowflake-arctic-embed-s").as_deref(),
        Some("onnx/model_int8.onnx")
    );
    assert_eq!(
        super::model::config_embedding_onnx_file_opt(&arctic_cfg, "Snowflake/snowflake-arctic-embed-s").as_deref(),
        Some("onnx/model_int8.onnx")
    );
    assert!(!super::model::is_default_embedding_config(&arctic_cfg));
    assert!(super::model::is_default_embedding_config(&crate::config::GlobalMlConfig::default()));

    // Exact HF lookup must not silently fall back to a different precision file
    let hf_root = temp_dir.join("hf_cache_emb");
    let snap = hf_root
        .join("models--owner--exact-emb")
        .join("snapshots")
        .join("rev1");
    std::fs::create_dir_all(snap.join("onnx")).unwrap();
    std::fs::create_dir_all(hf_root.join("models--owner--exact-emb").join("refs")).unwrap();
    std::fs::write(hf_root.join("models--owner--exact-emb").join("refs").join("main"), b"rev1").unwrap();
    std::fs::write(snap.join("tokenizer.json"), b"{}").unwrap();
    std::fs::write(snap.join("onnx").join("model_int8.onnx"), b"dummy").unwrap();
    let hf_cache = hf_hub::Cache::new(hf_root);
    assert!(super::model::find_hf_onnx_files_in_repo_exact(&hf_cache, "owner/exact-emb", "onnx/model_int8.onnx").is_some());
    assert!(super::model::find_hf_onnx_files_in_repo_exact(&hf_cache, "owner/exact-emb", "onnx/model.onnx").is_none());
    assert!(super::model::find_hf_onnx_files_in_repo_preferred(&hf_cache, "owner/exact-emb", Some("onnx/model.onnx")).is_some());

    // Legacy TOML config lacking [ml] parses cleanly; GlobalMlConfig round-trips
    let legacy_cfg: crate::config::AppConfig = toml::from_str("[server]\nmode = \"local\"\n").unwrap();
    assert_eq!(legacy_cfg.ml, crate::config::GlobalMlConfig::default());
    let mut cfg_with_ml = legacy_cfg;
    cfg_with_ml.ml.embedding_preset = Some("jina-code-fp16".to_string());
    cfg_with_ml.ml.reranker_preset = Some("bge-large-fp32".to_string());
    let encoded = toml::to_string_pretty(&cfg_with_ml).unwrap();
    let decoded: crate::config::AppConfig = toml::from_str(&encoded).unwrap();
    assert_eq!(decoded.ml, cfg_with_ml.ml);

    // Strict load against missing local path must fail cleanly without panicking
    let missing_ml = crate::config::GlobalMlConfig {
        embedding_local_path: Some(temp_dir.join("missing_model_dir").to_string_lossy().into_owned()),
        ..Default::default()
    };
    assert!(super::model::EmbeddingModel::load_strict_for_ml_config(&missing_ml).is_err());

    // dylib resolution + idempotent runtime readiness
    let missing_file = temp_dir.join("nonexistent_onnxruntime.dll");
    assert_ne!(resolve_onnx_dylib_path_with_override(missing_file.to_str()).as_deref(), Some(missing_file.as_path()));
    let dummy_dylib = temp_dir.join("dummy_onnxruntime.dll");
    std::fs::write(&dummy_dylib, b"not-a-real-dll").unwrap();
    assert_eq!(resolve_onnx_dylib_path_with_override(dummy_dylib.to_str()).as_deref(), Some(dummy_dylib.as_path()));
    assert_eq!(ensure_onnx_runtime_ready(), ensure_onnx_runtime_ready());

    let _ = std::fs::remove_dir_all(&temp_dir);
}
