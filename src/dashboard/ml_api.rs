//! Dashboard ML Model Selector API: preset listing, live hot-swap apply, and quick scoring.

use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tiny_http::Request;

use crate::config::{ConfigWatcher, GlobalMlConfig, current_config};
use crate::ml::cross_encoder::{
    CrossEncoder, swap_cached_cross_encoder, try_cached_cross_encoder,
};
use crate::ml::embeddings::backend::EmbeddingBackend;
use crate::ml::embeddings::cache::{swap_cached_model, try_cached_model, warmup_cache};
use crate::ml::embeddings::code_model::expand_tilde;
use crate::ml::embeddings::device::cosine_similarity;
use crate::ml::embeddings::model::EmbeddingModel;
use crate::ml::embeddings::providers::ensure_onnx_runtime_ready;
use crate::ml::embeddings::quantized::OnnxQuantizedModel;
use crate::ml::presets::{
    MlPresetSpec, embedding_presets, find_embedding_preset, find_reranker_preset,
    is_hf_artifact_cached, is_preset_cached, reranker_presets, validate_hf_repo_id,
    validate_onnx_rel_path,
};

static ML_APPLY_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static ML_APPLY_STATUS: OnceLock<Mutex<MlApplyState>> = OnceLock::new();

#[derive(Debug, Clone, serde::Serialize)]
struct MlApplyState {
    state: String,
    step: String,
    message: String,
    error: Option<String>,
    updated_at: u64,
}

impl Default for MlApplyState {
    fn default() -> Self {
        Self {
            state: "idle".to_string(),
            step: "idle".to_string(),
            message: "Ready".to_string(),
            error: None,
            updated_at: 0,
        }
    }
}

struct ApplyInFlightGuard;
impl Drop for ApplyInFlightGuard {
    fn drop(&mut self) {
        ML_APPLY_IN_FLIGHT.store(false, Ordering::SeqCst);
    }
}

fn try_acquire_apply_slot() -> Option<ApplyInFlightGuard> {
    ML_APPLY_IN_FLIGHT
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .ok()
        .map(|_| ApplyInFlightGuard)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn status_store() -> &'static Mutex<MlApplyState> {
    ML_APPLY_STATUS.get_or_init(|| Mutex::new(MlApplyState::default()))
}

fn set_apply_state(state: &str, step: &str, message: impl Into<String>, error: Option<String>) {
    if let Ok(mut guard) = status_store().lock() {
        *guard = MlApplyState {
            state: state.to_string(),
            step: step.to_string(),
            message: message.into(),
            error,
            updated_at: now_secs(),
        };
    }
}

fn get_apply_state() -> MlApplyState {
    status_store()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

#[derive(Debug, Deserialize, Default)]
struct SlotSelection {
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    custom: Option<CustomSlotInput>,
}

#[derive(Debug, Deserialize, Default)]
struct CustomSlotInput {
    source: String,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    onnx_file: Option<String>,
    #[serde(default)]
    local_path: Option<String>,
    #[serde(default)]
    pooling: Option<String>,
    #[serde(default)]
    prompt_style: Option<String>,
    #[serde(default)]
    max_length: Option<usize>,
}

#[derive(Debug, Deserialize, Default)]
struct ApplyMlRequest {
    #[serde(default)]
    embedding: Option<SlotSelection>,
    #[serde(default)]
    reranker: Option<SlotSelection>,
}

#[derive(Debug, Clone)]
struct DownloadTarget {
    repo: String,
    onnx_file: Option<String>,
    external_data_file: Option<String>,
    is_reranker: bool,
}

fn validate_local_model_dir(raw_path: &str, is_reranker: bool) -> Result<String, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("Local model path cannot be empty.".to_string());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Local model path contains invalid control characters.".to_string());
    }
    let path = expand_tilde(trimmed);
    if !path.exists() {
        return Err(format!("Local model path does not exist: {}", trimmed));
    }
    if is_reranker {
        crate::ml::cross_encoder::onnx::discover_reranker_onnx(&path)
            .map_err(|e| format!("No compatible ONNX reranker found: {}", e))?;
    } else {
        OnnxQuantizedModel::discover_model_file(&path)
            .map_err(|e| format!("No compatible ONNX embedding model found: {}", e))?;
    }
    let root = if path.is_file() {
        path.parent().unwrap_or(Path::new("."))
    } else {
        &path
    };
    let mut tok_candidates = vec![root.join("tokenizer.json"), root.join("onnx").join("tokenizer.json")];
    if path.is_file()
        && let Some(gp) = root.parent()
    {
        tok_candidates.push(gp.join("tokenizer.json"));
    }
    if !tok_candidates.iter().any(|p| p.exists()) {
        return Err(format!("tokenizer.json not found near '{}'.", trimmed));
    }
    Ok(trimmed.to_string())
}

