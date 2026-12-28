pub mod cross_encoder;
pub mod embeddings;
pub mod llm_selector;
pub mod llm_selector_filter;
pub mod presets;
pub mod skill_analytics;
pub mod skill_graphrag_gate;
pub mod worker;

use rayon::ThreadPool;
use std::sync::{Condvar, Mutex, OnceLock};

const ML_WORKER_THREADS: usize = 2;

pub struct SyncMlQueue {
    permits: Mutex<usize>,
    cvar: Condvar,
}

impl SyncMlQueue {
    pub fn new(max_permits: usize) -> Self {
        Self {
            permits: Mutex::new(max_permits),
            cvar: Condvar::new(),
        }
    }

    pub fn acquire(&self) -> SyncMlPermit<'_> {
        let mut count = self.permits.lock().unwrap_or_else(|p| p.into_inner());
        while *count == 0 {
            count = self.cvar.wait(count).unwrap_or_else(|p| p.into_inner());
        }
        *count -= 1;
        SyncMlPermit { queue: self }
    }
}

pub struct SyncMlPermit<'a> {
    queue: &'a SyncMlQueue,
}

impl<'a> Drop for SyncMlPermit<'a> {
    fn drop(&mut self) {
        let mut count = self.queue.permits.lock().unwrap_or_else(|p| p.into_inner());
        *count += 1;
        self.queue.cvar.notify_one();
    }
}

pub fn ml_queue() -> &'static SyncMlQueue {
    static QUEUE: OnceLock<SyncMlQueue> = OnceLock::new();
    QUEUE.get_or_init(|| SyncMlQueue::new(2))
}

pub fn bg_embed_queue() -> &'static SyncMlQueue {
    static BG_QUEUE: OnceLock<SyncMlQueue> = OnceLock::new();
    BG_QUEUE.get_or_init(|| SyncMlQueue::new(1))
}

pub fn inference_pool() -> &'static ThreadPool {
    static POOL: OnceLock<ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(ML_WORKER_THREADS)
            .thread_name(|index| format!("agent-guidance-ml-{index}"))
            .build()
            .expect("failed to create ML worker pool")
    })
}

pub fn unload_local_ml_models() {
    embeddings::cache::unload_cached_model();
    cross_encoder::unload_cached_cross_encoder();
    tracing::info!("[ML Engine] Unloaded local ML models and caches (switched to remote mode)");
}

pub fn download_hf_model_artifacts(
    repo_id: &str,
    explicit_onnx_file: Option<&str>,
    external_data_file: Option<&str>,
    is_reranker: bool,
    with_progress: bool,
) -> anyhow::Result<String> {
    use hf_hub::{Repo, RepoType, api::sync::ApiBuilder};

    presets::validate_hf_repo_id(repo_id).map_err(|e| anyhow::anyhow!(e))?;
    if let Some(f) = explicit_onnx_file {
        presets::validate_onnx_rel_path(f).map_err(|e| anyhow::anyhow!(e))?;
    }

    let api = ApiBuilder::new().with_progress(with_progress).build()?;
    let hub_repo = api.repo(Repo::new(repo_id.trim().to_string(), RepoType::Model));

    if let Err(e) = hub_repo.get("config.json") {
        tracing::warn!("Optional config.json not fetched for {}: {}", repo_id, e);
    }

    hub_repo
        .get("tokenizer.json")
        .or_else(|_| hub_repo.get("onnx/tokenizer.json"))
        .map_err(|e| anyhow::anyhow!("Failed to download tokenizer for '{}': {}", repo_id, e))?;

    let (chosen_onnx, local_onnx_path) = if let Some(file) = explicit_onnx_file
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let path = hub_repo.get(file).map_err(|e| {
            anyhow::anyhow!("Failed to download '{}' from '{}': {}", file, repo_id, e)
        })?;
        (file.to_string(), path)
    } else {
        let preferred = presets::default_onnx_file_for_repo(repo_id, is_reranker);
        let candidates: Vec<&str> = if is_reranker {
            let mut list = vec![
                "onnx/model_int8.onnx",
                "onnx/model_quantized.onnx",
                "onnx/model_quint8_avx2.onnx",
                "onnx/model_qint8_arm64.onnx",
                "onnx/model_fp16.onnx",
                "onnx/model.onnx",
                "model_int8.onnx",
                "model_quantized.onnx",
                "model_fp16.onnx",
                "model.onnx",
            ];
            if let Some(p) = preferred {
                list.insert(0, p);
            }
            list
        } else {
            let mut list = vec![
                "onnx/model_quantized.onnx",
                "onnx/model_int8.onnx",
                "onnx/model_uint8.onnx",
                "onnx/model_fp16.onnx",
                "onnx/model.onnx",
                "model_quantized.onnx",
                "model_int8.onnx",
                "model_fp16.onnx",
                "model.onnx",
            ];
            if let Some(p) = preferred {
                list.insert(0, p);
            }
            list
        };
        let mut fetched = None;
        for cand in candidates {
            if let Ok(path) = hub_repo.get(cand) {
                fetched = Some((cand.to_string(), path));
                break;
            }
        }
        fetched.ok_or_else(|| {
            anyhow::anyhow!("No compatible ONNX file found in Hugging Face repo '{}'.", repo_id)
        })?
    };

    if let Some(ext) = external_data_file.map(str::trim).filter(|s| !s.is_empty()) {
        hub_repo.get(ext).map_err(|e| {
            anyhow::anyhow!(
                "Failed to download external weights '{}' from '{}': {}",
                ext,
                repo_id,
                e
            )
        })?;
    } else if chosen_onnx.to_ascii_lowercase().ends_with(".onnx")
        && std::fs::metadata(&local_onnx_path)
            .map(|m| m.len() < 5 * 1024 * 1024)
            .unwrap_or(false)
    {
        // External-weight FP32 ONNX graphs store a tiny stub .onnx alongside .onnx_data.
        let data_sidecar = format!("{chosen_onnx}_data");
        if let Err(e) = hub_repo.get(&data_sidecar) {
            tracing::debug!("No external data sidecar '{}' for '{}': {}", data_sidecar, repo_id, e);
        }
    }

    Ok(chosen_onnx)
}

