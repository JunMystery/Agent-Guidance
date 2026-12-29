use super::{DashboardAssets, StatsCache, graph, logs_api, projects, stats::handle_api_stats};
use serde_json::json;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Response, StatusCode};

const MAX_API_BODY_BYTES: u64 = 1024 * 1024;
static ENGINE_REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static DASHBOARD_START_TIME: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn dashboard_uptime_seconds() -> u64 {
    DASHBOARD_START_TIME
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs()
}

fn latest_embed_query_time() -> Option<i64> {
    let db_path = crate::mcp::db::get_db_path();
    if !db_path.exists() {
        return None;
    }
    let conn = rusqlite::Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_FULL_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(500));
    conn.query_row("SELECT MAX(queried_at) FROM embed_queries", [], |r| r.get::<_, Option<i64>>(0))
        .ok()
        .flatten()
}

pub(crate) fn read_bounded_body(request: &mut tiny_http::Request) -> Result<String, (u16, String)> {
    let mut buf = Vec::new();
    let mut reader = request.as_reader().take(MAX_API_BODY_BYTES + 1);
    reader
        .read_to_end(&mut buf)
        .map_err(|e| (400, format!("Failed to read request body: {}", e)))?;
    if buf.len() as u64 > MAX_API_BODY_BYTES {
        return Err((413, "Request body exceeds 1 MB limit".to_string()));
    }
    String::from_utf8(buf).map_err(|e| (400, format!("Invalid UTF-8 request body: {}", e)))
}

/// Validates a `Host` header value as strictly loopback (`127.0.0.1`, `localhost`, `[::1]`)
/// with an optional numeric port.
fn is_loopback_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    let host_port = if let Some(after) = lower.strip_prefix("[::1]") {
        after
    } else if let Some(after) = lower.strip_prefix("127.0.0.1") {
        after
    } else if let Some(after) = lower.strip_prefix("localhost") {
        after
    } else {
        return false;
    };
    host_port.is_empty()
        || host_port
            .strip_prefix(':')
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn is_loopback_origin(origin: &str) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    is_loopback_host(rest.trim_end_matches('/'))
}

fn configured_dashboard_bind() -> String {
    crate::config::current_config().dashboard.bind.trim().to_ascii_lowercase()
}

fn effective_dashboard_bind() -> String {
    let active = super::active_dashboard_bind();
    if !active.is_empty() && !matches!(active.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]") {
        active
    } else {
        configured_dashboard_bind()
    }
}

fn is_wildcard_bind(bind: &str) -> bool {
    matches!(bind.trim().to_ascii_lowercase().as_str(), "0.0.0.0" | "::" | "[::]")
}

fn extract_host_only(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    }
}

fn host_allowed_for_bind(host: &str, bind: &str, is_remote_client: bool) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if is_loopback_host(&lower) {
        return true;
    }
    let b = bind.trim().to_ascii_lowercase();
    if b.is_empty() || matches!(b.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]") {
        return false;
    }
    let host_only = extract_host_only(&lower);
    if host_only.is_empty() {
        return false;
    }
    if is_wildcard_bind(&b) {
        // Only remote peers may use wildcard Host; loopback DNS-rebinding remains blocked.
        return is_remote_client;
    }
    host_only == b.trim_matches(|c| c == '[' || c == ']')
}

fn allowed_cors_origin_with_bind(
    request: &tiny_http::Request,
    bind: &str,
    is_remote_client: bool,
) -> Option<String> {
    let origin = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Origin"))
        .map(|h| h.value.as_str().trim().to_string())?;
    let host = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Host"))
        .map(|h| h.value.as_str().trim());
    // Reject DNS-rebinding: when a Host header is present on a loopback listener,
    // never trust an Origin matching a disallowed Host.
    if let Some(h) = host
        && !host_allowed_for_bind(h, bind, is_remote_client)
    {
        return None;
    }
    if is_loopback_origin(&origin) {
        return Some(origin);
    }
    if let Some(h) = host
        && !is_loopback_host(h)
        && host_allowed_for_bind(h, bind, is_remote_client)
    {
        let lower_origin = origin.trim_end_matches('/').to_ascii_lowercase();
        let lower_host = h.to_ascii_lowercase();
        if lower_origin == format!("http://{}", lower_host)
            || lower_origin == format!("https://{}", lower_host)
        {
            return Some(origin);
        }
    }
    None
}

