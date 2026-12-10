pub mod cross_encoder;
pub mod embeddings;
pub mod llm_selector;
pub mod llm_selector_filter;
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

pub fn download_models() -> anyhow::Result<()> {
    use hf_hub::{Repo, RepoType, api::sync::ApiBuilder};

    let api = ApiBuilder::new().with_progress(true).build()?;
    let ort_ready = embeddings::providers::ensure_onnx_runtime_ready();
    let want_fp32 = std::env::var("AGENT_GUIDANCE_DOWNLOAD_FP32")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let fetch_safetensors = !ort_ready || want_fp32;

    let mut failures: Vec<String> = Vec::new();
    let mut fetch_required = |repo_api: &hf_hub::api::sync::ApiRepo, label: &str, file: &str| {
        if let Err(e) = repo_api.get(file) {
            let msg = format!("{} ({}): {}", label, file, e);
            eprintln!("  [FAIL] {}", msg);
            failures.push(msg);
        }
    };

    println!(
        "  Downloading embedding model ({} Int8 ONNX, ~34MB)...",
        embeddings::model::DEFAULT_EMBEDDING_HF_REPO
    );
    let emb = api.repo(Repo::new(
        embeddings::model::DEFAULT_EMBEDDING_HF_REPO.into(),
        RepoType::Model,
    ));
    fetch_required(&emb, embeddings::model::DEFAULT_EMBEDDING_HF_REPO, "config.json");
    fetch_required(&emb, embeddings::model::DEFAULT_EMBEDDING_HF_REPO, "tokenizer.json");
    fetch_required(
        &emb,
        embeddings::model::DEFAULT_EMBEDDING_HF_REPO,
        embeddings::model::DEFAULT_EMBEDDING_ONNX_FILE,
    );
    if fetch_safetensors {
        println!("  Downloading embedding FP32 safetensors fallback (~133MB)...");
        fetch_required(&emb, embeddings::model::DEFAULT_EMBEDDING_HF_REPO, "model.safetensors");
    }

    let ce_onnx_file = cross_encoder::onnx::default_reranker_onnx_file();
    println!(
        "  Downloading cross-encoder model ({} Int8 ONNX, ~23MB)...",
        cross_encoder::onnx::DEFAULT_RERANKER_HF_REPO
    );
    let ce = api.repo(Repo::new(
        cross_encoder::onnx::DEFAULT_RERANKER_HF_REPO.into(),
        RepoType::Model,
    ));
    fetch_required(&ce, cross_encoder::onnx::DEFAULT_RERANKER_HF_REPO, "config.json");
    fetch_required(&ce, cross_encoder::onnx::DEFAULT_RERANKER_HF_REPO, "tokenizer.json");
    fetch_required(&ce, cross_encoder::onnx::DEFAULT_RERANKER_HF_REPO, ce_onnx_file);
    if fetch_safetensors {
        println!("  Downloading cross-encoder FP32 safetensors fallback (~91MB)...");
        fetch_required(&ce, cross_encoder::onnx::DEFAULT_RERANKER_HF_REPO, "model.safetensors");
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
