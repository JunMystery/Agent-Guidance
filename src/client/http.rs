use anyhow::{Context, Result, anyhow};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tracing::debug;
use ureq::{Agent, AgentBuilder};

use super::cache::{get_cached_remote_stats, get_cached_slice, save_cached_remote_stats, save_cached_slice};
use super::types::{
    EmbedRequest, EmbedResponse, RerankRequest, RerankResponse,
    ServerHealthResponse, SkillSearchRequest, SkillSearchResponse,
    SkillSliceRequest, SkillSliceResponse, SkillStatsResponse,
};
use crate::config::ServerConfig;
use crate::optimizer::compressor::estimate_tokens;

const REMOTE_EMBED_CHUNK_SIZE: usize = 64;
const REMOTE_RERANK_MAX_CANDIDATES: usize = 256;
const REMOTE_OUTAGE_COOLDOWN: Duration = Duration::from_secs(15);
const REMOTE_HEALTH_CACHE_TTL: Duration = Duration::from_secs(5);
const REMOTE_HEALTH_FAST_TIMEOUT_MS: u64 = 1500;

static REMOTE_OUTAGE: OnceLock<Mutex<Option<(String, Instant)>>> = OnceLock::new();
static REMOTE_MODEL_ID: OnceLock<Mutex<Option<(String, String)>>> = OnceLock::new();
type RemoteHealthCacheEntry = (String, Instant, Option<ServerHealthResponse>);
static REMOTE_HEALTH_CACHE: OnceLock<Mutex<Option<RemoteHealthCacheEntry>>> = OnceLock::new();

pub fn invalidate_remote_health_cache() {
    if let Some(lock) = REMOTE_HEALTH_CACHE.get() {
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

pub fn is_remote_in_cooldown(server_url: &str) -> bool {
    let lock = REMOTE_OUTAGE.get_or_init(|| Mutex::new(None));
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some((url, until)) if url == server_url => Instant::now() < *until,
        _ => false,
    }
}

pub fn record_remote_outage(server_url: &str) {
    let lock = REMOTE_OUTAGE.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some((server_url.to_string(), Instant::now() + REMOTE_OUTAGE_COOLDOWN));
}

pub fn clear_remote_outage(server_url: &str) {
    let lock = REMOTE_OUTAGE.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_some_and(|(u, _)| u == server_url) {
        *guard = None;
    }
}

pub fn cache_remote_embedding_model_id(server_url: &str, model_id: &str) {
    let trimmed = model_id.trim();
    if trimmed.is_empty() {
        return;
    }
    let lock = REMOTE_MODEL_ID.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some((server_url.to_string(), trimmed.to_string()));
}

pub fn remote_active_embedding_model_id() -> Option<String> {
    let server_url = crate::config::current_config().server.url.clone();
    let lock = REMOTE_MODEL_ID.get_or_init(|| Mutex::new(None));
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some((u, m)) if u == &server_url && !m.is_empty() => Some(m.clone()),
        _ => None,
    }
}