fn allowed_cors_origin(request: &tiny_http::Request) -> Option<String> {
    let is_remote_client = request
        .remote_addr()
        .map(|addr| !addr.ip().is_loopback())
        .unwrap_or(false);
    allowed_cors_origin_with_bind(request, &effective_dashboard_bind(), is_remote_client)
}

struct MlRuntimeStatus {
    mode: &'static str,
    model_loaded: bool,
    engine: String,
    backend: String,
    embedding_model: Option<String>,
    embedding_precision: Option<String>,
    reranker_model: Option<String>,
    reranker_precision: Option<String>,
    remote_url: Option<String>,
    remote_connected: Option<bool>,
    remote_uptime_seconds: Option<u64>,
    remote_skills: Option<usize>,
}

fn current_ml_status() -> MlRuntimeStatus {
    let cfg = crate::config::current_config();
    if cfg.server.is_remote() {
        let url = cfg.server.url.clone();
        if let Some(h) = crate::client::RemoteMlClient::new(&cfg.server).check_health_cached() {
            let engine = if h.engine.is_empty() {
                "remote-worker".to_string()
            } else {
                h.engine
            };
            let backend = if !h.backend.is_empty() && h.backend != "none" {
                format!("{} (Remote)", h.backend)
            } else {
                "Remote".to_string()
            };
            return MlRuntimeStatus {
                mode: "remote",
                model_loaded: h.model_loaded,
                engine,
                backend,
                embedding_model: (!h.embedding_model.is_empty()).then_some(h.embedding_model),
                embedding_precision: h.embedding_precision,
                reranker_model: (!h.reranker_model.is_empty()).then_some(h.reranker_model),
                reranker_precision: h.reranker_precision,
                remote_url: Some(url),
                remote_connected: Some(true),
                remote_uptime_seconds: Some(h.uptime_secs),
                remote_skills: Some(h.total_skills),
            };
        }
        return MlRuntimeStatus {
            mode: "remote",
            model_loaded: false,
            engine: "remote-offline".to_string(),
            backend: "Remote Offline".to_string(),
            embedding_model: None,
            embedding_precision: None,
            reranker_model: None,
            reranker_precision: None,
            remote_url: Some(url),
            remote_connected: Some(false),
            remote_uptime_seconds: None,
            remote_skills: None,
        };
    }
    let ce = crate::ml::cross_encoder::try_cached_cross_encoder();
    let reranker_model = ce.as_ref().map(|c| c.model_id().to_string());
    let reranker_precision = ce.as_ref().map(|c| c.precision().to_string());
    if let Some(model) = crate::ml::embeddings::try_cached_model() {
        let engine = match model.backend {
            crate::ml::embeddings::backend::EmbeddingBackend::OnnxInt8(_) => {
                format!("ort-{}", model.precision())
            }
            crate::ml::embeddings::backend::EmbeddingBackend::CandleBert(_) => {
                "candle-bert".to_string()
            }
        };
        return MlRuntimeStatus {
            mode: "local",
            model_loaded: true,
            engine,
            backend: model.backend.device_name().to_string(),
            embedding_model: Some(model.model_id().to_string()),
            embedding_precision: Some(model.precision().to_string()),
            reranker_model,
            reranker_precision,
            remote_url: None,
            remote_connected: None,
            remote_uptime_seconds: None,
            remote_skills: None,
        };
    }
    MlRuntimeStatus {
        mode: "local",
        model_loaded: false,
        engine: "keyword-fallback".to_string(),
        backend: "none".to_string(),
        embedding_model: None,
        embedding_precision: None,
        reranker_model,
        reranker_precision,
        remote_url: None,
        remote_connected: None,
        remote_uptime_seconds: None,
        remote_skills: None,
    }
}