fn apply_embedding_selection(
    ml: &mut GlobalMlConfig,
    sel: &SlotSelection,
) -> Result<Option<DownloadTarget>, String> {
    if let Some(ref custom) = sel.custom {
        let src = custom.source.trim().to_ascii_lowercase();
        ml.embedding_preset = None;
        ml.embedding_pooling = custom
            .pooling
            .as_deref()
            .map(str::trim)
            .filter(|s| matches!(s.to_ascii_lowercase().as_str(), "mean" | "cls"))
            .map(|s| s.to_ascii_lowercase());
        ml.embedding_prompt_style = custom
            .prompt_style
            .as_deref()
            .map(str::trim)
            .filter(|s| matches!(s.to_ascii_lowercase().as_str(), "none" | "arctic" | "e5"))
            .map(|s| s.to_ascii_lowercase());
        ml.embedding_max_length = custom.max_length.map(|n| n.clamp(128, 2048));
        match src.as_str() {
            "hf" => {
                let repo = custom.repo.as_deref().unwrap_or("").trim();
                validate_hf_repo_id(repo).map_err(|e| e.to_string())?;
                let onnx_file = custom.onnx_file.as_deref().map(str::trim).unwrap_or("");
                validate_onnx_rel_path(onnx_file).map_err(|e| e.to_string())?;
                ml.embedding_local_path = None;
                ml.embedding_repo = Some(repo.to_string());
                ml.embedding_onnx_file = (!onnx_file.is_empty()).then(|| onnx_file.to_string());
                return Ok(Some(DownloadTarget {
                    repo: repo.to_string(),
                    onnx_file: ml.embedding_onnx_file.clone(),
                    external_data_file: None,
                    is_reranker: false,
                }));
            }
            "local" => {
                let valid = validate_local_model_dir(custom.local_path.as_deref().unwrap_or(""), false)?;
                ml.embedding_repo = None;
                ml.embedding_onnx_file = None;
                ml.embedding_local_path = Some(valid);
                return Ok(None);
            }
            _ => return Err("Custom embedding source must be 'hf' or 'local'.".to_string()),
        }
    }
    if let Some(pid) = sel.preset.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let preset = find_embedding_preset(pid)
            .ok_or_else(|| format!("Unknown embedding preset '{}'.", pid))?;
        ml.embedding_preset = Some(preset.id.to_string());
        ml.embedding_repo = None;
        ml.embedding_onnx_file = None;
        ml.embedding_local_path = None;
        ml.embedding_pooling = None;
        ml.embedding_prompt_style = None;
        ml.embedding_max_length = None;
        return Ok(Some(DownloadTarget {
            repo: preset.hf_repo.to_string(),
            onnx_file: Some(preset.onnx_file.to_string()),
            external_data_file: preset.external_data_file.map(str::to_string),
            is_reranker: false,
        }));
    }
    Err("Embedding selection requires either 'preset' or 'custom'.".to_string())
}

