use serde_json::Value;

use crate::context::graph_rag::ensure_fresh_graph;
use crate::context::indexer::IncrementalIndexer;
use crate::context::scanner::scan_project;
use crate::mcp::state::ServerState;
use super::context_graph::{
    handle_architecture, handle_blast_radius, handle_callees, handle_callers, handle_graph_rag,
    handle_reusable,
};
use super::context_lsp::{handle_definition, handle_type_definition};
use super::context_dataflow::handle_data_flow;
use super::context_read::handle_read;
use super::context_search::{handle_navigate, handle_search};
use super::context_bundle::handle_subgraph_bundle;
use super::context_enrich::{handle_enrich_graph, handle_query_semantic};
use super::context_symbols::{handle_learn_alias, handle_references, handle_symbols};
use super::helpers::{detect_project_path_with_targets, ensure_not_cancelled};

pub(crate) fn handle(
    arguments: Value,
    state: &mut ServerState,
) -> Result<String, (i32, String)> {
    ensure_not_cancelled(state)?;
    let op = arguments
        .get("operation")
        .and_then(|o| o.as_str())
        .unwrap_or("tree");
    let proj_path_arg = arguments
        .get("project_path")
        .and_then(|p| p.as_str())
        .unwrap_or(".");
    let target_paths = super::gate_edit::extract_target_paths(&arguments);
    let proj_path = detect_project_path_with_targets(proj_path_arg, &target_paths, state);
    let is_stateful_op = matches!(
        op,
        "architecture"
            | "reindex"
            | "learn_alias"
            | "enrich_graph"
            | "enrich"
            | "read_and_authorize"
            | "read_auth"
    ) || arguments
        .get("authorize")
        .or_else(|| arguments.get("pre_authorize"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if state.project_path.is_none() || is_stateful_op {
        state.update_project_path(&proj_path);
    }
    let query = arguments
        .get("query")
        .and_then(|q| q.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            arguments
                .get("symbol")
                .or_else(|| arguments.get("target_symbol"))
                .and_then(|q| q.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let intent = arguments
        .get("intent")
        .and_then(|i| i.as_str());
    let rel_path = arguments
        .get("relative_path")
        .and_then(|r| r.as_str())
        .unwrap_or("");

    let allow_cross = arguments
        .get("allow_cross_workspace")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let outside_workspace = !allow_cross
        && !state.workspace_roots.is_empty()
        && !state.is_path_inside_workspace(&proj_path);
    let sync_notice = if op != "reindex" && op != "tree" && !outside_workspace {
        // Check queued dirty files, active authorized/modified files, and explicit targets in one batch
        // so draining dirty_files before an edit does not miss subsequent writes inside debounce windows.
        let mut candidates = state.drain_dirty_files();
        for p in state.authorized_files.iter().chain(state.modified_files.iter()) {
            if !candidates.contains(p) {
                candidates.push(p.clone());
            }
        }
        for raw_target in target_paths.iter().chain(std::iter::once(&rel_path.to_string())) {
            let spec = super::helpers::TargetPathSpec::parse(raw_target);
            if !spec.clean_path.is_empty()
                && !spec.clean_path.starts_with("linked:")
                && !candidates.contains(&spec.clean_path)
            {
                candidates.push(spec.clean_path);
            }
        }
        if !candidates.is_empty()
            && let Ok(reports) =
                crate::context::indexer::invalidator::sync_dirty_files(&proj_path, &candidates)
        {
            let mut any_dirty_code = false;
            for rep in reports {
                if rep.is_dirty {
                    state.ast_cache.invalidate_file(&rep.rel_path);
                    if state.has_authorized_file(&rep.rel_path) {
                        state.record_modified_file(&rep.rel_path);
                    }
                    if !super::gate_edit::is_exempt_from_loc_limit(&rep.rel_path) {
                        any_dirty_code = true;
                    }
                }
            }
            if any_dirty_code {
                state.verification_passed = false;
                let _ = state.auto_checkpoint(&proj_path);
            }
        }

        match ensure_fresh_graph(&proj_path, 3) {
            Ok(Some(report)) if report.files_indexed > 0 => {
                format!(
                    "> [!NOTE]\n> **GraphRAG Auto-Sync**: Fresh code graph updated ({} files indexed, {} symbols, {} edges in {}ms).\n\n",
                    report.files_indexed, report.symbols_extracted, report.edges_created, report.duration_ms
                )
            }
            _ => String::new(),
        }
    } else {
        String::new()
    };

    let resp = match op {
        "tree" => {
            let depth = arguments
                .get("max_depth")
                .and_then(|v| v.as_u64())
                .unwrap_or(3)
                .clamp(1, 5) as usize;
            let trimmed_rel = rel_path.trim().trim_start_matches("./").replace('\\', "/");
            if trimmed_rel.is_empty() || trimmed_rel == "." {
                let files = scan_project(&proj_path, depth);
                let file_list: Vec<String> = files
                    .into_iter()
                    .map(|f| format!("- {} ({})", f.path, f.file_type))
                    .collect();
                format!(
                    "# Project Tree (Depth Capped at {})\n\n{}",
                    depth,
                    file_list.join("\n")
                )
            } else {
                match super::helpers::validate_path_scoped_normalized(&proj_path, &trimmed_rel, false) {
                    Ok((sub_root, norm_rel)) => {
                        if !sub_root.exists() || !sub_root.is_dir() {
                            format!("Error: Directory '{}' not found in workspace.", norm_rel)
                        } else {
                            let prefix = norm_rel.trim_end_matches('/');
                            let files = scan_project(&sub_root, depth);
                            let file_list: Vec<String> = files
                                .into_iter()
                                .map(|f| format!("- {}/{} ({})", prefix, f.path, f.file_type))
                                .collect();
                            format!(
                                "# Project Tree for '{}' (Depth Capped at {})\n\n{}",
                                prefix,
                                depth,
                                if file_list.is_empty() {
                                    "No entries found.".to_string()
                                } else {
                                    file_list.join("\n")
                                }
                            )
                        }
                    }
                    Err(e) => format!("Security Error: {}", e),
                }
            }
        }
        "read" | "cluster_read" | "read_cluster" | "read_and_authorize" | "read_auth" => {
            handle_read(&arguments, &proj_path, rel_path, state)
        }
        "search" => handle_search(query, &proj_path, intent, state),
        "navigate" => handle_navigate(&arguments, query, &proj_path, state)?,
        "learn_alias" => handle_learn_alias(&arguments, &proj_path, rel_path),
        "enrich_graph" | "enrich" => handle_enrich_graph(&arguments, &proj_path),
        "semantic_query" | "semantic" => handle_query_semantic(&arguments, &proj_path),
        "reindex" => {
            state.emit_progress(0, Some(100), "Scanning and indexing repository...");
            match IncrementalIndexer::new(&proj_path) {
                Ok(mut indexer) => match indexer.full_index() {
                    Ok(report) => {
                        state.emit_progress(
                            70,
                            Some(100),
                            &format!(
                                "Indexed {} files and {} symbols",
                                report.files_indexed, report.symbols_extracted
                            ),
                        );
                        state.ast_cache.clear();
                        let path = proj_path.clone();
                        let arch = state
                            .active_architecture_pattern
                            .clone()
                            .unwrap_or_else(|| super::helpers::detect_project_architecture(&proj_path));
                        spawn_background_reindex(path, arch);
                        state.emit_progress(
                            100,
                            Some(100),
                            "Re-index complete; background embedding started",
                        );
                        format!(
                            "# Project Re-Indexed Successfully\n\n- Files Scanned: {}\n- Files Indexed: {}\n- Files Skipped: {}\n- Symbols Extracted: {}\n- Edges Created: {}\n- Content Chunks: {}\n- Duration: {}ms\n- Background Embedding & GraphRAG Communities: Rayon ML pool + Leiden refresh active\n- Persistence: `.agent-context/code_graph.db`",
                            report.files_scanned,
                            report.files_indexed,
                            report.files_skipped,
                            report.symbols_extracted,
                            report.edges_created,
                            report.chunks_created,
                            report.duration_ms
                        )
                    }
                    Err(e) => format!("Failed to reindex project: {}", e),
                },
                Err(e) => format!("Failed to reindex project: {}", e),
            }
        }
        "architecture" => handle_architecture(&proj_path, state),
        "graph_rag" => handle_graph_rag(&arguments, query, &proj_path),
        "reusable" | "shared" | "reusable_candidates" | "detect_duplicates" => {
            let q_opt = (!query.trim().is_empty()).then_some(query);
            handle_reusable(&proj_path, q_opt, state)
        }
        "symbols" | "structure" => handle_symbols(&proj_path, rel_path, state),
        "references" => handle_references(&arguments, &proj_path, query, rel_path),
        "callers" | "incoming_calls" => {
            let rel_opt = (!rel_path.is_empty()).then_some(rel_path);
            handle_callers(&proj_path, query, rel_opt, Some(&arguments))
        }
        "callees" | "outgoing_calls" => {
            let rel_opt = (!rel_path.is_empty()).then_some(rel_path);
            handle_callees(&proj_path, query, rel_opt, Some(&arguments))
        }
        "blast_radius" | "impact" => {
            let rel_opt = (!rel_path.is_empty()).then_some(rel_path);
            handle_blast_radius(&proj_path, query, rel_opt)
        }
        "definition" | "goto_definition" => handle_definition(&arguments, &proj_path, query, rel_path),
        "type_definition" => handle_type_definition(&arguments, &proj_path, query, rel_path),
        "subgraph_bundle" | "bundle" => {
            let target = arguments
                .get("target_symbol")
                .or_else(|| arguments.get("symbol"))
                .or_else(|| arguments.get("name"))
                .and_then(|t| t.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or(if !query.is_empty() { Some(query) } else { None })
                .unwrap_or("");
            handle_subgraph_bundle(&arguments, &proj_path, target, state)
        }
        "data_flow" | "dataflow" | "taint" | "flow" => {
            let target = if !query.trim().is_empty() {
                query
            } else {
                arguments
                    .get("target_symbol")
                    .or_else(|| arguments.get("symbol"))
                    .or_else(|| arguments.get("name"))
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
            };
            let rel_opt = (!rel_path.is_empty()).then_some(rel_path);
            handle_data_flow(&proj_path, target, rel_opt)
        }
        _ => return Err((-32602, format!("Unknown project_context operation '{}'.", op))),
    };

    Ok(format!("{}{}", sync_notice, resp))
}

fn spawn_background_reindex(path: std::path::PathBuf, arch: String) {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};

    static IN_FLIGHT: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let key = crate::mcp::state::workspace::canonicalize_or_normalize(&path);
    let set = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = set.lock()
        && !guard.insert(key.clone())
    {
        tracing::debug!("Skipping duplicate background reindex for {:?}", key);
        return;
    }
    std::thread::spawn(move || {
        struct Guard(PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                if let Some(m) = IN_FLIGHT.get()
                    && let Ok(mut g) = m.lock()
                {
                    g.remove(&self.0);
                }
            }
        }
        let _guard = Guard(key);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match IncrementalIndexer::new(&path) {
                Ok(idx) => {
                    if let Err(e) = idx.embed_symbols() {
                        tracing::warn!("Background embed_symbols failed for {:?}: {}", path, e);
                    }
                    if let Err(e) = idx.embed_chunks() {
                        tracing::warn!("Background embed_chunks failed for {:?}: {}", path, e);
                    }
                }
                Err(e) => tracing::warn!("Background IncrementalIndexer init failed for {:?}: {}", path, e),
            }
            let engine = crate::context::graph_rag::GraphRagEngine::new(&path);
            if let Err(e) = engine.build_or_update(&arch) {
                tracing::warn!("Background GraphRAG refresh failed for {:?}: {}", path, e);
            }
        }));
        if res.is_err() {
            tracing::error!("Background reindex thread panicked for {:?}", path);
        }
    });
}