fn check_dashboard_access(request: &tiny_http::Request, path: &str) -> Option<(u16, &'static str)> {
    if !path.starts_with("/api/") && path != "/health" {
        return None;
    }

    let remote_ip = request.remote_addr().map(|addr| addr.ip());
    let is_remote_client = remote_ip.is_some_and(|ip| !ip.is_loopback());

    // Block DNS rebinding even without an Origin header: reject non-loopback Host
    // on loopback connections (unless it matches an explicitly configured bind host).
    let bind = effective_dashboard_bind();
    if !is_remote_client
        && let Some(host) = request
            .headers()
            .iter()
            .find(|h| h.field.equiv("Host"))
            .map(|h| h.value.as_str().trim())
        && !host_allowed_for_bind(host, &bind, is_remote_client)
    {
        return Some((403, "Forbidden: invalid Host header"));
    }

    let has_origin = request.headers().iter().any(|h| h.field.equiv("Origin"));
    if has_origin && allowed_cors_origin_with_bind(request, &bind, is_remote_client).is_none() {
        return Some((403, "Forbidden: cross-origin request rejected"));
    }

    None
}

pub(crate) fn handle_dashboard_request(
    request: tiny_http::Request,
    project_path: &str,
    cache: &Arc<Mutex<StatsCache>>,
) {
    let url = request
        .url()
        .split('?')
        .next()
        .unwrap_or("/")
        .trim_end_matches('/');
    let path = if url.is_empty() { "/" } else { url };

    if request.method() == &tiny_http::Method::Options {
        let mut resp = Response::empty(204);
        if let Some(origin) = allowed_cors_origin(&request) {
            if let Ok(hdr) = Header::from_bytes(&b"Access-Control-Allow-Origin"[..], origin.as_bytes()) {
                resp.add_header(hdr);
            }
            resp.add_header(Header::from_bytes(&b"Vary"[..], &b"Origin"[..]).unwrap());
            resp.add_header(Header::from_bytes(&b"Access-Control-Allow-Methods"[..], &b"GET, POST, OPTIONS"[..]).unwrap());
            resp.add_header(Header::from_bytes(&b"Access-Control-Allow-Headers"[..], &b"Content-Type"[..]).unwrap());
        }
        let _ = request.respond(resp);
        return;
    }

    if let Some((status, msg)) = check_dashboard_access(&request, path) {
        json_response(request, status, &json!({ "status": "error", "error": msg }));
        return;
    }

    match path {
        "/" | "/index.html" => serve_asset(request, "index.html", "text/html; charset=utf-8"),
        "/dashboard.css" => serve_asset(request, "dashboard.css", "text/css; charset=utf-8"),
        "/favicon.ico" | "/docs/images/logo.ico" => {
            let ico_bytes = include_bytes!("../../docs/images/logo.ico");
            let header = Header::from_bytes(&b"Content-Type"[..], &b"image/x-icon"[..]).unwrap();
            let _ = request.respond(Response::from_data(ico_bytes.as_slice()).with_header(header));
        }
        "/favicon.png" | "/logo.png" | "/docs/images/logo.png" => {
            let png_bytes = include_bytes!("../../docs/images/logo.png");
            let header = Header::from_bytes(&b"Content-Type"[..], &b"image/png"[..]).unwrap();
            let _ = request.respond(Response::from_data(png_bytes.as_slice()).with_header(header));
        }
        "/api/stats" => handle_api_stats(request, project_path, cache),
        "/api/engine/refresh" => handle_api_engine_refresh(request, cache),
        "/api/projects" => {
            let db_path = crate::mcp::db::get_db_path();
            projects::handle_api_projects(request, &db_path);
        }
        "/api/projects/prune" => {
            let db_path = crate::mcp::db::get_db_path();
            projects::handle_api_prune(request, &db_path);
        }
        "/api/projects/delete" => {
            let db_path = crate::mcp::db::get_db_path();
            projects::handle_api_delete_project(request, &db_path, cache);
        }
        "/api/graph" => graph::handle_api_graph(request, project_path),
        "/api/dashboard/clean" => super::dashboard_clean_api::handle_api_dashboard_clean(request, cache),
        "/api/cleanup" => handle_api_cleanup(request),
        "/api/skills/registry" => super::skills_api::handle_api_skills_registry(request),
        "/api/skills/binary_stats" => super::skills_api::handle_api_skills_binary_stats(request),
        "/api/skills/delete_bulk" => super::skills_api::handle_api_skills_delete_bulk(request),
        "/api/skills/compile" => super::skills_api::handle_api_skills_compile(request),
        "/api/skills/content" => super::skills_editor_api::handle_api_skills_content(request),
        "/api/skills/save" => super::skills_editor_api::handle_api_skills_save(request),
        "/api/skills/revert" => super::skills_editor_api::handle_api_skills_revert(request),
        "/api/config/server" => super::config_api::handle_api_server_config(request),
        "/api/config/test" => super::config_api::handle_api_test_connection(request),
        "/api/ml/models" => super::ml_api::handle_api_ml_models(request),
        "/api/ml/apply" => super::ml_api::handle_api_ml_apply(request),
        "/api/ml/quick-score" => super::ml_api::handle_api_ml_quick_score(request),
        "/api/tool-rules" => super::rules_api::handle_api_tool_rules(request),
        "/api/tool-rules/revert" => super::rules_api::handle_api_tool_rules_revert(request),
        "/api/logs" | "/api/logs/clear" => logs_api::handle_api_logs(request),
        "/health" => {
            let db_bytes = crate::mcp::db::get_db_size_bytes();
            let ml = current_ml_status();
            let json_data = json!({
                "status": "ok",
                "server": "agent-guidance-dashboard",
                "version": env!("CARGO_PKG_VERSION"),
                "mode": ml.mode,
                "model_loaded": ml.model_loaded,
                "engine": ml.engine,
                "backend": ml.backend,
                "embedding_model": ml.embedding_model,
                "embedding_precision": ml.embedding_precision,
                "reranker_model": ml.reranker_model,
                "reranker_precision": ml.reranker_precision,
                "remote_url": ml.remote_url,
                "remote_connected": ml.remote_connected,
                "remote_uptime_seconds": ml.remote_uptime_seconds,
                "remote_skills": ml.remote_skills,
                "uptime_seconds": dashboard_uptime_seconds(),
                "last_embed_time": latest_embed_query_time(),
                "db_size_bytes": db_bytes,
                "clients": crate::daemon::active_clients_count()
            });
            json_response(request, 200, &json_data);
        }
        _ if path.starts_with("/js/") => {
            let rel = path.trim_start_matches("/js/");
            if !is_safe_asset_rel(rel) {
                json_response(request, 400, &json!({"error": "Invalid asset path"}));
                return;
            }
            let asset_path = format!("js/{}", rel);
            serve_asset(
                request,
                &asset_path,
                "application/javascript; charset=utf-8",
            );
        }
        _ if path.starts_with("/css/") => {
            let rel = path.trim_start_matches("/css/");
            if !is_safe_asset_rel(rel) {
                json_response(request, 400, &json!({"error": "Invalid asset path"}));
                return;
            }
            let asset_path = format!("css/{}", rel);
            serve_asset(
                request,
                &asset_path,
                "text/css; charset=utf-8",
            );
        }
        _ => json_response(request, 404, &json!({"error": "Not found"})),
    }
}

