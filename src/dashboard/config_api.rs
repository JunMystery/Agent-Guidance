use serde::Deserialize;
use serde_json::json;
use std::env;
use tiny_http::Request;

use crate::client::RemoteMlClient;
use crate::config::{ConfigWatcher, ServerConfig, current_config};
use crate::mcp::config::run_setup;

#[derive(Deserialize)]
struct UpdateServerConfigRequest {
    #[serde(default)]
    url: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    clear_api_key: Option<bool>,
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    dashboard_port: Option<u16>,
    #[serde(default)]
    dashboard_bind: Option<String>,
    #[serde(default)]
    auto_configure_ide: Option<bool>,
}

#[derive(Deserialize)]
struct TestConnectionRequest {
    url: String,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

fn redacted_config(mut cfg: crate::config::AppConfig) -> (bool, crate::config::AppConfig) {
    let api_key_configured = !cfg.server.api_key.is_empty();
    cfg.server.api_key.clear();
    (api_key_configured, cfg)
}

fn split_http_scheme(url: &str) -> Option<(&'static str, &str, u16)> {
    let (scheme, rest) = url.trim().split_once("://")?;
    if scheme.eq_ignore_ascii_case("http") {
        Some(("http", rest, 80))
    } else if scheme.eq_ignore_ascii_case("https") {
        Some(("https", rest, 443))
    } else {
        None
    }
}

fn is_valid_http_url(url: &str) -> bool {
    let t = url.trim();
    split_http_scheme(t).is_some()
        && !t.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn canonical_url_origin(url: &str) -> Option<(String, String, u16)> {
    let (scheme, rest, default_port) = split_http_scheme(url)?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(after_open) = authority.strip_prefix('[') {
        let (ip6, tail) = after_open.split_once(']')?;
        let port = if tail.is_empty() {
            default_port
        } else {
            tail.strip_prefix(':')?.parse::<u16>().ok()?
        };
        (format!("[{}]", ip6.to_ascii_lowercase()), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_ascii_lowercase(), p.parse::<u16>().ok()?)
    } else {
        (authority.to_ascii_lowercase(), default_port)
    };
    Some((scheme.to_string(), host, port))
}

fn is_valid_mode(mode: &str) -> bool {
    matches!(mode.trim().to_ascii_lowercase().as_str(), "local" | "remote")
}

fn is_valid_bind_addr(bind: &str) -> bool {
    let b = bind.trim();
    if b.is_empty() || b.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    if b.eq_ignore_ascii_case("localhost") {
        return true;
    }
    b.trim_matches(|c| c == '[' || c == ']')
        .parse::<std::net::IpAddr>()
        .is_ok()
}

fn is_loopback_remote_url(url: &str) -> bool {
    let Some((_, host, _)) = canonical_url_origin(url) else {
        return false;
    };
    let bare = host.trim_matches(|c| c == '[' || c == ']');
    bare == "localhost"
        || bare
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn is_private_or_metadata_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_link_local() || v4.is_multicast() || v4.is_unspecified() || v4.is_broadcast()
        }
        std::net::IpAddr::V6(v6) => v6.is_unspecified() || v6.is_multicast(),
    }
}

fn is_allowed_test_target(url: &str, cfg_server: &ServerConfig, is_remote_client: bool) -> Result<(), &'static str> {
    let Some((_, host, _)) = canonical_url_origin(url) else {
        return Err("Invalid URL: must start with http:// or https:// and contain a valid host");
    };
    let bare = host.trim_matches(|c| c == '[' || c == ']');
    // Always block link-local / cloud metadata addresses (e.g. 169.254.169.254) and unspecified 0.0.0.0.
    if let Ok(ip) = bare.parse::<std::net::IpAddr>()
        && is_private_or_metadata_ip(ip) {
            return Err("Target address is not permitted");
        }
    // Remote authenticated callers may only probe the configured server URL (or a loopback-free non-internal check).
    if is_remote_client {
        let same_origin = canonical_url_origin(url) == canonical_url_origin(&cfg_server.url);
        if !same_origin && is_loopback_remote_url(url) {
            return Err("Remote callers cannot probe loopback addresses");
        }
    }
    Ok(())
}

