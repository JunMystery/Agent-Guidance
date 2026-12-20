//! Native MCP `prompts` capability backed by embedded `commands/*.toml` workflows.

use rust_embed::RustEmbed;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(RustEmbed)]
#[folder = "commands/"]
struct CommandAssets;

#[derive(Debug, Clone, Deserialize)]
struct CommandDef {
    #[serde(default)]
    description: String,
    #[serde(default)]
    prompt: String,
}

static PARSED_PROMPTS: OnceLock<HashMap<String, CommandDef>> = OnceLock::new();

fn parse_command_toml(name: &str, raw: &str) -> Result<CommandDef, toml::de::Error> {
    let parsed = toml::from_str::<CommandDef>(raw);
    if let Err(ref e) = parsed {
        tracing::warn!("Failed to parse embedded command '{}.toml': {}", name, e);
    }
    parsed
}

fn parsed_commands() -> &'static HashMap<String, CommandDef> {
    PARSED_PROMPTS.get_or_init(|| {
        let mut map = HashMap::new();
        for path in CommandAssets::iter() {
            let Some(name) = path.strip_suffix(".toml") else {
                continue;
            };
            let Some(asset) = CommandAssets::get(&path) else {
                continue;
            };
            let Ok(raw) = std::str::from_utf8(asset.data.as_ref()) else {
                tracing::warn!("Embedded command '{}' is not valid UTF-8", path);
                continue;
            };
            if let Ok(def) = parse_command_toml(name, raw) {
                map.insert(name.to_string(), def);
            }
        }
        map
    })
}

fn load_command(name: &str) -> Option<&'static CommandDef> {
    if name.is_empty()
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return None;
    }
    parsed_commands().get(name)
}

pub(crate) fn handle_list() -> Value {
    let mut names: Vec<&String> = parsed_commands().keys().collect();
    names.sort();

    let prompts: Vec<Value> = names
        .into_iter()
        .filter_map(|name| {
            let def = parsed_commands().get(name)?;
            Some(json!({
                "name": name,
                "description": def.description,
                "arguments": [
                    {
                        "name": "task",
                        "description": "Optional task or target context to append to the workflow prompt",
                        "required": false
                    }
                ]
            }))
        })
        .collect();

    json!({ "prompts": prompts })
}

pub(crate) fn handle_get(params: Option<Value>) -> Result<Value, (i32, String)> {
    let params = params.ok_or((-32602, "Missing params".to_string()))?;
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let def = load_command(name)
        .ok_or_else(|| (-32602, format!("Prompt not found: {}", name)))?;

    let extra_task = match params.get("arguments") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => {
            if let Some(unknown) = map.keys().find(|k| k.as_str() != "task") {
                return Err((
                    -32602,
                    format!("Unknown prompt argument '{}'. Allowed: task", unknown),
                ));
            }
            map.get("task")
                .and_then(|t| t.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        }
        Some(_) => {
            return Err((
                -32602,
                "Invalid params: 'arguments' must be an object".to_string(),
            ));
        }
    };

    let text = match extra_task {
        Some(task) => format!("{}\n\nTarget task: {}", def.prompt.trim(), task),
        None => def.prompt.trim().to_string(),
    };

    Ok(json!({
        "description": def.description,
        "messages": [
            {
                "role": "user",
                "content": {
                    "type": "text",
                    "text": text
                }
            }
        ]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_prompts_list_get_validation_and_malformed_toml() {
        let val = handle_list();
        let prompts = val["prompts"].as_array().expect("prompts array");
        assert!(prompts.len() >= 8);
        assert!(prompts.iter().any(|p| p["name"] == "planning"));
        assert!(prompts.iter().any(|p| p["name"] == "review"));

        let ok = handle_get(Some(json!({
            "name": "planning",
            "arguments": { "task": "Add caching layer" }
        })))
        .unwrap();
        let text = ok["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(text.contains("Target task: Add caching layer"));

        for bad in ["../Cargo", "foo/bar", "foo\\bar", "", "nonexistent"] {
            let err = handle_get(Some(json!({ "name": bad }))).unwrap_err();
            assert_eq!(err.0, -32602, "Expected -32602 for {bad}");
        }

        for args in [json!("not-an-object"), json!([1, 2]), json!(42), json!({ "unknown": "x" })] {
            let err = handle_get(Some(json!({ "name": "planning", "arguments": args }))).unwrap_err();
            assert_eq!(err.0, -32602, "Expected -32602 for args={args}");
        }

        assert!(parse_command_toml("broken", "description = [unclosed").is_err());
    }
}