fn is_safe_asset_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains('\\')
        && !rel.contains('\0')
        && !rel.contains('%')
        && !rel.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..")
}

fn add_security_headers(response: &mut Response<impl std::io::Read>) {
    if let Ok(h) = Header::from_bytes(&b"X-Content-Type-Options"[..], &b"nosniff"[..]) {
        response.add_header(h);
    }
    if let Ok(h) = Header::from_bytes(&b"X-Frame-Options"[..], &b"DENY"[..]) {
        response.add_header(h);
    }
    if let Ok(h) = Header::from_bytes(&b"Referrer-Policy"[..], &b"no-referrer"[..]) {
        response.add_header(h);
    }
}

fn serve_asset(request: tiny_http::Request, name: &str, mime_type: &str) {
    if let Some(file) = DashboardAssets::get(name) {
        let data = file.data.into_owned();
        let header = Header::from_bytes(&b"Content-Type"[..], mime_type.as_bytes()).unwrap();
        let mut response = Response::from_data(data)
            .with_header(header)
            .with_status_code(StatusCode(200));
        add_security_headers(&mut response);
        let _ = request.respond(response);
    } else {
        json_response(
            request,
            404,
            &json!({"error": format!("Asset '{}' not found", name)}),
        );
    }
}

pub(crate) fn json_response(request: tiny_http::Request, status_code: u16, data: &serde_json::Value) {
    let body = serde_json::to_string(data).unwrap_or_default();
    let header_ct = Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap();
    let cors_origin = allowed_cors_origin(&request);
    let mut response = Response::from_string(body)
        .with_header(header_ct)
        .with_status_code(StatusCode(status_code));
    add_security_headers(&mut response);
    if let Some(origin_str) = cors_origin
        && let Ok(hdr) = Header::from_bytes(&b"Access-Control-Allow-Origin"[..], origin_str.as_bytes()) {
            response.add_header(hdr);
            response.add_header(Header::from_bytes(&b"Vary"[..], &b"Origin"[..]).unwrap());
            response.add_header(Header::from_bytes(&b"Access-Control-Allow-Methods"[..], &b"GET, POST, OPTIONS"[..]).unwrap());
            response.add_header(Header::from_bytes(&b"Access-Control-Allow-Headers"[..], &b"Content-Type"[..]).unwrap());
        }
    let _ = request.respond(response);
}

