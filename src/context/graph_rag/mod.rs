use anyhow::Result;
use std::path::{Path, PathBuf};

pub mod bundle_snippet_extractor;
pub mod community;
pub mod jit_sync;
pub mod leiden;
pub mod mermaid;
pub mod neighborhood;
pub mod persistence;
pub mod query;
pub mod reusability;
pub mod reuse_guard;
mod reuse_guard_classify;
mod reuse_guard_post;
pub mod subgraph_bundle;

pub use community::{CommunityHierarchy, CommunityLevel, GraphEdge, GraphEntity};
pub use jit_sync::ensure_fresh_graph;
pub use query::{GraphRagQueryMode, QueryResult};
pub use subgraph_bundle::build_subgraph_bundle;

#[cfg(test)]
pub use neighborhood::fetch_symbol_neighborhood;

use crate::context::db::CodeGraphDb;

pub struct GraphRagEngine {
    project_path: PathBuf,
}

impl GraphRagEngine {
    pub fn new(project_path: &Path) -> Self {
        Self {
            project_path: project_path.to_path_buf(),
        }
    }

    /// Builds or updates the community hierarchy from the project's code graph database.
    pub fn build_or_update(&self, detected_architecture: &str) -> Result<CommunityHierarchy> {
        let db = CodeGraphDb::open_for_project(&self.project_path)?;

        let project_name = self
            .project_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "project".into());

        // Extract all entities (symbols) from database
        let mut stmt = db.conn.prepare(
            "SELECT id, name, kind, file_path, start_line, end_line, signature FROM symbols",
        )?;
        let entity_iter = stmt.query_map([], |row| {
            Ok(GraphEntity {
                id: row.get(0)?,
                name: row.get(1)?,
                kind: row.get(2)?,
                file_path: row.get(3)?,
                start_line: row.get::<_, i64>(4)? as usize,
                end_line: row.get::<_, i64>(5)? as usize,
                signature: row.get(6)?,
            })
        })?;

        let proj_cfg = crate::context::quality::config::load_project_config(&self.project_path);
        let ignore_dirs = proj_cfg.effective_arch_ignore_dirs();
        let entities: Vec<GraphEntity> = entity_iter
            .filter_map(|r| r.ok())
            .filter(|e| !crate::context::quality::config::is_ignored_arch_path(&e.file_path, &ignore_dirs))
            .collect();
        let kept_ids: std::collections::HashSet<&str> =
            entities.iter().map(|e| e.id.as_str()).collect();

        // Extract all edges (calls/imports) from database
        let mut edge_stmt = db.conn.prepare(
            "SELECT source_id, target_id, edge_type, weight FROM symbol_edges",
        )?;
        let edge_iter = edge_stmt.query_map([], |row| {
            Ok(GraphEdge {
                source_id: row.get(0)?,
                target_id: row.get(1)?,
                edge_type: row.get(2)?,
                weight: row.get(3)?,
            })
        })?;

        let edges: Vec<GraphEdge> = edge_iter
            .filter_map(|r| r.ok())
            .filter(|e| kept_ids.contains(e.source_id.as_str()) && kept_ids.contains(e.target_id.as_str()))
            .collect();

        // Perform hierarchical Leiden clustering
        let hierarchy = leiden::build_community_hierarchy(
            &project_name,
            &entities,
            &edges,
            detected_architecture,
        );

        // Persist the hierarchy
        let _ = persistence::save_hierarchy(&self.project_path, &hierarchy);