fn resolve_test_api_key(
    req_url: &str,
    req_key: Option<String>,
    cfg_server: &ServerConfig,
) -> String {
    if let Some(key) = req_key.filter(|k| !k.trim().is_empty()) {
        return key.trim().to_string();
    }
    if let (Some(req_origin), Some(cfg_origin)) = (
        canonical_url_origin(req_url),
        canonical_url_origin(&cfg_server.url),
    ) && req_origin == cfg_origin {
        return cfg_server.api_key.clone();
    }
    String::new()
}

pub fn handle_api_server_config(mut request: Request) {
    match request.method() {
        tiny_http::Method::Get => {
            let (api_key_configured, safe_cfg) = redacted_config((*current_config()).clone());
            let payload = json!({
                "status": "ok",
                "api_key_configured": api_key_configured,
                "config": safe_cfg
            });
            super::router::json_response(request, 200, &payload);
        }
        tiny_http::Method::Post => {
            let body = match super::router::read_bounded_body(&mut request) {
                Ok(b) => b,
                Err((status, msg)) => {
                    let err = json!({ "status": "error", "message": msg });
                    super::router::json_response(request, status, &err);
                    return;
                }
            };

            let req_data: UpdateServerConfigRequest = match serde_json::from_str(&body) {
                Ok(data) => data,
                Err(e) => {
                    let err = json!({ "status": "error", "message": format!("Invalid JSON payload: {}", e) });
                    super::router::json_response(request, 400, &err);
                    return;
                }
            };

            if !req_data.url.trim().is_empty() && !is_valid_http_url(&req_data.url) {
                let err = json!({ "status": "error", "message": "Invalid server URL scheme (must be http:// or https://)" });
                super::router::json_response(request, 400, &err);
                return;
            }

            if let Some(ref m) = req_data.mode
                && !is_valid_mode(m) {
                    let err = json!({ "status": "error", "message": "Invalid mode (must be 'local' or 'remote')" });
                    super::router::json_response(request, 400, &err);
                    return;
                }
            if let Some(ref db) = req_data.dashboard_bind
                && !is_valid_bind_addr(db) {
                    let err = json!({ "status": "error", "message": "Invalid dashboard_bind (must be an IP address or 'localhost')" });
                    super::router::json_response(request, 400, &err);
                    return;
                }

            let mut cfg = (*current_config()).clone();
            if !req_data.url.is_empty() {
                cfg.server.url = req_data.url.trim().to_string();
            }
            if let Some(m) = req_data.mode {
                cfg.server.mode = m.trim().to_ascii_lowercase();
            }
            if req_data.clear_api_key == Some(true) {
                cfg.server.api_key.clear();
            } else if let Some(key) = req_data.api_key.filter(|k| !k.trim().is_empty()) {
                cfg.server.api_key = key.trim().to_string();
            }
            if let Some(t) = req_data.timeout_ms {
                cfg.server.timeout_ms = t;
            }
            if let Some(dp) = req_data.dashboard_port {
                cfg.dashboard.port = dp;
            }
            if let Some(db) = req_data.dashboard_bind {
                cfg.dashboard.bind = db.trim().to_string();
            }

            if let Err(e) = ConfigWatcher::global().update(cfg.clone()) {
                tracing::warn!("Failed to save config: {}", e);
                let err = json!({ "status": "error", "message": "Failed to save config" });
                super::router::json_response(request, 500, &err);
                return;
            }

            let mut ide_status = "Skipped".to_string();
            if req_data.auto_configure_ide.unwrap_or(true)
                && let Ok(exe) = env::current_exe() {
                    match run_setup(&exe) {
                        Ok(_) => ide_status = "Updated across IDEs".to_string(),
                        Err(e) => ide_status = format!("Partial error: {}", e),
                    }
                }

            let (api_key_configured, safe_cfg) = redacted_config(cfg);
            let payload = json!({
                "status": "ok",
                "message": "Configuration saved successfully",
                "ide_configuration": ide_status,
                "api_key_configured": api_key_configured,
                "config": safe_cfg
            });
            super::router::json_response(request, 200, &payload);
        }
        _ => {
            super::router::json_response(request, 405, &json!({ "error": "Method not allowed" }));
        }
    }
}