#[cfg(test)]
pub fn reset_remote_state_for_tests() {
    if let Some(lock) = REMOTE_OUTAGE.get() {
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    if let Some(lock) = REMOTE_MODEL_ID.get() {
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    invalidate_remote_health_cache();
}

#[derive(Clone)]
pub struct RemoteMlClient {
    pub config: ServerConfig,
    agent: Agent,
}

impl RemoteMlClient {
    pub fn new(config: &ServerConfig) -> Self {
        let timeout = Duration::from_millis(config.timeout_ms.max(100));
        let agent = AgentBuilder::new().timeout(timeout).build();

        Self {
            config: config.clone(),
            agent,
        }
    }

    fn prepare_request(&self, req: ureq::Request) -> ureq::Request {
        req
    }

    pub fn with_timeout_ms(&self, timeout_ms: u64) -> Self {
        let agent = AgentBuilder::new()
            .timeout(Duration::from_millis(timeout_ms.max(100)))
            .build();
        Self {
            config: self.config.clone(),
            agent,
        }
    }

    /// Fast `1.5s` health probe cached for `5s` per server URL so dashboard polling never stalls.
    pub fn check_health_cached(&self) -> Option<ServerHealthResponse> {
        let server_url = self.config.url.trim().trim_end_matches('/').to_string();
        if server_url.is_empty() {
            return None;
        }
        let cache = REMOTE_HEALTH_CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(guard) = cache.lock()
            && let Some((cached_url, ts, resp)) = &*guard
            && cached_url == &server_url
            && ts.elapsed() < REMOTE_HEALTH_CACHE_TTL
        {
            return resp.clone();
        }
        let fetched = self.with_timeout_ms(REMOTE_HEALTH_FAST_TIMEOUT_MS).check_health().ok().map(|(h, _)| h);
        if let Ok(mut guard) = cache.lock() {
            *guard = Some((server_url, Instant::now(), fetched.clone()));
        }
        fetched
    }

    fn parse_proxy_response(resp: Result<ureq::Response, ureq::Error>, url: &str) -> Result<(u16, serde_json::Value)> {
        match resp {
            Ok(r) => {
                let status = r.status();
                let val = r
                    .into_json::<serde_json::Value>()
                    .unwrap_or_else(|_| serde_json::json!({ "status": "ok" }));
                Ok((status, val))
            }
            Err(ureq::Error::Status(status, r)) => {
                let text = r.into_string().unwrap_or_default();
                let val = serde_json::from_str::<serde_json::Value>(&text)
                    .unwrap_or_else(|_| serde_json::json!({ "status": "error", "message": text }));
                Ok((status, val))
            }
            Err(e) => Err(anyhow!("Remote request failed for {}: {}", url, e)),
        }
    }

    pub fn proxy_ml_models(&self) -> Result<(u16, serde_json::Value)> {
        let url = self.config.endpoint_url("/api/ml/models");
        let agent = self.with_timeout_ms(5000);
        Self::parse_proxy_response(agent.prepare_request(agent.agent.get(&url)).call(), &url)
    }

    pub fn proxy_ml_apply(&self, body: &str) -> Result<(u16, serde_json::Value)> {
        let url = self.config.endpoint_url("/api/ml/apply");
        let agent = self.with_timeout_ms(15000);
        let req = agent
            .prepare_request(agent.agent.post(&url))
            .set("Content-Type", "application/json");
        Self::parse_proxy_response(req.send_string(body), &url)
    }

    pub fn proxy_ml_quick_score(&self) -> Result<(u16, serde_json::Value)> {
        let url = self.config.endpoint_url("/api/ml/quick-score");
        let agent = self.with_timeout_ms(180_000);
        let req = agent
            .prepare_request(agent.agent.post(&url))
            .set("Content-Type", "application/json");
        Self::parse_proxy_response(req.send_string("{}"), &url)
    }

    pub fn proxy_engine_refresh(&self) -> Result<(u16, serde_json::Value)> {
        let url = self.config.endpoint_url("/api/engine/refresh");
        let agent = self.with_timeout_ms(5000);
        let req = agent
            .prepare_request(agent.agent.post(&url))
            .set("Content-Type", "application/json");
        Self::parse_proxy_response(req.send_string("{}"), &url)
    }

    pub fn check_health(&self) -> Result<(ServerHealthResponse, Duration)> {
        let url = self.config.endpoint_url("/health");
        let start = Instant::now();
        let req = self.prepare_request(self.agent.get(&url));
        let resp = req
            .call()
            .with_context(|| format!("Health check request failed to {}", url))?;
        let latency = start.elapsed();

        let health: ServerHealthResponse = resp
            .into_json()
            .with_context(|| "Failed to parse /health response JSON")?;
        clear_remote_outage(&self.config.url);
        cache_remote_embedding_model_id(&self.config.url, &health.embedding_model);

        debug!("Server health verified in {:.2?}", latency);
        Ok((health, latency))
    }

    /// Embeds texts in chunks of `<= 64`, validating length, dimension consistency, and finite floats.
    pub fn embed_texts(&self, texts: &[&str], prefix: &str) -> Result<(String, Vec<Vec<f32>>)> {
        if texts.is_empty() {
            return Ok((String::new(), Vec::new()));
        }
        if is_remote_in_cooldown(&self.config.url) {
            return Err(anyhow!("Remote ML server {} in outage cooldown", self.config.url));
        }

        let url = self.config.endpoint_url("/api/embed");
        let mut all_vecs: Vec<Vec<f32>> = Vec::with_capacity(texts.len());
        let mut model_id = String::new();
        let mut expected_dim: Option<usize> = None;

        for chunk in texts.chunks(REMOTE_EMBED_CHUNK_SIZE) {
            let payload = EmbedRequest {
                texts: chunk.iter().map(|s| (*s).to_string()).collect(),
                prefix: Some(prefix.to_string()),
            };
            let req = self.prepare_request(self.agent.post(&url));
            let resp = match req.send_json(payload) {
                Ok(r) => r,
                Err(ureq::Error::Status(status @ (401 | 403), _)) => {
                    return Err(anyhow!("Authentication failed ({}) calling {}", status, url));
                }
                Err(e) => {
                    record_remote_outage(&self.config.url);
                    return Err(anyhow!("Remote embed request failed to {}: {}", url, e));
                }
            };
            let batch: EmbedResponse = resp
                .into_json()
                .with_context(|| "Failed to parse /api/embed response JSON")?;
            clear_remote_outage(&self.config.url);
            if batch.embeddings.len() != chunk.len() {
                return Err(anyhow!(
                    "Remote /api/embed returned {} vectors for {} inputs",
                    batch.embeddings.len(),
                    chunk.len()
                ));
            }
            for vec in &batch.embeddings {
                if vec.is_empty() || vec.iter().any(|v| !v.is_finite()) {
                    return Err(anyhow!("Remote /api/embed returned empty or non-finite vector"));
                }
                match expected_dim {
                    None => expected_dim = Some(vec.len()),
                    Some(d) if d != vec.len() => {
                        return Err(anyhow!("Remote /api/embed returned inconsistent dimensions ({} vs {})", vec.len(), d));
                    }
                    _ => {}
                }
            }
            if !batch.model_id.is_empty() {
                cache_remote_embedding_model_id(&self.config.url, &batch.model_id);
                model_id = batch.model_id;
            }
            all_vecs.extend(batch.embeddings);
        }

        if model_id.is_empty() {
            model_id = remote_active_embedding_model_id()
                .unwrap_or_else(|| crate::ml::embeddings::model::DEFAULT_EMBEDDING_MODEL_ID.to_string());
        }
        Ok((model_id, all_vecs))
    }

    /// Reranks up to `256` candidates via the remote GPU worker. Returns empty when `skipped`.
    pub fn rerank(&self, query: &str, candidates: &[&str]) -> Result<Vec<f32>> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        if candidates.len() > REMOTE_RERANK_MAX_CANDIDATES {
            return Err(anyhow!("Rerank candidate count {} exceeds {}", candidates.len(), REMOTE_RERANK_MAX_CANDIDATES));
        }
        if is_remote_in_cooldown(&self.config.url) {
            return Err(anyhow!("Remote ML server {} in outage cooldown", self.config.url));
        }

        let url = self.config.endpoint_url("/api/rerank");
        let payload = RerankRequest {
            query: query.to_string(),
            candidates: candidates.iter().map(|s| (*s).to_string()).collect(),
        };
        let req = self.prepare_request(self.agent.post(&url));
        let resp = match req.send_json(payload) {
            Ok(r) => r,
            Err(ureq::Error::Status(status @ (401 | 403), _)) => {
                return Err(anyhow!("Authentication failed ({}) calling {}", status, url));
            }
            Err(e) => {
                record_remote_outage(&self.config.url);
                return Err(anyhow!("Remote rerank request failed to {}: {}", url, e));
            }
        };
        let res: RerankResponse = resp
            .into_json()
            .with_context(|| "Failed to parse /api/rerank response JSON")?;
        clear_remote_outage(&self.config.url);
        if res.skipped {
            return Ok(Vec::new());
        }
        if res.scores.len() != candidates.len() || res.scores.iter().any(|s| !s.is_finite()) {
            return Err(anyhow!("Remote /api/rerank returned invalid score vector"));
        }
        Ok(res.scores)
    }

    pub fn get_skill_stats(&self) -> Result<SkillStatsResponse> {
        let url = self.config.endpoint_url("/api/skills/stats");
        let cached = get_cached_remote_stats();
        let mut req = self.prepare_request(self.agent.get(&url));
        if let Some(ref c) = cached
            && !c.catalog_hash.is_empty() {
                req = req.set("If-None-Match", &format!("\"{}\"", c.catalog_hash));
            }
        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(304, _)) => {
                if let Some(c) = cached {
                    return Ok(c);
                }
                return Err(anyhow!("Received 304 Not Modified but local cache is empty"));
            }
            Err(ureq::Error::Status(status @ (401 | 403), _)) => {
                return Err(anyhow!("Authentication failed ({}) fetching stats from {}", status, url));
            }
            Err(e) => {
                if let Some(c) = cached {
                    return Ok(c);
                }
                return Err(anyhow!("Failed to fetch stats from {}: {}", url, e));
            }
        };

        if resp.status() == 304
            && let Some(c) = cached {
                return Ok(c);
            }

        let stats: SkillStatsResponse = resp
            .into_json()
            .with_context(|| "Failed to parse /api/skills/stats response JSON")?;

        let _ = save_cached_remote_stats(&stats);
        Ok(stats)
    }

    pub fn search_skills(&self, query: &str, max_results: usize) -> Result<SkillSearchResponse> {
        let url = self.config.endpoint_url("/api/skills/search");
        let payload = SkillSearchRequest {
            query: query.to_string(),
            max_results: Some(max_results),
            threshold: Some(0.20),
        };

        let req = self.prepare_request(self.agent.post(&url));
        let resp = req
            .send_json(payload)
            .with_context(|| format!("Skill search request failed to {}", url))?;

        let etag = resp
            .header("ETag")
            .map(|s| s.trim_matches('"').to_string())
            .unwrap_or_default();

        let mut search_res: SkillSearchResponse = resp
            .into_json()
            .with_context(|| "Failed to parse /api/skills/search response JSON")?;

        if search_res.catalog_hash.is_empty() && !etag.is_empty() {
            search_res.catalog_hash = etag;
        }

        Ok(search_res)
    }

    pub fn slice_skill(&self, skill_name: &str, prompt: &str) -> Result<SkillSliceResponse> {
        let cached_stats = get_cached_remote_stats();
        let cat_hash = cached_stats
            .as_ref()
            .map(|s| s.catalog_hash.as_str())
            .unwrap_or("");

        if !cat_hash.is_empty()
            && let Some(cached_content) = get_cached_slice(skill_name, prompt, cat_hash) {
                let token_count = estimate_tokens(&cached_content, false);
                return Ok(SkillSliceResponse {
                    skill: skill_name.to_string(),
                    content: cached_content,
                    token_count,
                    original_token_count: token_count * 4,
                    catalog_hash: cat_hash.to_string(),
                });
            }

        let url = self.config.endpoint_url("/api/skills/slice");
        let payload = SkillSliceRequest {
            skill: skill_name.to_string(),
            task: prompt.to_string(),
            max_sections: Some(3),
        };

        let req = self.prepare_request(self.agent.post(&url));
        let resp = req
            .send_json(payload)
            .with_context(|| format!("Skill slice request failed to {}", url))?;

        let etag = resp
            .header("ETag")
            .map(|s| s.trim_matches('"').to_string())
            .unwrap_or_default();

        let mut slice_res: SkillSliceResponse = resp
            .into_json()
            .with_context(|| "Failed to parse /api/skills/slice response JSON")?;

        if slice_res.catalog_hash.is_empty() && !etag.is_empty() {
            slice_res.catalog_hash = etag;
        }

        let hash_for_cache = if !slice_res.catalog_hash.is_empty() {
            slice_res.catalog_hash.as_str()
        } else {
            cat_hash
        };

        if !hash_for_cache.is_empty() {
            let _ = save_cached_slice(
                skill_name,
                prompt,
                hash_for_cache,
                &slice_res.content,
                slice_res.token_count,
            );
        }

        Ok(slice_res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tiny_http::{Response, Server};

    fn spawn_mock_server<F>(handler: F) -> (String, std::thread::JoinHandle<()>)
    where
        F: Fn(tiny_http::Request) + Send + 'static,
    {
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let url = format!("http://127.0.0.1:{}", addr.port());
        let handle = std::thread::spawn(move || {
            for req in server.incoming_requests() {
                handler(req);
            }
        });
        (url, handle)
    }

    #[test]
    fn test_remote_embed_chunking_validation_rerank_proxy_and_cooldown() {
        reset_remote_state_for_tests();

        let embed_calls = Arc::new(AtomicUsize::new(0));
        let embed_calls_srv = Arc::clone(&embed_calls);
        let (url, _srv) = spawn_mock_server(move |mut req| {
            let path = req.url().to_string();
            let auth = req
                .headers()
                .iter()
                .find(|h| h.field.equiv("authorization"))
                .map(|h| h.value.as_str().to_string());
            if auth.is_some() {
                let _ = req.respond(
                    Response::from_string("unexpected authorization header").with_status_code(400),
                );
                return;
            }
            let mut body = String::new();
            let _ = req.as_reader().read_to_string(&mut body);
            if path == "/api/embed" {
                let call_idx = embed_calls_srv.fetch_add(1, Ordering::SeqCst);
                let parsed: EmbedRequest = serde_json::from_str(&body).unwrap();
                if parsed.texts.first().map(|s| s.as_str()) == Some("BAD_LEN") {
                    let _ = req.respond(Response::from_string(
                        r#"{"embeddings":[],"model_id":"mock-768"}"#,
                    ));
                    return;
                }
                if parsed.texts.first().map(|s| s.as_str()) == Some("BAD_NAN") {
                    let _ = req.respond(Response::from_string(
                        r#"{"embeddings":[[null]],"model_id":"mock-768"}"#,
                    ));
                    return;
                }
                if parsed.texts.first().map(|s| s.as_str()) == Some("FORCE_500") {
                    let _ = req.respond(Response::from_string("boom").with_status_code(500));
                    return;
                }
                let vecs: Vec<Vec<f32>> = (0..parsed.texts.len())
                    .map(|i| vec![(call_idx + i) as f32, 1.0])
                    .collect();
                let resp = serde_json::to_string(&EmbedResponse {
                    embeddings: vecs,
                    model_id: "mock-768".to_string(),
                })
                .unwrap();
                let _ = req.respond(Response::from_string(resp));
            } else if path == "/api/rerank" {
                let parsed: RerankRequest = serde_json::from_str(&body).unwrap();
                if !parsed.query.is_ascii() {
                    let resp = serde_json::to_string(&RerankResponse {
                        scores: Vec::new(),
                        model_id: "en-reranker".to_string(),
                        skipped: true,
                    })
                    .unwrap();
                    let _ = req.respond(Response::from_string(resp));
                } else {
                    let resp = serde_json::to_string(&RerankResponse {
                        scores: vec![0.9; parsed.candidates.len()],
                        model_id: "en-reranker".to_string(),
                        skipped: false,
                    })
                    .unwrap();
                    let _ = req.respond(Response::from_string(resp));
                }
            } else if path == "/api/ml/models" {
                let _ = req.respond(Response::from_string(r#"{"status":"ok","active":{"embedding":{"loaded":true}}}"#));
            } else if path == "/api/ml/apply" {
                let _ = req.respond(Response::from_string(r#"{"status":"error","message":"busy"}"#).with_status_code(409));
            } else if path == "/health" {
                let _ = req.respond(Response::from_string(r#"{"status":"ok","version":"2.2.4","model_loaded":true,"engine":"ort-fp32","backend":"Microsoft DirectML","embedding_model":"jina-embeddings-v2-base-code","embedding_precision":"fp32"}"#));
            } else {
                let _ = req.respond(Response::from_string("not found").with_status_code(404));
            }
        });

        let cfg = ServerConfig {
            mode: "remote".to_string(),
            url: url.clone(),
            timeout_ms: 2000,
            ..Default::default()
        };
        let client = RemoteMlClient::new(&cfg);

        // > 64 texts splits into 2 remote batches of 64 + 6.
        let inputs: Vec<String> = (0..70).map(|i| format!("item-{i}")).collect();
        let refs: Vec<&str> = inputs.iter().map(|s| s.as_str()).collect();
        let (model_id, vecs) = client.embed_texts(&refs, "passage").unwrap();
        assert_eq!(model_id, "mock-768");
        assert_eq!(vecs.len(), 70);
        assert_eq!(embed_calls.load(Ordering::SeqCst), 2);

        // Length mismatch and invalid JSON/non-finite rejected.
        assert!(client.embed_texts(&["BAD_LEN"], "passage").is_err());
        assert!(client.embed_texts(&["BAD_NAN"], "passage").is_err());

        // Rerank honors > 256 limit and skipped non-ASCII response.
        assert_eq!(client.rerank("auth flow", &["a", "b"]).unwrap(), vec![0.9, 0.9]);
        assert!(client.rerank("xác thực", &["a"]).unwrap().is_empty());
        let too_many: Vec<&str> = vec!["c"; 257];
        assert!(client.rerank("q", &too_many).is_err());

        // Cached health probe and ML proxy endpoints pass status/JSON through cleanly.
        let cached = client.check_health_cached().expect("health should cache");
        assert!(cached.model_loaded && cached.embedding_precision.as_deref() == Some("fp32"));
        invalidate_remote_health_cache();
        let (m_status, m_json) = client.proxy_ml_models().unwrap();
        assert_eq!(m_status, 200);
        assert_eq!(m_json["status"], "ok");
        let (a_status, a_json) = client.proxy_ml_apply("{}").unwrap();
        assert_eq!(a_status, 409);
        assert_eq!(a_json["message"], "busy");

        // 500 triggers 15s outage cooldown.
        assert!(client.embed_texts(&["FORCE_500"], "query").is_err());
        assert!(is_remote_in_cooldown(&url));
        reset_remote_state_for_tests();
    }
}