pub fn download_models() -> anyhow::Result<()> {
    use hf_hub::{Repo, RepoType, api::sync::ApiBuilder};

    let api = ApiBuilder::new().with_progress(true).build()?;
    let ort_ready = embeddings::providers::ensure_onnx_runtime_ready();
    let want_fp32 = std::env::var("AGENT_GUIDANCE_DOWNLOAD_FP32")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let fetch_safetensors = !ort_ready || want_fp32;

    let mut failures: Vec<String> = Vec::new();
    let fetch_safetensors_file = |repo_api: &hf_hub::api::sync::ApiRepo, label: &str, file: &str, errs: &mut Vec<String>| {
        if let Err(e) = repo_api.get(file) {
            let msg = format!("{} ({}): {}", label, file, e);
            eprintln!("  [FAIL] {}", msg);
            errs.push(msg);
        }
    };

    let emb_repo = embeddings::model::resolved_embedding_hf_repo();
    let emb_onnx = embeddings::model::resolved_embedding_onnx_file();
    let emb_is_legacy_bert = emb_repo.eq_ignore_ascii_case(embeddings::model::LEGACY_ARCTIC_HF_REPO);
    println!(
        "  Downloading embedding model ({} / {})...",
        emb_repo,
        emb_onnx.as_deref().unwrap_or("auto")
    );
    if let Err(e) = download_hf_model_artifacts(&emb_repo, emb_onnx.as_deref(), None, false, true) {
        eprintln!("  [FAIL] {}", e);
        failures.push(e.to_string());
    }
    if fetch_safetensors && emb_is_legacy_bert {
        let emb = api.repo(Repo::new(emb_repo.clone(), RepoType::Model));
        println!("  Downloading legacy embedding FP32 safetensors fallback (~133MB)...");
        fetch_safetensors_file(&emb, &emb_repo, "model.safetensors", &mut failures);
    }

    let ce_repo = cross_encoder::onnx::resolved_reranker_hf_repo();
    let ce_onnx_file = cross_encoder::onnx::resolved_reranker_onnx_file();
    let ce_is_legacy_bert = ce_repo.eq_ignore_ascii_case(cross_encoder::onnx::LEGACY_RERANKER_HF_REPO);
    let ce_ext = presets::reranker_presets()
        .iter()
        .find(|p| {
            p.hf_repo.eq_ignore_ascii_case(&ce_repo)
                && ce_onnx_file.as_deref().is_some_and(|f| f == p.onnx_file)
        })
        .and_then(|p| p.external_data_file);
    println!(
        "  Downloading cross-encoder model ({} / {})...",
        ce_repo,
        ce_onnx_file.as_deref().unwrap_or("auto")
    );
    if let Err(e) = download_hf_model_artifacts(&ce_repo, ce_onnx_file.as_deref(), ce_ext, true, true) {
        eprintln!("  [FAIL] {}", e);
        failures.push(e.to_string());
    }
    if fetch_safetensors && ce_is_legacy_bert {
        let ce = api.repo(Repo::new(ce_repo.clone(), RepoType::Model));
        println!("  Downloading legacy cross-encoder FP32 safetensors fallback (~91MB)...");
        fetch_safetensors_file(&ce, &ce_repo, "model.safetensors", &mut failures);
    }

    if let Ok(code_repo) = std::env::var("AGENT_GUIDANCE_CODE_EMBEDDING_REPO") {
        let trimmed = code_repo.trim();
        if !trimmed.is_empty() {
            println!("  Downloading optional code-embedding ONNX model ({})...", trimmed);
            let code_hub = api.repo(Repo::new(trimmed.to_string(), RepoType::Model));
            let _ = code_hub.get("config.json");
            if let Err(e) = code_hub
                .get("tokenizer.json")
                .or_else(|_| code_hub.get("onnx/tokenizer.json"))
            {
                eprintln!("  [WARN] Optional code-embedding tokenizer not fetched ({}): {}", trimmed, e);
            }
            let fetched_weights = [
                "onnx/model_quantized.onnx",
                "onnx/model_int8.onnx",
                "onnx/model_uint8.onnx",
                "onnx/model_qint8_arm64.onnx",
                "onnx/model_quint8_avx2.onnx",
                "onnx/model.onnx",
                "model_quantized.onnx",
                "model_int8.onnx",
                "model.onnx",
            ]
            .iter()
            .any(|candidate| code_hub.get(candidate).is_ok());
            if !fetched_weights {
                eprintln!(
                    "  [WARN] Optional code-embedding ONNX weights not found in {} (checked standard ONNX paths)",
                    trimmed
                );
            }
        }
    }

    if !failures.is_empty() {
        anyhow::bail!(
            "Failed to download {} required ML model artifact(s):\n  - {}",
            failures.len(),
            failures.join("\n  - ")
        );
    }

    println!("  [OK] ML models cached at ~/.cache/huggingface/hub/");
    if !ort_ready {
        println!(
            "  [NOTE] ONNX Runtime is not installed yet. Run 'agent-guidance --setup-runtime' to enable Int8 ONNX inference."
        );
    }
    Ok(())
}