fn apply_reranker_selection(
    ml: &mut GlobalMlConfig,
    sel: &SlotSelection,
) -> Result<Option<DownloadTarget>, String> {
    if let Some(ref custom) = sel.custom {
        let src = custom.source.trim().to_ascii_lowercase();
        ml.reranker_preset = None;
        ml.reranker_max_length = custom.max_length.map(|n| n.clamp(32, 512));
        match src.as_str() {
            "hf" => {
                let repo = custom.repo.as_deref().unwrap_or("").trim();
                validate_hf_repo_id(repo).map_err(|e| e.to_string())?;
                let onnx_file = custom.onnx_file.as_deref().map(str::trim).unwrap_or("");
                validate_onnx_rel_path(onnx_file).map_err(|e| e.to_string())?;
                ml.reranker_local_path = None;
                ml.reranker_repo = Some(repo.to_string());
                ml.reranker_onnx_file = (!onnx_file.is_empty()).then(|| onnx_file.to_string());
                return Ok(Some(DownloadTarget {
                    repo: repo.to_string(),
                    onnx_file: ml.reranker_onnx_file.clone(),
                    external_data_file: None,
                    is_reranker: true,
                }));
            }
            "local" => {
                let valid = validate_local_model_dir(custom.local_path.as_deref().unwrap_or(""), true)?;
                ml.reranker_repo = None;
                ml.reranker_onnx_file = None;
                ml.reranker_local_path = Some(valid);
                return Ok(None);
            }
            _ => return Err("Custom reranker source must be 'hf' or 'local'.".to_string()),
        }
    }
    if let Some(pid) = sel.preset.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let preset = find_reranker_preset(pid)
            .ok_or_else(|| format!("Unknown reranker preset '{}'.", pid))?;
        ml.reranker_preset = Some(preset.id.to_string());
        ml.reranker_repo = None;
        ml.reranker_onnx_file = None;
        ml.reranker_local_path = None;
        ml.reranker_max_length = None;
        return Ok(Some(DownloadTarget {
            repo: preset.hf_repo.to_string(),
            onnx_file: Some(preset.onnx_file.to_string()),
            external_data_file: preset.external_data_file.map(str::to_string),
            is_reranker: true,
        }));
    }
    Err("Reranker selection requires either 'preset' or 'custom'.".to_string())
}

fn build_candidate_ml_config(
    base: &GlobalMlConfig,
    req: &ApplyMlRequest,
) -> Result<(GlobalMlConfig, Vec<DownloadTarget>), String> {
    if req.embedding.is_none() && req.reranker.is_none() {
        return Err("Select at least one embedding or reranker model.".to_string());
    }
    let mut next = base.clone();
    let mut downloads = Vec::new();
    if let Some(ref emb_sel) = req.embedding
        && let Some(dl) = apply_embedding_selection(&mut next, emb_sel)?
    {
        downloads.push(dl);
    }
    if let Some(ref ce_sel) = req.reranker
        && let Some(dl) = apply_reranker_selection(&mut next, ce_sel)?
    {
        downloads.push(dl);
    }
    Ok((next, downloads))
}

fn preset_to_json(preset: &MlPresetSpec) -> Value {
    let mut val = serde_json::to_value(preset).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert("cached".to_string(), Value::Bool(is_preset_cached(preset)));
    }
    val
}

fn active_models_json() -> Value {
    let emb = try_cached_model().map(|m| {
        let engine = match m.backend {
            EmbeddingBackend::OnnxInt8(_) => format!("ort-{}", m.precision()),
            EmbeddingBackend::CandleBert(_) => "candle-bert".to_string(),
        };
        json!({
            "loaded": true,
            "model_id": m.model_id(),
            "precision": m.precision(),
            "engine": engine,
            "device": m.device_name(),
        })
    }).unwrap_or_else(|| json!({
        "loaded": false,
        "model_id": null,
        "precision": null,
        "engine": "unloaded",
        "device": "none",
    }));
    let ce = try_cached_cross_encoder().map(|c| {
        json!({
            "loaded": true,
            "model_id": c.model_id(),
            "precision": c.precision(),
            "device": c.device_name(),
        })
    }).unwrap_or_else(|| json!({
        "loaded": false,
        "model_id": null,
        "precision": null,
        "device": "none",
    }));
    json!({ "embedding": emb, "reranker": ce })
}

fn local_models_payload(remote_mode: bool, remote_extra: Option<(bool, bool, String, Option<String>)>) -> Value {
    let cfg = current_config();
    let mut payload = json!({
        "status": "ok",
        "remote_mode": remote_mode,
        "remote_managed": false,
        "onnx_runtime_ready": ensure_onnx_runtime_ready(),
        "env_overridden": crate::config::store::active_ml_env_overrides(),
        "config": cfg.ml,
        "active": active_models_json(),
        "apply_status": get_apply_state(),
        "embedding_presets": embedding_presets().iter().map(preset_to_json).collect::<Vec<_>>(),
        "reranker_presets": reranker_presets().iter().map(preset_to_json).collect::<Vec<_>>(),
    });
    if let Some((managed, connected, url, err)) = remote_extra
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("remote_managed".to_string(), Value::Bool(managed));
        obj.insert("remote_connected".to_string(), Value::Bool(connected));
        obj.insert("remote_url".to_string(), Value::String(url));
        if let Some(msg) = err {
            obj.insert("remote_error".to_string(), Value::String(msg));
        }
    }
    payload
}