pub fn handle_api_test_connection(mut request: Request) {
    if request.method() != &tiny_http::Method::Post {
        super::router::json_response(request, 405, &json!({ "error": "POST required" }));
        return;
    }

    let is_remote_client = request
        .remote_addr()
        .map(|addr| !addr.ip().is_loopback())
        .unwrap_or(false);

    let body = match super::router::read_bounded_body(&mut request) {
        Ok(b) => b,
        Err((status, msg)) => {
            let err = json!({ "status": "error", "message": msg });
            super::router::json_response(request, status, &err);
            return;
        }
    };

    let req_data: TestConnectionRequest = match serde_json::from_str(&body) {
        Ok(data) => data,
        Err(e) => {
            let err = json!({ "status": "error", "message": format!("Invalid JSON: {}", e) });
            super::router::json_response(request, 400, &err);
            return;
        }
    };

    if !is_valid_http_url(&req_data.url) {
        let err = json!({ "status": "error", "message": "Invalid URL: must start with http:// or https://" });
        super::router::json_response(request, 400, &err);
        return;
    }

    let current_server = current_config().server.clone();
    if let Err(msg) = is_allowed_test_target(&req_data.url, &current_server, is_remote_client) {
        let err = json!({ "status": "error", "message": msg });
        super::router::json_response(request, 400, &err);
        return;
    }

    let mut test_server = ServerConfig {
        url: req_data.url.trim().to_string(),
        api_key: resolve_test_api_key(
            &req_data.url,
            req_data.api_key,
            &current_server,
        ),
        ..Default::default()
    };
    if let Some(t) = req_data.timeout_ms {
        test_server.timeout_ms = t;
    }

    let client = RemoteMlClient::new(&test_server);
    match client.check_health() {
        Ok((health, latency)) => {
            let payload = json!({
                "status": "ok",
                "latency_ms": latency.as_millis(),
                "server_health": health
            });
            super::router::json_response(request, 200, &payload);
        }
        Err(e) => {
            tracing::warn!("Remote server connection test failed for {}: {}", test_server.url, e);
            let payload = json!({
                "status": "error",
                "message": "Failed to connect to server"
            });
            super::router::json_response(request, 502, &payload);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_api_key_mode_bind_and_ssrf_guards() {
        let cfg = ServerConfig {
            url: "http://10.0.0.5:11998".to_string(),
            api_key: "stored_secret".to_string(),
            ..Default::default()
        };

        assert_eq!(resolve_test_api_key("http://10.0.0.5:11998/", None, &cfg), "stored_secret");
        assert_eq!(resolve_test_api_key("http://10.0.0.5:11998", Some("  ".into()), &cfg), "stored_secret");
        assert_eq!(resolve_test_api_key("http://10.0.0.5:11998", Some("override".into()), &cfg), "override");
        assert_eq!(resolve_test_api_key("http://other-host:11998", None, &cfg), "");
        assert_eq!(resolve_test_api_key("https://10.0.0.5:11998", None, &cfg), "");
        assert_eq!(resolve_test_api_key("http://10.0.0.5:11998@evil.com", None, &cfg), "");
        assert_eq!(resolve_test_api_key("HTTP://10.0.0.5:11998/health", None, &cfg), "stored_secret");
        assert!(is_valid_http_url("HTTP://10.0.0.5:11998/health"));
        assert!(is_valid_http_url("Https://10.0.0.5:11998"));
        assert!(!is_valid_http_url("ftp://10.0.0.5:11998"));

        assert!(is_valid_mode("local"));
        assert!(is_valid_mode("REMOTE"));
        assert!(!is_valid_mode("hybrid"));
        assert!(is_valid_bind_addr("127.0.0.1"));
        assert!(is_valid_bind_addr("::1"));
        assert!(is_valid_bind_addr("localhost"));
        assert!(!is_valid_bind_addr("evil.com; rm -rf /"));
        assert!(!is_valid_bind_addr(""));

        assert!(is_allowed_test_target("http://169.254.169.254/latest/meta-data", &cfg, false).is_err());
        assert!(is_allowed_test_target("http://0.0.0.0:11998", &cfg, false).is_err());
        assert!(is_allowed_test_target("http://127.0.0.1:11998", &cfg, true).is_err());
        assert!(is_allowed_test_target("http://127.0.0.1:11998", &cfg, false).is_ok());
        assert!(is_allowed_test_target("http://10.0.0.5:11998", &cfg, true).is_ok());
    }
}
