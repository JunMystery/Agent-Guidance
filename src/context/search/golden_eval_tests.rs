//! Golden Evaluation Set for EN-to-Code Retrieval & 623-Skill Matching.
//!
//! Run offline FTS5/RRF non-regression floor:
//!   cargo test golden_eval_offline_fts_rrf_floor -- --nocapture
//! Run live 2-Model ML evaluation (requires ONNX Runtime + downloaded ONNX models):
//!   cargo test golden_eval_live_two_model_ml -- --ignored --nocapture

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::execute_ranked_search_for_model;
use crate::catalog::store::{SkillItem, SkillSource, get_embedded_skill, list_embedded_skills};
use crate::context::db::CodeGraphDb;
use crate::context::db::vectors::cosine_similarity;
use crate::context::indexer::IncrementalIndexer;

const CODE_EVAL_CASES: &[(&str, &[&str])] = &[
    ("validate plan artifact critique impact edge cases checklist", &["src/mcp/tools/gate_plan_checklist.rs", "src/mcp/tools/gate_approval.rs"]),
    ("approve plan hash lock checklist tracking", &["src/mcp/tools/gate_approval.rs", "src/mcp/tools/gate_plan_checklist.rs"]),
    ("verify command exit code test integrity skip ignore", &["src/mcp/tools/gate_verification.rs"]),
    ("test safety allowlist production target command", &["src/context/ast/test_safety.rs"]),
    ("cap output bytes preserving footer utf8 safe truncation", &["src/mcp/tools/helpers.rs"]),
    ("cluster read multi file budget skeletonize", &["src/mcp/tools/context_read_cluster.rs"]),
    ("slice skill markdown sections token budget 800", &["src/catalog/slicing.rs"]),
    ("select skills total token budget cap 2400", &["src/mcp/tools/skills.rs"]),
    ("micro rules upgrade legacy schema version", &["src/config/schema.rs", "src/mcp/tools/micro_rules.rs"]),
    ("dynamic phase rules planning build fix review", &["src/catalog/rules.rs"]),
    ("extract doc comment tree sitter ast symbols", &["src/context/ast/walker.rs"]),
    ("create core tables symbols_fts triggers rebuild", &["src/context/db/schema/core.rs"]),
    ("format symbol passage enriched callees split identifier", &["src/context/indexer/embedder.rs"]),
    ("purge stale model vectors symbol_vectors chunk_vectors", &["src/context/db/vectors/queries.rs"]),
    ("ranked search rrf fusion weights cross encoder rerank", &["src/context/search/mod.rs"]),
    ("strip conversational stop words query token expand", &["src/context/search/token_expand.rs"]),
    ("load quantized onnx embedding model jina arctic", &["src/ml/embeddings/model.rs", "src/ml/embeddings/quantized.rs"]),
    ("candle bert fp32 fallback legacy arctic", &["src/ml/embeddings/candle_bert.rs"]),
    ("onnx cross encoder reranker bge minilm logits", &["src/ml/cross_encoder/onnx.rs"]),
    ("candle cross encoder fallback minilm", &["src/ml/cross_encoder/candle.rs"]),
    ("blend cross encoder score and cosine similarity", &["src/ml/llm_selector.rs"]),
    ("precomputed vectors manifest model compatibility check", &["src/ml/embeddings/precomputed.rs"]),
    ("generate precomputed passage cache reindex skills", &["src/ml/embeddings/precomputed_gen.rs"]),
    ("gpu skill matrix batch cosine similarity", &["src/ml/embeddings/gpu.rs"]),
    ("passage cache warmup background auto warmup", &["src/ml/embeddings/cache.rs"]),
    ("download ml models huggingface hub api", &["src/ml/mod.rs"]),
    ("dataflow walker expr fallback parameter tracking", &["src/context/ast/dataflow_walker.rs"]),
    ("leiden macro subsystem community extraction", &["src/context/graph_rag/leiden.rs"]),
    ("reusability clone similarity threshold visibility public", &["src/context/graph_rag/reusability.rs"]),
    ("subgraph bundle dynamic dispatch blast radius", &["src/context/graph_rag/subgraph_bundle.rs"]),
    ("exempt non code files documentation config loc limit", &["src/mcp/tools/gate_exemptions.rs"]),
    ("classify file role ui router schema entrypoint", &["src/context/quality/mod.rs"]),
    ("session continuity load zero trust reset handoff", &["src/mcp/tools/continuity_sessions.rs"]),
    ("token bucket telemetry daily rollups stats query", &["src/dashboard/stats_query.rs"]),
    ("is test file path metrics analysis", &["src/context/ast/metrics.rs"]),
    ("sanitize fts5 or query stop words", &["src/context/db/mod.rs"]),
];

