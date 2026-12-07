    use super::*;

    #[test]
    fn test_prefix_formatting() {
        let prompt_query = model::format_embedding_input("test code", Some("query"), model::PromptStyle::ArcticQuery);
        let prompt_passage = model::format_embedding_input("test code", Some("passage"), model::PromptStyle::ArcticQuery);
        assert_eq!(
            prompt_query,
            "Represent this sentence for searching relevant passages: test code"
        );
        assert_eq!(prompt_passage, "test code");
        assert_eq!(
            model::format_embedding_input("test code", Some("query"), model::PromptStyle::E5Prefix),
            "query: test code"
        );
    }

    #[test]
    fn test_cosine_similarity() {
        let v1 = vec![1.0, 0.0, 0.0];
        let v2 = vec![1.0, 0.0, 0.0];
        let v3 = vec![0.0, 1.0, 0.0];
        assert!((cosine_similarity(&v1, &v2) - 1.0).abs() < 1e-5);
        assert!((cosine_similarity(&v1, &v3) - 0.0).abs() < 1e-5);
    }


    #[test]
    fn test_device_resolution_and_env_override() {
        // 1. Test forced CPU via env var
        unsafe {
            std::env::set_var("AGENT_GUIDANCE_DEVICE", "cpu");
        }
        let (dev, name) = resolve_optimal_device();
        assert!(matches!(dev, Device::Cpu));
        assert_eq!(name, "CPU");

        // 2. Test auto mode resolution
        unsafe {
            std::env::set_var("AGENT_GUIDANCE_DEVICE", "auto");
        }
        let (_dev_auto, _name_auto) = resolve_optimal_device();
        // Should resolve cleanly without panicking
    }

    #[test]
    fn test_batch_empty_input() {
        if let Ok(model) = cached_model() {
            let res = model.embed_batch(&[], Some("passage"), 16);
            assert!(res.is_ok());
            assert!(res.unwrap().is_empty());
        }
    }

    #[test]
    fn test_batch_embedding_numerical_equivalence() {
        if let Ok(model) = cached_model() {
            let texts = [
                "Implement JWT authentication middleware",
                "Configure PostgreSQL index on user_id",
                "Setup Prometheus metrics exporter",
                "Handle websocket reconnect backoff",
            ];

            // 1. Single embeddings
            let mut single_vecs = Vec::new();
            for t in &texts {
                let v = model.embed_text(t, Some("passage")).unwrap();
                single_vecs.push(v);
            }

            // 2. Batch embeddings with batch_size = 2 (triggers multi-chunk batching)
            let batch_vecs = model.embed_batch(&texts, Some("passage"), 2).unwrap();
            assert_eq!(batch_vecs.len(), texts.len());

            // 3. Verify numerical equivalence (Cosine similarity >= 0.9999)
            for i in 0..texts.len() {
                let sim = cosine_similarity(&single_vecs[i], &batch_vecs[i]);
                assert!(
                    sim >= 0.9999,
                    "Batch vector {} deviates from single vector (sim: {})",
                    i,
                    sim
                );
            }
        }
    }

    #[test]
    #[allow(clippy::approx_constant)]
    fn test_gpu_skill_matrix_scoring_equivalence() {
        let dev = Device::Cpu;
        let v1 = vec![1.0, 0.0, 0.0];
        let v2 = vec![0.0, 1.0, 0.0];
        let v3 = vec![0.7071, 0.7071, 0.0];
        let vectors = vec![v1, v2, v3];

        let matrix = GpuSkillMatrix::from_vectors(&vectors, 12345, &dev).unwrap();
        assert_eq!(matrix.count, 3);
        assert_eq!(matrix.dim, 3);

        let query = vec![1.0, 0.0, 0.0];
        let scores = matrix.score_query(&query, &dev).unwrap();
        assert_eq!(scores.len(), 3);
        assert!((scores[0] - 1.0).abs() < 1e-5);
        assert!((scores[1] - 0.0).abs() < 1e-5);
        assert!((scores[2] - 0.7071).abs() < 1e-4);
    }

    #[test]
    fn test_gpu_batch_cosine_similarity() {
        let dev = Device::Cpu;
        let query = vec![0.0, 1.0, 0.0];
        let targets = vec![
            vec![1.0, 0.0, 0.0],
            vec![0.0, 1.0, 0.0],
            vec![0.0, -1.0, 0.0],
        ];
        let scores = gpu_batch_cosine_similarity(&query, &targets, &dev).unwrap();
        assert_eq!(scores.len(), 3);
        assert!((scores[0] - 0.0).abs() < 1e-5);
        assert!((scores[1] - 1.0).abs() < 1e-5);
        assert!((scores[2] - (-1.0)).abs() < 1e-5);
    }

    #[test]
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

    #[test]
    fn test_load_precomputed_cache_rejects_missing_skills_instead_of_zero_vectors() {
        let missing = vec![crate::catalog::store::SkillItem {
            name: "__nonexistent_skill_for_zero_vector_test__".to_string(),
            relative_path: "__nonexistent_skill_for_zero_vector_test__/SKILL.md".to_string(),
            source: crate::catalog::store::SkillSource::Embedded,
            content: "# Nonexistent".to_string(),
        }];
        assert!(precomputed::load_precomputed_cache(&missing).is_none());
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
    fn test_passage_cache_bounded_eviction_retains_full_catalog() {
        let cache = std::sync::RwLock::new(Vec::<cache::PassageCache>::new());
        let gpu_slot = std::sync::RwLock::new(None::<gpu::GpuSkillMatrix>);

        let (full_skills, full_vecs) = make_dummy_skills("full", cache::MIN_GPU_MATRIX_SKILLS);
        let _ = cache::store_passage_cache_into(&cache, &gpu_slot, full_vecs, &full_skills, true);
        assert_eq!(cache.read().unwrap().len(), 1);

        // Insert 5 distinct 20-skill slices (exceeding MAX_PASSAGE_CACHE_ENTRIES = 4)
        let mut slice_batches = Vec::new();
        for idx in 0..5 {
            let (slice_skills, slice_vecs) = make_dummy_skills(&format!("slice{}", idx), 20);
            let _ = cache::store_passage_cache_into(&cache, &gpu_slot, slice_vecs, &slice_skills, true);
            slice_batches.push(slice_skills);
        }

        let guard = cache.read().unwrap();
        assert_eq!(guard.len(), cache::MAX_PASSAGE_CACHE_ENTRIES);
        drop(guard);

        // Full catalog entry must still be retained while oldest small slices were evicted
        assert!(
            cache::lookup_passage_vectors_in(&cache, &full_skills).is_some(),
            "Full catalog entry should be retained when small slices evict"
        );
        assert!(
            cache::lookup_passage_vectors_in(&cache, &slice_batches[0]).is_none(),
            "Oldest small slice should have been evicted"
        );
        assert!(
            cache::lookup_passage_vectors_in(&cache, &slice_batches[1]).is_none(),
            "Second oldest small slice should have been evicted"
        );
        assert!(cache::lookup_passage_vectors_in(&cache, &slice_batches[2]).is_some());
        assert!(cache::lookup_passage_vectors_in(&cache, &slice_batches[3]).is_some());
        assert!(cache::lookup_passage_vectors_in(&cache, &slice_batches[4]).is_some());
    }

    #[test]
    fn test_gpu_skill_matrix_not_overwritten_by_small_20_skill_slice() {
        let cache = std::sync::RwLock::new(Vec::<cache::PassageCache>::new());
        let gpu_slot = std::sync::RwLock::new(None::<gpu::GpuSkillMatrix>);

        let (full_skills, full_vecs) = make_dummy_skills("catalog", cache::MIN_GPU_MATRIX_SKILLS);
        let full_fp = precomputed::catalog_fingerprint(&full_skills);
        let _ = cache::store_passage_cache_into(&cache, &gpu_slot, full_vecs, &full_skills, true);

        {
            let g = gpu_slot.read().unwrap();
            let matrix = g.as_ref().expect("GPU matrix should be populated for >= 128 skills");
            assert_eq!(matrix.count, cache::MIN_GPU_MATRIX_SKILLS);
            assert_eq!(matrix.fingerprint, full_fp);
        }

        // Now store a small 20-skill slice (even with allow_gpu_matrix=true)
        let (small_skills, small_vecs) = make_dummy_skills("small20", 20);
        let _ = cache::store_passage_cache_into(&cache, &gpu_slot, small_vecs, &small_skills, true);

        let g = gpu_slot.read().unwrap();
        let matrix = g.as_ref().expect("GPU matrix must remain populated");
        assert_eq!(matrix.count, cache::MIN_GPU_MATRIX_SKILLS);
        assert_eq!(matrix.fingerprint, full_fp);

        // Read helper must return cached vectors without mutating GPU matrix or cache count
        let prev_len = cache.read().unwrap().len();
        let found = cache::lookup_passage_vectors_in(&cache, &small_skills);
        assert!(found.is_some());
        assert_eq!(cache.read().unwrap().len(), prev_len);
    }

    #[test]
    fn test_bge_hf_autoload_skipped_and_arctic_model_alignment() {
        assert_eq!(model::DEFAULT_EMBEDDING_MODEL_ID, "snowflake-arctic-embed-s");
        assert_eq!(
            model::onnx_hf_fallback_repos(),
            &["Snowflake/snowflake-arctic-embed-s"]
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

    #[test]
    fn test_hybrid_vector_search_with_context_preserves_hits() {
        let (skills, _) = make_dummy_skills("ctx", 5);
        let direct = search::hybrid_vector_search("ctx-skill-2", &skills, 3);
        let with_ctx = search::hybrid_vector_search_with_context("ctx-skill-2", &skills, 3);
        assert_eq!(direct.len(), with_ctx.hits.len());
        assert!(!with_ctx.hits.is_empty());
        assert_eq!(direct[0].1.name, with_ctx.hits[0].1.name);
        assert_eq!(with_ctx.hits[0].1.name, "ctx-skill-2");
    }

    #[test]
    fn test_gpu_skill_matrix_from_vectors_with_fallback_and_device_alignment() {
        let vectors = vec![vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]];
        let (matrix, label) =
            GpuSkillMatrix::from_vectors_with_fallback(&vectors, 99, &Device::Cpu).unwrap();
        assert_eq!(label, "CPU (RAM)");
        assert_eq!(matrix.count, 2);

        // Passing any device argument aligns to the matrix's actual residency device
        let scores = matrix.score_query(&[1.0, 0.0, 0.0], &Device::Cpu).unwrap();
        assert_eq!(scores.len(), 2);
        assert!((scores[0] - 1.0).abs() < 1e-5);
        assert!((scores[1] - 0.0).abs() < 1e-5);
    }
