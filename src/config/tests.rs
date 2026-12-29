use super::schema::*;
use super::store::apply_env_overrides_with;

#[test]
fn test_config_url_roundtrip_and_env_overrides() {
    let server = ServerConfig {
        url: "http://172.16.11.24:9000/".to_string(),
        ..Default::default()
    };
    assert_eq!(
        server.endpoint_url("/api/skills/search"),
        "http://172.16.11.24:9000/api/skills/search"
    );
    assert_eq!(
        server.endpoint_url("health"),
        "http://172.16.11.24:9000/health"
    );

    let mut cfg = AppConfig::default();
    cfg.server.mode = "remote".to_string();
    cfg.server.url = "http://10.0.0.5:11998".to_string();
    cfg.server.timeout_ms = 5000;
    cfg.dashboard.port = 8080;

    let serialized = toml::to_string(&cfg).expect("Serialize toml");
    assert!(!serialized.contains("api_key"), "api_key must not be serialized to config.toml");
    let deserialized: AppConfig = toml::from_str(&serialized).expect("Deserialize toml");
    assert_eq!(cfg, deserialized);
    assert!(deserialized.server.is_remote());

    // Legacy config.toml containing api_key still deserializes silently.
    let legacy = "[server]\nmode = \"remote\"\nurl = \"http://10.0.0.5:11998\"\napi_key = \"legacy-key\"\n";
    let legacy_cfg: AppConfig = toml::from_str(legacy).expect("Deserialize legacy toml");
    assert_eq!(legacy_cfg.server.api_key, "legacy-key");

    let mut env_cfg = AppConfig::default();
    apply_env_overrides_with(&mut env_cfg, |key| match key {
        "AGENT_GUIDANCE_SERVER_MODE" => Some("remote".to_string()),
        "AGENT_GUIDANCE_SERVER_URL" => Some("http://192.168.1.100:9999".to_string()),
        "AGENT_GUIDANCE_API_KEY" => Some("env-key-123".to_string()),
        "AGENT_GUIDANCE_TIMEOUT_MS" => Some("4200".to_string()),
        "AGENT_GUIDANCE_DASHBOARD_PORT" => Some("12345".to_string()),
        "AGENT_GUIDANCE_BIND_ADDR" => Some("0.0.0.0".to_string()),
        _ => None,
    });
    assert_eq!(env_cfg.server.mode, "remote");
    assert_eq!(env_cfg.server.url, "http://192.168.1.100:9999");
    assert_eq!(env_cfg.server.api_key, "env-key-123");
    assert_eq!(env_cfg.server.timeout_ms, 4200);
    assert_eq!(env_cfg.dashboard.port, 12345);
    assert_eq!(env_cfg.dashboard.bind, "0.0.0.0");
}

#[test]
fn test_project_rules_save_load_and_invalid_toml() {
    let temp_dir = std::env::temp_dir().join(format!(
        "ag_test_rules_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&temp_dir);

    assert_eq!(super::project_rules::load_project_rules(&temp_dir), None);

    let mut rules = std::collections::HashMap::new();
    rules.insert(
        "task_pipeline".to_string(),
        ToolRuleItem::new(true, "Custom project rule for testing"),
    );
    let cfg = ToolRulesConfig {
        auto_select_skills: Some(false),
        rules,
    };

    let save_res = super::project_rules::save_project_rules(&temp_dir, &cfg);
    assert!(save_res.is_ok(), "save_project_rules failed: {:?}", save_res);

    let loaded_cfg = super::project_rules::load_project_rules(&temp_dir).expect("loaded cfg");
    assert_eq!(loaded_cfg.auto_select_skills, Some(false));
    assert_eq!(
        loaded_cfg.get_rule("task_pipeline").map(|i| i.rule.as_str()),
        Some("Custom project rule for testing")
    );

    let rules_file = temp_dir
        .join(super::project_rules::AGENT_CONTEXT_DIR)
        .join(super::project_rules::TOOL_RULES_FILE);
    std::fs::write(&rules_file, "this is = [not valid toml").unwrap();
    assert!(
        super::project_rules::load_project_rules(&temp_dir).is_none(),
        "invalid TOML must return None"
    );

    assert!(super::project_rules::delete_project_rules(&temp_dir).unwrap());
    assert_eq!(super::project_rules::load_project_rules(&temp_dir), None);

    let _ = std::fs::remove_dir_all(&temp_dir);
}