pub fn handle_api_ml_models(request: Request) {
    handle_api_ml_models_inner(request, true);
}

pub fn handle_api_ml_models_direct(request: Request) {
    handle_api_ml_models_inner(request, false);
}

fn handle_api_ml_models_inner(request: Request, allow_remote_proxy: bool) {
    if request.method() != &tiny_http::Method::Get {
        super::router::json_response(request, 405, &json!({ "status": "error", "message": "GET required" }));
        return;
    }
    let cfg = current_config();
    if allow_remote_proxy && cfg.server.is_remote() {
        let remote_url = cfg.server.url.clone();
        match crate::client::RemoteMlClient::new(&cfg.server).proxy_ml_models() {
            Ok((200..=299, mut val)) => {
                if val
                    .get("apply_status")
                    .and_then(|s| s.get("state"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|st| st != "idle")
                {
                    crate::client::invalidate_remote_health_cache();
                }
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("remote_mode".to_string(), Value::Bool(true));
                    obj.insert("remote_managed".to_string(), Value::Bool(true));
                    obj.insert("remote_connected".to_string(), Value::Bool(true));
                    obj.insert("remote_url".to_string(), Value::String(remote_url));
                }
                super::router::json_response(request, 200, &val);
            }
            Ok((404, _)) => {
                let payload = local_models_payload(
                    true,
                    Some((
                        false,
                        true,
                        remote_url,
                        Some("Remote ML server needs v2.2.4+ to manage models remotely.".to_string()),
                    )),
                );
                super::router::json_response(request, 200, &payload);
            }
            Ok((status, val)) => {
                let msg = val
                    .get("message")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("Remote ML server returned HTTP {status}."));
                let payload = local_models_payload(true, Some((false, false, remote_url, Some(msg))));
                super::router::json_response(request, 200, &payload);
            }
            Err(e) => {
                let payload = local_models_payload(
                    true,
                    Some((
                        false,
                        false,
                        remote_url,
                        Some(format!("Remote ML server unreachable: {e}")),
                    )),
                );
                super::router::json_response(request, 200, &payload);
            }
        }
        return;
    }
    let payload = local_models_payload(false, None);
    super::router::json_response(request, 200, &payload);
}

pub fn handle_api_ml_apply(request: Request) {
    handle_api_ml_apply_inner(request, true);
}

pub fn handle_api_ml_apply_direct(request: Request) {
    handle_api_ml_apply_inner(request, false);
}

