use super::handlers::*;
use super::state::WorkerState;
use super::types::*;
use crate::ml::embeddings::binary_format::SkillRecord;

#[test]
fn test_worker_state_hot_swap_and_search() {
    let state = WorkerState::new_empty();

    let skills = vec![
        SkillRecord {
            name: "test-auth".to_string(),
            relative_path: "skills/test-auth/SKILL.md".to_string(),
            content: "# Authentication\n## Rules\nHandle tokens safely.\n## Examples\nJWT tokens.".to_string(),
        },
        SkillRecord {
            name: "test-db".to_string(),
            relative_path: "skills/test-db/SKILL.md".to_string(),
            content: "# Database\n## Rules\nUse transactions.".to_string(),
        },
    ];

    let v_auth = vec![1.0f32, 0.0, 0.0];
    let v_db = vec![0.0f32, 1.0, 0.0];
    let vectors = vec![v_auth, v_db];

    state.hot_swap(skills, vectors, "test-catalog-hash-123".to_string());

    // Health check
    let health = handle_health(&state);
    assert_eq!(health.status, "ok");
    assert_eq!(health.total_skills, 2);

    // Stats check
    let stats = handle_stats(&state);
    assert_eq!(stats.total_skills, 2);
    assert_eq!(stats.catalog_hash, "test-catalog-hash-123");
    assert_eq!(stats.vectors_dim, 3);

    // List check
    let list = handle_list(&state);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].name, "test-auth");

    // Search check
    let q_auth = vec![0.9f32, 0.1, 0.0];
    let hits = state.search_top_k(&q_auth, 5, 0.5);
    assert!(!hits.is_empty());
    assert_eq!(hits[0].0, 0); // index 0 is test-auth

    // Slicing check
    let slice_req = SliceRequest {
        skill: "test-auth".to_string(),
        task: "Need JWT tokens guidance".to_string(),
        max_sections: Some(2),
    };
    let slice_res = handle_slice(&state, slice_req).unwrap();
    assert_eq!(slice_res.skill, "test-auth");
    assert!(slice_res.content.contains("JWT tokens") || slice_res.content.contains("Rules"));
    assert!(slice_res.token_count <= slice_res.original_token_count);
}

#[test]
fn test_worker_loopback_bind_detection() {
    assert!(super::is_loopback_bind("127.0.0.1"));
    assert!(super::is_loopback_bind("localhost"));
    assert!(super::is_loopback_bind("[::1]"));
    assert!(!super::is_loopback_bind("0.0.0.0"));
}

#[test]
fn test_worker_passage_strips_frontmatter_and_includes_semantic_fields() {
    let skill = SkillRecord {
        name: "prisma-orm".to_string(),
        relative_path: "skills/prisma-orm/SKILL.md".to_string(),
        content: "---\nname: prisma-orm\ndescription: Manage Prisma schema migrations safely\ntags: [prisma, database]\n---\n# Prisma ORM\n## Intent\nAutomate Prisma database migrations and client generation.\n## Rules\n- Always inspect prisma migrate diff before deploying.\n## Triggers\n- when editing schema.prisma\n## Actions\n- migrate, generate\n".to_string(),
    };

    let passage = build_worker_search_passage(&skill);
    assert!(!passage.contains("---"), "Frontmatter delimiters must be stripped: {}", passage);
    assert!(passage.contains("Skill: prisma-orm"), "Passage missing skill header: {}", passage);
    assert!(
        passage.contains("Intent:") || passage.contains("Description:"),
        "Passage missing semantic intent/description: {}",
        passage
    );
    assert!(
        passage.contains("Key Rules:") || passage.contains("prisma migrate diff"),
        "Passage missing rules: {}",
        passage
    );
    assert!(
        passage.contains("Actions:") && passage.contains("migrate"),
        "Passage missing action triggers: {}",
        passage
    );
}

#[test]
fn test_worker_search_hybrid_lexical_boost_parity() {
    let state = WorkerState::new_empty();
    let skills = vec![
        SkillRecord {
            name: "generic-helper".to_string(),
            relative_path: "skills/generic-helper/SKILL.md".to_string(),
            content: "# Generic Helper\n## Intent\nGeneral utility notes.\n".to_string(),
        },
        SkillRecord {
            name: "prisma-migrate".to_string(),
            relative_path: "skills/prisma-migrate/SKILL.md".to_string(),
            content: "---\nname: prisma-migrate\ndescription: Prisma migration workflows\n---\n# Prisma Migrate\n## Intent\nMigrate Prisma database schemas reliably.\n## Actions\n- migrate, rollback\n".to_string(),
        },
        SkillRecord {
            name: "low-vec-direct".to_string(),
            relative_path: "skills/low-vec-direct/SKILL.md".to_string(),
            content: "# Direct Skill\n## Intent\nDirect skill match.\n".to_string(),
        },
    ];

    let vectors = vec![
        vec![0.8f32, 0.6, 0.0], // unit norm
        vec![0.8f32, 0.6, 0.0], // identical vector to generic-helper
        vec![0.1f32, 0.0, 0.994_987_4], // low similarity to query_vec [1, 0, 0]
    ];
    state.hot_swap(skills, vectors, "lexical-hash".to_string());

    let query_vec = vec![1.0f32, 0.0, 0.0];
    let hybrid_hits = state.search_hybrid_top_k("migrate prisma", &query_vec, 5, 0.5);
    assert!(hybrid_hits.len() >= 2);
    assert_eq!(hybrid_hits[0].0, 1, "prisma-migrate should outrank equal-vector generic-helper");
    assert!(
        hybrid_hits[0].1 > hybrid_hits[1].1 + 0.15,
        "Expected lexical boost for action/intent/name match: {} vs {}",
        hybrid_hits[0].1,
        hybrid_hits[1].1
    );

    // Exact skill name match (+0.5 exact + 0.1 word token) boosts low vector score above threshold 0.5
    let pure_hits = state.search_top_k(&query_vec, 5, 0.5);
    assert!(!pure_hits.iter().any(|&(idx, _)| idx == 2));
    let exact_hits = state.search_hybrid_top_k("low-vec-direct", &query_vec, 5, 0.5);
    assert!(
        exact_hits.iter().any(|&(idx, score)| idx == 2 && (score - 0.7).abs() < 1e-4),
        "Expected 0.1 vector + 0.5 exact name + 0.1 token boost = 0.7, got {:?}",
        exact_hits
    );
}