        Ok(hierarchy)
    }

    /// Loads active hierarchy from disk cache or builds it on-demand.
    pub fn load_or_build(&self, detected_architecture: &str) -> CommunityHierarchy {
        if let Some(h) = persistence::load_hierarchy(&self.project_path) {
            h
        } else {
            self.build_or_update(detected_architecture)
                .unwrap_or_else(|_| CommunityHierarchy::new("project", detected_architecture))
        }
    }

    /// Executes GraphRAG query in specified mode (global, local, drift).
    pub fn query(&self, query_text: &str, mode: GraphRagQueryMode, detected_architecture: &str) -> Result<QueryResult> {
        let hierarchy = self.load_or_build(detected_architecture);
        let db = CodeGraphDb::open_for_project(&self.project_path)?;

        match mode {
            GraphRagQueryMode::Global => Ok(query::execute_global_search(query_text, &hierarchy)),
            GraphRagQueryMode::Local => query::execute_local_search(query_text, &db, &hierarchy),
            GraphRagQueryMode::Drift => query::execute_drift_search(query_text, &db, &hierarchy),
            GraphRagQueryMode::Basic => Ok(query::execute_global_search(query_text, &hierarchy)),
        }
    }

    /// Analyzes codebase reusability optionally filtered and ranked by query tokens, honoring cancellation.
    pub fn analyze_reusability_for_query_cancellable(
        &self,
        query: Option<&str>,
        cancellation: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<String> {
        reusability::analyze_project_reusability_for_query_cancellable(
            &self.project_path,
            query,
            cancellation,
        )
    }

    /// Generates Mermaid architecture DAG for this project
    pub fn architecture_mermaid(&self, detected_architecture: &str) -> String {
        let hierarchy = self.load_or_build(detected_architecture);
        let kept_ids: std::collections::HashSet<&str> = hierarchy
            .communities
            .iter()
            .flat_map(|c| c.member_entity_ids.iter().map(String::as_str))
            .collect();
        let edges = if let Ok(db) = CodeGraphDb::open_for_project(&self.project_path) {
            let edge_stmt = db
                .conn
                .prepare_cached("SELECT source_id, target_id, edge_type, weight FROM symbol_edges")
                .ok();
            if let Some(mut stmt) = edge_stmt {
                stmt.query_map([], |row| {
                    Ok(GraphEdge {
                        source_id: row.get(0)?,
                        target_id: row.get(1)?,
                        edge_type: row.get(2)?,
                        weight: row.get(3)?,
                    })
                })
                .ok()
                .map(|iter| {
                    iter.filter_map(|r| r.ok())
                        .filter(|e| {
                            kept_ids.contains(e.source_id.as_str())
                                && kept_ids.contains(e.target_id.as_str())
                        })
                        .collect()
                })
                .unwrap_or_default()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        mermaid::generate_architecture_mermaid(&hierarchy, &edges)
    }

    /// Generates Mermaid blast-radius DAG for a specific target symbol
    pub fn symbol_blast_radius_mermaid(&self, symbol_name: &str) -> Result<String> {
        let db = CodeGraphDb::open_for_project(&self.project_path)?;
        let mut callers = Vec::new();
        let mut callees = Vec::new();

        let mut in_stmt = db.conn.prepare(
            "SELECT DISTINCT s.name FROM symbol_edges e JOIN symbols s ON e.source_id = s.id WHERE e.target_id IN (SELECT id FROM symbols WHERE name = ?1) LIMIT 10",
        )?;
        let in_iter = in_stmt.query_map([symbol_name], |row| row.get(0))?;
        for caller in in_iter.flatten() {
            callers.push(caller);
        }

        let mut out_stmt = db.conn.prepare(
            "SELECT DISTINCT s.name FROM symbol_edges e JOIN symbols s ON e.target_id = s.id WHERE e.source_id IN (SELECT id FROM symbols WHERE name = ?1) LIMIT 10",
        )?;
        let out_iter = out_stmt.query_map([symbol_name], |row| row.get(0))?;
        for callee in out_iter.flatten() {
            callees.push(callee);
        }

        Ok(mermaid::generate_blast_radius_mermaid(symbol_name, &callers, &callees))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_graph_rag_hierarchy_and_android_prefix_scoping() {
        let entities = vec![
            GraphEntity { id: "sym1".into(), name: "UserService".into(), kind: "struct".into(), file_path: "src/service/user.rs".into(), start_line: 1, end_line: 20, signature: Some("pub struct UserService".into()) },
            GraphEntity { id: "sym2".into(), name: "UserRepository".into(), kind: "trait".into(), file_path: "src/domain/repo.rs".into(), start_line: 1, end_line: 15, signature: Some("pub trait UserRepository".into()) },
        ];
        let edges = vec![GraphEdge { source_id: "sym1".into(), target_id: "sym2".into(), edge_type: "IMPORTS".into(), weight: 1.0 }];
        let hierarchy = leiden::build_community_hierarchy("test_app", &entities, &edges, "Clean_Architecture");
        assert_eq!((hierarchy.project_name.as_str(), hierarchy.detected_architecture.as_str()), ("test_app", "Clean_Architecture"));
        assert!(!hierarchy.communities.is_empty());
        assert!(!query::execute_global_search("user", &hierarchy).sections.is_empty());

        let android_entities = vec![
            GraphEntity { id: "e1".into(), name: "MainViewModel".into(), kind: "class".into(), file_path: "app/src/main/java/com/example/feature/MainViewModel.kt".into(), start_line: 1, end_line: 20, signature: None },
            GraphEntity { id: "e2".into(), name: "SettingsViewModel".into(), kind: "class".into(), file_path: "app/src/main/java/com/example/settings/SettingsViewModel.kt".into(), start_line: 1, end_line: 20, signature: None },
            GraphEntity { id: "e3".into(), name: "AnalyticsService".into(), kind: "class".into(), file_path: "app/src/main/java/com/example/core/AnalyticsService.kt".into(), start_line: 1, end_line: 20, signature: None },
        ];
        let ah = leiden::build_community_hierarchy("android_app", &android_entities, &[GraphEdge { source_id: "e1".into(), target_id: "e3".into(), edge_type: "calls".into(), weight: 1.0 }], "Clean_Architecture");
        let macros = ah.get_by_level(CommunityLevel::MacroSubsystem);
        assert!(macros.iter().all(|c| c.id != "macro_app") && macros.len() >= 2);
        let comm_e1 = ah.communities.iter().find(|c| c.level == CommunityLevel::FeatureModule && c.member_entity_ids.contains(&"e1".to_string())).unwrap();
        let comm_e2 = ah.communities.iter().find(|c| c.level == CommunityLevel::FeatureModule && c.member_entity_ids.contains(&"e2".to_string())).unwrap();
        assert!(comm_e1.summary.dependencies.contains(&"e3".to_string()) && !comm_e2.summary.dependencies.contains(&"e3".to_string()));
    }
}