fn handle_api_cleanup(request: tiny_http::Request) {
    if request.method() != &tiny_http::Method::Post {
        json_response(request, 405, &json!({ "success": false, "error": "Method not allowed" }));
        return;
    }

    let db_path = crate::mcp::db::get_db_path();

    let conn = match rusqlite::Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_FULL_MUTEX,
    ) {
        Ok(c) => {
            let _ = c.busy_timeout(std::time::Duration::from_millis(2000));
            c
        }
        Err(e) => {
            tracing::warn!("Dashboard cleanup DB open failed: {}", e);
            json_response(request, 500, &json!({"error": "Database unavailable"}));
            return;
        }
    };

    match crate::mcp::db::run_auto_cleanup(&conn, crate::mcp::db::cleanup::DEFAULT_RETENTION_DAYS) {
        Ok(summary) => {
            let db_bytes = crate::mcp::db::get_db_size_bytes();
            json_response(
                request,
                200,
                &json!({
                    "success": true,
                    "summary": summary,
                    "db_size_bytes": db_bytes,
                    "db_size_mb": format!("{:.2} MB", db_bytes as f64 / (1024.0 * 1024.0))
                }),
            );
        }
        Err(e) => {
            tracing::warn!("Dashboard auto cleanup failed: {}", e);
            json_response(request, 500, &json!({"error": "Cleanup operation failed"}));
        }
    }
}

fn handle_api_engine_refresh(request: tiny_http::Request, cache: &Arc<Mutex<StatsCache>>) {
    if request.method() != &tiny_http::Method::Post {
        json_response(request, 405, &json!({ "success": false, "error": "Method not allowed" }));
        return;
    }

    if let Ok(mut guard) = cache.lock() {
        guard.data = None;
    }

    let cfg = crate::config::current_config();
    let (success, message) = if cfg.server.is_remote() {
        // Zero-ML Client Invariant: never warm local ONNX weights when in Remote mode.
        crate::client::invalidate_remote_health_cache();
        match crate::client::RemoteMlClient::new(&cfg.server).proxy_engine_refresh() {
            Ok((200..=299, val)) => (
                true,
                val.get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Remote ML server refresh triggered")
                    .to_string(),
            ),
            Ok((status, val)) => (
                false,
                val.get("message")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("Remote server returned HTTP {status}")),
            ),
            Err(e) => (false, format!("Remote ML server unreachable: {e}")),
        }
    } else {
        crate::ml::embeddings::cache::clear_passage_cache();
        if !ENGINE_REFRESH_IN_FLIGHT.swap(true, Ordering::SeqCst)
            && std::thread::Builder::new()
                .name("ag-dash-refresh".to_string())
                .spawn(|| {
                    let _ = crate::ml::embeddings::cache::reload_cached_model();
                    let _ = crate::ml::cross_encoder::reload_cached_cross_encoder();
                    crate::ml::embeddings::cache::warmup_cache();
                    ENGINE_REFRESH_IN_FLIGHT.store(false, Ordering::SeqCst);
                })
                .is_err()
        {
            ENGINE_REFRESH_IN_FLIGHT.store(false, Ordering::SeqCst);
        }
        (
            true,
            "Neural model reload and vector cache refresh scheduled in background".to_string(),
        )
    };

    let db_bytes = crate::mcp::db::get_db_size_bytes();
    let ml = current_ml_status();
    json_response(
        request,
        if success { 200 } else { 502 },
        &json!({
            "success": success,
            "message": message,
            "status": if success { "ok" } else { "error" },
            "mode": ml.mode,
            "engine": ml.engine,
            "backend": ml.backend,
            "embedding_model": ml.embedding_model,
            "embedding_precision": ml.embedding_precision,
            "reranker_model": ml.reranker_model,
            "reranker_precision": ml.reranker_precision,
            "remote_url": ml.remote_url,
            "remote_connected": ml.remote_connected,
            "remote_uptime_seconds": ml.remote_uptime_seconds,
            "model_loaded": ml.model_loaded,
            "uptime_seconds": dashboard_uptime_seconds(),
            "last_embed_time": latest_embed_query_time(),
            "db_size_bytes": db_bytes,
            "clients": crate::daemon::active_clients_count()
        }),
    );
}