const SKILL_EVAL_CASES: &[(&str, &[&str])] = &[
    ("write rust unit tests async tokio error handling", &["rust-patterns", "rust-testing", "rust-async"]),
    ("design rest api pagination versioning openapi", &["api-design"]),
    ("docker multi stage build container security", &["docker-patterns", "docker-security"]),
    ("react performance rendering hooks optimization", &["react-patterns", "frontend-patterns"]),
    ("sql query indexing postgres migration", &["postgres-patterns", "database-migrations"]),
    ("authentication jwt oauth session security", &["authentication-cheat-sheet", "authentication-patterns-cheat-sheet"]),
    ("authorization rbac access control policy", &["authorization-cheat-sheet", "authorization-patterns-cheat-sheet"]),
    ("test driven development failing test refactor", &["tdd-workflow"]),
    ("kubernetes deployment helm readiness probes", &["kubernetes-patterns", "deployment-patterns"]),
    ("python pytest fixtures mocking typing", &["python-testing", "python-patterns"]),
    ("machine learning model evaluation deployment pipeline", &["mle-workflow"]),
    ("benchmark latency regression baseline before after", &["benchmark"]),
    ("accessibility wcag aria keyboard focus contrast", &["accessibility"]),
    ("xss cross site scripting output encoding sanitize", &["cross-site-scripting-prevention-cheat-sheet"]),
    ("ci cd github actions workflow caching security", &["github-actions", "ci-cd", "deployment-patterns"]),
];

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn temp_project_copy() -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ag_golden_eval_{}_{}", std::process::id(), nanos));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_rs_tree(src: &Path, dst: &Path) {
    let Ok(entries) = std::fs::read_dir(src) else {
        return;
    };
    std::fs::create_dir_all(dst).unwrap();
    for entry in entries.flatten() {
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_rs_tree(&p, &target);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
            let _ = std::fs::copy(&p, &target);
        }
    }
}

fn score_code_eval(
    db: &CodeGraphDb,
    model_version: Option<&str>,
    embed_fn: impl Fn(&str) -> Option<Vec<f32>>,
) -> (f64, f64, Vec<f32>, Vec<String>) {
    let mut hits_at_5 = 0usize;
    let mut mrr_sum = 0.0_f64;
    let mut top_cosines = Vec::new();
    let mut misses = Vec::new();

    for (query, expected_paths) in CODE_EVAL_CASES {
        let res = execute_ranked_search_for_model(db, query, None, 10, model_version, &embed_fn);
        if let Some(c) = res.top_raw_vector_score {
            top_cosines.push(c);
        }
        let rank = res
            .results
            .iter()
            .position(|r| expected_paths.iter().any(|e| r.path.replace('\\', "/") == *e));
        if let Some(idx) = rank {
            if idx < 5 {
                hits_at_5 += 1;
            }
            mrr_sum += 1.0 / (idx as f64 + 1.0);
        } else {
            let got: Vec<String> = res.results.iter().take(3).map(|r| r.path.clone()).collect();
            misses.push(format!("MISS '{}' -> got {:?}", query, got));
        }
    }
    let n = CODE_EVAL_CASES.len() as f64;
    (hits_at_5 as f64 / n, mrr_sum / n, top_cosines, misses)
}

#[test]
fn golden_eval_offline_fts_rrf_floor() {
    let tmp = temp_project_copy();
    copy_rs_tree(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &tmp.join("src"));
    let mut indexer = IncrementalIndexer::new(&tmp).expect("create temp indexer");
    let report = indexer.full_index().expect("full index temp src copy");
    assert!(report.files_indexed > 100, "expected real src index");

    let db = CodeGraphDb::open_for_project(&tmp).expect("open db");
    let (recall5, mrr10, _, misses) = score_code_eval(&db, None, |_| None);
    let _ = std::fs::remove_dir_all(&tmp);

    eprintln!(
        "[Golden Eval Offline FTS5/RRF] Recall@5={:.3} MRR@10={:.3} misses={}",
        recall5,
        mrr10,
        misses.len()
    );
    assert!(
        recall5 >= 0.65 && mrr10 >= 0.50,
        "Offline FTS5/RRF regressed below floor: Recall@5={recall5:.3}, MRR@10={mrr10:.3}\n{}",
        misses.join("\n")
    );
}

