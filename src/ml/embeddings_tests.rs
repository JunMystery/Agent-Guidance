    use super::*;

    #[test]
    fn test_prefix_cosine_and_device_resolution() {
        assert_eq!(
            model::format_embedding_input("test code", Some("query"), model::PromptStyle::ArcticQuery),
            "Represent this sentence for searching relevant passages: test code"
        );
        assert_eq!(model::format_embedding_input("test code", Some("passage"), model::PromptStyle::ArcticQuery), "test code");
        assert_eq!(model::format_embedding_input("test code", Some("query"), model::PromptStyle::E5Prefix), "query: test code");

        let v1 = vec![1.0, 0.0, 0.0];
        let v2 = vec![1.0, 0.0, 0.0];
        let v3 = vec![0.0, 1.0, 0.0];
        assert!((cosine_similarity(&v1, &v2) - 1.0).abs() < 1e-5);
        assert!((cosine_similarity(&v1, &v3) - 0.0).abs() < 1e-5);

        let (dev, name) = device::resolve_optimal_device_for_override("cpu");
        assert!(matches!(dev, Device::Cpu));
        assert_eq!(name, "CPU");
        let (_dev_auto, name_auto) = device::resolve_optimal_device_for_override("auto");
        assert!(!name_auto.is_empty());
    }

    #[test]
    fn test_batch_empty_and_numerical_equivalence() {
        if let Ok(model) = cached_model() {
            let empty = model.embed_batch(&[], Some("passage"), 16);
            assert!(empty.is_ok() && empty.unwrap().is_empty());

            let texts = [
                "Implement JWT authentication middleware",
                "Configure PostgreSQL index on user_id",
                "Setup Prometheus metrics exporter",
                "Handle websocket reconnect backoff",
            ];
            let single_vecs: Vec<_> = texts.iter().map(|t| model.embed_text(t, Some("passage")).unwrap()).collect();
            let batch_vecs = model.embed_batch(&texts, Some("passage"), 2).unwrap();
            assert_eq!(batch_vecs.len(), texts.len());
            for i in 0..texts.len() {
                let sim = cosine_similarity(&single_vecs[i], &batch_vecs[i]);
                // Int8 dynamic-quantized JinaBERT/ALiBi with padding shows minor (~0.015) batching drift vs b=1.
                assert!(sim >= 0.98, "Batch vector {} deviates from single vector (sim: {})", i, sim);
            }
        }
    }

    #[test]
    #[allow(clippy::approx_constant)]
    fn test_gpu_skill_matrix_scoring_and_batch_cosine_and_fallback() {
        let dev = Device::Cpu;
        let vectors = vec![vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0], vec![0.7071, 0.7071, 0.0]];
        let matrix = GpuSkillMatrix::from_vectors(&vectors, 12345, "model-a", &dev).unwrap();
        assert_eq!((matrix.count, matrix.dim, matrix.model_id.as_str()), (3, 3, "model-a"));
        assert!(search::gpu_matrix_matches(&matrix, 12345, 3, "model-a"));
        assert!(!search::gpu_matrix_matches(&matrix, 12345, 3, "model-b"));
        let ragged = vec![vec![1.0, 0.0], vec![1.0, 0.0, 0.0]];
        assert!(GpuSkillMatrix::from_vectors(&ragged, 1, "model-a", &dev).unwrap_err().to_string().contains("Ragged"));
        let scores = matrix.score_query(&[1.0, 0.0, 0.0], &dev).unwrap();
        assert_eq!(scores.len(), 3);
        assert!((scores[0] - 1.0).abs() < 1e-5 && (scores[1] - 0.0).abs() < 1e-5 && (scores[2] - 0.7071).abs() < 1e-4);

        let batch_scores = gpu_batch_cosine_similarity(
            &[0.0, 1.0, 0.0],
            &[vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0], vec![0.0, -1.0, 0.0]],
            &dev,
        ).unwrap();
        assert!((batch_scores[0] - 0.0).abs() < 1e-5 && (batch_scores[1] - 1.0).abs() < 1e-5 && (batch_scores[2] + 1.0).abs() < 1e-5);

        let (fb_matrix, label) = GpuSkillMatrix::from_vectors_with_fallback(&vectors[..2], 99, "model-a", &dev).unwrap();
        assert_eq!((label, fb_matrix.count), ("CPU (RAM)", 2));
        let fb_scores = fb_matrix.score_query(&[1.0, 0.0, 0.0], &dev).unwrap();
        assert!((fb_scores[0] - 1.0).abs() < 1e-5 && (fb_scores[1] - 0.0).abs() < 1e-5);
    }

    #[test]
    #[ignore = "spawns real background model warmup; run with --ignored"]
    fn test_spawn_background_auto_warmup_activates_models() {
        spawn_background_auto_warmup();
        for _ in 0..100 {
            if is_warmup_complete() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(is_warmup_complete(), "Warmup must be complete");
    }

    fn make_dummy_skills(prefix: &str, count: usize) -> (Vec<crate::catalog::store::SkillItem>, Vec<Vec<f32>>) {
        let mut skills = Vec::with_capacity(count);
        let mut vecs = Vec::with_capacity(count);
        for i in 0..count {
            let name = format!("{}-skill-{}", prefix, i);
            skills.push(crate::catalog::store::SkillItem {
                name: name.clone(),
                relative_path: format!("{}/SKILL.md", name),
                source: crate::catalog::store::SkillSource::Embedded,
                content: format!("# {}\nDummy content {}", name, i),
            });
            vecs.push(vec![1.0, (i as f32) * 0.01, 0.0]);
        }
        (skills, vecs)
    }

    #[test]
    fn test_passage_cache_eviction_gpu_matrix_guard_and_precomputed_reject() {
        let missing = vec![crate::catalog::store::SkillItem {
            name: "__nonexistent_skill_for_zero_vector_test__".to_string(),
            relative_path: "__nonexistent_skill_for_zero_vector_test__/SKILL.md".to_string(),
            source: crate::catalog::store::SkillSource::Embedded,
            content: "# Nonexistent".to_string(),
        }];
        assert!(precomputed::load_precomputed_cache(&missing).is_none());

        let cache = std::sync::RwLock::new(Vec::<cache::PassageCache>::new());
        let gpu_slot = std::sync::RwLock::new(None::<gpu::GpuSkillMatrix>);

        let (full_skills, full_vecs) = make_dummy_skills("full", cache::MIN_GPU_MATRIX_SKILLS);
        let full_fp = precomputed::catalog_fingerprint(&full_skills);
        let _ = cache::store_passage_cache_into(&cache, &gpu_slot, "model-a", full_vecs, &full_skills, true);
        assert_eq!(cache.read().unwrap().len(), 1);
        assert_eq!(gpu_slot.read().unwrap().as_ref().unwrap().count, cache::MIN_GPU_MATRIX_SKILLS);
        assert_eq!(gpu_slot.read().unwrap().as_ref().unwrap().fingerprint, full_fp);

        let mut slice_batches = Vec::new();
        for idx in 0..5 {
            let (slice_skills, slice_vecs) = make_dummy_skills(&format!("slice{}", idx), 20);
            let _ = cache::store_passage_cache_into(&cache, &gpu_slot, "model-a", slice_vecs, &slice_skills, true);
            slice_batches.push(slice_skills);
        }
        assert_eq!(cache.read().unwrap().len(), cache::MAX_PASSAGE_CACHE_ENTRIES);
        assert!(cache::lookup_passage_vectors_in(&cache, &full_skills, "model-a").is_some(), "Full catalog must be retained");
        assert!(cache::lookup_passage_vectors_in(&cache, &full_skills, "model-b").is_none(), "Mismatched model_id must miss cache");
        assert!(cache::lookup_passage_vectors_in(&cache, &slice_batches[0], "model-a").is_none());
        assert!(cache::lookup_passage_vectors_in(&cache, &slice_batches[1], "model-a").is_none());
        for s in &slice_batches[2..] {
            assert!(cache::lookup_passage_vectors_in(&cache, s, "model-a").is_some());
        }
        // Small 20-skill slices must not overwrite GPU matrix
        assert_eq!(gpu_slot.read().unwrap().as_ref().unwrap().count, cache::MIN_GPU_MATRIX_SKILLS);
        assert_eq!(gpu_slot.read().unwrap().as_ref().unwrap().fingerprint, full_fp);

        // Hybrid search with context preserves hits
        let (ctx_skills, _) = make_dummy_skills("ctx", 5);
        let direct = search::hybrid_vector_search("ctx-skill-2", &ctx_skills, 3);
        let with_ctx = search::hybrid_vector_search_with_context("ctx-skill-2", &ctx_skills, 3);
        assert_eq!(direct.len(), with_ctx.hits.len());
        assert!(!with_ctx.hits.is_empty() && direct[0].1.name == with_ctx.hits[0].1.name && with_ctx.hits[0].1.name == "ctx-skill-2");
    }

    #[test]
    fn test_bge_hf_autoload_skipped_and_jina_arctic_model_alignment() {
        assert_eq!(model::DEFAULT_EMBEDDING_MODEL_ID, "jina-embeddings-v2-base-code");
        assert_eq!(
            model::onnx_hf_fallback_repos(),
            &[
                "jinaai/jina-embeddings-v2-base-code",
                "Snowflake/snowflake-arctic-embed-s",
            ]
        );
        assert!(!model::onnx_hf_fallback_repos().contains(&"BAAI/bge-small-en-v1.5"));

        // resolve_repo_paths must fail cleanly for uncached BGE probe
        assert!(model::resolve_repo_paths("BAAI/bge-small-en-v1.5", &["__nonexistent__.onnx"]).is_err());

        // Create an isolated HF cache dir in std::env::temp_dir() containing ONLY BGE ONNX
        let unique = format!(
            "ag_hf_align_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let hf_root = std::env::temp_dir().join(unique);
        let bge_repo = hf_root.join("models--BAAI--bge-small-en-v1.5");
        let bge_snap = bge_repo.join("snapshots").join("rev_bge");
        std::fs::create_dir_all(bge_repo.join("refs")).unwrap();
        std::fs::create_dir_all(&bge_snap).unwrap();
        std::fs::write(bge_repo.join("refs").join("main"), "rev_bge").unwrap();
        std::fs::write(bge_snap.join("model_quantized.onnx"), b"dummy").unwrap();
        std::fs::write(bge_snap.join("tokenizer.json"), b"{}").unwrap();

        let hf_cache = hf_hub::Cache::new(hf_root.clone());
        assert!(
            model::find_hf_onnx_dir_in_cache(&hf_cache).is_none(),
            "BGE model in HF cache must NOT be auto-loaded"
        );

        // Add Arctic ONNX snapshot to the same isolated HF cache; now discovery succeeds with Arctic
        let arctic_repo = hf_root.join("models--Snowflake--snowflake-arctic-embed-s");
        let arctic_snap = arctic_repo.join("snapshots").join("rev_arctic");
        let arctic_onnx_dir = arctic_snap.join("onnx");
        std::fs::create_dir_all(arctic_repo.join("refs")).unwrap();
        std::fs::create_dir_all(&arctic_onnx_dir).unwrap();
        std::fs::write(arctic_repo.join("refs").join("main"), "rev_arctic").unwrap();
        std::fs::write(arctic_onnx_dir.join("model_int8.onnx"), b"dummy").unwrap();
        std::fs::write(arctic_snap.join("tokenizer.json"), b"{}").unwrap();

        let found_arctic = model::find_hf_onnx_files_in_repo(
            &hf_cache,
            "Snowflake/snowflake-arctic-embed-s",
        );
        assert_eq!(
            found_arctic,
            Some((
                arctic_onnx_dir.join("model_int8.onnx"),
                arctic_snap.join("tokenizer.json")
            ))
        );

        let _ = std::fs::remove_dir_all(&hf_root);
    }