/// Decodes standard URL query string parameters, supporting percent-encoding (%XX),
/// '+' as space, and UTF-8 multi-byte sequences.
pub fn url_decode(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len());
    let mut iter = s.as_bytes().iter().copied();
    while let Some(b) = iter.next() {
        if b == b'+' {
            bytes.push(b' ');
        } else if b == b'%' {
            let h1 = iter.next().unwrap_or(b'0');
            let h2 = iter.next().unwrap_or(b'0');
            let d1 = (h1 as char).to_digit(16);
            let d2 = (h2 as char).to_digit(16);
            if let (Some(n1), Some(n2)) = (d1, d2) {
                bytes.push(((n1 as u8) << 4) | (n2 as u8));
            } else {
                bytes.push(b'%');
                bytes.push(h1);
                bytes.push(h2);
            }
        } else {
            bytes.push(b);
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_router_helpers_url_decode_and_safe_asset() {
        assert_eq!(url_decode("t%E1%BA%A3o+code"), "tảo code");
        assert_eq!(url_decode("agent-guidance"), "agent-guidance");
        assert!(is_safe_asset_rel("main.js"));
        assert!(is_safe_asset_rel("render/health.js"));
        assert!(!is_safe_asset_rel(""));
        assert!(!is_safe_asset_rel("../secret.js"));
        assert!(!is_safe_asset_rel("render/../../secret.js"));
        assert!(!is_safe_asset_rel("a\\b.js"));
        assert!(!is_safe_asset_rel("%2e%2e/secret.js"));
    }

    #[test]
    fn test_router_loopback_origin_host_dns_rebinding_and_access_guards() {
        assert!(is_loopback_origin("http://127.0.0.1:11997"));
        assert!(is_loopback_origin("http://localhost:3000"));
        assert!(is_loopback_origin("http://[::1]:11997"));
        assert!(is_loopback_origin("https://localhost"));
        assert!(!is_loopback_origin("http://localhost.evil.com"));
        assert!(!is_loopback_origin("https://evil.com"));
        assert!(!is_loopback_origin("null"));

        assert!(is_loopback_host("127.0.0.1:11997"));
        assert!(is_loopback_host("localhost:3000"));
        assert!(is_loopback_host("[::1]:11997"));
        assert!(!is_loopback_host("evil.com"));
        assert!(!is_loopback_host("evil.com:11997"));
        assert!(!is_loopback_host("localhost.evil.com"));

        // Attacker DNS-rebinding: Host=evil.com, Origin=http://evil.com
        let rebind: tiny_http::Request = tiny_http::TestRequest::new()
            .with_method(tiny_http::Method::Post)
            .with_path("/api/config/server")
            .with_header(Header::from_bytes(&b"Host"[..], &b"evil.com:11997"[..]).unwrap())
            .with_header(Header::from_bytes(&b"Origin"[..], &b"http://evil.com:11997"[..]).unwrap())
            .into();
        assert!(allowed_cors_origin(&rebind).is_none());
        assert_eq!(check_dashboard_access(&rebind, "/api/config/server").map(|(s, _)| s), Some(403));

        // Attacker DNS-rebinding without Origin header
        let rebind_no_origin: tiny_http::Request = tiny_http::TestRequest::new()
            .with_method(tiny_http::Method::Get)
            .with_path("/api/config/server")
            .with_header(Header::from_bytes(&b"Host"[..], &b"evil.com"[..]).unwrap())
            .into();
        assert_eq!(check_dashboard_access(&rebind_no_origin, "/api/config/server").map(|(s, _)| s), Some(403));

        // Legitimate loopback Origin + Host allowed
        let local: tiny_http::Request = tiny_http::TestRequest::new()
            .with_method(tiny_http::Method::Get)
            .with_path("/api/stats")
            .with_header(Header::from_bytes(&b"Host"[..], &b"127.0.0.1:11997"[..]).unwrap())
            .with_header(Header::from_bytes(&b"Origin"[..], &b"http://127.0.0.1:11997"[..]).unwrap())
            .into();
        assert_eq!(allowed_cors_origin(&local).as_deref(), Some("http://127.0.0.1:11997"));
        assert!(check_dashboard_access(&local, "/api/stats").is_none());

        // Cross-origin request rejected; static assets bypass API access guard
        let cross: tiny_http::Request = tiny_http::TestRequest::new()
            .with_method(tiny_http::Method::Post)
            .with_path("/api/tool-rules")
            .with_header(Header::from_bytes(&b"Host"[..], &b"127.0.0.1:11997"[..]).unwrap())
            .with_header(Header::from_bytes(&b"Origin"[..], &b"https://evil.example"[..]).unwrap())
            .into();
        assert_eq!(check_dashboard_access(&cross, "/api/tool-rules").map(|(s, _)| s), Some(403));
        assert!(check_dashboard_access(&cross, "/index.html").is_none());
    }

    #[test]
    fn test_wildcard_bind_remote_cors_and_loopback_dns_rebinding() {
        assert!(is_wildcard_bind("0.0.0.0"));
        assert!(is_wildcard_bind("::"));
        assert!(is_wildcard_bind("[::]"));
        assert!(!is_wildcard_bind("127.0.0.1"));
        assert!(!is_wildcard_bind("192.0.2.10"));

        // Loopback DNS-rebinding MUST stay rejected even when bound to 0.0.0.0
        assert!(!host_allowed_for_bind("evil.com:11999", "0.0.0.0", false));
        let rebind_wc: tiny_http::Request = tiny_http::TestRequest::new()
            .with_method(tiny_http::Method::Post)
            .with_path("/api/ml/apply")
            .with_header(Header::from_bytes(&b"Host"[..], &b"evil.com:11999"[..]).unwrap())
            .with_header(Header::from_bytes(&b"Origin"[..], &b"http://evil.com:11999"[..]).unwrap())
            .into();
        assert!(allowed_cors_origin_with_bind(&rebind_wc, "0.0.0.0", false).is_none());

        // Remote same-origin allowed for CORS under wildcard bind
        assert!(host_allowed_for_bind("192.0.2.10:11999", "0.0.0.0", true));
        let remote_same: tiny_http::Request = tiny_http::TestRequest::new()
            .with_method(tiny_http::Method::Post)
            .with_path("/api/ml/apply")
            .with_header(Header::from_bytes(&b"Host"[..], &b"192.0.2.10:11999"[..]).unwrap())
            .with_header(Header::from_bytes(&b"Origin"[..], &b"http://192.0.2.10:11999"[..]).unwrap())
            .into();
        assert_eq!(
            allowed_cors_origin_with_bind(&remote_same, "0.0.0.0", true).as_deref(),
            Some("http://192.0.2.10:11999")
        );

        // Remote cross-origin MUST still be rejected under wildcard bind
        let remote_cross: tiny_http::Request = tiny_http::TestRequest::new()
            .with_method(tiny_http::Method::Post)
            .with_path("/api/ml/apply")
            .with_header(Header::from_bytes(&b"Host"[..], &b"192.0.2.10:11999"[..]).unwrap())
            .with_header(Header::from_bytes(&b"Origin"[..], &b"https://evil.example"[..]).unwrap())
            .into();
        assert!(allowed_cors_origin_with_bind(&remote_cross, "0.0.0.0", true).is_none());

        // Concrete bind only allows matching host
        assert!(host_allowed_for_bind("192.0.2.10:11999", "192.0.2.10", true));
        assert!(!host_allowed_for_bind("192.0.2.11:11999", "192.0.2.10", true));
    }

    #[test]
    fn test_dashboard_api_allows_direct_request_without_bearer_auth() {
        let direct_req: tiny_http::Request = tiny_http::TestRequest::new()
            .with_method(tiny_http::Method::Get)
            .with_path("/api/ml/models")
            .into();
        assert!(check_dashboard_access(&direct_req, "/api/ml/models").is_none());
    }
}