#[test]
#[ignore = "requires ONNX Runtime + downloaded local ONNX models; run with --ignored --nocapture"]
fn golden_eval_live_two_model_ml() {
    let tmp = temp_project_copy();
    copy_rs_tree(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &tmp.join("src"));
    let mut indexer = IncrementalIndexer::new(&tmp).expect("create temp indexer");
    let report = indexer.full_index().expect("full index");
    eprintln!("[Live Eval] Indexed {} files, {} symbols", report.files_indexed, report.symbols_extracted);

    let model = crate::ml::embeddings::cached_model().expect("embedding model must load");
    let ce = crate::ml::cross_encoder::cached_cross_encoder().expect("reranker must load");
    eprintln!("[Live Eval] Active embedding model: {} ({})", model.model_id(), model.device_name());
    eprintln!("[Live Eval] Reranker multilingual: {}", ce.is_multilingual());

    let mut target_files: Vec<String> = CODE_EVAL_CASES
        .iter()
        .flat_map(|(_, paths)| paths.iter().map(|s| s.to_string()))
        .collect();
    target_files.sort();
    target_files.dedup();
    let t_emb = std::time::Instant::now();
    let embedded_priority = indexer
        .embed_priority_files(&target_files)
        .expect("embed target files");
    eprintln!(
        "[Live Eval] Embedded {} target symbols+chunks across {} eval files ({:.1}s)",
        embedded_priority,
        target_files.len(),
        t_emb.elapsed().as_secs_f32()
    );

    let db = CodeGraphDb::open_for_project(&tmp).expect("open db");
    let model_id = model.model_id().to_string();
    let (recall5, mrr10, mut cosines, misses) = score_code_eval(&db, Some(&model_id), |q| {
        model.embed_text(q, Some("query")).ok()
    });
    cosines.sort_by(|a, b| a.total_cmp(b));
    eprintln!(
        "[Golden Eval Live 2-Model Code] Recall@5={:.3} MRR@10={:.3} cosine(p10={:.3}, p50={:.3}, p90={:.3})",
        recall5,
        mrr10,
        percentile(&cosines, 0.10),
        percentile(&cosines, 0.50),
        percentile(&cosines, 0.90),
    );
    for m in &misses {
        eprintln!("  {m}");
    }

    let skills: Vec<SkillItem> = list_embedded_skills()
        .iter()
        .filter_map(|p| {
            get_embedded_skill(p).map(|content| SkillItem {
                name: p.split('/').next().unwrap_or(p).to_string(),
                relative_path: p.clone(),
                source: SkillSource::Embedded,
                content,
            })
        })
        .collect();
    let skill_vecs = crate::ml::embeddings::precomputed::load_precomputed_cache_for_model(
        &skills,
        &model_id,
    )
    .expect("768-dim precomputed cache must load for active model");
    let mut skill_hits5 = 0usize;
    let mut skill_mrr = 0.0_f64;
    let mut skill_cos = Vec::new();
    let mut skill_logits = Vec::new();
    let mut skill_misses = Vec::new();
    for (q, expected) in SKILL_EVAL_CASES {
        let qv = model.embed_text(q, Some("query")).expect("embed skill query");
        let mut scored: Vec<(usize, f32)> = skill_vecs
            .iter()
            .enumerate()
            .map(|(i, v)| (i, cosine_similarity(&qv, v)))
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        if let Some(top) = scored.first() {
            skill_cos.push(top.1);
        }
        let top_n = scored.len().min(20);
        let passages: Vec<String> = scored[..top_n]
            .iter()
            .map(|(i, _)| skills[*i].to_search_passage().chars().take(512).collect())
            .collect();
        let refs: Vec<&str> = passages.iter().map(String::as_str).collect();
        let logits = ce.score_batch(q, &refs).expect("rerank skills");
        if let Some(max_l) = logits.iter().copied().reduce(f32::max) {
            skill_logits.push(max_l);
        }
        let raw_cosines: Vec<f32> = scored[..top_n].iter().map(|(_, c)| *c).collect();
        let logit_shift = crate::ml::llm_selector::compute_skill_rerank_logit_shift(&logits, &raw_cosines);
        let mut blended: Vec<(usize, f32)> = scored[..top_n]
            .iter()
            .zip(logits)
            .map(|((i, cos), logit)| {
                let prob = 1.0_f32 / (1.0 + (-(logit - logit_shift)).exp());
                (*i, 0.7 * prob + 0.3 * *cos)
            })
            .collect();
        blended.sort_by(|a, b| b.1.total_cmp(&a.1));
        let rank = blended
            .iter()
            .position(|(i, _)| expected.iter().any(|e| skills[*i].name == *e));
        if let Some(idx) = rank {
            if idx < 5 {
                skill_hits5 += 1;
            }
            skill_mrr += 1.0 / (idx as f64 + 1.0);
        } else {
            let got: Vec<&str> = blended.iter().take(3).map(|(i, _)| skills[*i].name.as_str()).collect();
            skill_misses.push(format!("SKILL MISS '{}' -> got {:?}", q, got));
        }
    }
    skill_cos.sort_by(|a, b| a.total_cmp(b));
    skill_logits.sort_by(|a, b| a.total_cmp(b));
    let sn = SKILL_EVAL_CASES.len() as f64;
    eprintln!(
        "[Golden Eval Live 2-Model Skills ({})] Recall@5={:.3} MRR@10={:.3} top_cos(p10={:.3}, p50={:.3}, p90={:.3}) top_logit(p10={:.3}, p50={:.3}, p90={:.3})",
        skills.len(),
        skill_hits5 as f64 / sn,
        skill_mrr / sn,
        percentile(&skill_cos, 0.10),
        percentile(&skill_cos, 0.50),
        percentile(&skill_cos, 0.90),
        percentile(&skill_logits, 0.10),
        percentile(&skill_logits, 0.50),
        percentile(&skill_logits, 0.90),
    );
    for m in &skill_misses {
        eprintln!("  {m}");
    }

    let _ = std::fs::remove_dir_all(&tmp);
    assert!(recall5 >= 0.70, "Live code Recall@5 too low: {recall5:.3}");
}