pub fn is_meaningful_short_tech_token(word: &str) -> bool {
    matches!(
        word,
        "ui" | "ux" | "db" | "ci" | "cd" | "go" | "js" | "ts" | "ai" | "ml" | "pr"
    )
}

pub fn is_generic_skill_stopword(word: &str) -> bool {
    let clean = word
        .trim()
        .trim_matches(|c| matches!(c, '\'' | '"' | '`' | '.' | ',' | ':' | ';' | '?' | '!' | '(' | ')' | '[' | ']'));
    matches!(
        clean,
        "skill"
            | "skills"
            | "select_skill"
            | "select_skills"
            | "proposal"
            | "proposals"
            | "propose"
            | "suggest"
            | "suggestion"
            | "suggestions"
            | "recommend"
            | "recommendation"
            | "recommendations"
            | "guidance"
            | "agent"
            | "agents"
            | "action"
            | "actions"
            | "user"
            | "tool"
            | "tools"
            | "help"
            | "please"
            | "cần"
            | "dùng"
            | "cho"
            | "với"
            | "trong"
            | "của"
            | "sửa"
            | "lại"
            | "đề"
            | "xuất"
            | "nếu"
            | "không"
            | "có"
            | "nào"
            | "thì"
            | "update"
            | "updates"
            | "version"
            | "versions"
            | "bump"
            | "release"
            | "releases"
            | "changelog"
            | "make"
            | "run"
            | "running"
            | "fix"
            | "fixes"
            | "cập nhật"
            | "nâng"
            | "and"
            | "to"
            | "the"
            | "for"
            | "with"
            | "from"
            | "into"
            | "onto"
            | "at"
            | "by"
            | "of"
            | "in"
            | "on"
            | "is"
            | "are"
            | "be"
            | "as"
            | "và"
            | "tới"
            | "đến"
            | "ở"
            | "tại"
            | "liên"
            | "quan"
            | "hoàn"
            | "toàn"
            | "gợi"
            | "lên"
            | "tránh"
            | "làm"
            | "phiền"
    )
}

#[cfg(test)]
mod skill_analytics_tests;