#[test]
fn test_worker_search_unnormalized_fallback_to_cosine() {
    let state = WorkerState::new_empty();
    let skills = vec![
        SkillRecord {
            name: "alpha".to_string(),
            relative_path: "skills/alpha/SKILL.md".to_string(),
            content: "# Alpha".to_string(),
        },
        SkillRecord {
            name: "beta".to_string(),
            relative_path: "skills/beta/SKILL.md".to_string(),
            content: "# Beta".to_string(),
        },
    ];
    let vectors = vec![vec![2.0f32, 0.0, 0.0], vec![0.0f32, 2.0, 0.0]];
    state.hot_swap(skills, vectors, "unnorm-hash".to_string());

    let hits = state.search_top_k(&[3.0f32, 0.0, 0.0], 5, 0.5);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, 0);
    assert!((hits[0].1 - 1.0).abs() < 1e-5);
}

#[test]
fn test_worker_word_boundary_boost_and_raw_score_preserved() {
    let state = WorkerState::new_empty();
    let skills = vec![
        SkillRecord {
            name: "rapid-tools".to_string(),
            relative_path: "skills/rapid-tools/SKILL.md".to_string(),
            content: "# Rapid Tools\n## Intent\nSpeed utilities.\n## Actions\n- rapid\n".to_string(),
        },
        SkillRecord {
            name: "api-design".to_string(),
            relative_path: "skills/api-design/SKILL.md".to_string(),
            content: "# API Design\n## Intent\nDesign REST API.\n## Actions\n- api\n".to_string(),
        },
    ];
    let vectors = vec![vec![0.8f32, 0.6, 0.0], vec![0.8f32, 0.6, 0.0]];
    state.hot_swap(skills, vectors, "wb-hash".to_string());

    let raw_hits = state.search_hybrid_top_k_with_raw("api", &[1.0f32, 0.0, 0.0], 5, 0.5);
    let rapid = raw_hits.iter().find(|h| h.0 == 0).unwrap();
    let api = raw_hits.iter().find(|h| h.0 == 1).unwrap();
    assert!((rapid.1 - 0.8).abs() < 1e-5 && (rapid.2 - 0.8).abs() < 1e-5, "api must not match rapid");
    assert!((api.1 - 0.8).abs() < 1e-5 && api.2 > 1.0, "exact word api must boost over raw score");
}

#[test]
fn test_worker_embed_and_rerank_validation() {
    let empty_embed = handle_embed(EmbedRequest {
        texts: Vec::new(),
        prefix: None,
    })
    .unwrap();
    assert!(empty_embed.embeddings.is_empty() && empty_embed.model_id.is_empty());

    let over_embed = handle_embed(EmbedRequest {
        texts: (0..257).map(|i| format!("t{i}")).collect(),
        prefix: None,
    });
    assert!(over_embed.is_err());

    let empty_rerank = handle_rerank(RerankRequest {
        query: "find auth".to_string(),
        candidates: Vec::new(),
    })
    .unwrap();
    assert!(empty_rerank.scores.is_empty() && !empty_rerank.skipped);

    let over_rerank = handle_rerank(RerankRequest {
        query: "find auth".to_string(),
        candidates: (0..257).map(|i| format!("c{i}")).collect(),
    });
    assert!(over_rerank.is_err());
}

#[test]
fn test_worker_health_reports_status_fields_without_bearer_auth() {
    let state = WorkerState::new_empty();
    let health = handle_health(&state);
    assert_eq!(health.status, "ok");
    assert_eq!(health.version, env!("CARGO_PKG_VERSION"));
    if crate::ml::embeddings::try_cached_model().is_some() {
        assert!(health.model_loaded);
        assert!(!health.embedding_model.is_empty());
        assert!(health.embedding_precision.is_some());
    } else {
        assert!(!health.model_loaded);
        assert_eq!(health.engine, "keyword-fallback");
        assert_eq!(health.backend, "none");
    }

    // Verify route_request serves /health and /api/ml/models without Bearer auth and still blocks bad Origin.
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let addr = server.server_addr().to_ip().unwrap();
    let url = format!("http://{addr}");
    let st_clone = state.clone();
    std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok(req) = server.recv() {
                super::router::route_request(req, &st_clone);
            }
        }
    });
    let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(3)).build();
    let h_resp: serde_json::Value = agent.get(&format!("{url}/health")).call().unwrap().into_json().unwrap();
    assert_eq!(h_resp["status"], "ok");
    assert!(h_resp.get("model_loaded").is_some());
    let cors_err = agent
        .get(&format!("{url}/health"))
        .set("Origin", "https://evil.example")
        .call();
    assert!(matches!(cors_err, Err(ureq::Error::Status(403, _))));
}