fn handle_api_ml_apply_inner(mut request: Request, allow_remote_proxy: bool) {
    if request.method() != &tiny_http::Method::Post {
        super::router::json_response(request, 405, &json!({ "status": "error", "message": "POST required" }));
        return;
    }
    let current = (*current_config()).clone();
    if allow_remote_proxy && current.server.is_remote() {
        let body = match super::router::read_bounded_body(&mut request) {
            Ok(b) => b,
            Err((status, msg)) => {
                super::router::json_response(request, status, &json!({ "status": "error", "message": msg }));
                return;
            }
        };
        crate::client::invalidate_remote_health_cache();
        match crate::client::RemoteMlClient::new(&current.server).proxy_ml_apply(&body) {
            Ok((status, val)) => super::router::json_response(request, status, &val),
            Err(e) => super::router::json_response(
                request,
                502,
                &json!({ "status": "error", "message": format!("Remote ML server unreachable: {e}") }),
            ),
        }
        return;
    }
    if !ensure_onnx_runtime_ready() {
        super::router::json_response(
            request,
            400,
            &json!({
                "status": "error",
                "message": "ONNX Runtime is not installed on this machine. Run 'agent-guidance --setup-runtime' first."
            }),
        );
        return;
    }
    let body = match super::router::read_bounded_body(&mut request) {
        Ok(b) => b,
        Err((status, msg)) => {
            super::router::json_response(request, status, &json!({ "status": "error", "message": msg }));
            return;
        }
    };
    let req: ApplyMlRequest = match serde_json::from_str(&body) {
        Ok(r) => r,
        Err(e) => {
            super::router::json_response(
                request,
                400,
                &json!({ "status": "error", "message": format!("Invalid JSON: {}", e) }),
            );
            return;
        }
    };
    let (candidate_ml, downloads) = match build_candidate_ml_config(&current.ml, &req) {
        Ok(res) => res,
        Err(msg) => {
            super::router::json_response(request, 400, &json!({ "status": "error", "message": msg }));
            return;
        }
    };
    let Some(guard) = try_acquire_apply_slot() else {
        super::router::json_response(
            request,
            409,
            &json!({
                "status": "error",
                "message": "Another model download or switch is already in progress.",
                "apply_status": get_apply_state()
            }),
        );
        return;
    };

    let change_emb = req.embedding.is_some();
    let change_ce = req.reranker.is_some();
    set_apply_state("downloading", "prepare", "Preparing model download and validation...", None);
    let spawned = std::thread::Builder::new()
        .name("ag-ml-apply".to_string())
        .spawn(move || {
            let _guard = guard;
            run_ml_apply_job(current, candidate_ml, downloads, change_emb, change_ce);
        });
    if let Err(e) = spawned {
        set_apply_state("error", "spawn", "Failed to start model switch job.", Some(e.to_string()));
        super::router::json_response(
            request,
            500,
            &json!({ "status": "error", "message": "Failed to start background model switch." }),
        );
        return;
    }

    super::router::json_response(
        request,
        202,
        &json!({ "status": "accepted", "apply_status": get_apply_state() }),
    );
}

fn run_ml_apply_job(
    mut base_cfg: crate::config::AppConfig,
    candidate_ml: GlobalMlConfig,
    downloads: Vec<DownloadTarget>,
    change_emb: bool,
    change_ce: bool,
) {
    // 1. Download any uncached Hugging Face artifacts.
    for dl in &downloads {
        let need_download = match dl.onnx_file.as_deref() {
            Some(file) => !is_hf_artifact_cached(&dl.repo, file, dl.external_data_file.as_deref()),
            None => true,
        };
        if !need_download {
            continue;
        }
        let label = if dl.is_reranker { "reranker" } else { "embedding" };
        set_apply_state(
            "downloading",
            label,
            format!("Downloading {} model ({})...", label, dl.repo),
            None,
        );
        if let Err(e) = crate::ml::download_hf_model_artifacts(
            &dl.repo,
            dl.onnx_file.as_deref(),
            dl.external_data_file.as_deref(),
            dl.is_reranker,
            false,
        ) {
            set_apply_state(
                "error",
                "download",
                "Model download failed. Previous models remain active.",
                Some(e.to_string()),
            );
            return;
        }
    }

    // 2. Load and smoke-test candidate models before saving config or swapping live sessions.
    set_apply_state("loading", "validate", "Loading and verifying new model(s)...", None);
    let new_emb = if change_emb {
        match EmbeddingModel::load_strict_for_ml_config(&candidate_ml) {
            Ok(m) => Some(Arc::new(m)),
            Err(e) => {
                set_apply_state(
                    "error",
                    "load_embedding",
                    "Embedding model failed validation. Previous model remains active.",
                    Some(e.to_string()),
                );
                return;
            }
        }
    } else {
        None
    };

    let new_ce = if change_ce {
        match CrossEncoder::load_strict_for_ml_config(&candidate_ml) {
            Ok(c) => Some(Arc::new(c)),
            Err(e) => {
                set_apply_state(
                    "error",
                    "load_reranker",
                    "Reranker model failed validation. Previous models remain active.",
                    Some(e.to_string()),
                );
                return;
            }
        }
    } else {
        None
    };

    // 3. Persist config only after new model(s) pass load + smoke check.
    base_cfg.ml = candidate_ml;
    if let Err(e) = ConfigWatcher::global().update(base_cfg) {
        set_apply_state(
            "error",
            "save",
            "Failed to save configuration. Previous models remain active.",
            Some(e.to_string()),
        );
        return;
    }

    // 4. Atomic swap + cache invalidation + non-blocking warmup for non-default models.
    let is_default_emb = new_emb
        .as_ref()
        .is_some_and(|m| m.model_id() == crate::ml::embeddings::model::DEFAULT_EMBEDDING_MODEL_ID);
    if let Some(m) = new_emb {
        swap_cached_model(m);
    }
    if let Some(c) = new_ce {
        swap_cached_cross_encoder(c);
    }
    if change_emb && is_default_emb {
        warmup_cache();
        set_apply_state("ready", "done", "Models updated and active.", None);
    } else if change_emb {
        let _ = std::thread::Builder::new()
            .name("ag-ml-post-swap-warmup".to_string())
            .spawn(warmup_cache);
        set_apply_state(
            "ready",
            "done",
            "Models updated and active. Refreshing skill search index in background.",
            None,
        );
    } else {
        set_apply_state("ready", "done", "Models updated and active.", None);
    }
}

