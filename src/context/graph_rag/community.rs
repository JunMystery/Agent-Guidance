use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CommunityLevel {
    MacroSubsystem = 0, // Level 0: Macro subsystems (e.g. Domain, MCP, ML, Context)
    FeatureModule = 1,  // Level 1: Feature modules & service boundaries
    MicroCluster = 2,   // Level 2: Micro symbol clusters (Structs + Methods)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEntity {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEdge {
    pub source_id: String,
    pub target_id: String,
    pub edge_type: String,
    pub weight: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommunitySummary {
    pub title: String,
    pub layer: String,
    pub description: String,
    pub key_entities: Vec<String>,
    pub export_interfaces: Vec<String>,
    pub dependencies: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Community {
    pub id: String,
    pub level: CommunityLevel,
    pub parent_id: Option<String>,
    pub member_entity_ids: Vec<String>,
    pub member_files: Vec<String>,
    pub summary: CommunitySummary,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CommunityHierarchy {
    pub project_name: String,
    pub updated_at: u64,
    pub detected_architecture: String,
    pub communities: Vec<Community>,
}

impl CommunityHierarchy {
    pub fn new(project_name: &str, detected_architecture: &str) -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        Self {
            project_name: project_name.to_string(),
            updated_at: now,
            detected_architecture: detected_architecture.to_string(),
            communities: Vec::new(),
        }
    }

    pub fn get_by_level(&self, level: CommunityLevel) -> Vec<&Community> {
        self.communities.iter().filter(|c| c.level == level).collect()
    }

    pub fn find_community_for_file(&self, file_path: &str) -> Option<&Community> {
        let clean = file_path.replace('\\', "/");
        self.communities
            .iter()
            .find(|c| c.member_files.iter().any(|f| f == &clean))
    }
}

/// Generates a structured bottom-up summary for a detected community.
pub fn synthesize_community_summary(
    title: &str,
    level: CommunityLevel,
    entities: &[&GraphEntity],
    edges: &[GraphEdge],
) -> CommunitySummary {
    let mut file_set = HashSet::new();
    let mut key_entities = Vec::new();
    let mut export_interfaces = Vec::new();
    let mut deps_set = HashSet::new();

    let mut layer_scores: HashMap<&str, usize> = HashMap::new();

    for entity in entities {
        file_set.insert(&entity.file_path);
        // Layer inference on normalized directory segments and extension-stripped stem tokens
        // so extensions like `.html`, `.xml`, `.yml`, or `.toml` never trigger `"ml"`.
        let norm_path = entity.file_path.replace('\\', "/").to_lowercase();
        let mut parts: Vec<&str> = norm_path.split('/').filter(|s| !s.is_empty()).collect();
        let mut tokens: Vec<&str> = Vec::new();
        if let Some(filename) = parts.pop() {
            let stem = filename.rsplit_once('.').map(|(s, _)| s).unwrap_or(filename);
            tokens.extend(stem.split(['_', '-', '.']).filter(|s| !s.is_empty()));
        }
        tokens.extend(parts);
        let has_any = |kws: &[&str]| tokens.iter().any(|t| kws.contains(t));

        if has_any(&["domain", "entities", "entity"]) {
            *layer_scores.entry("Domain").or_insert(0) += 2;
        } else if has_any(&["usecase", "usecases", "service", "services"]) {
            *layer_scores.entry("Service/Usecase").or_insert(0) += 2;
        } else if has_any(&["mcp", "router", "handler", "handlers", "controller", "controllers"]) {
            *layer_scores.entry("Presentation/Interface").or_insert(0) += 2;
        } else if has_any(&["db", "storage", "infra", "infrastructure", "repository", "repositories"]) {
            *layer_scores.entry("Infrastructure").or_insert(0) += 2;
        } else if has_any(&["ml", "embedding", "embeddings", "vector", "vectors", "reranker"]) {
            *layer_scores.entry("Machine Learning / Vector").or_insert(0) += 2;
        }

        if key_entities.len() < 8 {
            key_entities.push(format!("{} ({})", entity.name, entity.kind));
        }

        if (entity.kind == "trait" || entity.kind == "interface" || entity.signature.as_deref().unwrap_or("").starts_with("pub fn"))
            && export_interfaces.len() < 6 {
                export_interfaces.push(entity.name.clone());
            }
    }

    let detected_layer = layer_scores
        .into_iter()
        .max_by_key(|(_, score)| *score)
        .map(|(l, _)| l.to_string())
        .unwrap_or_else(|| match level {
            CommunityLevel::MacroSubsystem => "Core Subsystem".to_string(),
            CommunityLevel::FeatureModule => "Feature Module".to_string(),
            CommunityLevel::MicroCluster => "Symbol Cluster".to_string(),
        });

    let member_set: HashSet<&str> = entities.iter().map(|e| e.id.as_str()).collect();

    for edge in edges {
        if member_set.contains(edge.source_id.as_str()) && !member_set.contains(edge.target_id.as_str())
            && !deps_set.contains(&edge.target_id) && deps_set.len() < 6 {
                deps_set.insert(edge.target_id.clone());
            }
    }

    let description = format!(
        "Community '{}' encompassing {} symbols across {} files. Acts as {} layer.",
        title,
        entities.len(),
        file_set.len(),
        detected_layer
    );

    CommunitySummary {
        title: title.to_string(),
        layer: detected_layer,
        description,
        key_entities,
        export_interfaces,
        dependencies: deps_set.into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_entity(path: &str) -> GraphEntity {
        GraphEntity {
            id: path.to_string(),
            name: "sym".to_string(),
            kind: "function".to_string(),
            file_path: path.to_string(),
            start_line: 1,
            end_line: 10,
            signature: None,
        }
    }

    #[test]
    fn test_community_layer_ignores_markup_extensions_and_detects_ml_segments() {
        for p in [
            "templates/index.html",
            "config/settings.xml",
            ".github/workflows/ci.yml",
            "Cargo.toml",
        ] {
            let e = mk_entity(p);
            let s = synthesize_community_summary("test", CommunityLevel::FeatureModule, &[&e], &[]);
            assert_ne!(
                s.layer, "Machine Learning / Vector",
                "extension falsely classified as ML for {p}"
            );
        }
        let ml = mk_entity("src/ml/embeddings.rs");
        let s_ml = synthesize_community_summary("ml", CommunityLevel::MacroSubsystem, &[&ml], &[]);
        assert_eq!(s_ml.layer, "Machine Learning / Vector");
    }
}
