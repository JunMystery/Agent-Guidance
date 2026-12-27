use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tracing::info;

use super::schema::AppConfig;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn config_dir() -> PathBuf {
    dirs::home_dir()
        .map(|h| h.join(".agent-guidance"))
        .unwrap_or_else(|| PathBuf::from(".agent-guidance"))
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn load_config() -> Result<AppConfig> {
    let path = config_path();
    let mut config = if path.exists() {
        let content = fs::read_to_string(&path)
            .with_context(|| format!("Failed to read config file at {:?}", path))?;
        toml::from_str::<AppConfig>(&content)
            .with_context(|| format!("Failed to parse config file at {:?}", path))?
    } else {
        AppConfig::default()
    };

    apply_env_overrides(&mut config);
    Ok(config)
}

pub(crate) fn apply_env_overrides_with<F>(config: &mut AppConfig, mut get_env: F)
where
    F: FnMut(&str) -> Option<String>,
{
    if let Some(val) = get_env("AGENT_GUIDANCE_SERVER_MODE") {
        config.server.mode = val;
    }
    if let Some(val) = get_env("AGENT_GUIDANCE_SERVER_URL") {
        config.server.url = val;
    }
    if let Some(val) = get_env("AGENT_GUIDANCE_API_KEY") {
        config.server.api_key = val;
    }
    if let Some(val) = get_env("AGENT_GUIDANCE_TIMEOUT_MS")
        && let Ok(parsed) = val.parse::<u64>()
    {
        config.server.timeout_ms = parsed;
    }
    if let Some(val) = get_env("AGENT_GUIDANCE_DASHBOARD_PORT")
        && let Ok(parsed) = val.parse::<u16>()
    {
        config.dashboard.port = parsed;
    }
    if let Some(val) = get_env("AGENT_GUIDANCE_BIND_ADDR") {
        config.dashboard.bind = val;
    }
}

pub fn apply_env_overrides(config: &mut AppConfig) {
    apply_env_overrides_with(config, |k| std::env::var(k).ok());
}

pub fn active_ml_env_overrides() -> Vec<&'static str> {
    const ML_ENV_VARS: &[&str] = &[
        "AGENT_GUIDANCE_EMBEDDING_HF_REPO",
        "AGENT_GUIDANCE_EMBEDDING_ONNX_FILE",
        "AGENT_GUIDANCE_ONNX_PATH",
        "AGENT_GUIDANCE_RERANKER_HF_REPO",
        "AGENT_GUIDANCE_RERANKER_ONNX_FILE",
        "AGENT_GUIDANCE_RERANKER_ONNX_PATH",
        "AGENT_GUIDANCE_RERANKER_MAX_LEN",
    ];
    ML_ENV_VARS
        .iter()
        .copied()
        .filter(|name| {
            std::env::var(name)
                .ok()
                .is_some_and(|val| !val.trim().is_empty())
        })
        .collect()
}

pub fn save_config(config: &AppConfig) -> Result<()> {
    let dir = config_dir();
    if !dir.exists() {
        fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create config directory at {:?}", dir))?;
    }

    let toml_str = toml::to_string_pretty(config)
        .context("Failed to serialize config to TOML")?;

    let path = config_path();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!("config.toml.{}.{}.tmp", std::process::id(), seq));

    fs::write(&tmp_path, toml_str)
        .with_context(|| format!("Failed to write temporary config file at {:?}", tmp_path))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }

    fs::rename(&tmp_path, &path)
        .with_context(|| format!("Failed to atomically rename {:?} to {:?}", tmp_path, path))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }

    info!("Saved configuration to {:?}", path);
    Ok(())
}