struct QuickCase {
    label: &'static str,
    query: &'static str,
    relevant: &'static str,
    distractors: [&'static str; 2],
}

const QUICK_CASES: &[QuickCase] = &[
    QuickCase {
        label: "JWT authentication",
        query: "validate bearer token expiration and signature",
        relevant: "fn verify_jwt_claims(token: &str, secret: &[u8]) -> Result<Claims> { check signature and exp timestamp }",
        distractors: [
            "fn format_currency_usd(cents: i64) -> String { format!(\"${:.2}\", cents as f64 / 100.0) }",
            "fn resize_thumbnail(img: &Image, max_px: u32) -> Image { img.scale_to_fit(max_px) }",
        ],
    },
    QuickCase {
        label: "SQLite migration",
        query: "add missing column to sqlite table safely",
        relevant: "fn migrate_schema(tx: &Transaction) -> Result<()> { tx.execute(\"ALTER TABLE symbols ADD COLUMN doc_comment TEXT\", []) }",
        distractors: [
            "fn compute_sha256_hex(bytes: &[u8]) -> String { let digest = Sha256::digest(bytes); hex::encode(digest) }",
            "fn parse_cli_port(raw: &str) -> Option<u16> { raw.trim().parse().ok() }",
        ],
    },
    QuickCase {
        label: "Rate limiting",
        query: "throttle repeated api requests per client",
        relevant: "fn check_rate_limit(bucket: &mut TokenBucket, client_ip: IpAddr, now: Instant) -> bool { bucket.consume(client_ip, now) }",
        distractors: [
            "fn render_markdown_heading(level: u8, text: &str) -> String { format!(\"{} {}\", \"#\".repeat(level as usize), text) }",
            "fn sort_files_by_mtime(paths: &mut [PathBuf]) { paths.sort_by_key(|p| mtime(p)) }",
        ],
    },
    QuickCase {
        label: "AST doc comments",
        query: "extract leading documentation comments from function node",
        relevant: "fn extract_doc_comment(node: Node, source: &[u8]) -> Option<String> { collect contiguous doc comment siblings above declaration }",
        distractors: [
            "fn connect_tcp_with_timeout(addr: &str, ms: u64) -> io::Result<TcpStream> { TcpStream::connect_timeout(parsed, dur) }",
            "fn merge_css_classes(a: &str, b: &str) -> String { format!(\"{a} {b}\").trim().to_string() }",
        ],
    },
    QuickCase {
        label: "Retry backoff",
        query: "exponential delay between transient network retries",
        relevant: "fn retry_with_backoff<T>(attempts: u32, base_ms: u64, mut op: impl FnMut() -> Result<T>) -> Result<T> { sleep base_ms * 2^attempt }",
        distractors: [
            "fn strip_utf8_bom(input: &str) -> &str { input.strip_prefix('\\u{feff}').unwrap_or(input) }",
            "fn is_weekend(weekday: u8) -> bool { weekday == 6 || weekday == 7 }",
        ],
    },
];

pub(crate) fn compute_quick_overall_score(
    emb_hits: usize,
    ce_hits: usize,
    ce_loaded: bool,
    total_cases: usize,
    avg_margin: f32,
    total_latency_ms: u128,
) -> u32 {
    let denom = total_cases.max(1) as f32;
    let emb_acc = emb_hits as f32 / denom;
    let acc_score = if ce_loaded {
        let ce_acc = ce_hits as f32 / denom;
        (emb_acc * 0.45 + ce_acc * 0.55) * 70.0
    } else {
        emb_acc * 70.0
    };
    let margin_score = (avg_margin.clamp(0.0, 0.35) / 0.35) * 15.0;
    let speed_score = match total_latency_ms {
        0..=800 => 15.0,
        801..=2000 => 12.0,
        2001..=4500 => 8.0,
        4501..=8000 => 4.0,
        _ => 1.0,
    };
    (acc_score + margin_score + speed_score).round().clamp(0.0, 100.0) as u32
}

pub fn handle_api_ml_quick_score(request: Request) {
    handle_api_ml_quick_score_inner(request, true);
}

pub fn handle_api_ml_quick_score_direct(request: Request) {
    handle_api_ml_quick_score_inner(request, false);
}

fn handle_api_ml_quick_score_inner(request: Request, allow_remote_proxy: bool) {
    if request.method() != &tiny_http::Method::Post {
        super::router::json_response(request, 405, &json!({ "status": "error", "message": "POST required" }));
        return;
    }
    let cfg = current_config();
    if allow_remote_proxy && cfg.server.is_remote() {
        match crate::client::RemoteMlClient::new(&cfg.server).proxy_ml_quick_score() {
            Ok((status, val)) => super::router::json_response(request, status, &val),
            Err(e) => super::router::json_response(
                request,
                502,
                &json!({ "status": "error", "message": format!("Remote ML server unreachable: {e}") }),
            ),
        }
        return;
    }

    let _permit = crate::ml::ml_queue().acquire();
    let model = match crate::ml::embeddings::cache::cached_model() {
        Ok(m) => m,
        Err(e) => {
            super::router::json_response(
                request,
                503,
                &json!({ "status": "error", "message": format!("Embedding model unavailable: {}", e) }),
            );
            return;
        }
    };
    let ce_opt = crate::ml::cross_encoder::cached_cross_encoder().ok();

    let mut query_texts = Vec::with_capacity(QUICK_CASES.len());
    let mut passage_texts = Vec::with_capacity(QUICK_CASES.len() * 3);
    for c in QUICK_CASES {
        query_texts.push(c.query);
        passage_texts.push(c.relevant);
        passage_texts.push(c.distractors[0]);
        passage_texts.push(c.distractors[1]);
    }

    let emb_start = Instant::now();
    let q_vecs = match model.embed_batch(&query_texts, Some("query"), 8) {
        Ok(v) if v.len() == QUICK_CASES.len() => v,
        Ok(_) => {
            super::router::json_response(request, 500, &json!({ "status": "error", "message": "Embedding batch returned unexpected count." }));
            return;
        }
        Err(e) => {
            super::router::json_response(request, 500, &json!({ "status": "error", "message": format!("Embedding quick test failed: {}", e) }));
            return;
        }
    };
    let p_vecs = match model.embed_batch(&passage_texts, Some("passage"), 16) {
        Ok(v) if v.len() == QUICK_CASES.len() * 3 => v,
        Ok(_) => {
            super::router::json_response(request, 500, &json!({ "status": "error", "message": "Passage batch returned unexpected count." }));
            return;
        }
        Err(e) => {
            super::router::json_response(request, 500, &json!({ "status": "error", "message": format!("Passage quick test failed: {}", e) }));
            return;
        }
    };
    let emb_latency_ms = emb_start.elapsed().as_millis();
    let dim = q_vecs.first().map(Vec::len).unwrap_or(0);

    let mut emb_hits = 0usize;
    let mut margin_sum = 0.0f32;
    let mut ce_hits = 0usize;
    let mut ce_latency_ms = 0u128;
    let mut case_results = Vec::with_capacity(QUICK_CASES.len());

    for (i, c) in QUICK_CASES.iter().enumerate() {
        let base = i * 3;
        let s_rel = cosine_similarity(&q_vecs[i], &p_vecs[base]);
        let s_d0 = cosine_similarity(&q_vecs[i], &p_vecs[base + 1]);
        let s_d1 = cosine_similarity(&q_vecs[i], &p_vecs[base + 2]);
        let best_dist = s_d0.max(s_d1);
        let emb_pass = s_rel > best_dist;
        if emb_pass {
            emb_hits += 1;
        }
        let margin = s_rel - best_dist;
        margin_sum += margin;

        let ce_pass = if let Some(ref ce) = ce_opt {
            let t0 = Instant::now();
            let cands = [c.relevant, c.distractors[0], c.distractors[1]];
            let logits = ce.score_batch(c.query, &cands).ok();
            ce_latency_ms += t0.elapsed().as_millis();
            let pass = logits
                .filter(|l| l.len() == 3)
                .map(|l| l[0] > l[1].max(l[2]));
            if pass == Some(true) {
                ce_hits += 1;
            }
            pass
        } else {
            None
        };

        case_results.push(json!({
            "label": c.label,
            "embedding_pass": emb_pass,
            "embedding_margin": (margin * 1000.0).round() / 1000.0,
            "reranker_pass": ce_pass,
        }));
    }

    let avg_margin = margin_sum / QUICK_CASES.len() as f32;
    let overall_score = compute_quick_overall_score(
        emb_hits,
        ce_hits,
        ce_opt.is_some(),
        QUICK_CASES.len(),
        avg_margin,
        emb_latency_ms + ce_latency_ms,
    );

    let payload = json!({
        "status": "ok",
        "overall_score": overall_score,
        "total_cases": QUICK_CASES.len(),
        "embedding": {
            "model_id": model.model_id(),
            "precision": model.precision(),
            "device": model.device_name(),
            "dim": dim,
            "latency_ms": emb_latency_ms,
            "top1_hits": emb_hits,
            "avg_margin": (avg_margin * 1000.0).round() / 1000.0,
        },
        "reranker": {
            "loaded": ce_opt.is_some(),
            "model_id": ce_opt.as_ref().map(|c| c.model_id()),
            "precision": ce_opt.as_ref().map(|c| c.precision()),
            "device": ce_opt.as_ref().map(|c| c.device_name()),
            "latency_ms": ce_latency_ms,
            "top1_hits": ce_hits,
        },
        "cases": case_results,
    });
    super::router::json_response(request, 200, &payload);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ml_api_validation_conflict_and_scoring() {
        let base = GlobalMlConfig::default();

        // Preset selection succeeds
        let ok_req = ApplyMlRequest {
            embedding: Some(SlotSelection {
                preset: Some("arctic-s-int8".to_string()),
                custom: None,
            }),
            reranker: Some(SlotSelection {
                preset: Some("bge-large-fp32".to_string()),
                custom: None,
            }),
        };
        let (next, dls) = build_candidate_ml_config(&base, &ok_req).expect("valid presets");
        assert_eq!(next.embedding_preset.as_deref(), Some("arctic-s-int8"));
        assert_eq!(next.reranker_preset.as_deref(), Some("bge-large-fp32"));
        assert_eq!(dls.len(), 2);
        assert_eq!(dls[1].external_data_file.as_deref(), Some("onnx/model.onnx_data"));

        // Empty selection rejected
        assert!(build_candidate_ml_config(&base, &ApplyMlRequest::default()).is_err());

        // Bad HF repo rejected
        let bad_hf = ApplyMlRequest {
            embedding: Some(SlotSelection {
                preset: None,
                custom: Some(CustomSlotInput {
                    source: "hf".to_string(),
                    repo: Some("https://evil.example/repo".to_string()),
                    ..Default::default()
                }),
            }),
            reranker: None,
        };
        assert!(build_candidate_ml_config(&base, &bad_hf).is_err());

        // Missing local path rejected
        let bad_local = ApplyMlRequest {
            embedding: None,
            reranker: Some(SlotSelection {
                preset: None,
                custom: Some(CustomSlotInput {
                    source: "local".to_string(),
                    local_path: Some("nonexistent_dir_xyz_999".to_string()),
                    ..Default::default()
                }),
            }),
        };
        assert!(build_candidate_ml_config(&base, &bad_local).is_err());

        // Scoring helper rewards accuracy + margin + low latency
        let fast_perfect = compute_quick_overall_score(5, 5, true, 5, 0.35, 400);
        let slow_partial = compute_quick_overall_score(3, 2, true, 5, 0.05, 9500);
        assert_eq!(fast_perfect, 100);
        assert!(slow_partial < fast_perfect);

        // Concurrent apply guard rejects a second acquire and releases cleanly on drop
        let first_slot = try_acquire_apply_slot().expect("first acquire should succeed");
        assert!(try_acquire_apply_slot().is_none(), "second acquire must fail while in flight");
        drop(first_slot);
        assert!(try_acquire_apply_slot().is_some(), "slot must release after drop");
    }
}
